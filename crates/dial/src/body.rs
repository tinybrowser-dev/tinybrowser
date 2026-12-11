// https://fetch.spec.whatwg.org/#concept-response-body

use crate::dial_failure;
use net::{DialFailure, MAX_RESPONSE_BODY_BYTES, integrity_verifies};

pub enum BodyEvent {
    Chunk(Vec<u8>),
    Done(Vec<u8>),
    DecodeError,
    Failed(DialFailure),
}

// https://fetch.spec.whatwg.org/#concept-response-body
pub enum BodyMode {
    Stream,
    Buffer { integrity: Option<String> },
}

pub struct BodyReader {
    body: net::Body,
    mode: BodyMode,
    collected: Vec<u8>,
    total: usize,
}

impl BodyReader {
    #[must_use]
    pub async fn new(response: net::Response, mode: BodyMode) -> Self {
        Self {
            body: response.into_body().await,
            mode,
            collected: Vec::new(),
            total: 0,
        }
    }

    pub async fn next(&mut self) -> BodyEvent {
        match self.body.read_chunk().await {
            Ok(Some(chunk)) => {
                self.total = self.total.saturating_add(chunk.len());
                if self.total > MAX_RESPONSE_BODY_BYTES {
                    return BodyEvent::Failed(DialFailure::Limit);
                }
                if let BodyMode::Buffer { .. } = self.mode {
                    self.collected.extend_from_slice(&chunk);
                }
                BodyEvent::Chunk(chunk)
            }
            Ok(None) => {
                if let BodyMode::Buffer {
                    integrity: Some(integrity),
                } = &self.mode
                    && !integrity_verifies(integrity, &self.collected)
                {
                    return BodyEvent::Failed(DialFailure::Connect);
                }
                BodyEvent::Done(std::mem::take(&mut self.collected))
            }
            Err(net::NetError::Decode(_)) => BodyEvent::DecodeError,
            Err(error) => BodyEvent::Failed(dial_failure(&error)),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::Arc;

    use base64::Engine as _;
    use bytes::Bytes;
    use net::{
        Agent, AgentOptions, HopBudget, Method, NetError, Request, TimeoutKind, Transport,
        TransportError, WireRequest, WireResponse, buffered_body,
    };
    use sha2::{Digest as _, Sha256};

    use super::*;

    struct FixedTransport(Bytes);

    impl Transport for FixedTransport {
        fn exchange(
            &self,
            _request: WireRequest,
            _budget: HopBudget,
        ) -> Pin<Box<dyn Future<Output = Result<WireResponse, NetError>> + Send + '_>> {
            let body = self.0.clone();
            Box::pin(async move {
                Ok(WireResponse {
                    status: 200,
                    headers: net::HeaderMap::new(),
                    body: buffered_body(body),
                    http2: false,
                    address_space: net::AddressSpace::Public,
                })
            })
        }

        fn websocket(
            &self,
            _request: net::WireWebSocketRequest,
            _budget: HopBudget,
        ) -> Pin<Box<dyn Future<Output = Result<net::WireWebSocket, NetError>> + Send + '_>>
        {
            Box::pin(async {
                Err(NetError::Transport(net::TransportError::Connect(
                    "the fixed transport has no sockets".into(),
                )))
            })
        }
    }

    async fn read_all(body: Bytes, integrity: Option<String>) -> BodyEvent {
        read_all_with_mode(body, BodyMode::Buffer { integrity }).await
    }

    async fn read_all_with_mode(body: Bytes, mode: BodyMode) -> BodyEvent {
        let agent = Agent::with_transport(
            AgentOptions::default(),
            Arc::new(FixedTransport(body)) as Arc<dyn Transport>,
        );
        let request = Request::new(
            Method::GET,
            url::Url::parse("https://example.test/res").unwrap(),
        );
        let response = agent.send(request).await.expect("send");
        let mut reader = BodyReader::new(response, mode).await;
        loop {
            match reader.next().await {
                BodyEvent::Chunk(_) => {}
                terminal => return terminal,
            }
        }
    }

    fn sha256_sri(bytes: &[u8]) -> String {
        let digest = Sha256::digest(bytes);
        format!(
            "sha256-{}",
            base64::engine::general_purpose::STANDARD.encode(digest)
        )
    }

    #[tokio::test]
    async fn body_reader_enforces_sri_and_size_cap() {
        let ok = read_all(Bytes::from_static(b"hi"), Some(sha256_sri(b"hi"))).await;
        assert!(matches!(ok, BodyEvent::Done(ref data) if data == b"hi"));

        let bad_sri = read_all(Bytes::from_static(b"hi"), Some(sha256_sri(b"ho"))).await;
        assert!(matches!(bad_sri, BodyEvent::Failed(DialFailure::Connect)));

        let oversized = Bytes::from(vec![0u8; MAX_RESPONSE_BODY_BYTES + 1]);
        let capped = read_all(oversized, None).await;
        assert!(matches!(capped, BodyEvent::Failed(DialFailure::Limit)));

        let exact = Bytes::from(vec![0u8; MAX_RESPONSE_BODY_BYTES]);
        let accepted = read_all(exact, None).await;
        assert!(
            matches!(accepted, BodyEvent::Done(ref data) if data.len() == MAX_RESPONSE_BODY_BYTES)
        );
    }

    #[tokio::test]
    async fn a_streamed_body_keeps_no_bytes() {
        let streamed = read_all_with_mode(Bytes::from_static(b"hi"), BodyMode::Stream).await;
        assert!(matches!(streamed, BodyEvent::Done(ref data) if data.is_empty()));
    }

    #[test]
    fn dial_failure_maps_every_net_error_variant() {
        let cases = [
            (
                NetError::Transport(TransportError::Dns("x".into())),
                DialFailure::Dns,
            ),
            (
                NetError::Transport(TransportError::Connect("x".into())),
                DialFailure::Connect,
            ),
            (
                NetError::Transport(TransportError::Io(std::io::Error::other("x"))),
                DialFailure::Connect,
            ),
            (
                NetError::Transport(TransportError::Tls("x".into())),
                DialFailure::Tls,
            ),
            (
                NetError::Transport(TransportError::Timeout(TimeoutKind::PerCall)),
                DialFailure::Timeout,
            ),
            (
                NetError::Transport(TransportError::Capacity),
                DialFailure::QueueFull,
            ),
            (
                NetError::Transport(TransportError::BodyTooLarge),
                DialFailure::Limit,
            ),
            (NetError::RedirectLimit, DialFailure::Limit),
            (NetError::RejectedRequest, DialFailure::Connect),
            (NetError::Decode("x".into()), DialFailure::Connect),
        ];
        for (error, expected) in cases {
            assert_eq!(dial_failure(&error), expected, "{error:?}");
        }
    }
}
