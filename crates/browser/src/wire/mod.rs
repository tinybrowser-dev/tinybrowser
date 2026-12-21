pub const MAX_BODY_CHUNK_BYTES: usize = 256 * 1024;

pub const MAX_CONTROL_BYTES: usize = 16 * 1024 * 1024;

// https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — UA-defined: a batched events message keeps this margin below the control frame cap for its envelope (assignment, generation, and the list length that postcard encodes ahead of the events).
const MAX_EVENT_BATCH_OVERHEAD_BYTES: usize = 4 * 1024;

const MAX_EVENT_BATCH_BYTES: usize = MAX_CONTROL_BYTES - MAX_EVENT_BATCH_OVERHEAD_BYTES;

use serde::{Deserialize, Serialize};
use url::Url;

use crate::exchange::{Frame, RequestId};
use crate::extension::ExtensionApiReplyExt;
use renderer::{
    DialFailure, DialOutcome, DialRequest, EntryId, FrameId, NavigationPayload, NavigationSource,
    OpenerPolicy, PostedMessage, RemoteValue, RendererEvent, SerializedOrigin, StorageChange,
    StorageError, StorageKey, StorageKind, StreamId, TabError, TargetName, WebSocketEvent,
    WebSocketPayload, WindowId,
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

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Command {
    ExecuteScript {
        frame: FrameId,
        source: renderer::ScriptSource,
        timeout_ms: Option<u64>,
    },
    // https://developer.chrome.com/docs/extensions/reference/api/scripting#method-insertCSS — the browser names the insertion so a later removeCSS from any target frame can withdraw it.
    InsertContentCss {
        frame: FrameId,
        id: u64,
        css: String,
        origin: ::extensions::StyleOrigin,
    },
    RemoveContentCss {
        frame: FrameId,
        id: u64,
    },
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — an inspector reaches an extension worker by the browser's worker id, which has no frame
    ExecuteServiceWorkerScript {
        worker: u64,
        source: renderer::ScriptSource,
        timeout_ms: Option<u64>,
    },
    // https://tc39.es/ecma262/#sec-tostring
    Evaluate {
        frame: FrameId,
        source: String,
    },
    Screenshot {
        frame: FrameId,
        request: renderer::ScreenshotRequest,
    },
    Screencast(ScreencastCommand),
    Render {
        frame: FrameId,
        request: renderer::RenderRequest,
    },
    DocumentGeneration {
        frame: FrameId,
    },
    WaitForJs {
        id: u64,
        frame: FrameId,
        source: renderer::ScriptSource,
    },
    CancelWait {
        id: u64,
    },
    WindowMessage(renderer::PostedMessage),
    HistoryTraverse {
        url: String,
        history: renderer::HistorySnapshot,
    },
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate-to-a-fragment
    NavigateFragment {
        url: String,
    },
    HistoryTraverseFrame {
        frame: FrameId,
        entry: EntryId,
        url: String,
        history: renderer::HistorySnapshot,
        same_document: bool,
        reload: bool,
    },
    HistoryEvicted {
        entries: Vec<EntryId>,
    },
    SetHistory {
        frame: FrameId,
        history: renderer::HistorySnapshot,
    },
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#stop-document-loading
    StopLoading {
        frame: FrameId,
    },
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
    PromptToUnload {
        frame: FrameId,
    },
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
    NavigateFrame {
        frame: FrameId,
        url: String,
    },
    AddInitScript {
        id: u64,
        source: Box<renderer::ScriptSource>,
        // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-addScriptToEvaluateOnNewDocument
        timing: renderer::ScriptInstallTiming,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding
    AddBinding {
        name: String,
        timing: renderer::ScriptInstallTiming,
    },
    RemoveInitScript {
        id: u64,
    },
    SetViewport {
        frame: FrameId,
        viewport: renderer::Viewport,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setUserAgentOverride
    SetIdentity {
        identity: Box<net::ValidIdentity>,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setTimezoneOverride
    SetTimeZone {
        time_zone: renderer::Override<renderer::TimeZone>,
    },
    // https://tc39.es/ecma262/#sec-math.random
    ReseedRandom {
        seed: u64,
    },
    // https://w3c.github.io/webdriver-bidi/#module-emulation
    SetEmulation {
        emulation: Box<renderer::Emulation>,
    },
    // https://html.spec.whatwg.org/multipage/interaction.html#system-visibility-state
    SetPageState {
        state: renderer::PageState,
    },
    ContentSize {
        frame: FrameId,
    },
    DocumentState {
        frame: FrameId,
    },
    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loops
    ScheduleState,
    Dom {
        frame: FrameId,
        request: renderer::DomRequest,
    },
    // https://html.spec.whatwg.org/multipage/input.html#common-input-element-apis:show-the-picker,-if-applicable
    CancelFilePicker {
        frame: FrameId,
        picker: u64,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ScreencastCommand {
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast
    Start {
        options: renderer::ScreencastOptions,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-stopScreencast
    Stop,
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-screencastFrameAck
    FrameAck {
        session_id: u64,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Reply {
    Unit(Result<(), TabError>),
    Value(Result<RemoteValue, TabError>),
    Text(Result<String, TabError>),
    Screenshot { result: Result<u32, TabError> },
    Rgba { result: Result<RgbaSize, TabError> },
    Generation(Result<u64, TabError>),
    ContentSize(Result<(f32, f32), TabError>),
    DocumentState(Result<renderer::DocumentLoadState, TabError>),
    ScheduleState(Result<renderer::ScheduleState, TabError>),
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
    UnloadCheck(Result<renderer::protocol::UnloadCheck, TabError>),
    Dom(Result<Box<renderer::DomReply>, TabError>),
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
    },
    Shutdown,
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
    pub reply: Reply,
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

pub(crate) type ToRenderer = Frame<RendererCall, ServiceReply, HostNotice>;

pub(crate) type FromRenderer = Frame<BrowserCall, RendererReply, RendererNotice>;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ServiceCall {
    Network(NetworkCall),
    Storage(StorageCall),
    BrowsingContext(BrowsingContextCall),
    Messaging(MessagingCall),
    WebSocket(WebSocketCall),
    // https://developer.chrome.com/docs/extensions/reference/api — the caller context and frame name the extension identity, which the browser validates.
    Extension {
        context: ::extensions::ExtensionContext,
        frame: FrameId,
        call: ::extensions::ExtensionApiCall,
    },
    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts — the renderer asks the browser which declared scripts a document runs, naming the URL it committed for a document the browser did not commit itself.
    ContentScripts {
        frame: FrameId,
        url: url::Url,
    },
    ServiceWorker(ServiceWorkerCall),
}

// https://websockets.spec.whatwg.org/#the-websocket-interface
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum WebSocketCall {
    // https://websockets.spec.whatwg.org/#concept-websocket-establish
    Open(Box<WebSocketOpen>),
    // https://websockets.spec.whatwg.org/#dom-websocket-send
    Send {
        id: renderer::WebSocketId,
        payload: WebSocketPayload,
    },
    // https://websockets.spec.whatwg.org/#dom-websocket-close
    Close {
        id: renderer::WebSocketId,
        code: u16,
        reason: String,
    },
    // https://websockets.spec.whatwg.org/#close-the-websocket
    Cancel {
        id: renderer::WebSocketId,
    },
}

// https://websockets.spec.whatwg.org/#concept-websocket-establish
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WebSocketOpen {
    pub id: renderer::WebSocketId,
    pub target: renderer::WebSocketTarget,
    pub url: Url,
    // https://fetch.spec.whatwg.org/#concept-request-origin
    pub initiator: renderer::SerializedOrigin,
    pub protocols: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum NetworkCall {
    Dial(Box<DialRequest>),
    CancelDial { id: RequestId },
    DialRead { id: StreamId },
    CancelStream { id: StreamId },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum StorageCall {
    Get {
        kind: StorageKind,
        origin: SerializedOrigin,
        key: String,
    },
    Keys {
        kind: StorageKind,
        origin: SerializedOrigin,
    },
    Set {
        kind: StorageKind,
        origin: SerializedOrigin,
        url: String,
        key: String,
        value: String,
        source: FrameId,
    },
    Remove {
        kind: StorageKind,
        origin: SerializedOrigin,
        url: String,
        key: String,
        source: FrameId,
    },
    Clear {
        kind: StorageKind,
        origin: SerializedOrigin,
        url: String,
        source: FrameId,
    },
    RemoteSessionGet {
        window: WindowId,
        origin: SerializedOrigin,
        key: String,
    },
    CookieGet {
        url: String,
        partition_key: Option<String>,
    },
    CookieSet {
        value: String,
        url: String,
        partition_key: Option<String>,
    },
    CookieStoreGet {
        url: String,
        partition_key: Option<String>,
    },
    CookieStoreSet {
        write: net::ScriptCookieWrite,
        url: String,
        partition_key: Option<String>,
    },
    BlobCreate {
        scope: u64,
        origin: SerializedOrigin,
        #[serde(with = "net::wire_bytes::vec_u8")]
        contents: Vec<u8>,
        content_type: String,
    },
    BlobResolve {
        scope: u64,
        origin: SerializedOrigin,
        url: String,
    },
    BlobRevoke {
        scope: u64,
        origin: SerializedOrigin,
        url: String,
    },
    BlobUnload {
        scope: u64,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum BrowsingContextCall {
    WindowOpen {
        url: Option<Url>,
        // https://html.spec.whatwg.org/multipage/document-sequences.html#the-rules-for-choosing-a-navigable
        target: TargetName,
        opener: OpenerPolicy,
        // https://w3c.github.io/webappsec-fetch-metadata/#abstract-opdef-set-site
        // https://w3c.github.io/webappsec-referrer-policy/#determine-requests-referrer
        // https://html.spec.whatwg.org/multipage/browsers.html#sandboxing
        source: NavigationSource,
        // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#submit-as-entity-body
        payload: NavigationPayload,
    },
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-name
    WindowName {
        change: renderer::NameChange,
    },
    NavigateNamed {
        name: renderer::ContextName,
        url: Option<Url>,
        opener: OpenerPolicy,
        source: NavigationSource,
        payload: NavigationPayload,
    },
    NavigateTopLevel {
        url: Url,
        source: NavigationSource,
        payload: NavigationPayload,
    },
    // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-creation-sandboxing-flags
    FrameCreated {
        frame: FrameId,
        parent: FrameId,
        kind: renderer::FrameKind,
        sandbox: renderer::SandboxFlags,
    },
    FrameDestroyed {
        frame: FrameId,
    },
    WindowClose {
        window: WindowId,
    },
    Opener,
    WindowMessage {
        window: WindowId,
        message: PostedMessage,
    },
    // https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#simple-dialogs
    UserPrompt {
        frame: FrameId,
        kind: renderer::PromptKind,
        message: String,
        default_value: Option<String>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum MessagingCall {
    BroadcastPost {
        origin: SerializedOrigin,
        name: String,
        payload: String,
        channel: u64,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct BodyChunk(#[serde(with = "net::wire_bytes::vec_u8")] Vec<u8>);

impl BodyChunk {
    pub(crate) fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    pub(crate) fn into_bytes(self) -> Vec<u8> {
        self.0
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ServiceReply {
    Dial(Box<Result<DialOutcome, DialFailure>>),
    StreamChunk(Result<Option<BodyChunk>, DialFailure>),
    Cookie(String),
    CookieStore(Vec<renderer::ScriptCookie>),
    StorageValue(Option<String>),
    StorageKeys(Vec<String>),
    StorageChanged(Result<Option<StorageChange>, StorageError>),
    BlobUrl(Option<String>),
    Blob(Option<renderer::BlobRecord>),
    Window(Option<WindowId>),
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
    OpenedWindow(Option<renderer::OpenedWindow>),
    Prompt(renderer::PromptOutcome),
    Extension(::extensions::ExtensionApiReply),
    ContentScripts(Vec<::extensions::ContentScriptInjection>),
    ServiceWorker(ServiceWorkerReply),
    Unit,
}

impl ServiceReply {
    #[must_use]
    pub fn benign(call: &ServiceCall) -> Self {
        match call {
            ServiceCall::Network(NetworkCall::Dial(_)) => {
                ServiceReply::Dial(Box::new(Err(DialFailure::Connect)))
            }
            ServiceCall::Network(NetworkCall::DialRead { .. }) => {
                ServiceReply::StreamChunk(Err(DialFailure::Connect))
            }
            ServiceCall::Storage(StorageCall::CookieGet { .. }) => {
                ServiceReply::Cookie(String::new())
            }
            ServiceCall::Storage(StorageCall::CookieStoreGet { .. }) => {
                ServiceReply::CookieStore(Vec::new())
            }
            ServiceCall::Network(
                NetworkCall::CancelDial { .. } | NetworkCall::CancelStream { .. },
            )
            | ServiceCall::Storage(
                StorageCall::CookieSet { .. }
                | StorageCall::CookieStoreSet { .. }
                | StorageCall::BlobRevoke { .. }
                | StorageCall::BlobUnload { .. },
            )
            | ServiceCall::Messaging(MessagingCall::BroadcastPost { .. })
            | ServiceCall::WebSocket(
                WebSocketCall::Open(_)
                | WebSocketCall::Send { .. }
                | WebSocketCall::Close { .. }
                | WebSocketCall::Cancel { .. },
            )
            | ServiceCall::ServiceWorker(
                ServiceWorkerCall::SkipWaiting { .. }
                | ServiceWorkerCall::ClientMessage { .. }
                | ServiceWorkerCall::ScriptLoaded { .. }
                | ServiceWorkerCall::InstallFinished { .. }
                | ServiceWorkerCall::ActivateFinished { .. }
                | ServiceWorkerCall::WorkerStopped { .. }
                | ServiceWorkerCall::ExtensionEventDispatched { .. }
                | ServiceWorkerCall::FocusFrame { .. },
            )
            | ServiceCall::BrowsingContext(
                BrowsingContextCall::WindowClose { .. }
                | BrowsingContextCall::WindowMessage { .. }
                | BrowsingContextCall::WindowName { .. }
                | BrowsingContextCall::NavigateTopLevel { .. }
                | BrowsingContextCall::FrameCreated { .. }
                | BrowsingContextCall::FrameDestroyed { .. },
            ) => ServiceReply::Unit,
            ServiceCall::Storage(
                StorageCall::Get { .. } | StorageCall::RemoteSessionGet { .. },
            ) => ServiceReply::StorageValue(None),
            ServiceCall::Storage(StorageCall::Keys { .. }) => ServiceReply::StorageKeys(Vec::new()),
            ServiceCall::Storage(
                StorageCall::Set { .. } | StorageCall::Remove { .. } | StorageCall::Clear { .. },
            ) => ServiceReply::StorageChanged(Ok(None)),
            ServiceCall::Storage(StorageCall::BlobCreate { .. }) => ServiceReply::BlobUrl(None),
            ServiceCall::Storage(StorageCall::BlobResolve { .. }) => ServiceReply::Blob(None),
            ServiceCall::BrowsingContext(
                BrowsingContextCall::NavigateNamed { .. } | BrowsingContextCall::Opener,
            ) => ServiceReply::Window(None),
            ServiceCall::BrowsingContext(BrowsingContextCall::WindowOpen { .. }) => {
                ServiceReply::OpenedWindow(None)
            }
            ServiceCall::BrowsingContext(BrowsingContextCall::UserPrompt { .. }) => {
                ServiceReply::Prompt(renderer::PromptOutcome::Dismissed)
            }
            ServiceCall::Extension { .. } => ServiceReply::Extension(
                ::extensions::ExtensionApiReply::error("extension APIs are unavailable"),
            ),
            ServiceCall::ContentScripts { .. } => ServiceReply::ContentScripts(Vec::new()),
            ServiceCall::ServiceWorker(
                ServiceWorkerCall::Claim { .. }
                | ServiceWorkerCall::GetRegistration { .. }
                | ServiceWorkerCall::PortPost { .. }
                | ServiceWorkerCall::PostMessage { .. },
            ) => ServiceReply::ServiceWorker(ServiceWorkerReply::Unit),
            ServiceCall::ServiceWorker(ServiceWorkerCall::GetRegistrations { .. }) => {
                ServiceReply::ServiceWorker(ServiceWorkerReply::Registrations(Vec::new()))
            }
            ServiceCall::ServiceWorker(
                ServiceWorkerCall::Register { .. }
                | ServiceWorkerCall::Update { .. }
                | ServiceWorkerCall::Unregister { .. },
            ) => ServiceReply::ServiceWorker(ServiceWorkerReply::Error(
                service_workers::JobError::NotFound,
            )),
            ServiceCall::ServiceWorker(
                ServiceWorkerCall::ClientCreated { .. }
                | ServiceWorkerCall::WorkerClientCreated { .. },
            ) => ServiceReply::ServiceWorker(ServiceWorkerReply::ClientCreated(None)),
            ServiceCall::ServiceWorker(ServiceWorkerCall::Clients { .. }) => {
                ServiceReply::ServiceWorker(ServiceWorkerReply::Clients(Vec::new()))
            }
            ServiceCall::ServiceWorker(
                ServiceWorkerCall::PortRegister { .. }
                | ServiceWorkerCall::WorkerPortRegister { .. },
            ) => ServiceReply::ServiceWorker(ServiceWorkerReply::PortRegistered(None)),
        }
    }
}

// https://w3c.github.io/ServiceWorker/#serviceworkercontainer-interface
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ServiceWorkerCall {
    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-register
    Register {
        frame: FrameId,
        script_url: String,
        scope: Option<String>,
        worker_type: service_workers::WorkerType,
        update_via_cache: service_workers::UpdateViaCache,
        client_url: String,
    },
    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-getRegistration
    GetRegistration {
        frame: FrameId,
        client_url: String,
    },
    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-getRegistrations
    GetRegistrations {
        frame: FrameId,
        client_url: String,
    },
    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-update
    Update {
        frame: FrameId,
        scope: String,
        client_url: String,
    },
    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-unregister
    Unregister {
        frame: FrameId,
        scope: String,
        client_url: String,
    },
    // https://w3c.github.io/ServiceWorker/#service-worker-postmessage
    PostMessage {
        frame: FrameId,
        scope: String,
        data: String,
        client_url: String,
        ports: Vec<String>,
        worker_id: Option<u64>,
    },
    // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport
    PortRegister {
        frame: FrameId,
        client_url: String,
        endpoint: Option<u64>,
    },
    // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport
    WorkerPortRegister {
        worker: u64,
        client: service_workers::ClientId,
        endpoint: Option<u64>,
    },
    // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport
    PortPost {
        token: String,
        data: String,
    },
    // https://w3c.github.io/ServiceWorker/#service-worker-global-scope-skipwaiting
    SkipWaiting {
        worker: u64,
    },
    // https://w3c.github.io/ServiceWorker/#client-postmessage
    ClientMessage {
        worker: u64,
        client: service_workers::ClientId,
        data: String,
        ports: Vec<String>,
    },
    // https://w3c.github.io/ServiceWorker/#update-algorithm — step 8
    ScriptLoaded {
        worker: u64,
        loaded: bool,
    },
    // https://w3c.github.io/ServiceWorker/#installation-algorithm — steps 10-21
    InstallFinished {
        worker: u64,
        success: bool,
    },
    // https://w3c.github.io/ServiceWorker/#activation-algorithm — step 11
    ActivateFinished {
        worker: u64,
    },
    // https://w3c.github.io/ServiceWorker/#terminate-service-worker-algorithm
    WorkerStopped {
        worker: u64,
    },
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — the renderer reports that a queued extension task reached the worker, and the browser restarts the idle timer then
    ExtensionEventDispatched {
        worker: u64,
    },
    // https://w3c.github.io/ServiceWorker/#service-worker-client-concept
    ClientCreated {
        frame: FrameId,
        client_url: String,
        frame_type: String,
        focused: bool,
        visibility_state: String,
    },
    // https://w3c.github.io/ServiceWorker/#clients-matchall
    Clients {
        worker: u64,
        include_uncontrolled: bool,
        client_type: Option<String>,
    },
    // https://w3c.github.io/ServiceWorker/#service-worker-client-concept
    WorkerClientCreated {
        frame: FrameId,
        client_url: String,
        client_type: String,
    },
    // https://w3c.github.io/ServiceWorker/#clients-claim-algorithm
    Claim {
        worker: u64,
    },
    // https://html.spec.whatwg.org/multipage/interaction.html#dom-window-focus
    FocusFrame {
        frame: FrameId,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ServiceWorkerReply {
    // https://w3c.github.io/ServiceWorker/#register-algorithm — step 5
    Resolved(service_workers::RegistrationSnapshot),
    // https://w3c.github.io/ServiceWorker/#register-algorithm — step 6
    Queued { job: u64 },
    Registration(Option<service_workers::RegistrationSnapshot>),
    Registrations(Vec<service_workers::RegistrationSnapshot>),
    Posted,
    Unit,
    Error(service_workers::JobError),
    ClientCreated(Option<service_workers::RegisteredClient>),
    Clients(Vec<service_workers::ClientInfo>),
    PortRegistered(Option<String>),
}

// https://w3c.github.io/ServiceWorker/#service-worker-registration-lifetime
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum ServiceWorkerTarget {
    // https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm
    Worker {
        assignment: RendererAssignmentId,
        frame: Option<FrameId>,
    },
    // https://w3c.github.io/ServiceWorker/#update-worker-state-algorithm — the renderer fans a registration change out to every document it hosts.
    Registration,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ServiceWorkerNotice {
    pub target: ServiceWorkerTarget,
    pub event: service_workers::ServiceWorkerEvent,
}

#[cfg(test)]
mod tests {
    use super::event_batches_bounded;
    use renderer::{BrowserEvent, ConsoleLevel, FrameId, RendererEvent};

    fn console(index: u64, bytes: usize) -> (FrameId, RendererEvent) {
        (
            FrameId::MAIN,
            RendererEvent::Browser(BrowserEvent::Console {
                level: ConsoleLevel::Log,
                args: format!("{index}{}", "x".repeat(bytes)),
                stack: Vec::new(),
                world: None,
            }),
        )
    }

    #[test]
    fn a_flood_splits_into_frames_that_each_fit_one_control_frame() {
        let limit = 1024;
        let events: Vec<_> = (0..16).map(|index| console(index, 200)).collect();
        let batches = event_batches_bounded(events.clone(), limit);
        assert!(
            batches.len() > 1,
            "a batch whose payload exceeds the limit must split, not fail publish"
        );
        assert_eq!(
            batches.iter().map(Vec::len).sum::<usize>(),
            events.len(),
            "splitting must keep every event that fits"
        );
        for batch in &batches {
            let encoded = postcard::to_allocvec(&batch).expect("encoded batch");
            assert!(
                encoded.len() <= limit,
                "a batch of {} entries encodes to {} bytes",
                batch.len(),
                encoded.len()
            );
        }
    }

    #[test]
    fn a_diagnostic_event_over_the_limit_is_dropped_and_a_state_event_kept_alone() {
        let limit = 64;
        let batches = event_batches_bounded(
            vec![
                console(0, 4),
                console(1, 4096),
                (FrameId::MAIN, RendererEvent::Browser(BrowserEvent::Load)),
            ],
            limit,
        );
        assert_eq!(
            batches.iter().map(Vec::len).sum::<usize>(),
            2,
            "only the oversized console message is dropped"
        );
        assert!(
            batches
                .iter()
                .flatten()
                .any(|(_, event)| matches!(event, RendererEvent::Browser(BrowserEvent::Load)))
        );
    }
}
