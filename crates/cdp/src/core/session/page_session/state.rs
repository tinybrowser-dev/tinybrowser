use std::collections::{HashMap, VecDeque};
use std::num::NonZeroUsize;
use std::task::{Context, Poll};
use std::time::Instant;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use browser::{
    ConsoleLevel, ExecuteScriptOptions, ExecutionTarget, FrameId, InterceptId, NavigationId,
    NetworkEvent, PromptEvent, SameDocumentKind, ScreencastFrame, TabEvent, TabHandle,
};
use cdp_protocol as protocol;
use serde_json::Value;
use tokio::sync::mpsc;

use super::contexts::ExecutionContexts;
use super::idleness::IdlenessDetector;
use super::network::{DocumentBodies, NavigationResponse};
use crate::core::dispatch::{
    DispatchError, DispatchResult, Outcome, RUNTIME_CLEAR_HANDLES, Request, cdp_frame_id,
    frame_object, push_event, secure_context_type,
};
use crate::core::files::BoxFuture;
use crate::core::session::domains::runtime::{CompiledScripts, next_exception_id};

const MAX_DRAIN_PER_CHANNEL: usize = 256;

pub(in crate::core::session) struct Screencast {
    pub(in crate::core::session) session_id: u64,
    pub(in crate::core::session) subscribed: bool,
}

struct DeferredReply {
    request: Request,
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-callFunctionOn — a reply that settled before a navigation is owed to the client before the events that destroy the evaluated context, or the client rejects the call and never sees the result.
    evaluation: Option<FrameId>,
    outcome: BoxFuture<'static, Outcome>,
}

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-consoleAPICalled — events and replies leave a session in the order they happened.
enum Job {
    Event { event: TabEvent, timestamp: f64 },
    Reply(Value),
}

impl Job {
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-executionContextsCleared — main-frame navigation clears every context on the tab; child-frame navigation destroys only that frame's contexts.
    fn destroys_context_of(&self, frame: FrameId) -> bool {
        match self {
            Self::Event {
                event: TabEvent::Navigated { .. },
                ..
            } => true,
            Self::Event {
                event:
                    TabEvent::FrameNavigated {
                        frame: navigated, ..
                    },
                ..
            } => *navigated == frame,
            Self::Event { .. } | Self::Reply(_) => false,
        }
    }
}

struct PendingNavigation {
    timestamp: f64,
    evaluations: Vec<DeferredReply>,
    clear_handles: BoxFuture<'static, ()>,
}

pub(in crate::core::session) struct PageState {
    session: Option<String>,
    pub(super) tab: TabHandle,
    clock_origin: Instant,
    messages: Vec<Value>,
    jobs: VecDeque<Job>,
    navigation: Option<PendingNavigation>,
    evaluating: Option<FrameId>,
    deferred: Vec<DeferredReply>,
    tab_events: Option<mpsc::Receiver<TabEvent>>,
    network_events: Option<mpsc::Receiver<NetworkEvent>>,
    prompts: Option<mpsc::Receiver<PromptEvent>>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Inspector/#event-targetCrashed
    crash_reported: bool,
    pub(in crate::core::session) network_enabled: bool,
    // https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-enable
    pub(in crate::core::session) max_post_data_size: Option<NonZeroUsize>,
    pub(in crate::core::session) fetch_intercepts: Vec<InterceptId>,
    pub(in crate::core::session) compiled_scripts: CompiledScripts,
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-lifecycleEvent
    pub(super) current_loader: Option<NavigationId>,
    pub(in crate::core::session) contexts: ExecutionContexts,
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-setLifecycleEventsEnabled
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-lifecycleEvent — networkAlmostIdle and networkIdle follow the in-flight request count
    lifecycle_idleness: Option<IdlenessDetector>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-executionContextCreated — a content-script world reports its frame's document origin, so the session remembers the last committed URL of every frame.
    pub(super) frame_urls: HashMap<FrameId, String>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-Frame — a frame inherits its secure context from every ancestor
    pub(super) frame_parents: HashMap<FrameId, FrameId>,
    pub(in crate::core::session) omit_background: bool,
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast
    pub(in crate::core::session) screencast: Option<Screencast>,
    pub(in crate::core::session) document_bodies: DocumentBodies,
}

impl PageState {
    pub(super) fn new(session: Option<String>, tab: TabHandle, clock_origin: Instant) -> Self {
        Self {
            session,
            tab,
            clock_origin,
            messages: Vec::new(),
            jobs: VecDeque::new(),
            navigation: None,
            evaluating: None,
            deferred: Vec::new(),
            tab_events: None,
            network_events: None,
            prompts: None,
            crash_reported: false,
            network_enabled: false,
            max_post_data_size: None,
            fetch_intercepts: Vec::new(),
            compiled_scripts: CompiledScripts::default(),
            current_loader: None,
            contexts: ExecutionContexts::default(),
            lifecycle_idleness: None,
            frame_urls: HashMap::new(),
            frame_parents: HashMap::new(),
            omit_background: false,
            screencast: None,
            document_bodies: DocumentBodies::default(),
        }
    }

    pub(in crate::core::session) fn push_event<E: protocol::Event>(&mut self, event: &E) {
        push_event(&mut self.messages, self.session.as_deref(), event);
    }

    pub(super) fn take_messages(&mut self) -> Vec<Value> {
        self.push_elapsed_idle_periods();
        std::mem::take(&mut self.messages)
    }

    // https://chromedevtools.github.io/devtools-protocol/ — the client has seen every event the next command could depend on.
    pub(super) fn is_settled(&self) -> bool {
        self.navigation.is_none() && self.jobs.is_empty()
    }

    pub(in crate::core::session) fn is_subscribed(&self) -> bool {
        self.tab_events.is_some()
    }

    pub(in crate::core::session) fn subscribe(&mut self) -> Result<(), DispatchError> {
        if self.tab_events.is_none() {
            let events = self
                .tab
                .subscribe()
                .map_err(|error| DispatchError::Failed(error.to_string()))?;
            self.tab_events = Some(events);
        }
        Ok(())
    }

    pub(in crate::core::session) fn unsubscribe(&mut self) {
        self.tab_events = None;
    }

    pub(in crate::core::session) fn page_enabled(&self) -> bool {
        self.prompts.is_some()
    }

    pub(in crate::core::session) fn set_prompts(
        &mut self,
        prompts: Option<mpsc::Receiver<PromptEvent>>,
    ) {
        self.prompts = prompts;
    }

    pub(in crate::core::session) fn observes_network(&self) -> bool {
        self.network_events.is_some()
    }

    pub(in crate::core::session) fn needs_network(&self) -> bool {
        self.network_enabled
            || self.lifecycle_idleness.is_some()
            || !self.fetch_intercepts.is_empty()
    }

    pub(in crate::core::session) fn set_network_events(
        &mut self,
        events: Option<mpsc::Receiver<NetworkEvent>>,
    ) {
        self.network_events = events;
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-setLifecycleEventsEnabled
    pub(in crate::core::session) fn set_lifecycle_events(&mut self, enabled: bool) {
        if enabled {
            self.lifecycle_idleness.get_or_insert_default();
        } else {
            self.lifecycle_idleness = None;
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-stopScreencast
    pub(in crate::core::session) fn end_screencast(&mut self) -> bool {
        let Some(screencast) = self.screencast.take() else {
            return false;
        };
        if screencast.subscribed {
            self.unsubscribe();
        }
        true
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-callFunctionOn — until the evaluation of this frame is answered, the navigation that destroys its context waits.
    pub(in crate::core::session) fn begin_evaluation(&mut self, frame: FrameId) {
        self.evaluating = Some(frame);
    }

    pub(super) fn finish_command(
        &mut self,
        request: Request,
        outcome: Result<DispatchResult, DispatchError>,
    ) {
        self.drain_ready_events();
        self.evaluating = None;
        match outcome {
            Ok(DispatchResult::Immediate(result)) => {
                self.queue_reply(None, request.reply(Ok(result)));
            }
            Ok(DispatchResult::Evaluation { frame, result }) => {
                self.queue_reply(Some(frame), request.reply(Ok(result)));
            }
            Ok(DispatchResult::Deferred(outcome)) => self.deferred.push(DeferredReply {
                request,
                evaluation: None,
                outcome,
            }),
            Ok(DispatchResult::DeferredEvaluation { frame, outcome }) => {
                self.deferred.push(DeferredReply {
                    request,
                    evaluation: Some(frame),
                    outcome,
                });
            }
            Err(error) => self.queue_reply(None, request.reply(Err(error))),
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-consoleAPICalled — a reply follows the events that happened before it, and an evaluation reply precedes the navigation that destroys its context.
    fn queue_reply(&mut self, evaluation: Option<FrameId>, reply: Value) {
        let position = evaluation
            .and_then(|frame| {
                self.jobs
                    .iter()
                    .position(|job| job.destroys_context_of(frame))
            })
            .unwrap_or(self.jobs.len());
        self.jobs.insert(position, Job::Reply(reply));
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/devtools_session.cc — the browser process answers a dialog or an intercepted request without waiting for the renderer that is blocked on it.
    pub(super) fn answer_now(
        &mut self,
        request: Request,
        outcome: Result<DispatchResult, DispatchError>,
    ) {
        let outcome = match outcome {
            Ok(DispatchResult::Immediate(result)) => Ok(result),
            Err(error) => Err(error),
            Ok(later) => return self.finish_command(request, Ok(later)),
        };
        self.drain_ready_events();
        self.messages.push(request.reply(outcome));
    }

    pub(super) fn close(&mut self, unanswered: impl Iterator<Item = Request>) {
        self.drain_ready_events();
        self.evaluating = None;
        self.start_ready_jobs();
        let evaluations = self
            .navigation
            .take()
            .map_or_default(|navigation| navigation.evaluations);
        for deferred in evaluations
            .into_iter()
            .chain(std::mem::take(&mut self.deferred))
        {
            self.messages
                .push(deferred.request.reply(Err(DispatchError::TargetClosed)));
        }
        for job in std::mem::take(&mut self.jobs) {
            if let Job::Reply(reply) = job {
                self.messages.push(reply);
            }
        }
        for request in unanswered {
            self.messages
                .push(request.reply(Err(DispatchError::TargetClosed)));
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Inspector/#event-targetCrashed — every session attached to the page target hears about the crash once.
    pub(in crate::core::session) fn report_crash(&mut self) {
        if !self.crash_reported {
            self.crash_reported = true;
            self.push_event(&protocol::inspector::TargetCrashedEvent {});
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Inspector/#event-targetReloadedAfterCrash — only sessions that saw the crash hear about the recovery.
    pub(super) fn report_reload_after_crash(&mut self) {
        if self.crash_reported {
            self.crash_reported = false;
            self.push_event(&protocol::inspector::TargetReloadedAfterCrashEvent {});
        }
    }

    pub(super) fn poll_progress(&mut self, cx: &mut Context<'_>) -> Poll<()> {
        if self.start_ready_jobs() || self.poll_events(cx) || self.poll_navigation(cx) {
            return Poll::Ready(());
        }
        if self.is_settled() {
            return self.poll_deferred(cx);
        }
        Poll::Pending
    }

    fn poll_events(&mut self, cx: &mut Context<'_>) -> bool {
        if let Some(event) = poll_receiver(&mut self.network_events, cx) {
            self.observe_network_event(event);
            return true;
        }
        if let Some(event) = poll_receiver(&mut self.tab_events, cx) {
            self.queue_tab_event(event);
            return true;
        }
        if let Some(event) = poll_receiver(&mut self.prompts, cx) {
            self.push_prompt_event(event);
            return true;
        }
        false
    }

    fn poll_navigation(&mut self, cx: &mut Context<'_>) -> bool {
        let Some(navigation) = &mut self.navigation else {
            return false;
        };
        if let Some((index, outcome)) = poll_outcomes(&mut navigation.evaluations, cx) {
            let deferred = navigation.evaluations.remove(index);
            self.messages.push(deferred.request.reply(outcome));
            return true;
        }
        if !navigation.evaluations.is_empty()
            || navigation.clear_handles.as_mut().poll(cx).is_pending()
        {
            return false;
        }
        let timestamp = navigation.timestamp;
        self.navigation = None;
        self.push_navigated(timestamp);
        true
    }

    fn poll_deferred(&mut self, cx: &mut Context<'_>) -> Poll<()> {
        let Some((index, outcome)) = poll_outcomes(&mut self.deferred, cx) else {
            return Poll::Pending;
        };
        let deferred = self.deferred.remove(index);
        self.drain_ready_events();
        self.queue_reply(deferred.evaluation, deferred.request.reply(outcome));
        Poll::Ready(())
    }

    fn drain_ready_events(&mut self) {
        for _ in 0..MAX_DRAIN_PER_CHANNEL {
            let Some(Ok(event)) = self.network_events.as_mut().map(mpsc::Receiver::try_recv) else {
                break;
            };
            self.observe_network_event(event);
        }
        for _ in 0..MAX_DRAIN_PER_CHANNEL {
            let Some(Ok(event)) = self.tab_events.as_mut().map(mpsc::Receiver::try_recv) else {
                break;
            };
            self.queue_tab_event(event);
        }
        for _ in 0..MAX_DRAIN_PER_CHANNEL {
            let Some(Ok(event)) = self.prompts.as_mut().map(mpsc::Receiver::try_recv) else {
                break;
            };
            self.push_prompt_event(event);
        }
    }

    fn queue_tab_event(&mut self, event: TabEvent) {
        let timestamp = self.timestamp();
        self.jobs.push_back(Job::Event { event, timestamp });
    }

    fn observe_network_event(&mut self, event: NetworkEvent) {
        if let Some(idleness) = &mut self.lifecycle_idleness {
            idleness.observe(&event, Instant::now());
        }
        let timestamp = self.timestamp();
        self.handle_network_event(event, timestamp);
    }

    fn timestamp(&self) -> f64 {
        self.clock_origin.elapsed().as_secs_f64()
    }

    fn start_ready_jobs(&mut self) -> bool {
        let mut started = false;
        while self.navigation.is_none()
            && let Some(job) = self.jobs.pop_front()
        {
            if self
                .evaluating
                .is_some_and(|frame| job.destroys_context_of(frame))
            {
                self.jobs.push_front(job);
                break;
            }
            match job {
                Job::Event { event, timestamp } => self.handle_tab_event(event, timestamp),
                Job::Reply(reply) => self.messages.push(reply),
            }
            started = true;
        }
        started
    }

    fn handle_tab_event(&mut self, event: TabEvent, timestamp: f64) {
        match event {
            TabEvent::Navigated { .. } => self.begin_navigation(timestamp),
            TabEvent::SameDocumentNavigation {
                frame: FrameId::MAIN,
                url,
                kind,
                ..
            } => self.push_navigated_within_document(url, kind),
            TabEvent::DocumentOpened => self.push_document_opened(timestamp),
            TabEvent::Load => {
                self.push_lifecycle_event("load", timestamp);
                self.push_event(&protocol::page::LoadEventFiredEvent {
                    timestamp: protocol::network::MonotonicTime(timestamp),
                });
            }
            TabEvent::DomContentLoaded => {
                self.push_lifecycle_event("DOMContentLoaded", timestamp);
                self.push_event(&protocol::page::DomContentEventFiredEvent {
                    timestamp: protocol::network::MonotonicTime(timestamp),
                });
                if let Some(idleness) = &mut self.lifecycle_idleness {
                    idleness.start(Instant::now());
                }
            }
            TabEvent::NavigationBegan { navigation, .. }
            | TabEvent::DocumentCommitted { navigation, .. } => {
                self.current_loader = Some(navigation);
            }
            TabEvent::NavigationRequested { navigation, url } => {
                self.navigation_requested(navigation, url, timestamp);
            }
            TabEvent::NavigationResponded {
                navigation,
                status,
                status_text,
                url,
                headers,
                request_id,
                body_len,
            } => {
                let response = NavigationResponse {
                    navigation,
                    status,
                    status_text,
                    url,
                    headers,
                    request_id,
                    body_len,
                };
                self.navigation_responded(response, timestamp);
            }
            event => self.handle_frame_or_script_event(event, timestamp),
        }
    }

    fn handle_frame_or_script_event(&mut self, event: TabEvent, timestamp: f64) {
        match event {
            TabEvent::FrameAttached { frame, parent, .. } => self.frame_attached(frame, parent),
            TabEvent::FrameNavigated { frame, parent, url } => {
                self.frame_navigated(frame, parent, &url);
            }
            TabEvent::FrameDetached {
                frame, descendants, ..
            } => self.frame_detached(frame, &descendants),
            // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds
            TabEvent::ContentScriptWorld { frame, name, .. } => {
                self.push_content_script_context(frame, name);
            }
            TabEvent::Binding { name, payload, .. } => self.push_binding_called(name, payload),
            TabEvent::Console { level, args, .. } => {
                self.push_console_called(level, &args, timestamp);
            }
            TabEvent::ExceptionThrown {
                text,
                filename,
                line,
                column,
                ..
            } => self.push_exception_thrown(
                protocol::runtime::ExceptionDetails {
                    exception_id: next_exception_id(),
                    text,
                    line_number: i64::from(line),
                    column_number: i64::from(column),
                    script_id: None,
                    url: Some(filename),
                    stack_trace: None,
                    exception: None,
                    execution_context_id: self.contexts.main(),
                    exception_meta_data: None,
                },
                timestamp,
            ),
            TabEvent::ScreencastFrame(frame) => self.push_screencast_frame(&frame),
            _ => {}
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-callFunctionOn — an evaluation outstanding when the navigation arrives belongs to the document it destroys, so it is answered first; one started later belongs to the next document.
    fn begin_navigation(&mut self, timestamp: f64) {
        let evaluations = self
            .deferred
            .extract_if(.., |deferred| deferred.evaluation == Some(FrameId::MAIN))
            .collect();
        let tab = self.tab.clone();
        self.navigation = Some(PendingNavigation {
            timestamp,
            evaluations,
            clear_handles: Box::pin(async move {
                let _ = tab
                    .execute_script(ExecuteScriptOptions {
                        target: ExecutionTarget::MAIN,
                        source: browser::ScriptSource::BrowserStrict(RUNTIME_CLEAR_HANDLES),
                        timeout: None,
                    })
                    .await;
            }),
        });
    }

    fn push_navigated(&mut self, timestamp: f64) {
        if let Some(idleness) = &mut self.lifecycle_idleness {
            idleness.reset();
        }
        let url = self.main_url();
        // https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-Frame
        let loader_id = self
            .current_loader
            .get_or_insert_with(NavigationId::mint)
            .to_string();
        self.frame_urls.insert(FrameId::MAIN, url.clone());
        self.replace_all_contexts(&url);
        self.push_event(&protocol::page::FrameNavigatedEvent {
            frame: frame_object(
                &self.main_frame_id().0,
                None,
                &loader_id,
                &url,
                secure_context_type(&url, false),
            ),
            r#type: protocol::page::NavigationType::Navigation,
        });
        self.push_lifecycle_event("init", timestamp);
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-navigatedWithinDocument
    fn push_navigated_within_document(&mut self, url: String, kind: SameDocumentKind) {
        use protocol::page::NavigatedWithinDocumentNavigationType as NavigationType;
        // https://source.chromium.org/chromium/chromium/src/+/main:third_party/blink/renderer/core/inspector/inspector_page_agent.cc — NavigationTypeToProtocolString
        let navigation_type = match kind {
            SameDocumentKind::Fragment => NavigationType::Fragment,
            SameDocumentKind::HistoryUpdate => NavigationType::HistoryApi,
            SameDocumentKind::Traversal => NavigationType::Other,
        };
        self.push_event(&protocol::page::NavigatedWithinDocumentEvent {
            frame_id: self.main_frame_id(),
            url,
            navigation_type,
        });
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-documentOpened
    fn push_document_opened(&mut self, timestamp: f64) {
        if let Some(idleness) = &mut self.lifecycle_idleness {
            idleness.reset();
        }
        let url = self.main_url();
        self.push_event(&protocol::page::DocumentOpenedEvent {
            frame: frame_object(
                &self.main_frame_id().0,
                None,
                &self.current_loader_id(),
                &url,
                secure_context_type(&url, false),
            ),
        });
        self.push_lifecycle_event("init", timestamp);
    }

    fn main_url(&self) -> String {
        self.tab.target_info().map_or_default(|info| info.url)
    }

    pub(super) fn main_frame_id(&self) -> protocol::page::FrameId {
        self.protocol_frame_id(FrameId::MAIN)
    }

    pub(super) fn protocol_frame_id(&self, frame: FrameId) -> protocol::page::FrameId {
        protocol::page::FrameId(cdp_frame_id(self.tab.id(), frame))
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-lifecycleEvent
    pub(in crate::core::session) fn current_loader_id(&self) -> String {
        self.current_loader
            .map_or_default(|loader| loader.to_string())
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-lifecycleEvent
    fn push_lifecycle_event(&mut self, name: &str, timestamp: f64) {
        if self.lifecycle_idleness.is_none() {
            return;
        }
        self.push_event(&protocol::page::LifecycleEventEvent {
            frame_id: self.main_frame_id(),
            loader_id: protocol::network::LoaderId(self.current_loader_id()),
            name: name.to_owned(),
            timestamp: protocol::network::MonotonicTime(timestamp),
        });
    }

    fn push_elapsed_idle_periods(&mut self) {
        let Some(idleness) = &mut self.lifecycle_idleness else {
            return;
        };
        for period in idleness.take_elapsed(Instant::now()) {
            let timestamp = period
                .since
                .saturating_duration_since(self.clock_origin)
                .as_secs_f64();
            self.push_lifecycle_event(period.lifecycle_name, timestamp);
        }
    }

    pub(super) fn idle_deadline(&self) -> Option<Instant> {
        self.lifecycle_idleness.as_ref()?.deadline()
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/protocol/page_handler.cc — DidRunJavaScriptDialog runs in the browser process, so a dialog is reported while the page that opened it is blocked.
    fn push_prompt_event(&mut self, event: PromptEvent) {
        self.start_ready_jobs();
        match event {
            PromptEvent::Opened {
                info,
                handler,
                held,
            } if held || handler.notifies() => {
                self.push_event(&protocol::page::JavascriptDialogOpeningEvent {
                    url: self.main_url(),
                    frame_id: self.protocol_frame_id(info.frame),
                    message: info.message,
                    r#type: dialog_type(info.kind),
                    has_browser_handler: true,
                    default_prompt: Some(info.default_value.unwrap_or_default()),
                });
            }
            PromptEvent::Closed {
                frame,
                accepted,
                user_text,
                ..
            } => {
                self.push_event(&protocol::page::JavascriptDialogClosedEvent {
                    frame_id: self.protocol_frame_id(frame),
                    result: accepted,
                    user_input: user_text.unwrap_or_default(),
                });
            }
            PromptEvent::Opened { .. } => {}
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-screencastFrame
    fn push_screencast_frame(&mut self, frame: &ScreencastFrame) {
        if self
            .screencast
            .as_ref()
            .is_none_or(|screencast| screencast.session_id != frame.session_id)
        {
            return;
        }
        let Ok(session_id) = i64::try_from(frame.session_id) else {
            logging::error!(target: "cdp", "screencast session {} is out of range", frame.session_id);
            return;
        };
        let metadata = &frame.metadata;
        self.push_event(&protocol::page::ScreencastFrameEvent {
            data: BASE64_STANDARD.encode(&frame.data),
            metadata: protocol::page::ScreencastFrameMetadata {
                offset_top: metadata.offset_top,
                page_scale_factor: metadata.page_scale_factor,
                device_width: metadata.device_width,
                device_height: metadata.device_height,
                scroll_offset_x: metadata.scroll_offset_x,
                scroll_offset_y: metadata.scroll_offset_y,
                timestamp: Some(protocol::network::TimeSinceEpoch(metadata.timestamp)),
                monotonic_timestamp: None,
            },
            session_id,
        });
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-bindingCalled
    fn push_binding_called(&mut self, name: String, payload: String) {
        let Some(execution_context_id) = self.contexts.main() else {
            logging::warn!(target: "cdp", "Runtime.bindingCalled {name} arrived before tab {} had a context", self.tab.id());
            return;
        };
        self.push_event(&protocol::runtime::BindingCalledEvent {
            name,
            payload,
            execution_context_id,
        });
    }

    fn push_exception_thrown(
        &mut self,
        exception_details: protocol::runtime::ExceptionDetails,
        timestamp: f64,
    ) {
        self.push_event(&protocol::runtime::ExceptionThrownEvent {
            timestamp: protocol::runtime::Timestamp(timestamp),
            exception_details,
        });
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-consoleAPICalled
    fn push_console_called(&mut self, level: ConsoleLevel, args: &str, timestamp: f64) {
        let args = match serde_json::from_str::<Value>(args)
            .map_err(|error| error.to_string())
            .and_then(|value| {
                <Vec<protocol::runtime::RemoteObject> as protocol::FromValue>::from_value(&value)
                    .map_err(|error| error.to_string())
            }) {
            Ok(args) => args,
            Err(error) => {
                logging::error!(target: "cdp", "console arguments are not RemoteObjects: {error}");
                return;
            }
        };
        let Some(execution_context_id) = self.contexts.main() else {
            logging::warn!(target: "cdp", "Runtime.consoleAPICalled arrived before tab {} had a context", self.tab.id());
            return;
        };
        self.push_event(&protocol::runtime::ConsoleApiCalledEvent {
            r#type: console_api_type(level),
            args,
            execution_context_id,
            timestamp: protocol::runtime::Timestamp(timestamp),
            stack_trace: None,
            context: None,
        });
    }
}

fn poll_receiver<T>(receiver: &mut Option<mpsc::Receiver<T>>, cx: &mut Context<'_>) -> Option<T> {
    match receiver.as_mut()?.poll_recv(cx) {
        Poll::Ready(Some(event)) => Some(event),
        Poll::Ready(None) => {
            *receiver = None;
            None
        }
        Poll::Pending => None,
    }
}

fn poll_outcomes(deferred: &mut [DeferredReply], cx: &mut Context<'_>) -> Option<(usize, Outcome)> {
    deferred
        .iter_mut()
        .enumerate()
        .find_map(
            |(index, deferred)| match deferred.outcome.as_mut().poll(cx) {
                Poll::Ready(outcome) => Some((index, outcome)),
                Poll::Pending => None,
            },
        )
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-DialogType
fn dialog_type(kind: browser::PromptKind) -> protocol::page::DialogType {
    match kind {
        browser::PromptKind::Alert => protocol::page::DialogType::Alert,
        browser::PromptKind::Confirm => protocol::page::DialogType::Confirm,
        browser::PromptKind::Prompt => protocol::page::DialogType::Prompt,
        browser::PromptKind::BeforeUnload => protocol::page::DialogType::Beforeunload,
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-consoleAPICalled
fn console_api_type(level: ConsoleLevel) -> protocol::runtime::ConsoleApiCalledType {
    use protocol::runtime::ConsoleApiCalledType;
    match level {
        ConsoleLevel::Log | ConsoleLevel::TimeLog => ConsoleApiCalledType::Log,
        ConsoleLevel::Debug => ConsoleApiCalledType::Debug,
        ConsoleLevel::Info => ConsoleApiCalledType::Info,
        ConsoleLevel::Warning => ConsoleApiCalledType::Warning,
        ConsoleLevel::Error => ConsoleApiCalledType::Error,
        ConsoleLevel::Assert => ConsoleApiCalledType::Assert,
        ConsoleLevel::Trace => ConsoleApiCalledType::Trace,
        ConsoleLevel::Dir => ConsoleApiCalledType::Dir,
        ConsoleLevel::DirXml => ConsoleApiCalledType::Dirxml,
        ConsoleLevel::Table => ConsoleApiCalledType::Table,
        ConsoleLevel::StartGroup => ConsoleApiCalledType::StartGroup,
        ConsoleLevel::StartGroupCollapsed => ConsoleApiCalledType::StartGroupCollapsed,
        ConsoleLevel::EndGroup => ConsoleApiCalledType::EndGroup,
        ConsoleLevel::Clear => ConsoleApiCalledType::Clear,
        ConsoleLevel::Count => ConsoleApiCalledType::Count,
        ConsoleLevel::TimeEnd => ConsoleApiCalledType::TimeEnd,
    }
}
