use std::collections::{HashMap, VecDeque};
use std::io;
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use browser::{BrowserHandle, NavigableUrl, NewTabOptions, TabHandle, TabId, UserContextId};
use futures_util::{SinkExt as _, StreamExt as _};
use http::{Method, StatusCode};
use percent_encoding::percent_decode_str;
use serde_json::{Value, json};
use server::ws::{SocketTasks, WebSocket, WsError, WsMessage};
use server::{Request, Response, Shutdown};
use tungstenite::client::IntoClientRequest;
use tungstenite::protocol::{Message, WebSocket as ClientSocket};

use crate::core::files::BoxFuture;
use crate::core::targets::create_page_target;
use crate::core::{FileReadError, FileReader, Session, SessionOutput, TargetEntry, page_targets};

#[derive(Clone)]
pub struct Router {
    state: AppState,
    sockets: Arc<SocketTasks>,
}

impl Router {
    #[must_use]
    pub fn new(browser: BrowserHandle, bound: SocketAddr, shutdown: Shutdown) -> Self {
        Self {
            state: AppState {
                browser,
                bound,
                stop: shutdown,
            },
            sockets: Arc::new(SocketTasks::new()),
        }
    }

    pub async fn handle(&self, request: Request) -> Response {
        serve_request(request, self.state.clone(), &self.sockets).await
    }

    pub async fn shutdown(&self) {
        self.sockets.shutdown().await;
    }
}

pub async fn serve(listener: &TcpListener, browser: &BrowserHandle) -> io::Result<()> {
    let bound = listener.local_addr()?;
    let shutdown = Shutdown::new();
    let router = Router::new(browser.clone(), bound, shutdown.clone());
    let result = server::serve(
        listener,
        shutdown,
        router.clone(),
        |request, router| async move { router.handle(request).await },
    )
    .await;
    router.shutdown().await;
    result
}

async fn serve_request(request: Request, state: AppState, sockets: &SocketTasks) -> Response {
    let path = request.uri().path().to_owned();
    let route = route_path(&path);
    match route {
        "/json/version" => get_only(&request, json_route(&version_json(&state))),
        "/json" | "/json/list" => get_only(&request, json_route(&list_json(&state).await)),
        "/json/new" => new_target_route(&request, &state).await,
        "/devtools/browser" => upgrade_route(request, state, sockets, None),
        _ => match route.strip_prefix("/devtools/page/") {
            Some(raw) => upgrade_route(request, state, sockets, Some(raw.to_owned())),
            None => status_response(StatusCode::NOT_FOUND, "not found"),
        },
    }
}

fn get_only(request: &Request, response: Response) -> Response {
    if request.method() == Method::GET || request.method() == Method::HEAD {
        return response;
    }
    server::method_not_allowed("GET,HEAD")
}

fn json_route(payload: &Value) -> Response {
    server::json(StatusCode::OK, payload)
}

fn route_path(path: &str) -> &str {
    if path.len() > 1
        && let Some(stripped) = path.strip_suffix('/')
    {
        return stripped;
    }
    path
}

// https://www.rfc-editor.org/rfc/rfc6455#section-4.2.1
fn upgrade_route(
    request: Request,
    state: AppState,
    sockets: &SocketTasks,
    raw: Option<String>,
) -> Response {
    let tab = if let Some(raw) = raw {
        let Ok(id) = raw.parse::<u32>() else {
            return status_response(StatusCode::BAD_REQUEST, "invalid page target");
        };
        let Ok(tab) = state.browser.tab(TabId::new(id)) else {
            return status_response(StatusCode::NOT_FOUND, "unknown page target");
        };
        Some(tab)
    } else {
        None
    };
    let (response, upgraded) = match server::ws::upgrade(request) {
        Ok(pending) => pending.into_parts(),
        Err(response) => return *response,
    };
    sockets.spawn(async move {
        let Some(socket) = server::ws::accept(upgraded).await else {
            return;
        };
        run_socket(socket, state, tab).await;
    });
    response
}

fn status_response(status: StatusCode, message: &'static str) -> Response {
    server::text(status, message)
}

#[derive(Clone)]
struct AppState {
    browser: BrowserHandle,
    bound: SocketAddr,
    stop: Shutdown,
}

fn version_json(state: &AppState) -> Value {
    json!({
        "Browser": state.browser.identity().as_identity().product,
        "Protocol-Version": "1.3",
        "webSocketDebuggerUrl": format!("ws://{}/devtools/browser", state.bound),
    })
}

async fn list_json(state: &AppState) -> Value {
    let mut targets = Vec::new();
    for entry in page_targets(&state.browser).await {
        targets.push(target_json(state.bound, &entry));
    }
    Value::Array(targets)
}

fn target_json(bound: SocketAddr, entry: &TargetEntry) -> Value {
    json!({
        "id": entry.id,
        "type": entry.target_type,
        "title": entry.title,
        "url": entry.url,
        "webSocketDebuggerUrl": format!("ws://{bound}/devtools/page/{}", entry.id),
    })
}

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/devtools_http_handler.cc — OnJsonRequest takes the raw query after `?`, keeps the first `&`-separated component, and percent-decodes it without key=value parsing
fn new_target_url(request: &Request) -> String {
    let escaped = request
        .uri()
        .query()
        .and_then(|query| query.split('&').find(|component| !component.is_empty()))
        .unwrap_or("");
    percent_decode_str(escaped).decode_utf8_lossy().into_owned()
}

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/devtools_http_handler.cc — OnJsonRequest rejects every verb but PUT and opens about:blank for a URL that does not parse
async fn new_target_route(request: &Request, state: &AppState) -> Response {
    if request.method() != Method::PUT {
        return json_message(
            StatusCode::METHOD_NOT_ALLOWED,
            &format!(
                "Using unsafe HTTP verb {} to invoke /json/new. This action supports only PUT verb.",
                request.method().as_str()
            ),
        );
    }
    let decoded = new_target_url(request);
    let url = NavigableUrl::parse(&decoded)
        .map_or_else(|| "about:blank".to_owned(), |parsed| parsed.to_string());
    let options = NewTabOptions::in_current_window(UserContextId::default_context());
    match create_page_target(&state.browser, options, &url).await {
        Ok(tab) => json_route(&target_json(
            state.bound,
            &TargetEntry {
                id: tab.id().to_string(),
                target_type: "page",
                url,
                title: String::new(),
            },
        )),
        Err(_) => json_message(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not create new page",
        ),
    }
}

fn json_message(status: StatusCode, message: &str) -> Response {
    server::bytes(
        status,
        "application/json; charset=utf-8",
        message.as_bytes().to_vec(),
    )
}

#[derive(Debug, PartialEq)]
pub enum ClientEvent {
    Event(Value),
    Idle,
    Closed,
}

pub struct Client {
    socket: ClientSocket<TcpStream>,
    next_id: i64,
    events: VecDeque<Value>,
    replies: HashMap<i64, Value>,
}

impl Client {
    pub fn connect(addr: SocketAddr) -> io::Result<Self> {
        connect_ws(addr, "/devtools/browser")
    }

    pub fn connect_path(addr: SocketAddr, path: &str) -> io::Result<Self> {
        connect_ws(addr, path)
    }

    pub fn call(
        &mut self,
        method: &str,
        params: &Value,
        session_id: Option<&str>,
    ) -> io::Result<Value> {
        let id = self.send(method, params, session_id)?;
        self.read_reply(id)
    }

    // https://chromedevtools.github.io/devtools-protocol/ — the returned id names the reply for `read_reply`; replies of different targets come in any order.
    pub fn send(
        &mut self,
        method: &str,
        params: &Value,
        session_id: Option<&str>,
    ) -> io::Result<i64> {
        self.next_id += 1;
        let id = self.next_id;
        let message = cdp_protocol::CommandMessage {
            id: Value::from(id),
            method: method.to_owned(),
            params: Some(params),
            session_id: session_id.map(str::to_owned),
        };
        let text =
            serde_json::to_string(&cdp_protocol::ToValue::to_value(&message)).map_err(json_io)?;
        self.socket
            .send(Message::Text(text.into()))
            .map_err(ws_io)?;
        Ok(id)
    }

    pub fn read_reply(&mut self, id: i64) -> io::Result<Value> {
        loop {
            if let Some(reply) = self.replies.remove(&id) {
                if let Some(error) = reply.get("error") {
                    return Err(io::Error::other(error.to_string()));
                }
                return Ok(reply.get("result").cloned().unwrap_or(Value::Null));
            }
            let incoming = self.socket.read().map_err(ws_io)?;
            let Message::Text(text) = incoming else {
                continue;
            };
            let message: Value = serde_json::from_str(&text).map_err(json_io)?;
            if let Some(event) = self.keep_reply(message) {
                self.events.push_back(event);
            }
        }
    }

    fn keep_reply(&mut self, message: Value) -> Option<Value> {
        match message.get("id").and_then(Value::as_i64) {
            Some(id) => {
                self.replies.insert(id, message);
                None
            }
            None => Some(message),
        }
    }

    pub fn read_event(&mut self, timeout: Duration) -> io::Result<ClientEvent> {
        if let Some(event) = self.events.pop_front() {
            return Ok(ClientEvent::Event(event));
        }
        self.socket.get_mut().set_read_timeout(Some(timeout))?;
        let result = loop {
            match self.socket.read() {
                Ok(Message::Text(text)) => {
                    let parsed: Value = match serde_json::from_str(&text).map_err(json_io) {
                        Ok(parsed) => parsed,
                        Err(error) => break Err(error),
                    };
                    if let Some(event) = self.keep_reply(parsed) {
                        break Ok(ClientEvent::Event(event));
                    }
                }
                Ok(Message::Ping(payload)) => {
                    if let Err(error) = self.socket.send(Message::Pong(payload)).map_err(ws_io) {
                        break Err(error);
                    }
                }
                Ok(Message::Close(_))
                | Err(
                    tungstenite::Error::ConnectionClosed
                    | tungstenite::Error::Protocol(
                        tungstenite::error::ProtocolError::ResetWithoutClosingHandshake,
                    ),
                ) => break Ok(ClientEvent::Closed),
                Err(tungstenite::Error::Io(error))
                    if matches!(
                        error.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                    ) =>
                {
                    break Ok(ClientEvent::Idle);
                }
                Err(error) => break Err(ws_io(error)),
                Ok(_) => {}
            }
        };
        let reset = self
            .socket
            .get_mut()
            .set_read_timeout(Some(Duration::from_secs(30)));
        match result {
            Err(error) => Err(error),
            Ok(event) => {
                reset?;
                Ok(event)
            }
        }
    }
}

fn connect_ws(addr: SocketAddr, path: &str) -> io::Result<Client> {
    let stream = TcpStream::connect(addr)?;
    stream.set_read_timeout(Some(Duration::from_secs(30)))?;
    stream.set_write_timeout(Some(Duration::from_secs(30)))?;
    let url = format!("ws://{addr}{path}");
    let request = url
        .as_str()
        .into_client_request()
        .map_err(|error| io::Error::other(error.to_string()))?;
    let (socket, _response) = tungstenite::client::client(request, stream)
        .map_err(|error| io::Error::other(error.to_string()))?;
    Ok(Client {
        socket,
        next_id: 0,
        events: VecDeque::new(),
        replies: HashMap::new(),
    })
}

enum Wake {
    Stop,
    Session(Option<SessionOutput>),
    Socket(Option<Result<WsMessage, WsError>>),
}

async fn run_socket(mut socket: WebSocket, state: AppState, tab: Option<TabHandle>) {
    let mut session = Session::new(state.browser.clone(), tab, Arc::new(HostFiles));
    loop {
        let wake = tokio::select! {
            biased;
            () = state.stop.wait() => Wake::Stop,
            output = session.next() => Wake::Session(output),
            incoming = socket.next() => Wake::Socket(incoming),
        };
        match wake {
            Wake::Stop
            | Wake::Session(None)
            | Wake::Socket(None | Some(Ok(WsMessage::Close(_)) | Err(_))) => break,
            Wake::Session(Some(SessionOutput::Message(message))) => {
                if socket.send(WsMessage::text(message)).await.is_err() {
                    break;
                }
            }
            Wake::Session(Some(SessionOutput::CloseBrowser)) => {
                state.stop.request();
                break;
            }
            Wake::Socket(Some(Ok(WsMessage::Text(text)))) => session.send(text.as_str()),
            Wake::Socket(Some(Ok(WsMessage::Ping(payload)))) => {
                let _result = socket.send(WsMessage::Pong(payload)).await;
            }
            Wake::Socket(Some(Ok(_))) => {}
        }
    }
    let _result = socket.send(WsMessage::Close(None)).await;
}

struct HostFiles;

impl FileReader for HostFiles {
    fn read_files(
        &self,
        raw_paths: Vec<String>,
    ) -> BoxFuture<'_, Result<Vec<Value>, FileReadError>> {
        Box::pin(async move {
            tokio::task::spawn_blocking(move || -> Result<Vec<Value>, String> {
                const MAX_UPLOAD_BYTES: u64 = 64 * 1024 * 1024;
                use std::io::Read as _;
                let mut out = Vec::with_capacity(raw_paths.len());
                for raw in raw_paths {
                    let metadata =
                        std::fs::metadata(&raw).map_err(|_| format!("file not found: {raw}"))?;
                    if !metadata.is_file() {
                        return Err(format!("path is not a file: {raw}"));
                    }
                    let file = std::fs::File::open(&raw)
                        .map_err(|_| format!("file cannot be read: {raw}"))?;
                    let mut bytes = Vec::new();
                    file.take(MAX_UPLOAD_BYTES + 1)
                        .read_to_end(&mut bytes)
                        .map_err(|_| format!("file cannot be read: {raw}"))?;
                    if bytes.len() as u64 > MAX_UPLOAD_BYTES {
                        return Err(format!("file exceeds maximum upload size: {raw}"));
                    }
                    let name = std::path::Path::new(&raw)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(&raw)
                        .to_owned();
                    let last_modified = metadata
                        .modified()
                        .ok()
                        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                        .map_or(0, |duration| {
                            u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
                        });
                    out.push(json!({
                        "name": name,
                        "data": BASE64_STANDARD.encode(&bytes),
                        "type": "",
                        "lastModified": last_modified,
                    }));
                }
                Ok(out)
            })
            .await
            .map_err(|error| FileReadError::Failed(format!("upload reader failed: {error}")))?
            .map_err(FileReadError::Invalid)
        })
    }

    fn read_unpacked_extension(
        &self,
        path: String,
    ) -> BoxFuture<'_, Result<browser::ExtensionInstallSource, FileReadError>> {
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                browser::read_unpacked_extension(std::path::Path::new(&path))
            })
            .await
            .map_err(|error| FileReadError::Failed(format!("extension reader failed: {error}")))?
            .map_err(|error| FileReadError::Invalid(error.to_string()))
        })
    }
}

fn ws_io(err: tungstenite::Error) -> io::Error {
    io::Error::other(err)
}

fn json_io(err: serde_json::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, err)
}
