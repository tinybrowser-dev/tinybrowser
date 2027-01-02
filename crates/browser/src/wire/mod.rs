pub const MAX_BODY_CHUNK_BYTES: usize = 256 * 1024;

pub const MAX_CONTROL_BYTES: usize = 16 * 1024 * 1024;

// https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — UA-defined: a batched events message keeps this margin below the control frame cap for its envelope (assignment, generation, and the list length that postcard encodes ahead of the events).
const MAX_EVENT_BATCH_OVERHEAD_BYTES: usize = 4 * 1024;

const MAX_EVENT_BATCH_BYTES: usize = MAX_CONTROL_BYTES - MAX_EVENT_BATCH_OVERHEAD_BYTES;

pub mod command;
pub mod payload;
pub mod service;

use serde::{Deserialize, Serialize};

use crate::exchange::Frame;
pub use command::{Command, RendererRequest, ReplyPayload};
pub use payload::ReplyMismatch;
use renderer::{ExecutionTarget, FrameId, RendererEvent, StorageKey, StorageKind, WebSocketEvent};
pub use service::{
    AssignmentReleased, BrowsingContextCall, MessagingCall, NetworkCall, ScriptCacheCall,
    ServiceCall, ServicePayload, ServiceRequest, ServiceWorkerCall, StorageCall, WebSocketCall,
};

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RendererAssignmentId(u64);

impl RendererAssignmentId {
    #[must_use]
    pub fn new(raw: u64) -> Self {
        Self(raw)
    }

    #[must_use]
    pub(crate) const fn get(self) -> u64 {
        self.0
    }
}

// https://html.spec.whatwg.org/multipage/document-sequences.html#browsing-context-group
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct BrowsingContextGroupId(u64);

impl BrowsingContextGroupId {
    #[must_use]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }
}

// https://html.spec.whatwg.org/multipage/webappapis.html#integration-with-the-javascript-agent-cluster-formalism
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RendererGroup {
    BrowsingContext(BrowsingContextGroupId),
    // https://w3c.github.io/ServiceWorker/#service-worker-lifetime — a worker is not a browsing context, so it holds no browsing context group.
    ServiceWorker,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RgbaFrame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RgbaSize {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PatchRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeltaHeader {
    pub width: u32,
    pub height: u32,
    pub full_frame: bool,
    pub scroll_dx: i32,
    pub scroll_dy: i32,
    pub rects: Vec<PatchRect>,
}

impl From<renderer::RgbaImage> for RgbaFrame {
    fn from(image: renderer::RgbaImage) -> Self {
        Self {
            width: image.width,
            height: image.height,
            pixels: image.data,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum RendererCall {
    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/renderer_host/render_process_host_impl.cc — the browser learns that a pooled renderer is dead from the round trip, not from a notice that a closed link still accepts.
    Assign {
        assignment: RendererAssignmentId,
        group: RendererGroup,
    },
    Command {
        assignment: RendererAssignmentId,
        command: Command,
    },
    Response {
        response: Box<ResponseStart>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum HostNotice {
    // https://wicg.github.io/ua-client-hints/#http-ua-hints
    Hello {
        identity: Box<net::ValidIdentity>,
        js_heap_limit: renderer::JsHeapLimit,
    },
    Shutdown,
    // https://html.spec.whatwg.org/multipage/document-sequences.html#creating-a-new-auxiliary-browsing-context
    Adopt {
        assignment: RendererAssignmentId,
        opener: RendererAssignmentId,
    },
    Release {
        assignment: RendererAssignmentId,
    },
    // https://html.spec.whatwg.org/multipage/webstorage.html#concept-storage-broadcast
    StorageEvent {
        origin: StorageKey,
        kind: StorageKind,
        key: Option<String>,
        old_value: Option<String>,
        new_value: Option<String>,
        url: String,
        source: Option<(RendererAssignmentId, FrameId)>,
    },
    // https://developer.chrome.com/docs/extensions/reference/api — the browser owns extension state, so a chrome.* event arrives as a typed notice addressed to one context.
    ExtensionEvent {
        extension: ::extensions::ExtensionId,
        target: RendererAssignmentId,
        // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-sendMessage — a message addressed to one frame reaches only that frame's document.
        frame: Option<FrameId>,
        event: ::extensions::ExtensionApiEvent,
    },
    BroadcastMessage {
        origin: StorageKey,
        name: String,
        payload: String,
        source: Option<(RendererAssignmentId, u64)>,
    },
    RegisterFont {
        bytes: Vec<u8>,
    },
    // https://websockets.spec.whatwg.org/#feedback-from-the-protocol
    WebSocketEvent {
        assignment: RendererAssignmentId,
        target: renderer::WebSocketTarget,
        id: renderer::WebSocketId,
        event: WebSocketEvent,
    },
    // https://w3c.github.io/ServiceWorker/#serviceworkerregistration-interface
    ServiceWorker(ServiceWorkerNotice),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResponseStart {
    pub assignment: RendererAssignmentId,
    pub frame: FrameId,
    pub generation: u64,
    pub head: renderer::ResponseHead,
    pub tab: renderer::TabState,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct BrowserCall {
    pub assignment: RendererAssignmentId,
    pub call: ServiceCall,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RendererReply {
    pub assignment: RendererAssignmentId,
    pub reply: ReplyPayload,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum RendererNotice {
    Ready,
    StartupFailed {
        message: String,
    },
    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — one page turn can queue many events; batching them keeps a flood from filling the bounded renderer queue.
    Events {
        assignment: RendererAssignmentId,
        generation: u64,
        events: Vec<(FrameId, RendererEvent)>,
    },
    WaiterSettled {
        assignment: RendererAssignmentId,
        id: u64,
        value: renderer::RemoteValue,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-screencastFrame
    ScreencastFrame {
        assignment: RendererAssignmentId,
        frame: renderer::ScreencastFrame,
    },
}

// https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — one page turn can queue many events, so a flood becomes several bounded frames instead of one frame the carrier refuses: anything over the control cap is dropped when only an inspector sees it, and sent alone otherwise so the oversized message is reported rather than silently taking a state event with it.
pub(crate) fn event_batches(
    events: Vec<(FrameId, RendererEvent)>,
) -> Vec<Vec<(FrameId, RendererEvent)>> {
    event_batches_bounded(events, MAX_EVENT_BATCH_BYTES)
}

fn event_batches_bounded(
    events: Vec<(FrameId, RendererEvent)>,
    max_bytes: usize,
) -> Vec<Vec<(FrameId, RendererEvent)>> {
    let mut batches: Vec<Vec<(FrameId, RendererEvent)>> = Vec::new();
    let mut batch: Vec<(FrameId, RendererEvent)> = Vec::new();
    let mut bytes = 0;
    for event in events {
        let Ok(encoded) = postcard::to_allocvec(&event) else {
            continue;
        };
        let cost = encoded.len();
        if cost > max_bytes {
            if !event.1.is_diagnostic() {
                if !batch.is_empty() {
                    batches.push(std::mem::take(&mut batch));
                    bytes = 0;
                }
                batches.push(vec![event]);
            }
            continue;
        }
        if !batch.is_empty() && bytes + cost > max_bytes {
            batches.push(std::mem::take(&mut batch));
            bytes = 0;
        }
        bytes += cost;
        batch.push(event);
    }
    if !batch.is_empty() {
        batches.push(batch);
    }
    batches
}

pub(crate) type ToRenderer = Frame<RendererCall, ServicePayload, HostNotice>;

pub(crate) type FromRenderer = Frame<BrowserCall, RendererReply, RendererNotice>;

// https://w3c.github.io/ServiceWorker/#service-worker-registration-lifetime
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum ServiceWorkerTarget {
    // https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm
    Worker {
        assignment: RendererAssignmentId,
        client: Option<ExecutionTarget>,
    },
    // https://w3c.github.io/ServiceWorker/#update-worker-state-algorithm — the renderer fans a registration change out to every document it hosts.
    Registration,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ServiceWorkerNotice {
    pub target: ServiceWorkerTarget,
    pub event: service_workers::ServiceWorkerEvent,
}
