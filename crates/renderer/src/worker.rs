// https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
// https://html.spec.whatwg.org/multipage/workers.html#dedicated-workers-and-the-dedicatedworkerglobalscope-interface
// https://html.spec.whatwg.org/multipage/workers.html#dom-worker

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use url::Url;

use crate::js::world::World;
use crate::js::{
    FrameRuntime, JsError, JsFetchId, JsFetchRequest, JsRealm, JsRuntimeHandle, PageTimerId,
    RealmRequest, ScriptValue, SharedJsRuntime, WorkerScriptError,
};
use crate::protocol::{
    DialCancellation, DialOutcome, DialRequest, FrameId, PolicyContainer, ReferrerRequest,
    RequestPolicy, SandboxFlags, ScriptFailure, TabError, TimerId,
};
use crate::time_zone::TimeZoneCell;
use crate::timers::TimerQueue;

const MAX_PENDING_FETCHES: usize = 256;
const NO_DEADLINE: u64 = u64::MAX;

fn encode_deadline(deadline: Option<Instant>, epoch: Instant) -> u64 {
    deadline.map_or(NO_DEADLINE, |when| {
        let nanos = when.saturating_duration_since(epoch).as_nanos();
        u64::try_from(nanos)
            .unwrap_or(NO_DEADLINE - 1)
            .min(NO_DEADLINE - 1)
    })
}

fn decode_deadline(raw: u64, epoch: Instant) -> Option<Instant> {
    (raw != NO_DEADLINE)
        .then(|| epoch.checked_add(Duration::from_nanos(raw)))
        .flatten()
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub(crate) struct WorkerId(u64);

impl WorkerId {
    pub(crate) const fn new(raw: u64) -> Self {
        Self(raw)
    }

    pub(crate) const fn get(self) -> u64 {
        self.0
    }
}

// https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
// https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerHosting {
    #[cfg(not(target_family = "wasm"))]
    Threads,
    Cooperative,
}

impl WorkerHosting {
    // https://fetch.spec.whatwg.org/#synchronous-flag — cooperative hosting runs every worker on the one thread that also answers the host, so a synchronous network call would wait for the thread that must settle it.
    #[must_use]
    pub const fn allows_blocking_network(self) -> bool {
        #[cfg(target_family = "wasm")]
        {
            let _ = self;
            false
        }
        #[cfg(not(target_family = "wasm"))]
        {
            matches!(self, Self::Threads)
        }
    }
}

// https://fetch.spec.whatwg.org/#concept-request-traversable-for-user-prompts
#[derive(Clone, Copy)]
pub(crate) enum WorkerCreator {
    Document,
    Worker,
    ServiceWorker,
}

impl WorkerCreator {
    const fn has_user_prompts(self) -> bool {
        matches!(self, Self::Document)
    }
}

// https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm
#[derive(Clone)]
pub(crate) struct ServiceWorkerContext {
    pub(crate) worker: u64,
    pub(crate) scope: String,
}

// https://privacycg.github.io/saa-non-cookie-storage/#shared-worker
#[derive(Clone)]
pub(crate) struct CreatedWorker {
    pub(crate) id: WorkerId,
    pub(crate) parent: FrameId,
    pub(crate) url: Url,
    pub(crate) name: String,
    pub(crate) module: bool,
    // https://html.spec.whatwg.org/multipage/workers.html#dom-sharedworker
    pub(crate) shared: bool,
    // https://html.spec.whatwg.org/multipage/workers.html#dom-sharedworker
    pub(crate) credentials: net::cors::CredentialsMode,
    pub(crate) extended_lifetime: bool,
    // https://privacycg.github.io/saa-non-cookie-storage/#shared-worker
    pub(crate) same_site_cookies: net::SameSiteCookiePolicy,
    pub(crate) origin: url::Origin,
    // https://html.spec.whatwg.org/multipage/workers.html#dom-worker
    pub(crate) worker_origin: url::Origin,
    pub(crate) top_level: url::Origin,
    // https://github.com/privacycg/CHIPS#computing-the-cookie-partition-key
    pub(crate) partition_key: Option<String>,
    pub(crate) policy: PolicyContainer,
    pub(crate) sandbox: SandboxFlags,
    pub(crate) referrer_url: Url,
    pub(crate) local_script: Option<String>,
    pub(crate) creator: WorkerCreator,
    pub(crate) csp: CspEnforcement,
    // https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm
    pub(crate) service_worker: Option<ServiceWorkerContext>,
}

// https://w3c.github.io/webdriver-bidi/#webdriver-bidi-csp-is-bypassed
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CspEnforcement {
    Enforced,
    Bypassed,
}

#[derive(Clone, Copy)]
pub(crate) struct CreatedWorkerOptions {
    pub(crate) module: bool,
    // https://html.spec.whatwg.org/multipage/workers.html#dom-sharedworker
    pub(crate) shared: bool,
    pub(crate) credentials: net::cors::CredentialsMode,
    pub(crate) extended_lifetime: bool,
    pub(crate) same_site_cookies: net::SameSiteCookiePolicy,
}

impl CreatedWorkerOptions {
    pub(crate) const fn dedicated(module: bool, credentials: net::cors::CredentialsMode) -> Self {
        Self {
            module,
            shared: false,
            credentials,
            extended_lifetime: false,
            same_site_cookies: net::SameSiteCookiePolicy::All,
        }
    }
}

impl CreatedWorker {
    // https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm — a service worker has no creator document, so the browser starts it from its script URL alone.
    pub(crate) fn service_worker(
        id: WorkerId,
        worker: u64,
        url: &Url,
        scope: String,
        module: bool,
    ) -> Self {
        let origin = if matches!(url.scheme(), "data" | "blob") {
            url::Origin::new_opaque()
        } else {
            web_origin::from_url(url)
        };
        let policy = PolicyContainer {
            secure_context: secure_context::is_secure_environment(
                url,
                secure_context::CreatorContext::None,
            ),
            ..PolicyContainer::default()
        };
        Self {
            id,
            parent: FrameId::MAIN,
            url: url.clone(),
            name: String::new(),
            module,
            shared: false,
            // https://w3c.github.io/ServiceWorker/#update-algorithm — step 8.3
            credentials: net::cors::CredentialsMode::SameOrigin,
            extended_lifetime: false,
            same_site_cookies: net::SameSiteCookiePolicy::All,
            origin: origin.clone(),
            worker_origin: origin.clone(),
            top_level: origin.clone(),
            partition_key: net::site_for_origin(&origin).map(|site| site.to_string()),
            policy,
            sandbox: SandboxFlags::default(),
            referrer_url: url.clone(),
            local_script: None,
            creator: WorkerCreator::ServiceWorker,
            csp: CspEnforcement::Enforced,
            service_worker: Some(ServiceWorkerContext { worker, scope }),
        }
    }

    pub(crate) fn from_creator(
        world: &World,
        id: WorkerId,
        url: Url,
        name: String,
        options: CreatedWorkerOptions,
    ) -> Self {
        let doc = world.doc();
        // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model — a worker's origin is its creator's origin, including for data: script URLs.
        let worker_origin = doc.origin.clone();
        let local_script = (url.scheme() == "blob")
            .then(|| world.object_url_text(url.as_str()))
            .flatten();
        let top_level = doc.top_level.clone().unwrap_or_else(|| doc.origin.clone());
        let partition_key = net::site_for_origin(&top_level).map(|site| site.to_string());
        let creator = if matches!(world.kind, crate::js::world::GlobalKind::Document) {
            WorkerCreator::Document
        } else {
            WorkerCreator::Worker
        };
        Self {
            id,
            parent: world.frame(),
            url,
            name,
            module: options.module,
            shared: options.shared,
            credentials: options.credentials,
            extended_lifetime: options.extended_lifetime,
            same_site_cookies: options.same_site_cookies,
            origin: doc.origin.clone(),
            worker_origin,
            top_level,
            partition_key,
            policy: doc.policy.clone(),
            sandbox: doc.sandbox,
            referrer_url: doc.document_url.clone(),
            local_script,
            creator,
            csp: if doc.state.bypass_csp || world.shared().lock().tree.bypass_csp(world.frame()) {
                CspEnforcement::Bypassed
            } else {
                CspEnforcement::Enforced
            },
            service_worker: None,
        }
    }
}

// https://html.spec.whatwg.org/multipage/workers.html#dom-sharedworker
// https://storage.spec.whatwg.org/#obtain-a-storage-key-for-non-storage-purposes
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct SharedWorkerKey {
    pub(crate) origin: url::Origin,
    pub(crate) top_level_site: Option<String>,
    pub(crate) url: Url,
    pub(crate) name: String,
    // https://privacycg.github.io/saa-non-cookie-storage/#shared-worker
    pub(crate) same_site_cookies: net::SameSiteCookiePolicy,
}

impl SharedWorkerKey {
    pub(crate) fn new(
        origin: url::Origin,
        top_level_site: Option<String>,
        url: Url,
        name: String,
        same_site_cookies: net::SameSiteCookiePolicy,
    ) -> Self {
        Self {
            origin,
            top_level_site,
            url,
            name,
            same_site_cookies,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SharedWorkerOptions {
    pub(crate) module: bool,
    pub(crate) credentials: net::cors::CredentialsMode,
    pub(crate) extended_lifetime: bool,
    pub(crate) same_site_cookies: net::SameSiteCookiePolicy,
}

pub(crate) enum WorkerRequest {
    // https://html.spec.whatwg.org/multipage/workers.html#dom-sharedworker
    CreateShared {
        created: Box<CreatedWorker>,
        endpoint: u64,
    },
    // https://html.spec.whatwg.org/multipage/web-messaging.html#broadcasting-to-other-browsing-contexts
    BroadcastPost {
        origin: url::Origin,
        name: String,
        message: crate::messaging::SerializedMessage,
        channel: u64,
    },
    PostToParent {
        parent: FrameId,
        worker: WorkerId,
        message: crate::messaging::SerializedMessage,
    },
    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    LoadFailed {
        worker: WorkerId,
        parent: FrameId,
    },
    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    SharedLoadFailed {
        worker: WorkerId,
    },
    // https://w3c.github.io/webappsec-csp/#report-violation
    CspViolation {
        parent: FrameId,
        violations: Vec<net::csp::Violation>,
    },
    Error(Box<WorkerError>),
    // https://html.spec.whatwg.org/multipage/workers.html#run-a-worker
    Started {
        worker: WorkerId,
        owner: FrameId,
        url: Url,
        shared: bool,
    },
    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate
    ExecuteDone {
        id: u64,
        result: Result<crate::RemoteValue, TabError>,
    },
    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate
    JsWaiterSettled {
        id: u64,
    },
    // https://html.spec.whatwg.org/multipage/workers.html#run-a-worker
    Stopped {
        worker: WorkerId,
    },
    // https://w3c.github.io/ServiceWorker/#terminate-service-worker-algorithm
    ServiceWorkerStopped {
        worker: u64,
    },
}

// https://html.spec.whatwg.org/multipage/workers.html#run-a-worker
#[cfg(not(target_family = "wasm"))]
struct RunningRealm<'a> {
    directory: &'a WorkerDirectory,
    worker: WorkerId,
}

#[cfg(not(target_family = "wasm"))]
impl<'a> RunningRealm<'a> {
    fn start(directory: &'a WorkerDirectory, created: &CreatedWorker) -> Self {
        signal_worker_started(directory, created);
        Self {
            directory,
            worker: created.id,
        }
    }
}

#[cfg(not(target_family = "wasm"))]
impl Drop for RunningRealm<'_> {
    fn drop(&mut self) {
        signal_worker_stopped(self.directory, self.worker);
    }
}

// https://html.spec.whatwg.org/multipage/workers.html#run-a-worker
fn signal_worker_started(directory: &WorkerDirectory, created: &CreatedWorker) {
    directory
        .runtime
        .push_worker_request_waking(WorkerRequest::Started {
            worker: created.id,
            owner: created.parent,
            url: created.url.clone(),
            shared: created.shared,
        });
}

// https://html.spec.whatwg.org/multipage/workers.html#run-a-worker
fn signal_worker_stopped(directory: &WorkerDirectory, worker: WorkerId) {
    directory
        .runtime
        .push_worker_request_waking(WorkerRequest::Stopped { worker });
}

fn report_service_worker_script_loaded(
    created: &CreatedWorker,
    runtime: &FrameRuntime,
    loaded: bool,
) -> bool {
    let Some(service_worker) = &created.service_worker else {
        return false;
    };
    runtime
        .services
        .service_worker_script_loaded(service_worker.worker, loaded);
    true
}

pub(crate) struct WorkerError {
    pub(crate) worker: WorkerId,
    pub(crate) parent: FrameId,
    pub(crate) message: String,
    pub(crate) filename: String,
    pub(crate) lineno: u32,
    pub(crate) colno: u32,
}

impl WorkerError {
    fn from_js(worker: WorkerId, parent: FrameId, filename: &Url, error: &JsError) -> Self {
        Self {
            worker,
            parent,
            message: error.to_string(),
            filename: filename.to_string(),
            lineno: 0,
            colno: 0,
        }
    }
}

pub(crate) enum WorkerCommand {
    Post {
        message: crate::messaging::SerializedMessage,
    },
    PortMessage {
        endpoint: u64,
        message: crate::messaging::SerializedMessage,
    },
    PortClosed {
        endpoint: u64,
    },
    // https://html.spec.whatwg.org/multipage/workers.html#dom-sharedworkerglobalscope-onconnect
    Connect {
        endpoint: u64,
    },
    Broadcast {
        origin: String,
        name: String,
        message: crate::messaging::SerializedMessage,
        source: Option<u64>,
    },
    // https://fetch.spec.whatwg.org/#fetch-processresponse
    FetchDone {
        js_id: JsFetchId,
        outcome: Option<Box<DialOutcome>>,
    },
    NestedMessage {
        worker: u64,
        message: crate::messaging::SerializedMessage,
    },
    NestedError(Box<WorkerError>),
    NestedLoadFailure {
        worker: u64,
    },
    CspViolation {
        violations: Vec<net::csp::Violation>,
    },
    // https://websockets.spec.whatwg.org/#feedback-from-the-protocol
    WebSocketEvent {
        id: crate::protocol::WebSocketId,
        event: crate::protocol::WebSocketEvent,
    },
    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate
    Execute {
        id: u64,
        source: crate::protocol::ScriptSource,
        deadline: Option<Instant>,
    },
    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate
    AddJsWaiter {
        id: u64,
        source: crate::protocol::ScriptSource,
    },
    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate
    CancelJsWaiter {
        id: u64,
    },
    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    ScriptLoaded {
        outcome: Option<Box<DialOutcome>>,
    },
    // https://w3c.github.io/ServiceWorker/#extendableevent-interface
    ServiceWorkerEvent(Box<service_workers::ServiceWorkerEvent>),
    // https://developer.chrome.com/docs/extensions/reference/api — the browser hands a chrome.* event to the extension's worker global
    ExtensionEvent(Box<crate::ExtensionApiEvent>),
    // https://tc39.es/ecma262/#sec-math.random
    ReseedRandom {
        seed: u64,
    },
    Wake,
    Terminate,
}

struct BusyGuard {
    active: Arc<AtomicUsize>,
    wake: Arc<tokio::sync::Notify>,
}

impl BusyGuard {
    fn acquire(active: &Arc<AtomicUsize>, wake: &Arc<tokio::sync::Notify>) -> Self {
        active.fetch_add(1, Ordering::AcqRel);
        Self {
            active: Arc::clone(active),
            wake: Arc::clone(wake),
        }
    }
}

impl Drop for BusyGuard {
    fn drop(&mut self) {
        if self.active.fetch_sub(1, Ordering::AcqRel) == 1 {
            self.wake.notify_one();
        }
    }
}

struct PendingFetchGuard(Arc<AtomicUsize>);

impl PendingFetchGuard {
    fn acquire(counter: &Arc<AtomicUsize>) -> Self {
        counter.fetch_add(1, Ordering::AcqRel);
        Self(Arc::clone(counter))
    }
}

impl Drop for PendingFetchGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

struct QueuedCommand {
    command: WorkerCommand,
    guard: BusyGuard,
}

struct WorkerThreadState {
    // https://html.spec.whatwg.org/multipage/workers.html#terminate-a-worker
    terminate: Arc<AtomicBool>,
    active: Arc<AtomicUsize>,
    closed: Arc<AtomicBool>,
    pending_fetches: Arc<AtomicUsize>,
    next_deadline_nanos: Arc<AtomicU64>,
    wake: Arc<tokio::sync::Notify>,
}

impl WorkerThreadState {
    #[cfg(not(target_family = "wasm"))]
    fn clone_shared(&self) -> Self {
        Self {
            terminate: Arc::clone(&self.terminate),
            active: Arc::clone(&self.active),
            closed: Arc::clone(&self.closed),
            pending_fetches: Arc::clone(&self.pending_fetches),
            next_deadline_nanos: Arc::clone(&self.next_deadline_nanos),
            wake: Arc::clone(&self.wake),
        }
    }
}

pub(crate) struct WorkerDirectory {
    runtime: Arc<crate::js::SharedRuntime>,
    // https://tc39.es/ecma262/#sec-local-time-zone-adjustment
    time_zone: TimeZoneCell,
    hosting: WorkerHosting,
    workers: Mutex<BTreeMap<WorkerId, WorkerHandle>>,
    pending_inline: Mutex<VecDeque<InlineStart>>,
}

impl WorkerDirectory {
    pub(crate) fn new(
        runtime: Arc<crate::js::SharedRuntime>,
        time_zone: TimeZoneCell,
        hosting: WorkerHosting,
    ) -> Self {
        Self {
            runtime,
            time_zone,
            hosting,
            workers: Mutex::new(BTreeMap::new()),
            pending_inline: Mutex::new(VecDeque::new()),
        }
    }

    pub(crate) const fn hosting(&self) -> WorkerHosting {
        self.hosting
    }

    fn time_zone(&self) -> TimeZoneCell {
        Arc::clone(&self.time_zone)
    }

    fn workers(&self) -> MutexGuard<'_, BTreeMap<WorkerId, WorkerHandle>> {
        self.workers.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn pending_inline(&self) -> MutexGuard<'_, VecDeque<InlineStart>> {
        self.pending_inline
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn take_inline_starts(&self) -> Vec<InlineStart> {
        self.pending_inline().drain(..).collect()
    }

    pub(crate) fn has_pending_inline(&self) -> bool {
        !self.pending_inline().is_empty()
    }

    // https://bellard.org/quickjs/quickjs.html
    fn thread_runtime(self: &Arc<Self>, js_runtime: JsRuntimeHandle) -> FrameRuntime {
        FrameRuntime {
            common: Arc::clone(&self.runtime),
            engine_id: 0,
            emulation: Rc::default(),
            page_state: Rc::default(),
            js_runtime,
            documents: Rc::new(RefCell::new(crate::documents::DocumentStore::default())),
            registry: Rc::new(RefCell::new(crate::js::RealmRegistry::default())),
            pending_windows: std::rc::Weak::new(),
            pending_storage: Rc::new(RefCell::new(Vec::new())),
            turn_deadline: Rc::new(std::cell::Cell::new(None)),
            event_seq: Rc::new(std::cell::Cell::new(0)),
            worker_dir: Arc::clone(self),
            font_ctx: self.runtime.font_ctx.clone(),
            tab: Rc::new(std::cell::Cell::new(None)),
        }
    }

    fn report_spawn_failure(&self, created: &CreatedWorker) {
        if let Some(service_worker) = &created.service_worker {
            self.runtime
                .services
                .service_worker_script_loaded(service_worker.worker, false);
            return;
        }
        let request = if created.shared {
            WorkerRequest::SharedLoadFailed { worker: created.id }
        } else {
            WorkerRequest::LoadFailed {
                worker: created.id,
                parent: created.parent,
            }
        };
        self.runtime.push_worker_request_waking(request);
    }

    // https://html.spec.whatwg.org/multipage/workers.html#dom-worker
    // https://html.spec.whatwg.org/multipage/workers.html#dom-sharedworker
    pub(crate) fn spawn_worker(self: &Arc<Self>, created: CreatedWorker) -> WorkerId {
        // https://html.spec.whatwg.org/multipage/workers.html#dom-worker — UA cap matching Firefox dom.workers.maxPerDomain
        const MAX_WORKERS: usize = 512;
        let id = created.id;
        let (commands, received) = std::sync::mpsc::channel();
        let commands_tx = commands.clone();
        let state = WorkerThreadState {
            terminate: Arc::new(AtomicBool::new(false)),
            active: Arc::new(AtomicUsize::new(0)),
            closed: Arc::new(AtomicBool::new(false)),
            pending_fetches: Arc::new(AtomicUsize::new(0)),
            next_deadline_nanos: Arc::new(AtomicU64::new(NO_DEADLINE)),
            wake: Arc::clone(&self.runtime.wake),
        };
        let handle = WorkerHandle {
            origin: created.worker_origin.clone(),
            commands,
            terminate: Arc::clone(&state.terminate),
            active: Arc::clone(&state.active),
            closed: Arc::clone(&state.closed),
            pending_fetches: Arc::clone(&state.pending_fetches),
            next_deadline_nanos: Arc::clone(&state.next_deadline_nanos),
            wake: Arc::clone(&state.wake),
            closed_local: false,
        };
        {
            let mut workers = self.workers();
            workers.retain(|_, worker| !worker.is_closed());
            if workers.len() >= MAX_WORKERS {
                state.closed.store(true, Ordering::Release);
                self.report_spawn_failure(&created);
                return id;
            }
            workers.insert(id, handle);
        }

        let startup_guard = BusyGuard::acquire(&state.active, &state.wake);
        match self.hosting {
            // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
            #[cfg(not(target_family = "wasm"))]
            WorkerHosting::Threads => {
                let directory = Arc::clone(self);
                let thread_state = state.clone_shared();
                let failure = created.clone();
                let spawned = std::thread::Builder::new()
                    .name(format!("tinybrowser-worker-{}", id.get()))
                    .spawn(move || {
                        run_worker(
                            &created,
                            &directory,
                            commands_tx,
                            &received,
                            &thread_state,
                            startup_guard,
                        );
                    });
                if spawned.is_err() {
                    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
                    state.closed.store(true, Ordering::Release);
                    self.report_spawn_failure(&failure);
                }
            }
            // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model
            WorkerHosting::Cooperative => {
                self.pending_inline().push_back(InlineStart {
                    created,
                    commands: received,
                    commands_tx,
                    state,
                    startup_guard,
                });
            }
        }
        id
    }

    pub(crate) fn is_live(&self, id: WorkerId) -> bool {
        self.workers()
            .get(&id)
            .is_some_and(|worker| !worker.is_closed())
    }

    pub(crate) fn send(&self, id: WorkerId, command: WorkerCommand) -> bool {
        let mut workers = self.workers();
        let Some(worker) = workers.get_mut(&id) else {
            return false;
        };
        worker.send(command)
    }

    pub(crate) fn terminate(&self, id: WorkerId) {
        if let Some(worker) = self.workers().get_mut(&id) {
            worker.terminate();
        }
    }

    pub(crate) fn with_workers<R>(
        &self,
        f: impl FnOnce(&mut BTreeMap<WorkerId, WorkerHandle>) -> R,
    ) -> R {
        f(&mut self.workers())
    }

    pub(crate) fn terminate_all(&self) {
        let mut workers = self.workers();
        for worker in workers.values_mut() {
            worker.terminate();
        }
        workers.clear();
    }

    pub(crate) fn remove_closed(&self) {
        self.workers().retain(|_, worker| !worker.is_closed());
    }
}

pub(crate) struct WorkerHandle {
    origin: url::Origin,
    commands: Sender<QueuedCommand>,
    terminate: Arc<AtomicBool>,
    active: Arc<AtomicUsize>,
    closed: Arc<AtomicBool>,
    pending_fetches: Arc<AtomicUsize>,
    next_deadline_nanos: Arc<AtomicU64>,
    wake: Arc<tokio::sync::Notify>,
    closed_local: bool,
}

impl WorkerHandle {
    pub(crate) fn has_origin(&self, origin: &url::Origin) -> bool {
        self.origin == *origin
    }

    fn send(&mut self, command: WorkerCommand) -> bool {
        if self.is_closed() {
            return false;
        }
        let queued = QueuedCommand {
            command,
            guard: BusyGuard::acquire(&self.active, &self.wake),
        };
        self.commands.send(queued).is_ok()
    }

    // https://tc39.es/ecma262/#sec-math.random
    pub(crate) fn send_reseed_random(&mut self, seed: u64) {
        self.send(WorkerCommand::ReseedRandom { seed });
    }

    pub(crate) fn queue_broadcast(
        &mut self,
        origin: String,
        name: String,
        message: crate::messaging::SerializedMessage,
        source: Option<u64>,
    ) {
        self.send(WorkerCommand::Broadcast {
            origin,
            name,
            message,
            source,
        });
    }

    // https://websockets.spec.whatwg.org/#feedback-from-the-protocol
    pub(crate) fn queue_websocket_event(
        &mut self,
        id: crate::protocol::WebSocketId,
        event: crate::protocol::WebSocketEvent,
    ) {
        self.send(WorkerCommand::WebSocketEvent { id, event });
    }

    pub(crate) fn wake_due_timer(&mut self, now: Instant, epoch: Instant) -> bool {
        if self.is_closed() {
            return false;
        }
        if self.next_deadline(epoch).is_some_and(|when| when <= now)
            && self.next_deadline_nanos.swap(NO_DEADLINE, Ordering::AcqRel) != NO_DEADLINE
        {
            return self.send(WorkerCommand::Wake);
        }
        false
    }

    pub(crate) fn has_due_timer(&self, now: Instant, epoch: Instant) -> bool {
        !self.is_closed() && self.next_deadline(epoch).is_some_and(|when| when <= now)
    }

    pub(crate) fn is_active(&self) -> bool {
        !self.is_closed() && self.active.load(Ordering::Acquire) > 0
    }

    pub(crate) fn next_deadline(&self, epoch: Instant) -> Option<Instant> {
        if self.is_closed() {
            return None;
        }
        decode_deadline(self.next_deadline_nanos.load(Ordering::Acquire), epoch)
    }

    pub(crate) fn has_pending_dials(&self) -> bool {
        !self.is_closed() && self.pending_fetches.load(Ordering::Acquire) > 0
    }

    pub(crate) fn is_closed(&self) -> bool {
        self.closed_local || self.closed.load(Ordering::Acquire)
    }

    pub(crate) fn terminate(&mut self) {
        if self.closed_local {
            return;
        }
        self.closed_local = true;
        self.terminate.store(true, Ordering::Release);
        self.next_deadline_nanos
            .store(NO_DEADLINE, Ordering::Release);
        let queued = QueuedCommand {
            command: WorkerCommand::Terminate,
            guard: BusyGuard::acquire(&self.active, &self.wake),
        };
        let _ = self.commands.send(queued);
    }
}

impl Drop for WorkerHandle {
    fn drop(&mut self) {
        self.terminate();
    }
}

fn finish_worker_thread(
    directory: &WorkerDirectory,
    state: &WorkerThreadState,
    service_worker: Option<u64>,
) {
    state
        .next_deadline_nanos
        .store(NO_DEADLINE, Ordering::Release);
    state.closed.store(true, Ordering::Release);
    if let Some(worker) = service_worker {
        directory
            .runtime
            .push_worker_request_waking(WorkerRequest::ServiceWorkerStopped { worker });
    }
    directory.runtime.wake.notify_one();
}

// https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
pub(crate) struct InlineStart {
    created: CreatedWorker,
    commands: Receiver<QueuedCommand>,
    commands_tx: Sender<QueuedCommand>,
    state: WorkerThreadState,
    startup_guard: BusyGuard,
}

enum InlinePhase {
    Loading,
    Running(Box<Worker>),
    Finished,
}

// https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model
pub(crate) struct InlineWorker {
    directory: Arc<WorkerDirectory>,
    created: CreatedWorker,
    service_worker: Option<u64>,
    commands: Receiver<QueuedCommand>,
    commands_tx: Sender<QueuedCommand>,
    state: WorkerThreadState,
    runtime: FrameRuntime,
    js_runtime: SharedJsRuntime,
    phase: InlinePhase,
    startup: Option<BusyGuard>,
    deferred: VecDeque<WorkerCommand>,
    dial: Option<DialCancellation>,
    pending_script: Option<PendingFetchGuard>,
    deadline: Option<Instant>,
    started: bool,
    script_reported: bool,
}

impl InlineWorker {
    // https://tc39.es/ecma262/#sec-math.random
    pub(crate) fn reseed_random(&self, seed: u64) {
        self.js_runtime.reseed_random(seed);
    }

    pub(crate) fn new(directory: &Arc<WorkerDirectory>, start: InlineStart) -> Self {
        let js_runtime = SharedJsRuntime::new(directory.time_zone());
        let runtime = directory.thread_runtime(js_runtime.handle());
        let service_worker = start
            .created
            .service_worker
            .as_ref()
            .map(|service_worker| service_worker.worker);
        Self {
            directory: Arc::clone(directory),
            created: start.created,
            service_worker,
            commands: start.commands,
            commands_tx: start.commands_tx,
            state: start.state,
            runtime,
            js_runtime,
            phase: InlinePhase::Loading,
            startup: Some(start.startup_guard),
            deferred: VecDeque::new(),
            dial: None,
            pending_script: None,
            deadline: None,
            started: false,
            script_reported: false,
        }
    }

    pub(crate) const fn id(&self) -> WorkerId {
        self.created.id
    }

    pub(crate) fn is_finished(&self) -> bool {
        matches!(&self.phase, InlinePhase::Finished)
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — a worker task gets the same script deadline as a page task; the engine yields between tasks at the slice.
    pub(crate) fn step(&mut self, deadline: Instant) -> bool {
        if matches!(&self.phase, InlinePhase::Finished) {
            return false;
        }
        let _turn = self.runtime.open_turn(deadline);
        if matches!(&self.phase, InlinePhase::Loading) {
            self.drive_loading()
        } else {
            self.drive_running()
        }
    }

    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    pub(crate) fn has_ready_work(&self, now: Instant) -> bool {
        match &self.phase {
            InlinePhase::Finished => false,
            InlinePhase::Loading => {
                (self.dial.is_none() && self.deadline.is_none())
                    || self.state.active.load(Ordering::Acquire) > 0
            }
            InlinePhase::Running(worker) => {
                worker.script.is_some()
                    || !self.deferred.is_empty()
                    || !worker.tasks.is_empty()
                    || self.state.active.load(Ordering::Acquire) > 0
                    || worker.timers.next_deadline().is_some_and(|due| due <= now)
            }
        }
    }

    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        match &self.phase {
            InlinePhase::Finished => None,
            InlinePhase::Loading => self.deadline,
            InlinePhase::Running(worker) => worker.timers.next_deadline(),
        }
    }

    // https://html.spec.whatwg.org/multipage/workers.html#fetch-a-classic-worker-script
    fn drive_loading(&mut self) -> bool {
        if self.dial.is_none() && self.deadline.is_none() {
            match prepare_worker_script(&self.created) {
                InitialScript::Ready(loaded) => {
                    self.begin_running(loaded);
                    return true;
                }
                InitialScript::Dial(dial) => {
                    self.start_script_dial(*dial);
                    return true;
                }
            }
        }
        let mut ran = false;
        loop {
            match self.commands.try_recv() {
                Ok(QueuedCommand { command, guard }) => {
                    drop(guard);
                    ran = true;
                    match command {
                        WorkerCommand::Terminate => {
                            self.finish();
                            return true;
                        }
                        WorkerCommand::ScriptLoaded { outcome } => {
                            self.pending_script = None;
                            self.dial = None;
                            self.deadline = None;
                            let loaded = finish_dialed_script(
                                &self.created,
                                outcome.map(|outcome| *outcome),
                            );
                            self.begin_running(loaded);
                            return true;
                        }
                        command => self.deferred.push_back(command),
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.finish();
                    return true;
                }
            }
        }
        if self.deadline.is_some_and(|deadline| self.now() >= deadline) {
            // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
            self.cancel_script_dial();
            self.deadline = None;
            self.pending_script = None;
            self.report_script_failure();
            self.finish();
            return true;
        }
        self.store_deadline(self.deadline);
        ran
    }

    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    fn start_script_dial(&mut self, dial: DialRequest) {
        let commands = self.commands_tx.clone();
        let active = Arc::clone(&self.state.active);
        let wake = Arc::clone(&self.state.wake);
        let cancel = self.runtime.services.start_dial(
            dial,
            Box::new(move |outcome| {
                let queued = QueuedCommand {
                    command: WorkerCommand::ScriptLoaded {
                        outcome: outcome.ok().map(Box::new),
                    },
                    guard: BusyGuard::acquire(&active, &wake),
                };
                let _ = commands.send(queued);
            }),
        );
        self.dial = Some(cancel);
        self.pending_script = Some(PendingFetchGuard::acquire(&self.state.pending_fetches));
        self.deadline = Some(self.now() + Duration::from_secs(30));
        self.store_deadline(self.deadline);
        self.startup = None;
    }

    fn cancel_script_dial(&mut self) {
        if let Some(cancel) = self.dial.take() {
            cancel();
        }
    }

    fn report_script_failure(&self) {
        if !report_service_worker_script_loaded(&self.created, &self.runtime, false) {
            report_worker_load_failure(&self.created, &self.runtime);
        }
    }

    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    fn begin_running(&mut self, loaded: Result<LoadedScript, ()>) {
        let Ok(worker) = loaded.and_then(|loaded| {
            Worker::from_loaded(
                &self.created,
                loaded,
                &self.runtime,
                &self.js_runtime,
                self.commands_tx.clone(),
                &self.state,
            )
        }) else {
            self.report_script_failure();
            self.finish();
            return;
        };
        if self.created.service_worker.is_none() {
            signal_worker_started(&self.directory, &self.created);
            self.started = true;
        }
        self.phase = InlinePhase::Running(Box::new(worker));
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model
    fn drive_running(&mut self) -> bool {
        let (ran, deadline, finished) = {
            let InlinePhase::Running(worker) = &mut self.phase else {
                return false;
            };
            let mut ran = false;
            let mut finished = false;
            let command = if let Some(command) = self.deferred.pop_front() {
                Some(command)
            } else {
                match self.commands.try_recv() {
                    Ok(QueuedCommand { command, guard }) => {
                        drop(guard);
                        Some(command)
                    }
                    Err(TryRecvError::Empty) => None,
                    Err(TryRecvError::Disconnected) => {
                        finished = true;
                        None
                    }
                }
            };
            if let Some(command) = command {
                ran = true;
                if matches!(command, WorkerCommand::Terminate) {
                    finished = true;
                } else {
                    worker.apply_command(command);
                }
            }
            if !finished {
                if worker.drain_step() {
                    ran = true;
                }
                worker.settle_waiters();
                self.startup = None;
                finished = worker.is_closed() || self.state.terminate.load(Ordering::Acquire);
            }
            (ran, worker.timers.next_deadline(), finished)
        };
        if self.created.service_worker.is_some()
            && !self.script_reported
            && matches!(&self.phase, InlinePhase::Running(worker) if worker.script.is_none())
        {
            // https://w3c.github.io/ServiceWorker/#update-algorithm — step 8 — a script that fails to evaluate never reaches the install event.
            let loaded = matches!(&self.phase, InlinePhase::Running(worker) if !worker.is_closed())
                && !self.state.terminate.load(Ordering::Acquire);
            report_service_worker_script_loaded(&self.created, &self.runtime, loaded);
            self.script_reported = true;
        }
        if finished {
            self.finish();
            return true;
        }
        self.store_deadline(deadline);
        ran
    }

    // https://html.spec.whatwg.org/multipage/workers.html#terminate-a-worker
    fn finish(&mut self) {
        if matches!(&self.phase, InlinePhase::Finished) {
            return;
        }
        self.cancel_script_dial();
        self.pending_script = None;
        self.startup = None;
        self.phase = InlinePhase::Finished;
        if self.started {
            signal_worker_stopped(&self.directory, self.created.id);
            self.started = false;
        }
        finish_worker_thread(&self.directory, &self.state, self.service_worker);
    }

    fn now(&self) -> Instant {
        self.runtime.now()
    }

    fn store_deadline(&self, deadline: Option<Instant>) {
        self.state.next_deadline_nanos.store(
            encode_deadline(deadline, self.directory.runtime.animation_epoch),
            Ordering::Release,
        );
    }
}

impl Drop for InlineWorker {
    fn drop(&mut self) {
        self.finish();
    }
}

fn with_message_buffers<T>(
    world: &Rc<RefCell<World>>,
    message: &crate::messaging::SerializedMessage,
    operation: impl FnOnce() -> T,
) -> T {
    let previous = world
        .borrow()
        .install_message_shared_buffers(message.shared_buffers.clone());
    let result = operation();
    world.borrow().restore_message_shared_buffers(previous);
    result
}

struct LoadedScript {
    script: WorkerScript,
    url: Url,
    embedder_policy: Option<crate::protocol::CrossOriginEmbedderPolicy>,
    csp: net::csp::List,
}

enum InitialScript {
    Ready(Result<LoadedScript, ()>),
    Dial(Box<DialRequest>),
}

// https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
#[cfg(not(target_family = "wasm"))]
fn await_script_dial(
    created: &CreatedWorker,
    runtime: &FrameRuntime,
    dial: DialRequest,
    commands_tx: &Sender<QueuedCommand>,
    commands: &Receiver<QueuedCommand>,
    state: &WorkerThreadState,
    startup_guard: BusyGuard,
) -> Option<(Result<LoadedScript, ()>, Vec<WorkerCommand>, BusyGuard)> {
    if state.terminate.load(Ordering::Acquire) {
        return None;
    }
    let _pending = PendingFetchGuard::acquire(&state.pending_fetches);
    let tx = commands_tx.clone();
    let active = Arc::clone(&state.active);
    let wake = Arc::clone(&state.wake);
    let cancel = runtime.services.start_dial(
        dial,
        Box::new(move |outcome| {
            let queued = QueuedCommand {
                command: WorkerCommand::ScriptLoaded {
                    outcome: outcome.ok().map(Box::new),
                },
                guard: BusyGuard::acquire(&active, &wake),
            };
            let _ = tx.send(queued);
        }),
    );
    drop(startup_guard);
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut deferred = Vec::new();
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            cancel();
            return Some((
                Err(()),
                deferred,
                BusyGuard::acquire(&state.active, &state.wake),
            ));
        }
        match commands.recv_timeout(remaining) {
            Ok(QueuedCommand {
                command: WorkerCommand::Terminate,
                ..
            })
            | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                cancel();
                return None;
            }
            Ok(QueuedCommand {
                command: WorkerCommand::ScriptLoaded { outcome },
                guard,
            }) => {
                let loaded = finish_dialed_script(created, outcome.map(|outcome| *outcome));
                return Some((loaded, deferred, guard));
            }
            Ok(QueuedCommand { command, .. }) => deferred.push(command),
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                cancel();
                return Some((
                    Err(()),
                    deferred,
                    BusyGuard::acquire(&state.active, &state.wake),
                ));
            }
        }
    }
}

fn report_worker_load_failure(created: &CreatedWorker, runtime: &FrameRuntime) {
    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    let request = if created.shared {
        WorkerRequest::SharedLoadFailed { worker: created.id }
    } else {
        WorkerRequest::LoadFailed {
            worker: created.id,
            parent: created.parent,
        }
    };
    runtime.push_worker_request_waking(request);
}

#[cfg(not(target_family = "wasm"))]
fn run_worker(
    created: &CreatedWorker,
    directory: &Arc<WorkerDirectory>,
    commands_tx: Sender<QueuedCommand>,
    commands: &Receiver<QueuedCommand>,
    state: &WorkerThreadState,
    startup_guard: BusyGuard,
) {
    let js_runtime = SharedJsRuntime::new(directory.time_zone());
    let runtime = directory.thread_runtime(js_runtime.handle());
    let service_worker = created
        .service_worker
        .as_ref()
        .map(|service_worker| service_worker.worker);
    let (loaded, deferred, startup_guard) = match prepare_worker_script(created) {
        InitialScript::Ready(loaded) => (loaded, Vec::new(), startup_guard),
        InitialScript::Dial(dial) => {
            let Some(result) = await_script_dial(
                created,
                &runtime,
                *dial,
                &commands_tx,
                commands,
                state,
                startup_guard,
            ) else {
                finish_worker_thread(directory, state, service_worker);
                return;
            };
            result
        }
    };
    if state.terminate.load(Ordering::Acquire) {
        finish_worker_thread(directory, state, service_worker);
        return;
    }
    let Ok(loaded) = loaded else {
        if !report_service_worker_script_loaded(created, &runtime, false) {
            report_worker_load_failure(created, &runtime);
        }
        finish_worker_thread(directory, state, service_worker);
        return;
    };
    let Ok(mut worker) =
        Worker::from_loaded(created, loaded, &runtime, &js_runtime, commands_tx, state)
    else {
        if !report_service_worker_script_loaded(created, &runtime, false) {
            report_worker_load_failure(created, &runtime);
        }
        finish_worker_thread(directory, state, service_worker);
        return;
    };
    let realm = created
        .service_worker
        .is_none()
        .then(|| RunningRealm::start(directory, created));
    let epoch = runtime.common.animation_epoch;
    // https://html.spec.whatwg.org/multipage/workers.html#dom-worker
    worker.drain_until_idle(&state.terminate);
    if created.service_worker.is_some() {
        // https://w3c.github.io/ServiceWorker/#update-algorithm — step 8 — a script that fails to evaluate never reaches the install event.
        let loaded = !worker.is_closed() && !state.terminate.load(Ordering::Acquire);
        report_service_worker_script_loaded(created, &runtime, loaded);
    }
    worker.settle_waiters();
    for command in deferred {
        if worker.is_closed() || state.terminate.load(Ordering::Acquire) {
            break;
        }
        worker.apply_command(command);
        worker.drain_until_idle(&state.terminate);
        worker.settle_waiters();
    }
    if worker.is_closed() || state.terminate.load(Ordering::Acquire) {
        drop(realm);
        finish_worker_thread(directory, state, service_worker);
        return;
    }
    let next_deadline = worker.timers.next_deadline();
    state
        .next_deadline_nanos
        .store(encode_deadline(next_deadline, epoch), Ordering::Release);
    drop(startup_guard);
    run_worker_loop(&mut worker, &runtime, commands, state, next_deadline, epoch);
    drop(realm);
    finish_worker_thread(
        directory,
        state,
        created
            .service_worker
            .as_ref()
            .map(|service_worker| service_worker.worker),
    );
}

#[cfg(not(target_family = "wasm"))]
fn run_worker_loop(
    worker: &mut Worker,
    runtime: &FrameRuntime,
    commands: &Receiver<QueuedCommand>,
    state: &WorkerThreadState,
    mut next_deadline: Option<Instant>,
    epoch: Instant,
) {
    loop {
        let received = if !runtime.common.clock.is_manual()
            && let Some(deadline) = next_deadline
        {
            let wait = deadline.saturating_duration_since(runtime.common.now());
            match commands.recv_timeout(wait) {
                Ok(queued) => Ok(queued),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    let _guard = BusyGuard::acquire(&state.active, &state.wake);
                    worker.drain_until_idle(&state.terminate);
                    worker.settle_waiters();
                    if worker.is_closed() || state.terminate.load(Ordering::Acquire) {
                        return;
                    }
                    next_deadline = worker.timers.next_deadline();
                    state
                        .next_deadline_nanos
                        .store(encode_deadline(next_deadline, epoch), Ordering::Release);
                    continue;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
            }
        } else {
            commands.recv().map_err(|_| ())
        };
        let Ok(QueuedCommand {
            command,
            guard: _guard,
        }) = received
        else {
            return;
        };
        if matches!(command, WorkerCommand::Terminate) {
            return;
        }
        worker.apply_command(command);
        worker.drain_until_idle(&state.terminate);
        worker.settle_waiters();
        if worker.is_closed() || state.terminate.load(Ordering::Acquire) {
            return;
        }
        next_deadline = worker.timers.next_deadline();
        state
            .next_deadline_nanos
            .store(encode_deadline(next_deadline, epoch), Ordering::Release);
    }
}

enum WorkerTask {
    Message {
        message: crate::messaging::SerializedMessage,
    },
    // https://html.spec.whatwg.org/multipage/web-messaging.html#message-port-post-message-steps
    PortMessage {
        endpoint: u64,
        message: crate::messaging::SerializedMessage,
    },
    PortClosed {
        endpoint: u64,
    },
    // https://html.spec.whatwg.org/multipage/workers.html#shared-workers-and-the-sharedworkerglobalscope-interface
    Connect {
        endpoint: u64,
    },
    Broadcast {
        origin: String,
        name: String,
        message: crate::messaging::SerializedMessage,
        source: Option<u64>,
    },
    Timer(TimerId),
    // https://html.spec.whatwg.org/multipage/webappapis.html#notify-about-rejected-promises
    RejectionTasks,
    // https://websockets.spec.whatwg.org/#feedback-from-the-protocol
    WebSocketEvent {
        id: crate::protocol::WebSocketId,
        event: crate::protocol::WebSocketEvent,
    },
    // https://w3c.github.io/ServiceWorker/#extendableevent-interface
    ServiceWorker(Box<service_workers::ServiceWorkerEvent>),
    // https://developer.chrome.com/docs/extensions/reference/api — a chrome.* event runs as its own task in the worker's event loop
    Extension(Box<crate::ExtensionApiEvent>),
}

// https://html.spec.whatwg.org/multipage/workers.html#dom-worker
enum WorkerScript {
    Classic(String),
    Module,
}

struct Worker {
    id: WorkerId,
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — a service worker reports each extension event when its event loop dispatches it, keyed by the browser's worker id
    service_worker_id: Option<u64>,
    parent: FrameId,
    // https://html.spec.whatwg.org/multipage/workers.html#shared-workers-and-the-sharedworkerglobalscope-interface
    shared: bool,
    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    url: Url,
    world: Rc<RefCell<World>>,
    js: JsRealm,
    script: Option<WorkerScript>,
    tasks: crate::task_queue::TaskQueue<WorkerTask>,
    timers: TimerQueue<PageTimerId>,
    js_timers: HashMap<PageTimerId, TimerId>,
    commands: Sender<QueuedCommand>,
    active: Arc<AtomicUsize>,
    wake: Arc<tokio::sync::Notify>,
    pending_fetches: Arc<AtomicUsize>,
    fetches: HashMap<JsFetchId, (DialCancellation, PendingFetchGuard)>,
    // https://websockets.spec.whatwg.org/#concept-websocket-connection — terminating the worker closes the sockets it opened.
    websockets: Vec<crate::protocol::WebSocketId>,
    waiters: Vec<(u64, crate::protocol::ScriptSource)>,
    closed: bool,
}

fn initialize_worker_world(
    world: &Rc<RefCell<World>>,
    created: &CreatedWorker,
    own_embedder_policy: Option<crate::protocol::CrossOriginEmbedderPolicy>,
    response_csp: net::csp::List,
) {
    let world = world.borrow();
    let mut doc = world.doc_mut();
    // https://html.spec.whatwg.org/multipage/workers.html#dom-worker
    doc.origin = created.worker_origin.clone();
    doc.top_level = Some(created.top_level.clone());
    doc.policy = created.policy.clone();
    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    doc.state.bypass_csp = created.csp == CspEnforcement::Bypassed;
    doc.policy.csp = match created.csp {
        CspEnforcement::Enforced => response_csp,
        CspEnforcement::Bypassed => net::csp::List::empty(),
    };
    doc.state.worker_owner_csp = Some(created.policy.csp.clone());
    if let Some(compatible) = own_embedder_policy {
        doc.policy.cross_origin_embedder_policy = compatible;
    }
    // https://html.spec.whatwg.org/multipage/webappapis.html#concept-settings-object-cross-origin-isolated-capability
    doc.policy.cross_origin_isolated =
        doc.policy.cross_origin_isolated && doc.policy.cross_origin_embedder_policy.compatible();
    doc.sandbox = created.sandbox;
    doc.referrer_url = created.referrer_url.clone();
    doc.document_referrer = Some(created.referrer_url.clone());
    doc.same_site_cookie_policy = created.same_site_cookies;
    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    if created.module {
        doc.state.module_client_origin = Some(created.origin.clone());
        doc.state.module_credentials = Some(created.credentials);
    }
}

fn worker_task_sink(
    tasks: crate::task_queue::TaskQueue<WorkerTask>,
) -> crate::task_queue::TaskSink {
    crate::task_queue::TaskSink::new(move |source, task| match task {
        crate::task_queue::RealmTask::RejectionTasks(_) => {
            tasks.push(source, WorkerTask::RejectionTasks);
        }
        crate::task_queue::RealmTask::SelectionChanged(_)
        | crate::task_queue::RealmTask::ToggleEvent { .. }
        | crate::task_queue::RealmTask::DialogClose(_)
        | crate::task_queue::RealmTask::FilePickerCancel(_) => {}
    })
}

impl Worker {
    // https://html.spec.whatwg.org/multipage/workers.html#dom-worker
    fn from_loaded(
        created: &CreatedWorker,
        loaded: LoadedScript,
        runtime: &FrameRuntime,
        js_runtime: &SharedJsRuntime,
        commands: Sender<QueuedCommand>,
        state: &WorkerThreadState,
    ) -> Result<Self, ()> {
        let id = created.id;
        let LoadedScript {
            script,
            url: worker_url,
            embedder_policy: own_embedder_policy,
            csp: response_csp,
        } = loaded;
        let world = if let Some(service_worker) = &created.service_worker {
            World::new_service_worker(
                worker_url.clone(),
                FrameId::worker(id.get()),
                runtime,
                id,
                service_worker.clone(),
                created.module,
            )
        } else if created.shared {
            World::new_shared_worker(
                worker_url.clone(),
                FrameId::worker(id.get()),
                runtime,
                id,
                created.name.clone(),
                created.module,
            )
        } else {
            World::new_worker(
                worker_url.clone(),
                FrameId::worker(id.get()),
                created.parent,
                runtime,
                id,
                created.name.clone(),
                created.module,
            )
        };
        let world = Rc::new(RefCell::new(world));
        initialize_worker_world(&world, created, own_embedder_policy, response_csp);
        let tasks = crate::task_queue::TaskQueue::default();
        world
            .borrow_mut()
            .set_task_sink(worker_task_sink(tasks.clone()));
        let js = JsRealm::new_worker(
            &js_runtime.handle(),
            Rc::clone(&world),
            Arc::clone(&runtime.stop),
            Arc::clone(&state.terminate),
        )
        .map_err(|_| ())?;
        let service_worker_id = created
            .service_worker
            .as_ref()
            .map(|context| context.worker);
        Ok(Self {
            id,
            service_worker_id,
            parent: created.parent,
            shared: created.shared,
            url: worker_url,
            world,
            js,
            script: Some(script),
            tasks,
            timers: TimerQueue::default(),
            js_timers: HashMap::new(),
            commands,
            active: Arc::clone(&state.active),
            wake: Arc::clone(&state.wake),
            pending_fetches: Arc::clone(&state.pending_fetches),
            fetches: HashMap::new(),
            websockets: Vec::new(),
            waiters: Vec::new(),
            closed: false,
        })
    }

    fn now(&self) -> Instant {
        self.world.borrow().runtime.now()
    }

    // https://html.spec.whatwg.org/multipage/workers.html#dom-worker-postmessage
    fn deliver_message(
        &self,
        worker: WorkerId,
        message: &crate::messaging::SerializedMessage,
    ) -> Result<(), JsError> {
        with_message_buffers(&self.world, message, || {
            self.js
                .deliver_worker_event(worker.get(), &message.data, &message.ports)
        })
    }

    // https://html.spec.whatwg.org/multipage/workers.html#runtime-script-errors-in-workers
    fn deliver_error(&self, error: &WorkerError) -> Result<(), JsError> {
        self.js.deliver_worker_error(
            error.worker.get(),
            &error.message,
            &error.filename,
            error.lineno,
            error.colno,
        )
    }

    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    fn deliver_load_failure(&self, worker: WorkerId) -> Result<(), JsError> {
        self.js.deliver_worker_load_error(worker.get())
    }

    fn queue_message(&mut self, message: crate::messaging::SerializedMessage) {
        // https://html.spec.whatwg.org/multipage/workers.html#terminate-a-worker
        if !self.closed {
            self.tasks.push(
                crate::task_queue::TaskSource::PostedMessage,
                WorkerTask::Message { message },
            );
        }
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#message-port-post-message-steps
    fn queue_port_message(&mut self, endpoint: u64, message: crate::messaging::SerializedMessage) {
        if self.closed {
            self.forget_endpoints(&message.ports);
            return;
        }
        self.tasks.push(
            crate::task_queue::TaskSource::PostedMessage,
            WorkerTask::PortMessage { endpoint, message },
        );
    }

    fn queue_port_closed(&mut self, endpoint: u64) {
        if !self.closed {
            self.tasks.push(
                crate::task_queue::TaskSource::PostedMessage,
                WorkerTask::PortClosed { endpoint },
            );
        }
    }

    // https://html.spec.whatwg.org/multipage/workers.html#dom-sharedworkerglobalscope-onconnect
    fn queue_connect(&mut self, endpoint: u64) {
        if self.closed {
            self.forget_endpoints(&[endpoint]);
            return;
        }
        self.tasks.push(
            crate::task_queue::TaskSource::PostedMessage,
            WorkerTask::Connect { endpoint },
        );
    }

    fn queue_broadcast(
        &mut self,
        origin: String,
        name: String,
        message: crate::messaging::SerializedMessage,
        source: Option<u64>,
    ) {
        if !self.closed {
            self.tasks.push(
                crate::task_queue::TaskSource::PostedMessage,
                WorkerTask::Broadcast {
                    origin,
                    name,
                    message,
                    source,
                },
            );
        }
    }

    // https://websockets.spec.whatwg.org/#feedback-from-the-protocol
    fn queue_websocket_event(
        &mut self,
        id: crate::protocol::WebSocketId,
        event: crate::protocol::WebSocketEvent,
    ) {
        if !self.closed {
            self.tasks.push(
                crate::task_queue::TaskSource::WebSocket,
                WorkerTask::WebSocketEvent { id, event },
            );
        }
    }

    fn forget_endpoints(&self, endpoints: &[u64]) {
        if endpoints.is_empty() {
            return;
        }
        self.world
            .borrow()
            .shared()
            .lock()
            .forget_endpoints(endpoints);
    }

    #[cfg(not(target_family = "wasm"))]
    fn drain_until_idle(&mut self, terminate: &Arc<AtomicBool>) -> bool {
        let mut ran = false;
        while !terminate.load(Ordering::Acquire) {
            if !self.drain_step() {
                break;
            }
            ran = true;
        }
        ran
    }

    fn apply_command(&mut self, command: WorkerCommand) {
        match command {
            WorkerCommand::Post { message } => self.queue_message(message),
            WorkerCommand::PortMessage { endpoint, message } => {
                self.queue_port_message(endpoint, message);
            }
            WorkerCommand::PortClosed { endpoint } => self.queue_port_closed(endpoint),
            WorkerCommand::Connect { endpoint } => self.queue_connect(endpoint),
            WorkerCommand::Broadcast {
                origin,
                name,
                message,
                source,
            } => self.queue_broadcast(origin, name, message, source),
            WorkerCommand::FetchDone { js_id, outcome } => {
                self.finish_fetch(js_id, outcome.map(|outcome| *outcome));
            }
            WorkerCommand::NestedMessage { worker, message } => {
                let _ = self.deliver_message(WorkerId::new(worker), &message);
            }
            WorkerCommand::NestedError(error) => {
                let _ = self.deliver_error(&error);
            }
            WorkerCommand::CspViolation { violations } => {
                self.world.borrow().runtime.push_worker_request_waking(
                    WorkerRequest::CspViolation {
                        parent: self.parent,
                        violations,
                    },
                );
            }
            WorkerCommand::WebSocketEvent { id, event } => self.queue_websocket_event(id, event),
            WorkerCommand::NestedLoadFailure { worker } => {
                let _ = self.deliver_load_failure(WorkerId::new(worker));
            }
            WorkerCommand::Execute {
                id,
                source,
                deadline,
            } => {
                let result = self.execute_remote(source.as_ref(), deadline);
                self.world
                    .borrow()
                    .runtime
                    .push_worker_request_waking(WorkerRequest::ExecuteDone { id, result });
            }
            WorkerCommand::AddJsWaiter { id, source } => {
                self.waiters.push((id, source));
            }
            WorkerCommand::CancelJsWaiter { id } => {
                self.waiters.retain(|(waiter, _)| *waiter != id);
            }
            WorkerCommand::ServiceWorkerEvent(event) => {
                if !self.closed {
                    self.tasks.push(
                        crate::task_queue::TaskSource::DomManipulation,
                        WorkerTask::ServiceWorker(event),
                    );
                }
            }
            WorkerCommand::ExtensionEvent(event) => {
                if !self.closed {
                    self.tasks.push(
                        crate::task_queue::TaskSource::DomManipulation,
                        WorkerTask::Extension(event),
                    );
                }
            }
            WorkerCommand::ReseedRandom { seed } => {
                self.world.borrow().runtime.js_runtime.reseed_random(seed);
            }
            WorkerCommand::ScriptLoaded { .. } | WorkerCommand::Wake | WorkerCommand::Terminate => {
            }
        }
    }

    fn run_script(&mut self, script: WorkerScript) -> bool {
        {
            let _turn = self.js.enter_turn();
            match script {
                // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
                // https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm — step 18: an uncaught exception during top-level service worker script evaluation fails registration instead of leaving a broken worker installed.
                WorkerScript::Classic(source) => {
                    match self.js.eval_worker_script(&source, self.url.as_str()) {
                        Err(WorkerScriptError::Runtime) if self.service_worker_id.is_some() => {
                            self.adopt_js_work();
                            self.closed = true;
                            return false;
                        }
                        Ok(()) | Err(WorkerScriptError::Runtime) => {}
                        Err(WorkerScriptError::Parse) => {
                            self.report_load_failure();
                            self.closed = true;
                            return false;
                        }
                        // https://html.spec.whatwg.org/multipage/workers.html#terminate-a-worker
                        Err(WorkerScriptError::Interrupted) => {
                            self.closed = true;
                            return false;
                        }
                    }
                }
                // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
                // https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm — step 18
                WorkerScript::Module => match self.js.eval_worker_module(self.url.as_str()) {
                    Err(WorkerScriptError::Runtime) if self.service_worker_id.is_some() => {
                        self.adopt_js_work();
                        self.closed = true;
                        return false;
                    }
                    Ok(()) | Err(WorkerScriptError::Runtime) => {}
                    Err(WorkerScriptError::Parse) => {
                        // https://w3c.github.io/webappsec-csp/#report-violation
                        self.adopt_js_work();
                        self.report_load_failure();
                        self.closed = true;
                        return false;
                    }
                    Err(WorkerScriptError::Interrupted) => {
                        self.adopt_js_work();
                        self.closed = true;
                        return false;
                    }
                },
            }
        }
        // https://w3c.github.io/webappsec-csp/#report-violation
        self.adopt_js_work();
        !self.closed
    }

    fn drain_step(&mut self) -> bool {
        if self.world.borrow().worker_close_requested.get() {
            self.close();
        }
        if self.closed {
            return false;
        }
        if let Some(script) = self.script.take() {
            return self.run_script(script);
        }
        self.adopt_js_work();
        let now = self.now();
        while let Some(id) = self.timers.take_due(now) {
            self.tasks
                .push(crate::task_queue::TaskSource::Timer, WorkerTask::Timer(id));
        }
        let Some(task) = self.tasks.pop_front() else {
            return false;
        };
        let _turn = self.js.enter_turn();
        match task {
            WorkerTask::Message { message } => {
                let delivered = with_message_buffers(&self.world, &message, || {
                    self.js
                        .deliver_worker_message(&message.data, &message.ports)
                });
                if let Err(error) = delivered {
                    // https://html.spec.whatwg.org/multipage/web-messaging.html#transfer-receiving-steps
                    self.forget_endpoints(&message.ports);
                    self.report_error(&error);
                }
            }
            WorkerTask::PortMessage { endpoint, message } => {
                self.deliver_port_message(endpoint, message);
            }
            WorkerTask::PortClosed { endpoint } => self.deliver_port_close(endpoint),
            WorkerTask::Connect { endpoint } => {
                if let Err(error) = self.js.deliver_shared_connect(endpoint) {
                    self.forget_endpoints(&[endpoint]);
                    self.report_error(&error);
                }
            }
            WorkerTask::Broadcast {
                origin,
                name,
                message,
                source,
            } => {
                let delivered = with_message_buffers(&self.world, &message, || {
                    self.js
                        .deliver_broadcast_message(&origin, &name, &message.data, source)
                });
                if let Err(error) = delivered {
                    self.report_error(&error);
                }
            }
            WorkerTask::Timer(id) => {
                if let Some(js_id) = self.timers.remove(id) {
                    self.js_timers.remove(&js_id);
                    if let Err(error) = self.js.fire_timer(js_id) {
                        self.report_error(&error);
                    }
                }
            }
            WorkerTask::RejectionTasks => {
                self.js.fire_rejection_tasks();
            }
            WorkerTask::WebSocketEvent { id, event } => {
                if let Err(error) = self.js.fire_websocket_event(id, &event) {
                    self.report_error(&error);
                }
            }
            WorkerTask::ServiceWorker(event) => {
                if let Err(error) = self.js.deliver_service_worker_event(&event) {
                    self.report_error(&error);
                }
            }
            WorkerTask::Extension(event) => {
                if let Some(worker) = self.service_worker_id {
                    self.world
                        .borrow()
                        .runtime
                        .services
                        .service_worker_extension_dispatched(worker);
                }
                if let Err(error) = self.js.deliver_extension_event(&event) {
                    self.report_error(&error);
                }
            }
        }
        !self.closed
    }

    const fn is_closed(&self) -> bool {
        self.closed
    }

    // https://html.spec.whatwg.org/multipage/workers.html#close-a-worker
    fn close(&mut self) {
        self.closed = true;
        // https://websockets.spec.whatwg.org/#close-the-websocket
        for id in std::mem::take(&mut self.websockets) {
            self.world.borrow().runtime.services.websocket_cancel(id);
        }
        self.timers.clear();
        self.js_timers.clear();
        // https://fetch.spec.whatwg.org/#keepalive-flag
        self.start_queued_keepalive_fetches();
        self.discard_queued_tasks();
    }

    // https://websockets.spec.whatwg.org/#feedback-from-the-protocol
    fn queue_websocket_failure(&mut self, id: crate::protocol::WebSocketId) {
        self.queue_websocket_event(id, crate::protocol::WebSocketEvent::Fail);
        self.queue_websocket_event(
            id,
            crate::protocol::WebSocketEvent::Close {
                code: 1006,
                reason: String::new(),
                clean: false,
            },
        );
    }

    fn start_queued_keepalive_fetches(&mut self) {
        let pending = {
            let world = self.world.borrow();
            world.take_queued_keepalive_fetches()
        };
        for request in pending {
            self.apply_realm_request(request);
        }
    }

    fn discard_queued_tasks(&mut self) {
        while let Some(task) = self.tasks.pop_front() {
            match task {
                WorkerTask::Message { message } | WorkerTask::PortMessage { message, .. } => {
                    self.forget_endpoints(&message.ports);
                }
                WorkerTask::Connect { endpoint } => self.forget_endpoints(&[endpoint]),
                WorkerTask::PortClosed { .. }
                | WorkerTask::Broadcast { .. }
                | WorkerTask::ServiceWorker(_)
                | WorkerTask::Extension(_)
                | WorkerTask::Timer(_)
                | WorkerTask::RejectionTasks
                | WorkerTask::WebSocketEvent { .. } => {}
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#message-port-post-message-steps
    fn deliver_port_message(
        &mut self,
        endpoint: u64,
        message: crate::messaging::SerializedMessage,
    ) {
        let frame = self.world.borrow().frame();
        let shared = self.world.borrow().shared();
        let Some(message) = shared.take_port_message_unless_owned(endpoint, frame, message) else {
            return;
        };
        let delivered = with_message_buffers(&self.world, &message, || {
            self.js
                .deliver_port_message(endpoint, &message.data, &message.ports)
        });
        match delivered {
            Ok(true) => {}
            // https://html.spec.whatwg.org/multipage/web-messaging.html#message-port-post-message-steps
            Ok(false) => {
                if let Err(error) = self.js.deliver_port_message_error(endpoint) {
                    self.report_error(&error);
                }
            }
            Err(error) => {
                self.forget_endpoints(&message.ports);
                self.report_error(&error);
            }
        }
    }

    fn deliver_port_close(&mut self, endpoint: u64) {
        let frame = self.world.borrow().frame();
        let shared = self.world.borrow().shared();
        if !shared.take_port_close_unless_owned(endpoint, frame) {
            return;
        }
        if let Err(error) = self.js.deliver_port_close(endpoint) {
            self.report_error(&error);
        }
    }

    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate
    fn execute_remote(
        &mut self,
        source: crate::ScriptSource<&str>,
        deadline: Option<Instant>,
    ) -> Result<crate::RemoteValue, TabError> {
        let value = self
            .js
            .eval_value_deadline(source, deadline)
            .map_err(TabError::from);
        self.adopt_js_work();
        value.and_then(remote_value)
    }

    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate
    fn settle_waiters(&mut self) {
        if self.waiters.is_empty() {
            return;
        }
        let waiters = std::mem::take(&mut self.waiters);
        let mut pending = Vec::with_capacity(waiters.len());
        for (id, source) in waiters {
            let settled = matches!(
                self.js.eval_value_deadline(source.as_ref(), None),
                Ok(ScriptValue::Bool(true))
            );
            if settled {
                self.world
                    .borrow()
                    .runtime
                    .push_worker_request_waking(WorkerRequest::JsWaiterSettled { id });
            } else {
                pending.push((id, source));
            }
        }
        self.waiters = pending;
    }

    fn report_error(&mut self, error: &JsError) {
        // https://html.spec.whatwg.org/multipage/workers.html#runtime-script-errors-2
        if self.shared {
            return;
        }
        let error = WorkerError::from_js(self.id, self.parent, &self.url, error);
        self.world
            .borrow()
            .runtime
            .push_worker_request_waking(WorkerRequest::Error(Box::new(error)));
    }

    fn report_load_failure(&self) {
        let request = if self.shared {
            WorkerRequest::SharedLoadFailed { worker: self.id }
        } else {
            WorkerRequest::LoadFailed {
                worker: self.id,
                parent: self.parent,
            }
        };
        self.world
            .borrow()
            .runtime
            .push_worker_request_waking(request);
    }

    fn adopt_js_work(&mut self) {
        loop {
            let Some(request) = self.world.borrow().pop_outbox() else {
                break;
            };
            self.apply_realm_request(request);
        }
    }

    fn apply_realm_request(&mut self, request: RealmRequest) {
        match request {
            RealmRequest::Timer(timeout) => {
                let now = self.now();
                let id = self.timers.schedule(now, timeout.delay, timeout.js_id);
                self.js_timers.insert(timeout.js_id, id);
            }
            RealmRequest::ClearTimer(timeout) => {
                if let Some(id) = self.js_timers.remove(&timeout.js_id) {
                    self.timers.remove(id);
                }
            }
            RealmRequest::Fetch(fetch) => self.start_fetch(*fetch),
            RealmRequest::AbortFetch(request) => {
                if let Some((cancel, _pending)) = self.fetches.remove(&request.js_id) {
                    cancel();
                }
            }
            // https://websockets.spec.whatwg.org/#the-websocket-interface
            RealmRequest::WebSocketOpen(request) => {
                let id = request.id;
                if self.world.borrow().runtime.services.websocket_open(request) {
                    self.websockets.push(id);
                } else {
                    self.queue_websocket_failure(id);
                }
            }
            RealmRequest::WebSocketFail { id, .. } => self.queue_websocket_failure(id),
            RealmRequest::WebSocketSend { id, payload } => {
                let _sent = self
                    .world
                    .borrow()
                    .runtime
                    .services
                    .websocket_send(id, payload);
            }
            RealmRequest::WebSocketClose { id, code, reason } => {
                self.world
                    .borrow()
                    .runtime
                    .services
                    .websocket_close(id, code, &reason);
            }
            RealmRequest::WebSocketCancel(id) => {
                self.websockets.retain(|existing| *existing != id);
                self.world.borrow().runtime.services.websocket_cancel(id);
            }
            RealmRequest::CspViolation(_, violations) => {
                // https://w3c.github.io/webappsec-csp/#report-violation
                self.world.borrow().runtime.push_worker_request_waking(
                    WorkerRequest::CspViolation {
                        parent: self.parent,
                        violations,
                    },
                );
            }
            RealmRequest::Script { .. }
            | RealmRequest::DynamicImport(_)
            | RealmRequest::HistoryPush { .. }
            | RealmRequest::HistoryTraverse { .. }
            | RealmRequest::FragmentNavigation { .. }
            | RealmRequest::CookieChanges
            | RealmRequest::WorkerBlocked(_, _)
            | RealmRequest::DeclarativeRefresh(_)
            | RealmRequest::StopLoading
            | RealmRequest::Binding { .. }
            | RealmRequest::Console { .. }
            | RealmRequest::ExceptionThrown { .. }
            | RealmRequest::Browser(_)
            | RealmRequest::DocumentOpened(_) => {}
        }
    }

    // https://fetch.spec.whatwg.org/#fetch-processresponse
    fn start_fetch(&mut self, fetch: JsFetchRequest) {
        let js_id = fetch.js_id;
        if self.pending_fetches.load(Ordering::Acquire) >= MAX_PENDING_FETCHES {
            self.fail_fetch(js_id);
            return;
        }
        let Ok(mut url) = Url::parse(&fetch.url) else {
            self.fail_fetch(js_id);
            return;
        };
        let (
            origin,
            referrer_url,
            referrer_policy,
            cookie_policy,
            partition_key,
            gate,
            upgrades_insecure,
        ) = {
            let world = self.world.borrow();
            let partition_key = world.partition_key();
            let doc = world.doc();
            (
                doc.origin.clone(),
                doc.referrer_url.clone(),
                doc.policy.referrer_policy,
                doc.same_site_cookie_policy,
                partition_key,
                crate::RedirectGate::new(
                    doc.policy.csp.clone(),
                    &doc.origin,
                    net::csp::Destination::Connect,
                ),
                doc.policy.csp.upgrades_insecure_requests(),
            )
        };
        // https://www.w3.org/TR/upgrade-insecure-requests/#upgrade-request
        if upgrades_insecure && url.scheme() == "http" && url.set_scheme("https").is_err() {
            self.fail_fetch(js_id);
            return;
        }
        let mut dial = DialRequest::new(RequestPolicy::Fetch(fetch.options.cors), &url, &origin);
        // https://fetch.spec.whatwg.org/#concept-request-traversable-for-user-prompts
        dial.user_prompts = false;
        dial.cookie_policy = cookie_policy;
        dial.partition_key = partition_key;
        dial.method = fetch.method;
        dial.body = fetch.body;
        dial.content_type = fetch.content_type;
        dial.headers = fetch.headers;
        dial.referrer = match fetch.options.referrer {
            ReferrerRequest::Client { .. } => ReferrerRequest::Client { url: referrer_url },
            referrer => referrer,
        };
        dial.referrer_policy = fetch
            .options
            .referrer_policy
            .or(referrer_policy)
            .unwrap_or_default();
        dial.initiator_type = fetch.options.initiator_type;
        dial.keepalive = fetch.options.keepalive;
        dial.body_len = fetch.options.has_body.then_some(fetch.options.body_len);
        dial.integrity = fetch.options.integrity;
        dial.cache = fetch.options.cache;
        dial.delivery = fetch.options.delivery;
        dial.csp = Some(Box::new(gate));
        let commands = self.commands.clone();
        let active = Arc::clone(&self.active);
        let wake = Arc::clone(&self.wake);
        let pending = PendingFetchGuard::acquire(&self.pending_fetches);
        let cancel = self.world.borrow().runtime.services.start_dial(
            dial,
            Box::new(move |outcome| {
                // https://fetch.spec.whatwg.org/#concept-network-error
                let queued = QueuedCommand {
                    command: WorkerCommand::FetchDone {
                        js_id,
                        outcome: outcome.ok().map(Box::new),
                    },
                    guard: BusyGuard::acquire(&active, &wake),
                };
                let _ = commands.send(queued);
            }),
        );
        self.fetches.insert(js_id, (cancel, pending));
    }

    fn finish_fetch(&mut self, js_id: JsFetchId, outcome: Option<DialOutcome>) {
        self.fetches.remove(&js_id);
        if self.closed {
            return;
        }
        let _turn = self.js.enter_turn();
        // https://cookiestore.spec.whatwg.org/#process-cookie-changes
        let cookies_stored = outcome
            .as_ref()
            .is_some_and(|outcome| outcome.cookies_stored);
        if let Err(error) = self.js.finish_js_fetch(js_id, outcome) {
            self.report_error(&error);
        }
        if cookies_stored {
            self.world.borrow().notify_cookie_changes();
        }
        self.adopt_js_work();
    }

    fn fail_fetch(&mut self, js_id: JsFetchId) {
        if let Err(error) = self.js.finish_js_fetch(js_id, None) {
            self.report_error(&error);
        }
    }
}

// https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
fn prepare_worker_script(created: &CreatedWorker) -> InitialScript {
    if created.module {
        if created.url.scheme() == "data" || created.url.scheme() == "blob" {
            // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
            return InitialScript::Ready(Ok(LoadedScript {
                script: WorkerScript::Module,
                url: created.url.clone(),
                embedder_policy: None,
                csp: created.policy.csp.clone(),
            }));
        }
        if !matches!(
            created.url.scheme(),
            "http" | "https" | web_origin::EXTENSION_SCHEME
        ) {
            return InitialScript::Ready(Err(()));
        }
        return InitialScript::Dial(Box::new(script_dial_request(
            created,
            RequestPolicy::ModuleWorkerScript {
                credentials: created.credentials,
            },
        )));
    }
    if created.url.scheme() == "data" {
        let Some((_, body)) = crate::engine::decode_data_url_bounded(created.url.as_str()) else {
            return InitialScript::Ready(Err(()));
        };
        // https://infra.spec.whatwg.org/#utf-8-decode
        return InitialScript::Ready(Ok(LoadedScript {
            script: WorkerScript::Classic(String::from_utf8_lossy(&body).into_owned()),
            url: created.url.clone(),
            embedder_policy: None,
            csp: created.policy.csp.clone(),
        }));
    }
    if created.url.scheme() == "blob" {
        // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-a-classic-worker-script
        return match &created.local_script {
            Some(source) => InitialScript::Ready(Ok(LoadedScript {
                script: WorkerScript::Classic(source.clone()),
                url: created.url.clone(),
                embedder_policy: None,
                csp: created.policy.csp.clone(),
            })),
            None => InitialScript::Ready(Err(())),
        };
    }
    if !matches!(
        created.url.scheme(),
        "http" | "https" | web_origin::EXTENSION_SCHEME
    ) {
        return InitialScript::Ready(Err(()));
    }
    InitialScript::Dial(Box::new(script_dial_request(
        created,
        RequestPolicy::WorkerScript,
    )))
}

fn script_dial_request(created: &CreatedWorker, policy: RequestPolicy) -> DialRequest {
    let mut dial = DialRequest::new(policy, &created.url, &created.origin);
    // https://fetch.spec.whatwg.org/#concept-request-traversable-for-user-prompts
    dial.user_prompts = created.creator.has_user_prompts();
    dial.referrer = ReferrerRequest::Client {
        url: created.referrer_url.clone(),
    };
    dial.referrer_policy = created.policy.referrer_policy.unwrap_or_default();
    dial.cookie_policy = created.same_site_cookies;
    dial.partition_key.clone_from(&created.partition_key);
    dial.timeout = net::RequestTimeout::At(Duration::from_secs(30));
    dial
}

// https://html.spec.whatwg.org/multipage/workers.html#fetch-a-classic-worker-script
fn finish_dialed_script(
    created: &CreatedWorker,
    outcome: Option<DialOutcome>,
) -> Result<LoadedScript, ()> {
    let outcome = outcome.ok_or(())?;
    if !(200..300).contains(&outcome.status) {
        return Err(());
    }
    if created.module {
        return Ok(LoadedScript {
            script: WorkerScript::Module,
            url: outcome.final_url,
            embedder_policy: Some(crate::protocol::cross_origin_embedder_policy(
                &outcome.headers,
            )),
            csp: response_csp(&outcome.headers),
        });
    }
    // https://html.spec.whatwg.org/multipage/workers.html#fetch-a-classic-worker-script
    if web_origin::from_url(&outcome.final_url) != created.origin {
        return Err(());
    }
    if let Some(content_type) = &outcome.content_type
        && !crate::sniff::extract_mime_type(content_type).is_some_and(|mime| mime.is_javascript())
    {
        return Err(());
    }
    match outcome.body {
        crate::protocol::ResponseBody::Bytes(body) => Ok(LoadedScript {
            // https://infra.spec.whatwg.org/#utf-8-decode
            script: WorkerScript::Classic(String::from_utf8_lossy(&body).into_owned()),
            url: outcome.final_url,
            embedder_policy: Some(crate::protocol::cross_origin_embedder_policy(
                &outcome.headers,
            )),
            csp: response_csp(&outcome.headers),
        }),
        crate::protocol::ResponseBody::Streamed(_) | crate::protocol::ResponseBody::Undecodable => {
            Err(())
        }
    }
}

// https://html.spec.whatwg.org/multipage/browsers.html#initialize-a-policy-container-from-a-fetch-response
fn response_csp(headers: &[(String, String)]) -> net::csp::List {
    net::csp::List::from_headers(net::csp::CspHeaders {
        enforce: net::combined_header_in(headers, "content-security-policy").as_deref(),
        report_only: net::combined_header_in(headers, "content-security-policy-report-only")
            .as_deref(),
    })
}

// https://w3c.github.io/webdriver-bidi/#type-script-RemoteValue
fn remote_value(value: ScriptValue) -> Result<crate::RemoteValue, TabError> {
    Ok(match value {
        ScriptValue::Undefined => crate::RemoteValue::Undefined,
        ScriptValue::Null => crate::RemoteValue::Null,
        ScriptValue::Bool(flag) => crate::RemoteValue::Bool(flag),
        ScriptValue::Number(number) => crate::RemoteValue::Number(number),
        ScriptValue::String(text) => crate::RemoteValue::String(text),
        ScriptValue::List(items) => crate::RemoteValue::List(
            items
                .into_iter()
                .map(remote_value)
                .collect::<Result<_, _>>()?,
        ),
        ScriptValue::Map(entries) => crate::RemoteValue::Map(
            entries
                .into_iter()
                .map(|(key, item)| remote_value(item).map(|item| (key, item)))
                .collect::<Result<_, _>>()?,
        ),
        ScriptValue::Node(_) => {
            return Err(TabError::Script(ScriptFailure::Engine {
                message: "a worker global has no nodes".into(),
            }));
        }
    })
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use tokio::sync::Notify;
    use url::Url;

    use super::{
        BusyGuard, CreatedWorker, NO_DEADLINE, WorkerDirectory, WorkerId, decode_deadline,
        encode_deadline,
    };
    use crate::js::{SharedJsRuntime, SharedRuntime, Stop};
    use crate::protocol::{BrowserServices, FrameId, PolicyContainer, SandboxFlags};
    use crate::test_services::NullServices;
    use test_support::wait_until;

    #[test]
    fn deadline_encoding_round_trips_and_reserves_sentinel() {
        let epoch = Instant::now();
        assert_eq!(encode_deadline(None, epoch), NO_DEADLINE);
        assert_eq!(decode_deadline(NO_DEADLINE, epoch), None);

        let target = epoch + Duration::from_millis(250);
        let raw = encode_deadline(Some(target), epoch);
        assert_ne!(raw, NO_DEADLINE);
        assert_eq!(decode_deadline(raw, epoch), Some(target));
    }

    #[test]
    fn busy_guard_balances_active_count_on_drop() {
        let active = Arc::new(AtomicUsize::new(0));
        let wake = Arc::new(Notify::new());
        {
            let first = BusyGuard::acquire(&active, &wake);
            assert_eq!(active.load(Ordering::Acquire), 1);
            {
                let _second = BusyGuard::acquire(&active, &wake);
                assert_eq!(active.load(Ordering::Acquire), 2);
            }
            assert_eq!(active.load(Ordering::Acquire), 1);
            drop(first);
        }
        assert_eq!(active.load(Ordering::Acquire), 0);
    }

    #[test]
    fn terminate_cancels_in_flight_script_dial_immediately() {
        let started = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::new(AtomicBool::new(false));
        let services: Arc<dyn BrowserServices> = Arc::new(NullServices::hanging_dial(
            Arc::clone(&started),
            Arc::clone(&cancelled),
        ));
        let common = Arc::new(SharedRuntime::new(
            services,
            net::ValidIdentity::default(),
            Arc::new(Notify::new()),
            Arc::new(Stop::new()),
            parley::FontContext::default(),
        ));
        let js_runtime = SharedJsRuntime::default();
        let dir = Arc::new(WorkerDirectory::new(
            Arc::clone(&common),
            js_runtime.time_zone(),
            super::WorkerHosting::Threads,
        ));
        let url = Url::parse("https://example.test/slow-worker.js").expect("valid url");
        let origin = url.origin();
        let id = dir.spawn_worker(CreatedWorker {
            id: WorkerId::new(1),
            parent: FrameId::MAIN,
            url: url.clone(),
            name: String::new(),
            module: false,
            shared: false,
            credentials: net::cors::CredentialsMode::SameOrigin,
            extended_lifetime: false,
            same_site_cookies: net::SameSiteCookiePolicy::All,
            origin: origin.clone(),
            worker_origin: origin.clone(),
            top_level: origin,
            partition_key: None,
            policy: PolicyContainer::default(),
            sandbox: SandboxFlags::default(),
            referrer_url: url,
            local_script: None,
            creator: crate::worker::WorkerCreator::Document,
            csp: super::CspEnforcement::Enforced,
            service_worker: None,
        });

        wait_until(
            "the worker to start its script dial",
            Duration::from_secs(2),
            || started.load(Ordering::Acquire).then_some(()),
        );

        let terminate_started = Instant::now();
        dir.terminate(id);
        wait_until(
            "terminate to cancel the in-flight script dial",
            Duration::from_secs(2),
            || cancelled.load(Ordering::Acquire).then_some(()),
        );
        assert!(terminate_started.elapsed() < Duration::from_secs(2));
        assert!(!dir.is_live(id));
    }
}
