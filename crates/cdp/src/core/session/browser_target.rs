use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use browser::{BrowserLifecycleEvent, DownloadEvent, TabHandle, TabId};
use cdp_protocol as protocol;
use serde_json::Value;
use tokio::sync::{broadcast, mpsc, oneshot};

use super::page_session::{PageInput, PageSession};
use super::{Connection, Route, SessionOutput, SessionRoutes, cdp_context_id};
use crate::core::dispatch::{
    DispatchError, Request, Target, byte_count, cdp_frame_id, push_event, target_info,
};

pub(super) struct BrowserCommand {
    pub(super) request: Request,
    pub(super) command: Box<protocol::Command>,
    pub(super) target: Target,
}

pub(super) enum BrowserReply {
    Immediate(Value),
    BrowserClosed(Value),
}

struct AttachedPage {
    tab: TabId,
    ended: oneshot::Receiver<()>,
}

// https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-setAutoAttach
// https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-setDiscoverTargets — the session that asked hears the events; `None` inside is the connection's own target.
type Listener = Option<Option<String>>;

// https://chromedevtools.github.io/devtools-protocol/tot/Target/ — the target every connection has. It attaches and ends page sessions, and never waits for a page to answer.
pub(super) struct BrowserTarget {
    pub(super) connection: Arc<Connection>,
    routes: SessionRoutes,
    output: mpsc::Sender<SessionOutput>,
    pages: HashMap<Option<String>, AttachedPage>,
    next_session_id: u64,
    lifecycle: broadcast::Receiver<BrowserLifecycleEvent>,
    downloads: Option<broadcast::Receiver<DownloadEvent>>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-setDownloadBehavior — the sessions that passed eventsEnabled.
    download_sessions: HashSet<Option<String>>,
    pub(super) auto_attach: Listener,
    auto_attached_tabs: HashSet<TabId>,
    pub(super) discover_targets: Listener,
    own_tab: Option<TabId>,
    messages: Vec<Value>,
}

enum Wake {
    Lifecycle(Result<BrowserLifecycleEvent, broadcast::error::RecvError>),
    Download(Result<DownloadEvent, broadcast::error::RecvError>),
    Command(Option<BrowserCommand>),
}

enum Flow {
    Continue,
    End,
}

impl BrowserTarget {
    pub(super) fn new(
        connection: Arc<Connection>,
        routes: SessionRoutes,
        output: mpsc::Sender<SessionOutput>,
    ) -> Self {
        Self {
            lifecycle: connection.browser.subscribe(),
            connection,
            routes,
            output,
            pages: HashMap::new(),
            next_session_id: 1,
            downloads: None,
            download_sessions: HashSet::new(),
            auto_attach: None,
            auto_attached_tabs: HashSet::new(),
            discover_targets: None,
            own_tab: None,
            messages: Vec::new(),
        }
    }

    pub(super) async fn run(mut self, commands: mpsc::UnboundedReceiver<BrowserCommand>) {
        self.serve(commands).await;
        self.routes.lock().clear();
    }

    async fn serve(&mut self, mut commands: mpsc::UnboundedReceiver<BrowserCommand>) {
        loop {
            self.send_messages().await;
            let wake = tokio::select! {
                biased;
                event = self.lifecycle.recv() => Wake::Lifecycle(event),
                event = recv_optional(&mut self.downloads) => Wake::Download(event),
                command = commands.recv() => Wake::Command(command),
            };
            let flow = match wake {
                Wake::Lifecycle(event) => self.handle_lifecycle(event).await,
                Wake::Download(event) => {
                    self.handle_download(event);
                    Flow::Continue
                }
                Wake::Command(Some(command)) => self.handle_command(command).await,
                Wake::Command(None) => Flow::End,
            };
            if matches!(flow, Flow::End) {
                break;
            }
        }
        for session in self.page_sessions() {
            self.end_session(session.as_deref()).await;
        }
        self.send_messages().await;
    }

    async fn send_messages(&mut self) {
        for message in std::mem::take(&mut self.messages) {
            let _ = self
                .output
                .send(SessionOutput::Message(message.to_string()))
                .await;
        }
    }

    async fn handle_command(&mut self, command: BrowserCommand) -> Flow {
        let BrowserCommand {
            request,
            command,
            target,
        } = command;
        let outcome = match self.execute(*command, &target, &request).await {
            Ok(BrowserReply::Immediate(result)) => Ok(result),
            Ok(BrowserReply::BrowserClosed(result)) => {
                self.messages.push(request.reply(Ok(result)));
                self.send_messages().await;
                let _ = self.output.send(SessionOutput::CloseBrowser).await;
                return Flow::End;
            }
            Err(error) => Err(error),
        };
        let flow = self.drain_ready_events().await;
        self.messages.push(request.reply(outcome));
        flow
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Target/#event-targetCreated — the events a command caused leave before its reply.
    async fn drain_ready_events(&mut self) -> Flow {
        loop {
            let event = match self.lifecycle.try_recv() {
                Ok(event) => Ok(event),
                Err(broadcast::error::TryRecvError::Lagged(skipped)) => {
                    Err(broadcast::error::RecvError::Lagged(skipped))
                }
                Err(broadcast::error::TryRecvError::Closed) => {
                    Err(broadcast::error::RecvError::Closed)
                }
                Err(broadcast::error::TryRecvError::Empty) => break,
            };
            if let Flow::End = self.handle_lifecycle(event).await {
                return Flow::End;
            }
        }
        while let Some(Ok(event)) = self.downloads.as_mut().map(broadcast::Receiver::try_recv) {
            self.push_download_event(&event);
        }
        Flow::Continue
    }

    async fn handle_lifecycle(
        &mut self,
        event: Result<BrowserLifecycleEvent, broadcast::error::RecvError>,
    ) -> Flow {
        match event {
            Ok(BrowserLifecycleEvent::TabCreated { tab, .. }) => self.tab_created(tab),
            Ok(BrowserLifecycleEvent::RendererCrashed { tab }) => {
                self.send_to_sessions_of(tab, || PageInput::Crashed);
                // https://chromedevtools.github.io/devtools-protocol/tot/Target/#event-targetCrashed — only discovery listeners hear it, like Target.targetDestroyed.
                if let Some(listener) = &self.discover_targets {
                    push_target_crashed(&mut self.messages, tab, listener.as_deref());
                }
            }
            Ok(BrowserLifecycleEvent::RendererReloadedAfterCrash { tab }) => {
                self.send_to_sessions_of(tab, || PageInput::ReloadedAfterCrash);
            }
            Ok(BrowserLifecycleEvent::TabClosed { tab, .. }) => return self.tab_closed(tab).await,
            Err(broadcast::error::RecvError::Lagged(skipped)) => {
                logging::warn!(
                    target: "cdp",
                    "lifecycle broadcast lagged by {skipped} events; resyncing targets"
                );
                return self.resync_tabs().await;
            }
            Err(broadcast::error::RecvError::Closed) => return Flow::End,
        }
        Flow::Continue
    }

    fn handle_download(&mut self, event: Result<DownloadEvent, broadcast::error::RecvError>) {
        match event {
            Ok(event) => self.push_download_event(&event),
            Err(broadcast::error::RecvError::Lagged(skipped)) => {
                logging::warn!(target: "cdp", "download broadcast lagged by {skipped} events");
            }
            Err(broadcast::error::RecvError::Closed) => self.downloads = None,
        }
    }

    fn tab_created(&mut self, tab: TabId) {
        if let Some(listener) = self.discover_targets.clone() {
            let target_info = self.target_info(tab);
            self.push_event(
                listener.as_deref(),
                &protocol::target::TargetCreatedEvent { target_info },
            );
        }
        if let Some(listener) = self.auto_attach.clone() {
            self.auto_attach_tab(tab, listener.as_deref());
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-setAutoAttach
    pub(super) fn auto_attach_tab(&mut self, tab: TabId, listener: Option<&str>) {
        if self.auto_attached_tabs.contains(&tab) {
            return;
        }
        let Ok(handle) = self.connection.browser.tab(tab) else {
            return;
        };
        self.auto_attached_tabs.insert(tab);
        let mut target_info = self.target_info(tab);
        target_info.attached = true;
        let session_id = self.mint_session_id();
        self.attach_page(Some(session_id.clone()), handle);
        self.push_event(
            listener,
            &protocol::target::AttachedToTargetEvent {
                session_id: protocol::target::SessionId(session_id),
                target_info,
                waiting_for_debugger: false,
            },
        );
    }

    async fn tab_closed(&mut self, tab: TabId) -> Flow {
        self.close_sessions_of(tab).await;
        if let Some(listener) = self.discover_targets.clone() {
            self.push_event(
                listener.as_deref(),
                &protocol::target::TargetDestroyedEvent {
                    target_id: protocol::target::TargetId(tab.to_string()),
                },
            );
        }
        // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/devtools_http_handler.cc — AgentHostClosed closes the connection whose own page is gone.
        if self.own_tab == Some(tab) {
            Flow::End
        } else {
            Flow::Continue
        }
    }

    async fn resync_tabs(&mut self) -> Flow {
        let Ok(live) = self.connection.browser.all_tabs() else {
            return Flow::Continue;
        };
        let gone: HashSet<TabId> = self
            .pages
            .values()
            .map(|page| page.tab)
            .filter(|tab| !live.contains(tab))
            .collect();
        for tab in gone {
            if let Flow::End = self.tab_closed(tab).await {
                return Flow::End;
            }
        }
        if let Some(listener) = self.auto_attach.clone() {
            for tab in live {
                self.auto_attach_tab(tab, listener.as_deref());
            }
        }
        Flow::Continue
    }

    pub(super) fn target_info(&self, tab: TabId) -> protocol::target::TargetInfo {
        let context_id = self.connection.browser.tab(tab).map_or_else(
            |_| super::DEFAULT_BROWSER_CONTEXT_ID.to_owned(),
            |tab| cdp_context_id(tab.user_context()),
        );
        target_info(&self.connection.browser, tab, &context_id)
    }

    pub(super) fn mint_session_id(&mut self) -> String {
        let session_id = format!("s{}", self.next_session_id);
        self.next_session_id = self.next_session_id.saturating_add(1);
        session_id
    }

    pub(super) fn attach_browser(&self, session: Option<String>) {
        self.routes.lock().insert(session, Route::Browser);
    }

    pub(super) fn attach_own_page(&mut self, tab: TabHandle) {
        self.own_tab = Some(tab.id());
        self.attach_page(None, tab);
    }

    pub(super) fn attach_page(&mut self, session: Option<String>, tab: TabHandle) {
        let (inputs, receiver) = mpsc::unbounded_channel();
        let page = PageSession::new(Arc::clone(&self.connection), session.clone(), tab.clone());
        let (ended_sender, ended) = oneshot::channel();
        rt::spawn(page.run(receiver, self.output.clone(), ended_sender));
        self.pages.insert(
            session.clone(),
            AttachedPage {
                tab: tab.id(),
                ended,
            },
        );
        self.routes
            .lock()
            .insert(session, Route::Page { tab, inputs });
    }

    fn sessions_of(&self, tab: TabId) -> Vec<Option<String>> {
        self.pages
            .iter()
            .filter(|(_, page)| page.tab == tab)
            .map(|(session, _)| session.clone())
            .collect()
    }

    fn send_to_sessions_of(&self, tab: TabId, input: impl Fn() -> PageInput) {
        let routes = self.routes.lock();
        for session in self.sessions_of(tab) {
            if let Some(Route::Page { inputs, .. }) = routes.get(&session) {
                let _ = inputs.send(input());
            }
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-detachFromTarget — the page session sends nothing after this returns.
    pub(super) async fn end_session(&mut self, session: Option<&str>) {
        let key = session.map(str::to_owned);
        self.routes.lock().remove(&key);
        if let Some(page) = self.pages.remove(&key) {
            let _ = page.ended.await;
        }
        self.set_download_events(session, false);
    }

    async fn close_session(&mut self, session: Option<&str>) {
        if let Some(Route::Page { inputs, .. }) =
            self.routes.lock().get(&session.map(str::to_owned))
        {
            let _ = inputs.send(PageInput::TargetClosed);
        }
        self.end_session(session).await;
    }

    fn page_sessions(&self) -> Vec<Option<String>> {
        self.pages.keys().cloned().collect()
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Target/#event-detachedFromTarget
    async fn close_sessions_of(&mut self, tab: TabId) {
        self.auto_attached_tabs.remove(&tab);
        for session in self.sessions_of(tab) {
            self.close_session(session.as_deref()).await;
            if let Some(listener) = self.auto_attach.clone()
                && let Some(session_id) = session
            {
                self.push_event(
                    listener.as_deref(),
                    &protocol::target::DetachedFromTargetEvent {
                        session_id: protocol::target::SessionId(session_id),
                        target_id: Some(protocol::target::TargetId(tab.to_string())),
                    },
                );
            }
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-closeTarget — a page session answers its commands before its page goes away, so a busy page fails them at once.
    pub(super) async fn close_tab(&mut self, tab: TabId) -> Result<(), DispatchError> {
        self.close_sessions_of(tab).await;
        self.connection
            .browser
            .close_tab(tab)
            .await
            .map_err(|error| DispatchError::Failed(error.to_string()))
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-close
    pub(super) async fn close_browser(&mut self) -> Result<(), DispatchError> {
        for session in self.page_sessions() {
            self.close_session(session.as_deref()).await;
        }
        self.connection
            .browser
            .close()
            .await
            .map_err(|error| DispatchError::Failed(error.to_string()))
    }

    pub(super) fn push_event<E: protocol::Event>(&mut self, session: Option<&str>, event: &E) {
        push_event(&mut self.messages, session, event);
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-setDownloadBehavior
    pub(super) fn set_download_events(&mut self, session: Option<&str>, enabled: bool) {
        let session = session.map(str::to_owned);
        if enabled {
            self.download_sessions.insert(session);
            if self.downloads.is_none() {
                self.downloads = Some(self.connection.browser.subscribe_downloads());
            }
        } else {
            self.download_sessions.remove(&session);
            if self.download_sessions.is_empty() {
                self.downloads = None;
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
            push_event(&mut self.messages, session.as_deref(), event);
        }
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
