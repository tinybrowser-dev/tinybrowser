// https://w3c.github.io/ServiceWorker/

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use service_workers::{
    JobError, JobId, RegisterError, RegisterInput, RegisterOutcome, Registry, ServiceWorkerClient,
    ServiceWorkerEvent, WorkerType,
};
use url::Url;

use crate::manager::RendererId;
use crate::wire::{RendererAssignmentId, ServiceWorkerReply};

// https://w3c.github.io/ServiceWorker/#service-worker-lifetime — a user agent terminates a worker with no event to handle; a functional event starts it again.
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Owner {
    pub(crate) renderer: RendererId,
    pub(crate) assignment: RendererAssignmentId,
    pub(crate) frame: renderer::FrameId,
}

type Sink = Arc<dyn Fn(RendererAssignmentId, ServiceWorkerEvent) -> bool + Send + Sync>;

struct PendingMessage {
    client: ServiceWorkerClient,
    data: String,
}

#[derive(Default)]
struct State {
    registry: Registry,
    jobs: HashMap<u64, Owner>,
    job_workers: HashMap<u64, u64>,
    workers: HashMap<u64, Owner>,
    pending: HashMap<u64, Vec<PendingMessage>>,
    clients: HashMap<String, Owner>,
    idle: HashMap<u64, Arc<AtomicU64>>,
    sinks: HashMap<RendererId, Sink>,
}

impl State {
    fn deliver(&mut self, owner: Owner, event: ServiceWorkerEvent) {
        logging::trace!(
            target: "browser::service_worker",
            "send {:?} to {:?}",
            event,
            owner.renderer
        );
        let Some(sink) = self.sinks.get(&owner.renderer).cloned() else {
            logging::trace!(target: "browser::service_worker", "no sink for {:?}", owner.renderer);
            return;
        };
        if !sink(owner.assignment, event) {
            // https://w3c.github.io/ServiceWorker/#service-worker-registration-lifetime — a renderer that cannot receive its workers' events owns no registration.
            self.sinks.remove(&owner.renderer);
        }
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-postmessage — a worker that terminated before it handled its messages starts again and receives them once its script loads.
    fn flush_pending(&mut self, owner: Owner, worker: u64) {
        let Some(pending) = self.pending.remove(&worker) else {
            return;
        };
        for message in pending {
            self.deliver(
                owner,
                ServiceWorkerEvent::Message {
                    worker,
                    data: message.data,
                    client: message.client,
                },
            );
        }
    }

    // https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm
    fn start_worker(
        &mut self,
        owner: Owner,
        worker: u64,
        registration: &service_workers::RegistrationSnapshot,
    ) {
        let worker_type = registration
            .active
            .as_ref()
            .map_or(WorkerType::Classic, |worker| worker.worker_type);
        self.deliver(
            owner,
            ServiceWorkerEvent::Start {
                worker,
                frame: owner.frame.get(),
                script_url: registration.script_url.clone(),
                scope: registration.scope.clone(),
                worker_type,
            },
        );
    }

    fn drain(&mut self, owner: Owner) {
        while let Some(action) = self.registry.next_action() {
            self.dispatch(owner, action);
        }
    }

    fn dispatch(&mut self, owner: Owner, action: service_workers::Action) {
        match action {
            service_workers::Action::FetchScript {
                job,
                worker,
                script_url,
                scope,
                worker_type,
                ..
            } => {
                self.workers.entry(worker).or_insert(owner);
                self.job_workers.insert(job.get(), worker);
                self.deliver(
                    owner,
                    ServiceWorkerEvent::Start {
                        worker,
                        frame: owner.frame.get(),
                        script_url: script_url.to_string(),
                        scope,
                        worker_type,
                    },
                );
            }
            service_workers::Action::Install {
                worker,
                registration,
            } => {
                self.workers.entry(worker).or_insert(owner);
                self.deliver(
                    owner,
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
                self.workers.entry(worker).or_insert(owner);
                if !self.registry.is_running(worker) {
                    self.start_worker(owner, worker, &registration);
                }
                self.deliver(
                    owner,
                    ServiceWorkerEvent::Activate {
                        worker,
                        registration,
                    },
                );
            }
            service_workers::Action::Terminate { worker } => {
                self.workers.remove(&worker);
                self.deliver(owner, ServiceWorkerEvent::Terminate { worker });
            }
            service_workers::Action::Changed { registration, .. } => {
                self.deliver(owner, ServiceWorkerEvent::Changed { registration });
            }
            service_workers::Action::Gone { scope, .. } => {
                self.deliver(owner, ServiceWorkerEvent::Gone { scope });
            }
            service_workers::Action::Resolved { job, registration } => {
                self.job_workers.remove(&job.get());
                let owner = self.jobs.remove(&job.get()).unwrap_or(owner);
                self.deliver(
                    owner,
                    ServiceWorkerEvent::Resolved {
                        job: job.get(),
                        registration,
                    },
                );
            }
            service_workers::Action::Rejected { job, error } => {
                self.job_workers.remove(&job.get());
                let owner = self.jobs.remove(&job.get()).unwrap_or(owner);
                self.deliver(
                    owner,
                    ServiceWorkerEvent::Rejected {
                        job: job.get(),
                        error,
                    },
                );
            }
            service_workers::Action::Unregistered { job, removed } => {
                let owner = self.jobs.remove(&job.get()).unwrap_or(owner);
                self.deliver(
                    owner,
                    ServiceWorkerEvent::Unregistered {
                        job: job.get(),
                        removed,
                    },
                );
            }
        }
    }
}

pub(crate) struct ServiceWorkerBroker {
    state: Mutex<State>,
}

impl Default for ServiceWorkerBroker {
    fn default() -> Self {
        Self::new()
    }
}

impl ServiceWorkerBroker {
    #[must_use]
    pub(crate) fn new() -> Self {
        Self {
            state: Mutex::new(State::default()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-registration-lifetime — a renderer link is the delivery path for its workers.
    pub(crate) fn attach(&self, renderer: RendererId, sink: Sink) {
        self.lock().sinks.insert(renderer, sink);
    }

    pub(crate) fn detach(&self, renderer: RendererId) {
        let mut state = self.lock();
        state.sinks.remove(&renderer);
        state.clients.retain(|_, owner| owner.renderer != renderer);
        state.jobs.retain(|_, owner| owner.renderer != renderer);
        let workers: Vec<u64> = state
            .workers
            .iter()
            .filter(|(_, owner)| owner.renderer == renderer)
            .map(|(worker, _)| *worker)
            .collect();
        for worker in workers {
            state.workers.remove(&worker);
            state.job_workers.retain(|_, id| *id != worker);
            state.pending.remove(&worker);
            state.idle.remove(&worker);
            state.registry.worker_stopped(worker);
        }
    }

    // https://w3c.github.io/ServiceWorker/#start-register-algorithm
    pub(crate) fn register(
        self: &Arc<Self>,
        storage_key: &service_workers::StorageKey,
        input: RegisterInput,
        client: ServiceWorkerClient,
        owner: Owner,
    ) -> Result<ServiceWorkerReply, JobError> {
        let mut state = self.lock();
        logging::trace!(
            target: "browser::service_worker",
            "register {:?}",
            input
        );
        let outcome = state
            .registry
            .start_register(storage_key, input)
            .map_err(register_error)?;
        state.clients.insert(client.id, owner);
        let reply = match outcome {
            RegisterOutcome::Resolved(registration) => ServiceWorkerReply::Resolved(registration),
            RegisterOutcome::Queued(job) => {
                state.jobs.insert(job.get(), owner);
                ServiceWorkerReply::Queued { job: job.get() }
            }
        };
        state.drain(owner);
        Ok(reply)
    }

    // https://w3c.github.io/ServiceWorker/#get-registration-algorithm
    pub(crate) fn registration(
        &self,
        storage_key: &service_workers::StorageKey,
        client_url: &str,
    ) -> Option<service_workers::RegistrationSnapshot> {
        let url = Url::parse(client_url).ok()?;
        self.lock().registry.matching(storage_key, &url)
    }

    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-getRegistrations
    pub(crate) fn registrations(
        &self,
        storage_key: &service_workers::StorageKey,
    ) -> Vec<service_workers::RegistrationSnapshot> {
        self.lock().registry.registrations(storage_key)
    }

    // https://w3c.github.io/ServiceWorker/#soft-update-algorithm
    pub(crate) fn update(
        self: &Arc<Self>,
        storage_key: &service_workers::StorageKey,
        scope: &Url,
        owner: Owner,
    ) -> Result<u64, JobError> {
        let mut state = self.lock();
        let job = state.registry.update(storage_key, scope)?;
        state.jobs.insert(job.get(), owner);
        state.drain(owner);
        Ok(job.get())
    }

    // https://w3c.github.io/ServiceWorker/#unregister-algorithm
    pub(crate) fn unregister(
        self: &Arc<Self>,
        storage_key: &service_workers::StorageKey,
        scope: &Url,
        owner: Owner,
    ) -> u64 {
        let mut state = self.lock();
        let job = state.registry.unregister(storage_key, scope);
        state.jobs.insert(job.get(), owner);
        state.drain(owner);
        job.get()
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-postmessage
    pub(crate) fn post_message(
        self: &Arc<Self>,
        storage_key: &service_workers::StorageKey,
        scope: &Url,
        client: ServiceWorkerClient,
        data: String,
        owner: Owner,
    ) -> bool {
        let mut state = self.lock();
        state.clients.insert(client.id.clone(), owner);
        let Some(registration) = state.registry.registration(storage_key, scope) else {
            return false;
        };
        let Some(worker) = registration.active.as_ref() else {
            return false;
        };
        state.workers.entry(worker.id).or_insert(owner);
        if state.registry.is_running(worker.id) {
            state.deliver(
                owner,
                ServiceWorkerEvent::Message {
                    worker: worker.id,
                    data,
                    client,
                },
            );
            self.touch(&mut state, worker.id);
        } else {
            state
                .pending
                .entry(worker.id)
                .or_default()
                .push(PendingMessage { client, data });
            state.start_worker(owner, worker.id, &registration);
        }
        true
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-global-scope-skipwaiting
    pub(crate) fn skip_waiting(self: &Arc<Self>, worker: u64, caller: RendererId) {
        let mut state = self.lock();
        let Some(owner) = state
            .workers
            .get(&worker)
            .filter(|owner| owner.renderer == caller)
            .copied()
        else {
            return;
        };
        state.registry.skip_waiting(worker);
        state.drain(owner);
    }

    // https://w3c.github.io/ServiceWorker/#update-algorithm — step 8
    pub(crate) fn script_loaded(self: &Arc<Self>, worker: u64, loaded: bool, caller: RendererId) {
        let mut state = self.lock();
        let Some(owner) = state
            .workers
            .get(&worker)
            .copied()
            .filter(|owner| owner.renderer == caller)
        else {
            return;
        };
        if let Some(job) = state
            .job_workers
            .iter()
            .find_map(|(job, local)| (*local == worker).then_some(*job))
        {
            state.registry.script_loaded(JobId::new(job), loaded);
        }
        if loaded {
            state.registry.worker_started(worker);
            state.flush_pending(owner, worker);
            self.touch(&mut state, worker);
        }
        state.drain(owner);
    }

    // https://w3c.github.io/ServiceWorker/#installation-algorithm — steps 10-21
    pub(crate) fn install_finished(
        self: &Arc<Self>,
        worker: u64,
        success: bool,
        caller: RendererId,
    ) {
        let mut state = self.lock();
        let Some(owner) = state
            .workers
            .get(&worker)
            .copied()
            .filter(|owner| owner.renderer == caller)
        else {
            return;
        };
        state.registry.install_finished(worker, success);
        state.drain(owner);
    }

    // https://w3c.github.io/ServiceWorker/#activation-algorithm — step 11
    pub(crate) fn activate_finished(self: &Arc<Self>, worker: u64, caller: RendererId) {
        let mut state = self.lock();
        let Some(owner) = state
            .workers
            .get(&worker)
            .filter(|owner| owner.renderer == caller)
            .copied()
        else {
            return;
        };
        state.registry.activate_finished(worker);
        state.drain(owner);
        self.touch(&mut state, worker);
    }

    // https://w3c.github.io/ServiceWorker/#client-postmessage
    pub(crate) fn client_message(
        self: &Arc<Self>,
        worker: u64,
        client: &str,
        data: String,
        caller: RendererId,
    ) {
        let mut state = self.lock();
        let Some(owner) = state
            .workers
            .get(&worker)
            .filter(|owner| owner.renderer == caller)
            .copied()
        else {
            return;
        };
        let Some(snapshot) = state.registry.worker(worker) else {
            return;
        };
        state.deliver(
            owner,
            ServiceWorkerEvent::ClientMessage {
                client: client.to_owned(),
                data,
                worker: snapshot,
            },
        );
    }

    // https://w3c.github.io/ServiceWorker/#terminate-service-worker-algorithm
    pub(crate) fn worker_stopped(self: &Arc<Self>, worker: u64, caller: RendererId) {
        let mut state = self.lock();
        if !state
            .workers
            .get(&worker)
            .is_some_and(|owner| owner.renderer == caller)
        {
            return;
        }
        state.registry.worker_stopped(worker);
        state.workers.remove(&worker);
        state.job_workers.retain(|_, id| *id != worker);
        state.pending.remove(&worker);
        state.idle.remove(&worker);
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-lifetime
    fn touch(self: &Arc<Self>, state: &mut State, worker: u64) {
        let generation = Arc::clone(state.idle.entry(worker).or_default());
        let next = generation.fetch_add(1, Ordering::AcqRel).wrapping_add(1);
        let broker = Arc::downgrade(self);
        let task = async move {
            rt::sleep(IDLE_TIMEOUT).await;
            if generation.load(Ordering::Acquire) == next
                && let Some(broker) = broker.upgrade()
            {
                broker.expire(worker);
            }
        };
        rt::spawn(task);
    }

    fn expire(self: &Arc<Self>, worker: u64) {
        let mut state = self.lock();
        if !state.registry.is_running(worker) {
            return;
        }
        state.registry.worker_stopped(worker);
        if let Some(owner) = state.workers.get(&worker).copied() {
            state.deliver(owner, ServiceWorkerEvent::Terminate { worker });
        }
        state.pending.remove(&worker);
        state.idle.remove(&worker);
        state.job_workers.retain(|_, id| *id != worker);
        state.workers.remove(&worker);
    }
}

fn register_error(error: RegisterError) -> JobError {
    // https://w3c.github.io/ServiceWorker/#register-algorithm — an invalid URL rejects with TypeError and a cross-origin script or scope rejects with SecurityError.
    match error {
        RegisterError::InvalidUrl => JobError::Type,
        RegisterError::Security => JobError::Security,
    }
}
