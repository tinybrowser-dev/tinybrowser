// https://w3c.github.io/ServiceWorker/

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use ::extensions::{ExtensionApiEvent, ExtensionId};
use renderer::{RemoteValue, ScriptSource, TabError};
use service_workers::{
    ClientId, ClientInfo, JobError, JobId, RegisterError, RegisterInput, RegisterOutcome,
    RegisteredClient, RegistrationSnapshot, Registry, ServiceWorkerClient, ServiceWorkerEvent,
    StorageKey, UpdateViaCache, WorkerType,
};
use url::Url;

use tokio::sync::oneshot;

use crate::assignment::{Assignment, RendererWake};
use crate::manager::RendererId;
use crate::site::Site;
use crate::wire::RendererAssignmentId;

// https://developer.chrome.com/docs/extensions/develop/concepts/service-workers/lifecycle — Chrome terminates an extension worker after 30 seconds without an event or extension API call
pub(crate) const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(30);

// https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm — the browser picks the process a worker runs in, exactly as a navigation picks one for its site.
pub(crate) trait RendererHosts: Send + Sync {
    fn assign(
        &self,
        script_url: Url,
        space: net::AddressSpace,
    ) -> Pin<Box<dyn Future<Output = io::Result<Arc<Assignment>>> + Send>>;
}

// https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm — a worker is hosted by a renderer the browser chooses, never by a client's renderer.
pub(crate) struct BrowserRendererHosts {
    browser: std::sync::Weak<crate::context::BrowserContext>,
    renderers: std::sync::Weak<crate::manager::RendererProcessManager>,
    user_context: crate::context::UserContextId,
}

impl BrowserRendererHosts {
    pub(crate) fn new(
        browser: std::sync::Weak<crate::context::BrowserContext>,
        renderers: std::sync::Weak<crate::manager::RendererProcessManager>,
        user_context: crate::context::UserContextId,
    ) -> Self {
        Self {
            browser,
            renderers,
            user_context,
        }
    }
}

impl RendererHosts for BrowserRendererHosts {
    fn assign(
        &self,
        script_url: Url,
        space: net::AddressSpace,
    ) -> Pin<Box<dyn Future<Output = io::Result<Arc<Assignment>>> + Send>> {
        let browser = self.browser.clone();
        let renderers = self.renderers.clone();
        let user_context = self.user_context.clone();
        Box::pin(async move {
            let Some(site) = Site::for_url(&script_url) else {
                return Err(io::Error::other("the worker origin has no site"));
            };
            let browser = browser
                .upgrade()
                .ok_or_else(|| io::Error::other("browser is closed"))?;
            let renderers = renderers
                .upgrade()
                .ok_or_else(|| io::Error::other("renderer manager is stopped"))?;
            let (network, partition) = browser
                .service_worker_partition(&user_context)
                .ok_or_else(|| io::Error::other("user context is closed"))?;
            renderers
                .acquire(
                    crate::assignment::AssignmentClient::ServiceWorker { space },
                    user_context,
                    site,
                    // https://w3c.github.io/ServiceWorker/#service-worker-lifetime — a worker assignment holds no browsing context group.
                    crate::manager::RendererGroup::ServiceWorker,
                    network,
                    partition,
                )
                .await
        })
    }
}

// https://w3c.github.io/ServiceWorker/#service-worker-registration-lifetime — a renderer link is the delivery path for the workers and documents it hosts.
pub(crate) trait ServiceWorkerPort: Send + Sync {
    fn worker_event(
        &self,
        assignment: RendererAssignmentId,
        frame: Option<renderer::FrameId>,
        event: ServiceWorkerEvent,
    ) -> bool;

    // https://developer.chrome.com/docs/extensions/reference/api — an extension event reaches the worker global exactly as it reaches an extension page.
    fn extension_event(
        &self,
        assignment: RendererAssignmentId,
        extension: ExtensionId,
        event: ExtensionApiEvent,
    ) -> bool;

    // https://w3c.github.io/ServiceWorker/#update-worker-state-algorithm — a registration change reaches every document of its storage key.
    fn registration_event(&self, event: ServiceWorkerEvent) -> bool;

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — an inspector evaluates in the running worker through the renderer that hosts it
    fn execute_script(
        &self,
        assignment: RendererAssignmentId,
        worker: u64,
        source: ScriptSource,
        timeout: Option<Duration>,
    ) -> Pin<Box<dyn Future<Output = Result<RemoteValue, TabError>> + Send>>;

    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate — an awaited promise in a worker settles in that worker's own event loop
    fn wait_for_js(
        &self,
        assignment: RendererAssignmentId,
        frame: renderer::FrameId,
        id: u64,
        source: ScriptSource,
    ) -> Pin<Box<dyn Future<Output = Result<(), TabError>> + Send>>;

    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — report pending network/timer work in a service worker renderer so paused-clock hosts observe and pump it.
    fn schedule_state(
        &self,
        assignment: RendererAssignmentId,
    ) -> Pin<Box<dyn Future<Output = Result<renderer::ScheduleState, TabError>> + Send>>;

    // https://tc39.es/ecma262/#sec-math.random
    fn reseed_random(
        &self,
        assignment: RendererAssignmentId,
        seed: u64,
    ) -> Pin<Box<dyn Future<Output = Result<(), TabError>> + Send>>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ClientRef {
    pub(crate) renderer: RendererId,
    pub(crate) assignment: RendererAssignmentId,
    pub(crate) frame: renderer::FrameId,
    // https://wicg.github.io/private-network-access/#integration-with-service-workers — a worker script fetched for a same-origin client inherits that client's address space.
    pub(crate) space: net::AddressSpace,
}

#[derive(Clone, Debug)]
pub(crate) struct ExtensionWorkerTarget {
    pub(crate) worker: u64,
    pub(crate) extension: ExtensionId,
    pub(crate) script_url: String,
    pub(crate) scope: String,
}

// https://w3c.github.io/ServiceWorker/#service-worker-client-concept — what a new client is: its kind, and the visibility and focus its creating realm reported.
pub(crate) struct ClientShape<'a> {
    pub(crate) frame_type: &'a str,
    pub(crate) client_type: &'a str,
    pub(crate) visibility_state: Option<String>,
    pub(crate) focused: Option<bool>,
}

struct ClientEntry {
    reference: ClientRef,
    url: String,
    storage: Option<StorageKey>,
    // https://w3c.github.io/ServiceWorker/#service-worker-client-concept — a client's controller is fixed when the client is created, and changes only by claim.
    controller: Option<u64>,
    scope: Option<String>,
    frame_type: String,
    client_type: String,
    visibility_state: Option<String>,
    focused: Option<bool>,
    seq: u64,
}

struct Host {
    assignment: Arc<Assignment>,
}

struct PendingStart {
    worker: u64,
    script_url: Url,
    scope: String,
    worker_type: WorkerType,
    space: net::AddressSpace,
}

type SnapshotResult = Result<RegistrationSnapshot, JobError>;

enum JobOutcome {
    Resolved(RegistrationSnapshot),
    Rejected(JobError),
    Unregistered(bool),
}

struct PendingMessage {
    client: ClientId,
    data: String,
    ports: Vec<String>,
}

#[derive(Clone, Copy)]
enum PortRoute {
    Client {
        reference: ClientRef,
        endpoint: Option<u64>,
    },
    WorkerClient {
        worker_renderer: RendererId,
        worker_assignment: RendererAssignmentId,
        worker_endpoint: Option<u64>,
        client: ClientRef,
    },
}

#[derive(Default)]
struct State {
    registry: Registry,
    jobs: HashMap<u64, ClientRef>,
    job_workers: HashMap<u64, u64>,
    hosts: HashMap<u64, Host>,
    pending_terminate: HashSet<u64>,
    starting: VecDeque<PendingStart>,
    starting_ids: HashSet<u64>,
    held: HashMap<u64, VecDeque<ServiceWorkerEvent>>,
    pending: HashMap<u64, Vec<PendingMessage>>,
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — a queued extension event waits for the assignment, then reaches the worker through the same typed notice an extension page uses.
    pending_extension: HashMap<u64, VecDeque<ExtensionApiEvent>>,
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — tasks sent to the renderer but not yet reported as dispatched keep the worker alive, because the idle timer must not race its own delivery
    inflight_extension: HashMap<u64, usize>,
    clients: HashMap<ClientId, ClientEntry>,
    client_refs: HashMap<(u64, u64, u64), ClientId>,
    port_tokens: HashMap<String, PortRoute>,
    next_port: u64,
    idle: HashMap<u64, Arc<AtomicU64>>,
    spaces: HashMap<u64, net::AddressSpace>,
    ports: HashMap<RendererId, Arc<dyn ServiceWorkerPort>>,
    waiters: HashMap<u64, oneshot::Sender<SnapshotResult>>,
    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate — a pending worker wait ends when the worker stops
    js_waiters: HashMap<u64, Vec<(u64, oneshot::Sender<()>)>>,
    job_storage: HashMap<u64, StorageKey>,
    activation: HashMap<(StorageKey, String), Vec<oneshot::Sender<SnapshotResult>>>,
    next_client: u64,
    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/service_worker/service_worker_context_wrapper.cc — a shut-down partition never starts another worker, even from a start or a registration that was already in flight.
    closed: bool,
}

impl State {
    fn deliver_to(
        &mut self,
        renderer: RendererId,
        assignment: RendererAssignmentId,
        frame: Option<renderer::FrameId>,
        event: ServiceWorkerEvent,
    ) {
        let Some(port) = self.ports.get(&renderer).cloned() else {
            logging::trace!(target: "browser::service_worker", "no port for {renderer:?}");
            return;
        };
        if !port.worker_event(assignment, frame, event) {
            // https://w3c.github.io/ServiceWorker/#service-worker-registration-lifetime — a renderer that cannot receive its workers' events owns no worker.
            self.ports.remove(&renderer);
        }
    }

    fn broadcast(&mut self, event: &ServiceWorkerEvent) {
        let ports: Vec<(RendererId, Arc<dyn ServiceWorkerPort>)> = self
            .ports
            .iter()
            .map(|(renderer, port)| (*renderer, Arc::clone(port)))
            .collect();
        let mut dead = Vec::new();
        for (renderer, port) in ports {
            if !port.registration_event(event.clone()) {
                dead.push(renderer);
            }
        }
        for renderer in dead {
            self.ports.remove(&renderer);
        }
    }

    // https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm
    fn deliver_worker(&mut self, worker: u64, event: ServiceWorkerEvent) {
        if let Some(host) = self.hosts.get(&worker) {
            let renderer = host.assignment.renderer();
            let assignment = host.assignment.id();
            self.deliver_to(renderer, assignment, None, event);
        } else {
            self.held.entry(worker).or_default().push_back(event);
        }
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-postmessage — a worker that terminated before it handled its messages starts again and receives them once its script loads.
    fn flush_pending(&mut self, worker: u64) {
        let Some(pending) = self.pending.remove(&worker) else {
            return;
        };
        for message in pending {
            let client = self.client_object(&message.client);
            self.deliver_worker(
                worker,
                ServiceWorkerEvent::Message {
                    worker,
                    data: message.data,
                    client,
                    ports: message.ports,
                },
            );
        }
    }

    fn flush_held(&mut self, worker: u64) {
        let Some(mut held) = self.held.remove(&worker) else {
            return;
        };
        while let Some(event) = held.pop_front() {
            self.deliver_worker(worker, event);
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — OnWorkerStart dispatches the queued tasks once the worker is ready
    fn flush_extension(&mut self, worker: u64) {
        let Some(mut pending) = self.pending_extension.remove(&worker) else {
            return;
        };
        let Some(host) = self.hosts.get(&worker) else {
            self.pending_extension.insert(worker, pending);
            return;
        };
        let renderer = host.assignment.renderer();
        let assignment = host.assignment.id();
        let Some(port) = self.ports.get(&renderer).cloned() else {
            self.pending_extension.insert(worker, pending);
            return;
        };
        let Some(extension) = self.worker_storage_key(worker).and_then(extension_of_key) else {
            return;
        };
        while let Some(event) = pending.pop_front() {
            if !port.extension_event(assignment, extension, event.clone()) {
                self.ports.remove(&renderer);
                pending.push_front(event);
                self.terminate(worker);
                self.pending_extension.insert(worker, pending);
                self.start_active_worker(&extension_storage_key(extension), worker);
                return;
            }
            *self.inflight_extension.entry(worker).or_default() += 1;
        }
    }

    fn worker_for_assignment(
        &self,
        storage_key: &StorageKey,
        assignment: RendererAssignmentId,
    ) -> Option<u64> {
        self.hosts.iter().find_map(|(worker, host)| {
            (host.assignment.id() == assignment
                && self.worker_storage_key(*worker) == Some(storage_key))
            .then_some(*worker)
        })
    }

    fn active_worker(&self, storage_key: &StorageKey) -> Option<u64> {
        self.registry
            .registrations(storage_key)
            .into_iter()
            .find_map(|registration| registration.active.map(|worker| worker.id))
    }

    // https://w3c.github.io/ServiceWorker/#update-algorithm — step 8 — the registry records the worker only when the renderer reports the script loaded, and the top-level script runs before that, so a browser-owned registration also names its storage key while its job is running
    fn worker_storage_key(&self, worker: u64) -> Option<&StorageKey> {
        self.registry.worker_storage_key(worker).or_else(|| {
            self.job_workers
                .iter()
                .find(|(_, local)| **local == worker)
                .and_then(|(job, _)| self.job_storage.get(job))
        })
    }

    fn client_object(&self, id: &ClientId) -> ServiceWorkerClient {
        ServiceWorkerClient {
            id: id.clone(),
            url: self
                .clients
                .get(id)
                .map_or_else(String::new, |entry| entry.url.clone()),
        }
    }

    fn client_key(reference: &ClientRef) -> (u64, u64, u64) {
        (
            reference.renderer.0,
            reference.assignment.get(),
            reference.frame.get(),
        )
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-client-concept — a navigation creates a new client for its settings object, replacing any client an earlier document of the same frame left behind.
    fn create_client(
        &mut self,
        reference: ClientRef,
        url: &str,
        storage: Option<&StorageKey>,
        shape: ClientShape<'_>,
    ) -> ClientId {
        let ClientShape {
            frame_type,
            client_type,
            visibility_state,
            focused,
        } = shape;
        if client_type == "window"
            && let Some(old) = self.client_refs.remove(&Self::client_key(&reference))
        {
            self.clients.remove(&old);
            self.reap_pending_terminations();
        }
        self.next_client = self.next_client.saturating_add(1);
        let id = ClientId::new(format!("service-worker-client-{}", self.next_client));
        if client_type == "window" {
            self.client_refs
                .insert(Self::client_key(&reference), id.clone());
        }
        let frame_type = if frame_type.is_empty() {
            if reference.frame == renderer::FrameId::MAIN {
                "top-level"
            } else {
                "nested"
            }
        } else {
            frame_type
        };
        let (controller, scope) = match storage {
            Some(key) => Url::parse(url)
                .ok()
                .and_then(|parsed| self.registry.matching(key, &parsed))
                .map_or((None, None), |snapshot| {
                    (
                        snapshot.active.as_ref().map(|worker| worker.id),
                        Some(snapshot.scope),
                    )
                }),
            None => (None, None),
        };
        self.clients.insert(
            id.clone(),
            ClientEntry {
                reference,
                url: url.to_owned(),
                storage: storage.cloned(),
                controller,
                scope,
                frame_type: frame_type.to_owned(),
                client_type: client_type.to_owned(),
                visibility_state,
                focused,
                seq: self.next_client,
            },
        );
        id
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-postmessage — the sending settings object is the client, so a second message from it reuses its client.
    fn client_for(
        &mut self,
        reference: ClientRef,
        url: &str,
        storage: Option<&StorageKey>,
    ) -> (ClientId, bool) {
        if let Some(id) = self.client_refs.get(&Self::client_key(&reference)).cloned()
            && self.clients.contains_key(&id)
        {
            if let Some(entry) = self.clients.get_mut(&id) {
                // https://w3c.github.io/ServiceWorker/#service-worker-client-concept — a client's URL is the URL it was created with; a same-document navigation does not rewrite it.
                if storage.is_some() {
                    entry.storage = storage.cloned();
                }
            }
            return (id, false);
        }
        (
            self.create_client(
                reference,
                url,
                storage,
                ClientShape {
                    frame_type: "",
                    client_type: "window",
                    visibility_state: None,
                    focused: None,
                },
            ),
            true,
        )
    }

    fn remove_client(&mut self, id: &ClientId) {
        self.clients.remove(id);
        self.client_refs.retain(|_, client| client != id);
        self.reap_pending_terminations();
    }

    fn has_controlled_client(&self, worker: u64) -> bool {
        self.clients
            .values()
            .any(|entry| entry.controller == Some(worker))
    }

    // https://w3c.github.io/ServiceWorker/#try-clear-registration
    fn reap_pending_terminations(&mut self) {
        let ready: Vec<u64> = self
            .pending_terminate
            .iter()
            .copied()
            .filter(|&worker| !self.has_controlled_client(worker))
            .collect();
        for worker in ready {
            self.pending_terminate.remove(&worker);
            self.terminate(worker);
        }
    }

    fn registered_client(&self, id: &ClientId) -> Option<RegisteredClient> {
        let entry = self.clients.get(id)?;
        let controller = entry
            .controller
            .and_then(|worker| self.registry.worker(worker));
        Some(RegisteredClient {
            info: ClientInfo {
                id: id.clone(),
                url: entry.url.clone(),
                client_type: entry.client_type.clone(),
                frame_type: entry.frame_type.clone(),
                visibility_state: entry.visibility_state.clone(),
                focused: entry.focused,
            },
            controller,
            scope: entry.scope.clone(),
        })
    }

    // https://w3c.github.io/ServiceWorker/#update-a-service-worker-registration-state — the registration a worker serves names its clients.
    fn registration_for_worker(&self, worker: u64) -> Option<(StorageKey, RegistrationSnapshot)> {
        let key = self.worker_storage_key(worker)?.clone();
        self.registry
            .registrations(&key)
            .into_iter()
            .find(|registration| {
                [
                    registration.installing.as_ref(),
                    registration.waiting.as_ref(),
                    registration.active.as_ref(),
                ]
                .into_iter()
                .flatten()
                .any(|snapshot| snapshot.id == worker)
            })
            .map(|registration| (key, registration))
    }

    // https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm — the worker stays in the registry until it terminates; a redundant one never starts again.
    fn wanted(&self, worker: u64) -> bool {
        self.registry
            .worker(worker)
            .is_some_and(|snapshot| snapshot.state != service_workers::WorkerState::Redundant)
    }

    // https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm — a stopped active worker starts again from the script and scope of its registration
    fn start_active_worker(&mut self, storage_key: &StorageKey, worker: u64) {
        let Some(registration) =
            self.registry
                .registrations(storage_key)
                .into_iter()
                .find(|registration| {
                    registration
                        .active
                        .as_ref()
                        .is_some_and(|active| active.id == worker)
                })
        else {
            return;
        };
        let Ok(script_url) = Url::parse(&registration.script_url) else {
            return;
        };
        let worker_type = registration
            .active
            .map_or(WorkerType::Classic, |active| active.worker_type);
        self.request_start(worker, script_url, registration.scope, worker_type, None);
    }

    fn request_start(
        &mut self,
        worker: u64,
        script_url: Url,
        scope: String,
        worker_type: WorkerType,
        space: Option<net::AddressSpace>,
    ) {
        if self.closed || self.hosts.contains_key(&worker) || !self.starting_ids.insert(worker) {
            return;
        }
        if Site::for_url(&script_url).is_none() {
            self.starting_ids.remove(&worker);
            self.script_unavailable(worker);
            return;
        }
        // https://wicg.github.io/private-network-access/#integration-with-service-workers — a restart keeps the address space the script fetch first learned.
        // https://url.spec.whatwg.org/#origin — `Url::origin` is opaque for a chrome-extension script URL, so the space comes from the origin the browser assigns the scheme
        let space = space
            .or_else(|| self.spaces.get(&worker).copied())
            .unwrap_or_else(|| {
                crate::site::address_space_for_origin(&web_origin::from_url(&script_url))
            });
        self.spaces.insert(worker, space);
        self.starting.push_back(PendingStart {
            worker,
            script_url,
            scope,
            worker_type,
            space,
        });
    }

    // https://w3c.github.io/ServiceWorker/#update-algorithm — step 8.2
    fn script_unavailable(&mut self, worker: u64) {
        self.starting_ids.remove(&worker);
        if let Some(job) = self
            .job_workers
            .iter()
            .find_map(|(job, local)| (*local == worker).then_some(*job))
        {
            self.registry.script_loaded(JobId::new(job), false);
        }
        self.held.remove(&worker);
        self.pending.remove(&worker);
    }

    fn drain(&mut self) {
        while let Some(action) = self.registry.next_action() {
            self.dispatch(action);
        }
    }

    fn dispatch(&mut self, action: service_workers::Action) {
        match action {
            service_workers::Action::FetchScript {
                job,
                worker,
                script_url,
                scope,
                worker_type,
                ..
            } => {
                self.job_workers.insert(job.get(), worker);
                let space = self.jobs.get(&job.get()).map(|client| client.space);
                self.request_start(worker, script_url, scope, worker_type, space);
            }
            service_workers::Action::Install {
                worker,
                registration,
            } => {
                self.deliver_worker(
                    worker,
                    ServiceWorkerEvent::Install {
                        worker,
                        registration,
                    },
                );
            }
            // https://w3c.github.io/ServiceWorker/#try-activate-algorithm — the waiting worker runs again if it terminated before its activation.
            service_workers::Action::Activate {
                worker,
                registration,
            } => {
                self.notify_activated_clients(worker, &registration.scope);
                if !self.registry.is_running(worker)
                    && let Ok(script_url) = Url::parse(&registration.script_url)
                {
                    let worker_type = registration
                        .active
                        .as_ref()
                        .map_or(WorkerType::Classic, |active| active.worker_type);
                    self.request_start(
                        worker,
                        script_url,
                        registration.scope.clone(),
                        worker_type,
                        None,
                    );
                }
                self.deliver_worker(
                    worker,
                    ServiceWorkerEvent::Activate {
                        worker,
                        registration,
                    },
                );
            }
            service_workers::Action::Terminate { worker } => {
                if self.has_controlled_client(worker) {
                    self.pending_terminate.insert(worker);
                } else {
                    self.terminate(worker);
                }
            }
            service_workers::Action::Changed {
                storage_key,
                registration,
            } => {
                if registration.active.is_some()
                    && let Some(waiters) = self
                        .activation
                        .remove(&(storage_key, registration.scope.clone()))
                {
                    for waiter in waiters {
                        let _sent = waiter.send(Ok(registration.clone()));
                    }
                }
                self.broadcast(&ServiceWorkerEvent::Changed { registration });
            }
            service_workers::Action::Gone { storage_key, scope } => {
                self.registration_gone(&storage_key, &scope);
            }
            service_workers::Action::Resolved { job, registration } => {
                self.finish_job(job.get(), JobOutcome::Resolved(registration));
            }
            service_workers::Action::Rejected { job, error } => {
                self.finish_job(job.get(), JobOutcome::Rejected(error));
            }
            service_workers::Action::Unregistered { job, removed } => {
                self.finish_job(job.get(), JobOutcome::Unregistered(removed));
            }
        }
    }

    // https://w3c.github.io/ServiceWorker/#activation-algorithm — step 6: clients controlled by the replaced active worker switch to the newly activating worker.
    fn notify_activated_clients(&mut self, worker: u64, scope: &str) {
        let Some((storage_key, _)) = self.registration_for_worker(worker) else {
            return;
        };
        let Some(snapshot) = self.registry.worker(worker) else {
            return;
        };
        let mut deliveries = Vec::new();
        for (id, entry) in &mut self.clients {
            if entry.storage.as_ref() == Some(&storage_key)
                && entry.scope.as_deref() == Some(scope)
                && entry.controller.is_some()
                && entry.controller != Some(worker)
            {
                entry.controller = Some(worker);
                deliveries.push((
                    entry.reference,
                    ServiceWorkerClient {
                        id: id.clone(),
                        url: entry.url.clone(),
                    },
                ));
            }
        }
        for (reference, client) in deliveries {
            self.deliver_to(
                reference.renderer,
                reference.assignment,
                Some(reference.frame),
                ServiceWorkerEvent::ControllerChanged {
                    client,
                    worker: Some(snapshot.clone()),
                },
            );
        }
    }

    // https://w3c.github.io/ServiceWorker/#clear-registration-algorithm — a registration that left the map never reaches an active worker, and its clients lose their controller.
    fn registration_gone(&mut self, storage_key: &StorageKey, scope: &str) {
        if let Some(waiters) = self
            .activation
            .remove(&(storage_key.clone(), scope.to_owned()))
        {
            for waiter in waiters {
                let _sent = waiter.send(Err(JobError::NotFound));
            }
        }
        let mut deliveries = Vec::new();
        for (id, entry) in &mut self.clients {
            if entry.storage.as_ref() == Some(storage_key)
                && entry.scope.as_deref() == Some(scope)
                && entry.controller.is_some()
            {
                entry.controller = None;
                entry.scope = None;
                deliveries.push((
                    entry.reference,
                    ServiceWorkerClient {
                        id: id.clone(),
                        url: entry.url.clone(),
                    },
                ));
            }
        }
        for (reference, client) in deliveries {
            self.deliver_to(
                reference.renderer,
                reference.assignment,
                Some(reference.frame),
                ServiceWorkerEvent::ControllerChanged {
                    client,
                    worker: None,
                },
            );
        }
        self.broadcast(&ServiceWorkerEvent::Gone {
            scope: scope.to_owned(),
        });
    }

    fn finish_job(&mut self, job: u64, outcome: JobOutcome) {
        self.job_workers.remove(&job);
        let Some(client) = self.jobs.remove(&job) else {
            self.finish_waiter(job, outcome);
            return;
        };
        let event = match outcome {
            JobOutcome::Resolved(registration) => {
                ServiceWorkerEvent::Resolved { job, registration }
            }
            JobOutcome::Rejected(error) => ServiceWorkerEvent::Rejected { job, error },
            JobOutcome::Unregistered(removed) => ServiceWorkerEvent::Unregistered { job, removed },
        };
        self.deliver_to(
            client.renderer,
            client.assignment,
            Some(client.frame),
            event,
        );
    }

    // https://w3c.github.io/ServiceWorker/#start-register-algorithm — a browser-owned registration resolves only once an active worker serves its scope.
    fn finish_waiter(&mut self, job: u64, outcome: JobOutcome) {
        let Some(waiter) = self.waiters.remove(&job) else {
            return;
        };
        match outcome {
            JobOutcome::Resolved(registration) if registration.active.is_some() => {
                let _sent = waiter.send(Ok(registration));
            }
            JobOutcome::Resolved(registration) => {
                if let Some(storage_key) = self.job_storage.remove(&job) {
                    self.activation
                        .entry((storage_key, registration.scope))
                        .or_default()
                        .push(waiter);
                }
            }
            JobOutcome::Rejected(error) => {
                self.job_storage.remove(&job);
                let _sent = waiter.send(Err(error));
            }
            JobOutcome::Unregistered(_) => {
                self.job_storage.remove(&job);
                let _sent = waiter.send(Err(JobError::NotFound));
            }
        }
    }

    // https://w3c.github.io/ServiceWorker/#terminate-service-worker-algorithm
    fn terminate(&mut self, worker: u64) {
        self.pending_terminate.remove(&worker);
        if let Some(host) = self.hosts.remove(&worker) {
            let renderer = host.assignment.renderer();
            let assignment = host.assignment.id();
            self.deliver_to(
                renderer,
                assignment,
                None,
                ServiceWorkerEvent::Terminate { worker },
            );
        }
        if let Some(waiters) = self.js_waiters.remove(&worker) {
            for (_, waiter) in waiters {
                let _ = waiter.send(());
            }
        }
        self.registry.worker_stopped(worker);
        self.held.remove(&worker);
        self.pending.remove(&worker);
        self.pending_extension.remove(&worker);
        self.inflight_extension.remove(&worker);
        self.idle.remove(&worker);
        self.starting_ids.remove(&worker);
        self.job_workers.retain(|_, local| *local != worker);
    }

    fn take_starts(&mut self) -> Vec<PendingStart> {
        self.starting.drain(..).collect()
    }
}

pub(crate) struct ServiceWorkerBroker {
    state: Mutex<State>,
    hosts: std::sync::OnceLock<Arc<dyn RendererHosts>>,
    spawner: Option<rt::Spawner>,
    idle_timeout: Duration,
    next_waiter: AtomicU64,
}

impl Default for ServiceWorkerBroker {
    fn default() -> Self {
        Self::new()
    }
}

impl ServiceWorkerBroker {
    #[must_use]
    pub(crate) fn new() -> Self {
        Self::with_idle_timeout(DEFAULT_IDLE_TIMEOUT)
    }

    #[must_use]
    pub(crate) fn with_idle_timeout(idle_timeout: Duration) -> Self {
        Self {
            state: Mutex::new(State::default()),
            hosts: std::sync::OnceLock::new(),
            spawner: rt::Spawner::capture(),
            idle_timeout,
            next_waiter: AtomicU64::new(1),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm
    pub(crate) fn attach_hosts(&self, hosts: Arc<dyn RendererHosts>) {
        let _previous = self.hosts.set(hosts);
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-registration-lifetime — a renderer link is the delivery path for its workers, and attaching it flushes the events queued while it was gone.
    pub(crate) fn attach(self: &Arc<Self>, renderer: RendererId, port: Arc<dyn ServiceWorkerPort>) {
        self.enter(|state| {
            state.ports.insert(renderer, port);
            let workers: Vec<u64> = state
                .hosts
                .iter()
                .filter(|(_, host)| host.assignment.renderer() == renderer)
                .map(|(worker, _)| *worker)
                .collect();
            for worker in workers {
                state.flush_extension(worker);
            }
        });
    }

    pub(crate) fn detach(&self, renderer: RendererId) {
        let mut state = self.lock();
        state.ports.remove(&renderer);
        state
            .clients
            .retain(|_, entry| entry.reference.renderer != renderer);
        let live: HashSet<ClientId> = state.clients.keys().cloned().collect();
        state.client_refs.retain(|_, id| live.contains(id));
        state.port_tokens.retain(|_, route| match route {
            PortRoute::Client { reference, .. } => reference.renderer != renderer,
            PortRoute::WorkerClient {
                worker_renderer,
                client,
                ..
            } => *worker_renderer != renderer && client.renderer != renderer,
        });
        state.jobs.retain(|_, client| client.renderer != renderer);
        let workers: Vec<u64> = state
            .hosts
            .iter()
            .filter(|(_, host)| host.assignment.renderer() == renderer)
            .map(|(worker, _)| *worker)
            .collect();
        for worker in workers {
            state.terminate(worker);
        }
        state.waiters.retain(|_, waiter| !waiter.is_closed());
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/service_worker/service_worker_context_wrapper.cc — a partition that goes away stops its workers first. Each running worker's host holds a renderer assignment, and that assignment holds the partition, so dropping the last `Arc` alone would leave the whole cycle (and the renderer process slot) alive forever.
    pub(crate) fn shutdown(&self) {
        let mut state = self.lock();
        if state.closed {
            return;
        }
        state.closed = true;
        let workers: Vec<u64> = state.hosts.keys().copied().collect();
        for worker in workers {
            state.terminate(worker);
        }
        state.starting.clear();
        state.starting_ids.clear();
        state.held.clear();
        state.pending.clear();
        state.pending_extension.clear();
        state.inflight_extension.clear();
        state.ports.clear();
        state.clients.clear();
        state.pending_terminate.clear();
        state.client_refs.clear();
        state.port_tokens.clear();
        state.jobs.clear();
        state.job_workers.clear();
        state.idle.clear();
        state.spaces.clear();
        state.job_storage.clear();
        state.activation.clear();
        state.waiters.clear();
        state.js_waiters.clear();
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — ActivateExtension registers the manifest's script at the extension scope
    pub(crate) async fn register_extension_worker(
        self: &Arc<Self>,
        extension: ExtensionId,
        script_url: Url,
        scope: Url,
        worker_type: WorkerType,
    ) -> Result<RegistrationSnapshot, JobError> {
        let key = extension_storage_key(extension);
        // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — an extension owns its whole origin, so its worker's scope may sit above the script's directory
        let service_worker_allowed =
            Url::parse(&crate::extension::extension_url(extension, "/")).ok();
        self.register_clientless(
            &key,
            RegisterInput {
                script_url,
                scope: Some(scope),
                worker_type,
                update_via_cache: UpdateViaCache::Imports,
                service_worker_allowed,
            },
        )
        .await
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — a stored registration is verified on profile load, so the next event starts the worker without running install again
    pub(crate) fn restore_extension_worker(
        &self,
        extension: ExtensionId,
        script_url: Url,
        scope: Url,
        worker_type: WorkerType,
    ) {
        let key = extension_storage_key(extension);
        let mut state = self.lock();
        let _snapshot = state
            .registry
            .restore_active(&key, script_url, scope, worker_type);
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — DeactivateExtension unregisters the worker when its extension goes away
    pub(crate) fn unregister_extension_worker(self: &Arc<Self>, extension: ExtensionId) {
        let key = extension_storage_key(extension);
        self.enter(|state| {
            let scopes: Vec<String> = state
                .registry
                .registrations(&key)
                .into_iter()
                .map(|registration| registration.scope)
                .collect();
            for scope in scopes {
                if let Ok(scope) = Url::parse(&scope) {
                    let _job = state.registry.unregister(&key, &scope);
                }
            }
            let workers: Vec<u64> = state
                .hosts
                .keys()
                .copied()
                .filter(|worker| state.worker_storage_key(*worker) == Some(&key))
                .collect();
            for worker in workers {
                state.terminate(worker);
            }
        });
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — OnWorkerStart dispatches queued tasks; an event that arrives while the worker starts or stops waits for the next script load instead of being dropped
    pub(crate) fn dispatch_extension_event(
        self: &Arc<Self>,
        extension: ExtensionId,
        source: Option<RendererAssignmentId>,
        event: &ExtensionApiEvent,
        listens: bool,
    ) -> bool {
        // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/event_router.cc — only an event whose listener the last run registered may start a stopped worker
        if !listens {
            return false;
        }
        let key = extension_storage_key(extension);
        let mut accepted = false;
        self.enter(|state| {
            let Some(worker) = state.active_worker(&key) else {
                return;
            };
            if !state.wanted(worker) {
                return;
            }
            if state
                .hosts
                .get(&worker)
                .is_some_and(|host| Some(host.assignment.id()) == source)
            {
                accepted = true;
                return;
            }
            if state.registry.is_running(worker) {
                let Some(host) = state.hosts.get(&worker) else {
                    return;
                };
                let renderer = host.assignment.renderer();
                let assignment = host.assignment.id();
                let Some(port) = state.ports.get(&renderer).cloned() else {
                    state
                        .pending_extension
                        .entry(worker)
                        .or_default()
                        .push_back(event.clone());
                    accepted = true;
                    return;
                };
                if port.extension_event(assignment, extension, event.clone()) {
                    *state.inflight_extension.entry(worker).or_default() += 1;
                    accepted = true;
                    // https://developer.chrome.com/docs/extensions/develop/concepts/service-workers/lifecycle — an event extends the worker's life like an API call
                    Self::touch(self, state, worker);
                } else {
                    state.ports.remove(&renderer);
                    state
                        .pending_extension
                        .entry(worker)
                        .or_default()
                        .push_back(event.clone());
                    let pending = state.pending_extension.remove(&worker);
                    state.terminate(worker);
                    if let Some(pending) = pending
                        && !pending.is_empty()
                    {
                        state.pending_extension.insert(worker, pending);
                    }
                    state.start_active_worker(&key, worker);
                    accepted = true;
                }
                return;
            }
            state
                .pending_extension
                .entry(worker)
                .or_default()
                .push_back(event.clone());
            state.start_active_worker(&key, worker);
            accepted = true;
        });
        accepted
    }

    // https://developer.chrome.com/docs/extensions/reference/api — an API reply settles the worker context that awaited it, even though that context sent the call.
    pub(crate) fn dispatch_extension_reply(
        self: &Arc<Self>,
        extension: ExtensionId,
        assignment: RendererAssignmentId,
        event: &ExtensionApiEvent,
    ) -> bool {
        let key = extension_storage_key(extension);
        let mut accepted = false;
        self.enter(|state| {
            // https://w3c.github.io/ServiceWorker/#update-algorithm — step 8 — a worker's top-level script runs before the registry records the worker, so a reply it is waiting for joins the queue that start flushes.
            let Some(worker) = state
                .active_worker(&key)
                .or_else(|| state.worker_for_assignment(&key, assignment))
            else {
                return;
            };
            let Some(host) = state.hosts.get(&worker) else {
                return;
            };
            if host.assignment.id() != assignment {
                return;
            }
            let renderer = host.assignment.renderer();
            let port = state
                .registry
                .is_running(worker)
                .then(|| state.ports.get(&renderer).cloned())
                .flatten();
            let Some(port) = port else {
                state
                    .pending_extension
                    .entry(worker)
                    .or_default()
                    .push_back(event.clone());
                accepted = true;
                Self::touch(self, state, worker);
                return;
            };
            if port.extension_event(assignment, extension, event.clone()) {
                *state.inflight_extension.entry(worker).or_default() += 1;
                accepted = true;
                Self::touch(self, state, worker);
            } else {
                state.ports.remove(&renderer);
                state
                    .pending_extension
                    .entry(worker)
                    .or_default()
                    .push_back(event.clone());
                let pending = state.pending_extension.remove(&worker);
                state.terminate(worker);
                if let Some(pending) = pending
                    && !pending.is_empty()
                {
                    state.pending_extension.insert(worker, pending);
                }
                state.start_active_worker(&key, worker);
                accepted = true;
            }
        });
        accepted
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/service-workers/lifecycle — at profile start only an extension whose last run registered onStartup starts its worker
    pub(crate) fn wake_extension_worker(self: &Arc<Self>, extension: ExtensionId) -> bool {
        let key = extension_storage_key(extension);
        let mut woke = false;
        self.enter(|state| {
            let Some(worker) = state.active_worker(&key) else {
                return;
            };
            if state.registry.is_running(worker) || state.hosts.contains_key(&worker) {
                woke = true;
                return;
            }
            state.start_active_worker(&key, worker);
            woke = true;
        });
        woke
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/service-workers/lifecycle — an extension API call resets the worker's idle timer
    pub(crate) fn touch_assignment(self: &Arc<Self>, assignment: RendererAssignmentId) {
        let worker = {
            let state = self.lock();
            state
                .hosts
                .iter()
                .find_map(|(worker, host)| (host.assignment.id() == assignment).then_some(*worker))
        };
        if let Some(worker) = worker {
            self.enter(|state| Self::touch(self, state, worker));
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — a devtools session reaches the worker that is running now, never a stopped one
    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — poll every running service worker renderer in this partition so paused-clock hosts wake worker timers and wait on worker network dials.
    pub(crate) async fn schedule_state(self: &Arc<Self>) -> renderer::ScheduleState {
        let targets: Vec<(Arc<dyn ServiceWorkerPort>, RendererAssignmentId)> = {
            let state = self.lock();
            state
                .hosts
                .values()
                .filter_map(|host| {
                    let port = state.ports.get(&host.assignment.renderer())?.clone();
                    Some((port, host.assignment.id()))
                })
                .collect()
        };
        let mut merged = renderer::ScheduleState::default();
        for (port, assignment) in targets {
            match rt::timeout(Duration::from_millis(5), port.schedule_state(assignment)).await {
                Ok(Ok(other)) => {
                    merged.pending_dials |= other.pending_dials;
                    merged.pending_images |= other.pending_images;
                    merged.active_workers |= other.active_workers;
                    merged.next_task_nanos = match (merged.next_task_nanos, other.next_task_nanos) {
                        (Some(a), Some(b)) => Some(a.min(b)),
                        (a, b) => a.or(b),
                    };
                    merged.next_frame_nanos =
                        match (merged.next_frame_nanos, other.next_frame_nanos) {
                            (Some(a), Some(b)) => Some(a.min(b)),
                            (a, b) => a.or(b),
                        };
                }
                Ok(Err(_)) => {}
                Err(_) => {
                    merged.pending_dials = true;
                }
            }
        }
        merged
    }

    // https://tc39.es/ecma262/#sec-math.random
    pub(crate) async fn reseed_random(self: &Arc<Self>, seed: u64) -> Result<(), TabError> {
        let targets: BTreeMap<RendererAssignmentId, Arc<dyn ServiceWorkerPort>> = {
            let state = self.lock();
            state
                .hosts
                .values()
                .filter_map(|host| {
                    let port = state.ports.get(&host.assignment.renderer())?.clone();
                    Some((host.assignment.id(), port))
                })
                .collect()
        };
        for (index, (assignment, port)) in (0_u64..).zip(targets) {
            port.reseed_random(assignment, renderer::derive_random_seed(seed, index))
                .await?;
        }
        Ok(())
    }

    pub(crate) async fn execute_extension_worker_script(
        self: &Arc<Self>,
        worker: u64,
        source: ScriptSource,
        timeout: Option<Duration>,
    ) -> Result<RemoteValue, TabError> {
        let found = {
            let state = self.lock();
            let Some(host) = state.hosts.get(&worker) else {
                return Err(TabError::UnknownFrame { frame: worker });
            };
            let renderer = host.assignment.renderer();
            let assignment = host.assignment.id();
            state
                .ports
                .get(&renderer)
                .cloned()
                .map(|port| (port, assignment))
        };
        match found {
            Some((port, assignment)) => {
                port.execute_script(assignment, worker, source, timeout)
                    .await
            }
            None => Err(TabError::ActorStopped),
        }
    }

    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate — the worker's event loop resolves the wait; the browser only relays the notice
    pub(crate) async fn wait_for_extension_worker_js(
        self: &Arc<Self>,
        worker: u64,
        source: ScriptSource,
    ) -> Result<bool, TabError> {
        let (port, assignment, frame, mut wakes, mut stopped, id) = {
            let mut state = self.lock();
            let (renderer, assignment, frame, wakes) = {
                let Some(host) = state.hosts.get(&worker) else {
                    return Err(TabError::UnknownFrame { frame: worker });
                };
                (
                    host.assignment.renderer(),
                    host.assignment.id(),
                    renderer::FrameId::worker(worker),
                    host.assignment.subscribe(),
                )
            };
            let Some(port) = state.ports.get(&renderer).cloned() else {
                return Err(TabError::ActorStopped);
            };
            let id = self.next_waiter.fetch_add(1, Ordering::Relaxed);
            let (stop, stopped) = oneshot::channel();
            state.js_waiters.entry(worker).or_default().push((id, stop));
            (port, assignment, frame, wakes, stopped, id)
        };
        if let Err(error) = port.wait_for_js(assignment, frame, id, source).await {
            self.forget_js_waiter(worker, id);
            return Err(error);
        }
        let settled = loop {
            tokio::select! {
                wake = wakes.recv() => match wake {
                    Some(RendererWake::WaiterSettled(settled)) if settled == id => break true,
                    Some(_) => {}
                    None => break false,
                },
                _ = &mut stopped => break false,
            }
        };
        self.forget_js_waiter(worker, id);
        Ok(settled)
    }

    fn forget_js_waiter(&self, worker: u64, id: u64) {
        let mut state = self.lock();
        let empty = if let Some(waiters) = state.js_waiters.get_mut(&worker) {
            waiters.retain(|(waiter, _)| *waiter != id);
            waiters.is_empty()
        } else {
            false
        };
        if empty {
            state.js_waiters.remove(&worker);
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/event_router.cc — AddLazyListener accepts a service-worker listener only from that extension's registered worker
    pub(crate) fn is_extension_worker(
        &self,
        extension: ExtensionId,
        assignment: RendererAssignmentId,
    ) -> bool {
        let state = self.lock();
        state.hosts.iter().any(|(worker, host)| {
            host.assignment.id() == assignment
                && state
                    .worker_storage_key(*worker)
                    .and_then(extension_of_key)
                    .is_some_and(|found| found == extension)
        })
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — the devtools target list names the running extension worker by its script URL
    pub(crate) fn running_extension_workers(&self) -> Vec<ExtensionWorkerTarget> {
        let state = self.lock();
        let mut targets = Vec::new();
        for worker in state.hosts.keys() {
            let Some(extension) = state.worker_storage_key(*worker).and_then(extension_of_key)
            else {
                continue;
            };
            let Some(snapshot) = state.registry.worker(*worker) else {
                continue;
            };
            let scope = state
                .registry
                .registrations(&StorageKey::new(extension_url(&extension)))
                .into_iter()
                .find(|registration| {
                    registration
                        .active
                        .as_ref()
                        .is_some_and(|active| active.id == *worker)
                })
                .map_or_else(String::new, |registration| registration.scope);
            targets.push(ExtensionWorkerTarget {
                worker: *worker,
                extension,
                script_url: snapshot.script_url,
                scope,
            });
        }
        targets
    }

    fn enter(self: &Arc<Self>, change: impl FnOnce(&mut State)) {
        let starts = {
            let mut state = self.lock();
            change(&mut state);
            if !state.closed {
                state.drain();
            }
            state.take_starts()
        };
        for start in starts {
            self.begin_start(start);
        }
    }

    fn begin_start(self: &Arc<Self>, start: PendingStart) {
        let Some(hosts) = self.hosts.get().cloned() else {
            self.enter(|state| {
                state.starting_ids.remove(&start.worker);
                state.script_unavailable(start.worker);
            });
            return;
        };
        let Some(spawner) = &self.spawner else {
            self.enter(|state| {
                state.starting_ids.remove(&start.worker);
                state.script_unavailable(start.worker);
            });
            return;
        };
        let script_url = start.script_url.clone();
        let broker = Arc::downgrade(self);
        let task = async move {
            let result = hosts.assign(script_url, start.space).await;
            if let Some(broker) = broker.upgrade() {
                broker.host_resolved(start, result);
            }
        };
        spawner.spawn(task);
    }

    fn host_resolved(self: &Arc<Self>, start: PendingStart, result: io::Result<Arc<Assignment>>) {
        self.enter(|state| {
            if state.closed {
                return;
            }
            match result {
                Ok(assignment) if state.wanted(start.worker) => {
                    state.hosts.insert(
                        start.worker,
                        Host {
                            assignment: Arc::clone(&assignment),
                        },
                    );
                    state.deliver_worker(
                        start.worker,
                        ServiceWorkerEvent::Start {
                            worker: start.worker,
                            script_url: start.script_url.to_string(),
                            scope: start.scope,
                            worker_type: start.worker_type,
                        },
                    );
                    state.flush_held(start.worker);
                }
                Ok(_) => {
                    state.script_unavailable(start.worker);
                }
                Err(error) => {
                    logging::debug!(
                        target: "browser::service_worker",
                        "worker {} has no renderer: {error}",
                        start.worker
                    );
                    state.script_unavailable(start.worker);
                }
            }
        });
    }

    // https://w3c.github.io/ServiceWorker/#start-register-algorithm
    pub(crate) fn register(
        self: &Arc<Self>,
        storage_key: &StorageKey,
        client_url: &str,
        input: RegisterInput,
        client: ClientRef,
    ) -> Result<renderer::ServiceWorkerOutcome, JobError> {
        let mut reply = None;
        self.enter(|state| {
            let Ok(referrer) = Url::parse(client_url) else {
                reply = Some(Err(JobError::Type));
                return;
            };
            let outcome = match state.registry.start_register(storage_key, &referrer, input) {
                Ok(outcome) => outcome,
                Err(error) => {
                    reply = Some(Err(register_error(error)));
                    return;
                }
            };
            reply = Some(Ok(match outcome {
                RegisterOutcome::Resolved(registration) => {
                    renderer::ServiceWorkerOutcome::Registration(registration)
                }
                RegisterOutcome::Queued(job) => {
                    state.jobs.insert(job.get(), client);
                    renderer::ServiceWorkerOutcome::Job(job.get())
                }
            }));
        });
        reply.unwrap_or(Err(JobError::NotFound))
    }

    // https://w3c.github.io/ServiceWorker/#start-register-algorithm — a browser-owned registration has no client, so the caller waits for the job instead of a promise.
    pub(crate) async fn register_clientless(
        self: &Arc<Self>,
        storage_key: &StorageKey,
        input: RegisterInput,
    ) -> Result<RegistrationSnapshot, JobError> {
        let Ok(referrer) = Url::parse(storage_key.as_str()) else {
            return Err(JobError::Type);
        };
        let (sender, receiver) = oneshot::channel();
        let starts = {
            let mut state = self.lock();
            match state.registry.start_register(storage_key, &referrer, input) {
                Ok(RegisterOutcome::Resolved(snapshot)) if snapshot.active.is_some() => {
                    return Ok(snapshot);
                }
                Ok(RegisterOutcome::Resolved(snapshot)) => {
                    state
                        .activation
                        .entry((storage_key.clone(), snapshot.scope))
                        .or_default()
                        .push(sender);
                }
                Err(error) => return Err(register_error(error)),
                Ok(RegisterOutcome::Queued(job)) => {
                    state.waiters.insert(job.get(), sender);
                    state.job_storage.insert(job.get(), storage_key.clone());
                }
            }
            state.drain();
            state.take_starts()
        };
        for start in starts {
            self.begin_start(start);
        }
        receiver.await.unwrap_or(Err(JobError::NotFound))
    }

    // https://w3c.github.io/ServiceWorker/#get-registration-algorithm
    pub(crate) fn registration(
        &self,
        storage_key: &StorageKey,
        client_url: &str,
    ) -> Option<RegistrationSnapshot> {
        let url = Url::parse(client_url).ok()?;
        self.lock().registry.matching(storage_key, &url)
    }

    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-getRegistrations
    pub(crate) fn registrations(&self, storage_key: &StorageKey) -> Vec<RegistrationSnapshot> {
        self.lock().registry.registrations(storage_key)
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-client-concept
    pub(crate) fn client_created(
        &self,
        storage_key: Option<&StorageKey>,
        client: ClientRef,
        client_url: &str,
        shape: ClientShape<'_>,
    ) -> RegisteredClient {
        let mut state = self.lock();
        let client_type = shape.client_type;
        let frame_type = shape.frame_type;
        let id = state.create_client(client, client_url, storage_key, shape);
        state.registered_client(&id).unwrap_or(RegisteredClient {
            info: ClientInfo {
                id,
                url: client_url.to_owned(),
                client_type: client_type.to_owned(),
                frame_type: frame_type.to_owned(),
                visibility_state: None,
                focused: None,
            },
            controller: None,
            scope: None,
        })
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#dom-window-focus
    pub(crate) fn focus_frame(
        &self,
        renderer: RendererId,
        assignment: RendererAssignmentId,
        frame: renderer::FrameId,
    ) {
        let mut state = self.lock();
        for entry in state.clients.values_mut() {
            if entry.client_type == "window"
                && entry.reference.renderer == renderer
                && entry.reference.assignment == assignment
            {
                entry.focused = Some(
                    entry.reference.frame == frame
                        || entry.reference.frame == renderer::FrameId::MAIN,
                );
            }
        }
    }

    // https://w3c.github.io/ServiceWorker/#clients-matchall
    pub(crate) fn clients_for_worker(
        &self,
        worker: u64,
        caller: RendererId,
        include_uncontrolled: bool,
        client_type: Option<&str>,
    ) -> Vec<ClientInfo> {
        let state = self.lock();
        if state
            .hosts
            .get(&worker)
            .is_none_or(|host| host.assignment.renderer() != caller)
        {
            return Vec::new();
        }
        let Some((storage_key, _registration)) = state.registration_for_worker(worker) else {
            return Vec::new();
        };
        let mut clients: Vec<(u64, ClientInfo)> = state
            .clients
            .iter()
            .filter(|(_, entry)| {
                client_type.is_none_or(|kind| entry.client_type == kind)
                    && (entry.controller == Some(worker)
                        || (include_uncontrolled && entry.storage.as_ref() == Some(&storage_key)))
            })
            .map(|(id, entry)| {
                (
                    entry.seq,
                    ClientInfo {
                        id: id.clone(),
                        url: entry.url.clone(),
                        client_type: entry.client_type.clone(),
                        frame_type: entry.frame_type.clone(),
                        visibility_state: entry.visibility_state.clone(),
                        focused: entry.focused,
                    },
                )
            })
            .collect();
        clients.sort_by_key(|(seq, _)| *seq);
        clients.into_iter().map(|(_, info)| info).collect()
    }

    // https://w3c.github.io/ServiceWorker/#clients-claim-algorithm
    pub(crate) fn claim(self: &Arc<Self>, worker: u64, caller: RendererId) {
        self.enter(|state| {
            if state
                .hosts
                .get(&worker)
                .is_none_or(|host| host.assignment.renderer() != caller)
            {
                return;
            }
            let Some((storage_key, registration)) = state.registration_for_worker(worker) else {
                return;
            };
            if registration
                .active
                .as_ref()
                .is_none_or(|active| active.id != worker)
            {
                return;
            }
            let Some(snapshot) = state.registry.worker(worker) else {
                return;
            };
            let mut deliveries = Vec::new();
            let mut vacated_scopes = HashSet::new();
            let matching_ids: Vec<ClientId> = state
                .clients
                .iter()
                .filter(|(_, entry)| {
                    entry.storage.as_ref() == Some(&storage_key)
                        && entry.controller != Some(worker)
                        && Url::parse(&entry.url).is_ok_and(|parsed| {
                            state
                                .registry
                                .matching(&storage_key, &parsed)
                                .is_some_and(|matched| matched.scope == registration.scope)
                        })
                })
                .map(|(id, _)| id.clone())
                .collect();
            for id in matching_ids {
                if let Some(entry) = state.clients.get_mut(&id) {
                    if entry.controller.is_some()
                        && let Some(old_scope) = entry.scope.as_ref()
                        && old_scope != &registration.scope
                    {
                        vacated_scopes.insert(old_scope.clone());
                    }
                    entry.controller = Some(worker);
                    entry.scope = Some(registration.scope.clone());
                    deliveries.push((
                        entry.reference,
                        ServiceWorkerClient {
                            id,
                            url: entry.url.clone(),
                        },
                    ));
                }
            }
            for (reference, client) in deliveries {
                state.deliver_to(
                    reference.renderer,
                    reference.assignment,
                    Some(reference.frame),
                    ServiceWorkerEvent::ControllerChanged {
                        client,
                        worker: Some(snapshot.clone()),
                    },
                );
            }
            // https://w3c.github.io/ServiceWorker/#clients-claim-algorithm — step 3.3.3: a registration whose active worker lost its last controlled client can now activate its waiting worker.
            for old_scope in vacated_scopes {
                let still_controlled = state.clients.values().any(|entry| {
                    entry.storage.as_ref() == Some(&storage_key)
                        && entry.scope.as_deref() == Some(old_scope.as_str())
                        && entry.controller.is_some()
                });
                if !still_controlled {
                    state
                        .registry
                        .try_activate_uncontrolled(&storage_key, &old_scope);
                }
            }
            state.reap_pending_terminations();
        });
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport — a client transferring a port names it by a token bound to its own client reference.
    pub(crate) fn register_port(
        &self,
        storage_key: Option<&StorageKey>,
        client: ClientRef,
        client_url: &str,
        endpoint: Option<u64>,
    ) -> String {
        let mut state = self.lock();
        let _id = state.client_for(client, client_url, storage_key);
        state.next_port = state.next_port.saturating_add(1);
        let token = format!("sw-port-{}", state.next_port);
        state.port_tokens.insert(
            token.clone(),
            PortRoute::Client {
                reference: client,
                endpoint,
            },
        );
        token
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport — a service worker transferring a port to a client names a bidirectional token between the worker endpoint and that client.
    pub(crate) fn register_worker_port(
        &self,
        worker: u64,
        client: &ClientId,
        endpoint: Option<u64>,
        caller: RendererId,
    ) -> Option<String> {
        let mut state = self.lock();
        let host = state.hosts.get(&worker)?;
        if host.assignment.renderer() != caller {
            return None;
        }
        let worker_renderer = host.assignment.renderer();
        let worker_assignment = host.assignment.id();
        let client_ref = state.clients.get(client)?.reference;
        state.next_port = state.next_port.saturating_add(1);
        let token = format!("sw-port-{}", state.next_port);
        state.port_tokens.insert(
            token.clone(),
            PortRoute::WorkerClient {
                worker_renderer,
                worker_assignment,
                worker_endpoint: endpoint,
                client: client_ref,
            },
        );
        Some(token)
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport
    pub(crate) fn post_port(&self, token: &str, data: String, caller: RendererId) {
        let mut state = self.lock();
        let Some(route) = state.port_tokens.get(token).copied() else {
            return;
        };
        match route {
            PortRoute::Client {
                reference,
                endpoint,
            } => {
                let hosted = state
                    .hosts
                    .values()
                    .any(|host| host.assignment.renderer() == caller);
                if !hosted {
                    return;
                }
                state.deliver_to(
                    reference.renderer,
                    reference.assignment,
                    Some(reference.frame),
                    ServiceWorkerEvent::PortMessage {
                        token: token.to_owned(),
                        data,
                        endpoint,
                    },
                );
            }
            PortRoute::WorkerClient {
                worker_renderer,
                worker_assignment,
                worker_endpoint,
                client,
            } => {
                if caller == worker_renderer {
                    state.deliver_to(
                        client.renderer,
                        client.assignment,
                        Some(client.frame),
                        ServiceWorkerEvent::PortMessage {
                            token: token.to_owned(),
                            data,
                            endpoint: None,
                        },
                    );
                } else if caller == client.renderer {
                    state.deliver_to(
                        worker_renderer,
                        worker_assignment,
                        None,
                        ServiceWorkerEvent::PortMessage {
                            token: token.to_owned(),
                            data,
                            endpoint: worker_endpoint,
                        },
                    );
                }
            }
        }
    }

    // https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm — a worker still starting or a registration job still running is work a host driving a paused clock must not skip past.
    pub(crate) fn has_pending_work(&self) -> bool {
        let state = self.lock();
        !state.starting_ids.is_empty()
            || !state.starting.is_empty()
            || !state.jobs.is_empty()
            || !state.job_workers.is_empty()
    }

    // https://w3c.github.io/ServiceWorker/#soft-update-algorithm
    pub(crate) fn update(
        self: &Arc<Self>,
        storage_key: &StorageKey,
        scope: &Url,
        client: ClientRef,
    ) -> Result<u64, JobError> {
        let mut result = None;
        self.enter(|state| match state.registry.update(storage_key, scope) {
            Ok(job) => {
                state.jobs.insert(job.get(), client);
                result = Some(Ok(job.get()));
            }
            Err(error) => result = Some(Err(error)),
        });
        result.unwrap_or(Err(JobError::NotFound))
    }

    // https://w3c.github.io/ServiceWorker/#unregister-algorithm
    pub(crate) fn unregister(
        self: &Arc<Self>,
        storage_key: &StorageKey,
        scope: &Url,
        client: ClientRef,
    ) -> u64 {
        let mut job = 0;
        self.enter(|state| {
            let queued = state.registry.unregister(storage_key, scope);
            state.jobs.insert(queued.get(), client);
            job = queued.get();
        });
        job
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-postmessage
    #[expect(
        clippy::too_many_arguments,
        reason = "client message delivery carries the storage key, scope, sender URL, payload, transferred port tokens, optional target worker id, and client reference"
    )]
    pub(crate) fn post_message(
        self: &Arc<Self>,
        storage_key: &StorageKey,
        scope: &Url,
        client_url: &str,
        data: String,
        ports: Vec<String>,
        worker_id: Option<u64>,
        client: ClientRef,
    ) -> bool {
        let mut posted = false;
        self.enter(|state| {
            let (id, created) = state.client_for(client, client_url, Some(storage_key));
            let Some(registration) = state.registry.registration(storage_key, scope) else {
                if created {
                    state.remove_client(&id);
                }
                return;
            };
            let worker = match worker_id {
                Some(target) => [
                    registration.installing.as_ref(),
                    registration.waiting.as_ref(),
                    registration.active.as_ref(),
                ]
                .into_iter()
                .flatten()
                .find(|candidate| candidate.id == target),
                None => registration.active.as_ref(),
            };
            let Some(worker) = worker else {
                if created {
                    state.remove_client(&id);
                }
                return;
            };
            if state.registry.is_running(worker.id) {
                let client = state.client_object(&id);
                state.deliver_worker(
                    worker.id,
                    ServiceWorkerEvent::Message {
                        worker: worker.id,
                        data,
                        client,
                        ports,
                    },
                );
                Self::touch(self, state, worker.id);
            } else {
                state
                    .pending
                    .entry(worker.id)
                    .or_default()
                    .push(PendingMessage {
                        client: id,
                        data,
                        ports,
                    });
                if let Ok(script_url) = Url::parse(&registration.script_url) {
                    state.request_start(
                        worker.id,
                        script_url,
                        registration.scope.clone(),
                        worker.worker_type,
                        None,
                    );
                }
            }
            posted = true;
        });
        posted
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-global-scope-skipwaiting
    pub(crate) fn skip_waiting(self: &Arc<Self>, worker: u64, caller: RendererId) {
        self.enter(|state| {
            if state
                .hosts
                .get(&worker)
                .is_none_or(|host| host.assignment.renderer() != caller)
            {
                return;
            }
            state.registry.skip_waiting(worker);
        });
    }

    // https://w3c.github.io/ServiceWorker/#update-algorithm — step 8
    pub(crate) fn script_loaded(self: &Arc<Self>, worker: u64, loaded: bool, caller: RendererId) {
        self.enter(|state| {
            state.starting_ids.remove(&worker);
            if state
                .hosts
                .get(&worker)
                .is_none_or(|host| host.assignment.renderer() != caller)
            {
                return;
            }
            if let Some(job) = state
                .job_workers
                .iter()
                .find_map(|(job, local)| (*local == worker).then_some(*job))
            {
                state.registry.script_loaded(JobId::new(job), loaded);
            }
            if loaded {
                state.registry.worker_started(worker);
                // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — a job's queued tasks wait for install and onInstalled, so only an already registered worker flushes on start.
                if !state.job_workers.values().any(|local| *local == worker) {
                    state.flush_extension(worker);
                }
                state.flush_pending(worker);
                Self::touch(self, state, worker);
            }
        });
    }

    // https://w3c.github.io/ServiceWorker/#installation-algorithm — steps 10-21
    pub(crate) fn install_finished(
        self: &Arc<Self>,
        worker: u64,
        success: bool,
        caller: RendererId,
    ) {
        self.enter(|state| {
            if state
                .hosts
                .get(&worker)
                .is_none_or(|host| host.assignment.renderer() != caller)
            {
                return;
            }
            state.registry.install_finished(worker, success);
            // https://developer.chrome.com/docs/extensions/develop/concepts/service-workers/lifecycle — install then runtime.onInstalled then activate
            if success {
                state.flush_extension(worker);
            }
        });
    }

    // https://w3c.github.io/ServiceWorker/#activation-algorithm — step 11
    pub(crate) fn activate_finished(self: &Arc<Self>, worker: u64, caller: RendererId) {
        self.enter(|state| {
            if state
                .hosts
                .get(&worker)
                .is_none_or(|host| host.assignment.renderer() != caller)
            {
                return;
            }
            state.registry.activate_finished(worker);
            Self::touch(self, state, worker);
        });
    }

    // https://w3c.github.io/ServiceWorker/#client-postmessage
    pub(crate) fn client_message(
        self: &Arc<Self>,
        worker: u64,
        client: &ClientId,
        data: String,
        ports: Vec<String>,
        caller: RendererId,
    ) {
        let mut state = self.lock();
        if state
            .hosts
            .get(&worker)
            .is_none_or(|host| host.assignment.renderer() != caller)
        {
            return;
        }
        let Some(snapshot) = state.registry.worker(worker) else {
            return;
        };
        let Some(entry) = state.clients.get(client) else {
            return;
        };
        let reference = entry.reference;
        let client = state.client_object(client);
        state.deliver_to(
            reference.renderer,
            reference.assignment,
            Some(reference.frame),
            ServiceWorkerEvent::ClientMessage {
                client,
                data,
                worker: snapshot,
                ports,
            },
        );
    }

    // https://w3c.github.io/ServiceWorker/#terminate-service-worker-algorithm
    pub(crate) fn worker_stopped(self: &Arc<Self>, worker: u64, caller: RendererId) {
        self.enter(|state| {
            if state
                .hosts
                .get(&worker)
                .is_none_or(|host| host.assignment.renderer() != caller)
            {
                return;
            }
            state.terminate(worker);
        });
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — DidDispatchEvent means the task reached the worker, so the idle timer starts again from it
    pub(crate) fn extension_event_dispatched(self: &Arc<Self>, worker: u64, caller: RendererId) {
        self.enter(|state| {
            if state
                .hosts
                .get(&worker)
                .is_none_or(|host| host.assignment.renderer() != caller)
            {
                return;
            }
            if let Some(inflight) = state.inflight_extension.get_mut(&worker) {
                *inflight = inflight.saturating_sub(1);
            }
            Self::touch(self, state, worker);
        });
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-lifetime
    fn touch(self: &Arc<Self>, state: &mut State, worker: u64) {
        let Some(spawner) = &self.spawner else {
            return;
        };
        let generation = Arc::clone(state.idle.entry(worker).or_default());
        let next = generation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        let broker = Arc::downgrade(self);
        let idle_timeout = self.idle_timeout;
        let task = async move {
            rt::sleep(idle_timeout).await;
            if generation.load(Ordering::Acquire) == next
                && let Some(broker) = broker.upgrade()
            {
                broker.expire(worker);
            }
        };
        spawner.spawn(task);
    }

    fn expire(self: &Arc<Self>, worker: u64) {
        self.enter(|state| {
            if !state.registry.is_running(worker) {
                return;
            }
            // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — the idle stop never ends a worker with a task the renderer has not dispatched yet; the check runs again after another idle period.
            if state
                .inflight_extension
                .get(&worker)
                .is_some_and(|inflight| *inflight > 0)
                || state.pending_extension.contains_key(&worker)
            {
                Self::touch(self, state, worker);
                return;
            }
            state.terminate(worker);
        });
    }
}

fn register_error(error: RegisterError) -> JobError {
    // https://w3c.github.io/ServiceWorker/#register-algorithm — an invalid URL rejects with TypeError and a cross-origin script or scope rejects with SecurityError.
    match error {
        RegisterError::InvalidUrl => JobError::Type,
        RegisterError::Security => JobError::Security,
    }
}

// https://storage.spec.whatwg.org/#storage-key — an extension origin is a secure context with its own scheme
fn extension_url(extension: &ExtensionId) -> String {
    format!("{}://{extension}", crate::extension::EXTENSION_SCHEME)
}

fn extension_storage_key(extension: ExtensionId) -> StorageKey {
    StorageKey::new(extension_url(&extension))
}

fn extension_of_key(key: &StorageKey) -> Option<ExtensionId> {
    let url = Url::parse(key.as_str()).ok()?;
    if url.scheme() != crate::extension::EXTENSION_SCHEME {
        return None;
    }
    ExtensionId::parse(url.host_str()?).ok()
}

#[cfg(test)]
mod tests {
    use super::{ClientRef, ClientShape, State, StorageKey};
    use crate::manager::RendererId;
    use crate::wire::RendererAssignmentId;
    use url::Url;

    // https://w3c.github.io/ServiceWorker/#update-algorithm — step 8 — the renderer reports the script loaded after the top-level script runs, so an in-flight browser-owned job still names its worker's storage key
    #[test]
    fn an_in_flight_registration_names_the_worker_storage_key() {
        let mut state = State::default();
        let key = StorageKey::new("chrome-extension://abcdefghijklmnopabcdefghijklmnop/");
        state.job_workers.insert(7, 3);
        state.job_storage.insert(7, key.clone());
        assert_eq!(state.worker_storage_key(3), Some(&key));
        assert_eq!(state.worker_storage_key(4), None);
    }

    fn client_reference(frame: renderer::FrameId) -> ClientRef {
        ClientRef {
            renderer: RendererId(1),
            assignment: RendererAssignmentId::new(1),
            frame,
            space: net::AddressSpace::Public,
        }
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-client-concept — a client created after activation is controlled by the active worker; a client created before any registration is not, and the same settings object keeps one client across messages.
    #[test]
    fn a_client_created_under_an_active_worker_is_controlled_by_it() {
        let mut state = State::default();
        let key = StorageKey::new("https://example.test/");
        let before = client_reference(renderer::FrameId::new(1));
        let early = state.create_client(
            before,
            "https://example.test/page",
            Some(&key),
            ClientShape {
                frame_type: "nested",
                client_type: "window",
                visibility_state: None,
                focused: None,
            },
        );
        assert_eq!(
            state.registered_client(&early).expect("client").controller,
            None
        );
        let snapshot = state.registry.restore_active(
            &key,
            Url::parse("https://example.test/sw.js").expect("script"),
            Url::parse("https://example.test/").expect("scope"),
            service_workers::WorkerType::Classic,
        );
        let worker = snapshot.active.expect("active worker");
        let after = client_reference(renderer::FrameId::new(2));
        let controlled = state.create_client(
            after,
            "https://example.test/page#2",
            Some(&key),
            ClientShape {
                frame_type: "nested",
                client_type: "window",
                visibility_state: Some("visible".to_owned()),
                focused: Some(true),
            },
        );
        let registered = state
            .registered_client(&controlled)
            .expect("controlled client");
        assert_eq!(registered.controller, Some(worker));
        assert_eq!(registered.scope.as_deref(), Some("https://example.test/"));
        assert_eq!(registered.info.frame_type, "nested");
        assert_eq!(registered.info.visibility_state.as_deref(), Some("visible"));
        assert_eq!(registered.info.focused, Some(true));
        let (reused, created) = state.client_for(after, "https://example.test/page#2", Some(&key));
        assert_eq!((reused, created), (controlled.clone(), false));
        let replaced = state.create_client(
            after,
            "https://example.test/page#3",
            Some(&key),
            ClientShape {
                frame_type: "nested",
                client_type: "window",
                visibility_state: None,
                focused: None,
            },
        );
        assert_ne!(replaced, controlled);
        assert!(state.registered_client(&controlled).is_none());
    }
}
