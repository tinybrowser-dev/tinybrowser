// https://www.rfc-editor.org/rfc/rfc6455#section-4.2.1

use std::future::Future;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use bytes::Bytes;
use http::{HeaderValue, Method, StatusCode, header};
use http_body_util::Full;
use hyper::upgrade::{OnUpgrade, Upgraded};
use hyper_util::rt::TokioIo;
use sha1::{Digest as _, Sha1};
use tokio::task::JoinSet;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};

use crate::{Request, Response, text};

pub type WebSocket = WebSocketStream<TokioIo<Upgraded>>;
pub use tokio_tungstenite::tungstenite::{Error as WsError, Message as WsMessage};

const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const MAX_MESSAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_FRAME_BYTES: usize = 1024 * 1024;
const SOCKET_DRAIN_TIMEOUT: Duration = Duration::from_secs(5);

fn websocket_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(MAX_MESSAGE_BYTES))
        .max_frame_size(Some(MAX_FRAME_BYTES))
}

#[derive(Clone, Copy)]
enum HandshakeRejection {
    HttpVersion,
    Method,
    NotWebsocket,
    InvalidKey,
    VersionUnsupported,
}

#[must_use]
pub fn is_upgrade_request(request: &Request) -> bool {
    request
        .headers()
        .get_all(header::UPGRADE)
        .iter()
        .any(|value| {
            value.to_str().is_ok_and(|value| {
                value
                    .split(',')
                    .any(|token| token.trim().eq_ignore_ascii_case("websocket"))
            })
        })
}

pub struct PendingUpgrade {
    response: Response,
    upgraded: OnUpgrade,
}

impl PendingUpgrade {
    #[must_use]
    pub fn into_parts(self) -> (Response, OnUpgrade) {
        (self.response, self.upgraded)
    }
}

pub fn upgrade(request: Request) -> Result<PendingUpgrade, Box<Response>> {
    let key = upgrade_key(&request).map_err(|rejection| Box::new(rejection_response(rejection)))?;
    let accept = accept_key(&key);
    let upgraded = hyper::upgrade::on(request);
    Ok(PendingUpgrade {
        response: switching_protocols(accept),
        upgraded,
    })
}

pub async fn accept(upgraded: OnUpgrade) -> Option<WebSocket> {
    let io = upgraded.await.ok()?;
    let config = websocket_config();
    Some(WebSocketStream::from_raw_socket(TokioIo::new(io), Role::Server, Some(config)).await)
}

pub struct SocketTasks {
    tasks: Mutex<JoinSet<()>>,
}

impl SocketTasks {
    #[must_use]
    pub fn new() -> Self {
        Self {
            tasks: Mutex::new(JoinSet::new()),
        }
    }

    pub fn spawn<F>(&self, future: F)
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let mut tasks = self.lock();
        while tasks.try_join_next().is_some() {}
        tasks.spawn(future);
    }

    pub async fn shutdown(&self) {
        let mut tasks = std::mem::take(&mut *self.lock());
        if tokio::time::timeout(SOCKET_DRAIN_TIMEOUT, async {
            while tasks.join_next().await.is_some() {}
        })
        .await
        .is_err()
        {
            tasks.abort_all();
            while tasks.join_next().await.is_some() {}
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, JoinSet<()>> {
        self.tasks.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Default for SocketTasks {
    fn default() -> Self {
        Self::new()
    }
}

fn upgrade_key(request: &Request) -> Result<String, HandshakeRejection> {
    if request.version() != http::Version::HTTP_11 {
        return Err(HandshakeRejection::HttpVersion);
    }
    if request.method() != Method::GET {
        return Err(HandshakeRejection::Method);
    }
    let headers = request.headers();
    let has_upgrade = is_upgrade_request(request);
    let has_connection = headers.get_all(header::CONNECTION).iter().any(|value| {
        value.to_str().is_ok_and(|value| {
            value
                .split(',')
                .any(|token| token.trim().eq_ignore_ascii_case("upgrade"))
        })
    });
    if !has_upgrade || !has_connection {
        return Err(HandshakeRejection::NotWebsocket);
    }
    let version_ok = headers
        .get(header::SEC_WEBSOCKET_VERSION)
        .is_some_and(|value| value.as_bytes() == b"13");
    if !version_ok {
        return Err(HandshakeRejection::VersionUnsupported);
    }
    let Some(key) = headers
        .get(header::SEC_WEBSOCKET_KEY)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
    else {
        return Err(HandshakeRejection::InvalidKey);
    };
    let Ok(decoded) = BASE64_STANDARD.decode(key) else {
        return Err(HandshakeRejection::InvalidKey);
    };
    if decoded.len() != 16 {
        return Err(HandshakeRejection::InvalidKey);
    }
    Ok(key.to_owned())
}

fn rejection_response(rejection: HandshakeRejection) -> Response {
    match rejection {
        HandshakeRejection::HttpVersion => {
            let mut response = text(StatusCode::UPGRADE_REQUIRED, "upgrade requires HTTP/1.1");
            response
                .headers_mut()
                .insert(header::UPGRADE, HeaderValue::from_static("websocket"));
            response
        }
        HandshakeRejection::Method => text(
            StatusCode::METHOD_NOT_ALLOWED,
            "websocket upgrade requires GET",
        ),
        HandshakeRejection::NotWebsocket => {
            text(StatusCode::BAD_REQUEST, "not a websocket request")
        }
        HandshakeRejection::InvalidKey => text(StatusCode::BAD_REQUEST, "invalid websocket key"),
        HandshakeRejection::VersionUnsupported => {
            let mut response = text(
                StatusCode::UPGRADE_REQUIRED,
                "unsupported websocket version",
            );
            response.headers_mut().insert(
                header::SEC_WEBSOCKET_VERSION,
                HeaderValue::from_static("13"),
            );
            response
                .headers_mut()
                .insert(header::CONNECTION, HeaderValue::from_static("close"));
            response
        }
    }
}

fn switching_protocols(accept: HeaderValue) -> Response {
    let mut response = Response::new(Full::new(Bytes::new()));
    *response.status_mut() = StatusCode::SWITCHING_PROTOCOLS;
    response
        .headers_mut()
        .insert(header::UPGRADE, HeaderValue::from_static("websocket"));
    response
        .headers_mut()
        .insert(header::CONNECTION, HeaderValue::from_static("Upgrade"));
    response
        .headers_mut()
        .insert(header::SEC_WEBSOCKET_ACCEPT, accept);
    response
}

fn accept_key(key: &str) -> HeaderValue {
    let mut hasher = Sha1::new();
    hasher.update(key.as_bytes());
    hasher.update(WS_GUID.as_bytes());
    let encoded = BASE64_STANDARD.encode(hasher.finalize());
    HeaderValue::from_str(&encoded).expect("base64 output is visible ASCII")
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use futures_util::{SinkExt as _, StreamExt as _};
    use tokio_tungstenite::WebSocketStream;
    use tokio_tungstenite::tungstenite::Error as WsError;
    use tokio_tungstenite::tungstenite::Message;
    use tokio_tungstenite::tungstenite::protocol::Role;
    use tokio_tungstenite::tungstenite::protocol::frame::Frame;
    use tokio_tungstenite::tungstenite::protocol::frame::coding::{Data, OpCode};

    use super::{MAX_FRAME_BYTES, MAX_MESSAGE_BYTES, websocket_config};

    #[tokio::test]
    async fn a_message_over_the_cap_is_rejected() {
        // https://www.rfc-editor.org/rfc/rfc6455#section-5.2
        let (server_io, client_io) = tokio::io::duplex(64 * 1024);
        let mut server =
            WebSocketStream::from_raw_socket(server_io, Role::Server, Some(websocket_config()))
                .await;
        let mut client = WebSocketStream::from_raw_socket(client_io, Role::Client, None).await;
        let sender = tokio::spawn(async move {
            let mut remaining = MAX_MESSAGE_BYTES + 1;
            while remaining > 0 {
                let len = remaining.min(MAX_FRAME_BYTES);
                let first = remaining == MAX_MESSAGE_BYTES + 1;
                remaining -= len;
                let opcode = if first {
                    OpCode::Data(Data::Binary)
                } else {
                    OpCode::Data(Data::Continue)
                };
                let frame = Frame::message(vec![0_u8; len], opcode, remaining == 0);
                client
                    .send(Message::Frame(frame))
                    .await
                    .expect("client writes every frame");
            }
        });
        let read = tokio::time::timeout(Duration::from_secs(10), server.next())
            .await
            .expect("the server reads the oversized message")
            .expect("the stream yields the frame");
        assert!(
            matches!(
                read,
                Err(WsError::Capacity(
                    tokio_tungstenite::tungstenite::error::CapacityError::MessageTooLong { .. }
                ))
            ),
            "{read:?}"
        );
        sender.await.expect("client task");
    }
}
