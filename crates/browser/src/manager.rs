use std::collections::HashMap;
use std::fmt;
use std::io;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock, Weak};

use rt::JoinHandle;
use tokio::sync::{Semaphore, mpsc, watch};

use crate::assignment::{Assignment, AssignmentClient, AssignmentRegistry};
use crate::browser::TabRegistry;
use crate::carrier::RendererCarrier;
use crate::context::{PartitionServices, UserContextId};
use crate::link::{
    RendererCallPolicy, RendererHandle, RendererLock, RendererServices, RendererSlot,
    spawn_process, wake_slot_waiters,
};
use crate::network::TabNetworkHandle;
use crate::site::Site;
use crate::storage::SessionStorage;
use crate::wire::HostNotice;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct RendererId(pub(crate) u64);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpawnError {
    BudgetExhausted,
    Stopped,
    Launch(String),
}

impl fmt::Display for SpawnError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BudgetExhausted => formatter.write_str("renderer process budget exhausted"),
            Self::Stopped => formatter.write_str("renderer manager stopped"),
            Self::Launch(message) => formatter.write_str(message),
        }
    }
}

impl std::error::Error for SpawnError {}

impl From<SpawnError> for io::Error {
    fn from(error: SpawnError) -> Self {
        match error {
            SpawnError::Stopped => Self::new(io::ErrorKind::BrokenPipe, error),
            SpawnError::BudgetExhausted | SpawnError::Launch(_) => Self::other(error),
        }
    }
}

fn is_budget_exhausted(error: &io::Error) -> bool {
    error
        .get_ref()
        .and_then(|cause| cause.downcast_ref::<SpawnError>())
        .is_some_and(|error| matches!(error, SpawnError::BudgetExhausted))
}

#[derive(Clone, Debug, PartialEq, Eq)]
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

#[derive(Default)]
struct RegisteredFonts {
    blobs: RwLock<Vec<Arc<[u8]>>>,
}

impl RegisteredFonts {
    fn register(&self, bytes: Vec<u8>) -> Arc<[u8]> {
        let bytes: Arc<[u8]> = bytes.into();
        self.blobs
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Arc::clone(&bytes));
        bytes
    }

    fn snapshot(&self) -> Vec<Arc<[u8]>> {
        self.blobs
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

struct ManagerInner {
    identity: net::ValidIdentity,
    clock: rt::Clock,
    sessions: Arc<SessionStorage>,
    browser: crate::browser::BrowserHandle,
    tabs: TabRegistry,
    carrier: Arc<dyn RendererCarrier>,
    next: AtomicU64,
    slots: Arc<Semaphore>,
    spawning: Arc<AtomicUsize>,
    teardowns: Arc<AtomicUsize>,
    slot_released: Arc<watch::Sender<u64>>,
    registry: Arc<AssignmentRegistry>,
    state: tokio::sync::Mutex<ManagerState>,
    spare_task: tokio::sync::Mutex<Option<JoinHandle<()>>>,
    spare_gen: watch::Sender<u64>,
    fonts: RegisteredFonts,
    live: Mutex<Vec<Weak<RendererHandle>>>,
    policy: RendererCallPolicy,
}

struct ManagerState {
    spare: Spare,
    sites: HashMap<RendererLock, Vec<Weak<RendererHandle>>>,
}

impl Default for ManagerState {
    fn default() -> Self {
        Self {
            spare: Spare::Empty,
            sites: HashMap::new(),
        }
    }
}

impl RendererProcessManager {
    pub(crate) fn registry(&self) -> &Arc<AssignmentRegistry> {
        &self.inner.registry
    }

    pub(crate) fn new(
        sessions: Arc<SessionStorage>,
        browser: crate::browser::BrowserHandle,
        tabs: TabRegistry,
        identity: net::ValidIdentity,
        clock: rt::Clock,
        carrier: Arc<dyn RendererCarrier>,
        policy: RendererCallPolicy,
    ) -> Self {
        let (releases, release_rx) = mpsc::unbounded_channel();
        let (spare_gen, _spare_gen_rx) = watch::channel(0);
        let (slot_released, _slot_released_rx) = watch::channel(0);
        let inner = Arc::new(ManagerInner {
            identity,
            clock,
            sessions,
            browser,
            tabs,
            slots: Arc::new(Semaphore::new(carrier.renderer_limit())),
            spawning: Arc::new(AtomicUsize::new(0)),
            teardowns: Arc::new(AtomicUsize::new(0)),
            slot_released: Arc::new(slot_released),
            carrier,
            next: AtomicU64::new(1),
            registry: Arc::new(AssignmentRegistry::new(releases)),
            state: tokio::sync::Mutex::new(ManagerState::default()),
            spare_task: tokio::sync::Mutex::new(None),
            spare_gen,
            fonts: RegisteredFonts::default(),
            live: Mutex::new(Vec::new()),
            policy,
        });
        rt::spawn(release_loop(Arc::downgrade(&inner), release_rx));
        Self { inner }
    }

    pub(crate) fn warm_spare(&self) {
        fill_spare(&self.inner);
    }

    pub(crate) fn register_font(&self, bytes: Vec<u8>) {
        let mut live = self
            .inner
            .live
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let bytes = self.inner.fonts.register(bytes);
        let notice = HostNotice::RegisterFont {
            bytes: bytes.to_vec(),
        };
        live.retain(|candidate| match candidate.upgrade() {
            Some(handle) => handle.notify_lossy(notice.clone()),
            None => false,
        });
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
        let result = spawn_slot(&self.inner, None).await;
        let mut shutdown_after = None;
        let outcome = {
            let mut state = self.inner.state.lock().await;
            if matches!(state.spare, Spare::ShuttingDown) {
                if let Ok(Some(handle)) = result {
                    shutdown_after = Some(handle);
                }
                Err(SpawnError::Stopped)
            } else {
                match result {
                    Ok(Some(spare)) => {
                        state.spare = Spare::Ready(spare);
                        Ok(())
                    }
                    Ok(None) if has_live_renderer(&state) => {
                        state.spare = Spare::Empty;
                        Ok(())
                    }
                    Ok(None) => {
                        state.spare = Spare::Failed(SpawnError::BudgetExhausted);
                        Err(SpawnError::BudgetExhausted)
                    }
                    Err(error) => {
                        let err = SpawnError::Launch(error.to_string());
                        state.spare = Spare::Failed(err.clone());
                        Err(err)
                    }
                }
            }
        };
        notify_spare(&self.inner);
        wake_slot_waiters(&self.inner.slot_released);
        if let Some(handle) = shutdown_after {
            handle.shutdown().await;
        }
        outcome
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
            for processes in state.sites.values() {
                for candidate in processes {
                    if let Some(handle) = candidate.upgrade() {
                        live.push(handle);
                    }
                }
            }
            state.sites.clear();
            // https://docs.rs/tokio/latest/tokio/sync/struct.Semaphore.html#method.close — a page waiting for a slot during shutdown fails at once instead of waiting for renderers that are already stopping.
            self.inner.slots.close();
            (spare, live)
        };
        notify_spare(&self.inner);
        wake_slot_waiters(&self.inner.slot_released);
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

    pub(crate) async fn acquire(
        &self,
        client: AssignmentClient,
        user_context: UserContextId,
        site: Site,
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
            match process.assign(assignment.id()).await {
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
            user_context: user_context.clone(),
            site: site.clone(),
        };
        let process = match self.take_spare().await? {
            Some(spare) => {
                spare.bind(&lock, &partition, &self.inner.registry)?;
                spare
            }
            None => match self.acquire_process(lock.clone(), partition.clone()).await {
                Ok(process) => process,
                // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/renderer_host/render_process_host_impl.cc — a spare that finished spawning while this page waited for a slot is the budget the page was waiting for, so the page adopts it instead of failing.
                Err(error) if is_budget_exhausted(&error) => match self.take_spare().await? {
                    Some(spare) => {
                        spare.bind(&lock, &partition, &self.inner.registry)?;
                        spare
                    }
                    None => return Err(error),
                },
                Err(error) => return Err(error),
            },
        };
        let mut state = self.inner.state.lock().await;
        if matches!(state.spare, Spare::Failed(_)) {
            state.spare = Spare::Empty;
        }
        let processes = state.sites.entry(lock).or_default();
        if !processes.iter().any(|candidate| {
            candidate
                .upgrade()
                .is_some_and(|candidate| Arc::ptr_eq(&candidate, &process))
        }) {
            processes.push(Arc::downgrade(&process));
        }
        let assignment =
            self.inner
                .registry
                .reserve(Arc::clone(&process), client, site, network, partition);
        Ok((process, assignment))
    }

    async fn take_spare(&self) -> io::Result<Option<Arc<RendererHandle>>> {
        let mut state = self.inner.state.lock().await;
        if matches!(state.spare, Spare::ShuttingDown) {
            return Err(SpawnError::Stopped.into());
        }
        Ok(match std::mem::replace(&mut state.spare, Spare::Empty) {
            Spare::Ready(handle) if handle.alive.load(Ordering::Relaxed) => Some(handle),
            Spare::Ready(_) | Spare::Empty => None,
            other @ (Spare::Spawning | Spare::Failed(_) | Spare::ShuttingDown) => {
                state.spare = other;
                None
            }
        })
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/renderer_host/render_process_host_impl.cc — Chromium's process limit is soft and it exceeds the limit rather than block, but ours is a hard embedder bound, so a full budget must still answer. A page waits only for a slot that is already on its way back or still being acquired, both of which settle within a bound; a live renderer never settles, and waiting for one would hang the navigation; a generation bump means one settled during the try, so the page retries before it gives up.
    async fn acquire_process(
        &self,
        lock: RendererLock,
        partition: PartitionServices,
    ) -> io::Result<Arc<RendererHandle>> {
        loop {
            let mut released = self.inner.slot_released.subscribe();
            match spawn_slot(&self.inner, Some((lock.clone(), partition.clone()))).await {
                Ok(Some(process)) => return Ok(process),
                Ok(None) => {
                    if let Some(process) = self.reusable_process(&lock).await {
                        return Ok(process);
                    }
                    let settling = self.inner.spawning.load(Ordering::Acquire)
                        + self.inner.teardowns.load(Ordering::Acquire);
                    if settling == 0 {
                        let starting = {
                            let state = self.inner.state.lock().await;
                            matches!(state.spare, Spare::Spawning)
                        };
                        if !starting {
                            match released.has_changed() {
                                Ok(true) => continue,
                                Ok(false) => return Err(SpawnError::BudgetExhausted.into()),
                                Err(_) => return Err(SpawnError::Stopped.into()),
                            }
                        }
                    }
                    if released.changed().await.is_err() {
                        return Err(SpawnError::Stopped.into());
                    }
                }
                Err(error) => {
                    let mut state = self.inner.state.lock().await;
                    if !matches!(state.spare, Spare::Spawning | Spare::ShuttingDown) {
                        state.spare = Spare::Failed(SpawnError::Launch(error.to_string()));
                    }
                    drop(state);
                    return Err(error);
                }
            }
        }
    }

    async fn reusable_process(&self, lock: &RendererLock) -> Option<Arc<RendererHandle>> {
        let mut state = self.inner.state.lock().await;
        let candidates = state.sites.entry(lock.clone()).or_default();
        candidates.retain(|candidate| {
            candidate
                .upgrade()
                .is_some_and(|process| process.alive.load(Ordering::Relaxed))
        });
        candidates.iter().find_map(Weak::upgrade)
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
        let lock = process
            .lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let (shutdown, refill) = {
            let mut state = inner.state.lock().await;
            let shutting_down = matches!(state.spare, Spare::ShuttingDown);
            let mut shutdown = false;
            if process.assignments.load(Ordering::Relaxed) == 0 {
                if let Some(lock) = &lock
                    && let Some(processes) = state.sites.get_mut(lock)
                {
                    processes.retain(|candidate| {
                        candidate
                            .upgrade()
                            .is_some_and(|candidate| !Arc::ptr_eq(&candidate, &process))
                    });
                    if processes.is_empty() {
                        state.sites.remove(lock);
                    }
                }
                shutdown = true;
            }
            (shutdown, !shutting_down)
        };
        if shutdown {
            // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — a wedged page turn cannot be interrupted in-process, so one renderer's teardown must not hold back the release of every other renderer's slot.
            rt::spawn(async move {
                process.shutdown().await;
            });
        } else {
            // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/renderer_host/render_process_host_impl.cc — another assignment took the process before its teardown began, so its slot is not coming back and a waiting page must stop waiting for it.
            process.slot.cancel_teardown();
            drop(process);
        }
        if refill {
            fill_spare(&inner);
        }
    }
}

fn has_live_renderer(state: &ManagerState) -> bool {
    matches!(&state.spare, Spare::Ready(spare) if spare.alive.load(Ordering::Relaxed))
        || state.sites.values().any(|processes| {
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
        let result = spawn_slot(&inner_clone, None).await;
        let mut shutdown_after = None;
        {
            let mut state = inner_clone.state.lock().await;
            if matches!(state.spare, Spare::ShuttingDown) {
                if let Ok(Some(handle)) = result {
                    shutdown_after = Some(handle);
                }
            } else {
                match result {
                    Ok(Some(spare)) => state.spare = Spare::Ready(spare),
                    Ok(None) => state.spare = Spare::Empty,
                    Err(error) => {
                        state.spare = Spare::Failed(SpawnError::Launch(error.to_string()));
                    }
                }
            }
        }
        notify_spare(&inner_clone);
        wake_slot_waiters(&inner_clone.slot_released);
        if let Some(handle) = shutdown_after {
            handle.shutdown().await;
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

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/renderer_host/render_process_host_impl.cc — a slot whose process is still being acquired settles within the handshake timeout, and at once when its tab closes and cancels the acquisition, so a page may wait for it. A slot held by a live renderer settles only when that renderer's tab closes, which is not something a navigation may block on.
struct SpawnInFlight {
    spawning: Arc<AtomicUsize>,
    released: Arc<watch::Sender<u64>>,
}

impl SpawnInFlight {
    fn begin(inner: &ManagerInner) -> Self {
        inner.spawning.fetch_add(1, Ordering::AcqRel);
        Self {
            spawning: Arc::clone(&inner.spawning),
            released: Arc::clone(&inner.slot_released),
        }
    }
}

impl Drop for SpawnInFlight {
    fn drop(&mut self) {
        self.spawning.fetch_sub(1, Ordering::AcqRel);
        wake_slot_waiters(&self.released);
    }
}

async fn spawn_slot(
    inner: &Arc<ManagerInner>,
    bound: Option<(RendererLock, PartitionServices)>,
) -> io::Result<Option<Arc<RendererHandle>>> {
    let slot = match Arc::clone(&inner.slots).try_acquire_owned() {
        Ok(slot) => slot,
        Err(tokio::sync::TryAcquireError::NoPermits) => return Ok(None),
        Err(tokio::sync::TryAcquireError::Closed) => return Err(SpawnError::Stopped.into()),
    };
    let in_flight = SpawnInFlight::begin(inner);
    {
        let state = inner.state.lock().await;
        if matches!(state.spare, Spare::ShuttingDown) {
            return Err(SpawnError::Stopped.into());
        }
    }
    let id = RendererId(inner.next.fetch_add(1, Ordering::Relaxed));
    let slot = RendererSlot::new(
        slot,
        Arc::clone(&inner.teardowns),
        Arc::clone(&inner.slot_released),
    );
    let process = Arc::new(
        spawn_process(
            id,
            bound,
            RendererServices {
                identity: inner.identity.clone(),
                clock: inner.clock.clone(),
                sessions: Arc::clone(&inner.sessions),
                browser: inner.browser.clone(),
                registry: Arc::clone(&inner.registry),
                tabs: inner.tabs.clone(),
                carrier: Arc::clone(&inner.carrier),
                policy: inner.policy,
                extension_api: inner.browser.extension_api().clone(),
            },
            slot,
        )
        .await?,
    );
    let mut live = inner.live.lock().unwrap_or_else(PoisonError::into_inner);
    for bytes in inner.fonts.snapshot() {
        let _ = process.notify_lossy(HostNotice::RegisterFont {
            bytes: bytes.to_vec(),
        });
    }
    live.retain(|candidate| candidate.strong_count() > 0);
    live.push(Arc::downgrade(&process));
    drop(live);
    drop(in_flight);
    Ok(Some(process))
}
