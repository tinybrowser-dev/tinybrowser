use rt::SyncMutex;
use std::collections::HashMap;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use browser::{BrowserHandle, TabHandle, TabId};
use cdp::{Flow, Session, page_targets};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use webdriver::{Connection, Core, Endpoint};

use crate::bindings::exports::tinybrowser::browser::engine::{
    GuestCdpSession, GuestWebdriverCore, WebdriverClassicResult, WebdriverHttpReply,
    WebdriverOutbound,
};
use crate::host_files::HostFiles;
use crate::host_transport::HostTransport;
use crate::runtime;
use crate::snapshot::SessionGuard;

// https://w3c.github.io/webdriver/#nodes — the core answers pending Classic commands, so poll while a host exchange is outstanding.
const PENDING_POLL_MILLIS: u64 = 20;

fn deadline_with_pending(outbound_pending: bool, transport: &HostTransport) -> Option<u64> {
    if outbound_pending {
        return Some(0);
    }
    if transport.has_outstanding() {
        return Some(PENDING_POLL_MILLIS);
    }
    runtime::next_delay()
}

pub(crate) fn cdp_json_version(browser: &BrowserHandle, ws_host: &str) -> String {
    let product = browser.identity().as_identity().product.clone();
    json!({
        "Browser": product,
        "Protocol-Version": "1.3",
        "webSocketDebuggerUrl": format!("ws://{ws_host}/devtools/browser"),
    })
    .to_string()
}

pub(crate) fn cdp_json_list(browser: &BrowserHandle, ws_host: &str) -> String {
    let targets = runtime::drive_sync(page_targets(browser)).unwrap_or_default();
    let list: Vec<Value> = targets
        .into_iter()
        .map(|entry| {
            json!({
                "id": entry.id,
                "type": entry.target_type,
                "url": entry.url,
                // https://chromedevtools.github.io/devtools-protocol/#how-do-i-access-the-browser-target
                "webSocketDebuggerUrl": format!("ws://{ws_host}/devtools/page/{}", entry.id),
            })
        })
        .collect();
    Value::Array(list).to_string()
}

pub(crate) fn cdp_json_protocol() -> String {
    json!({"version": {"major": "1", "minor": "3"}}).to_string()
}

pub(crate) struct CdpSession {
    commands: mpsc::UnboundedSender<String>,
    outbound: Arc<SyncMutex<Vec<String>>>,
    transport: Arc<HostTransport>,
    _task: rt::JoinHandle<()>,
    _guard: SessionGuard,
}

impl CdpSession {
    async fn drive(
        mut session: Session,
        mut commands: mpsc::UnboundedReceiver<String>,
        outbound: Arc<SyncMutex<Vec<String>>>,
    ) {
        enum CdpStep {
            Messages(Vec<String>),
            Command(String),
            Closed,
        }
        loop {
            if session.is_done() {
                break;
            }
            let step = tokio::select! {
                biased;
                messages = session.wait() => CdpStep::Messages(messages),
                message = commands.recv() => match message {
                    Some(text) => CdpStep::Command(text),
                    None => CdpStep::Closed,
                },
            };
            match step {
                CdpStep::Messages(messages) => {
                    outbound.lock().extend(messages);
                }
                CdpStep::Command(text) => {
                    let reply = session.handle(&text).await;
                    outbound.lock().extend(reply.messages);
                    if reply.flow == Flow::CloseBrowser {
                        break;
                    }
                }
                CdpStep::Closed => break,
            }
        }
        session.shutdown().await;
    }
}

impl CdpSession {
    pub(crate) fn new(
        browser: BrowserHandle,
        transport: Arc<HostTransport>,
        files: HostFiles,
        target_tab: Option<u64>,
        guard: SessionGuard,
    ) -> Result<Self, String> {
        let tab: Option<TabHandle> = match target_tab {
            Some(raw) => Some(
                browser
                    .tab(TabId::try_from(raw).map_err(|_| format!("unknown tab {raw}"))?)
                    .map_err(|error| error.to_string())?,
            ),
            None => None,
        };
        let session = Session::new(browser, tab, Arc::new(files));
        let (commands, receiver) = mpsc::unbounded_channel();
        let outbound = Arc::new(SyncMutex::new(Vec::new()));
        let task = rt::spawn(Self::drive(session, receiver, Arc::clone(&outbound)));
        Ok(Self {
            commands,
            outbound,
            transport,
            _task: task,
            _guard: guard,
        })
    }
}

impl GuestCdpSession for CdpSession {
    fn handle_message(&self, text: String) -> Result<(), String> {
        self.commands
            .send(text)
            .map_err(|_| "the CDP session is closed".to_owned())
    }

    fn take_outbound(&self) -> Vec<String> {
        std::mem::take(&mut *self.outbound.lock())
    }

    fn next_deadline(&self) -> Option<u64> {
        deadline_with_pending(!self.outbound.lock().is_empty(), &self.transport)
    }

    fn step(&self) -> Option<u64> {
        runtime::step_all()
    }
}

struct BaseUrlEndpoint {
    base: Option<String>,
}

impl Endpoint for BaseUrlEndpoint {
    fn web_socket_url(&self, session_id: &str) -> Option<String> {
        self.base
            .as_ref()
            .map(|base| format!("{base}/session/{session_id}"))
    }
}

struct WebdriverState {
    connections: HashMap<u64, Connection>,
    next_connection: u64,
    next_request: u64,
}

pub(crate) struct WebdriverCore {
    core: Arc<Core>,
    state: SyncMutex<WebdriverState>,
    outbound: Arc<SyncMutex<Vec<WebdriverOutbound>>>,
    transport: Arc<HostTransport>,
    _guard: SessionGuard,
}

impl WebdriverCore {
    pub(crate) fn new(
        browser: BrowserHandle,
        transport: Arc<HostTransport>,
        files: HostFiles,
        ws_base_url: Option<String>,
        guard: SessionGuard,
    ) -> Self {
        let core = Core::new(
            browser,
            Arc::new(BaseUrlEndpoint { base: ws_base_url }),
            Arc::new(files.clone()),
            Arc::new(files),
        );
        Self {
            core: Arc::new(core),
            state: SyncMutex::new(WebdriverState {
                connections: HashMap::new(),
                next_connection: 1,
                next_request: 1,
            }),
            outbound: Arc::new(SyncMutex::new(Vec::new())),
            transport,
            _guard: guard,
        }
    }

    fn connection_outbound(&self, ran: &mut bool) {
        let waker = Waker::noop();
        let mut context = Context::from_waker(waker);
        let mut state = self.state.lock();
        let mut closed = Vec::new();
        for (id, connection) in &mut state.connections {
            if connection.poll(&mut context) == Poll::Ready(()) {
                closed.push(*id);
            }
            let messages = connection.take_outbound();
            if !messages.is_empty() {
                *ran = true;
                self.outbound.lock().extend(
                    messages
                        .into_iter()
                        .map(|text| WebdriverOutbound::Bidi((*id, text))),
                );
            }
        }
        for id in closed {
            if let Some(connection) = state.connections.remove(&id) {
                rt::spawn(connection.close());
            }
            *ran = true;
            self.outbound.lock().push(WebdriverOutbound::BidiClose(id));
        }
    }
}

impl Drop for WebdriverCore {
    fn drop(&mut self) {
        for connection in std::mem::take(&mut self.state.lock().connections).into_values() {
            rt::spawn(connection.close());
        }
    }
}

impl GuestWebdriverCore for WebdriverCore {
    fn handle_classic(&self, method: String, path: String, body: String) -> WebdriverClassicResult {
        let core = Arc::clone(&self.core);
        let future = async move { core.classic(&method, &path, &body).await };
        let pending = match runtime::settle(future) {
            Ok((status, value)) => {
                return WebdriverClassicResult::Immediate(WebdriverHttpReply {
                    status,
                    body: value.to_string(),
                });
            }
            Err(pending) => pending,
        };
        let id = {
            let mut state = self.state.lock();
            let id = state.next_request;
            state.next_request = state.next_request.saturating_add(1);
            id
        };
        let outbound = Arc::clone(&self.outbound);
        rt::spawn(async move {
            let (status, value) = pending.await;
            outbound
                .lock()
                .push(WebdriverOutbound::Http((id, status, value.to_string())));
        });
        WebdriverClassicResult::Pending(id)
    }

    fn has_session(&self, session_id: String) -> bool {
        runtime::drive_sync(self.core.has_session(&session_id)).unwrap_or(false)
    }

    fn open_bidi(&self, session_id: Option<String>) -> Result<u64, String> {
        let connection = runtime::drive_sync(self.core.connection(session_id))?;
        let mut state = self.state.lock();
        let id = state.next_connection;
        state.next_connection = state.next_connection.saturating_add(1);
        state.connections.insert(id, connection);
        Ok(id)
    }

    fn close_bidi(&self, connection_id: u64) {
        let connection = self.state.lock().connections.remove(&connection_id);
        if let Some(connection) = connection {
            let _ = runtime::drive_sync(connection.close());
        }
    }

    fn handle_bidi(&self, connection_id: u64, text: String) -> Result<(), String> {
        let mut state = self.state.lock();
        let connection = state
            .connections
            .get_mut(&connection_id)
            .ok_or_else(|| "unknown WebDriver BiDi connection".to_owned())?;
        connection.handle(&text);
        Ok(())
    }

    fn take_outbound(&self) -> Vec<WebdriverOutbound> {
        std::mem::take(&mut *self.outbound.lock())
    }

    fn shutdown_requested(&self) -> bool {
        self.core.shutdown_requested()
    }

    fn next_deadline(&self) -> Option<u64> {
        deadline_with_pending(!self.outbound.lock().is_empty(), &self.transport)
    }

    fn step(&self) -> Option<u64> {
        let mut ran = runtime::pump();
        self.connection_outbound(&mut ran);
        if ran { Some(0) } else { runtime::next_delay() }
    }
}
