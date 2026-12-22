use std::collections::{HashMap, HashSet, VecDeque};
use std::future::{Future, poll_fn};
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use browser::{
    ActivePromptInfo, AutomationSession, BrowserHandle, BrowserLifecycleEvent, ConsoleLevel,
    DownloadEvent, ExecuteScriptOptions, ExecutionTarget, FrameId, FrameInfo, InterceptId,
    NetworkEvent, NetworkRequestId, PromptEvent, SameDocumentKind, ScreencastFrame, TabEvent,
    TabHandle, TabId, UserContextId,
};
use serde_json::{Value, json};
use tokio::sync::{broadcast, mpsc};

use cdp_protocol as protocol;

use crate::core::dispatch;
use crate::core::dispatch::{
    DispatchError, DispatchResult, RUNTIME_CLEAR_HANDLES, Request, Target, cdp_frame_id,
    error_reply, frame_object, push_event, reply_message, target_info, url_security_origin,
};
use crate::core::files::{BoxFuture, FileReader};

mod domains;

const DEFAULT_BROWSER_CONTEXT_ID: &str = "tinybrowser-default";
fn cdp_context_id(uc: &UserContextId) -> String {
    if uc.is_default() {
        DEFAULT_BROWSER_CONTEXT_ID.to_owned()
    } else {
        uc.as_str().to_owned()
    }
}

fn user_context_from_cdp(id: &str) -> Option<UserContextId> {
    if id == DEFAULT_BROWSER_CONTEXT_ID {
        Some(UserContextId::default_context())
    } else {
        UserContextId::parse(id)
    }
}

pub struct Session {
    browser: BrowserHandle,
    automation: AutomationSession,
    sessions: HashMap<String, Target>,
    next_session_id: u64,
    tab: Option<TabHandle>,
    files: Arc<dyn FileReader>,
    subscriptions: Vec<TabSubscription>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Inspector/#event-targetCrashed
    crashed_sessions: HashSet<(TabId, Option<String>)>,
    lifecycle: broadcast::Receiver<BrowserLifecycleEvent>,
    jobs: VecDeque<EventJob>,
    pending: Option<Box<PendingEvent>>,
    deferred: Vec<DeferredReply>,
    phase: Phase,
    clock_origin: Instant,
    auto_attach: bool,
    auto_attach_reply_to: Option<String>,
    auto_attached_tabs: HashSet<TabId>,
    discover_targets: bool,
    discover_targets_reply_to: Option<String>,
    network_enabled: HashSet<TabId>,
    prompt_tabs: HashSet<TabId>,
    fetch_intercepts: HashMap<TabId, Vec<InterceptId>>,
    network_rx: Option<tokio::sync::broadcast::Receiver<NetworkEvent>>,
    prompt_rx: Option<tokio::sync::broadcast::Receiver<PromptEvent>>,
    downloads_rx: Option<tokio::sync::broadcast::Receiver<DownloadEvent>>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-setDownloadBehavior — the sessions that passed eventsEnabled.
    download_sessions: HashSet<Option<String>>,
    compiled_scripts: HashMap<String, (TabId, String)>,
    compiled_script_order: VecDeque<String>,
    next_script: u64,
    events: Vec<Value>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-lifecycleEvent
    current_loaders: HashMap<TabId, browser::NavigationId>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-consoleAPICalled
    default_contexts: HashMap<TabId, protocol::runtime::ExecutionContextId>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-executionContextCreated
    frame_contexts: HashMap<(TabId, FrameId), protocol::runtime::ExecutionContextId>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-setLifecycleEventsEnabled
    lifecycle_events: bool,
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-lifecycleEvent — networkAlmostIdle and networkIdle follow each frame's in-flight request count
    idle_states: HashMap<TabId, IdleState>,
    isolated_worlds: HashMap<(TabId, FrameId), Vec<String>>,
    isolated_contexts: HashMap<protocol::runtime::ExecutionContextId, (TabId, FrameId, String)>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-executionContextCreated — a content-script world reports its frame's document origin, so the session remembers the last committed URL of every frame.
    frame_urls: HashMap<(TabId, FrameId), String>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-Frame — a frame inherits its secure context from every ancestor
    frame_parents: HashMap<(TabId, FrameId), FrameId>,
    omit_background: HashMap<TabId, bool>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast
    screencast: HashMap<TabId, ScreencastState>,
    next_screencast: u64,
    response_body_ids: HashMap<String, (TabId, browser::NetworkRequestId)>,
    response_body_order: VecDeque<String>,
    next_context: i64,
}

struct TabSubscription {
    tab: TabHandle,
    session: Option<String>,
    events: mpsc::Receiver<TabEvent>,
}

struct DeferredReply {
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-callFunctionOn — a reply that settled before a navigation is owed to the client before the events that destroy the evaluated context, or the client rejects the call and never sees the result.
    evaluation: Option<(TabId, FrameId)>,
    reply: BoxFuture<'static, Value>,
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast
struct ScreencastState {
    tab: TabHandle,
    session: Option<String>,
    session_id: u64,
    subscribed: bool,
}

// https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/loader/idleness_detector.cc — a per-frame network idleness detector restarted by every commit and by DOMContentLoaded
#[derive(Default)]
struct IdleState {
    in_flight: HashSet<NetworkRequestId>,
    dom_content_loaded: bool,
    almost_idle_period: bool,
    idle_period: bool,
    almost_quiet_since: Option<Instant>,
    idle_quiet_since: Option<Instant>,
}

// https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/loader/idleness_detector.h — kNetworkQuietWindow and the two active-request thresholds
const NETWORK_QUIET_WINDOW: Duration = Duration::from_millis(500);
const NETWORK_ALMOST_IDLE_REQUESTS: usize = 2;

enum EventJob {
    Tab {
        tab: Box<TabHandle>,
        session: Option<String>,
        event: TabEvent,
        timestamp: f64,
        evaluations: Vec<BoxFuture<'static, Value>>,
    },
    Lifecycle(BrowserLifecycleEvent),
    Prompt(PromptEvent),
}

enum CreatedInfos {
    Discovered(Box<protocol::target::TargetInfo>),
    Attached(Box<protocol::target::TargetInfo>),
    Both {
        discovered: Box<protocol::target::TargetInfo>,
        attached: Box<protocol::target::TargetInfo>,
    },
}

enum PendingEvent {
    Navigated {
        tab: TabHandle,
        session: Option<String>,
        timestamp: f64,
        progress: BoxFuture<'static, (String, Vec<Value>)>,
    },
    SameDocument {
        tab: TabHandle,
        session: Option<String>,
        kind: SameDocumentKind,
        url: BoxFuture<'static, String>,
    },
    DocumentOpened {
        tab: TabHandle,
        session: Option<String>,
        timestamp: f64,
        url: BoxFuture<'static, String>,
    },
    LifecycleCreated {
        tab: TabId,
        infos: BoxFuture<'static, CreatedInfos>,
    },
    PromptOpened {
        info: ActivePromptInfo,
        url: BoxFuture<'static, String>,
    },
}

enum ResolvedWork {
    Navigated {
        tab: TabHandle,
        session: Option<String>,
        timestamp: f64,
        url: String,
        replies: Vec<Value>,
    },
    SameDocument {
        tab: TabHandle,
        session: Option<String>,
        kind: SameDocumentKind,
        url: String,
    },
    DocumentOpened {
        tab: TabHandle,
        session: Option<String>,
        timestamp: f64,
        url: String,
    },
    LifecycleCreated {
        tab: TabId,
        infos: CreatedInfos,
    },
    PromptOpened {
        info: ActivePromptInfo,
        url: String,
    },
}

enum WorkState {
    Pending(Box<PendingEvent>),
    Ready(Box<ResolvedWork>),
}

impl PendingEvent {
    fn poll(mut self: Box<Self>, cx: &mut Context<'_>) -> WorkState {
        match *self {
            PendingEvent::Navigated {
                tab,
                session,
                timestamp,
                mut progress,
            } => match progress.as_mut().poll(cx) {
                Poll::Ready((url, replies)) => {
                    WorkState::Ready(Box::new(ResolvedWork::Navigated {
                        tab,
                        session,
                        timestamp,
                        url,
                        replies,
                    }))
                }
                Poll::Pending => {
                    *self = PendingEvent::Navigated {
                        tab,
                        session,
                        timestamp,
                        progress,
                    };
                    WorkState::Pending(self)
                }
            },
            PendingEvent::SameDocument {
                tab,
                session,
                kind,
                mut url,
            } => match url.as_mut().poll(cx) {
                Poll::Ready(url) => WorkState::Ready(Box::new(ResolvedWork::SameDocument {
                    tab,
                    session,
                    kind,
                    url,
                })),
                Poll::Pending => {
                    *self = PendingEvent::SameDocument {
                        tab,
                        session,
                        kind,
                        url,
                    };
                    WorkState::Pending(self)
                }
            },
            PendingEvent::DocumentOpened {
                tab,
                session,
                timestamp,
                mut url,
            } => match url.as_mut().poll(cx) {
                Poll::Ready(url) => WorkState::Ready(Box::new(ResolvedWork::DocumentOpened {
                    tab,
                    session,
                    timestamp,
                    url,
                })),
                Poll::Pending => {
                    *self = PendingEvent::DocumentOpened {
                        tab,
                        session,
                        timestamp,
                        url,
                    };
                    WorkState::Pending(self)
                }
            },
            PendingEvent::LifecycleCreated { tab, mut infos } => match infos.as_mut().poll(cx) {
                Poll::Ready(infos) => {
                    WorkState::Ready(Box::new(ResolvedWork::LifecycleCreated { tab, infos }))
                }
                Poll::Pending => {
                    *self = PendingEvent::LifecycleCreated { tab, infos };
                    WorkState::Pending(self)
                }
            },
            PendingEvent::PromptOpened { info, mut url } => match url.as_mut().poll(cx) {
                Poll::Ready(url) => {
                    WorkState::Ready(Box::new(ResolvedWork::PromptOpened { info, url }))
                }
                Poll::Pending => {
                    *self = PendingEvent::PromptOpened { info, url };
                    WorkState::Pending(self)
                }
            },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Flow {
    Continue,
    CloseBrowser,
}

#[derive(Debug)]
#[must_use]
pub struct SessionReply {
    pub flow: Flow,
    pub messages: Vec<String>,
}

enum Phase {
    Running,
    Finished,
}

struct Outcome {
    reply: Value,
    close: bool,
    deferred: bool,
    evaluation: Option<(TabId, FrameId)>,
}

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-executionContextsCleared — main-frame navigation clears every context on the tab; child-frame navigation destroys only that frame's contexts.
fn destroys_evaluation_context(job: &EventJob, tab_id: TabId, frame: FrameId) -> bool {
    match job {
        EventJob::Tab {
            tab,
            event: TabEvent::Navigated,
            ..
        } => tab.id() == tab_id,
        EventJob::Tab {
            tab,
            event: TabEvent::FrameNavigated {
                frame: navigated, ..
            },
            ..
        } => tab.id() == tab_id && *navigated == frame,
        _ => false,
    }
}

impl Session {
    pub fn new(browser: BrowserHandle, tab: Option<TabHandle>, files: Arc<dyn FileReader>) -> Self {
        let lifecycle = browser.subscribe();
        let automation = browser.open_automation_session();
        Self {
            browser,
            automation,
            sessions: HashMap::new(),
            next_session_id: 1,
            tab,
            files,
            subscriptions: Vec::new(),
            crashed_sessions: HashSet::new(),
            lifecycle,
            jobs: VecDeque::new(),
            pending: None,
            deferred: Vec::new(),
            phase: Phase::Running,
            clock_origin: Instant::now(),
            auto_attach: false,
            auto_attach_reply_to: None,
            auto_attached_tabs: HashSet::new(),
            discover_targets: false,
            discover_targets_reply_to: None,
            network_enabled: HashSet::new(),
            prompt_tabs: HashSet::new(),
            fetch_intercepts: HashMap::new(),
            network_rx: None,
            prompt_rx: None,
            downloads_rx: None,
            download_sessions: HashSet::new(),
            compiled_scripts: HashMap::new(),
            compiled_script_order: VecDeque::new(),
            next_script: 1,
            events: Vec::new(),
            current_loaders: HashMap::new(),
            default_contexts: HashMap::new(),
            frame_contexts: HashMap::new(),
            lifecycle_events: false,
            idle_states: HashMap::new(),
            isolated_worlds: HashMap::new(),
            frame_urls: HashMap::new(),
            frame_parents: HashMap::new(),
            isolated_contexts: HashMap::new(),
            omit_background: HashMap::new(),
            screencast: HashMap::new(),
            next_screencast: 0,
            response_body_ids: HashMap::new(),
            response_body_order: VecDeque::new(),
            next_context: 1000,
        }
    }

    pub async fn handle(&mut self, text: &str) -> SessionReply {
        self.finish_pending().await;
        let outcome = self.dispatch_text(text).await;
        if !outcome.deferred {
            if outcome.close {
                self.events.push(outcome.reply);
            } else {
                self.push_reply_with_ready_events(outcome.evaluation, outcome.reply)
                    .await;
            }
        }
        let flow = if outcome.close {
            Flow::CloseBrowser
        } else {
            Flow::Continue
        };
        SessionReply {
            flow,
            messages: self.flush_events(),
        }
    }

    fn defer<F>(&mut self, future: F)
    where
        F: Future<Output = Value> + Send + 'static,
    {
        self.deferred.push(DeferredReply {
            evaluation: None,
            reply: Box::pin(future),
        });
    }

    fn defer_evaluation<F>(&mut self, tab: TabId, frame: FrameId, future: F)
    where
        F: Future<Output = Value> + Send + 'static,
    {
        self.deferred.push(DeferredReply {
            evaluation: Some((tab, frame)),
            reply: Box::pin(future),
        });
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-callFunctionOn — the reply to an evaluation of this frame must leave before the navigation events that clear its context.
    fn take_evaluation_replies(
        &mut self,
        tab: TabId,
        frame: FrameId,
    ) -> Vec<BoxFuture<'static, Value>> {
        let mut kept = Vec::with_capacity(self.deferred.len());
        let mut taken = Vec::new();
        for deferred in std::mem::take(&mut self.deferred) {
            if deferred.evaluation == Some((tab, frame)) {
                taken.push(deferred.reply);
            } else {
                kept.push(deferred);
            }
        }
        self.deferred = kept;
        taken
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-callFunctionOn — an evaluation outstanding when the navigation arrives belongs to the document it destroys, so its reply is taken now; one started later belongs to the next document.
    fn push_tab_job(
        &mut self,
        tab: TabHandle,
        session: Option<String>,
        event: TabEvent,
        timestamp: f64,
    ) {
        let evaluations = if matches!(event, TabEvent::Navigated) {
            self.take_evaluation_replies(tab.id(), FrameId::MAIN)
        } else {
            Vec::new()
        };
        self.jobs.push_back(EventJob::Tab {
            tab: Box::new(tab),
            session,
            event,
            timestamp,
            evaluations,
        });
    }

    #[must_use]
    pub fn is_done(&self) -> bool {
        matches!(self.phase, Phase::Finished)
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-stopScreencast — a closed CDP connection leaves no renderer painting for a screencast nobody reads.
    pub async fn shutdown(&mut self) {
        let states: Vec<ScreencastState> =
            self.screencast.drain().map(|(_, state)| state).collect();
        for state in states {
            if let Err(error) = state.tab.stop_screencast().await {
                logging::warn!(target: "cdp", "stopping screencast failed: {error}");
            }
        }
        self.sessions.clear();
        self.stop_subscriptions();
        self.tab = None;
    }

    pub async fn wait(&mut self) -> Vec<String> {
        loop {
            let messages = self.flush_events();
            if !messages.is_empty() || matches!(self.phase, Phase::Finished) {
                return messages;
            }
            if self.pending.is_none()
                && let Some(job) = self.jobs.pop_front()
            {
                self.start_job(job);
                continue;
            }
            let idle_deadline = self.idle_deadline();
            let wake = tokio::select! {
                biased;
                result = self.lifecycle.recv() => Wake::Lifecycle(result),
                result = recv_optional(&mut self.network_rx) => Wake::Network(result),
                result = recv_optional(&mut self.prompt_rx) => Wake::Prompt(result),
                result = recv_optional(&mut self.downloads_rx) => Wake::Download(result),
                (tab, session, event) = next_subscription(&mut self.subscriptions) => {
                    Wake::Subscription(tab, session, event)
                }
                work = next_work(&mut self.pending) => Wake::Work(work),
                (index, reply) = next_deferred(&mut self.deferred), if self.pending.is_none() && self.jobs.is_empty() => {
                    Wake::Deferred(index, reply)
                }
                () = wait_for_idle(idle_deadline) => Wake::Idle,
            };
            match wake {
                Wake::Lifecycle(Ok(event)) => self.jobs.push_back(EventJob::Lifecycle(event)),
                Wake::Lifecycle(Err(broadcast::error::RecvError::Lagged(skipped))) => {
                    logging::warn!(
                        target: "cdp",
                        "lifecycle broadcast lagged by {skipped} events; resyncing targets"
                    );
                    self.resync_lifecycle_tabs();
                }
                Wake::Lifecycle(Err(broadcast::error::RecvError::Closed)) => {
                    self.phase = Phase::Finished;
                }
                Wake::Network(Ok(event)) => {
                    let messages = self.handle_network_event(event);
                    self.events.extend(messages);
                }
                Wake::Network(Err(broadcast::error::RecvError::Lagged(skipped))) => {
                    logging::warn!(target: "cdp", "network broadcast lagged by {skipped} events");
                }
                Wake::Network(Err(broadcast::error::RecvError::Closed)) => self.network_rx = None,
                Wake::Prompt(Ok(event)) => self.jobs.push_back(EventJob::Prompt(event)),
                Wake::Prompt(Err(broadcast::error::RecvError::Lagged(skipped))) => {
                    logging::warn!(target: "cdp", "prompt broadcast lagged by {skipped} events");
                }
                Wake::Prompt(Err(broadcast::error::RecvError::Closed)) => self.prompt_rx = None,
                Wake::Download(Ok(event)) => self.push_download_event(&event),
                Wake::Download(Err(broadcast::error::RecvError::Lagged(skipped))) => {
                    logging::warn!(target: "cdp", "download broadcast lagged by {skipped} events");
                }
                Wake::Download(Err(broadcast::error::RecvError::Closed)) => {
                    self.downloads_rx = None;
                }
                Wake::Subscription(tab, session, event) => {
                    let timestamp = self.clock_origin.elapsed().as_secs_f64();
                    self.push_tab_job(tab, session, event, timestamp);
                }
                Wake::Work(work) => self.apply_work(work),
                Wake::Idle => {}
                Wake::Deferred(index, reply) => {
                    let deferred = self.deferred.remove(index);
                    self.push_reply_with_ready_events(deferred.evaluation, reply)
                        .await;
                }
            }
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-consoleAPICalled — flush queued tab and browser events before a command reply leaves the session, while keeping an evaluation reply ahead of any navigation that destroys its context.
    async fn push_reply_with_ready_events(
        &mut self,
        evaluation: Option<(TabId, FrameId)>,
        reply: Value,
    ) {
        self.drain_ready_channels();
        let Some((tab, frame)) = evaluation else {
            self.finish_pending().await;
            self.events.push(reply);
            return;
        };
        let mut reply = Some(reply);
        loop {
            if self.pending.is_some() {
                let work = next_work(&mut self.pending).await;
                self.apply_work(work);
                continue;
            }
            let Some(job) = self.jobs.pop_front() else {
                break;
            };
            if destroys_evaluation_context(&job, tab, frame)
                && let Some(reply) = reply.take()
            {
                self.events.push(reply);
            }
            self.start_job(job);
        }
        if let Some(reply) = reply {
            self.events.push(reply);
        }
    }

    fn drain_ready_channels(&mut self) {
        for _ in 0..MAX_DRAIN_PER_CHANNEL {
            match self.lifecycle.try_recv() {
                Ok(event) => self.jobs.push_back(EventJob::Lifecycle(event)),
                Err(broadcast::error::TryRecvError::Lagged(skipped)) => {
                    logging::warn!(
                        target: "cdp",
                        "lifecycle broadcast lagged by {skipped} events; resyncing targets"
                    );
                    self.resync_lifecycle_tabs();
                }
                Err(broadcast::error::TryRecvError::Empty) => break,
                Err(broadcast::error::TryRecvError::Closed) => {
                    self.phase = Phase::Finished;
                    break;
                }
            }
        }
        for event in drain_broadcast(&mut self.network_rx, "network") {
            let messages = self.handle_network_event(event);
            self.events.extend(messages);
        }
        for event in drain_broadcast(&mut self.prompt_rx, "prompt") {
            self.jobs.push_back(EventJob::Prompt(event));
        }
        for event in drain_broadcast(&mut self.downloads_rx, "download") {
            self.push_download_event(&event);
        }
        let mut ended = Vec::new();
        let mut drained = Vec::new();
        for (index, subscription) in self.subscriptions.iter_mut().enumerate() {
            for _ in 0..MAX_DRAIN_PER_CHANNEL {
                match subscription.events.try_recv() {
                    Ok(event) => {
                        let timestamp = self.clock_origin.elapsed().as_secs_f64();
                        drained.push((
                            subscription.tab.clone(),
                            subscription.session.clone(),
                            event,
                            timestamp,
                        ));
                    }
                    Err(mpsc::error::TryRecvError::Empty) => break,
                    Err(mpsc::error::TryRecvError::Disconnected) => {
                        ended.push(index);
                        break;
                    }
                }
            }
        }
        for (tab, session, event, timestamp) in drained {
            self.push_tab_job(tab, session, event, timestamp);
        }
        for index in ended.into_iter().rev() {
            self.subscriptions.remove(index);
        }
    }

    async fn finish_pending(&mut self) {
        loop {
            if self.pending.is_some() {
                let work = next_work(&mut self.pending).await;
                self.apply_work(work);
                continue;
            }
            let Some(job) = self.jobs.pop_front() else {
                break;
            };
            self.start_job(job);
        }
    }

    fn flush_events(&mut self) -> Vec<String> {
        self.emit_due_idle_events();
        std::mem::take(&mut self.events)
            .into_iter()
            .map(|message| message.to_string())
            .collect()
    }

    fn start_job(&mut self, job: EventJob) {
        match job {
            EventJob::Tab {
                tab,
                session,
                event,
                timestamp,
                evaluations,
            } => self.start_tab_job(*tab, session, event, timestamp, evaluations),
            EventJob::Lifecycle(event) => self.start_lifecycle_job(event),
            EventJob::Prompt(event) => self.start_prompt_job(event),
        }
    }

    fn start_tab_job(
        &mut self,
        tab: TabHandle,
        session: Option<String>,
        event: TabEvent,
        timestamp: f64,
        evaluations: Vec<BoxFuture<'static, Value>>,
    ) {
        let work = match event {
            TabEvent::Navigated => {
                let page = tab.clone();
                Some(PendingEvent::Navigated {
                    tab,
                    session,
                    timestamp,
                    progress: Box::pin(async move {
                        let mut replies = Vec::with_capacity(evaluations.len());
                        for evaluation in evaluations {
                            replies.push(evaluation.await);
                        }
                        let url = page.document_url(FrameId::MAIN).await.unwrap_or_default();
                        let _ = page
                            .execute_script(ExecuteScriptOptions {
                                target: ExecutionTarget::MAIN,
                                source: browser::ScriptSource::BrowserStrict(RUNTIME_CLEAR_HANDLES),
                                timeout: None,
                            })
                            .await;
                        (url, replies)
                    }),
                })
            }
            TabEvent::SameDocumentNavigation { frame, kind, .. } if frame == FrameId::MAIN => {
                let page = tab.clone();
                Some(PendingEvent::SameDocument {
                    tab,
                    session,
                    kind,
                    url: Box::pin(async move {
                        page.document_url(FrameId::MAIN).await.unwrap_or_default()
                    }),
                })
            }
            TabEvent::DocumentOpened => {
                let page = tab.clone();
                Some(PendingEvent::DocumentOpened {
                    tab,
                    session,
                    timestamp,
                    url: Box::pin(async move {
                        page.document_url(FrameId::MAIN).await.unwrap_or_default()
                    }),
                })
            }
            event => {
                let messages = self.event_messages(&tab, session.as_deref(), event, timestamp);
                self.events.extend(messages);
                None
            }
        };
        self.pending = work.map(Box::new);
    }

    fn start_lifecycle_job(&mut self, event: BrowserLifecycleEvent) {
        match event {
            BrowserLifecycleEvent::TabCreated {
                tab, user_context, ..
            } => {
                let discover = self.discover_targets;
                let attach = self.auto_attach && !self.auto_attached_tabs.contains(&tab);
                if !discover && !attach {
                    return;
                }
                let browser = self.browser.clone();
                let context_id = cdp_context_id(&user_context);
                let infos = match (discover, attach) {
                    (true, true) => Box::pin(async move {
                        let discovered = Box::new(target_info(&browser, tab, &context_id));
                        let mut attached = target_info(&browser, tab, &context_id);
                        attached.attached = true;
                        CreatedInfos::Both {
                            discovered,
                            attached: Box::new(attached),
                        }
                    }) as BoxFuture<'static, CreatedInfos>,
                    (true, false) => Box::pin(async move {
                        CreatedInfos::Discovered(Box::new(target_info(&browser, tab, &context_id)))
                    }),
                    (false, true) => Box::pin(async move {
                        let mut attached = target_info(&browser, tab, &context_id);
                        attached.attached = true;
                        CreatedInfos::Attached(Box::new(attached))
                    }),
                    (false, false) => return,
                };
                self.pending = Some(Box::new(PendingEvent::LifecycleCreated { tab, infos }));
            }
            BrowserLifecycleEvent::RendererCrashed { tab } => {
                // https://chromedevtools.github.io/devtools-protocol/tot/Inspector/#event-targetCrashed — every session attached to the page target hears about the crash.
                for session in self.sessions_for_tab(tab) {
                    if self.crashed_sessions.insert((tab, session.clone())) {
                        self.push_event(
                            session.as_deref(),
                            &protocol::inspector::TargetCrashedEvent {},
                        );
                    }
                }
                // https://chromedevtools.github.io/devtools-protocol/tot/Target/#event-targetCrashed — only discovery listeners hear it, like Target.targetDestroyed.
                if self.discover_targets {
                    push_target_crashed(
                        &mut self.events,
                        tab,
                        self.discover_targets_reply_to.as_deref(),
                    );
                }
            }
            BrowserLifecycleEvent::RendererReloadedAfterCrash { tab } => {
                // https://chromedevtools.github.io/devtools-protocol/tot/Inspector/#event-targetReloadedAfterCrash — only sessions that saw the crash hear about the recovery.
                let reported: Vec<Option<String>> = self
                    .crashed_sessions
                    .iter()
                    .filter(|(crashed, _)| *crashed == tab)
                    .map(|(_, session)| session.clone())
                    .collect();
                for session in reported {
                    self.crashed_sessions.remove(&(tab, session.clone()));
                    self.push_event(
                        session.as_deref(),
                        &protocol::inspector::TargetReloadedAfterCrashEvent {},
                    );
                }
            }
            BrowserLifecycleEvent::TabClosed { tab, .. } => {
                let messages = self.lifecycle_closed_messages(tab);
                self.events.extend(messages);
            }
        }
    }

    fn start_prompt_job(&mut self, event: PromptEvent) {
        match event {
            PromptEvent::Opened {
                info,
                handler,
                held,
            } => {
                if !held && !handler.notifies() {
                    return;
                }
                let browser = self.browser.clone();
                let tab = info.tab;
                self.pending = Some(Box::new(PendingEvent::PromptOpened {
                    info,
                    url: Box::pin(async move {
                        match browser.tab(tab) {
                            Ok(tab) => tab.document_url(FrameId::MAIN).await.unwrap_or_default(),
                            Err(_) => String::new(),
                        }
                    }),
                }));
            }
            PromptEvent::Closed {
                tab,
                frame,
                accepted,
                user_text,
                ..
            } => {
                let messages =
                    self.prompt_closed_messages(tab, frame, accepted, user_text.as_deref());
                self.events.extend(messages);
            }
        }
    }

    fn apply_work(&mut self, work: ResolvedWork) {
        let messages = match work {
            ResolvedWork::Navigated {
                tab,
                session,
                timestamp,
                url,
                replies,
            } => {
                let mut messages = replies;
                self.reset_idle_detector(tab.id());
                self.push_navigated(&mut messages, &tab, &url, session.as_deref());
                self.push_lifecycle_event(
                    &mut messages,
                    tab.id(),
                    "init",
                    timestamp,
                    session.as_deref(),
                );
                messages
            }
            ResolvedWork::SameDocument {
                tab,
                session,
                kind,
                url,
            } => {
                let mut messages = Vec::new();
                // https://source.chromium.org/chromium/chromium/src/+/main:third_party/blink/renderer/core/inspector/inspector_page_agent.cc — NavigationTypeToProtocolString
                let navigation_type = match kind {
                    SameDocumentKind::Fragment => {
                        protocol::page::NavigatedWithinDocumentNavigationType::Fragment
                    }
                    SameDocumentKind::HistoryUpdate => {
                        protocol::page::NavigatedWithinDocumentNavigationType::HistoryApi
                    }
                    SameDocumentKind::Traversal => {
                        protocol::page::NavigatedWithinDocumentNavigationType::Other
                    }
                };
                push_event(
                    &mut messages,
                    session.as_deref(),
                    &protocol::page::NavigatedWithinDocumentEvent {
                        frame_id: protocol::page::FrameId(tab.id().to_string()),
                        url,
                        navigation_type,
                    },
                );
                messages
            }
            ResolvedWork::DocumentOpened {
                tab,
                session,
                timestamp,
                url,
            } => {
                let mut messages = Vec::new();
                self.reset_idle_detector(tab.id());
                self.push_document_opened(&mut messages, tab.id(), &url, session.as_deref());
                self.push_lifecycle_event(
                    &mut messages,
                    tab.id(),
                    "init",
                    timestamp,
                    session.as_deref(),
                );
                messages
            }
            ResolvedWork::LifecycleCreated { tab, infos } => {
                self.lifecycle_created_messages(tab, infos)
            }
            ResolvedWork::PromptOpened { info, url } => self.prompt_opened_messages(&info, &url),
        };
        self.events.extend(messages);
    }

    fn lifecycle_created_messages(&mut self, tab: TabId, infos: CreatedInfos) -> Vec<Value> {
        let mut messages = Vec::new();
        match infos {
            CreatedInfos::Discovered(target_info) => {
                push_event(
                    &mut messages,
                    self.discover_targets_reply_to.as_deref(),
                    &protocol::target::TargetCreatedEvent {
                        target_info: *target_info,
                    },
                );
            }
            CreatedInfos::Attached(info) => self.push_auto_attached(&mut messages, tab, *info),
            CreatedInfos::Both {
                discovered,
                attached,
            } => {
                push_event(
                    &mut messages,
                    self.discover_targets_reply_to.as_deref(),
                    &protocol::target::TargetCreatedEvent {
                        target_info: *discovered,
                    },
                );
                self.push_auto_attached(&mut messages, tab, *attached);
            }
        }
        messages
    }

    fn push_auto_attached(
        &mut self,
        messages: &mut Vec<Value>,
        tab: TabId,
        target_info: protocol::target::TargetInfo,
    ) {
        if let Ok(handle) = self.browser.tab(tab) {
            let session_id = self.mint(Target::Page(handle));
            self.auto_attached_tabs.insert(tab);
            push_event(
                messages,
                self.auto_attach_reply_to.as_deref(),
                &protocol::target::AttachedToTargetEvent {
                    session_id: protocol::target::SessionId(session_id),
                    target_info,
                    waiting_for_debugger: false,
                },
            );
        }
    }

    fn prompt_opened_messages(&self, info: &ActivePromptInfo, url: &str) -> Vec<Value> {
        let mut messages = Vec::new();
        if !self.prompt_tabs.contains(&info.tab) {
            return messages;
        }
        let event = protocol::page::JavascriptDialogOpeningEvent {
            url: url.to_owned(),
            frame_id: protocol::page::FrameId(cdp_frame_id(info.tab, info.frame)),
            message: info.message.clone(),
            r#type: dialog_type(info.kind),
            has_browser_handler: true,
            default_prompt: Some(info.default_value.clone().unwrap_or_default()),
        };
        for sess in self.sessions_for_tab(info.tab) {
            push_event(&mut messages, sess.as_deref(), &event);
        }
        messages
    }

    fn prompt_closed_messages(
        &self,
        tab: TabId,
        frame: FrameId,
        accepted: bool,
        user_text: Option<&str>,
    ) -> Vec<Value> {
        let mut messages = Vec::new();
        if !self.prompt_tabs.contains(&tab) {
            return messages;
        }
        let event = protocol::page::JavascriptDialogClosedEvent {
            frame_id: protocol::page::FrameId(cdp_frame_id(tab, frame)),
            result: accepted,
            user_input: user_text.unwrap_or_default().to_owned(),
        };
        for sess in self.sessions_for_tab(tab) {
            push_event(&mut messages, sess.as_deref(), &event);
        }
        messages
    }

    fn event_messages(
        &mut self,
        tab: &TabHandle,
        session: Option<&str>,
        event: TabEvent,
        timestamp: f64,
    ) -> Vec<Value> {
        let mut messages = Vec::new();
        let tab_id = tab.id();
        let sess = session;
        match event {
            TabEvent::Navigated
            | TabEvent::SameDocumentNavigation { .. }
            | TabEvent::NavigationStarted { .. }
            | TabEvent::HistoryUpdated { .. }
            | TabEvent::HistoryTraversal { .. }
            | TabEvent::DocumentOpened
            | TabEvent::LoadStopped
            | TabEvent::NavigationFailed(_)
            | TabEvent::FrameDomContentLoaded { .. }
            | TabEvent::FrameLoad { .. }
            | TabEvent::Timer(_)
            | TabEvent::Fetch { .. }
            | TabEvent::FetchFailed
            | TabEvent::ScriptFailed
            | TabEvent::FileDialogOpened { .. }
            | TabEvent::NavigationBecameDownload { .. }
            | TabEvent::WorkerStarted { .. }
            | TabEvent::WorkerOwnerAdded { .. }
            | TabEvent::WorkerStopped { .. }
            | TabEvent::WindowOpened(_)
            | TabEvent::Crashed => {}
            TabEvent::Load => {
                self.push_lifecycle_pair(
                    &mut messages,
                    tab_id,
                    "load",
                    &protocol::page::LoadEventFiredEvent {
                        timestamp: protocol::network::MonotonicTime(timestamp),
                    },
                    timestamp,
                    sess,
                );
            }
            TabEvent::DomContentLoaded => {
                self.push_lifecycle_pair(
                    &mut messages,
                    tab_id,
                    "DOMContentLoaded",
                    &protocol::page::DomContentEventFiredEvent {
                        timestamp: protocol::network::MonotonicTime(timestamp),
                    },
                    timestamp,
                    sess,
                );
                self.start_idle_detector(tab_id);
            }
            TabEvent::NavigationBegan { navigation, .. }
            | TabEvent::DocumentCommitted { navigation, .. } => {
                self.current_loaders.insert(tab_id, navigation);
            }
            TabEvent::NavigationRequested { .. } | TabEvent::NavigationResponded { .. } => {
                self.push_navigation_event(&mut messages, tab_id, event, timestamp, sess);
            }
            TabEvent::Binding { name, payload, .. } => {
                self.push_binding_called(&mut messages, tab_id, &name, &payload, sess);
            }
            TabEvent::Console { level, args, .. } => {
                // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-consoleAPICalled
                self.push_console_called(&mut messages, tab_id, level, &args, timestamp, sess);
            }
            event @ (TabEvent::FrameAttached { .. }
            | TabEvent::FrameNavigated { .. }
            | TabEvent::FrameDetached { .. }) => {
                self.push_frame_event(&mut messages, tab, event, sess);
            }
            // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds
            TabEvent::ContentScriptWorld { frame, name, .. } => {
                self.push_content_script_context(&mut messages, tab_id, frame, &name, sess);
            }
            TabEvent::ScreencastFrame(frame) => {
                self.push_screencast_frame(&mut messages, tab_id, &frame, sess);
            }
            event @ TabEvent::ExceptionThrown { .. } => {
                self.push_exception_event(&mut messages, tab_id, &event, timestamp, sess);
            }
        }
        messages
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-frameNavigated
    fn push_frame_event(
        &mut self,
        messages: &mut Vec<Value>,
        tab: &TabHandle,
        event: TabEvent,
        sess: Option<&str>,
    ) {
        let tab_id = tab.id();
        match event {
            TabEvent::FrameAttached { frame, parent, .. } => {
                self.frame_parents.insert((tab_id, frame), parent);
                self.frame_urls
                    .insert((tab_id, frame), "about:blank".to_owned());
                push_frame_attached(messages, tab_id, frame, parent, sess);
                self.replace_frame_contexts(messages, tab, frame, "about:blank", sess);
            }
            TabEvent::FrameNavigated { frame, parent, url } => {
                self.frame_parents.insert((tab_id, frame), parent);
                self.frame_urls.insert((tab_id, frame), url.clone());
                let secure = self.frame_secure_context_type(tab_id, frame, &url);
                push_frame_navigated(messages, tab_id, frame, parent, &url, secure, sess);
                self.replace_frame_contexts(messages, tab, frame, &url, sess);
            }
            TabEvent::FrameDetached {
                frame, descendants, ..
            } => {
                push_frame_detached(messages, tab_id, frame, sess);
                self.destroy_frame_contexts(messages, tab_id, frame, sess);
                self.forget_frame_state(tab_id, frame, &descendants);
            }
            _ => {}
        }
    }

    fn forget_frame_state(&mut self, tab_id: TabId, frame: FrameId, descendants: &[FrameInfo]) {
        self.frame_urls.retain(|(owner, owner_frame), _| {
            *owner != tab_id
                || (*owner_frame != frame && !descendants.iter().any(|d| d.id == *owner_frame))
        });
        self.frame_parents.retain(|(owner, owner_frame), _| {
            *owner != tab_id
                || (*owner_frame != frame && !descendants.iter().any(|d| d.id == *owner_frame))
        });
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:third_party/blink/renderer/core/inspector/inspector_page_agent.cc — CreateProtocolSecureContextType
    fn frame_secure_context_type(
        &self,
        tab: TabId,
        frame: FrameId,
        url: &str,
    ) -> protocol::page::SecureContextType {
        dispatch::secure_context_type(url, self.insecure_ancestor(tab, frame))
    }

    // https://w3c.github.io/webappsec-secure-contexts/#is-origin-trustworthy
    fn insecure_ancestor(&self, tab: TabId, frame: FrameId) -> bool {
        let mut visited = HashSet::new();
        let mut parent = self.frame_parents.get(&(tab, frame)).copied();
        while let Some(id) = parent {
            if !visited.insert(id) {
                return false;
            }
            if self
                .frame_urls
                .get(&(tab, id))
                .is_some_and(|url| !dispatch::is_potentially_trustworthy(url))
            {
                return true;
            }
            parent = self.frame_parents.get(&(tab, id)).copied();
        }
        false
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-screencastFrame
    fn push_screencast_frame(
        &self,
        messages: &mut Vec<Value>,
        tab_id: TabId,
        frame: &ScreencastFrame,
        sess: Option<&str>,
    ) {
        let Some(state) = self.screencast.get(&tab_id) else {
            return;
        };
        if state.session.as_deref() != sess || state.session_id != frame.session_id {
            return;
        }
        let Ok(session_id) = i64::try_from(frame.session_id) else {
            logging::error!(target: "cdp", "screencast session {} is out of range", frame.session_id);
            return;
        };
        let metadata = &frame.metadata;
        push_event(
            messages,
            sess,
            &protocol::page::ScreencastFrameEvent {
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
            },
        );
    }

    fn push_lifecycle_pair<E: protocol::Event>(
        &self,
        messages: &mut Vec<Value>,
        tab_id: TabId,
        lifecycle_name: &str,
        page_event: &E,
        timestamp: f64,
        sess: Option<&str>,
    ) {
        self.push_lifecycle_event(messages, tab_id, lifecycle_name, timestamp, sess);
        push_event(messages, sess, page_event);
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-bindingCalled
    fn push_binding_called(
        &self,
        messages: &mut Vec<Value>,
        tab_id: TabId,
        name: &str,
        payload: &str,
        sess: Option<&str>,
    ) {
        let Some(execution_context_id) = self.default_contexts.get(&tab_id).copied() else {
            logging::warn!(target: "cdp", "Runtime.bindingCalled {name} arrived before tab {tab_id} had a context");
            return;
        };
        push_event(
            messages,
            sess,
            &protocol::runtime::BindingCalledEvent {
                name: name.to_owned(),
                payload: payload.to_owned(),
                execution_context_id,
            },
        );
    }

    fn push_exception_event(
        &mut self,
        messages: &mut Vec<Value>,
        tab_id: TabId,
        event: &TabEvent,
        timestamp: f64,
        sess: Option<&str>,
    ) {
        let TabEvent::ExceptionThrown {
            text,
            filename,
            line,
            column,
            ..
        } = event
        else {
            return;
        };
        push_event(
            messages,
            sess,
            &protocol::runtime::ExceptionThrownEvent {
                timestamp: protocol::runtime::Timestamp(timestamp),
                exception_details: protocol::runtime::ExceptionDetails {
                    exception_id: domains::runtime::next_exception_id(),
                    text: text.clone(),
                    line_number: i64::from(*line),
                    column_number: i64::from(*column),
                    script_id: None,
                    url: Some(filename.clone()),
                    stack_trace: None,
                    exception: None,
                    execution_context_id: self.default_contexts.get(&tab_id).copied(),
                    exception_meta_data: None,
                },
            },
        );
    }

    // https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/loader/idleness_detector.cc — DomContentLoadedEventFired starts the detector, and Start observes the active request count
    fn start_idle_detector(&mut self, tab: TabId) {
        if !self.lifecycle_events {
            return;
        }
        let now = Instant::now();
        let state = self.idle_states.entry(tab).or_default();
        state.dom_content_loaded = true;
        state.almost_idle_period = true;
        state.idle_period = true;
        state.almost_quiet_since = None;
        state.idle_quiet_since = None;
        observe_quiet(state, now);
    }

    // https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/loader/idleness_detector.cc — WillCommitLoad resets both quiet periods for the new document
    fn reset_idle_detector(&mut self, tab: TabId) {
        if let Some(state) = self.idle_states.get_mut(&tab) {
            *state = IdleState::default();
        }
    }

    // https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/loader/idleness_detector.cc — OnWillSendRequest resets a quiet timestamp whose threshold the new request crosses, and OnDidLoadResource observes the count after every request that ends
    fn track_network_activity(&mut self, event: &NetworkEvent) {
        if !self.lifecycle_events {
            return;
        }
        let Some(tab) = network_event_tab(event) else {
            return;
        };
        let now = Instant::now();
        let state = self.idle_states.entry(tab).or_default();
        match event {
            NetworkEvent::BeforeRequestSent { request_id, .. } => {
                state.in_flight.insert(*request_id);
                let in_flight = state.in_flight.len();
                if state.almost_idle_period && in_flight > NETWORK_ALMOST_IDLE_REQUESTS {
                    state.almost_quiet_since = None;
                }
                if state.idle_period && in_flight > 0 {
                    state.idle_quiet_since = None;
                }
            }
            NetworkEvent::ResponseCompleted { request_id, .. }
            | NetworkEvent::FetchError { request_id, .. } => {
                state.in_flight.remove(request_id);
                observe_quiet(state, now);
            }
            NetworkEvent::ResponseStarted { .. } | NetworkEvent::AuthRequired { .. } => {}
        }
    }

    // https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/loader/idleness_detector.cc — Blink fires on the next task after the window; this engine wakes at the boundary, so the comparison includes it
    fn emit_due_idle_events(&mut self) {
        if !self.lifecycle_events {
            return;
        }
        let now = Instant::now();
        let mut due = Vec::new();
        for (tab, state) in &mut self.idle_states {
            if state.almost_idle_period
                && let Some(since) = state.almost_quiet_since
                && now.saturating_duration_since(since) >= NETWORK_QUIET_WINDOW
            {
                state.almost_idle_period = false;
                state.almost_quiet_since = None;
                due.push((*tab, "networkAlmostIdle", since));
            }
            if state.idle_period
                && let Some(since) = state.idle_quiet_since
                && now.saturating_duration_since(since) >= NETWORK_QUIET_WINDOW
            {
                state.idle_period = false;
                state.idle_quiet_since = None;
                due.push((*tab, "networkIdle", since));
            }
        }
        due.sort_by(|left, right| {
            left.0
                .cmp(&right.0)
                .then(left.2.cmp(&right.2))
                .then((left.1 == "networkIdle").cmp(&(right.1 == "networkIdle")))
        });
        for (tab, name, since) in due {
            let timestamp = since
                .saturating_duration_since(self.clock_origin)
                .as_secs_f64();
            let mut messages = Vec::new();
            for session in self.sessions_for_tab(tab) {
                self.push_lifecycle_event(&mut messages, tab, name, timestamp, session.as_deref());
            }
            self.events.extend(messages);
        }
    }

    fn idle_deadline(&self) -> Option<Instant> {
        if !self.lifecycle_events {
            return None;
        }
        self.idle_states
            .values()
            .flat_map(|state| {
                [
                    state
                        .almost_idle_period
                        .then_some(state.almost_quiet_since)
                        .flatten(),
                    state
                        .idle_period
                        .then_some(state.idle_quiet_since)
                        .flatten(),
                ]
                .into_iter()
                .flatten()
            })
            .map(|since| since + NETWORK_QUIET_WINDOW)
            .min()
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-lifecycleEvent
    fn push_lifecycle_event(
        &self,
        messages: &mut Vec<Value>,
        tab: TabId,
        name: &str,
        timestamp: f64,
        session: Option<&str>,
    ) {
        if !self.lifecycle_events {
            return;
        }
        push_event(
            messages,
            session,
            &protocol::page::LifecycleEventEvent {
                frame_id: protocol::page::FrameId(tab.to_string()),
                loader_id: protocol::network::LoaderId(self.current_loader(tab)),
                name: name.to_owned(),
                timestamp: protocol::network::MonotonicTime(timestamp),
            },
        );
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Network/#event-requestWillBeSent
    fn push_navigation_event(
        &mut self,
        messages: &mut Vec<Value>,
        tab: TabId,
        event: TabEvent,
        timestamp: f64,
        session: Option<&str>,
    ) {
        match event {
            TabEvent::NavigationRequested { navigation, url } => {
                self.push_navigation_requested(messages, tab, navigation, &url, timestamp, session);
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
                    status,
                    status_text,
                    url,
                    headers,
                    request_id,
                    body_len,
                };
                self.push_navigation_responded(
                    messages, tab, navigation, response, timestamp, session,
                );
            }
            _ => {}
        }
    }

    fn push_navigation_requested(
        &mut self,
        messages: &mut Vec<Value>,
        tab: TabId,
        navigation: browser::NavigationId,
        url: &str,
        timestamp: f64,
        session: Option<&str>,
    ) {
        self.current_loaders.insert(tab, navigation);
        let loader_id = navigation.to_string();
        push_event(
            messages,
            session,
            &protocol::network::RequestWillBeSentEvent {
                request_id: protocol::network::RequestId(loader_id.clone()),
                loader_id: protocol::network::LoaderId(loader_id),
                document_url: url.to_owned(),
                request: network_request(url.to_owned(), "GET".to_owned(), Vec::new()),
                timestamp: protocol::network::MonotonicTime(timestamp),
                wall_time: wall_time(),
                initiator: other_initiator(),
                redirect_has_extra_info: false,
                redirect_response: None,
                r#type: Some(protocol::network::ResourceType::Document),
                frame_id: Some(protocol::page::FrameId(tab.to_string())),
                has_user_gesture: None,
                render_blocking_behavior: None,
            },
        );
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Network/#event-responseReceived
    fn push_navigation_responded(
        &mut self,
        messages: &mut Vec<Value>,
        tab: TabId,
        navigation: browser::NavigationId,
        response: NavigationResponse,
        timestamp: f64,
        session: Option<&str>,
    ) {
        self.current_loaders.insert(tab, navigation);
        let request_id = navigation.to_string();
        let encoded_len = response.body_len;
        let mime_type = browser::mime_from_headers(&response.headers);
        let charset = response_charset(&response.headers);
        let security_state = response_security_state(&response.url);
        if let Some(net_request_id) = response.request_id
            && encoded_len <= 4 * 1024 * 1024
        {
            while self.response_body_order.len() >= 32 {
                if let Some(oldest) = self.response_body_order.pop_front() {
                    self.response_body_ids.remove(&oldest);
                }
            }
            if !self.response_body_ids.contains_key(&request_id) {
                self.response_body_order.push_back(request_id.clone());
            }
            self.response_body_ids
                .insert(request_id.clone(), (tab, net_request_id));
        }
        let encoded_data_length = byte_count(encoded_len);
        push_event(
            messages,
            session,
            &protocol::network::ResponseReceivedEvent {
                request_id: protocol::network::RequestId(request_id.clone()),
                loader_id: protocol::network::LoaderId(request_id.clone()),
                timestamp: protocol::network::MonotonicTime(timestamp),
                r#type: protocol::network::ResourceType::Document,
                response: protocol::network::Response {
                    from_prefetch_cache: Some(false),
                    timing: Some(navigation_timing(timestamp)),
                    ..network_response(
                        response.url,
                        i64::from(response.status),
                        response.status_text,
                        response.headers,
                        mime_type,
                        charset,
                        encoded_data_length,
                        security_state,
                    )
                },
                has_extra_info: false,
                frame_id: None,
            },
        );
        push_event(
            messages,
            session,
            &protocol::network::LoadingFinishedEvent {
                request_id: protocol::network::RequestId(request_id),
                timestamp: protocol::network::MonotonicTime(timestamp),
                encoded_data_length,
                encoded_body_length: None,
            },
        );
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-consoleAPICalled
    fn push_console_called(
        &self,
        messages: &mut Vec<Value>,
        tab: TabId,
        level: ConsoleLevel,
        args: &str,
        timestamp: f64,
        session: Option<&str>,
    ) {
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
        let Some(execution_context_id) = self.default_contexts.get(&tab).copied() else {
            logging::warn!(target: "cdp", "Runtime.consoleAPICalled arrived before tab {tab} had a context");
            return;
        };
        push_event(
            messages,
            session,
            &protocol::runtime::ConsoleApiCalledEvent {
                r#type: console_api_type(level),
                args,
                execution_context_id,
                timestamp: protocol::runtime::Timestamp(timestamp),
                stack_trace: None,
                context: None,
            },
        );
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-lifecycleEvent
    fn current_loader(&self, tab: TabId) -> String {
        self.current_loaders
            .get(&tab)
            .map_or_default(ToString::to_string)
    }

    fn push_navigated(
        &mut self,
        messages: &mut Vec<Value>,
        tab: &TabHandle,
        url: &str,
        session: Option<&str>,
    ) {
        let tab_id = tab.id();
        let frame_id = tab_id.to_string();
        // https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-Frame
        let loader_id = self
            .current_loaders
            .entry(tab_id)
            .or_insert_with(browser::NavigationId::mint)
            .to_string();
        // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-executionContextCreated
        self.frame_urls
            .insert((tab_id, FrameId::MAIN), url.to_owned());
        self.push_execution_contexts(messages, tab, url, session);
        push_event(
            messages,
            session,
            &protocol::page::FrameNavigatedEvent {
                frame: frame_object(
                    &frame_id,
                    None,
                    &loader_id,
                    url,
                    dispatch::secure_context_type(url, false),
                ),
                r#type: protocol::page::NavigationType::Navigation,
            },
        );
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-documentOpened
    fn push_document_opened(
        &mut self,
        messages: &mut Vec<Value>,
        tab_id: TabId,
        url: &str,
        session: Option<&str>,
    ) {
        push_event(
            messages,
            session,
            &protocol::page::DocumentOpenedEvent {
                frame: frame_object(
                    &tab_id.to_string(),
                    None,
                    &self.current_loader(tab_id),
                    url,
                    dispatch::secure_context_type(url, false),
                ),
            },
        );
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-executionContextsCleared
    fn push_execution_contexts(
        &mut self,
        messages: &mut Vec<Value>,
        tab: &TabHandle,
        url: &str,
        session: Option<&str>,
    ) {
        let tab_id = tab.id();
        push_event(
            messages,
            session,
            &protocol::runtime::ExecutionContextsClearedEvent {},
        );
        self.frame_contexts.retain(|(owner, _), _| *owner != tab_id);
        self.isolated_contexts
            .retain(|_, (owner, _, _)| *owner != tab_id);
        self.default_contexts.remove(&tab_id);
        self.create_frame_context(messages, tab_id, FrameId::MAIN, None, url, session);
        if let Some(worlds) = self.isolated_worlds.get(&(tab_id, FrameId::MAIN)).cloned() {
            for world in worlds {
                self.create_frame_context(
                    messages,
                    tab_id,
                    FrameId::MAIN,
                    Some(&world),
                    url,
                    session,
                );
            }
        }
        // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds — every extension world the document hosts has its own execution context.
        for world in tab.content_scripts(FrameId::MAIN) {
            self.create_frame_context(
                messages,
                tab_id,
                FrameId::MAIN,
                Some(&world.name),
                url,
                session,
            );
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-executionContextCreated
    fn replace_frame_contexts(
        &mut self,
        messages: &mut Vec<Value>,
        tab: &TabHandle,
        frame: FrameId,
        url: &str,
        session: Option<&str>,
    ) {
        let tab_id = tab.id();
        self.destroy_frame_contexts(messages, tab_id, frame, session);
        self.create_frame_context(messages, tab_id, frame, None, url, session);
        if let Some(worlds) = self.isolated_worlds.get(&(tab_id, frame)).cloned() {
            for world in worlds {
                self.create_frame_context(messages, tab_id, frame, Some(&world), url, session);
            }
        }
        // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds — every extension world the document hosts has its own execution context.
        for world in tab.content_scripts(frame) {
            self.create_frame_context(messages, tab_id, frame, Some(&world.name), url, session);
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-executionContextCreated
    fn push_content_script_context(
        &mut self,
        messages: &mut Vec<Value>,
        tab_id: TabId,
        frame: FrameId,
        world: &str,
        session: Option<&str>,
    ) {
        let known = self
            .isolated_contexts
            .values()
            .any(|(owner, owner_frame, name)| {
                *owner == tab_id && *owner_frame == frame && name == world
            });
        if known {
            return;
        }
        let url = self
            .frame_urls
            .get(&(tab_id, frame))
            .cloned()
            .unwrap_or_default();
        self.create_frame_context(messages, tab_id, frame, Some(world), &url, session);
    }

    fn create_frame_context(
        &mut self,
        messages: &mut Vec<Value>,
        tab_id: TabId,
        frame: FrameId,
        world: Option<&str>,
        url: &str,
        session: Option<&str>,
    ) {
        let context_id = self.next_context_id();
        let default = world.is_none();
        if default {
            self.frame_contexts.insert((tab_id, frame), context_id);
            if frame == FrameId::MAIN {
                self.default_contexts.insert(tab_id, context_id);
            }
        } else {
            self.isolated_contexts.insert(
                context_id,
                (tab_id, frame, world.unwrap_or_default().to_owned()),
            );
        }
        push_event(
            messages,
            session,
            &protocol::runtime::ExecutionContextCreatedEvent {
                context: protocol::runtime::ExecutionContextDescription {
                    id: context_id,
                    origin: url_security_origin(url),
                    name: world.unwrap_or_default().to_owned(),
                    unique_id: context_unique_id(context_id),
                    aux_data: Some(context_aux_data(default, &cdp_frame_id(tab_id, frame))),
                },
            },
        );
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-executionContextDestroyed
    fn destroy_frame_contexts(
        &mut self,
        messages: &mut Vec<Value>,
        tab_id: TabId,
        frame: FrameId,
        session: Option<&str>,
    ) {
        let mut destroyed = Vec::new();
        self.frame_contexts.retain(|&(owner, id), context| {
            let remove = owner == tab_id && id == frame;
            if remove {
                destroyed.push(*context);
            }
            !remove
        });
        self.isolated_contexts.retain(|context, (owner, id, _)| {
            let remove = *owner == tab_id && *id == frame;
            if remove {
                destroyed.push(*context);
            }
            !remove
        });
        if frame == FrameId::MAIN {
            self.default_contexts.remove(&tab_id);
        }
        for context_id in destroyed {
            push_event(
                messages,
                session,
                &protocol::runtime::ExecutionContextDestroyedEvent {
                    execution_context_id: context_id,
                    execution_context_unique_id: context_unique_id(context_id),
                },
            );
        }
    }

    fn context_of(&self, id: TabId) -> String {
        match self.browser.tab(id) {
            Ok(tab) => cdp_context_id(tab.user_context()),
            Err(_) => DEFAULT_BROWSER_CONTEXT_ID.to_owned(),
        }
    }

    fn resolve_user_context(
        &self,
        raw: Option<&str>,
        fallback: &UserContextId,
    ) -> Result<UserContextId, DispatchError> {
        let Some(id) = raw else {
            return Ok(fallback.clone());
        };
        let Some(uc) = user_context_from_cdp(id) else {
            return Err(DispatchError::InvalidParams("browserContextId".to_owned()));
        };
        let known = self
            .browser
            .user_contexts()
            .map_err(|err| DispatchError::Failed(err.to_string()))?;
        if !known.contains(&uc) {
            return Err(DispatchError::InvalidParams("browserContextId".to_owned()));
        }
        Ok(uc)
    }

    fn sessions_for_tab(&self, tab_id: TabId) -> Vec<Option<String>> {
        let mut out: Vec<Option<String>> = self
            .sessions
            .iter()
            .filter_map(|(sid, target)| match target {
                Target::Page(tab) if tab.id() == tab_id => Some(Some(sid.clone())),
                _ => None,
            })
            .collect();
        if self.tab.as_ref().is_some_and(|t| t.id() == tab_id) {
            out.push(None);
        }
        out
    }

    fn mint(&mut self, session: Target) -> String {
        let session_id = format!("s{}", self.next_session_id);
        self.next_session_id = self.next_session_id.saturating_add(1);
        self.sessions.insert(session_id.clone(), session);
        session_id
    }

    fn push_attached(&mut self, session: Option<&str>, session_id: &str, tab: &TabHandle) {
        let mut target_info =
            target_info(&self.browser, tab.id(), &cdp_context_id(tab.user_context()));
        target_info.attached = true;
        self.push_event(
            session,
            &protocol::target::AttachedToTargetEvent {
                session_id: protocol::target::SessionId(session_id.to_owned()),
                target_info,
                waiting_for_debugger: false,
            },
        );
    }

    // https://chromedevtools.github.io/devtools-protocol/
    async fn dispatch_text(&mut self, text: &str) -> Outcome {
        let parsed: Value = match serde_json::from_str(text) {
            Ok(value) => value,
            Err(error) => {
                return Outcome {
                    reply: error_reply(&Value::Null, None, -32700, error.to_string()),
                    close: false,
                    deferred: false,
                    evaluation: None,
                };
            }
        };
        let id = parsed.get("id").cloned().unwrap_or(Value::Null);
        let Some(method) = parsed.get("method").and_then(Value::as_str) else {
            return Outcome {
                reply: error_reply(&id, None, -32600, "missing method".to_owned()),
                close: false,
                deferred: false,
                evaluation: None,
            };
        };
        let params = parsed.get("params").filter(|params| !params.is_null());
        let session = parsed.get("sessionId").and_then(Value::as_str);
        let request = Request { id: &id, session };
        let close = method == <protocol::browser::CloseParams as protocol::Method>::NAME;
        match self.dispatch(method, params, request).await {
            Ok(DispatchResult::Immediate(result)) => Outcome {
                reply: reply_message(&id, session, method, Ok(result)),
                close,
                deferred: false,
                evaluation: None,
            },
            Ok(DispatchResult::Evaluation { tab, frame, result }) => Outcome {
                reply: reply_message(&id, session, method, Ok(result)),
                close,
                deferred: false,
                evaluation: Some((tab, frame)),
            },
            Ok(DispatchResult::Deferred) => Outcome {
                reply: Value::Null,
                close: false,
                deferred: true,
                evaluation: None,
            },
            Err(error) => Outcome {
                reply: reply_message(&id, session, method, Err(error)),
                close: false,
                deferred: false,
                evaluation: None,
            },
        }
    }

    async fn dispatch(
        &mut self,
        method: &str,
        params: Option<&Value>,
        request: Request<'_>,
    ) -> Result<DispatchResult, DispatchError> {
        if method != <protocol::browser::CloseParams as protocol::Method>::NAME
            && self.browser.is_closed()
        {
            return Err(DispatchError::Failed("browser closed".into()));
        }
        let target = match request.session {
            Some(session) => self
                .sessions
                .get(session)
                .cloned()
                .ok_or_else(|| DispatchError::Failed("unknown session".into()))?,
            None => match self.tab.clone() {
                Some(tab) => Target::Page(tab),
                None => Target::Browser,
            },
        };
        let command = protocol::Command::parse(method, params)?;
        self.execute(command, &target, request).await
    }

    async fn close_tab_id(
        &mut self,
        id: TabId,
        session: Option<&str>,
    ) -> Result<(), DispatchError> {
        if self.auto_attach {
            let detached: Vec<String> = self
                .sessions
                .iter()
                .filter(|(_, session)| match session {
                    Target::Page(tab) => tab.id() == id,
                    Target::Browser => false,
                })
                .map(|(session, _)| session.clone())
                .collect();
            for session_id in detached {
                self.push_event(
                    session,
                    &protocol::target::DetachedFromTargetEvent {
                        session_id: protocol::target::SessionId(session_id),
                        target_id: Some(protocol::target::TargetId(id.to_string())),
                    },
                );
            }
        }
        self.browser
            .close_tab(id)
            .await
            .map_err(|err| DispatchError::Failed(err.to_string()))?;
        self.cleanup_tab_state(id);
        Ok(())
    }

    fn cleanup_tab_state(&mut self, id: TabId) {
        self.crashed_sessions.retain(|(tab, _)| *tab != id);
        self.sessions.retain(|_, session| match session {
            Target::Page(tab) => tab.id() != id,
            Target::Browser => true,
        });
        self.unsubscribe_tab_id(id);
        self.auto_attached_tabs.remove(&id);
        self.network_enabled.remove(&id);
        self.automation.clear_tab(id);
        if self.prompt_tabs.remove(&id) && self.prompt_tabs.is_empty() {
            self.prompt_rx = None;
        }
        self.clear_fetch_intercepts(id);
        self.current_loaders.remove(&id);
        self.default_contexts.remove(&id);
        self.frame_contexts.retain(|(owner, _), _| *owner != id);
        self.isolated_worlds.retain(|(owner, _), _| *owner != id);
        self.isolated_contexts
            .retain(|_, (owner, _, _)| *owner != id);
        self.frame_urls.retain(|(owner, _), _| *owner != id);
        self.compiled_scripts.retain(|_, (owner, _)| *owner != id);
        self.compiled_script_order
            .retain(|key| self.compiled_scripts.contains_key(key));
        self.response_body_ids.retain(|_, (owner, _)| *owner != id);
        self.response_body_order
            .retain(|key| self.response_body_ids.contains_key(key));
        self.omit_background.remove(&id);
        self.screencast.remove(&id);
        if self.tab.as_ref().is_some_and(|tab| tab.id() == id) {
            self.tab = None;
        }
    }

    fn maybe_drop_network_rx(&mut self) {
        if self.network_enabled.is_empty()
            && self.fetch_intercepts.is_empty()
            && !self.lifecycle_events
        {
            self.network_rx = None;
        }
    }

    fn ensure_network_rx(&mut self) {
        if self.network_rx.is_none() {
            self.network_rx = Some(self.browser.network_broker().subscribe());
        }
    }

    fn clear_fetch_intercepts(&mut self, tab_id: TabId) {
        if let Some(ids) = self.fetch_intercepts.remove(&tab_id) {
            for id in ids {
                if !self.automation.remove_intercept(id) {
                    logging::warn!(target: "cdp", "Fetch intercept {id:?} was already removed");
                }
            }
        }
        self.maybe_drop_network_rx();
    }

    fn resync_lifecycle_tabs(&mut self) {
        let Ok(live) = self.browser.all_tabs() else {
            return;
        };
        let live_set: HashSet<TabId> = live.iter().copied().collect();
        let stale: Vec<TabId> = self
            .auto_attached_tabs
            .iter()
            .copied()
            .filter(|id| !live_set.contains(id))
            .collect();
        for tab in stale {
            let messages = self.lifecycle_closed_messages(tab);
            self.events.extend(messages);
        }
        if self.auto_attach {
            for tab in live {
                if self.auto_attached_tabs.contains(&tab) {
                    continue;
                }
                if let (Ok(handle), Some(window)) =
                    (self.browser.tab(tab), self.browser.window_of(tab))
                {
                    let user_context = handle.user_context().clone();
                    self.jobs
                        .push_back(EventJob::Lifecycle(BrowserLifecycleEvent::TabCreated {
                            tab,
                            window,
                            user_context,
                            opener: None,
                            original_opener: None,
                        }));
                }
            }
        }
    }

    fn lifecycle_closed_messages(&mut self, tab: TabId) -> Vec<Value> {
        let mut messages = Vec::new();
        if self.auto_attach {
            let detached: Vec<String> = self
                .sessions
                .iter()
                .filter(|(_, target)| matches!(target, Target::Page(t) if t.id() == tab))
                .map(|(sid, _)| sid.clone())
                .collect();
            for session_id in detached {
                push_event(
                    &mut messages,
                    self.auto_attach_reply_to.as_deref(),
                    &protocol::target::DetachedFromTargetEvent {
                        session_id: protocol::target::SessionId(session_id),
                        target_id: Some(protocol::target::TargetId(tab.to_string())),
                    },
                );
            }
        }
        if self.discover_targets {
            push_event(
                &mut messages,
                self.discover_targets_reply_to.as_deref(),
                &protocol::target::TargetDestroyedEvent {
                    target_id: protocol::target::TargetId(tab.to_string()),
                },
            );
        }
        self.cleanup_tab_state(tab);
        messages
    }

    fn handle_network_event(&mut self, event: NetworkEvent) -> Vec<Value> {
        let mut messages = Vec::new();
        self.track_network_activity(&event);
        let timestamp = self.clock_origin.elapsed().as_secs_f64();
        match event {
            NetworkEvent::BeforeRequestSent { .. } => {
                self.push_before_request_sent(&mut messages, event, timestamp);
            }
            NetworkEvent::ResponseStarted { .. } => {
                self.push_response_started(&mut messages, event);
            }
            NetworkEvent::ResponseCompleted { .. } => {
                self.push_response_completed(&mut messages, event, timestamp);
            }
            NetworkEvent::AuthRequired { .. } => {
                self.push_auth_required(&mut messages, event);
            }
            NetworkEvent::FetchError {
                request_id,
                tab,
                is_navigation,
                resource_type,
                error_text,
                ..
            } => {
                if let Some(tab_id) = tab
                    && !is_navigation
                    && self.network_enabled.contains(&tab_id)
                {
                    let failed = protocol::network::LoadingFailedEvent {
                        request_id: network_request_id(request_id),
                        timestamp: protocol::network::MonotonicTime(timestamp),
                        r#type: resource_type_of(resource_type),
                        error_text,
                        canceled: None,
                        blocked_reason: None,
                        cors_error_status: None,
                    };
                    for sess in self.sessions_for_tab(tab_id) {
                        push_event(&mut messages, sess.as_deref(), &failed);
                    }
                }
            }
        }
        messages
    }

    fn push_before_request_sent(
        &self,
        messages: &mut Vec<Value>,
        event: NetworkEvent,
        timestamp: f64,
    ) {
        let NetworkEvent::BeforeRequestSent {
            request_id,
            tab: Some(tab_id),
            frame,
            is_navigation,
            url,
            method,
            headers,
            resource_type,
            is_blocked,
            intercepts,
            ..
        } = event
        else {
            return;
        };
        let frame_id = protocol::page::FrameId(cdp_frame_id(tab_id, frame));
        let resource_type = resource_type_of(resource_type);
        let request = network_request(url.clone(), method, headers);
        let owned_fetch = self.owns_fetch_pause(tab_id, is_blocked, &intercepts);
        let sessions = self.sessions_for_tab(tab_id);
        if owned_fetch {
            let event = protocol::fetch::RequestPausedEvent {
                request_id: fetch_request_id(request_id),
                request: request.clone(),
                frame_id: frame_id.clone(),
                resource_type,
                response_error_reason: None,
                response_status_code: None,
                response_status_text: None,
                response_headers: None,
                network_id: None,
                redirected_request_id: None,
            };
            for sess in &sessions {
                push_event(messages, sess.as_deref(), &event);
            }
        }
        if !is_navigation && self.network_enabled.contains(&tab_id) {
            let event = protocol::network::RequestWillBeSentEvent {
                request_id: network_request_id(request_id),
                loader_id: protocol::network::LoaderId(self.current_loader(tab_id)),
                document_url: url,
                request,
                timestamp: protocol::network::MonotonicTime(timestamp),
                wall_time: wall_time(),
                initiator: other_initiator(),
                redirect_has_extra_info: false,
                redirect_response: None,
                r#type: Some(resource_type),
                frame_id: Some(frame_id),
                has_user_gesture: None,
                render_blocking_behavior: None,
            };
            for sess in &sessions {
                push_event(messages, sess.as_deref(), &event);
            }
        }
    }

    fn push_response_started(&self, messages: &mut Vec<Value>, event: NetworkEvent) {
        let NetworkEvent::ResponseStarted {
            request_id,
            tab: Some(tab_id),
            frame,
            url,
            method,
            request_headers,
            resource_type,
            status,
            status_text,
            headers,
            is_blocked,
            intercepts,
            ..
        } = event
        else {
            return;
        };
        let owned_fetch = self.owns_fetch_pause(tab_id, is_blocked, &intercepts);
        if !owned_fetch {
            return;
        }
        let event = protocol::fetch::RequestPausedEvent {
            request_id: fetch_request_id(request_id),
            request: network_request(url, method, request_headers),
            frame_id: protocol::page::FrameId(cdp_frame_id(tab_id, frame)),
            resource_type: resource_type_of(resource_type),
            response_error_reason: None,
            response_status_code: Some(i64::from(status)),
            response_status_text: Some(status_text),
            response_headers: Some(
                headers
                    .into_iter()
                    .map(|(name, value)| protocol::fetch::HeaderEntry { name, value })
                    .collect(),
            ),
            network_id: None,
            redirected_request_id: None,
        };
        for sess in self.sessions_for_tab(tab_id) {
            push_event(messages, sess.as_deref(), &event);
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#event-authRequired
    fn push_auth_required(&self, messages: &mut Vec<Value>, event: NetworkEvent) {
        let NetworkEvent::AuthRequired {
            request_id,
            tab: Some(tab_id),
            frame,
            url,
            method,
            request_headers,
            resource_type,
            challenge,
            challenger_origin,
            is_blocked,
            intercepts,
            ..
        } = event
        else {
            return;
        };
        if !self.owns_fetch_pause(tab_id, is_blocked, &intercepts) {
            return;
        }
        let event = protocol::fetch::AuthRequiredEvent {
            request_id: fetch_request_id(request_id),
            request: network_request(url, method, request_headers),
            frame_id: protocol::page::FrameId(cdp_frame_id(tab_id, frame)),
            resource_type: resource_type_of(resource_type),
            auth_challenge: protocol::fetch::AuthChallenge {
                source: Some(protocol::fetch::AuthChallengeSource::Server),
                origin: challenger_origin,
                scheme: challenge.scheme,
                realm: challenge.realm,
            },
        };
        for sess in self.sessions_for_tab(tab_id) {
            push_event(messages, sess.as_deref(), &event);
        }
    }

    fn owns_fetch_pause(
        &self,
        tab_id: TabId,
        is_blocked: bool,
        intercepts: &[InterceptId],
    ) -> bool {
        is_blocked
            && self
                .fetch_intercepts
                .get(&tab_id)
                .is_some_and(|mine| intercepts.iter().any(|id| mine.contains(id)))
    }

    fn push_response_completed(
        &self,
        messages: &mut Vec<Value>,
        event: NetworkEvent,
        timestamp: f64,
    ) {
        let NetworkEvent::ResponseCompleted {
            request_id,
            tab: Some(tab_id),
            frame,
            is_navigation,
            url,
            resource_type,
            status,
            status_text,
            headers,
            mime_type,
            from_cache,
            encoded_data_length,
            ..
        } = event
        else {
            return;
        };
        if is_navigation || !self.network_enabled.contains(&tab_id) {
            return;
        }
        let charset = response_charset(&headers);
        let security_state = response_security_state(&url);
        let encoded_data_length = byte_count(encoded_data_length);
        let received = protocol::network::ResponseReceivedEvent {
            request_id: network_request_id(request_id),
            loader_id: protocol::network::LoaderId(self.current_loader(tab_id)),
            timestamp: protocol::network::MonotonicTime(timestamp),
            r#type: resource_type_of(resource_type),
            response: protocol::network::Response {
                from_disk_cache: Some(from_cache),
                from_prefetch_cache: Some(false),
                ..network_response(
                    url,
                    i64::from(status),
                    status_text,
                    headers,
                    mime_type,
                    charset,
                    encoded_data_length,
                    security_state,
                )
            },
            has_extra_info: false,
            frame_id: Some(protocol::page::FrameId(cdp_frame_id(tab_id, frame))),
        };
        let finished = protocol::network::LoadingFinishedEvent {
            request_id: network_request_id(request_id),
            timestamp: protocol::network::MonotonicTime(timestamp),
            encoded_data_length,
            encoded_body_length: None,
        };
        for sess in self.sessions_for_tab(tab_id) {
            push_event(messages, sess.as_deref(), &received);
            push_event(messages, sess.as_deref(), &finished);
        }
    }

    fn push_event<E: protocol::Event>(&mut self, session: Option<&str>, event: &E) {
        push_event(&mut self.events, session, event);
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-ExecutionContextId
    fn next_context_id(&mut self) -> protocol::runtime::ExecutionContextId {
        let id = self.next_context;
        self.next_context = self.next_context.saturating_add(1);
        protocol::runtime::ExecutionContextId(id)
    }

    fn has_subscription(&self, tab_id: TabId, session: Option<&str>) -> bool {
        self.subscriptions
            .iter()
            .any(|item| item.tab.id() == tab_id && item.session.as_deref() == session)
    }

    fn subscribe_tab(
        &mut self,
        tab: &TabHandle,
        session: Option<&str>,
    ) -> Result<(), DispatchError> {
        if self
            .subscriptions
            .iter()
            .any(|item| item.tab.id() == tab.id() && item.session.as_deref() == session)
        {
            return Ok(());
        }
        let events = tab
            .subscribe()
            .map_err(|error| DispatchError::Failed(error.to_string()))?;
        self.subscriptions.push(TabSubscription {
            tab: tab.clone(),
            session: session.map(str::to_owned),
            events,
        });
        Ok(())
    }

    fn remove_subscriptions(&mut self, mut matches: impl FnMut(&TabSubscription) -> bool) {
        self.subscriptions
            .retain(|subscription| !matches(subscription));
    }

    fn unsubscribe_tab(&mut self, tab_id: TabId, session: Option<&str>) {
        self.remove_subscriptions(|s| s.tab.id() == tab_id && s.session.as_deref() == session);
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-setDownloadBehavior
    fn set_download_events(&mut self, session: Option<&str>, enabled: bool) {
        let session = session.map(str::to_owned);
        if enabled {
            self.download_sessions.insert(session);
            if self.downloads_rx.is_none() {
                self.downloads_rx = Some(self.browser.subscribe_downloads());
            }
        } else {
            self.download_sessions.remove(&session);
            if self.download_sessions.is_empty() {
                self.downloads_rx = None;
            }
        }
    }

    fn push_download_event(&mut self, event: &DownloadEvent) {
        let length = |bytes: u64| usize::try_from(bytes).unwrap_or(usize::MAX);
        let progress = |download: &browser::Download,
                        progress: &browser::DownloadProgress,
                        state: protocol::browser::DownloadProgressState,
                        filepath: Option<&std::path::Path>| {
            protocol::browser::DownloadProgressEvent {
                guid: download.id.to_string(),
                total_bytes: byte_count(length(progress.total_bytes.unwrap_or(0))),
                received_bytes: byte_count(length(progress.received_bytes)),
                state,
                file_path: filepath.map(|path| path.to_string_lossy().into_owned()),
            }
        };
        match event {
            // https://chromedevtools.github.io/devtools-protocol/tot/Browser/#event-downloadWillBegin
            DownloadEvent::WillBegin {
                download,
                suggested_filename,
            } => self.push_to_download_sessions(&protocol::browser::DownloadWillBeginEvent {
                frame_id: protocol::page::FrameId(cdp_frame_id(download.tab, download.frame)),
                guid: download.id.to_string(),
                url: download.url.clone(),
                suggested_filename: suggested_filename.clone(),
            }),
            // https://chromedevtools.github.io/devtools-protocol/tot/Browser/#event-downloadProgress
            DownloadEvent::Progress {
                download,
                progress: at,
            } => self.push_to_download_sessions(&progress(
                download,
                at,
                protocol::browser::DownloadProgressState::InProgress,
                None,
            )),
            DownloadEvent::End {
                download,
                progress: at,
                outcome,
            } => {
                let (state, filepath) = match outcome {
                    browser::DownloadOutcome::Complete { filepath } => (
                        protocol::browser::DownloadProgressState::Completed,
                        Some(filepath.as_path()),
                    ),
                    browser::DownloadOutcome::Canceled => {
                        (protocol::browser::DownloadProgressState::Canceled, None)
                    }
                };
                self.push_to_download_sessions(&progress(download, at, state, filepath));
            }
        }
    }

    fn push_to_download_sessions<E: protocol::Event>(&mut self, event: &E) {
        for session in &self.download_sessions {
            push_event(&mut self.events, session.as_deref(), event);
        }
    }

    fn stop_subscriptions(&mut self) {
        self.remove_subscriptions(|_| true);
    }

    fn unsubscribe_tab_id(&mut self, tab_id: TabId) {
        self.remove_subscriptions(|s| s.tab.id() == tab_id);
    }

    fn unsubscribe_session(&mut self, session: &str) {
        self.remove_subscriptions(|s| s.session.as_deref() == Some(session));
        self.set_download_events(Some(session), false);
    }
}

const MAX_DRAIN_PER_CHANNEL: usize = 256;

fn drain_broadcast<T: Clone>(receiver: &mut Option<broadcast::Receiver<T>>, name: &str) -> Vec<T> {
    let mut events = Vec::new();
    let Some(channel) = receiver else {
        return events;
    };
    for _ in 0..MAX_DRAIN_PER_CHANNEL {
        match channel.try_recv() {
            Ok(event) => events.push(event),
            Err(broadcast::error::TryRecvError::Lagged(skipped)) => {
                logging::warn!(target: "cdp", "{name} broadcast lagged by {skipped} events");
            }
            Err(broadcast::error::TryRecvError::Empty) => break,
            Err(broadcast::error::TryRecvError::Closed) => {
                *receiver = None;
                break;
            }
        }
    }
    events
}

enum Wake {
    Lifecycle(Result<BrowserLifecycleEvent, broadcast::error::RecvError>),
    Network(Result<NetworkEvent, broadcast::error::RecvError>),
    Prompt(Result<PromptEvent, broadcast::error::RecvError>),
    Download(Result<DownloadEvent, broadcast::error::RecvError>),
    Subscription(TabHandle, Option<String>, TabEvent),
    Work(ResolvedWork),
    Deferred(usize, Value),
    Idle,
}

// https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/loader/idleness_detector.cc — the quiet window is measured on this engine's clock
async fn wait_for_idle(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => rt::sleep_until(deadline).await,
        None => std::future::pending().await,
    }
}

async fn recv_optional<T: Clone>(
    receiver: &mut Option<broadcast::Receiver<T>>,
) -> Result<T, broadcast::error::RecvError> {
    match receiver {
        Some(receiver) => receiver.recv().await,
        None => std::future::pending().await,
    }
}

async fn next_subscription(
    subscriptions: &mut Vec<TabSubscription>,
) -> (TabHandle, Option<String>, TabEvent) {
    poll_fn(|cx| {
        let mut ended = Vec::new();
        let mut ready = None;
        for (index, subscription) in subscriptions.iter_mut().enumerate() {
            match subscription.events.poll_recv(cx) {
                Poll::Ready(Some(event)) => {
                    ready = Some((
                        subscription.tab.clone(),
                        subscription.session.clone(),
                        event,
                    ));
                    break;
                }
                Poll::Ready(None) => ended.push(index),
                Poll::Pending => {}
            }
        }
        for index in ended.into_iter().rev() {
            subscriptions.remove(index);
        }
        match ready {
            Some(ready) => Poll::Ready(ready),
            None => Poll::Pending,
        }
    })
    .await
}

async fn next_work(slot: &mut Option<Box<PendingEvent>>) -> ResolvedWork {
    poll_fn(|cx| {
        let Some(pending) = slot.take() else {
            return Poll::Pending;
        };
        match pending.poll(cx) {
            WorkState::Ready(work) => Poll::Ready(*work),
            WorkState::Pending(pending) => {
                *slot = Some(pending);
                Poll::Pending
            }
        }
    })
    .await
}

async fn next_deferred(deferred: &mut [DeferredReply]) -> (usize, Value) {
    poll_fn(|cx| {
        for (index, deferred) in deferred.iter_mut().enumerate() {
            if let Poll::Ready(reply) = deferred.reply.as_mut().poll(cx) {
                return Poll::Ready((index, reply));
            }
        }
        Poll::Pending
    })
    .await
}

async fn next_tab_event(receiver: &mut Option<mpsc::Receiver<TabEvent>>) -> Option<TabEvent> {
    match receiver {
        Some(receiver) => receiver.recv().await,
        None => std::future::pending().await,
    }
}

// https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/inspector/inspector_network_agent.cc — BuildObjectForResourceResponse maps the response SecurityStyle to Security.SecurityState
fn response_security_state(url: &str) -> protocol::security::SecurityState {
    match url::Url::parse(url).map(|url| url.scheme().to_owned()) {
        Ok(scheme) if scheme == "https" || scheme == "wss" => {
            protocol::security::SecurityState::Secure
        }
        Ok(scheme) if scheme == "http" || scheme == "ws" => {
            protocol::security::SecurityState::Insecure
        }
        _ => protocol::security::SecurityState::Neutral,
    }
}

// https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/inspector/inspector_network_agent.cc — BuildObjectForResourceResponse reports ResourceResponse::TextEncodingName()
fn response_charset(headers: &[(String, String)]) -> String {
    headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        .and_then(|(_, value)| net::mime::extract_mime_type(value))
        .and_then(|mime| mime.parameter("charset").map(str::to_owned))
        .unwrap_or_default()
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-Request
fn network_request(
    url: String,
    method: String,
    headers: Vec<(String, String)>,
) -> protocol::network::Request {
    protocol::network::Request {
        url,
        url_fragment: None,
        method,
        headers: request_header_object(headers),
        post_data: None,
        has_post_data: None,
        post_data_entries: None,
        mixed_content_type: None,
        // https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/inspector/inspector_network_agent.cc — ResourcePriorityJSON; this engine has no priority scheduler, so every request reports Blink's default kMedium
        initial_priority: protocol::network::ResourcePriority::Medium,
        referrer_policy: referrer_policy(net::ReferrerPolicy::default()),
        is_link_preload: None,
        trust_token_params: None,
        is_same_site: None,
        is_ad_related: None,
        ad_provenance: None,
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-Response
#[expect(
    clippy::too_many_arguments,
    reason = "each argument is a required Network.Response field without a default"
)]
fn network_response(
    url: String,
    status: i64,
    status_text: String,
    headers: Vec<(String, String)>,
    mime_type: String,
    charset: String,
    encoded_data_length: f64,
    security_state: protocol::security::SecurityState,
) -> protocol::network::Response {
    protocol::network::Response {
        url,
        status,
        status_text,
        headers: header_object(headers),
        headers_text: None,
        mime_type,
        charset,
        request_headers: None,
        request_headers_text: None,
        connection_reused: false,
        connection_id: 0.0,
        remote_ip_address: None,
        remote_port: None,
        from_disk_cache: Some(false),
        from_service_worker: None,
        from_prefetch_cache: None,
        from_early_hints: None,
        service_worker_router_info: None,
        encoded_data_length,
        timing: None,
        service_worker_response_source: None,
        response_time: None,
        cache_storage_cache_name: None,
        protocol: None,
        alternate_protocol_usage: None,
        security_state,
        security_details: None,
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-ResourceTiming — -1 marks a phase the load never went through
fn navigation_timing(request_time: f64) -> protocol::network::ResourceTiming {
    protocol::network::ResourceTiming {
        request_time,
        proxy_start: -1.0,
        proxy_end: -1.0,
        dns_start: -1.0,
        dns_end: -1.0,
        connect_start: -1.0,
        connect_end: -1.0,
        ssl_start: -1.0,
        ssl_end: -1.0,
        worker_start: -1.0,
        worker_ready: -1.0,
        worker_fetch_start: -1.0,
        worker_respond_with_settled: -1.0,
        worker_router_evaluation_start: None,
        worker_cache_lookup_start: None,
        send_start: 0.0,
        send_end: 0.0,
        push_start: 0.0,
        push_end: 0.0,
        receive_headers_start: 0.0,
        receive_headers_end: 0.0,
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-Headers
fn canonical_request_header_name(name: &str) -> String {
    // https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/inspector/inspector_network_agent.cc — Blink reports standard HTTP/1.1 request header names in Title-Case (e.g. `User-Agent`, `Accept-Language`)
    match name {
        "user-agent" => "User-Agent".to_owned(),
        "accept" => "Accept".to_owned(),
        "accept-language" => "Accept-Language".to_owned(),
        "accept-encoding" => "Accept-Encoding".to_owned(),
        "authorization" => "Authorization".to_owned(),
        "content-length" => "Content-Length".to_owned(),
        "content-type" => "Content-Type".to_owned(),
        "cookie" => "Cookie".to_owned(),
        "origin" => "Origin".to_owned(),
        "referer" => "Referer".to_owned(),
        "upgrade-insecure-requests" => "Upgrade-Insecure-Requests".to_owned(),
        _ => name.to_owned(),
    }
}

fn request_header_object(headers: Vec<(String, String)>) -> protocol::network::Headers {
    headers
        .into_iter()
        .map(|(name, value)| (canonical_request_header_name(&name), Value::String(value)))
        .collect()
}

fn header_object(headers: Vec<(String, String)>) -> protocol::network::Headers {
    headers
        .into_iter()
        .map(|(name, value)| (name, Value::String(value)))
        .collect()
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-Initiator
fn other_initiator() -> protocol::network::Initiator {
    protocol::network::Initiator {
        r#type: protocol::network::InitiatorType::Other,
        stack: None,
        url: None,
        line_number: None,
        column_number: None,
        request_id: None,
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-RequestId
fn network_request_id(id: NetworkRequestId) -> protocol::network::RequestId {
    protocol::network::RequestId(format!("net-{id}"))
}

// https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#type-RequestId
fn fetch_request_id(id: NetworkRequestId) -> protocol::fetch::RequestId {
    protocol::fetch::RequestId(format!("net-{id}"))
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-ResourceType
fn resource_type_of(resource_type: browser::ResourceType) -> protocol::network::ResourceType {
    match resource_type {
        browser::ResourceType::Document => protocol::network::ResourceType::Document,
        browser::ResourceType::Stylesheet => protocol::network::ResourceType::Stylesheet,
        browser::ResourceType::Image => protocol::network::ResourceType::Image,
        browser::ResourceType::Font => protocol::network::ResourceType::Font,
        browser::ResourceType::Script => protocol::network::ResourceType::Script,
        browser::ResourceType::Fetch => protocol::network::ResourceType::Fetch,
        browser::ResourceType::Ping => protocol::network::ResourceType::Ping,
        browser::ResourceType::Other => protocol::network::ResourceType::Other,
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-Request — referrerPolicy
fn referrer_policy(policy: net::ReferrerPolicy) -> protocol::network::RequestReferrerPolicy {
    match policy {
        net::ReferrerPolicy::NoReferrer => protocol::network::RequestReferrerPolicy::NoReferrer,
        net::ReferrerPolicy::NoReferrerWhenDowngrade => {
            protocol::network::RequestReferrerPolicy::NoReferrerWhenDowngrade
        }
        net::ReferrerPolicy::SameOrigin => protocol::network::RequestReferrerPolicy::SameOrigin,
        net::ReferrerPolicy::Origin => protocol::network::RequestReferrerPolicy::Origin,
        net::ReferrerPolicy::StrictOrigin => protocol::network::RequestReferrerPolicy::StrictOrigin,
        net::ReferrerPolicy::OriginWhenCrossOrigin => {
            protocol::network::RequestReferrerPolicy::OriginWhenCrossOrigin
        }
        net::ReferrerPolicy::StrictOriginWhenCrossOrigin => {
            protocol::network::RequestReferrerPolicy::StrictOriginWhenCrossOrigin
        }
        net::ReferrerPolicy::UnsafeUrl => protocol::network::RequestReferrerPolicy::UnsafeUrl,
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#event-loadingFinished — encodedDataLength is a JSON number
#[expect(
    clippy::cast_precision_loss,
    reason = "a body length is far below 2^53 bytes, where f64 stops being exact"
)]
fn byte_count(length: usize) -> f64 {
    length as f64
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-TimeSinceEpoch
fn wall_time() -> protocol::network::TimeSinceEpoch {
    protocol::network::TimeSinceEpoch(
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0.0, |elapsed| elapsed.as_secs_f64()),
    )
}

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-ExecutionContextDescription — uniqueId
fn context_unique_id(id: protocol::runtime::ExecutionContextId) -> String {
    format!("ctx-{}", id.0)
}

// https://source.chromium.org/chromium/chromium/src/+/main:third_party/blink/renderer/core/inspector/main_thread_debugger.cc — ContextGroupId auxData carries isDefault, type and frameId
fn context_aux_data(default: bool, frame_id: &str) -> serde_json::Map<String, Value> {
    let mut aux_data = serde_json::Map::new();
    aux_data.insert("isDefault".to_owned(), json!(default));
    aux_data.insert(
        "type".to_owned(),
        json!(if default { "default" } else { "isolated" }),
    );
    aux_data.insert("frameId".to_owned(), json!(frame_id));
    aux_data
}

// https://chromium.googlesource.com/chromium/src/+/main:third_party/blink/renderer/core/loader/idleness_detector.cc — OnDidLoadResource arranges at most two active requests for networkAlmostIdle and none for networkIdle
fn observe_quiet(state: &mut IdleState, now: Instant) {
    if !state.dom_content_loaded || (!state.almost_idle_period && !state.idle_period) {
        return;
    }
    let in_flight = state.in_flight.len();
    if in_flight > NETWORK_ALMOST_IDLE_REQUESTS {
        return;
    }
    if state.almost_idle_period
        && (in_flight == NETWORK_ALMOST_IDLE_REQUESTS || state.almost_quiet_since.is_none())
    {
        state.almost_quiet_since = Some(now);
    }
    if in_flight == 0 && state.idle_period {
        state.idle_quiet_since = Some(now);
    }
}

fn network_event_tab(event: &NetworkEvent) -> Option<TabId> {
    match event {
        NetworkEvent::BeforeRequestSent { tab, .. }
        | NetworkEvent::ResponseStarted { tab, .. }
        | NetworkEvent::AuthRequired { tab, .. }
        | NetworkEvent::ResponseCompleted { tab, .. }
        | NetworkEvent::FetchError { tab, .. } => *tab,
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-frameAttached
fn push_frame_attached(
    messages: &mut Vec<Value>,
    tab_id: TabId,
    frame: FrameId,
    parent: FrameId,
    sess: Option<&str>,
) {
    push_event(
        messages,
        sess,
        &protocol::page::FrameAttachedEvent {
            frame_id: protocol::page::FrameId(cdp_frame_id(tab_id, frame)),
            parent_frame_id: protocol::page::FrameId(cdp_frame_id(tab_id, parent)),
            stack: None,
        },
    );
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-frameNavigated
fn push_frame_navigated(
    messages: &mut Vec<Value>,
    tab_id: TabId,
    frame: FrameId,
    parent: FrameId,
    url: &str,
    secure_context: protocol::page::SecureContextType,
    sess: Option<&str>,
) {
    push_event(
        messages,
        sess,
        &protocol::page::FrameNavigatedEvent {
            frame: frame_object(
                &cdp_frame_id(tab_id, frame),
                Some(&cdp_frame_id(tab_id, parent)),
                "",
                url,
                secure_context,
            ),
            r#type: protocol::page::NavigationType::Navigation,
        },
    );
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-frameDetached
fn push_frame_detached(
    messages: &mut Vec<Value>,
    tab_id: TabId,
    frame: FrameId,
    sess: Option<&str>,
) {
    push_event(
        messages,
        sess,
        &protocol::page::FrameDetachedEvent {
            frame_id: protocol::page::FrameId(cdp_frame_id(tab_id, frame)),
            reason: protocol::page::FrameDetachedReason::Remove,
        },
    );
}

struct NavigationResponse {
    status: u16,
    status_text: String,
    url: String,
    headers: Vec<(String, String)>,
    request_id: Option<browser::NetworkRequestId>,
    body_len: usize,
}

// https://chromedevtools.github.io/devtools-protocol/tot/Target/#event-targetCrashed
fn push_target_crashed(messages: &mut Vec<Value>, tab_id: TabId, session: Option<&str>) {
    push_event(
        messages,
        session,
        &protocol::target::TargetCrashedEvent {
            target_id: protocol::target::TargetId(tab_id.to_string()),
            status: "crashed".to_owned(),
            error_code: 1,
        },
    );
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

#[cfg(test)]
mod tests {
    use browser::{
        Browser, BrowserConfig, BrowserOptions, Profile, ProfilePersistence, PromptBehavior,
        RendererCallPolicy, TransportConfig,
    };

    use super::*;
    use crate::debugger::NoFiles;

    fn test_browser() -> Browser {
        Browser::new(BrowserOptions {
            config: BrowserConfig {
                profile: Profile::default(),
                network: net::AgentOptions::default(),
                renderer_call_policy: RendererCallPolicy::default(),
                ..BrowserConfig::default()
            },
            persistence: ProfilePersistence::memory(),
            transport: TransportConfig::native(net::NativeOptions::default()),
            carrier: Arc::new(browser::EmbeddedCarrier::new()),
            permission_request: None,
            extension_test: false,
        })
        .expect("test browser")
    }

    fn test_session(browser: &Browser) -> Session {
        Session::new(browser.handle().clone(), None, Arc::new(NoFiles))
    }

    fn parsed(messages: Vec<String>) -> Vec<Value> {
        messages
            .into_iter()
            .map(|text| serde_json::from_str(&text).expect("json message"))
            .collect()
    }

    fn single(messages: Vec<String>) -> Value {
        let mut parsed = parsed(messages);
        assert_eq!(parsed.len(), 1, "{parsed:?}");
        parsed.pop().expect("single message")
    }

    fn prompt_opened(handler: PromptBehavior, held: bool) -> PromptEvent {
        PromptEvent::Opened {
            info: ActivePromptInfo {
                tab: TabId::new(1),
                frame: FrameId::MAIN,
                kind: browser::PromptKind::Alert,
                message: "prompt".to_owned(),
                default_value: None,
            },
            handler,
            held,
        }
    }

    // https://w3c.github.io/webdriver/#dfn-handle-any-user-prompts
    #[tokio::test]
    async fn an_auto_handled_prompt_publishes_no_opened_event() {
        let browser = test_browser();
        let mut session = test_session(&browser);
        for handler in [PromptBehavior::Accept, PromptBehavior::Dismiss] {
            session.start_prompt_job(prompt_opened(handler, false));
            assert!(
                session.pending.is_none(),
                "{handler:?} already closed the prompt, so the page keeps running"
            );
        }
        browser.close().await.expect("close");
    }

    // https://w3c.github.io/webdriver/#dfn-handle-any-user-prompts
    #[tokio::test]
    async fn a_held_prompt_publishes_the_opened_event() {
        let browser = test_browser();
        let mut session = test_session(&browser);
        for (handler, held) in [
            (PromptBehavior::Accept, true),
            (PromptBehavior::Dismiss, true),
            (PromptBehavior::Ignore, true),
            (PromptBehavior::AcceptAndNotify, false),
            (PromptBehavior::DismissAndNotify, false),
        ] {
            session.pending = None;
            session.start_prompt_job(prompt_opened(handler, held));
            assert!(
                session.pending.is_some(),
                "{handler:?} leaves the prompt open for the page to observe"
            );
        }
        browser.close().await.expect("close");
    }

    #[tokio::test]
    async fn unknown_method_reports_exact_method_not_found() {
        let browser = test_browser();
        let mut session = test_session(&browser);

        let reply = session
            .handle(r#"{"id":7,"method":"Foo.bar","params":{}}"#)
            .await;

        assert_eq!(reply.flow, Flow::Continue);
        assert_eq!(
            single(reply.messages),
            json!({
                "id": 7,
                "error": {"code": -32601, "message": "'Foo.bar' wasn't found"},
            })
        );

        browser.close().await.expect("close");
    }

    #[tokio::test]
    async fn service_worker_bypass_requires_a_page_and_a_boolean() {
        let browser = test_browser();
        let mut session = test_session(&browser);
        let mut request = json!({
            "id": 1,
            "method": "Network.setBypassServiceWorker",
            "params": {"bypass": true},
        });
        let reply = session.handle(&request.to_string()).await;
        assert_eq!(single(reply.messages)["error"]["code"], json!(-32601));

        let tab = browser
            .handle()
            .create_tab(&UserContextId::default_context())
            .await
            .expect("tab");
        let session_id = session.mint(Target::Page(tab));
        request["sessionId"] = json!(session_id);
        for bypass in [true, false] {
            request["params"] = json!({"bypass": bypass});
            let reply = session.handle(&request.to_string()).await;
            assert_eq!(
                single(reply.messages),
                json!({"id": 1, "sessionId": session_id, "result": {}})
            );
        }

        for params in [
            json!({}),
            json!({"bypass": null}),
            json!({"bypass": "false"}),
            json!([true]),
        ] {
            request["params"] = params;
            let reply = session.handle(&request.to_string()).await;
            assert_eq!(
                single(reply.messages)["error"]["code"],
                json!(-32602),
                "{request}"
            );
        }

        browser.close().await.expect("close");
    }

    #[tokio::test]
    async fn page_params_are_parsed_at_the_boundary() {
        let browser = test_browser();
        let mut session = test_session(&browser);
        let tab = browser
            .handle()
            .create_tab(&UserContextId::default_context())
            .await
            .expect("tab");
        let session_id = session.mint(Target::Page(tab));

        let default_media = json!({
            "id": 1,
            "method": "Emulation.setEmulatedMedia",
            "params": {
                "media": "",
                "features": [
                    {"name": "prefers-color-scheme", "value": ""},
                    {"name": "prefers-reduced-motion", "value": ""},
                ],
            },
            "sessionId": session_id,
        });
        let reply = session.handle(&default_media.to_string()).await;
        assert_eq!(single(reply.messages)["result"], json!({}));

        let print_media = json!({
            "id": 2,
            "method": "Emulation.setEmulatedMedia",
            "params": {"media": "print"},
            "sessionId": session_id,
        });
        let reply = session.handle(&print_media.to_string()).await;
        assert_eq!(single(reply.messages)["error"]["code"], json!(-32601));

        let cache_disabled = json!({
            "id": 3,
            "method": "Network.setCacheDisabled",
            "params": {"cacheDisabled": true},
            "sessionId": session_id,
        });
        let reply = session.handle(&cache_disabled.to_string()).await;
        assert_eq!(single(reply.messages)["result"], json!({}));

        let cache_enabled = json!({
            "id": 4,
            "method": "Network.setCacheDisabled",
            "params": {"cacheDisabled": false},
            "sessionId": session_id,
        });
        let reply = session.handle(&cache_enabled.to_string()).await;
        assert_eq!(single(reply.messages)["result"], json!({}));

        let clear_cache = json!({
            "id": 5,
            "method": "Network.clearBrowserCache",
            "params": {},
            "sessionId": session_id,
        });
        let reply = session.handle(&clear_cache.to_string()).await;
        assert_eq!(single(reply.messages)["result"], json!({}));

        let get_properties = json!({
            "id": 6,
            "method": "Runtime.getProperties",
            "params": {"ownProperties": true},
            "sessionId": session_id,
        });
        let reply = session.handle(&get_properties.to_string()).await;
        let reply = single(reply.messages);
        assert_eq!(reply["error"]["code"], json!(-32602));
        assert!(
            reply["error"]["message"]
                .as_str()
                .is_some_and(|message| message.starts_with("Invalid params")),
            "{reply}"
        );

        browser.close().await.expect("close");
    }

    #[tokio::test]
    async fn browser_close_returns_the_close_flow_after_its_reply() {
        let browser = test_browser();
        let mut session = test_session(&browser);

        let reply = session
            .handle(r#"{"id":9,"method":"Browser.close","params":{}}"#)
            .await;

        assert_eq!(reply.flow, Flow::CloseBrowser);
        assert_eq!(single(reply.messages), json!({"id": 9, "result": {}}));
    }

    #[tokio::test]
    async fn console_event_precedes_key_press_and_evaluate_replies() {
        let browser = test_browser();
        let mut session = test_session(&browser);
        let tab = browser
            .handle()
            .create_tab(&UserContextId::default_context())
            .await
            .expect("tab");
        tab.load_html(r#"<!doctype html><input onkeypress="console.log('press')">"#)
            .await
            .expect("load html");
        tab.execute_script(ExecuteScriptOptions {
            target: ExecutionTarget::MAIN,
            source: browser::ScriptSource::BrowserStrict("document.querySelector('input').focus()"),
            timeout: None,
        })
        .await
        .expect("focus");
        let session_id = session.mint(Target::Page(tab));

        let enable = json!({
            "id": 1,
            "method": "Runtime.enable",
            "params": {},
            "sessionId": session_id,
        });
        drop(session.handle(&enable.to_string()).await);

        let key_down = json!({
            "id": 2,
            "method": "Input.dispatchKeyEvent",
            "params": {
                "type": "keyDown",
                "key": "Enter",
                "code": "Enter",
                "windowsVirtualKeyCode": 13,
                "text": "\r",
            },
            "sessionId": session_id,
        });
        let messages = parsed(session.handle(&key_down.to_string()).await.messages);
        let console_index = messages
            .iter()
            .position(|msg| {
                msg.get("method").and_then(Value::as_str) == Some("Runtime.consoleAPICalled")
                    && msg["params"]["args"][0]["value"] == json!("press")
            })
            .expect("Runtime.consoleAPICalled for key press");
        let reply_index = messages
            .iter()
            .position(|msg| msg.get("id") == Some(&json!(2)))
            .expect("Input.dispatchKeyEvent reply");
        assert!(
            console_index < reply_index,
            "console event must precede Input.dispatchKeyEvent reply: {messages:?}"
        );

        let evaluate = json!({
            "id": 3,
            "method": "Runtime.evaluate",
            "params": {"expression": "console.log('eval'); 42"},
            "sessionId": session_id,
        });
        let mut eval_messages = parsed(session.handle(&evaluate.to_string()).await.messages);
        while !eval_messages
            .iter()
            .any(|msg| msg.get("id") == Some(&json!(3)))
        {
            eval_messages.extend(parsed(session.wait().await));
        }
        let eval_console_index = eval_messages
            .iter()
            .position(|msg| {
                msg.get("method").and_then(Value::as_str) == Some("Runtime.consoleAPICalled")
                    && msg["params"]["args"][0]["value"] == json!("eval")
            })
            .expect("Runtime.consoleAPICalled for evaluate");
        let eval_reply_index = eval_messages
            .iter()
            .position(|msg| msg.get("id") == Some(&json!(3)))
            .expect("Runtime.evaluate reply");
        assert!(
            eval_console_index < eval_reply_index,
            "console event must precede Runtime.evaluate reply: {eval_messages:?}"
        );

        browser.close().await.expect("close");
    }

    #[tokio::test(flavor = "current_thread")]
    async fn an_orphaned_evaluation_fails_immediately_when_the_document_is_replaced() {
        let browser = test_browser();
        let mut session = test_session(&browser);
        let tab = browser
            .handle()
            .create_tab(&UserContextId::default_context())
            .await
            .expect("tab");
        tab.load_html("<!doctype html><p>initial</p>")
            .await
            .expect("initial load");
        let session_id = session.mint(Target::Page(tab.clone()));

        let evaluate = json!({
            "id": 1,
            "method": "Runtime.evaluate",
            "params": {
                "expression": "new Promise(() => {})",
                "returnByValue": true,
                "awaitPromise": true,
                "timeout": 30000,
            },
            "sessionId": session_id,
        });
        let initial = parsed(session.handle(&evaluate.to_string()).await.messages);
        assert!(
            !initial.iter().any(|msg| msg.get("id") == Some(&json!(1))),
            "unresolved promise must defer before document replacement: {initial:?}"
        );

        tab.load_html("<!doctype html><p>replaced</p>")
            .await
            .expect("replacement load");

        let started = std::time::Instant::now();
        let mut messages: Vec<Value> = Vec::new();
        while !messages.iter().any(|msg| msg.get("id") == Some(&json!(1))) {
            messages.extend(parsed(session.wait().await));
        }
        let elapsed = started.elapsed();
        assert!(
            elapsed < Duration::from_secs(10),
            "orphaned evaluation must not wait for awaitPromise timeout: {elapsed:?}"
        );
        let reply = messages
            .iter()
            .find(|msg| msg.get("id") == Some(&json!(1)))
            .expect("Runtime.evaluate reply");
        assert_eq!(
            reply["result"]["exceptionDetails"]["text"],
            json!("execution context was destroyed"),
            "unexpected reply: {reply:?}"
        );

        browser.close().await.expect("close");
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-callFunctionOn — Chrome replies with the result of an evaluation that settled before the navigation it started, even though the old document is already gone.
    #[tokio::test(flavor = "current_thread")]
    async fn a_settled_evaluation_survives_the_navigation_that_it_caused() {
        let browser = test_browser();
        let mut session = test_session(&browser);
        let tab = browser
            .handle()
            .create_tab(&UserContextId::default_context())
            .await
            .expect("tab");
        tab.load_html("<!doctype html><p>initial</p>")
            .await
            .expect("initial load");
        let session_id = session.mint(Target::Page(tab.clone()));

        let enable = json!({
            "id": 0,
            "method": "Runtime.enable",
            "params": {},
            "sessionId": session_id,
        });
        drop(session.handle(&enable.to_string()).await);

        let evaluate = json!({
            "id": 1,
            "method": "Runtime.evaluate",
            "params": {
                "expression": "new Promise(resolve => setTimeout(() => resolve(7), 10))",
                "returnByValue": true,
                "awaitPromise": true,
                "timeout": 30000,
            },
            "sessionId": session_id,
        });
        let initial = parsed(session.handle(&evaluate.to_string()).await.messages);
        assert!(
            !initial.iter().any(|msg| msg.get("id") == Some(&json!(1))),
            "a promise evaluation defers before the navigation: {initial:?}"
        );
        // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-evaluate — the timer settles before the session reads the slot, so the result is complete when the document is replaced.
        rt::sleep(Duration::from_millis(200)).await;

        tab.goto("data:text/html,<p>next</p>")
            .await
            .expect("replacement navigation");

        let mut messages: Vec<Value> = Vec::new();
        // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-executionContextsCleared — collect past the reply so the ordering against the events that clear the replaced document is observable.
        let seen = |messages: &[Value], reply: bool| {
            messages.iter().any(|msg| {
                if reply {
                    msg.get("id") == Some(&json!(1))
                } else {
                    msg.get("method").and_then(Value::as_str)
                        == Some("Runtime.executionContextsCleared")
                }
            })
        };
        while !seen(&messages, true) || !seen(&messages, false) {
            let batch = rt::timeout(Duration::from_secs(10), session.wait())
                .await
                .unwrap_or_else(|_| panic!("waiting for reply and context reset: {messages:?}"));
            messages.extend(parsed(batch));
        }
        let reply_index = messages
            .iter()
            .position(|msg| msg.get("id") == Some(&json!(1)))
            .expect("Runtime.evaluate reply");
        let cleared_index = messages
            .iter()
            .position(|msg| {
                msg.get("method").and_then(Value::as_str)
                    == Some("Runtime.executionContextsCleared")
            })
            .expect("the replacement clears the execution contexts");
        assert!(
            reply_index < cleared_index,
            "the settled evaluation reply must precede the events that clear its context: {messages:?}"
        );
        assert_eq!(
            messages[reply_index]["result"]["result"]["value"],
            json!(7),
            "a result that settled before the navigation is still the reply: {:?}",
            messages[reply_index]
        );

        browser.close().await.expect("close");
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-evaluate — a synchronous evaluation that triggers reload must deliver its reply before Runtime.executionContextsCleared.
    #[tokio::test(flavor = "current_thread")]
    async fn a_synchronous_evaluation_reply_precedes_the_reload_it_triggers() {
        let browser = test_browser();
        let mut session = test_session(&browser);
        let tab = browser
            .handle()
            .create_tab(&UserContextId::default_context())
            .await
            .expect("tab");
        tab.load_html("<!doctype html><p>initial</p>")
            .await
            .expect("initial load");
        let session_id = session.mint(Target::Page(tab));

        let enable = json!({
            "id": 0,
            "method": "Runtime.enable",
            "params": {},
            "sessionId": session_id,
        });
        drop(session.handle(&enable.to_string()).await);

        let evaluate = json!({
            "id": 1,
            "method": "Runtime.evaluate",
            "params": {
                "expression": "(() => { window.location.reload(); return { a: 42 }; })()",
                "returnByValue": true,
                "awaitPromise": true,
            },
            "sessionId": session_id,
        });
        let mut messages = parsed(session.handle(&evaluate.to_string()).await.messages);
        let seen = |messages: &[Value], reply: bool| {
            messages.iter().any(|msg| {
                if reply {
                    msg.get("id") == Some(&json!(1))
                } else {
                    msg.get("method").and_then(Value::as_str)
                        == Some("Runtime.executionContextsCleared")
                }
            })
        };
        while !seen(&messages, true) || !seen(&messages, false) {
            let batch = rt::timeout(Duration::from_secs(10), session.wait())
                .await
                .unwrap_or_else(|_| panic!("waiting for reply and reload reset: {messages:?}"));
            messages.extend(parsed(batch));
        }
        let reply_index = messages
            .iter()
            .position(|msg| msg.get("id") == Some(&json!(1)))
            .expect("Runtime.evaluate reply");
        let cleared_index = messages
            .iter()
            .position(|msg| {
                msg.get("method").and_then(Value::as_str)
                    == Some("Runtime.executionContextsCleared")
            })
            .expect("reload clears execution contexts");
        assert!(
            reply_index < cleared_index,
            "synchronous evaluation reply must precede reload context clear: {messages:?}"
        );
        assert_eq!(
            messages[reply_index]["result"]["result"]["value"],
            json!({"a": 42}),
            "unexpected reply: {:?}",
            messages[reply_index]
        );

        browser.close().await.expect("close");
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation — a same-site navigation started in the renderer after a streamed browser navigation must still report Page.frameNavigated.
    #[tokio::test(flavor = "current_thread")]
    async fn renderer_initiated_navigation_after_streamed_goto_emits_frame_navigated() {
        let origin = serve(vec![
            ("/", "text/html", b"<!doctype html><p>first</p>"),
            ("/next.html", "text/html", b"<!doctype html><p>next</p>"),
        ])
        .await;
        let browser = test_browser();
        let mut session = test_session(&browser);
        let tab = browser
            .handle()
            .create_tab(&UserContextId::default_context())
            .await
            .expect("tab");
        let session_id = session.mint(Target::Page(tab));

        for (id, method) in [(1, "Page.enable"), (2, "Runtime.enable")] {
            let cmd = json!({
                "id": id,
                "method": method,
                "params": {},
                "sessionId": session_id,
            });
            drop(session.handle(&cmd.to_string()).await);
        }

        let nav = json!({
            "id": 3,
            "method": "Page.navigate",
            "params": { "url": format!("{origin}/") },
            "sessionId": session_id,
        });
        let mut first = parsed(session.handle(&nav.to_string()).await.messages);
        while !first.iter().any(|msg| msg.get("id") == Some(&json!(3))) {
            let batch = rt::timeout(Duration::from_secs(10), session.wait())
                .await
                .unwrap_or_else(|_| panic!("waiting for Page.navigate reply: {first:?}"));
            first.extend(parsed(batch));
        }

        let evaluate = json!({
            "id": 4,
            "method": "Runtime.evaluate",
            "params": {
                "expression": "window.location.href = '/next.html'",
                "returnByValue": true,
            },
            "sessionId": session_id,
        });
        let mut messages = parsed(session.handle(&evaluate.to_string()).await.messages);
        let expected_url = format!("{origin}/next.html");
        let navigated = |messages: &[Value]| {
            messages.iter().any(|msg| {
                msg.get("method").and_then(Value::as_str) == Some("Page.frameNavigated")
                    && msg["params"]["frame"]["url"].as_str() == Some(expected_url.as_str())
            })
        };
        while !navigated(&messages) {
            let batch = rt::timeout(Duration::from_secs(10), session.wait())
                .await
                .unwrap_or_else(|_| {
                    panic!("waiting for Page.frameNavigated to {expected_url}: {messages:?}")
                });
            messages.extend(parsed(batch));
        }

        browser.close().await.expect("close");
    }

    fn png_size(data: &[u8]) -> (u32, u32) {
        assert_eq!(&data[..8], b"\x89PNG\r\n\x1a\n", "not a PNG");
        let width = u32::from_be_bytes([data[16], data[17], data[18], data[19]]);
        let height = u32::from_be_bytes([data[20], data[21], data[22], data[23]]);
        (width, height)
    }

    #[derive(Default)]
    struct Pending {
        messages: Vec<Value>,
    }

    impl Pending {
        fn take_reply(&mut self, id: u64) -> Value {
            self.take(|message| message.get("id") == Some(&json!(id)))
                .expect("command reply")
        }

        fn take_frame(&mut self) -> Option<Value> {
            self.take(|message| {
                message.get("method").and_then(Value::as_str) == Some("Page.screencastFrame")
            })
        }

        fn assert_quiet(&self) {
            for message in &self.messages {
                assert_ne!(
                    message.get("method").and_then(Value::as_str),
                    Some("Page.screencastFrame"),
                    "screencast produced a frame it should not have: {message}"
                );
            }
        }

        fn take(&mut self, matches: impl Fn(&Value) -> bool) -> Option<Value> {
            let index = self.messages.iter().position(matches)?;
            Some(self.messages.remove(index))
        }
    }

    async fn command(
        session: &mut Session,
        pending: &mut Pending,
        session_id: &str,
        id: u64,
        method: &str,
        params: Value,
    ) -> Value {
        let request = json!({
            "id": id,
            "method": method,
            "params": params,
            "sessionId": session_id,
        });
        pending
            .messages
            .extend(parsed(session.handle(&request.to_string()).await.messages));
        pending.take_reply(id)
    }

    async fn next_screencast_frame(session: &mut Session, pending: &mut Pending) -> Value {
        loop {
            if let Some(frame) = pending.take_frame() {
                return frame;
            }
            let messages = rt::timeout(Duration::from_secs(10), session.wait())
                .await
                .expect("timed out waiting for Page.screencastFrame");
            pending.messages.extend(parsed(messages));
        }
    }

    async fn assert_no_screencast_frame(
        session: &mut Session,
        pending: &mut Pending,
        wait: Duration,
    ) {
        let deadline = Instant::now() + wait;
        loop {
            pending.assert_quiet();
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return;
            }
            let Ok(messages) = rt::timeout(remaining, session.wait()).await else {
                return;
            };
            pending.messages.extend(parsed(messages));
        }
    }

    async fn mutate_body(tab: &TabHandle, color: &str) {
        let source = format!(
            "(() => {{ const d = document.createElement('div'); d.style.height = '500px'; d.style.background = '{color}'; document.body.appendChild(d); }})()"
        );
        run_script(tab, &source).await;
    }

    async fn open_screencast_tab() -> (Browser, Session, TabHandle, String) {
        open_screencast_tab_with("<!doctype html><body style=\"margin:0\"><p>initial</p></body>")
            .await
    }

    async fn open_screencast_tab_with(html: &str) -> (Browser, Session, TabHandle, String) {
        let browser = test_browser();
        let mut session = test_session(&browser);
        let tab = browser
            .handle()
            .create_tab(&UserContextId::default_context())
            .await
            .expect("tab");
        tab.load_html(html).await.expect("load html");
        let session_id = session.mint(Target::Page(tab.clone()));
        (browser, session, tab, session_id)
    }

    async fn run_script(tab: &TabHandle, source: &str) {
        tab.execute_script(ExecuteScriptOptions {
            target: ExecutionTarget::MAIN,
            source: browser::ScriptSource::BrowserStrict(source),
            timeout: None,
        })
        .await
        .expect("run script in the page");
    }

    async fn start_and_ack_first_frame(
        session: &mut Session,
        pending: &mut Pending,
        session_id: &str,
    ) -> (Value, u64) {
        drop(
            command(
                session,
                pending,
                session_id,
                1,
                "Page.startScreencast",
                json!({}),
            )
            .await,
        );
        let first = next_screencast_frame(session, pending).await;
        let frame_session = first["params"]["sessionId"]
            .as_u64()
            .expect("frame sessionId");
        drop(
            command(
                session,
                pending,
                session_id,
                2,
                "Page.screencastFrameAck",
                json!({"sessionId": frame_session}),
            )
            .await,
        );
        (first, frame_session)
    }

    fn decode_frame_data(frame: &Value) -> Vec<u8> {
        let encoded = frame["params"]["data"].as_str().expect("frame data");
        BASE64_STANDARD.decode(encoded).expect("base64 frame data")
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast
    #[tokio::test]
    async fn screencast_sends_the_first_frame_with_chromium_metadata() {
        let (browser, mut session, tab, session_id) = open_screencast_tab().await;
        let mut pending = Pending::default();
        let viewport = tab.viewport().await.expect("viewport");

        let reply = command(
            &mut session,
            &mut pending,
            &session_id,
            1,
            "Page.startScreencast",
            json!({}),
        )
        .await;
        assert_eq!(reply["result"], json!({}), "{reply}");

        let frame = next_screencast_frame(&mut session, &mut pending).await;
        let data = decode_frame_data(&frame);
        assert_eq!(
            png_size(&data),
            (viewport.width, viewport.height),
            "the default screencast format is a PNG at the viewport size"
        );
        let metadata = &frame["params"]["metadata"];
        assert_eq!(metadata["deviceWidth"], json!(f64::from(viewport.width)));
        assert_eq!(metadata["deviceHeight"], json!(f64::from(viewport.height)));
        assert_eq!(metadata["offsetTop"], json!(0.0));
        assert_eq!(metadata["pageScaleFactor"], json!(1.0));
        assert_eq!(metadata["scrollOffsetX"], json!(0.0));
        assert_eq!(metadata["scrollOffsetY"], json!(0.0));
        assert!(metadata["timestamp"].as_f64().is_some_and(|ts| ts > 0.0));
        assert!(frame["params"]["sessionId"].as_u64().is_some());

        browser.close().await.expect("close");
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast — a static page never repaints, so it never produces another frame.
    #[tokio::test]
    async fn screencast_stays_quiet_until_a_repaint_changes_pixels() {
        let (browser, mut session, tab, session_id) = open_screencast_tab().await;
        let mut pending = Pending::default();
        drop(
            command(
                &mut session,
                &mut pending,
                &session_id,
                1,
                "Page.startScreencast",
                json!({}),
            )
            .await,
        );
        let first = next_screencast_frame(&mut session, &mut pending).await;
        let first_data = decode_frame_data(&first);
        let first_session = first["params"]["sessionId"].as_u64().expect("sessionId");
        drop(
            command(
                &mut session,
                &mut pending,
                &session_id,
                2,
                "Page.screencastFrameAck",
                json!({"sessionId": first_session}),
            )
            .await,
        );
        assert_no_screencast_frame(&mut session, &mut pending, Duration::from_millis(300)).await;

        mutate_body(&tab, "red").await;
        let changed = next_screencast_frame(&mut session, &mut pending).await;
        assert_ne!(
            decode_frame_data(&changed),
            first_data,
            "a repaint with different pixels must produce a different frame"
        );
        assert_no_screencast_frame(&mut session, &mut pending, Duration::from_millis(300)).await;

        browser.close().await.expect("close");
    }

    // https://drafts.csswg.org/css-backgrounds-3/#background-color — a colour-only change runs no layout pass, so the frame has to come from the paint generation the style resolve bumps.
    #[tokio::test]
    async fn screencast_sends_a_frame_for_a_color_only_change() {
        let (browser, mut session, tab, session_id) = open_screencast_tab().await;
        let mut pending = Pending::default();
        let (first, _) = start_and_ack_first_frame(&mut session, &mut pending, &session_id).await;

        run_script(&tab, "document.body.style.background = 'rgb(200, 30, 30)'").await;
        let changed = next_screencast_frame(&mut session, &mut pending).await;
        assert_ne!(
            decode_frame_data(&changed),
            decode_frame_data(&first),
            "a colour-only repaint must reach the screencast"
        );

        browser.close().await.expect("close");
    }

    // https://html.spec.whatwg.org/multipage/canvas.html#drawing-rectangles-to-the-canvas — a canvas draw changes no style or layout, so the canvas generation is the only paint damage.
    #[tokio::test]
    async fn screencast_sends_a_frame_for_a_canvas_draw() {
        let (browser, mut session, tab, session_id) = open_screencast_tab_with(
            "<!doctype html><body style=\"margin:0\"><canvas id=c width=64 height=64></canvas>",
        )
        .await;
        let mut pending = Pending::default();
        let (first, _) = start_and_ack_first_frame(&mut session, &mut pending, &session_id).await;

        run_script(
            &tab,
            "(() => {\
               const ctx = document.getElementById('c').getContext('2d');\
               ctx.fillStyle = '#cc2211';\
               ctx.fillRect(0, 0, 64, 64);\
             })()",
        )
        .await;
        let changed = next_screencast_frame(&mut session, &mut pending).await;
        assert_ne!(
            decode_frame_data(&changed),
            decode_frame_data(&first),
            "a canvas draw must reach the screencast"
        );

        browser.close().await.expect("close");
    }

    // https://drafts.csswg.org/css-animations-1/#events — an animation tick repaints without any DOM mutation.
    #[tokio::test]
    async fn screencast_sends_a_frame_for_an_animation_tick() {
        let (browser, mut session, _tab, session_id) = open_screencast_tab_with(
            "<!doctype html><body style=\"margin:0\"><style>\
             @keyframes move { from { transform: translateX(0) } to { transform: translateX(400px) } }\
             #box { width: 100px; height: 100px; background: #123456; animation: move 10s linear }\
             </style><div id=box></div>",
        )
        .await;
        let mut pending = Pending::default();
        let (first, _) = start_and_ack_first_frame(&mut session, &mut pending, &session_id).await;

        let ticked = next_screencast_frame(&mut session, &mut pending).await;
        assert_ne!(
            decode_frame_data(&ticked),
            decode_frame_data(&first),
            "an animation tick must reach the screencast"
        );

        browser.close().await.expect("close");
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-screencastFrameAck — one frame in flight, and repaints during the wait coalesce into one next frame.
    #[tokio::test]
    async fn screencast_coalesces_damage_while_a_frame_is_unacknowledged() {
        let (browser, mut session, tab, session_id) = open_screencast_tab().await;
        let mut pending = Pending::default();
        drop(
            command(
                &mut session,
                &mut pending,
                &session_id,
                1,
                "Page.startScreencast",
                json!({}),
            )
            .await,
        );
        let first = next_screencast_frame(&mut session, &mut pending).await;
        let first_session = first["params"]["sessionId"].as_u64().expect("sessionId");

        mutate_body(&tab, "rgb(0, 255, 0)").await;
        mutate_body(&tab, "rgb(0, 0, 255)").await;
        assert_no_screencast_frame(&mut session, &mut pending, Duration::from_millis(300)).await;

        drop(
            command(
                &mut session,
                &mut pending,
                &session_id,
                2,
                "Page.screencastFrameAck",
                json!({"sessionId": first_session}),
            )
            .await,
        );
        let coalesced = next_screencast_frame(&mut session, &mut pending).await;
        assert_eq!(coalesced["params"]["sessionId"], json!(first_session));
        assert_no_screencast_frame(&mut session, &mut pending, Duration::from_millis(300)).await;

        browser.close().await.expect("close");
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast
    #[tokio::test]
    async fn screencast_rejects_options_it_cannot_honour() {
        let (browser, mut session, _tab, session_id) = open_screencast_tab().await;
        let mut pending = Pending::default();

        let frames_in_flight = command(
            &mut session,
            &mut pending,
            &session_id,
            1,
            "Page.startScreencast",
            json!({"maxFramesInFlight": 2}),
        )
        .await;
        let message = frames_in_flight["error"]["message"]
            .as_str()
            .expect("error message");
        assert!(message.contains("maxFramesInFlight"), "{message}");
        assert!(message.contains("Page.startScreencast"), "{message}");

        let send_last_frame = command(
            &mut session,
            &mut pending,
            &session_id,
            2,
            "Page.startScreencast",
            json!({"sendLastFrame": true}),
        )
        .await;
        let message = send_last_frame["error"]["message"]
            .as_str()
            .expect("error message");
        assert!(message.contains("sendLastFrame"), "{message}");

        let single_flight = command(
            &mut session,
            &mut pending,
            &session_id,
            3,
            "Page.startScreencast",
            json!({"maxFramesInFlight": 1}),
        )
        .await;
        assert_eq!(single_flight["result"], json!({}), "{single_flight}");

        browser.close().await.expect("close");
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast — maxWidth/maxHeight bound the encoded frame and keep the surface aspect ratio.
    #[tokio::test]
    async fn screencast_downscales_to_the_requested_maximum() {
        let (browser, mut session, _tab, session_id) = open_screencast_tab().await;
        let mut pending = Pending::default();
        drop(
            command(
                &mut session,
                &mut pending,
                &session_id,
                1,
                "Page.startScreencast",
                json!({"format": "jpeg", "quality": 40, "maxWidth": 64, "maxHeight": 64}),
            )
            .await,
        );
        let frame = next_screencast_frame(&mut session, &mut pending).await;
        let data = decode_frame_data(&frame);
        assert_eq!(
            &data[..2],
            b"\xff\xd8",
            "format jpeg must produce JPEG data"
        );
        assert!(
            data.len() < 16 * 1024,
            "a 64-pixel JPEG frame should be small, got {} bytes",
            data.len()
        );

        browser.close().await.expect("close");
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-stopScreencast
    #[tokio::test]
    async fn stop_screencast_ends_the_stream() {
        let (browser, mut session, tab, session_id) = open_screencast_tab().await;
        let mut pending = Pending::default();
        drop(
            command(
                &mut session,
                &mut pending,
                &session_id,
                1,
                "Page.startScreencast",
                json!({}),
            )
            .await,
        );
        drop(next_screencast_frame(&mut session, &mut pending).await);

        let reply = command(
            &mut session,
            &mut pending,
            &session_id,
            2,
            "Page.stopScreencast",
            json!({}),
        )
        .await;
        assert_eq!(reply["result"], json!({}), "{reply}");

        mutate_body(&tab, "red").await;
        assert_no_screencast_frame(&mut session, &mut pending, Duration::from_millis(300)).await;

        browser.close().await.expect("close");
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-disable — Chromium's PageHandler::Disable stops an active screencast.
    #[tokio::test]
    async fn page_disable_stops_an_active_screencast() {
        let (browser, mut session, tab, session_id) = open_screencast_tab().await;
        let mut pending = Pending::default();
        drop(
            command(
                &mut session,
                &mut pending,
                &session_id,
                1,
                "Page.startScreencast",
                json!({}),
            )
            .await,
        );
        drop(next_screencast_frame(&mut session, &mut pending).await);

        let reply = command(
            &mut session,
            &mut pending,
            &session_id,
            2,
            "Page.disable",
            json!({}),
        )
        .await;
        assert_eq!(reply["result"], json!({}), "{reply}");

        mutate_body(&tab, "red").await;
        assert_no_screencast_frame(&mut session, &mut pending, Duration::from_millis(300)).await;

        browser.close().await.expect("close");
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-detachFromTarget — a detached session leaves no renderer painting.
    #[tokio::test]
    async fn detach_from_target_stops_the_screencast() {
        let (browser, mut session, tab, session_id) = open_screencast_tab().await;
        let mut pending = Pending::default();
        drop(
            command(
                &mut session,
                &mut pending,
                &session_id,
                1,
                "Page.startScreencast",
                json!({}),
            )
            .await,
        );
        drop(next_screencast_frame(&mut session, &mut pending).await);

        let request = json!({
            "id": 2,
            "method": "Target.detachFromTarget",
            "params": {"sessionId": session_id},
        });
        pending
            .messages
            .extend(parsed(session.handle(&request.to_string()).await.messages));
        let reply = pending.take_reply(2);
        assert_eq!(reply["result"], json!({}), "{reply}");

        mutate_body(&tab, "red").await;
        assert_no_screencast_frame(&mut session, &mut pending, Duration::from_millis(300)).await;

        browser.close().await.expect("close");
    }

    const COVERAGE_PAGE: &str = "<!doctype html><html><head><style>body{color:red}</style></head>\
<body><p>page</p><img src=\"/pixel.gif\"><iframe src=\"/frame.html\"></iframe>\
<script>window.__page = true;</script></body></html>";
    const FRAME_PAGE: &str = "<!doctype html><html><body><p>frame</p></body></html>";
    // https://www.w3.org/Graphics/GIF/spec-gif89a.txt — a 1x1 transparent GIF
    const ONE_PIXEL_GIF: &[u8] = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff\
!\xf9\x04\x01\x00\x00\x00\x00,\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02D\x01\x00;";

    const PROTECTED_PATH: &str = "/protected";
    const PROTECTED_REALM: &str = "tiny";
    const PROTECTED_AUTHORIZATION: &str = "Basic dXNlcjpwYXNz";

    async fn serve(routes: Vec<(&'static str, &'static str, &'static [u8])>) -> String {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind test server");
        let address = listener.local_addr().expect("test server address");
        rt::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else {
                    return;
                };
                let routes = routes.clone();
                rt::spawn(async move {
                    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

                    let mut buffer = [0u8; 4096];
                    let read = socket.read(&mut buffer).await.unwrap_or(0);
                    let request = String::from_utf8_lossy(&buffer[..read]);
                    let path = request.split_whitespace().nth(1).unwrap_or("/");
                    let route = routes.iter().find(|(name, _, _)| *name == path).copied();
                    let (_, content_type, body) =
                        route.unwrap_or(("", "text/plain", b"missing".as_slice()));
                    let authorized = request.lines().any(|line| {
                        line.split_once(':').is_some_and(|(name, value)| {
                            name.eq_ignore_ascii_case("authorization")
                                && value.trim() == PROTECTED_AUTHORIZATION
                        })
                    });
                    let head = if path == PROTECTED_PATH && !authorized {
                        format!(
                            "HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"{PROTECTED_REALM}\"\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        )
                    } else {
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        )
                    };
                    let _ = socket.write_all(head.as_bytes()).await;
                    let _ = socket.write_all(body).await;
                    let _ = socket.shutdown().await;
                });
            }
        });
        format!("http://{address}")
    }

    fn event<'a>(log: &'a [Value], method: &str) -> &'a Value {
        log.iter()
            .find(|message| message.get("method").and_then(Value::as_str) == Some(method))
            .unwrap_or_else(|| panic!("no {method} in {log:?}"))
    }

    fn reply(log: &[Value], id: u64) -> &Value {
        log.iter()
            .find(|message| message.get("id") == Some(&json!(id)))
            .unwrap_or_else(|| panic!("no reply {id} in {log:?}"))
    }

    fn lifecycle_events(log: &[Value]) -> Vec<(String, f64)> {
        log.iter()
            .filter(|message| {
                message.get("method").and_then(Value::as_str) == Some("Page.lifecycleEvent")
            })
            .map(|message| {
                (
                    message["params"]["name"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    message["params"]["timestamp"].as_f64().unwrap_or_default(),
                )
            })
            .collect()
    }

    fn request_will_be_sent<'a>(log: &'a [Value], resource_type: &str) -> &'a Value {
        log.iter()
            .find(|message| {
                message.get("method").and_then(Value::as_str) == Some("Network.requestWillBeSent")
                    && message["params"]["type"] == json!(resource_type)
            })
            .unwrap_or_else(|| panic!("no {resource_type} requestWillBeSent: {log:?}"))
    }

    fn response_received<'a>(log: &'a [Value], resource_type: &str) -> &'a Value {
        log.iter()
            .find(|message| {
                message.get("method").and_then(Value::as_str) == Some("Network.responseReceived")
                    && message["params"]["type"] == json!(resource_type)
            })
            .unwrap_or_else(|| panic!("no {resource_type} responseReceived: {log:?}"))
    }

    struct TestPage {
        origin: String,
        browser: Browser,
        session: Session,
        tab: TabHandle,
        session_id: String,
        log: Vec<Value>,
    }

    impl TestPage {
        async fn open() -> Self {
            let origin = serve(vec![
                ("/", "text/html; charset=utf-8", COVERAGE_PAGE.as_bytes()),
                (
                    "/frame.html",
                    "text/html; charset=utf-8",
                    FRAME_PAGE.as_bytes(),
                ),
                ("/pixel.gif", "image/gif", ONE_PIXEL_GIF),
                (PROTECTED_PATH, "text/plain", b"granted"),
            ])
            .await;
            let browser = test_browser();
            let mut session = test_session(&browser);
            let tab = browser
                .handle()
                .create_tab(&UserContextId::default_context())
                .await
                .expect("tab");
            tab.load_html("<!doctype html><p>start</p>")
                .await
                .expect("start page");
            let session_id = session.mint(Target::Page(tab.clone()));
            let mut page = Self {
                origin,
                browser,
                session,
                tab,
                session_id,
                log: Vec::new(),
            };
            page.send(1, "Page.enable", json!({})).await;
            page.send(
                2,
                "Page.setLifecycleEventsEnabled",
                json!({"enabled": true}),
            )
            .await;
            page.send(3, "Runtime.enable", json!({})).await;
            page.send(4, "Network.enable", json!({})).await;
            let url = format!("{}/", page.origin);
            page.send(5, "Page.navigate", json!({"url": url})).await;
            page.collect("the navigation reply", |message| {
                message.get("id") == Some(&json!(5))
            })
            .await;
            page
        }

        async fn send(&mut self, id: u64, method: &str, params: Value) {
            let request = json!({
                "id": id,
                "method": method,
                "params": params,
                "sessionId": self.session_id,
            });
            self.log.extend(parsed(
                self.session.handle(&request.to_string()).await.messages,
            ));
        }

        async fn send_browser(&mut self, id: u64, method: &str, params: Value) {
            let request = json!({"id": id, "method": method, "params": params});
            self.log.extend(parsed(
                self.session.handle(&request.to_string()).await.messages,
            ));
        }

        async fn collect(&mut self, what: &str, matches: impl Fn(&Value) -> bool) {
            loop {
                if self.log.iter().any(&matches) {
                    return;
                }
                let Ok(batch) = rt::timeout(Duration::from_secs(15), self.session.wait()).await
                else {
                    panic!("timed out waiting for {what}: {:?}", self.log);
                };
                self.log.extend(parsed(batch));
            }
        }

        async fn close(self) {
            self.browser.close().await.expect("close");
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Network/#event-requestWillBeSent — the document and its subresource each report the timing, priority and policy the Network domain defines
    #[tokio::test]
    async fn network_events_describe_the_document_and_its_subresources() {
        let mut page = TestPage::open().await;
        page.collect("the image loading finished event", |message| {
            message.get("method").and_then(Value::as_str) == Some("Network.loadingFinished")
                && message["params"]["requestId"]
                    .as_str()
                    .is_some_and(|id| id.starts_with("net-"))
        })
        .await;
        page.collect("Runtime.executionContextDestroyed", |message| {
            message.get("method").and_then(Value::as_str)
                == Some("Runtime.executionContextDestroyed")
        })
        .await;

        let document = request_will_be_sent(&page.log, "Document");
        assert_eq!(
            document["params"]["request"]["url"],
            json!(format!("{}/", page.origin))
        );
        let image = request_will_be_sent(&page.log, "Image");
        assert!(
            image["params"]["request"]["url"]
                .as_str()
                .is_some_and(|url| url.ends_with("/pixel.gif")),
            "{image}"
        );
        for request in [document, image] {
            assert!(
                request["params"]["wallTime"]
                    .as_f64()
                    .is_some_and(|seconds| seconds > 1_600_000_000.0),
                "{request}"
            );
            assert_eq!(request["params"]["redirectHasExtraInfo"], json!(false));
            assert_eq!(
                request["params"]["request"]["initialPriority"],
                json!("Medium")
            );
            assert_eq!(
                request["params"]["request"]["referrerPolicy"],
                json!("strict-origin-when-cross-origin")
            );
        }

        let document_response = response_received(&page.log, "Document");
        assert_eq!(document_response["params"]["hasExtraInfo"], json!(false));
        assert!(
            document_response["params"]["loaderId"]
                .as_str()
                .is_some_and(|loader| !loader.is_empty()),
            "{document_response}"
        );
        assert_eq!(
            document_response["params"]["response"]["charset"],
            json!("utf-8")
        );
        assert_eq!(
            document_response["params"]["response"]["securityState"],
            json!("insecure")
        );
        assert_eq!(
            document_response["params"]["response"]["timing"]["workerRespondWithSettled"],
            json!(-1.0)
        );
        assert_eq!(
            document_response["params"]["response"]["timing"]["receiveHeadersStart"],
            json!(0.0)
        );

        let image_response = response_received(&page.log, "Image");
        assert_eq!(image_response["params"]["hasExtraInfo"], json!(false));
        assert!(
            image_response["params"]["loaderId"]
                .as_str()
                .is_some_and(|loader| !loader.is_empty()),
            "{image_response}"
        );
        assert_eq!(image_response["params"]["response"]["charset"], json!(""));
        assert_eq!(
            image_response["params"]["response"]["securityState"],
            json!("insecure")
        );

        let destroyed = event(&page.log, "Runtime.executionContextDestroyed");
        assert_eq!(
            destroyed["params"]["executionContextUniqueId"],
            json!(format!(
                "ctx-{}",
                destroyed["params"]["executionContextId"]
                    .as_u64()
                    .expect("a context")
            ))
        );
        page.close().await;
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-lifecycleEvent — every lifecycle event names the frame and loader it belongs to and carries a monotonic timestamp
    #[tokio::test]
    async fn lifecycle_events_report_document_progress() {
        let mut page = TestPage::open().await;
        page.collect("networkAlmostIdle", |message| {
            message.get("method").and_then(Value::as_str) == Some("Page.lifecycleEvent")
                && message["params"]["name"] == json!("networkAlmostIdle")
        })
        .await;
        page.collect("networkIdle", |message| {
            message.get("method").and_then(Value::as_str) == Some("Page.lifecycleEvent")
                && message["params"]["name"] == json!("networkIdle")
        })
        .await;

        let lifecycle = lifecycle_events(&page.log);
        let position = |name: &str| {
            lifecycle
                .iter()
                .position(|(candidate, _)| candidate == name)
                .unwrap_or_else(|| panic!("no {name} lifecycle event: {lifecycle:?}"))
        };
        let dom_content_loaded = position("DOMContentLoaded");
        assert!(position("init") < dom_content_loaded);
        assert!(dom_content_loaded < position("load"));
        assert!(position("load") < position("networkAlmostIdle"));
        assert!(position("networkAlmostIdle") < position("networkIdle"));
        for name in ["networkAlmostIdle", "networkIdle"] {
            assert_eq!(
                lifecycle
                    .iter()
                    .filter(|(candidate, _)| candidate == name)
                    .count(),
                1,
                "{name} fires once per document: {lifecycle:?}"
            );
        }
        let timestamp = |name: &str| lifecycle[position(name)].1;
        assert!(timestamp("init") <= timestamp("DOMContentLoaded"));
        assert!(timestamp("DOMContentLoaded") <= timestamp("load"));
        assert!(
            timestamp("networkAlmostIdle") >= timestamp("DOMContentLoaded"),
            "the idle detector starts after DOMContentLoaded: {lifecycle:?}"
        );
        assert!(timestamp("networkAlmostIdle") <= timestamp("networkIdle"));
        let events: Vec<&Value> = page
            .log
            .iter()
            .filter(|message| {
                message.get("method").and_then(Value::as_str) == Some("Page.lifecycleEvent")
            })
            .collect();
        for event in events {
            assert_eq!(event["params"]["frameId"], json!(page.tab.id().to_string()));
            assert!(
                event["params"]["loaderId"]
                    .as_str()
                    .is_some_and(|loader| !loader.is_empty()),
                "{event}"
            );
        }
        page.close().await;
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#completely-finish-loading — the initial about:blank document fires no load, so materializing it with load_html reports no document progress until a real navigation commits
    #[tokio::test]
    async fn the_initial_about_blank_document_fires_no_load() {
        let browser = test_browser();
        let tab = browser
            .handle()
            .create_tab(&UserContextId::default_context())
            .await
            .expect("tab");
        let mut events = tab.subscribe().expect("subscribe");
        tab.load_html("<!doctype html><title></title>")
            .await
            .expect("load the initial document");
        let quiet = rt::timeout(Duration::from_millis(300), events.recv()).await;
        assert!(
            quiet.is_err(),
            "the initial about:blank document fired an event: {quiet:?}"
        );
        tab.goto("data:text/html,<p>next</p>")
            .await
            .expect("navigate");
        loop {
            let event = rt::timeout(Duration::from_secs(15), events.recv())
                .await
                .expect("a load event for the navigation")
                .expect("the tab event stream");
            if matches!(event, TabEvent::Load) {
                break;
            }
        }
        browser.close().await.expect("close");
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-Frame — every frame reports its registry, secure context and gated features
    #[tokio::test]
    async fn page_commands_describe_the_frame_and_document() {
        let mut page = TestPage::open().await;
        page.collect("the child frame to navigate to /frame.html", |message| {
            message.get("method").and_then(Value::as_str) == Some("Page.frameNavigated")
                && message["params"]["frame"]["url"]
                    .as_str()
                    .is_some_and(|url| url.ends_with("/frame.html"))
        })
        .await;
        page.send(6, "Page.getFrameTree", json!({})).await;
        page.send(7, "Page.getResourceTree", json!({})).await;
        page.send(8, "Page.getLayoutMetrics", json!({})).await;
        page.send(9, "Page.getNavigationHistory", json!({})).await;
        page.send(10, "DOM.getDocument", json!({"depth": -1})).await;
        let root = reply(&page.log, 10)["result"]["root"].clone();
        let backend_node_id = root["backendNodeId"].as_u64().expect("a backend node id");
        page.send(
            11,
            "DOM.describeNode",
            json!({"backendNodeId": backend_node_id}),
        )
        .await;
        page.send(12, "DOM.getNodeForLocation", json!({"x": 8, "y": 8}))
            .await;
        page.send(13, "CSS.enable", json!({})).await;
        page.send(14, "Accessibility.getFullAXTree", json!({}))
            .await;

        let frame = &reply(&page.log, 6)["result"]["frameTree"]["frame"];
        assert_eq!(frame["url"], json!(format!("{}/", page.origin)));
        assert_eq!(frame["domainAndRegistry"], json!(""));
        assert_eq!(frame["securityOrigin"], json!(page.origin));
        assert_eq!(frame["mimeType"], json!("text/html"));
        assert_eq!(frame["secureContextType"], json!("SecureLocalhost"));
        assert_eq!(
            frame["crossOriginIsolatedContextType"],
            json!("NotIsolated")
        );
        assert_eq!(frame["gatedAPIFeatures"], json!([]));
        let child = &reply(&page.log, 6)["result"]["frameTree"]["childFrames"][0]["frame"];
        assert_eq!(child["parentId"], json!(page.tab.id().to_string()));
        assert_eq!(child["secureContextType"], json!("SecureLocalhost"));

        let resource_tree = &reply(&page.log, 7)["result"]["frameTree"];
        assert_eq!(
            resource_tree["frame"]["id"],
            json!(page.tab.id().to_string())
        );
        assert_eq!(resource_tree["frame"]["loaderId"], json!(""));
        assert_eq!(resource_tree["resources"], json!([]));

        let metrics = &reply(&page.log, 8)["result"];
        assert!(metrics["layoutViewport"]["clientWidth"].is_u64());
        assert!(metrics["layoutViewport"]["clientHeight"].is_u64());
        assert!(metrics["cssLayoutViewport"]["clientWidth"].is_u64());

        assert_eq!(reply(&page.log, 9)["result"]["currentIndex"], json!(0));
        let entry = &reply(&page.log, 9)["result"]["entries"][0];
        assert_eq!(entry["url"], json!(format!("{}/", page.origin)));
        assert_eq!(entry["userTypedURL"], entry["url"]);
        assert_eq!(entry["transitionType"], json!("other"));

        assert_eq!(root["nodeName"], json!("#document"));
        assert_eq!(root["localName"], json!(""));
        assert_eq!(root["nodeValue"], json!(""));
        assert_eq!(root["documentURL"], json!(format!("{}/", page.origin)));
        assert_eq!(root["baseURL"], json!(format!("{}/", page.origin)));
        assert_eq!(root["compatibilityMode"], json!("NoQuirksMode"));

        let described = &reply(&page.log, 11)["result"]["node"];
        assert_eq!(described["backendNodeId"], json!(backend_node_id));
        assert_eq!(described["localName"], json!(""));
        assert_eq!(described["nodeValue"], json!(""));
        let location = &reply(&page.log, 12)["result"];
        assert_eq!(location["frameId"], json!(page.tab.id().to_string()));
        assert_eq!(location["backendNodeId"], location["nodeId"]);
        assert!(location["backendNodeId"].as_u64().is_some());

        let sheets: Vec<&Value> = page
            .log
            .iter()
            .filter(|message| {
                message.get("method").and_then(Value::as_str) == Some("CSS.styleSheetAdded")
            })
            .collect();
        let header = &sheets.first().expect("a stylesheet")["params"]["header"];
        assert_eq!(header["isMutable"], json!(true));
        assert_eq!(header["isConstructed"], json!(false));
        assert_eq!(header["frameId"], json!(page.tab.id().to_string()));
        assert!(
            reply(&page.log, 14)["result"]["nodes"]
                .as_array()
                .is_some_and(|nodes| !nodes.is_empty())
        );
        page.close().await;
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Target/#type-TargetInfo — browser-level replies describe the engine and its targets
    #[tokio::test]
    async fn browser_commands_describe_the_target() {
        let mut page = TestPage::open().await;
        page.send_browser(15, "Browser.getVersion", json!({})).await;
        page.send_browser(16, "Target.getTargets", json!({})).await;
        let targets = reply(&page.log, 16)["result"]["targetInfos"]
            .as_array()
            .expect("target infos");
        let target_id = targets
            .iter()
            .find(|target| target["targetId"] == json!(page.tab.id().to_string()))
            .expect("the page target")["targetId"]
            .clone();
        page.send_browser(17, "Target.getTargetInfo", json!({"targetId": target_id}))
            .await;

        assert!(
            reply(&page.log, 15)["result"]["product"]
                .as_str()
                .is_some_and(|product| !product.is_empty())
        );
        assert_eq!(
            reply(&page.log, 17)["result"]["targetInfo"]["targetId"],
            target_id
        );
        page.close().await;
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-navigatedWithinDocument — each same-document navigation names the kind that caused it
    #[tokio::test]
    async fn same_document_navigations_name_their_kind() {
        let mut page = TestPage::open().await;
        page.send(
            18,
            "Runtime.evaluate",
            json!({"expression": "location.hash = '#fragment'"}),
        )
        .await;
        page.collect("the fragment navigation", |message| {
            message.get("method").and_then(Value::as_str) == Some("Page.navigatedWithinDocument")
                && message["params"]["navigationType"] == json!("fragment")
        })
        .await;
        page.send(
            19,
            "Runtime.evaluate",
            json!({"expression": "history.pushState({}, '', '/pushed')"}),
        )
        .await;
        page.collect("the history navigation", |message| {
            message.get("method").and_then(Value::as_str) == Some("Page.navigatedWithinDocument")
                && message["params"]["navigationType"] == json!("historyApi")
        })
        .await;
        page.send(
            20,
            "Runtime.evaluate",
            json!({"expression": "document.open(); document.write('<p>reopened</p>'); document.close()"}),
        )
        .await;
        page.collect("Page.documentOpened", |message| {
            message.get("method").and_then(Value::as_str) == Some("Page.documentOpened")
        })
        .await;
        let opened = event(&page.log, "Page.documentOpened")["params"]["frame"].clone();
        assert_eq!(opened["id"], json!(page.tab.id().to_string()));
        assert_eq!(opened["secureContextType"], json!("SecureLocalhost"));
        assert_eq!(
            opened["crossOriginIsolatedContextType"],
            json!("NotIsolated")
        );
        assert_eq!(opened["gatedAPIFeatures"], json!([]));
        assert_eq!(opened["domainAndRegistry"], json!(""));
        page.close().await;
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#event-requestPaused — an intercepted request reports the priority and referrer policy the Network request defines
    #[tokio::test]
    async fn fetch_interception_reports_the_request_fields() {
        let mut page = TestPage::open().await;
        page.send(18, "Fetch.enable", json!({})).await;
        page.send(
            19,
            "Runtime.evaluate",
            json!({"expression": "(fetch('/pixel.gif'), 0)"}),
        )
        .await;
        page.collect("Fetch.requestPaused", |message| {
            message.get("method").and_then(Value::as_str) == Some("Fetch.requestPaused")
                && message["params"]["request"]["url"]
                    .as_str()
                    .is_some_and(|url| url.ends_with("/pixel.gif"))
        })
        .await;
        let paused = event(&page.log, "Fetch.requestPaused");
        assert_eq!(
            paused["params"]["request"]["initialPriority"],
            json!("Medium")
        );
        assert_eq!(
            paused["params"]["request"]["referrerPolicy"],
            json!("strict-origin-when-cross-origin")
        );
        assert_eq!(
            paused["params"]["frameId"],
            json!(page.tab.id().to_string())
        );
        let request_id = paused["params"]["requestId"].clone();
        page.send(
            20,
            "Fetch.continueRequest",
            json!({"requestId": request_id}),
        )
        .await;
        page.close().await;
    }

    async fn pause_protected_fetch(page: &mut TestPage) -> Value {
        page.send(
            30,
            "Fetch.enable",
            json!({"patterns": [{"urlPattern": "*/protected"}], "handleAuthRequests": true}),
        )
        .await;
        page.send(
            31,
            "Runtime.evaluate",
            json!({
                "expression": "window.outcome = fetch('/protected').then(async (r) => `${r.status} ${await r.text()}`), 0",
            }),
        )
        .await;
        page.collect("Fetch.requestPaused", |message| {
            message.get("method").and_then(Value::as_str) == Some("Fetch.requestPaused")
        })
        .await;
        let request_id = event(&page.log, "Fetch.requestPaused")["params"]["requestId"].clone();
        page.send(
            32,
            "Fetch.continueWithAuth",
            json!({"requestId": request_id, "authChallengeResponse": {"response": "Default"}}),
        )
        .await;
        assert_eq!(
            reply(&page.log, 32)["error"]["message"],
            json!("authChallengeResponse not expected.")
        );
        page.send(
            33,
            "Fetch.continueRequest",
            json!({"requestId": request_id}),
        )
        .await;
        assert_eq!(reply(&page.log, 33)["result"], json!({}));
        page.collect("Fetch.authRequired", |message| {
            message.get("method").and_then(Value::as_str) == Some("Fetch.authRequired")
        })
        .await;
        event(&page.log, "Fetch.authRequired").clone()
    }

    async fn fetch_outcome(page: &mut TestPage, id: u64) -> Value {
        page.send(
            id,
            "Runtime.evaluate",
            json!({"expression": "window.outcome", "awaitPromise": true}),
        )
        .await;
        page.collect("the fetch outcome", |message| {
            message.get("id") == Some(&json!(id))
        })
        .await;
        reply(&page.log, id)["result"]["result"]["value"].clone()
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#event-authRequired
    #[tokio::test]
    async fn fetch_auth_pauses_the_challenge_and_retries_with_credentials() {
        let mut page = TestPage::open().await;
        let paused = pause_protected_fetch(&mut page).await;
        assert_eq!(
            paused["params"]["authChallenge"],
            json!({
                "source": "Server",
                "origin": page.origin,
                "scheme": "Basic",
                "realm": PROTECTED_REALM,
            })
        );
        let request_id = paused["params"]["requestId"].clone();
        page.send(
            34,
            "Fetch.fulfillRequest",
            json!({"requestId": request_id, "responseCode": 200}),
        )
        .await;
        assert_eq!(
            reply(&page.log, 34)["error"]["message"],
            json!("authChallengeResponse required.")
        );
        page.send(
            35,
            "Fetch.continueWithAuth",
            json!({
                "requestId": request_id,
                "authChallengeResponse": {"response": "ProvideCredentials", "username": "user", "password": "pass"},
            }),
        )
        .await;
        assert_eq!(reply(&page.log, 35)["result"], json!({}));
        assert_eq!(fetch_outcome(&mut page, 36).await, json!("200 granted"));
        page.close().await;
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Fetch/#type-AuthChallengeResponse
    #[tokio::test]
    async fn fetch_auth_default_and_cancel_deliver_the_challenge_response() {
        for (id, response) in [(40, "Default"), (50, "CancelAuth")] {
            let mut page = TestPage::open().await;
            let paused = pause_protected_fetch(&mut page).await;
            page.send(
                id,
                "Fetch.continueWithAuth",
                json!({
                    "requestId": paused["params"]["requestId"],
                    "authChallengeResponse": {"response": response},
                }),
            )
            .await;
            assert_eq!(reply(&page.log, id)["result"], json!({}), "{response}");
            assert_eq!(
                fetch_outcome(&mut page, id + 1).await,
                json!("401 granted"),
                "{response}"
            );
            page.close().await;
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/protocol/fetch_handler.cc
    #[tokio::test]
    async fn fetch_enable_refuses_empty_patterns_with_auth_handling() {
        let mut page = TestPage::open().await;
        page.send(
            30,
            "Fetch.enable",
            json!({"patterns": [], "handleAuthRequests": true}),
        )
        .await;
        assert_eq!(
            reply(&page.log, 30)["error"]["message"],
            json!("Can't specify empty patterns with handleAuth set")
        );
        page.close().await;
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-javascriptDialogClosed — Page.enable makes this session the prompt owner, so both dialog events describe the frame the prompt opened in
    #[tokio::test]
    async fn prompts_name_the_frame_they_opened_in() {
        let mut page = TestPage::open().await;
        let tab = page.tab.id();
        page.session.start_prompt_job(PromptEvent::Opened {
            info: ActivePromptInfo {
                tab,
                frame: FrameId::MAIN,
                kind: browser::PromptKind::Alert,
                message: "hello".to_owned(),
                default_value: None,
            },
            handler: PromptBehavior::AcceptAndNotify,
            held: true,
        });
        page.collect("Page.javascriptDialogOpening", |message| {
            message.get("method").and_then(Value::as_str) == Some("Page.javascriptDialogOpening")
        })
        .await;
        let opening = event(&page.log, "Page.javascriptDialogOpening");
        assert_eq!(opening["params"]["message"], json!("hello"));
        assert_eq!(opening["params"]["type"], json!("alert"));
        assert_eq!(opening["params"]["frameId"], json!(tab.to_string()));

        page.session.start_prompt_job(PromptEvent::Closed {
            tab,
            frame: FrameId::MAIN,
            kind: browser::PromptKind::Alert,
            accepted: true,
            user_text: None,
        });
        page.collect("Page.javascriptDialogClosed", |message| {
            message.get("method").and_then(Value::as_str) == Some("Page.javascriptDialogClosed")
        })
        .await;
        let closing = event(&page.log, "Page.javascriptDialogClosed");
        assert_eq!(closing["params"]["frameId"], json!(tab.to_string()));
        assert_eq!(closing["params"]["result"], json!(true));
        page.close().await;
    }
}
