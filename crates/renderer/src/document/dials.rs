// https://html.spec.whatwg.org/multipage/document-lifecycle.html#abort-a-document
// https://fetch.spec.whatwg.org/#concept-fetch-group

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

use tokio::sync::Notify;

use super::{
    CompletedDial, DialContext, DialId, FailedDial, LoadDelay, LoadDelayGuard, QueuedDial,
};
use crate::js::{JsFetchId, Stop};
use crate::protocol::{DialCancellation, DialCompletion, DialRequest, RequestPolicy};

type DialResult = Result<CompletedDial, Box<FailedDial>>;

pub(crate) struct QueuedEntry {
    pub(crate) dial: QueuedDial,
    pub(crate) delay: Option<LoadDelayGuard>,
}

#[derive(Default)]
pub(crate) struct AdoptedDials {
    pub(crate) settled: Vec<(DialId, DialResult)>,
    pub(crate) abandoned: Vec<DialResult>,
}

// https://html.spec.whatwg.org/multipage/links.html#preload-key — the policy holds the destination, mode and credentials mode
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct SpeculativeKey {
    url: url::Url,
    policy: RequestPolicy,
    headers: Vec<(String, String)>,
    // https://html.spec.whatwg.org/multipage/links.html#consume-a-preloaded-resource
    integrity: Option<String>,
}

impl SpeculativeKey {
    fn of(request: &DialRequest) -> Self {
        Self {
            url: request.url.clone(),
            policy: request.policy,
            headers: request.headers.clone(),
            integrity: request.integrity.clone(),
        }
    }
}

// https://html.spec.whatwg.org/multipage/parsing.html#speculative-html-parsing
#[derive(Default)]
struct Speculation {
    // https://html.spec.whatwg.org/multipage/parsing.html#list-of-speculative-fetch-urls
    requested: HashSet<SpeculativeKey>,
    // https://html.spec.whatwg.org/multipage/links.html#map-of-preloaded-resources
    finished: HashMap<SpeculativeKey, DialResult>,
}

pub(crate) enum Settlement {
    // https://fetch.spec.whatwg.org/#concept-response-body
    Abandoned(DialResult),
    Delivered(DialResult),
    // https://html.spec.whatwg.org/multipage/parsing.html#speculative-html-parsing — no element asked for it yet
    Speculative,
}

pub(crate) struct InFlightDial {
    context: DialContext,
    speculative: Option<SpeculativeKey>,
    delay: Option<LoadDelayGuard>,
    // https://fetch.spec.whatwg.org/#keepalive-flag
    keepalive: bool,
    cancel: DialCancellation,
}

pub(crate) struct DialLedger {
    tx: Sender<(DialId, DialResult)>,
    rx: Receiver<(DialId, DialResult)>,
    queued: VecDeque<QueuedEntry>,
    in_flight: HashMap<DialId, InFlightDial>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#apply-the-history-step — finished navigations that wait for an ongoing traversal.
    held: Vec<(DialId, DialResult)>,
    speculation: Speculation,
    next_id: DialId,
    pending: Arc<AtomicUsize>,
    stop: Arc<Stop>,
    wake: Arc<Notify>,
}

impl DialLedger {
    pub(crate) fn new(stop: Arc<Stop>, wake: Arc<Notify>) -> Self {
        let (tx, rx) = mpsc::channel();
        Self {
            tx,
            rx,
            queued: VecDeque::new(),
            in_flight: HashMap::new(),
            held: Vec::new(),
            speculation: Speculation::default(),
            next_id: DialId::default(),
            pending: Arc::new(AtomicUsize::new(0)),
            stop,
            wake,
        }
    }

    // https://html.spec.whatwg.org/multipage/links.html#consume-a-preloaded-resource — returns the response when the speculative fetch already has it
    #[must_use]
    pub(crate) fn queue(
        &mut self,
        dial: QueuedDial,
        delay: &LoadDelay,
    ) -> Option<(DialId, DialResult)> {
        let key = SpeculativeKey::of(&dial.req);
        if matches!(dial.context, DialContext::Speculative) {
            if self.speculation.requested.insert(key) {
                self.queued.push_back(QueuedEntry { dial, delay: None });
            }
            return None;
        }
        let delay = delays_load(&dial.context).then(|| delay.guard());
        if !self.speculation.requested.contains(&key) {
            self.queued.push_back(QueuedEntry { dial, delay });
            return None;
        }
        if let Some(entry) = self.queued.iter_mut().find(|entry| {
            matches!(entry.dial.context, DialContext::Speculative)
                && SpeculativeKey::of(&entry.dial.req) == key
        }) {
            *entry = QueuedEntry { dial, delay };
            return None;
        }
        if let Some(flight) = self
            .in_flight
            .values_mut()
            .find(|flight| flight.speculative.as_ref() == Some(&key))
        {
            flight.context = dial.context;
            flight.speculative = None;
            flight.delay = delay;
            return None;
        }
        let Some(result) = self.speculation.finished.remove(&key) else {
            self.queued.push_back(QueuedEntry { dial, delay });
            return None;
        };
        let id = self.next_id.take_next();
        self.in_flight.insert(
            id,
            InFlightDial {
                context: dial.context,
                speculative: None,
                delay,
                keepalive: false,
                cancel: Box::new(|| {}),
            },
        );
        Some((id, result))
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#stop-the-speculative-html-parser
    pub(crate) fn end_speculation(&mut self) {
        self.cancel_where(|context| matches!(context, DialContext::Speculative));
        self.speculation = Speculation::default();
    }

    pub(crate) fn pop_queued(&mut self) -> Option<QueuedEntry> {
        self.queued.pop_front()
    }

    // https://fetch.spec.whatwg.org/#keepalive-flag
    pub(crate) fn take_queued_keepalive(&mut self) -> Vec<QueuedEntry> {
        let mut taken = Vec::new();
        let mut kept = VecDeque::with_capacity(self.queued.len());
        for entry in self.queued.drain(..) {
            if entry.dial.req.keepalive
                && matches!(&entry.dial.context, DialContext::JsFetch { .. })
            {
                taken.push(entry);
            } else {
                kept.push_back(entry);
            }
        }
        self.queued = kept;
        taken
    }

    pub(crate) fn pending_count(&self) -> usize {
        self.queued.len() + self.in_flight.len() + self.pending.load(Ordering::Acquire)
    }

    pub(crate) fn has_queued(&self) -> bool {
        !self.queued.is_empty() || self.pending.load(Ordering::Acquire) > 0
    }

    pub(crate) fn start(
        &mut self,
        dial: QueuedDial,
        delay: Option<LoadDelayGuard>,
        start: &dyn Fn(DialRequest, DialCompletion) -> DialCancellation,
    ) {
        let id = self.next_id.take_next();
        let completed = self.tx.clone();
        let wake = Arc::clone(&self.wake);
        let stop = Arc::clone(&self.stop);
        let pending = Arc::clone(&self.pending);
        let context = dial.context.clone();
        let speculative =
            matches!(context, DialContext::Speculative).then(|| SpeculativeKey::of(&dial.req));
        let dial_keepalive = dial.req.keepalive;
        let request = dial.req.clone();
        let cancel = start(
            request,
            Box::new(move |outcome| {
                if stop.is_set() {
                    return;
                }
                let result = super::dial::complete(dial, outcome);
                pending.fetch_add(1, Ordering::AcqRel);
                if completed.send((id, result)).is_ok() {
                    wake.notify_one();
                } else {
                    pending.fetch_sub(1, Ordering::AcqRel);
                }
            }),
        );
        self.in_flight.insert(
            id,
            InFlightDial {
                context,
                speculative,
                delay,
                keepalive: dial_keepalive,
                cancel,
            },
        );
    }

    pub(crate) fn adopt(&mut self) -> AdoptedDials {
        let mut adopted = AdoptedDials::default();
        while let Ok((id, completed)) = self.rx.try_recv() {
            self.pending.fetch_sub(1, Ordering::AcqRel);
            if !self.in_flight.contains_key(&id) {
                // https://fetch.spec.whatwg.org/#concept-response-body
                adopted.abandoned.push(completed);
                continue;
            }
            adopted.settled.push((id, completed));
        }
        adopted
    }

    pub(crate) fn hold(&mut self, id: DialId, completed: DialResult) {
        self.held.push((id, completed));
    }

    pub(crate) fn has_held(&self) -> bool {
        !self.held.is_empty()
    }

    pub(crate) fn take_held(&mut self) -> Vec<(DialId, DialResult)> {
        std::mem::take(&mut self.held)
    }

    pub(crate) fn settle(&mut self, id: DialId, result: DialResult) -> Settlement {
        let Some(InFlightDial {
            context,
            speculative,
            delay,
            ..
        }) = self.in_flight.remove(&id)
        else {
            return Settlement::Abandoned(result);
        };
        drop(delay);
        if let Some(key) = speculative {
            self.speculation.finished.insert(key, result);
            return Settlement::Speculative;
        }
        Settlement::Delivered(match result {
            Ok(done) => Ok(CompletedDial { context, ..done }),
            Err(failed) => Err(Box::new(FailedDial { context, ..*failed })),
        })
    }

    fn contexts(&self) -> impl Iterator<Item = &DialContext> {
        self.queued
            .iter()
            .map(|entry| &entry.dial.context)
            .chain(self.in_flight.values().map(|dial| &dial.context))
    }

    pub(crate) fn pending_js_fetches(&self) -> usize {
        self.contexts()
            .filter(|context| matches!(context, DialContext::JsFetch { .. }))
            .count()
    }

    pub(crate) fn pending_classic_scripts(
        &self,
    ) -> impl Iterator<Item = crate::dom::tree::NodeId> + '_ {
        self.contexts().filter_map(|context| match context {
            DialContext::ClassicScript { element, .. } => Some(*element),
            _ => None,
        })
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#the-document-object
    pub(crate) fn has_pending_frame_load(&self) -> bool {
        self.contexts()
            .any(|context| matches!(context, DialContext::FrameLoad { .. }))
    }

    pub(crate) fn cancel_fetch(&mut self, realm: crate::task_queue::RealmId, id: JsFetchId) {
        self.cancel_where(|context| {
            matches!(
                context,
                DialContext::JsFetch { id: fetch_id, realm: fetch_realm }
                    if *fetch_id == id && *fetch_realm == realm
            )
        });
    }

    pub(crate) fn cancel_frame_loads(&mut self) {
        self.cancel_where(|context| matches!(context, DialContext::FrameLoad { .. }));
    }

    fn cancel_where(&mut self, matches: impl Fn(&DialContext) -> bool) {
        self.queued.retain(|entry| !matches(&entry.dial.context));
        for (_, dial) in self.in_flight.extract_if(|_, dial| matches(&dial.context)) {
            (dial.cancel)();
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#abort-a-document — keepalive fetches outlive the document.
    pub(crate) fn abort_document(&mut self) {
        self.queued.clear();
        self.speculation = Speculation::default();
        for (_, dial) in self.in_flight.extract_if(|_, dial| !dial.keepalive) {
            (dial.cancel)();
        }
    }

    // https://fetch.spec.whatwg.org/#keepalive-flag
    pub(crate) fn terminate(mut self) {
        self.queued.clear();
        for (_, dial) in std::mem::take(&mut self.in_flight) {
            if dial.keepalive {
                continue;
            }
            (dial.cancel)();
        }
    }
}

fn delays_load(context: &DialContext) -> bool {
    match context {
        DialContext::JsFetch { .. }
        | DialContext::CspReport
        | DialContext::Speculative
        | DialContext::DocumentResource {
            destination: Some(net::csp::Destination::Img | net::csp::Destination::Object),
            ..
        } => false,
        DialContext::ModuleScript { delays_load, .. } => *delays_load,
        DialContext::ClassicScript { .. }
        | DialContext::FrameLoad { .. }
        | DialContext::DocumentResource { .. } => true,
    }
}
