// https://w3c.github.io/ServiceWorker/

use std::collections::{BTreeMap, VecDeque};

use serde::{Deserialize, Serialize};
use url::Url;

// https://storage.spec.whatwg.org/#storage-key — the manager owns the serialization; the registry only compares keys for equality.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct StorageKey(String);

impl StorageKey {
    #[must_use]
    pub fn new(raw: impl Into<String>) -> Self {
        Self(raw.into())
    }

    // https://storage.spec.whatwg.org/#storage-key — a storage key is an origin, and an extension origin is opaque to the URL parser, so its scheme and host spell it.
    #[must_use]
    pub fn parse(spec: &str) -> Option<Self> {
        let url = Url::parse(spec).ok()?;
        let key = match extension_origin(&url) {
            Some((scheme, host)) => format!("{scheme}://{host}"),
            None => match url.origin() {
                url::Origin::Tuple(..) => url.origin().ascii_serialization(),
                url::Origin::Opaque(_) => return None,
            },
        };
        Some(Self(key))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

// https://w3c.github.io/ServiceWorker/#dfn-update-via-cache
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateViaCache {
    #[default]
    Imports,
    All,
    None,
}

// https://w3c.github.io/ServiceWorker/#update-algorithm — step 8
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ScriptFetch {
    Update(UpdateViaCache),
    // https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm
    Restart,
}

impl ScriptFetch {
    #[must_use]
    pub const fn revalidates_script(self) -> bool {
        matches!(
            self,
            Self::Update(UpdateViaCache::Imports | UpdateViaCache::None)
        )
    }

    // https://w3c.github.io/ServiceWorker/#importscripts-method
    #[must_use]
    pub const fn revalidates_imports(self) -> bool {
        matches!(self, Self::Update(UpdateViaCache::None))
    }
}

// https://html.spec.whatwg.org/multipage/workers.html#worker-type
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkerType {
    #[default]
    Classic,
    Module,
}

// https://w3c.github.io/ServiceWorker/#dfn-state
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WorkerState {
    Parsed,
    Installing,
    Installed,
    Activating,
    Activated,
    Redundant,
}

// https://w3c.github.io/ServiceWorker/#serviceworker-interface
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerSnapshot {
    pub id: u64,
    #[serde(rename = "scriptURL")]
    pub script_url: String,
    #[serde(rename = "type")]
    pub worker_type: WorkerType,
    pub state: WorkerState,
}

// https://w3c.github.io/ServiceWorker/#serviceworkerregistration-interface
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegistrationSnapshot {
    pub scope: String,
    #[serde(rename = "scriptURL")]
    pub script_url: String,
    pub update_via_cache: UpdateViaCache,
    pub installing: Option<WorkerSnapshot>,
    pub waiting: Option<WorkerSnapshot>,
    pub active: Option<WorkerSnapshot>,
}

impl RegistrationSnapshot {
    // https://w3c.github.io/ServiceWorker/#serviceworkerregistration-interface — the renderer hands snapshots to script as JSON.
    #[must_use]
    pub fn to_json(&self) -> Option<String> {
        serde_json::to_string(self).ok()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct JobId(u64);

impl JobId {
    #[must_use]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

// https://w3c.github.io/ServiceWorker/#navigator-service-worker-register — the registering client supplies its own URL for the same-origin checks; a browser-owned registration supplies the script URL.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RegisterInput {
    pub script_url: Url,
    pub scope: Option<Url>,
    pub worker_type: WorkerType,
    pub update_via_cache: UpdateViaCache,
    // https://w3c.github.io/ServiceWorker/#register-algorithm — serviceWorkerAllowed defaults to the script URL's directory; the Service-Worker-Allowed header, or a browser-owned registration that owns its entire origin, widens it.
    pub service_worker_allowed: Option<Url>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegisterError {
    // https://w3c.github.io/ServiceWorker/#validate-and-normalize-a-service-worker-url-algorithm
    InvalidUrl,
    // https://w3c.github.io/ServiceWorker/#register-algorithm
    Security,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RegisterOutcome {
    Resolved(RegistrationSnapshot),
    Queued(JobId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JobError {
    // https://w3c.github.io/ServiceWorker/#dfn-typeerror
    Type,
    // https://w3c.github.io/ServiceWorker/#dfn-securityerror
    Security,
    // https://w3c.github.io/ServiceWorker/#update-algorithm
    NotFound,
}

// https://w3c.github.io/ServiceWorker/#dfn-job — each action is the browser-side work of one algorithm step. The renderer performs the script and event steps; the registry never does I/O.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    // https://w3c.github.io/ServiceWorker/#update-algorithm — step 7
    FetchScript {
        job: JobId,
        worker: u64,
        script_url: Url,
        scope: String,
        worker_type: WorkerType,
        update_via_cache: UpdateViaCache,
    },
    // https://w3c.github.io/ServiceWorker/#installation-algorithm
    Install {
        worker: u64,
        registration: RegistrationSnapshot,
    },
    // https://w3c.github.io/ServiceWorker/#activation-algorithm
    Activate {
        worker: u64,
        registration: RegistrationSnapshot,
    },
    // https://w3c.github.io/ServiceWorker/#terminate-service-worker-algorithm
    Terminate {
        worker: u64,
    },
    // https://w3c.github.io/ServiceWorker/#update-worker-state-algorithm
    Changed {
        storage_key: StorageKey,
        registration: RegistrationSnapshot,
    },
    // https://w3c.github.io/ServiceWorker/#clear-registration-algorithm — the registration left the map, so clients clear their objects.
    Gone {
        storage_key: StorageKey,
        scope: String,
    },
    // https://w3c.github.io/ServiceWorker/#resolve-job-promise-algorithm
    Resolved {
        job: JobId,
        registration: RegistrationSnapshot,
    },
    // https://w3c.github.io/ServiceWorker/#reject-job-promise-algorithm
    Rejected {
        job: JobId,
        error: JobError,
    },
    // https://w3c.github.io/ServiceWorker/#unregister-algorithm — the boolean is the promise value.
    Unregistered {
        job: JobId,
        removed: bool,
    },
}

struct Worker {
    id: u64,
    script_url: Url,
    kind: WorkerType,
    state: WorkerState,
    skip_waiting: bool,
    running: bool,
}

struct Registration {
    scope: Url,
    script_url: Url,
    update_via_cache: UpdateViaCache,
    installing: Option<u64>,
    waiting: Option<u64>,
    active: Option<u64>,
}

impl Registration {
    // https://w3c.github.io/ServiceWorker/#get-newest-worker-algorithm
    fn newest(&self) -> Option<u64> {
        self.installing.or(self.waiting).or(self.active)
    }

    fn workers(&self) -> impl Iterator<Item = u64> {
        [self.installing, self.waiting, self.active]
            .into_iter()
            .flatten()
    }
}

enum JobKind {
    // https://w3c.github.io/ServiceWorker/#register-algorithm
    Register {
        script_url: Url,
        worker_type: WorkerType,
        update_via_cache: UpdateViaCache,
        had_newest: bool,
    },
    // https://w3c.github.io/ServiceWorker/#soft-update-algorithm
    Update {
        script_url: Url,
        worker_type: WorkerType,
        update_via_cache: UpdateViaCache,
    },
    // https://w3c.github.io/ServiceWorker/#unregister-algorithm
    Unregister,
}

struct Job {
    id: JobId,
    storage_key: StorageKey,
    scope: Url,
    kind: JobKind,
    worker: Option<u64>,
}

pub struct Registry {
    registrations: BTreeMap<(StorageKey, String), Registration>,
    workers: BTreeMap<u64, Worker>,
    queue: VecDeque<Job>,
    running: Option<Job>,
    actions: VecDeque<Action>,
    next_job: u64,
    next_worker: u64,
}

impl Default for Registry {
    fn default() -> Self {
        Self::new()
    }
}

impl Registry {
    #[must_use]
    pub fn new() -> Self {
        Self {
            registrations: BTreeMap::new(),
            workers: BTreeMap::new(),
            queue: VecDeque::new(),
            running: None,
            actions: VecDeque::new(),
            next_job: 1,
            next_worker: 1,
        }
    }

    #[must_use]
    pub fn next_action(&mut self) -> Option<Action> {
        if self.actions.is_empty() {
            self.start_next_job();
        }
        let action = self.actions.pop_front()?;
        if self.actions.is_empty() {
            self.start_next_job();
        }
        Some(action)
    }

    #[must_use]
    pub fn registrations(&self, storage_key: &StorageKey) -> Vec<RegistrationSnapshot> {
        self.registrations
            .iter()
            .filter(|(key, _)| &key.0 == storage_key)
            .map(|(_, registration)| self.registration_snapshot(registration))
            .collect()
    }

    // https://w3c.github.io/ServiceWorker/#scope-match-algorithm
    #[must_use]
    pub fn matching(&self, storage_key: &StorageKey, url: &Url) -> Option<RegistrationSnapshot> {
        let client = url.as_str();
        let mut best: Option<(&(StorageKey, String), &Registration)> = None;
        for (key, registration) in &self.registrations {
            if &key.0 != storage_key || !client.starts_with(&key.1) {
                continue;
            }
            if best.is_none_or(|(best_key, _)| key.1.len() > best_key.1.len()) {
                best = Some((key, registration));
            }
        }
        best.map(|(_, registration)| self.registration_snapshot(registration))
    }

    // https://w3c.github.io/ServiceWorker/#get-registration-algorithm
    #[must_use]
    pub fn registration(
        &self,
        storage_key: &StorageKey,
        scope: &Url,
    ) -> Option<RegistrationSnapshot> {
        self.registrations
            .get(&(storage_key.clone(), scope_key(scope)))
            .map(|registration| self.registration_snapshot(registration))
    }

    // https://w3c.github.io/ServiceWorker/#start-register-algorithm
    pub fn start_register(
        &mut self,
        storage_key: &StorageKey,
        referrer: &Url,
        input: RegisterInput,
    ) -> Result<RegisterOutcome, RegisterError> {
        let script_url = validate_url(&input.script_url).ok_or(RegisterError::InvalidUrl)?;
        let scope = match input.scope {
            Some(scope) => validate_url(&scope).ok_or(RegisterError::InvalidUrl)?,
            None => validate_url(
                &script_url
                    .join("./")
                    .map_err(|_| RegisterError::InvalidUrl)?,
            )
            .ok_or(RegisterError::InvalidUrl)?,
        };
        // https://w3c.github.io/ServiceWorker/#register-algorithm — potentially trustworthy and same-origin checks.
        if !trustworthy(&script_url)
            || !same_origin(&script_url, referrer)
            || !same_origin(&scope, referrer)
        {
            return Err(RegisterError::Security);
        }
        // https://w3c.github.io/ServiceWorker/#path-restriction — the register algorithm carries only the origin checks; browsers reject a scope outside serviceWorkerAllowed, which defaults to the script's directory and is otherwise the header the server sent. Fetching that header is not implemented.
        let allowed = match input.service_worker_allowed {
            Some(allowed) => {
                validate_url(&allowed).filter(|allowed| same_origin(allowed, &script_url))
            }
            None => None,
        };
        let scope_allowed = match &allowed {
            Some(allowed) => scope.path().starts_with(allowed.path()),
            None => scope_within_directory(script_url.path(), scope.path()),
        };
        if !scope_allowed {
            return Err(RegisterError::Security);
        }
        let key = (storage_key.clone(), scope_key(&scope));
        if let Some(registration) = self.registrations.get(&key) {
            let newest = registration.newest().and_then(|id| self.workers.get(&id));
            if let Some(newest) = newest
                && newest.script_url == script_url
                && newest.kind == input.worker_type
                && registration.update_via_cache == input.update_via_cache
            {
                return Ok(RegisterOutcome::Resolved(
                    self.registration_snapshot(registration),
                ));
            }
        } else {
            // https://w3c.github.io/ServiceWorker/#set-registration-algorithm
            self.registrations.insert(
                key.clone(),
                Registration {
                    scope: scope.clone(),
                    script_url: script_url.clone(),
                    update_via_cache: input.update_via_cache,
                    installing: None,
                    waiting: None,
                    active: None,
                },
            );
        }
        let had_newest = self
            .registrations
            .get(&key)
            .is_some_and(|registration| registration.newest().is_some());
        if let Some(registration) = self.registrations.get_mut(&key) {
            registration.script_url = script_url.clone();
        }
        let job = self.enqueue(Job {
            id: JobId(self.next_job),
            storage_key: storage_key.clone(),
            scope,
            kind: JobKind::Register {
                script_url,
                worker_type: input.worker_type,
                update_via_cache: input.update_via_cache,
                had_newest,
            },
            worker: None,
        });
        Ok(RegisterOutcome::Queued(job))
    }

    // https://w3c.github.io/ServiceWorker/#soft-update-algorithm
    pub fn update(&mut self, storage_key: &StorageKey, scope: &Url) -> Result<JobId, JobError> {
        let key = (storage_key.clone(), scope_key(scope));
        let Some(registration) = self.registrations.get(&key) else {
            return Err(JobError::NotFound);
        };
        let Some(newest) = registration.newest().and_then(|id| self.workers.get(&id)) else {
            return Err(JobError::NotFound);
        };
        let script_url = newest.script_url.clone();
        let worker_type = newest.kind;
        let update_via_cache = registration.update_via_cache;
        Ok(self.enqueue(Job {
            id: JobId(self.next_job),
            storage_key: storage_key.clone(),
            scope: scope.clone(),
            kind: JobKind::Update {
                script_url,
                worker_type,
                update_via_cache,
            },
            worker: None,
        }))
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — a profile load verifies an extension worker registration instead of reinstalling it, so install and activate never run again
    pub fn restore_active(
        &mut self,
        storage_key: &StorageKey,
        script_url: Url,
        scope: Url,
        worker_type: WorkerType,
    ) -> RegistrationSnapshot {
        let worker = self.allocate_worker(script_url.clone(), worker_type, WorkerState::Activated);
        let key = (storage_key.clone(), scope_key(&scope));
        self.registrations.insert(
            key.clone(),
            Registration {
                scope,
                script_url,
                update_via_cache: UpdateViaCache::Imports,
                installing: None,
                waiting: None,
                active: Some(worker),
            },
        );
        self.registration_snapshot(&self.registrations[&key])
    }

    // https://w3c.github.io/ServiceWorker/#unregister-algorithm
    pub fn unregister(&mut self, storage_key: &StorageKey, scope: &Url) -> JobId {
        self.enqueue(Job {
            id: JobId(self.next_job),
            storage_key: storage_key.clone(),
            scope: scope.clone(),
            kind: JobKind::Unregister,
            worker: None,
        })
    }

    // https://w3c.github.io/ServiceWorker/#update-algorithm — steps 8, 15-17 for the fetch and evaluation result.
    pub fn script_loaded(&mut self, job: JobId, loaded: bool) {
        let Some(mut running) = self.take_running(job) else {
            return;
        };
        let key = (running.storage_key.clone(), scope_key(&running.scope));
        let (update_via_cache, had_newest) = match &running.kind {
            JobKind::Register {
                update_via_cache,
                had_newest,
                ..
            } => (*update_via_cache, *had_newest),
            JobKind::Update {
                update_via_cache, ..
            } => (*update_via_cache, true),
            JobKind::Unregister => {
                self.running = Some(running);
                return;
            }
        };
        if !loaded {
            // https://w3c.github.io/ServiceWorker/#update-algorithm — step 8.2
            if let Some(worker) = running.worker {
                self.set_worker_state(worker, WorkerState::Redundant);
            }
            if !had_newest {
                self.registrations.remove(&key);
            }
            self.actions.push_back(Action::Rejected {
                job,
                error: JobError::Type,
            });
            self.finish(job);
            return;
        }
        let Some(worker) = running.worker else {
            self.finish(job);
            return;
        };
        running.worker = Some(worker);
        // https://w3c.github.io/ServiceWorker/#installation-algorithm — steps 4-6
        if let Some(registration) = self.registrations.get_mut(&key) {
            registration.installing = Some(worker);
            registration.update_via_cache = update_via_cache;
        }
        self.set_worker_state(worker, WorkerState::Installing);
        self.running = Some(running);
        let Some(registration) = self.registrations.get(&key) else {
            self.finish(job);
            return;
        };
        let snapshot = self.registration_snapshot(registration);
        self.actions.push_back(Action::Changed {
            storage_key: key.0.clone(),
            registration: snapshot.clone(),
        });
        self.actions.push_back(Action::Resolved {
            job,
            registration: snapshot.clone(),
        });
        // https://w3c.github.io/ServiceWorker/#installation-algorithm — step 9
        self.actions.push_back(Action::Install {
            worker,
            registration: snapshot,
        });
    }

    // https://w3c.github.io/ServiceWorker/#installation-algorithm — steps 10-21 — the worker reports the end of its install event, after the register job already resolved.
    pub fn install_finished(&mut self, worker: u64, success: bool) {
        let Some(running) = self.take_running_worker(worker) else {
            return;
        };
        let job = running.id;
        let key = (running.storage_key.clone(), scope_key(&running.scope));
        let Some(worker) = running.worker else {
            self.finish(job);
            return;
        };
        let had_newest = match &running.kind {
            JobKind::Register { had_newest, .. } => *had_newest,
            JobKind::Update { .. } => true,
            JobKind::Unregister => false,
        };
        if !self.registrations.contains_key(&key) {
            self.finish(job);
            return;
        }
        if !success {
            // https://w3c.github.io/ServiceWorker/#installation-algorithm — step 11
            self.set_worker_state(worker, WorkerState::Redundant);
            if let Some(registration) = self.registrations.get_mut(&key) {
                registration.installing = None;
            }
            if !had_newest {
                self.registrations.remove(&key);
                self.actions.push_back(Action::Gone {
                    storage_key: key.0.clone(),
                    scope: key.1.clone(),
                });
            } else if let Some(registration) = self.registrations.get(&key) {
                self.actions.push_back(Action::Changed {
                    storage_key: key.0.clone(),
                    registration: self.registration_snapshot(registration),
                });
            }
            self.finish(job);
            return;
        }
        // https://w3c.github.io/ServiceWorker/#installation-algorithm — steps 15-18
        let previous = self
            .registrations
            .get_mut(&key)
            .and_then(|registration| registration.waiting.take());
        if let Some(previous) = previous {
            self.set_worker_state(previous, WorkerState::Redundant);
            self.actions
                .push_back(Action::Terminate { worker: previous });
        }
        if let Some(registration) = self.registrations.get_mut(&key) {
            registration.installing = None;
            registration.waiting = Some(worker);
        }
        self.set_worker_state(worker, WorkerState::Installed);
        if let Some(registration) = self.registrations.get(&key) {
            self.actions.push_back(Action::Changed {
                storage_key: key.0.clone(),
                registration: self.registration_snapshot(registration),
            });
        }
        self.finish(job);
        // https://w3c.github.io/ServiceWorker/#installation-algorithm — step 21
        self.try_activate(&key);
    }

    // https://w3c.github.io/ServiceWorker/#activation-algorithm — step 11
    pub fn activate_finished(&mut self, worker: u64) {
        let Some(entry) = self
            .registrations
            .iter()
            .find(|(_, registration)| registration.active == Some(worker))
            .map(|(key, _)| key.clone())
        else {
            return;
        };
        self.set_worker_state(worker, WorkerState::Activated);
        if let Some(registration) = self.registrations.get(&entry) {
            self.actions.push_back(Action::Changed {
                storage_key: entry.0.clone(),
                registration: self.registration_snapshot(registration),
            });
        }
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-global-scope-skipwaiting
    pub fn skip_waiting(&mut self, worker: u64) {
        if let Some(record) = self.workers.get_mut(&worker) {
            record.skip_waiting = true;
        }
        let Some(entry) = self
            .registrations
            .iter()
            .find(|(_, registration)| {
                registration.installing == Some(worker) || registration.waiting == Some(worker)
            })
            .map(|(key, _)| key.clone())
        else {
            return;
        };
        let installing = self
            .registrations
            .get(&entry)
            .is_some_and(|registration| registration.installing.is_some());
        if !installing {
            self.try_activate(&entry);
        }
    }

    // https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm — the browser tracks which worker owns the running global object.
    pub fn worker_started(&mut self, worker: u64) {
        if let Some(worker) = self.workers.get_mut(&worker) {
            worker.running = true;
        }
    }

    // https://w3c.github.io/ServiceWorker/#terminate-service-worker-algorithm
    pub fn worker_stopped(&mut self, worker: u64) {
        if let Some(worker) = self.workers.get_mut(&worker) {
            worker.running = false;
        }
    }

    #[must_use]
    pub fn is_running(&self, worker: u64) -> bool {
        self.workers
            .get(&worker)
            .is_some_and(|worker| worker.running)
    }

    // https://w3c.github.io/ServiceWorker/#get-newest-worker-algorithm
    #[must_use]
    pub fn active_worker(&self, storage_key: &StorageKey, scope: &Url) -> Option<WorkerSnapshot> {
        let registration = self
            .registrations
            .get(&(storage_key.clone(), scope_key(scope)))?;
        registration
            .active
            .and_then(|id| self.workers.get(&id))
            .map(|worker| WorkerSnapshot {
                id: worker.id,
                script_url: worker.script_url.to_string(),
                worker_type: worker.kind,
                state: worker.state,
            })
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — the task queue knows which extension a worker belongs to from its registration scope
    #[must_use]
    pub fn worker_storage_key(&self, worker: u64) -> Option<&StorageKey> {
        self.registrations
            .iter()
            .find(|(_, registration)| registration.workers().any(|id| id == worker))
            .map(|(key, _)| &key.0)
    }

    // https://w3c.github.io/ServiceWorker/#serviceworker-interface
    #[must_use]
    pub fn worker(&self, id: u64) -> Option<WorkerSnapshot> {
        self.workers.get(&id).map(|worker| WorkerSnapshot {
            id: worker.id,
            script_url: worker.script_url.to_string(),
            worker_type: worker.kind,
            state: worker.state,
        })
    }

    // https://w3c.github.io/ServiceWorker/#try-activate-algorithm — when an active worker loses its last controlled client, a waiting worker on that registration activates without skipWaiting.
    pub fn try_activate_uncontrolled(&mut self, storage_key: &StorageKey, scope: &str) {
        let key = (storage_key.clone(), scope.to_owned());
        let Some(registration) = self.registrations.get(&key) else {
            return;
        };
        let (Some(previous), Some(waiting)) = (registration.active, registration.waiting) else {
            return;
        };
        self.actions
            .push_back(Action::Terminate { worker: previous });
        self.set_worker_state(previous, WorkerState::Redundant);
        self.activate(&key, waiting);
    }

    // https://w3c.github.io/ServiceWorker/#try-activate-algorithm
    fn try_activate(&mut self, key: &(StorageKey, String)) {
        let Some(registration) = self.registrations.get(key) else {
            return;
        };
        let Some(waiting) = registration.waiting else {
            return;
        };
        let skip = self
            .workers
            .get(&waiting)
            .is_some_and(|worker| worker.skip_waiting);
        match registration.active {
            // https://w3c.github.io/ServiceWorker/#try-activate-algorithm — step 3
            None => self.activate(key, waiting),
            Some(previous) if skip => {
                // https://w3c.github.io/ServiceWorker/#activation-algorithm — steps 2-5
                self.actions
                    .push_back(Action::Terminate { worker: previous });
                self.set_worker_state(previous, WorkerState::Redundant);
                self.activate(key, waiting);
            }
            Some(_) => {}
        }
    }

    fn activate(&mut self, key: &(StorageKey, String), worker: u64) {
        if self
            .registrations
            .get(key)
            .is_none_or(|registration| registration.waiting != Some(worker))
        {
            return;
        }
        // https://w3c.github.io/ServiceWorker/#activation-algorithm — steps 3-5
        if let Some(registration) = self.registrations.get_mut(key) {
            registration.active = Some(worker);
            registration.waiting = None;
        }
        self.set_worker_state(worker, WorkerState::Activating);
        let Some(registration) = self.registrations.get(key) else {
            return;
        };
        let snapshot = self.registration_snapshot(registration);
        self.actions.push_back(Action::Changed {
            storage_key: key.0.clone(),
            registration: snapshot.clone(),
        });
        self.actions.push_back(Action::Activate {
            worker,
            registration: snapshot,
        });
    }

    fn set_worker_state(&mut self, worker: u64, state: WorkerState) {
        if let Some(worker) = self.workers.get_mut(&worker) {
            worker.state = state;
        }
    }

    fn allocate_worker(
        &mut self,
        script_url: Url,
        worker_type: WorkerType,
        state: WorkerState,
    ) -> u64 {
        let id = self.next_worker;
        self.next_worker += 1;
        self.workers.insert(
            id,
            Worker {
                id,
                script_url,
                kind: worker_type,
                state,
                skip_waiting: false,
                running: false,
            },
        );
        id
    }

    fn enqueue(&mut self, mut job: Job) -> JobId {
        job.id = JobId(self.next_job);
        self.next_job += 1;
        let id = job.id;
        self.queue.push_back(job);
        id
    }

    fn start_next_job(&mut self) {
        if self.running.is_some() {
            return;
        }
        let Some(mut job) = self.queue.pop_front() else {
            return;
        };
        let id = job.id;
        let key = (job.storage_key.clone(), scope_key(&job.scope));
        let fetched = match &job.kind {
            JobKind::Register {
                script_url,
                worker_type,
                update_via_cache,
                ..
            }
            | JobKind::Update {
                script_url,
                worker_type,
                update_via_cache,
            } => {
                let worker =
                    self.allocate_worker(script_url.clone(), *worker_type, WorkerState::Parsed);
                // https://w3c.github.io/ServiceWorker/#update-algorithm — step 8 reads the mode of the registration, but the WPT for updateViaCache expects the mode of the job.
                let action = Action::FetchScript {
                    job: id,
                    worker,
                    script_url: script_url.clone(),
                    scope: key.1.clone(),
                    worker_type: *worker_type,
                    update_via_cache: *update_via_cache,
                };
                Some((worker, action))
            }
            JobKind::Unregister => None,
        };
        if let Some((worker, action)) = fetched {
            job.worker = Some(worker);
            self.running = Some(job);
            self.actions.push_back(action);
            return;
        }
        let workers: Vec<u64> = self
            .registrations
            .get(&key)
            .map_or_else(Vec::new, |registration| registration.workers().collect());
        let removed = self.registrations.remove(&key).is_some();
        for worker in workers {
            self.actions.push_back(Action::Terminate { worker });
        }
        self.actions
            .push_back(Action::Unregistered { job: id, removed });
        if removed {
            self.actions.push_back(Action::Gone {
                storage_key: key.0.clone(),
                scope: key.1.clone(),
            });
        }
        self.finish(id);
    }

    fn finish(&mut self, job: JobId) {
        if self
            .running
            .as_ref()
            .is_some_and(|running| running.id == job)
        {
            self.running = None;
        }
    }

    fn take_running_worker(&mut self, worker: u64) -> Option<Job> {
        if self
            .running
            .as_ref()
            .is_some_and(|running| running.worker == Some(worker))
        {
            self.running.take()
        } else {
            None
        }
    }

    fn take_running(&mut self, job: JobId) -> Option<Job> {
        if self
            .running
            .as_ref()
            .is_some_and(|running| running.id == job)
        {
            self.running.take()
        } else {
            None
        }
    }

    fn registration_snapshot(&self, registration: &Registration) -> RegistrationSnapshot {
        let worker = |id: Option<u64>| {
            id.and_then(|id| self.workers.get(&id))
                .map(|worker| WorkerSnapshot {
                    id: worker.id,
                    script_url: worker.script_url.to_string(),
                    worker_type: worker.kind,
                    state: worker.state,
                })
        };
        RegistrationSnapshot {
            scope: scope_key(&registration.scope),
            script_url: registration.script_url.to_string(),
            update_via_cache: registration.update_via_cache,
            installing: worker(registration.installing),
            waiting: worker(registration.waiting),
            active: worker(registration.active),
        }
    }
}

// https://w3c.github.io/ServiceWorker/#validate-and-normalize-a-service-worker-url-algorithm
// https://w3c.github.io/ServiceWorker/#path-restriction — the scope's path must continue the script's directory with a separator, so the directory without its trailing slash does not match.
fn scope_within_directory(script_path: &str, scope_path: &str) -> bool {
    let Some((directory, _)) = script_path.rsplit_once('/') else {
        return false;
    };
    if directory.is_empty() {
        return scope_path.starts_with('/');
    }
    scope_path
        .strip_prefix(directory)
        .is_some_and(|rest| rest.starts_with('/'))
}

fn validate_url(url: &Url) -> Option<Url> {
    let mut url = url.clone();
    url.set_fragment(None);
    // https://developer.chrome.com/docs/extensions/develop/concepts/service-workers — an extension origin is a secure context with its own scheme.
    if !matches!(
        url.scheme(),
        "http" | "https" | "chrome-extension" | "moz-extension"
    ) {
        return None;
    }
    let path = url.path().to_ascii_lowercase();
    if path.contains("%2f") || path.contains("%5c") {
        return None;
    }
    if !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    Some(url)
}

// https://w3c.github.io/ServiceWorker/#dfn-scope-url
fn scope_key(scope: &Url) -> String {
    let mut scope = scope.clone();
    scope.set_fragment(None);
    scope.to_string()
}

// https://url.spec.whatwg.org/#origin — the URL parser leaves a non-special scheme's origin opaque, so an extension URL compares by scheme and host.
fn same_origin(left: &Url, right: &Url) -> bool {
    if let Some(key) = extension_origin(left) {
        return extension_origin(right) == Some(key);
    }
    left.origin() == right.origin()
}

fn extension_origin(url: &Url) -> Option<(String, String)> {
    if !matches!(url.scheme(), "chrome-extension" | "moz-extension") {
        return None;
    }
    url.host_str()
        .map(|host| (url.scheme().to_owned(), host.to_owned()))
}

// https://w3c.github.io/webappsec-secure-contexts/#potentially-trustworthy-origin
fn trustworthy(url: &Url) -> bool {
    if matches!(url.scheme(), "chrome-extension" | "moz-extension") {
        return true;
    }
    let url::Origin::Tuple(scheme, host, _) = url.origin() else {
        return false;
    };
    if matches!(scheme.as_str(), "https" | "wss") {
        return true;
    }
    match host {
        url::Host::Domain(host) => {
            let host = host.trim_end_matches('.').to_ascii_lowercase();
            host == "localhost" || host.ends_with(".localhost")
        }
        url::Host::Ipv4(address) => address.is_loopback(),
        url::Host::Ipv6(address) => address.is_loopback(),
    }
}

// https://w3c.github.io/ServiceWorker/#service-worker-client-concept — a client is one document; the manager mints an opaque id and keeps the renderer, assignment and frame behind it.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ClientId(String);

impl ClientId {
    #[must_use]
    pub fn new(raw: impl Into<String>) -> Self {
        Self(raw.into())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

// https://w3c.github.io/ServiceWorker/#service-worker-client-concept
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceWorkerClient {
    pub id: ClientId,
    pub url: String,
}

// https://w3c.github.io/ServiceWorker/#clients-interface — the browser's record of one client a worker can name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClientInfo {
    pub id: ClientId,
    pub url: String,
    #[serde(rename = "type")]
    pub client_type: String,
    pub frame_type: String,
    // https://w3c.github.io/ServiceWorker/#client-interface — only window clients report a visibility state and focus.
    pub visibility_state: Option<String>,
    pub focused: Option<bool>,
}

// https://w3c.github.io/ServiceWorker/#service-worker-client-concept — creating a client fixes its controller: the active worker of the registration whose scope matches its URL, if any.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisteredClient {
    pub info: ClientInfo,
    pub controller: Option<WorkerSnapshot>,
    pub scope: Option<String>,
}

// https://w3c.github.io/ServiceWorker/#extendableevent-interface — the browser sends every renderer and worker event through this one type.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ServiceWorkerEvent {
    // https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm
    Start {
        worker: u64,
        script_url: String,
        scope: String,
        worker_type: WorkerType,
        script_fetch: ScriptFetch,
    },
    // https://w3c.github.io/ServiceWorker/#installation-algorithm — step 10
    Install {
        worker: u64,
        registration: RegistrationSnapshot,
    },
    // https://w3c.github.io/ServiceWorker/#activation-algorithm — step 9
    Activate {
        worker: u64,
        registration: RegistrationSnapshot,
    },
    // https://w3c.github.io/ServiceWorker/#post-message-steps
    Message {
        worker: u64,
        data: String,
        client: ServiceWorkerClient,
        // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport — transferred ports ride the message as browser-owned tokens naming the sender's client.
        ports: Vec<String>,
    },
    // https://w3c.github.io/ServiceWorker/#terminate-service-worker-algorithm
    Terminate {
        worker: u64,
    },
    // https://w3c.github.io/ServiceWorker/#update-worker-state-algorithm
    Changed {
        registration: RegistrationSnapshot,
    },
    // https://w3c.github.io/ServiceWorker/#clear-registration-algorithm
    Gone {
        scope: String,
    },
    // https://w3c.github.io/ServiceWorker/#resolve-job-promise-algorithm
    Resolved {
        job: u64,
        registration: RegistrationSnapshot,
    },
    // https://w3c.github.io/ServiceWorker/#reject-job-promise-algorithm
    Rejected {
        job: u64,
        error: JobError,
    },
    // https://w3c.github.io/ServiceWorker/#unregister-algorithm
    Unregistered {
        job: u64,
        removed: bool,
    },
    // https://w3c.github.io/ServiceWorker/#client-postmessage
    ClientMessage {
        client: ServiceWorkerClient,
        data: String,
        worker: WorkerSnapshot,
        ports: Vec<String>,
    },
    // https://w3c.github.io/ServiceWorker/#clients-claim-algorithm — claiming a client replaces its controller.
    ControllerChanged {
        client: ServiceWorkerClient,
        worker: Option<WorkerSnapshot>,
    },
    // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport — a transferred port's messages relay through the browser to the client that sent it.
    PortMessage {
        token: String,
        data: String,
        // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport — the transferred endpoint in the receiving renderer, whose peer is the port that receives.
        endpoint: Option<u64>,
    },
}
