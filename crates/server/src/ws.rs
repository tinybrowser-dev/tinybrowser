// https://www.rfc-editor.org/rfc/rfc6455#section-4.2.1

use std::future::Future;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use bytes::Bytes;
use http::{HeaderValue, Method, StatusCode, header};
use http_body_util::Full;
use hyper::upgrade::Upgraded;
use hyper_util::rt::TokioIo;
use sha1::{Digest as _, Sha1};
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};

use crate::{Request, Response, text};

pub type WebSocket = WebSocketStream<TokioIo<Upgraded>>;
pub use tokio_tungstenite::tungstenite::{Error as WsError, Message as WsMessage};

const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";
const MAX_MESSAGE_BYTES: usize = 8 * 1024 * 1024;
const MAX_FRAME_BYTES: usize = 1024 * 1024;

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

pub fn upgrade<F, Fut>(request: Request, handler: F) -> Response
where
    F: FnOnce(WebSocket) -> Fut + Send + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let key = match upgrade_key(&request) {
        Ok(key) => key,
        Err(rejection) => return rejection_response(rejection),
    };
    let accept = accept_key(&key);
    let upgraded = hyper::upgrade::on(request);
    tokio::spawn(async move {
        let Ok(io) = upgraded.await else { return };
        let config = websocket_config();
        let socket =
            WebSocketStream::from_raw_socket(TokioIo::new(io), Role::Server, Some(config)).await;
        handler(socket).await;
    });
    switching_protocols(accept)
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
    use super::{MAX_FRAME_BYTES, MAX_MESSAGE_BYTES, websocket_config};

    #[test]
    fn websocket_frame_and_message_caps_are_applied() {
        // https://www.rfc-editor.org/rfc/rfc6455#section-5.2
        let config = websocket_config();
        assert_eq!(config.max_message_size, Some(MAX_MESSAGE_BYTES));
        assert_eq!(config.max_frame_size, Some(MAX_FRAME_BYTES));
    }
}
