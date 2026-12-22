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
