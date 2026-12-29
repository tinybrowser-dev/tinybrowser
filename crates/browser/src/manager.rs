use rt::SyncRwLock;
use std::collections::HashMap;
use std::fmt;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use rt::JoinHandle;
use tokio::sync::{mpsc, watch};

use crate::assignment::{Assignment, AssignmentClient, AssignmentRegistry};
use crate::browser::TabRegistry;
use crate::carrier::RendererCarrier;
use crate::context::{PartitionServices, UserContextId};
use crate::link::{
    RendererCallPolicy, RendererHandle, RendererLock, RendererServices, RendererSetup,
    spawn_process,
};
use crate::network::TabNetworkHandle;
use crate::site::Site;
use crate::storage::SessionStorage;
use crate::wire::HostNotice;
pub(crate) use crate::wire::{BrowsingContextGroupId, RendererGroup};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct RendererId(pub(crate) u64);

#[derive(Clone, Debug)]
pub enum SpawnError {
    Stopped,
    Launch(Arc<io::Error>),
}

impl SpawnError {
    fn from_spawn(error: io::Error) -> Self {
        match error
            .get_ref()
            .and_then(|cause| cause.downcast_ref::<SpawnError>())
        {
            Some(spawn) => spawn.clone(),
            None => Self::Launch(Arc::new(error)),
        }
    }
}

impl fmt::Display for SpawnError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stopped => formatter.write_str("renderer manager stopped"),
            Self::Launch(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for SpawnError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Stopped => None,
            Self::Launch(error) => Some(error.as_ref()),
        }
    }
}

impl From<SpawnError> for io::Error {
    fn from(error: SpawnError) -> Self {
        match error {
            SpawnError::Stopped => Self::new(io::ErrorKind::BrokenPipe, error),
            SpawnError::Launch(_) => Self::other(error),
        }
    }
}

#[derive(Clone, Debug)]
pub enum RendererState {
    Live,
    Starting,
    Failed(SpawnError),
    NoneLive,
}

enum Spare {
    Empty,
    Spawning,
    Ready(Arc<RendererHandle>),
    Failed(SpawnError),
    ShuttingDown,
}

pub(crate) struct RendererProcessManager {
    inner: Arc<ManagerInner>,
}

enum Acquired {
    Spawned(Arc<RendererHandle>),
    Shared(Arc<RendererHandle>),
}

#[derive(Default)]
struct RegisteredFonts {
    blobs: SyncRwLock<Vec<Arc<[u8]>>>,
}

impl RegisteredFonts {
    fn register(&self, bytes: Vec<u8>) -> Arc<[u8]> {
        let bytes: Arc<[u8]> = bytes.into();
        self.blobs.write().push(Arc::clone(&bytes));
        bytes
    }

    fn snapshot(&self) -> Vec<Arc<[u8]>> {
        self.blobs.read().clone()
    }
}

struct ManagerInner {
    setup: RendererSetup,
    clock: rt::Clock,
    sessions: Arc<SessionStorage>,
    browser: crate::browser::BrowserServices,
    tabs: TabRegistry,
    carrier: Arc<dyn RendererCarrier>,
    next: AtomicU64,
    registry: Arc<AssignmentRegistry>,
    state: tokio::sync::Mutex<ManagerState>,
    spare_task: tokio::sync::Mutex<Option<JoinHandle<()>>>,
    spare_gen: watch::Sender<u64>,
    fonts: RegisteredFonts,
    policy: RendererCallPolicy,
}

struct ManagerState {
    spare: Spare,
    locks: HashMap<RendererLock, Vec<Weak<RendererHandle>>>,
}

impl Default for ManagerState {
    fn default() -> Self {
        Self {
            spare: Spare::Empty,
            locks: HashMap::new(),
        }
    }
}

impl RendererProcessManager {
    pub(crate) fn browser(&self) -> &crate::browser::BrowserServices {
        &self.inner.browser
    }

    pub(crate) fn registry(&self) -> &Arc<AssignmentRegistry> {
        &self.inner.registry
    }

    pub(crate) fn new(
        sessions: Arc<SessionStorage>,
        browser: crate::browser::BrowserServices,
        tabs: TabRegistry,
        setup: RendererSetup,
        clock: rt::Clock,
        carrier: Arc<dyn RendererCarrier>,
        policy: RendererCallPolicy,
    ) -> Self {
        let (releases, release_rx) = mpsc::unbounded_channel();
        let (spare_gen, _spare_gen_rx) = watch::channel(0);
        let inner = Arc::new(ManagerInner {
            setup,
            clock,
            sessions,
            browser,
            tabs,
            carrier,
            next: AtomicU64::new(1),
            registry: Arc::new(AssignmentRegistry::new(releases)),
            state: tokio::sync::Mutex::new(ManagerState::default()),
            spare_task: tokio::sync::Mutex::new(None),
            spare_gen,
            fonts: RegisteredFonts::default(),
            policy,
        });
        rt::spawn(release_loop(Arc::downgrade(&inner), release_rx));
        Self { inner }
    }

    pub(crate) fn warm_spare(&self) {
        fill_spare(&self.inner);
    }

    pub(crate) async fn register_font(&self, bytes: Vec<u8>) {
        let state = self.inner.state.lock().await;
        let bytes = self.inner.fonts.register(bytes);
        let notice = HostNotice::RegisterFont {
            bytes: bytes.to_vec(),
        };
        for process in live_processes(&state) {
            let _delivered = process.notify_lossy(notice.clone());
        }
    }

    pub(crate) async fn ensure_ready(&self) -> Result<(), SpawnError> {
        let mut waited_for_inflight = false;
        loop {
            let mut gen_rx = self.inner.spare_gen.subscribe();
            {
                let mut state = self.inner.state.lock().await;
                if matches!(state.spare, Spare::ShuttingDown) {
                    return Err(SpawnError::Stopped);
                }
                if has_live_renderer(&state) {
                    if matches!(state.spare, Spare::Failed(_)) {
                        state.spare = Spare::Empty;
                    }
                    return Ok(());
                }
                match &state.spare {
                    Spare::Spawning => {
                        waited_for_inflight = true;
                    }
                    Spare::Failed(error) if waited_for_inflight => {
                        return Err(error.clone());
                    }
                    Spare::Empty | Spare::Failed(_) | Spare::Ready(_) => {
                        state.spare = Spare::Spawning;
                        break;
                    }
                    Spare::ShuttingDown => return Err(SpawnError::Stopped),
                }
            }
            if gen_rx.changed().await.is_err() {
                return Err(SpawnError::Stopped);
            }
        }
        launch_spare(&self.inner).await
    }

    pub(crate) async fn health(&self) -> RendererState {
        let state = self.inner.state.lock().await;
        if has_live_renderer(&state) {
            return RendererState::Live;
        }
        match &state.spare {
            Spare::Spawning => RendererState::Starting,
            Spare::Failed(error) => RendererState::Failed(error.clone()),
            Spare::ShuttingDown => RendererState::Failed(SpawnError::Stopped),
            Spare::Empty | Spare::Ready(_) => RendererState::NoneLive,
        }
    }

    pub(crate) async fn shutdown(&self) {
        let (spare, live) = {
            let mut state = self.inner.state.lock().await;
            let prev = std::mem::replace(&mut state.spare, Spare::ShuttingDown);
            let spare = match prev {
                Spare::Ready(handle) => Some(handle),
                Spare::Empty | Spare::Spawning | Spare::Failed(_) | Spare::ShuttingDown => None,
            };
            let mut live = Vec::new();
            for processes in state.locks.values() {
                for candidate in processes {
                    if let Some(handle) = candidate.upgrade() {
                        live.push(handle);
                    }
                }
            }
            state.locks.clear();
            (spare, live)
        };
        notify_spare(&self.inner);
        let inflight = self.inner.spare_task.lock().await.take();
        if let Some(handle) = inflight {
            // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — a spare spawn that stopped returning cannot hold shutdown: its process is gone with the browser either way.
            let _ = rt::timeout(crate::SHUTDOWN_TIMEOUT, handle).await;
        }
        if let Some(handle) = spare {
            handle.shutdown().await;
        }
        for handle in live {
            handle.shutdown().await;
        }
    }

    // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks — every tab and worker for the same (user context, site) shares one renderer process; browsing context group isolation runs inside that process.
    pub(crate) async fn acquire(
        &self,
        client: AssignmentClient,
        user_context: UserContextId,
        site: Site,
        group: RendererGroup,
        network: TabNetworkHandle,
        partition: PartitionServices,
    ) -> io::Result<Arc<Assignment>> {
        let mut last_error = None;
        for _ in 0..2 {
            let (process, assignment) = self
                .acquire_reserved(
                    client.clone(),
                    user_context.clone(),
                    site.clone(),
                    network.clone(),
                    partition.clone(),
                )
                .await?;
            match process.assign(assignment.id(), group).await {
                Ok(()) => {
                    fill_spare(&self.inner);
                    return Ok(assignment);
                }
                Err(error) => {
                    process.alive.store(false, Ordering::Relaxed);
                    drop(assignment);
                    last_error = Some(io::Error::other(error.to_string()));
                }
            }
        }
        Err(last_error.unwrap_or_else(|| io::Error::other("renderer assignment failed")))
    }

    async fn acquire_reserved(
        &self,
        client: AssignmentClient,
        user_context: UserContextId,
        site: Site,
        network: TabNetworkHandle,
        partition: PartitionServices,
    ) -> io::Result<(Arc<RendererHandle>, Arc<Assignment>)> {
        let lock = RendererLock {
            user_context,
            site: site.clone(),
        };
        let existing = {
            let mut state = self.inner.state.lock().await;
            if matches!(state.spare, Spare::ShuttingDown) {
                return Err(SpawnError::Stopped.into());
            }
            if let Some(process) = take_reusable(&mut state, &lock) {
                let assignment = self.inner.registry.reserve(
                    Arc::clone(&process),
                    client,
                    site,
                    network,
                    partition,
                );
                return Ok((process, assignment));
            }
            if let Some(spare) = take_ready_spare(&mut state) {
                spare.bind_spare(&partition, &self.inner.registry);
                record_lock(&mut state, lock.clone(), &spare);
                let assignment = self.inner.registry.reserve(
                    Arc::clone(&spare),
                    client,
                    site,
                    network,
                    partition,
                );
                return Ok((spare, assignment));
            }
            None::<Arc<RendererHandle>>
        };
        let acquired = match existing {
            Some(process) => Acquired::Shared(process),
            None => {
                match spawn_renderer(&self.inner, Some((lock.clone(), partition.clone()))).await {
                    Ok(process) => Acquired::Spawned(process),
                    Err(error) => {
                        let error = SpawnError::from_spawn(error);
                        let mut state = self.inner.state.lock().await;
                        if !matches!(state.spare, Spare::Spawning | Spare::ShuttingDown) {
                            state.spare = Spare::Failed(error.clone());
                        }
                        return Err(error.into());
                    }
                }
            }
        };
        let mut state = self.inner.state.lock().await;
        if matches!(state.spare, Spare::ShuttingDown) {
            drop(state);
            if let Acquired::Spawned(process) = acquired {
                process.shutdown().await;
            }
            return Err(SpawnError::Stopped.into());
        }
        if matches!(state.spare, Spare::Failed(_)) {
            state.spare = Spare::Empty;
        }
        let process = match acquired {
            Acquired::Spawned(process) => {
                replay_fonts(&self.inner, &process);
                process
            }
            Acquired::Shared(process) => process,
        };
        record_lock(&mut state, lock, &process);
        let assignment =
            self.inner
                .registry
                .reserve(Arc::clone(&process), client, site, network, partition);
        Ok((process, assignment))
    }
}

fn take_reusable(state: &mut ManagerState, lock: &RendererLock) -> Option<Arc<RendererHandle>> {
    let candidates = state.locks.get_mut(lock)?;
    candidates.retain(|candidate| {
        candidate
            .upgrade()
            .is_some_and(|process| process.alive.load(Ordering::Relaxed))
    });
    candidates.iter().find_map(Weak::upgrade)
}

fn take_ready_spare(state: &mut ManagerState) -> Option<Arc<RendererHandle>> {
    match std::mem::replace(&mut state.spare, Spare::Empty) {
        Spare::Ready(handle) if handle.alive.load(Ordering::Relaxed) => Some(handle),
        Spare::Ready(_) | Spare::Empty => None,
        other @ (Spare::Spawning | Spare::Failed(_) | Spare::ShuttingDown) => {
            state.spare = other;
            None
        }
    }
}

fn record_lock(state: &mut ManagerState, lock: RendererLock, process: &Arc<RendererHandle>) {
    let processes = state.locks.entry(lock).or_default();
    if !processes.iter().any(|candidate| {
        candidate
            .upgrade()
            .is_some_and(|candidate| Arc::ptr_eq(&candidate, process))
    }) {
        processes.push(Arc::downgrade(process));
    }
}

async fn release_loop(
    inner: Weak<ManagerInner>,
    mut releases: mpsc::UnboundedReceiver<Arc<RendererHandle>>,
) {
    while let Some(process) = releases.recv().await {
        let Some(inner) = inner.upgrade() else {
            return;
        };
        let (shutdown, refill) = {
            let mut state = inner.state.lock().await;
            let shutting_down = matches!(state.spare, Spare::ShuttingDown);
            let mut shutdown = false;
            if process.assignments.load(Ordering::Relaxed) == 0 {
                state.locks.retain(|_, processes| {
                    processes.retain(|candidate| {
                        candidate
                            .upgrade()
                            .is_some_and(|candidate| !Arc::ptr_eq(&candidate, &process))
                    });
                    !processes.is_empty()
                });
                shutdown = true;
            }
            (shutdown, !shutting_down)
        };
        if shutdown {
            // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — a wedged page turn cannot be interrupted in-process, so one renderer's teardown must not hold back other releases.
            rt::spawn(async move {
                process.shutdown().await;
            });
        } else {
            drop(process);
        }
        if refill {
            fill_spare(&inner);
        }
    }
}

fn has_live_renderer(state: &ManagerState) -> bool {
    matches!(&state.spare, Spare::Ready(spare) if spare.alive.load(Ordering::Relaxed))
        || state.locks.values().any(|processes| {
            processes.iter().any(|candidate| {
                candidate
                    .upgrade()
                    .is_some_and(|process| process.alive.load(Ordering::Relaxed))
            })
        })
}

fn notify_spare(inner: &ManagerInner) {
    let next = inner.spare_gen.borrow().wrapping_add(1);
    let _ = inner.spare_gen.send(next);
}

fn fill_spare(inner: &Arc<ManagerInner>) {
    let inner_clone = Arc::clone(inner);
    let handle = rt::spawn(async move {
        {
            let mut state = inner_clone.state.lock().await;
            match &state.spare {
                Spare::Ready(spare) if spare.alive.load(Ordering::Relaxed) => return,
                Spare::Spawning | Spare::ShuttingDown => return,
                Spare::Empty | Spare::Failed(_) | Spare::Ready(_) => {
                    state.spare = Spare::Spawning;
                }
            }
        }
        if let Err(error) = launch_spare(&inner_clone).await {
            logging::debug!(target: "browser::renderers", "spare renderer not ready: {error}");
        }
    });
    let track = Arc::clone(inner);
    rt::spawn(async move {
        let mut slot = track.spare_task.lock().await;
        if let Some(previous) = slot.replace(handle)
            && previous.is_finished()
        {
            let _ = previous.await;
        }
    });
}

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/renderer_host/spare_render_process_host_manager_impl.cc — the spare is one object that moves Empty -> Spawning -> Ready or Failed; this is the only place a spawn result becomes a spare state.
async fn launch_spare(inner: &Arc<ManagerInner>) -> Result<(), SpawnError> {
    let result = spawn_renderer(inner, None).await;
    let mut shutdown_after = None;
    let outcome = {
        let mut state = inner.state.lock().await;
        if matches!(state.spare, Spare::ShuttingDown) {
            if let Ok(handle) = result {
                shutdown_after = Some(handle);
            }
            Err(SpawnError::Stopped)
        } else {
            match result {
                Ok(spare) => {
                    replay_fonts(inner, &spare);
                    state.spare = Spare::Ready(spare);
                    Ok(())
                }
                Err(error) => {
                    let error = SpawnError::from_spawn(error);
                    state.spare = Spare::Failed(error.clone());
                    Err(error)
                }
            }
        }
    };
    notify_spare(inner);
    if let Some(handle) = shutdown_after {
        handle.shutdown().await;
    }
    outcome
}

fn replay_fonts(inner: &ManagerInner, process: &RendererHandle) {
    for bytes in inner.fonts.snapshot() {
        let _delivered = process.notify_lossy(HostNotice::RegisterFont {
            bytes: bytes.to_vec(),
        });
    }
}

fn live_processes(state: &ManagerState) -> Vec<Arc<RendererHandle>> {
    let spare = match &state.spare {
        Spare::Ready(spare) => Some(Arc::clone(spare)),
        Spare::Empty | Spare::Spawning | Spare::Failed(_) | Spare::ShuttingDown => None,
    };
    spare
        .into_iter()
        .chain(
            state
                .locks
                .values()
                .flat_map(|processes| processes.iter().filter_map(Weak::upgrade)),
        )
        .collect()
}

async fn spawn_renderer(
    inner: &Arc<ManagerInner>,
    bound: Option<(RendererLock, PartitionServices)>,
) -> io::Result<Arc<RendererHandle>> {
    {
        let state = inner.state.lock().await;
        if matches!(state.spare, Spare::ShuttingDown) {
            return Err(SpawnError::Stopped.into());
        }
    }
    let id = RendererId(inner.next.fetch_add(1, Ordering::Relaxed));
    let process = Arc::new(
        spawn_process(
            id,
            bound,
            RendererServices {
                setup: inner.setup.clone(),
                clock: inner.clock.clone(),
                sessions: Arc::clone(&inner.sessions),
                browser: inner.browser.clone(),
                registry: Arc::clone(&inner.registry),
                tabs: inner.tabs.clone(),
                carrier: Arc::clone(&inner.carrier),
                policy: inner.policy,
                extension_api: inner.browser.extension_api().clone(),
            },
        )
        .await?,
    );
    Ok(process)
}
