mod history;
pub(crate) mod input;
mod paint;
mod rendering;
mod screencast;

use self::history::FrameHistoryEntry;
use self::screencast::{PaintGeneration, Screencast};

struct ScreenshotCache {
    frame: FrameId,
    width: u32,
    height: u32,
    omit_background: bool,
    format: crate::protocol::ScreenshotFormat,
    generation: PaintGeneration,
    paint_seq: u64,
    bytes: Vec<u8>,
    jpeg_cache: Option<jpeg::RowCache>,
}

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::ops::Bound;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::sync::Notify;
use url::Url;

use crate::RemoteValue;
use crate::document::{CreatedFrame, Document, EventOverflow, WindowMessage, about_blank};
use crate::js::FrameRuntime;
use crate::js::Stop;
use crate::js::node_wrappers::NodeWrappers;
use crate::js::retired_documents::{
    forget_retired_documents, reclaim_retired_documents, retired_worlds_are_the_last,
};
use crate::js::world::{NavigationKind, same_document_url};

pub const DEFAULT_VIEWPORT: Viewport = Viewport::DEFAULT;

const MAX_DRAIN_STEPS: usize = 10_000;

use crate::documents::DocumentStore;
use crate::js::{
    FrameNavigation, NavigationReferrer, NavigationTarget, PolicyContainer, RealmRegistry,
    SharedJsRuntime,
};
use crate::messaging::{Delivery, SharedHandle};
use crate::protocol::{
    BrowserEvent, BrowserServices, EntryId, ExecutionTarget, FrameHistoryStep, FrameId,
    MainNavigationHistory, Mount, NavigationPayload, NestedHistory, NestedLoad, NestedNavigable,
    RendererEvent, ResponseHead, TabError, UnloadCheck, Viewport,
};
use crate::storage::PendingStorageEvent;
use crate::worker::{
    CreatedWorker, InlineWorker, SharedWorkerKey, SharedWorkerOptions, WorkerCommand,
    WorkerDirectory, WorkerError, WorkerHandle, WorkerHosting, WorkerId, WorkerRequest,
};

struct SharedRealm {
    key: SharedWorkerKey,
    // https://html.spec.whatwg.org/multipage/workers.html#shared-worker-creation-steps
    options: SharedWorkerOptions,
    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    owners: Vec<(ExecutionTarget, WorkerId)>,
}

struct PendingWorkerScript {
    worker: WorkerId,
    deadline: Option<Instant>,
}

// https://html.spec.whatwg.org/multipage/document-sequences.html#content-navigable
struct ChildPlace {
    frame: FrameId,
    parent: FrameId,
    container: crate::dom::tree::NodeId,
    sandbox: crate::protocol::SandboxFlags,
    // https://url.spec.whatwg.org/#concept-url-blob-entry — of the src the insertion parsed
    blob: Option<crate::js::world::BlobUrlEntry>,
}

#[derive(Default)]
struct PendingWork {
    removed_containers: Vec<crate::dom::tree::NodeId>,
    navigations: Vec<(FrameId, FrameNavigation)>,
    traversals: Vec<(FrameId, crate::document::QueuedTraversals)>,
    streams: Vec<(FrameId, bool)>,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
fn is_fragment_navigation(document_url: &Url, url: &Url, navigation: &FrameNavigation) -> bool {
    navigation.kind == NavigationKind::Navigate
        && navigation.method == net::Method::GET
        && url.fragment().is_some()
        && same_document_url(document_url, url)
}

// https://html.spec.whatwg.org/multipage/document-sequences.html#the-rules-for-choosing-a-navigable
struct ChosenNavigation {
    initiator: FrameId,
    frame: FrameId,
    container: Option<crate::dom::tree::NodeId>,
    navigation: FrameNavigation,
    replace: bool,
}

pub struct EngineGroup {
    js_runtime: Rc<SharedJsRuntime>,
    documents: Rc<RefCell<DocumentStore>>,
    registry: Rc<RefCell<RealmRegistry>>,
    wrappers: Rc<NodeWrappers>,
    pending_windows: Rc<RefCell<Vec<(u64, Engine)>>>,
    fonts: crate::Fonts,
    worker_hosting: WorkerHosting,
}

impl EngineGroup {
    #[must_use]
    pub fn new(fonts: &crate::Fonts, worker_hosting: WorkerHosting) -> Self {
        let documents = Rc::new(RefCell::new(DocumentStore::default()));
        Self {
            js_runtime: Rc::new(SharedJsRuntime::default()),
            wrappers: NodeWrappers::new(&documents),
            documents,
            registry: Rc::new(RefCell::new(RealmRegistry::default())),
            pending_windows: Rc::new(RefCell::new(Vec::new())),
            fonts: fonts.clone(),
            worker_hosting,
        }
    }

    pub fn set_js_heap_limit(&self, limit: crate::protocol::JsHeapLimit) {
        self.js_runtime.set_window_heap_limit(limit);
    }

    #[must_use]
    pub fn has_released_realms(&self) -> bool {
        self.registry.borrow().has_released_realms()
    }

    pub fn collect_released_realms(&self) {
        self.registry.borrow_mut().forget_released_realms();
        self.js_runtime.collect();
        reclaim_retired_documents(&self.registry, &self.wrappers);
    }

    #[must_use]
    pub fn take_pending_windows(&self) -> Vec<(u64, Engine)> {
        std::mem::take(&mut *self.pending_windows.borrow_mut())
    }
}

impl Drop for EngineGroup {
    fn drop(&mut self) {
        if retired_worlds_are_the_last(&self.registry.borrow()) {
            forget_retired_documents(&self.registry);
        }
        if Rc::strong_count(&self.registry) == 1 {
            crate::js::forget_registry(&self.registry);
            self.registry.borrow_mut().clear();
            self.wrappers.clear();
            self.js_runtime.collect();
        }
    }
}

pub struct Engine {
    runtime: FrameRuntime,
    frames: BTreeMap<FrameId, Document>,
    js_runtime: Rc<SharedJsRuntime>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-addScriptToEvaluateOnNewDocument
    init_scripts: crate::js::world::SharedInitScripts,
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding
    bindings: Rc<RefCell<Vec<String>>>,
    entry_cache: HashMap<EntryId, FrameHistoryEntry>,
    pointer_routes: Vec<input::PointerRoute>,
    pending_entries: HashMap<FrameId, (EntryId, FrameHistoryEntry)>,
    // https://github.com/whatwg/html/issues/11562 — counts non-reload child navigations per frame so a stale document reload cannot clobber a later navigation.
    frame_nav_gen: HashMap<FrameId, u64>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
    pending_unloads: Vec<ChosenNavigation>,
    next_history_entry: u64,
    pending_events: Vec<(FrameId, BrowserEvent)>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation — numbered like the document events, so a navigation is reported after the commit of the one before it.
    navigation_events: Vec<(u64, FrameId, BrowserEvent)>,
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-history-back
    deferred_events: Vec<(FrameId, BrowserEvent)>,
    js_waiters: Vec<FrameJsWaiter>,
    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate — a worker's event loop polls its own waiters; the engine keeps which worker owns each.
    worker_js_waiters: HashMap<u64, WorkerId>,
    // https://html.spec.whatwg.org/multipage/workers.html#shared-worker-creation-steps
    shared_workers: HashMap<WorkerId, SharedRealm>,
    // https://w3c.github.io/webdriver-bidi/#event-script-realmCreated
    worker_documents: HashMap<WorkerId, FrameId>,
    // https://w3c.github.io/webdriver-bidi/#event-script-realmCreated
    worker_event_frames: HashMap<WorkerId, FrameId>,
    // https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm
    service_workers: HashMap<u64, WorkerId>,
    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate
    pending_worker_scripts: BTreeMap<u64, PendingWorkerScript>,
    worker_script_results: Vec<(u64, Result<RemoteValue, TabError>)>,
    settled_waiters: Vec<(u64, RemoteValue)>,
    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model
    inline_workers: BTreeMap<WorkerId, InlineWorker>,
    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — the next slice starts after the last worker stepped, so a worker that spends every slice cannot starve the others.
    last_stepped_inline_worker: Option<WorkerId>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-captureScreenshot
    scene: crate::render::ScenePainter,
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast
    screencast: Option<Screencast>,
    screenshot_cache: Option<ScreenshotCache>,
    // https://html.spec.whatwg.org/multipage/webappapis.html#rendering-opportunity
    last_rendering: Instant,
}

struct FrameJsWaiter {
    id: u64,
    frame: FrameId,
    source: crate::protocol::ScriptSource,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NavOutcome {
    Loaded,
    KeptDocument,
    Fragment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScriptInstallTiming {
    OnlyNextDocument,
    AlsoCurrentDocument,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Override<T> {
    Set(T),
    Clear,
}

impl Engine {
    #[must_use]
    pub fn new(
        services: Arc<dyn BrowserServices>,
        stop: Arc<Stop>,
        wake: Arc<Notify>,
        identity: net::ValidIdentity,
        fonts: &crate::Fonts,
    ) -> Self {
        let group = EngineGroup::new(fonts, WorkerHosting::PLATFORM);
        Self::in_group(&group, services, stop, wake, identity)
    }

    fn with_main(
        runtime: FrameRuntime,
        js_runtime: Rc<SharedJsRuntime>,
        init_scripts: crate::js::world::SharedInitScripts,
        bindings: Rc<RefCell<Vec<String>>>,
        main: Document,
        last_rendering: Instant,
    ) -> Self {
        let mut frames = BTreeMap::new();
        frames.insert(FrameId::MAIN, main);
        Self {
            runtime,
            frames,
            js_runtime,
            init_scripts,
            bindings,
            entry_cache: HashMap::new(),
            pointer_routes: Vec::new(),
            pending_entries: HashMap::new(),
            frame_nav_gen: HashMap::new(),
            pending_unloads: Vec::new(),
            next_history_entry: 1,
            pending_events: Vec::new(),
            navigation_events: Vec::new(),
            deferred_events: Vec::new(),
            js_waiters: Vec::new(),
            worker_js_waiters: HashMap::new(),
            shared_workers: HashMap::new(),
            worker_documents: HashMap::new(),
            worker_event_frames: HashMap::new(),
            service_workers: HashMap::new(),
            pending_worker_scripts: BTreeMap::new(),
            worker_script_results: Vec::new(),
            settled_waiters: Vec::new(),
            inline_workers: BTreeMap::new(),
            last_stepped_inline_worker: None,
            scene: crate::render::ScenePainter::new(),
            screencast: None,
            screenshot_cache: None,
            last_rendering,
        }
    }

    #[must_use]
    pub fn in_group(
        group: &EngineGroup,
        services: Arc<dyn BrowserServices>,
        stop: Arc<Stop>,
        wake: Arc<Notify>,
        identity: net::ValidIdentity,
    ) -> Self {
        let init_scripts: crate::js::world::SharedInitScripts = Rc::new(RefCell::new(Vec::new()));
        let bindings: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
        let common = Arc::new(crate::js::SharedRuntime::new(
            services,
            identity,
            wake,
            stop,
            group.fonts.font_context(),
        ));
        let worker_dir = Arc::new(WorkerDirectory::new(
            Arc::clone(&common),
            group.js_runtime.time_zone(),
            group.worker_hosting,
        ));
        let engine_id = group.registry.borrow_mut().allocate_engine();
        let runtime = FrameRuntime {
            common,
            engine_id,
            emulation: Rc::new(RefCell::new(crate::protocol::Emulation::default())),
            page_state: Rc::new(RefCell::new(crate::protocol::PageState::default())),
            js_runtime: group.js_runtime.handle(),
            documents: Rc::clone(&group.documents),
            registry: Rc::clone(&group.registry),
            wrappers: Rc::clone(&group.wrappers),
            pending_windows: Rc::downgrade(&group.pending_windows),
            pending_storage: Rc::new(RefCell::new(Vec::new())),
            scheduler_tasks: Rc::default(),
            task_order: crate::task_queue::TaskOrder::default(),
            turn_deadline: Rc::new(std::cell::Cell::new(None)),
            event_seq: Rc::new(std::cell::Cell::new(0)),
            worker_dir,
            font_ctx: group.fonts.font_context(),
            tab: Rc::new(Cell::new(None)),
        };
        let last_rendering = runtime.now();
        let main = Document::with_shared(FrameId::MAIN, &runtime, &init_scripts, &bindings);
        Self::with_main(
            runtime,
            Rc::clone(&group.js_runtime),
            init_scripts,
            bindings,
            main,
            last_rendering,
        )
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#creating-a-new-auxiliary-browsing-context
    pub(crate) fn for_local_popup(
        opener_world: &Rc<RefCell<crate::js::World>>,
        services: Arc<dyn BrowserServices>,
        init: &crate::protocol::LocalWindowInit,
        opener: crate::protocol::OpenerPolicy,
    ) -> Self {
        let (
            identity,
            wake,
            stop,
            js_runtime,
            shared_js,
            documents,
            registry,
            wrappers,
            pending_windows,
            font_ctx,
        ) = {
            let world = opener_world.borrow();
            let rt = &world.runtime;
            let js_runtime = rt.js_runtime.clone();
            let shared_js = js_runtime
                .shared()
                .expect("a live opener keeps its JavaScript runtime");
            (
                rt.identity(),
                Arc::clone(&rt.wake),
                Arc::clone(&rt.stop),
                js_runtime,
                shared_js,
                Rc::clone(&rt.documents),
                Rc::clone(&rt.registry),
                Rc::clone(&rt.wrappers),
                rt.pending_windows.clone(),
                rt.font_ctx.clone(),
            )
        };
        let init_scripts: crate::js::world::SharedInitScripts = Rc::new(RefCell::new(Vec::new()));
        let bindings: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
        let common = Arc::new(crate::js::SharedRuntime::new(
            services,
            identity,
            wake,
            stop,
            font_ctx.clone(),
        ));
        let worker_dir = Arc::new(WorkerDirectory::new(
            Arc::clone(&common),
            js_runtime.time_zone(),
            opener_world.borrow().runtime.worker_dir.hosting(),
        ));
        let engine_id = registry.borrow_mut().allocate_engine();
        let runtime = FrameRuntime {
            common,
            engine_id,
            emulation: Rc::new(RefCell::new(crate::protocol::Emulation::default())),
            page_state: Rc::new(RefCell::new(crate::protocol::PageState::default())),
            js_runtime,
            documents,
            registry,
            wrappers,
            pending_windows,
            pending_storage: Rc::new(RefCell::new(Vec::new())),
            scheduler_tasks: Rc::default(),
            task_order: crate::task_queue::TaskOrder::default(),
            turn_deadline: Rc::new(std::cell::Cell::new(None)),
            event_seq: Rc::new(std::cell::Cell::new(0)),
            worker_dir,
            font_ctx,
            tab: Rc::new(Cell::new(None)),
        };
        let last_rendering = runtime.now();
        // https://w3c.github.io/webdriver-bidi/#run-webdriver-bidi-preload-scripts
        init_scripts
            .borrow_mut()
            .clone_from(&init.scripts.init_scripts);
        bindings.borrow_mut().clone_from(&init.scripts.bindings);
        let mut main = Document::with_shared(FrameId::MAIN, &runtime, &init_scripts, &bindings);
        main.install_local_popup(opener_world, &init.tab, opener);
        if init.navigates {
            // https://html.spec.whatwg.org/multipage/browsers.html#creating-a-new-browsing-context
            let _ = main.take_events();
        }
        Self::with_main(
            runtime,
            Rc::new(shared_js),
            init_scripts,
            bindings,
            main,
            last_rendering,
        )
    }

    #[must_use]
    pub fn now(&self) -> Instant {
        self.runtime.now()
    }

    fn adopt_worker_requests(&mut self) -> bool {
        // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model — a worker reports its load failure before it ends, so the report of a worker that is seen to have ended here is in the requests read next.
        let ended = self.ended_shared_workers();
        let requests = self.runtime.take_worker_requests();
        let mut applied = false;
        for request in requests {
            applied = true;
            match request {
                WorkerRequest::CreateShared { created, endpoint } => {
                    self.adopt_shared_create(*created, endpoint);
                }
                WorkerRequest::BroadcastPost {
                    origin,
                    name,
                    message,
                    channel,
                } => {
                    self.broadcast_local(&origin, &name, &message, channel);
                }
                WorkerRequest::Error(error) => {
                    self.push_worker_error(*error);
                }
                WorkerRequest::LoadFailed { worker, parent } => {
                    self.push_worker_load_failed(parent, worker);
                }
                WorkerRequest::SharedLoadFailed { worker } => {
                    self.fail_shared_realm(worker);
                }
                WorkerRequest::CspViolation { parent, violations } => {
                    self.push_csp_violations(parent, violations);
                }
                WorkerRequest::PostToParent {
                    parent,
                    worker,
                    message,
                } => {
                    self.push_worker_message(parent, worker, message);
                }
                WorkerRequest::Started {
                    worker,
                    owner,
                    url,
                    shared,
                } => {
                    self.record_worker_started(worker, owner, &url, shared);
                }
                WorkerRequest::ExecuteDone { id, result } => {
                    self.finish_worker_script(id, result);
                }
                WorkerRequest::JsWaiterSettled { id, value } => {
                    if self.worker_js_waiters.remove(&id).is_some() {
                        self.settled_waiters.push((id, value));
                    }
                }
                WorkerRequest::Stopped { worker } => {
                    self.record_worker_stopped(worker);
                }
                WorkerRequest::ServiceWorkerStopped { worker } => {
                    if let Some(local) = self.service_workers.remove(&worker) {
                        self.runtime.worker_dir.terminate(local);
                    }
                    self.runtime.services.service_worker_worker_stopped(worker);
                }
            }
        }
        for worker in ended {
            self.forget_shared_worker(worker);
        }
        applied
    }

    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    fn adopt_inline_workers(&mut self) -> bool {
        if !self.runtime.worker_dir.has_pending_inline() {
            return false;
        }
        let starts = self.runtime.worker_dir.take_inline_starts();
        let adopted = !starts.is_empty();
        for start in starts {
            let worker = InlineWorker::new(&self.runtime.worker_dir, start);
            self.inline_workers.insert(worker.id(), worker);
        }
        adopted
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model
    fn drain_inline_workers(&mut self, yield_deadline: Instant, script_deadline: Instant) -> bool {
        let ids: Vec<WorkerId> = match self.last_stepped_inline_worker {
            Some(last) => self
                .inline_workers
                .range((Bound::Excluded(last), Bound::Unbounded))
                .chain(self.inline_workers.range(..=last))
                .map(|(id, _)| *id)
                .collect(),
            None => self.inline_workers.keys().copied().collect(),
        };
        let mut ran = false;
        for id in ids {
            if Instant::now() >= yield_deadline {
                ran = true;
                break;
            }
            let Some(worker) = self.inline_workers.get_mut(&id) else {
                continue;
            };
            self.last_stepped_inline_worker = Some(id);
            if worker.step(script_deadline) {
                ran = true;
            }
        }
        self.inline_workers
            .retain(|_, worker| !worker.is_finished());
        ran
    }

    // https://html.spec.whatwg.org/multipage/workers.html#run-a-worker
    // https://w3c.github.io/webdriver-bidi/#event-script-realmCreated
    fn record_worker_started(
        &mut self,
        worker: WorkerId,
        owner: ExecutionTarget,
        url: &Url,
        shared: bool,
    ) {
        let Some((document, owner)) = self.worker_owner(owner) else {
            return;
        };
        if !self.frames.contains_key(&document) {
            return;
        }
        // https://html.spec.whatwg.org/multipage/workers.html#concept-workerglobalscope-owner-set
        if !shared {
            self.worker_documents.insert(worker, document);
        }
        self.worker_event_frames.insert(worker, document);
        self.pending_events.push((
            document,
            BrowserEvent::WorkerStarted(crate::protocol::WorkerStart {
                worker,
                owner,
                url: url.to_string(),
                shared,
            }),
        ));
    }

    // https://html.spec.whatwg.org/multipage/workers.html#concept-workerglobalscope-owner-set
    fn record_worker_owner_added(&mut self, worker: WorkerId, owner: ExecutionTarget) {
        let Some((document, owner)) = self.worker_owner(owner) else {
            return;
        };
        self.pending_events
            .push((document, BrowserEvent::WorkerOwnerAdded { worker, owner }));
    }

    // https://html.spec.whatwg.org/multipage/workers.html#concept-workerglobalscope-owner-set — a nested worker inherits its parent worker's documents.
    fn worker_owner(
        &self,
        owner: ExecutionTarget,
    ) -> Option<(FrameId, crate::protocol::WorkerOwner)> {
        match owner {
            ExecutionTarget::Frame(frame) => {
                Some((frame, crate::protocol::WorkerOwner::Document(frame)))
            }
            ExecutionTarget::Worker(parent) => self
                .worker_documents
                .get(&parent)
                .map(|&document| (document, crate::protocol::WorkerOwner::Worker(parent))),
        }
    }

    // https://html.spec.whatwg.org/multipage/workers.html#run-a-worker
    // https://w3c.github.io/webdriver-bidi/#event-script-realmDestroyed
    fn record_worker_stopped(&mut self, worker: WorkerId) {
        let frame = self
            .worker_event_frames
            .remove(&worker)
            .unwrap_or(FrameId::MAIN);
        self.worker_documents.remove(&worker);
        self.fail_worker_scripts(worker);
        self.settle_worker_waiters(worker);
        self.pending_events
            .push((frame, BrowserEvent::WorkerStopped { worker }));
    }

    // https://html.spec.whatwg.org/multipage/workers.html#dom-sharedworker
    fn adopt_shared_create(&mut self, created: CreatedWorker, endpoint: u64) {
        let key = SharedWorkerKey::new(
            created.origin.clone(),
            created.partition_key.clone(),
            created.url.clone(),
            created.name.clone(),
            created.same_site_cookies,
        );
        let options = SharedWorkerOptions {
            module: created.module,
            credentials: created.credentials,
            extended_lifetime: created.extended_lifetime,
            same_site_cookies: created.same_site_cookies,
        };
        let existing = self
            .shared_workers
            .iter_mut()
            .find(|(id, realm)| realm.key == key && self.runtime.worker_dir.is_live(**id))
            .map(|(id, realm)| (*id, realm));
        if let Some((id, realm)) = existing {
            if realm.options != options {
                self.runtime.shared.lock().forget_endpoints(&[endpoint]);
                self.push_worker_load_failed(created.parent, created.id);
                return;
            }
            let newly_owned = !realm
                .owners
                .iter()
                .any(|(frame, _)| *frame == created.parent);
            realm.owners.push((created.parent, created.id));
            if newly_owned {
                // https://html.spec.whatwg.org/multipage/workers.html#concept-workerglobalscope-owner-set
                self.record_worker_owner_added(id, created.parent);
            }
            // https://html.spec.whatwg.org/multipage/web-messaging.html#transfer-receiving-steps
            Self::route_endpoints(
                &self.runtime.shared,
                &[endpoint],
                ExecutionTarget::Worker(id),
            );
            if !self
                .runtime
                .worker_dir
                .send(id, WorkerCommand::Connect { endpoint })
            {
                self.runtime.shared.lock().forget_endpoints(&[endpoint]);
            }
            return;
        }
        let id = created.id;
        let parent = created.parent;
        Self::route_endpoints(
            &self.runtime.shared,
            &[endpoint],
            ExecutionTarget::Worker(id),
        );
        self.shared_workers.insert(
            id,
            SharedRealm {
                key,
                options,
                owners: vec![(parent, id)],
            },
        );
        self.runtime.worker_dir.spawn_worker(created);
        if !self
            .runtime
            .worker_dir
            .send(id, WorkerCommand::Connect { endpoint })
        {
            self.runtime.shared.lock().forget_endpoints(&[endpoint]);
        }
    }

    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    fn fail_shared_realm(&mut self, id: WorkerId) {
        let Some(realm) = self.shared_workers.remove(&id) else {
            return;
        };
        self.runtime
            .shared
            .lock()
            .close_target_ports(ExecutionTarget::Worker(id));
        for (owner, worker) in realm.owners {
            self.push_worker_load_failed(owner, worker);
        }
    }

    fn ended_shared_workers(&self) -> Vec<WorkerId> {
        self.shared_workers
            .keys()
            .copied()
            .filter(|worker| !self.runtime.worker_dir.is_live(*worker))
            .collect()
    }

    // https://html.spec.whatwg.org/multipage/workers.html#dom-sharedworkerglobalscope-close
    fn forget_shared_worker(&mut self, worker: WorkerId) {
        if self.shared_workers.remove(&worker).is_some() {
            self.runtime
                .shared
                .lock()
                .close_target_ports(ExecutionTarget::Worker(worker));
        }
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#unload-a-document
    fn release_frame_workers(&mut self, frame: FrameId) {
        // https://html.spec.whatwg.org/multipage/workers.html#concept-workerglobalscope-owner-set — a nested worker inherits its parent's document, so every worker of this document shares its id.
        let doomed: Vec<WorkerId> = self
            .worker_documents
            .iter()
            .filter(|(_, document)| **document == frame)
            .map(|(worker, _)| *worker)
            .collect();
        for worker in doomed {
            self.terminate_worker(worker);
        }
        self.release_shared_owners(frame);
    }

    fn terminate_worker(&mut self, worker: WorkerId) {
        self.worker_documents.remove(&worker);
        self.fail_worker_scripts(worker);
        self.settle_worker_waiters(worker);
        self.runtime.worker_dir.terminate(worker);
    }

    // https://html.spec.whatwg.org/multipage/workers.html#dom-sharedworkerglobalscope-close
    fn release_shared_owners(&mut self, frame: FrameId) {
        let mut doomed = Vec::new();
        for (worker, realm) in &mut self.shared_workers {
            realm
                .owners
                .retain(|(owner, _)| *owner != ExecutionTarget::Frame(frame));
            if realm.owners.is_empty() && !realm.options.extended_lifetime {
                doomed.push(*worker);
            }
        }
        for worker in doomed {
            self.shared_workers.remove(&worker);
            self.runtime.worker_dir.terminate(worker);
        }
    }

    fn fail_worker_scripts(&mut self, worker: WorkerId) {
        let failed: Vec<u64> = self
            .pending_worker_scripts
            .iter()
            .filter(|(_, script)| script.worker == worker)
            .map(|(id, _)| *id)
            .collect();
        for id in failed {
            self.pending_worker_scripts.remove(&id);
            self.worker_script_results.push((
                id,
                Err(crate::protocol::TabError::UnknownWorker {
                    worker: worker.get(),
                }),
            ));
        }
    }

    fn settle_worker_waiters(&mut self, worker: WorkerId) {
        let mut settled = Vec::new();
        self.worker_js_waiters.retain(|id, owner| {
            if *owner == worker {
                settled.push((*id, RemoteValue::Bool(true)));
                false
            } else {
                true
            }
        });
        self.settled_waiters.extend(settled);
    }

    fn finish_worker_script(&mut self, id: u64, result: Result<RemoteValue, TabError>) {
        let Some(script) = self.pending_worker_scripts.remove(&id) else {
            return;
        };
        let expired = script
            .deadline
            .is_some_and(|deadline| self.runtime.now() >= deadline);
        let result = if expired {
            Err(TabError::Script(
                crate::protocol::ScriptFailure::Interrupted,
            ))
        } else {
            result
        };
        self.worker_script_results.push((id, result));
    }

    fn expire_worker_scripts(&mut self) {
        if self.pending_worker_scripts.is_empty() {
            return;
        }
        let now = self.runtime.now();
        let expired: Vec<u64> = self
            .pending_worker_scripts
            .iter()
            .filter(|(_, script)| script.deadline.is_some_and(|deadline| now >= deadline))
            .map(|(id, _)| *id)
            .collect();
        for id in expired {
            self.pending_worker_scripts.remove(&id);
            self.worker_script_results.push((
                id,
                Err(TabError::Script(
                    crate::protocol::ScriptFailure::Interrupted,
                )),
            ));
        }
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#message-port-post-message-steps
    fn queue_worker_port_message(
        &mut self,
        id: WorkerId,
        endpoint: u64,
        message: crate::messaging::SerializedMessage,
    ) -> bool {
        let ports = message.ports.clone();
        let sent = self
            .runtime
            .worker_dir
            .send(id, WorkerCommand::PortMessage { endpoint, message });
        if !sent {
            self.runtime.shared.lock().forget_endpoints(&ports);
        }
        sent
    }

    fn queue_worker_port_closed(&mut self, id: WorkerId, endpoint: u64) -> bool {
        self.runtime
            .worker_dir
            .send(id, WorkerCommand::PortClosed { endpoint })
    }

    // https://html.spec.whatwg.org/multipage/workers.html#the-worker
    fn push_worker_message(
        &mut self,
        owner: ExecutionTarget,
        worker: WorkerId,
        message: crate::messaging::SerializedMessage,
    ) {
        match owner {
            ExecutionTarget::Frame(frame) => {
                let Some(document) = self.frames.get_mut(&frame) else {
                    self.runtime.shared.lock().forget_endpoints(&message.ports);
                    return;
                };
                Self::route_endpoints(&self.runtime.shared, &message.ports, owner);
                document.push_worker_message(worker, message);
            }
            ExecutionTarget::Worker(parent) => {
                Self::route_endpoints(&self.runtime.shared, &message.ports, owner);
                let ports = message.ports.clone();
                if !self.runtime.worker_dir.send(
                    parent,
                    WorkerCommand::NestedMessage {
                        worker: worker.get(),
                        message,
                    },
                ) {
                    self.runtime.shared.lock().forget_endpoints(&ports);
                }
            }
        }
    }

    fn push_worker_error(&mut self, error: WorkerError) {
        match error.parent {
            ExecutionTarget::Frame(frame) => {
                if let Some(document) = self.frames.get_mut(&frame) {
                    document.push_worker_error(error);
                }
            }
            ExecutionTarget::Worker(parent) => {
                self.runtime
                    .worker_dir
                    .send(parent, WorkerCommand::NestedError(Box::new(error)));
            }
        }
    }

    // https://w3c.github.io/webappsec-csp/#report-violation
    fn push_csp_violations(
        &mut self,
        owner: ExecutionTarget,
        violations: Vec<net::csp::Violation>,
    ) {
        match owner {
            ExecutionTarget::Frame(frame) => {
                if let Some(document) = self.frames.get_mut(&frame) {
                    document.push_csp_violations(violations);
                }
            }
            ExecutionTarget::Worker(worker) => {
                self.runtime
                    .worker_dir
                    .send(worker, WorkerCommand::CspViolation { violations });
            }
        }
    }

    fn push_worker_load_failed(&mut self, owner: ExecutionTarget, worker: WorkerId) {
        match owner {
            ExecutionTarget::Frame(frame) => {
                if let Some(document) = self.frames.get_mut(&frame) {
                    document.push_worker_load_failed(worker);
                }
            }
            ExecutionTarget::Worker(parent) => {
                self.runtime.worker_dir.send(
                    parent,
                    WorkerCommand::NestedLoadFailure {
                        worker: worker.get(),
                    },
                );
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#destroy-a-child-navigable — a removal is handled before the frames created after it, which start at the step the removal leaves.
    fn forget_removed_frames(&mut self) {
        let removed = self.runtime.shared.lock().take_removed_frames();
        for (frame, container, history) in &removed {
            if let Some(container) = container {
                self.runtime.registry.borrow_mut().forget_frame(*container);
                for document in self.frames.values_mut() {
                    document.frame_removed(*container);
                }
            }
            self.runtime
                .registry
                .borrow_mut()
                .forget_frame_world(self.runtime.engine_id, *frame);
            self.drop_frame_document(*frame);
            self.pending_entries.remove(frame);
            self.pending_events
                .push((*frame, BrowserEvent::FrameRemoved { history: *history }));
            self.runtime.services.frame_destroyed(*frame);
        }
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#process-the-iframe-attributes — a frame that an adopted frame adds to a document outside it starts in a later turn, so a page that keeps creating frames does not hold the event loop
    fn adopt_pending_frames(&mut self) -> bool {
        let mut parents: Vec<FrameId> = self.frames.keys().copied().collect();
        let mut adopted = false;
        while !parents.is_empty() {
            let mut batch = Vec::new();
            for parent in parents {
                if let Some(document) = self.frames.get_mut(&parent) {
                    batch.extend(
                        document
                            .take_new_frames()
                            .into_iter()
                            .map(|created| (parent, created)),
                    );
                }
            }
            adopted |= !batch.is_empty();
            parents = batch.iter().map(|(_, created)| created.frame).collect();
            self.adopt_frames(batch);
        }
        adopted
    }

    fn adopt_frames(&mut self, batch: Vec<(FrameId, CreatedFrame)>) {
        for (parent, created) in batch {
            let CreatedFrame {
                frame,
                container,
                blob,
                mut document,
            } = created;
            if !self.runtime.shared.lock().tree.is_alive(frame) {
                document.flush_keepalive_fetches();
                continue;
            }
            // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-creation-sandboxing-flags
            let sandbox = self
                .frames
                .get(&parent)
                .map_or_else(crate::protocol::SandboxFlags::default, |document| {
                    crate::document::sandboxing_flags(&document.world(), container)
                });
            self.runtime.services.frame_created(frame, parent, sandbox);
            self.frames.insert(frame, document);
            // https://html.spec.whatwg.org/multipage/browsing-the-web.html#nested-history
            let position = self
                .frames
                .get(&parent)
                .and_then(|document| document.parsed_frame_position(container));
            let nested = position.and_then(|position| {
                self.frames
                    .get_mut(&parent)
                    .and_then(|document| document.take_nested_navigable(position))
            });
            self.seed_frame_history(
                frame,
                position,
                nested.as_ref().map(|nested| nested.navigable),
            );
            let place = ChildPlace {
                frame,
                parent,
                container,
                sandbox,
                blob,
            };
            match nested {
                Some(nested) => self.load_restored_child(&place, nested),
                None => self.load_new_child(&place),
            }
            if !self.was_lazy_loaded(&place)
                && let Some(document) = self.frames.get_mut(&parent)
            {
                document.mark_frame_load_pending(container);
            }
            self.publish_frame_document(container, frame);
        }
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#process-the-iframe-attributes
    fn attribute_navigation(&self, place: &ChildPlace) -> Option<FrameNavigation> {
        let parent = self.frames.get(&place.parent)?;
        let target = NavigationTarget::Container(place.container);
        // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#attr-iframe-srcdoc
        let navigation = match parent.frame_srcdoc(place.container) {
            Some(markup) => FrameNavigation::srcdoc(target, markup),
            None => FrameNavigation::get(target, parent.frame_src(place.container)?)
                .with_referrer_policy(parent.frame_referrer_policy(place.container))
                .with_blob(place.blob.clone()),
        };
        Some(navigation.with_sandbox(place.sandbox))
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#current-navigation-was-lazy-loaded
    fn was_lazy_loaded(&self, place: &ChildPlace) -> bool {
        self.frames.get(&place.parent).is_some_and(|document| {
            document
                .world()
                .borrow()
                .frame_was_lazy_loaded(place.container)
        })
    }

    fn cancel_lazy_navigation(&self, frame: FrameId) {
        if let Some(document) = self.frames.get(&frame) {
            document.world().borrow().cancel_lazy_navigation(frame);
        }
    }

    fn load_new_child(&mut self, place: &ChildPlace) {
        if self.was_lazy_loaded(place) {
            return;
        }
        let Some(navigation) = self.attribute_navigation(place) else {
            return;
        };
        let sequence = self.next_event_sequence();
        self.navigate_frame(place.frame, place.parent, &navigation);
        self.record_navigation(place.frame, place.parent, &navigation, true, sequence);
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#populating-a-session-history-entry
    fn load_restored_child(&mut self, place: &ChildPlace, nested: NestedNavigable) {
        let attributes = self.attribute_navigation(place);
        let attributes_url = attributes.as_ref().map_or_else(
            || Some(about_blank()),
            |navigation| self.navigation_url(place.parent, navigation),
        );
        let shows_attributes = attributes_url.is_some_and(|url| url.as_str() == nested.url);
        if nested.load == NestedLoad::Attributes && !shows_attributes {
            self.load_new_child(place);
            return;
        }
        self.cancel_lazy_navigation(place.frame);
        let navigation =
            match attributes {
                Some(navigation) if shows_attributes => Some(navigation),
                _ if nested.url == about_blank().as_str() => None,
                _ => Some(
                    FrameNavigation::get(NavigationTarget::Frame(place.frame), nested.url.clone())
                        .with_referrer_policy(self.frames.get(&place.parent).map_or_default(
                            |document| document.frame_referrer_policy(place.container),
                        ))
                        .with_blob(
                            self.frames
                                .get(&place.parent)
                                .and_then(|document| document.blob_url_entry(&nested.url)),
                        )
                        .with_sandbox(place.sandbox),
                ),
            };
        let entry = if let Some(mut navigation) = navigation {
            let Ok(url) = Url::parse(&nested.url) else {
                return;
            };
            if nested.load == NestedLoad::Entry {
                // https://fetch.spec.whatwg.org/#concept-request-history-navigation-flag
                navigation.kind = NavigationKind::Traverse;
                navigation.cache = net::RequestCache::ForceCache;
            }
            navigation.restore = nested.restore;
            self.navigate_frame(place.frame, place.parent, &navigation);
            self.history_entry(place.frame, &navigation, &url)
        } else {
            let Some(document) = self.frames.get_mut(&place.frame) else {
                return;
            };
            document.restore(&nested.restore);
            FrameHistoryEntry {
                navigation: None,
                state: Some(document.local_document_state()),
            }
        };
        self.entry_cache.insert(nested.entry, entry);
    }

    // https://drafts.csswg.org/cssom-view/#dom-window-innerwidth
    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element
    fn sync_child_frame_viewports(&mut self) {
        if self.frames.len() <= 1 {
            return;
        }
        let pairs: Vec<(FrameId, FrameId, crate::dom::tree::NodeId)> = {
            let shared = self.runtime.shared.lock();
            self.frames
                .keys()
                .flat_map(|parent| {
                    shared.tree.children(*parent).iter().filter_map(|child| {
                        shared
                            .tree
                            .container(*child)
                            .map(|container| (*parent, *child, container))
                    })
                })
                .collect()
        };
        for (parent, child, container) in pairs {
            let parent_changed = self.frames.get(&parent).is_some_and(|document| {
                document
                    .world()
                    .borrow()
                    .with_main_document(|parsed| {
                        parsed.document.base.has_changes() || parsed.document.base.is_animating()
                    })
                    .unwrap_or(false)
            });
            let parent_epoch = self
                .frames
                .get(&parent)
                .map_or(0, crate::document::Document::layout_epoch);
            self.apply_frame_margins(parent, child, container);
            let synced = self
                .frames
                .get(&child)
                .is_some_and(|document| document.frame_viewport_matches(parent_epoch));
            let child_size = self
                .frames
                .get(&child)
                .map(|document| (document.viewport.width, document.viewport.height));
            if !parent_changed
                && synced
                && child_size.is_some_and(|size| {
                    self.frame_container_settled_size(parent, container) == Some(size)
                })
            {
                continue;
            }
            let Some(size) = self.frame_container_size(parent, container) else {
                continue;
            };
            let Some(document) = self.frames.get_mut(&child) else {
                continue;
            };
            let viewport = document.viewport.with_size(size.0, size.1);
            if document.viewport != viewport {
                document.set_viewport(viewport);
            }
            document.set_frame_viewport(parent_epoch, viewport);
        }
    }

    // https://drafts.csswg.org/css-viewport/#effective-zoom — the effective zoom of an element is the product of its computed zoom and all its flat tree ancestors' computed zoom.
    fn frame_container_zoom(&self, parent: FrameId, container: crate::dom::tree::NodeId) -> f32 {
        let Some(document) = self.frames.get(&parent) else {
            return 1.0;
        };
        let world = document.world();
        let world = world.borrow();
        let Some(parsed) = world.document(container) else {
            return 1.0;
        };
        parsed
            .document
            .base
            .primary_styles(container)
            .map_or(1.0, |styles| styles.effective_zoom.value())
    }

    // https://html.spec.whatwg.org/multipage/rendering.html#the-page — the container frame element's marginwidth and marginheight supply the body's margins when the body has no margin attribute of its own.
    fn apply_frame_margins(
        &mut self,
        parent: FrameId,
        child: FrameId,
        container: crate::dom::tree::NodeId,
    ) {
        let (width, height) = {
            let Some(document) = self.frames.get(&parent) else {
                return;
            };
            let world = document.world();
            let world = world.borrow();
            let Some(parsed) = world.document(container) else {
                return;
            };
            let Some(node) = parsed.base().get_node(container) else {
                return;
            };
            (
                node.attr(markup5ever::LocalName::from("marginwidth"))
                    .map(str::to_owned),
                node.attr(markup5ever::LocalName::from("marginheight"))
                    .map(str::to_owned),
            )
        };
        let Some(document) = self.frames.get_mut(&child) else {
            return;
        };
        let world = document.world();
        let world = world.borrow();
        let Some(mut parsed) = world.main_document_mut() else {
            return;
        };
        parsed
            .base_mut()
            .set_frame_margins(width.as_deref(), height.as_deref());
    }

    fn frame_container_size(
        &mut self,
        parent: FrameId,
        container: crate::dom::tree::NodeId,
    ) -> Option<(u32, u32)> {
        {
            let document = self.frames.get(&parent)?;
            let world = document.world();
            let world = world.borrow();
            let mut parsed = world.document_mut(container)?;
            crate::render::resolve_until_settled(
                &mut parsed.base_mut(),
                world.runtime.animation_seconds(),
            );
        }
        self.frame_container_settled_size(parent, container)
    }

    fn frame_container_settled_size(
        &self,
        parent: FrameId,
        container: crate::dom::tree::NodeId,
    ) -> Option<(u32, u32)> {
        let zoom = self.frame_container_zoom(parent, container);
        let document = self.frames.get(&parent)?;
        let world = document.world();
        let world = world.borrow();
        let parsed = world.document(container)?;
        let _ = parsed.base().get_node(container)?;
        let layout = parsed.document.base.layout().final_layout(container);
        // https://drafts.csswg.org/css-viewport/#effective-zoom — the child viewport takes the content box's unscaled CSS length, so the layout size is divided by the effective zoom.
        let width = (layout.size.width
            - layout.border.left
            - layout.border.right
            - layout.padding.left
            - layout.padding.right)
            / zoom;
        let height = (layout.size.height
            - layout.border.top
            - layout.border.bottom
            - layout.padding.top
            - layout.padding.bottom)
            / zoom;
        Some((
            ::dom::number::saturating_u32(f64::from(width)),
            ::dom::number::saturating_u32(f64::from(height)),
        ))
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#session-history-entry
    // https://html.spec.whatwg.org/multipage/document-sequences.html#create-a-new-child-navigable
    fn seed_frame_history(
        &mut self,
        frame: FrameId,
        position: Option<u32>,
        restores: Option<FrameId>,
    ) {
        {
            let history = &mut self.runtime.shared.lock().history;
            match restores {
                Some(retained) => history.restore_frame(retained, frame),
                None => history.add_frame(frame),
            }
        }
        let entry = self.next_history_entry_id();
        self.entry_cache.insert(
            entry,
            FrameHistoryEntry {
                navigation: None,
                state: None,
            },
        );
        self.pending_events.push((
            frame,
            BrowserEvent::FrameAdded {
                url: self.frames.get(&frame).map_or_else(
                    || about_blank().to_string(),
                    |document| document.url().to_string(),
                ),
                entry,
                position,
                restores,
            },
        ));
    }

    fn navigation_url(&self, initiator: FrameId, navigation: &FrameNavigation) -> Option<Url> {
        if navigation.srcdoc.is_some() {
            Url::parse("about:srcdoc").ok()
        } else {
            self.frames
                .get(&initiator)
                .and_then(|document| document.resolve_frame_url(&navigation.spec))
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate — "auto" replaces for the current URL from the same origin, and a javascript: URL never adds an entry.
    fn navigation_must_replace(
        &self,
        initiator: FrameId,
        frame: FrameId,
        navigation: &FrameNavigation,
    ) -> bool {
        let Some(url) = self.navigation_url(initiator, navigation) else {
            return false;
        };
        url.scheme() == "javascript"
            || self
                .frames
                .get(&frame)
                .is_some_and(|document| *document.url() == url)
                && (initiator == frame || self.frame_origin(initiator) == self.frame_origin(frame))
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#session-history-entry
    fn record_navigation(
        &mut self,
        frame: FrameId,
        initiator: FrameId,
        navigation: &FrameNavigation,
        replace: bool,
        sequence: u64,
    ) {
        if navigation.srcdoc.is_none()
            && navigation.spec.is_empty()
            && matches!(&navigation.target, NavigationTarget::Container(_))
        {
            return;
        }
        // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#parse-a-url
        let Some(url) = self.navigation_url(initiator, navigation) else {
            return;
        };
        // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationStarted
        if frame == FrameId::MAIN {
            let history = if replace {
                MainNavigationHistory::Replace
            } else {
                MainNavigationHistory::Auto
            };
            // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation — the new document sees its own entry in history.length.
            let handling = if history == MainNavigationHistory::Auto {
                crate::protocol::HistoryHandling::Push
            } else {
                crate::protocol::HistoryHandling::Replace
            };
            self.runtime
                .shared
                .lock()
                .history
                .expect_commit(frame, handling);
            self.navigation_events.push((
                sequence,
                frame,
                BrowserEvent::MainNavigationStarted {
                    url: url.to_string(),
                    history,
                },
            ));
            return;
        }
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#javascript-protocol
        if url.scheme() == "javascript" {
            return;
        }
        self.record_frame_history(frame, navigation, &url, replace, sequence);
    }

    fn next_history_entry_id(&mut self) -> EntryId {
        let raw = self.next_history_entry;
        self.next_history_entry = self.next_history_entry.saturating_add(1);
        EntryId::new((1u64 << 63) | raw)
    }

    pub fn evict_history_entries(&mut self, entries: &[EntryId]) {
        for id in entries {
            self.entry_cache.remove(id);
        }
    }

    fn record_frame_history(
        &mut self,
        frame: FrameId,
        navigation: &FrameNavigation,
        url: &Url,
        replace: bool,
        sequence: u64,
    ) {
        if frame == FrameId::MAIN {
            return;
        }
        if !self.runtime.shared.lock().history.is_commit_pending(frame)
            && let Some((entry_id, entry)) = self.pending_entries.remove(&frame)
        {
            self.entry_cache.insert(entry_id, entry);
        }
        let entry = self.history_entry(frame, navigation, url);
        let pending = matches!(url.scheme(), "http" | "https");
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
        {
            let handling = if replace {
                crate::protocol::HistoryHandling::Replace
            } else {
                crate::protocol::HistoryHandling::Push
            };
            let history = &mut self.runtime.shared.lock().history;
            if pending {
                history.expect_commit(frame, handling);
            } else {
                history.navigate(frame, handling);
            }
        }
        let entry_id = self.next_history_entry_id();
        *self.frame_nav_gen.entry(frame).or_insert(0) += 1;
        if pending {
            self.pending_entries.insert(frame, (entry_id, entry));
        } else {
            self.pending_entries.remove(&frame);
            self.entry_cache.insert(entry_id, entry);
        }
        self.navigation_events.push((
            sequence,
            frame,
            BrowserEvent::NavigationStarted {
                url: url.to_string(),
                replace,
                entry: entry_id,
                pending,
            },
        ));
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#session-history-entry
    fn history_entry(
        &self,
        frame: FrameId,
        navigation: &FrameNavigation,
        url: &Url,
    ) -> FrameHistoryEntry {
        let state = (url.scheme() == "about" && matches!(url.path(), "blank" | "srcdoc"))
            .then(|| self.frames.get(&frame).map(Document::local_document_state))
            .flatten();
        FrameHistoryEntry {
            navigation: Some(navigation.clone()),
            state,
        }
    }

    fn next_event_sequence(&self) -> u64 {
        let sequence = self.runtime.event_seq.get();
        self.runtime.event_seq.set(sequence.wrapping_add(1));
        sequence
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#tn-session-history-traversal-queue — a snapshot that misses a change this renderer made is stale, and the browser sends another after it sees the change.
    fn adopt_joint_history(&mut self, snapshot: &crate::protocol::JointHistorySnapshot) -> bool {
        let unpublished = self.runtime.shared.lock().has_removed_frames()
            || self
                .pending_events
                .iter()
                .any(|(_, event)| event.changes_history())
            || self
                .navigation_events
                .iter()
                .any(|(_, _, event)| event.changes_history())
            || self.frames.values().any(Document::has_unpublished_history);
        !unpublished && self.runtime.shared.lock().history.adopt(snapshot)
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#apply-the-history-step
    fn install_frame_history(
        &mut self,
        frame: FrameId,
        entry: EntryId,
        url: &str,
        history: &crate::protocol::HistorySnapshot,
        step: &FrameHistoryStep,
    ) {
        if frame == FrameId::MAIN {
            return;
        }
        self.pending_entries.remove(&frame);
        self.runtime.shared.lock().history.cancel_commit(frame);
        if let Some(document) = self.frames.get_mut(&frame) {
            document.cancel_frame_navigation();
        }
        // https://fetch.spec.whatwg.org/#concept-request-reload-navigation-flag
        // https://fetch.spec.whatwg.org/#concept-request-history-navigation-flag
        let (kind, cache, resource) = match step {
            FrameHistoryStep::SameDocument => {
                if let Some(document) = self.frames.get_mut(&frame) {
                    let _ = document.traverse_history(url, history);
                }
                return;
            }
            FrameHistoryStep::Traverse => (
                NavigationKind::Traverse,
                net::RequestCache::ForceCache,
                None,
            ),
            FrameHistoryStep::Reload {
                cache, resource, ..
            } => (NavigationKind::Reload, *cache, resource.clone()),
        };
        let payload = resource.unwrap_or_else(NavigationPayload::get);
        let cached = self
            .entry_cache
            .get(&entry)
            .map(|entry| (entry.navigation.clone(), entry.state.clone()));
        let (embedder, container) = {
            let shared = self.runtime.shared.lock();
            (shared.tree.parent(frame), shared.tree.container(frame))
        };
        // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-creation-sandboxing-flags
        let sandbox = embedder
            .zip(container)
            .and_then(|(embedder, container)| {
                let embedder = self.frames.get(&embedder)?;
                Some(crate::document::sandboxing_flags(
                    &embedder.world(),
                    container,
                ))
            })
            .unwrap_or_default();
        let Some((navigation, state)) = cached else {
            if !url.is_empty()
                && let Ok(parsed) = Url::parse(url)
                && matches!(parsed.scheme(), "http" | "https" | "about")
            {
                let mut navigation =
                    FrameNavigation::get(NavigationTarget::Frame(frame), String::new());
                navigation.request(url, payload);
                navigation.sandbox = sandbox;
                navigation.cache = cache;
                navigation.kind = kind;
                navigation.restore.clone_from(&history.restore);
                self.navigate_frame(frame, embedder.unwrap_or(frame), &navigation);
                return;
            }
            if let Some(document) = self.frames.get_mut(&frame) {
                let _ = document.traverse_history(url, history);
            }
            return;
        };
        if let Some(mut state) = state {
            state.sandbox = sandbox;
            let Some(document) = self.frames.get_mut(&frame) else {
                return;
            };
            let srcdoc = navigation
                .as_ref()
                .and_then(|navigation| navigation.srcdoc.as_deref());
            document.restore_local_document(&state, srcdoc);
            document.restore(&history.restore);
            if let (Some(embedder), Some(container)) = (embedder, container) {
                self.mark_frame_load_pending(container, embedder);
            }
            if let Some(container) = container {
                self.publish_frame_document(container, frame);
            }
        } else if let Some(mut navigation) = navigation {
            // https://w3c.github.io/webappsec-referrer-policy/#determine-requests-referrer
            if let NavigationReferrer::Client { policy } = &mut navigation.referrer {
                *policy = None;
            }
            // https://html.spec.whatwg.org/multipage/browsing-the-web.html#attempt-to-populate-the-history-entry's-document — from the URL and the resource of the entry, which can differ from those the navigation asked for.
            if navigation.srcdoc.is_none() {
                navigation.request(url, payload);
            }
            navigation.sandbox = sandbox;
            navigation.cache = cache;
            navigation.kind = kind;
            navigation.restore.clone_from(&history.restore);
            self.navigate_frame(frame, embedder.unwrap_or(frame), &navigation);
        } else if let Some(document) = self.frames.get_mut(&frame) {
            document.set_history_state(history.restore.state.clone());
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#restore-persisted-state — a document loaded without a response takes the state from the navigation.
    fn restore_local_entry(&mut self, frame: FrameId, navigation: &FrameNavigation) {
        if let Some(document) = self.frames.get_mut(&frame) {
            document.restore(&navigation.restore);
        }
    }

    fn frame_mut(&mut self, frame: FrameId) -> Result<&mut Document, TabError> {
        self.frames
            .get_mut(&frame)
            .ok_or(TabError::UnknownFrame { frame: frame.get() })
    }

    pub fn mount_frame(&mut self, frame: FrameId, mount: &Mount) -> Result<(), TabError> {
        if frame == FrameId::MAIN {
            self.init_scripts
                .borrow_mut()
                .clone_from(&mount.head.init_scripts);
            self.bindings.borrow_mut().clone_from(&mount.head.bindings);
            self.set_time_zone(match &mount.tab.time_zone {
                Some(zone) => Override::Set(zone.clone()),
                None => Override::Clear,
            });
            self.runtime
                .emulation
                .borrow_mut()
                .clone_from(&mount.tab.emulation);
            *self.runtime.page_state.borrow_mut() = mount.tab.page;
        }
        self.remove_descendants(frame);
        self.release_frame_workers(frame);
        if frame == FrameId::MAIN {
            self.runtime
                .shared
                .lock()
                .history
                .mount(&mount.head.history.joint);
        }
        self.frame_mut(frame)?.mount(mount);
        self.reconcile_frames();
        Ok(())
    }

    pub fn open_body(
        &mut self,
        frame: FrameId,
        head: &ResponseHead,
        tab: &crate::protocol::TabState,
    ) -> Result<(), TabError> {
        if frame == FrameId::MAIN {
            self.init_scripts
                .borrow_mut()
                .clone_from(&head.init_scripts);
            // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding — a streamed document needs the bindings its init scripts may call.
            self.bindings.borrow_mut().clone_from(&head.bindings);
            self.set_time_zone(match &tab.time_zone {
                Some(zone) => Override::Set(zone.clone()),
                None => Override::Clear,
            });
            self.runtime
                .emulation
                .borrow_mut()
                .clone_from(&tab.emulation);
            *self.runtime.page_state.borrow_mut() = tab.page;
        }
        self.remove_descendants(frame);
        self.release_frame_workers(frame);
        if frame == FrameId::MAIN {
            self.runtime
                .shared
                .lock()
                .history
                .mount(&head.history.joint);
        }
        let document = self.frame_mut(frame)?;
        // https://w3c.github.io/hr-time/#dfn-time-origin
        if frame == FrameId::MAIN {
            document.begin_navigation();
        }
        document.set_history_state(head.history.restore.state.clone());
        // https://html.spec.whatwg.org/multipage/document-lifecycle.html#initialise-the-document-object
        document.set_document_referrer(head.referrer.clone());
        document.install_tab_state(tab);
        document.install_head(head, None);
        Ok(())
    }

    pub fn write_body(&mut self, frame: FrameId, bytes: &[u8]) -> Result<(), TabError> {
        self.frame_mut(frame)?.write_body(bytes);
        self.reconcile_frames();
        Ok(())
    }

    pub fn end_body(&mut self, frame: FrameId) -> Result<(), TabError> {
        self.frame_mut(frame)?.end_body();
        self.reconcile_frames();
        Ok(())
    }

    pub fn abort_body(&mut self, frame: FrameId) -> Result<(), TabError> {
        self.frame_mut(frame)?.abort_body();
        self.reconcile_frames();
        Ok(())
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#stop-document-loading
    pub fn stop_loading(&mut self, frame: FrameId) -> Result<(), TabError> {
        self.frame_mut(frame)?.stop_loading();
        self.reconcile_frames();
        Ok(())
    }

    // https://html.spec.whatwg.org/multipage/input.html#common-input-element-apis:show-the-picker,-if-applicable
    pub fn cancel_file_picker(&mut self, frame: FrameId, picker: u64) -> Result<(), TabError> {
        self.frame_mut(frame)?.cancel_file_picker(picker);
        self.reconcile_frames();
        Ok(())
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
    pub fn prompt_to_unload(&mut self, frame: FrameId) -> UnloadCheck {
        if let Some(document) = self.frames.get_mut(&frame) {
            document.adopt_js_work();
        }
        let check = self.check_unload(frame);
        if check == UnloadCheck::Canceled
            && let Some(document) = self.frames.get(&frame)
        {
            document.world().borrow().win().closing.set(false);
        }
        check
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#definitely-close
    pub fn unload(&mut self, frame: FrameId) {
        let navigables = self.navigable_subtree(frame);
        for navigable in navigables {
            if let Some(document) = self.frames.get_mut(&navigable) {
                document.fire_unload();
            }
        }
        self.reconcile_frames();
        // https://html.spec.whatwg.org/multipage/document-sequences.html#definitely-close — the unloaded window loses its browsing context now, before the browser has removed the tab, so its opener sees `opener` as null.
        if frame == FrameId::MAIN {
            self.forget_own_window();
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled — Chromium fires beforeunload on every frame in the tree and shows the user one prompt for all of them.
    fn check_unload(&mut self, frame: FrameId) -> UnloadCheck {
        let navigables = self.navigable_subtree(frame);
        let mut check = UnloadCheck::Continue;
        let mut prompted = false;
        for navigable in navigables {
            let Some(document) = self.frames.get_mut(&navigable) else {
                continue;
            };
            if !document.fire_beforeunload() || prompted {
                continue;
            }
            prompted = true;
            let outcome = self.runtime.services.user_prompt(
                navigable,
                crate::protocol::PromptKind::BeforeUnload,
                "",
                None,
            );
            if outcome == crate::protocol::PromptOutcome::Dismissed {
                check = UnloadCheck::Canceled;
            }
        }
        self.reconcile_frames();
        check
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#inclusive-descendant-navigables
    fn navigable_subtree(&self, frame: FrameId) -> Vec<FrameId> {
        let shared = self.runtime.shared.lock();
        let mut order = Vec::new();
        let mut pending = vec![frame];
        while let Some(next) = pending.pop() {
            order.push(next);
            pending.extend(shared.tree.children(next).iter().rev().copied());
        }
        order
    }

    #[must_use]
    pub fn frame_ids(&self) -> Vec<FrameId> {
        self.frames.keys().copied().collect()
    }

    pub fn eval_in(&mut self, frame: FrameId, source: &str) -> Result<String, TabError> {
        let result = self.frame_mut(frame)?.eval(source);
        self.reconcile_frames();
        result
    }

    pub fn execute_remote_in(
        &mut self,
        frame: FrameId,
        source: crate::ScriptSource<&str>,
        timeout: Option<Duration>,
    ) -> Result<RemoteValue, TabError> {
        let result = self.frame_mut(frame)?.execute_remote(source, timeout);
        self.reconcile_frames();
        result
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — the browser knows the extension worker id, and the engine maps it to the local worker it spawned
    pub fn start_service_worker_execute(
        &mut self,
        id: u64,
        worker: u64,
        source: crate::ScriptSource<&str>,
        timeout: Option<Duration>,
    ) -> Result<(), TabError> {
        let Some(local) = self.service_workers.get(&worker).copied() else {
            return Err(TabError::UnknownWorker { worker });
        };
        self.start_worker_execute(id, local, source, timeout)
    }

    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate
    pub fn start_worker_execute(
        &mut self,
        id: u64,
        worker: WorkerId,
        source: crate::ScriptSource<&str>,
        timeout: Option<Duration>,
    ) -> Result<(), TabError> {
        let unknown = TabError::UnknownWorker {
            worker: worker.get(),
        };
        if !matches!(
            source,
            crate::ScriptSource::DriverEval(_) | crate::ScriptSource::BrowserStrict(_)
        ) {
            return Err(unknown);
        }
        let deadline = timeout.map(crate::document::remote_script_deadline);
        if !self.runtime.worker_dir.send(
            worker,
            WorkerCommand::Execute {
                id,
                source: source.into_owned(),
                deadline,
            },
        ) {
            return Err(unknown);
        }
        self.pending_worker_scripts
            .insert(id, PendingWorkerScript { worker, deadline });
        Ok(())
    }

    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate
    pub fn take_worker_script_results(&mut self) -> Vec<(u64, Result<RemoteValue, TabError>)> {
        std::mem::take(&mut self.worker_script_results)
    }

    pub fn set_viewport(&mut self, frame: FrameId, viewport: Viewport) -> Result<(), TabError> {
        if frame == FrameId::MAIN {
            let frames: Vec<FrameId> = self.frames.keys().copied().collect();
            for id in frames {
                if let Some(document) = self.frames.get_mut(&id) {
                    document.set_viewport(viewport);
                }
            }
            return Ok(());
        }
        self.frame_mut(frame)?.set_viewport(viewport);
        Ok(())
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setUserAgentOverride
    pub fn set_identity(&mut self, identity: net::ValidIdentity) {
        self.runtime.set_identity(identity);
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setTimezoneOverride
    // https://tc39.es/ecma262/#sec-systemtimezoneidentifier
    pub fn set_time_zone(&mut self, override_: Override<crate::protocol::TimeZone>) {
        match override_ {
            Override::Set(zone) => self.runtime.js_runtime.set_time_zone(zone),
            Override::Clear => self
                .runtime
                .js_runtime
                .set_time_zone(crate::protocol::TimeZone::host()),
        }
    }

    // https://tc39.es/ecma262/#sec-math.random
    pub fn reseed_random(&self, seed: u64) {
        self.js_runtime
            .reseed_random(crate::derive_random_seed(seed, 0));
        let mut index = 1;
        for worker in self.inline_workers.values() {
            worker.reseed_random(crate::derive_random_seed(seed, index));
            index += 1;
        }
        self.runtime.worker_dir.with_workers(|workers| {
            for (id, worker) in workers.iter_mut() {
                if self.inline_workers.contains_key(id) {
                    continue;
                }
                worker.send_reseed_random(crate::derive_random_seed(seed, index));
                index += 1;
            }
        });
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#system-visibility-state
    pub fn set_page_state(&mut self, state: crate::protocol::PageState) {
        let previous = *self.runtime.page_state.borrow();
        if previous == state {
            return;
        }
        *self.runtime.page_state.borrow_mut() = state;
        if previous.hidden != state.hidden {
            let frames: Vec<FrameId> = self.frames.keys().copied().collect();
            for frame in frames {
                if let Some(document) = self.frames.get_mut(&frame) {
                    document.report_visibility_change();
                }
            }
            self.reconcile_frames();
        }
    }

    // https://w3c.github.io/webdriver-bidi/#module-emulation
    pub fn set_emulation(&mut self, emulation: crate::protocol::Emulation) {
        if *self.runtime.emulation.borrow() == emulation {
            return;
        }
        *self.runtime.emulation.borrow_mut() = emulation;
        let frames: Vec<FrameId> = self.frames.keys().copied().collect();
        for frame in frames {
            if let Some(document) = self.frames.get_mut(&frame) {
                document.report_emulation_changes();
            }
        }
        self.reconcile_frames();
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-addScriptToEvaluateOnNewDocument
    pub fn add_init_script(
        &mut self,
        id: crate::InitScriptId,
        source: &std::sync::Arc<crate::ScriptSource>,
        timing: ScriptInstallTiming,
    ) {
        {
            let mut scripts = self.init_scripts.borrow_mut();
            if scripts.iter().any(|(script_id, _)| *script_id == id) {
                return;
            }
            scripts.push((id, std::sync::Arc::clone(source)));
        }
        if timing == ScriptInstallTiming::OnlyNextDocument {
            return;
        }
        let frames: Vec<FrameId> = self.frames.keys().copied().collect();
        for frame in frames {
            if let Some(document) = self.frames.get_mut(&frame) {
                document.run_init_script(source);
            }
        }
    }

    pub fn remove_init_script(&mut self, id: crate::InitScriptId) {
        self.init_scripts
            .borrow_mut()
            .retain(|(script_id, _)| *script_id != id);
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding
    pub fn add_binding(&mut self, name: &str, timing: ScriptInstallTiming) {
        if !self.bindings.borrow().iter().any(|binding| binding == name) {
            self.bindings.borrow_mut().push(name.to_owned());
        }
        if timing == ScriptInstallTiming::OnlyNextDocument {
            return;
        }
        let frames: Vec<FrameId> = self.frames.keys().copied().collect();
        for frame in frames {
            if let Some(document) = self.frames.get_mut(&frame) {
                document.run_binding(name);
            }
        }
    }

    pub fn insert_content_css(
        &mut self,
        frame: FrameId,
        id: u64,
        css: &str,
        origin: ::extensions::StyleOrigin,
    ) -> Result<(), TabError> {
        self.frame_mut(frame)?.insert_content_css(id, css, origin);
        Ok(())
    }

    pub fn remove_content_css(&mut self, frame: FrameId, id: u64) -> Result<(), TabError> {
        self.frame_mut(frame)?.remove_content_css(id);
        Ok(())
    }

    pub fn content_size(&mut self, frame: FrameId) -> Result<(f32, f32), TabError> {
        Ok(self.frame_mut(frame)?.content_size())
    }

    #[must_use]
    pub fn schedule_state(&self) -> crate::ScheduleState {
        let now = self.runtime.now();
        let pending_dials = self.pending_dials();
        let active_workers = self.has_active_workers();
        // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — a page turn reports only the task and worker work it can run now, so a continuously animating page does not look like a busy task queue.
        let next_task_nanos = if self.has_ready_task_work() {
            Some(0)
        } else {
            self.next_task_deadline()
                .map(|deadline| nanos_until(now, deadline))
        };
        // https://html.spec.whatwg.org/multipage/webappapis.html#rendering-opportunity
        let next_frame_nanos = self
            .frame_deadline()
            .map(|deadline| nanos_until(now, deadline));
        crate::ScheduleState {
            pending_dials,
            active_workers,
            next_task_nanos,
            next_frame_nanos,
            pending_images: self.has_pending_images(),
        }
    }

    fn has_new_frames(&self) -> bool {
        self.frames.values().any(Document::has_new_frames)
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — runnable tasks and due worker timers, without the rendering step that has its own deadline.
    fn has_ready_task_work(&self) -> bool {
        let now = self.runtime.now();
        let epoch = self.runtime.animation_epoch;
        self.has_new_frames()
            || self.frames.values().any(Document::has_ready_work)
            || self.runtime.worker_dir.has_pending_inline()
            || self
                .inline_workers
                .values()
                .any(|worker| worker.has_ready_work(now))
            || self.runtime.worker_dir.with_workers(|workers| {
                workers
                    .values()
                    .any(|worker| worker.has_due_timer(now, epoch))
            })
            || self.runtime.has_worker_requests()
            || !self.runtime.shared.lock().deliveries.is_empty()
            || !self.pending_unloads.is_empty()
    }

    pub fn document_state(&self, frame: FrameId) -> Result<crate::DocumentLoadState, TabError> {
        let document = self
            .frames
            .get(&frame)
            .ok_or(TabError::UnknownFrame { frame: frame.get() })?;
        let world = document.world();
        let world = world.borrow();
        Ok(crate::DocumentLoadState {
            ready_state: world.main_ready_state(),
            url: world.doc().document_url.as_str().to_owned(),
            origin: crate::protocol::SerializedOrigin::from(&world.doc().origin),
        })
    }

    pub fn document_generation(&self, frame: FrameId) -> Result<u64, TabError> {
        let document = self
            .frames
            .get(&frame)
            .ok_or(TabError::UnknownFrame { frame: frame.get() })?;
        let world = document.world();
        let world = world.borrow();
        let generation = world
            .main_document_id()
            .ok_or(TabError::RendererUnavailable {
                message: "no document loaded".into(),
            })?;
        Ok(u64::from(generation))
    }

    pub fn dom(
        &mut self,
        frame: FrameId,
        request: &crate::DomRequest,
    ) -> Result<crate::DomReply, TabError> {
        self.frame_mut(frame)?.dom(request)
    }

    // https://w3c.github.io/webdriver/#dfn-get-coordinates-relative-to-an-origin
    pub fn resolve_action_origin(
        &mut self,
        frame: FrameId,
        origin: &crate::ActionOrigin,
        offset: [f64; 2],
        pointer_id: Option<&str>,
    ) -> Result<Result<crate::ResolvedActionOrigin, crate::ActionOriginError>, TabError> {
        self.frame_mut(frame)?
            .resolve_action_origin(origin, offset, pointer_id)
    }

    fn encode_screenshot_bytes(
        rgba: &[u8],
        output: &::paint::RasterOutput,
        format: crate::protocol::ScreenshotFormat,
        current_seq: u64,
        mut jpeg_cache: Option<(jpeg::RowCache, u64)>,
    ) -> Result<(Vec<u8>, Option<jpeg::RowCache>), TabError> {
        match format {
            crate::protocol::ScreenshotFormat::Jpeg { quality } => {
                let opts = crate::render::screenshot_jpeg_options(quality);
                let reused = if let Some((mut rc, prev_seq)) = jpeg_cache
                    .take()
                    .filter(|(rc, _)| rc.matches(output.width, output.height, opts))
                {
                    let consecutive = prev_seq.wrapping_add(1) == current_seq;
                    let enc = if consecutive
                        && !output.full_frame
                        && output.scroll_dx == 0
                        && output.scroll_dy == 0
                    {
                        let dirty_y: Vec<(u32, u32)> = output
                            .dirty_rects
                            .iter()
                            .map(|r| (r.y, r.bottom()))
                            .collect();
                        rc.encode_dirty_bands(rgba, &dirty_y).map(<[u8]>::to_vec)
                    } else {
                        rc.encode_reusing(rgba).map(<[u8]>::to_vec)
                    };
                    enc.map(|b| (b, Some(rc)))
                } else if let Some(rc) =
                    jpeg::RowCache::encode(rgba, output.width, output.height, opts)
                {
                    let b = rc.bytes().to_vec();
                    Some((b, Some(rc)))
                } else {
                    None
                };
                if let Some(pair) = reused {
                    Ok(pair)
                } else {
                    let b =
                        jpeg::encode(rgba, output.width, output.height, opts).ok_or_else(|| {
                            TabError::Render {
                                message: crate::render::RenderError::Encode.to_string(),
                            }
                        })?;
                    Ok((b, None))
                }
            }
            other => {
                let b = crate::render::encode_rgba(rgba, output.width, output.height, other)
                    .map_err(|error| TabError::Render {
                        message: error.to_string(),
                    })?;
                Ok((b, None))
            }
        }
    }

    pub fn screenshot_frame(
        &mut self,
        frame: FrameId,
        request: &crate::ScreenshotRequest,
    ) -> Result<Vec<u8>, TabError> {
        // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-captureScreenshot
        self.prepare_render_opportunity();
        if request.render.clip.is_some() {
            let image = self.paint_frame(frame, &request.render)?;
            return crate::render::encode_screenshot(&image, request.format).map_err(|error| {
                TabError::Render {
                    message: error.to_string(),
                }
            });
        }
        let (css_width, css_height) = capture_sides(
            request.render.viewport_width,
            request.render.viewport_height,
        )?;
        let (width, height) = {
            let document = self
                .frames
                .get(&frame)
                .ok_or(TabError::UnknownFrame { frame: frame.get() })?;
            Viewport::new(css_width, css_height, document.viewport.device_scale_factor)
                .physical_size()
        };
        let generation = self.paint_generation_for(frame);
        if let (Some(cache), Some(current_gen)) =
            (self.screenshot_cache.as_ref(), generation.as_ref())
            && cache.frame == frame
            && cache.width == width
            && cache.height == height
            && cache.omit_background == request.render.omit_background
            && cache.format == request.format
            && &cache.generation == current_gen
        {
            return Ok(cache.bytes.clone());
        }
        let (output, _) = self.paint_frame_incremental(frame, &request.render)?;
        let current_seq = self.scene.paint_seq();
        let generation = self.paint_generation_for(frame);
        let rgba = self.scene.pixels();
        let jpeg_cache = self.screenshot_cache.take().and_then(|c| {
            let prev_seq = c.paint_seq;
            c.jpeg_cache.map(|rc| (rc, prev_seq))
        });
        let (bytes, next_jpeg_cache) =
            Self::encode_screenshot_bytes(rgba, &output, request.format, current_seq, jpeg_cache)?;
        if let Some(current_gen) = generation {
            self.screenshot_cache = Some(ScreenshotCache {
                frame,
                width: output.width,
                height: output.height,
                omit_background: request.render.omit_background,
                format: request.format,
                generation: current_gen,
                paint_seq: current_seq,
                bytes: bytes.clone(),
                jpeg_cache: next_jpeg_cache,
            });
        }
        Ok(bytes)
    }

    pub fn render_frame(
        &mut self,
        frame: FrameId,
        request: &crate::RenderRequest,
    ) -> Result<crate::RgbaImage, TabError> {
        // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-captureScreenshot
        // https://html.spec.whatwg.org/multipage/webappapis.html#rendering-opportunity — a requested paint is a rendering opportunity, so it consumes one rendering update and then paints what that update produced.
        self.prepare_render_opportunity();
        self.paint_frame(frame, request)
    }

    pub fn render_frame_delta(
        &mut self,
        frame: FrameId,
        request: &crate::RenderRequest,
    ) -> Result<crate::FrameDelta, TabError> {
        self.prepare_render_opportunity();
        let (output, _) = self.paint_frame_incremental(frame, request)?;
        Ok(self.scene.copy_delta(&output))
    }

    fn prepare_render_opportunity(&mut self) {
        self.update_rendering();
        // https://drafts.csswg.org/css-contain-2/#proximity-to-the-viewport — contents that came close to the viewport show one update later, so the paint waits for that update
        if self
            .frames
            .values()
            .any(crate::document::Document::shows_more_contents_next_update)
        {
            self.update_rendering();
        }
    }

    pub(crate) fn paint_frame(
        &mut self,
        frame: FrameId,
        request: &crate::RenderRequest,
    ) -> Result<crate::RgbaImage, TabError> {
        let (_, viewport) = self.paint_frame_incremental(frame, request)?;
        let image = self.scene.copy_image();
        crop(image, request, viewport.device_scale_factor.get())
    }

    pub(crate) fn paint_frame_incremental(
        &mut self,
        frame: FrameId,
        request: &crate::RenderRequest,
    ) -> Result<(::paint::RasterOutput, Viewport), TabError> {
        let (css_width, css_height) =
            capture_sides(request.viewport_width, request.viewport_height)?;
        let document = self
            .frames
            .get(&frame)
            .ok_or(TabError::UnknownFrame { frame: frame.get() })?;
        let viewport = Viewport::new(css_width, css_height, document.viewport.device_scale_factor);
        let previous = document.viewport;
        let (width, height) = viewport.physical_size();
        let sub_document_scenes =
            self.sub_document_scenes(frame, viewport.device_scale_factor.get());
        let world = document.world();
        let (output, passes) = {
            let world = world.borrow();
            let doc_id = world.main_document_id().unwrap_or(0);
            let Some(mut parsed) = world.main_document_mut() else {
                return Err(TabError::RendererUnavailable {
                    message: "no document to render".into(),
                });
            };
            let resized = previous != viewport;
            if resized {
                parsed
                    .document
                    .base
                    .set_viewport(crate::document::layout_viewport(viewport));
            }
            sync_canvas_images(&world, &mut parsed.view_mut());
            let mut passes = crate::render::resolve_until_settled(
                &mut parsed.base_mut(),
                world.runtime.animation_seconds(),
            );
            parsed.doc_mut().sync_highlights();
            let provider = sub_document_scenes.provider(frame);
            let painted = self.scene.paint_incremental(
                crate::render::PaintTarget {
                    frame,
                    doc_id,
                    width,
                    height,
                    scale: viewport.device_scale_factor.get(),
                    omit_background: request.omit_background,
                },
                &mut parsed.base_mut(),
                Some(&provider),
            );
            if resized {
                parsed
                    .document
                    .base
                    .set_viewport(crate::document::layout_viewport(previous));
                passes += crate::render::resolve_until_settled(
                    &mut parsed.base_mut(),
                    world.runtime.animation_seconds(),
                );
            }
            let output = painted.map_err(|error| TabError::Render {
                message: error.to_string(),
            })?;
            (output, passes)
        };
        if passes > 0
            && let Some(document) = self.frames.get_mut(&frame)
        {
            document.bump_layout_epoch();
        }
        Ok((output, viewport))
    }

    pub fn take_events(&mut self) -> Result<Vec<(FrameId, RendererEvent)>, EventOverflow> {
        let mut events = Vec::new();
        for (&frame, document) in &mut self.frames {
            let pending = document.take_events()?;
            events.extend(pending.into_iter().map(|(seq, event)| (seq, frame, event)));
        }
        events.extend(
            std::mem::take(&mut self.navigation_events)
                .into_iter()
                .map(|(seq, frame, event)| (seq, frame, RendererEvent::Browser(event))),
        );
        events.sort_by_key(|(seq, _, _)| *seq);
        Ok(events
            .into_iter()
            .map(|(_, frame, event)| (frame, event))
            .collect())
    }

    pub fn take_renderer_events(&mut self) -> Result<Vec<(FrameId, RendererEvent)>, EventOverflow> {
        let mut out: Vec<(FrameId, RendererEvent)> = std::mem::take(&mut self.pending_events)
            .into_iter()
            .map(|(frame, event)| (frame, RendererEvent::Browser(event)))
            .collect();
        for (frame, event) in self.take_events()? {
            if frame != FrameId::MAIN
                && matches!(
                    &event,
                    RendererEvent::Browser(BrowserEvent::Navigated { .. })
                )
                && let Some((entry_id, entry)) = self.pending_entries.remove(&frame)
            {
                self.entry_cache.insert(entry_id, entry);
            }
            out.push((frame, event));
        }
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#tn-session-history-traversal-queue — the revision goes before the traversals, so the browser builds their snapshots knowing these changes.
        if out.iter().any(|(_, event)| event.changes_history()) {
            let revision = self.runtime.shared.lock().history.publish();
            out.push((
                FrameId::MAIN,
                RendererEvent::Browser(BrowserEvent::HistoryRevision { revision }),
            ));
        }
        out.extend(
            std::mem::take(&mut self.deferred_events)
                .into_iter()
                .map(|(frame, event)| (frame, RendererEvent::Browser(event))),
        );
        Ok(out)
    }

    pub fn take_browser_events(&mut self) -> Result<Vec<(FrameId, BrowserEvent)>, EventOverflow> {
        Ok(self
            .take_renderer_events()?
            .into_iter()
            .filter_map(|(frame, event)| event.into_browser().map(|event| (frame, event)))
            .collect())
    }

    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate
    pub fn add_js_waiter(
        &mut self,
        id: u64,
        target: ExecutionTarget,
        source: crate::protocol::ScriptSource,
    ) -> Result<(), TabError> {
        match target {
            ExecutionTarget::Frame(frame) => {
                self.js_waiters.push(FrameJsWaiter { id, frame, source });
            }
            ExecutionTarget::Worker(worker) => {
                if !matches!(
                    source,
                    crate::ScriptSource::DriverEval(_) | crate::ScriptSource::BrowserStrict(_)
                ) {
                    return Err(TabError::UnknownWorker {
                        worker: worker.get(),
                    });
                }
                if !self
                    .runtime
                    .worker_dir
                    .send(worker, WorkerCommand::AddJsWaiter { id, source })
                {
                    return Err(TabError::UnknownWorker {
                        worker: worker.get(),
                    });
                }
                self.worker_js_waiters.insert(id, worker);
            }
        }
        Ok(())
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-concept — the browser names a service worker by its registration-wide id, not by the renderer's worker id.
    pub fn add_service_worker_js_waiter(
        &mut self,
        id: u64,
        worker: u64,
        source: crate::protocol::ScriptSource,
    ) -> Result<(), TabError> {
        let Some(local) = self.service_workers.get(&worker).copied() else {
            return Err(TabError::UnknownWorker { worker });
        };
        self.add_js_waiter(id, ExecutionTarget::Worker(local), source)
    }

    pub fn cancel_js_waiter(&mut self, id: u64) {
        if let Some(worker) = self.worker_js_waiters.remove(&id) {
            self.runtime
                .worker_dir
                .send(worker, WorkerCommand::CancelJsWaiter { id });
        }
        self.js_waiters.retain(|waiter| waiter.id != id);
    }

    pub fn settle_js_waiters(&mut self) -> Vec<(u64, RemoteValue)> {
        if !self.js_waiters.is_empty() {
            self.reconcile_frames();
        }
        std::mem::take(&mut self.settled_waiters)
    }

    // https://w3c.github.io/webdriver-bidi/#await-a-promise — polled before queued navigations apply, so a settled promise is read while its realm is alive
    fn poll_js_waiters(&mut self) {
        let waiters = std::mem::take(&mut self.js_waiters);
        for waiter in waiters {
            let value = self
                .frames
                .get_mut(&waiter.frame)
                .map(|document| document.execute_remote(waiter.source.as_ref(), None));
            match value {
                Some(Ok(value @ (RemoteValue::Bool(true) | RemoteValue::String(_)))) => {
                    self.settled_waiters.push((waiter.id, value));
                }
                _ => self.js_waiters.push(waiter),
            }
        }
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    fn collect_retired_documents(&self) {
        self.js_runtime.collect();
        reclaim_retired_documents(&self.runtime.registry, &self.runtime.wrappers);
    }

    #[must_use]
    pub fn drain_ready(&mut self) -> bool {
        self.drain_ready_until(std::time::Instant::now() + crate::TURN_SCRIPT_BUDGET)
    }

    #[must_use]
    pub fn drain_ready_until(&mut self, deadline: std::time::Instant) -> bool {
        self.drain_ready_slice(deadline, deadline)
    }

    #[must_use]
    pub fn drain_ready_slice(
        &mut self,
        yield_deadline: std::time::Instant,
        script_deadline: std::time::Instant,
    ) -> bool {
        self.drain_ready_slice_yielding(yield_deadline, script_deadline, &mut || false)
    }

    #[must_use]
    pub fn drain_ready_slice_yielding(
        &mut self,
        yield_deadline: std::time::Instant,
        script_deadline: std::time::Instant,
        should_yield: &mut impl FnMut() -> bool,
    ) -> bool {
        // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#dom-iframe-contentdocument
        // https://html.spec.whatwg.org/multipage/webappapis.html#task-queue
        let _turn = self.runtime.open_turn(script_deadline);
        self.expire_worker_scripts();
        self.run_pending_unload_checks();
        self.reconcile_frames();
        if self.runtime.registry.borrow().retired.needs_collection() {
            self.collect_retired_documents();
        }
        let mut steps = 0_usize;
        let mut frames: Vec<FrameId> = Vec::new();
        loop {
            if self.runtime.stop.is_set() {
                return false;
            }
            // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — a slice that starts new frames can use up its time, so it still runs one task before it ends.
            if steps >= MAX_DRAIN_STEPS
                || steps > 0 && (std::time::Instant::now() >= yield_deadline || should_yield())
            {
                return self.has_ready_work();
            }
            steps += 1;
            self.drain_storage_events();
            let mut ran = false;
            frames.clear();
            frames.extend(self.frames.keys().copied());
            for &frame in &frames {
                if ran && std::time::Instant::now() >= yield_deadline {
                    return self.has_ready_work();
                }
                let more = self
                    .frames
                    .get_mut(&frame)
                    .is_some_and(Document::drain_step);
                if more {
                    ran = true;
                    self.reconcile_frames();
                }
                // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate — end the slice so the other window starts its navigation before this page's next task.
                if self
                    .runtime
                    .registry
                    .borrow_mut()
                    .take_navigations_outside(self.runtime.engine_id)
                {
                    return true;
                }
                // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationCommitted — end the slice so the host publishes the frame commit before the new document's scripts run.
                if self
                    .frames
                    .get(&frame)
                    .is_some_and(Document::has_pending_frame_install)
                {
                    return true;
                }
            }
            let unloads_pending = !self.pending_unloads.is_empty();
            self.run_pending_unload_checks();
            if unloads_pending {
                ran = true;
            }
            // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
            let now = self.runtime.now();
            let epoch = self.runtime.animation_epoch;
            // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering
            if self.update_rendering_if_due() {
                ran = true;
            }
            let mut workers_ran = self.drain_inline_workers(yield_deadline, script_deadline);
            self.runtime.worker_dir.with_workers(|workers| {
                for worker in workers.values_mut() {
                    if std::time::Instant::now() >= yield_deadline || should_yield() {
                        break;
                    }
                    if worker.wake_due_timer(now, epoch) {
                        workers_ran = true;
                    }
                }
            });
            if workers_ran {
                ran = true;
                self.reconcile_frames();
            }
            self.runtime.worker_dir.remove_closed();
            if !ran {
                if self.reconcile_frames() {
                    continue;
                }
                break;
            }
        }
        false
    }

    #[must_use]
    pub fn has_ready_work(&self) -> bool {
        // https://html.spec.whatwg.org/multipage/webappapis.html#rendering-opportunity
        self.rendering_due(self.runtime.now()) || self.has_ready_task_work()
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate — the unload check is a task of its own, so the script that started the navigation returns before the user is prompted.
    fn run_pending_unload_checks(&mut self) {
        for chosen in std::mem::take(&mut self.pending_unloads) {
            if !self.frames.contains_key(&chosen.frame) {
                continue;
            }
            if self.check_unload(chosen.frame) == UnloadCheck::Canceled {
                continue;
            }
            self.commit_navigation(&chosen);
            self.reconcile_frames();
        }
    }

    #[must_use]
    pub fn has_active_workers(&self) -> bool {
        self.runtime
            .worker_dir
            .with_workers(|workers| workers.values().any(WorkerHandle::is_active))
    }

    #[must_use]
    pub fn pending_dials(&self) -> usize {
        self.frames
            .values()
            .map(Document::pending_dials)
            .sum::<usize>()
            + self.runtime.shared.keepalive_fetches()
            + self.runtime.worker_dir.with_workers(|workers| {
                workers
                    .values()
                    .map(WorkerHandle::pending_dials)
                    .sum::<usize>()
            })
    }

    #[must_use]
    pub fn has_pending_images(&self) -> bool {
        self.frames.values().any(Document::has_pending_images)
    }

    pub fn receive_remote_window_message(
        &mut self,
        sender: crate::protocol::WindowId,
        message: crate::protocol::PostedMessage,
    ) {
        if let Some(document) = self.frames.get_mut(&FrameId::MAIN) {
            document.push_remote_message(sender, message);
        }
    }

    pub fn traverse_history(
        &mut self,
        url: &str,
        history: &crate::protocol::HistorySnapshot,
    ) -> Result<(), TabError> {
        self.adopt_joint_history(&history.joint);
        self.frame_mut(FrameId::MAIN)?
            .traverse_history(url, history)
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate-to-a-fragment
    pub fn navigate_fragment(&mut self, url: &str) -> Result<(), TabError> {
        let url = Url::parse(url).map_err(|_| TabError::InvalidUrl { spec: url.into() })?;
        let document = self
            .frames
            .get_mut(&FrameId::MAIN)
            .ok_or(TabError::UnknownFrame {
                frame: FrameId::MAIN.get(),
            })?;
        document.navigate_fragment(&url, false);
        Ok(())
    }

    pub fn set_history(
        &mut self,
        snapshot: &crate::protocol::JointHistorySnapshot,
        states: &[(FrameId, Option<String>)],
    ) {
        if !self.adopt_joint_history(snapshot) {
            return;
        }
        for (frame, state) in states {
            if let Some(document) = self.frames.get_mut(frame) {
                document.update_history_state(state.clone());
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
    pub fn navigate_frame_to(&mut self, frame: FrameId, spec: &str) -> Result<(), TabError> {
        if !self.frames.contains_key(&frame) {
            return Err(TabError::UnknownFrame { frame: frame.get() });
        }
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
        if self.check_unload(frame) == UnloadCheck::Canceled {
            return Err(TabError::NavigationCanceled);
        }
        let blob = self
            .frames
            .get(&frame)
            .and_then(|document| document.blob_url_entry(spec));
        let navigation =
            FrameNavigation::get(NavigationTarget::Frame(frame), spec.to_owned()).with_blob(blob);
        self.cancel_lazy_navigation(frame);
        if let Some(chosen) = self.choose_navigable(frame, navigation) {
            self.commit_navigation(&chosen);
        }
        Ok(())
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#traverse-the-history-by-a-delta
    pub fn traverse_frame_history(
        &mut self,
        frame: FrameId,
        entry: EntryId,
        url: &str,
        history: &crate::protocol::HistorySnapshot,
        step: &FrameHistoryStep,
    ) -> Result<bool, TabError> {
        if !self.frames.contains_key(&frame) {
            return Err(TabError::UnknownFrame { frame: frame.get() });
        }
        // https://github.com/whatwg/html/issues/11562 — drop a document-queued reload that a later navigation in this frame has already superseded.
        if let FrameHistoryStep::Reload {
            generation: Some(generation),
            ..
        } = step
            && self.frame_nav_gen.get(&frame).copied().unwrap_or(0) != *generation
        {
            return Ok(false);
        }
        self.adopt_joint_history(&history.joint);
        self.install_frame_history(frame, entry, url, history, step);
        Ok(true)
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#apply-the-history-step
    pub fn finish_history_traversals(&mut self, traversals: &[u64]) {
        let history = &mut self.runtime.shared.lock().history;
        for traversal in traversals {
            history.finish_traversal(*traversal);
        }
    }

    // https://w3c.github.io/ServiceWorker/#extendableevent-interface
    pub fn receive_service_worker(
        &mut self,
        event: service_workers::ServiceWorkerEvent,
        client: Option<ExecutionTarget>,
    ) {
        use service_workers::ServiceWorkerEvent;
        match event {
            ServiceWorkerEvent::Start {
                worker,
                script_url,
                scope,
                worker_type,
                script_fetch,
            } => self.start_service_worker(
                &script_url,
                worker_type,
                crate::worker::ServiceWorkerContext {
                    worker,
                    scope,
                    script_fetch,
                },
            ),
            ServiceWorkerEvent::Install { worker, .. }
            | ServiceWorkerEvent::Activate { worker, .. }
            | ServiceWorkerEvent::Message { worker, .. } => {
                if let Some(local) = self.service_workers.get(&worker) {
                    self.runtime.worker_dir.send(
                        *local,
                        crate::worker::WorkerCommand::ServiceWorkerEvent(Box::new(event.clone())),
                    );
                }
            }
            ServiceWorkerEvent::Terminate { worker } => {
                if let Some(local) = self.service_workers.remove(&worker) {
                    self.runtime.worker_dir.terminate(local);
                }
            }
            ServiceWorkerEvent::Changed { .. }
            | ServiceWorkerEvent::Resolved { .. }
            | ServiceWorkerEvent::Rejected { .. }
            | ServiceWorkerEvent::Unregistered { .. }
            | ServiceWorkerEvent::Gone { .. } => {
                self.queue_service_worker_notice(&event);
            }
            ServiceWorkerEvent::ClientMessage { .. } => {
                self.queue_service_worker_notice_to(&event, client);
            }
            ServiceWorkerEvent::ControllerChanged { ref worker, .. } => {
                // https://w3c.github.io/ServiceWorker/#clients-claim-algorithm — update the client's active controller before subsequent activation notices run on parent frames, while still queuing controllerchange as a task on the target frame.
                let frame = self.service_worker_notice_frame(client);
                if let Some(document) = self.frames.get_mut(&frame)
                    && let Ok(json) = serde_json::to_string(&serde_json::json!({
                        "ControllerSet": { "worker": worker }
                    }))
                {
                    document.run_service_worker_notice(&json);
                }
                self.queue_service_worker_notice_to(&event, client);
            }
            // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport — a relayed port message posts from the transferred endpoint in this renderer, so its peer receives it in its own realm.
            ServiceWorkerEvent::PortMessage { .. } => {
                let endpoint = match &event {
                    ServiceWorkerEvent::PortMessage { endpoint, .. } => *endpoint,
                    _ => None,
                };
                match endpoint {
                    Some(endpoint) => {
                        let ServiceWorkerEvent::PortMessage { data, .. } = event else {
                            return;
                        };
                        let message = crate::messaging::SerializedMessage::new(data, Vec::new());
                        let mut shared = self.runtime.shared.lock();
                        let before = shared.deliveries.len();
                        let crate::messaging::Shared {
                            ports: table,
                            deliveries,
                            ..
                        } = &mut *shared;
                        table.post(endpoint, message, deliveries);
                        let woke = deliveries.len() > before;
                        drop(shared);
                        if woke {
                            self.runtime.wake.notify_one();
                        }
                    }
                    None => self.queue_service_worker_notice_to(&event, client),
                }
            }
        }
    }

    // https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm — the browser starts a worker with no document, so the script URL alone builds its global.
    fn start_service_worker(
        &mut self,
        script_url: &str,
        worker_type: service_workers::WorkerType,
        context: crate::worker::ServiceWorkerContext,
    ) {
        let worker = context.worker;
        if self.service_workers.contains_key(&worker) {
            return;
        }
        let Ok(url) = Url::parse(script_url) else {
            self.runtime
                .services
                .service_worker_script_loaded(worker, false);
            return;
        };
        let id = self.runtime.next_worker_id();
        let created = crate::worker::CreatedWorker::service_worker(
            id,
            &url,
            worker_type == service_workers::WorkerType::Module,
            context,
        );
        self.service_workers.insert(worker, id);
        self.runtime.worker_dir.spawn_worker(created);
    }

    fn queue_service_worker_notice(&mut self, event: &service_workers::ServiceWorkerEvent) {
        let Ok(json) = serde_json::to_string(event) else {
            return;
        };
        let scope = match event {
            service_workers::ServiceWorkerEvent::Changed { registration }
            | service_workers::ServiceWorkerEvent::Resolved { registration, .. } => {
                Some(registration.scope.as_str())
            }
            service_workers::ServiceWorkerEvent::Gone { scope } => Some(scope.as_str()),
            _ => None,
        };
        let origin = scope
            .and_then(|scope| Url::parse(scope).ok())
            .map(|url| url.origin());
        for document in self.frames.values_mut() {
            if let Some(origin) = &origin
                && document.world().borrow().doc().origin != *origin
            {
                continue;
            }
            document.push_service_worker_notice(json.clone());
        }
    }

    fn service_worker_notice_frame(&self, client: Option<ExecutionTarget>) -> FrameId {
        match client {
            Some(ExecutionTarget::Frame(frame)) if self.frames.contains_key(&frame) => frame,
            Some(ExecutionTarget::Frame(_) | ExecutionTarget::Worker(_)) | None => FrameId::MAIN,
        }
    }

    fn queue_service_worker_notice_to(
        &mut self,
        event: &service_workers::ServiceWorkerEvent,
        client: Option<ExecutionTarget>,
    ) {
        let Ok(json) = serde_json::to_string(event) else {
            return;
        };
        let frame = self.service_worker_notice_frame(client);
        if let Some(document) = self.frames.get_mut(&frame) {
            document.push_service_worker_notice(json);
        }
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#broadcasting-to-other-browsing-contexts
    pub fn receive_broadcast_message(
        &mut self,
        origin: &crate::protocol::StorageKey,
        name: &str,
        payload: &str,
        source: Option<u64>,
    ) {
        let message = crate::messaging::SerializedMessage::new(payload.to_owned(), Vec::new());
        for document in self.frames.values_mut() {
            // https://html.spec.whatwg.org/multipage/web-messaging.html#broadcasting-to-other-browsing-contexts
            if document.storage_key().as_ref() != Some(origin) {
                continue;
            }
            if !document.world().borrow().is_attached() {
                continue;
            }
            document.push_broadcast_message(
                origin.to_string(),
                name.to_owned(),
                message.clone(),
                source,
            );
        }
        let origin_string = origin.to_string();
        self.runtime.worker_dir.with_workers(|workers| {
            for worker in workers.values_mut() {
                if !worker.has_origin(origin.origin()) {
                    continue;
                }
                worker.queue_broadcast(
                    origin_string.clone(),
                    name.to_owned(),
                    message.clone(),
                    source,
                );
            }
        });
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#broadcasting-to-other-browsing-contexts
    fn broadcast_local(
        &mut self,
        origin: &url::Origin,
        name: &str,
        message: &crate::messaging::SerializedMessage,
        channel: u64,
    ) {
        let origin_string = origin.unicode_serialization();
        for document in self.frames.values_mut() {
            let world = document.world();
            if world.borrow().doc().origin != *origin || !world.borrow().is_attached() {
                continue;
            }
            document.push_broadcast_message(
                origin_string.clone(),
                name.to_owned(),
                message.clone(),
                Some(channel),
            );
        }
        self.runtime.worker_dir.with_workers(|workers| {
            for worker in workers.values_mut() {
                if !worker.has_origin(origin) {
                    continue;
                }
                worker.queue_broadcast(
                    origin_string.clone(),
                    name.to_owned(),
                    message.clone(),
                    Some(channel),
                );
            }
        });
    }

    pub fn receive_storage_event(&mut self, event: PendingStorageEvent) {
        self.runtime.pending_storage.borrow_mut().push(event);
    }

    // https://websockets.spec.whatwg.org/#feedback-from-the-protocol
    pub fn receive_websocket_event(
        &mut self,
        target: crate::protocol::WebSocketTarget,
        id: crate::protocol::WebSocketId,
        event: crate::protocol::WebSocketEvent,
    ) {
        match target {
            crate::protocol::WebSocketTarget::Document { frame, .. } => {
                if let Some(document) = self.frames.get_mut(&frame) {
                    document.push_websocket_event(target, id, event);
                }
            }
            crate::protocol::WebSocketTarget::Worker { worker } => {
                self.runtime.worker_dir.with_workers(|workers| {
                    if let Some(worker) = workers.get_mut(&worker) {
                        worker.queue_websocket_event(id, event);
                    }
                });
            }
        }
    }

    // https://developer.chrome.com/docs/extensions/reference/api — the browser owns extension state and pushes typed events back to every context of the extension, per extension. A worker reports the event when its event loop dispatches it, so a queued task keeps the worker alive meanwhile.
    pub fn receive_extension_event(
        &mut self,
        extension: &::extensions::ExtensionId,
        frame: Option<FrameId>,
        event: &crate::ExtensionApiEvent,
    ) {
        // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-sendMessage — a message addressed to one frame reaches only that frame's document.
        for (id, document) in &mut self.frames {
            if frame.is_some_and(|frame| frame != *id) {
                continue;
            }
            document.push_extension_event(*extension, event.clone());
        }
        // https://developer.chrome.com/docs/extensions/reference/api — a service worker assignment hosts only its own worker, so the typed event reaches that global alone.
        let workers: Vec<crate::worker::WorkerId> =
            self.service_workers.values().copied().collect();
        for local in workers {
            let _sent = self.runtime.worker_dir.send(
                local,
                crate::worker::WorkerCommand::ExtensionEvent(Box::new(event.clone())),
            );
        }
    }

    fn drain_storage_events(&mut self) {
        let pending: Vec<PendingStorageEvent> =
            std::mem::take(&mut *self.runtime.pending_storage.borrow_mut());
        for event in pending {
            self.queue_storage_event(&event);
        }
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#concept-storage-broadcast
    fn queue_storage_event(&mut self, event: &PendingStorageEvent) {
        let frames: Vec<FrameId> = self.frames.keys().copied().collect();
        for frame in frames {
            if event.source == Some(frame) {
                continue;
            }
            let Some(document) = self.frames.get_mut(&frame) else {
                continue;
            };
            if document.storage_key().as_ref() != Some(&event.origin) {
                continue;
            }
            document.push_storage_event(event.clone());
        }
    }

    #[must_use]
    pub fn next_deadline(&self) -> Option<Instant> {
        self.next_task_deadline()
            .into_iter()
            .chain(self.frame_deadline())
            .chain(self.pending_unloads_due())
            .min()
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate — a pending unload check is ready now, so the loop wakes without waiting on the clock.
    fn pending_unloads_due(&self) -> Option<Instant> {
        (!self.pending_unloads.is_empty()).then(|| self.runtime.now())
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#rendering-opportunity — the next timer or worker deadline, independent of the next frame.
    #[must_use]
    fn next_task_deadline(&self) -> Option<Instant> {
        let epoch = self.runtime.animation_epoch;
        let now = self.runtime.now();
        self.frames
            .values()
            .filter_map(Document::next_deadline)
            .chain(self.runtime.worker_dir.with_workers(|workers| {
                workers
                    .values()
                    .filter_map(|worker| worker.next_deadline(epoch))
                    .min()
            }))
            .chain(
                self.inline_workers
                    .values()
                    .filter_map(InlineWorker::next_deadline),
            )
            .chain(self.runtime.worker_dir.has_pending_inline().then_some(now))
            .chain(
                self.pending_worker_scripts
                    .values()
                    .filter_map(|script| script.deadline),
            )
            .min()
    }

    fn reconcile_frames(&mut self) -> bool {
        let mut applied = false;
        let mut adopts = true;
        loop {
            self.poll_js_waiters();
            let workers = self.adopt_worker_requests();
            let inline = self.adopt_inline_workers();
            self.forget_removed_frames();
            let adopted = std::mem::take(&mut adopts) && self.adopt_pending_frames();
            if self.has_new_frames() {
                applied = true;
                break;
            }
            self.sync_child_frame_viewports();
            let PendingWork {
                removed_containers,
                navigations,
                traversals,
                streams,
            } = self.take_pending_work();
            let deliveries = self.runtime.shared.lock().take_deliveries();
            let had_work = workers
                || inline
                || adopted
                || !removed_containers.is_empty()
                || !navigations.is_empty()
                || !traversals.is_empty()
                || !streams.is_empty()
                || !deliveries.is_empty();
            for container in removed_containers {
                self.remove_subtree(container, NestedHistory::Destroyed);
            }
            self.apply_navigations(navigations);
            for (frame, queued) in traversals {
                self.publish_traversals(frame, queued);
            }
            self.publish_streams(streams);
            self.apply_deliveries(deliveries);
            self.flush_embedder_csp();
            self.report_frame_timings();
            let fired_load = self.fire_ready_frame_loads();
            if !had_work && !fired_load {
                break;
            }
            applied = true;
        }
        applied
    }

    fn take_pending_work(&mut self) -> PendingWork {
        let mut work = PendingWork::default();
        let oldest_task = self.frames.values().filter_map(Document::oldest_task).min();
        for (&frame, document) in &mut self.frames {
            work.removed_containers
                .extend(document.take_removed_containers());
            work.navigations.extend(
                document
                    .take_frame_navigations(oldest_task)
                    .into_iter()
                    .map(|navigation| (frame, navigation)),
            );
            if let Some(queued) = document.take_frame_traversals() {
                work.traversals.push((frame, queued));
            }
            if let Some(closed) = document.take_stream_publish() {
                work.streams.push((frame, closed));
            }
        }
        work
    }

    fn publish_traversals(&mut self, frame: FrameId, queued: crate::document::QueuedTraversals) {
        let step = self.runtime.shared.lock().history.current_step();
        self.deferred_events.push((
            frame,
            BrowserEvent::HistoryTraversal {
                traversals: queued.traversals,
                steps_since: step.saturating_sub(queued.step),
                navigation_generation: self.frame_nav_gen.get(&frame).copied().unwrap_or(0),
            },
        ));
    }

    // https://fetch.spec.whatwg.org/#keepalive-flag
    fn drop_frame_document(&mut self, frame: FrameId) {
        self.release_frame_workers(frame);
        if let Some(mut document) = self.frames.remove(&frame) {
            if let Some(queued) = document.take_traversals_on_removal() {
                self.publish_traversals(frame, queued);
            }
            // https://html.spec.whatwg.org/multipage/document-lifecycle.html#unload-a-document
            // https://w3c.github.io/FileAPI/#lifeTime
            document.world().borrow_mut().unload_object_urls_for_frame();
            document.flush_keepalive_fetches();
        }
        self.frame_nav_gen.remove(&frame);
    }

    fn remove_subtree(&mut self, container: crate::dom::tree::NodeId, history: NestedHistory) {
        let Some(child) = self
            .runtime
            .shared
            .lock()
            .tree
            .frame_for_container(container)
        else {
            return;
        };
        let descendants: Vec<crate::dom::tree::NodeId> = {
            let shared = self.runtime.shared.lock();
            shared
                .tree
                .children(child)
                .iter()
                .filter_map(|&nested| shared.tree.container(nested))
                .collect()
        };
        for nested in descendants {
            self.remove_subtree(nested, history);
        }
        if let Some(parent) = self.runtime.shared.lock().tree.parent(child)
            && let Some(document) = self.frames.get_mut(&parent)
        {
            document.cancel_frame_load(container);
        }
        self.runtime.registry.borrow_mut().forget_frame(container);
        self.runtime
            .registry
            .borrow_mut()
            .forget_frame_world(self.runtime.engine_id, child);
        {
            let mut shared = self.runtime.shared.lock();
            let owner = shared.tree.parent(child);
            shared.tree.remove(child);
            if let Some(owner) = owner {
                shared.discard_history(child, owner, history);
            }
            shared.forget_document(child);
        }
        self.drop_frame_document(child);
        self.pending_entries.remove(&child);
        self.pending_events
            .push((child, BrowserEvent::FrameRemoved { history }));
        self.runtime.services.frame_destroyed(child);
    }

    fn remove_descendants(&mut self, parent: FrameId) {
        let containers: Vec<crate::dom::tree::NodeId> = {
            let shared = self.runtime.shared.lock();
            shared
                .tree
                .children(parent)
                .iter()
                .filter_map(|&child| shared.tree.container(child))
                .collect()
        };
        let history = self
            .runtime
            .shared
            .lock()
            .history
            .nested_history_on_unload(parent);
        for container in containers {
            self.remove_subtree(container, history);
        }
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#process-the-iframe-attributes
    fn navigate_frame(
        &mut self,
        child: FrameId,
        initiator: FrameId,
        navigation: &FrameNavigation,
    ) -> NavOutcome {
        let (embedder, container) = {
            let shared = self.runtime.shared.lock();
            (shared.tree.parent(child), shared.tree.container(child))
        };
        let required_csp = self.determine_required_csp(child);
        // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#process-the-iframe-attributes
        if let Some(markup) = &navigation.srcdoc {
            self.runtime.shared.lock().history.cancel_commit(child);
            self.install_sandbox(child, navigation);
            self.load_frame_srcdoc(child, initiator, markup, required_csp.as_deref());
            self.restore_local_entry(child, navigation);
            if let (Some(embedder), Some(container)) = (embedder, container) {
                self.mark_frame_load_pending(container, embedder);
            }
            return NavOutcome::Loaded;
        }
        // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#parse-a-url
        let blank = navigation.spec.is_empty()
            && matches!(navigation.target, NavigationTarget::Container(_));
        let resolved = (!blank)
            .then(|| {
                self.frames
                    .get(&initiator)
                    .and_then(|document| document.resolve_frame_url(&navigation.spec))
            })
            .flatten();
        let Some(url) = resolved else {
            if blank {
                // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-origin
                self.install_sandbox(child, navigation);
                self.keep_initial_blank(child, initiator, required_csp.as_deref());
            }
            if let (Some(embedder), Some(container)) = (embedder, container) {
                self.mark_frame_load_pending(container, embedder);
            }
            return NavOutcome::KeptDocument;
        };
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
        if let Some(document) = self.frames.get(&child)
            && is_fragment_navigation(
                &document.world().borrow().doc().document_url,
                &url,
                navigation,
            )
            && let Some(document) = self.frames.get_mut(&child)
        {
            document.navigate_fragment(&url, navigation.replace);
            return NavOutcome::Fragment;
        }
        self.runtime.shared.lock().history.cancel_commit(child);
        if !self.load_frame_url(child, &url, initiator, navigation, required_csp) {
            return NavOutcome::KeptDocument;
        }
        if matches!(url.scheme(), "about" | "data" | "blob") {
            self.restore_local_entry(child, navigation);
        }
        // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#iframe-load-event-steps — a local document can finish parsing here, and its load is the load of this navigation.
        if let Some(document) = self.frames.get_mut(&child) {
            document.take_stream_publish();
        }
        if let (Some(embedder), Some(container)) = (embedder, container) {
            self.mark_frame_load_pending(container, embedder);
        }
        NavOutcome::Loaded
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-navigation-browsing-context-flag
    fn sandbox_allows_navigation(&self, initiator: FrameId, chosen: FrameId) -> bool {
        if initiator == chosen {
            return true;
        }
        let Some(source) = self.frames.get(&initiator) else {
            return true;
        };
        let (flags, activated) = {
            let world = source.world();
            let world = world.borrow();
            (world.doc().sandbox, world.user_activation_active())
        };
        let shared = self.runtime.shared.lock();
        let tree = &shared.tree;
        if tree.is_inclusive_descendant(initiator, chosen) {
            return true;
        }
        if tree.top_level(initiator) == chosen {
            let flag = if activated {
                crate::protocol::SandboxFlag::TopLevelNavigationWithUserActivation
            } else {
                crate::protocol::SandboxFlag::TopLevelNavigationWithoutUserActivation
            };
            return !flags.contains(flag);
        }
        !flags.contains(crate::protocol::SandboxFlag::Navigation)
    }

    fn install_sandbox(&mut self, child: FrameId, navigation: &FrameNavigation) {
        if let Some(document) = self.frames.get(&child) {
            document
                .world()
                .borrow_mut()
                .install_sandbox(navigation.sandbox);
        }
    }

    // https://w3c.github.io/webappsec-referrer-policy/#determine-requests-referrer
    // https://html.spec.whatwg.org/multipage/links.html#hyperlink-referrer-policy
    fn navigation_referrer(
        &self,
        initiator: FrameId,
        navigation: &FrameNavigation,
    ) -> (crate::protocol::ReferrerRequest, net::ReferrerPolicy) {
        let policy = match navigation.referrer {
            NavigationReferrer::NoReferrer => {
                return (
                    crate::protocol::ReferrerRequest::NoReferrer,
                    net::ReferrerPolicy::NoReferrer,
                );
            }
            NavigationReferrer::Client { policy } => policy,
        };
        match self.frames.get(&initiator) {
            Some(document) => {
                let world = document.world();
                let world = world.borrow();
                let doc = world.doc();
                (
                    crate::protocol::ReferrerRequest::Client {
                        url: doc.referrer_url.clone(),
                    },
                    policy.or(doc.policy.referrer_policy).unwrap_or_default(),
                )
            }
            None => (
                crate::protocol::ReferrerRequest::NoReferrer,
                policy.unwrap_or_default(),
            ),
        }
    }

    // https://w3c.github.io/webappsec-referrer-policy/#determine-requests-referrer
    fn local_frame_referrer(
        &self,
        initiator: FrameId,
        navigation: &FrameNavigation,
        target: &Url,
    ) -> Option<Url> {
        let (referrer, policy) = self.navigation_referrer(initiator, navigation);
        let referrer = match referrer {
            crate::protocol::ReferrerRequest::NoReferrer => net::Referrer::NoReferrer,
            crate::protocol::ReferrerRequest::Url(url) => net::Referrer::Url(url),
            crate::protocol::ReferrerRequest::Client { url } => match self.frames.get(&initiator) {
                Some(document) => {
                    let world = document.world();
                    let world = world.borrow();
                    net::Referrer::Client(net::ReferrerClient {
                        origin: world.doc().origin.clone(),
                        url,
                    })
                }
                None => net::Referrer::NoReferrer,
            },
        };
        net::determine_referrer(policy, &referrer, target)
    }

    fn frame_origin(&self, frame: FrameId) -> url::Origin {
        self.frames
            .get(&frame)
            .map_or_else(url::Origin::new_opaque, |document| {
                document.world().borrow().doc().origin.clone()
            })
    }

    // https://w3c.github.io/webappsec-cspee/#required-csp
    fn determine_required_csp(&self, child: FrameId) -> Option<String> {
        let (embedder, container) = {
            let shared = self.runtime.shared.lock();
            (shared.tree.parent(child), shared.tree.container(child))
        };
        let embedder = embedder?;
        let document = self.frames.get(&embedder)?;
        let candidate = container.and_then(|container| document.frame_csp(container));
        let (inherited, origin) = {
            let world = document.world();
            let world = world.borrow();
            (
                world.doc().policy.required_csp.clone(),
                world.doc().origin.clone(),
            )
        };
        match candidate {
            Some(value)
                if net::csp::List::valid_required_csp_value(
                    &value,
                    inherited.as_deref(),
                    &origin,
                ) =>
            {
                Some(value)
            }
            _ => inherited,
        }
    }

    // https://w3c.github.io/webappsec-cspee/#html-integration
    fn policy_with_required_csp(
        mut policy: PolicyContainer,
        required: Option<String>,
        origin: &url::Origin,
    ) -> PolicyContainer {
        let Some(required) = required else {
            return policy;
        };
        policy.required_csp = Some(required.clone());
        let required_list = net::csp::List::from_serialized_policy(&required);
        if !required_list.subsumes(&policy.csp, origin) {
            policy.csp.append(required_list);
            policy.sandbox = policy.sandbox.union(policy.csp.sandbox_flags());
        }
        policy
    }

    fn apply_required_to_local(
        &self,
        child: FrameId,
        required: Option<&str>,
        origin: &url::Origin,
    ) {
        let Some(required) = required else {
            return;
        };
        if let Some(document) = self.frames.get(&child) {
            let policy = document.world().borrow().doc().policy.clone();
            let policy = Self::policy_with_required_csp(policy, Some(required.to_owned()), origin);
            document.world().borrow_mut().doc_mut().policy = policy;
        }
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#determining-navigation-params-policy-container
    fn inherited_policy(&self, parent: FrameId) -> PolicyContainer {
        self.frames
            .get(&parent)
            .map_or_default(|document| document.world().borrow().doc().policy.clone())
    }

    fn inherit_policy(&self, child: FrameId, parent: FrameId) {
        let policy = self.inherited_policy(parent);
        if let Some(document) = self.frames.get(&child) {
            document.world().borrow().doc_mut().policy = policy;
        }
    }

    fn keep_initial_blank(&mut self, child: FrameId, parent: FrameId, required_csp: Option<&str>) {
        let inherited = self.frames.get(&parent).map(|document| {
            let world = document.world();
            let world = world.borrow();
            let doc = world.doc();
            (
                document.inherited_url(),
                world.cookie_url(),
                document.referrer_url(),
                crate::document::InheritedOrigin {
                    origin: doc.origin.clone(),
                    domain: Rc::clone(&doc.domain),
                },
            )
        });
        if self
            .frames
            .get(&child)
            .is_some_and(Document::is_initial_blank)
        {
            self.inherit_policy(child, parent);
            let origin = self.frame_origin(parent);
            self.apply_required_to_local(child, required_csp, &origin);
            return;
        }
        let Some(document) = self.frames.get_mut(&child) else {
            return;
        };
        match inherited {
            Some((url, cookie_url, referrer, inherited)) => {
                document.load_about_blank(Some(&url), &cookie_url, Some(inherited));
                document.set_document_referrer(Some(referrer));
            }
            None => {
                document.load_about_blank(Some(&about_blank()), &about_blank(), None);
            }
        }
        self.inherit_policy(child, parent);
        let origin = self.frame_origin(parent);
        self.apply_required_to_local(child, required_csp, &origin);
    }

    fn frame_src_applies(&self, child: FrameId, url: &Url) -> bool {
        if self.runtime.shared.lock().tree.parent(child).is_none() {
            return false;
        }
        if !matches!(
            url.scheme(),
            "http" | "https" | "data" | "blob" | web_origin::EXTENSION_SCHEME
        ) {
            return false;
        }
        let Some(document) = self.frames.get(&child) else {
            return false;
        };
        let mut current = document.url().clone();
        let mut next = url.clone();
        current.set_fragment(None);
        next.set_fragment(None);
        current != next
    }

    // https://w3c.github.io/webappsec-csp/#frame-ancestors-navigation-response
    fn ancestor_urls(&self, embedder: Option<FrameId>) -> Vec<Url> {
        let mut ancestors = Vec::new();
        let mut cursor = embedder;
        while let Some(frame) = cursor {
            let Some(document) = self.frames.get(&frame) else {
                break;
            };
            ancestors.push(document.url().clone());
            cursor = self.runtime.shared.lock().tree.parent(frame);
        }
        ancestors
    }

    // https://w3c.github.io/webappsec-csp/#should-request-be-blocked-by-content-security-policy
    fn frame_src_blocked(&mut self, embedder: FrameId, child: FrameId, url: &Url) -> bool {
        let violations = {
            let Some(document) = self.frames.get(&embedder) else {
                return false;
            };
            let world = document.world();
            let world = world.borrow();
            let doc = world.doc();
            doc.policy.csp.check_request(net::csp::RequestCheck {
                origin: &doc.origin,
                document_url: &doc.document_url,
                request_url: url,
                destination: net::csp::Destination::Frame,
                script: None,
            })
        };
        if violations.is_empty() {
            return false;
        }
        let container = self.runtime.shared.lock().tree.container(child);
        if let Some(document) = self.frames.get_mut(&embedder) {
            let target = container.or_else(|| document.document_node());
            if let Some(target) = target {
                document.fire_csp_violations(target, &violations);
            }
        }
        net::csp::blocks(&violations)
    }

    fn flush_embedder_csp(&mut self) {
        let frames: Vec<FrameId> = self.frames.keys().copied().collect();
        let mut reports = Vec::new();
        for frame in frames {
            if let Some(document) = self.frames.get_mut(&frame) {
                reports.extend(document.take_embedder_csp_reports());
            }
        }
        for (embedder, violations) in reports {
            let Some(document) = self.frames.get_mut(&embedder) else {
                continue;
            };
            let Some(target) = document.document_node() else {
                continue;
            };
            document.fire_csp_violations(target, &violations);
        }
    }

    // https://w3c.github.io/resource-timing/#resources-included-in-the-performanceresourcetiming-interface
    fn report_frame_timings(&mut self) {
        let timings: Vec<_> = self
            .frames
            .iter_mut()
            .filter_map(|(frame, document)| Some((*frame, document.take_container_timing()?)))
            .collect();
        for (frame, timing) in timings {
            let (parent, container) = {
                let shared = self.runtime.shared.lock();
                (shared.tree.parent(frame), shared.tree.container(frame))
            };
            if let (Some(parent), Some(container)) = (parent, container)
                && let Some(document) = self.frames.get_mut(&parent)
            {
                document.queue_frame_timing(container, &timing);
            }
        }
    }

    // https://github.com/privacycg/CHIPS#computing-the-cookie-partition-key
    fn navigation_partition_key(
        &self,
        initiator: FrameId,
        url: &Url,
        top_level: bool,
    ) -> Option<String> {
        if top_level {
            net::site_for_origin(&url.origin()).map(|site| site.to_string())
        } else {
            self.frames
                .get(&initiator)
                .and_then(|document| document.world().borrow().partition_key())
        }
    }

    fn load_frame_url(
        &mut self,
        child: FrameId,
        url: &Url,
        initiator: FrameId,
        navigation: &FrameNavigation,
        required_csp: Option<String>,
    ) -> bool {
        // https://w3c.github.io/webappsec-csp/#effective-directive-for-a-request
        let embedder = self.runtime.shared.lock().tree.parent(child);
        let check_frame_src = self.frame_src_applies(child, url);
        if check_frame_src
            && let Some(embedder) = embedder
            && self.frame_src_blocked(embedder, child, url)
        {
            return false;
        }
        let frame_gate = self.frame_redirect_gate(check_frame_src, url, embedder);
        match url.scheme() {
            "about" => {
                self.install_sandbox(child, navigation);
                if let Some(document) = self
                    .frames
                    .get_mut(&child)
                    .filter(|document| !document.is_initial_blank())
                {
                    document.record_navigated(url, crate::protocol::DocumentRequest::default());
                }
                self.keep_initial_blank(child, initiator, required_csp.as_deref());
            }
            "data" => {
                self.install_sandbox(child, navigation);
                self.load_data_frame(child, initiator, url, navigation, required_csp.as_deref());
            }
            "javascript" => self.load_javascript_frame_url(child, initiator, url),
            "blob" => {
                self.install_sandbox(child, navigation);
                self.load_blob_frame(child, initiator, url, navigation, required_csp);
            }
            "http" | "https" | web_origin::EXTENSION_SCHEME => {
                return self.load_network_frame_url(
                    child,
                    url,
                    initiator,
                    navigation,
                    embedder.zip(frame_gate),
                    required_csp,
                );
            }
            _ => {
                if let Some(document) = self.frames.get_mut(&child) {
                    document.load_about_blank(None, &about_blank(), None);
                }
                self.inherit_policy(child, initiator);
                let origin = self.frame_origin(initiator);
                self.apply_required_to_local(child, required_csp.as_deref(), &origin);
            }
        }
        true
    }

    fn load_network_frame_url(
        &mut self,
        child: FrameId,
        url: &Url,
        initiator: FrameId,
        navigation: &FrameNavigation,
        embedder_gate: Option<(FrameId, net::csp::RedirectGate)>,
        required_csp: Option<String>,
    ) -> bool {
        if !self.frames.contains_key(&child) {
            return false;
        }
        // https://github.com/privacycg/CHIPS#computing-the-cookie-partition-key
        let top_level_navigation = {
            let shared = self.runtime.shared.lock();
            shared.tree.is_alive(child) && shared.tree.top_level(child) == child
        };
        // https://html.spec.whatwg.org/multipage/browsers.html#concept-origin
        let origin = self
            .frames
            .get(&initiator)
            .map_or_else(|| web_origin::from_url(url), Document::dial_initiator);
        // https://w3c.github.io/webappsec-referrer-policy/#determine-requests-referrer
        let (referrer, referrer_policy) = self.navigation_referrer(initiator, navigation);
        // https://w3c.github.io/webappsec-csp/#frame-ancestors-navigation-response
        let (embedder, gate, ancestors) = if let Some((embedder, gate)) = embedder_gate {
            (
                Some(embedder),
                Some(gate),
                self.ancestor_urls(Some(embedder)),
            )
        } else {
            (None, None, Vec::new())
        };
        // https://html.spec.whatwg.org/multipage/webappapis.html#secure-contexts
        let creator_secure = self
            .frames
            .get(&initiator)
            .map(|document| document.world().borrow().doc().policy.secure_context);
        // https://html.spec.whatwg.org/multipage/webappapis.html#concept-settings-object-cross-origin-isolated-capability
        let creator_isolated = self
            .frames
            .get(&initiator)
            .map(|document| document.world().borrow().doc().policy.cross_origin_isolated);
        let partition_key = self.navigation_partition_key(initiator, url, top_level_navigation);
        let mut request = crate::protocol::DialRequest::new(
            crate::protocol::RequestPolicy::FrameLoad,
            url,
            &origin,
        );
        request.frame = Some(child);
        request.partition_key = partition_key;
        if top_level_navigation {
            request.destination = net::Destination::Document {
                user_activated: navigation.user_activated,
            };
        }
        request.referrer = referrer;
        request.method.clone_from(&navigation.method);
        request.body.clone_from(&navigation.body);
        request.content_type.clone_from(&navigation.content_type);
        request.cache = navigation.cache;
        request.csp = gate.map(Box::new);
        request.referrer_policy = referrer_policy;
        request.required_csp = required_csp;
        if let Some(document) = self.frames.get_mut(&child) {
            document.set_creator_secure_context(creator_secure);
            document.set_creator_cross_origin_isolated(creator_isolated);
            document.navigate(embedder, request, ancestors, navigation);
        }
        true
    }

    fn frame_redirect_gate(
        &self,
        check_frame_src: bool,
        url: &Url,
        embedder: Option<FrameId>,
    ) -> Option<crate::RedirectGate> {
        if !check_frame_src
            || !matches!(
                url.scheme(),
                "http" | "https" | web_origin::EXTENSION_SCHEME
            )
        {
            return None;
        }
        Some(
            self.frames
                .get(&embedder?)?
                .redirect_gate(net::csp::Destination::Frame),
        )
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate-to-a-javascript:-url
    fn load_javascript_frame_url(&mut self, child: FrameId, initiator: FrameId, url: &Url) {
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate-to-a-javascript:-url
        let same_origin = match (self.frames.get(&initiator), self.frames.get(&child)) {
            (Some(source), Some(target)) => source
                .world()
                .borrow()
                .same_origin_domain_with(&target.world().borrow()),
            _ => false,
        };
        if !same_origin {
            return;
        }
        let script = percent_decode(url.as_str());
        let script = script
            .strip_prefix("javascript:")
            .unwrap_or(&script)
            .to_owned();
        let source = url.as_str().to_owned();
        let initial = self
            .frames
            .get(&child)
            .is_some_and(Document::is_initial_blank);
        // https://w3c.github.io/webappsec-csp/#should-block-navigation-request
        // https://w3c.github.io/webappsec-csp/#report-violation
        let container = self.runtime.shared.lock().tree.container(child);
        let violations = self
            .frames
            .get(&initiator)
            .map_or_default(|document| document.javascript_url_violations(&source));
        let blocked = net::csp::blocks(&violations);
        if !violations.is_empty()
            && let Some(document) = self.frames.get_mut(&initiator)
            && let Some(target) = container.or_else(|| document.document_node())
        {
            let mut violations = violations;
            for violation in &mut violations {
                violation.element = container.map(crate::dom::tree::NodeId::as_u64);
            }
            document.fire_csp_violations(target, &violations);
        }
        if let Some(document) = self.frames.get_mut(&child) {
            if initial {
                document.eval_frame_script(&script, blocked);
            } else {
                document.load_javascript_frame(&script, blocked);
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#attr-iframe-srcdoc
    fn load_frame_srcdoc(
        &mut self,
        child: FrameId,
        parent: FrameId,
        markup: &str,
        required_csp: Option<&str>,
    ) {
        let inherited = self.frames.get(&parent).map(|document| {
            let world = document.world();
            let world = world.borrow();
            let doc = world.doc();
            (
                document.base_url(),
                world.cookie_url(),
                doc.referrer_url.clone(),
                crate::document::InheritedOrigin {
                    origin: doc.origin.clone(),
                    domain: Rc::clone(&doc.domain),
                },
                doc.origin.clone(),
                doc.policy.clone(),
            )
        });
        let inherited = inherited.map(
            |(base, cookie_url, referrer_url, inherited, origin, policy)| {
                let policy = Self::policy_with_required_csp(
                    policy,
                    required_csp.map(str::to_owned),
                    &origin,
                );
                (base, cookie_url, referrer_url, inherited, policy)
            },
        );
        let Some(document) = self.frames.get_mut(&child) else {
            return;
        };
        if let Some((base, cookie_url, referrer_url, inherited, policy)) = inherited {
            document.load_frame_srcdoc(
                &base,
                &cookie_url,
                &referrer_url,
                inherited,
                &policy,
                markup,
            );
        } else {
            let blank = about_blank();
            document.load_frame_srcdoc(
                &blank,
                &blank,
                &blank,
                crate::document::InheritedOrigin {
                    origin: url::Origin::new_opaque(),
                    domain: Rc::new(std::cell::RefCell::new(None)),
                },
                &PolicyContainer::default(),
                markup,
            );
        }
    }

    // https://fetch.spec.whatwg.org/#data-url-processor
    fn load_data_frame(
        &mut self,
        child: FrameId,
        parent: FrameId,
        url: &Url,
        navigation: &FrameNavigation,
        required_csp: Option<&str>,
    ) {
        let origin = self.frame_origin(parent);
        let policy = Self::policy_with_required_csp(
            self.inherited_policy(parent),
            required_csp.map(str::to_owned),
            &origin,
        );
        let referrer = self.local_frame_referrer(parent, navigation, url);
        let Some((content_type, body)) = decode_data_url(url.as_str()) else {
            if let Some(document) = self.frames.get_mut(&child) {
                document.load_about_blank(None, &about_blank(), None);
                document.set_document_referrer(referrer);
            }
            self.inherit_policy(child, parent);
            self.apply_required_to_local(child, required_csp, &origin);
            return;
        };
        if let Some(document) = self.frames.get_mut(&child) {
            // https://html.spec.whatwg.org/multipage/browsers.html#determining-navigation-params-policy-container
            let head = ResponseHead::local(url.clone(), Some(content_type), Some(policy));
            document.record_navigated(url, crate::protocol::DocumentRequest::default());
            document.set_document_referrer(referrer);
            document.install_frame_response(&head, &body, None);
        }
    }

    // https://w3c.github.io/FileAPI/#blob-url-entry
    fn load_blob_frame(
        &mut self,
        child: FrameId,
        parent: FrameId,
        url: &Url,
        navigation: &FrameNavigation,
        required_csp: Option<String>,
    ) {
        // https://fetch.spec.whatwg.org/#scheme-fetch
        let Some(blob) = navigation
            .blob
            .as_ref()
            .and_then(|entry| entry.record_of(url))
        else {
            if let Some(document) = self.frames.get_mut(&child) {
                document.load_error_document(url);
            }
            return;
        };
        let origin = self.frame_origin(parent);
        let policy =
            Self::policy_with_required_csp(self.inherited_policy(parent), required_csp, &origin);
        let referrer = self.local_frame_referrer(parent, navigation, url);
        if let Some(document) = self.frames.get_mut(&child) {
            // https://html.spec.whatwg.org/multipage/browsers.html#determining-navigation-params-policy-container
            let head =
                ResponseHead::local(url.clone(), Some(blob.content_type.clone()), Some(policy));
            document.record_navigated(url, crate::protocol::DocumentRequest::default());
            document.set_document_referrer(referrer);
            document.install_frame_response(&head, &blob.contents, Some(origin));
        }
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#delay-the-load-event
    fn mark_frame_load_pending(&mut self, container: crate::dom::tree::NodeId, parent: FrameId) {
        if let Some(document) = self.frames.get_mut(&parent) {
            document.mark_frame_load_pending(container);
            let _ = document
                .world()
                .borrow()
                .doc_mut()
                .insertion_load_fired
                .remove(&container);
        }
    }

    fn apply_navigations(&mut self, navigations: Vec<(FrameId, FrameNavigation)>) {
        for (queued_on, navigation) in navigations {
            let Some(chosen) = self.choose_navigable(queued_on, navigation) else {
                continue;
            };
            if self.unloads_document(&chosen) && self.subtree_listens_for_beforeunload(chosen.frame)
            {
                self.pending_unloads.push(chosen);
                continue;
            }
            self.commit_navigation(&chosen);
        }
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#the-rules-for-choosing-a-navigable
    fn choose_navigable(
        &mut self,
        queued_on: FrameId,
        mut navigation: FrameNavigation,
    ) -> Option<ChosenNavigation> {
        // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-location-href
        let initiator = navigation.source.unwrap_or(queued_on);
        let (frame, container) = {
            let shared = self.runtime.shared.lock();
            let tree = &shared.tree;
            match &navigation.target {
                NavigationTarget::Container(container) => tree
                    .frame_for_container(*container)
                    .map(|frame| (frame, Some(*container))),
                NavigationTarget::Frame(frame) => tree
                    .is_alive(*frame)
                    .then(|| (*frame, tree.container(*frame))),
                NavigationTarget::Target(target) => tree
                    .choose_navigable(target, queued_on)
                    .map(|frame| (frame, tree.container(frame))),
            }
        }?;
        if !self.sandbox_allows_navigation(initiator, frame) {
            return None;
        }
        // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-creation-sandboxing-flags
        if let Some(container) = container
            && let Some(embedder) = self.runtime.shared.lock().tree.parent(frame)
            && let Some(embedder) = self.frames.get(&embedder)
        {
            navigation.sandbox = crate::document::sandboxing_flags(&embedder.world(), container);
        }
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
        let replace = navigation.replace
            || self
                .frames
                .get(&frame)
                .is_some_and(Document::shows_initial_blank)
            || self.navigation_must_replace(initiator, frame, &navigation);
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate — a newer navigation replaces one still waiting on its unload check.
        self.pending_unloads
            .retain(|pending| pending.frame != frame);
        Some(ChosenNavigation {
            initiator,
            frame,
            container,
            navigation,
            replace,
        })
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
    fn commit_navigation(&mut self, chosen: &ChosenNavigation) {
        let ChosenNavigation {
            initiator,
            frame,
            container,
            navigation,
            replace,
        } = chosen;
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#save-persisted-state
        let leaving = self
            .frames
            .get(frame)
            .and_then(|document| document.world().borrow().leaving_scroll_position());
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation — a data:, blob: or srcdoc document unloads the old one here, before its history is recorded.
        self.runtime
            .shared
            .lock()
            .history
            .set_replacing(replace.then_some(*frame));
        let sequence = self.next_event_sequence();
        let outcome = self.navigate_frame(*frame, *initiator, navigation);
        self.runtime.shared.lock().history.set_replacing(None);
        if outcome == NavOutcome::Loaded {
            if let Some(scroll) = leaving {
                self.navigation_events.push((
                    sequence,
                    *frame,
                    BrowserEvent::ScrollPositionChanged { scroll },
                ));
            }
            self.record_navigation(*frame, *initiator, navigation, *replace, sequence);
            self.leave_initial_blank(*frame, *initiator, navigation);
        }
        if let Some(container) = container {
            self.publish_frame_document(*container, *frame);
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate — a navigation to about:blank creates a new document, which is not the initial one, although this engine keeps the initial document's tree for it.
    fn leave_initial_blank(
        &mut self,
        frame: FrameId,
        initiator: FrameId,
        navigation: &FrameNavigation,
    ) {
        let to_blank = self
            .frames
            .get(&initiator)
            .and_then(|document| document.resolve_frame_url(&navigation.spec))
            .is_some_and(|url| url.scheme() == "about");
        if to_blank && let Some(document) = self.frames.get_mut(&frame) {
            document.leave_initial_blank();
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled — a subtree with no beforeunload listener can never cancel, so its navigation is not deferred.
    fn subtree_listens_for_beforeunload(&self, frame: FrameId) -> bool {
        self.navigable_subtree(frame).into_iter().any(|next| {
            self.frames
                .get(&next)
                .is_some_and(|document| document.world().borrow().listens_for_beforeunload())
        })
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate — true when the navigation replaces the chosen navigable's document instead of keeping it.
    fn unloads_document(&self, chosen: &ChosenNavigation) -> bool {
        let ChosenNavigation {
            initiator,
            frame,
            navigation,
            ..
        } = chosen;
        let Some(target) = self.frames.get(frame) else {
            return false;
        };
        if target.is_initial_blank() {
            return false;
        }
        // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#parse-a-url — an empty spec for a container target keeps the document.
        if navigation.spec.is_empty() && matches!(navigation.target, NavigationTarget::Container(_))
        {
            return false;
        }
        // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#attr-iframe-srcdoc
        if navigation.srcdoc.is_some() {
            return true;
        }
        // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#parse-a-url — navigate_frame keeps the document when the URL does not parse.
        let Some(url) = self
            .frames
            .get(initiator)
            .and_then(|document| document.resolve_frame_url(&navigation.spec))
        else {
            return false;
        };
        if url.scheme() == "javascript" {
            return false;
        }
        !is_fragment_navigation(
            &target.world().borrow().doc().document_url,
            &url,
            navigation,
        )
    }

    fn publish_streams(&mut self, streams: Vec<(FrameId, bool)>) {
        for (frame, closed) in streams {
            let container = self.runtime.shared.lock().tree.container(frame);
            if let Some(container) = container {
                self.publish_frame_document(container, frame);
                if closed {
                    let parent = self.runtime.shared.lock().tree.parent(frame);
                    if let Some(parent) = parent {
                        self.mark_frame_load_pending(container, parent);
                    }
                }
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#window-post-message-steps
    fn apply_deliveries(&mut self, deliveries: Vec<Delivery>) {
        for delivery in deliveries {
            match delivery {
                Delivery::WindowMessage {
                    target,
                    document,
                    source,
                    origin,
                    target_origin,
                    message,
                } => {
                    // https://html.spec.whatwg.org/multipage/webappapis.html#concept-task-runnable
                    match self.frames.get_mut(&target) {
                        Some(document_now) if document_now.matches_document(document) => {
                            Self::route_endpoints(
                                &self.runtime.shared,
                                &message.ports,
                                target.into(),
                            );
                            document_now.push_window_message(WindowMessage {
                                source,
                                origin,
                                target_origin,
                                message,
                            });
                        }
                        _ => self.runtime.shared.lock().forget_endpoints(&message.ports),
                    }
                }
                Delivery::PortMessage { endpoint, message } => {
                    let owner = self.runtime.shared.lock().ports.owner(endpoint);
                    match owner {
                        Some(ExecutionTarget::Frame(frame)) => {
                            let Some(document) = self.frames.get_mut(&frame) else {
                                self.runtime.shared.lock().forget_endpoints(&message.ports);
                                continue;
                            };
                            Self::route_endpoints(
                                &self.runtime.shared,
                                &message.ports,
                                ExecutionTarget::Frame(frame),
                            );
                            document.push_port_message(endpoint, message);
                        }
                        // https://html.spec.whatwg.org/multipage/web-messaging.html#message-port-post-message-steps
                        Some(ExecutionTarget::Worker(worker)) => {
                            Self::route_endpoints(
                                &self.runtime.shared,
                                &message.ports,
                                ExecutionTarget::Worker(worker),
                            );
                            self.queue_worker_port_message(worker, endpoint, message);
                        }
                        None => {
                            // https://html.spec.whatwg.org/multipage/web-messaging.html#transfer-receiving-steps
                            self.runtime
                                .shared
                                .lock()
                                .requeue_port_message(endpoint, message);
                        }
                    }
                }
                Delivery::PortClosed { endpoint } => {
                    let owner = self.runtime.shared.lock().ports.owner(endpoint);
                    match owner {
                        Some(ExecutionTarget::Frame(frame)) => {
                            if let Some(document) = self.frames.get_mut(&frame) {
                                document.push_port_closed(endpoint);
                            }
                        }
                        Some(ExecutionTarget::Worker(worker)) => {
                            self.queue_worker_port_closed(worker, endpoint);
                        }
                        None => self.runtime.shared.lock().requeue_port_close(endpoint),
                    }
                }
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#transfer-receiving-steps
    fn route_endpoints(shared: &SharedHandle, endpoints: &[u64], target: ExecutionTarget) {
        let mut shared = shared.lock();
        for endpoint in endpoints {
            shared.ports.route(*endpoint, target);
        }
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#dom-iframe-contentdocument
    fn publish_frame_document(&mut self, container: crate::dom::tree::NodeId, frame: FrameId) {
        let document = self.frames.get(&frame).and_then(Document::document_root);
        if let Some(document) = document {
            self.runtime
                .registry
                .borrow_mut()
                .set_frame_document(container, document);
        }
    }

    fn fire_ready_frame_loads(&mut self) -> bool {
        let frame_ids: Vec<FrameId> = self.frames.keys().copied().collect();
        let mut fired = false;
        for parent in frame_ids {
            let Some(document) = self.frames.get(&parent) else {
                continue;
            };
            let pending = document.pending_frame_loads();
            for container in pending {
                let Some(child) = self
                    .runtime
                    .shared
                    .lock()
                    .tree
                    .frame_for_container(container)
                else {
                    if let Some(document) = self.frames.get_mut(&parent) {
                        document.cancel_frame_load(container);
                    }
                    continue;
                };
                let waiting = self
                    .frames
                    .get(&child)
                    .is_none_or(Document::waiting_for_load);
                if waiting {
                    continue;
                }
                self.publish_frame_document(container, child);
                if let Some(document) = self.frames.get_mut(&parent) {
                    fired |= document.finish_frame_load(container);
                }
            }
        }
        fired
    }

    fn forget_own_window(&self) {
        let own_window = self
            .frames
            .get(&FrameId::MAIN)
            .and_then(|document| document.world().borrow().win().own_window);
        if let Some(window_id) = own_window {
            self.runtime.registry.borrow_mut().forget_window(window_id);
        }
    }

    fn forget_window_registration(&self) {
        self.forget_own_window();
        self.runtime
            .registry
            .borrow_mut()
            .forget_engine_frames(self.runtime.engine_id);
    }

    pub fn shutdown(&mut self) {
        self.screencast = None;
        self.screenshot_cache = None;
        self.runtime.worker_dir.terminate_all();
        self.inline_workers.clear();
        self.shared_workers.clear();
        self.forget_window_registration();
        for document in self.frames.values_mut() {
            document.shutdown();
        }
    }

    pub fn release(&mut self) {
        self.screencast = None;
        self.screenshot_cache = None;
        self.runtime.worker_dir.terminate_all();
        self.inline_workers.clear();
        self.shared_workers.clear();
        self.forget_window_registration();
        for document in self.frames.values_mut() {
            document.release();
        }
    }
}

// https://fetch.spec.whatwg.org/#data-url-processor
#[must_use]
pub fn decode_data_url(raw: &str) -> Option<(String, Vec<u8>)> {
    let url = data_url::DataUrl::process(raw).ok()?;
    let (body, _fragment) = url.decode_to_vec().ok()?;
    Some((url.mime_type().to_string(), body))
}

const DATA_URL_PREFIX_ALLOWANCE: usize = 1024;

// https://fetch.spec.whatwg.org/#data-url-processor
#[must_use]
pub fn decode_data_url_bounded(raw: &str) -> Option<(String, Vec<u8>)> {
    let raw_ceiling = crate::protocol::MAX_RESPONSE_BODY_BYTES
        .saturating_mul(3)
        .saturating_add(DATA_URL_PREFIX_ALLOWANCE);
    if raw.len() > raw_ceiling {
        return None;
    }
    let (content_type, body) = decode_data_url(raw)?;
    if body.len() > crate::protocol::MAX_RESPONSE_BODY_BYTES {
        return None;
    }
    Some((content_type, body))
}

fn percent_decode(source: &str) -> String {
    percent_encoding::percent_decode_str(source)
        .decode_utf8_lossy()
        .into_owned()
}

// https://html.spec.whatwg.org/multipage/canvas.html#the-canvas-element
fn sync_canvas_images(world: &crate::js::World, parsed: &mut crate::documents::ParsedMut<'_>) {
    let snapshots = world
        .runtime
        .registry
        .borrow()
        .document_canvas_snapshots(parsed.base());
    for (node_id, width, height, pixels) in snapshots {
        if parsed.base().get_node(node_id).is_some() {
            parsed.document.base.layout_mut().set_image_data(
                node_id,
                layout::node::ImageData::Raster(layout::node::RasterImageData::new(
                    width,
                    height,
                    Arc::new(pixels),
                )),
            );
        }
    }
}

fn crop(
    image: crate::RgbaImage,
    request: &crate::RenderRequest,
    scale: f64,
) -> Result<crate::RgbaImage, TabError> {
    match request.clip {
        Some(clip) => {
            let scaled = |value: f32| ::dom::number::f64_to_f32(f64::from(value) * scale);
            image
                .crop(
                    scaled(clip.x),
                    scaled(clip.y),
                    scaled(clip.width),
                    scaled(clip.height),
                )
                .map_err(|error| TabError::Render {
                    message: error.to_string(),
                })
        }
        None => Ok(image),
    }
}

fn capture_sides(width: u32, height: u32) -> Result<(u32, u32), TabError> {
    if width == 0 || height == 0 {
        return Err(TabError::Render {
            message: crate::render::RenderError::InvalidViewport.to_string(),
        });
    }
    Ok((
        width.min(crate::render::MAX_VIEWPORT_SIDE),
        height.min(crate::render::MAX_VIEWPORT_SIDE),
    ))
}

// https://w3c.github.io/hr-time/#dfn-monotonic-clock — a deadline that has already passed is due now, not a negative delay.
fn nanos_until(now: Instant, deadline: Instant) -> u64 {
    u64::try_from(deadline.saturating_duration_since(now).as_nanos()).unwrap_or(u64::MAX)
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.runtime.worker_dir.terminate_all();
        self.inline_workers.clear();
        self.shared_workers.clear();
        self.forget_window_registration();
        self.frames.clear();
        self.collect_retired_documents();
        if retired_worlds_are_the_last(&self.runtime.registry.borrow()) {
            forget_retired_documents(&self.runtime.registry);
        }
    }
}

#[cfg(test)]
mod navigator_tests {
    use super::{Engine, FrameId, Mount, ResponseHead};
    use crate::test_services::NullServices;
    use std::sync::Arc;
    use url::Url;

    // https://wicg.github.io/ua-client-hints/#http-ua-hints
    #[test]
    fn navigator_reports_the_identity_the_engine_was_built_with() {
        let identity = net::ValidIdentity::try_from(net::Identity {
            user_agent: net::UserAgent::parse("probe/1").expect("user agent"),
            brands: vec![net::Brand {
                brand: "Probe".to_owned(),
                version: "7".to_owned(),
            }],
            full_version_list: vec![net::Brand {
                brand: "Chromium".to_owned(),
                version: "7.0.0.0".to_owned(),
            }],
            platform: "ProbeOS".to_owned(),
            mobile: true,
            form_factors: vec!["Mobile".to_owned()],
            navigator_platform: "ProbeOS 1.0".to_owned(),
            languages: vec!["fr-FR".to_owned(), "fr".to_owned()],
            ..net::Identity::default()
        })
        .expect("identity");
        let mut engine = Engine::new(
            Arc::new(NullServices::default()),
            Arc::new(crate::js::Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            identity,
            &crate::Fonts::system(),
        );
        engine
            .mount_frame(
                FrameId::MAIN,
                &Mount {
                    head: ResponseHead::local(
                        Url::parse("https://example.test/").expect("URL"),
                        Some("text/html".to_owned()),
                        None,
                    ),
                    tab: crate::protocol::TabState::default(),
                    body: b"<!doctype html><title>identity</title>".to_vec(),
                },
            )
            .expect("mount");
        let _ready = engine.drain_ready();
        let mut evaluate = |source: &str| engine.eval_in(FrameId::MAIN, source).expect("evaluate");
        assert_eq!(evaluate("navigator.userAgent"), "probe/1");
        assert_eq!(
            evaluate("JSON.stringify(navigator.userAgentData.brands)"),
            r#"[{"brand":"Probe","version":"7"}]"#
        );
        assert_eq!(evaluate("navigator.userAgentData.mobile"), "true");
        assert_eq!(evaluate("navigator.userAgentData.platform"), "ProbeOS");
        assert_eq!(evaluate("navigator.platform"), "ProbeOS 1.0");
        assert_eq!(evaluate("navigator.language"), "fr-FR");
        assert_eq!(evaluate("navigator.languages.join(',')"), "fr-FR,fr");
        assert_eq!(evaluate("Object.isFrozen(navigator.languages)"), "true");
        assert_eq!(evaluate("navigator.vendor"), "");
        assert_eq!(evaluate("navigator.productSub"), "20100101");
        assert_eq!(evaluate("navigator.oscpu"), "ProbeOS 1.0");
        assert_eq!(evaluate("navigator.taintEnabled()"), "false");
        drop(evaluate);

        // https://html.spec.whatwg.org/multipage/system-state.html#dom-navigator-useragent
        let live = net::ValidIdentity::try_from(net::Identity {
            user_agent: net::UserAgent::parse("live/2").expect("user agent"),
            navigator_platform: "LiveOS 2.0".to_owned(),
            ..net::Identity::default()
        })
        .expect("identity");
        engine.set_identity(live);
        let mut evaluate = |source: &str| engine.eval_in(FrameId::MAIN, source).expect("evaluate");
        assert_eq!(evaluate("navigator.userAgent"), "live/2");
        assert_eq!(evaluate("navigator.appVersion"), "live/2");
        assert_eq!(evaluate("navigator.platform"), "LiveOS 2.0");
        assert_eq!(evaluate("navigator.oscpu"), "LiveOS 2.0");
    }
}

#[cfg(test)]
mod media_emulation_tests {
    use super::{Engine, FrameId, Mount, ResponseHead};
    use crate::protocol::{
        Emulation, ForcedColorsTheme, MediaFeature, MediaFeatureValue, MediaKeyword, TabState,
    };
    use crate::test_services::NullServices;
    use std::sync::Arc;
    use url::Url;

    fn engine(emulation: Emulation) -> Engine {
        let mut engine = Engine::new(
            Arc::new(NullServices::default()),
            Arc::new(crate::js::Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
            &crate::Fonts::system(),
        );
        engine
            .mount_frame(
                FrameId::MAIN,
                &Mount {
                    head: ResponseHead::local(
                        Url::parse("https://example.test/").expect("URL"),
                        Some("text/html".to_owned()),
                        None,
                    ),
                    tab: TabState {
                        emulation,
                        ..TabState::default()
                    },
                    body: b"<!doctype html><title>emulation</title>".to_vec(),
                },
            )
            .expect("mount");
        let _ready = engine.drain_ready();
        engine
    }

    fn evaluate(engine: &mut Engine, source: &str) -> String {
        engine.eval_in(FrameId::MAIN, source).expect("evaluate")
    }

    fn overrides(features: &[(MediaFeature, MediaFeatureValue)], touch: Option<u32>) -> Emulation {
        Emulation {
            media_features: features.iter().copied().collect(),
            max_touch_points: touch,
            ..Emulation::default()
        }
    }

    fn keyword(value: MediaKeyword) -> MediaFeatureValue {
        MediaFeatureValue::Keyword(value)
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#update-the-visibility-state
    #[test]
    fn page_focus_drives_visibility_state_has_focus_and_visibilitychange() {
        let mut engine = engine(Emulation::default());
        evaluate(
            &mut engine,
            "window.changes = []; document.addEventListener('visibilitychange', () => changes.push(document.visibilityState));",
        );
        assert_eq!(
            evaluate(
                &mut engine,
                "[document.visibilityState, document.hidden, document.hasFocus()].join()"
            ),
            "visible,false,true"
        );
        engine.set_page_state(crate::protocol::PageState {
            hidden: true,
            unfocused: true,
        });
        assert_eq!(
            evaluate(
                &mut engine,
                "[document.visibilityState, document.hidden, document.hasFocus(), changes.join()].join()"
            ),
            "hidden,true,false,hidden"
        );
        engine.set_page_state(crate::protocol::PageState::default());
        assert_eq!(
            evaluate(
                &mut engine,
                "[document.visibilityState, document.hasFocus(), changes.join()].join()"
            ),
            "visible,true,hidden,visible"
        );
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setMediaFeaturesOverride
    #[test]
    fn a_mounted_document_reads_the_tab_overrides() {
        let mut engine = engine(overrides(
            &[
                (
                    MediaFeature::PrefersColorScheme,
                    keyword(MediaKeyword::Light),
                ),
                (MediaFeature::Color, MediaFeatureValue::Integer(8)),
            ],
            Some(5),
        ));
        assert_eq!(evaluate(&mut engine, "navigator.maxTouchPoints"), "5");
        assert_eq!(
            evaluate(
                &mut engine,
                "matchMedia('(prefers-color-scheme: light)').matches"
            ),
            "true"
        );
        assert_eq!(
            evaluate(
                &mut engine,
                "matchMedia('(prefers-color-scheme: dark)').matches"
            ),
            "false"
        );
        assert_eq!(
            evaluate(&mut engine, "matchMedia('(min-color: 4)').matches"),
            "true"
        );
        assert_eq!(
            evaluate(&mut engine, "matchMedia('(max-color: 4)').matches"),
            "false"
        );
        assert_eq!(
            evaluate(
                &mut engine,
                "matchMedia('not (prefers-color-scheme: bogus)').matches"
            ),
            "false"
        );
    }

    // https://drafts.csswg.org/cssom-view/#evaluate-media-queries-and-report-changes
    #[test]
    fn changing_the_overrides_reports_media_query_changes() {
        let mut engine = engine(Emulation::default());
        assert_eq!(evaluate(&mut engine, "navigator.maxTouchPoints"), "0");
        evaluate(
            &mut engine,
            "globalThis.seen = []; \
             globalThis.list = matchMedia('(prefers-reduced-motion: reduce)'); \
             list.addEventListener('change', e => seen.push(e.matches)); ''",
        );
        engine.set_emulation(overrides(
            &[(
                MediaFeature::PrefersReducedMotion,
                keyword(MediaKeyword::Reduce),
            )],
            Some(2),
        ));
        assert_eq!(evaluate(&mut engine, "seen.join()"), "true");
        assert_eq!(evaluate(&mut engine, "navigator.maxTouchPoints"), "2");
        engine.set_emulation(Emulation::default());
        assert_eq!(evaluate(&mut engine, "seen.join()"), "true,false");
        assert_eq!(evaluate(&mut engine, "navigator.maxTouchPoints"), "0");
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setMediaFeaturesOverride
    // https://drafts.csswg.org/mediaqueries-5/#mf-interaction
    #[test]
    fn pointer_and_hover_overrides_reach_style_and_combined_queries() {
        let mut engine = engine(Emulation::default());
        evaluate(
            &mut engine,
            "document.head.insertAdjacentHTML('beforeend', \
             '<style>@media (pointer: coarse) and (hover: none) { body { width: 123px } }</style>'); \
             globalThis.width = () => getComputedStyle(document.body).width; ''",
        );
        assert_ne!(evaluate(&mut engine, "width()"), "123px");
        engine.set_emulation(overrides(
            &[
                (MediaFeature::Pointer, keyword(MediaKeyword::Coarse)),
                (MediaFeature::Hover, keyword(MediaKeyword::None)),
            ],
            None,
        ));
        assert_eq!(evaluate(&mut engine, "width()"), "123px");
        assert_eq!(
            evaluate(
                &mut engine,
                "matchMedia('(pointer: coarse) and (min-width: 1px)').matches"
            ),
            "true"
        );
        assert_eq!(
            evaluate(
                &mut engine,
                "matchMedia('(any-pointer: coarse) and (min-width: 1px)').matches"
            ),
            "false"
        );
    }

    // https://drafts.csswg.org/cssom-view/#mediaquerylist
    #[test]
    fn only_lists_that_a_script_or_a_change_listener_holds_stay_alive() {
        let mut engine = engine(Emulation::default());
        evaluate(
            &mut engine,
            "globalThis.seen = []; \
             const query = '(prefers-reduced-motion: reduce)'; \
             globalThis.idle = new WeakRef(matchMedia(query)); \
             globalThis.held = matchMedia(query); \
             globalThis.heldRef = new WeakRef(held); \
             matchMedia(query).addEventListener('change', e => seen.push('listener:' + e.isTrusted)); \
             matchMedia(query).onchange = e => seen.push('handler:' + e.matches); \
             globalThis.cleared = new WeakRef((() => { \
               const list = matchMedia(query); \
               list.onchange = () => seen.push('cleared'); \
               list.onchange = null; \
               return list; \
             })()); ''",
        );
        assert_eq!(
            evaluate(
                &mut engine,
                "[idle.deref() === undefined, heldRef.deref() === held, cleared.deref() === undefined].join()"
            ),
            "true,true,true"
        );
        engine.set_emulation(overrides(
            &[(
                MediaFeature::PrefersReducedMotion,
                keyword(MediaKeyword::Reduce),
            )],
            None,
        ));
        assert_eq!(
            evaluate(&mut engine, "seen.join()"),
            "listener:true,handler:true"
        );
    }

    // https://drafts.csswg.org/cssom-view/#evaluate-media-queries-and-report-changes
    #[test]
    fn a_viewport_change_reports_media_query_changes_at_the_next_rendering_update() {
        let mut engine = engine(Emulation::default());
        evaluate(
            &mut engine,
            "globalThis.seen = []; \
             matchMedia('(max-width: 400px)').addEventListener('change', e => seen.push(e.matches)); ''",
        );
        engine
            .set_viewport(
                FrameId::MAIN,
                crate::protocol::Viewport {
                    width: 300,
                    ..crate::protocol::Viewport::DEFAULT
                },
            )
            .expect("viewport");
        assert_eq!(evaluate(&mut engine, "seen.join()"), "");
        engine.update_rendering();
        assert_eq!(evaluate(&mut engine, "seen.join()"), "true");
        engine.update_rendering();
        assert_eq!(evaluate(&mut engine, "seen.join()"), "true");
    }

    // https://w3c.github.io/webdriver-bidi/#update-emulated-forced-colors-theme
    #[test]
    fn an_explicit_media_feature_override_wins_over_the_forced_colors_theme() {
        let mut engine = engine(Emulation {
            forced_colors: Some(ForcedColorsTheme::Light),
            ..Emulation::default()
        });
        assert_eq!(
            evaluate(
                &mut engine,
                "matchMedia('(prefers-color-scheme: light)').matches"
            ),
            "true"
        );
        engine.set_emulation(Emulation {
            forced_colors: Some(ForcedColorsTheme::Light),
            media_features: [(
                MediaFeature::PrefersColorScheme,
                keyword(MediaKeyword::Dark),
            )]
            .into_iter()
            .collect(),
            ..Emulation::default()
        });
        assert_eq!(
            evaluate(
                &mut engine,
                "matchMedia('(prefers-color-scheme: light)').matches"
            ),
            "false"
        );
        assert_eq!(
            evaluate(
                &mut engine,
                "matchMedia('(prefers-color-scheme: dark)').matches"
            ),
            "true"
        );
        assert_eq!(
            evaluate(&mut engine, "matchMedia('(forced-colors: active)').matches"),
            "true"
        );
    }
}

#[cfg(test)]
mod messaging_tests {
    use super::{
        Engine, EngineGroup, ExecutionTarget, FrameId, Mount, ResponseHead, UnloadCheck, WorkerId,
    };
    use crate::RemoteValue;
    use crate::test_services::{HeldScripts, ManualClock, NullServices, ServiceWorkerHostEvent};
    use std::sync::Arc;
    use test_support::wait_until;
    use url::Url;

    fn engine() -> Engine {
        Engine::new(
            Arc::new(NullServices::default()),
            Arc::new(crate::js::Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
            &crate::Fonts::system(),
        )
    }

    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    fn cooperative_engine() -> Engine {
        cooperative_engine_with(Arc::new(NullServices::default()))
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model
    fn cooperative_engine_with(services: Arc<dyn crate::BrowserServices>) -> Engine {
        let group = EngineGroup::new(&crate::Fonts::system(), crate::WorkerHosting::Cooperative);
        Engine::in_group(
            &group,
            services,
            Arc::new(crate::js::Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
        )
    }

    fn cooperative_page(engine: &mut Engine) {
        mount_ready(
            engine,
            "https://example.test/",
            "<!doctype html><title>cooperative</title>",
        );
    }

    fn drain_until(engine: &mut Engine, mut done: impl FnMut(&mut Engine) -> bool) {
        wait_until(
            "the cooperative worker to make progress",
            std::time::Duration::from_secs(10),
            || {
                let _ready = engine.drain_ready();
                done(engine).then_some(())
            },
        );
    }

    fn evaluate(engine: &mut Engine, source: &str) -> String {
        engine.eval_in(FrameId::MAIN, source).expect("evaluate")
    }

    fn data_url(source: &str) -> String {
        let encoded =
            percent_encoding::utf8_percent_encode(source, percent_encoding::NON_ALPHANUMERIC);
        format!("data:text/javascript,{encoded}")
    }

    fn clocked_engine() -> (Engine, Arc<ManualClock>) {
        let clock = Arc::new(ManualClock::new());
        let services: Arc<dyn crate::BrowserServices> =
            Arc::new(NullServices::with_clock(rt::Clock::new(Arc::clone(&clock))));
        let engine = Engine::new(
            services,
            Arc::new(crate::js::Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
            &crate::Fonts::system(),
        );
        (engine, clock)
    }

    fn mount(url: &str, body: &str) -> Mount {
        Mount {
            head: ResponseHead::local(
                Url::parse(url).expect("mount URL"),
                Some("text/html".to_owned()),
                None,
            ),
            tab: crate::protocol::TabState::default(),
            body: body.as_bytes().to_vec(),
        }
    }

    fn mount_ready(engine: &mut Engine, url: &str, body: &str) {
        engine
            .mount_frame(FrameId::MAIN, &mount(url, body))
            .expect("mount");
        let _ready = engine.drain_ready();
    }

    fn mount_http(url: &str, body: &str, headers: &[(&str, &str)]) -> Mount {
        let headers: Vec<(String, String)> = headers
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        Mount {
            head: ResponseHead::http(
                200,
                Url::parse(url).expect("mount URL"),
                Some("text/html".to_owned()),
                &headers,
                net::AddressSpace::Public,
            ),
            tab: crate::protocol::TabState::default(),
            body: body.as_bytes().to_vec(),
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
    fn before_unload_engine(
        outcome: Option<crate::protocol::PromptOutcome>,
    ) -> (Engine, Arc<NullServices>) {
        let services = Arc::new(match outcome {
            Some(outcome) => NullServices::answering_before_unload(outcome),
            None => NullServices::default(),
        });
        let engine = Engine::new(
            Arc::clone(&services) as Arc<dyn crate::BrowserServices>,
            Arc::new(crate::js::Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
            &crate::Fonts::system(),
        );
        (engine, services)
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#activation-notification
    fn activate(engine: &Engine, frame: FrameId) {
        engine.frames[&frame].world().borrow_mut().activate_user();
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
    #[test]
    fn a_navigation_prompts_to_unload_after_the_script_that_started_it_returns() {
        let (mut engine, services) =
            before_unload_engine(Some(crate::protocol::PromptOutcome::Dismissed));
        mount_ready(
            &mut engine,
            "https://example.test/",
            "<!doctype html><script>\
                     window.fired = 0;\
                     addEventListener('beforeunload', (event) => {\
                     window.fired += 1;\
                     event.preventDefault();\
                     });\
                     </script>",
        );
        activate(&engine, FrameId::MAIN);
        let result = engine.execute_remote_in(
            FrameId::MAIN,
            crate::ScriptSource::Page("location.href = 'https://example.test/next'; 7"),
            None,
        );
        assert_eq!(result, Ok(RemoteValue::Number(7.0)));
        assert_eq!(
            evaluate(&mut engine, "String(window.fired)"),
            "0",
            "the script returns before the task that prompts"
        );
        assert_eq!(services.before_unload_prompts(), Vec::new());
        let _ready = engine.drain_ready();
        assert_eq!(evaluate(&mut engine, "String(window.fired)"), "1");
        assert_eq!(
            services.before_unload_prompts(),
            vec![FrameId::MAIN],
            "one prompt for the navigation"
        );
        assert_eq!(
            evaluate(&mut engine, "document.URL"),
            "https://example.test/",
            "a dismissed prompt keeps the document"
        );
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
    #[test]
    fn beforeunload_without_sticky_activation_fires_without_prompting() {
        let (mut engine, services) =
            before_unload_engine(Some(crate::protocol::PromptOutcome::Dismissed));
        mount_ready(
            &mut engine,
            "https://example.test/",
            "<!doctype html><script>\
                     window.fired = 0;\
                     addEventListener('beforeunload', (event) => {\
                     window.fired += 1;\
                     event.preventDefault();\
                     });\
                     </script>",
        );
        assert_eq!(
            engine.prompt_to_unload(FrameId::MAIN),
            UnloadCheck::Continue,
            "sticky activation gates the prompt"
        );
        assert_eq!(services.before_unload_prompts(), Vec::new());
        assert_eq!(evaluate(&mut engine, "String(window.fired)"), "1");
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-modals-flag
    #[test]
    fn a_sandboxed_modals_document_fires_beforeunload_without_prompting() {
        let (mut engine, services) =
            before_unload_engine(Some(crate::protocol::PromptOutcome::Dismissed));
        mount_ready(
            &mut engine,
            "https://example.test/",
            "<!doctype html><script>\
                     window.fired = 0;\
                     addEventListener('beforeunload', (event) => {\
                     window.fired += 1;\
                     event.preventDefault();\
                     });\
                     </script>",
        );
        activate(&engine, FrameId::MAIN);
        engine.frames[&FrameId::MAIN]
            .world()
            .borrow_mut()
            .install_sandbox(crate::protocol::SandboxFlags::parse(Some("allow-scripts")));
        assert_eq!(
            engine.prompt_to_unload(FrameId::MAIN),
            UnloadCheck::Continue
        );
        assert_eq!(services.before_unload_prompts(), Vec::new());
        assert_eq!(evaluate(&mut engine, "String(window.fired)"), "1");
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
    #[test]
    fn beforeunload_prompts_for_prevent_default_and_a_non_empty_return_value() {
        let (mut engine, services) =
            before_unload_engine(Some(crate::protocol::PromptOutcome::Accepted {
                text: None,
            }));
        mount_ready(
            &mut engine,
            "https://example.test/",
            "<!doctype html><script>\
                     addEventListener('beforeunload', (event) => { event.returnValue = 'unsaved'; });\
                     </script>",
        );
        activate(&engine, FrameId::MAIN);
        assert_eq!(
            engine.prompt_to_unload(FrameId::MAIN),
            UnloadCheck::Continue
        );
        assert_eq!(services.before_unload_prompts(), vec![FrameId::MAIN]);
        mount_ready(
            &mut engine,
            "https://example.test/",
            "<!doctype html><script>\
                     addEventListener('beforeunload', (event) => { event.returnValue = ''; });\
                     </script>",
        );
        activate(&engine, FrameId::MAIN);
        assert_eq!(
            engine.prompt_to_unload(FrameId::MAIN),
            UnloadCheck::Continue
        );
        assert_eq!(
            services.before_unload_prompts(),
            vec![FrameId::MAIN],
            "an empty returnValue does not prompt"
        );
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#inclusive-descendant-navigables
    #[test]
    fn a_dismissed_prompt_still_fires_beforeunload_on_the_rest_of_the_subtree() {
        let (mut engine, services) =
            before_unload_engine(Some(crate::protocol::PromptOutcome::Dismissed));
        engine
            .mount_frame(
                FrameId::MAIN,
                &mount(
                    "https://example.test/",
                    "<!doctype html><script>\
                     window.fired = 0;\
                     window.childFired = 0;\
                     addEventListener('beforeunload', (event) => {\
                     window.fired += 1;\
                     event.preventDefault();\
                     });\
                     </script><iframe srcdoc=\"<script>\
                     addEventListener('beforeunload', () => { parent.childFired += 1; });\
                     </script>\"></iframe>",
                ),
            )
            .expect("mount");
        drain_until(&mut engine, |engine| engine.frame_ids().len() > 1);
        let child = *engine
            .frame_ids()
            .iter()
            .find(|frame| **frame != FrameId::MAIN)
            .expect("the srcdoc frame");
        activate(&engine, FrameId::MAIN);
        activate(&engine, child);
        assert_eq!(
            engine.prompt_to_unload(FrameId::MAIN),
            UnloadCheck::Canceled
        );
        assert_eq!(evaluate(&mut engine, "String(window.fired)"), "1");
        assert_eq!(
            evaluate(&mut engine, "String(window.childFired)"),
            "1",
            "the subtree keeps firing after the first prompt is dismissed"
        );
        assert_eq!(
            services.before_unload_prompts(),
            vec![FrameId::MAIN],
            "one prompt for the subtree"
        );
    }

    // https://drafts.csswg.org/web-animations-1/#timeline-current-time
    #[test]
    fn a_transition_sampled_in_the_task_that_started_it_has_not_advanced() {
        let mut engine = engine();
        mount_ready(
            &mut engine,
            "https://example.test/",
            "<!doctype html><div id=box style=\"width:0px\"></div>",
        );
        let sampled = engine
            .eval_in(
                FrameId::MAIN,
                "const box = document.getElementById('box');\
                 getComputedStyle(box).width;\
                 box.style.transition = 'width 1s linear -0.5s';\
                 box.style.width = '100px';\
                 getComputedStyle(box).width;\
                 const start = performance.now();\
                 while (performance.now() - start < 30) {}\
                 box.style.color = 'red';\
                 getComputedStyle(box).width",
            )
            .expect("sample");
        assert_eq!(sampled, "50px");
    }

    #[test]
    fn execute_interrupts_a_busy_loop_at_its_budget() {
        let mut engine = engine();
        engine
            .mount_frame(
                FrameId::MAIN,
                &mount(
                    "https://example.test/",
                    "<!doctype html><title>timeout</title>",
                ),
            )
            .expect("mount");
        let result = engine.execute_remote_in(
            FrameId::MAIN,
            crate::ScriptSource::Page("while (true) {}"),
            Some(std::time::Duration::from_millis(50)),
        );
        assert!(
            matches!(
                &result,
                Err(crate::protocol::TabError::Script(
                    crate::protocol::ScriptFailure::Interrupted
                ))
            ),
            "expected Interrupted, got {result:?}"
        );
    }

    #[test]
    fn execute_accepts_a_timeout_past_instant_range() {
        let mut engine = engine();
        engine
            .mount_frame(
                FrameId::MAIN,
                &mount(
                    "https://example.test/",
                    "<!doctype html><title>timeout</title>",
                ),
            )
            .expect("mount");
        let result = engine.execute_remote_in(
            FrameId::MAIN,
            crate::ScriptSource::Page("1 + 1"),
            Some(std::time::Duration::from_millis(u64::MAX)),
        );
        assert_eq!(result, Ok(crate::RemoteValue::Number(2.0)));
    }

    #[test]
    fn a_drain_advances_running_css_animations() {
        let (mut engine, clock) = clocked_engine();
        mount_ready(
            &mut engine,
            "https://example.test/animations",
            "<!doctype html><style>\
                     @keyframes fade { from { opacity: 1 } to { opacity: 0 } }\
                     #a { animation: fade 60ms linear forwards }\
                     </style><div id=a></div><script>\
                     window.__log = [];\
                     const a = document.getElementById('a');\
                     a.addEventListener('animationstart', () => __log.push('animationstart'));\
                     a.addEventListener('animationend', () => __log.push('animationend'));\
                     </script>",
        );
        clock.advance_ms(200);
        let before = engine
            .eval_in(FrameId::MAIN, "__log.join(',')")
            .expect("log");
        assert!(
            !before.contains("animationend"),
            "event before a pump: {before}"
        );
        let _ = engine.drain_ready();
        assert_eq!(
            engine
                .eval_in(
                    FrameId::MAIN,
                    "getComputedStyle(document.getElementById('a')).opacity"
                )
                .expect("opacity"),
            "0"
        );
        let after = engine
            .eval_in(FrameId::MAIN, "__log.join(',')")
            .expect("log");
        assert!(after.contains("animationstart"), "missing start: {after}");
        assert!(after.contains("animationend"), "missing end: {after}");
    }

    // https://tc39.es/ecma262/#sec-object-environment-records-hasbinding
    #[test]
    fn an_undeclared_global_name_throws_a_reference_error() {
        let mut engine = engine();
        mount_ready(
            &mut engine,
            "https://example.test/reference",
            "<!doctype html><p>probe",
        );
        let probe = engine
            .eval_in(
                FrameId::MAIN,
                r"
                (function () {
                  const read = () => {
                    try { return String(noExistingVariable); }
                    catch (error) { return error.name; }
                  };
                  return JSON.stringify({
                    typeofName: typeof noExistingVariable,
                    contains: 'noExistingVariable' in globalThis,
                    read: read(),
                    evalRead: (() => {
                      try { return String(eval('noExistingVariable')); }
                      catch (error) { return error.name; }
                    })(),
                    functionRead: (() => {
                      try { return String(Function('return noExistingVariable')()); }
                      catch (error) { return error.name; }
                    })(),
                    strictRead: (() => {
                      try { return String((function () {
                        'use strict';
                        return noExistingVariable;
                      })()); }
                      catch (error) { return error.name; }
                    })(),
                  });
                })()
                ",
            )
            .expect("probe");
        assert_eq!(
            probe,
            r#"{"typeofName":"undefined","contains":false,"read":"ReferenceError","evalRead":"ReferenceError","functionRead":"ReferenceError","strictRead":"ReferenceError"}"#
        );
    }

    // https://html.spec.whatwg.org/multipage/semantics.html#fetching-and-processing-a-resource-from-a-link-element
    #[test]
    fn a_queued_stylesheet_fetch_is_ready_work_while_another_dial_hangs() {
        let started = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let cancelled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let mut engine = Engine::new(
            Arc::new(NullServices::hanging_dial(started.clone(), cancelled)),
            Arc::new(crate::js::Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
            &crate::Fonts::system(),
        );
        engine
            .mount_frame(
                FrameId::MAIN,
                &mount_http(
                    "https://example.test/",
                    "<!doctype html><link rel=stylesheet href=/a.css><p>x",
                    &[],
                ),
            )
            .expect("mount");
        let _ready = engine.drain_ready();
        assert!(started.load(std::sync::atomic::Ordering::Acquire));
        assert!(!engine.has_ready_work());
        engine
            .eval_in(
                FrameId::MAIN,
                "const link = document.createElement('link'); link.rel = 'stylesheet'; link.href = '/b.css'; document.head.append(link);",
            )
            .expect("append");
        assert!(engine.has_ready_work());
    }

    #[test]
    fn message_posted_before_navigation_never_fires_in_the_replacement_document() {
        let mut engine = engine();
        mount_ready(
            &mut engine,
            "https://example.test/one",
            "<!doctype html><p>one",
        );
        // https://html.spec.whatwg.org/multipage/webappapis.html#queue-a-global-task
        engine
            .eval_in(FrameId::MAIN, "postMessage('queued', '*')")
            .expect("post");
        engine
            .mount_frame(
                FrameId::MAIN,
                &mount(
                    "https://example.test/two",
                    "<!doctype html><script>window.__ready = true; window.__hits = 0; window.onmessage = function () { window.__hits++; };</script>",
                ),
            )
            .expect("replace");
        let _ready = engine.drain_ready();
        assert_eq!(
            engine
                .eval_in(FrameId::MAIN, "String(window.__hits)")
                .expect("hits"),
            "0",
            "the replacement document must not receive the old document's message"
        );
        assert_eq!(
            engine
                .eval_in(FrameId::MAIN, "String(window.__ready)")
                .expect("ready"),
            "true",
            "the new document must have run its script"
        );
    }

    #[test]
    fn an_about_blank_navigation_keeps_its_own_history_entry() {
        let mut engine = engine();
        mount_ready(
            &mut engine,
            "http://a.test/",
            "<!doctype html><iframe name=f srcdoc=\"<p>one</p>\"></iframe>",
        );
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#session-history-entry
        engine
            .eval_in(FrameId::MAIN, "window.open('about:blank', 'f')")
            .expect("blank navigation");
        let _ready = engine.drain_ready();
        engine
            .eval_in(
                FrameId::MAIN,
                "document.querySelector('iframe').srcdoc = '<p>two</p>'",
            )
            .expect("srcdoc navigation");
        let _ready = engine.drain_ready();
        let child = engine
            .frames
            .keys()
            .copied()
            .find(|frame| *frame != FrameId::MAIN)
            .expect("child frame");
        let events = engine.take_browser_events().expect("events");
        let child_entries: Vec<crate::protocol::EntryId> = events
            .iter()
            .filter(|(frame, _)| *frame == child)
            .filter_map(|(_, event)| match event {
                crate::protocol::BrowserEvent::FrameAdded { entry, .. }
                | crate::protocol::BrowserEvent::NavigationStarted { entry, .. } => Some(*entry),
                _ => None,
            })
            .collect();
        assert_eq!(
            child_entries.len(),
            4,
            "initial about:blank, first srcdoc, blank navigation, and second srcdoc each allocate a distinct EntryId"
        );
        assert_eq!(engine.entry_cache.len(), 4);
        let joint = |current_step| crate::protocol::JointHistorySnapshot {
            revision: u64::MAX,
            history: crate::protocol::JointHistory {
                current_step,
                frames: std::collections::BTreeMap::from([
                    (FrameId::MAIN, vec![0]),
                    (child, vec![0, 1, 2, 3]),
                ]),
                retained: std::collections::BTreeMap::new(),
            },
        };
        engine.set_history(&joint(2), &[(child, None)]);
        let iframe = "document.querySelector('iframe').contentWindow";
        assert_eq!(
            engine
                .eval_in(FrameId::MAIN, &format!("String({iframe}.history.length)"))
                .expect("length"),
            "4",
            "the mirror reports the joint length the browser sent"
        );
        let blank = crate::protocol::HistorySnapshot {
            joint: joint(1),
            restore: crate::protocol::DocumentRestore::default(),
        };
        engine
            .traverse_frame_history(
                child,
                child_entries[2],
                "about:blank",
                &blank,
                &crate::FrameHistoryStep::Traverse,
            )
            .expect("traverse");
        let _ready = engine.drain_ready();
        assert_eq!(
            engine
                .eval_in(FrameId::MAIN, &format!("String({iframe}.location.href)"))
                .expect("href"),
            "about:blank",
            "going back restores the blank document the navigation created"
        );
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#url-and-history-update-steps
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate-to-a-fragment
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps
    #[test]
    fn history_updates_carry_their_kind() {
        let mut engine = engine();
        mount_ready(
            &mut engine,
            "https://example.test/page",
            "<!doctype html><iframe></iframe>",
        );
        let _events = engine.take_browser_events().expect("events");
        let child = engine
            .frames
            .keys()
            .copied()
            .find(|frame| *frame != FrameId::MAIN)
            .expect("child frame");
        engine
            .eval_in(
                FrameId::MAIN,
                "history.pushState({}, '', '/pushed');\
                 history.replaceState({}, '', '/replaced');\
                 location.hash = 'frag';\
                 document.querySelector('iframe').contentDocument.open();",
            )
            .expect("script");
        let _ready = engine.drain_ready();
        let events = engine.take_browser_events().expect("events");
        let updates: Vec<(
            FrameId,
            &str,
            crate::protocol::HistoryHandling,
            crate::protocol::HistoryUpdateKind,
            bool,
        )> = events
            .iter()
            .filter_map(|(frame, event)| match event {
                crate::protocol::BrowserEvent::HistoryUpdated {
                    url,
                    state,
                    handling,
                    kind,
                } => Some((*frame, url.as_str(), *handling, *kind, state.is_some())),
                _ => None,
            })
            .collect();
        assert_eq!(
            updates,
            vec![
                (
                    FrameId::MAIN,
                    "https://example.test/pushed",
                    crate::protocol::HistoryHandling::Push,
                    crate::protocol::HistoryUpdateKind::HistoryUpdate,
                    true,
                ),
                (
                    FrameId::MAIN,
                    "https://example.test/replaced",
                    crate::protocol::HistoryHandling::Replace,
                    crate::protocol::HistoryUpdateKind::HistoryUpdate,
                    true,
                ),
                (
                    FrameId::MAIN,
                    "https://example.test/replaced#frag",
                    crate::protocol::HistoryHandling::Push,
                    crate::protocol::HistoryUpdateKind::Fragment,
                    false,
                ),
                (
                    child,
                    "https://example.test/replaced",
                    crate::protocol::HistoryHandling::Replace,
                    crate::protocol::HistoryUpdateKind::HistoryUpdate,
                    false,
                ),
            ],
            "only the fragment navigation is a fragment kind, and document.open takes the entry URL without its fragment or fabricating a state payload"
        );
    }

    fn file_dialogs(engine: &mut Engine) -> Vec<(u64, bool)> {
        let _ready = engine.drain_ready();
        engine
            .take_browser_events()
            .expect("events")
            .into_iter()
            .filter_map(|(_, event)| match event {
                crate::protocol::BrowserEvent::FileDialogOpened { picker, multiple } => {
                    Some((picker, multiple))
                }
                _ => None,
            })
            .collect()
    }

    fn next_worker_event(engine: &mut Engine) -> (FrameId, crate::protocol::BrowserEvent) {
        wait_until(
            "a worker browser event",
            std::time::Duration::from_secs(10),
            || {
                let _ready = engine.drain_ready();
                engine
                    .take_browser_events()
                    .expect("events")
                    .into_iter()
                    .find(|(_, event)| {
                        matches!(
                            event,
                            crate::protocol::BrowserEvent::WorkerStarted(_)
                                | crate::protocol::BrowserEvent::WorkerStopped { .. }
                        )
                    })
            },
        )
    }

    fn start_worker_script(
        engine: &mut Engine,
        worker: WorkerId,
        source: &str,
    ) -> Result<crate::RemoteValue, crate::TabError> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        engine.start_worker_execute(
            id,
            worker,
            crate::ScriptSource::DriverEval(crate::DriverScript::new(source)),
            None,
        )?;
        let (_, result) = wait_until(
            "the worker script result",
            std::time::Duration::from_secs(10),
            || {
                let _ready = engine.drain_ready();
                engine
                    .take_worker_script_results()
                    .into_iter()
                    .find(|(reply, _)| *reply == id)
            },
        );
        result
    }

    fn worker_events_for(
        engine: &mut Engine,
        window: std::time::Duration,
    ) -> Vec<crate::protocol::BrowserEvent> {
        let deadline = std::time::Instant::now() + window;
        let mut out = Vec::new();
        while std::time::Instant::now() < deadline {
            let _ready = engine.drain_ready();
            for (_, event) in engine.take_browser_events().expect("events") {
                if matches!(
                    event,
                    crate::protocol::BrowserEvent::WorkerStarted(_)
                        | crate::protocol::BrowserEvent::WorkerOwnerAdded { .. }
                        | crate::protocol::BrowserEvent::WorkerStopped { .. }
                ) {
                    out.push(event);
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        out
    }

    // https://html.spec.whatwg.org/multipage/workers.html#run-a-worker
    // https://w3c.github.io/webdriver-bidi/#event-script-realmCreated
    // https://w3c.github.io/webdriver-bidi/#event-script-realmDestroyed
    #[test]
    fn a_dedicated_worker_reports_its_realm_and_runs_browser_script() {
        let mut engine = engine();
        mount_ready(
            &mut engine,
            "https://example.test/",
            "<!doctype html><body>",
        );
        let _events = engine.take_browser_events();
        engine
            .eval_in(
                FrameId::MAIN,
                "window.w = new Worker(URL.createObjectURL(new Blob(['self.counter = 41'])))",
            )
            .expect("spawn");
        let (
            frame,
            crate::protocol::BrowserEvent::WorkerStarted(crate::protocol::WorkerStart {
                worker,
                owner,
                url,
                shared,
            }),
        ) = next_worker_event(&mut engine)
        else {
            panic!("the first worker event is its start");
        };
        assert_eq!(
            owner,
            crate::protocol::WorkerOwner::Document(frame),
            "a dedicated worker's events belong to the creating document"
        );
        assert_eq!(
            owner,
            crate::protocol::WorkerOwner::Document(FrameId::MAIN),
            "the creating document owns the worker"
        );
        assert!(url.starts_with("blob:"), "the worker script URL: {url}");
        assert!(!shared, "a dedicated worker");
        let value =
            start_worker_script(&mut engine, worker, "self.counter + 1").expect("worker script");
        assert_eq!(
            value,
            crate::RemoteValue::Number(42.0),
            "runs in the worker global"
        );
        assert!(
            engine
                .start_worker_execute(9_999_999, worker, crate::ScriptSource::Page("1"), None)
                .is_err(),
            "only browser script reaches a worker"
        );
        engine
            .eval_in(FrameId::MAIN, "w.terminate()")
            .expect("terminate");
        assert_eq!(
            next_worker_event(&mut engine).1,
            crate::protocol::BrowserEvent::WorkerStopped { worker },
            "terminating the worker reports its realm gone"
        );
        assert!(
            start_worker_script(&mut engine, worker, "1").is_err(),
            "a stopped worker runs no script"
        );
    }

    // https://html.spec.whatwg.org/multipage/workers.html#workernavigator
    // https://html.spec.whatwg.org/multipage/system-state.html#dom-navigator-useragent
    #[test]
    fn a_worker_reads_the_live_user_agent() {
        let mut engine = engine();
        mount_ready(
            &mut engine,
            "https://example.test/",
            "<!doctype html><body>",
        );
        let _events = engine.take_browser_events();
        engine
            .eval_in(
                FrameId::MAIN,
                "window.w = new Worker(URL.createObjectURL(new Blob(['self.ready = true'])))",
            )
            .expect("spawn");
        let (
            _,
            crate::protocol::BrowserEvent::WorkerStarted(crate::protocol::WorkerStart {
                worker,
                ..
            }),
        ) = next_worker_event(&mut engine)
        else {
            panic!("the first worker event is its start");
        };
        let default = net::ValidIdentity::default()
            .user_agent()
            .as_str()
            .to_owned();
        assert_eq!(
            start_worker_script(&mut engine, worker, "navigator.userAgent").expect("user agent"),
            crate::RemoteValue::String(default)
        );

        let identity = net::ValidIdentity::try_from(net::IdentitySpec::Custom(
            net::UserAgent::parse("worker-live/1.0").expect("user agent"),
        ))
        .expect("identity");
        engine.set_identity(identity);
        assert_eq!(
            start_worker_script(&mut engine, worker, "navigator.userAgent").expect("user agent"),
            crate::RemoteValue::String("worker-live/1.0".to_owned()),
            "a worker reads the identity the engine holds now"
        );

        engine
            .eval_in(FrameId::MAIN, "w.terminate()")
            .expect("terminate");
    }

    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate
    #[test]
    fn a_worker_promise_settles_without_blocking_the_main_thread() {
        let mut engine = engine();
        mount_ready(
            &mut engine,
            "https://example.test/",
            "<!doctype html><body>",
        );
        let _events = engine.take_browser_events();
        engine
            .eval_in(
                FrameId::MAIN,
                "window.w = new Worker(URL.createObjectURL(new Blob([\
                 'self.ready = false; setTimeout(() => { self.ready = true; self.answer = 42 }, 20)'])))",
            )
            .expect("spawn");
        let (
            _,
            crate::protocol::BrowserEvent::WorkerStarted(crate::protocol::WorkerStart {
                worker,
                ..
            }),
        ) = next_worker_event(&mut engine)
        else {
            panic!("the first worker event is its start");
        };
        let started = std::time::Instant::now();
        assert!(
            engine
                .add_js_waiter(
                    1,
                    ExecutionTarget::Worker(worker),
                    crate::ScriptSource::DriverEval(crate::DriverScript::new(
                        "self.ready".to_owned(),
                    ))
                )
                .is_ok(),
            "the waiter reaches the worker"
        );
        assert!(
            started.elapsed() < std::time::Duration::from_millis(500),
            "registering a worker waiter must not block the renderer main thread"
        );
        assert_eq!(
            engine.eval_in(FrameId::MAIN, "1 + 1").expect("main thread"),
            "2",
            "the renderer main thread keeps running while the worker awaits its timer"
        );
        wait_until(
            "the worker promise to settle",
            std::time::Duration::from_secs(10),
            || {
                let _ready = engine.drain_ready();
                engine
                    .settle_js_waiters()
                    .iter()
                    .any(|(id, _)| *id == 1)
                    .then_some(())
            },
        );
        assert_eq!(
            start_worker_script(&mut engine, worker, "self.answer").expect("worker script"),
            crate::RemoteValue::Number(42.0),
            "the awaited worker promise resolved"
        );
    }

    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate
    #[test]
    fn terminating_a_worker_settles_its_pending_waiter() {
        let mut engine = engine();
        mount_ready(
            &mut engine,
            "https://example.test/",
            "<!doctype html><body>",
        );
        let _events = engine.take_browser_events();
        engine
            .eval_in(
                FrameId::MAIN,
                "window.w = new Worker(URL.createObjectURL(new Blob(['self.ready = false'])))",
            )
            .expect("spawn");
        let (
            _,
            crate::protocol::BrowserEvent::WorkerStarted(crate::protocol::WorkerStart {
                worker,
                ..
            }),
        ) = next_worker_event(&mut engine)
        else {
            panic!("the first worker event is its start");
        };
        // https://w3c.github.io/ServiceWorker/#service-worker-concept — the browser's service worker ids and this renderer's worker ids are separate, so a number never crosses over.
        assert_eq!(
            engine.add_service_worker_js_waiter(
                8,
                worker.get(),
                crate::ScriptSource::DriverEval(crate::DriverScript::new("true".to_owned())),
            ),
            Err(crate::protocol::TabError::UnknownWorker {
                worker: worker.get()
            }),
            "a dedicated worker is not a service worker"
        );
        engine
            .add_js_waiter(
                7,
                ExecutionTarget::Worker(worker),
                crate::ScriptSource::DriverEval(crate::DriverScript::new("self.ready".to_owned())),
            )
            .expect("a live worker waiter");
        engine
            .eval_in(FrameId::MAIN, "w.terminate()")
            .expect("terminate");
        wait_until(
            "a terminated worker to settle its waiter",
            std::time::Duration::from_secs(10),
            || {
                let _ready = engine.drain_ready();
                engine
                    .settle_js_waiters()
                    .iter()
                    .any(|(id, _)| *id == 7)
                    .then_some(())
            },
        );
        assert!(
            start_worker_script(&mut engine, worker, "1").is_err(),
            "a stopped worker runs no script"
        );
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#unload-a-document
    #[test]
    fn navigating_the_creating_document_stops_its_dedicated_worker() {
        let mut engine = engine();
        mount_ready(
            &mut engine,
            "https://example.test/",
            "<!doctype html><body>",
        );
        let _events = engine.take_browser_events();
        engine
            .eval_in(
                FrameId::MAIN,
                "window.w = new Worker(URL.createObjectURL(new Blob(['self.value = 1'])))",
            )
            .expect("spawn");
        let (
            _,
            crate::protocol::BrowserEvent::WorkerStarted(crate::protocol::WorkerStart {
                worker,
                ..
            }),
        ) = next_worker_event(&mut engine)
        else {
            panic!("the first worker event is its start");
        };
        engine
            .mount_frame(
                FrameId::MAIN,
                &mount("https://example.test/", "<!doctype html><body>next"),
            )
            .expect("navigate");
        assert_eq!(
            next_worker_event(&mut engine).1,
            crate::protocol::BrowserEvent::WorkerStopped { worker },
            "navigating the creating document stops its dedicated worker"
        );
        assert!(
            start_worker_script(&mut engine, worker, "self.value").is_err(),
            "a worker of a replaced document runs no script"
        );
    }

    // https://html.spec.whatwg.org/multipage/workers.html#shared-worker-creation-steps
    #[test]
    fn navigating_a_shared_workers_creator_keeps_it_alive_for_another_frame() {
        let mut engine = engine();
        mount_ready(
            &mut engine,
            "https://example.test/",
            "<!doctype html><body><iframe srcdoc=\"<body>child</body>\"></iframe>",
        );
        let _events = engine.take_browser_events();
        let child = engine
            .frame_ids()
            .into_iter()
            .find(|frame| *frame != FrameId::MAIN)
            .expect("the iframe");
        engine
            .eval_in(
                FrameId::MAIN,
                "window.sharedUrl = URL.createObjectURL(new Blob([\
                 'self.onconnect = e => { e.ports[0].start(); e.ports[0].postMessage(7) }']))",
            )
            .expect("worker script");
        engine
            .eval_in(
                child,
                "window.sw = new SharedWorker(parent.sharedUrl, 'shared')",
            )
            .expect("the child creates the shared worker");
        let (
            owner_frame,
            crate::protocol::BrowserEvent::WorkerStarted(crate::protocol::WorkerStart {
                worker,
                shared,
                ..
            }),
        ) = next_worker_event(&mut engine)
        else {
            panic!("the first worker event is its start");
        };
        assert_eq!(owner_frame, child, "the creating document owns the worker");
        assert!(shared, "a shared worker");
        engine
            .eval_in(
                FrameId::MAIN,
                "window.sw = new SharedWorker(window.sharedUrl, 'shared')",
            )
            .expect("the main frame joins the shared worker");
        let _ready = engine.drain_ready();
        let _events = engine.take_browser_events();
        engine
            .eval_in(
                FrameId::MAIN,
                "document.querySelector('iframe').srcdoc = '<body>moved</body>'",
            )
            .expect("navigate the creator");
        let events = worker_events_for(&mut engine, std::time::Duration::from_millis(200));
        assert!(
            !events.iter().any(|event| matches!(
                event,
                crate::protocol::BrowserEvent::WorkerStopped { worker: stopped } if *stopped == worker
            )),
            "the shared worker outlives its creating document: {events:?}"
        );
        assert_eq!(
            start_worker_script(&mut engine, worker, "1").expect("live shared worker"),
            crate::RemoteValue::Number(1.0),
            "another frame still holds the shared worker"
        );
        engine
            .mount_frame(
                FrameId::MAIN,
                &mount("https://example.test/", "<!doctype html><body>next"),
            )
            .expect("navigate the last owner");
        assert_eq!(
            next_worker_event(&mut engine).1,
            crate::protocol::BrowserEvent::WorkerStopped { worker },
            "the last owner going away stops the shared worker"
        );
        assert!(
            start_worker_script(&mut engine, worker, "1").is_err(),
            "a stopped shared worker runs no script"
        );
    }

    // https://html.spec.whatwg.org/multipage/input.html#show-the-picker,-if-applicable
    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-file-dialog-opened
    #[test]
    fn a_file_input_reports_its_picker_only_with_transient_activation() {
        let mut engine = engine();
        mount_ready(
            &mut engine,
            "https://example.test/",
            "<!doctype html><input id=one type=file><input id=many type=file multiple>\
                     <input id=off type=file disabled>",
        );
        let _events = engine.take_browser_events();
        engine.eval_in(FrameId::MAIN, "one.click()").expect("click");
        assert!(
            file_dialogs(&mut engine).is_empty(),
            "no picker without transient activation"
        );
        let activate = |engine: &Engine| {
            engine.frames[&FrameId::MAIN]
                .world()
                .borrow_mut()
                .activate_user();
        };
        activate(&engine);
        engine.eval_in(FrameId::MAIN, "off.click()").expect("click");
        assert!(
            file_dialogs(&mut engine).is_empty(),
            "a disabled file input shows no picker"
        );
        activate(&engine);
        engine
            .eval_in(FrameId::MAIN, "many.click()")
            .expect("click");
        let opened = file_dialogs(&mut engine);
        assert!(
            matches!(opened.as_slice(), [(_, true)]),
            "one multiple picker: {opened:?}"
        );
        engine.eval_in(FrameId::MAIN, "one.click()").expect("click");
        assert!(
            file_dialogs(&mut engine).is_empty(),
            "the click consumed the activation"
        );
        activate(&engine);
        engine
            .eval_in(FrameId::MAIN, "one.showPicker()")
            .expect("showPicker");
        let opened = file_dialogs(&mut engine);
        assert!(
            matches!(opened.as_slice(), [(_, false)]),
            "showPicker() opens a single-file picker: {opened:?}"
        );
    }

    // https://html.spec.whatwg.org/multipage/input.html#common-input-element-apis:show-the-picker,-if-applicable
    #[test]
    fn a_dismissed_file_picker_fires_a_trusted_cancel_event() {
        let mut engine = engine();
        mount_ready(
            &mut engine,
            "https://example.test/",
            "<!doctype html><input id=one type=file>",
        );
        engine
            .eval_in(
                FrameId::MAIN,
                "globalThis.seen = null;\
                 document.getElementById('one').addEventListener('cancel', event => {\
                 globalThis.seen = [event.type, event.isTrusted, event.bubbles]; });\
                 globalThis.Event = function Event() { return { spoofed: true }; };",
            )
            .expect("listener");
        engine.frames[&FrameId::MAIN]
            .world()
            .borrow_mut()
            .activate_user();
        engine
            .eval_in(FrameId::MAIN, "document.getElementById('one').click()")
            .expect("click");
        let opened = file_dialogs(&mut engine);
        let [(picker, false)] = opened.as_slice() else {
            panic!("one single-file picker: {opened:?}");
        };
        engine
            .cancel_file_picker(FrameId::MAIN, *picker)
            .expect("cancel");
        let _ready = engine.drain_ready();
        assert_eq!(
            engine
                .eval_in(FrameId::MAIN, "String(globalThis.seen)")
                .expect("seen"),
            "cancel,true,true",
            "the page's Event constructor cannot spoof the browser's cancel event"
        );
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-history-back
    #[test]
    fn a_child_push_state_precedes_the_back_it_queues() {
        let mut engine = engine();
        mount_ready(
            &mut engine,
            "https://example.test/",
            "<!doctype html><iframe></iframe>",
        );
        let child = engine
            .frames
            .keys()
            .copied()
            .find(|frame| *frame != FrameId::MAIN)
            .expect("child frame");
        // https://w3c.github.io/FileAPI/#blob-url-entry-environment
        engine
            .eval_in(
                FrameId::MAIN,
                "const f = document.querySelector('iframe');\
                 f.src = URL.createObjectURL(new Blob(['<p>one</p>'], {type: 'text/html'}));",
            )
            .expect("blob load");
        let _ready = engine.drain_ready();
        let outcome = engine
            .eval_in(
                FrameId::MAIN,
                "const w = document.querySelector('iframe').contentWindow;\
                 let r; try { w.history.pushState({}, '', '#pushed'); w.history.back(); r = 'ok'; }\
                 catch (e) { r = String(e); } r",
            )
            .expect("script");
        assert_eq!(outcome, "ok", "the child history calls succeeded");
        let _ready = engine.drain_ready();
        let events = engine.take_browser_events().expect("events");
        let history: Vec<&crate::protocol::BrowserEvent> = events
            .iter()
            .filter(|(frame, _)| *frame == child)
            .map(|(_, event)| event)
            .filter(|event| {
                matches!(
                    event,
                    crate::protocol::BrowserEvent::HistoryUpdated { .. }
                        | crate::protocol::BrowserEvent::HistoryTraversal { .. }
                )
            })
            .collect();
        assert!(
            matches!(
                history.first(),
                Some(crate::protocol::BrowserEvent::HistoryUpdated {
                    handling: crate::protocol::HistoryHandling::Push,
                    ..
                })
            ),
            "the push reaches the browser before the back: {history:?}"
        );
        assert!(
            matches!(
                history.get(1),
                Some(crate::protocol::BrowserEvent::HistoryTraversal {
                    traversals,
                    steps_since: 0,
                    ..
                }) if matches!(traversals[..], [crate::protocol::QueuedTraversal { delta: -1, .. }])
            ),
            "the back follows it: {history:?}"
        );
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#clear-the-forward-session-history
    #[test]
    fn a_history_sync_truncates_a_cleared_forward_branch() {
        let mut engine = engine();
        mount_ready(
            &mut engine,
            "https://example.test/",
            "<!doctype html><iframe srcdoc=\"<p>one</p>\"></iframe>",
        );
        let child = engine
            .frames
            .keys()
            .copied()
            .find(|frame| *frame != FrameId::MAIN)
            .expect("child frame");
        engine
            .eval_in(
                FrameId::MAIN,
                "document.querySelector('iframe').srcdoc = '<p>two</p>'",
            )
            .expect("second load");
        let _ready = engine.drain_ready();
        let events = engine.take_browser_events().expect("events");
        let child_entries: Vec<crate::protocol::EntryId> = events
            .iter()
            .filter(|(frame, _)| *frame == child)
            .filter_map(|(_, event)| match event {
                crate::protocol::BrowserEvent::FrameAdded { entry, .. }
                | crate::protocol::BrowserEvent::NavigationStarted { entry, .. } => Some(*entry),
                _ => None,
            })
            .collect();
        assert_eq!(child_entries.len(), 3);
        assert_eq!(engine.entry_cache.len(), 3);

        engine.evict_history_entries(&[child_entries[0], child_entries[2]]);
        assert_eq!(engine.entry_cache.len(), 1, "the evicted entries are gone");
        assert!(!engine.entry_cache.contains_key(&child_entries[0]));
        assert!(engine.entry_cache.contains_key(&child_entries[1]));
        assert!(!engine.entry_cache.contains_key(&child_entries[2]));
    }

    #[test]
    fn mutations_in_one_batch_settle_once() {
        let (mut engine, _clock) = clocked_engine();
        mount_ready(
            &mut engine,
            "https://example.test/",
            "<!doctype html><div id=d style=\"width:1px;height:1px\"></div>",
        );
        engine
            .frames
            .get_mut(&FrameId::MAIN)
            .expect("main frame")
            .reset_layout_resolve_passes();
        engine
            .eval_in(
                FrameId::MAIN,
                "var d = document.getElementById('d'); \
                 for (let i = 0; i < 50; i++) { \
                   setTimeout(() => { d.style.width = (i + 2) + 'px'; }, 0); \
                 }",
            )
            .expect("schedule mutations");
        let _ready = engine.drain_ready();
        assert_eq!(
            engine
                .frames
                .get(&FrameId::MAIN)
                .expect("main frame")
                .layout_resolve_passes(),
            1,
            "fifty tasks' mutations before the next paint must share one resolve"
        );
    }

    // https://w3c.github.io/webdriver-bidi/#run-webdriver-bidi-preload-scripts
    #[test]
    fn init_scripts_run_in_their_own_world_before_page_script() {
        let mut engine = engine();
        let mut page = mount(
            "https://example.test/preload",
            "<!doctype html><script>window.seen = [window.fromPage, window.fromBrowser, window.fromSandbox].join();</script>",
        );
        page.head.init_scripts = vec![
            (
                crate::InitScriptId::Tab(1),
                std::sync::Arc::new(crate::ScriptSource::Page(
                    "window.fromPage = 'page'".to_owned(),
                )),
            ),
            (
                crate::InitScriptId::Tab(2),
                std::sync::Arc::new(crate::ScriptSource::DriverEval(crate::DriverScript::new(
                    "(() => { window.fromBrowser = 'browser'; })()".to_owned(),
                ))),
            ),
            (
                crate::InitScriptId::Context(3),
                std::sync::Arc::new(crate::ScriptSource::Isolated {
                    world: "preload".to_owned(),
                    source: "(() => { window.fromSandbox = 'sandbox'; })()".to_owned(),
                }),
            ),
        ];
        engine.mount_frame(FrameId::MAIN, &page).expect("mount");
        let _ready = engine.drain_ready();
        let main = engine
            .execute_remote_in(
                FrameId::MAIN,
                crate::ScriptSource::Page("String(window.seen)"),
                None,
            )
            .expect("main world");
        assert!(
            matches!(main, crate::RemoteValue::String(ref value) if value == "page,browser,"),
            "page script sees main-world preloads but not the sandbox one: {main:?}"
        );
        let sandbox = engine
            .execute_remote_in(
                FrameId::MAIN,
                crate::ScriptSource::Isolated {
                    world: "preload",
                    source: "String(window.fromSandbox) + ',' + String(window.fromPage)",
                },
                None,
            )
            .expect("sandbox");
        assert!(
            matches!(sandbox, crate::RemoteValue::String(ref value) if value == "sandbox,undefined"),
            "the sandbox preload ran in the sandbox only: {sandbox:?}"
        );
    }

    // https://w3c.github.io/webdriver-bidi/#run-webdriver-bidi-preload-scripts
    #[test]
    fn adding_an_init_script_twice_keeps_one_copy() {
        let mut engine = engine();
        let source = std::sync::Arc::new(crate::ScriptSource::Page(
            "window.count = (window.count || 0) + 1".to_owned(),
        ));
        let id = crate::InitScriptId::Tab(9);
        engine.add_init_script(id, &source, crate::ScriptInstallTiming::OnlyNextDocument);
        engine.add_init_script(id, &source, crate::ScriptInstallTiming::OnlyNextDocument);
        engine
            .mount_frame(FrameId::MAIN, &{
                let mut page = mount("https://example.test/twice", "<!doctype html>");
                page.head.init_scripts = engine.init_scripts.borrow().clone();
                page
            })
            .expect("mount");
        let _ready = engine.drain_ready();
        let count = engine
            .execute_remote_in(
                FrameId::MAIN,
                crate::ScriptSource::Page("String(window.count)"),
                None,
            )
            .expect("count");
        assert!(
            matches!(count, crate::RemoteValue::String(ref value) if value == "1"),
            "a duplicate id must not run twice: {count:?}"
        );
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld
    #[test]
    fn isolated_world_queries_use_its_realm_and_its_timers_fire_there() {
        let mut engine = engine();
        mount_ready(
            &mut engine,
            "https://example.test/isolated-world",
            "<!doctype html><p>one</p><p>two</p>",
        );
        let query = engine
            .execute_remote_in(
                FrameId::MAIN,
                crate::ScriptSource::Isolated {
                    world: "probe",
                    source: r"
                    (function () {
                      const list = document.querySelectorAll('p');
                      setTimeout(() => { window.__isolatedTimer = true; }, 0);
                      return JSON.stringify({
                        ownPrototype: Object.getPrototypeOf(list) === NodeList.prototype,
                        instance: list instanceof NodeList,
                        length: list.length,
                      });
                    })()
                    ",
                },
                None,
            )
            .expect("isolated query");
        assert!(
            matches!(
                query,
                crate::RemoteValue::String(ref value)
                    if value == r#"{"ownPrototype":true,"instance":true,"length":2}"#
            ),
            "the isolated NodeList must use the isolated realm: {query:?}"
        );
        for _ in 0..20 {
            let _ready = engine.drain_ready();
            let fired = engine
                .execute_remote_in(
                    FrameId::MAIN,
                    crate::ScriptSource::Isolated {
                        world: "probe",
                        source: "String(window.__isolatedTimer === true)",
                    },
                    None,
                )
                .expect("isolated timer probe");
            if matches!(fired, crate::RemoteValue::String(ref value) if value == "true") {
                return;
            }
        }
        panic!("a timer scheduled in the isolated world must fire in that world");
    }

    fn mount_with_isolated_world(engine: &mut Engine, url: &str) {
        mount_ready(engine, url, "<!doctype html><p>one</p>");
        engine
            .execute_remote_in(
                FrameId::MAIN,
                crate::ScriptSource::Isolated {
                    world: "probe",
                    source: "document.querySelectorAll('p').length",
                },
                None,
            )
            .expect("isolated query");
    }

    fn worlds(engine: &Engine) -> Vec<std::rc::Weak<std::cell::RefCell<crate::js::World>>> {
        let document = engine.frames.get(&FrameId::MAIN).expect("main frame");
        let mut worlds = document.isolated_worlds();
        worlds.push(std::rc::Rc::downgrade(&document.world()));
        worlds
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-document
    #[test]
    fn releasing_the_engine_frees_every_realm_world() {
        let mut engine = engine();
        mount_with_isolated_world(&mut engine, "https://example.test/release");
        let worlds = worlds(&engine);
        assert_eq!(worlds.len(), 2, "the main and the isolated world");
        engine.release();
        drop(engine);
        assert!(
            worlds.iter().all(|world| world.upgrade().is_none()),
            "a released tab's realms must not keep their worlds alive"
        );
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-document
    #[test]
    fn dropping_the_engine_without_release_frees_every_realm_world() {
        let mut engine = engine();
        mount_with_isolated_world(&mut engine, "https://example.test/drop");
        let worlds = worlds(&engine);
        assert_eq!(worlds.len(), 2, "the main and the isolated world");
        drop(engine);
        assert!(
            worlds.iter().all(|world| world.strong_count() == 0),
            "dropping a tab without explicit release must not leak its worlds"
        );
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-document
    #[test]
    fn releasing_the_engine_frees_a_world_whose_page_holds_callbacks() {
        let pages = [
            ("animation frame", "requestAnimationFrame(() => {});"),
            ("timeout", "setTimeout(() => {}, 100000);"),
            ("interval", "setInterval(() => {}, 100000);"),
            ("listener", "addEventListener('click', () => {});"),
            ("pending promise", "new Promise(() => {}).then(() => {});"),
            ("dynamic import", "import('/module.js').catch(() => {});"),
            ("pending fetch", "fetch('/data').catch(() => {});"),
            (
                "mutation observer",
                "new MutationObserver(() => {}).observe(document.documentElement, { childList: true });",
            ),
            (
                "resize observer",
                "new ResizeObserver(() => {}).observe(document.documentElement);",
            ),
            (
                "intersection observer",
                "new IntersectionObserver(() => {}).observe(document.documentElement);",
            ),
            (
                "custom element",
                "customElements.define('x-probe', class extends HTMLElement {});",
            ),
            (
                "message port",
                "const channel = new MessageChannel(); channel.port1.onmessage = () => {};",
            ),
            (
                "broadcast channel",
                "new BroadcastChannel('probe').onmessage = () => {};",
            ),
            (
                "abort signal",
                "AbortSignal.timeout(100000).onabort = () => {};",
            ),
        ];
        let documents = [
            (
                "module script",
                "<script type=module>globalThis.ran = true;</script>",
            ),
            (
                "module parse error",
                "<script type=module src=\"data:text/javascript,(\"></script>\
                 <script type=module>globalThis.ran = true;</script>",
            ),
            (
                "json module",
                "<script type=module>import data from 'data:application/json,{}' with { type: 'json' }; \
                 globalThis.ran = true;</script>",
            ),
        ];
        let mut leaked = Vec::new();
        for (name, source) in pages
            .iter()
            .map(|(name, source)| {
                (
                    *name,
                    format!("<!doctype html><script>{source} globalThis.ran = true;</script>"),
                )
            })
            .chain(
                documents
                    .iter()
                    .map(|(name, source)| (*name, format!("<!doctype html>{source}"))),
            )
        {
            let mut engine = engine();
            mount_ready(&mut engine, "https://example.test/page", &source);
            assert_eq!(
                engine
                    .eval_in(FrameId::MAIN, "String(globalThis.ran)")
                    .expect("probe"),
                "true",
                "the {name} page ran its script"
            );
            let world = std::rc::Rc::downgrade(
                &engine
                    .frames
                    .get(&FrameId::MAIN)
                    .expect("main frame")
                    .world(),
            );
            engine.release();
            drop(engine);
            if world.upgrade().is_some() {
                leaked.push(name);
            }
        }
        assert!(leaked.is_empty(), "released worlds still alive: {leaked:?}");
    }

    // https://html.spec.whatwg.org/multipage/imagebitmap-and-animations.html#run-the-animation-frame-callbacks
    #[test]
    fn releasing_the_engine_with_a_pending_animation_frame_does_not_leak_the_realm() {
        let mut engine = engine();
        mount_ready(
            &mut engine,
            "https://example.test/pending-frame",
            "<!doctype html><p>x</p>",
        );
        engine
            .eval_in(FrameId::MAIN, "requestAnimationFrame(() => {})")
            .expect("schedule an animation frame");
        let world = std::rc::Rc::downgrade(
            &engine
                .frames
                .get(&FrameId::MAIN)
                .expect("main frame")
                .world(),
        );
        engine.release();
        drop(engine);
        assert!(
            world.upgrade().is_none(),
            "a pending animation frame callback must not keep the realm alive"
        );
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-document
    #[test]
    fn navigating_frees_the_previous_isolated_world() {
        let mut engine = engine();
        mount_with_isolated_world(&mut engine, "https://example.test/first");
        let isolated = engine
            .frames
            .get(&FrameId::MAIN)
            .expect("main frame")
            .isolated_worlds();
        assert_eq!(isolated.len(), 1, "the isolated world");
        mount_with_isolated_world(&mut engine, "https://example.test/second");
        assert!(
            isolated[0].upgrade().is_none(),
            "a navigated-away isolated realm must not keep its world alive"
        );
    }

    // https://dom.spec.whatwg.org/#concept-event-dispatch
    #[test]
    fn isolated_world_window_listeners_observe_page_events() {
        let mut engine = engine();
        mount_ready(
            &mut engine,
            "https://example.test/isolated-events",
            "<!doctype html><input id=checkbox type=checkbox>",
        );
        let installed = engine
            .execute_remote_in(
                FrameId::MAIN,
                crate::ScriptSource::Isolated {
                    world: "probe",
                    source: r"
                    (function () {
                      window.__events = [];
                      window.addEventListener('click', event => {
                        window.__events.push(event.type);
                        event.preventDefault();
                      }, true);
                      return true;
                    })()
                    ",
                },
                None,
            )
            .expect("isolated listener");
        assert!(
            matches!(installed, crate::RemoteValue::Bool(true)),
            "the isolated listener must install: {installed:?}"
        );
        let clicked = engine
            .eval_in(
                FrameId::MAIN,
                r"
                (function () {
                  const checkbox = document.querySelector('#checkbox');
                  checkbox.click();
                  return JSON.stringify({ checked: checkbox.checked });
                })()
                ",
            )
            .expect("main click");
        assert_eq!(
            clicked, r#"{"checked":false}"#,
            "an isolated window listener must be able to cancel the page event"
        );
        let events = engine
            .execute_remote_in(
                FrameId::MAIN,
                crate::ScriptSource::Isolated {
                    world: "probe",
                    source: "JSON.stringify(window.__events)",
                },
                None,
            )
            .expect("isolated event probe");
        assert!(
            matches!(events, crate::RemoteValue::String(ref value) if value == r#"["click"]"#),
            "the isolated window listener must observe the page event: {events:?}"
        );
    }

    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate
    #[test]
    fn driver_code_skips_page_csp_across_timers_and_awaits() {
        let mut engine = engine();
        engine
            .mount_frame(
                FrameId::MAIN,
                &mount_http(
                    "https://example.test/driver-csp",
                    "<!doctype html><script>\
                     setTimeout(() => { \
                       try { eval('1'); window.__page = 'ran'; } \
                       catch (error) { window.__page = error.name; } \
                     }, 0);\
                     </script>",
                    &[("content-security-policy", "default-src 'unsafe-inline'")],
                ),
            )
            .expect("mount");
        let _ready = engine.drain_ready();
        let started = engine
            .execute_remote_in(
                FrameId::MAIN,
                crate::ScriptSource::DriverEval(crate::DriverScript::new(
                    r"(function () {
                      window.__driver = [];
                      setTimeout(() => window.__driver.push(eval('2 + 1')), 0);
                      const cleared = setTimeout(() => window.__driver.push('cleared'), 0);
                      clearTimeout(cleared);
                      let ticks = 0;
                      const interval = setInterval(() => {
                        window.__driver.push(eval('5 + 1'));
                        if (++ticks === 2) clearInterval(interval);
                      }, 0);
                      (async () => {
                        await new Promise(resolve => setTimeout(resolve, 0));
                        window.__driver.push(eval('3 + 1'));
                      })();
                      (async () => {
                        await null;
                        window.__driver.push(new Function('return 4 + 1')());
                      })();
                      return true;
                    })()",
                )),
                None,
            )
            .expect("driver script");
        assert!(
            matches!(started, crate::RemoteValue::Bool(true)),
            "{started:?}"
        );
        for _ in 0..20 {
            let _ready = engine.drain_ready();
            let state = engine
                .eval_in(
                    FrameId::MAIN,
                    "JSON.stringify([window.__page, window.__driver.slice().sort()])",
                )
                .expect("probe");
            if state == r#"["EvalError",[3,4,5,6,6]]"# {
                return;
            }
        }
        panic!("driver timers and awaits must skip the page CSP while page timers keep it");
    }

    // https://w3c.github.io/webappsec-csp/#can-compile-strings
    #[test]
    fn driver_input_does_not_lend_its_csp_bypass_to_page_handlers() {
        let mut engine = engine();
        engine
            .mount_frame(
                FrameId::MAIN,
                &mount_http(
                    "https://example.test/input-csp",
                    "<!doctype html><body style=\"margin:0\"><button id=b \
                     style=\"width:120px;height:40px\" onclick=\"\
                       setTimeout(() => {\
                         try { eval('1'); window.__timer = 'ran'; }\
                         catch (error) { window.__timer = error.name; }\
                       }, 0);\
                       Promise.resolve().then(() => {\
                         try { eval('1'); window.__microtask = 'ran'; }\
                         catch (error) { window.__microtask = error.name; }\
                       });\
                     \">go</button></body>",
                    &[("content-security-policy", "default-src 'unsafe-inline'")],
                ),
            )
            .expect("mount");
        let _ready = engine.drain_ready();
        let _frame = engine
            .render_frame(
                FrameId::MAIN,
                &crate::RenderRequest {
                    viewport_width: 300,
                    viewport_height: 200,
                    clip: None,
                    omit_background: false,
                },
            )
            .expect("render");
        let press = crate::InputEvent::PointerDown {
            id: "mouse".into(),
            pointer_type: Some("mouse".into()),
            button: 0,
            at: Some([60.0, 20.0]),
            click_count: Some(1),
            props: crate::PointerActionProps::default(),
        };
        let release = crate::InputEvent::PointerUp {
            id: "mouse".into(),
            pointer_type: Some("mouse".into()),
            button: 0,
            at: Some([60.0, 20.0]),
            click_count: Some(1),
            props: crate::PointerActionProps::default(),
        };
        engine
            .dispatch_input(FrameId::MAIN, &[press, release], None)
            .expect("click");
        for _ in 0..20 {
            let _ready = engine.drain_ready();
            let state = engine
                .eval_in(
                    FrameId::MAIN,
                    "JSON.stringify([window.__timer, window.__microtask])",
                )
                .expect("probe");
            if state == r#"["EvalError","EvalError"]"# {
                return;
            }
        }
        panic!("a page handler dispatched from a driver helper must keep the page CSP");
    }

    // https://drafts.csswg.org/css-font-loading/#font-face-css-connection
    #[test]
    fn font_face_settlement_survives_cssom_insertion_before_the_rule() {
        use base64::Engine as _;

        let encoded = base64::engine::general_purpose::STANDARD.encode(layout::BULLET_FONT);
        let html = format!(
            "<!doctype html><style>\
             @font-face {{ font-family: ShiftedFace; src: url(\"data:font/ttf;base64,{encoded}\"); }}\
             </style><script>\
             document.styleSheets[0].insertRule('.inserted {{ color: red }}', 0);\
             </script><p style=\"font-family: ShiftedFace\">hello</p>"
        );
        let mut engine = engine();
        engine
            .mount_frame(
                FrameId::MAIN,
                &mount("https://example.test/shifted-font", &html),
            )
            .expect("mount");
        for _ in 0..10 {
            let _ready = engine.drain_ready();
        }
        let probe = r"
            (function () {
              return JSON.stringify(Array.from(document.fonts, face => [face.family, face.status]));
            })()
        ";
        let statuses = engine.eval_in(FrameId::MAIN, probe).expect("fonts probe");
        assert_eq!(
            statuses, r#"[["ShiftedFace","loaded"]]"#,
            "the font face keeps its identity when an earlier rule shifts its path"
        );
    }

    // https://drafts.csswg.org/css-font-loading/#font-face-set-ready
    #[test]
    fn isolated_and_lazy_realms_observe_font_face_status_after_settlement() {
        use base64::Engine as _;

        let encoded = base64::engine::general_purpose::STANDARD.encode(layout::BULLET_FONT);
        let html = format!(
            "<!doctype html><style>\
             @font-face {{ font-family: LoadedFace; src: url(\"data:font/ttf;base64,{encoded}\"); }}\
             @font-face {{ font-family: ErrorFace; src: local(NoSuchFamily); }}\
             @media all {{ @font-face {{ font-family: NestedFace; src: url(\"data:font/ttf;base64,{encoded}\"); }} }}\
             </style><p style=\"font-family: LoadedFace\">hello</p>\
             <p style=\"font-family: ErrorFace\">hello</p>"
        );
        let mut engine = engine();
        engine
            .mount_frame(
                FrameId::MAIN,
                &mount("https://example.test/isolated-fonts", &html),
            )
            .expect("mount");
        for _ in 0..10 {
            let _ready = engine.drain_ready();
        }
        let probe = r"
            (function () {
              window.__fontsReady = false;
              document.fonts.ready.then(() => { window.__fontsReady = true; });
              return JSON.stringify({
                status: document.fonts.status,
                size: document.fonts.size,
                faces: Array.from(document.fonts, face => [face.family, face.status]),
              });
            })()
        ";
        let expected = r#"{"status":"loaded","size":3,"faces":[["LoadedFace","loaded"],["ErrorFace","error"],["NestedFace","unloaded"]]}"#;
        let isolated = engine
            .execute_remote_in(
                FrameId::MAIN,
                crate::ScriptSource::Isolated {
                    world: "utility",
                    source: probe,
                },
                None,
            )
            .expect("isolated fonts probe");
        assert!(
            matches!(isolated, crate::RemoteValue::String(ref value) if value == expected),
            "isolated world must read settled/unloaded font statuses: {isolated:?}"
        );
        let _ready = engine.drain_ready();
        let isolated_ready = engine
            .execute_remote_in(
                FrameId::MAIN,
                crate::ScriptSource::Isolated {
                    world: "utility",
                    source: "String(window.__fontsReady)",
                },
                None,
            )
            .expect("isolated ready probe");
        assert!(
            matches!(isolated_ready, crate::RemoteValue::String(ref value) if value == "true"),
            "document.fonts.ready must resolve in the isolated world: {isolated_ready:?}"
        );
        let main = engine
            .eval_in(FrameId::MAIN, probe)
            .expect("main fonts probe");
        assert_eq!(
            main, expected,
            "lazily created main world must also observe settled/unloaded font statuses"
        );
        let _ready = engine.drain_ready();
        let main_ready = engine
            .eval_in(FrameId::MAIN, "String(window.__fontsReady)")
            .expect("main ready probe");
        assert_eq!(
            main_ready, "true",
            "document.fonts.ready must resolve in a lazily created main world"
        );
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast — Chromium accepts a screencast before the tab has a document and sends the first frame once one paints.
    #[test]
    fn screencast_starts_before_the_tab_has_a_document() {
        let mut engine = engine();
        engine
            .start_screencast(&crate::ScreencastOptions {
                session_id: 7,
                format: crate::ScreencastFormat::Png,
                max_width: None,
                max_height: None,
                every_nth_frame: std::num::NonZeroU32::MIN,
            })
            .expect("starting without a document must succeed");
        assert_eq!(
            engine.take_screencast_frames().len(),
            0,
            "starting without a document must not produce a frame"
        );

        mount_ready(
            &mut engine,
            "https://example.test/screencast-recover",
            "<!doctype html><body style=\"margin:0\"><div style=\"width:32px;height:32px;background:rgb(1,2,3)\"></div>",
        );
        let mut frames = engine.take_screencast_frames();
        if frames.is_empty() {
            engine.update_rendering();
            frames = engine.take_screencast_frames();
        }
        assert_eq!(
            frames.len(),
            1,
            "the first document paint must produce the frame"
        );
        assert_eq!(frames[0].session_id, 7);
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element — the content document is rendered in the iframe's content box, over the element's own background.
    #[test]
    fn iframe_content_paints_into_screenshots() {
        let mut engine = engine();
        mount_ready(
            &mut engine,
            "https://example.test/iframe-paint",
            "<!doctype html><body style=\"margin:0\"><iframe style=\"background:#ffff00;width:200px;height:100px;border:0\" srcdoc=\"<!doctype html><body style='margin:0;background:#ff0000'></body>\"></iframe><div style=\"width:400px;height:200px;background:#00ff00\"></div>",
        );
        let frame = engine
            .render_frame(
                FrameId::MAIN,
                &crate::RenderRequest {
                    viewport_width: 400,
                    viewport_height: 300,
                    clip: None,
                    omit_background: false,
                },
            )
            .expect("render");
        let at = |x: u32, y: u32| {
            let i = ((y * 400 + x) * 4) as usize;
            frame.data[i..i + 4].to_vec()
        };
        assert_eq!(
            at(10, 10),
            [255, 0, 0, 255],
            "the child document's red body covers the iframe's yellow element background"
        );
        assert_eq!(
            at(199, 99),
            [255, 0, 0, 255],
            "the child paints through the far corner of the content box"
        );
        assert_eq!(at(10, 120), [0, 255, 0, 255]);
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast — a paint of the captured frame includes its nested documents, so a change in a child document is damage the screencast must report.
    #[test]
    fn a_child_frame_change_produces_a_screencast_frame() {
        let mut engine = engine();
        mount_ready(
            &mut engine,
            "https://example.test/screencast-iframe",
            "<!doctype html><body style=\"margin:0\"><iframe style=\"border:0;width:64px;height:64px\" srcdoc=\"<!doctype html><body style='margin:0;background:#ff0000'></body>\"></iframe></body>",
        );
        engine.update_rendering();
        engine
            .start_screencast(&crate::ScreencastOptions {
                session_id: 3,
                format: crate::ScreencastFormat::Png,
                max_width: None,
                max_height: None,
                every_nth_frame: std::num::NonZeroU32::MIN,
            })
            .expect("start screencast");
        assert_eq!(
            engine.take_screencast_frames().len(),
            1,
            "starting the screencast paints the page"
        );
        engine.screencast_frame_ack(3);
        let child = engine
            .frames
            .keys()
            .copied()
            .find(|frame| *frame != FrameId::MAIN)
            .expect("the iframe document");
        engine
            .eval_in(child, "document.body.style.background = '#00ff00'")
            .expect("change the child document");
        engine.update_rendering();
        assert_eq!(
            engine.take_screencast_frames().len(),
            1,
            "a change in the iframe document must produce a screencast frame"
        );
    }

    #[test]
    fn canvas_2d_paints_into_screenshot() {
        let mut engine = engine();
        mount_ready(
            &mut engine,
            "https://example.test/canvas",
            r##"<!doctype html><body style="margin:0"><canvas id="c" width="64" height="64"></canvas><script>const ctx = document.getElementById("c").getContext("2d"); ctx.fillStyle = "#cc2211"; ctx.fillRect(0, 0, 64, 64);</script></body>"##,
        );
        let frame = engine
            .render_frame(
                FrameId::MAIN,
                &crate::RenderRequest {
                    viewport_width: 64,
                    viewport_height: 64,
                    clip: None,
                    omit_background: false,
                },
            )
            .expect("render");
        let center = ((32 * 64 + 32) * 4) as usize;
        let pixel = &frame.data[center..center + 4];
        assert!(
            pixel[0] > 180 && pixel[1] < 60 && pixel[2] < 40 && pixel[3] == 255,
            "expected red canvas pixel at center, got {pixel:?}"
        );
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-captureScreenshot
    #[test]
    fn render_frame_reflects_document_mutations_and_viewport_changes() {
        let mut engine = engine();
        engine
            .mount_frame(
                FrameId::MAIN,
                &mount(
                    "https://example.test/render-frame",
                    "<!doctype html><body style=\"margin:0\"><div style=\"width:200px;height:200px;background:rgb(200,10,10)\"></div>",
                ),
            )
            .expect("mount");
        for _ in 0..5 {
            let _ready = engine.drain_ready();
        }
        let request = crate::RenderRequest {
            viewport_width: 64,
            viewport_height: 48,
            clip: None,
            omit_background: false,
        };
        let first = engine
            .render_frame(FrameId::MAIN, &request)
            .expect("first render");
        assert_eq!((first.width, first.height), (64, 48));
        let center = ((24 * 64 + 32) * 4) as usize;
        let pixel = &first.data[center..center + 4];
        assert!(
            pixel[0] > 180 && pixel[1] < 60 && pixel[2] < 60 && pixel[3] == 255,
            "expected the red background, got {pixel:?}"
        );
        engine
            .eval_in(
                FrameId::MAIN,
                "document.querySelector('div').style.background = 'rgb(10,10,200)'",
            )
            .expect("mutate");
        let _ready = engine.drain_ready();
        let mutated = engine
            .render_frame(FrameId::MAIN, &request)
            .expect("render after mutation");
        let pixel = &mutated.data[center..center + 4];
        assert!(
            pixel[0] < 60 && pixel[1] < 60 && pixel[2] > 180,
            "the repaint must reflect the DOM mutation, got {pixel:?}"
        );
        let wider = crate::RenderRequest {
            viewport_width: 96,
            viewport_height: 72,
            clip: None,
            omit_background: false,
        };
        let resized = engine
            .render_frame(FrameId::MAIN, &wider)
            .expect("render at a new viewport");
        assert_eq!((resized.width, resized.height), (96, 72));
        let center = ((36 * 96 + 48) * 4) as usize;
        let pixel = &resized.data[center..center + 4];
        assert!(
            pixel[0] < 60 && pixel[1] < 60 && pixel[2] > 180,
            "the resized render must still show the mutated background, got {pixel:?}"
        );
        let restored = engine
            .render_frame(FrameId::MAIN, &request)
            .expect("render at the original viewport");
        assert_eq!(
            restored.data, mutated.data,
            "the probe viewport must be restored after every render"
        );
    }

    #[test]
    fn device_scale_factor_restyles_and_scales_render() {
        let mut engine = engine();
        engine
            .mount_frame(
                FrameId::MAIN,
                &mount(
                    "https://example.test/device-scale-factor",
                    "<!doctype html><style>body{margin:0;background:rgb(10,120,20)}@media (resolution: 2dppx){body{background:rgb(20,30,220)}}#probe{position:absolute;left:10px;top:10px;width:20px;height:10px;background:rgb(240,240,240)}</style><body><div id=probe></div></body>",
                ),
            )
            .expect("mount");
        for _ in 0..5 {
            let _ready = engine.drain_ready();
        }
        let request = crate::RenderRequest {
            viewport_width: 50,
            viewport_height: 40,
            clip: None,
            omit_background: false,
        };
        let first = engine
            .render_frame(FrameId::MAIN, &request)
            .expect("render at scale 1");
        assert_eq!((first.width, first.height), (50, 40));
        let pixel = &first.data[((30 * 50 + 40) * 4) as usize..][..4];
        assert!(
            pixel[1] > 80 && pixel[2] < 60,
            "the 1x render must use the green rule, got {pixel:?}"
        );

        engine
            .set_viewport(
                FrameId::MAIN,
                crate::Viewport::new(50, 40, crate::DeviceScaleFactor::new(2.0).expect("scale")),
            )
            .expect("set scale");
        let scaled = engine
            .render_frame(FrameId::MAIN, &request)
            .expect("render at scale 2");
        assert_eq!((scaled.width, scaled.height), (100, 80));
        let pixel = &scaled.data[((50 * 100 + 70) * 4) as usize..][..4];
        assert!(
            pixel[2] > 180 && pixel[0] < 60,
            "the 2x render must use the resolution rule, got {pixel:?}"
        );
        let probe = &scaled.data[((30 * 100 + 50) * 4) as usize..][..4];
        assert!(
            probe[0] > 200 && probe[1] > 200 && probe[2] > 200,
            "the 2x render must paint the CSS box at device scale, got {probe:?}"
        );

        let clipped = crate::RenderRequest {
            clip: Some(crate::ScreenshotClip {
                x: 10.0,
                y: 5.0,
                width: 20.0,
                height: 15.0,
            }),
            ..request
        };
        let clipped = engine
            .render_frame(FrameId::MAIN, &clipped)
            .expect("clipped render");
        assert_eq!((clipped.width, clipped.height), (40, 30));
    }

    #[test]
    fn render_delta_tracks_dirty_patches_scroll_and_jpeg_row_reuse() {
        let mut engine = engine();
        engine
            .set_viewport(
                FrameId::MAIN,
                crate::Viewport::new(320, 240, crate::DeviceScaleFactor::default()),
            )
            .expect("set viewport");
        engine
            .mount_frame(
                FrameId::MAIN,
                &mount(
                    "https://example.test/delta",
                    "<!doctype html><style>\
                     body { margin: 0; height: 960px; background: #fff }\
                     #box { position: absolute; left: 16px; top: 16px; width: 48px; height: 48px; background: #e22 }\
                     #mid { position: absolute; left: 64px; top: 96px; width: 128px; height: 96px; background: #93c }\
                     #band { position: absolute; left: 0; top: 280px; width: 320px; height: 64px; background: #26c }\
                     </style><div id=box></div><div id=mid></div><div id=band></div>",
                ),
            )
            .expect("mount");
        for _ in 0..5 {
            let _ready = engine.drain_ready();
        }
        let request = crate::RenderRequest {
            viewport_width: 320,
            viewport_height: 240,
            clip: None,
            omit_background: false,
        };

        let first = engine
            .render_frame_delta(FrameId::MAIN, &request)
            .expect("first delta");
        assert!(first.full_frame, "first render must be a full frame");
        assert_eq!(first.patches.len(), 1);
        assert_eq!(
            (first.patches[0].width, first.patches[0].height),
            (320, 240)
        );
        let mut retained = first.patches[0].data.clone();

        let idle = engine
            .render_frame_delta(FrameId::MAIN, &request)
            .expect("idle delta");
        assert!(!idle.full_frame);
        assert!(
            idle.patches.is_empty(),
            "unchanged frame must emit zero dirty patches"
        );

        let _ = engine.eval_in(
            FrameId::MAIN,
            "document.getElementById('box').style.background = '#1b4';",
        );
        let mutated = engine
            .render_frame_delta(FrameId::MAIN, &request)
            .expect("mutated delta");
        assert!(!mutated.full_frame);
        let dirty_pixels: u32 = mutated.patches.iter().map(|p| p.width * p.height).sum();
        assert!(
            dirty_pixels > 0 && dirty_pixels < 320 * 240 / 2,
            "small box mutation must dirty only local tiles, got {dirty_pixels} px"
        );
        for patch in &mutated.patches {
            let stride = (mutated.width as usize) * 4;
            let row_bytes = (patch.width as usize) * 4;
            for row in 0..patch.height as usize {
                let dst = (patch.y as usize + row) * stride + (patch.x as usize) * 4;
                let src = row * row_bytes;
                retained[dst..dst + row_bytes].copy_from_slice(&patch.data[src..src + row_bytes]);
            }
        }
        let full_after_mutate = engine
            .render_frame(FrameId::MAIN, &request)
            .expect("full after mutate");
        assert_eq!(
            retained, full_after_mutate.data,
            "applying dirty patches must match a full render pixel-for-pixel"
        );

        let _ = engine.eval_in(FrameId::MAIN, "window.scrollTo(0, 64);");
        let scrolled = engine
            .render_frame_delta(FrameId::MAIN, &request)
            .expect("scrolled delta");
        assert!(!scrolled.full_frame);
        assert_eq!(
            scrolled.scroll_dy, -64,
            "scrolling down 64px must report scroll_dy = -64"
        );
        let scroll_dirty_pixels: u32 = scrolled.patches.iter().map(|p| p.width * p.height).sum();
        assert!(
            scroll_dirty_pixels < 320 * 240,
            "scroll must reuse shifted tiles, got {scroll_dirty_pixels} dirty px"
        );
        assert_screencast_jpeg_row_reuse(&mut engine);
    }

    fn assert_screencast_jpeg_row_reuse(engine: &mut Engine) {
        engine
            .start_screencast(&crate::ScreencastOptions {
                session_id: 7,
                format: crate::ScreencastFormat::Jpeg { quality: 80 },
                max_width: None,
                max_height: None,
                every_nth_frame: std::num::NonZeroU32::new(1).expect("nonzero"),
            })
            .expect("start jpeg screencast");
        let frames = engine.take_screencast_frames();
        assert_eq!(frames.len(), 1);
        let decoded1 =
            image::load_from_memory_with_format(&frames[0].data, image::ImageFormat::Jpeg)
                .expect("decode first screencast jpeg")
                .into_rgba8();
        assert_eq!(decoded1.dimensions(), (320, 240));
        engine.screencast_frame_ack(7);

        let _ = engine.eval_in(
            FrameId::MAIN,
            "document.getElementById('band').style.background = '#e82';",
        );
        engine.update_rendering();
        let frames = engine.take_screencast_frames();
        assert_eq!(frames.len(), 1);
        let decoded2 =
            image::load_from_memory_with_format(&frames[0].data, image::ImageFormat::Jpeg)
                .expect("decode dirty-band spliced screencast jpeg")
                .into_rgba8();
        assert_eq!(decoded2.dimensions(), (320, 240));
        let band_pixel = decoded2.get_pixel(100, 224).0;
        assert!(
            band_pixel[0] > 180 && band_pixel[2] < 80,
            "spliced JPEG band must show updated orange color, got {band_pixel:?}"
        );
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate-to-a-fragment
    #[test]
    fn a_fragment_navigation_applies_its_url_target_and_history_before_it_returns() {
        let mut engine = engine();
        mount_ready(
            &mut engine,
            "https://example.test/page",
            "<!doctype html><div id=target>target</div>",
        );
        let before: usize = engine
            .eval_in(
                FrameId::MAIN,
                "window.__hash = 0; \
                 addEventListener('hashchange', () => window.__hash++); \
                 String(history.length)",
            )
            .expect("install probe")
            .parse()
            .expect("history length");

        engine
            .navigate_fragment("https://example.test/page#target")
            .expect("fragment navigation");

        assert_eq!(
            engine
                .document_state(FrameId::MAIN)
                .expect("document state")
                .url,
            "https://example.test/page#target",
            "the URL applies synchronously"
        );
        assert_eq!(
            engine
                .eval_in(
                    FrameId::MAIN,
                    "document.querySelector(':target')?.id ?? 'none'"
                )
                .expect("target"),
            "target",
            "the :target pseudo-class applies synchronously"
        );
        assert_eq!(
            engine
                .eval_in(FrameId::MAIN, "String(history.length)")
                .expect("history length"),
            (before + 1).to_string(),
            "the history mirror applies synchronously"
        );
        assert_eq!(
            engine
                .eval_in(FrameId::MAIN, "String(window.__hash)")
                .expect("hashchange probe"),
            "0",
            "hashchange is queued, not fired inside the navigation"
        );

        let _ready = engine.drain_ready();
        assert_eq!(
            engine
                .eval_in(FrameId::MAIN, "String(window.__hash)")
                .expect("hashchange probe"),
            "1",
            "the queued hashchange task fires on the next task turn"
        );
    }

    // https://html.spec.whatwg.org/multipage/workers.html#dom-worker-postmessage
    #[test]
    fn a_cooperative_worker_answers_a_message() {
        let mut engine = cooperative_engine();
        cooperative_page(&mut engine);
        evaluate(
            &mut engine,
            "window.__got = null;\
             window.__w = new Worker(URL.createObjectURL(new Blob([\
               'onmessage = (event) => postMessage(event.data + 1);'\
             ], {type: 'text/javascript'})));\
             window.__w.onmessage = (event) => { window.__got = event.data; };\
             window.__w.postMessage(41);\
             ''",
        );
        drain_until(&mut engine, |engine| {
            evaluate(engine, "String(window.__got)") == "42"
        });
    }

    // https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#dom-settimeout
    #[test]
    fn a_cooperative_worker_fires_its_timer() {
        let mut engine = cooperative_engine();
        cooperative_page(&mut engine);
        evaluate(
            &mut engine,
            "window.__got = null;\
             window.__w = new Worker(URL.createObjectURL(new Blob([\
               'onmessage = () => setTimeout(() => postMessage(\"tick\"), 5);'\
             ], {type: 'text/javascript'})));\
             window.__w.onmessage = (event) => { window.__got = event.data; };\
             window.__w.postMessage('go');\
             ''",
        );
        drain_until(&mut engine, |engine| {
            evaluate(engine, "String(window.__got)") == "tick"
        });
    }

    // https://fetch.spec.whatwg.org/#concept-fetch
    #[test]
    fn a_cooperative_worker_fetches() {
        let held = Arc::new(HeldScripts::new(&[(
            "https://example.test/payload",
            "body-text",
        )]));
        let services: Arc<dyn crate::BrowserServices> =
            Arc::new(NullServices::holding_scripts(Arc::clone(&held)));
        let mut engine = cooperative_engine_with(services);
        cooperative_page(&mut engine);
        evaluate(
            &mut engine,
            "window.__got = null;\
             window.__w = new Worker(URL.createObjectURL(new Blob([\
               'onmessage = () => fetch(\"https://example.test/payload\")\
                 .then((response) => response.text())\
                 .then((text) => postMessage(\"body:\" + text),\
                       () => postMessage(\"failed\"));'\
             ], {type: 'text/javascript'})));\
             window.__w.onmessage = (event) => { window.__got = event.data; };\
             window.__w.postMessage('go');\
             ''",
        );
        drain_until(&mut engine, |_| !held.request_urls().is_empty());
        held.release();
        drain_until(&mut engine, |engine| {
            evaluate(engine, "String(window.__got)") == "body:body-text"
        });
    }

    // https://w3c.github.io/IndexedDB/#database-construct
    #[test]
    fn a_page_reads_the_records_a_worker_stored() {
        let mut engine = cooperative_engine();
        cooperative_page(&mut engine);
        evaluate(
            &mut engine,
            "window.__got = null;\
             window.__w = new Worker(URL.createObjectURL(new Blob([`\
               onmessage = () => {\
                 const open = indexedDB.open('shared', 1);\
                 open.onupgradeneeded = () => {\
                   const store = open.result.createObjectStore('records');\
                   store.put('kept', 'a');\
                   store.put('dropped', 'b');\
                 };\
                 open.onsuccess = () => {\
                   const change = open.result.transaction('records', 'readwrite');\
                   change.objectStore('records').delete('b');\
                   change.oncomplete = () => { open.result.close(); postMessage('stored'); };\
                 };\
               };\
             `], {type: 'text/javascript'})));\
             window.__w.onmessage = () => {\
               const open = indexedDB.open('shared', 1);\
               open.onupgradeneeded = () => { window.__got = 'empty'; };\
               open.onsuccess = () => {\
                 if (window.__got !== null) return;\
                 const all = open.result.transaction('records').objectStore('records').getAll();\
                 all.onsuccess = () => { window.__got = all.result.join(','); };\
               };\
             };\
             window.__w.postMessage('go');\
             ''",
        );
        drain_until(&mut engine, |engine| {
            evaluate(engine, "String(window.__got)") != "null"
        });
        assert_eq!(evaluate(&mut engine, "String(window.__got)"), "kept");
    }

    // https://html.spec.whatwg.org/multipage/workers.html#dom-dedicatedworkerglobalscope-close
    #[test]
    fn a_cooperative_worker_closes_itself() {
        let mut engine = cooperative_engine();
        cooperative_page(&mut engine);
        evaluate(
            &mut engine,
            "window.__got = null;\
             window.__w = new Worker(URL.createObjectURL(new Blob([\
               'onmessage = () => { self.close(); }'\
             ], {type: 'text/javascript'})));\
             window.__w.onmessage = (event) => { window.__got = event.data; };\
             window.__w.postMessage('go');\
             ''",
        );
        drain_until(&mut engine, |engine| !engine.has_active_workers());
        assert_eq!(evaluate(&mut engine, "String(window.__got)"), "null");
    }

    // https://html.spec.whatwg.org/multipage/workers.html#dom-worker-terminate
    #[test]
    fn a_cooperative_worker_terminates() {
        let mut engine = cooperative_engine();
        cooperative_page(&mut engine);
        evaluate(
            &mut engine,
            "window.__beats = 0;\
             window.__w = new Worker(URL.createObjectURL(new Blob([\
               'onmessage = () => { window; postMessage(\"alive\"); }'\
             ], {type: 'text/javascript'})));\
             window.__w.onmessage = () => { window.__beats += 1; };\
             ''",
        );
        drain_until(&mut engine, |engine| engine.inline_workers.len() == 1);
        evaluate(&mut engine, "window.__w.terminate(); ''");
        drain_until(&mut engine, |engine| engine.inline_workers.is_empty());
        assert_eq!(
            evaluate(&mut engine, "String(window.__beats)"),
            "0",
            "a terminated worker runs no message task"
        );
        assert!(
            engine
                .take_browser_events()
                .expect("events")
                .iter()
                .any(|(_, event)| matches!(
                    event,
                    crate::protocol::BrowserEvent::WorkerStopped { .. }
                )),
            "terminate reports the worker stopped"
        );
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — a worker task runs to the script deadline like a page task, not to the slice deadline.
    #[test]
    fn a_cooperative_worker_task_outlives_the_slice() {
        let mut engine = cooperative_engine();
        cooperative_page(&mut engine);
        evaluate(
            &mut engine,
            "window.__got = null;\
             window.__w = new Worker(URL.createObjectURL(new Blob([\
               'onmessage = () => { const t = Date.now(); while (Date.now() - t < 30) {} postMessage(\"done\"); };'\
             ], {type: 'text/javascript'})));\
             window.__w.onmessage = (event) => { window.__got = event.data; };\
             window.__w.postMessage(\"go\");\
             ''",
        );
        for _ in 0..200 {
            let _more = engine.drain_ready_slice(
                std::time::Instant::now() + std::time::Duration::from_millis(5),
                std::time::Instant::now() + std::time::Duration::from_secs(5),
            );
            if evaluate(&mut engine, "String(window.__got)") == "done" {
                return;
            }
        }
        panic!("a worker task longer than the slice never finished");
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — a worker whose tasks spend every slice still leaves a turn for the next worker.
    #[test]
    fn a_busy_cooperative_worker_does_not_starve_the_next_worker() {
        let mut engine = cooperative_engine();
        cooperative_page(&mut engine);
        evaluate(
            &mut engine,
            "window.__got = null;\
             window.__busy = new Worker(URL.createObjectURL(new Blob([\
               'onmessage = () => { const t = Date.now(); while (Date.now() - t < 20) {} };\\n' +\
               'postMessage(\"spinning\");'\
             ], {type: 'text/javascript'})));\
             for (let i = 0; i < 500; i++) { window.__busy.postMessage(i); }\
             window.__busy.onmessage = () => {\
               window.__quiet = new Worker(URL.createObjectURL(new Blob([\
                 'onmessage = () => postMessage(\"quiet\");'\
               ], {type: 'text/javascript'})));\
               window.__quiet.onmessage = (event) => { window.__got = event.data; };\
               window.__quiet.postMessage(\"go\");\
             };\
             ''",
        );
        for _ in 0..200 {
            let _more = engine.drain_ready_slice(
                std::time::Instant::now() + std::time::Duration::from_millis(5),
                std::time::Instant::now() + std::time::Duration::from_secs(5),
            );
            if evaluate(&mut engine, "String(window.__got)") == "quiet" {
                return;
            }
        }
        panic!("the quiet worker never ran while the busy worker spent every slice");
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — a worker that keeps posting to itself must still yield the engine at the slice deadline.
    #[test]
    fn a_cooperative_worker_yields_at_the_slice_deadline() {
        let mut engine = cooperative_engine();
        cooperative_page(&mut engine);
        evaluate(
            &mut engine,
            "window.__beats = 0;\
             window.__timer = 0;\
             window.__w = new Worker(URL.createObjectURL(new Blob([\
               'onmessage = () => postMessage(\"beat\");'\
             ], {type: 'text/javascript'})));\
             window.__w.onmessage = () => {\
               window.__beats += 1;\
               window.__w.postMessage(\"again\");\
             };\
             setTimeout(() => { window.__timer = 1; }, 0);\
             window.__w.postMessage(\"start\");\
             ''",
        );
        let started = std::time::Instant::now();
        let _more = engine.drain_ready_slice(
            std::time::Instant::now() + std::time::Duration::from_millis(5),
            std::time::Instant::now() + std::time::Duration::from_secs(5),
        );
        assert!(
            started.elapsed() < std::time::Duration::from_secs(1),
            "the cooperative worker yields at the slice deadline instead of draining forever"
        );
        assert_eq!(
            evaluate(&mut engine, "String(window.__timer)"),
            "1",
            "the page runs in the same slice as a self-posting worker"
        );
    }

    // https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm
    #[test]
    fn a_cooperative_service_worker_installs_activates_and_answers() {
        let services = Arc::new(NullServices::default());
        let mut engine = cooperative_engine_with(services.clone());
        cooperative_page(&mut engine);
        let scope = "https://example.test/";
        let script_url = data_url(
            "self.addEventListener('install', () => { self.__install = 1; });\
             self.addEventListener('activate', () => { self.__activate = 1; });\
             self.addEventListener('message', (event) => { self.__message = event.data; });",
        );
        engine.receive_service_worker(
            service_workers::ServiceWorkerEvent::Start {
                worker: 1,
                script_url: script_url.clone(),
                scope: scope.to_owned(),
                worker_type: service_workers::WorkerType::Classic,
                script_fetch: service_workers::ScriptFetch::Restart,
            },
            None,
        );
        drain_until(&mut engine, |_| {
            services.service_worker_events().iter().any(|event| {
                matches!(
                    event,
                    ServiceWorkerHostEvent::ScriptLoaded { loaded: true, .. }
                )
            })
        });

        let registration = service_worker_registration(1, &script_url, scope);
        engine.receive_service_worker(
            service_workers::ServiceWorkerEvent::Install {
                worker: 1,
                registration: registration.clone(),
            },
            None,
        );
        drain_until(&mut engine, |_| {
            services.service_worker_events().iter().any(|event| {
                matches!(
                    event,
                    ServiceWorkerHostEvent::InstallFinished { success: true, .. }
                )
            })
        });

        engine.receive_service_worker(
            service_workers::ServiceWorkerEvent::Activate {
                worker: 1,
                registration,
            },
            None,
        );
        drain_until(&mut engine, |_| {
            services
                .service_worker_events()
                .iter()
                .any(|event| matches!(event, ServiceWorkerHostEvent::ActivateFinished { .. }))
        });

        engine.receive_service_worker(
            service_workers::ServiceWorkerEvent::Message {
                worker: 1,
                data: "\"hello\"".to_owned(),
                client: service_workers::ServiceWorkerClient {
                    id: service_workers::ClientId::new("live-client"),
                    url: scope.to_owned(),
                },
                ports: Vec::new(),
            },
            None,
        );
        let message = run_service_worker_script(&mut engine, 1, "String(self.__message)");
        assert_eq!(message, "hello", "the service worker answered a message");

        engine.receive_service_worker(
            service_workers::ServiceWorkerEvent::Terminate { worker: 1 },
            None,
        );
        drain_until(&mut engine, |_| {
            services
                .service_worker_events()
                .iter()
                .any(|event| matches!(event, ServiceWorkerHostEvent::Stopped { .. }))
        });
    }

    fn service_worker_registration(
        worker: u64,
        script_url: &str,
        scope: &str,
    ) -> service_workers::RegistrationSnapshot {
        service_workers::RegistrationSnapshot {
            scope: scope.to_owned(),
            script_url: script_url.to_owned(),
            update_via_cache: service_workers::UpdateViaCache::Imports,
            installing: Some(service_workers::WorkerSnapshot {
                id: worker,
                script_url: script_url.to_owned(),
                worker_type: service_workers::WorkerType::Classic,
                state: service_workers::WorkerState::Installing,
            }),
            waiting: None,
            active: None,
        }
    }

    fn run_service_worker_script(engine: &mut Engine, worker: u64, source: &str) -> String {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        engine
            .start_service_worker_execute(
                id,
                worker,
                crate::ScriptSource::DriverEval(crate::DriverScript::new(source)),
                None,
            )
            .expect("start service worker script");
        let (_, result) = wait_until(
            "the service worker script result",
            std::time::Duration::from_secs(10),
            || {
                let _ready = engine.drain_ready();
                engine
                    .take_worker_script_results()
                    .into_iter()
                    .find(|(reply, _)| *reply == id)
            },
        );
        match result.expect("service worker script") {
            crate::RemoteValue::String(text) => text,
            other => panic!("expected a string, got {other:?}"),
        }
    }
}

#[cfg(test)]
mod local_popup_tests {
    use super::{Engine, EngineGroup, FrameId, Mount, ResponseHead};
    use crate::test_services::NullServices;
    use std::sync::Arc;
    use url::Url;

    // https://html.spec.whatwg.org/multipage/document-sequences.html#creating-a-new-auxiliary-browsing-context
    #[test]
    fn a_same_site_popup_shares_the_openers_javascript_runtime() {
        let group = EngineGroup::new(&crate::Fonts::system(), crate::WorkerHosting::Threads);
        let tab = crate::protocol::TabState {
            id: Some(crate::protocol::WindowId::new(2)),
            name: crate::protocol::ContextName::parse("peer"),
            auxiliary_with_opener: true,
            script_created: true,
            popup_sandbox: crate::protocol::SandboxFlags::empty(),
            secure_context: Some(false),
            time_zone: None,
            emulation: crate::protocol::Emulation::default(),
            page: crate::protocol::PageState::default(),
        };
        let services = Arc::new(NullServices::opening_local_window(2, tab, false));
        let mut engine = Engine::in_group(
            &group,
            services,
            Arc::new(crate::js::Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
        );
        engine
            .mount_frame(
                FrameId::MAIN,
                &Mount {
                    head: ResponseHead::local(
                        Url::parse("https://example.test/").expect("URL"),
                        Some("text/html".to_owned()),
                        None,
                    ),
                    tab: crate::protocol::TabState::default(),
                    body: b"<!doctype html><script>window.__popup = window.open('about:blank', 'peer');</script>"
                        .to_vec(),
                },
            )
            .expect("mount");
        let _ready = engine.drain_ready();
        let mut pending = group.take_pending_windows();
        assert_eq!(pending.len(), 1, "the opener created one local engine");
        let mut popup = pending.pop().expect("popup").1;
        let _ready = popup.drain_ready();
        assert_eq!(
            engine
                .eval_in(
                    FrameId::MAIN,
                    "[window.__popup.document.URL, window.__popup.document.body !== null, window.__popup.name].join(',')"
                )
                .expect("evaluate"),
            "about:blank,true,peer"
        );
    }
}

#[cfg(test)]
mod frame_container_tests {
    use super::{Engine, FrameId, Mount, ResponseHead};
    use crate::test_services::NullServices;
    use std::sync::Arc;
    use url::Url;

    // https://html.spec.whatwg.org/multipage/document-sequences.html#nav-container
    #[test]
    fn a_frames_container_is_its_element_across_reordered_and_closed_frames() {
        let mut engine = Engine::new(
            Arc::new(NullServices::default()),
            Arc::new(crate::js::Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
            &crate::Fonts::system(),
        );
        engine
            .mount_frame(
                FrameId::MAIN,
                &Mount {
                    head: ResponseHead::local(
                        Url::parse("https://example.test/frames").expect("URL"),
                        Some("text/html".to_owned()),
                        None,
                    ),
                    tab: crate::protocol::TabState::default(),
                    body: br#"<!doctype html><body>
                        <div id="first"></div><div id="second"></div>
                        <script>
                          const early = document.createElement('iframe');
                          early.id = 'early';
                          document.body.appendChild(early);
                          const late = document.createElement('iframe');
                          late.id = 'late';
                          document.getElementById('first').appendChild(late);
                          document.body.prepend(late);
                          const closed = document.createElement('iframe');
                          closed.id = 'closed';
                          document.getElementById('second')
                            .attachShadow({ mode: 'closed' })
                            .appendChild(closed);
                        </script></body>"#
                        .to_vec(),
                },
            )
            .expect("mount");
        let _ = engine.drain_ready();
        assert_eq!(
            engine
                .eval_in(FrameId::MAIN, "document.querySelectorAll('iframe').length")
                .expect("evaluate"),
            "2",
            "page script cannot see the iframe inside the closed shadow root"
        );
        let children = engine
            .runtime
            .shared
            .lock()
            .tree
            .children(FrameId::MAIN)
            .to_vec();
        assert_eq!(children.len(), 3);
        let mut containers: Vec<String> = children
            .iter()
            .map(|&frame| {
                let source = format!("host.__tbFrameContainer({}).id", frame.get());
                match engine
                    .execute_remote_in(
                        FrameId::MAIN,
                        crate::ScriptSource::BrowserStrict(&source),
                        None,
                    )
                    .expect("frame container")
                {
                    crate::RemoteValue::String(id) => id,
                    other => panic!("expected a container id, got {other:?}"),
                }
            })
            .collect();
        for &frame in &children {
            let source = format!(
                "host.__tbFrameOwner(host.__tbFrameContainer({}))",
                frame.get()
            );
            match engine
                .execute_remote_in(
                    FrameId::MAIN,
                    crate::ScriptSource::BrowserStrict(&source),
                    None,
                )
                .expect("frame owner")
            {
                crate::RemoteValue::Number(owner) => {
                    assert_eq!(owner, crate::js::js_number(frame.get()));
                }
                other => panic!("expected a frame id, got {other:?}"),
            }
        }
        containers.sort();
        assert_eq!(containers, ["closed", "early", "late"]);
    }
}

#[cfg(test)]
mod emulation_tests {
    use super::{Engine, FrameId, Mount, ResponseHead};
    use crate::protocol::{
        Emulation, ForcedColorsTheme, OrientationType, ScreenOrientation, TabState,
    };
    use crate::test_services::NullServices;
    use std::sync::Arc;
    use url::Url;

    fn engine(emulation: Emulation, body: &str) -> Engine {
        let mut engine = Engine::new(
            Arc::new(NullServices::default()),
            Arc::new(crate::js::Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
            &crate::Fonts::system(),
        );
        engine
            .mount_frame(
                FrameId::MAIN,
                &Mount {
                    head: ResponseHead::local(
                        Url::parse("https://example.test/").expect("URL"),
                        Some("text/html".to_owned()),
                        None,
                    ),
                    tab: TabState {
                        emulation,
                        ..TabState::default()
                    },
                    body: body.as_bytes().to_vec(),
                },
            )
            .expect("mount");
        let _ready = engine.drain_ready();
        engine
    }

    fn evaluate(engine: &mut Engine, source: &str) -> String {
        engine.eval_in(FrameId::MAIN, source).expect("evaluate")
    }

    // https://w3c.github.io/screen-orientation/#dfn-screen-orientation-change-steps
    #[test]
    fn an_orientation_override_fires_change_once() {
        let mut engine = engine(Emulation::default(), "<!doctype html>");
        evaluate(
            &mut engine,
            "globalThis.seen = []; screen.orientation.addEventListener('change', \
             () => seen.push(screen.orientation.type + ':' + screen.orientation.angle)); ''",
        );
        assert_eq!(
            evaluate(&mut engine, "screen.orientation.type"),
            "landscape-primary"
        );
        let rotated = Emulation {
            screen_orientation: Some(ScreenOrientation::new(
                OrientationType::PortraitSecondary,
                false,
            )),
            ..Emulation::default()
        };
        engine.set_emulation(rotated.clone());
        engine.set_emulation(rotated);
        for _ in 0..20 {
            let _ready = engine.drain_ready();
        }
        assert_eq!(
            evaluate(&mut engine, "seen.join()"),
            "portrait-secondary:270"
        );
    }

    // https://drafts.csswg.org/mediaqueries-5/#forced-colors
    #[test]
    fn a_forced_colors_theme_drives_media_queries() {
        let mut engine = engine(Emulation::default(), "<!doctype html>");
        evaluate(
            &mut engine,
            "globalThis.list = matchMedia('(forced-colors: active)'); \
             globalThis.changes = 0; list.addEventListener('change', () => changes++); ''",
        );
        assert_eq!(evaluate(&mut engine, "list.matches"), "false");
        engine.set_emulation(Emulation {
            forced_colors: Some(ForcedColorsTheme::Light),
            ..Emulation::default()
        });
        assert_eq!(
            evaluate(&mut engine, "list.matches + ':' + changes"),
            "true:1"
        );
        assert_eq!(
            evaluate(
                &mut engine,
                "matchMedia('(prefers-color-scheme: light)').matches"
            ),
            "true"
        );
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-scripting-is-enabled
    #[test]
    fn disabled_scripting_skips_parser_inserted_scripts() {
        let body = "<!doctype html><script>document.title = 'ran'</script>";
        let mut engine = engine(
            Emulation {
                scripting_disabled: true,
                ..Emulation::default()
            },
            body,
        );
        assert_eq!(evaluate(&mut engine, "document.title"), "");
        let mut enabled = super::emulation_tests::engine(Emulation::default(), body);
        assert_eq!(evaluate(&mut enabled, "document.title"), "ran");
    }
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element
#[cfg(test)]
mod paint_tests {
    use super::{Engine, FrameId, Mount, ResponseHead};
    use crate::RenderRequest;
    use crate::test_services::NullServices;
    use std::sync::Arc;
    use url::Url;

    fn engine() -> Engine {
        Engine::new(
            Arc::new(NullServices::default()),
            Arc::new(crate::js::Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
            &crate::Fonts::system(),
        )
    }

    fn mount(engine: &mut Engine, body: &str) {
        engine
            .mount_frame(
                FrameId::MAIN,
                &Mount {
                    head: ResponseHead::local(
                        Url::parse("https://example.test/").expect("URL"),
                        Some("text/html".to_owned()),
                        None,
                    ),
                    tab: crate::protocol::TabState::default(),
                    body: body.as_bytes().to_vec(),
                },
            )
            .expect("mount");
    }

    fn settle(engine: &mut Engine) {
        for _ in 0..5 {
            let _ = engine.drain_ready();
        }
    }

    fn evaluate(engine: &mut Engine, source: &str) {
        engine.eval_in(FrameId::MAIN, source).expect("evaluate");
    }

    fn screenshot(engine: &mut Engine, width: u32, height: u32) -> crate::RgbaImage {
        engine
            .render_frame(
                FrameId::MAIN,
                &RenderRequest {
                    viewport_width: width,
                    viewport_height: height,
                    clip: None,
                    omit_background: false,
                },
            )
            .expect("render")
    }

    fn pixel(image: &crate::RgbaImage, x: u32, y: u32) -> [u8; 4] {
        let offset = ((y * image.width + x) * 4) as usize;
        image.data[offset..offset + 4]
            .try_into()
            .expect("one pixel")
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element — the child document paints into the iframe's content box, between its borders.
    #[test]
    fn srcdoc_iframe_paints_the_child_document_inside_the_content_box() {
        let mut engine = engine();
        mount(
            &mut engine,
            "<!doctype html><body style=\"margin:0;background:rgb(255,255,255)\">\
             <iframe style=\"border:10px solid rgb(255,255,0);width:100px;height:60px\" \
             srcdoc=\"<!doctype html><body style='margin:0;background:rgb(200,0,0)'></body>\"></iframe></body>",
        );
        settle(&mut engine);
        let image = screenshot(&mut engine, 140, 100);
        assert_eq!(pixel(&image, 5, 30), [255, 255, 0, 255], "left border");
        assert_eq!(
            pixel(&image, 50, 30),
            [200, 0, 0, 255],
            "the child body paints inside the iframe"
        );
        assert_eq!(pixel(&image, 110, 30), [255, 255, 0, 255], "right border");
        assert_eq!(
            pixel(&image, 50, 5),
            [255, 255, 0, 255],
            "top border covers the child at the edge"
        );
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element — a nested iframe's document is painted into its own content box, recursively.
    #[test]
    fn nested_iframes_paint_their_documents() {
        let mut engine = engine();
        let child = "<!doctype html><body style=\"margin:0;background:rgb(200,0,0)\">\
             <iframe style=\"border:0;width:60px;height:40px\" srcdoc=\"<!doctype html><body style='margin:0;background:rgb(0,200,0)'></body>\"></iframe>\
             </body>";
        mount(
            &mut engine,
            &format!(
                "<!doctype html><body style=\"margin:0;background:rgb(255,255,255)\">\
                 <iframe style=\"border:0;width:120px;height:80px\" srcdoc=\"{}\"></iframe></body>",
                child.replace('"', "&quot;")
            ),
        );
        settle(&mut engine);
        let image = screenshot(&mut engine, 140, 100);
        assert_eq!(
            pixel(&image, 30, 20),
            [0, 200, 0, 255],
            "the grandchild paints inside the nested content box"
        );
        assert_eq!(
            pixel(&image, 100, 60),
            [200, 0, 0, 255],
            "the child document paints around the nested iframe"
        );
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element — the child has its own viewport scroll offset.
    #[test]
    fn iframe_paints_the_childs_scroll_offset() {
        let mut engine = engine();
        mount(
            &mut engine,
            "<!doctype html><body style=\"margin:0\">\
             <iframe id=f style=\"border:0;width:100px;height:60px\" srcdoc=\"\
             <!doctype html><body style='margin:0'>\
             <div style='height:20px;background:rgb(0,200,0)'></div>\
             <div style='height:180px;background:rgb(200,0,0)'></div>\
             </body>\"></iframe></body>",
        );
        settle(&mut engine);
        let before = screenshot(&mut engine, 100, 60);
        assert_eq!(pixel(&before, 50, 10), [0, 200, 0, 255], "unscrolled top");
        evaluate(
            &mut engine,
            "document.getElementById('f').contentWindow.scrollTo(0, 30)",
        );
        settle(&mut engine);
        let after = screenshot(&mut engine, 100, 60);
        assert_eq!(
            pixel(&after, 50, 10),
            [200, 0, 0, 255],
            "the child viewport scrolls its own content"
        );
        assert_eq!(pixel(&after, 50, 50), [200, 0, 0, 255], "unscrolled bottom");
    }

    // https://drafts.csswg.org/css-overflow/#overflow-clip — an ancestor's clip clips the iframe's painted content.
    #[test]
    fn iframe_content_is_clipped_by_an_ancestor_overflow() {
        let mut engine = engine();
        mount(
            &mut engine,
            "<!doctype html><body style=\"margin:0;background:rgb(255,255,255)\">\
             <div style=\"width:100px;height:40px;overflow:hidden\">\
             <iframe style=\"display:block;border:0;width:100px;height:100px\" \
             srcdoc=\"<!doctype html><body style='margin:0;background:rgb(200,0,0)'></body>\"></iframe>\
             </div></body>",
        );
        settle(&mut engine);
        let image = screenshot(&mut engine, 100, 100);
        assert_eq!(pixel(&image, 50, 20), [200, 0, 0, 255], "inside the clip");
        assert_eq!(
            pixel(&image, 50, 60),
            [255, 255, 255, 255],
            "the clipped part of the child must not paint"
        );
    }

    // https://drafts.csswg.org/css2/#propdef-visibility — a hidden iframe paints neither its box nor its child document.
    #[test]
    fn visibility_hidden_iframe_paints_nothing() {
        let mut engine = engine();
        mount(
            &mut engine,
            "<!doctype html><body style=\"margin:0;background:rgb(255,255,0)\">\
             <iframe style=\"border:0;width:100px;height:60px;visibility:hidden\" \
             srcdoc=\"<!doctype html><body style='margin:0;background:rgb(200,0,0)'></body>\"></iframe></body>",
        );
        settle(&mut engine);
        let image = screenshot(&mut engine, 100, 60);
        assert_eq!(
            pixel(&image, 50, 30),
            [255, 255, 0, 255],
            "the hidden iframe's child must not paint"
        );
    }

    // https://dom.spec.whatwg.org/#concept-shadow-root — a frame element is painted from its own box wherever it sits, including inside a shadow tree.
    #[test]
    fn iframe_in_a_shadow_root_paints_into_the_content_box() {
        let mut engine = engine();
        mount(
            &mut engine,
            "<!doctype html><body style=\"margin:0;background:rgb(0,200,0)\">\
             <script>\
             const host = document.createElement('div');\
             document.body.appendChild(host);\
             const shadow = host.attachShadow({mode: 'open'});\
             const frame = document.createElement('iframe');\
             frame.style.cssText = 'display:block;border:0;width:40px;height:40px;margin:10px';\
             frame.srcdoc = \"<!doctype html><body style='margin:0;background:rgb(200,0,0)'></body>\";\
             shadow.appendChild(frame);\
             </script></body>",
        );
        settle(&mut engine);
        let image = screenshot(&mut engine, 80, 60);
        assert_eq!(
            pixel(&image, 30, 30),
            [200, 0, 0, 255],
            "the shadow tree's iframe paints its content document"
        );
        assert_eq!(
            pixel(&image, 60, 30),
            [0, 200, 0, 255],
            "outside the iframe the parent document paints"
        );
    }

    // https://drafts.csswg.org/css-viewport/#effective-zoom — the effective zoom of a frame element multiplies into every nested document, not only the document that contains the element.
    #[test]
    fn nested_iframes_inherit_the_outer_zoom() {
        let mut engine = engine();
        let child = "<!doctype html><body style='margin:0'>\
             <iframe style='border:0;width:20px;height:20px' srcdoc=\"\
             <!doctype html><body style='margin:0;background:rgb(200,0,0)'></body>\"></iframe>\
             </body>";
        mount(
            &mut engine,
            &format!(
                "<!doctype html><body style=\"margin:0\">\
                 <iframe style=\"border:0;width:50px;height:50px;zoom:2\" srcdoc=\"{}\"></iframe></body>",
                child.replace('"', "&quot;")
            ),
        );
        settle(&mut engine);
        let image = screenshot(&mut engine, 120, 120);
        assert_eq!(
            pixel(&image, 35, 35),
            [200, 0, 0, 255],
            "the inner document's scene is magnified by the outer frame's zoom"
        );
        assert_eq!(
            pixel(&image, 45, 45),
            [255, 255, 255, 255],
            "the inner scene is still clipped to the inner frame's box"
        );
    }

    // https://drafts.csswg.org/css-viewport/#effective-zoom — a zoomed iframe lays its child out in unscaled CSS pixels and magnifies the painted scene.
    #[test]
    fn zoomed_iframe_scales_the_child_scene() {
        let mut engine = engine();
        mount(
            &mut engine,
            "<!doctype html><body style=\"margin:0\">\
             <iframe style=\"border:0;width:10px;height:10px;zoom:2\" \
             srcdoc=\"<!doctype html><body style='margin:0;background:rgb(0,200,0)'>\
             <div style='width:5px;height:5px;background:rgb(200,0,0)'></div></body>\"></iframe></body>",
        );
        settle(&mut engine);
        let image = screenshot(&mut engine, 40, 40);
        assert_eq!(
            pixel(&image, 7, 7),
            [200, 0, 0, 255],
            "the 5px child box covers 10 device pixels at zoom 2"
        );
        assert_eq!(
            pixel(&image, 15, 15),
            [0, 200, 0, 255],
            "the child viewport itself is 20 device pixels wide"
        );
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#create-an-element-for-the-token
    #[test]
    fn the_parser_constructs_an_element_before_attributes_or_children() {
        let mut engine = engine();
        mount(
            &mut engine,
            "<!doctype html><script>\
             window.log = [];\
             customElements.define('x-parsed', class extends HTMLElement {\
               static get observedAttributes() { return ['id']; }\
               constructor() {\
                 super();\
                 window.log.push('ctor:' + this.attributes.length + ':' + this.childNodes.length + ':' + this.isConnected);\
               }\
               attributeChangedCallback(name, oldValue, newValue) {\
                 window.log.push('attr:' + name + '=' + newValue);\
               }\
               connectedCallback() {\
                 window.log.push('connected:' + this.getAttribute('id') + ':' + this.childNodes.length);\
               }\
             });\
             </script><x-parsed id=a><span>hi</span></x-parsed>",
        );
        let _ready = engine.drain_ready();
        assert_eq!(
            engine
                .eval_in(FrameId::MAIN, "window.log.join('|')")
                .expect("evaluate"),
            "ctor:0:0:false|attr:id=a|connected:a:1"
        );
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    #[test]
    fn a_document_of_a_closed_window_goes_when_script_lets_go_of_it() {
        const PAGE: &str = "<p id=p class=a>x</p><script>\
            const p = document.getElementById('p');\
            const list = p.classList, style = p.style, attr = p.getAttributeNode('id');\
            window.addEventListener('click', () => list);\
            p.addEventListener('click', () => [style, attr, document.scripts]);\
            p.onclick = () => p;\
            new MutationObserver(() => p).observe(p, { attributes: true });\
            </script>";
        let mut engine = engine();
        mount(&mut engine, "<!doctype html><body>");
        let _ready = engine.drain_ready();
        for step in [
            "window.f = document.createElement('iframe'); document.body.append(f)",
            "f.remove(); window.f = null",
        ] {
            engine.eval_in(FrameId::MAIN, step).expect("runs");
            let _ready = engine.drain_ready();
        }
        engine.collect_retired_documents();
        let before = engine.runtime.documents.borrow_mut().values_mut().count();
        engine
            .eval_in(
                FrameId::MAIN,
                &format!(
                    "window.f = document.createElement('iframe'); f.srcdoc = {PAGE:?}; \
                     document.body.append(f)"
                ),
            )
            .expect("runs");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while engine
            .eval_in(FrameId::MAIN, "f.contentDocument.scripts.length")
            .expect("runs")
            != "1"
        {
            assert!(std::time::Instant::now() < deadline);
            let _ready = engine.drain_ready();
            std::thread::yield_now();
        }
        let held = engine
            .eval_in(
                FrameId::MAIN,
                "window.d = f.contentDocument; f.remove(); window.f = null; \
                 d.addEventListener('x', () => d); d.body.classList.add('b'); \
                 d.querySelectorAll('p').length + d.getElementById('p').classList.value",
            )
            .expect("runs");
        assert_eq!(held, "1a");
        let _ready = engine.drain_ready();
        engine.collect_retired_documents();
        assert_eq!(
            engine.runtime.documents.borrow_mut().values_mut().count(),
            before + 1
        );
        let held = engine
            .eval_in(
                FrameId::MAIN,
                "d.querySelectorAll('p').length + d.body.className + d.getElementById('p').getAttributeNode('id').value",
            )
            .expect("runs");
        assert_eq!(held, "1bp");
        engine
            .eval_in(FrameId::MAIN, "window.d = null")
            .expect("runs");
        let _ready = engine.drain_ready();
        engine.collect_retired_documents();
        engine.collect_retired_documents();
        assert_eq!(
            engine.runtime.documents.borrow_mut().values_mut().count(),
            before
        );
    }

    // https://html.spec.whatwg.org/multipage/custom-elements.html#dom-customelementregistry-define
    #[test]
    fn define_upgrades_an_element_in_a_closed_shadow_tree() {
        let mut engine = engine();
        mount(&mut engine, "<!doctype html><div id=host></div>");
        let _ready = engine.drain_ready();
        let _ = engine
            .eval_in(
                FrameId::MAIN,
                "const root = document.getElementById('host').attachShadow({mode: 'closed'});\
             root.innerHTML = '<x-inner></x-inner>';\
             window.inner = root.firstChild;\
             customElements.define('x-inner', class extends HTMLElement {\
               constructor() { super(); this.built = true; }\
             });",
            )
            .expect("eval");
        assert_eq!(
            engine
                .eval_in(FrameId::MAIN, "String(window.inner.built === true)")
                .expect("evaluate"),
            "true"
        );
    }

    // https://html.spec.whatwg.org/multipage/rendering.html#the-page
    #[test]
    fn frame_margin_hints_apply_without_mutating_body_attributes() {
        let mut engine = engine();
        mount(
            &mut engine,
            "<!doctype html><body>             <iframe id=a marginwidth=20 marginheight=12 srcdoc='<!doctype html><body>hi</body>'></iframe>             <iframe id=b marginwidth=20 marginheight=12 srcdoc='<!doctype html><body leftmargin=3 marginheight=5>hi</body>'></iframe>             </body>",
        );
        let _ready = engine.drain_ready();
        let out = engine
            .eval_in(
                FrameId::MAIN,
                "const read = (id) => {                   const doc = document.getElementById(id).contentDocument;                   const cs = doc.defaultView.getComputedStyle(doc.body);                   return [cs.marginLeft, cs.marginRight, cs.marginTop, cs.marginBottom, doc.body.hasAttribute('marginwidth'), doc.body.hasAttribute('marginheight')].join(',');                 };                 read('a') + '|' + read('b')",
            )
            .expect("evaluate");
        assert_eq!(
            out,
            "20px,20px,12px,12px,false,false|3px,8px,5px,5px,false,true"
        );
    }
}
