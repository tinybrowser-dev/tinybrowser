use rt::SyncMutex;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Weak};

use ::extensions::ExtensionId;
use tokio::sync::mpsc;

use crate::actor::TabId;
use crate::context::PartitionServices;
use crate::link::{RendererHandle, ResponseWriter};
use crate::manager::RendererId;
use crate::network::TabNetworkHandle;
use crate::site::Site;
use crate::wire::{HostNotice, RendererAssignmentId, RendererRequest, command};
use renderer::{FrameId, Mount, RendererEvent, TabError};

const EVENT_SUBSCRIBER_CAPACITY: usize = 4096;

#[derive(Clone, Debug)]
pub(crate) enum RendererWake {
    Events(u64, Vec<(FrameId, RendererEvent)>),
    WaiterSettled(u64, renderer::RemoteValue),
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-screencastFrame
    ScreencastFrame(renderer::ScreencastFrame),
}

impl RendererWake {
    fn is_diagnostic(&self) -> bool {
        matches!(self, Self::Events(_, events) if events.iter().all(|(_, event)| event.is_diagnostic()))
    }
}

// https://w3c.github.io/ServiceWorker/#service-worker-lifetime — a service worker's lifetime is independent of any client, so its renderer assignment serves an origin, not a tab.
#[derive(Clone, Debug)]
pub(crate) enum AssignmentClient {
    // https://html.spec.whatwg.org/multipage/browsers.html#browsing-context
    Tab(TabId),
    // https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm
    ServiceWorker { space: net::AddressSpace },
}

impl AssignmentClient {
    #[must_use]
    pub(crate) fn tab(&self) -> Option<TabId> {
        match self {
            Self::Tab(tab) => Some(*tab),
            Self::ServiceWorker { .. } => None,
        }
    }

    // https://wicg.github.io/private-network-access/#integration-with-fetch
    #[must_use]
    pub(crate) fn address_space(
        &self,
        tabs: &crate::browser::TabRegistry,
        initiator: &url::Origin,
    ) -> net::AddressSpace {
        match self {
            Self::Tab(tab) => tabs.address_space_for(*tab, initiator),
            Self::ServiceWorker { space, .. } => *space,
        }
    }
}

pub(crate) struct Assignment {
    id: RendererAssignmentId,
    process: Arc<RendererHandle>,
    registry: Arc<AssignmentRegistry>,
    client: AssignmentClient,
    pub(crate) site: Site,
    pub(crate) network: TabNetworkHandle,
    pub(crate) partition: PartitionServices,
    // https://websockets.spec.whatwg.org/#concept-websocket-connection — the assignment owns its sockets, so releasing it drops every command sender and ends the drivers.
    pub(crate) websockets: Arc<crate::websocket::WebSocketRegistry>,
    subscribers: SyncMutex<Vec<mpsc::Sender<RendererWake>>>,
    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts — a web document that hosts a content script listens for that extension's events, one subscription per hosted extension.
    extension_events:
        SyncMutex<BTreeMap<ExtensionId, crate::extension::ExtensionEventSubscription>>,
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
    pub(crate) fn renderer(&self) -> RendererId {
        self.process.id
    }

    #[must_use]
    pub(crate) fn tab(&self) -> Option<TabId> {
        self.client.tab()
    }

    #[must_use]
    pub(crate) fn hosted_by(&self, renderer: crate::manager::RendererId) -> bool {
        self.process.id == renderer
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-client-concept
    #[must_use]
    pub(crate) fn authorize_origin(
        &self,
        tabs: &crate::browser::TabRegistry,
        claim: &renderer::SerializedOrigin,
    ) -> Option<url::Origin> {
        match self.client.tab() {
            Some(tab) => tabs.authorize_origin(tab, &self.site, claim),
            None => self.site.authorize_origin(claim),
        }
    }

    // https://fetch.spec.whatwg.org/#determine-the-network-partition-key — the site of the top-level origin, which the sandbox makes opaque although the process is locked to the URL of the document
    #[must_use]
    pub(crate) fn partition_key(&self, tabs: &crate::browser::TabRegistry) -> Option<String> {
        let sandboxed = self
            .client
            .tab()
            .is_some_and(|tab| tabs.main_origin_is_sandboxed(tab));
        if sandboxed {
            return None;
        }
        self.site.as_partition_key()
    }

    #[must_use]
    pub(crate) fn allows_url(&self, tabs: &crate::browser::TabRegistry, url: &url::Url) -> bool {
        match self.client.tab() {
            Some(tab) => tabs.allows_url(tab, &self.site, url),
            None => self.site.allows_url(url),
        }
    }

    #[must_use]
    pub(crate) fn allows_message_origin(
        &self,
        tabs: &crate::browser::TabRegistry,
        claim: &renderer::SerializedOrigin,
    ) -> bool {
        match self.client.tab() {
            Some(tab) => tabs.allows_message_origin(tab, &self.site, claim),
            None => self.site.allows_message_origin(claim),
        }
    }

    #[must_use]
    pub(crate) fn storage_key(
        &self,
        tabs: &crate::browser::TabRegistry,
        claim: &renderer::SerializedOrigin,
    ) -> Option<renderer::StorageKey> {
        renderer::StorageKey::from_origin(&self.authorize_origin(tabs, claim)?)
    }

    #[must_use]
    pub(crate) fn address_space(
        &self,
        tabs: &crate::browser::TabRegistry,
        initiator: &url::Origin,
    ) -> net::AddressSpace {
        self.client.address_space(tabs, initiator)
    }

    // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks
    pub(crate) fn refresh_grants(&self, tabs: &crate::browser::TabRegistry) {
        let sites = if let Some(tab) = self.client.tab() {
            tabs.granted_sites(tab, &self.site)
        } else {
            let mut sites = HashSet::new();
            if matches!(self.site, Site::Tuple(_) | Site::Extension(_)) {
                sites.insert(self.site.clone());
            }
            sites
        };
        let key = match self.client.tab() {
            Some(tab) => GrantKey::Tab(tab),
            None => GrantKey::Assignment(self.id),
        };
        self.registry
            .grants
            .lock()
            .updated(self.process.id, key, sites);
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts — a document that hosts a content script listens for that extension's events.
    pub(crate) fn subscribe_content_script(&self, extension: ExtensionId) {
        let mut events = self.extension_events.lock();
        if events.contains_key(&extension) {
            return;
        }
        let process = Arc::clone(&self.process);
        let id = self.id;
        let tab = self.tab();
        let subscription = self.partition.extensions.hub().subscribe(
            extension,
            id,
            crate::extension::ExtensionListenerKind::ContentScript { tab },
            Box::new(move |event, frame| {
                process.notify_reliable(HostNotice::ExtensionEvent {
                    extension,
                    target: id,
                    frame,
                    event: event.clone(),
                })
            }),
        );
        events.insert(extension, subscription);
    }

    pub(crate) async fn request<R: RendererRequest>(
        &self,
        request: R,
    ) -> Result<R::Reply, TabError> {
        self.process.request(self.id, request).await
    }

    pub(crate) async fn request_bytes(
        &self,
        request: command::Screenshot,
    ) -> Result<Vec<u8>, TabError> {
        self.process.request_bytes(self.id, request).await
    }

    pub(crate) async fn request_rgba(
        &self,
        request: command::Render,
    ) -> Result<crate::wire::RgbaFrame, TabError> {
        self.process.request_rgba(self.id, request).await
    }

    pub(crate) async fn request_rgba_delta(
        &self,
        request: command::RenderDelta,
    ) -> Result<renderer::FrameDelta, TabError> {
        self.process.request_rgba_delta(self.id, request).await
    }

    pub(crate) async fn mount(
        &self,
        frame: FrameId,
        generation: u64,
        mount: Mount,
    ) -> Result<(), TabError> {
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
        self.subscribers.lock().push(tx);
        rx
    }

    pub(crate) fn publish_events(
        &self,
        generation: u64,
        events: Vec<(FrameId, RendererEvent)>,
    ) -> bool {
        self.publish(&RendererWake::Events(generation, events))
    }

    pub(crate) fn publish_waiter_settled(&self, id: u64, value: renderer::RemoteValue) -> bool {
        self.publish(&RendererWake::WaiterSettled(id, value))
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-screencastFrame
    pub(crate) fn publish_screencast_frame(&self, frame: renderer::ScreencastFrame) -> bool {
        self.publish(&RendererWake::ScreencastFrame(frame))
    }

    pub(crate) fn close_subscribers(&self) {
        self.subscribers.lock().clear();
    }

    fn publish(&self, wake: &RendererWake) -> bool {
        let mut saturated = false;
        self.subscribers
            .lock()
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

impl Assignment {
    // https://url.spec.whatwg.org/#concept-url-blob-entry
    pub(crate) fn page_url(&self, url: url::Url) -> crate::actor::PageUrl {
        let blob = (url.scheme() == "blob")
            .then(|| self.partition.object_urls.resolve_navigation(url.as_str()))
            .flatten();
        crate::actor::PageUrl { url, blob }
    }
}

impl Drop for Assignment {
    fn drop(&mut self) {
        logging::debug!(
            target: "browser::assignment",
            "assignment released: tab={:?} id={:?}",
            self.client.tab(),
            self.id
        );
        self.registry.note_released(self.id);
        self.partition.extensions.release_assignment(self.id);
        self.network.release_streams(self.id);
        self.partition.object_urls.unload_owner(self.id);
        self.registry.live.lock().remove(&self.id);
        let key = match self.client.tab() {
            Some(tab) => GrantKey::Tab(tab),
            None => GrantKey::Assignment(self.id),
        };
        self.registry.grants.lock().released(self.process.id, key);
        self.process.try_notify_release(self.id);
        self.process.assignments.fetch_sub(1, Ordering::Relaxed);
        // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/renderer_host/render_process_host_impl.cc — the last tab lets go of the process now; its slot starts leaving the budget before the teardown finishes, and a waiting page may take it as soon as it is freed.
        if self.process.assignments.load(Ordering::Relaxed) == 0 {
            self.process.slot.begin_teardown();
        }
        let _ = self.registry.releases.send(Arc::clone(&self.process));
    }
}

pub(crate) struct AssignmentRegistry {
    live: SyncMutex<HashMap<RendererAssignmentId, Weak<Assignment>>>,
    grants: SyncMutex<RendererGrants>,
    next: AtomicU64,
    max_released: AtomicU64,
    releases: mpsc::UnboundedSender<Arc<RendererHandle>>,
}

// https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum GrantKey {
    Tab(TabId),
    // https://w3c.github.io/ServiceWorker/#service-worker-lifetime — a client-less assignment holds no tab, so its grant is kept per assignment.
    Assignment(RendererAssignmentId),
}

#[derive(Default)]
struct RendererGrants {
    renderers: HashMap<RendererId, HashMap<GrantKey, (usize, HashSet<Site>)>>,
}

impl RendererGrants {
    fn inserted(&mut self, renderer: RendererId, key: GrantKey, sites: HashSet<Site>) {
        let grants = self.renderers.entry(renderer).or_default();
        match grants.get_mut(&key) {
            Some((count, current)) => {
                *count += 1;
                *current = sites;
            }
            None => {
                grants.insert(key, (1, sites));
            }
        }
    }

    fn updated(&mut self, renderer: RendererId, key: GrantKey, sites: HashSet<Site>) {
        let grants = self.renderers.entry(renderer).or_default();
        match grants.get_mut(&key) {
            Some((_, current)) => *current = sites,
            None => {
                grants.insert(key, (1, sites));
            }
        }
    }

    fn released(&mut self, renderer: RendererId, key: GrantKey) {
        let Some(grants) = self.renderers.get_mut(&renderer) else {
            return;
        };
        if let Some((count, _)) = grants.get_mut(&key) {
            *count -= 1;
            if *count == 0 {
                grants.remove(&key);
            }
        }
        if grants.is_empty() {
            self.renderers.remove(&renderer);
        }
    }

    fn hosts(&self, renderer: RendererId, origin: &url::Origin) -> bool {
        let Some(site) = Site::for_origin(origin) else {
            return false;
        };
        self.renderers
            .get(&renderer)
            .is_some_and(|grants| grants.values().any(|(_, sites)| sites.contains(&site)))
    }
}

impl AssignmentRegistry {
    pub(crate) fn new(releases: mpsc::UnboundedSender<Arc<RendererHandle>>) -> Self {
        Self {
            live: SyncMutex::new(HashMap::new()),
            grants: SyncMutex::new(RendererGrants::default()),
            next: AtomicU64::new(1),
            max_released: AtomicU64::new(0),
            releases,
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/renderer_host/render_process_host_impl.cc — a closed tab's renderer is already on its way out, even though its task keeps the assignment until shutdown finishes. A page that needs the budget must wait for that teardown rather than fail, and only the tab's last assignment releases the process.
    pub(crate) fn begin_tab_teardown(&self, tab: TabId) {
        let closing: Vec<Arc<Assignment>> = self
            .live
            .lock()
            .values()
            .filter_map(Weak::upgrade)
            .filter(|assignment| assignment.client.tab() == Some(tab))
            .collect();
        for assignment in closing {
            if assignment.process.assignments.load(Ordering::Relaxed) == 1 {
                assignment.process.slot.begin_teardown();
            }
        }
    }

    pub(crate) fn reserve(
        self: &Arc<Self>,
        process: Arc<RendererHandle>,
        client: AssignmentClient,
        site: Site,
        network: TabNetworkHandle,
        partition: PartitionServices,
    ) -> Arc<Assignment> {
        let id = RendererAssignmentId::new(self.next.fetch_add(1, Ordering::Relaxed));
        let extension_events = SyncMutex::new(BTreeMap::new());
        match site {
            // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — a worker is a task queue, not a context hub subscriber, so the browser hands its events to the broker.
            Site::Extension(extension)
                if !matches!(&client, AssignmentClient::ServiceWorker { .. }) =>
            {
                // https://developer.chrome.com/docs/extensions/reference/api — each extension context listens for itself, so a broadcast counts contexts, not renderers.
                let process = Arc::clone(&process);
                extension_events.lock().insert(
                    extension,
                    partition.extensions.hub().subscribe(
                        extension,
                        id,
                        crate::extension::ExtensionListenerKind::ExtensionContext,
                        Box::new(move |event, frame| {
                            process.notify_reliable(HostNotice::ExtensionEvent {
                                extension,
                                target: id,
                                frame,
                                event: event.clone(),
                            })
                        }),
                    ),
                );
            }
            Site::Extension(_) | Site::Tuple(_) | Site::Opaque(_) => {}
        }
        let assignment = Arc::new(Assignment {
            id,
            process,
            registry: Arc::clone(self),
            client,
            site: site.clone(),
            network,
            partition,
            websockets: Arc::new(crate::websocket::WebSocketRegistry::default()),
            subscribers: SyncMutex::new(Vec::new()),
            extension_events,
        });
        self.live.lock().insert(id, Arc::downgrade(&assignment));
        let mut sites = HashSet::new();
        if !matches!(site, Site::Opaque(_)) {
            sites.insert(site);
        }
        let key = match assignment.tab() {
            Some(tab) => GrantKey::Tab(tab),
            None => GrantKey::Assignment(id),
        };
        self.grants
            .lock()
            .inserted(assignment.process.id, key, sites);
        assignment
            .process
            .assignments
            .fetch_add(1, Ordering::Relaxed);
        assignment
    }

    pub(crate) fn resolve(&self, id: RendererAssignmentId) -> Option<Arc<Assignment>> {
        let mut live = self.live.lock();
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
        self.grants.lock().hosts(renderer, origin)
    }

    pub(crate) fn assignments_for_site(&self, site: &Site) -> Vec<Arc<Assignment>> {
        self.live
            .lock()
            .values()
            .filter_map(Weak::upgrade)
            .filter(|assignment| assignment.site == *site)
            .collect()
    }

    #[must_use]
    pub(crate) fn live_assignment(&self, id: RendererAssignmentId) -> Option<Arc<Assignment>> {
        self.live.lock().get(&id).and_then(Weak::upgrade)
    }

    pub(crate) fn close_renderer(&self, renderer: crate::manager::RendererId) {
        let assignments: Vec<Arc<Assignment>> = self
            .live
            .lock()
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
    use super::{GrantKey, RendererGrants};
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
            GrantKey::Tab(tab),
            HashSet::from([site("https://main.example/")]),
        );
        assert!(grants.hosts(renderer, &origin("https://cdn.main.example/x")));
        assert!(!grants.hosts(renderer, &origin("https://bank.example/")));
        assert!(!grants.hosts(RendererId(2), &origin("https://main.example/")));

        grants.updated(
            renderer,
            GrantKey::Tab(tab),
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
        grants.inserted(renderer, GrantKey::Tab(tab), sites.clone());
        grants.inserted(renderer, GrantKey::Tab(tab), sites);
        grants.released(renderer, GrantKey::Tab(tab));
        assert!(
            grants.hosts(renderer, &origin("https://main.example/")),
            "a replaced assignment still holds the tab"
        );
        grants.released(renderer, GrantKey::Tab(tab));
        assert!(!grants.hosts(renderer, &origin("https://main.example/")));
    }
}
