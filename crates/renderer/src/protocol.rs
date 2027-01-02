use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde::{Deserialize, Serialize};
use url::Url;

pub use crate::emulation::{MediaFeature, MediaFeatureValue, MediaKeyword, MediaMatch};
pub use crate::time_zone::{InvalidTimeZone, TimeZone};

pub use net::fetch::{
    BodyDelivery, BodyPart, CorsMode, CorsRequest, DialFailure, DialKind, DialOutcome, DialRequest,
    ExecutionTarget, FrameId, MAX_RESPONSE_BODY_BYTES, ReferrerRequest, RequestCache,
    RequestInitiator, RequestPolicy, ResponseBody, SandboxFlag, SandboxFlags, SerializedOrigin,
    StreamId, UploadId, UploadPart, WorkerId, cross_origin_credentials,
};
pub use webstorage::{
    BlobRecord, BlobRequester, STORAGE_QUOTA_BYTES, StorageChange, StorageError, StorageKey,
    StorageKind,
};

use net::cors::CrossOrigin;
pub use service_workers::{ClientId, ServiceWorkerClient};
use service_workers::{
    ClientInfo, JobError, RegisteredClient, RegistrationSnapshot, UpdateViaCache, WorkerType,
};

// https://websockets.spec.whatwg.org/#the-websocket-interface
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct WebSocketId(pub u64);

// https://websockets.spec.whatwg.org/#the-websocket-interface — delivery stays in the realm that created the socket, which is a frame realm or a worker global.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, Serialize, Deserialize)]
pub enum WebSocketTarget {
    Document { frame: FrameId, realm: u64 },
    Worker { worker: WorkerId },
}

// https://websockets.spec.whatwg.org/#data-frames
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum WebSocketPayload {
    Text(String),
    Binary(#[serde(with = "net::wire_bytes::vec_u8")] Vec<u8>),
}

// https://websockets.spec.whatwg.org/#the-websocket-interface
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum WebSocketEvent {
    // https://websockets.spec.whatwg.org/#feedback-from-the-protocol
    Open {
        protocol: Option<String>,
        extensions: String,
    },
    // https://websockets.spec.whatwg.org/#receiving-a-message
    Message(WebSocketPayload),
    // https://websockets.spec.whatwg.org/#dom-websocket-bufferedamount
    Sent {
        bytes: u64,
    },
    // https://websockets.spec.whatwg.org/#feedback-from-the-protocol
    Fail,
    // https://websockets.spec.whatwg.org/#feedback-from-the-protocol
    Close {
        code: u16,
        reason: String,
        clean: bool,
    },
}

// https://websockets.spec.whatwg.org/#concept-websocket-establish
#[derive(Clone, Debug)]
pub struct WebSocketOpenRequest {
    pub id: WebSocketId,
    pub target: WebSocketTarget,
    pub url: Url,
    // https://fetch.spec.whatwg.org/#concept-request-origin
    pub initiator: SerializedOrigin,
    // https://www.w3.org/TR/mixed-content/#categorize-settings-object
    pub ancestor_restricts_mixed_content: bool,
    pub protocols: Vec<String>,
}

// https://html.spec.whatwg.org/multipage/urls-and-fetching.html#cors-settings-attributes
#[must_use]
pub fn cross_origin(setting: Option<::dom::request::CorsSetting>) -> Option<CrossOrigin> {
    setting.map(|setting| match setting {
        ::dom::request::CorsSetting::Anonymous => CrossOrigin::Anonymous,
        ::dom::request::CorsSetting::UseCredentials => CrossOrigin::UseCredentials,
    })
}

// https://html.spec.whatwg.org/multipage/urls-and-fetching.html#referrer-policy-attribute
#[must_use]
pub fn referrer_policy(policy: ::dom::request::ReferrerPolicy) -> net::ReferrerPolicy {
    match policy {
        ::dom::request::ReferrerPolicy::NoReferrer => net::ReferrerPolicy::NoReferrer,
        ::dom::request::ReferrerPolicy::NoReferrerWhenDowngrade => {
            net::ReferrerPolicy::NoReferrerWhenDowngrade
        }
        ::dom::request::ReferrerPolicy::Origin => net::ReferrerPolicy::Origin,
        ::dom::request::ReferrerPolicy::OriginWhenCrossOrigin => {
            net::ReferrerPolicy::OriginWhenCrossOrigin
        }
        ::dom::request::ReferrerPolicy::SameOrigin => net::ReferrerPolicy::SameOrigin,
        ::dom::request::ReferrerPolicy::StrictOrigin => net::ReferrerPolicy::StrictOrigin,
        ::dom::request::ReferrerPolicy::StrictOriginWhenCrossOrigin => {
            net::ReferrerPolicy::StrictOriginWhenCrossOrigin
        }
        ::dom::request::ReferrerPolicy::UnsafeUrl => net::ReferrerPolicy::UnsafeUrl,
    }
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#shared-history-push/replace-state-steps — UA-defined limits (128 steps, 640 KiB state, 64 KiB URL).
pub const MAX_HISTORY_STEPS: usize = 128;
pub const MAX_HISTORY_STATE_BYTES: usize = 640 * 1024;
pub const MAX_HISTORY_URL_BYTES: usize = 64 * 1024;

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#session-history
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct EntryId(u64);

impl EntryId {
    #[must_use]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct WindowId(u64);

impl WindowId {
    #[must_use]
    pub fn new(raw: u64) -> Self {
        Self(raw)
    }

    #[must_use]
    pub fn get(self) -> u64 {
        self.0
    }
}

// https://w3c.github.io/webdriver-bidi/#command-script-evaluate — only explicit driver evaluations bypass page CSP; internal helpers use `ScriptSource::BrowserStrict`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DriverScript<T = String>(T);

impl<T> DriverScript<T> {
    #[must_use]
    pub const fn new(source: T) -> Self {
        Self(source)
    }

    #[must_use]
    pub fn into_inner(self) -> T {
        self.0
    }
}

impl DriverScript {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    #[must_use]
    pub fn as_ref(&self) -> DriverScript<&str> {
        DriverScript(&self.0)
    }
}

impl<'a> DriverScript<&'a str> {
    #[must_use]
    pub const fn as_str(self) -> &'a str {
        self.0
    }

    #[must_use]
    pub fn into_owned(self) -> DriverScript {
        DriverScript(self.0.to_owned())
    }
}

// https://w3c.github.io/webdriver-bidi/#command-script-addPreloadScript
// https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-ScriptIdentifier
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum InitScriptId {
    Context(u64),
    Tab(u64),
}

pub type InitScript = (InitScriptId, std::sync::Arc<ScriptSource>);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScriptSource<T = String> {
    Page(T),
    DriverEval(DriverScript<T>),
    BrowserStrict(T),
    Isolated {
        world: T,
        source: T,
    },
    // https://developer.chrome.com/docs/extensions/reference/api/scripting#type-ExecutionWorld — ISOLATED names the extension's content script world, which the browser may create before any declaration ran.
    ExtensionIsolated {
        extension: extensions::ExtensionId,
        world: T,
        source: T,
    },
    // https://developer.chrome.com/docs/extensions/reference/api/userScripts — a user script world is separate from the content script world, and a registered world id names its own.
    ExtensionUserScript {
        extension: extensions::ExtensionId,
        world: T,
        source: T,
    },
}

impl ScriptSource {
    #[must_use]
    pub fn as_ref(&self) -> ScriptSource<&str> {
        match self {
            Self::Page(source) => ScriptSource::Page(source),
            Self::DriverEval(source) => ScriptSource::DriverEval(source.as_ref()),
            Self::BrowserStrict(source) => ScriptSource::BrowserStrict(source),
            Self::Isolated { world, source } => ScriptSource::Isolated { world, source },
            Self::ExtensionIsolated {
                extension,
                world,
                source,
            } => ScriptSource::ExtensionIsolated {
                extension: *extension,
                world,
                source,
            },
            Self::ExtensionUserScript {
                extension,
                world,
                source,
            } => ScriptSource::ExtensionUserScript {
                extension: *extension,
                world,
                source,
            },
        }
    }
}

impl ScriptSource<&str> {
    #[must_use]
    pub fn into_owned(self) -> ScriptSource {
        match self {
            Self::Page(source) => ScriptSource::Page(source.to_owned()),
            Self::DriverEval(source) => ScriptSource::DriverEval(source.into_owned()),
            Self::BrowserStrict(source) => ScriptSource::BrowserStrict(source.to_owned()),
            Self::Isolated { world, source } => ScriptSource::Isolated {
                world: world.to_owned(),
                source: source.to_owned(),
            },
            Self::ExtensionIsolated {
                extension,
                world,
                source,
            } => ScriptSource::ExtensionIsolated {
                extension,
                world: world.to_owned(),
                source: source.to_owned(),
            },
            Self::ExtensionUserScript {
                extension,
                world,
                source,
            } => ScriptSource::ExtensionUserScript {
                extension,
                world: world.to_owned(),
                source: source.to_owned(),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TabError {
    InvalidUrl { spec: String },
    UnknownFrame { frame: u64 },
    // https://html.spec.whatwg.org/multipage/workers.html#the-worker's-lifetime
    UnknownWorker { worker: u64 },
    UnknownHistoryEntry { entry: u64 },
    HistoryImport { message: String },
    Script(ScriptFailure),
    ActorStopped,
    RendererCrashed,
    RendererUnavailable { message: String },
    RequestTimedOut { elapsed: std::time::Duration },
    ResourceLimit { resource: ResourceLimit },
    Render { message: String },
    Dom { message: String },
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
    NavigationCanceled,
    ProtocolMismatch { message: String },
    // https://w3c.github.io/webdriver-bidi/#command-script-removePreloadScript
    ForeignInitScript { id: InitScriptId },
}

impl fmt::Display for TabError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUrl { spec } => write!(f, "invalid url: {spec}"),
            Self::UnknownFrame { frame } => write!(f, "unknown frame: {frame}"),
            Self::UnknownWorker { worker } => write!(f, "unknown worker: {worker}"),
            Self::UnknownHistoryEntry { entry } => write!(f, "unknown history entry: {entry}"),
            Self::HistoryImport { message } => write!(f, "history import: {message}"),
            Self::Script(failure) => write!(f, "script: {failure}"),
            Self::ActorStopped => f.write_str("renderer stopped"),
            Self::RendererCrashed => f.write_str("renderer crashed"),
            Self::RendererUnavailable { message } => {
                write!(f, "renderer unavailable: {message}")
            }
            Self::RequestTimedOut { elapsed } => {
                write!(
                    f,
                    "renderer request timed out after {}ms",
                    elapsed.as_millis()
                )
            }
            Self::ResourceLimit { resource } => write!(f, "resource limit reached: {resource}"),
            Self::Render { message } => write!(f, "render: {message}"),
            Self::Dom { message } => write!(f, "dom: {message}"),
            Self::NavigationCanceled => f.write_str("navigation canceled by beforeunload"),
            Self::ForeignInitScript { id } => {
                write!(
                    f,
                    "init script {id:?} belongs to the user context, not the tab"
                )
            }
            Self::ProtocolMismatch { message } => {
                write!(f, "renderer protocol mismatch: {message}")
            }
        }
    }
}

impl std::error::Error for TabError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResourceLimit {
    TabWaiters,
    TabSubscribers,
}

impl fmt::Display for ResourceLimit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::TabWaiters => f.write_str("tab waiters"),
            Self::TabSubscribers => f.write_str("tab subscribers"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScriptFailure {
    Engine { message: Box<str> },
    BadTimerId,
    HostMissing,
    Interrupted,
}

impl fmt::Display for ScriptFailure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Engine { message } => f.write_str(message),
            Self::BadTimerId => f.write_str("bad timer id"),
            Self::HostMissing => f.write_str("js host missing"),
            Self::Interrupted => f.write_str("interrupted"),
        }
    }
}

impl std::error::Error for ScriptFailure {}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-history-pushstate
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HistoryHandling {
    Push,
    Replace,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#url-and-history-update-steps
// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate-to-a-fragment
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum HistoryUpdateKind {
    Fragment,
    HistoryUpdate,
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub struct TimerId(u64);

impl TimerId {
    #[must_use]
    pub fn take_next(&mut self) -> Self {
        let id = *self;
        self.0 += 1;
        id
    }

    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum RendererEvent {
    Browser(BrowserEvent),
    Timer(TimerId),
    Fetch { status: u16 },
    FetchFailed,
    ScriptFailed,
}

impl RendererEvent {
    // https://html.spec.whatwg.org/multipage/history.html#joint-session-history
    #[must_use]
    pub const fn changes_history(&self) -> bool {
        match self {
            Self::Browser(event) => event.changes_history(),
            Self::Timer(..) | Self::Fetch { .. } | Self::FetchFailed | Self::ScriptFailed => false,
        }
    }

    #[must_use]
    pub fn into_browser(self) -> Option<BrowserEvent> {
        match self {
            Self::Browser(event) => Some(event),
            Self::Timer(..) | Self::Fetch { .. } | Self::FetchFailed | Self::ScriptFailed => None,
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-consoleAPICalled
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-exceptionThrown
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-documentOpened
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-bindingCalled — these events only report to inspectors; dropping one never desyncs tab state, so a page that floods them must not be killed for outpacing its host.
    #[must_use]
    pub const fn is_diagnostic(&self) -> bool {
        matches!(
            self,
            Self::Browser(
                BrowserEvent::Console { .. }
                    | BrowserEvent::ExceptionThrown { .. }
                    | BrowserEvent::DocumentOpened
                    | BrowserEvent::Binding { .. }
            ) | Self::Timer(..)
                | Self::Fetch { .. }
                | Self::FetchFailed
                | Self::ScriptFailed
        )
    }
}

// https://html.spec.whatwg.org/multipage/links.html#downloading-hyperlinks
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HyperlinkDownload {
    pub url: String,
    pub filename: Option<String>,
}

impl HyperlinkDownload {
    // https://html.spec.whatwg.org/multipage/links.html#handle-as-a-download — a user agent may ignore the download attribute; Chromium follows cross-origin links instead, and so does tinybrowser.
    #[must_use]
    pub fn allows(origin: &url::Origin, url: &Url) -> bool {
        url.scheme() == "data" || (origin.is_tuple() && url.origin() == *origin)
    }
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#traverse-the-history-by-a-delta
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedTraversal {
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#apply-the-history-step — the browser names it again when it applied the traversal.
    pub id: u64,
    pub delta: i32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum BrowserEvent {
    // https://html.spec.whatwg.org/multipage/parsing.html#the-end
    Load {
        url: String,
    },
    // https://html.spec.whatwg.org/multipage/parsing.html#the-end
    DomContentLoaded {
        url: String,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-frameNavigated
    Navigated {
        url: String,
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
        outgoing_name: Option<ContextName>,
        request: DocumentRequest,
    },
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
    NavigationStarted {
        url: String,
        replace: bool,
        entry: EntryId,
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
        pending: bool,
    },
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationStarted
    MainNavigationStarted {
        url: String,
        history: MainNavigationHistory,
    },
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#scroll-position-data
    ScrollPositionChanged {
        scroll: ScrollPositionData,
    },
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-history-scroll-restoration
    ScrollRestorationChanged {
        restoration: ScrollRestoration,
    },
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#session-history-entry
    FrameAdded {
        url: String,
        entry: EntryId,
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#nested-history — the place of an iframe the parser inserted, among those of its document.
        position: Option<u32>,
        restores: Option<FrameId>,
    },
    // https://html.spec.whatwg.org/multipage/history.html#joint-session-history
    FrameRemoved {
        history: NestedHistory,
    },
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#tn-session-history-traversal-queue — follows the history changes published before it, so the browser knows which of them its next snapshot includes.
    HistoryRevision {
        revision: u64,
    },
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#url-and-history-update-steps
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate-to-a-fragment
    HistoryUpdated {
        url: String,
        state: Option<String>,
        handling: HistoryHandling,
        kind: HistoryUpdateKind,
    },
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#tn-session-history-traversal-queue — the traversals one task asked for travel together, so the browser can tell which loads the later ones replace.
    HistoryTraversal {
        traversals: Vec<QueuedTraversal>,
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#sync-navigation-steps-queue-jumping-examples — the synchronous navigations this renderer finished after the first of these was queued.
        steps_since: u64,
        // https://github.com/whatwg/html/issues/11562 — the frame's navigation generation when these traversals were queued.
        navigation_generation: u64,
    },
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps
    DocumentOpened,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#stop-document-loading
    LoadStopped,
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-bindingCalled — the payload is pre-serialized by the page.
    Binding {
        name: String,
        payload: String,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-consoleAPICalled — args are pre-serialized RemoteObjects; the CDP layer parses them where the shape is owned.
    Console {
        level: ConsoleLevel,
        args: String,
        // https://w3c.github.io/webdriver-bidi/#type-script-StackTrace
        stack: Vec<StackFrame>,
        // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld
        world: Option<String>,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-exceptionThrown
    // https://w3c.github.io/webdriver-bidi/#type-log-JavascriptLogEntry
    ExceptionThrown {
        text: String,
        filename: String,
        line: u32,
        column: u32,
        // https://w3c.github.io/webdriver-bidi/#type-script-StackTrace
        stack: Vec<StackFrame>,
    },
    // https://html.spec.whatwg.org/multipage/input.html#show-the-picker,-if-applicable
    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-file-dialog-opened
    FileDialogOpened {
        picker: u64,
        multiple: bool,
    },
    // https://html.spec.whatwg.org/multipage/links.html#downloading-hyperlinks
    Download(HyperlinkDownload),
    // https://html.spec.whatwg.org/multipage/workers.html#run-a-worker
    // https://w3c.github.io/webdriver-bidi/#event-script-realmCreated
    WorkerStarted(WorkerStart),
    // https://html.spec.whatwg.org/multipage/workers.html#concept-workerglobalscope-owner-set
    WorkerOwnerAdded {
        worker: WorkerId,
        owner: WorkerOwner,
    },
    // https://html.spec.whatwg.org/multipage/workers.html#run-a-worker
    // https://w3c.github.io/webdriver-bidi/#event-script-realmDestroyed
    WorkerStopped {
        worker: WorkerId,
    },
}

impl BrowserEvent {
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
    #[must_use]
    pub const fn starts_navigation(&self) -> bool {
        matches!(
            self,
            Self::NavigationStarted { .. }
                | Self::MainNavigationStarted { .. }
                | Self::HistoryTraversal { .. }
        )
    }

    // https://html.spec.whatwg.org/multipage/history.html#joint-session-history
    #[must_use]
    pub const fn changes_history(&self) -> bool {
        matches!(
            self,
            Self::Navigated { .. }
                | Self::NavigationStarted { .. }
                | Self::FrameAdded { .. }
                | Self::FrameRemoved { .. }
                | Self::HistoryUpdated { .. }
        )
    }
}

// https://html.spec.whatwg.org/multipage/workers.html#concept-workerglobalscope-owner-set
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum WorkerOwner {
    Document(FrameId),
    Worker(WorkerId),
}

// https://html.spec.whatwg.org/multipage/workers.html#run-a-worker
// https://w3c.github.io/webdriver-bidi/#event-script-realmCreated
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkerStart {
    pub worker: WorkerId,
    pub owner: WorkerOwner,
    pub url: String,
    pub shared: bool,
}

// https://w3c.github.io/webdriver-bidi/#type-script-StackFrame
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StackFrame {
    pub function_name: String,
    pub url: String,
    pub line_number: u32,
    pub column_number: u32,
}

// https://console.spec.whatwg.org/#console-namespace
// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-ConsoleApiType — TimeLog has no CDP type; the CDP layer maps it to log.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConsoleLevel {
    Log,
    Debug,
    Info,
    Warning,
    Error,
    Assert,
    Trace,
    Dir,
    DirXml,
    Table,
    StartGroup,
    StartGroupCollapsed,
    EndGroup,
    Clear,
    Count,
    TimeLog,
    TimeEnd,
}

impl ConsoleLevel {
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#type-ConsoleApiType
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Log => "log",
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
            Self::Assert => "assert",
            Self::Trace => "trace",
            Self::Dir => "dir",
            Self::DirXml => "dirxml",
            Self::Table => "table",
            Self::StartGroup => "startGroup",
            Self::StartGroupCollapsed => "startGroupCollapsed",
            Self::EndGroup => "endGroup",
            Self::Clear => "clear",
            Self::Count => "count",
            Self::TimeLog => "timeLog",
            Self::TimeEnd => "timeEnd",
        }
    }

    #[must_use]
    pub fn parse_js(name: &str) -> Option<Self> {
        match name {
            "log" => Some(Self::Log),
            "debug" => Some(Self::Debug),
            "info" => Some(Self::Info),
            "warning" => Some(Self::Warning),
            "error" => Some(Self::Error),
            "assert" => Some(Self::Assert),
            "trace" => Some(Self::Trace),
            "dir" => Some(Self::Dir),
            "dirxml" => Some(Self::DirXml),
            "table" => Some(Self::Table),
            "startGroup" => Some(Self::StartGroup),
            "startGroupCollapsed" => Some(Self::StartGroupCollapsed),
            "endGroup" => Some(Self::EndGroup),
            "clear" => Some(Self::Clear),
            "count" => Some(Self::Count),
            "timeLog" => Some(Self::TimeLog),
            "timeEnd" => Some(Self::TimeEnd),
            _ => None,
        }
    }
}

// https://cookiestore.spec.whatwg.org/#cookie-list-item
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScriptCookie {
    pub key: net::CookieKey,
    pub state: net::CookieState,
}

impl ScriptCookie {
    #[must_use]
    pub fn from_record(record: &net::Cookie) -> Self {
        Self {
            key: record.key(),
            state: record.state(),
        }
    }
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-name
// https://html.spec.whatwg.org/multipage/browsers.html#popup-sandboxing-flag-set
// https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabState {
    pub id: Option<WindowId>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
    pub name: Option<ContextName>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
    pub auxiliary_with_opener: bool,
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#script-closable
    pub script_created: bool,
    // https://html.spec.whatwg.org/multipage/browsers.html#popup-sandboxing-flag-set
    pub popup_sandbox: SandboxFlags,
    // https://html.spec.whatwg.org/multipage/webappapis.html#secure-contexts
    pub secure_context: Option<bool>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setTimezoneOverride
    pub time_zone: Option<TimeZone>,
    // https://w3c.github.io/webdriver-bidi/#module-emulation
    pub emulation: Emulation,
    // https://html.spec.whatwg.org/multipage/interaction.html#system-visibility-state
    pub page: PageState,
}

// https://w3c.github.io/webdriver-bidi/#get-webdriver-configuration-value
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Emulation {
    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-scripting-is-enabled
    pub scripting_disabled: bool,
    // https://w3c.github.io/webdriver-bidi/#update-geolocation-override
    pub geolocation: Option<GeolocationEmulation>,
    // https://w3c.github.io/webdriver-bidi/#set-emulated-screen-orientation
    pub screen_orientation: Option<ScreenOrientation>,
    // https://w3c.github.io/webdriver-bidi/#update-emulated-forced-colors-theme
    pub forced_colors: Option<ForcedColorsTheme>,
    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-csp-is-bypassed
    pub bypass_csp: bool,
    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-media-feature-value
    pub media_features: std::collections::BTreeMap<MediaFeature, MediaFeatureValue>,
    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-emulated-max-touch-points
    pub max_touch_points: Option<u32>,
    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-network-is-offline
    pub offline: bool,
}

// https://html.spec.whatwg.org/multipage/interaction.html#system-visibility-state
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PageState {
    // https://html.spec.whatwg.org/multipage/interaction.html#visibility-state
    pub hidden: bool,
    // https://html.spec.whatwg.org/multipage/interaction.html#has-focus-steps
    pub unfocused: bool,
}

// https://w3c.github.io/webdriver-bidi/#geolocation-override
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum GeolocationEmulation {
    Position(Box<GeolocationCoordinates>),
    // https://w3c.github.io/geolocation/#dom-geolocationpositionerror-position_unavailable
    PositionUnavailable,
}

// https://w3c.github.io/geolocation/#dfn-geolocationcoordinates
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct FiniteF64(f64);

// https://w3c.github.io/geolocation/#dfn-geolocationcoordinates
impl Eq for FiniteF64 {}

impl FiniteF64 {
    #[must_use]
    pub fn new(value: f64) -> Option<Self> {
        value.is_finite().then_some(Self(value))
    }

    #[must_use]
    pub fn get(self) -> f64 {
        self.0
    }
}

impl<'de> Deserialize<'de> for FiniteF64 {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = f64::deserialize(deserializer)?;
        Self::new(value).ok_or_else(|| serde::de::Error::custom("a coordinate must be finite"))
    }
}

// https://w3c.github.io/geolocation/#coordinates-interface
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GeolocationCoordinates {
    pub latitude: FiniteF64,
    pub longitude: FiniteF64,
    pub accuracy: FiniteF64,
    pub altitude: Option<FiniteF64>,
    pub altitude_accuracy: Option<FiniteF64>,
    pub heading: Option<FiniteF64>,
    pub speed: Option<FiniteF64>,
}

// https://w3c.github.io/screen-orientation/#dom-orientationtype
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrientationType {
    PortraitPrimary,
    PortraitSecondary,
    LandscapePrimary,
    LandscapeSecondary,
}

impl OrientationType {
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "portrait-primary" => Some(Self::PortraitPrimary),
            "portrait-secondary" => Some(Self::PortraitSecondary),
            "landscape-primary" => Some(Self::LandscapePrimary),
            "landscape-secondary" => Some(Self::LandscapeSecondary),
            _ => None,
        }
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PortraitPrimary => "portrait-primary",
            Self::PortraitSecondary => "portrait-secondary",
            Self::LandscapePrimary => "landscape-primary",
            Self::LandscapeSecondary => "landscape-secondary",
        }
    }
}

// https://w3c.github.io/screen-orientation/#dfn-current-orientation-type
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenOrientation {
    pub kind: OrientationType,
    pub angle: u16,
}

impl ScreenOrientation {
    // https://w3c.github.io/screen-orientation/#dfn-screen-orientation-values-lists
    #[must_use]
    pub fn new(kind: OrientationType, natural_portrait: bool) -> Self {
        let angle = match (natural_portrait, kind) {
            (true, OrientationType::PortraitPrimary)
            | (false, OrientationType::LandscapePrimary) => 0,
            (true, OrientationType::LandscapePrimary)
            | (false, OrientationType::PortraitPrimary) => 90,
            (true, OrientationType::PortraitSecondary)
            | (false, OrientationType::LandscapeSecondary) => 180,
            (true, OrientationType::LandscapeSecondary)
            | (false, OrientationType::PortraitSecondary) => 270,
        };
        Self { kind, angle }
    }
}

// https://drafts.csswg.org/css-color-adjust-1/#enumdef-forcedcolorsmodeautomationtheme
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ForcedColorsTheme {
    Light,
    Dark,
}

impl ForcedColorsTheme {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Mount {
    pub head: ResponseHead,
    pub tab: TabState,
    #[serde(skip, default)]
    pub body: Vec<u8>,
}

// https://html.spec.whatwg.org/multipage/browsers.html#cross-origin-opener-policies
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CrossOriginOpenerPolicy {
    #[default]
    UnsafeNone,
    SameOriginAllowPopups,
    NoopenerAllowPopups,
    SameOrigin,
    SameOriginPlusCoep,
}

// https://html.spec.whatwg.org/multipage/browsers.html#cross-origin-embedder-policies
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CrossOriginEmbedderPolicy {
    #[default]
    UnsafeNone,
    RequireCorp,
    Credentialless,
}

impl CrossOriginEmbedderPolicy {
    // https://html.spec.whatwg.org/multipage/browsers.html#compatible-with-cross-origin-isolation
    #[must_use]
    pub const fn compatible(self) -> bool {
        matches!(self, Self::RequireCorp | Self::Credentialless)
    }
}

// https://html.spec.whatwg.org/multipage/browsers.html#policy-containers
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PolicyContainer {
    pub csp: net::csp::List,
    // https://w3c.github.io/webappsec-cspee/#csp-attribute
    pub required_csp: Option<String>,
    // https://w3c.github.io/webappsec-csp/#sandbox
    pub sandbox: SandboxFlags,
    pub referrer_policy: Option<net::ReferrerPolicy>,
    // https://html.spec.whatwg.org/multipage/webappapis.html#secure-contexts
    pub secure_context: bool,
    pub cross_origin_opener_policy: CrossOriginOpenerPolicy,
    pub cross_origin_embedder_policy: CrossOriginEmbedderPolicy,
    // https://html.spec.whatwg.org/multipage/webappapis.html#concept-settings-object-cross-origin-isolated-capability
    pub cross_origin_isolated: bool,
    // https://wicg.github.io/private-network-access/#ip-address-space
    pub address_space: net::AddressSpace,
}

impl PolicyContainer {
    // https://html.spec.whatwg.org/multipage/browsers.html#obtain-an-opener-policy
    #[must_use]
    pub const fn effective_coop(&self, secure_context: bool) -> CrossOriginOpenerPolicy {
        if !secure_context {
            return CrossOriginOpenerPolicy::UnsafeNone;
        }
        if matches!(
            self.cross_origin_opener_policy,
            CrossOriginOpenerPolicy::SameOrigin
        ) && self.cross_origin_embedder_policy.compatible()
        {
            return CrossOriginOpenerPolicy::SameOriginPlusCoep;
        }
        self.cross_origin_opener_policy
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-csp-is-bypassed
    pub fn bypass_csp(&mut self) {
        self.csp = net::csp::List::empty();
        self.sandbox = SandboxFlags::empty();
    }
}

// https://drafts.csswg.org/cssom-view/#dom-window-devicepixelratio
#[derive(Clone, Copy, Debug, PartialEq, PartialOrd, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DeviceScaleFactor(f64);

impl DeviceScaleFactor {
    pub const DEFAULT: Self = Self(1.0);

    #[must_use]
    pub fn new(value: f64) -> Option<Self> {
        (value.is_finite() && value > 0.0).then_some(Self(value))
    }

    #[must_use]
    pub fn get(self) -> f64 {
        self.0
    }
}

impl Default for DeviceScaleFactor {
    fn default() -> Self {
        Self::DEFAULT
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Viewport {
    pub width: u32,
    pub height: u32,
    pub device_scale_factor: DeviceScaleFactor,
}

impl Viewport {
    pub const DEFAULT: Self = Self {
        width: 800,
        height: 600,
        device_scale_factor: DeviceScaleFactor::DEFAULT,
    };

    #[must_use]
    pub const fn new(width: u32, height: u32, device_scale_factor: DeviceScaleFactor) -> Self {
        Self {
            width,
            height,
            device_scale_factor,
        }
    }

    #[must_use]
    pub const fn with_size(self, width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            ..self
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:ui/gfx/geometry/size_conversions.h
    #[must_use]
    pub fn physical_size(self) -> (u32, u32) {
        let scaled = |side: u32| {
            dom::number::saturating_u32(f64::from(side) * self.device_scale_factor.get())
        };
        (scaled(self.width), scaled(self.height))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ResponseHead {
    pub url: Url,
    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#initialise-the-document-object
    pub referrer: Option<Url>,
    // https://fetch.spec.whatwg.org/#concept-header-list-get-decode-split
    pub content_type: Option<String>,
    pub history: HistorySnapshot,
    pub viewport: Option<Viewport>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-addScriptToEvaluateOnNewDocument
    pub init_scripts: Vec<InitScript>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding
    pub bindings: Vec<String>,
    pub source: ResponseSource,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ResponseSource {
    Http(HttpHead),
    Local {
        // https://html.spec.whatwg.org/multipage/browsers.html#determining-navigation-params-policy-container
        inherited: Option<PolicyContainer>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HttpHead {
    // https://w3c.github.io/webappsec-csp/#create-violation-for-global
    pub status: u16,
    pub policy: PolicyContainer,
    // https://w3c.github.io/reporting/#header
    pub reporting_endpoints: Option<String>,
    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#creating-and-initializing-a-document-object
    pub refresh: Option<String>,
    pub no_sniff: bool,
}

impl ResponseSource {
    // https://w3c.github.io/webappsec-csp/#create-violation-for-global
    #[must_use]
    pub fn status(&self) -> u16 {
        match self {
            Self::Http(head) => head.status,
            Self::Local { .. } => 0,
        }
    }

    #[must_use]
    pub fn policy(&self) -> &PolicyContainer {
        static EMPTY: PolicyContainer = PolicyContainer {
            csp: net::csp::List::empty(),
            required_csp: None,
            sandbox: SandboxFlags::empty(),
            referrer_policy: None,
            secure_context: false,
            cross_origin_opener_policy: CrossOriginOpenerPolicy::UnsafeNone,
            cross_origin_embedder_policy: CrossOriginEmbedderPolicy::UnsafeNone,
            cross_origin_isolated: false,
            address_space: net::AddressSpace::Public,
        };
        match self {
            Self::Http(head) => &head.policy,
            Self::Local { inherited } => inherited.as_ref().unwrap_or(&EMPTY),
        }
    }

    #[must_use]
    pub fn reporting_endpoints(&self) -> Option<&str> {
        match self {
            Self::Http(head) => head.reporting_endpoints.as_deref(),
            Self::Local { .. } => None,
        }
    }

    #[must_use]
    pub fn refresh(&self) -> Option<&str> {
        match self {
            Self::Http(head) => head.refresh.as_deref(),
            Self::Local { .. } => None,
        }
    }

    #[must_use]
    pub fn is_http(&self) -> bool {
        matches!(self, Self::Http(_))
    }

    #[must_use]
    pub fn no_sniff(&self) -> bool {
        match self {
            Self::Http(head) => head.no_sniff,
            Self::Local { .. } => false,
        }
    }
}

// https://httpwg.org/specs/rfc8941.html#parse-item
fn structured_field_item_token(raw: &str) -> Option<&str> {
    let bytes = raw.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i] == b' ' {
        i += 1;
    }
    let start = i;
    i = parse_sf_token(bytes, i)?;
    let token = &raw[start..i];
    // https://httpwg.org/specs/rfc8941.html#parse-param
    i = parse_sf_parameters(bytes, i)?;
    while i < bytes.len() && bytes[i] == b' ' {
        i += 1;
    }
    (i == bytes.len()).then_some(token)
}

// https://httpwg.org/specs/rfc8941.html#parse-token
fn parse_sf_token(bytes: &[u8], mut i: usize) -> Option<usize> {
    let first = *bytes.get(i)?;
    if !(first.is_ascii_alphabetic() || first == b'*') {
        return None;
    }
    i += 1;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_alphanumeric()
            || matches!(
                b,
                b'!' | b'#'
                    | b'$'
                    | b'%'
                    | b'&'
                    | b'\''
                    | b'*'
                    | b'+'
                    | b'-'
                    | b'.'
                    | b'^'
                    | b'_'
                    | b'`'
                    | b'|'
                    | b'~'
                    | b':'
                    | b'/'
            )
        {
            i += 1;
        } else {
            break;
        }
    }
    Some(i)
}

// https://httpwg.org/specs/rfc8941.html#parse-param
fn parse_sf_parameters(bytes: &[u8], mut i: usize) -> Option<usize> {
    while bytes.get(i) == Some(&b';') {
        i += 1;
        while bytes.get(i) == Some(&b' ') {
            i += 1;
        }
        let first = *bytes.get(i)?;
        if !(first.is_ascii_lowercase() || first == b'*') {
            return None;
        }
        i += 1;
        while let Some(&b) = bytes.get(i) {
            if b.is_ascii_lowercase()
                || b.is_ascii_digit()
                || matches!(b, b'_' | b'-' | b'.' | b'*')
            {
                i += 1;
            } else {
                break;
            }
        }
        if bytes.get(i) == Some(&b'=') {
            i = parse_sf_bare_item(bytes, i + 1)?;
        }
    }
    Some(i)
}

// https://httpwg.org/specs/rfc8941.html#parse-bare-item
fn parse_sf_bare_item(bytes: &[u8], mut i: usize) -> Option<usize> {
    let first = *bytes.get(i)?;
    if first == b'"' {
        i += 1;
        while let Some(&b) = bytes.get(i) {
            if b == b'\\' {
                let escaped = *bytes.get(i + 1)?;
                if !matches!(escaped, b'"' | b'\\') {
                    return None;
                }
                i += 2;
            } else if b == b'"' {
                return Some(i + 1);
            } else if !(0x20..=0x7e).contains(&b) {
                return None;
            } else {
                i += 1;
            }
        }
        None
    } else if first == b':' {
        i += 1;
        while let Some(&b) = bytes.get(i) {
            if b == b':' {
                return Some(i + 1);
            }
            if !(b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=')) {
                return None;
            }
            i += 1;
        }
        None
    } else if first == b'?' {
        let next = *bytes.get(i + 1)?;
        matches!(next, b'0' | b'1').then_some(i + 2)
    } else if first == b'-' || first.is_ascii_digit() {
        if first == b'-' {
            i += 1;
        }
        let digits_start = i;
        while bytes.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
        if i == digits_start {
            return None;
        }
        if bytes.get(i) == Some(&b'.') {
            i += 1;
            let frac_start = i;
            while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
            if i == frac_start {
                return None;
            }
        }
        Some(i)
    } else {
        parse_sf_token(bytes, i)
    }
}

// https://html.spec.whatwg.org/multipage/browsers.html#obtain-an-opener-policy
#[must_use]
fn cross_origin_opener_policy(headers: &[(String, String)]) -> CrossOriginOpenerPolicy {
    let Some(value) = net::combined_header_in(headers, "cross-origin-opener-policy") else {
        return CrossOriginOpenerPolicy::UnsafeNone;
    };
    match structured_field_item_token(&value) {
        Some("same-origin") => CrossOriginOpenerPolicy::SameOrigin,
        Some("same-origin-allow-popups") => CrossOriginOpenerPolicy::SameOriginAllowPopups,
        Some("noopener-allow-popups") => CrossOriginOpenerPolicy::NoopenerAllowPopups,
        _ => CrossOriginOpenerPolicy::UnsafeNone,
    }
}

// https://html.spec.whatwg.org/multipage/browsers.html#obtain-an-embedder-policy
#[must_use]
pub fn cross_origin_embedder_policy(headers: &[(String, String)]) -> CrossOriginEmbedderPolicy {
    let Some(value) = net::combined_header_in(headers, "cross-origin-embedder-policy") else {
        return CrossOriginEmbedderPolicy::UnsafeNone;
    };
    match structured_field_item_token(&value) {
        Some("require-corp") => CrossOriginEmbedderPolicy::RequireCorp,
        Some("credentialless") => CrossOriginEmbedderPolicy::Credentialless,
        _ => CrossOriginEmbedderPolicy::UnsafeNone,
    }
}

impl ResponseHead {
    #[must_use]
    pub fn http(
        status: u16,
        final_url: Url,
        content_type: Option<String>,
        headers: &[(String, String)],
        address_space: net::AddressSpace,
    ) -> Self {
        Self {
            url: final_url,
            referrer: None,
            content_type,
            history: HistorySnapshot::default(),
            viewport: None,
            init_scripts: Vec::new(),
            bindings: Vec::new(),
            source: ResponseSource::Http(HttpHead {
                status,
                policy: {
                    let csp = net::csp::List::from_headers(net::csp::CspHeaders {
                        enforce: net::combined_header_in(headers, "content-security-policy")
                            .as_deref(),
                        report_only: net::combined_header_in(
                            headers,
                            "content-security-policy-report-only",
                        )
                        .as_deref(),
                    });
                    PolicyContainer {
                        // https://w3c.github.io/webappsec-csp/#sandbox
                        sandbox: csp.sandbox_flags(),
                        csp,
                        required_csp: None,
                        // https://w3c.github.io/webappsec-referrer-policy/#parse-referrer-policy-from-header
                        referrer_policy: net::ReferrerPolicy::from_header(
                            headers
                                .iter()
                                .filter(|(name, _)| name.eq_ignore_ascii_case("referrer-policy"))
                                .map(|(_, value)| value.as_str()),
                        ),
                        // https://html.spec.whatwg.org/multipage/webappapis.html#secure-contexts
                        secure_context: false,
                        cross_origin_opener_policy: cross_origin_opener_policy(headers),
                        cross_origin_embedder_policy: cross_origin_embedder_policy(headers),
                        // https://html.spec.whatwg.org/multipage/webappapis.html#concept-settings-object-cross-origin-isolated-capability
                        cross_origin_isolated: false,
                        address_space,
                    }
                },
                reporting_endpoints: net::combined_header_in(headers, "reporting-endpoints"),
                refresh: headers.iter().find_map(|(name, value)| {
                    name.eq_ignore_ascii_case("refresh").then(|| value.clone())
                }),
                no_sniff: crate::sniff::headers_nosniff(headers),
            }),
        }
    }

    #[must_use]
    pub fn local(
        final_url: Url,
        content_type: Option<String>,
        inherited: Option<PolicyContainer>,
    ) -> Self {
        Self {
            url: final_url,
            referrer: None,
            content_type,
            history: HistorySnapshot::default(),
            viewport: None,
            init_scripts: Vec::new(),
            bindings: Vec::new(),
            source: ResponseSource::Local { inherited },
        }
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-csp-is-bypassed
    pub fn bypass_csp(&mut self) {
        match &mut self.source {
            ResponseSource::Http(head) => head.policy.bypass_csp(),
            ResponseSource::Local {
                inherited: Some(policy),
            } => policy.bypass_csp(),
            ResponseSource::Local { inherited: None } => {}
        }
    }

    #[must_use]
    pub fn has_csp(&self) -> bool {
        !self.source.policy().csp.is_empty() || !self.source.policy().sandbox.is_empty()
    }
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MainNavigationHistory {
    Auto,
    Replace,
}

// https://html.spec.whatwg.org/multipage/document-sequences.html#destroy-a-child-navigable
// https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-document-and-its-descendants — unloading a document leaves its nested histories in the session history.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NestedHistory {
    Destroyed,
    Retained,
}

// https://html.spec.whatwg.org/multipage/history.html#joint-session-history
// https://html.spec.whatwg.org/multipage/browsing-the-web.html#getting-all-used-history-steps
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JointHistory {
    pub current_step: u64,
    pub frames: BTreeMap<FrameId, Vec<u64>>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#getting-all-used-history-steps — the navigables nested in an unloaded document, each with the navigable that showed that document.
    pub retained: BTreeMap<FrameId, FrameId>,
}

impl Default for JointHistory {
    fn default() -> Self {
        Self {
            current_step: 0,
            frames: BTreeMap::from([(FrameId::MAIN, vec![0])]),
            retained: BTreeMap::new(),
        }
    }
}

impl JointHistory {
    fn used_steps(&self) -> BTreeSet<u64> {
        self.frames.values().flatten().copied().collect()
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#getting-the-history-object-length-and-index
    #[must_use]
    pub fn length(&self) -> usize {
        self.used_steps().len()
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#getting-the-history-object-length-and-index
    #[must_use]
    pub fn index(&self) -> usize {
        self.used_steps()
            .range(..=self.current_step)
            .count()
            .saturating_sub(1)
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#clear-the-forward-session-history
    pub fn navigate(&mut self, frame: FrameId, handling: HistoryHandling) {
        if !self.frames.contains_key(&frame) {
            self.add_frame(frame);
            return;
        }
        match handling {
            HistoryHandling::Push => {
                let current = self.current_step;
                for steps in self.frames.values_mut() {
                    steps.retain(|step| *step <= current);
                }
                self.current_step = current.saturating_add(1);
                self.frames
                    .entry(frame)
                    .or_default()
                    .push(self.current_step);
                while self.length() > MAX_HISTORY_STEPS {
                    self.forget_first_step();
                }
            }
            HistoryHandling::Replace => {}
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/renderer_host/navigation_controller_impl.cc — a full history drops its oldest step, and every navigable keeps the entry it shows in the next one.
    fn forget_first_step(&mut self) {
        let Some(second) = self.used_steps().into_iter().nth(1) else {
            return;
        };
        for steps in self.frames.values_mut() {
            if let Some(shown) = steps.iter().rposition(|step| *step <= second) {
                steps.drain(..shown);
                steps[0] = second;
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#nested-history
    pub fn restore_frame(&mut self, retained: FrameId, frame: FrameId) {
        self.retained.remove(&retained);
        match self.frames.remove(&retained) {
            Some(steps) => {
                self.frames.insert(frame, steps);
            }
            None => self.add_frame(frame),
        }
        for owner in self.retained.values_mut() {
            if *owner == retained {
                *owner = frame;
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#create-a-new-child-navigable
    pub fn add_frame(&mut self, frame: FrameId) {
        let current = self.current_step;
        self.frames.entry(frame).or_insert_with(|| vec![current]);
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#destroy-a-child-navigable
    pub fn remove_frame(&mut self, frame: FrameId) {
        if frame == FrameId::MAIN || self.frames.remove(&frame).is_none() {
            return;
        }
        self.retained.remove(&frame);
        let nested: Vec<FrameId> = self
            .retained
            .iter()
            .filter(|(_, owner)| **owner == frame)
            .map(|(nested, _)| *nested)
            .collect();
        for nested in nested {
            self.remove_frame(nested);
        }
        if let Some(step) = self.used_steps().range(..=self.current_step).next_back() {
            self.current_step = *step;
        }
    }
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#update-document-for-history-step-application
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct JointHistorySnapshot {
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#tn-session-history-traversal-queue — the last history revision of the renderer that this snapshot includes.
    pub revision: u64,
    pub history: JointHistory,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HistorySnapshot {
    pub joint: JointHistorySnapshot,
    pub restore: DocumentRestore,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#document-state
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DocumentRestore {
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#she-classic-history-api-state
    pub state: Option<String>,
    pub persisted: PersistedState,
    pub nested: Vec<NestedNavigable>,
    pub navigation_type: NavigationType,
}

// https://w3c.github.io/navigation-timing/#dom-navigationtimingtype
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum NavigationType {
    #[default]
    Navigate,
    Reload,
    BackForward,
}

impl NavigationType {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Navigate => "navigate",
            Self::Reload => "reload",
            Self::BackForward => "back_forward",
        }
    }

    // https://github.com/whatwg/html/issues/12872 — a traversal loads the entry the iframe showed, and a reload loads its attributes again, as in Chromium.
    #[must_use]
    pub fn nested(self) -> (NestedLoad, Self) {
        match self {
            Self::Navigate | Self::Reload => (NestedLoad::Attributes, Self::Navigate),
            Self::BackForward => (NestedLoad::Entry, Self::BackForward),
        }
    }
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#nested-history
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NestedNavigable {
    pub navigable: FrameId,
    pub position: u32,
    pub entry: EntryId,
    pub url: String,
    pub load: NestedLoad,
    pub restore: DocumentRestore,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#nested-history
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NestedLoad {
    Entry,
    Attributes,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#persisted-user-state-restoration
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PersistedState {
    pub restoration: ScrollRestoration,
    pub scroll: Option<ScrollPositionData>,
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-history-scroll-restoration
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScrollRestoration {
    #[default]
    Auto,
    Manual,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#restorable-scrollable-regions
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ScrollPositionData {
    pub viewport: ScrollOffset,
    pub elements: Vec<ElementScroll>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ScrollOffset {
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ElementScroll {
    pub path: Vec<TreeStep>,
    pub local_name: String,
    pub offset: ScrollOffset,
}

// https://dom.spec.whatwg.org/#concept-shadow-including-tree
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TreeStep {
    // https://dom.spec.whatwg.org/#concept-tree-index
    Child(usize),
    ShadowRoot,
}

pub const MAX_SCROLL_REGIONS: usize = 256;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScreenshotFormat {
    #[default]
    Png,
    Jpeg {
        quality: u8,
    },
    Webp,
}

impl From<ScreencastFormat> for ScreenshotFormat {
    fn from(format: ScreencastFormat) -> Self {
        match format {
            ScreencastFormat::Png => Self::Png,
            ScreencastFormat::Jpeg { quality } => Self::Jpeg { quality },
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct RenderRequest {
    pub viewport_width: u32,
    pub viewport_height: u32,
    pub clip: Option<ScreenshotClip>,
    #[serde(default)]
    pub omit_background: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScreenshotRequest {
    pub render: RenderRequest,
    #[serde(default)]
    pub format: ScreenshotFormat,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScreenshotClip {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScreencastFormat {
    Png,
    Jpeg { quality: u8 },
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreencastOptions {
    pub session_id: u64,
    pub format: ScreencastFormat,
    pub max_width: Option<u32>,
    pub max_height: Option<u32>,
    pub every_nth_frame: std::num::NonZeroU32,
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-ScreencastFrameMetadata
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScreencastMetadata {
    pub offset_top: f64,
    pub page_scale_factor: f64,
    pub device_width: f64,
    pub device_height: f64,
    pub scroll_offset_x: f64,
    pub scroll_offset_y: f64,
    pub timestamp: f64,
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-screencastFrame
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ScreencastFrame {
    pub session_id: u64,
    pub data: Vec<u8>,
    pub metadata: ScreencastMetadata,
}

// https://chromedevtools.github.io/devtools-protocol/tot/DOM/
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum DomRequest {
    GetDocument,
    QuerySelector {
        node: u64,
        selector: String,
    },
    QuerySelectorAll {
        node: u64,
        selector: String,
    },
    DescribeNode {
        node: u64,
    },
    GetOuterHtml {
        node: u64,
    },
    GetAttributes {
        node: u64,
    },
    ResolveNode {
        node: u64,
        // https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-resolveNode
        world: Option<String>,
    },
    ResolveObject {
        object_id: String,
    },
    GetNodeForLocation {
        x: f64,
        y: f64,
    },
    GetBoxModel {
        node: u64,
    },
    GetContentQuads {
        node: u64,
    },
    ScrollIntoViewIfNeeded {
        node: u64,
    },
    GetComputedStyle {
        node: u64,
    },
    GetStyleSheets,
    GetStorageKey,
    GetFullAxTree {
        options: AxTreeOptions,
    },
    GetAxNode {
        node: u64,
    },
    GetViewportBox {
        node: u64,
    },
    GetViewportQuads {
        node: u64,
    },
    GetNodeState {
        node: u64,
    },
    FocusNode {
        node: u64,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DomNode {
    pub node_id: u64,
    pub backend_node_id: u64,
    pub node_type: u16,
    pub node_name: String,
    pub local_name: Option<String>,
    pub node_value: String,
    pub attributes: Vec<String>,
    pub children: Vec<DomNode>,
    pub child_node_count: u32,
    pub document_url: Option<String>,
    pub base_url: Option<String>,
    pub compatibility_mode: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DomRemoteNode {
    pub object_id: String,
    pub class_name: String,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DomBoxModel {
    pub content: [f64; 8],
    pub padding: [f64; 8],
    pub border: [f64; 8],
    pub margin: [f64; 8],
    pub width: i64,
    pub height: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomStyleSheet {
    pub style_sheet_id: String,
    pub source_url: String,
    pub title: String,
    pub disabled: bool,
    pub is_inline: bool,
    pub length: usize,
}

// https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#type-AXNode
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AxPropertyValue {
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    NodeIds(Vec<u64>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AxProperty {
    pub name: String,
    pub value: AxPropertyValue,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AxNode {
    pub node_id: String,
    pub ignored: bool,
    pub role: String,
    pub name: Option<String>,
    pub description: Option<String>,
    pub value: Option<String>,
    pub properties: Vec<AxProperty>,
    pub parent_id: Option<String>,
    pub child_ids: Vec<String>,
    pub backend_dom_node_id: Option<u64>,
}

// https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/#method-getFullAXTree
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AxTreeOptions {
    pub root: Option<u64>,
    pub include_ignored: bool,
    pub include_text: bool,
    pub max_nodes: Option<u32>,
}

impl Default for AxTreeOptions {
    fn default() -> Self {
        Self {
            root: None,
            include_ignored: true,
            include_text: true,
            max_nodes: None,
        }
    }
}

// https://drafts.csswg.org/cssom-view/#dom-domrect
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct DomRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

// https://chromedevtools.github.io/devtools-protocol/tot/DOM/#type-Node
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeFlag {
    Connected,
    InShadowTree,
    HasShadowRoot,
    Visible,
    Enabled,
    Editable,
    Focusable,
    Focused,
    Invalid,
}

impl NodeFlag {
    const fn bit(self) -> u16 {
        match self {
            Self::Connected => 1 << 0,
            Self::InShadowTree => 1 << 1,
            Self::HasShadowRoot => 1 << 2,
            Self::Visible => 1 << 3,
            Self::Enabled => 1 << 4,
            Self::Editable => 1 << 5,
            Self::Focusable => 1 << 6,
            Self::Focused => 1 << 7,
            Self::Invalid => 1 << 8,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NodeFlags(u16);

impl NodeFlags {
    #[must_use]
    pub const fn empty() -> Self {
        Self(0)
    }

    #[must_use]
    pub const fn contains(self, flag: NodeFlag) -> bool {
        self.0 & flag.bit() != 0
    }
}

impl FromIterator<NodeFlag> for NodeFlags {
    fn from_iter<I: IntoIterator<Item = NodeFlag>>(flags: I) -> Self {
        Self(flags.into_iter().fold(0, |bits, flag| bits | flag.bit()))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomNodeState {
    pub node_type: u8,
    pub tag_name: String,
    pub namespace: String,
    pub flags: NodeFlags,
    pub value: Option<String>,
    pub checked: Option<bool>,
    pub indeterminate: Option<bool>,
    pub selected: Option<bool>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum DomReply {
    Document {
        root: DomNode,
    },
    NodeId {
        node_id: u64,
    },
    NodeIds {
        node_ids: Vec<u64>,
    },
    Described {
        node: Option<DomNode>,
    },
    OuterHtml {
        outer_html: String,
    },
    Attributes {
        attributes: Vec<String>,
    },
    Resolved {
        object: Option<DomRemoteNode>,
    },
    NodeForLocation {
        node_id: u64,
    },
    BoxModel {
        model: Option<DomBoxModel>,
    },
    ContentQuads {
        quads: Vec<[f64; 8]>,
    },
    Unit,
    ComputedStyle {
        properties: Vec<(String, String)>,
    },
    StyleSheets {
        sheets: Vec<DomStyleSheet>,
    },
    StorageKey {
        key: String,
    },
    AxTree {
        nodes: Vec<AxNode>,
        truncated: bool,
        mutation_epoch: u64,
    },
    AxNode {
        node: Option<AxNode>,
    },
    ViewportBox {
        rect: Option<DomRect>,
    },
    ViewportQuads {
        quads: Vec<DomRect>,
    },
    NodeState {
        state: Option<DomNodeState>,
    },
    Focused {
        node_id: Option<u64>,
    },
}

// https://tc39.es/ecma262/#sec-agents — UA-chosen ceiling for the JS heap all windows of one renderer share; V8 also uses half of the memory of the machine, from 256 MB up to 4 GB.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JsHeapLimit(u32);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InvalidJsHeapLimit;

impl std::fmt::Display for InvalidJsHeapLimit {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "expected {}..={} MiB",
            JsHeapLimit::MIN_MEBIBYTES,
            JsHeapLimit::MAX_MEBIBYTES
        )
    }
}

impl std::error::Error for InvalidJsHeapLimit {}

impl JsHeapLimit {
    pub const MIN_MEBIBYTES: u32 = 32;
    pub const MAX_MEBIBYTES: u32 = 4095;

    pub const fn from_mebibytes(mebibytes: u32) -> Result<Self, InvalidJsHeapLimit> {
        if mebibytes < Self::MIN_MEBIBYTES || mebibytes > Self::MAX_MEBIBYTES {
            return Err(InvalidJsHeapLimit);
        }
        Ok(Self(mebibytes))
    }

    #[must_use]
    pub const fn bytes(self) -> usize {
        self.0 as usize * 1024 * 1024
    }
}

impl Default for JsHeapLimit {
    fn default() -> Self {
        Self(1024)
    }
}

pub type DialCompletion = Box<dyn FnOnce(Result<DialOutcome, DialFailure>) + Send + 'static>;

// https://fetch.spec.whatwg.org/#concept-body-stream
pub type BodyRead = Result<BodyPart, DialFailure>;

pub type BodyReadCompletion = Box<dyn FnOnce(BodyRead) + Send + 'static>;

// https://fetch.spec.whatwg.org/#concept-request-transmit-body — false once the network reads no more of the body.
pub type UploadCompletion = Box<dyn FnOnce(bool) + Send + 'static>;

pub type DialCancellation = Box<dyn FnOnce() + Send + 'static>;

pub trait NetworkHost: Send + Sync + 'static {
    fn start_dial(&self, request: DialRequest, completion: DialCompletion) -> DialCancellation;

    fn clock(&self) -> rt::Clock;

    // https://testutils.spec.whatwg.org/#the-testutils-namespace — test harnesses opt in to exposing a synchronous GC hook (`globalThis.gc`) so GC stress tests run real collections instead of allocating fallback garbage.
    fn expose_gc(&self) -> bool {
        false
    }

    fn end_renderer(&self);

    // https://xhr.spec.whatwg.org/#the-send( — a synchronous request holds the page until it settles; without a limit only the request's own timeout ends it.
    fn dial_blocking(
        &self,
        request: DialRequest,
        limit: Option<std::time::Duration>,
    ) -> Result<DialOutcome, DialFailure>;

    // https://fetch.spec.whatwg.org/#concept-http-network-fetch — a chunk may take arbitrarily long to arrive, so the wait never blocks the event loop.
    fn read_body(&self, stream: StreamId, completion: BodyReadCompletion);

    fn cancel_stream(&self, stream: StreamId);

    // https://fetch.spec.whatwg.org/#concept-request-transmit-body
    fn send_upload(&self, upload: UploadId, part: UploadPart, completion: UploadCompletion);

    // https://websockets.spec.whatwg.org/#concept-websocket-establish
    fn websocket_open(&self, request: WebSocketOpenRequest) -> bool {
        let _ = request;
        false
    }

    // https://websockets.spec.whatwg.org/#dom-websocket-send
    fn websocket_send(&self, id: WebSocketId, payload: WebSocketPayload) -> bool {
        let _ = (id, payload);
        false
    }

    // https://websockets.spec.whatwg.org/#dom-websocket-close
    fn websocket_close(&self, id: WebSocketId, code: u16, reason: &str) {
        let _ = (id, code, reason);
    }

    // https://websockets.spec.whatwg.org/#close-the-websocket
    fn websocket_cancel(&self, id: WebSocketId) {
        let _ = id;
    }
}

pub struct NoNetwork;

impl NetworkHost for NoNetwork {
    fn start_dial(&self, _request: DialRequest, completion: DialCompletion) -> DialCancellation {
        completion(Err(DialFailure::Connect));
        Box::new(|| {})
    }

    fn clock(&self) -> rt::Clock {
        rt::Clock::default()
    }

    fn end_renderer(&self) {}

    fn dial_blocking(
        &self,
        _request: DialRequest,
        _limit: Option<std::time::Duration>,
    ) -> Result<DialOutcome, DialFailure> {
        Err(DialFailure::Connect)
    }

    fn read_body(&self, _stream: StreamId, completion: BodyReadCompletion) {
        completion(Err(DialFailure::Connect));
    }

    fn cancel_stream(&self, _stream: StreamId) {}

    fn send_upload(&self, _upload: UploadId, _part: UploadPart, completion: UploadCompletion) {
        completion(false);
    }
}

pub trait StorageHost: Send + Sync + 'static {
    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-getitem
    fn storage_get(&self, kind: StorageKind, origin: &StorageKey, key: &str) -> Option<String>;

    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-key
    fn storage_keys(&self, kind: StorageKind, origin: &StorageKey) -> Vec<String>;

    fn storage_set(
        &self,
        kind: StorageKind,
        origin: &StorageKey,
        url: &str,
        key: &str,
        value: &str,
        source: ExecutionTarget,
    ) -> Result<Option<StorageChange>, StorageError>;

    fn storage_remove(
        &self,
        kind: StorageKind,
        origin: &StorageKey,
        url: &str,
        key: &str,
        source: ExecutionTarget,
    ) -> Option<StorageChange>;

    fn storage_clear(
        &self,
        kind: StorageKind,
        origin: &StorageKey,
        url: &str,
        source: ExecutionTarget,
    ) -> Option<StorageChange>;

    fn remote_session_get(
        &self,
        window: WindowId,
        origin: &StorageKey,
        key: &str,
    ) -> Option<String>;

    fn cookies_for(&self, url: &Url, partition_key: Option<&str>) -> String;

    fn set_cookie(&self, value: &str, url: &Url, partition_key: Option<&str>);

    // https://cookiestore.spec.whatwg.org/#query-cookies
    fn cookie_store_records(&self, url: &Url, partition_key: Option<&str>) -> Vec<ScriptCookie>;

    // https://cookiestore.spec.whatwg.org/#set-a-cookie
    fn cookie_store_store(
        &self,
        write: &net::ScriptCookieWrite,
        url: &Url,
        partition_key: Option<&str>,
    );

    // https://w3c.github.io/FileAPI/#dfn-createObjectURL
    fn create_object_url(
        &self,
        scope: u64,
        origin: &SerializedOrigin,
        contents: Vec<u8>,
        content_type: String,
    ) -> Option<String>;

    // https://w3c.github.io/FileAPI/#blob-url-obtain-object
    fn resolve_object_url(
        &self,
        scope: u64,
        origin: &SerializedOrigin,
        requester: BlobRequester,
        url: &str,
    ) -> Option<BlobRecord>;

    // https://url.spec.whatwg.org/#concept-url-origin
    fn object_url_is_same_origin(&self, scope: u64, origin: &SerializedOrigin, url: &str) -> bool;

    // https://w3c.github.io/FileAPI/#dfn-revokeObjectURL
    fn revoke_object_url(&self, scope: u64, origin: &SerializedOrigin, url: &str);

    // https://w3c.github.io/FileAPI/#lifeTime
    fn unload_object_urls(&self, scope: u64);
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-open
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum OpenerPolicy {
    Keep,
    NoOpener,
    NoReferrer,
}

// https://html.spec.whatwg.org/multipage/document-sequences.html#valid-browsing-context-name-or-keyword
// https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TargetName {
    Current,
    Parent,
    Top,
    Blank,
    Named(ContextName),
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize)]
#[serde(transparent)]
pub struct ContextName(String);

impl ContextName {
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        (!raw.is_empty() && TargetName::keyword(raw).is_none()).then(|| Self(raw.to_owned()))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for ContextName {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl<'de> Deserialize<'de> for ContextName {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).ok_or_else(|| serde::de::Error::custom("a target name is non-empty"))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NameChange {
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-name
    Assigned(Option<ContextName>),
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
    Reset,
}

impl TargetName {
    #[must_use]
    pub fn parse(raw: &str) -> Self {
        if raw.is_empty() {
            Self::Current
        } else {
            Self::keyword(raw).unwrap_or_else(|| Self::Named(ContextName(raw.to_owned())))
        }
    }

    #[must_use]
    pub fn for_window_open(raw: &str) -> Self {
        if raw.is_empty() {
            Self::Blank
        } else {
            Self::parse(raw)
        }
    }

    fn keyword(raw: &str) -> Option<Self> {
        if raw.eq_ignore_ascii_case("_self") {
            Some(Self::Current)
        } else if raw.eq_ignore_ascii_case("_parent") {
            Some(Self::Parent)
        } else if raw.eq_ignore_ascii_case("_top") {
            Some(Self::Top)
        } else if raw.eq_ignore_ascii_case("_blank") {
            Some(Self::Blank)
        } else {
            None
        }
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
    #[must_use]
    pub fn noopener_withholds(&self) -> bool {
        matches!(self, Self::Blank | Self::Named(_))
    }

    #[must_use]
    pub fn new_context_name(&self) -> Option<&ContextName> {
        match self {
            Self::Named(name) => Some(name),
            Self::Current | Self::Parent | Self::Top | Self::Blank => None,
        }
    }

    #[must_use]
    pub fn is_canonical(&self) -> bool {
        match self {
            Self::Named(name) => Self::parse(name.as_str()) == *self,
            Self::Current | Self::Parent | Self::Top | Self::Blank => true,
        }
    }
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#submit-as-entity-body
// https://html.spec.whatwg.org/multipage/browsing-the-web.html#create-navigation-params-by-fetching
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NavigationPayload {
    pub method: net::Method,
    #[serde(with = "net::wire_bytes::vec_u8")]
    pub body: Vec<u8>,
    pub content_type: Option<String>,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#apply-the-history-step
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FrameHistoryStep {
    SameDocument,
    Traverse,
    Reload {
        // https://fetch.spec.whatwg.org/#concept-request-cache-mode
        cache: net::RequestCache,
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#document-state-resource
        resource: Option<NavigationPayload>,
        // https://github.com/whatwg/html/issues/11562 — the frame's navigation generation when a document queued this reload; None for user-agent reloads.
        generation: Option<u64>,
    },
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#document-state — what a reload sends again.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentRequest {
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#document-state-resource
    pub resource: Option<NavigationPayload>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#document-state-request-referrer
    pub referrer: Option<Url>,
}

impl DocumentRequest {
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#create-navigation-params-by-fetching — a redirect that drops the body drops the resource with it.
    #[must_use]
    pub fn sent(
        payload: NavigationPayload,
        final_method: &net::Method,
        referrer: Option<Url>,
    ) -> Self {
        let posted = payload.method == net::Method::POST && *final_method == net::Method::POST;
        Self {
            resource: posted.then_some(payload),
            referrer,
        }
    }
}

impl NavigationPayload {
    #[must_use]
    pub fn get() -> Self {
        Self {
            method: net::Method::GET,
            body: Vec::new(),
            content_type: None,
        }
    }
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
// https://w3c.github.io/webappsec-referrer-policy/#determine-requests-referrer
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NavigationSource {
    pub origin: SerializedOrigin,
    pub referrer: Url,
    pub referrer_policy: net::ReferrerPolicy,
    // https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-navigation-browsing-context-flag
    pub frame: FrameId,
    // https://html.spec.whatwg.org/multipage/webappapis.html#secure-contexts
    pub secure_context: bool,
    // https://w3c.github.io/webappsec-fetch-metadata/#sec-fetch-user-header
    pub user_activated: bool,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnloadCheck {
    Continue,
    Canceled,
}

// https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#simple-dialogs
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PromptKind {
    Alert,
    Confirm,
    Prompt,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
    BeforeUnload,
}

impl PromptKind {
    #[must_use]
    pub fn parse_js(name: &str) -> Option<Self> {
        match name {
            "alert" => Some(Self::Alert),
            "confirm" => Some(Self::Confirm),
            "prompt" => Some(Self::Prompt),
            _ => None,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Alert => "alert",
            Self::Confirm => "confirm",
            Self::Prompt => "prompt",
            Self::BeforeUnload => "beforeunload",
        }
    }
}

// https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#simple-dialogs
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PromptOutcome {
    Accepted { text: Option<String> },
    Dismissed,
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalWindowInit {
    pub assignment: u64,
    pub tab: TabState,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#creating-a-new-browsing-context
    pub navigates: bool,
    // https://w3c.github.io/webdriver-bidi/#run-webdriver-bidi-preload-scripts — the popup's initial about:blank runs them before the opener returns.
    pub scripts: Box<LocalWindowScripts>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalWindowScripts {
    pub init_scripts: Vec<InitScript>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding
    pub bindings: Vec<String>,
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpenedWindow {
    pub id: WindowId,
    pub local: Option<LocalWindowInit>,
}

pub trait BrowsingContextHost: Send + Sync + 'static {
    // https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#simple-dialogs
    fn user_prompt(
        &self,
        frame: FrameId,
        kind: PromptKind,
        message: &str,
        default_value: Option<&str>,
    ) -> PromptOutcome;
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
    // https://html.spec.whatwg.org/multipage/browsers.html#popup-sandboxing-flag-set
    // https://w3c.github.io/webappsec-referrer-policy/#determine-requests-referrer
    fn window_open(
        &self,
        url: Option<&Url>,
        target: &TargetName,
        opener: OpenerPolicy,
        source: &NavigationSource,
        payload: &NavigationPayload,
    ) -> Option<OpenedWindow>;

    fn for_assignment(&self, assignment: u64) -> Option<std::sync::Arc<dyn BrowserServices>>;

    // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-creation-sandboxing-flags
    fn frame_created(&self, frame: FrameId, parent: FrameId, sandbox: SandboxFlags);

    fn frame_destroyed(&self, frame: FrameId);

    // https://html.spec.whatwg.org/multipage/document-sequences.html#the-rules-for-choosing-a-navigable
    fn navigate_named(
        &self,
        name: &ContextName,
        url: Option<&Url>,
        opener: OpenerPolicy,
        source: &NavigationSource,
        payload: &NavigationPayload,
    ) -> Option<WindowId>;

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-name
    fn set_window_name(&self, change: NameChange);

    fn window_close(&self, window: WindowId);

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-window-closed
    fn window_is_closed(&self, window: WindowId) -> bool;

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-opener
    fn window_opener(&self) -> Option<WindowId>;

    fn disown_opener(&self);

    // https://html.spec.whatwg.org/multipage/browsers.html#one-permitted-sandboxed-navigator
    fn window_creator(&self) -> Option<WindowId>;

    fn window_post_message(&self, window: WindowId, message: PostedMessage);
}

pub struct NoBrowsingContextHost;

impl BrowsingContextHost for NoBrowsingContextHost {
    // https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#simple-dialogs
    fn user_prompt(
        &self,
        _frame: FrameId,
        kind: PromptKind,
        _message: &str,
        _default_value: Option<&str>,
    ) -> PromptOutcome {
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
        if kind == PromptKind::BeforeUnload {
            return PromptOutcome::Accepted { text: None };
        }
        PromptOutcome::Dismissed
    }

    fn window_open(
        &self,
        _url: Option<&Url>,
        _target: &TargetName,
        _opener: OpenerPolicy,
        _source: &NavigationSource,
        _payload: &NavigationPayload,
    ) -> Option<OpenedWindow> {
        None
    }

    fn for_assignment(&self, _assignment: u64) -> Option<std::sync::Arc<dyn BrowserServices>> {
        None
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-creation-sandboxing-flags
    fn frame_created(&self, _frame: FrameId, _parent: FrameId, _sandbox: SandboxFlags) {}

    fn frame_destroyed(&self, _frame: FrameId) {}

    // https://html.spec.whatwg.org/multipage/document-sequences.html#the-rules-for-choosing-a-navigable
    fn navigate_named(
        &self,
        _name: &ContextName,
        _url: Option<&Url>,
        _opener: OpenerPolicy,
        _source: &NavigationSource,
        _payload: &NavigationPayload,
    ) -> Option<WindowId> {
        None
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-name
    fn set_window_name(&self, _change: NameChange) {}

    fn window_close(&self, _window: WindowId) {}

    fn window_is_closed(&self, _window: WindowId) -> bool {
        false
    }

    fn window_opener(&self) -> Option<WindowId> {
        None
    }

    fn disown_opener(&self) {}

    fn window_creator(&self) -> Option<WindowId> {
        None
    }

    fn window_post_message(&self, _window: WindowId, _message: PostedMessage) {}
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ScriptKind {
    Classic,
    Module,
}

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/code_cache/generated_code_cache.cc — an entry is named by the content of the script, so it can never be used for another source
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ScriptKey {
    kind: ScriptKind,
    source_digest: [u8; 32],
}

impl ScriptKey {
    #[must_use]
    pub fn new(kind: ScriptKind, source: &str) -> Self {
        use sha2::Digest as _;
        Self {
            kind,
            source_digest: sha2::Sha256::digest(source.as_bytes()).into(),
        }
    }

    #[must_use]
    pub fn kind(&self) -> ScriptKind {
        self.kind
    }

    #[must_use]
    pub fn source_digest(&self) -> &[u8; 32] {
        &self.source_digest
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScriptLookup {
    Hit(#[serde(with = "net::wire_bytes::vec_u8")] Vec<u8>),
    Miss,
    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/renderer_host/code_cache_host_impl.cc — a renderer that is not locked to a site has no code cache
    Unavailable,
}

pub trait ScriptCacheHost: Send + Sync + 'static {
    fn cached_script(&self, key: &ScriptKey) -> ScriptLookup;

    fn cache_script(&self, key: &ScriptKey, bytecode: Vec<u8>);
}

pub trait MessagingHost: Send + Sync + 'static {
    fn broadcast_post(&self, origin: &StorageKey, name: &str, payload: &str, channel: u64);
}

// https://developer.chrome.com/docs/extensions/reference/api — every chrome.* call is one typed request to the browser, which owns the extension state and the caller identity.
pub trait ExtensionHost: Send + Sync + 'static {
    fn extension_call(
        &self,
        context: extensions::ExtensionContext,
        caller: ExecutionTarget,
        call: extensions::ExtensionApiCall,
    ) -> extensions::ExtensionApiReply;

    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts — the browser matches the declared scripts against its own committed URL and returns the typed injections for one document.
    fn document_content_scripts(
        &self,
        frame: FrameId,
        url: &url::Url,
    ) -> Vec<extensions::ContentScriptInjection>;
}

pub struct NoExtensionHost;

impl ExtensionHost for NoExtensionHost {
    fn extension_call(
        &self,
        _context: extensions::ExtensionContext,
        _caller: ExecutionTarget,
        _call: extensions::ExtensionApiCall,
    ) -> extensions::ExtensionApiReply {
        extensions::ExtensionApiReply::Error {
            message: "extension APIs are unavailable".to_owned(),
        }
    }

    fn document_content_scripts(
        &self,
        _frame: FrameId,
        _url: &url::Url,
    ) -> Vec<extensions::ContentScriptInjection> {
        Vec::new()
    }
}

// https://w3c.github.io/ServiceWorker/#serviceworkercontainer-interface
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ServiceWorkerOutcome {
    // https://w3c.github.io/ServiceWorker/#register-algorithm — step 5 — an identical registration resolves immediately.
    Registration(RegistrationSnapshot),
    // https://w3c.github.io/ServiceWorker/#register-algorithm — step 6
    Job(u64),
}

pub trait ServiceWorkerHost: Send + Sync + 'static {
    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-register
    fn register_service_worker(
        &self,
        client: ExecutionTarget,
        script_url: &str,
        scope: Option<&str>,
        worker_type: WorkerType,
        update_via_cache: UpdateViaCache,
        client_url: &str,
    ) -> Result<ServiceWorkerOutcome, JobError>;

    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-getRegistration
    fn service_worker_registration(
        &self,
        client: ExecutionTarget,
        client_url: &str,
    ) -> Option<RegistrationSnapshot>;

    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-getRegistrations
    fn service_worker_registrations(
        &self,
        client: ExecutionTarget,
        client_url: &str,
    ) -> Vec<RegistrationSnapshot>;

    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-update
    fn update_service_worker(
        &self,
        client: ExecutionTarget,
        scope: &str,
        client_url: &str,
    ) -> Result<u64, JobError>;

    // https://w3c.github.io/ServiceWorker/#navigator-service-worker-unregister
    fn unregister_service_worker(
        &self,
        client: ExecutionTarget,
        scope: &str,
        client_url: &str,
    ) -> Result<u64, JobError>;

    // https://w3c.github.io/ServiceWorker/#service-worker-postmessage
    fn post_service_worker_message(
        &self,
        client: ExecutionTarget,
        scope: &str,
        data: &str,
        client_url: &str,
        ports: &[String],
        worker_id: Option<u64>,
    ) -> bool;

    // https://w3c.github.io/ServiceWorker/#service-worker-global-scope-skipwaiting
    fn skip_service_worker_waiting(&self, worker: u64);

    // https://w3c.github.io/ServiceWorker/#client-postmessage
    fn post_client_message(&self, worker: u64, client: &ClientId, data: &str, ports: &[String]);

    // https://w3c.github.io/ServiceWorker/#update-algorithm — step 8
    fn service_worker_script_loaded(&self, worker: u64, loaded: Result<(), JobError>);

    // https://w3c.github.io/ServiceWorker/#installation-algorithm — steps 10-21
    fn service_worker_install_finished(&self, worker: u64, success: bool);

    // https://w3c.github.io/ServiceWorker/#activation-algorithm — step 11
    fn service_worker_activate_finished(&self, worker: u64);

    // https://w3c.github.io/ServiceWorker/#terminate-service-worker-algorithm
    fn service_worker_worker_stopped(&self, worker: u64);

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — the renderer reports a queued extension task reached the worker
    fn service_worker_extension_dispatched(&self, worker: u64);

    // https://w3c.github.io/ServiceWorker/#service-worker-client-concept — a new document is a client; creating it fixes its controller.
    fn service_worker_client(
        &self,
        _frame: FrameId,
        _client_url: &str,
        _frame_type: &str,
        _focused: bool,
        _visibility_state: &str,
    ) -> Option<RegisteredClient> {
        None
    }

    // https://w3c.github.io/ServiceWorker/#clients-matchall
    fn service_worker_clients(
        &self,
        _worker: u64,
        _include_uncontrolled: bool,
        _client_type: Option<&str>,
    ) -> Vec<ClientInfo> {
        Vec::new()
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-client-concept — a dedicated or shared worker created by a client is itself a client.
    fn service_worker_worker_client(
        &self,
        _client: ExecutionTarget,
        _client_url: &str,
        _client_type: &str,
    ) -> Option<RegisteredClient> {
        None
    }

    // https://w3c.github.io/ServiceWorker/#clients-claim-algorithm
    fn service_worker_claim(&self, _worker: u64) {}

    // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport — a transferred port is named by a browser token so its messages can relay across renderers.
    fn service_worker_port_register(
        &self,
        _client: ExecutionTarget,
        _client_url: &str,
        _endpoint: Option<u64>,
    ) -> Option<String> {
        None
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport
    fn service_worker_worker_port_register(
        &self,
        _worker: u64,
        _client: &ClientId,
        _endpoint: Option<u64>,
    ) -> Option<String> {
        None
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport
    fn service_worker_port_post(&self, _token: &str, _data: &str) {}

    // https://html.spec.whatwg.org/multipage/interaction.html#dom-window-focus
    fn service_worker_focus_frame(&self, _frame: FrameId) {}
}

// https://html.spec.whatwg.org/multipage/web-messaging.html#window-post-message-steps
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TargetOrigin {
    Any,
    Exact(url::Origin),
}

impl TargetOrigin {
    // https://html.spec.whatwg.org/multipage/web-messaging.html#window-post-message-steps
    #[must_use]
    pub fn parse(spec: &str, sender: Option<&url::Origin>) -> Option<Self> {
        match spec {
            "*" => Some(Self::Any),
            "/" => sender.map(|origin| Self::Exact(origin.clone())),
            other => Url::parse(other).ok().map(|url| Self::Exact(url.origin())),
        }
    }

    #[must_use]
    pub fn admits(&self, origin: &url::Origin) -> bool {
        match self {
            Self::Any => true,
            Self::Exact(target) => target == origin,
        }
    }
}

impl Serialize for TargetOrigin {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Any => serializer.serialize_str("*"),
            Self::Exact(origin) => serializer.serialize_str(&net::serialize_origin(origin)),
        }
    }
}

impl<'de> Deserialize<'de> for TargetOrigin {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        match raw.as_str() {
            "*" => Ok(Self::Any),
            other => match SerializedOrigin::parse(other) {
                Some(SerializedOrigin::Opaque) => Ok(Self::Exact(url::Origin::new_opaque())),
                Some(SerializedOrigin::Tuple(origin)) => Ok(Self::Exact(origin)),
                None => Err(serde::de::Error::custom("invalid target origin")),
            },
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PostedMessage {
    // https://html.spec.whatwg.org/multipage/web-messaging.html#window-post-message-steps — the frame whose settings object is the incumbent one; the browser knows the tab it lives in.
    pub source: FrameId,
    pub origin: SerializedOrigin,
    pub target_origin: TargetOrigin,
    pub payload: String,
}

pub trait BrowserServices:
    NetworkHost
    + StorageHost
    + BrowsingContextHost
    + MessagingHost
    + ExtensionHost
    + ServiceWorkerHost
    + ScriptCacheHost
{
}

impl<T> BrowserServices for T where
    T: NetworkHost
        + StorageHost
        + BrowsingContextHost
        + MessagingHost
        + ExtensionHost
        + ServiceWorkerHost
        + ScriptCacheHost
{
}

// https://w3c.github.io/webdriver/#dfn-get-coordinates-relative-to-an-origin
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActionElementRef {
    Classic(u64),
    BidiShared { shared_id: String, context: String },
}

// https://w3c.github.io/webdriver/#dfn-get-coordinates-relative-to-an-origin
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActionOrigin {
    Viewport,
    Pointer { id: String },
    Element(ActionElementRef),
}

// https://w3c.github.io/webdriver/#dfn-get-coordinates-relative-to-an-origin
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActionOriginError {
    Stale,
    NoSuchNode,
    NoSuchElement,
    MoveTargetOutOfBounds,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct ResolvedActionOrigin {
    pub target: [f64; 2],
    pub from: [f64; 2],
}

bitflags::bitflags! {
    // https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-dispatchKeyEvent — the `modifiers` bit field
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
    pub struct Modifiers: u8 {
        const ALT = 1;
        const CONTROL = 2;
        const META = 4;
        const SHIFT = 8;
    }
}

// https://w3c.github.io/webdriver/#dfn-dispatch-a-pointerdown-action
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PointerActionProps {
    pub width: Option<f64>,
    pub height: Option<f64>,
    pub pressure: Option<f64>,
    pub tangential_pressure: Option<f64>,
    pub twist: Option<f64>,
    pub tilt_x: Option<f64>,
    pub tilt_y: Option<f64>,
    pub altitude_angle: Option<f64>,
    pub azimuth_angle: Option<f64>,
    pub modifiers: Modifiers,
}

// https://w3c.github.io/webdriver/#dfn-dispatch-tick-actions
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum InputEvent {
    PointerMove {
        id: String,
        pointer_type: Option<String>,
        x: f64,
        y: f64,
        props: PointerActionProps,
    },
    PointerDown {
        id: String,
        pointer_type: Option<String>,
        button: u32,
        // https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-dispatchMouseEvent — x/y place the press and clickCount sets detail; WebDriver uses the pointer's position and click chain.
        at: Option<[f64; 2]>,
        click_count: Option<u32>,
        props: PointerActionProps,
    },
    PointerUp {
        id: String,
        pointer_type: Option<String>,
        button: u32,
        // https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-dispatchMouseEvent — x/y place the press and clickCount sets detail; WebDriver uses the pointer's position and click chain.
        at: Option<[f64; 2]>,
        click_count: Option<u32>,
        props: PointerActionProps,
    },
    PointerCancel {
        id: String,
        pointer_type: Option<String>,
    },
    KeyDown {
        id: String,
        value: String,
        modifiers: Modifiers,
    },
    KeyUp {
        id: String,
        value: String,
        modifiers: Modifiers,
    },
    // https://w3c.github.io/uievents/#event-type-beforeinput
    InsertText {
        id: String,
        value: String,
    },
    WheelScroll {
        x: f64,
        y: f64,
        delta_x: f64,
        delta_y: f64,
    },
    ClearClickChain,
    ReleaseAll,
}
