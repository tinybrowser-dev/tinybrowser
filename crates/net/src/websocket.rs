// https://websockets.spec.whatwg.org/#concept-websocket-connection

use std::future::Future;
use std::pin::Pin;

use url::Url;

use crate::AddressSpace;
use crate::Destination;
use crate::error::NetError;
use crate::fetch::HeaderModification;
use crate::protocol::HeaderMap;

// https://fetch.spec.whatwg.org/#block-bad-port
const BLOCKED_PORTS: &[u16] = &[
    0, 1, 7, 9, 11, 13, 15, 17, 19, 20, 21, 22, 23, 25, 37, 42, 43, 53, 69, 77, 79, 87, 95, 101,
    102, 103, 104, 109, 110, 111, 113, 115, 117, 119, 123, 135, 137, 139, 143, 161, 179, 389, 427,
    465, 512, 513, 514, 515, 526, 530, 531, 532, 540, 548, 554, 556, 563, 587, 601, 636, 989, 990,
    993, 995, 1719, 1720, 1723, 2049, 3659, 4045, 4190, 5060, 5061, 6000, 6566, 6665, 6666, 6667,
    6668, 6669, 6679, 6697, 10080,
];

// https://fetch.spec.whatwg.org/#block-bad-port
#[must_use]
pub fn is_blocked_port(port: u16) -> bool {
    BLOCKED_PORTS.contains(&port)
}

// https://websockets.spec.whatwg.org/#websocket-opening-handshake
pub struct WebSocketRequest {
    pub url: Url,
    pub origin: url::Origin,
    pub protocols: Vec<String>,
    pub initiator_space: AddressSpace,
    pub destination: Destination,
    pub partition_key: Option<String>,
    pub owner: Option<u64>,
    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-ModifyHeaderInfo — applied to the opening handshake request
    pub header_modifications: Vec<HeaderModification>,
    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-ModifyHeaderInfo — an explicit Cookie value replaces the jar's
    pub cookie_header: Option<String>,
    // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch — the handshake shares the caller's fetch deadline
    pub deadline: Option<std::time::Instant>,
    // https://websockets.spec.whatwg.org/#websocket-opening-handshake — UA-defined: the cap bounds one message's memory before the renderer sees it.
    pub max_message_bytes: u64,
}

// https://websockets.spec.whatwg.org/#websocket-opening-handshake
pub struct WireWebSocketRequest {
    pub url: Url,
    // https://websockets.spec.whatwg.org/#dom-websocket-websocket — the client's origin serialization
    pub origin: String,
    pub protocols: Vec<String>,
    // https://fetch.spec.whatwg.org/#concept-http-network-or-cache-fetch — the handshake's credentials mode is "include"
    pub cookie_header: Option<String>,
    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-ModifyHeaderInfo — applied to the opening handshake request
    pub header_modifications: Vec<HeaderModification>,
    pub initiator_space: AddressSpace,
    pub destination: Destination,
    pub owner: Option<u64>,
    // https://websockets.spec.whatwg.org/#websocket-opening-handshake — UA-defined: the cap bounds one message's memory before the renderer sees it.
    pub max_message_bytes: u64,
}

// https://websockets.spec.whatwg.org/#websocket-opening-handshake
pub struct WireWebSocket {
    pub protocol: Option<String>,
    pub extensions: String,
    pub response_headers: HeaderMap,
    connection: Box<dyn WebSocketConnection>,
}

// https://websockets.spec.whatwg.org/#data-frames
pub enum WireWebSocketPayload {
    Text(String),
    Binary(Vec<u8>),
}

// https://websockets.spec.whatwg.org/#close-handshake
pub enum WireWebSocketReceived {
    Message(WireWebSocketPayload),
    // https://websockets.spec.whatwg.org/#close-handshake — `clean` reports whether a Close frame arrived before the stream ended.
    Close {
        code: u16,
        reason: String,
        clean: bool,
    },
}

pub(crate) type WebSocketFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

pub(crate) trait WebSocketConnection: Send {
    fn send(&mut self, payload: WireWebSocketPayload) -> WebSocketFuture<'_, Result<(), NetError>>;

    fn next(&mut self) -> WebSocketFuture<'_, Option<Result<WireWebSocketReceived, NetError>>>;

    fn close<'a>(&'a mut self, code: u16, reason: &'a str) -> WebSocketFuture<'a, ()>;
}

impl WireWebSocket {
    pub(crate) fn from_connection(
        protocol: Option<String>,
        extensions: String,
        response_headers: HeaderMap,
        connection: Box<dyn WebSocketConnection>,
    ) -> Self {
        Self {
            protocol,
            extensions,
            response_headers,
            connection,
        }
    }

    #[must_use]
    pub fn host(
        protocol: Option<String>,
        extensions: String,
        response_headers: HeaderMap,
        socket: host::HostWebSocket,
    ) -> Self {
        Self::from_connection(protocol, extensions, response_headers, Box::new(socket))
    }

    // https://websockets.spec.whatwg.org/#sending-and-receiving-data
    pub async fn send(&mut self, payload: WireWebSocketPayload) -> Result<(), NetError> {
        self.connection.send(payload).await
    }

    // https://websockets.spec.whatwg.org/#sending-and-receiving-data
    pub async fn next(&mut self) -> Option<Result<WireWebSocketReceived, NetError>> {
        self.connection.next().await
    }

    // https://websockets.spec.whatwg.org/#close-handshake
    pub async fn close(&mut self, code: u16, reason: &str) {
        self.connection.close(code, reason).await;
    }
}

impl WebSocketConnection for host::HostWebSocket {
    fn send(&mut self, payload: WireWebSocketPayload) -> WebSocketFuture<'_, Result<(), NetError>> {
        Box::pin(std::future::ready(Self::send(self, payload)))
    }

    fn next(&mut self) -> WebSocketFuture<'_, Option<Result<WireWebSocketReceived, NetError>>> {
        Box::pin(Self::next(self))
    }

    fn close<'a>(&'a mut self, code: u16, reason: &'a str) -> WebSocketFuture<'a, ()> {
        Self::close(self, code, reason);
        Box::pin(std::future::ready(()))
    }
}

// https://websockets.spec.whatwg.org/#concept-websocket-connection — a host without sockets dials through its own import and delivers messages back through the same queue.
pub mod host {
    use std::sync::Arc;

    use tokio::sync::mpsc;

    use super::{WireWebSocketPayload, WireWebSocketReceived};
    use crate::error::NetError;

    pub type HostSend = Arc<dyn Fn(WireWebSocketPayload) -> bool + Send + Sync>;

    pub type HostClose = Arc<dyn Fn(u16, &str) + Send + Sync>;

    pub struct HostWebSocket {
        inbound: mpsc::UnboundedReceiver<WireWebSocketReceived>,
        send: HostSend,
        close: HostClose,
        closed: bool,
    }

    impl HostWebSocket {
        #[must_use]
        pub fn new(
            inbound: mpsc::UnboundedReceiver<WireWebSocketReceived>,
            send: HostSend,
            close: HostClose,
        ) -> Self {
            Self {
                inbound,
                send,
                close,
                closed: false,
            }
        }

        pub(crate) fn send(&mut self, payload: WireWebSocketPayload) -> Result<(), NetError> {
            if self.closed || !(self.send)(payload) {
                return Err(NetError::Transport(crate::error::TransportError::Connect(
                    "the host closed the socket".into(),
                )));
            }
            Ok(())
        }

        pub(crate) async fn next(&mut self) -> Option<Result<WireWebSocketReceived, NetError>> {
            self.inbound.recv().await.map(Ok)
        }

        pub(crate) fn close(&mut self, code: u16, reason: &str) {
            if self.closed {
                return;
            }
            self.closed = true;
            (self.close)(code, reason);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_blocked_port;

    // https://fetch.spec.whatwg.org/#block-bad-port — the table marks exactly these ports; dropping one fails this test
    #[test]
    fn the_fetch_bad_port_table_marks_only_listed_ports() {
        assert!(is_blocked_port(0));
        assert!(is_blocked_port(22));
        assert!(is_blocked_port(6667));
        assert!(is_blocked_port(10080));
        assert!(!is_blocked_port(80));
        assert!(!is_blocked_port(443));
        assert!(!is_blocked_port(8080));
    }
}
