// https://fetch.spec.whatwg.org/#concept-body-stream

use std::collections::HashMap;

use tokio::sync::mpsc;

use crate::protocol::{BodyRead, BodyReadCompletion, NetworkHost, StreamId, UploadId};
use crate::task_queue::RealmId;

// https://fetch.spec.whatwg.org/#concept-http-network-fetch
pub(crate) enum BodyEvent {
    Read { stream: StreamId, read: BodyRead },
    // https://fetch.spec.whatwg.org/#concept-request-transmit-body
    Upload { upload: UploadId, wants_more: bool },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BodyState {
    Reading,
    Suspended,
}

#[derive(Default)]
pub(crate) struct BodyStreams {
    open: HashMap<StreamId, BodyState>,
}

impl BodyStreams {
    pub(crate) fn read(
        &mut self,
        host: &dyn NetworkHost,
        stream: StreamId,
        completion: BodyReadCompletion,
    ) {
        self.open.insert(stream, BodyState::Reading);
        host.read_body(stream, completion);
    }

    pub(crate) fn observe(&mut self, event: &BodyEvent) {
        let BodyEvent::Read { stream, read } = event else {
            return;
        };
        match read {
            Ok(part) if !part.ended => {
                if let Some(state) = self.open.get_mut(stream) {
                    *state = BodyState::Suspended;
                }
            }
            Ok(_) | Err(_) => {
                self.open.remove(stream);
            }
        }
    }

    // https://fetch.spec.whatwg.org/#fetch-controller-abort
    pub(crate) fn cancel(&mut self, host: &dyn NetworkHost, stream: StreamId) {
        self.open.remove(&stream);
        host.cancel_stream(stream);
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#abort-a-document
    pub(crate) fn cancel_all(&mut self, host: &dyn NetworkHost) {
        for (stream, _) in self.open.drain() {
            host.cancel_stream(stream);
        }
    }

    pub(crate) fn reading_count(&self) -> usize {
        self.open
            .values()
            .filter(|state| **state == BodyState::Reading)
            .count()
    }
}

// https://fetch.spec.whatwg.org/#concept-body-stream — the bodies a document reads, and what the network reported about them since its last turn.
pub(crate) struct DocumentBodies {
    pub(crate) streams: BodyStreams,
    sender: mpsc::UnboundedSender<(RealmId, BodyEvent)>,
    events: mpsc::UnboundedReceiver<(RealmId, BodyEvent)>,
}

impl DocumentBodies {
    pub(crate) fn new() -> Self {
        let (sender, events) = mpsc::unbounded_channel();
        Self {
            streams: BodyStreams::default(),
            sender,
            events,
        }
    }

    pub(crate) fn sender(&self) -> mpsc::UnboundedSender<(RealmId, BodyEvent)> {
        self.sender.clone()
    }

    pub(crate) fn has_event(&self) -> bool {
        !self.events.is_empty()
    }

    pub(crate) fn next_event(&mut self) -> Option<(RealmId, BodyEvent)> {
        self.events.try_recv().ok()
    }
}
