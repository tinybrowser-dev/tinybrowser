// https://fetch.spec.whatwg.org/#concept-request-body

use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use bytes::Bytes;
use http_body::Frame;
use rt::SyncMutex;
use tokio::sync::mpsc;

const QUEUED_CHUNKS: usize = 1;

// https://fetch.spec.whatwg.org/#concept-body-source
#[derive(Clone, Debug)]
pub enum RequestBody {
    Bytes(Bytes),
    // https://fetch.spec.whatwg.org/#concept-body-source — a null source: the body comes from a page's stream, so it cannot be sent twice.
    Stream(RequestStream),
}

impl RequestBody {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Bytes(bytes) => bytes.is_empty(),
            Self::Stream(_) => false,
        }
    }

    #[must_use]
    pub const fn has_null_source(&self) -> bool {
        matches!(self, Self::Stream(_))
    }
}

impl From<Vec<u8>> for RequestBody {
    fn from(bytes: Vec<u8>) -> Self {
        Self::Bytes(Bytes::from(bytes))
    }
}

// https://fetch.spec.whatwg.org/#fetch-controller-terminate
#[derive(Clone, Copy, Debug, thiserror::Error)]
#[error("the request body was aborted")]
pub struct RequestAborted;

pub type RequestChunk = Result<Bytes, RequestAborted>;

#[derive(Clone, Debug)]
pub struct RequestStream(Arc<SyncMutex<Option<mpsc::Receiver<RequestChunk>>>>);

#[must_use]
pub fn request_stream() -> (mpsc::Sender<RequestChunk>, RequestStream) {
    let (sender, receiver) = mpsc::channel(QUEUED_CHUNKS);
    (
        sender,
        RequestStream(Arc::new(SyncMutex::new(Some(receiver)))),
    )
}

impl RequestStream {
    #[must_use]
    pub fn is_unread(&self) -> bool {
        self.0.lock().is_some()
    }

    #[must_use]
    pub fn into_body(self) -> RequestStreamBody {
        RequestStreamBody {
            source: self,
            chunks: None,
        }
    }
}

// https://fetch.spec.whatwg.org/#concept-request-transmit-body — the stream is taken at the first poll, which comes after the connection is known to accept it.
pub struct RequestStreamBody {
    source: RequestStream,
    chunks: Option<mpsc::Receiver<RequestChunk>>,
}

impl http_body::Body for RequestStreamBody {
    type Data = Bytes;
    type Error = RequestAborted;

    fn poll_frame(
        mut self: Pin<&mut Self>,
        context: &mut Context<'_>,
    ) -> Poll<Option<Result<Frame<Bytes>, RequestAborted>>> {
        if self.chunks.is_none() {
            let chunks = self.source.0.lock().take();
            self.chunks = chunks;
        }
        let Some(chunks) = &mut self.chunks else {
            return Poll::Ready(Some(Err(RequestAborted)));
        };
        chunks
            .poll_recv(context)
            .map(|chunk| chunk.map(|chunk| chunk.map(Frame::data)))
    }
}
