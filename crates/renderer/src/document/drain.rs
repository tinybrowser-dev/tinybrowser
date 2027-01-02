use std::time::{Duration, Instant};

use url::Url;

use super::modules::{ModuleContinuation, ModuleRoot};
use super::state::DocumentBody;
use super::{
    CompletedDial, DialContext, DialId, Document, FailedDial, FrameBody, MAX_PENDING_JS_FETCHES,
    QueuedDial, Task,
};
use crate::body_streams::BodyEvent;
use crate::document::dials::AdoptedDials;
use crate::dom::tree::NodeId;
use crate::js::world::DocumentLifecycle;
use crate::js::{JsFetchId, RealmRequest};
use crate::protocol::{
    BodyPart, BodyRead, BrowserEvent, RendererEvent, StreamId, TimerId, UploadId, UploadPart,
    WebSocketEvent, WebSocketId,
};
use crate::scheduler::{SchedulerTaskId, Urgency};
use crate::task_queue::{RealmId, TaskSource};

const MAX_REALM_REQUESTS_PER_TURN: usize = 1024;

impl Document {
    pub(crate) fn drain_step(&mut self) -> bool {
        if self.install_pending_frame_response() {
            return !self.stop.is_set();
        }
        self.resume_held_dials();
        self.adopt_dial_completions();
        while let Some(id) = self.due_timer() {
            self.tasks.push(TaskSource::Timer, Task::Timer(id));
        }
        self.adopt_body_events();
        self.adopt_js_work();
        self.drain_image_settlements();
        self.note_modulepreloads();
        self.drain_document_resources();
        self.launch_queued_dials();
        self.adopt_dial_completions();
        let Some(task) = self.next_task() else {
            let fired = self.check_load();
            // https://fetch.spec.whatwg.org/#concept-fetch — a frame load or proxy replay that waits on the host is not runnable work: the host replies with a new turn, so reporting it as ready only spins the event loop.
            return !self.stop.is_set() && (fired || !self.tasks.is_empty());
        };
        let _turn = self.js.get().map(crate::js::JsRealm::enter_turn);
        self.run_task(task);
        self.retry_pending_module_evals();
        let parser_active = self.world.borrow().doc().parser_active;
        if !self.load_fired && !parser_active {
            let _ = self.check_load_after_task();
        } else {
            self.pump_document_resources();
        }
        self.world.borrow().prune_dead_wrappers();
        // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#dom-iframe-contentdocument
        !self.stop.is_set()
    }

    // https://wicg.github.io/scheduling-apis/#sec-patches-html-event-loop-processing
    fn next_scheduler_task(&self, least: Urgency) -> Option<(RealmId, SchedulerTaskId)> {
        let next = self.world.borrow().runtime.scheduler_tasks.borrow().next();
        next.filter(|(_, realm, urgency)| *urgency >= least && self.realm_js(*realm).is_some())
            .map(|(id, realm, _)| (realm, id))
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model
    fn next_task(&mut self) -> Option<Task> {
        if let Some((container, delay)) = self.frame_loads.next_event() {
            return Some(Task::FrameLoad(container, delay));
        }
        if self.next_scheduler_task(Urgency::Urgent).is_some() {
            return Some(Task::SchedulerTurn);
        }
        if let Some(task) = self.tasks.pop_front() {
            return Some(task);
        }
        (!self.load_ready() && self.next_scheduler_task(Urgency::Deferred).is_some())
            .then_some(Task::DeferredSchedulerTurn)
    }

    // https://wicg.github.io/scheduling-apis/#sec-patches-html-event-loop-processing
    fn run_scheduler_task(&mut self, least: Urgency) {
        let Some((realm, id)) = self.next_scheduler_task(least) else {
            return;
        };
        self.world
            .borrow()
            .runtime
            .scheduler_tasks
            .borrow_mut()
            .remove(id);
        self.fire_realm(realm, |js| js.run_scheduler_task(id));
        self.adopt_js_work();
    }

    pub(crate) fn has_ready_work(&self) -> bool {
        if self.has_pending_frame_install() {
            return true;
        }
        if self.has_pending_document_resources()
            || self.has_pending_image_settlements()
            || self.bodies.has_event()
        {
            return true;
        }
        if self.resource_response_pending {
            return true;
        }
        if !self.tasks.is_empty() || self.frame_loads.has_event() || self.dials.has_queued() {
            return true;
        }
        if self.dials.has_held() && !self.has_ongoing_traversal() {
            return true;
        }
        if self.frame_traversals.is_some() || self.world.borrow().has_frame_navigations() {
            return true;
        }
        if self.world.borrow().has_outbox_work() {
            return true;
        }
        if self.load_ready() {
            return true;
        }
        if self.next_scheduler_task(Urgency::Deferred).is_some() {
            return true;
        }
        self.timers.has_due(self.world.borrow().runtime.now())
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element — a frame with a `src` or a `srcdoc` delays the load event from its insertion, before the engine starts its navigation.
    pub(in crate::document) fn frame_load_unstarted(&self) -> bool {
        self.new_frames.borrow().iter().any(|created| {
            !self.world.borrow().frame_was_lazy_loaded(created.container)
                && (self.frame_srcdoc(created.container).is_some()
                    || self.frame_src(created.container).is_some())
        }) || self.world.borrow().has_container_navigations()
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#delay-the-load-event
    pub(in crate::document) fn load_delayed(&self) -> bool {
        if self.load_undelayed {
            return self.load_delay.count() > self.frame_loads.delaying();
        }
        self.load_delay.is_pending() || self.frame_load_unstarted()
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-end
    pub(crate) fn load_ready(&self) -> bool {
        if self.load_fired || self.loading_stopped || self.parser_end_waiting || self.load_delayed()
        {
            return false;
        }
        let now = self.world.borrow().runtime.now();
        let world = self.world.borrow();
        if !self.dom_content_loaded_fired
            && world
                .with_main_document(|parsed| !parsed.xml_document)
                .unwrap_or(false)
        {
            return false;
        }
        if world.main_ready_state() == crate::ReadyState::Loading {
            return false;
        }
        drop(world);
        !self.timers.has_due(now) && !self.tasks.has_source(TaskSource::Timer)
    }

    pub(crate) fn pending_dials(&self) -> usize {
        self.dials.pending_count() + self.bodies.streams.reading_count()
    }

    fn adopt_dial_completions(&mut self) {
        let AdoptedDials { settled, abandoned } = self.dials.adopt();
        for (id, completed) in settled {
            self.queue_finished_dial(id, completed);
        }
        for completed in abandoned {
            self.abandon_dial(completed);
        }
    }

    fn queue_finished_dial(
        &mut self,
        id: DialId,
        completed: Result<CompletedDial, Box<FailedDial>>,
    ) {
        let task = match completed {
            Ok(done) => Task::DialFinished(id, Box::new(done)),
            Err(fail) => Task::DialFailed(id, fail),
        };
        self.tasks.push(TaskSource::Networking, task);
    }

    fn has_ongoing_traversal(&self) -> bool {
        self.shared.lock().history.has_ongoing_traversal()
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#apply-the-history-step
    fn resume_held_dials(&mut self) {
        if self.dials.has_held() && !self.has_ongoing_traversal() {
            for (id, completed) in self.dials.take_held() {
                self.queue_finished_dial(id, completed);
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#apply-the-history-step — a traversal sets the ongoing navigation, which cancels a navigation that did not commit yet, so a finished one waits until the browser applied the traversal.
    fn run_dial(&mut self, id: DialId, completed: Result<CompletedDial, Box<FailedDial>>) {
        let context = match &completed {
            Ok(done) => &done.context,
            Err(fail) => &fail.context,
        };
        if matches!(context, DialContext::FrameLoad { .. }) && self.has_ongoing_traversal() {
            self.dials.hold(id, completed);
            return;
        }
        if !self.dials.settle(id) {
            self.abandon_dial(completed);
            return;
        }
        match completed {
            Ok(done) => self.finish_dial(done),
            Err(fail) => self.fail_dial(&fail),
        }
    }

    fn adopt_body_events(&mut self) {
        while let Some((realm, event)) = self.bodies.next_event() {
            self.tasks
                .push(TaskSource::Networking, Task::Body(realm, event));
        }
    }

    // https://fetch.spec.whatwg.org/#concept-http-network-fetch
    fn start_body_read(&mut self, realm: RealmId, stream: StreamId) {
        let events = self.bodies.sender();
        let wake = std::sync::Arc::clone(&self.wake);
        self.bodies.streams.read(
            &*self.services,
            stream,
            Box::new(move |read| {
                if events
                    .send((realm, BodyEvent::Read { stream, read }))
                    .is_ok()
                {
                    wake.notify_one();
                }
            }),
        );
    }

    // https://fetch.spec.whatwg.org/#concept-request-transmit-body
    fn send_upload(&self, realm: RealmId, upload: UploadId, part: UploadPart) {
        let events = self.bodies.sender();
        let wake = std::sync::Arc::clone(&self.wake);
        self.services.send_upload(
            upload,
            part,
            Box::new(move |wants_more| {
                let event = BodyEvent::Upload { upload, wants_more };
                if events.send((realm, event)).is_ok() {
                    wake.notify_one();
                }
            }),
        );
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#navigate-html — the document's own body feeds its parser, so no realm owns it.
    pub(in crate::document) fn stream_document_body(&mut self, body: DocumentBody) {
        let stream = body.stream;
        self.response.body = Some(body);
        self.start_body_read(RealmId::NONE, stream);
    }

    fn reads_document_body(&self, stream: StreamId) -> bool {
        self.response
            .body
            .as_ref()
            .is_some_and(|body| body.stream == stream)
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#navigate-html — each part is one networking task, and the end of the body is the end of the parser's input.
    fn run_document_body_event(&mut self, stream: StreamId, read: BodyRead) {
        let Ok(BodyPart { bytes, ended }) = read else {
            self.report_document_body();
            self.abort_body();
            self.ensure_top_level_realm();
            return;
        };
        if let Some(body) = self.response.body.as_mut() {
            body.received = body.received.saturating_add(bytes.len() as u64);
        }
        if !ended {
            self.start_body_read(RealmId::NONE, stream);
        }
        self.write_body(&bytes);
        // https://html.spec.whatwg.org/multipage/document-lifecycle.html#abort-a-document — a script in this part may have stopped the load, which drops the body.
        if ended && self.reads_document_body(stream) {
            self.report_document_body();
            self.end_body();
            self.ensure_top_level_realm();
        }
    }

    // https://w3c.github.io/resource-timing/#resources-included-in-the-performanceresourcetiming-interface — a container's entry is added once the response body ended.
    fn report_document_body(&mut self) {
        let Some(DocumentBody {
            received, timing, ..
        }) = self.response.body.take()
        else {
            return;
        };
        if let Some(mut timing) = timing {
            timing.finish(received, self.monotonic_now());
            self.response.container_timing = Some(timing);
        }
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#abort-a-document
    pub(in crate::document) fn cancel_document_body(&mut self) {
        if let Some(body) = self.response.body.take() {
            self.bodies.streams.cancel(&*self.services, body.stream);
        }
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#abort-a-document
    pub(in crate::document) fn cancel_bodies(&mut self) {
        self.response.body = None;
        self.bodies.streams.cancel_all(&*self.services);
    }

    fn run_body_event(&mut self, realm: RealmId, event: BodyEvent) {
        self.bodies.streams.observe(&event);
        let event = match event {
            BodyEvent::Read { stream, read } if self.reads_document_body(stream) => {
                self.run_document_body_event(stream, read);
                return;
            }
            event => event,
        };
        if self.realm_js(realm).is_none() {
            if let BodyEvent::Read { stream, .. } = event {
                self.bodies.streams.cancel(&*self.services, stream);
            }
            return;
        }
        self.fire_realm(realm, |js| js.deliver_body_event(event));
        self.adopt_js_work();
    }

    // https://fetch.spec.whatwg.org/#concept-response-body
    fn abandon_dial(&self, completed: Result<CompletedDial, Box<FailedDial>>) {
        if let Ok(done) = completed
            && let crate::protocol::ResponseBody::Streamed(stream) = done.outcome.body
        {
            self.services.cancel_stream(stream);
        }
    }

    #[must_use]
    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        self.timers.next_deadline()
    }

    pub(crate) fn schedule_timer(&mut self, delay: Duration) -> TimerId {
        let now = self.world.borrow().runtime.now();
        self.timers.schedule(now, delay, None)
    }

    pub(crate) fn shutdown(&mut self) {
        self.stop.request();
        self.release();
    }

    pub(crate) fn release(&mut self) {
        let old = std::mem::replace(
            &mut self.dials,
            super::DialLedger::new(
                std::sync::Arc::clone(&self.stop),
                std::sync::Arc::clone(&self.wake),
            ),
        );
        old.terminate();
        self.cancel_bodies();
        self.decoder = None;
        if let Some(pending) = self.pending_frame_install.take()
            && let FrameBody::Streamed { stream, .. } = pending.body
        {
            self.services.cancel_stream(stream);
        }
        self.shared.lock().close_target_ports(self.frame.into());
        self.close_js_realms();
        let _windowless = self
            .world
            .borrow_mut()
            .forget_owned_documents(crate::js::retired_documents::WindowFate::Stays);
    }

    pub(crate) fn waiting_for_load(&self) -> bool {
        (self.world.borrow().main_ready_state() != crate::ReadyState::Complete
            && !self.reopened_after_load())
            || self.dials.has_pending_frame_load()
            || self.has_pending_frame_install()
            || self.response.body.is_some()
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#ready-for-post-load-tasks — "The document open steps do not affect whether a Document is ready for post-load tasks", so an open stream blocks no parent
    fn reopened_after_load(&self) -> bool {
        let world = self.world.borrow();
        let doc = world.doc();
        doc.lifecycle == DocumentLifecycle::CompletelyLoaded
            && doc
                .document
                .is_some_and(|document| doc.state.html_parsers.contains_key(&document))
    }

    pub(in crate::document) fn launch_queued_dials(&mut self) {
        for _ in 0..8 {
            let mut completed_locally = false;
            while let Some(entry) = self.dials.pop_queued() {
                let super::dials::QueuedEntry { dial, delay } = entry;
                // https://fetch.spec.whatwg.org/#concept-scheme-fetch — a data: or blob: URL is answered without the network.
                let local = match dial.req.url.scheme() {
                    "data" => Some(crate::engine::decode_data_url_bounded(
                        dial.req.url.as_str(),
                    )),
                    "blob" => Some(match &dial.context {
                        DialContext::ClassicScript { blob, .. } => blob
                            .clone()
                            .map(|record| (record.content_type, record.contents)),
                        _ => None,
                    }),
                    _ => None,
                };
                if let Some(response) = local {
                    completed_locally = true;
                    if let Some((content_type, body)) = response.filter(
                        // https://www.w3.org/TR/SRI/#verify-integrity
                        |(_, body)| {
                            dial.req
                                .integrity
                                .as_deref()
                                .is_none_or(|metadata| net::integrity_verifies(metadata, body))
                        },
                    ) {
                        drop(delay);
                        let final_url = dial.req.url.clone();
                        self.finish_dial(super::CompletedDial {
                            context: dial.context,
                            req: dial.req,
                            started: dial.started,
                            ancestors: dial.ancestors,
                            outcome: crate::protocol::DialOutcome {
                                status: 200,
                                status_text: "OK".to_owned(),
                                final_url,
                                final_method: net::Method::GET,
                                content_type: Some(content_type.clone()),
                                // https://fetch.spec.whatwg.org/#concept-scheme-fetch
                                headers: vec![("content-type".to_owned(), content_type)],
                                body: crate::protocol::ResponseBody::Bytes(body),
                                response_type: net::cors::ResponseType::Basic,
                                crossed_origin: false,
                                redirect_count: 0,
                                cookies_stored: false,
                                referrer: None,
                                address_space: net::AddressSpace::Public,
                                upgraded_redirect: None,
                            },
                        });
                    } else {
                        drop(delay);
                        self.fail_dial(&FailedDial {
                            context: dial.context,
                            url: dial.req.url,
                            failure: crate::protocol::DialFailure::Connect,
                        });
                    }
                    continue;
                }
                // https://fetch.spec.whatwg.org/#concept-request-transmit-body
                if let (DialContext::JsFetch { realm, .. }, Some(upload)) =
                    (&dial.context, dial.req.upload)
                {
                    self.tasks.push(
                        TaskSource::Networking,
                        Task::Body(
                            *realm,
                            BodyEvent::Upload {
                                upload,
                                wants_more: true,
                            },
                        ),
                    );
                }
                let services = &*self.services;
                self.dials.start(dial, delay, &|request, completion| {
                    services.start_dial(request, completion)
                });
            }
            if !completed_locally {
                break;
            }
            self.drain_document_resources();
        }
        if self.dials.has_queued() {
            self.wake.notify_one();
        }
    }

    fn run_timer_task(&mut self, id: crate::protocol::TimerId) {
        self.record_event(RendererEvent::Timer(id));
        if let Some(target) = self.refresh.take_due(id) {
            self.fire_refresh(&target);
        }
        if let Some(Some((realm, js_id))) = self.timers.remove(id) {
            self.js_timers.remove(&(realm, js_id));
            self.fire_realm(realm, |js| js.fire_timer(js_id));
        }
        self.adopt_js_work();
    }

    fn deliver_worker_message(
        &mut self,
        worker: crate::worker::WorkerId,
        message: &crate::messaging::SerializedMessage,
    ) {
        if let Some(Err(_)) = self.with_message_buffers(message, || {
            self.js
                .get()
                .map(|js| js.deliver_worker_event(worker.get(), &message.data, &message.ports))
        }) {
            self.record_event(RendererEvent::ScriptFailed);
        }
    }

    fn deliver_worker_error(&mut self, error: &crate::worker::WorkerError) {
        self.fire_js(|js| {
            js.deliver_worker_error(
                error.worker.get(),
                &error.message,
                &error.filename,
                error.lineno,
                error.colno,
            )
        });
    }

    fn run_task(&mut self, task: Task) {
        match task {
            Task::Timer(id) => self.run_timer_task(id),
            Task::DialFinished(id, done) => self.run_dial(id, Ok(*done)),
            Task::DialFailed(id, fail) => self.run_dial(id, Err(fail)),
            Task::FragmentHashChange { old_url, url } => {
                self.fire_fragment_hash_change(&old_url, &url);
            }
            Task::DocumentEnd => self.finish_document(),
            Task::StylesheetSettled => self.resume_stylesheet_blocked_scripts(),
            Task::WindowMessage(message) => self.deliver_window_message(&message),
            Task::StorageEvent(event) => self.deliver_storage_event(&event),
            Task::RemoteMessage(sender, message) => {
                self.deliver_remote_message(sender, &message);
            }
            Task::ServiceWorkerNotice(notice) => self.run_service_worker_notice(&notice),
            Task::BroadcastMessage {
                origin,
                name,
                message,
                source,
            } => self.deliver_broadcast_message(&origin, &name, &message, source),
            Task::ExtensionEvent { extension, event } => {
                self.deliver_extension_event(extension, &event);
            }
            Task::PortMessage { endpoint, message } => {
                self.deliver_port_message(endpoint, message);
            }
            Task::PortClosed { endpoint } => self.deliver_port_close(endpoint),
            Task::WorkerMessage { worker, message } => {
                self.deliver_worker_message(worker, &message);
            }
            Task::WorkerError(error) => self.deliver_worker_error(&error),
            Task::WorkerLoadFailed(worker) => {
                self.fire_js(|js| js.deliver_worker_load_error(worker.get()));
            }
            Task::NodeLoad(element) => {
                self.fire_node_load(element);
            }
            Task::ImageLoad(element, delay) => {
                self.fire_node_load(element);
                drop(delay);
            }
            Task::ImageError(element, delay) => {
                self.fire_js_task(|js| js.fire_node_error(element));
                drop(delay);
            }
            Task::FrameLoad(container, delay) => {
                self.run_frame_load(container);
                drop(delay);
            }
            Task::NodeError(element) => self.fire_js_task(|js| js.fire_node_error(element)),
            Task::CspViolation(violations) => self.deliver_csp_violations(&violations),
            Task::TextControlSelect(node) => {
                self.fire_js_task(|js| js.fire_text_control_select(node));
            }
            Task::SelectionChange(node) => self.fire_js_task(|js| js.fire_selectionchange(node)),
            Task::ToggleEvent(node) => self.run_toggle_task(node),
            Task::ContentVisibilityChange(change) => {
                self.fire_js_task(|js| js.fire_content_visibility_change(change));
            }
            Task::DialogClose(node) => self.fire_js_task(|js| js.fire_dialog_close(node)),
            Task::FilePickerCancel(node) => {
                self.fire_js_task(|js| js.fire_file_picker_cancel(node));
            }
            Task::RejectionTasks(realm) => {
                self.fire_realm(realm, |js| {
                    js.fire_rejection_tasks();
                    Ok(())
                });
                self.adopt_js_work();
            }
            Task::Body(realm, event) => self.run_body_event(realm, event),
            Task::SchedulerTurn => self.run_scheduler_task(Urgency::Normal),
            Task::DeferredSchedulerTurn => self.run_scheduler_task(Urgency::Deferred),
            Task::WebSocketEvent { realm, id, event } => {
                self.run_websocket_event(realm, id, &event);
            }
        }
    }

    fn fire_js_task(
        &mut self,
        fire: impl FnOnce(&crate::js::JsRealm) -> Result<(), crate::js::JsError>,
    ) {
        self.fire_js(fire);
        self.adopt_js_work();
    }

    // https://w3c.github.io/ServiceWorker/#serviceworkerregistration-interface
    pub(crate) fn run_service_worker_notice(&mut self, notice: &str) {
        // https://w3c.github.io/ServiceWorker/#service-worker-container-interface — the container of a client without a realm would miss the change.
        if self.js.get().is_none() && !self.ensure_js_ok() {
            return;
        }
        self.fire_js(|js| js.deliver_service_worker_notice(notice));
        self.adopt_js_work();
        if !notice.starts_with("{\"FlushUpdateFound\"") && !notice.starts_with("{\"ControllerSet\"")
        {
            self.fire_js(|js| js.deliver_service_worker_notice("{\"FlushUpdateFound\":{}}"));
            self.adopt_js_work();
        }
    }

    // https://websockets.spec.whatwg.org/#feedback-from-the-protocol
    fn run_websocket_event(&mut self, realm: RealmId, id: WebSocketId, event: &WebSocketEvent) {
        self.fire_realm(realm, |js| js.fire_websocket_event(id, event));
        self.adopt_js_work();
    }

    // https://html.spec.whatwg.org/multipage/interactive-elements.html#queue-a-details-toggle-event-task
    // https://html.spec.whatwg.org/multipage/interactive-elements.html#queue-a-dialog-toggle-event-task
    fn run_toggle_task(&mut self, node: NodeId) {
        if let Some((old_state, new_state)) = self.toggles.take(node) {
            self.fire_js(|js| js.fire_toggle_task(node, old_state, new_state));
        }
        self.adopt_js_work();
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#fire-a-hashchange-event
    fn fire_fragment_hash_change(&mut self, old_url: &str, url: &str) {
        self.fire_js(|js| js.fire_hash_change(old_url, url));
        self.adopt_js_work();
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-end
    fn finish_document(&mut self) {
        self.pending_document_end = false;
        self.fire_document_end();
        let _ = self.check_load();
    }

    pub(crate) fn adopt_js_work(&mut self) {
        self.world.borrow().queue_selectionchange_events();
        for _ in 0..MAX_REALM_REQUESTS_PER_TURN {
            let Some(request) = self.world.borrow().pop_outbox() else {
                break;
            };
            self.apply_realm_request(request);
        }
    }

    fn apply_realm_request(&mut self, request: RealmRequest) {
        match request {
            RealmRequest::DocumentOpened(document) => self.document_opened(document),
            RealmRequest::Timer(timeout) => {
                let now = self.world.borrow().runtime.now();
                let page_id =
                    self.timers
                        .schedule(now, timeout.delay, Some((timeout.realm, timeout.js_id)));
                self.js_timers
                    .insert((timeout.realm, timeout.js_id), page_id);
            }
            RealmRequest::ClearTimer(timeout) => {
                if let Some(page_id) = self.js_timers.remove(&(timeout.realm, timeout.js_id)) {
                    self.timers.remove(page_id);
                }
            }
            RealmRequest::CookieChanges => {
                // https://cookiestore.spec.whatwg.org/#process-cookie-changes
                self.fire_js(crate::js::JsRealm::process_cookie_changes);
            }
            RealmRequest::Fetch(fetch) => self.queue_js_fetch(*fetch),
            RealmRequest::AbortFetch(request) => {
                self.dials.cancel_fetch(request.realm, request.js_id);
            }
            RealmRequest::ReadBody { realm, stream } => self.start_body_read(realm, stream),
            RealmRequest::CancelBody(stream) => self.bodies.streams.cancel(&*self.services, stream),
            RealmRequest::SendUpload {
                realm,
                upload,
                part,
            } => self.send_upload(realm, upload, part),
            // https://websockets.spec.whatwg.org/#the-websocket-interface
            RealmRequest::WebSocketOpen(request) => self.open_websocket(request),
            RealmRequest::WebSocketFail { target, id } => self.fail_websocket(target, id),
            RealmRequest::WebSocketSend { id, payload } => self.send_websocket(id, payload),
            RealmRequest::WebSocketClose { id, code, reason } => {
                self.close_websocket(id, code, &reason);
            }
            RealmRequest::WebSocketCancel(id) => self.cancel_websocket(id),
            RealmRequest::Script {
                element,
                run,
                prepared,
            } => {
                self.queue_dynamic_script(element, run, prepared);
            }
            RealmRequest::DynamicImport(request) => self.start_dynamic_import(request),
            RealmRequest::DeclarativeRefresh(value) => {
                self.start_declarative_refresh(&value);
            }
            RealmRequest::HistoryPush {
                url,
                state,
                handling,
            } => self.apply_history_push(url, state, handling),
            RealmRequest::FragmentNavigation {
                old_url,
                url,
                handling,
            } => self.apply_fragment_navigation(&old_url, &url, handling),
            RealmRequest::Record(event) => self.record_event(RendererEvent::Browser(*event)),
            RealmRequest::HistoryTraverse { traversal, step } => {
                self.queue_traversal(traversal, step);
            }
            RealmRequest::StopLoading => self.stop_loading(),
            RealmRequest::CspViolation(Some(target), violations) => {
                self.fire_csp_violations(target, &violations);
            }
            RealmRequest::CspViolation(None, violations) => {
                self.deliver_csp_violations(&violations);
            }
            RealmRequest::WorkerBlocked(worker, violations) => {
                self.deliver_csp_violations(&violations);
                self.push_worker_load_failed(worker);
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-bindingCalled
            RealmRequest::Binding { name, payload } => {
                self.record_event(RendererEvent::Browser(BrowserEvent::Binding {
                    name,
                    payload,
                }));
            }
            RealmRequest::Console {
                level,
                args,
                stack,
                world,
            } => self.record_console(level, args, stack, world),
            RealmRequest::ExceptionThrown {
                text,
                filename,
                line,
                column,
                stack,
            } => self.record_exception(text, filename, line, column, stack),
            RealmRequest::Browser(event) => {
                // https://html.spec.whatwg.org/multipage/links.html#downloading-hyperlinks
                self.record_event(RendererEvent::Browser(event));
            }
        }
    }

    // https://websockets.spec.whatwg.org/#concept-websocket-establish
    fn open_websocket(&mut self, request: crate::protocol::WebSocketOpenRequest) {
        let target = request.target;
        let id = request.id;
        if self.services.websocket_open(request) {
            self.websockets.push(id);
        } else {
            self.fail_websocket(target, id);
        }
    }

    // https://websockets.spec.whatwg.org/#concept-websocket-establish
    fn fail_websocket(
        &mut self,
        target: crate::protocol::WebSocketTarget,
        id: crate::protocol::WebSocketId,
    ) {
        self.push_websocket_event(target, id, crate::protocol::WebSocketEvent::Fail);
        self.push_websocket_event(
            target,
            id,
            crate::protocol::WebSocketEvent::Close {
                code: 1006,
                reason: String::new(),
                clean: false,
            },
        );
    }

    // https://websockets.spec.whatwg.org/#dom-websocket-send
    fn send_websocket(
        &mut self,
        id: crate::protocol::WebSocketId,
        payload: crate::protocol::WebSocketPayload,
    ) {
        let _sent = self.services.websocket_send(id, payload);
    }

    // https://websockets.spec.whatwg.org/#dom-websocket-close
    fn close_websocket(&self, id: crate::protocol::WebSocketId, code: u16, reason: &str) {
        self.services.websocket_close(id, code, reason);
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-consoleAPICalled
    fn record_console(
        &mut self,
        level: crate::protocol::ConsoleLevel,
        args: String,
        stack: Vec<crate::protocol::StackFrame>,
        world: Option<String>,
    ) {
        self.record_event(RendererEvent::Browser(BrowserEvent::Console {
            level,
            args,
            stack,
            world,
        }));
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-exceptionThrown
    fn record_exception(
        &mut self,
        text: String,
        filename: String,
        line: u32,
        column: u32,
        stack: Vec<crate::protocol::StackFrame>,
    ) {
        self.record_event(RendererEvent::Browser(BrowserEvent::ExceptionThrown {
            text,
            filename,
            line,
            column,
            stack,
        }));
    }

    // https://websockets.spec.whatwg.org/#close-the-websocket
    fn cancel_websocket(&mut self, id: crate::protocol::WebSocketId) {
        self.websockets.retain(|existing| *existing != id);
        self.services.websocket_cancel(id);
    }

    fn apply_history_push(
        &mut self,
        url: String,
        state: Option<String>,
        handling: crate::protocol::HistoryHandling,
    ) {
        self.apply_document_url_same_origin(&url);
        self.record_event(RendererEvent::Browser(BrowserEvent::HistoryUpdated {
            url,
            state,
            handling,
            kind: crate::protocol::HistoryUpdateKind::HistoryUpdate,
        }));
    }

    fn apply_fragment_navigation(
        &mut self,
        old_url: &url::Url,
        url: &url::Url,
        handling: crate::protocol::HistoryHandling,
    ) {
        self.finish_fragment_navigation(old_url, url, handling);
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#execute-the-script-element
    pub(super) fn reject_script(&mut self, element: NodeId, run: crate::js::world::ScriptRunMode) {
        match run {
            crate::js::world::ScriptRunMode::WhenDocumentFinishedParsing => {
                self.world
                    .borrow()
                    .doc_mut()
                    .state
                    .classic_script_results
                    .insert(element, crate::js::world::ClassicScriptResult::Failed);
            }
            crate::js::world::ScriptRunMode::InOrder => {
                self.settle_in_order_script(element, crate::js::world::ClassicScriptResult::Failed);
            }
            crate::js::world::ScriptRunMode::WhenReady => {
                // https://html.spec.whatwg.org/multipage/parsing.html#execute-the-pending-parsing-blocking-scripts
                if self.world.borrow().doc().state.pending_blocking_script == Some(element) {
                    self.world.borrow().doc_mut().state.pending_blocking_script = None;
                    self.execute_external_classic_script(element, None);
                    self.resume_unblocked_parser();
                } else if self.world.borrow().is_main_document_node(element) {
                    self.tasks
                        .push(TaskSource::DomManipulation, Task::NodeError(element));
                }
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#list-of-scripts-that-will-execute-in-order-as-soon-as-possible
    fn settle_in_order_script(
        &mut self,
        element: NodeId,
        result: crate::js::world::ClassicScriptResult,
    ) {
        {
            let world = self.world.borrow();
            let mut doc = world.doc_mut();
            if !doc.state.in_order_scripts.contains(&element) {
                doc.state.in_order_scripts.push_back(element);
            }
            doc.state.classic_script_results.insert(element, result);
        }
        self.run_in_order_scripts();
    }

    pub(super) fn queue_dynamic_script(
        &mut self,
        element: NodeId,
        run: crate::js::world::ScriptRunMode,
        prepared: Option<crate::js::Script>,
    ) {
        // https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-scripts-browsing-context-flag
        if self.world.borrow().scripting_disabled() {
            return;
        }
        let script = prepared.or_else(|| crate::js::script_at(&self.world.borrow(), element));
        let Some(script) = script else {
            self.reject_script(element, run);
            return;
        };
        let Some(started) = self.world.borrow().with_document(element, |parsed| {
            parsed.document.script_already_started(element)
        }) else {
            self.reject_script(element, run);
            return;
        };
        if started {
            return;
        }
        if let Some(mut parsed) = self.world.borrow().document_mut(element) {
            parsed.document.mark_script_started(element);
        }
        if let crate::js::Script::ImportMap(source) = script {
            self.queue_dynamic_import_map(element, source);
            return;
        }
        if let crate::js::Script::Module(source) = script {
            // https://html.spec.whatwg.org/multipage/scripting.html#attr-script-type-module
            self.start_dynamic_module(element, source);
            return;
        }
        let crate::js::Script::Classic(crate::js::ScriptElementSource::Src(src, blob)) = script
        else {
            return;
        };
        if run == crate::js::world::ScriptRunMode::InOrder {
            let world = self.world.borrow();
            let mut doc = world.doc_mut();
            doc.state.in_order_scripts.push_back(element);
            doc.state
                .classic_script_results
                .insert(element, crate::js::world::ClassicScriptResult::Pending);
        }
        let Ok(url) = self.resolve_script_url(&self.base_url(), &src) else {
            self.reject_script(element, run);
            return;
        };
        let violations = self.script_url_violations(&url, element);
        if !violations.is_empty() {
            self.fire_csp_violations(element, &violations);
        }
        if net::csp::blocks(&violations) {
            self.reject_script(element, run);
            return;
        }
        let options = self.world.borrow().subresource_options(element);
        let mut dial = QueuedDial::new(
            DialContext::ClassicScript { element, run, blob },
            crate::protocol::RequestPolicy::ClassicScript {
                crossorigin: crate::protocol::cross_origin(options.crossorigin),
            },
            &url,
            &self.dial_initiator(),
        );
        dial.req.referrer = crate::protocol::ReferrerRequest::Client {
            url: self.referrer_url(),
        };
        dial.req.referrer_policy = options
            .referrer_policy
            .map(crate::protocol::referrer_policy)
            .or(self.world.borrow().doc().policy.referrer_policy)
            .unwrap_or_default();
        dial.req.csp = Some(Box::new(self.redirect_gate(net::csp::Destination::Script)));
        dial.req.integrity = self.script_integrity(element);
        // https://html.spec.whatwg.org/multipage/parsing.html#the-end
        self.queue_dial(dial);
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
    fn queue_dynamic_import_map(
        &mut self,
        element: NodeId,
        source: crate::js::ScriptElementSource,
    ) {
        match source {
            crate::js::ScriptElementSource::Inline { source, .. } => {
                let violations = self.inline_script_violations(&source, element);
                if !violations.is_empty() {
                    self.fire_csp_violations(element, &violations);
                }
                if !net::csp::blocks(&violations) {
                    let base = self
                        .world
                        .borrow()
                        .doc()
                        .base_url
                        .clone()
                        .unwrap_or_else(|| self.url.clone());
                    if let Ok(map) = crate::js::modules::ImportMap::parse(&source, &base) {
                        self.world.borrow().doc_mut().import_map.merge(map);
                    }
                }
            }
            crate::js::ScriptElementSource::Src(..) => {
                self.tasks
                    .push(TaskSource::DomManipulation, Task::NodeError(element));
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-a-single-module-script
    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
    fn start_dynamic_module(
        &mut self,
        element: crate::dom::tree::NodeId,
        source: crate::js::ScriptElementSource,
    ) {
        if !self.ensure_js_ok() {
            self.tasks
                .push(TaskSource::DomManipulation, Task::NodeError(element));
            return;
        }
        let realm = self.world.borrow().realm_id();
        match source {
            crate::js::ScriptElementSource::Inline { source: text, line } => {
                let violations = self.inline_script_violations(&text, element);
                if !violations.is_empty() {
                    self.fire_csp_violations(element, &violations);
                }
                if net::csp::blocks(&violations) {
                    self.tasks
                        .push(TaskSource::DomManipulation, Task::NodeError(element));
                    return;
                }
                let Ok(name) = Url::parse(&format!("{}#inline-module-{element:?}", self.url))
                else {
                    self.tasks
                        .push(TaskSource::DomManipulation, Task::NodeError(element));
                    return;
                };
                let base_url = self
                    .world
                    .borrow()
                    .doc()
                    .base_url
                    .clone()
                    .unwrap_or_else(|| self.url.clone());
                let inputs = self.with_module_root(Some(element), |this| {
                    crate::js::modules::module_fetch_inputs(&this.world.borrow(), name.as_str())
                });
                self.start_module_job(
                    realm,
                    inputs,
                    ModuleContinuation::DynamicScript { element },
                    Some(element),
                    ModuleRoot::Inline {
                        name,
                        source: text,
                        base_url,
                        line,
                    },
                    true,
                );
            }
            crate::js::ScriptElementSource::Src(src, blob) => {
                match self.resolve_script_url(&self.base_url(), &src) {
                    Ok(url) => {
                        let violations = self.script_url_violations(&url, element);
                        if !violations.is_empty() {
                            self.fire_csp_violations(element, &violations);
                        }
                        if net::csp::blocks(&violations) {
                            self.tasks
                                .push(TaskSource::DomManipulation, Task::NodeError(element));
                            return;
                        }
                        let inputs = self.with_module_root(Some(element), |this| {
                            crate::js::modules::module_fetch_inputs(
                                &this.world.borrow(),
                                url.as_str(),
                            )
                        });
                        self.start_module_job(
                            realm,
                            inputs,
                            ModuleContinuation::DynamicScript { element },
                            Some(element),
                            ModuleRoot::External(
                                crate::js::modules::ModuleKey::new(
                                    url,
                                    crate::js::modules::ModuleType::JavaScript,
                                ),
                                blob,
                            ),
                            true,
                        );
                    }
                    Err(_) => self
                        .tasks
                        .push(TaskSource::DomManipulation, Task::NodeError(element)),
                }
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#run-a-module-script
    pub(super) fn eval_module_script(
        &mut self,
        element: crate::dom::tree::NodeId,
        key: &crate::js::modules::ModuleKey,
    ) -> Result<(), crate::js::ModuleEvalError> {
        let name = key.name();
        self.with_module_root(Some(element), |this| {
            this.js
                .get()
                .map_or(Ok(()), |js| js.eval_cached_module(&name))
        })
    }

    // https://fetch.spec.whatwg.org/#keepalive-flag
    pub(crate) fn flush_keepalive_fetches(&mut self) {
        let pending = {
            let world = self.world.borrow();
            world.take_queued_keepalive_fetches()
        };
        for request in pending {
            if let RealmRequest::Fetch(fetch) = request {
                self.queue_js_fetch(*fetch);
            }
        }
        let services = &*self.services;
        let shared = self.world.borrow().runtime.shared.clone();
        for entry in self.dials.take_queued_keepalive() {
            // https://fetch.spec.whatwg.org/#keepalive-flag
            shared.begin_keepalive_fetch();
            let settle = shared.clone();
            self.dials
                .start(entry.dial, entry.delay, &|request, completion| {
                    let settle = settle.clone();
                    services.start_dial(
                        request,
                        Box::new(move |outcome| {
                            settle.end_keepalive_fetch();
                            completion(outcome);
                        }),
                    )
                });
        }
    }

    fn fail_js_fetch(&mut self, js_id: JsFetchId, realm: RealmId) {
        self.record_event(RendererEvent::FetchFailed);
        self.settle_js_fetch(js_id, realm, None);
    }

    // https://w3c.github.io/webappsec-csp/#should-request-be-blocked-by-content-security-policy
    fn queue_js_fetch(&mut self, fetch: crate::js::JsFetchRequest) {
        if self.dials.pending_js_fetches() >= MAX_PENDING_JS_FETCHES {
            self.fail_js_fetch(fetch.js_id, fetch.realm);
            return;
        }
        let Ok(url) = self.resolve_dial_url(&fetch.url) else {
            self.fail_js_fetch(fetch.js_id, fetch.realm);
            return;
        };
        let violations = self.subresource_violations(&url, net::csp::Destination::Connect);
        if !violations.is_empty()
            && let Some(target) = self.document_node()
        {
            self.fire_csp_violations(target, &violations);
        }
        if net::csp::blocks(&violations) {
            self.fail_js_fetch(fetch.js_id, fetch.realm);
            return;
        }
        let mut dial = QueuedDial::new(
            DialContext::JsFetch {
                id: fetch.js_id,
                realm: fetch.realm,
            },
            if fetch.options.beacon {
                crate::protocol::RequestPolicy::Ping(fetch.options.cors)
            } else {
                crate::protocol::RequestPolicy::Fetch(fetch.options.cors)
            },
            &url,
            &self.dial_initiator(),
        );
        dial.req.method = fetch.method;
        dial.req.body = fetch.body;
        dial.req.content_type = fetch.content_type;
        dial.req.headers = fetch.headers;
        // https://html.spec.whatwg.org/multipage/history.html#dom-history-replacestate
        dial.req.referrer = match fetch.options.referrer {
            crate::protocol::ReferrerRequest::Client { .. } => {
                crate::protocol::ReferrerRequest::Client {
                    url: self.referrer_url(),
                }
            }
            referrer => referrer,
        };
        // https://fetch.spec.whatwg.org/#main-fetch
        // https://w3c.github.io/webappsec-referrer-policy/#determine-requests-referrer
        dial.req.referrer_policy = fetch
            .options
            .referrer_policy
            .or(self.world.borrow().doc().policy.referrer_policy)
            .unwrap_or_default();
        dial.req.initiator_type = fetch.options.initiator_type;
        dial.req.keepalive = fetch.options.keepalive;
        dial.req.body_len = fetch.options.has_body.then_some(fetch.options.body_len);
        dial.req.upload = fetch.options.upload;
        dial.req.integrity = fetch.options.integrity;
        dial.req.cache = fetch.options.cache;
        dial.req.delivery = fetch.options.delivery;
        dial.req.csp = Some(Box::new(self.redirect_gate(net::csp::Destination::Connect)));
        self.queue_dial(dial);
    }

    fn due_timer(&mut self) -> Option<TimerId> {
        let now = self.world.borrow().runtime.now();
        self.timers.take_due(now)
    }
}
