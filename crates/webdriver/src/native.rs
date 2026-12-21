// https://w3c.github.io/webdriver/#protocol
// https://w3c.github.io/webdriver-bidi/#transport

use std::future::Future;
use std::io::{self, Read as _};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use browser::BrowserHandle;
use futures_util::{SinkExt as _, StreamExt as _};
use http::{HeaderValue, Method, StatusCode, header};
use serde_json::{Value, json};
use server::ws::{SocketTasks, WebSocket, WsMessage};
use server::{Request, Response, Shutdown};
use tungstenite::client::IntoClientRequest as _;

use crate::core::{
    Core, Endpoint, ExtensionSourceError, ExtensionSourceFuture, ExtensionSources, UploadFuture,
    Uploads,
};

const MAX_BODY_BYTES: usize = 2 * 1024 * 1024;
const MAX_UPLOAD_FILE_BYTES: u64 = 64 * 1024 * 1024;

struct NativeEndpoint {
    bound: Option<SocketAddr>,
}

impl Endpoint for NativeEndpoint {
    fn web_socket_url(&self, session_id: &str) -> Option<String> {
        self.bound
            .map(|addr| format!("ws://{addr}/session/{session_id}"))
    }
}

struct NativeUploads;

impl Uploads for NativeUploads {
    fn read(&self, paths: Vec<String>) -> UploadFuture {
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                let mut files = Vec::with_capacity(paths.len());
                for path in paths {
                    let metadata = std::fs::metadata(&path)
                        .map_err(|_| "file path does not exist".to_owned())?;
                    if !metadata.is_file() {
                        return Err("file path is not a file".to_owned());
                    }
                    let file = std::fs::File::open(&path)
                        .map_err(|_| "file path cannot be read".to_owned())?;
                    let mut bytes = Vec::new();
                    file.take(MAX_UPLOAD_FILE_BYTES + 1)
                        .read_to_end(&mut bytes)
                        .map_err(|_| "file path cannot be read".to_owned())?;
                    if bytes.len() as u64 > MAX_UPLOAD_FILE_BYTES {
                        return Err("file exceeds maximum upload size".to_owned());
                    }
                    let name = Path::new(&path)
                        .file_name()
                        .map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned());
                    let last_modified = metadata
                        .modified()
                        .ok()
                        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
                        .map_or(0, |duration| {
                            u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
                        });
                    files.push(json!({
                        "name": name,
                        "path": path,
                        "data": BASE64_STANDARD.encode(&bytes),
                        "type": "",
                        "lastModified": last_modified,
                    }));
                }
                Ok(files)
            })
            .await
            .map_err(|err| format!("upload reader failed: {err}"))?
        })
    }
}

struct NativeExtensions;

impl ExtensionSources for NativeExtensions {
    fn read_directory(&self, path: String) -> ExtensionSourceFuture {
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                let directory = std::path::Path::new(&path);
                if !directory.exists() {
                    return Err(ExtensionSourceError::Missing(format!(
                        "extension path {path:?} does not exist"
                    )));
                }
                browser::read_unpacked_extension(directory)
                    .map_err(|error| ExtensionSourceError::Failed(error.to_string()))
            })
            .await
            .map_err(|error| {
                ExtensionSourceError::Failed(format!("extension reader failed: {error}"))
            })?
        })
    }

    fn read_archive(&self, path: String) -> ExtensionSourceFuture {
        Box::pin(async move {
            tokio::task::spawn_blocking(move || {
                let bytes = std::fs::read(&path).map_err(|error| {
                    if error.kind() == std::io::ErrorKind::NotFound {
                        ExtensionSourceError::Missing(format!(
                            "extension archive {path:?}: {error}"
                        ))
                    } else {
                        ExtensionSourceError::Failed(error.to_string())
                    }
                })?;
                Ok(browser::ExtensionInstallSource::Archive { bytes })
            })
            .await
            .map_err(|error| {
                ExtensionSourceError::Failed(format!("extension reader failed: {error}"))
            })?
        })
    }

    fn read_web_store(&self, id: String) -> ExtensionSourceFuture {
        Box::pin(async move {
            let id = browser::ExtensionId::parse(&id)
                .map_err(|error| ExtensionSourceError::Failed(error.to_string()))?;
            Ok(browser::ExtensionInstallSource::WebStore { id })
        })
    }
}

#[derive(Clone)]
pub struct Router {
    core: Arc<Core>,
    shutdown: Shutdown,
    sockets: Arc<SocketTasks>,
}

impl Router {
    #[must_use]
    pub fn new(browser: BrowserHandle) -> Self {
        Self::with_endpoint(browser, None, Shutdown::new())
    }

    #[must_use]
    pub fn with_endpoint(
        browser: BrowserHandle,
        bound: impl Into<Option<SocketAddr>>,
        shutdown: Shutdown,
    ) -> Self {
        let endpoint = Arc::new(NativeEndpoint {
            bound: bound.into(),
        });
        Self {
            core: Arc::new(Core::new(
                browser,
                endpoint,
                Arc::new(NativeUploads),
                Arc::new(NativeExtensions),
            )),
            shutdown,
            sockets: Arc::new(SocketTasks::new()),
        }
    }

    pub async fn handle(&self, request: Request) -> Response {
        let response: Pin<Box<dyn Future<Output = Response> + Send + '_>> =
            Box::pin(serve_request(
                request,
                Arc::clone(&self.core),
                self.shutdown.clone(),
                &self.sockets,
            ));
        response.await
    }

    pub async fn shutdown(&self) {
        self.sockets.shutdown().await;
    }
}

pub async fn serve(listener: &TcpListener, browser: &BrowserHandle) -> io::Result<()> {
    let bound = listener.local_addr().ok();
    let shutdown = Shutdown::new();
    let router = Router::with_endpoint(browser.clone(), bound, shutdown.clone());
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

async fn serve_request(
    request: Request,
    core: Arc<Core>,
    shutdown: Shutdown,
    sockets: &SocketTasks,
) -> Response {
    // https://w3c.github.io/webdriver-bidi/#transport
    if server::ws::is_upgrade_request(&request) {
        let path = request.uri().path().to_owned();
        let segments: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
        let initial_session = match segments.as_slice() {
            ["session"] => None,
            ["session", session_id] => Some((*session_id).to_owned()),
            _ => {
                return with_no_cache(server::text(
                    StatusCode::NOT_FOUND,
                    "unknown WebDriver BiDi endpoint",
                ));
            }
        };
        if let Some(ref sid) = initial_session
            && !core.has_session(sid).await
        {
            return with_no_cache(server::json(
                StatusCode::NOT_FOUND,
                &json!({
                    "value": {
                        "error": "invalid session id",
                        "message": sid,
                        "stacktrace": "",
                    }
                }),
            ));
        }
        let (response, upgraded) = match server::ws::upgrade(request) {
            Ok(pending) => pending.into_parts(),
            Err(response) => return *response,
        };
        sockets.spawn(async move {
            let Some(socket) = server::ws::accept(upgraded).await else {
                return;
            };
            let session: Pin<Box<dyn Future<Output = ()> + Send>> =
                Box::pin(serve_websocket(socket, core, initial_session, shutdown));
            session.await;
        });
        return response;
    }

    if matches!(
        *request.method(),
        Method::POST | Method::PUT | Method::PATCH
    ) && request.headers().contains_key(header::CONTENT_TYPE)
        && !server::is_json_content_type(&request)
    {
        return with_no_cache(server::text(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "Content-Type must be application/json",
        ));
    }
    let method = request.method().as_str().to_owned();
    let path = request.uri().path().to_owned();
    let body = match server::read_body(request.into_body(), MAX_BODY_BYTES).await {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(server::BodyError::TooLarge) => {
            return with_no_cache(server::text(
                StatusCode::PAYLOAD_TOO_LARGE,
                "request body too large",
            ));
        }
        Err(server::BodyError::Read) => {
            return with_no_cache(server::text(
                StatusCode::BAD_REQUEST,
                "invalid request body",
            ));
        }
    };
    let (status, value) = core.classic(&method, &path, &body).await;
    if core.shutdown_requested() {
        shutdown.request();
    }
    let status = StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    with_no_cache(server::json(status, &value))
}

enum Wake {
    Shutdown,
    Connection,
}

async fn serve_websocket(
    socket: WebSocket,
    core: Arc<Core>,
    initial_session: Option<String>,
    shutdown: Shutdown,
) {
    let mut connection = core.connection(initial_session).await;
    let (mut sink, mut stream) = socket.split();
    loop {
        let wake = tokio::select! {
            biased;
            () = shutdown.wait() => Wake::Shutdown,
            () = connection.wait() => Wake::Connection,
            next = stream.next() => {
                let Some(Ok(message)) = next else {
                    break;
                };
                match message {
                    WsMessage::Text(text) => {
                        connection.handle(&text);
                        continue;
                    }
                    WsMessage::Close(_) => break,
                    WsMessage::Ping(_)
                    | WsMessage::Pong(_)
                    | WsMessage::Binary(_)
                    | WsMessage::Frame(_) => continue,
                }
            }
        };
        let shutdown_requested = core.shutdown_requested();
        if matches!(wake, Wake::Connection) {
            for message in connection.take_outbound() {
                if sink.send(WsMessage::Text(message.into())).await.is_err() {
                    connection.close().await;
                    return;
                }
            }
        }
        if shutdown_requested || matches!(wake, Wake::Shutdown) {
            break;
        }
    }
    connection.close().await;
    if core.shutdown_requested() {
        shutdown.request();
    }
}

// https://w3c.github.io/webdriver/#protocol
fn with_no_cache(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response
}

// https://w3c.github.io/webdriver-bidi/#transport
#[derive(Debug, thiserror::Error)]
pub enum BidiClientError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("{message}")]
    Command { message: String },
    #[error("bidi returned no result")]
    MissingResult,
}

pub struct BidiClient {
    socket: tungstenite::protocol::WebSocket<TcpStream>,
    next_id: i64,
}

impl BidiClient {
    pub fn connect(addr: SocketAddr) -> Result<Self, BidiClientError> {
        let stream = TcpStream::connect(addr)?;
        stream.set_read_timeout(Some(Duration::from_secs(30)))?;
        stream.set_write_timeout(Some(Duration::from_secs(30)))?;
        let request = format!("ws://{addr}/session")
            .as_str()
            .into_client_request()
            .map_err(|error| io::Error::other(error.to_string()))?;
        let (socket, _response) = tungstenite::client::client(request, stream)
            .map_err(|error| io::Error::other(error.to_string()))?;
        Ok(Self { socket, next_id: 0 })
    }

    pub fn open_session(addr: SocketAddr) -> Result<Self, BidiClientError> {
        let mut session = Self::connect(addr)?;
        session.call("session.new", &json!({ "capabilities": {} }))?;
        Ok(session)
    }

    pub fn call(&mut self, method: &str, params: &Value) -> Result<Value, BidiClientError> {
        let reply = self.request(method, params)?;
        if let Some(code) = reply.get("error").and_then(Value::as_str) {
            let message = reply.get("message").and_then(Value::as_str).unwrap_or(code);
            return Err(BidiClientError::Command {
                message: message.to_owned(),
            });
        }
        reply
            .get("result")
            .cloned()
            .ok_or(BidiClientError::MissingResult)
    }

    pub fn send(&mut self, method: &str, params: &Value) -> Result<(), BidiClientError> {
        let (_id, message) = self.message(method, params);
        self.socket
            .send(tungstenite::protocol::Message::Text(
                message.to_string().into(),
            ))
            .map_err(ws_io)?;
        Ok(())
    }

    pub fn end(&mut self) {
        let _ = self.call("session.end", &json!({}));
    }

    fn request(&mut self, method: &str, params: &Value) -> Result<Value, BidiClientError> {
        let (id, message) = self.message(method, params);
        self.socket
            .send(tungstenite::protocol::Message::Text(
                message.to_string().into(),
            ))
            .map_err(ws_io)?;
        loop {
            let tungstenite::protocol::Message::Text(text) = self.socket.read().map_err(ws_io)?
            else {
                continue;
            };
            let parsed: Value = serde_json::from_str(&text).map_err(json_io)?;
            if parsed.get("id") == Some(&json!(id)) {
                return Ok(parsed);
            }
        }
    }

    fn message(&mut self, method: &str, params: &Value) -> (i64, Value) {
        self.next_id += 1;
        let message = json!({
            "id": self.next_id,
            "method": method,
            "params": params,
        });
        (self.next_id, message)
    }
}

fn ws_io(error: tungstenite::Error) -> io::Error {
    match error {
        tungstenite::Error::Io(error) => error,
        other => io::Error::other(other.to_string()),
    }
}

fn json_io(error: serde_json::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error)
}
