// https://fetch.spec.whatwg.org/#concept-http-network-fetch

use rt::SyncMutex;
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};

use bytes::Bytes;
use net::{
    HopBudget, NetError, TimeoutKind, Transport, TransportError, WireRequest, WireResponse,
    buffered_body, isomorphic_decode, isomorphic_encode,
};

use crate::bindings::tinybrowser::browser::host;
use crate::bindings::tinybrowser::browser::types::{
    FetchError, FetchRequest, FetchResponse, Header, WebsocketMessage, WebsocketOpen,
    WebsocketRequest,
};
use crate::exchange::{Exchange, Slot};

pub(crate) type Answer = Result<FetchResponse, FetchError>;

// https://websockets.spec.whatwg.org/#websocket-opening-handshake
struct OpenState {
    open: Slot<Result<WebsocketOpen, FetchError>>,
    inbound: tokio::sync::mpsc::UnboundedSender<net::WireWebSocketReceived>,
}

pub(crate) struct HostTransport {
    exchanges: SyncMutex<HashMap<u64, Arc<Exchange<Answer>>>>,
    sockets: SyncMutex<HashMap<u64, OpenState>>,
    max_body_bytes: u64,
    next_id: AtomicU64,
}

struct AbortedConnections {
    fetches: Vec<u64>,
    websockets: Vec<u64>,
}

impl HostTransport {
    pub(crate) fn new(max_body_bytes: u64) -> Self {
        Self {
            exchanges: SyncMutex::new(HashMap::new()),
            sockets: SyncMutex::new(HashMap::new()),
            max_body_bytes,
            next_id: AtomicU64::new(1),
        }
    }

    pub(crate) fn complete(&self, id: u64, answer: Answer) -> bool {
        let Some(exchange) = self.exchanges.lock().remove(&id) else {
            return false;
        };
        exchange.complete(answer);
        true
    }

    pub(crate) fn abandon(&self, id: u64) -> bool {
        self.exchanges.lock().remove(&id).is_some()
    }

    pub(crate) fn has_outstanding(&self) -> bool {
        !self.exchanges.lock().is_empty()
    }

    pub(crate) fn pending_fetch_count(&self) -> u32 {
        u32::try_from(self.exchanges.lock().len()).unwrap_or(u32::MAX)
    }

    pub(crate) fn open_websocket_count(&self) -> u32 {
        u32::try_from(self.sockets.lock().len()).unwrap_or(u32::MAX)
    }

    // https://fetch.spec.whatwg.org/#concept-fetch-terminate
    // https://websockets.spec.whatwg.org/#fail-the-websocket-connection
    // https://www.rfc-editor.org/rfc/rfc6455#section-7.4.1
    pub(crate) fn abort_all(&self) {
        let aborted = self.fail_all_locally();
        for id in aborted.fetches {
            host::cancel_fetch(id);
        }
        for id in aborted.websockets {
            host::close_websocket(id, 1001, "");
        }
    }

    fn fail_all_locally(&self) -> AbortedConnections {
        let exchanges: Vec<(u64, Arc<Exchange<Answer>>)> = self.exchanges.lock().drain().collect();
        let mut fetches = Vec::with_capacity(exchanges.len());
        for (id, exchange) in exchanges {
            exchange.complete(Err(FetchError::Cancelled));
            fetches.push(id);
        }
        let websockets: Vec<u64> = self.sockets.lock().keys().copied().collect();
        for &id in &websockets {
            let _delivered = self.closed_websocket(id, false, 1006, String::new());
        }
        AbortedConnections {
            fetches,
            websockets,
        }
    }

    // https://websockets.spec.whatwg.org/#websocket-opening-handshake
    pub(crate) fn complete_websocket(
        &self,
        id: u64,
        outcome: Result<WebsocketOpen, FetchError>,
    ) -> bool {
        let waker = {
            let mut sockets = self.sockets.lock();
            let Some(state) = sockets.get_mut(&id) else {
                return false;
            };
            state.open.store(outcome)
        };
        if let Some(waker) = waker {
            waker.wake();
        }
        true
    }

    // https://websockets.spec.whatwg.org/#receiving-a-message
    pub(crate) fn receive_websocket(&self, id: u64, message: WebsocketMessage) -> bool {
        let sockets = self.sockets.lock();
        let Some(state) = sockets.get(&id) else {
            return false;
        };
        let payload = match message {
            WebsocketMessage::Text(text) => net::WireWebSocketPayload::Text(text),
            WebsocketMessage::Binary(bytes) => net::WireWebSocketPayload::Binary(bytes),
        };
        state
            .inbound
            .send(net::WireWebSocketReceived::Message(payload))
            .is_ok()
    }

    // https://websockets.spec.whatwg.org/#close-handshake
    pub(crate) fn closed_websocket(&self, id: u64, clean: bool, code: u16, reason: String) -> bool {
        let Some(mut state) = self.sockets.lock().remove(&id) else {
            return false;
        };
        let sent = state
            .inbound
            .send(net::WireWebSocketReceived::Close {
                code,
                reason,
                clean,
            })
            .is_ok();
        if let Some(waker) = state.open.store_if_empty(Err(FetchError::Cancelled)) {
            waker.wake();
        }
        sent
    }

    fn exchange_for(
        &self,
        owner: u64,
        request: WireRequest,
        budget: HopBudget,
    ) -> Pin<Box<dyn Future<Output = Result<WireResponse, NetError>> + Send + '_>> {
        Box::pin(async move {
            let id = self.next_id.fetch_add(1, Ordering::Relaxed);
            let host_request = FetchRequest {
                id,
                owner,
                method: request.method.as_str().to_owned(),
                url: request.url.to_string(),
                headers: request
                    .headers
                    .iter()
                    .map(|(name, value)| Header {
                        name: name.to_owned(),
                        value: isomorphic_decode(value),
                    })
                    .collect(),
                body: request.body.as_ref().map(|body| body.to_vec()),
                timeout_ms: budget
                    .remaining()
                    .map(|left| u64::try_from(left.as_millis()).unwrap_or(u64::MAX)),
                max_body_bytes: self.max_body_bytes,
            };
            let exchange = Arc::new(Exchange::new());
            self.exchanges.lock().insert(id, Arc::clone(&exchange));
            if !host::start_fetch(&host_request) {
                let _removed = self.abandon(id);
                return Err(refused("the host refused the exchange"));
            }
            let answer = AnswerSlot {
                id,
                transport: self,
                exchange: &exchange,
                done: false,
            }
            .await;
            let FetchResponse {
                status,
                http2,
                headers,
                body,
            } = answer.map_err(|error| {
                Self::map_error(
                    error,
                    request.url.host_str().unwrap_or_default(),
                    budget.timeout_kind(TimeoutKind::PerCall),
                )
            })?;
            let mut mapped = net::HeaderMap::new();
            for Header { name, value } in headers {
                let value = isomorphic_encode(&value)
                    .ok_or_else(|| NetError::Decode(format!("{name}: not isomorphic").into()))?;
                mapped
                    .append(&name, value)
                    .map_err(|error| NetError::Decode(error.to_string().into()))?;
            }
            Ok(WireResponse {
                status,
                headers: mapped,
                body: buffered_body(Bytes::from(body)),
                http2,
                address_space: net::AddressSpace::Public,
            })
        })
    }

    fn map_error(error: FetchError, host: &str, timeout_kind: TimeoutKind) -> NetError {
        let transport = match error {
            FetchError::Dns => TransportError::Dns(host.into()),
            FetchError::Connect => TransportError::Connect("host exchange failed".into()),
            FetchError::Tls => TransportError::Tls("host tls failure".into()),
            FetchError::Timeout => TransportError::Timeout(timeout_kind),
            FetchError::Limit => TransportError::BodyTooLarge,
            FetchError::QueueFull => TransportError::Capacity,
            FetchError::Cancelled => TransportError::Connect("host cancelled the exchange".into()),
        };
        NetError::Transport(transport)
    }
}

impl Transport for HostTransport {
    fn exchange(
        &self,
        request: WireRequest,
        budget: HopBudget,
    ) -> Pin<Box<dyn Future<Output = Result<WireResponse, NetError>> + Send + '_>> {
        match request.owner {
            Some(owner) => self.exchange_for(owner, request, budget),
            None => Box::pin(async { Err(refused("the fetch request has no owner")) }),
        }
    }

    // https://websockets.spec.whatwg.org/#websocket-opening-handshake
    fn websocket(
        &self,
        request: net::WireWebSocketRequest,
        budget: HopBudget,
    ) -> Pin<Box<dyn Future<Output = Result<net::WireWebSocket, NetError>> + Send + '_>> {
        Box::pin(async move {
            if !request.header_modifications.is_empty() {
                return Err(refused(
                    "the host websocket transport cannot apply header modifications",
                ));
            }
            let id = self.next_id.fetch_add(1, Ordering::Relaxed);
            let (inbound, receiver) = tokio::sync::mpsc::unbounded_channel();
            self.sockets.lock().insert(
                id,
                OpenState {
                    open: Slot::new(),
                    inbound,
                },
            );
            let host_request = WebsocketRequest {
                id,
                owner: request.owner.unwrap_or_default(),
                url: request.url.to_string(),
                origin: request.origin,
                protocols: request.protocols,
                cookie: request.cookie_header,
            };
            if !host::start_websocket(&host_request) {
                let _removed = self.sockets.lock().remove(&id);
                return Err(refused("the host refused the websocket"));
            }
            let opened = OpenSlot {
                id,
                transport: self,
                done: false,
            };
            let opened = match budget.deadline() {
                Some(deadline) => rt::timeout_at(deadline, opened).await.map_err(|_elapsed| {
                    NetError::Transport(TransportError::Timeout(
                        budget.timeout_kind(TimeoutKind::PerCall),
                    ))
                })?,
                None => opened.await,
            };
            let open = opened.map_err(|error| {
                Self::map_error(
                    error,
                    request.url.host_str().unwrap_or_default(),
                    budget.timeout_kind(TimeoutKind::PerCall),
                )
            })?;
            let mut headers = net::HeaderMap::new();
            for value in open.set_cookie {
                headers
                    .append("set-cookie", value.into_bytes())
                    .map_err(|error| NetError::Decode(error.to_string().into()))?;
            }
            let send_id = id;
            let send: net::websocket::host::HostSend = Arc::new(move |payload| {
                let message = match payload {
                    net::WireWebSocketPayload::Text(text) => WebsocketMessage::Text(text),
                    net::WireWebSocketPayload::Binary(bytes) => WebsocketMessage::Binary(bytes),
                };
                host::send_websocket(send_id, &message)
            });
            let close_id = id;
            let close: net::websocket::host::HostClose = Arc::new(move |code, reason| {
                host::close_websocket(close_id, code, reason);
            });
            Ok(net::WireWebSocket::host(
                open.protocol,
                open.extensions,
                headers,
                net::websocket::host::HostWebSocket::new(receiver, send, close),
            ))
        })
    }
}

// https://websockets.spec.whatwg.org/#websocket-opening-handshake
struct OpenSlot<'a> {
    id: u64,
    transport: &'a HostTransport,
    done: bool,
}

impl Future for OpenSlot<'_> {
    type Output = Result<WebsocketOpen, FetchError>;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Self::Output> {
        let mut sockets = self.transport.sockets.lock();
        let Some(state) = sockets.get_mut(&self.id) else {
            return Poll::Ready(Err(FetchError::Cancelled));
        };
        match state.open.poll(cx) {
            Poll::Ready(outcome) => {
                drop(sockets);
                self.done = true;
                Poll::Ready(outcome)
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

impl Drop for OpenSlot<'_> {
    fn drop(&mut self) {
        if !self.done && self.transport.sockets.lock().remove(&self.id).is_some() {
            host::close_websocket(self.id, 1001, "");
        }
    }
}

struct AnswerSlot<'a> {
    id: u64,
    transport: &'a HostTransport,
    exchange: &'a Exchange<Answer>,
    done: bool,
}

impl Future for AnswerSlot<'_> {
    type Output = Answer;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Answer> {
        match self.exchange.poll(cx) {
            Poll::Ready(answer) => {
                self.done = true;
                Poll::Ready(answer)
            }
            Poll::Pending => Poll::Pending,
        }
    }
}

impl Drop for AnswerSlot<'_> {
    fn drop(&mut self) {
        if !self.done && self.transport.abandon(self.id) {
            host::cancel_fetch(self.id);
        }
    }
}

fn refused(reason: &str) -> NetError {
    NetError::Transport(TransportError::Connect(reason.into()))
}

#[cfg(test)]
mod tests {
    use std::task::Waker;

    use super::*;
    use crate::exchange::FlagWaker;

    #[test]
    fn host_failures_map_to_transport_errors() {
        let dns = HostTransport::map_error(FetchError::Dns, "missing.test", TimeoutKind::PerCall);
        assert!(
            matches!(dns, NetError::Transport(TransportError::Dns(ref host)) if host.as_ref() == "missing.test")
        );
        assert!(matches!(
            HostTransport::map_error(FetchError::Timeout, "a.test", TimeoutKind::PerCall),
            NetError::Transport(TransportError::Timeout(TimeoutKind::PerCall))
        ));
        assert!(matches!(
            HostTransport::map_error(FetchError::Limit, "a.test", TimeoutKind::PerCall),
            NetError::Transport(TransportError::BodyTooLarge)
        ));
        assert!(matches!(
            HostTransport::map_error(FetchError::QueueFull, "a.test", TimeoutKind::PerCall),
            NetError::Transport(TransportError::Capacity)
        ));
    }

    #[test]
    fn complete_wakes_registered_waker_and_abandon_prevents_delivery() {
        let transport = HostTransport::new(1024);
        let exchange = Arc::new(Exchange::new());
        transport.exchanges.lock().insert(7, Arc::clone(&exchange));

        let flag = Arc::new(FlagWaker::new());
        let waker = Waker::from(Arc::clone(&flag));
        let mut cx = Context::from_waker(&waker);
        let mut slot = AnswerSlot {
            id: 7,
            transport: &transport,
            exchange: &exchange,
            done: false,
        };
        assert!(Pin::new(&mut slot).poll(&mut cx).is_pending());
        assert!(!flag.is_set());

        assert!(transport.complete(7, Err(FetchError::Timeout)));
        assert!(flag.is_set());
        assert!(matches!(
            Pin::new(&mut slot).poll(&mut cx),
            Poll::Ready(Err(FetchError::Timeout))
        ));

        let abandoned = Arc::new(Exchange::new());
        transport
            .exchanges
            .lock()
            .insert(42, Arc::clone(&abandoned));
        assert!(transport.abandon(42));
        assert!(!transport.complete(42, Err(FetchError::Connect)));
        assert!(!abandoned.is_completed());
    }

    #[test]
    fn aborting_fails_every_fetch_and_ignores_the_late_host_answer() {
        let transport = HostTransport::new(1024);
        let first = Arc::new(Exchange::new());
        let second = Arc::new(Exchange::new());
        transport.exchanges.lock().insert(3, Arc::clone(&first));
        transport.exchanges.lock().insert(9, Arc::clone(&second));

        let mut aborted = transport.fail_all_locally();
        aborted.fetches.sort_unstable();
        assert_eq!(aborted.fetches, vec![3, 9]);
        assert_eq!(aborted.websockets, Vec::<u64>::new());
        assert!(!transport.has_outstanding());
        assert!(first.is_completed());
        assert!(second.is_completed());

        assert!(!transport.complete(3, Err(FetchError::Timeout)));
        assert!(!transport.closed_websocket(9, true, 1000, String::new()));
    }
}
