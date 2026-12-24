use rt::{SyncMutex, SyncRwLock};
use std::cell::{Cell, RefCell};
use std::ops::Deref;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::time::Instant;

use tokio::sync::Notify;

use crate::documents::DocumentStore;
use crate::messaging::SharedHandle;
use crate::protocol::BrowserServices;
use crate::worker::{WorkerDirectory, WorkerId, WorkerRequest};

use super::JsRuntimeHandle;
use super::RealmRegistry;

pub(crate) struct SharedRuntime {
    pub(crate) services: Arc<dyn BrowserServices>,
    pub(crate) clock: rt::Clock,
    pub(crate) animation_epoch: Instant,
    // https://drafts.csswg.org/web-animations-1/#timeline-current-time
    animation_time: AtomicU64,
    // https://html.spec.whatwg.org/multipage/system-state.html#dom-navigator-useragent
    identity: SyncRwLock<net::ValidIdentity>,
    pub(crate) wake: Arc<Notify>,
    pub(crate) stop: Arc<Stop>,
    pub(crate) shared: SharedHandle,
    worker_requests_tx: Sender<WorkerRequest>,
    worker_requests_rx: SyncMutex<Receiver<WorkerRequest>>,
    pending_worker_requests: AtomicUsize,
    pub(crate) next_worker: Arc<AtomicU64>,
    pub(crate) next_broadcast: Arc<AtomicU64>,
    next_upload: AtomicU64,
    pub(crate) next_blob_scope: Arc<AtomicU64>,
    pub(crate) font_ctx: parley::FontContext,
}

impl SharedRuntime {
    pub(crate) fn new(
        services: Arc<dyn BrowserServices>,
        identity: net::ValidIdentity,
        wake: Arc<Notify>,
        stop: Arc<Stop>,
        font_ctx: parley::FontContext,
    ) -> Self {
        let clock = services.clock();
        let animation_epoch = clock.monotonic();
        let (worker_requests_tx, worker_requests_rx) = std::sync::mpsc::channel();
        Self {
            services,
            clock,
            animation_epoch,
            animation_time: AtomicU64::new(0.0_f64.to_bits()),
            identity: SyncRwLock::new(identity),
            wake,
            stop,
            shared: SharedHandle::new(crate::messaging::Shared::default()),
            worker_requests_tx,
            worker_requests_rx: SyncMutex::new(worker_requests_rx),
            pending_worker_requests: AtomicUsize::new(0),
            next_worker: Arc::new(AtomicU64::new(1)),
            next_broadcast: Arc::new(AtomicU64::new(1)),
            next_upload: AtomicU64::new(1),
            next_blob_scope: Arc::new(AtomicU64::new(1)),
            font_ctx,
        }
    }

    pub(crate) fn now(&self) -> Instant {
        self.clock.monotonic()
    }

    // https://html.spec.whatwg.org/multipage/system-state.html#dom-navigator-useragent
    pub(crate) fn with_identity<T>(&self, read: impl FnOnce(&net::ValidIdentity) -> T) -> T {
        let identity = self.identity.read();
        read(&identity)
    }

    // https://html.spec.whatwg.org/multipage/system-state.html#dom-navigator-useragent
    #[must_use]
    pub(crate) fn identity(&self) -> net::ValidIdentity {
        self.with_identity(Clone::clone)
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setUserAgentOverride
    pub(crate) fn set_identity(&self, identity: net::ValidIdentity) {
        *self.identity.write() = identity;
    }

    // https://w3c.github.io/hr-time/#dfn-time-origin
    pub(crate) fn wall_millis(&self) -> f64 {
        wall_millis(&self.clock)
    }

    // https://drafts.csswg.org/cssom-view/#scroll-an-element
    // https://drafts.csswg.org/web-animations-1/#timeline-current-time
    pub(crate) fn animation_seconds(&self) -> f64 {
        f64::from_bits(self.animation_time.load(Ordering::Acquire))
    }

    // https://drafts.csswg.org/web-animations-1/#update-animations-and-send-events — the timeline's current time advances exactly once per rendering update; it never moves inside a task.
    pub(crate) fn advance_rendering_time(&self, now: Instant) {
        let seconds = now
            .saturating_duration_since(self.animation_epoch)
            .as_secs_f64();
        let previous = self.animation_time.load(Ordering::Acquire);
        if seconds > f64::from_bits(previous) {
            self.animation_time
                .store(seconds.to_bits(), Ordering::Release);
        }
    }

    pub(crate) fn push_worker_request_waking(&self, request: WorkerRequest) {
        self.pending_worker_requests.fetch_add(1, Ordering::AcqRel);
        if self.worker_requests_tx.send(request).is_err() {
            self.pending_worker_requests.fetch_sub(1, Ordering::AcqRel);
            return;
        }
        self.wake.notify_one();
    }

    pub(crate) fn take_worker_requests(&self) -> Vec<WorkerRequest> {
        let rx = self.worker_requests_rx.lock();
        let mut out = Vec::new();
        while let Ok(request) = rx.try_recv() {
            self.pending_worker_requests.fetch_sub(1, Ordering::AcqRel);
            out.push(request);
        }
        out
    }

    pub(crate) fn has_worker_requests(&self) -> bool {
        self.pending_worker_requests.load(Ordering::Acquire) > 0
    }
}

// https://w3c.github.io/hr-time/#dfn-time-origin
pub(crate) fn wall_millis(clock: &rt::Clock) -> f64 {
    clock
        .now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |elapsed| elapsed.as_secs_f64() * 1000.0)
}

// https://tc39.es/ecma262/#sec-date.now
pub(crate) fn date_now_millis(clock: &rt::Clock) -> i64 {
    let elapsed = clock
        .now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
}

#[derive(Clone)]
pub(crate) struct FrameRuntime {
    pub(crate) common: Arc<SharedRuntime>,
    pub(crate) engine_id: u64,
    // https://w3c.github.io/webdriver-bidi/#module-emulation
    pub(crate) emulation: Rc<RefCell<crate::protocol::Emulation>>,
    // https://html.spec.whatwg.org/multipage/interaction.html#system-visibility-state
    pub(crate) page_state: Rc<RefCell<crate::protocol::PageState>>,
    pub(crate) js_runtime: JsRuntimeHandle,
    pub(crate) documents: Rc<RefCell<DocumentStore>>,
    pub(crate) registry: Rc<RefCell<RealmRegistry>>,
    pub(crate) wrappers: Rc<super::node_wrappers::NodeWrappers>,
    pub(crate) pending_windows: Weak<RefCell<Vec<(u64, crate::Engine)>>>,
    pub(crate) pending_storage: Rc<RefCell<Vec<crate::storage::PendingStorageEvent>>>,
    // https://wicg.github.io/scheduling-apis/#sec-scheduler
    pub(crate) scheduler_tasks: Rc<RefCell<crate::scheduler::SchedulerTasks>>,
    pub(crate) task_order: crate::task_queue::TaskOrder,
    pub(crate) turn_deadline: Rc<Cell<Option<Instant>>>,
    pub(crate) event_seq: Rc<Cell<u64>>,
    // https://html.spec.whatwg.org/multipage/history.html#joint-session-history
    pub(crate) history: crate::tab_history::SharedTabHistory,
    pub(crate) worker_dir: Arc<WorkerDirectory>,
    pub(crate) font_ctx: parley::FontContext,
    // https://w3c.github.io/webdriver-bidi/#type-browsingContext-BrowsingContext — every frame of one engine is a frame of this tab.
    pub(crate) tab: Rc<Cell<Option<crate::protocol::WindowId>>>,
}

impl Deref for FrameRuntime {
    type Target = SharedRuntime;

    fn deref(&self) -> &Self::Target {
        &self.common
    }
}

impl FrameRuntime {
    pub(crate) fn open_turn(&self, deadline: Instant) -> super::ScriptTurn {
        super::ScriptTurn::enter_at(&self.turn_deadline, deadline)
    }

    pub(crate) fn next_worker_id(&self) -> WorkerId {
        WorkerId::new(self.next_worker.fetch_add(1, Ordering::Relaxed))
    }

    // https://fetch.spec.whatwg.org/#concept-request-transmit-body
    pub(crate) fn next_upload_id(&self) -> crate::protocol::UploadId {
        crate::protocol::UploadId::new(self.next_upload.fetch_add(1, Ordering::Relaxed))
    }

    pub(crate) fn next_broadcast_id(&self) -> u64 {
        self.next_broadcast.fetch_add(1, Ordering::Relaxed)
    }

    pub(crate) fn next_blob_scope(&self) -> u64 {
        self.next_blob_scope.fetch_add(1, Ordering::Relaxed)
    }
}

pub struct Stop {
    flag: AtomicBool,
}

impl Default for Stop {
    fn default() -> Self {
        Self::new()
    }
}

impl Stop {
    #[must_use]
    pub fn new() -> Self {
        Self {
            flag: AtomicBool::new(false),
        }
    }

    pub fn request(&self) {
        self.flag.store(true, Ordering::Relaxed);
    }

    #[must_use]
    pub fn is_set(&self) -> bool {
        self.flag.load(Ordering::Relaxed)
    }
}
