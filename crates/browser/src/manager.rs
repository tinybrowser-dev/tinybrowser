use rt::SyncMutex;
use std::collections::HashMap;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use tokio::sync::mpsc;

use crate::assignment::{Assignment, AssignmentClient, AssignmentRegistry};
use crate::browser::TabRegistry;
use crate::context::PartitionServices;
use crate::link::{
    RendererCallPolicy, RendererHandle, RendererLock, RendererServices, spawn_renderer,
    thread::RendererOptions,
};
use crate::network::TabNetworkHandle;
use crate::storage::SessionStorage;
use crate::wire::HostNotice;
pub(crate) use crate::wire::{BrowsingContextGroupId, RendererGroup};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct RendererId(pub(crate) u64);

pub(crate) struct RendererManager {
    inner: Arc<ManagerInner>,
}

struct ManagerInner {
    services: RendererServices,
    next: AtomicU64,
    state: SyncMutex<ManagerState>,
}

#[derive(Default)]
struct ManagerState {
    stopped: bool,
    renderers: HashMap<RendererLock, Weak<RendererHandle>>,
    fonts: Vec<Arc<[u8]>>,
}

impl ManagerState {
    fn live(&self) -> impl Iterator<Item = Arc<RendererHandle>> {
        self.renderers.values().filter_map(Weak::upgrade)
    }
}

pub(crate) struct ManagerSetup {
    pub(crate) identity: net::ValidIdentity,
    pub(crate) js_heap_limit: renderer::JsHeapLimit,
    pub(crate) clock: rt::Clock,
    pub(crate) sessions: Arc<SessionStorage>,
    pub(crate) browser: crate::browser::BrowserServices,
    pub(crate) tabs: TabRegistry,
    pub(crate) options: RendererOptions,
    pub(crate) policy: RendererCallPolicy,
}

pub(crate) struct AssignmentRequest {
    pub(crate) client: AssignmentClient,
    pub(crate) lock: RendererLock,
    pub(crate) network: TabNetworkHandle,
    pub(crate) partition: PartitionServices,
}

impl RendererManager {
    pub(crate) fn new(setup: ManagerSetup) -> Self {
        let ManagerSetup {
            identity,
            js_heap_limit,
            clock,
            sessions,
            browser,
            tabs,
            options,
            policy,
        } = setup;
        let (releases, release_rx) = mpsc::unbounded_channel();
        let inner = Arc::new(ManagerInner {
            services: RendererServices {
                identity,
                js_heap_limit,
                clock,
                sessions,
                browser,
                registry: Arc::new(AssignmentRegistry::new(releases)),
                tabs,
                options,
                policy,
            },
            next: AtomicU64::new(1),
            state: SyncMutex::new(ManagerState::default()),
        });
        rt::spawn(release_loop(Arc::downgrade(&inner), release_rx));
        Self { inner }
    }

    pub(crate) fn browser(&self) -> &crate::browser::BrowserServices {
        &self.inner.services.browser
    }

    pub(crate) fn registry(&self) -> &Arc<AssignmentRegistry> {
        &self.inner.services.registry
    }

    pub(crate) fn register_font(&self, bytes: Vec<u8>) {
        let bytes: Arc<[u8]> = bytes.into();
        let mut state = self.inner.state.lock();
        for renderer in state.live() {
            let _delivered = renderer.notify_lossy(HostNotice::RegisterFont {
                bytes: bytes.to_vec(),
            });
        }
        state.fonts.push(bytes);
    }

    pub(crate) async fn shutdown(&self) {
        let live: Vec<_> = {
            let mut state = self.inner.state.lock();
            state.stopped = true;
            let live = state.live().collect();
            state.renderers.clear();
            live
        };
        for renderer in live {
            renderer.shutdown().await;
        }
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#integration-with-the-javascript-agent-cluster-formalism — one renderer thread per browsing context group and site of a user context.
    pub(crate) async fn acquire(&self, request: AssignmentRequest) -> io::Result<Arc<Assignment>> {
        let (renderer, assignment) = self.reserve(request)?;
        match renderer.assign(assignment.id()).await {
            Ok(()) => Ok(assignment),
            Err(error) => {
                renderer.interrupt();
                Err(io::Error::other(error))
            }
        }
    }

    fn reserve(
        &self,
        request: AssignmentRequest,
    ) -> io::Result<(Arc<RendererHandle>, Arc<Assignment>)> {
        let AssignmentRequest {
            client,
            lock,
            network,
            partition,
        } = request;
        let mut state = self.inner.state.lock();
        if state.stopped {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "the browser is closing",
            ));
        }
        let site = lock.site.clone();
        let existing = state
            .renderers
            .get(&lock)
            .and_then(Weak::upgrade)
            .filter(|renderer| renderer.is_alive());
        let renderer = if let Some(renderer) = existing {
            renderer
        } else {
            let id = RendererId(self.inner.next.fetch_add(1, Ordering::Relaxed));
            let renderer = Arc::new(spawn_renderer(id, &partition, &self.inner.services)?);
            for bytes in &state.fonts {
                let _delivered = renderer.notify_lossy(HostNotice::RegisterFont {
                    bytes: bytes.to_vec(),
                });
            }
            logging::debug!(target: "browser::renderers", "renderer {id:?} started for {lock:?}");
            state.renderers.insert(lock, Arc::downgrade(&renderer));
            renderer
        };
        let assignment =
            self.registry()
                .reserve(Arc::clone(&renderer), client, site, network, partition);
        Ok((renderer, assignment))
    }
}

async fn release_loop(
    inner: Weak<ManagerInner>,
    mut releases: mpsc::UnboundedReceiver<Arc<RendererHandle>>,
) {
    while let Some(renderer) = releases.recv().await {
        let Some(inner) = inner.upgrade() else {
            return;
        };
        let unused = {
            let mut state = inner.state.lock();
            let unused = renderer.assignments.load(Ordering::Relaxed) == 0;
            if unused {
                state.renderers.retain(|_, candidate| {
                    !std::ptr::eq(candidate.as_ptr(), Arc::as_ptr(&renderer))
                });
            }
            unused
        };
        if unused {
            // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — a page turn that ignores its deadline ends late, so one renderer's teardown must not hold up another's.
            rt::spawn(async move {
                renderer.shutdown().await;
            });
        }
    }
}
