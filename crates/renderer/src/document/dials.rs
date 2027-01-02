// https://html.spec.whatwg.org/multipage/document-lifecycle.html#abort-a-document
// https://fetch.spec.whatwg.org/#concept-fetch-group

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};

use tokio::sync::Notify;

use super::{
    CompletedDial, DialContext, DialId, FailedDial, LoadDelay, LoadDelayGuard, QueuedDial,
};
use crate::js::{JsFetchId, Stop};
use crate::protocol::{DialCancellation, DialCompletion, DialRequest};

pub(crate) struct QueuedEntry {
    pub(crate) dial: QueuedDial,
    pub(crate) delay: Option<LoadDelayGuard>,
}

#[derive(Default)]
pub(crate) struct AdoptedDials {
    pub(crate) settled: Vec<(DialId, Result<CompletedDial, Box<FailedDial>>)>,
    pub(crate) abandoned: Vec<Result<CompletedDial, Box<FailedDial>>>,
}

pub(crate) struct InFlightDial {
    context: DialContext,
    _delay: Option<LoadDelayGuard>,
    // https://fetch.spec.whatwg.org/#keepalive-flag
    keepalive: bool,
    cancel: DialCancellation,
}

pub(crate) struct DialLedger {
    tx: Sender<(DialId, Result<CompletedDial, Box<FailedDial>>)>,
    rx: Receiver<(DialId, Result<CompletedDial, Box<FailedDial>>)>,
    queued: VecDeque<QueuedEntry>,
    in_flight: HashMap<DialId, InFlightDial>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#apply-the-history-step — finished navigations that wait for an ongoing traversal.
    held: Vec<(DialId, Result<CompletedDial, Box<FailedDial>>)>,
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
            next_id: DialId::default(),
            pending: Arc::new(AtomicUsize::new(0)),
            stop,
            wake,
        }
    }

    pub(crate) fn queue(&mut self, dial: QueuedDial, delay: &LoadDelay) {
        let guard = delays_load(&dial.context).then(|| delay.guard());
        self.queued.push_back(QueuedEntry { dial, delay: guard });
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
                _delay: delay,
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

    pub(crate) fn hold(&mut self, id: DialId, completed: Result<CompletedDial, Box<FailedDial>>) {
        self.held.push((id, completed));
    }

    pub(crate) fn has_held(&self) -> bool {
        !self.held.is_empty()
    }

    pub(crate) fn take_held(&mut self) -> Vec<(DialId, Result<CompletedDial, Box<FailedDial>>)> {
        std::mem::take(&mut self.held)
    }

    pub(crate) fn settle(&mut self, id: DialId) -> bool {
        self.in_flight.remove(&id).is_some()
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
        | DialContext::PreloadStylesheet { .. }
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
