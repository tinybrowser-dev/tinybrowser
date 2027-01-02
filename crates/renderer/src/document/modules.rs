// https://html.spec.whatwg.org/multipage/webappapis.html#fetch-a-module-script-tree
// https://html.spec.whatwg.org/multipage/webappapis.html#fetching-the-descendants-of-a-module-script

use std::collections::{HashMap, HashSet};
use std::time::Instant;

use url::Url;

use super::{DialContext, Document, QueuedDial, Task};
use crate::dom::tree::NodeId;
use crate::js::modules::{
    FetchedModule, ModuleError, ModuleFetchInputs, ModuleKey, ModuleType, module_fetch_inputs,
};
use crate::protocol::{DialOutcome, ResponseBody};
use crate::task_queue::{RealmId, TaskSource};

use crate::js::world;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub(crate) struct ModuleJobId(u64);

#[derive(Default)]
pub(super) struct ModuleFetches {
    next: u64,
    jobs: HashMap<ModuleJobId, ModuleJob>,
    // https://html.spec.whatwg.org/multipage/webappapis.html#module-map
    flights: HashMap<ModuleKey, Vec<ModuleJobId>>,
}

impl ModuleFetches {
    // https://html.spec.whatwg.org/multipage/webappapis.html#module-map
    pub(super) fn is_fetching(&self, key: &ModuleKey) -> bool {
        self.flights.contains_key(key)
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
    pub(super) fn pending_script_elements(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.jobs.values().filter_map(|job| match job.continuation {
            ModuleContinuation::Deferred { element }
            | ModuleContinuation::DynamicScript { element } => Some(element),
            ModuleContinuation::Preload { .. } | ModuleContinuation::Import { .. } => None,
        })
    }
}

struct ModuleJob {
    realm: RealmId,
    inputs: ModuleFetchInputs,
    continuation: ModuleContinuation,
    element: Option<NodeId>,
    key: ModuleKey,
    // https://url.spec.whatwg.org/#concept-url-blob-entry
    entry: Option<crate::protocol::BlobRecord>,
    delays_load: bool,
    stack: Vec<ModuleRequest>,
    visited: HashSet<ModuleKey>,
    waiting: HashSet<ModuleKey>,
}

struct ModuleRequest {
    key: ModuleKey,
    referrer: Url,
    referrer_policy: net::ReferrerPolicy,
    root: bool,
}

pub(super) enum ModuleContinuation {
    Deferred {
        element: NodeId,
    },
    DynamicScript {
        element: NodeId,
    },
    Preload {
        element: NodeId,
    },
    Import {
        realm: RealmId,
        token: rquickjs::Persistent<rquickjs::Value<'static>>,
        basename: String,
        specifier: String,
        module_type: ModuleType,
    },
}

pub(super) enum ModuleRoot {
    // https://url.spec.whatwg.org/#concept-url-blob-entry
    External(ModuleKey, Option<crate::protocol::BlobRecord>),
    Inline {
        name: Url,
        source: String,
        base_url: Url,
        line: u32,
    },
}

enum ModuleStep {
    Declare(ModuleKey),
    Immediate {
        key: ModuleKey,
        root: bool,
    },
    Failed(ModuleError),
    Fetch {
        key: ModuleKey,
        referrer: Url,
        referrer_policy: net::ReferrerPolicy,
        root: bool,
    },
    Done,
    Wait,
}

impl Document {
    // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-a-single-module-script
    pub(super) fn start_module_job(
        &mut self,
        realm: RealmId,
        inputs: ModuleFetchInputs,
        continuation: ModuleContinuation,
        element: Option<NodeId>,
        root: ModuleRoot,
        root_checked: bool,
    ) {
        let key = match &root {
            ModuleRoot::External(key, _) => key.clone(),
            ModuleRoot::Inline { name, .. } => ModuleKey::new(name.clone(), ModuleType::JavaScript),
        };
        let delays_load = !matches!(
            continuation,
            ModuleContinuation::Import { .. } | ModuleContinuation::Preload { .. }
        );
        let entry = match &root {
            ModuleRoot::External(_, entry) => entry.clone(),
            ModuleRoot::Inline { .. } => None,
        };
        if let ModuleRoot::Inline {
            name,
            source,
            base_url,
            line,
        } = root
        {
            let referrer_policy = inputs.referrer_policy;
            let credentials = inputs.credentials;
            let nonce = inputs.nonce.clone();
            let world = self.world.borrow();
            let mut doc = world.doc_mut();
            let requests = doc
                .state
                .module_map
                .get(&key)
                .and_then(|module| module.requests.clone());
            doc.state.module_map.insert(
                ModuleKey::new(name, ModuleType::JavaScript),
                FetchedModule {
                    source: source.into_bytes(),
                    base_url,
                    referrer_policy,
                    credentials,
                    nonce,
                    base_line: line,
                    inline: true,
                    requests,
                    error: None,
                },
            );
        }
        let id = ModuleJobId(self.module_fetches.next);
        self.module_fetches.next = self.module_fetches.next.wrapping_add(1);
        let root_request = !matches!(continuation, ModuleContinuation::Import { .. });
        let stack_referrer = inputs.referrer.clone();
        let stack_referrer_policy = inputs.referrer_policy;
        self.module_fetches.jobs.insert(
            id,
            ModuleJob {
                realm,
                inputs,
                continuation,
                element,
                key: key.clone(),
                entry,
                delays_load,
                stack: vec![ModuleRequest {
                    key,
                    referrer: stack_referrer,
                    referrer_policy: stack_referrer_policy,
                    root: root_request,
                }],
                visited: HashSet::new(),
                waiting: HashSet::new(),
            },
        );
        self.advance_module_job(id, root_checked);
    }

    fn advance_module_job(&mut self, id: ModuleJobId, root_checked: bool) {
        loop {
            let step = self.next_module_step(id);
            match step {
                ModuleStep::Declare(key) => {
                    if let Err(error) = self.expand_module_job(id, &key) {
                        self.store_module_error(&key, &error);
                        self.fail_module_job(id, &error);
                        return;
                    }
                }
                ModuleStep::Immediate { key, root } => {
                    let allowed = root && root_checked || self.module_request_allowed(id, &key);
                    if !allowed {
                        self.fail_module_job(id, &ModuleError::Fetch);
                        return;
                    }
                    if self.load_immediate_module(id, &key).is_err() {
                        self.fail_module_job(id, &ModuleError::Fetch);
                        return;
                    }
                    if let Err(error) = self.expand_module_job(id, &key) {
                        self.store_module_error(&key, &error);
                        self.fail_module_job(id, &error);
                        return;
                    }
                }
                ModuleStep::Failed(error) => {
                    self.fail_module_job(id, &error);
                    return;
                }
                ModuleStep::Fetch {
                    key,
                    referrer,
                    referrer_policy,
                    root,
                } => {
                    if self
                        .start_module_fetch(
                            id,
                            &key,
                            &referrer,
                            referrer_policy,
                            root,
                            root_checked,
                        )
                        .is_err()
                    {
                        self.fail_module_job(id, &ModuleError::Fetch);
                        return;
                    }
                }
                ModuleStep::Done => {
                    self.finish_module_job_by_id(id, None);
                    return;
                }
                ModuleStep::Wait => return,
            }
        }
    }

    fn next_module_step(&mut self, id: ModuleJobId) -> ModuleStep {
        let Some(job) = self.module_fetches.jobs.get_mut(&id) else {
            return ModuleStep::Done;
        };
        loop {
            let Some(request) = job.stack.pop() else {
                return if job.waiting.is_empty() {
                    ModuleStep::Done
                } else {
                    ModuleStep::Wait
                };
            };
            if job.visited.contains(&request.key) {
                continue;
            }
            // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-the-descendants-of-and-link-a-module-script
            if job.waiting.contains(&request.key) {
                continue;
            }
            // https://html.spec.whatwg.org/multipage/webappapis.html#concept-script-error-to-rethrow
            let stored_error = self
                .world
                .borrow()
                .doc()
                .state
                .module_map
                .error(&request.key);
            if let Some(error) = stored_error {
                return ModuleStep::Failed(error);
            }
            let entry = {
                let world = self.world.borrow();
                let doc = world.doc();
                doc.state.module_map.get(&request.key).map(|module| {
                    (
                        module.requests.clone(),
                        module.base_url.clone(),
                        module.referrer_policy,
                    )
                })
            };
            match entry {
                Some((Some(requests), base_url, referrer_policy)) => {
                    job.visited.insert(request.key);
                    push_module_requests(&mut job.stack, requests, &base_url, referrer_policy);
                }
                Some((None, _, _)) => {
                    job.visited.insert(request.key.clone());
                    return ModuleStep::Declare(request.key);
                }
                None if request.key.url.scheme() == "data"
                    || request.key.url.scheme() == "blob" =>
                {
                    job.visited.insert(request.key.clone());
                    return ModuleStep::Immediate {
                        key: request.key,
                        root: request.root,
                    };
                }
                None => {
                    return ModuleStep::Fetch {
                        key: request.key,
                        referrer: request.referrer,
                        referrer_policy: request.referrer_policy,
                        root: request.root,
                    };
                }
            }
        }
    }

    fn expand_module_job(&mut self, id: ModuleJobId, key: &ModuleKey) -> Result<(), ModuleError> {
        let realm = self
            .module_fetches
            .jobs
            .get(&id)
            .ok_or_else(engine_declaration_error)?
            .realm;
        self.declare_module_requests(realm, key)?;
        let (requests, base_url, referrer_policy) = {
            let world = self.world.borrow();
            let doc = world.doc();
            let module = doc
                .state
                .module_map
                .get(key)
                .ok_or_else(engine_declaration_error)?;
            (
                module.requests.clone().unwrap_or_default(),
                module.base_url.clone(),
                module.referrer_policy,
            )
        };
        let job = self
            .module_fetches
            .jobs
            .get_mut(&id)
            .ok_or_else(engine_declaration_error)?;
        push_module_requests(&mut job.stack, requests, &base_url, referrer_policy);
        Ok(())
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#module-type-allowed
    fn module_mime_allowed(key: &ModuleKey, content_type: Option<&str>) -> bool {
        match key.module_type {
            ModuleType::JavaScript => crate::js::javascript_module_mime(content_type),
            ModuleType::Json => crate::js::json_module_mime(content_type),
        }
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-a-single-module-script
    fn start_module_fetch(
        &mut self,
        id: ModuleJobId,
        key: &ModuleKey,
        referrer: &Url,
        referrer_policy: net::ReferrerPolicy,
        root: bool,
        root_checked: bool,
    ) -> Result<(), ()> {
        let url = &key.url;
        if !matches!(
            url.scheme(),
            "http" | "https" | web_origin::EXTENSION_SCHEME
        ) {
            return Err(());
        }
        let (inputs, delays_load) = {
            let Some(job) = self.module_fetches.jobs.get(&id) else {
                return Err(());
            };
            (job.inputs.clone(), job.delays_load)
        };
        // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-the-descendants-of-and-link-a-module-script
        if let Some(waiters) = self.module_fetches.flights.get_mut(key) {
            waiters.push(id);
            if let Some(job) = self.module_fetches.jobs.get_mut(&id) {
                job.waiting.insert(key.clone());
            }
            return Ok(());
        }
        let allowed = root && root_checked || self.module_request_allowed(id, key);
        if !allowed {
            return Err(());
        }
        let mut request = if root {
            inputs.root_request(url, key.module_type)
        } else {
            inputs.child_request(url, referrer, referrer_policy, key.module_type)
        };
        request.integrity = {
            let world = self.world.borrow();
            world.doc().import_map.integrity(url)
        };
        let dial = QueuedDial {
            context: DialContext::ModuleScript {
                job: id,
                key: key.clone(),
                delays_load,
            },
            req: request,
            started: Instant::now(),
            ancestors: Vec::new(),
        };
        self.queue_dial(dial);
        self.module_fetches
            .flights
            .entry(key.clone())
            .or_default()
            .push(id);
        if let Some(job) = self.module_fetches.jobs.get_mut(&id) {
            job.waiting.insert(key.clone());
        }
        Ok(())
    }

    // https://w3c.github.io/webappsec-csp/#should-block-request
    fn module_request_allowed(&mut self, id: ModuleJobId, key: &ModuleKey) -> bool {
        let Some((element, inputs)) = self
            .module_fetches
            .jobs
            .get(&id)
            .map(|job| (job.element, job.inputs.clone()))
        else {
            return false;
        };
        let violations = {
            let world = self.world.borrow();
            let doc = world.doc();
            inputs.csp.check_request(net::csp::RequestCheck {
                origin: &inputs.initiator,
                document_url: &doc.document_url,
                request_url: &key.url,
                destination: inputs.destination_for(key.module_type),
                script: Some(net::csp::ScriptRequest {
                    nonce: &inputs.nonce,
                    parser_inserted: false,
                    integrity: "",
                }),
            })
        };
        if !violations.is_empty()
            && let Some(target) = element.or_else(|| self.document_node())
        {
            self.fire_csp_violations(target, &violations);
        }
        !net::csp::blocks(&violations)
    }

    fn load_immediate_module(&mut self, id: ModuleJobId, key: &ModuleKey) -> Result<(), ()> {
        let url = &key.url;
        let Some((referrer_policy, credentials, nonce)) =
            self.module_fetches.jobs.get(&id).map(|job| {
                (
                    job.inputs.referrer_policy,
                    job.inputs.credentials,
                    job.inputs.nonce.clone(),
                )
            })
        else {
            return Err(());
        };
        let entry = self
            .module_fetches
            .jobs
            .get(&id)
            .filter(|job| job.key == *key)
            .and_then(|job| job.entry.clone());
        let source = {
            let world = self.world.borrow();
            match url.scheme() {
                // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-a-single-module-script
                "blob" => entry
                    .or_else(|| world.object_url(url.as_str()))
                    .filter(|record| Self::module_mime_allowed(key, Some(&record.content_type)))
                    .map(|record| record.contents),
                "data" => {
                    // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-a-single-module-script
                    crate::engine::decode_data_url_bounded(url.as_str())
                        .filter(|(content_type, _)| {
                            Self::module_mime_allowed(key, Some(content_type))
                        })
                        .map(|(_, body)| body)
                }
                _ => None,
            }
        };
        let Some(source) = source else {
            return Err(());
        };
        let world = self.world.borrow();
        let mut doc = world.doc_mut();
        doc.state.module_map.insert(
            key.clone(),
            FetchedModule {
                source,
                base_url: url.clone(),
                referrer_policy,
                credentials,
                nonce,
                base_line: 0,
                inline: false,
                requests: None,
                error: None,
            },
        );
        Ok(())
    }

    fn declare_module_requests(
        &mut self,
        realm: RealmId,
        key: &ModuleKey,
    ) -> Result<(), ModuleError> {
        self.realm_js(realm)
            .ok_or_else(engine_declaration_error)?
            .declare_module(&key.name())
            .map(|_| ())
    }

    pub(super) fn realm_js(&self, realm: RealmId) -> Option<&crate::js::JsRealm> {
        if self.world.borrow().realm_id() == realm {
            self.js.get()
        } else {
            self.isolated_js.get(&realm).map(|(_, js)| js)
        }
    }

    pub(super) fn finish_module_fetch(
        &mut self,
        id: ModuleJobId,
        key: &ModuleKey,
        outcome: DialOutcome,
    ) {
        let request_url = &key.url;
        let Some(jobs) = self.module_fetches.flights.remove(key) else {
            return;
        };
        if !jobs.contains(&id) {
            return;
        }
        let Some((element, destination, credentials, nonce, fallback_referrer_policy)) =
            self.module_fetches.jobs.get(&id).map(|job| {
                (
                    job.element,
                    job.inputs.destination_for(key.module_type),
                    job.inputs.credentials,
                    job.inputs.nonce.clone(),
                    job.inputs.referrer_policy,
                )
            })
        else {
            return;
        };
        let blocked = outcome.final_url != *request_url
            && self.response_url_blocked(&outcome.final_url, request_url, destination, element);
        let ResponseBody::Bytes(source) = outcome.body else {
            self.fail_module_jobs(&jobs, &ModuleError::Fetch);
            return;
        };
        if blocked
            || !(200..300).contains(&outcome.status)
            || !Self::module_mime_allowed(key, outcome.content_type.as_deref())
        {
            self.fail_module_jobs(&jobs, &ModuleError::Fetch);
            return;
        }
        let referrer_policy = net::ReferrerPolicy::from_header(
            outcome
                .headers
                .iter()
                .filter(|(header, _)| header.eq_ignore_ascii_case("referrer-policy"))
                .map(|(_, value)| value.as_str()),
        )
        .unwrap_or(fallback_referrer_policy);
        {
            let world = self.world.borrow();
            let mut doc = world.doc_mut();
            doc.state.module_map.insert(
                key.clone(),
                FetchedModule {
                    source,
                    base_url: outcome.final_url.clone(),
                    referrer_policy,
                    credentials,
                    nonce,
                    base_line: 0,
                    inline: false,
                    requests: None,
                    error: None,
                },
            );
        }
        for job_id in &jobs {
            if let Some(job) = self.module_fetches.jobs.get_mut(job_id) {
                job.waiting.remove(key);
                let referrer = job.inputs.referrer.clone();
                let referrer_policy = job.inputs.referrer_policy;
                job.stack.push(ModuleRequest {
                    key: key.clone(),
                    referrer,
                    referrer_policy,
                    root: false,
                });
            }
        }
        for job_id in jobs {
            self.advance_module_job(job_id, false);
        }
    }

    pub(super) fn fail_module_job(&mut self, id: ModuleJobId, error: &ModuleError) {
        let Some(job) = self.module_fetches.jobs.get(&id) else {
            return;
        };
        let keys: Vec<ModuleKey> = job.waiting.iter().cloned().collect();
        let mut jobs = vec![id];
        for key in keys {
            if let Some(mut waiters) = self.module_fetches.flights.remove(&key) {
                jobs.append(&mut waiters);
            }
        }
        let jobs: HashSet<ModuleJobId> = jobs.into_iter().collect();
        self.fail_module_jobs(&jobs.into_iter().collect::<Vec<_>>(), error);
    }

    fn fail_module_jobs(&mut self, jobs: &[ModuleJobId], error: &ModuleError) {
        for id in jobs {
            self.finish_module_job_by_id(*id, Some(error.clone()));
        }
    }

    fn finish_module_job_by_id(&mut self, id: ModuleJobId, error: Option<ModuleError>) {
        let Some(job) = self.module_fetches.jobs.remove(&id) else {
            return;
        };
        self.module_fetches.flights.retain(|_, jobs| {
            jobs.retain(|job| *job != id);
            !jobs.is_empty()
        });
        if let Some(error) = &error {
            // https://html.spec.whatwg.org/multipage/webappapis.html#concept-script-error-to-rethrow
            self.store_module_error(&job.key, error);
        }
        self.finish_module_job(job, error);
        // https://html.spec.whatwg.org/multipage/webappapis.html#run-a-module-script
        self.retry_pending_module_evals();
        self.maybe_finish_document_end();
    }

    fn finish_module_job(&mut self, job: ModuleJob, error: Option<ModuleError>) {
        match job.continuation {
            ModuleContinuation::Deferred { element } => {
                self.settle_deferred_module(element, job.key, error.as_ref());
            }
            ModuleContinuation::DynamicScript { element } => {
                if !self.element_in_document(element) {
                    return;
                }
                match error {
                    // https://html.spec.whatwg.org/multipage/webappapis.html#concept-script-error-to-rethrow
                    Some(ModuleError::Script(_)) => {
                        self.record_event(crate::protocol::RendererEvent::ScriptFailed);
                        self.report_module_error(&job.key);
                        // https://html.spec.whatwg.org/multipage/scripting.html#execute-the-script-block
                        if self.module_script_from_external_file(element) {
                            self.tasks
                                .push(TaskSource::DomManipulation, Task::NodeLoad(element));
                        }
                        self.adopt_js_work();
                        return;
                    }
                    Some(ModuleError::Fetch) => {
                        self.record_event(crate::protocol::RendererEvent::ScriptFailed);
                        self.tasks
                            .push(TaskSource::DomManipulation, Task::NodeError(element));
                        return;
                    }
                    None => {}
                }
                let external = self.module_script_from_external_file(element);
                match self.with_neutralized_document(element, |this| {
                    this.eval_module_script(element, &job.key)
                }) {
                    // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-the-descendants-of-and-link-a-module-script
                    // https://html.spec.whatwg.org/multipage/scripting.html#execute-the-script-block
                    Err(crate::js::ModuleEvalError::Link | crate::js::ModuleEvalError::Runtime) => {
                        self.record_event(crate::protocol::RendererEvent::ScriptFailed);
                        if external {
                            self.tasks
                                .push(TaskSource::DomManipulation, Task::NodeLoad(element));
                        }
                    }
                    // https://html.spec.whatwg.org/multipage/scripting.html#execute-the-script-block
                    Ok(()) => {
                        if external {
                            self.tasks
                                .push(TaskSource::DomManipulation, Task::NodeLoad(element));
                        }
                    }
                    Err(crate::js::ModuleEvalError::Pending) => {
                        // https://html.spec.whatwg.org/multipage/scripting.html#execute-the-script-block
                        if external {
                            self.tasks
                                .push(TaskSource::DomManipulation, Task::NodeLoad(element));
                        }
                        self.pending_module_evals.push(super::PendingModuleEval {
                            element,
                            key: job.key.clone(),
                        });
                    }
                }
                self.adopt_js_work();
            }
            // https://html.spec.whatwg.org/multipage/links.html#link-type-modulepreload
            ModuleContinuation::Preload { element } => {
                if !self.element_in_document(element) {
                    return;
                }
                if matches!(error, Some(ModuleError::Fetch)) {
                    self.tasks
                        .push(TaskSource::DomManipulation, Task::NodeError(element));
                } else {
                    self.tasks
                        .push(TaskSource::DomManipulation, Task::NodeLoad(element));
                }
            }
            ModuleContinuation::Import {
                realm,
                token,
                basename,
                specifier,
                module_type,
            } => {
                self.fire_realm(realm, |js| match error {
                    Some(error) => js.fail_dynamic_import(token, &specifier, error),
                    None => js.finish_dynamic_import(token, &basename, &specifier, module_type),
                });
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#concept-script-error-to-rethrow
    fn store_module_error(&self, key: &ModuleKey, error: &ModuleError) {
        if let ModuleError::Script(value) = error {
            self.world
                .borrow()
                .doc_mut()
                .state
                .module_map
                .set_error(key, value.clone());
        }
    }

    fn settle_deferred_module(
        &mut self,
        element: NodeId,
        key: ModuleKey,
        error: Option<&ModuleError>,
    ) {
        if let Some(module) = self.deferred_modules.iter_mut().find(|module| {
            matches!(
                module,
                super::DeferredModule::Waiting { element: waiting }
                    if *waiting == element
            )
        }) {
            // https://html.spec.whatwg.org/multipage/webappapis.html#concept-script-error-to-rethrow
            *module = match error {
                None => super::DeferredModule::Ready { element, key },
                Some(ModuleError::Script(_)) => {
                    super::DeferredModule::ErrorToRethrow { element, key }
                }
                Some(ModuleError::Fetch) => super::DeferredModule::Failed(element),
            };
        }
    }

    pub(super) fn has_waiting_deferred_modules(&self) -> bool {
        self.deferred_modules
            .iter()
            .any(|module| matches!(module, super::DeferredModule::Waiting { .. }))
    }

    pub(super) fn maybe_finish_document_end(&mut self) {
        if self.parser_end_waiting {
            self.finish_deferred_document_end();
            return;
        }
        if self.pending_document_end
            || self.world.borrow().doc().parser_active
            || self.running_scripts > 0
            || self.has_waiting_deferred_modules()
        {
            return;
        }
        let ready_state = self.world.borrow().main_ready_state();
        if ready_state == crate::ReadyState::Complete
            || (ready_state == crate::ReadyState::Interactive && self.dom_content_loaded_fired)
        {
            return;
        }
        // https://html.spec.whatwg.org/multipage/parsing.html#the-end
        self.pending_document_end = true;
        self.tasks
            .push(TaskSource::DomManipulation, Task::DocumentEnd);
    }

    pub(super) fn start_dynamic_import(&mut self, request: world::DynamicImportRequest) {
        let world::DynamicImportRequest {
            realm,
            token,
            basename,
            specifier,
            base_url,
            key,
            module_type,
            credentials,
            nonce,
            referrer_policy,
            destination,
        } = request;
        let inputs = {
            let world = self.world.borrow();
            let mut inputs = module_fetch_inputs(&world, key.url.as_str());
            inputs.referrer = base_url.clone();
            inputs.credentials = credentials;
            inputs.request_policy = crate::protocol::RequestPolicy::ModuleScript { credentials };
            inputs.nonce = nonce;
            inputs.destination = destination;
            if let Some(policy) = referrer_policy {
                inputs.referrer_policy = policy;
            }
            if let Some(module) = world
                .doc()
                .state
                .module_map
                .get(&ModuleKey::new(base_url, ModuleType::JavaScript))
            {
                inputs.referrer = module.base_url.clone();
                if referrer_policy.is_none() {
                    inputs.referrer_policy = module.referrer_policy;
                }
            }
            inputs
        };
        self.start_module_job(
            realm,
            inputs,
            ModuleContinuation::Import {
                realm,
                token,
                basename,
                specifier,
                module_type,
            },
            None,
            ModuleRoot::External(key, None),
            false,
        );
    }
}

fn engine_declaration_error() -> ModuleError {
    ModuleError::Fetch
}

fn push_module_requests(
    stack: &mut Vec<ModuleRequest>,
    requests: Vec<ModuleKey>,
    base_url: &Url,
    referrer_policy: net::ReferrerPolicy,
) {
    for key in requests.into_iter().rev() {
        stack.push(ModuleRequest {
            key,
            referrer: base_url.clone(),
            referrer_policy,
            root: false,
        });
    }
}
