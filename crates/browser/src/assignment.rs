use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use tokio::sync::mpsc;

use crate::actor::TabId;
use crate::context::PartitionServices;
use crate::link::{RendererHandle, ResponseWriter};
use crate::manager::RendererId;
use crate::network::TabNetworkHandle;
use crate::site::Site;
use crate::wire::{Command as RendererCommand, HostNotice, RendererAssignmentId, Reply};
use renderer::{FrameId, Mount, RendererEvent, TabError};

const EVENT_SUBSCRIBER_CAPACITY: usize = 4096;

#[derive(Clone, Debug)]
pub(crate) enum RendererWake {
    Events(u64, Vec<(FrameId, RendererEvent)>),
    WaiterSettled(u64),
}

impl RendererWake {
    fn is_diagnostic(&self) -> bool {
        matches!(self, Self::Events(_, events) if events.iter().all(|(_, event)| event.is_diagnostic()))
    }
}

pub(crate) struct Assignment {
    id: RendererAssignmentId,
    process: Arc<RendererHandle>,
    registry: Arc<AssignmentRegistry>,
    pub(crate) tab: TabId,
    pub(crate) site: Site,
    pub(crate) network: TabNetworkHandle,
    pub(crate) partition: PartitionServices,
    // https://websockets.spec.whatwg.org/#concept-websocket-connection — the assignment owns its sockets, so releasing it drops every command sender and ends the drivers.
    pub(crate) websockets: Arc<crate::websocket::WebSocketRegistry>,
    subscribers: Mutex<Vec<mpsc::Sender<RendererWake>>>,
    _extension_events: Option<crate::extension::ExtensionEventSubscription>,
}

impl Assignment {
    #[must_use]
    pub(crate) fn id(&self) -> RendererAssignmentId {
        self.id
    }

    #[must_use]
    pub(crate) fn process(&self) -> &Arc<RendererHandle> {
        &self.process
    }

    #[must_use]
    pub(crate) fn hosted_by(&self, renderer: crate::manager::RendererId) -> bool {
        self.process.id == renderer
    }

    // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks
    pub(crate) fn refresh_grants(&self, tabs: &crate::browser::TabRegistry) {
        let sites = tabs.granted_sites(self.tab, &self.site);
        self.registry
            .grants
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .updated(self.process.id, self.tab, sites);
    }

    pub(crate) async fn request(&self, command: RendererCommand) -> Result<Reply, TabError> {
        self.process.request(self.id, command).await
    }

    pub(crate) async fn request_bytes(
        &self,
        command: RendererCommand,
    ) -> Result<Vec<u8>, TabError> {
        self.process.request_bytes(self.id, command).await
    }

    pub(crate) async fn request_rgba(
        &self,
        command: RendererCommand,
    ) -> Result<crate::wire::RgbaFrame, TabError> {
        self.process.request_rgba(self.id, command).await
    }

    pub(crate) async fn mount(
        &self,
        frame: FrameId,
        generation: u64,
        mount: Mount,
    ) -> Result<Reply, TabError> {
        self.process.mount(self.id, frame, generation, mount).await
    }

    pub(crate) async fn start_response(
        &self,
        frame: FrameId,
        generation: u64,
        mount: &Mount,
    ) -> Result<ResponseWriter, TabError> {
        self.process
            .start_response(self.id, frame, generation, mount)
            .await
    }

    #[must_use]
    pub(crate) fn subscribe(&self) -> mpsc::Receiver<RendererWake> {
        let (tx, rx) = mpsc::channel(EVENT_SUBSCRIBER_CAPACITY);
        self.subscribers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(tx);
        rx
    }

    pub(crate) fn publish_events(
        &self,
        generation: u64,
        events: Vec<(FrameId, RendererEvent)>,
    ) -> bool {
        self.publish(&RendererWake::Events(generation, events))
    }

    pub(crate) fn publish_waiter_settled(&self, id: u64) -> bool {
        self.publish(&RendererWake::WaiterSettled(id))
    }

    pub(crate) fn close_subscribers(&self) {
        self.subscribers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    fn publish(&self, wake: &RendererWake) -> bool {
        let mut saturated = false;
        self.subscribers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|subscriber| match subscriber.try_send(wake.clone()) {
                Ok(()) => true,
                Err(mpsc::error::TrySendError::Closed(_)) => false,
                Err(mpsc::error::TrySendError::Full(_)) => {
                    if wake.is_diagnostic() {
                        true
                    } else {
                        saturated = true;
                        false
                    }
                }
            });
        saturated
    }
}

impl Drop for Assignment {
    fn drop(&mut self) {
        logging::debug!(
            target: "browser::assignment",
            "assignment released: tab={:?} id={:?}",
            self.tab,
            self.id
        );
        self.registry.note_released(self.id);
        self.partition.extensions.release_assignment(self.id);
        self.network.release_streams(self.id);
        self.partition.object_urls.unload_owner(self.id);
        self.registry
            .live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.id);
        self.registry
            .grants
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .released(self.process.id, self.tab);
        self.process.try_notify_release(self.id);
        self.process.assignments.fetch_sub(1, Ordering::Relaxed);
        let _ = self.registry.releases.send(Arc::clone(&self.process));
    }
}

pub(crate) struct AssignmentRegistry {
    live: Mutex<HashMap<RendererAssignmentId, Weak<Assignment>>>,
    grants: Mutex<RendererGrants>,
    next: AtomicU64,
    max_released: AtomicU64,
    releases: mpsc::UnboundedSender<Arc<RendererHandle>>,
}

// https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks
#[derive(Default)]
struct RendererGrants {
    renderers: HashMap<RendererId, HashMap<TabId, (usize, HashSet<Site>)>>,
}

impl RendererGrants {
    fn inserted(&mut self, renderer: RendererId, tab: TabId, sites: HashSet<Site>) {
        let tabs = self.renderers.entry(renderer).or_default();
        match tabs.get_mut(&tab) {
            Some((count, current)) => {
                *count += 1;
                *current = sites;
            }
            None => {
                tabs.insert(tab, (1, sites));
            }
        }
    }

    fn updated(&mut self, renderer: RendererId, tab: TabId, sites: HashSet<Site>) {
        let tabs = self.renderers.entry(renderer).or_default();
        match tabs.get_mut(&tab) {
            Some((_, current)) => *current = sites,
            None => {
                tabs.insert(tab, (1, sites));
            }
        }
    }

    fn released(&mut self, renderer: RendererId, tab: TabId) {
        let Some(tabs) = self.renderers.get_mut(&renderer) else {
            return;
        };
        if let Some((count, _)) = tabs.get_mut(&tab) {
            *count -= 1;
            if *count == 0 {
                tabs.remove(&tab);
            }
        }
        if tabs.is_empty() {
            self.renderers.remove(&renderer);
        }
    }

    fn hosts(&self, renderer: RendererId, origin: &url::Origin) -> bool {
        let Some(site) = Site::for_origin(origin) else {
            return false;
        };
        self.renderers
            .get(&renderer)
            .is_some_and(|tabs| tabs.values().any(|(_, sites)| sites.contains(&site)))
    }
}

impl AssignmentRegistry {
    pub(crate) fn new(releases: mpsc::UnboundedSender<Arc<RendererHandle>>) -> Self {
        Self {
            live: Mutex::new(HashMap::new()),
            grants: Mutex::new(RendererGrants::default()),
            next: AtomicU64::new(1),
            max_released: AtomicU64::new(0),
            releases,
        }
    }

    pub(crate) fn reserve(
        self: &Arc<Self>,
        process: Arc<RendererHandle>,
        tab: TabId,
        site: Site,
        network: TabNetworkHandle,
        partition: PartitionServices,
    ) -> Arc<Assignment> {
        let id = RendererAssignmentId::new(self.next.fetch_add(1, Ordering::Relaxed));
        let extension_events = match site {
            Site::Extension(extension) => {
                // https://developer.chrome.com/docs/extensions/reference/api — each extension context listens for itself, so a broadcast counts contexts, not renderers.
                let process = Arc::clone(&process);
                Some(partition.extensions.hub().subscribe(
                    extension,
                    id,
                    Box::new(move |event| {
                        process.notify_lossy(HostNotice::ExtensionEvent {
                            extension,
                            target: id,
                            event: event.clone(),
                        })
                    }),
                ))
            }
            Site::Tuple(_) | Site::Opaque(_) => None,
        };
        let assignment = Arc::new(Assignment {
            id,
            process,
            registry: Arc::clone(self),
            tab,
            site: site.clone(),
            network,
            partition,
            websockets: Arc::new(crate::websocket::WebSocketRegistry::default()),
            subscribers: Mutex::new(Vec::new()),
            _extension_events: extension_events,
        });
        self.live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(id, Arc::downgrade(&assignment));
        let mut sites = HashSet::new();
        if !matches!(site, Site::Opaque(_)) {
            sites.insert(site);
        }
        self.grants
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .inserted(assignment.process.id, tab, sites);
        assignment
            .process
            .assignments
            .fetch_add(1, Ordering::Relaxed);
        assignment
    }

    pub(crate) fn resolve(&self, id: RendererAssignmentId) -> Option<Arc<Assignment>> {
        let mut live = self.live.lock().unwrap_or_else(PoisonError::into_inner);
        let weak = live.get(&id)?;
        if let Some(assignment) = weak.upgrade() {
            return Some(assignment);
        }
        live.remove(&id);
        drop(live);
        self.note_released(id);
        None
    }

    // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks
    pub(crate) fn renderer_hosts_origin(&self, renderer: RendererId, origin: &url::Origin) -> bool {
        self.grants
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .hosts(renderer, origin)
    }

    pub(crate) fn assignments_for_site(&self, site: &Site) -> Vec<Arc<Assignment>> {
        self.live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .filter_map(Weak::upgrade)
            .filter(|assignment| assignment.site == *site)
            .collect()
    }

    pub(crate) fn close_renderer(&self, renderer: crate::manager::RendererId) {
        let assignments: Vec<Arc<Assignment>> = self
            .live
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .filter_map(Weak::upgrade)
            .filter(|assignment| assignment.hosted_by(renderer))
            .collect();
        for assignment in assignments {
            assignment.close_subscribers();
        }
    }

    pub(crate) fn was_released(&self, id: RendererAssignmentId) -> bool {
        id.get() != 0 && id.get() <= self.max_released.load(Ordering::Acquire)
    }

    fn note_released(&self, id: RendererAssignmentId) {
        self.max_released.fetch_max(id.get(), Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use super::RendererGrants;
    use crate::actor::TabId;
    use crate::manager::RendererId;
    use crate::site::Site;
    use std::collections::HashSet;
    use url::Url;

    fn site(spec: &str) -> Site {
        Site::for_url(&Url::parse(spec).expect("url")).expect("site")
    }

    fn origin(spec: &str) -> url::Origin {
        Url::parse(spec).expect("url").origin()
    }

    // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks
    #[test]
    fn a_renderer_receives_events_only_for_the_sites_it_hosts() {
        let renderer = RendererId(1);
        let tab = TabId::new(1);
        let mut grants = RendererGrants::default();
        grants.inserted(
            renderer,
            tab,
            HashSet::from([site("https://main.example/")]),
        );
        assert!(grants.hosts(renderer, &origin("https://cdn.main.example/x")));
        assert!(!grants.hosts(renderer, &origin("https://bank.example/")));
        assert!(!grants.hosts(RendererId(2), &origin("https://main.example/")));

        grants.updated(
            renderer,
            tab,
            HashSet::from([site("https://main.example/"), site("https://bank.example/")]),
        );
        assert!(grants.hosts(renderer, &origin("https://bank.example/")));
    }

    #[test]
    fn a_tabs_grants_survive_until_every_assignment_is_released() {
        let renderer = RendererId(1);
        let tab = TabId::new(1);
        let sites = HashSet::from([site("https://main.example/")]);
        let mut grants = RendererGrants::default();
        grants.inserted(renderer, tab, sites.clone());
        grants.inserted(renderer, tab, sites);
        grants.released(renderer, tab);
        assert!(
            grants.hosts(renderer, &origin("https://main.example/")),
            "a replaced assignment still holds the tab"
        );
        grants.released(renderer, tab);
        assert!(!grants.hosts(renderer, &origin("https://main.example/")));
    }
}
