use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::task::{Context, Poll, Waker};

use browser::{BrowserHandle, TabHandle, TabId};
use cdp::{FileReadError, FileReader, Flow, Session, page_targets};
use serde_json::{Value, json};
use tokio::sync::mpsc;
use webdriver::{
    Connection, Core, Endpoint, ExtensionSourceError, ExtensionSourceFuture, ExtensionSources,
    UploadFuture, Uploads,
};

use crate::bindings::exports::tinybrowser::browser::engine::{
    GuestCdpSession, GuestWebdriverCore, WebdriverClassicResult, WebdriverHttpReply,
    WebdriverOutbound,
};
use crate::host_transport::HostTransport;
use crate::runtime;

// https://w3c.github.io/webdriver/#nodes — the core answers pending Classic commands, so poll while a host exchange is outstanding.
const PENDING_POLL_MILLIS: u64 = 20;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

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
                "id": entry.id.to_string(),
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

struct HostFiles;

impl FileReader for HostFiles {
    fn read_files(
        &self,
        _paths: Vec<String>,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<Value>, FileReadError>> + Send + '_>> {
        Box::pin(async {
            Err(FileReadError::Failed(
                "the wasm host cannot read files".to_owned(),
            ))
        })
    }

    fn read_unpacked_extension(
        &self,
        _path: String,
    ) -> Pin<
        Box<
            dyn Future<Output = Result<browser::ExtensionInstallSource, FileReadError>> + Send + '_,
        >,
    > {
        Box::pin(async {
            Err(FileReadError::Failed(
                "the wasm host cannot read a directory".to_owned(),
            ))
        })
    }
}

pub(crate) struct CdpSession {
    commands: mpsc::UnboundedSender<String>,
    outbound: Arc<Mutex<Vec<String>>>,
    transport: Arc<HostTransport>,
    task: rt::JoinHandle<()>,
}

impl CdpSession {
    async fn drive(
        mut session: Session,
        mut commands: mpsc::UnboundedReceiver<String>,
        outbound: Arc<Mutex<Vec<String>>>,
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
                    lock(&outbound).extend(messages);
                }
                CdpStep::Command(text) => {
                    let reply = session.handle(&text).await;
                    lock(&outbound).extend(reply.messages);
                    if reply.flow == Flow::CloseBrowser {
                        break;
                    }
                }
                CdpStep::Closed => break,
            }
        }
    }
}

impl Drop for CdpSession {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl CdpSession {
    pub(crate) fn new(
        browser: BrowserHandle,
        transport: Arc<HostTransport>,
        target_tab: Option<u64>,
    ) -> Result<Self, String> {
        let tab: Option<TabHandle> = match target_tab {
            Some(raw) => Some(
                browser
                    .tab(TabId::new(raw))
                    .map_err(|error| error.to_string())?,
            ),
            None => None,
        };
        let session = Session::new(browser, tab, Arc::new(HostFiles));
        let (commands, receiver) = mpsc::unbounded_channel();
        let outbound = Arc::new(Mutex::new(Vec::new()));
        let task = rt::spawn(Self::drive(session, receiver, Arc::clone(&outbound)));
        Ok(Self {
            commands,
            outbound,
            transport,
            task,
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
        std::mem::take(&mut *lock(&self.outbound))
    }

    fn next_deadline(&self) -> Option<u64> {
        deadline_with_pending(!lock(&self.outbound).is_empty(), &self.transport)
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

struct HostUploads;

impl Uploads for HostUploads {
    fn read(&self, _paths: Vec<String>) -> UploadFuture {
        Box::pin(async { Err("the wasm host cannot read files".to_owned()) })
    }
}

struct HostExtensions;

impl ExtensionSources for HostExtensions {
    fn read_directory(&self, _path: String) -> ExtensionSourceFuture {
        Box::pin(async {
            Err(ExtensionSourceError::Unsupported(
                "webExtension.install extensionData type \"path\" needs a filesystem, which the wasm surface does not have; send type \"base64\" instead".to_owned(),
            ))
        })
    }

    fn read_archive(&self, _path: String) -> ExtensionSourceFuture {
        Box::pin(async {
            Err(ExtensionSourceError::Unsupported(
                "webExtension.install extensionData type \"archivePath\" needs a filesystem, which the wasm surface does not have; send type \"base64\" instead".to_owned(),
            ))
        })
    }

    fn read_web_store(&self, _id: String) -> ExtensionSourceFuture {
        Box::pin(async {
            Err(ExtensionSourceError::Unsupported(
                "webExtension.install extensionData type \"webStore\" is not supported by the wasm surface; send type \"base64\" instead".to_owned(),
            ))
        })
    }
}

struct WebdriverState {
    connections: HashMap<u64, Connection>,
    next_connection: u64,
    next_request: u64,
}

pub(crate) struct WebdriverCore {
    core: Arc<Core>,
    state: Mutex<WebdriverState>,
    outbound: Arc<Mutex<Vec<WebdriverOutbound>>>,
    transport: Arc<HostTransport>,
}

impl WebdriverCore {
    pub(crate) fn new(
        browser: BrowserHandle,
        transport: Arc<HostTransport>,
        ws_base_url: Option<String>,
    ) -> Self {
        let core = Core::new(
            browser,
            Arc::new(BaseUrlEndpoint { base: ws_base_url }),
            Arc::new(HostUploads),
            Arc::new(HostExtensions),
        );
        Self {
            core: Arc::new(core),
            state: Mutex::new(WebdriverState {
                connections: HashMap::new(),
                next_connection: 1,
                next_request: 1,
            }),
            outbound: Arc::new(Mutex::new(Vec::new())),
            transport,
        }
    }

    fn connection_outbound(&self, ran: &mut bool) {
        let waker = Waker::noop();
        let mut context = Context::from_waker(waker);
        let mut state = lock(&self.state);
        let mut closed = Vec::new();
        for (id, connection) in &mut state.connections {
            if connection.poll(&mut context) == Poll::Ready(()) {
                closed.push(*id);
            }
            let messages = connection.take_outbound();
            if !messages.is_empty() {
                *ran = true;
                lock(&self.outbound).extend(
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
            lock(&self.outbound).push(WebdriverOutbound::BidiClose(id));
        }
    }
}

impl Drop for WebdriverCore {
    fn drop(&mut self) {
        for connection in std::mem::take(&mut lock(&self.state).connections).into_values() {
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
            let mut state = lock(&self.state);
            let id = state.next_request;
            state.next_request = state.next_request.saturating_add(1);
            id
        };
        let outbound = Arc::clone(&self.outbound);
        rt::spawn(async move {
            let (status, value) = pending.await;
            lock(&outbound).push(WebdriverOutbound::Http((id, status, value.to_string())));
        });
        WebdriverClassicResult::Pending(id)
    }

    fn has_session(&self, session_id: String) -> bool {
        runtime::drive_sync(self.core.has_session(&session_id)).unwrap_or(false)
    }

    fn open_bidi(&self, session_id: Option<String>) -> Result<u64, String> {
        let connection = runtime::drive_sync(self.core.connection(session_id))?;
        let mut state = lock(&self.state);
        let id = state.next_connection;
        state.next_connection = state.next_connection.saturating_add(1);
        state.connections.insert(id, connection);
        Ok(id)
    }

    fn close_bidi(&self, connection_id: u64) {
        let connection = lock(&self.state).connections.remove(&connection_id);
        if let Some(connection) = connection {
            let _ = runtime::drive_sync(connection.close());
        }
    }

    fn handle_bidi(&self, connection_id: u64, text: String) -> Result<(), String> {
        let mut state = lock(&self.state);
        let connection = state
            .connections
            .get_mut(&connection_id)
            .ok_or_else(|| "unknown WebDriver BiDi connection".to_owned())?;
        connection.handle(&text);
        Ok(())
    }

    fn take_outbound(&self) -> Vec<WebdriverOutbound> {
        std::mem::take(&mut *lock(&self.outbound))
    }

    fn shutdown_requested(&self) -> bool {
        self.core.shutdown_requested()
    }

    fn next_deadline(&self) -> Option<u64> {
        deadline_with_pending(!lock(&self.outbound).is_empty(), &self.transport)
    }

    fn step(&self) -> Option<u64> {
        let mut ran = runtime::pump();
        self.connection_outbound(&mut ran);
        if ran { Some(0) } else { runtime::next_delay() }
    }
}
