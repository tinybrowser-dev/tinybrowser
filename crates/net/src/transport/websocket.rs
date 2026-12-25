// https://websockets.spec.whatwg.org/#websocket-opening-handshake

use futures_util::{SinkExt as _, StreamExt as _};
use hyper_util::client::legacy::connect::HttpConnector;
use hyper_util::client::legacy::connect::dns::GaiResolver;
use hyper_util::client::legacy::connect::proxy::{SocksV4, SocksV5, Tunnel};
use tokio::io::{AsyncRead, AsyncWrite};
use tokio_tungstenite::tungstenite::client::IntoClientRequest as _;
use tokio_tungstenite::tungstenite::protocol::CloseFrame;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::{Bytes, Message, Utf8Bytes};
use tokio_tungstenite::{WebSocketStream, client_async_with_config};
use url::Url;

use super::HopBudget;
use super::native::{HostResolver, HttpEngine, origin_key, within};
use super::sockets::SocketSlot;
use crate::config::{Proxy, SocksProxy, SocksVersion};
use crate::error::{NetError, TimeoutKind, TransportError};
use crate::protocol::HeaderMap;
use crate::websocket::{
    WebSocketConnection, WebSocketFuture, WireWebSocket, WireWebSocketPayload,
    WireWebSocketReceived, WireWebSocketRequest,
};

trait Stream: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Stream for T {}

type BoxedStream = Box<dyn Stream>;

pub(crate) struct NativeWebSocket {
    stream: WebSocketStream<BoxedStream>,
    closed: bool,
    _slot: SocketSlot,
}

impl NativeWebSocket {
    pub(crate) async fn send(&mut self, payload: WireWebSocketPayload) -> Result<(), NetError> {
        if self.closed {
            return Err(transport_error(TransportError::Connect(
                "socket is closed".into(),
            )));
        }
        let message = match payload {
            WireWebSocketPayload::Text(text) => Message::Text(Utf8Bytes::from(text)),
            WireWebSocketPayload::Binary(bytes) => Message::Binary(Bytes::from(bytes)),
        };
        self.stream.send(message).await.map_err(tungstenite_error)?;
        Ok(())
    }

    pub(crate) async fn next(&mut self) -> Option<Result<WireWebSocketReceived, NetError>> {
        loop {
            let message = self.stream.next().await?;
            let message = match message {
                Ok(message) => message,
                Err(error) => return Some(Err(tungstenite_error(error))),
            };
            match message {
                Message::Text(text) => {
                    return Some(Ok(WireWebSocketReceived::Message(
                        WireWebSocketPayload::Text(text.to_string()),
                    )));
                }
                Message::Binary(bytes) => {
                    return Some(Ok(WireWebSocketReceived::Message(
                        WireWebSocketPayload::Binary(bytes.to_vec()),
                    )));
                }
                // https://www.rfc-editor.org/rfc/rfc6455#section-5.5.2 — the library answers pings with pongs.
                Message::Ping(_) | Message::Pong(_) | Message::Frame(_) => {}
                Message::Close(frame) => {
                    let (code, reason) = close_fields(frame.as_ref());
                    self.closed = true;
                    return Some(Ok(WireWebSocketReceived::Close {
                        code,
                        reason,
                        clean: true,
                    }));
                }
            }
        }
    }

    pub(crate) async fn close(&mut self, code: u16, reason: &str) {
        if self.closed {
            return;
        }
        self.closed = true;
        // https://websockets.spec.whatwg.org/#dom-websocket-close — without a code the Close message must not have a body
        let frame = (code != 0).then(|| CloseFrame {
            code: CloseCode::from(code),
            reason: Utf8Bytes::from(reason),
        });
        let _result = self.stream.send(Message::Close(frame)).await;
        let _result = self.stream.close(None).await;
    }
}

impl WebSocketConnection for NativeWebSocket {
    fn send(&mut self, payload: WireWebSocketPayload) -> WebSocketFuture<'_, Result<(), NetError>> {
        Box::pin(Self::send(self, payload))
    }

    fn next(&mut self) -> WebSocketFuture<'_, Option<Result<WireWebSocketReceived, NetError>>> {
        Box::pin(Self::next(self))
    }

    fn close<'a>(&'a mut self, code: u16, reason: &'a str) -> WebSocketFuture<'a, ()> {
        Box::pin(Self::close(self, code, reason))
    }
}

// https://www.rfc-editor.org/rfc/rfc6455#section-7.1.5
fn close_fields(frame: Option<&CloseFrame>) -> (u16, String) {
    match frame {
        Some(frame) => (u16::from(frame.code), frame.reason.to_string()),
        None => (1005, String::new()),
    }
}

fn transport_error(error: TransportError) -> NetError {
    NetError::Transport(error)
}

fn tungstenite_error(error: tokio_tungstenite::tungstenite::Error) -> NetError {
    match error {
        tokio_tungstenite::tungstenite::Error::Io(error) => {
            NetError::Transport(TransportError::Io(error))
        }
        tokio_tungstenite::tungstenite::Error::Capacity(_) => {
            NetError::Transport(TransportError::BodyTooLarge)
        }
        other => NetError::Transport(TransportError::Connect(other.to_string().into())),
    }
}

enum Route {
    Direct,
    Http(Proxy),
    Socks(SocksProxy),
}

// https://wicg.github.io/private-network-access/#integration-with-fetch — a proxied dial reaches the proxy's own address space, as the fetch path does
fn address_space_requirement(
    route: &Route,
    url: &Url,
    initiator: crate::AddressSpace,
) -> Result<crate::AddressSpace, NetError> {
    let required = match route {
        Route::Direct => initiator,
        Route::Http(_) | Route::Socks(_) => crate::AddressSpace::Local,
    };
    // https://url.spec.whatwg.org/#host-parsing — an IP-literal host bypasses the resolver, so the address-space check runs on the literal
    if matches!(route, Route::Direct)
        && let Some(ip) = super::native::literal_host(url)
    {
        permit_address_space(required, ip)?;
    }
    Ok(required)
}

// https://wicg.github.io/private-network-access/#ip-address-space
fn permit_address_space(
    required: crate::AddressSpace,
    ip: std::net::IpAddr,
) -> Result<(), NetError> {
    if required.permits(crate::classify_ip(ip)) && !super::native::is_cloud_metadata(ip) {
        Ok(())
    } else {
        Err(NetError::RejectedRequest)
    }
}

impl HttpEngine {
    fn websocket_route(&self, url: &Url) -> Route {
        if self.proxy.bypasses(url.host_str().unwrap_or_default()) {
            return Route::Direct;
        }
        let configured = match url.scheme() {
            "ws" => self.proxy.http.as_ref(),
            _ => self.proxy.https.as_ref(),
        };
        if let Some(proxy) = configured {
            return Route::Http(proxy.clone());
        }
        match self.proxy.socks.as_ref() {
            Some(socks) => Route::Socks(socks.clone()),
            None => Route::Direct,
        }
    }

    fn websocket_connector(
        &self,
        initiator_space: crate::AddressSpace,
    ) -> HttpConnector<HostResolver> {
        let resolver =
            HostResolver::new(self.host_map.clone(), GaiResolver::new(), initiator_space);
        let mut http = HttpConnector::new_with_resolver(resolver);
        http.enforce_http(false);
        // https://www.rfc-editor.org/rfc/rfc896 — a websocket handshake and its small frames must not wait on Nagle.
        http.set_nodelay(true);
        http
    }

    pub(crate) async fn websocket_inner(
        &self,
        request: WireWebSocketRequest,
        budget: HopBudget,
    ) -> Result<WireWebSocket, NetError> {
        let deadline = budget
            .remaining()
            .map(|left| tokio::time::Instant::now() + left);
        let key = origin_key(&request.url);
        let slot = within(
            budget,
            TimeoutKind::PerCall,
            self.sockets.websocket.acquire(&key),
        )
        .await?;
        let stream = self
            .open_websocket_stream(&request.url, request.initiator_space, deadline)
            .await?;
        let client_request = websocket_handshake_request(&request)?;
        let max_message = usize::try_from(request.max_message_bytes).ok();
        let config = WebSocketConfig::default()
            .max_message_size(max_message)
            .max_frame_size(max_message);
        let handshake = client_async_with_config(client_request, stream, Some(config));
        let (stream, response) = match deadline {
            Some(deadline) => tokio::time::timeout_at(deadline, handshake)
                .await
                .map_err(|_| transport_error(TransportError::Timeout(TimeoutKind::PerCall)))?,
            None => handshake.await,
        }
        .map_err(tungstenite_error)?;
        let protocol = response
            .headers()
            .get("sec-websocket-protocol")
            .and_then(|value| value.to_str().ok())
            .map(ToOwned::to_owned);
        let extensions = response
            .headers()
            .get("sec-websocket-extensions")
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_owned();
        let mut headers = HeaderMap::default();
        for (name, value) in response.headers() {
            headers.append_header(name.clone(), value.clone());
        }
        Ok(WireWebSocket::from_connection(
            protocol,
            extensions,
            headers,
            Box::new(NativeWebSocket {
                stream,
                closed: false,
                _slot: slot,
            }),
        ))
    }

    async fn open_websocket_stream(
        &self,
        url: &Url,
        initiator_space: crate::AddressSpace,
        deadline: Option<tokio::time::Instant>,
    ) -> Result<BoxedStream, NetError> {
        let mut connector = self.websocket_connector(initiator_space);
        let secure = url.scheme() == "wss";
        let port = url
            .port_or_known_default()
            .ok_or_else(|| transport_error(TransportError::Connect("missing port".into())))?;
        let host = url
            .host_str()
            .ok_or_else(|| transport_error(TransportError::Connect("missing host".into())))?
            .to_owned();
        let authority = format!("{host}:{port}");
        let uri = hyper::Uri::builder()
            .scheme(if secure { "https" } else { "http" })
            .authority(authority)
            .path_and_query("/")
            .build()
            .map_err(|_| transport_error(TransportError::Connect("invalid authority".into())))?;
        let route = self.websocket_route(url);
        let required = address_space_requirement(&route, url, initiator_space)?;
        let connect = async {
            match route {
                Route::Direct => {
                    let io = tower_service::Service::call(&mut connector, uri)
                        .await
                        .map_err(|_| {
                            transport_error(TransportError::Connect("connect failed".into()))
                        })?;
                    let stream = io.into_inner();
                    // https://wicg.github.io/private-network-access/#ip-address-space — the connected address is what the initiator reaches
                    let remote = stream
                        .peer_addr()
                        .map_err(|error| transport_error(TransportError::Io(error)))?;
                    permit_address_space(required, remote.ip())?;
                    Ok::<BoxedStream, NetError>(Box::new(stream))
                }
                Route::Http(proxy) => {
                    let mut tunnel = Tunnel::new(proxy.destination().clone(), connector);
                    if let Some(auth) = proxy.authorization() {
                        tunnel = tunnel.with_auth(auth.clone());
                    }
                    let io = tower_service::Service::call(&mut tunnel, uri)
                        .await
                        .map_err(|_| {
                            transport_error(TransportError::Connect("proxy tunnel failed".into()))
                        })?;
                    Ok::<BoxedStream, NetError>(Box::new(io.into_inner()))
                }
                Route::Socks(proxy) => match proxy.version() {
                    SocksVersion::V4 => {
                        let mut socks = SocksV4::new(proxy.destination().clone(), connector);
                        let io = tower_service::Service::call(&mut socks, uri)
                            .await
                            .map_err(|_| {
                                transport_error(TransportError::Connect(
                                    "socks proxy failed".into(),
                                ))
                            })?;
                        Ok::<BoxedStream, NetError>(Box::new(io.into_inner()))
                    }
                    SocksVersion::V5 => {
                        let mut socks = SocksV5::new(proxy.destination().clone(), connector);
                        let io = tower_service::Service::call(&mut socks, uri)
                            .await
                            .map_err(|_| {
                                transport_error(TransportError::Connect(
                                    "socks proxy failed".into(),
                                ))
                            })?;
                        Ok::<BoxedStream, NetError>(Box::new(io.into_inner()))
                    }
                },
            }
        };
        let stream = match deadline {
            Some(deadline) => tokio::time::timeout_at(deadline, connect)
                .await
                .map_err(|_| transport_error(TransportError::Timeout(TimeoutKind::PerCall)))??,
            None => connect.await?,
        };
        if !secure {
            return Ok(stream);
        }
        let tls = self.websocket_tls.clone();
        let stream = match deadline {
            Some(deadline) => tokio::time::timeout_at(deadline, tls.connect(&host, stream))
                .await
                .map_err(|_| transport_error(TransportError::Timeout(TimeoutKind::PerCall)))?
                .map_err(|error| transport_error(TransportError::Tls(error.to_string().into())))?,
            None => tls
                .connect(&host, stream)
                .await
                .map_err(|error| transport_error(TransportError::Tls(error.to_string().into())))?,
        };
        Ok(Box::new(stream))
    }
}

// https://websockets.spec.whatwg.org/#websocket-opening-handshake
fn websocket_handshake_request(
    request: &WireWebSocketRequest,
) -> Result<tokio_tungstenite::tungstenite::handshake::client::Request, NetError> {
    let mut client_request = request
        .url
        .as_str()
        .into_client_request()
        .map_err(|error| transport_error(TransportError::Connect(error.to_string().into())))?;
    let headers = client_request.headers_mut();
    headers.insert(
        "Origin",
        hyper::header::HeaderValue::from_str(&request.origin)
            .map_err(|_| transport_error(TransportError::Connect("invalid origin".into())))?,
    );
    if !request.protocols.is_empty() {
        let value = request.protocols.join(", ");
        headers.insert(
            "Sec-WebSocket-Protocol",
            hyper::header::HeaderValue::from_str(&value)
                .map_err(|_| transport_error(TransportError::Connect("invalid protocol".into())))?,
        );
    }
    if let Some(cookie) = &request.cookie_header {
        headers.insert(
            "Cookie",
            hyper::header::HeaderValue::from_str(cookie)
                .map_err(|_| transport_error(TransportError::Connect("invalid cookie".into())))?,
        );
    }
    for modification in &request.header_modifications {
        let name = hyper::header::HeaderName::from_bytes(modification.name.as_bytes())
            .map_err(|_| transport_error(TransportError::Connect("invalid header name".into())))?;
        let value = match &modification.operation {
            crate::HeaderModificationOperation::Remove => {
                headers.remove(&name);
                continue;
            }
            crate::HeaderModificationOperation::Set { value } => value.as_bytes().to_vec(),
            crate::HeaderModificationOperation::Append { separator, value } => {
                match headers.get(&name) {
                    Some(existing) => {
                        [existing.as_bytes(), separator.as_bytes(), value.as_bytes()].concat()
                    }
                    None => value.as_bytes().to_vec(),
                }
            }
        };
        let value = hyper::header::HeaderValue::from_bytes(&value)
            .map_err(|_| transport_error(TransportError::Connect("invalid header value".into())))?;
        headers.insert(name, value);
    }
    Ok(client_request)
}
