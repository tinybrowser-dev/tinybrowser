use std::collections::HashMap;
use std::convert::Infallible;
use std::fmt;
use std::future::pending;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use crate::SHUTDOWN_TIMEOUT;
use crate::wire::{RendererRequest, command};
use ::extensions::ExtensionId;
use renderer::{
    BrowserEvent, ConsoleLevel, DialFailure, ExecutionTarget, FrameId, HistoryUpdateKind,
    MAX_RESPONSE_BODY_BYTES, Mount, Override, RemoteValue, RendererEvent, ResourceLimit,
    ResponseHead, ScriptInstallTiming, StackFrame, TabError,
};
use rt::{JoinHandle, sleep_until, timeout};
use tokio::sync::{mpsc, oneshot, watch};
use url::Url;

use crate::assignment::{Assignment, RendererWake};
use crate::browser::{BrowserLifecycleEvent, LifecycleNotifier, RegistryError, TabRegistry};
use crate::context::{PartitionServices, UserContextId};
use crate::download::{self, DownloadRequest, DownloadSource};
use crate::exchange::{self, Queue, RequestId, ServerInput};
use crate::frames::{FrameInfo, MainSpace};
use crate::history::{
    Commit, EntryId, HistorySnapshot, HistoryStep, ImportedHistoryEntry, SessionHistory,
    TraversalMove, TraversalMoves, TraversalTarget,
};
use crate::manager::{BrowsingContextGroupId, RendererGroup, RendererManager};
use crate::navigable::NavigableUrl;
use crate::network::{
    DnrDocument, DownloadResponse, NavBody, NavOutcome, NavigationResponse, TabNetworkHandle,
    dial_failure,
};
use crate::prompt::{PromptBehavior, PromptBroker};
use crate::site::Site;
use crate::unload::UnloadPermit;
use crate::window::TabSlot;

const EVENT_SUBSCRIBER_CAPACITY: usize = 256;
const COMMAND_CAPACITY: usize = 256;
const DELIVERY_CAPACITY: usize = 256;
const MAX_WAITERS: usize = 256;
const MAX_SUBSCRIBERS: usize = 256;

pub(crate) fn log_url(url: &Url) -> String {
    let mut logged = url.clone();
    if logged.set_username("").is_ok() {
        let _ = logged.set_password(None);
    }
    logged.set_query(None);
    logged.set_fragment(None);
    logged.to_string()
}

// https://source.chromium.org/chromium/chromium/src/+/main:components/sessions/core/session_id.h — Chromium's tab id is an int32; a u32 keeps every id exact as a JavaScript number and as an i64 on the extension wire.
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub struct TabId(u32);

static NEXT_NAVIGATION_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

// https://w3c.github.io/webdriver-bidi/#type-browsingContext-Navigation
#[derive(Clone, Copy, Debug, Hash, PartialEq, Eq, PartialOrd, Ord)]
pub struct NavigationId(u64);

impl NavigationId {
    #[must_use]
    pub const fn new(raw: u64) -> Self {
        Self(raw)
    }

    #[must_use]
    pub const fn raw(self) -> u64 {
        self.0
    }

    pub fn mint() -> Self {
        Self(NEXT_NAVIGATION_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
}

impl fmt::Display for NavigationId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GotoOutcome {
    CrossDocument(NavigationId),
    Fragment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavigationFailure {
    Aborted,
    ConnectionRefused,
    CertAuthorityInvalid,
    Failed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SameDocumentKind {
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate-to-a-fragment
    Fragment,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#url-and-history-update-steps
    HistoryUpdate,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#update-document-for-history-step-application
    Traversal,
}

#[derive(Clone, Debug, PartialEq)]
pub enum TabEvent {
    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#initialise-the-document-object
    DocumentCommitted {
        navigation: NavigationId,
        url: String,
    },
    Navigated {
        navigation: NavigationId,
    },
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#url-and-history-update-steps
    SameDocumentNavigation {
        navigation: NavigationId,
        frame: FrameId,
        url: String,
        kind: SameDocumentKind,
    },
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
    NavigationStarted {
        navigation: NavigationId,
        url: String,
        replace: bool,
        pending: bool,
    },
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-history-pushstate
    HistoryUpdated {
        url: String,
        state: Option<String>,
        handling: renderer::HistoryHandling,
    },
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-history-back
    HistoryTraversal {
        delta: i32,
    },
    Load,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#stop-document-loading
    LoadStopped,
    DomContentLoaded,
    NavigationFailed {
        navigation: NavigationId,
        reason: NavigationFailure,
    },
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationStarted
    NavigationBegan {
        navigation: NavigationId,
        frame: FrameId,
        url: String,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Network/#event-requestWillBeSent
    NavigationRequested {
        navigation: NavigationId,
        url: String,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Network/#event-responseReceived
    NavigationResponded {
        navigation: NavigationId,
        status: u16,
        status_text: String,
        url: String,
        headers: Vec<(String, String)>,
        request_id: Option<crate::NetworkRequestId>,
        body_len: usize,
    },
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps
    DocumentOpened,
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-bindingCalled
    Binding {
        frame: FrameId,
        name: String,
        payload: String,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-consoleAPICalled
    Console {
        frame: FrameId,
        level: ConsoleLevel,
        args: String,
        // https://w3c.github.io/webdriver-bidi/#type-script-StackTrace
        stack: Vec<StackFrame>,
        // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld
        world: Option<String>,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-frameAttached
    FrameAttached {
        frame: FrameId,
        parent: FrameId,
        url: String,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-frameNavigated
    FrameNavigated {
        frame: FrameId,
        parent: FrameId,
        url: String,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-frameDetached
    FrameDetached {
        frame: FrameId,
        parent: FrameId,
        url: String,
        // https://w3c.github.io/webdriver-bidi/#event-browsingContext-contextDestroyed — destroyed descendants in creation order.
        descendants: Vec<crate::FrameInfo>,
    },
    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds — a frame gained an extension's isolated world.
    ContentScriptWorld {
        frame: FrameId,
        extension: ExtensionId,
        name: String,
    },
    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-domContentLoaded
    FrameDomContentLoaded {
        frame: FrameId,
        url: String,
    },
    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-load
    FrameLoad {
        frame: FrameId,
        url: String,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-exceptionThrown
    ExceptionThrown {
        frame: FrameId,
        text: String,
        filename: String,
        line: u32,
        column: u32,
        // https://w3c.github.io/webdriver-bidi/#type-script-StackTrace
        stack: Vec<StackFrame>,
    },
    // https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#dom-settimeout
    Timer(u64),
    // https://fetch.spec.whatwg.org/#fetch-method
    Fetch {
        status: u16,
    },
    FetchFailed,
    ScriptFailed,
    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-file-dialog-opened
    FileDialogOpened {
        frame: FrameId,
        picker: u64,
        multiple: bool,
    },
    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-download-will-begin
    NavigationBecameDownload {
        navigation: NavigationId,
        frame: FrameId,
        url: String,
    },
    // https://html.spec.whatwg.org/multipage/workers.html#run-a-worker
    // https://w3c.github.io/webdriver-bidi/#event-script-realmCreated
    WorkerStarted {
        frame: FrameId,
        start: renderer::WorkerStart,
    },
    // https://html.spec.whatwg.org/multipage/workers.html#concept-workerglobalscope-owner-set
    WorkerOwnerAdded {
        frame: FrameId,
        worker: renderer::WorkerId,
        owner: renderer::WorkerOwner,
    },
    // https://html.spec.whatwg.org/multipage/workers.html#run-a-worker
    // https://w3c.github.io/webdriver-bidi/#event-script-realmDestroyed
    WorkerStopped {
        frame: FrameId,
        worker: renderer::WorkerId,
    },
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
    WindowOpened(u64),
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-screencastFrame
    ScreencastFrame(renderer::ScreencastFrame),
    // https://chromedevtools.github.io/devtools-protocol/tot/Inspector/#event-targetCrashed
    Crashed,
}

impl TabId {
    #[must_use]
    pub const fn new(raw: u32) -> Self {
        Self(raw)
    }

    #[must_use]
    pub const fn get(self) -> u32 {
        self.0
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#type-Tab — `id` is an integer.
    #[must_use]
    pub fn to_wire(self) -> i64 {
        i64::from(self.0)
    }

    #[must_use]
    pub fn window(self) -> renderer::WindowId {
        renderer::WindowId::new(u64::from(self.0))
    }
}

impl TryFrom<u64> for TabId {
    type Error = std::num::TryFromIntError;

    fn try_from(raw: u64) -> Result<Self, Self::Error> {
        u32::try_from(raw).map(Self)
    }
}

impl TryFrom<renderer::WindowId> for TabId {
    type Error = std::num::TryFromIntError;

    fn try_from(window: renderer::WindowId) -> Result<Self, Self::Error> {
        u32::try_from(window.get()).map(Self)
    }
}

impl TryFrom<i64> for TabId {
    type Error = std::num::TryFromIntError;

    fn try_from(raw: i64) -> Result<Self, Self::Error> {
        u32::try_from(raw).map(Self)
    }
}

impl fmt::Display for TabId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NavigationPurpose {
    Navigate,
    // https://html.spec.whatwg.org/multipage/document-sequences.html#the-rules-for-choosing-a-navigable
    OpenNewTab { source: (TabId, FrameId) },
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NavigationStarter {
    Client,
    Page,
}

// https://url.spec.whatwg.org/#concept-url-blob-entry — a URL record keeps the blob URL entry it named when it was parsed
#[derive(Clone, Debug)]
pub(crate) struct PageUrl {
    pub(crate) url: Url,
    pub(crate) blob: Option<webstorage::NavigationBlob>,
}

struct GotoRequest {
    starter: NavigationStarter,
    purpose: NavigationPurpose,
    // https://w3c.github.io/webdriver-bidi/#type-browsingContext-Navigation
    id: NavigationId,
    url: String,
    blob: Option<webstorage::NavigationBlob>,
    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#submit-as-entity-body
    navigation: renderer::NavigationPayload,
    initiator: Option<NavigationInitiator>,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#create-navigation-params-by-fetching — a navigation the page started and the browser fetched.
pub(crate) struct PageNavigation {
    pub(crate) document_id: Option<String>,
    pub(crate) url: Url,
    pub(crate) payload: renderer::NavigationPayload,
    pub(crate) initiator: url::Origin,
    pub(crate) result: Result<NavigationResponse, DialFailure>,
}

enum Command {
    Navigate(NavigationCommand),
    Execute {
        target: ExecutionTarget,
        source: renderer::ScriptSource,
        timeout: Option<Duration>,
        reply: ReplySender<RemoteValue>,
    },
    // https://developer.chrome.com/docs/extensions/reference/api/scripting#method-insertCSS
    Css(CssCommand), // https://tc39.es/ecma262/#sec-tostring
    Evaluate(EvaluateCommand),
    AddInitScript {
        source: renderer::ScriptSource,
        timing: ScriptInstallTiming,
        reply: ReplySender<crate::InitScriptId>,
    },
    // https://w3c.github.io/webdriver-bidi/#command-script-addPreloadScript
    InstallContextScript {
        id: crate::InitScriptId,
        source: Arc<renderer::ScriptSource>,
        reply: ReplySender<()>,
    },
    ReleaseHeldBindings {
        reply: ReplySender<()>,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding
    AddBinding {
        name: String,
        timing: ScriptInstallTiming,
        reply: ReplySender<()>,
    },
    RemoveInitScript {
        id: crate::InitScriptId,
        reply: ReplySender<()>,
    },
    SetViewport {
        frame: FrameId,
        viewport: renderer::Viewport,
        reply: ReplySender<()>,
    },
    Emulate(EmulationCommand),
    Identity {
        reply: ReplySender<net::ValidIdentity>,
    },
    SetExtraHeaders {
        headers: Vec<(String, String)>,
        reply: ReplySender<()>,
    },
    Viewport {
        reply: ReplySender<renderer::Viewport>,
    },
    ContentSize {
        frame: FrameId,
        reply: ReplySender<(f32, f32)>,
    },
    ScheduleState {
        reply: ReplySender<renderer::ScheduleState>,
    },
    // https://tc39.es/ecma262/#sec-math.random
    ReseedRandom {
        seed: u64,
        reply: ReplySender<()>,
    },
    Input(InputCommand),
    Screenshot {
        frame: FrameId,
        request: renderer::ScreenshotRequest,
        reply: ReplySender<Vec<u8>>,
    },
    Screencast(ScreencastCommand),
    Render {
        frame: FrameId,
        reply: ReplySender<crate::wire::RgbaFrame>,
    },
    RenderDelta {
        frame: FrameId,
        reply: ReplySender<renderer::FrameDelta>,
    },
    DocumentGeneration {
        frame: FrameId,
        reply: ReplySender<u64>,
    },
    RunUntilLoadTimeout {
        timeout: Duration,
        reply: ReplySender<Option<RemoteValue>>,
    },
    RunUntilJsValue {
        target: ExecutionTarget,
        source: renderer::ScriptSource,
        timeout: Option<Duration>,
        reply: ReplySender<Option<RemoteValue>>,
    },
    Inspect(InspectionCommand),
    AdoptRenderer {
        assignment: Arc<Assignment>,
        adoption: RendererAdoption,
        reply: ReplySender<Option<AdoptedRenderer>>,
    },
    Shutdown {
        reply: ReplySender<()>,
    },
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#creating-a-new-browsing-context
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RendererAdoption {
    InitialBlank,
    Navigating,
}

macro_rules! replies_closed {
    ($self:expr, $($variant:ident),+ $(,)?) => {
        replies_closed!($self, { }, $($variant),+)
    };
    ($self:expr, { $($special:pat => $special_expr:expr),* $(,)? }, $($variant:ident),+ $(,)?) => {
        match $self {
            $($special => $special_expr,)*
            $(Self::$variant { reply, .. } => reply.is_closed(),)+
        }
    };
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigating-across-documents
enum NavigationCommand {
    LoadHtml {
        html: String,
        reply: ReplySender<()>,
    },
    LoadHtmlAt {
        url: Url,
        html: String,
        reply: ReplySender<()>,
    },
    ImportHistory {
        entries: Vec<ImportedHistoryEntry>,
        current_index: usize,
        reply: ReplySender<()>,
    },
    Goto {
        request: Box<GotoRequest>,
        reply: ReplySender<GotoOutcome>,
    },
    SettlePageNavigation {
        navigation: Box<PageNavigation>,
        reply: ReplySender<()>,
    },
    DownloadFrameNavigation {
        frame: FrameId,
        response: Box<DownloadResponse>,
        reply: ReplySender<()>,
    },
}

impl NavigationCommand {
    fn abandoned(&self) -> bool {
        replies_closed!(
            self,
            LoadHtml,
            LoadHtmlAt,
            ImportHistory,
            Goto,
            SettlePageNavigation,
            DownloadFrameNavigation
        )
    }

    async fn serve(self, tab: &mut Tab, server: &TabServer, waiters: &mut Vec<Waiter>) {
        match self {
            Self::LoadHtml { html, reply } => answer(reply, tab.load_html(&html).await),
            Self::LoadHtmlAt { url, html, reply } => {
                answer(reply, tab.load_html_at(url, html).await);
            }
            Self::ImportHistory {
                entries,
                current_index,
                reply,
            } => answer(reply, tab.import_history(entries, current_index).await),
            Self::Goto { request, reply } => {
                drain_renderer_events(tab, server, waiters).await;
                let _result = reply.send(tab.goto_command(*request).await);
            }
            Self::SettlePageNavigation { navigation, reply } => {
                drain_renderer_events(tab, server, waiters).await;
                tab.settle_page_navigation(*navigation).await;
                answer(reply, Ok(()));
            }
            Self::DownloadFrameNavigation {
                frame,
                response,
                reply,
            } => {
                tab.download_frame_navigation(frame, *response).await;
                answer(reply, Ok(()));
            }
        }
    }
}

// https://w3c.github.io/webdriver-bidi/#module-emulation
enum EmulationCommand {
    SetIdentity {
        identity: Option<Box<net::ValidIdentity>>,
        reply: ReplySender<()>,
    },
    SetTimeZone {
        time_zone: Option<renderer::TimeZone>,
        reply: ReplySender<()>,
    },
    SyncIdentity {
        reply: ReplySender<()>,
    },
    // https://w3c.github.io/webdriver-bidi/#command-emulation-setTimezoneOverride
    SyncTimeZone {
        reply: ReplySender<()>,
    },
    // https://w3c.github.io/webdriver-bidi/#get-webdriver-configuration-value
    SyncEmulation {
        reply: ReplySender<()>,
    },
}

impl EmulationCommand {
    fn abandoned(&self) -> bool {
        replies_closed!(
            self,
            SetIdentity,
            SetTimeZone,
            SyncIdentity,
            SyncTimeZone,
            SyncEmulation
        )
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/scripting#method-insertCSS
enum CssCommand {
    Insert {
        frame: FrameId,
        id: u64,
        css: String,
        origin: ::extensions::StyleOrigin,
        reply: ReplySender<()>,
    },
    Remove {
        frame: FrameId,
        id: u64,
        reply: ReplySender<()>,
    },
}

impl CssCommand {
    fn abandoned(&self) -> bool {
        replies_closed!(self, Insert, Remove)
    }

    async fn serve(self, tab: &mut Tab) {
        match self {
            Self::Insert {
                frame,
                id,
                css,
                origin,
                reply,
            } => answer(reply, insert_content_css(tab, frame, id, css, origin).await),
            Self::Remove { frame, id, reply } => {
                answer(reply, remove_content_css(tab, frame, id).await);
            }
        }
    }
}

enum ScreencastCommand {
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast
    Start {
        options: renderer::ScreencastOptions,
        reply: ReplySender<()>,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-stopScreencast
    Stop {
        reply: ReplySender<()>,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-screencastFrameAck
    FrameAck {
        session_id: u64,
        reply: ReplySender<()>,
    },
}

impl ScreencastCommand {
    fn abandoned(&self) -> bool {
        replies_closed!(self, Start, Stop, FrameAck)
    }
}

enum InspectionCommand {
    Dom {
        frame: FrameId,
        request: renderer::DomRequest,
        reply: ReplySender<renderer::DomReply>,
    },
    DocumentUrl {
        frame: FrameId,
        reply: ReplySender<String>,
    },
    DocumentTitle {
        frame: FrameId,
        reply: ReplySender<String>,
    },
    DocumentOrigin {
        frame: FrameId,
        reply: ReplySender<renderer::SerializedOrigin>,
    },
    IsCrashed {
        reply: ReplySender<bool>,
    },
    Reload {
        navigation: NavigationId,
        frame: FrameId,
        cache: ReloadCache,
        reply: ReplySender<()>,
    },
    StopLoading {
        reply: ReplySender<()>,
    },
    Opener {
        reply: ReplySender<Option<TabId>>,
    },
    History {
        reply: ReplySender<HistorySnapshot>,
    },
    TraverseHistory {
        step: HistoryStep,
        reply: ReplySender<()>,
    },
    LastNavigationFailed {
        reply: ReplySender<bool>,
    },
    PromptToUnload {
        frame: FrameId,
        reply: ReplySender<Option<UnloadPermit>>,
    },
    Unload {
        frame: FrameId,
        reply: ReplySender<()>,
    },
    NavigateFrame {
        navigation: NavigationId,
        frame: FrameId,
        url: String,
        reply: ReplySender<()>,
    },
}

impl InspectionCommand {
    fn abandoned(&self) -> bool {
        replies_closed!(
            self,
            Dom,
            DocumentUrl,
            DocumentTitle,
            DocumentOrigin,
            IsCrashed,
            Reload,
            StopLoading,
            Opener,
            History,
            TraverseHistory,
            LastNavigationFailed,
            PromptToUnload,
            Unload,
            NavigateFrame
        )
    }
}

struct EvaluateCommand {
    frame: FrameId,
    source: String,
    reply: ReplySender<String>,
}

impl EvaluateCommand {
    fn abandoned(&self) -> bool {
        self.reply.is_closed()
    }
}

type ReplySender<T> = oneshot::Sender<Result<T, TabError>>;

#[derive(Clone, Copy, Debug)]
enum TabNotice {
    // https://html.spec.whatwg.org/multipage/interaction.html#system-visibility-state
    PageState(renderer::PageState),
}

struct BrowserToTab;

impl exchange::Direction for BrowserToTab {
    type Call = Command;
    type Reply = Infallible;
    type Notice = TabNotice;
}

struct TabToBrowser;

impl exchange::Direction for TabToBrowser {
    type Call = Infallible;
    type Reply = ();
    type Notice = TabEvent;
}

type TabClient = exchange::Client<BrowserToTab, TabToBrowser>;
type TabServer = exchange::Server<TabToBrowser, BrowserToTab>;
type TabNotifier = exchange::Notifier<TabToBrowser>;

struct ServeContext<'a> {
    tab: &'a mut Tab,
    server: &'a TabServer,
    waiters: &'a mut Vec<Waiter>,
    id: RequestId,
}

enum TabOutcome {
    Continue,
    Retained,
    Shutdown,
}

struct Waiter {
    id: RequestId,
    deadline: Option<Instant>,
    kind: WaiterKind,
    reply: ReplySender<Option<RemoteValue>>,
}

enum WaiterKind {
    Load,
    Js {
        renderer_id: u64,
        target: ExecutionTarget,
    },
}

impl Waiter {
    fn renderer_waiter(&self) -> Option<u64> {
        match self.kind {
            WaiterKind::Load => None,
            WaiterKind::Js { renderer_id, .. } => Some(renderer_id),
        }
    }
}

#[derive(Clone)]
pub struct TabHandle {
    id: TabId,
    user_context: UserContextId,
    client: TabClient,
    closed: Arc<AtomicBool>,
    pending_navigations: Arc<AtomicUsize>,
    tabs: crate::browser::TabRegistry,
}

pub(crate) struct PendingNavigationGuard(Arc<AtomicUsize>);

impl Drop for PendingNavigationGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Target/#type-TargetInfo
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TabTargetInfo {
    pub url: String,
    pub title: String,
    pub opener: Option<TabId>,
}

pub struct ExecuteScriptOptions<'a> {
    pub target: ExecutionTarget,
    pub source: renderer::ScriptSource<&'a str>,
    pub timeout: Option<Duration>,
}

pub struct RunUntilJsTrueOptions<'a> {
    pub target: ExecutionTarget,
    pub source: renderer::ScriptSource<&'a str>,
    pub timeout: Option<Duration>,
}

impl TabHandle {
    #[must_use]
    pub fn id(&self) -> TabId {
        self.id
    }

    #[must_use]
    pub fn user_context(&self) -> &UserContextId {
        &self.user_context
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds
    #[must_use]
    pub fn content_scripts(&self, frame: FrameId) -> Vec<crate::frames::ContentScriptWorld> {
        self.tabs.content_scripts(self.id, frame)
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#child-navigable
    #[must_use]
    pub fn has_frame(&self, frame: FrameId) -> bool {
        self.tabs.frame_url(self.id, frame).is_some()
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-getTargets
    #[must_use]
    pub fn target_info(&self) -> Option<TabTargetInfo> {
        self.tabs.target_info(self.id)
    }

    pub async fn load_html(&self, html: &str) -> Result<(), TabError> {
        self.ask(|reply| {
            Command::Navigate(NavigationCommand::LoadHtml {
                html: html.to_owned(),
                reply,
            })
        })
        .await
    }

    pub async fn load_html_at(&self, url: Url, html: String) -> Result<(), TabError> {
        self.ask(|reply| Command::Navigate(NavigationCommand::LoadHtmlAt { url, html, reply }))
            .await
    }

    pub async fn import_history(
        &self,
        entries: Vec<ImportedHistoryEntry>,
        current_index: usize,
    ) -> Result<(), TabError> {
        self.ask(|reply| {
            Command::Navigate(NavigationCommand::ImportHistory {
                entries,
                current_index,
                reply,
            })
        })
        .await
    }

    pub async fn goto(&self, url: &str) -> Result<GotoOutcome, TabError> {
        self.goto_with_referrer(url, None).await
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-navigate
    pub async fn goto_with_referrer(
        &self,
        url: &str,
        referrer: Option<&str>,
    ) -> Result<GotoOutcome, TabError> {
        let initiator = referrer
            .and_then(|spec| Url::parse(spec).ok())
            .map(|referrer_url| NavigationInitiator {
                origin: web_origin::from_url(&referrer_url),
                client: web_origin::from_url(&referrer_url),
                referrer: Some(referrer_url),
                referrer_policy: net::ReferrerPolicy::UnsafeUrl,
                secure_context: true,
                user_activated: true,
                download: false,
            });
        self.ask(|reply| {
            Command::Navigate(NavigationCommand::Goto {
                request: Box::new(GotoRequest {
                    starter: NavigationStarter::Client,
                    purpose: NavigationPurpose::Navigate,
                    id: NavigationId::mint(),
                    url: url.to_owned(),
                    blob: None,
                    navigation: renderer::NavigationPayload::get(),
                    initiator,
                }),
                reply,
            })
        })
        .await
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
    pub(crate) async fn goto_from(
        &self,
        url: PageUrl,
        initiator: NavigationInitiator,
        navigation: renderer::NavigationPayload,
    ) -> Result<GotoOutcome, TabError> {
        self.goto_for(NavigationPurpose::Navigate, url, initiator, navigation)
            .await
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#the-rules-for-choosing-a-navigable — the navigation this new tab was created for.
    pub(crate) async fn open_from(
        &self,
        source: (TabId, FrameId),
        url: PageUrl,
        initiator: NavigationInitiator,
        navigation: renderer::NavigationPayload,
    ) -> Result<GotoOutcome, TabError> {
        self.goto_for(
            NavigationPurpose::OpenNewTab { source },
            url,
            initiator,
            navigation,
        )
        .await
    }

    async fn goto_for(
        &self,
        purpose: NavigationPurpose,
        PageUrl { url, blob }: PageUrl,
        initiator: NavigationInitiator,
        navigation: renderer::NavigationPayload,
    ) -> Result<GotoOutcome, TabError> {
        self.ask(|reply| {
            Command::Navigate(NavigationCommand::Goto {
                request: Box::new(GotoRequest {
                    starter: NavigationStarter::Page,
                    purpose,
                    id: NavigationId::mint(),
                    url: url.into(),
                    blob,
                    navigation,
                    initiator: Some(initiator),
                }),
                reply,
            })
        })
        .await
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps — track in-flight popup navigations started asynchronously so paused-clock hosts do not fast-forward past them.
    pub(crate) fn begin_pending_navigation(&self) -> PendingNavigationGuard {
        self.pending_navigations.fetch_add(1, Ordering::AcqRel);
        PendingNavigationGuard(Arc::clone(&self.pending_navigations))
    }

    #[must_use]
    pub fn has_pending_navigation(&self) -> bool {
        self.pending_navigations.load(Ordering::Acquire) > 0
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#populating-a-session-history-entry
    pub(crate) async fn settle_page_navigation(
        &self,
        navigation: PageNavigation,
    ) -> Result<(), TabError> {
        self.ask(|reply| {
            Command::Navigate(NavigationCommand::SettlePageNavigation {
                navigation: Box::new(navigation),
                reply,
            })
        })
        .await
    }

    // https://html.spec.whatwg.org/multipage/links.html#handle-as-a-download
    pub(crate) async fn download_frame_navigation(
        &self,
        frame: FrameId,
        response: DownloadResponse,
    ) -> Result<(), TabError> {
        self.ask(|reply| {
            Command::Navigate(NavigationCommand::DownloadFrameNavigation {
                frame,
                response: Box::new(response),
                reply,
            })
        })
        .await
    }

    pub async fn execute_script(
        &self,
        options: ExecuteScriptOptions<'_>,
    ) -> Result<RemoteValue, TabError> {
        let ExecuteScriptOptions {
            target,
            source,
            timeout,
        } = options;
        self.ask(|reply| Command::Execute {
            target,
            source: source.into_owned(),
            timeout,
            reply,
        })
        .await
    }

    // https://developer.chrome.com/docs/extensions/reference/api/scripting#method-insertCSS
    pub async fn insert_content_css(
        &self,
        frame: FrameId,
        id: u64,
        css: &str,
        origin: ::extensions::StyleOrigin,
    ) -> Result<(), TabError> {
        self.ask(|reply| {
            Command::Css(CssCommand::Insert {
                frame,
                id,
                css: css.to_owned(),
                origin,
                reply,
            })
        })
        .await
    }

    // https://developer.chrome.com/docs/extensions/reference/api/scripting#method-removeCSS
    pub async fn remove_content_css(&self, frame: FrameId, id: u64) -> Result<(), TabError> {
        self.ask(|reply| Command::Css(CssCommand::Remove { frame, id, reply }))
            .await
    }

    // https://tc39.es/ecma262/#sec-tostring
    pub async fn evaluate_text(&self, frame: FrameId, source: &str) -> Result<String, TabError> {
        self.ask(|reply| {
            Command::Evaluate(EvaluateCommand {
                frame,
                source: source.to_owned(),
                reply,
            })
        })
        .await
    }
    pub async fn viewport(&self) -> Result<renderer::Viewport, TabError> {
        self.ask(|reply| Command::Viewport { reply }).await
    }

    // https://w3c.github.io/webdriver-bidi/#command-script-addPreloadScript — the live renderer only; later mounts read the user context.
    pub(crate) async fn install_context_script(
        &self,
        id: crate::InitScriptId,
        source: Arc<renderer::ScriptSource>,
    ) -> Result<(), TabError> {
        self.ask(|reply| Command::InstallContextScript { id, source, reply })
            .await
    }

    pub(crate) async fn remove_context_script(
        &self,
        id: crate::InitScriptId,
    ) -> Result<(), TabError> {
        self.ask(|reply| Command::RemoveInitScript { id, reply })
            .await
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#creating-a-new-auxiliary-browsing-context
    pub(crate) async fn adopt_renderer(
        &self,
        assignment: Arc<Assignment>,
        adoption: RendererAdoption,
    ) -> Result<Option<AdoptedRenderer>, TabError> {
        self.ask(|reply| Command::AdoptRenderer {
            assignment,
            adoption,
            reply,
        })
        .await
    }

    pub async fn content_size(&self, frame: FrameId) -> Result<(f32, f32), TabError> {
        self.ask(|reply| Command::ContentSize { frame, reply })
            .await
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model
    pub async fn schedule_state(&self) -> Result<renderer::ScheduleState, TabError> {
        self.ask(|reply| Command::ScheduleState { reply }).await
    }

    // https://tc39.es/ecma262/#sec-math.random
    pub async fn reseed_random(&self, seed: u64) -> Result<(), TabError> {
        self.ask(|reply| Command::ReseedRandom { seed, reply })
            .await
    }

    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::Acquire) || self.client.is_closed()
    }

    pub async fn dom(
        &self,
        frame: FrameId,
        request: renderer::DomRequest,
    ) -> Result<renderer::DomReply, TabError> {
        self.ask(|reply| {
            Command::Inspect(InspectionCommand::Dom {
                frame,
                request,
                reply,
            })
        })
        .await
    }

    // https://w3c.github.io/webdriver/#dfn-get-coordinates-relative-to-an-origin
    pub async fn resolve_action_origin(
        &self,
        frame: FrameId,
        origin: renderer::ActionOrigin,
        offset: [f64; 2],
        pointer_id: Option<String>,
    ) -> Result<Result<renderer::ResolvedActionOrigin, renderer::ActionOriginError>, TabError> {
        self.ask(|reply| {
            Command::Input(InputCommand::ResolveActionOrigin {
                frame,
                origin,
                offset,
                pointer_id,
                reply,
            })
        })
        .await
    }

    // https://w3c.github.io/webdriver/#dfn-dispatch-tick-actions
    pub async fn dispatch_input(
        &self,
        frame: FrameId,
        events: Vec<renderer::InputEvent>,
        timeout: Option<Duration>,
    ) -> Result<(), TabError> {
        self.ask(|reply| {
            Command::Input(InputCommand::DispatchInput {
                frame,
                events,
                timeout,
                reply,
            })
        })
        .await
    }

    pub async fn set_viewport(&self, viewport: renderer::Viewport) -> Result<(), TabError> {
        self.ask(|reply| Command::SetViewport {
            frame: FrameId::MAIN,
            viewport,
            reply,
        })
        .await
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setUserAgentOverride
    pub async fn set_identity(
        &self,
        identity: Override<net::ValidIdentity>,
    ) -> Result<(), TabError> {
        let identity = match identity {
            Override::Set(identity) => Some(Box::new(identity)),
            Override::Clear => None,
        };
        self.ask(|reply| Command::Emulate(EmulationCommand::SetIdentity { identity, reply }))
            .await
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setTimezoneOverride
    pub async fn set_time_zone(
        &self,
        time_zone: Override<renderer::TimeZone>,
    ) -> Result<(), TabError> {
        let time_zone = match time_zone {
            Override::Set(time_zone) => Some(time_zone),
            Override::Clear => None,
        };
        self.ask(|reply| Command::Emulate(EmulationCommand::SetTimeZone { time_zone, reply }))
            .await
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setUserAgentOverride
    pub async fn sync_identity(&self) -> Result<(), TabError> {
        self.ask(|reply| Command::Emulate(EmulationCommand::SyncIdentity { reply }))
            .await
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setTimezoneOverride
    pub async fn sync_time_zone(&self) -> Result<(), TabError> {
        self.ask(|reply| Command::Emulate(EmulationCommand::SyncTimeZone { reply }))
            .await
    }

    // https://w3c.github.io/webdriver-bidi/#get-webdriver-configuration-value
    pub async fn sync_emulation(&self) -> Result<(), TabError> {
        self.ask(|reply| Command::Emulate(EmulationCommand::SyncEmulation { reply }))
            .await
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#system-visibility-state
    // https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#pause — a page that a prompt pauses learns its state after the prompt closes, so the browser does not wait for it.
    pub(crate) async fn notify_page_state(
        &self,
        state: renderer::PageState,
    ) -> Result<(), TabError> {
        self.client
            .notify(TabNotice::PageState(state), Queue::Data)
            .await
            .map_err(|_| TabError::ActorStopped)
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setUserAgentOverride
    pub async fn identity(&self) -> Result<net::ValidIdentity, TabError> {
        self.ask(|reply| Command::Identity { reply }).await
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setExtraHTTPHeaders
    pub async fn set_extra_headers(&self, headers: Vec<(String, String)>) -> Result<(), TabError> {
        self.ask(|reply| Command::SetExtraHeaders { headers, reply })
            .await
    }

    pub async fn add_init_script(
        &self,
        source: String,
        timing: ScriptInstallTiming,
    ) -> Result<crate::InitScriptId, TabError> {
        self.add_init_script_source(renderer::ScriptSource::Page(source), timing)
            .await
    }

    // https://w3c.github.io/webdriver-bidi/#run-webdriver-bidi-preload-scripts
    pub async fn add_init_script_source(
        &self,
        source: renderer::ScriptSource,
        timing: ScriptInstallTiming,
    ) -> Result<crate::InitScriptId, TabError> {
        self.ask(|reply| Command::AddInitScript {
            source,
            timing,
            reply,
        })
        .await
    }

    pub async fn remove_init_script(&self, id: crate::InitScriptId) -> Result<(), TabError> {
        if let crate::InitScriptId::Context(_) = id {
            return Err(TabError::ForeignInitScript { id });
        }
        self.ask(|reply| Command::RemoveInitScript { id, reply })
            .await
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding
    pub async fn add_binding(
        &self,
        name: &str,
        timing: ScriptInstallTiming,
    ) -> Result<(), TabError> {
        self.ask(|reply| Command::AddBinding {
            name: name.to_owned(),
            timing,
            reply,
        })
        .await
    }

    pub async fn screenshot(
        &self,
        frame: FrameId,
        request: renderer::ScreenshotRequest,
    ) -> Result<Vec<u8>, TabError> {
        self.ask(|reply| Command::Screenshot {
            frame,
            request,
            reply,
        })
        .await
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast
    pub async fn start_screencast(
        &self,
        options: renderer::ScreencastOptions,
    ) -> Result<(), TabError> {
        self.ask(|reply| Command::Screencast(ScreencastCommand::Start { options, reply }))
            .await
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-stopScreencast
    pub async fn stop_screencast(&self) -> Result<(), TabError> {
        self.ask(|reply| Command::Screencast(ScreencastCommand::Stop { reply }))
            .await
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-screencastFrameAck
    pub async fn screencast_frame_ack(&self, session_id: u64) -> Result<(), TabError> {
        self.ask(|reply| Command::Screencast(ScreencastCommand::FrameAck { session_id, reply }))
            .await
    }

    pub async fn render(&self, frame: FrameId) -> Result<crate::wire::RgbaFrame, TabError> {
        self.ask(|reply| Command::Render { frame, reply }).await
    }

    pub async fn render_delta(&self, frame: FrameId) -> Result<renderer::FrameDelta, TabError> {
        self.ask(|reply| Command::RenderDelta { frame, reply })
            .await
    }

    pub async fn document_generation(&self, frame: FrameId) -> Result<u64, TabError> {
        self.ask(|reply| Command::DocumentGeneration { frame, reply })
            .await
    }

    pub async fn run_until_load_timeout(&self, timeout: Duration) -> Result<bool, TabError> {
        let loaded = self
            .ask(|reply| Command::RunUntilLoadTimeout { timeout, reply })
            .await?;
        Ok(loaded.is_some())
    }

    pub async fn run_until_js_true(
        &self,
        options: RunUntilJsTrueOptions<'_>,
    ) -> Result<bool, TabError> {
        Ok(self.run_until_js_value(options).await?.is_some())
    }

    pub async fn run_until_js_value(
        &self,
        options: RunUntilJsTrueOptions<'_>,
    ) -> Result<Option<RemoteValue>, TabError> {
        let RunUntilJsTrueOptions {
            target,
            source,
            timeout,
        } = options;
        self.ask(|reply| Command::RunUntilJsValue {
            target,
            source: source.into_owned(),
            timeout,
            reply,
        })
        .await
    }

    pub async fn document_url(&self, frame: FrameId) -> Result<String, TabError> {
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation — the registry commits the main URL when the document opens in the renderer, so a commit report can read it while the tab actor is still streaming the body.
        match self.tabs.frame_url(self.id, frame) {
            Some(url) if !url.is_empty() => Ok(url),
            _ => {
                self.ask(|reply| Command::Inspect(InspectionCommand::DocumentUrl { frame, reply }))
                    .await
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#concept-document-origin
    pub async fn document_origin(
        &self,
        frame: FrameId,
    ) -> Result<renderer::SerializedOrigin, TabError> {
        // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-origin — the registry commits each frame's origin with its document, so a commit report can read it while the tab actor is still streaming the body; a frame with no committed origin yet asks the actor.
        match self.tabs.frame_origin(self.id, frame) {
            Some(origin) => Ok(origin),
            None => {
                self.ask(|reply| {
                    Command::Inspect(InspectionCommand::DocumentOrigin { frame, reply })
                })
                .await
            }
        }
    }

    pub async fn document_title(&self, frame: FrameId) -> Result<String, TabError> {
        self.ask(|reply| Command::Inspect(InspectionCommand::DocumentTitle { frame, reply }))
            .await
    }

    pub fn frames(&self) -> impl std::future::Future<Output = Result<Vec<FrameInfo>, TabError>> {
        std::future::ready(Ok(self.tabs.frame_snapshot(self.id)))
    }

    pub async fn is_crashed(&self) -> Result<bool, TabError> {
        self.ask(|reply| Command::Inspect(InspectionCommand::IsCrashed { reply }))
            .await
    }

    pub async fn reload(&self, cache: ReloadCache) -> Result<(), TabError> {
        self.reload_frame(FrameId::MAIN, cache).await
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#dom-location-reload
    pub async fn reload_frame(&self, frame: FrameId, cache: ReloadCache) -> Result<(), TabError> {
        self.reload_as(NavigationId::mint(), frame, cache).await
    }

    // https://w3c.github.io/webdriver-bidi/#command-browsingContext-reload — the reload's events carry `navigation`.
    pub async fn reload_as(
        &self,
        navigation: NavigationId,
        frame: FrameId,
        cache: ReloadCache,
    ) -> Result<(), TabError> {
        self.ask(|reply| {
            Command::Inspect(InspectionCommand::Reload {
                navigation,
                frame,
                cache,
                reply,
            })
        })
        .await
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
    pub(crate) async fn prompt_to_unload(
        &self,
        frame: FrameId,
    ) -> Result<Option<UnloadPermit>, TabError> {
        self.ask(|reply| Command::Inspect(InspectionCommand::PromptToUnload { frame, reply }))
            .await
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#definitely-close
    pub(crate) async fn unload(&self, frame: FrameId) -> Result<(), TabError> {
        self.ask(|reply| Command::Inspect(InspectionCommand::Unload { frame, reply }))
            .await
    }

    // https://w3c.github.io/webdriver-bidi/#command-browsingContext-navigate — the navigation's events carry `navigation`.
    pub async fn navigate_as(
        &self,
        navigation: NavigationId,
        frame: FrameId,
        url: &str,
    ) -> Result<(), TabError> {
        if frame == FrameId::MAIN {
            return self
                .ask(|reply| {
                    Command::Navigate(NavigationCommand::Goto {
                        request: Box::new(GotoRequest {
                            starter: NavigationStarter::Client,
                            purpose: NavigationPurpose::Navigate,
                            id: navigation,
                            url: url.to_owned(),
                            blob: None,
                            navigation: renderer::NavigationPayload::get(),
                            initiator: None,
                        }),
                        reply,
                    })
                })
                .await
                .map(|_outcome| ());
        }
        self.ask(|reply| {
            Command::Inspect(InspectionCommand::NavigateFrame {
                navigation,
                frame,
                url: url.to_owned(),
                reply,
            })
        })
        .await
    }

    pub async fn stop_loading(&self) -> Result<(), TabError> {
        self.ask(|reply| Command::Inspect(InspectionCommand::StopLoading { reply }))
            .await
    }

    pub async fn opener(&self) -> Result<Option<TabId>, TabError> {
        self.ask(|reply| Command::Inspect(InspectionCommand::Opener { reply }))
            .await
    }

    pub async fn history(&self) -> Result<HistorySnapshot, TabError> {
        self.ask(|reply| Command::Inspect(InspectionCommand::History { reply }))
            .await
    }

    pub async fn traverse_history(&self, delta: i32) -> Result<(), TabError> {
        self.ask(|reply| {
            Command::Inspect(InspectionCommand::TraverseHistory {
                step: HistoryStep::Delta(delta),
                reply,
            })
        })
        .await
    }

    pub async fn traverse_to_entry(&self, entry: EntryId) -> Result<(), TabError> {
        self.ask(|reply| {
            Command::Inspect(InspectionCommand::TraverseHistory {
                step: HistoryStep::Entry(entry),
                reply,
            })
        })
        .await
    }

    pub fn subscribe(&self) -> Result<mpsc::Receiver<TabEvent>, TabError> {
        self.client
            .subscribe(EVENT_SUBSCRIBER_CAPACITY, MAX_SUBSCRIBERS)
            .map_err(|error| match error {
                exchange::Error::SubscriberLimit => TabError::ResourceLimit {
                    resource: ResourceLimit::TabSubscribers,
                },
                exchange::Error::Closed | exchange::Error::Protocol => TabError::ActorStopped,
            })
    }

    // https://w3c.github.io/webdriver-bidi/#event-script-message — subscribes now; awaiting the returned future replays the channel calls a popup's preload made before anyone subscribed.
    pub fn subscribe_with_backlog(
        &self,
    ) -> Result<
        impl Future<Output = Result<mpsc::Receiver<TabEvent>, TabError>> + Send + 'static,
        TabError,
    > {
        let events = self.subscribe()?;
        let tab = self.clone();
        Ok(async move {
            tab.ask(|reply| Command::ReleaseHeldBindings { reply })
                .await?;
            Ok(events)
        })
    }

    pub async fn last_navigation_failed(&self) -> Result<bool, TabError> {
        self.ask(|reply| Command::Inspect(InspectionCommand::LastNavigationFailed { reply }))
            .await
    }

    async fn ask<T>(&self, command: impl FnOnce(ReplySender<T>) -> Command) -> Result<T, TabError> {
        let (reply, result) = oneshot::channel();
        self.client
            .call(command(reply), Queue::Data)
            .await
            .map_err(|_| TabError::ActorStopped)?;
        result.await.unwrap_or(Err(TabError::ActorStopped))
    }
}

// https://html.spec.whatwg.org/multipage/document-sequences.html#creating-a-new-auxiliary-browsing-context
pub(crate) struct AdoptedRenderer {
    pub(crate) tab: renderer::TabState,
    // https://w3c.github.io/webdriver-bidi/#run-webdriver-bidi-preload-scripts
    pub(crate) init_scripts: Vec<crate::InitScript>,
    pub(crate) bindings: Vec<String>,
}

pub(crate) struct RemoteWindowMessage {
    pub(crate) sender: TabId,
    pub(crate) message: renderer::PostedMessage,
}

pub(crate) struct TabRuntime {
    pub(crate) renderers: Arc<RendererManager>,
    pub(crate) tabs: TabRegistry,
    pub(crate) lifecycle: LifecycleNotifier,
}

pub(crate) struct TabTask {
    pub handle: TabHandle,
    deliveries: mpsc::Sender<RemoteWindowMessage>,
    notifier: TabNotifier,
    join: Option<JoinHandle<()>>,
}

impl TabTask {
    pub(crate) fn spawn(
        id: TabId,
        network: TabNetworkHandle,
        partition: PartitionServices,
        runtime: TabRuntime,
        prompts: Arc<PromptBroker>,
        tab: NewTab,
    ) -> Self {
        let network = network.with_tab(id);
        let (client, server) = exchange::local(COMMAND_CAPACITY);
        let subscribers = client.subscriber_probe();
        let notifier = server.notifier();
        let closed = Arc::new(AtomicBool::new(false));
        let handle = TabHandle {
            id,
            user_context: tab.user_context.clone(),
            client,
            closed: Arc::clone(&closed),
            pending_navigations: Arc::new(AtomicUsize::new(0)),
            tabs: runtime.tabs.clone(),
        };
        let tab = Tab::new(
            id,
            network,
            partition,
            TabEvents {
                notifier: notifier.clone(),
                subscribers,
                prompts,
            },
            runtime,
            tab,
        );
        let (deliveries, delivery_rx) = mpsc::channel(DELIVERY_CAPACITY);
        let join = rt::spawn(coordinator_loop(server, tab, delivery_rx, closed));
        Self {
            handle,
            deliveries,
            notifier,
            join: Some(join),
        }
    }

    #[cfg(test)]
    pub(crate) fn fixture(id: TabId) -> Self {
        let (client, server) = exchange::local(1);
        let notifier = server.notifier();
        let (deliveries, _receiver) = mpsc::channel(1);
        Self {
            handle: TabHandle {
                id,
                user_context: UserContextId::default_context(),
                client,
                closed: Arc::new(AtomicBool::new(false)),
                pending_navigations: Arc::new(AtomicUsize::new(0)),
                tabs: crate::browser::TabRegistry::new(),
            },
            deliveries,
            notifier,
            join: None,
        }
    }

    pub(crate) fn deliveries(&self) -> mpsc::Sender<RemoteWindowMessage> {
        self.deliveries.clone()
    }

    pub(crate) fn emit(&self, event: TabEvent) {
        let _result = self.notifier.try_notify_lossy(event, Queue::Data);
    }

    pub(crate) async fn shutdown(&mut self) {
        let _result = timeout(
            SHUTDOWN_TIMEOUT,
            self.handle.ask(|reply| Command::Shutdown { reply }),
        )
        .await;
        if let Some(mut join) = self.join.take()
            && timeout(SHUTDOWN_TIMEOUT, &mut join).await.is_err()
        {
            join.abort();
            let _ = timeout(SHUTDOWN_TIMEOUT, &mut join).await;
        }
        self.handle.closed.store(true, Ordering::Release);
    }
}

impl Drop for TabTask {
    fn drop(&mut self) {
        self.handle.closed.store(true, Ordering::Release);
        if let Some(join) = self.join.take() {
            join.abort();
        }
    }
}

// https://w3c.github.io/webappsec-referrer-policy/#determine-requests-referrer
#[derive(Clone, Debug)]
pub(crate) struct NavigationInitiator {
    pub(crate) origin: url::Origin,
    // https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-same-site-requests — cookies follow the client of the request, which differs from its origin when a document reloads itself
    pub(crate) client: url::Origin,
    pub(crate) referrer: Option<Url>,
    pub(crate) referrer_policy: net::ReferrerPolicy,
    // https://html.spec.whatwg.org/multipage/webappapis.html#secure-contexts
    pub(crate) secure_context: bool,
    // https://w3c.github.io/webappsec-fetch-metadata/#sec-fetch-user-header
    pub(crate) user_activated: bool,
    // https://html.spec.whatwg.org/multipage/links.html#downloading-hyperlinks
    pub(crate) download: bool,
}

// https://fetch.spec.whatwg.org/#concept-request-cache-mode
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReloadCache {
    Revalidate,
    Bypass,
}

impl ReloadCache {
    #[must_use]
    pub fn from_bypass(bypass: bool) -> Self {
        if bypass {
            Self::Bypass
        } else {
            Self::Revalidate
        }
    }

    fn mode(self) -> net::RequestCache {
        match self {
            Self::Revalidate => net::RequestCache::NoCache,
            Self::Bypass => net::RequestCache::Reload,
        }
    }
}

// https://html.spec.whatwg.org/multipage/browsers.html#matching-coop
fn match_opener_policy_values(
    doc_coop: renderer::protocol::CrossOriginOpenerPolicy,
    doc_origin: &url::Origin,
    resp_coop: renderer::protocol::CrossOriginOpenerPolicy,
    resp_origin: &url::Origin,
) -> bool {
    use renderer::protocol::CrossOriginOpenerPolicy::UnsafeNone;
    if doc_coop == UnsafeNone && resp_coop == UnsafeNone {
        return true;
    }
    if doc_coop == UnsafeNone || resp_coop == UnsafeNone {
        return false;
    }
    doc_coop == resp_coop && doc_origin == resp_origin
}

// https://html.spec.whatwg.org/multipage/browsers.html#check-coop-switch
fn check_coop_switch(
    is_initial_about_blank: bool,
    resp_origin: &url::Origin,
    doc_origin: &url::Origin,
    resp_coop: renderer::protocol::CrossOriginOpenerPolicy,
    doc_coop: renderer::protocol::CrossOriginOpenerPolicy,
) -> bool {
    use renderer::protocol::CrossOriginOpenerPolicy::{
        NoopenerAllowPopups, SameOriginAllowPopups, UnsafeNone,
    };
    if is_initial_about_blank {
        if resp_coop == NoopenerAllowPopups {
            return true;
        }
        if matches!(doc_coop, SameOriginAllowPopups | NoopenerAllowPopups)
            && resp_coop == UnsafeNone
        {
            return false;
        }
    }
    !match_opener_policy_values(doc_coop, doc_origin, resp_coop, resp_origin)
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#reload
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ReloadSource {
    Document(u64),
    // https://datatracker.ietf.org/doc/html/draft-ietf-httpbis-rfc6265bis#name-reload-navigations
    UserAgent,
}

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/loader/navigation_url_loader_impl.cc — a history traversal shows the stored response without validating it
const TRAVERSAL_CACHE: net::RequestCache = net::RequestCache::ForceCache;

struct NavigationRequest {
    id: NavigationId,
    starter: NavigationStarter,
    purpose: NavigationPurpose,
    url: NavigableUrl,
    blob: Option<webstorage::NavigationBlob>,
    navigation: renderer::NavigationPayload,
    // https://fetch.spec.whatwg.org/#concept-request-cache-mode
    cache: net::RequestCache,
    initiator: Option<NavigationInitiator>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigation-hh
    replace: bool,
}

impl NavigationRequest {
    fn get(id: NavigationId, url: NavigableUrl, cache: net::RequestCache) -> Self {
        Self {
            id,
            starter: NavigationStarter::Client,
            purpose: NavigationPurpose::Navigate,
            url,
            blob: None,
            navigation: renderer::NavigationPayload::get(),
            cache,
            initiator: None,
            replace: false,
        }
    }
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate — a navigation becomes active once unloading was not canceled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NavigationPhase {
    Accepted,
    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationStarted
    Announced,
    Fetching,
}

struct ActiveNavigation {
    request: NavigationRequest,
    epoch: u64,
    phase: NavigationPhase,
}

// https://html.spec.whatwg.org/multipage/document-lifecycle.html#completely-finish-loading
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DocumentLoad {
    Loading,
    Loaded,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
enum Navigation {
    Idle,
    Active(Box<ActiveNavigation>),
    Failed,
}

impl Navigation {
    fn active(&self) -> Option<&ActiveNavigation> {
        match self {
            Self::Active(navigation) => Some(navigation.as_ref()),
            Self::Idle | Self::Failed => None,
        }
    }

    fn active_mut(&mut self) -> Option<&mut ActiveNavigation> {
        match self {
            Self::Active(navigation) => Some(navigation.as_mut()),
            Self::Idle | Self::Failed => None,
        }
    }

    fn is_active(&self) -> bool {
        matches!(self, Self::Active(_))
    }

    fn failed(&self) -> bool {
        matches!(self, Self::Failed)
    }

    fn take_active(&mut self) -> Option<ActiveNavigation> {
        match std::mem::replace(self, Self::Idle) {
            Self::Active(navigation) => Some(*navigation),
            other @ (Self::Idle | Self::Failed) => {
                *self = other;
                None
            }
        }
    }

    fn cancel(&mut self) {
        if self.is_active() {
            *self = Self::Idle;
        }
    }

    fn clear_failure(&mut self) {
        if self.failed() {
            *self = Self::Idle;
        }
    }
}

pub(crate) struct NewTab {
    // https://developer.chrome.com/docs/extensions/reference/api/offscreen — a hidden document has no window.
    pub(crate) slot: Option<TabSlot>,
    pub(crate) user_context: UserContextId,
    // https://html.spec.whatwg.org/multipage/document-sequences.html#browsing-context-name
    pub(crate) name: Option<renderer::ContextName>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
    pub(crate) opener: Option<TabId>,
    // https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-navigation-browsing-context-flag
    pub(crate) opener_frame: Option<renderer::FrameId>,
    // https://w3c.github.io/webdriver-bidi/#original-opener
    pub(crate) original_opener: Option<(TabId, renderer::FrameId)>,
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#script-closable
    pub(crate) script_created: bool,
    // https://html.spec.whatwg.org/multipage/browsers.html#popup-sandboxing-flag-set
    pub(crate) popup_sandbox: renderer::SandboxFlags,
    // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-origin
    pub(crate) document_origin: url::Origin,
    // https://html.spec.whatwg.org/multipage/webappapis.html#secure-contexts
    pub(crate) creator_secure_context: Option<bool>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setTimezoneOverride
    pub(crate) time_zone: Option<renderer::TimeZone>,
    // https://wicg.github.io/private-network-access/#integration-with-html
    pub(crate) initial_space: net::AddressSpace,
}

impl NewTab {
    pub(crate) fn browser_created(user_context: UserContextId, slot: Option<TabSlot>) -> Self {
        Self {
            slot,
            user_context,
            name: None,
            opener: None,
            opener_frame: None,
            original_opener: None,
            script_created: false,
            popup_sandbox: renderer::SandboxFlags::empty(),
            document_origin: url::Origin::new_opaque(),
            creator_secure_context: None,
            time_zone: None,
            // https://wicg.github.io/private-network-access/#integration-with-html
            initial_space: net::AddressSpace::Public,
        }
    }
}

struct TabEvents {
    notifier: TabNotifier,
    subscribers: exchange::SubscriberProbe<TabToBrowser>,
    // https://w3c.github.io/webdriver-bidi/#get-navigables-user-prompt-handler
    prompts: Arc<PromptBroker>,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MountCommit {
    Navigation,
    Silent,
}

// https://html.spec.whatwg.org/multipage/document-lifecycle.html#creating-and-initializing-a-document-object
// https://wicg.github.io/private-network-access/#integration-with-html
struct PendingMount {
    mount: Mount,
    url: Url,
    space: MainSpace,
}

// https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks
enum Binding {
    Detached { pending: Option<Box<PendingMount>> },
    Attached(AttachedRenderer),
    Crashed { pending: Option<Box<PendingMount>> },
}

struct AttachedRenderer {
    assignment: Arc<Assignment>,
    events: mpsc::Receiver<RendererWake>,
    after_crash: bool,
}

impl Binding {
    fn assignment(&self) -> Option<&Arc<Assignment>> {
        match self {
            Self::Attached(attached) => Some(&attached.assignment),
            Self::Detached { .. } | Self::Crashed { .. } => None,
        }
    }

    fn is_attached(&self) -> bool {
        matches!(self, Self::Attached(_))
    }

    fn site(&self) -> Option<&Site> {
        self.assignment().map(|assignment| &assignment.site)
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Inspector/#event-targetCrashed — the tab stays crashed until a document mounts in a new renderer.
    fn crashed(&self) -> bool {
        match self {
            Self::Crashed { .. } => true,
            Self::Attached(attached) => attached.after_crash,
            Self::Detached { .. } => false,
        }
    }

    fn events_mut(&mut self) -> Option<&mut mpsc::Receiver<RendererWake>> {
        match self {
            Self::Attached(attached) => Some(&mut attached.events),
            Self::Detached { .. } | Self::Crashed { .. } => None,
        }
    }

    fn pending(&self) -> Option<&PendingMount> {
        match self {
            Self::Detached { pending } | Self::Crashed { pending } => pending.as_deref(),
            Self::Attached(_) => None,
        }
    }

    fn pending_mut(&mut self) -> Option<&mut PendingMount> {
        match self {
            Self::Detached { pending } | Self::Crashed { pending } => pending.as_deref_mut(),
            Self::Attached(_) => None,
        }
    }

    fn take_pending(&mut self) -> Option<Box<PendingMount>> {
        match self {
            Self::Detached { pending } | Self::Crashed { pending } => pending.take(),
            Self::Attached(_) => None,
        }
    }

    fn attach(&mut self, assignment: Arc<Assignment>) {
        let events = assignment.subscribe();
        let after_crash = self.crashed();
        *self = Self::Attached(AttachedRenderer {
            assignment,
            events,
            after_crash,
        });
    }

    fn detach(&mut self) {
        if let Self::Attached(attached) = self {
            *self = if attached.after_crash {
                Self::Crashed { pending: None }
            } else {
                Self::Detached { pending: None }
            };
        }
    }

    fn crash(&mut self) -> bool {
        let newly = !self.crashed();
        let pending = self.take_pending();
        *self = Self::Crashed { pending };
        newly
    }

    fn mounted(&mut self) -> bool {
        match self {
            Self::Attached(attached) => std::mem::take(&mut attached.after_crash),
            Self::Detached { .. } | Self::Crashed { .. } => false,
        }
    }
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
#[derive(Default)]
enum RendererCommit {
    #[default]
    Auto,
    Replace,
}

struct Tab {
    id: TabId,
    user_context: UserContextId,
    // https://html.spec.whatwg.org/multipage/document-sequences.html#browsing-context-group
    browsing_context_group: BrowsingContextGroupId,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation — the mount generation whose commit was already reported when its document opened in the renderer, so the post-mount reports do not repeat it.
    committed_at_open: Option<u64>,
    partition: PartitionServices,
    renderers: Arc<RendererManager>,
    network: TabNetworkHandle,
    binding: Binding,
    // https://html.spec.whatwg.org/multipage/document-sequences.html#the-rules-for-choosing-a-navigable
    tabs: TabRegistry,
    lifecycle: LifecycleNotifier,
    // https://w3c.github.io/webdriver-bidi/#get-navigables-user-prompt-handler
    prompts: Arc<PromptBroker>,
    // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-origin
    document_origin: url::Origin,
    // https://html.spec.whatwg.org/multipage/browsers.html#cross-origin-opener-policies
    document_coop: renderer::protocol::CrossOriginOpenerPolicy,
    // https://html.spec.whatwg.org/multipage/interaction.html#system-visibility-state
    page_state: renderer::PageState,
    // https://html.spec.whatwg.org/multipage/browsers.html#popup-sandboxing-flag-set
    popup_sandbox: renderer::SandboxFlags,
    // https://html.spec.whatwg.org/multipage/webappapis.html#secure-contexts
    creator_secure_context: Option<bool>,
    document_url: Url,
    // https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setDeviceMetricsOverride — override is tab state and outlives the CDP session, unlike Chromium
    viewport: renderer::Viewport,
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-addScriptToEvaluateOnNewDocument
    init_scripts: Vec<crate::InitScript>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding
    bindings: Vec<String>,
    next_init_script: u64,
    history: SessionHistory,
    traversal: Option<TraversalTarget>,
    renderer_commit: RendererCommit,
    document: DocumentLoad,
    navigation: Navigation,
    committing_nav: Option<NavigationId>,
    // https://w3c.github.io/webdriver-bidi/#type-browsingContext-Navigation — the navigation that created the current document
    committed_nav: NavigationId,
    // https://w3c.github.io/webdriver-bidi/#command-browsingContext-navigate
    requested_navigations: HashMap<FrameId, NavigationId>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#ongoing-navigation
    began_navigations: HashMap<FrameId, NavigationId>,
    // https://github.com/whatwg/html/issues/11562 — mirrors Engine::frame_nav_gen so stale document reloads do not discard a newer pending navigation.
    frame_nav_gen: HashMap<FrameId, u64>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#stop-document-loading
    stop_generation: u64,
    nav_epoch: u64,
    mount_generation: u64,
    dial_tx: mpsc::UnboundedSender<(u64, Result<NavOutcome, DialFailure>)>,
    dial_rx: mpsc::UnboundedReceiver<(u64, Result<NavOutcome, DialFailure>)>,
    dial_cancel: Option<watch::Sender<bool>>,
    dial_guard: Option<JoinHandle<()>>,
    events: TabNotifier,
    subscribers: exchange::SubscriberProbe<TabToBrowser>,
    // https://w3c.github.io/webdriver-bidi/#event-script-message — held until the tab has a subscriber.
    held_bindings: std::collections::VecDeque<TabEvent>,
    dropped_held_bindings: usize,
    histories_stale: bool,
}

const MAX_HELD_BINDINGS: usize = 64;

impl Tab {
    fn new(
        id: TabId,
        network: TabNetworkHandle,
        partition: PartitionServices,
        events: TabEvents,
        runtime: TabRuntime,
        tab: NewTab,
    ) -> Self {
        let (dial_tx, dial_rx) = mpsc::unbounded_channel();
        let TabRuntime {
            renderers,
            tabs,
            lifecycle,
        } = runtime;
        let initial_name = tabs.name(id);
        // https://html.spec.whatwg.org/multipage/document-sequences.html#browsing-context-group
        let browsing_context_group = tabs.browsing_context_group(id);
        let document_coop = tabs.coop(id);
        let pending_mount = PendingMount {
            mount: blank_mount(renderer::TabState {
                id: Some(id.window()),
                name: initial_name.clone(),
                auxiliary_with_opener: tabs.opener(id).is_some(),
                script_created: tab.script_created,
                popup_sandbox: tab.popup_sandbox,
                secure_context: tab.creator_secure_context,
                // https://w3c.github.io/webdriver-bidi/#command-emulation-setTimezoneOverride
                time_zone: tab.time_zone.or_else(|| partition.emulation.time_zone()),
                // https://w3c.github.io/webdriver-bidi/#get-webdriver-configuration-value
                emulation: partition.emulation.resolve(Some(id)),
                page: renderer::PageState::default(),
            }),
            url: net::about_blank(),
            space: MainSpace::Inherit,
        };
        Self {
            id,
            user_context: tab.user_context,
            browsing_context_group,
            committed_at_open: None,
            partition,
            renderers,
            network,
            binding: Binding::Detached {
                pending: Some(Box::new(pending_mount)),
            },
            tabs,
            lifecycle,
            prompts: events.prompts,
            document_origin: tab.document_origin,
            document_coop,
            popup_sandbox: tab.popup_sandbox,
            page_state: renderer::PageState::default(),
            creator_secure_context: tab.creator_secure_context,
            document_url: net::about_blank(),
            viewport: renderer::DEFAULT_VIEWPORT,
            init_scripts: Vec::new(),
            bindings: Vec::new(),
            next_init_script: 1,
            history: SessionHistory::new(NavigableUrl::about_blank(), initial_name),
            traversal: None,
            renderer_commit: RendererCommit::Auto,
            document: DocumentLoad::Loading,
            navigation: Navigation::Idle,
            committing_nav: None,
            committed_nav: NavigationId::mint(),
            requested_navigations: HashMap::new(),
            began_navigations: HashMap::new(),
            frame_nav_gen: HashMap::new(),
            stop_generation: 0,
            nav_epoch: 0,
            mount_generation: 0,
            dial_tx,
            dial_rx,
            dial_cancel: None,
            dial_guard: None,
            events: events.notifier,
            subscribers: events.subscribers,
            held_bindings: std::collections::VecDeque::new(),
            dropped_held_bindings: 0,
            histories_stale: false,
        }
    }

    async fn release_held_bindings(&mut self) {
        if self.dropped_held_bindings > 0 {
            logging::warn!(
                target: "browser::tabs",
                "dropped {} held binding event(s) before subscriber attached (cap {})",
                self.dropped_held_bindings,
                MAX_HELD_BINDINGS
            );
            self.dropped_held_bindings = 0;
        }
        while let Some(event) = self.held_bindings.pop_front() {
            self.record_event(event).await;
        }
    }

    fn init_scripts_for_mount(&self) -> Vec<crate::InitScript> {
        self.partition.init_scripts.compose(&self.init_scripts)
    }

    fn bindings_for_mount(&self) -> Vec<String> {
        self.partition.init_scripts.compose_bindings(&self.bindings)
    }

    async fn load_html(&mut self, html: &str) -> Result<(), TabError> {
        let url = self.document_url.clone();
        let site = Site::for_url(&url)
            .or_else(|| self.binding.site().cloned())
            .unwrap_or_else(|| Site::opaque(self.id));
        let mount = Mount {
            head: ResponseHead {
                history: self
                    .history
                    .mount_snapshot(renderer::NavigationType::Navigate),
                viewport: Some(self.viewport),
                init_scripts: self.init_scripts_for_mount(),
                bindings: self.bindings_for_mount(),
                ..ResponseHead::local(
                    url.clone(),
                    Some("text/html; charset=utf-8".to_owned()),
                    None,
                )
            },
            tab: self.current_tab_state(),
            body: html.as_bytes().to_vec(),
        };
        // https://w3c.github.io/webdriver-bidi/#run-webdriver-bidi-preload-scripts — init scripts need the realm now, not on first touch.
        if self.document_url.scheme() == "about"
            && mount.head.init_scripts.is_empty()
            && let Binding::Detached { pending } | Binding::Crashed { pending } = &mut self.binding
        {
            *pending = Some(Box::new(PendingMount {
                mount,
                url,
                space: MainSpace::Set(net::AddressSpace::Local),
            }));
            self.document = DocumentLoad::Loaded;
            // https://html.spec.whatwg.org/multipage/document-lifecycle.html#completely-finish-loading — the initial about:blank document of a top-level traversable has no container, so nothing fires DOMContentLoaded or load.
            if !self.history.main_document_is_initial_about_blank() {
                self.record_event(TabEvent::DomContentLoaded).await;
                self.record_event(TabEvent::Load).await;
            }
            self.history.set_current_title(String::new());
            self.tabs.set_title(self.id, String::new())?;
            return Ok(());
        }
        let previous_main = self.tabs.main_document(self.id);
        if let Err(error) = self
            .mount(
                &site,
                &url,
                MainSpace::Set(net::AddressSpace::Local),
                mount,
                None,
                MountCommit::Silent,
            )
            .await
        {
            if let Err(restore) = self.tabs.restore_main_document(self.id, previous_main) {
                logging::debug!(target: "browser::tab", "document restore skipped: {restore}");
            }
            return Err(error);
        }
        let title = self.document_title(FrameId::MAIN).await;
        self.history.set_current_title(title.clone());
        self.tabs.set_title(self.id, title)?;
        Ok(())
    }

    async fn load_html_at(&mut self, url: Url, html: String) -> Result<(), TabError> {
        let url = NavigableUrl::from_url(url).map_err(|url| TabError::InvalidUrl {
            spec: url.to_string(),
        })?;
        let outgoing = self.tabs.document_name(self.id);
        self.history.sync_current_name(outgoing.as_ref());
        let name = self.tabs.name(self.id);
        let mut history = self.history.clone();
        if history
            .mount_local(url.clone(), html.clone(), name.clone())
            .is_none()
        {
            return Err(TabError::InvalidUrl {
                spec: url.to_string(),
            });
        }
        self.tabs
            .settle_document_name(self.id, outgoing.as_ref(), name)?;
        let tab = self.tab_state_at(&url);
        self.mount_local(Some(history), url, html, tab, UnloadPermit::set_by_client())
            .await
    }

    async fn import_history(
        &mut self,
        entries: Vec<ImportedHistoryEntry>,
        current_index: usize,
    ) -> Result<(), TabError> {
        let mut history = self.history.clone();
        let current =
            history
                .import(entries, current_index)
                .map_err(|error| TabError::HistoryImport {
                    message: error.to_string(),
                })?;
        self.cancel_dial();
        self.navigation.cancel();
        self.traversal = None;
        self.renderer_commit = RendererCommit::Auto;
        self.navigation.clear_failure();
        self.history = history;
        let name = self.tabs.name(self.id);
        self.history.sync_current_name(name.as_ref());
        self.sync_histories().await;
        let url = self.history.entry_navigable(current).cloned().ok_or(
            TabError::UnknownHistoryEntry {
                entry: current.get(),
            },
        )?;
        if let Some(html) = self.history.entry_local_html(current).map(str::to_owned) {
            let tab = renderer::TabState {
                name: self.history.name(current),
                ..self.current_tab_state()
            };
            return self
                .mount_local(None, url, html, tab, UnloadPermit::set_by_client())
                .await;
        }
        if self.document_url != *url.as_url() {
            self.begin_navigation(
                NavigationRequest::get(NavigationId::mint(), url, TRAVERSAL_CACHE),
                NavigationPhase::Accepted,
                UnloadPermit::set_by_client(),
            );
            self.traversal = Some(TraversalTarget {
                entry: current,
                step: self.history.current_step(),
                navigation_type: renderer::NavigationType::BackForward,
            });
        }
        Ok(())
    }

    fn local_mount(
        &self,
        history: &SessionHistory,
        url: &Url,
        html: &str,
        tab: renderer::TabState,
        navigation_type: renderer::NavigationType,
    ) -> (Site, Mount) {
        let site = Site::for_url(url)
            .or_else(|| self.binding.site().cloned())
            .unwrap_or_else(|| Site::opaque(self.id));
        let mount = Mount {
            head: ResponseHead {
                history: history.mount_snapshot(navigation_type),
                viewport: Some(self.viewport),
                init_scripts: self.init_scripts_for_mount(),
                bindings: self.bindings_for_mount(),
                ..ResponseHead::local(
                    url.clone(),
                    Some("text/html; charset=utf-8".to_owned()),
                    None,
                )
            },
            tab,
            body: html.as_bytes().to_vec(),
        };
        (site, mount)
    }

    async fn mount_local(
        &mut self,
        history: Option<SessionHistory>,
        url: NavigableUrl,
        html: String,
        tab: renderer::TabState,
        _unload: UnloadPermit,
    ) -> Result<(), TabError> {
        self.cancel_dial();
        self.navigation.cancel();
        self.traversal = None;
        self.renderer_commit = RendererCommit::Auto;
        self.navigation.clear_failure();
        let (site, mount) = if let Some(history) = &history {
            let navigation_type = renderer::NavigationType::BackForward;
            self.local_mount(history, url.as_url(), &html, tab, navigation_type)
        } else {
            self.history.unload_main_document();
            let navigation_type = renderer::NavigationType::Navigate;
            self.local_mount(&self.history, url.as_url(), &html, tab, navigation_type)
        };
        let previous_main = self.tabs.main_document(self.id);
        if let Err(error) = self
            .mount(
                &site,
                &url,
                MainSpace::Set(net::AddressSpace::Local),
                mount,
                None,
                MountCommit::Navigation,
            )
            .await
        {
            if let Err(restore) = self.tabs.restore_main_document(self.id, previous_main) {
                logging::debug!(target: "browser::tab", "document restore skipped: {restore}");
            }
            return Err(error);
        }
        if let Some(history) = history {
            self.history = history;
        }
        self.advance_document_url(url.into_url())?;
        let title = self.document_title(FrameId::MAIN).await;
        self.history.set_current_title(title.clone());
        self.tabs.set_title(self.id, title)?;
        self.record_navigated().await;
        Ok(())
    }

    async fn document_title(&mut self, frame: FrameId) -> String {
        if !self.binding.is_attached() {
            return String::new();
        }
        match execute_script(
            self,
            ExecutionTarget::Frame(frame),
            renderer::ScriptSource::BrowserStrict("String(document.title)".to_owned()),
            None,
        )
        .await
        {
            Ok(RemoteValue::String(title)) => title,
            _ => String::new(),
        }
    }

    fn begin_navigation(
        &mut self,
        mut request: NavigationRequest,
        phase: NavigationPhase,
        _unload: UnloadPermit,
    ) {
        if request.blob.is_none() {
            request.blob = self.navigation_blob(&request.url);
        }
        self.traversal = None;
        self.renderer_commit = RendererCommit::Auto;
        self.nav_epoch = self.nav_epoch.saturating_add(1);
        self.navigation.clear_failure();
        self.navigation = Navigation::Active(Box::new(ActiveNavigation {
            request,
            epoch: self.nav_epoch,
            phase,
        }));
    }

    // https://w3c.github.io/FileAPI/#blob-url-resolve
    fn navigation_blob(&self, url: &NavigableUrl) -> Option<webstorage::NavigationBlob> {
        (url.scheme() == "blob")
            .then(|| self.partition.object_urls.resolve_navigation(url.as_str()))
            .flatten()
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationStarted
    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationFailed
    async fn goto_command(&mut self, request: GotoRequest) -> Result<GotoOutcome, TabError> {
        // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps — the navigation a tab was opened for is its first one, so any other that already began or a window.stop() call canceled it.
        if matches!(request.purpose, NavigationPurpose::OpenNewTab { .. })
            && (self.began_navigations.contains_key(&FrameId::MAIN) || self.stop_generation > 0)
        {
            return Err(TabError::NavigationCanceled);
        }
        let url = match self.resolve_url(&request.url) {
            Ok(url) => url,
            Err(ResolveUrlError::Invalid) => {
                return Err(TabError::InvalidUrl { spec: request.url });
            }
            Err(ResolveUrlError::Unsupported(url)) => {
                self.record_navigation_began(request.id, FrameId::MAIN, url.to_string())
                    .await;
                self.record_navigation_failed(request.id, NavigationFailure::Failed)
                    .await;
                return Err(TabError::InvalidUrl { spec: request.url });
            }
        };
        let blob = request.blob.or_else(|| self.navigation_blob(&url));
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
        if request.navigation.method == net::Method::GET && self.navigates_to_fragment(&url) {
            self.requested_navigations.insert(FrameId::MAIN, request.id);
            if let Err(error) = self
                .renderer_request(command::NavigateFragment {
                    url: url.to_string(),
                })
                .await
            {
                self.requested_navigations.remove(&FrameId::MAIN);
                return Err(error);
            }
            self.tabs.set_main_url(self.id, url.to_string())?;
            self.document_url = url.into_url();
            return Ok(GotoOutcome::Fragment);
        }
        // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/renderer_host/navigation_controller_impl.cc — `ShouldTreatNavigationAsReload`: opening the URL already shown revalidates it
        let cache =
            if request.starter == NavigationStarter::Client && *url.as_url() == self.document_url {
                net::RequestCache::NoCache
            } else {
                net::RequestCache::Default
            };
        let navigation = NavigationRequest {
            id: request.id,
            starter: request.starter,
            purpose: request.purpose,
            url,
            blob,
            navigation: request.navigation,
            cache,
            initiator: request.initiator,
            replace: false,
        };
        let announced = self.has_live_document();
        if announced {
            self.record_navigation_began(navigation.id, FrameId::MAIN, navigation.url.to_string())
                .await;
        }
        let check = self
            .prompt_to_unload(FrameId::MAIN)
            .await
            .and_then(|permit| permit.ok_or(TabError::NavigationCanceled));
        let permit = match check {
            Ok(permit) => permit,
            Err(error) => {
                self.record_navigation_failed(navigation.id, NavigationFailure::Failed)
                    .await;
                return Err(error);
            }
        };
        let phase = if announced {
            NavigationPhase::Announced
        } else {
            NavigationPhase::Accepted
        };
        let id = navigation.id;
        self.begin_navigation(navigation, phase, permit);
        Ok(GotoOutcome::CrossDocument(id))
    }

    fn has_live_document(&self) -> bool {
        self.binding.is_attached() && !self.binding.crashed()
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
    async fn prompt_to_unload(&mut self, frame: FrameId) -> Result<Option<UnloadPermit>, TabError> {
        if !self.has_live_document() {
            return Ok(Some(UnloadPermit::nothing_unloads()));
        }
        if self.prompts.active_prompt(self.id).is_some() {
            return Ok(Some(UnloadPermit::document_paused()));
        }
        UnloadPermit::from_renderer(
            self.renderer_request(command::PromptToUnload { frame })
                .await,
        )
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#definitely-close
    async fn unload(&mut self, frame: FrameId) -> Result<(), TabError> {
        if !self.has_live_document() {
            return Ok(());
        }
        self.renderer_request(command::Unload { frame }).await
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
    async fn navigate_frame(
        &mut self,
        navigation: NavigationId,
        frame: FrameId,
        url: &str,
    ) -> Result<(), TabError> {
        let resolved = self.resolve_url(url).map_err(|_| TabError::InvalidUrl {
            spec: url.to_owned(),
        })?;
        self.requested_navigations.insert(frame, navigation);
        let result = self
            .renderer_request(command::NavigateFrame {
                frame,
                url: resolved.to_string(),
            })
            .await;
        if result.is_err() {
            self.requested_navigations.remove(&frame);
        }
        result
    }

    // https://w3c.github.io/webdriver-bidi/#type-browsingContext-Navigation — the next navigation the frame begins is the one a client requested.
    fn take_requested_navigation(&mut self, frame: FrameId) -> NavigationId {
        self.requested_navigations
            .remove(&frame)
            .unwrap_or_else(NavigationId::mint)
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
    fn navigates_to_fragment(&self, url: &NavigableUrl) -> bool {
        if url.fragment().is_none() || !self.binding.is_attached() {
            return false;
        }
        let mut current = self.document_url.clone();
        current.set_fragment(None);
        let mut target = url.as_url().clone();
        target.set_fragment(None);
        current == target
    }

    fn resolve_url(&self, spec: &str) -> Result<NavigableUrl, ResolveUrlError> {
        let url = Url::parse(spec)
            .or_else(|_| self.document_url.join(spec))
            .map_err(|_| ResolveUrlError::Invalid)?;
        NavigableUrl::from_url(url).map_err(ResolveUrlError::Unsupported)
    }

    async fn ensure_renderer(&mut self, site: &Site) -> Result<(), TabError> {
        if self.binding.site() == Some(site) {
            return Ok(());
        }
        let handle = self
            .renderers
            .acquire(crate::manager::AssignmentRequest {
                client: crate::assignment::AssignmentClient::Tab(self.id),
                lock: crate::link::RendererLock {
                    user_context: self.user_context.clone(),
                    site: site.clone(),
                    // https://html.spec.whatwg.org/multipage/document-sequences.html#browsing-context-group
                    group: RendererGroup::BrowsingContext(self.browsing_context_group),
                },
                network: self.network.clone(),
                partition: self.partition.clone(),
            })
            .await
            .map_err(|error| renderer_unavailable(&error.to_string()))?;
        // https://w3c.github.io/webdriver-bidi/#command-emulation-setUserAgentOverride
        if let Some(identity) = self.network.identity_override() {
            handle
                .request(command::SetIdentity {
                    identity: Box::new(identity),
                })
                .await?;
        }
        self.drop_renderer();
        self.binding.attach(handle);
        Ok(())
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#creating-a-new-auxiliary-browsing-context
    fn adopt_renderer(
        &mut self,
        assignment: Arc<Assignment>,
        adoption: RendererAdoption,
    ) -> Option<AdoptedRenderer> {
        let pending = self.binding.take_pending()?;
        // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks — the renderer that adopted this tab runs its initial document, so it owns that document.
        if let Err(error) = self.tabs.set_main_host(self.id, assignment.id()) {
            logging::debug!(target: "browser::tab", "adopted document host skipped: {error}");
        }
        self.binding.attach(assignment);
        self.renderer_mounted();
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#creating-a-new-browsing-context
        if adoption == RendererAdoption::Navigating {
            self.document = DocumentLoad::Loading;
        }
        // https://w3c.github.io/webdriver-bidi/#run-webdriver-bidi-preload-scripts
        Some(AdoptedRenderer {
            tab: pending.mount.tab,
            init_scripts: pending.mount.head.init_scripts,
            bindings: pending.mount.head.bindings,
        })
    }

    // https://wicg.github.io/private-network-access/#integration-with-html
    fn inherited_main_space(&self) -> net::AddressSpace {
        let committed = self.tabs.main_document(self.id).space();
        self.binding
            .pending()
            .map_or(committed, |pending| pending.space.resolve(committed))
    }

    async fn mount(
        &mut self,
        site: &Site,
        url: &Url,
        space: MainSpace,
        mount: Mount,
        dnr: Option<Box<DnrDocument>>,
        commit: MountCommit,
    ) -> Result<(), TabError> {
        let inherited = self.inherited_main_space();
        self.ensure_renderer(site).await?;
        // https://html.spec.whatwg.org/multipage/document-lifecycle.html#creating-and-initializing-a-document-object
        self.tabs.detach_frames(self.id)?;
        self.document = DocumentLoad::Loading;
        self.mount_generation = self.mount_generation.saturating_add(1);
        let generation = self.mount_generation;
        let host = self.binding.assignment().map(|renderer| renderer.id());
        self.tabs.commit_main_document(
            self.id,
            url,
            MainSpace::Set(space.resolve(inherited)),
            host,
        )?;
        if commit == MountCommit::Navigation {
            self.record_commit(url).await;
        }
        let previous_dnr = self.network.dnr_take_tab_state();
        self.commit_dnr_document(dnr);
        let result = self
            .binding
            .assignment()
            .ok_or(TabError::ActorStopped)?
            .mount(FrameId::MAIN, generation, mount)
            .await;
        if result.is_ok() {
            self.renderer_mounted();
        } else {
            self.network.dnr_restore_tab_state(previous_dnr);
            self.drop_renderer();
        }
        result
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationCommitted
    async fn record_commit(&mut self, url: &Url) {
        let navigation = self
            .navigation
            .active()
            .map(|nav| nav.request.id)
            .or(self.committing_nav)
            .unwrap_or_else(NavigationId::mint);
        self.committed_nav = navigation;
        self.record_event(TabEvent::DocumentCommitted {
            navigation,
            url: url.to_string(),
        })
        .await;
    }

    async fn record_navigated(&self) {
        self.record_event(TabEvent::Navigated {
            navigation: self.committed_nav,
        })
        .await;
    }

    async fn record_navigation_failed(&self, navigation: NavigationId, reason: NavigationFailure) {
        self.record_event(TabEvent::NavigationFailed { navigation, reason })
            .await;
    }

    fn commit_dnr_document(&self, document: Option<Box<DnrDocument>>) {
        match document {
            Some(document) => self.network.dnr_record_document(
                FrameId::MAIN,
                None,
                dnr::DocumentKind::Committed,
                &document.request,
                &document.headers,
            ),
            None => self.network.dnr_reset_tab(),
        }
    }

    async fn mount_stream(
        &mut self,
        site: &Site,
        url: &Url,
        space: MainSpace,
        mount: Mount,
        dnr: Option<Box<DnrDocument>>,
        body: NavBody,
    ) -> Result<Vec<u8>, TabError> {
        match body {
            NavBody::Bytes(bytes) => {
                let captured = bytes.clone();
                self.mount(
                    site,
                    url,
                    space,
                    Mount {
                        body: bytes,
                        ..mount
                    },
                    dnr,
                    MountCommit::Navigation,
                )
                .await?;
                Ok(captured)
            }
            NavBody::Stream(mut body) => {
                let inherited = self.inherited_main_space();
                self.ensure_renderer(site).await?;
                // https://html.spec.whatwg.org/multipage/document-lifecycle.html#creating-and-initializing-a-document-object
                self.tabs.detach_frames(self.id)?;
                self.document = DocumentLoad::Loading;
                self.mount_generation = self.mount_generation.saturating_add(1);
                let generation = self.mount_generation;
                let host = self.binding.assignment().map(|renderer| renderer.id());
                self.tabs.commit_main_document(
                    self.id,
                    url,
                    MainSpace::Set(space.resolve(inherited)),
                    host,
                )?;
                self.record_commit(url).await;
                let previous_dnr = self.network.dnr_take_tab_state();
                self.commit_dnr_document(dnr);
                let result = self
                    .stream_main_document(generation, &mount, &mut body)
                    .await;
                if result.is_err() {
                    self.network.dnr_restore_tab_state(previous_dnr);
                }
                result
            }
        }
    }

    async fn stream_main_document(
        &mut self,
        generation: u64,
        mount: &Mount,
        body: &mut net::Body,
    ) -> Result<Vec<u8>, TabError> {
        let renderer = self.binding.assignment().ok_or(TabError::ActorStopped)?;
        let stream = match renderer
            .start_response(FrameId::MAIN, generation, mount)
            .await
        {
            Ok(stream) => stream,
            Err(error) => {
                self.drop_renderer();
                return Err(error);
            }
        };
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation — the document is committed in the renderer before its body is parsed, so the commit is reported now, before any parser-inserted script can run.
        self.committed_at_open = Some(generation);
        self.prompts.gate_prompt_events(self.id);
        self.record_navigated().await;
        let mut received = 0usize;
        let capture_body = self.network.broker().is_active() || self.subscribers.has_subscribers();
        let mut captured = Vec::new();
        loop {
            match body.read_chunk().await {
                Ok(Some(chunk)) => {
                    received = received.saturating_add(chunk.len());
                    if received > MAX_RESPONSE_BODY_BYTES {
                        let _ = stream.abort(DialFailure::Limit).await;
                        self.drop_renderer();
                        return Err(renderer_unavailable(&format!(
                            "navigation body exceeds {MAX_RESPONSE_BODY_BYTES} bytes ({received} received)"
                        )));
                    }
                    if capture_body {
                        captured.extend_from_slice(&chunk);
                    }
                    if let Err(error) = stream.write(chunk).await {
                        drop(stream);
                        self.drop_renderer();
                        return Err(error);
                    }
                }
                Ok(None) => break,
                Err(error) => {
                    let failure = dial_failure(&error);
                    let _ = stream.abort(failure).await;
                    self.drop_renderer();
                    return Err(renderer_unavailable(&error.to_string()));
                }
            }
        }
        let result = stream.finish().await;
        if result.is_ok() {
            self.renderer_mounted();
        } else {
            self.drop_renderer();
        }
        result.map(|()| captured)
    }

    fn drop_renderer(&mut self) {
        if let Err(error) = self.tabs.clear_frames(self.id) {
            logging::debug!(target: "browser::tab", "frame teardown skipped: {error}");
        }
        self.history.unload_main_document();
        self.binding.detach();
    }

    fn renderer_mounted(&mut self) {
        if self.binding.mounted() {
            self.lifecycle
                .notify(BrowserLifecycleEvent::RendererReloadedAfterCrash { tab: self.id });
        }
    }

    async fn mark_crashed(&mut self) {
        self.drop_renderer();
        if self.binding.crash() {
            self.lifecycle
                .notify(BrowserLifecycleEvent::RendererCrashed { tab: self.id });
            self.record_event(TabEvent::Crashed).await;
        }
    }

    async fn deliver_window_message(
        &mut self,
        RemoteWindowMessage { sender, message }: RemoteWindowMessage,
    ) -> Result<(), TabError> {
        if self.binding.crashed() {
            return Err(TabError::RendererCrashed);
        }
        if !self.binding.is_attached() {
            self.mount_virtual().await?;
        }
        self.renderer_request(command::WindowMessage {
            sender: sender.window(),
            message,
        })
        .await
    }

    async fn renderer_request<R: RendererRequest>(
        &mut self,
        request: R,
    ) -> Result<R::Reply, TabError> {
        let renderer = self.attached_renderer().await?;
        let result = renderer.request(request).await;
        self.renderer_outcome(result).await
    }

    async fn renderer_request_bytes(
        &mut self,
        request: command::Screenshot,
    ) -> Result<Vec<u8>, TabError> {
        let renderer = self.attached_renderer().await?;
        let result = renderer.request_bytes(request).await;
        self.renderer_outcome(result).await
    }

    async fn renderer_request_rgba(
        &mut self,
        request: command::Render,
    ) -> Result<crate::wire::RgbaFrame, TabError> {
        let renderer = self.attached_renderer().await?;
        let result = renderer.request_rgba(request).await;
        self.renderer_outcome(result).await
    }

    async fn renderer_request_rgba_delta(
        &mut self,
        request: command::RenderDelta,
    ) -> Result<renderer::FrameDelta, TabError> {
        let renderer = self.attached_renderer().await?;
        let result = renderer.request_rgba_delta(request).await;
        self.renderer_outcome(result).await
    }

    async fn attached_renderer(&mut self) -> Result<Arc<Assignment>, TabError> {
        if self.binding.crashed() {
            return Err(TabError::RendererCrashed);
        }
        if !self.binding.is_attached() {
            self.mount_virtual().await?;
        }
        self.binding
            .assignment()
            .cloned()
            .ok_or(TabError::ActorStopped)
    }

    async fn renderer_outcome<T>(&mut self, result: Result<T, TabError>) -> Result<T, TabError> {
        match result {
            Err(TabError::ActorStopped | TabError::RendererUnavailable { .. }) => {
                self.mark_crashed().await;
                Err(TabError::RendererCrashed)
            }
            Err(TabError::RequestTimedOut { elapsed }) => {
                self.mark_crashed().await;
                Err(TabError::RequestTimedOut { elapsed })
            }
            Err(TabError::ProtocolMismatch { message }) => {
                self.mark_crashed().await;
                Err(TabError::ProtocolMismatch { message })
            }
            other => other,
        }
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#concept-document-origin
    async fn document_origin_in(
        &mut self,
        frame: FrameId,
    ) -> Result<renderer::SerializedOrigin, TabError> {
        if !self.binding.is_attached() {
            return unmounted_document_origin(frame, &self.document_origin, self.popup_sandbox);
        }
        self.renderer_request(command::DocumentState { frame })
            .await
            .map(|state| state.origin)
    }

    async fn renderer_document_state(&mut self) -> Option<renderer::DocumentLoadState> {
        self.binding.assignment()?;
        self.renderer_request(command::DocumentState {
            frame: FrameId::MAIN,
        })
        .await
        .ok()
    }

    async fn mount_virtual(&mut self) -> Result<(), TabError> {
        let pending = self.binding.take_pending();
        let (mut mount, url, space) = match pending.map(|pending| *pending) {
            Some(pending) => (pending.mount, pending.url, pending.space),
            None => (
                blank_mount(self.current_tab_state()),
                self.document_url.clone(),
                MainSpace::Inherit,
            ),
        };
        mount.head.viewport = Some(self.viewport);
        mount.head.init_scripts = self.init_scripts_for_mount();
        mount.head.bindings = self.bindings_for_mount();
        let site = Site::for_url(&url)
            .or_else(|| self.binding.site().cloned())
            .unwrap_or_else(|| Site::opaque(self.id));
        self.mount(&site, &url, space, mount, None, MountCommit::Silent)
            .await
    }

    // https://fetch.spec.whatwg.org/#data-url-processor
    // https://w3c.github.io/FileAPI/#blob-url-resolve
    fn take_data_navigation(&mut self) -> Option<ActiveNavigation> {
        let local = self.navigation.active().is_some_and(|nav| {
            nav.phase != NavigationPhase::Fetching
                && (matches!(nav.request.url.scheme(), "data" | "blob")
                    || (nav.request.url.scheme() == "about" && nav.request.url.path() == "blank"))
        });
        if !local {
            return None;
        }
        self.navigation.take_active()
    }

    async fn run_data_navigation(
        &mut self,
        ActiveNavigation { request, phase, .. }: ActiveNavigation,
    ) {
        let NavigationRequest {
            id: nav_id,
            url,
            blob,
            ..
        } = request;
        self.committing_nav = Some(nav_id);
        if phase == NavigationPhase::Accepted {
            self.record_navigation_began(nav_id, FrameId::MAIN, url.to_string())
                .await;
        }
        let mounted = self.commit_data_navigation(url, blob).await;
        if mounted {
            self.navigation.clear_failure();
        }
        if mounted {
            self.record_navigated().await;
        } else {
            self.record_navigation_failed(nav_id, NavigationFailure::Failed)
                .await;
        }
        self.committing_nav = None;
    }

    fn decode_local_navigation(
        url: &NavigableUrl,
        blob: Option<webstorage::NavigationBlob>,
    ) -> Option<(String, Vec<u8>, Option<url::Origin>)> {
        if url.scheme() == "about" && url.path() == "blank" {
            return Some((
                "text/html; charset=utf-8".to_owned(),
                b"<!doctype html><title></title>".to_vec(),
                None,
            ));
        }
        if url.scheme() == "blob" {
            let blob = blob?;
            return Some((
                blob.content_type.to_string(),
                blob.contents.to_vec(),
                blob.origin,
            ));
        }
        let (content_type, body) = renderer::decode_data_url_bounded(url.as_str())?;
        Some((content_type, body, None))
    }

    async fn commit_data_navigation(
        &mut self,
        url: NavigableUrl,
        blob: Option<webstorage::NavigationBlob>,
    ) -> bool {
        let Some((content_type, body, blob_origin)) = Self::decode_local_navigation(&url, blob)
        else {
            self.navigation = Navigation::Failed;
            return false;
        };
        let site = if self.popup_sandbox.origin_is_opaque() {
            Site::opaque(self.id)
        } else {
            blob_origin
                .as_ref()
                .and_then(Site::for_origin)
                .or_else(|| Site::for_url(&url))
                .unwrap_or_else(|| Site::opaque(self.id))
        };
        self.commit_local_document(url.clone(), url, content_type, body, site, false)
            .await
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
    async fn commit_local_document(
        &mut self,
        document_url: NavigableUrl,
        history_url: NavigableUrl,
        content_type: String,
        body: Vec<u8>,
        site: Site,
        opaque_origin: bool,
    ) -> bool {
        let previous_csp = self.tabs.main_csp(self.id);
        if let Err(error) = self
            .tabs
            .reset_main_sandbox(self.id, renderer::SandboxFlags::empty())
        {
            logging::debug!(target: "browser::tab", "sandbox reset skipped: {error}");
            self.navigation = Navigation::Failed;
            return false;
        }
        self.sync_outgoing_name();
        let state = self.commit_state(&history_url);
        let navigation_type = self.navigation_type();
        let commit = self.history_commit(
            &history_url,
            &state,
            renderer::DocumentRequest::default(),
            false,
        );
        let mut history = self.history.clone();
        if !history.commit(commit) {
            if let Err(error) = self.tabs.reset_main_sandbox(self.id, previous_csp) {
                logging::debug!(target: "browser::tab", "sandbox restore skipped: {error}");
            }
            self.navigation = Navigation::Failed;
            return false;
        }
        let names = match self.tabs.commit_name(self.id, state.name.as_ref()) {
            Ok(names) => names,
            Err(error) => {
                logging::error!(
                    target: "browser::tab",
                    "name commit failed for tab {}: {error}",
                    self.id
                );
                self.navigation = Navigation::Failed;
                return false;
            }
        };
        let previous_main = self.tabs.main_document(self.id);
        let mount = Mount {
            head: ResponseHead {
                history: history.mount_snapshot(navigation_type),
                viewport: Some(self.viewport),
                init_scripts: self.init_scripts_for_mount(),
                bindings: self.bindings_for_mount(),
                ..ResponseHead::local(document_url.as_url().clone(), Some(content_type), None)
            },
            tab: state,
            body,
        };
        if let Err(error) = self
            .mount(
                &site,
                &document_url,
                MainSpace::Inherit,
                mount,
                None,
                MountCommit::Navigation,
            )
            .await
        {
            drop(names);
            if let Err(error) = self.tabs.restore_main_document(self.id, previous_main) {
                logging::debug!(target: "browser::tab", "document restore skipped: {error}");
            }
            if let Err(error) = self.tabs.reset_main_sandbox(self.id, previous_csp) {
                logging::debug!(target: "browser::tab", "sandbox restore skipped: {error}");
            }
            logging::error!(
                target: "browser::tab",
                "local navigation mount failed for {}: {error}",
                log_url(&document_url)
            );
            self.navigation = Navigation::Failed;
            return false;
        }
        names.accept();
        self.history = history;
        if let Err(error) = self.advance_document_url(document_url.into_url()) {
            logging::debug!(target: "browser::tab", "document advance skipped: {error}");
            self.navigation = Navigation::Failed;
            return false;
        }
        // https://html.spec.whatwg.org/multipage/document-lifecycle.html#navigate-ua-inline
        if opaque_origin {
            self.document_origin = url::Origin::new_opaque();
        }
        let title = self.document_title(FrameId::MAIN).await;
        self.history.set_current_title(title.clone());
        if let Err(error) = self.tabs.set_title(self.id, title) {
            logging::debug!(target: "browser::tab", "title update skipped: {error}");
        }
        true
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#navigate-ua-inline — Chrome and Firefox also commit a user agent page on a network error, so the tab leaves the old document and its load event fires.
    async fn commit_error_document(&mut self, requested: &Url, failure: &DialFailure) {
        let document_url = NavigableUrl::about_blank();
        let history_url =
            NavigableUrl::from_url(requested.clone()).unwrap_or_else(|_| document_url.clone());
        let detail = format!("{failure:?}");
        let target = log_url(requested);
        let body = format!(
            "<!doctype html><meta charset=utf-8><title>This page could not be loaded</title>\
             <h1>This page could not be loaded</h1>\
             <p>The page at <code>{target}</code> could not be loaded ({detail}).</p>"
        );
        if self
            .commit_local_document(
                document_url,
                history_url,
                "text/html; charset=utf-8".to_owned(),
                body.into_bytes(),
                Site::opaque(self.id),
                true,
            )
            .await
        {
            self.record_navigated().await;
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
    fn auxiliary_with_opener(&self) -> bool {
        self.tabs
            .opener(self.id)
            .is_some_and(|opener| self.tabs.tab(opener).is_some())
    }

    fn current_tab_state(&self) -> renderer::TabState {
        renderer::TabState {
            id: Some(self.id.window()),
            name: self.tabs.name(self.id),
            auxiliary_with_opener: self.auxiliary_with_opener(),
            script_created: self.tabs.is_script_created(self.id),
            popup_sandbox: self.popup_sandbox,
            secure_context: None,
            time_zone: self.time_zone(),
            emulation: self.emulation(),
            page: self.page_state,
        }
    }

    // https://w3c.github.io/webdriver-bidi/#get-webdriver-configuration-value
    fn emulation(&self) -> renderer::Emulation {
        self.partition.emulation.resolve(Some(self.id))
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setTimezoneOverride
    fn time_zone(&self) -> Option<renderer::TimeZone> {
        self.tabs
            .time_zone(self.id)
            .or_else(|| self.partition.emulation.time_zone())
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
    // https://html.spec.whatwg.org/multipage/webappapis.html#secure-contexts
    fn tab_state_at(&self, url: &Url) -> renderer::TabState {
        let mut state = self.current_tab_state();
        if !self.keeps_target_name_at(url) {
            state.name = None;
        }
        if matches!(url.scheme(), "about" | "blob") {
            state.secure_context = self.creator_secure_context;
        }
        state
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
    // https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-origin-browsing-context-flag
    fn keeps_target_name_at(&self, url: &Url) -> bool {
        if self.auxiliary_with_opener() || url.scheme() == "about" {
            return true;
        }
        // https://w3c.github.io/webappsec-csp/#sandbox
        let active = self
            .tabs
            .frame_sandbox(self.id, renderer::FrameId::MAIN)
            .unwrap_or(self.popup_sandbox);
        !active.origin_is_opaque() && web_origin::from_url(url) == self.document_origin
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
    fn advance_document_url(&mut self, url: Url) -> Result<(), TabError> {
        if url.scheme() != "about" {
            self.document_origin = web_origin::from_url(&url);
        }
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation — the document was mounted and committed already, so this only advances its URL record.
        self.tabs.advance_main_document(self.id, &url)?;
        self.document_url = url;
        Ok(())
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
    async fn commit_main_navigation(
        &mut self,
        url: NavigableUrl,
        outgoing_name: Option<&renderer::ContextName>,
        request: renderer::DocumentRequest,
    ) {
        if !site_allows_main_url(self.binding.site(), url.as_url()) {
            return;
        }
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
        self.history.sync_current_name(outgoing_name);
        let name = self.tabs.name(self.id);
        let commit = match std::mem::take(&mut self.renderer_commit) {
            RendererCommit::Replace => Commit::Replace {
                url: url.clone(),
                name: name.clone(),
                request,
            },
            RendererCommit::Auto => self.cross_document_commit(&url, name.clone(), request),
        };
        self.history.commit(commit);
        if let Err(error) = self.tabs.settle_document_name(self.id, outgoing_name, name) {
            logging::debug!(target: "browser::tab", "document name skipped: {error}");
            return;
        }
        if let Err(error) = self.advance_document_url(url.into_url()) {
            logging::debug!(target: "browser::tab", "document advance skipped: {error}");
            return;
        }
        self.document = DocumentLoad::Loading;
        self.navigation.clear_failure();
        let url = self.document_url.clone();
        self.record_commit(&url).await;
        self.record_navigated().await;
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#navigable
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
    fn commit_state(&self, url: &Url) -> renderer::TabState {
        match self.traversal {
            Some(target) => renderer::TabState {
                name: self.history.name(target.entry),
                ..self.current_tab_state()
            },
            None => self.tab_state_at(url),
        }
    }

    async fn launch_navigation(&mut self) {
        let Some(nav) = self.navigation.active() else {
            return;
        };
        let phase = nav.phase;
        if phase == NavigationPhase::Fetching {
            return;
        }
        let epoch = nav.epoch;
        let url = nav.request.url.as_url().clone();
        let fetch = crate::network::NavigationFetch {
            url: url.clone(),
            initiator: nav.request.initiator.clone(),
            payload: nav.request.navigation.clone(),
            cache: nav.request.cache,
        };
        self.cancel_dial();
        let (cancel, cancel_rx) = watch::channel(false);
        let guard = self
            .network
            .dial_navigation(epoch, fetch, self.dial_tx.clone(), cancel_rx);
        self.dial_cancel = Some(cancel);
        self.dial_guard = Some(guard);
        if let Some(nav) = self.navigation.active_mut() {
            nav.phase = NavigationPhase::Fetching;
        }
        let navigation = self
            .navigation
            .active()
            .map_or_else(NavigationId::mint, |nav| nav.request.id);
        if phase == NavigationPhase::Accepted {
            self.record_navigation_began(navigation, FrameId::MAIN, url.to_string())
                .await;
        }
        self.record_navigation_requested(navigation, &url).await;
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Network/#event-requestWillBeSent
    async fn record_navigation_requested(&self, navigation: NavigationId, url: &Url) {
        let _ = self
            .events
            .notify(
                TabEvent::NavigationRequested {
                    navigation,
                    url: url.to_string(),
                },
                Queue::Data,
            )
            .await;
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#populating-a-session-history-entry
    async fn settle_page_navigation(&mut self, navigation: PageNavigation) {
        let PageNavigation {
            document_id,
            url,
            payload,
            initiator,
            result,
        } = navigation;
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#ongoing-navigation — a newer document ended the navigation of the one before it.
        let superseded = document_id != self.tabs.main_document_id(self.id);
        // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/renderer_host/navigator.cc — `ShouldIgnoreIncomingRendererRequest`: a page cannot replace a navigation the client started.
        if superseded || self.navigation.is_active() {
            if let Ok(response) = result {
                response.abort("net::ERR_ABORTED");
            }
            return;
        }
        let Ok(navigable) = NavigableUrl::from_url(url.clone()) else {
            return;
        };
        let id = self
            .began_navigations
            .get(&FrameId::MAIN)
            .copied()
            .unwrap_or_else(NavigationId::mint);
        self.record_navigation_requested(id, &url).await;
        let replace = matches!(
            std::mem::take(&mut self.renderer_commit),
            RendererCommit::Replace
        );
        self.begin_navigation(
            NavigationRequest {
                navigation: payload,
                replace,
                ..NavigationRequest::get(id, navigable, net::RequestCache::Default)
            },
            NavigationPhase::Announced,
            UnloadPermit::checked_by_page(),
        );
        let result = match result {
            Ok(response) => Ok(self.network.main_document(response, &initiator).await),
            Err(failure) => Err(failure),
        };
        Box::pin(self.handle_navigation(self.nav_epoch, result)).await;
    }

    fn cancel_dial(&mut self) {
        if let Some(cancel) = self.dial_cancel.take() {
            let _ = cancel.send(true);
        }
        if let Some(guard) = self.dial_guard.take() {
            guard.abort();
        }
    }

    async fn handle_navigation(&mut self, epoch: u64, result: Result<NavOutcome, DialFailure>) {
        if self
            .navigation
            .active()
            .is_none_or(|nav| nav.epoch != epoch)
        {
            return;
        }
        let Some(ActiveNavigation { request, .. }) = self.navigation.take_active() else {
            return;
        };
        self.dial_cancel = None;
        self.dial_guard = None;
        self.committing_nav = Some(request.id);
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#populating-a-session-history-entry — a response with an attachment disposition is handed to the download path.
        let result = match result {
            Ok(outcome) if download::is_attachment(&outcome.headers) => {
                self.traversal = None;
                // https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-downloads-browsing-context-flag
                let sandbox = self
                    .tabs
                    .frame_sandbox(self.id, FrameId::MAIN)
                    .unwrap_or(self.popup_sandbox);
                if sandbox.contains(net::SandboxFlag::Downloads) {
                    if let Some(ref req_meta) = outcome.request_meta
                        && matches!(outcome.body, NavBody::Stream(_))
                    {
                        self.network.broker().fetch_error(
                            req_meta,
                            &outcome.final_url,
                            "net::ERR_ABORTED",
                        );
                    }
                    self.navigation = Navigation::Failed;
                    self.record_navigation_failed(request.id, NavigationFailure::Aborted)
                        .await;
                    self.committing_nav = None;
                    return;
                }
                let url = outcome.final_url.clone();
                let source = DownloadSource::NavigationResponse {
                    network: self.network.clone(),
                    response: Box::new(outcome.into()),
                };
                self.committing_nav = None;
                self.download_navigation(FrameId::MAIN, url, source, request.purpose)
                    .await;
                return;
            }
            other => other,
        };
        self.document = DocumentLoad::Loading;
        self.network
            .set_subresources_bypass_cache(request.cache == net::RequestCache::Reload);
        match result {
            Ok(outcome) => {
                let replaces = request.replace || self.replaces_current_entry(&request);
                let sent = renderer::DocumentRequest::sent(
                    request.navigation,
                    &outcome.final_method,
                    outcome.head.referrer.clone(),
                );
                Box::pin(self.handle_navigation_ok(request.id, outcome, sent, replaces)).await;
            }
            Err(failure) => {
                self.handle_navigation_err(request.id, request.url.as_url(), &failure)
                    .await;
            }
        }
        self.committing_nav = None;
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate — "auto" replaces for the current URL, from the browser UI or the same origin.
    fn replaces_current_entry(&self, request: &NavigationRequest) -> bool {
        matches!(request.purpose, NavigationPurpose::Navigate)
            && self.history.entry_url(self.history.current_entry()) == Some(request.url.as_url())
            && (request.starter == NavigationStarter::Client
                || request
                    .initiator
                    .as_ref()
                    .is_some_and(|initiator| initiator.origin == self.document_origin))
    }

    async fn handle_navigation_ok(
        &mut self,
        navigation: NavigationId,
        outcome: NavOutcome,
        document_request: renderer::DocumentRequest,
        replaces: bool,
    ) {
        let status = outcome.status;
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#process-a-navigate-response
        if status == 204 || status == 205 {
            if let Some(ref req_meta) = outcome.request_meta
                && matches!(outcome.body, NavBody::Stream(_))
            {
                let resp_meta = crate::intercept::ResponseMeta {
                    url: outcome.final_url.clone(),
                    status,
                    status_text: outcome.status_text.clone(),
                    headers: outcome.headers.clone(),
                    mime_type: String::new(),
                    from_cache: false,
                };
                self.network
                    .broker()
                    .response_completed(req_meta, &resp_meta, 0);
            }
            self.traversal = None;
            self.navigation = Navigation::Failed;
            self.record_navigation_failed(navigation, NavigationFailure::Aborted)
                .await;
            return;
        }
        let status_text = outcome.status_text.clone();
        let final_url = outcome.final_url.clone();
        let url = final_url.to_string();
        let headers = outcome.headers.clone();
        let request_meta = outcome.request_meta.clone();
        let streamed = matches!(outcome.body, NavBody::Stream(_));
        if let Some(body) = self
            .commit_navigation(outcome, document_request, replaces)
            .await
        {
            if let Some(ref req_meta) = request_meta
                && streamed
            {
                let resp_meta = crate::intercept::ResponseMeta {
                    url: final_url.clone(),
                    status,
                    status_text: status_text.clone(),
                    headers: headers.clone(),
                    mime_type: crate::network::mime_from_headers(&headers),
                    from_cache: false,
                };
                self.network
                    .broker()
                    .record_body(req_meta.request_id, req_meta.tab, &body);
                self.network
                    .broker()
                    .response_completed(req_meta, &resp_meta, body.len());
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Network/#event-responseReceived
            self.record_event(TabEvent::NavigationResponded {
                navigation,
                status,
                status_text,
                url,
                headers,
                request_id: request_meta.as_ref().map(|meta| meta.request_id),
                body_len: body.len(),
            })
            .await;
            // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation — a streamed document already reported its commit when it opened in the renderer.
            if self.committed_at_open.take() != Some(self.mount_generation) {
                self.record_navigated().await;
            }
            self.prompts.release_prompt_events(self.id);
        } else {
            if let Some(ref req_meta) = request_meta
                && streamed
            {
                self.network
                    .broker()
                    .fetch_error(req_meta, &final_url, "net::ERR_FAILED");
            }
            self.record_navigation_failed(navigation, NavigationFailure::Failed)
                .await;
        }
    }

    async fn handle_navigation_err(
        &mut self,
        navigation: NavigationId,
        url: &Url,
        failure: &DialFailure,
    ) {
        logging::error!(
            target: "browser::tab",
            "navigation dial failed for {}: {failure:?}",
            log_url(url)
        );
        let detail = format!("{failure:?}").to_ascii_lowercase();
        let reason = if detail.contains("refused") {
            NavigationFailure::ConnectionRefused
        } else if detail.contains("tls")
            || detail.contains("cert")
            || detail.contains("ssl")
            || detail.contains("handshake")
        {
            NavigationFailure::CertAuthorityInvalid
        } else {
            NavigationFailure::Failed
        };
        self.navigation = Navigation::Failed;
        self.record_navigation_failed(navigation, reason).await;
        if !matches!(failure, DialFailure::Cancelled) {
            self.commit_error_document(url, failure).await;
        }
        self.traversal = None;
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#create-navigation-params-by-fetching
    fn prepare_navigation_commit(&self, outcome: &mut NavOutcome) -> Option<(Url, NavigableUrl)> {
        // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-csp-is-bypassed
        if self.emulation().bypass_csp {
            outcome.head.bypass_csp();
        }
        let final_url = outcome.head.url.clone();
        let navigable = NavigableUrl::from_url(final_url.clone()).ok()?;
        let policy = outcome.head.source.policy();
        let blocked_coop = (!self.popup_sandbox.is_empty() || !policy.sandbox.is_empty())
            && policy.cross_origin_opener_policy
                != renderer::protocol::CrossOriginOpenerPolicy::UnsafeNone
            && secure_context::is_potentially_trustworthy(&final_url);
        (!blocked_coop).then_some((final_url, navigable))
    }

    async fn commit_navigation(
        &mut self,
        mut outcome: NavOutcome,
        document_request: renderer::DocumentRequest,
        replaces: bool,
    ) -> Option<Vec<u8>> {
        let Some((final_url, navigable)) = self.prepare_navigation_commit(&mut outcome) else {
            self.navigation = Navigation::Failed;
            return None;
        };
        // https://html.spec.whatwg.org/multipage/browsers.html#obtain-browsing-context-navigation
        let response_coop = outcome
            .head
            .source
            .policy()
            .effective_coop(secure_context::is_potentially_trustworthy(&final_url));
        // https://wicg.github.io/private-network-access/#integration-with-html
        let address_space = outcome.head.source.policy().address_space;
        let site = Site::for_url(&final_url).unwrap_or_else(|| Site::opaque(self.id));
        // https://w3c.github.io/webappsec-csp/#sandbox
        let csp = outcome.head.source.policy().sandbox;
        let response_origin = if self.popup_sandbox.union(csp).origin_is_opaque() {
            url::Origin::new_opaque()
        } else {
            web_origin::from_url(&final_url)
        };
        let swap_group = check_coop_switch(
            self.history.main_document_is_initial_about_blank(),
            &response_origin,
            &self.document_origin,
            response_coop,
            self.document_coop,
        );
        let previous_csp = self.tabs.main_csp(self.id);
        let previous_coop = self.document_coop;
        if let Err(error) = self.tabs.reset_main_sandbox(self.id, csp) {
            logging::debug!(target: "browser::tab", "sandbox reset skipped: {error}");
            self.navigation = Navigation::Failed;
            return None;
        }
        self.tabs.set_coop(self.id, response_coop);
        self.sync_outgoing_name();
        let mut state = self.commit_state(&final_url);
        if swap_group {
            state.name = None;
            state.auxiliary_with_opener = false;
        }
        let navigation_type = self.navigation_type();
        let commit = self.history_commit(&navigable, &state, document_request, replaces);
        let mut history = self.history.clone();
        if !history.commit(commit) {
            if let Err(error) = self.tabs.reset_main_sandbox(self.id, previous_csp) {
                logging::debug!(target: "browser::tab", "sandbox restore skipped: {error}");
            }
            logging::error!(
                target: "browser::tab",
                "navigation rejected by history for {}",
                log_url(&final_url)
            );
            self.navigation = Navigation::Failed;
            return None;
        }
        if swap_group && !self.apply_coop_group_swap() {
            self.navigation = Navigation::Failed;
            return None;
        }
        let head = ResponseHead {
            history: history.mount_snapshot(navigation_type),
            viewport: Some(self.viewport),
            init_scripts: self.init_scripts_for_mount(),
            bindings: self.bindings_for_mount(),
            ..outcome.head
        };
        let dnr = outcome.dnr.take();
        let Some(body) = self
            .mount_committed_navigation(
                &site,
                &final_url,
                address_space,
                Mount {
                    head,
                    tab: state,
                    body: Vec::new(),
                },
                dnr,
                outcome.body,
                previous_coop,
                previous_csp,
            )
            .await
        else {
            self.navigation = Navigation::Failed;
            return None;
        };
        if !self
            .finish_committed_navigation(history, response_coop, final_url, response_origin)
            .await
        {
            self.navigation = Navigation::Failed;
            return None;
        }
        Some(body)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "mount rollback needs the navigation target, response head, and previous policy state"
    )]
    async fn mount_committed_navigation(
        &mut self,
        site: &Site,
        final_url: &Url,
        address_space: net::AddressSpace,
        mount: Mount,
        dnr: Option<Box<DnrDocument>>,
        body: NavBody,
        previous_coop: renderer::protocol::CrossOriginOpenerPolicy,
        previous_csp: renderer::protocol::SandboxFlags,
    ) -> Option<Vec<u8>> {
        let names = match self.tabs.commit_name(self.id, mount.tab.name.as_ref()) {
            Ok(names) => names,
            Err(error) => {
                logging::error!(
                    target: "browser::tab",
                    "name commit failed for tab {}: {error}",
                    self.id
                );
                return None;
            }
        };
        let previous_main = self.tabs.main_document(self.id);
        let body = match self
            .mount_stream(
                site,
                final_url,
                MainSpace::Set(address_space),
                mount,
                dnr,
                body,
            )
            .await
        {
            Ok(body) => body,
            Err(error) => {
                drop(names);
                self.tabs.set_coop(self.id, previous_coop);
                self.restore_failed_mount(previous_main, previous_csp);
                logging::error!(
                    target: "browser::tab",
                    "navigation mount failed for {}: {error}",
                    log_url(final_url)
                );
                self.committed_at_open = None;
                self.prompts.release_prompt_events(self.id);
                return None;
            }
        };
        names.accept();
        Some(body)
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#obtain-browsing-context-navigation
    fn apply_coop_group_swap(&mut self) -> bool {
        match self.tabs.swap_browsing_context_group(self.id) {
            Ok(group) => {
                self.browsing_context_group = group;
                self.drop_renderer();
                true
            }
            Err(error) => {
                logging::error!(
                    target: "browser::tab",
                    "browsing context group swap failed for tab {}: {error}",
                    self.id
                );
                false
            }
        }
    }

    async fn finish_committed_navigation(
        &mut self,
        history: SessionHistory,
        response_coop: renderer::protocol::CrossOriginOpenerPolicy,
        final_url: Url,
        response_origin: url::Origin,
    ) -> bool {
        self.history = history;
        self.frame_nav_gen.clear();
        self.document_coop = response_coop;
        if let Err(error) = self.advance_document_url(final_url) {
            logging::debug!(target: "browser::tab", "document advance skipped: {error}");
            return false;
        }
        self.document_origin = response_origin;
        let title = self.document_title(FrameId::MAIN).await;
        self.history.set_current_title(title.clone());
        if let Err(error) = self.tabs.set_title(self.id, title) {
            logging::debug!(target: "browser::tab", "title update skipped: {error}");
        }
        true
    }

    fn restore_failed_mount(
        &mut self,
        previous_main: crate::frames::MainDocument,
        previous_csp: renderer::SandboxFlags,
    ) {
        if let Err(error) = self.tabs.restore_main_document(self.id, previous_main) {
            logging::debug!(target: "browser::tab", "document restore skipped: {error}");
        }
        if let Err(error) = self.tabs.reset_main_sandbox(self.id, previous_csp) {
            logging::debug!(target: "browser::tab", "sandbox restore skipped: {error}");
        }
    }

    async fn handle_renderer_event(&mut self, frame: FrameId, event: &RendererEvent) {
        match event {
            RendererEvent::Browser(event) => self.handle_browser_event(frame, event).await,
            RendererEvent::Timer(id) => self.record_event(TabEvent::Timer(id.get())).await,
            RendererEvent::Fetch { status } => {
                self.record_event(TabEvent::Fetch { status: *status }).await;
            }
            RendererEvent::FetchFailed => self.record_event(TabEvent::FetchFailed).await,
            RendererEvent::ScriptFailed => self.record_event(TabEvent::ScriptFailed).await,
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
    async fn handle_frame_navigation_started(
        &mut self,
        frame: FrameId,
        url: &str,
        replace: bool,
        entry: EntryId,
        pending: bool,
    ) {
        let Some(url) = Url::parse(url)
            .ok()
            .and_then(|url| NavigableUrl::from_child_url(url).ok())
        else {
            return;
        };
        let navigation = self.take_requested_navigation(frame);
        self.record_navigation_began(navigation, frame, url.to_string())
            .await;
        self.record_event(TabEvent::NavigationStarted {
            navigation,
            url: url.to_string(),
            replace,
            pending,
        })
        .await;
        *self.frame_nav_gen.entry(frame).or_insert(0) += 1;
        self.history
            .begin(frame, url, replace, entry, None, pending);
    }

    async fn record_or_hold_binding(&mut self, frame: FrameId, name: &str, payload: &str) {
        let event = TabEvent::Binding {
            frame,
            name: name.to_string(),
            payload: payload.to_string(),
        };
        if self.subscribers.has_subscribers() {
            self.release_held_bindings().await;
            self.record_event(event).await;
        } else {
            if self.held_bindings.len() >= MAX_HELD_BINDINGS {
                let _ = self.held_bindings.pop_front();
                self.dropped_held_bindings = self.dropped_held_bindings.saturating_add(1);
            }
            self.held_bindings.push_back(event);
        }
    }

    async fn handle_browser_event(&mut self, frame: FrameId, event: &BrowserEvent) {
        match event {
            BrowserEvent::Navigated {
                url,
                outgoing_name,
                request,
            } => {
                self.handle_renderer_navigated(frame, url, outgoing_name.as_ref(), request.clone())
                    .await;
            }
            BrowserEvent::Load { url } => self.handle_renderer_load(frame, url).await,
            BrowserEvent::DomContentLoaded { url } => {
                self.handle_dom_content_loaded(frame, url).await;
            }
            BrowserEvent::NavigationStarted {
                url,
                replace,
                entry,
                pending,
            } => {
                self.handle_frame_navigation_started(frame, url, *replace, *entry, *pending)
                    .await;
            }
            BrowserEvent::MainNavigationStarted { url, history } => {
                self.handle_main_navigation_started(frame, url, *history)
                    .await;
            }
            BrowserEvent::FrameAdded {
                url,
                entry,
                position,
                restores,
            } => {
                self.handle_frame_added(frame, url, *entry, *position, *restores)
                    .await;
            }
            BrowserEvent::FrameRemoved { history } => self.on_frame_removed(frame, *history).await,
            BrowserEvent::ScrollPositionChanged { .. }
            | BrowserEvent::ScrollRestorationChanged { .. } => self.history.persist(frame, event),
            BrowserEvent::HistoryRevision { revision } => {
                self.history.acknowledge(*revision);
                self.histories_stale = true;
            }
            BrowserEvent::HistoryUpdated {
                url,
                state,
                handling,
                kind,
            } => {
                self.handle_history_updated(frame, url, state.as_deref(), *handling, *kind)
                    .await;
            }
            BrowserEvent::HistoryTraversal {
                traversals,
                steps_since,
                navigation_generation,
            } => {
                self.handle_traversals(frame, traversals, *steps_since, *navigation_generation)
                    .await;
            }
            BrowserEvent::DocumentOpened => self.handle_document_opened(frame).await,
            // https://html.spec.whatwg.org/multipage/browsing-the-web.html#stop-document-loading
            BrowserEvent::LoadStopped => {
                self.record_event(TabEvent::LoadStopped).await;
                self.handle_load_stopped(frame).await;
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-bindingCalled
            BrowserEvent::Binding { name, payload } => {
                self.record_or_hold_binding(frame, name, payload).await;
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-consoleAPICalled
            BrowserEvent::Console {
                level,
                args,
                stack,
                world,
            } => {
                self.record_console(frame, *level, args, stack, world.as_deref())
                    .await;
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-exceptionThrown
            BrowserEvent::ExceptionThrown {
                text,
                filename,
                line,
                column,
                stack,
            } => {
                self.record_exception(frame, text, filename, (*line, *column), stack)
                    .await;
            }
            BrowserEvent::FileDialogOpened { picker, multiple } => {
                self.record_file_dialog(frame, *picker, *multiple).await;
            }
            BrowserEvent::Download(download) => self.download_hyperlink(frame, download),
            BrowserEvent::WorkerStarted(_)
            | BrowserEvent::WorkerOwnerAdded { .. }
            | BrowserEvent::WorkerStopped { .. } => self.record_worker_event(frame, event).await,
        }
    }

    async fn handle_traversals(
        &mut self,
        frame: FrameId,
        traversals: &[renderer::QueuedTraversal],
        steps_since: u64,
        navigation_generation: u64,
    ) {
        let (ids, deltas): (Vec<u64>, Vec<i32>) = traversals
            .iter()
            .map(|traversal| (traversal.id, traversal.delta))
            .unzip();
        self.sync_stale_histories().await;
        for delta in &deltas {
            self.record_event(TabEvent::HistoryTraversal { delta: *delta })
                .await;
        }
        self.traverse_queued(&deltas, steps_since, frame, navigation_generation)
            .await;
        self.finish_history_traversals(ids).await;
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#apply-the-history-step — the renderer holds the navigations that finished since it asked for the traversal, also when the traversal was canceled or had nowhere to go.
    async fn finish_history_traversals(&mut self, traversals: Vec<u64>) {
        if !self.binding.is_attached() {
            return;
        }
        let _result = self
            .renderer_request(command::FinishHistoryTraversals { traversals })
            .await;
    }

    async fn record_worker_event(&mut self, frame: FrameId, event: &BrowserEvent) {
        let event = match event {
            BrowserEvent::WorkerStarted(start) => TabEvent::WorkerStarted {
                frame,
                start: start.clone(),
            },
            BrowserEvent::WorkerOwnerAdded { worker, owner } => TabEvent::WorkerOwnerAdded {
                frame,
                worker: *worker,
                owner: *owner,
            },
            BrowserEvent::WorkerStopped { worker } => TabEvent::WorkerStopped {
                frame,
                worker: *worker,
            },
            _ => return,
        };
        self.record_event(event).await;
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
    async fn handle_main_navigation_started(
        &mut self,
        frame: FrameId,
        url: &str,
        history: renderer::MainNavigationHistory,
    ) {
        if let Some(url) = main_navigation_claim(self.binding.site(), frame, url) {
            self.end_replaced_navigation();
            self.renderer_commit = match history {
                renderer::MainNavigationHistory::Auto => RendererCommit::Auto,
                renderer::MainNavigationHistory::Replace => RendererCommit::Replace,
            };
            self.record_navigation_began(NavigationId::mint(), FrameId::MAIN, url.to_string())
                .await;
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#set-the-ongoing-navigation
    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/renderer_host/navigator.cc — `ShouldIgnoreIncomingRendererRequest`: a page cannot replace a navigation the client started.
    fn end_replaced_navigation(&mut self) {
        let replaced = self
            .navigation
            .active()
            .is_some_and(|active| active.request.starter == NavigationStarter::Page);
        if replaced {
            self.cancel_dial();
            self.navigation.cancel();
        }
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#history-update-steps
    async fn handle_history_updated(
        &mut self,
        frame: FrameId,
        url: &str,
        state: Option<&str>,
        handling: renderer::HistoryHandling,
        kind: HistoryUpdateKind,
    ) {
        let kind = match kind {
            HistoryUpdateKind::Fragment => SameDocumentKind::Fragment,
            HistoryUpdateKind::HistoryUpdate => SameDocumentKind::HistoryUpdate,
        };
        self.apply_history_update(frame, url, state, handling, kind)
            .await;
    }

    // https://html.spec.whatwg.org/multipage/links.html#downloading-hyperlinks
    fn download_hyperlink(&self, frame: FrameId, download: &renderer::HyperlinkDownload) {
        let renderer::HyperlinkDownload { url, filename } = download;
        let filename = filename.as_deref();
        let Ok(url) = Url::parse(url) else {
            return;
        };
        let origin = if frame == FrameId::MAIN {
            Some(self.document_origin.clone())
        } else {
            self.frame_url(frame).map(Url::origin)
        };
        let Some(origin) = origin else {
            return;
        };
        if !renderer::HyperlinkDownload::allows(&origin, &url) {
            return;
        }
        let source = match NavigableUrl::from_url(url.clone()) {
            Ok(local) if matches!(local.scheme(), "data" | "blob") => DownloadSource::Local {
                body: Self::decode_local_navigation(&local, self.navigation_blob(&local))
                    .map(|(_, body, _)| body),
                suggested_filename: download::suggested_filename(None, filename, &url),
            },
            Ok(_) | Err(_) => {
                let referrer = self.frame_url(frame).cloned();
                DownloadSource::Hyperlink {
                    network: self.network.clone(),
                    initiator: Box::new(NavigationInitiator {
                        client: origin.clone(),
                        origin,
                        secure_context: referrer
                            .as_ref()
                            .is_some_and(|referrer| referrer.scheme() == "https"),
                        referrer,
                        referrer_policy: net::ReferrerPolicy::default(),
                        user_activated: true,
                        download: true,
                    }),
                    filename: filename.map(str::to_owned),
                }
            }
        };
        self.partition.downloads.start(DownloadRequest {
            tab: self.id,
            frame,
            opened_tab: None,
            user_context: self.user_context.clone(),
            navigation: None,
            url,
            source,
        });
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#populating-a-session-history-entry
    async fn download_frame_navigation(&mut self, frame: FrameId, response: DownloadResponse) {
        let url = response.final_url.clone();
        let source = DownloadSource::NavigationResponse {
            network: self.network.clone(),
            response: Box::new(response),
        };
        self.download_navigation(frame, url, source, NavigationPurpose::Navigate)
            .await;
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#populating-a-session-history-entry
    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-download-will-begin
    async fn download_navigation(
        &mut self,
        frame: FrameId,
        url: Url,
        source: DownloadSource,
        purpose: NavigationPurpose,
    ) {
        let navigation = self.began_navigations.remove(&frame);
        if let Some(navigation) = navigation {
            self.record_event(TabEvent::NavigationBecameDownload {
                navigation,
                frame,
                url: url.to_string(),
            })
            .await;
        }
        let ((tab, frame), opened_tab) = match purpose {
            NavigationPurpose::Navigate => ((self.id, frame), None),
            // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/download/download_ui_controller.cc — a tab opened only for a download closes, and the download belongs to the tab that asked for it.
            NavigationPurpose::OpenNewTab { source } => {
                let browser = self.renderers.browser().clone();
                let id = self.id;
                rt::spawn(async move {
                    if let Err(error) = browser.close_tab(id).await {
                        logging::debug!(target: "browser::tab", "download tab {id} was not closed: {error}");
                    }
                });
                (source, Some(id))
            }
        };
        self.partition.downloads.start(DownloadRequest {
            tab,
            frame,
            opened_tab,
            user_context: self.user_context.clone(),
            navigation,
            url,
            source,
        });
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-file-dialog-opened
    async fn record_file_dialog(&mut self, frame: FrameId, picker: u64, multiple: bool) {
        self.record_event(TabEvent::FileDialogOpened {
            frame,
            picker,
            multiple,
        })
        .await;
        // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-file-dialog-opened
        // https://html.spec.whatwg.org/multipage/input.html#show-the-picker,-if-applicable
        if self
            .prompts
            .file_dialog_behavior(self.id, &self.user_context)
            .is_some_and(|behavior| behavior != PromptBehavior::Ignore)
        {
            let _ = self
                .renderer_request(command::CancelFilePicker { frame, picker })
                .await;
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-consoleAPICalled
    async fn record_console(
        &mut self,
        frame: FrameId,
        level: ConsoleLevel,
        args: &str,
        stack: &[StackFrame],
        world: Option<&str>,
    ) {
        self.record_event(TabEvent::Console {
            frame,
            level,
            args: args.to_owned(),
            stack: stack.to_vec(),
            world: world.map(str::to_owned),
        })
        .await;
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-exceptionThrown
    async fn record_exception(
        &mut self,
        frame: FrameId,
        text: &str,
        filename: &str,
        (line, column): (u32, u32),
        stack: &[StackFrame],
    ) {
        self.record_event(TabEvent::ExceptionThrown {
            frame,
            text: text.to_owned(),
            filename: filename.to_owned(),
            line,
            column,
            stack: stack.to_vec(),
        })
        .await;
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps
    async fn handle_document_opened(&mut self, frame: FrameId) {
        if frame == FrameId::MAIN {
            self.history.main_document_opened();
        }
        self.record_event(TabEvent::DocumentOpened).await;
    }

    async fn handle_dom_content_loaded(&mut self, frame: FrameId, url: &str) {
        if frame == FrameId::MAIN {
            // https://html.spec.whatwg.org/multipage/document-sequences.html#creating-a-new-browsing-context — the initial about:blank document is never parsed, so it fires no DOMContentLoaded.
            if self.history.main_document_is_initial_about_blank() {
                return;
            }
            self.record_event(TabEvent::DomContentLoaded).await;
        } else {
            self.record_event(TabEvent::FrameDomContentLoaded {
                frame,
                url: url.to_owned(),
            })
            .await;
        }
    }

    async fn handle_renderer_navigated(
        &mut self,
        frame: FrameId,
        url: &str,
        outgoing_name: Option<&renderer::ContextName>,
        request: renderer::DocumentRequest,
    ) {
        let Ok(url) = Url::parse(url) else {
            return;
        };
        let navigable = if frame == FrameId::MAIN {
            NavigableUrl::from_url(url)
        } else {
            NavigableUrl::from_child_url(url)
        };
        let Ok(navigable) = navigable else {
            return;
        };
        if frame != FrameId::MAIN {
            // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
            let url_str = navigable.to_string();
            if let Err(error) = self
                .tabs
                .set_child_frame_url(self.id, frame, url_str.clone())
            {
                logging::debug!(target: "browser::tab", "child frame url skipped: {error}");
                return;
            }
            self.history.commit_url(frame, navigable, request);
            let parent = self
                .tabs
                .frame_parent(self.id, frame)
                .unwrap_or(FrameId::MAIN);
            self.record_event(TabEvent::FrameNavigated {
                frame,
                parent,
                url: url_str,
            })
            .await;
            return;
        }
        self.commit_main_navigation(navigable, outgoing_name, request)
            .await;
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#stop-document-loading
    async fn handle_load_stopped(&mut self, frame: FrameId) {
        if frame != FrameId::MAIN {
            return;
        }
        self.stop_generation += 1;
        self.cancel_dial();
        if let Some(active) = self.navigation.take_active() {
            self.navigation = Navigation::Failed;
            self.record_navigation_failed(active.request.id, NavigationFailure::Aborted)
                .await;
        }
    }

    async fn handle_renderer_load(&mut self, frame: FrameId, url: &str) {
        if frame != FrameId::MAIN {
            self.record_event(TabEvent::FrameLoad {
                frame,
                url: url.to_owned(),
            })
            .await;
            return;
        }
        let expected = self.navigation.active().map_or_else(
            || self.document_url.clone(),
            |nav| nav.request.url.as_url().clone(),
        );
        let Some(state) = self.renderer_document_state().await else {
            return;
        };
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#url-and-history-update-steps — the load handler or a same-document history traversal can change the URL of the document without replacing it, so either the event URL or the live document URL matches the current document.
        let matches = if self.navigation.is_active() {
            url == expected.as_str()
        } else {
            same_document(&expected, url) || same_document(&expected, &state.url)
        };
        if state.ready_state != renderer::ReadyState::Complete || !matches {
            return;
        }
        self.document = DocumentLoad::Loaded;
        self.network.set_subresources_bypass_cache(false);
        // https://html.spec.whatwg.org/multipage/document-lifecycle.html#completely-finish-loading — the initial about:blank document of a top-level traversable has no container, so nothing fires load.
        if self.history.main_document_is_initial_about_blank() {
            return;
        }
        self.record_event(TabEvent::Load).await;
    }

    fn discard_frame_history(&mut self, frame: FrameId, history: renderer::NestedHistory) {
        match history {
            renderer::NestedHistory::Destroyed => self.history.remove_frame(frame),
            renderer::NestedHistory::Retained => self.history.retain_frame(frame),
        }
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-contextDestroyed
    async fn on_frame_removed(&mut self, frame: FrameId, history: renderer::NestedHistory) {
        let mut detached = match self.tabs.take_detached_frame(self.id, frame) {
            Ok(Some(detached)) => detached,
            Ok(None) => return,
            Err(error) => {
                logging::debug!(target: "browser::tab", "detached frame skipped: {error}");
                return;
            }
        };
        let root = detached.remove(0);
        let parent = root.parent.unwrap_or(FrameId::MAIN);
        let url = root.url;
        self.discard_frame_history(frame, history);
        self.requested_navigations.remove(&frame);
        self.began_navigations.remove(&frame);
        self.frame_nav_gen.remove(&frame);
        for info in &detached {
            self.discard_frame_history(info.id, history);
            self.requested_navigations.remove(&info.id);
            self.began_navigations.remove(&info.id);
            self.frame_nav_gen.remove(&info.id);
        }
        self.record_event(TabEvent::FrameDetached {
            frame,
            parent,
            url,
            descendants: detached,
        })
        .await;
    }

    async fn handle_frame_added(
        &mut self,
        frame: FrameId,
        url: &str,
        entry: EntryId,
        position: Option<u32>,
        restores: Option<FrameId>,
    ) {
        let parsed = Url::parse(url)
            .ok()
            .and_then(|url| NavigableUrl::from_url(url).ok())
            .unwrap_or_else(NavigableUrl::about_blank);
        let child = AddedChild {
            frame,
            url: parsed,
            entry,
            position,
            restores,
        };
        let Some(attached) = seed_child_navigable(&self.tabs, &mut self.history, self.id, child)
        else {
            logging::debug!(target: "browser::tab", "frame {frame:?} added after it left the tab");
            return;
        };
        self.record_event(attached).await;
    }

    async fn apply_history_update(
        &mut self,
        frame: FrameId,
        url: &str,
        state: Option<&str>,
        handling: renderer::HistoryHandling,
        kind: SameDocumentKind,
    ) {
        let Ok(url) = Url::parse(url) else {
            return;
        };
        let Some(origin) = self.frame_origin(frame) else {
            return;
        };
        if !frame_url_can_be_rewritten(&origin, self.frame_url(frame), &url) {
            return;
        }
        let Some(navigable) = NavigableUrl::from_url(url.clone()).ok() else {
            return;
        };
        self.history
            .update(frame, navigable, state.map(str::to_owned), handling);
        self.record_event(TabEvent::HistoryUpdated {
            url: url.to_string(),
            state: state.map(str::to_owned),
            handling,
        })
        .await;
        if frame == FrameId::MAIN {
            if let Err(error) = self.tabs.set_main_url(self.id, url.to_string()) {
                logging::debug!(target: "browser::tab", "main url skipped: {error}");
                return;
            }
            self.document_url = url.clone();
        } else if let Err(error) = self
            .tabs
            .set_child_frame_url(self.id, frame, url.to_string())
        {
            logging::debug!(target: "browser::tab", "child frame url skipped: {error}");
            return;
        }
        let navigation = if kind == SameDocumentKind::Fragment {
            self.take_requested_navigation(frame)
        } else {
            NavigationId::mint()
        };
        self.record_event(TabEvent::SameDocumentNavigation {
            navigation,
            frame,
            url: url.to_string(),
            kind,
        })
        .await;
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#determining-the-origin
    // https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-origin-browsing-context-flag
    fn frame_origin(&self, frame: FrameId) -> Option<url::Origin> {
        frame_document_origin(
            self.id,
            frame,
            &self.document_origin,
            &self.tabs,
            &self.history,
        )
    }

    fn frame_url(&self, frame: FrameId) -> Option<&Url> {
        if frame == FrameId::MAIN {
            return Some(&self.document_url);
        }
        self.history
            .active_entry(frame)
            .and_then(|entry| self.history.entry_url(entry))
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#getting-the-history-object-length-and-index — the renderer drops a snapshot older than its last revision, so one snapshot answers every revision already queued.
    async fn sync_stale_histories(&mut self) {
        if self.histories_stale {
            self.sync_histories().await;
        }
    }

    async fn sync_histories(&mut self) {
        self.histories_stale = false;
        if !self.binding.is_attached() {
            return;
        }
        let evicted = self.history.take_evicted();
        if !evicted.is_empty() {
            let _result = self
                .renderer_request(command::HistoryEvicted { entries: evicted })
                .await;
        }
        let _result = self
            .renderer_request(command::SetHistory {
                history: self.history.joint_snapshot(),
                states: self.history.frame_states(),
            })
            .await;
    }

    fn history_commit(
        &mut self,
        url: &NavigableUrl,
        state: &renderer::TabState,
        request: renderer::DocumentRequest,
        replaces: bool,
    ) -> Commit {
        match self.traversal.take() {
            Some(target) => Commit::Traverse {
                target,
                url: url.clone(),
            },
            None if replaces => Commit::Replace {
                url: url.clone(),
                name: state.name.clone(),
                request,
            },
            None => self.cross_document_commit(url, state.name.clone(), request),
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#nested-history
    fn navigation_type(&self) -> renderer::NavigationType {
        self.traversal
            .map_or(renderer::NavigationType::Navigate, |target| {
                target.navigation_type
            })
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigation-must-be-a-replace
    fn cross_document_commit(
        &self,
        url: &NavigableUrl,
        name: Option<renderer::ContextName>,
        request: renderer::DocumentRequest,
    ) -> Commit {
        if self.history.main_document_is_initial_about_blank() {
            Commit::Replace {
                url: url.clone(),
                name,
                request,
            }
        } else {
            Commit::Push {
                url: url.clone(),
                name,
                request,
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-name
    fn sync_outgoing_name(&mut self) {
        let name = self.tabs.document_name(self.id);
        self.history.sync_current_name(name.as_ref());
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#tn-session-history-traversal-queue — a step that keeps every document finishes before the next one, a step that loads one gives way to the steps queued after it.
    async fn traverse_queued(
        &mut self,
        deltas: &[i32],
        steps_since: u64,
        caller: FrameId,
        navigation_generation: u64,
    ) {
        let mut loading_step = None;
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#sync-navigation-steps-queue-jumping-examples — the first traversal counts from the step it was queued in, although synchronous navigations moved past it.
        let mut origin = Some(self.history.current_step().saturating_sub(steps_since));
        for delta in deltas {
            if *delta == 0 {
                self.traverse_loading(loading_step.take(), caller).await;
                let _result = self
                    .traverse(
                        HistoryStep::Delta(0),
                        caller,
                        ReloadSource::Document(navigation_generation),
                    )
                    .await;
                continue;
            }
            let from = origin
                .take()
                .or(loading_step)
                .unwrap_or(self.history.current_step());
            let Some(target_step) = self.history.step_from(from, *delta) else {
                continue;
            };
            if loading_step.is_some() || self.history.moves_to(target_step).loads_documents() {
                loading_step = Some(target_step);
            } else {
                let _result = self.traverse_to_step(target_step, caller).await;
            }
        }
        self.traverse_loading(loading_step, caller).await;
    }

    async fn traverse_loading(&mut self, target_step: Option<u64>, caller: FrameId) {
        if let Some(target_step) = target_step
            && target_step != self.history.current_step()
        {
            let _result = self.traverse_to_step(target_step, caller).await;
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#traverse-the-history-by-a-delta
    async fn traverse(
        &mut self,
        step: HistoryStep,
        caller: FrameId,
        reload_source: ReloadSource,
    ) -> Result<(), TabError> {
        // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-history-go
        if step == HistoryStep::Delta(0) {
            if caller == FrameId::MAIN {
                self.sync_outgoing_name();
            }
            return self
                .reload_frame(
                    NavigationId::mint(),
                    caller,
                    ReloadCache::Revalidate,
                    reload_source,
                )
                .await;
        }
        let Some(target_step) = self.history.target_step(step) else {
            return match step {
                HistoryStep::Entry(entry) => {
                    Err(TabError::UnknownHistoryEntry { entry: entry.get() })
                }
                HistoryStep::Delta(_) => Ok(()),
            };
        };
        self.traverse_to_step(target_step, caller).await
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#apply-the-traverse-history-step
    async fn traverse_to_step(
        &mut self,
        target_step: u64,
        caller: FrameId,
    ) -> Result<(), TabError> {
        if caller == FrameId::MAIN {
            self.sync_outgoing_name();
        }
        let moves = self.history.moves_to(target_step);
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled — a traversal that keeps every document in place unloads nothing.
        let permit = if moves.loads_documents() {
            self.prompt_to_unload(FrameId::MAIN).await?
        } else {
            Some(UnloadPermit::nothing_unloads())
        };
        let Some(permit) = permit else {
            return Ok(());
        };
        self.perform_traversal(moves, target_step, permit).await
    }

    async fn perform_traversal(
        &mut self,
        moves: TraversalMoves,
        target_step: u64,
        permit: UnloadPermit,
    ) -> Result<(), TabError> {
        let mut main_reloads = false;
        if let Some(TraversalMove {
            entry,
            same_document,
        }) = moves.main
        {
            let url = self
                .history
                .entry_navigable(entry)
                .cloned()
                .ok_or(TabError::UnknownHistoryEntry { entry: entry.get() })?;
            if same_document {
                let Some(history) = self.history.renderer_snapshot_for_entry(
                    FrameId::MAIN,
                    entry,
                    target_step,
                    renderer::NavigationType::BackForward,
                ) else {
                    return Ok(());
                };
                let result = self
                    .renderer_request(command::HistoryTraverse {
                        url: url.to_string(),
                        history,
                    })
                    .await;
                if result.is_ok() && self.history.traverse_same_document(entry) {
                    self.tabs.set_main_url(self.id, url.to_string())?;
                    self.document_url = url.as_url().clone();
                    let navigation = NavigationId::mint();
                    self.record_event(TabEvent::SameDocumentNavigation {
                        navigation,
                        frame: FrameId::MAIN,
                        url: url.to_string(),
                        kind: SameDocumentKind::Traversal,
                    })
                    .await;
                }
            } else if let Some(html) = self.history.entry_local_html(entry).map(str::to_owned) {
                let target = TraversalTarget {
                    entry,
                    step: target_step,
                    navigation_type: renderer::NavigationType::BackForward,
                };
                self.traverse_local(target, url, html, permit).await?;
            } else {
                main_reloads = true;
                // https://html.spec.whatwg.org/multipage/browsing-the-web.html#document-state-resource — a traversal does not send a form again; Chromium and Firefox ask before they do.
                let request = NavigationRequest {
                    initiator: self.history_initiator(entry),
                    ..NavigationRequest::get(NavigationId::mint(), url, TRAVERSAL_CACHE)
                };
                self.begin_navigation(request, NavigationPhase::Accepted, permit);
                self.traversal = Some(TraversalTarget {
                    entry,
                    step: target_step,
                    navigation_type: renderer::NavigationType::BackForward,
                });
            }
        }
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#apply-the-history-step — the new main document restores its own nested navigables.
        if main_reloads || self.history.current_step() == target_step && moves.children.is_empty() {
            return Ok(());
        }
        self.traverse_children(moves.children, target_step).await;
        self.history.set_current_step(target_step);
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#getting-the-history-object-length-and-index
        self.sync_histories().await;
        Ok(())
    }

    async fn traverse_children(
        &mut self,
        children: Vec<(FrameId, TraversalMove)>,
        target_step: u64,
    ) {
        for (
            frame,
            TraversalMove {
                entry,
                same_document,
            },
        ) in children
        {
            let Some(url) = self.history.entry_url(entry).cloned() else {
                continue;
            };
            let Some(history) = self.history.renderer_snapshot_for_entry(
                frame,
                entry,
                target_step,
                renderer::NavigationType::BackForward,
            ) else {
                continue;
            };
            self.history.discard_pending(frame);
            let _result = self
                .renderer_request(command::HistoryTraverseFrame {
                    frame,
                    entry,
                    url: url.to_string(),
                    history: Box::new(history),
                    step: if same_document {
                        renderer::FrameHistoryStep::SameDocument
                    } else {
                        renderer::FrameHistoryStep::Traverse
                    },
                })
                .await;
        }
    }

    async fn traverse_local(
        &mut self,
        target: TraversalTarget,
        url: NavigableUrl,
        html: String,
        permit: UnloadPermit,
    ) -> Result<(), TabError> {
        let mut history = self.history.clone();
        if !history.commit(Commit::Traverse {
            target,
            url: url.clone(),
        }) {
            return Err(TabError::UnknownHistoryEntry {
                entry: target.entry.get(),
            });
        }
        let tab = renderer::TabState {
            name: history.name(target.entry),
            ..self.current_tab_state()
        };
        self.mount_local(Some(history), url, html, tab, permit)
            .await
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#document-state-request-referrer — it went through its policy when the document was first requested.
    fn history_initiator(&self, entry: EntryId) -> Option<NavigationInitiator> {
        let referrer = self.history.request(entry).referrer?;
        Some(NavigationInitiator {
            origin: web_origin::from_url(&referrer),
            client: web_origin::from_url(&referrer),
            secure_context: referrer.scheme() == "https",
            referrer: Some(referrer),
            referrer_policy: net::ReferrerPolicy::UnsafeUrl,
            user_activated: false,
            download: false,
        })
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#reload — the request keeps the initiator origin and the referrer of the history entry, and the reloading document is its client
    fn reload_initiator(
        &self,
        entry: EntryId,
        source: ReloadSource,
    ) -> Option<NavigationInitiator> {
        let initiator = self.history_initiator(entry)?;
        Some(match source {
            ReloadSource::Document(_) => NavigationInitiator {
                client: self.document_origin.clone(),
                ..initiator
            },
            ReloadSource::UserAgent => initiator,
        })
    }

    async fn reload_frame(
        &mut self,
        navigation: NavigationId,
        frame: FrameId,
        cache: ReloadCache,
        source: ReloadSource,
    ) -> Result<(), TabError> {
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
        let permit = self
            .prompt_to_unload(frame)
            .await?
            .ok_or(TabError::NavigationCanceled)?;
        if frame == FrameId::MAIN {
            let entry = self.history.current_entry();
            let Some(url) = self.history.entry_navigable(entry).cloned() else {
                return Ok(());
            };
            if let Some(html) = self.history.entry_local_html(entry).map(str::to_owned) {
                let tab = renderer::TabState {
                    name: self.history.name(entry),
                    ..self.current_tab_state()
                };
                // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationStarted
                self.record_navigation_began(navigation, FrameId::MAIN, url.to_string())
                    .await;
                return self.mount_local(None, url, html, tab, permit).await;
            }
            let request = NavigationRequest {
                initiator: self.reload_initiator(entry, source),
                navigation: self
                    .history
                    .request(entry)
                    .resource
                    .unwrap_or_else(renderer::NavigationPayload::get),
                ..NavigationRequest::get(navigation, url, cache.mode())
            };
            self.begin_navigation(request, NavigationPhase::Accepted, permit);
            self.traversal = Some(TraversalTarget {
                entry,
                step: self.history.current_step(),
                navigation_type: renderer::NavigationType::Reload,
            });
            return Ok(());
        }
        let generation = match source {
            ReloadSource::Document(generation) => {
                // https://github.com/whatwg/html/issues/11562 — drop a document reload superseded by a later navigation in this frame.
                if self.frame_nav_gen.get(&frame).copied().unwrap_or(0) != generation {
                    return Ok(());
                }
                Some(generation)
            }
            ReloadSource::UserAgent => None,
        };
        let Some(entry) = self.history.active_entry(frame) else {
            return Ok(());
        };
        let Some(url) = self.history.entry_url(entry).cloned() else {
            return Ok(());
        };
        let Some(history) = self.history.renderer_snapshot_for_entry(
            frame,
            entry,
            self.history.current_step(),
            renderer::NavigationType::Reload,
        ) else {
            return Ok(());
        };
        let applied = self
            .renderer_request(command::HistoryTraverseFrame {
                frame,
                entry,
                url: url.to_string(),
                history: Box::new(history),
                step: renderer::FrameHistoryStep::Reload {
                    cache: cache.mode(),
                    resource: self.history.request(entry).resource,
                    generation,
                },
            })
            .await
            .unwrap_or(false);
        if applied {
            self.history.discard_pending(frame);
            // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationStarted
            self.record_navigation_began(navigation, frame, url.to_string())
                .await;
        }
        Ok(())
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationStarted
    async fn record_navigation_began(
        &mut self,
        navigation: NavigationId,
        frame: FrameId,
        url: String,
    ) {
        self.began_navigations.insert(frame, navigation);
        self.record_event(TabEvent::NavigationBegan {
            navigation,
            frame,
            url,
        })
        .await;
    }

    async fn record_event(&self, event: TabEvent) {
        if let Err(error) = self.note_tab_change(&event) {
            logging::debug!(target: "browser::tab", "tab status update skipped: {error}");
        }
        // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/render_frame_devtools_agent_host.cc — a navigation request and every commit revalidate the debugger client attached to the tab.
        let debugger_request = match &event {
            TabEvent::NavigationBegan { url, .. }
            | TabEvent::FrameAttached { url, .. }
            | TabEvent::FrameNavigated { url, .. }
            | TabEvent::SameDocumentNavigation { url, .. } => Some(Some(url.as_str())),
            TabEvent::Navigated { .. } => Some(None),
            _ => None,
        };
        if let Some(request) = debugger_request {
            self.partition
                .extensions
                .debugger_navigation(self.id, request);
        }
        // https://developer.chrome.com/docs/extensions/reference/api/webNavigation — the tab reports the navigation steps the page sees; timer and console events never reach this API.
        if matches!(
            event,
            TabEvent::NavigationBegan { .. }
                | TabEvent::FrameAttached { .. }
                | TabEvent::FrameNavigated { .. }
                | TabEvent::Navigated { .. }
                | TabEvent::FrameDetached { .. }
                | TabEvent::DomContentLoaded
                | TabEvent::FrameDomContentLoaded { .. }
                | TabEvent::Load
                | TabEvent::FrameLoad { .. }
                | TabEvent::NavigationFailed { .. }
                | TabEvent::SameDocumentNavigation { .. }
        ) {
            let main_url = matches!(event, TabEvent::Navigated { .. })
                .then(|| self.tabs.frame_url(self.id, FrameId::MAIN))
                .flatten();
            self.partition
                .extensions
                .web_navigation(self.id, &event, main_url.as_deref());
        }
        let _result = self.events.notify(event, Queue::Data).await;
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#event-onUpdated — main-frame navigation and load drive the tab's status and URL.
    fn note_tab_change(&self, event: &TabEvent) -> Result<(), RegistryError> {
        match event {
            TabEvent::NavigationBegan {
                frame: FrameId::MAIN,
                url,
                ..
            } => self.tabs.begin_navigation(self.id, url),
            TabEvent::SameDocumentNavigation {
                frame: FrameId::MAIN,
                url,
                ..
            } => self.tabs.set_main_url(self.id, url.clone()),
            TabEvent::Load
            | TabEvent::LoadStopped
            | TabEvent::NavigationFailed { .. }
            | TabEvent::NavigationBecameDownload {
                frame: FrameId::MAIN,
                ..
            } => self.tabs.finish_navigation(self.id),
            _ => Ok(()),
        }
    }

    fn waiting_for_load(&self) -> bool {
        self.navigation.is_active()
            || (self.document == DocumentLoad::Loading && !self.navigation.failed())
    }

    fn stop_renderer(&mut self) {
        self.cancel_dial();
        self.drop_renderer();
    }
}

fn blank_mount(tab: renderer::TabState) -> Mount {
    Mount {
        head: ResponseHead::local(
            net::about_blank(),
            Some("text/html; charset=utf-8".to_owned()),
            None,
        ),
        tab,
        body: b"<!doctype html><title></title>".to_vec(),
    }
}

impl Drop for Tab {
    fn drop(&mut self) {
        self.cancel_dial();
    }
}

enum Wake {
    Command(Option<ServerInput<Command, TabNotice>>),
    Navigation(Box<Option<(u64, Result<NavOutcome, DialFailure>)>>),
    Renderer(Option<RendererWake>),
    Delivery(Option<RemoteWindowMessage>),
    WaiterDeadline,
}

struct ClosedFlag(Arc<AtomicBool>);

impl Drop for ClosedFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

async fn coordinator_loop(
    mut server: TabServer,
    mut tab: Tab,
    delivery_rx: mpsc::Receiver<RemoteWindowMessage>,
    closed: Arc<AtomicBool>,
) {
    let _closed = ClosedFlag(closed);
    let mut waiters = Vec::new();
    let mut delivery_rx = Some(delivery_rx);
    loop {
        if let Some(navigation) = tab.take_data_navigation() {
            tab.run_data_navigation(navigation).await;
            continue;
        }
        tab.launch_navigation().await;
        let deadline = next_waiter_deadline(&waiters);
        let wake = {
            let dial_rx = &mut tab.dial_rx;
            let events_rx = tab.binding.events_mut();
            tokio::select! {
                command = server.recv() => Wake::Command(command),
                navigation = dial_rx.recv() => Wake::Navigation(Box::new(navigation)),
                event = next_renderer_event(events_rx) => Wake::Renderer(event),
                delivery = next_delivery(&mut delivery_rx) => Wake::Delivery(delivery),
                () = wait_for_deadline(deadline) => Wake::WaiterDeadline,
            }
        };
        match wake {
            Wake::Command(Some(ServerInput::Call { id, body })) => {
                if handle_command(&mut tab, &server, id, body, &mut waiters).await {
                    return;
                }
            }
            Wake::Command(Some(ServerInput::Cancel { id })) => {
                let mut canceled = Vec::new();
                waiters.retain(|waiter| {
                    let keep = waiter.id != id && !waiter.reply.is_closed();
                    if !keep {
                        canceled.push(waiter.renderer_waiter());
                    }
                    keep
                });
                for renderer_id in canceled.into_iter().flatten() {
                    let _result = tab
                        .renderer_request(command::CancelWait { id: renderer_id })
                        .await;
                }
            }
            Wake::Command(Some(ServerInput::RequestChunk | ServerInput::RequestEnd))
            | Wake::WaiterDeadline => {}
            Wake::Command(Some(ServerInput::Notify(TabNotice::PageState(state)))) => {
                if let Err(error) = set_page_state(&mut tab, state).await {
                    logging::debug!(target: "browser::window", "tab {} did not learn its page state: {error}", tab.id);
                }
                drain_renderer_events(&mut tab, &server, &mut waiters).await;
            }
            Wake::Command(None) => break,
            Wake::Navigation(boxed) => {
                if let Some((epoch, result)) = *boxed {
                    Box::pin(tab.handle_navigation(epoch, result)).await;
                }
            }
            Wake::Renderer(wake) => {
                handle_renderer_wake(&mut tab, &server, &mut waiters, wake).await;
                drain_renderer_events(&mut tab, &server, &mut waiters).await;
            }
            Wake::Delivery(Some(message)) => {
                let _result = tab.deliver_window_message(message).await;
            }
            Wake::Delivery(None) => {
                delivery_rx = None;
            }
        }
        resolve_waiters(&mut tab, &server, &mut waiters).await;
    }
    tab.stop_renderer();
}

async fn next_renderer_event(
    events: Option<&mut mpsc::Receiver<RendererWake>>,
) -> Option<RendererWake> {
    match events {
        Some(receiver) => receiver.recv().await,
        None => pending().await,
    }
}

async fn next_delivery(
    deliveries: &mut Option<mpsc::Receiver<RemoteWindowMessage>>,
) -> Option<RemoteWindowMessage> {
    match deliveries {
        Some(receiver) => receiver.recv().await,
        None => pending().await,
    }
}

async fn wait_for_deadline(deadline: Option<Instant>) {
    match deadline {
        Some(deadline) => sleep_until(deadline).await,
        None => pending().await,
    }
}

// https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks
fn site_allows_main_url(site: Option<&Site>, url: &Url) -> bool {
    site.is_none_or(|site| site.allows_url(url))
}

// https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks
// https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationStarted
fn main_navigation_claim(site: Option<&Site>, frame: FrameId, url: &str) -> Option<NavigableUrl> {
    if frame != FrameId::MAIN {
        return None;
    }
    let url = NavigableUrl::parse(url)?;
    let fetched = matches!(
        url.scheme(),
        "http" | "https" | web_origin::EXTENSION_SCHEME
    );
    (fetched || site_allows_main_url(site, url.as_url())).then_some(url)
}

fn next_waiter_deadline(waiters: &[Waiter]) -> Option<Instant> {
    waiters.iter().filter_map(|waiter| waiter.deadline).min()
}

async fn handle_renderer_wake(
    tab: &mut Tab,
    server: &TabServer,
    waiters: &mut Vec<Waiter>,
    wake: Option<RendererWake>,
) {
    match wake {
        Some(RendererWake::WaiterSettled(id, value)) => {
            settle_waiter(server, waiters, id, value).await;
        }
        Some(RendererWake::Events(generation, events)) => {
            if generation == tab.mount_generation {
                for (frame, event) in events {
                    let navigated = matches!(
                        event,
                        RendererEvent::Browser(BrowserEvent::Navigated { .. })
                    );
                    tab.handle_renderer_event(frame, &event).await;
                    if navigated {
                        resolve_frame_waiters(tab, server, waiters, frame).await;
                    }
                }
            }
        }
        // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-screencastFrame
        Some(RendererWake::ScreencastFrame(frame)) => {
            tab.record_event(TabEvent::ScreencastFrame(frame)).await;
        }
        None => {
            let loading = tab.waiting_for_load();
            tab.mark_crashed().await;
            if loading {
                tab.cancel_dial();
                let navigation = tab
                    .navigation
                    .take_active()
                    .map_or(tab.committed_nav, |active| active.request.id);
                tab.traversal = None;
                tab.navigation = Navigation::Failed;
                tab.record_navigation_failed(navigation, NavigationFailure::Failed)
                    .await;
            }
            fail_waiters(tab, server, waiters, &TabError::RendererCrashed).await;
        }
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-consoleAPICalled — drain already-queued renderer wakes before replying so TabEvents precede the command ack.
async fn drain_renderer_events(tab: &mut Tab, server: &TabServer, waiters: &mut Vec<Waiter>) {
    for _ in 0..EVENT_SUBSCRIBER_CAPACITY {
        let next = match tab.binding.events_mut() {
            Some(receiver) => match receiver.try_recv() {
                Ok(wake) => Some(Some(wake)),
                Err(mpsc::error::TryRecvError::Empty) => None,
                Err(mpsc::error::TryRecvError::Disconnected) => Some(None),
            },
            None => None,
        };
        let Some(wake) = next else {
            break;
        };
        let crashed = wake.is_none();
        handle_renderer_wake(tab, server, waiters, wake).await;
        if crashed {
            break;
        }
    }
    tab.sync_stale_histories().await;
}

async fn handle_command(
    tab: &mut Tab,
    server: &TabServer,
    id: RequestId,
    command: Command,
    waiters: &mut Vec<Waiter>,
) -> bool {
    let outcome = if command.abandoned() {
        TabOutcome::Continue
    } else {
        command
            .serve(ServeContext {
                tab,
                server,
                waiters,
                id,
            })
            .await
    };
    if !matches!(outcome, TabOutcome::Retained | TabOutcome::Shutdown) {
        drain_renderer_events(tab, server, waiters).await;
    }
    if !matches!(outcome, TabOutcome::Retained) {
        let _ack = server.reply(id, (), Queue::Data).await;
    }
    matches!(outcome, TabOutcome::Shutdown)
}

impl Command {
    fn abandoned(&self) -> bool {
        replies_closed!(
            self,
            {
                Self::Shutdown { .. } => false,
                Self::Navigate(navigate) => navigate.abandoned(),
                Self::Css(css) => css.abandoned(),
                Self::Evaluate(evaluate) => evaluate.abandoned(),
                Self::Inspect(inspect) => inspect.abandoned(),
                Self::Emulate(emulate) => emulate.abandoned(),
                Self::Screencast(screencast) => screencast.abandoned(),
                Self::Input(input) => input.abandoned(),
            },
            Execute, AddInitScript, InstallContextScript,
            ReleaseHeldBindings, AddBinding, RemoveInitScript, SetViewport, Identity,
            SetExtraHeaders, Viewport, ContentSize, ScheduleState, ReseedRandom,
            Screenshot, Render, RenderDelta,
            DocumentGeneration, RunUntilLoadTimeout, RunUntilJsValue, AdoptRenderer
        )
    }

    async fn serve(self, ctx: ServeContext<'_>) -> TabOutcome {
        let ServeContext {
            tab,
            server,
            waiters,
            id,
        } = ctx;
        match self {
            // https://w3c.github.io/webdriver/#executing-script — a waiter outlives this command, so it is registered before the loop resumes.
            Command::RunUntilLoadTimeout { timeout, reply } => {
                return retained(retain_load_waiter(waiters, id, timeout, reply));
            }
            Command::RunUntilJsValue {
                target,
                source,
                timeout,
                reply,
            } => {
                return retained(
                    serve_js_waiter(tab, waiters, id, target, source, timeout, reply).await,
                );
            }
            Command::Navigate(navigate) => Box::pin(navigate.serve(tab, server, waiters)).await,
            Command::Execute {
                target,
                source,
                timeout,
                reply,
            } => answer(reply, execute_script(tab, target, source, timeout).await),
            Command::Css(css) => css.serve(tab).await,
            Command::Evaluate(evaluate) => evaluate.serve(tab).await,
            Command::AddInitScript {
                source,
                timing,
                reply,
            } => answer(reply, add_init_script(tab, source, timing).await),
            // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding
            Command::AddBinding {
                name,
                timing,
                reply,
            } => answer(reply, add_binding(tab, name, timing).await),
            Command::ReleaseHeldBindings { reply } => {
                tab.release_held_bindings().await;
                answer(reply, Ok(()));
            }
            Command::InstallContextScript { id, source, reply } => {
                answer(reply, install_context_script(tab, id, source).await);
            }
            Command::RemoveInitScript { id: script, reply } => {
                answer(reply, remove_init_script(tab, script).await);
            }
            Command::SetViewport {
                frame,
                viewport,
                reply,
            } => answer(reply, set_viewport(tab, frame, viewport).await),
            Command::Emulate(emulate) => emulate.serve(tab).await,
            Command::Identity { reply } => answer(reply, Ok(tab.network.identity())),
            Command::SetExtraHeaders { headers, reply } => {
                answer(reply, set_extra_headers(tab, &headers));
            }
            Command::Viewport { reply } => answer(reply, Ok(tab.viewport)),
            Command::ContentSize { frame, reply } => serve_content_size(tab, frame, reply).await,
            Command::ScheduleState { reply } => serve_schedule_state(tab, reply).await,
            Command::ReseedRandom { seed, reply } => answer(reply, reseed_random(tab, seed).await),
            Command::Input(input) => input.serve(tab).await,
            Command::Screenshot {
                frame,
                request,
                reply,
            } => answer(reply, screenshot_frame(tab, frame, request).await),
            Command::Screencast(screencast) => screencast.serve(tab).await,
            Command::Render { frame, reply } => answer(reply, render_frame(tab, frame).await),
            Command::RenderDelta { frame, reply } => {
                answer(reply, render_frame_delta(tab, frame).await);
            }
            Command::DocumentGeneration { frame, reply } => {
                serve_document_generation(tab, frame, reply).await;
            }
            Command::Inspect(inspect) => inspect.serve(tab).await,
            Command::AdoptRenderer {
                assignment,
                adoption,
                reply,
            } => {
                answer(reply, Ok(tab.adopt_renderer(assignment, adoption)));
            }
            Command::Shutdown { reply } => return shutdown(tab, reply),
        }
        TabOutcome::Continue
    }
}

impl EmulationCommand {
    async fn serve(self, tab: &mut Tab) {
        match self {
            Self::SetIdentity { identity, reply } => {
                answer(reply, set_identity(tab, identity.map(|value| *value)).await);
            }
            Self::SetTimeZone { time_zone, reply } => {
                answer(reply, set_time_zone(tab, time_zone).await);
            }
            Self::SyncIdentity { reply } => answer(reply, sync_identity(tab).await),
            Self::SyncTimeZone { reply } => answer(reply, sync_time_zone(tab).await),
            Self::SyncEmulation { reply } => answer(reply, sync_emulation(tab).await),
        }
    }
}

impl ScreencastCommand {
    async fn serve(self, tab: &mut Tab) {
        match self {
            Self::Start { options, reply } => {
                answer(reply, start_screencast(tab, options).await);
            }
            Self::Stop { reply } => answer(reply, stop_screencast(tab).await),
            Self::FrameAck { session_id, reply } => {
                answer(reply, screencast_frame_ack(tab, session_id).await);
            }
        }
    }
}

impl InspectionCommand {
    async fn serve(self, tab: &mut Tab) {
        match self {
            Self::Dom {
                frame,
                request,
                reply,
            } => serve_dom(tab, frame, request, reply).await,
            Self::DocumentUrl { frame, reply } => {
                let result = if frame == FrameId::MAIN {
                    Ok(tab.document_url.to_string())
                } else {
                    tab.tabs
                        .frame_url(tab.id, frame)
                        .ok_or(TabError::UnknownFrame { frame: frame.get() })
                };
                let _result = reply.send(result);
            }
            Self::DocumentTitle { frame, reply } => {
                let title = tab.document_title(frame).await;
                let _result = reply.send(Ok(title));
            }
            Self::DocumentOrigin { frame, reply } => {
                let result = tab.document_origin_in(frame).await;
                let _result = reply.send(result);
            }
            Self::IsCrashed { reply } => {
                let _result = reply.send(Ok(tab.binding.crashed()));
            }
            Self::Reload {
                navigation,
                frame,
                cache,
                reply,
            } => {
                let result = tab
                    .reload_frame(navigation, frame, cache, ReloadSource::UserAgent)
                    .await;
                let _result = reply.send(result);
            }
            Self::PromptToUnload { frame, reply } => {
                let _result = reply.send(tab.prompt_to_unload(frame).await);
            }
            Self::Unload { frame, reply } => {
                let _result = reply.send(tab.unload(frame).await);
            }
            Self::NavigateFrame {
                navigation,
                frame,
                url,
                reply,
            } => {
                let result = tab.navigate_frame(navigation, frame, &url).await;
                let _result = reply.send(result);
            }
            Self::StopLoading { reply } => {
                tab.cancel_dial();
                tab.navigation.cancel();
                if tab.binding.is_attached() {
                    let _result = tab
                        .renderer_request(command::StopLoading {
                            frame: FrameId::MAIN,
                        })
                        .await;
                }
                let _result = reply.send(Ok(()));
            }
            Self::Opener { reply } => {
                let _result = reply.send(Ok(tab.tabs.opener(tab.id)));
            }
            Self::History { reply } => {
                let _result = reply.send(Ok(tab.history.snapshot()));
            }
            Self::TraverseHistory { step, reply } => {
                let result = tab
                    .traverse(step, FrameId::MAIN, ReloadSource::UserAgent)
                    .await;
                let _result = reply.send(result);
            }
            Self::LastNavigationFailed { reply } => {
                let _result = reply.send(Ok(tab.navigation.failed()));
            }
        }
    }
}

fn set_extra_headers(tab: &mut Tab, headers: &[(String, String)]) -> Result<(), TabError> {
    tab.network
        .set_extra_headers(headers)
        .map_err(|error| TabError::Dom {
            message: error.to_string(),
        })
}

async fn execute_script(
    tab: &mut Tab,
    target: ExecutionTarget,
    source: renderer::ScriptSource,
    timeout: Option<Duration>,
) -> Result<RemoteValue, TabError> {
    tab.renderer_request(command::ExecuteScript {
        target,
        source,
        timeout_ms: timeout.map(millis),
    })
    .await
}

async fn insert_content_css(
    tab: &mut Tab,
    frame: FrameId,
    id: u64,
    css: String,
    origin: ::extensions::StyleOrigin,
) -> Result<(), TabError> {
    tab.renderer_request(command::InsertContentCss {
        frame,
        id,
        css,
        origin,
    })
    .await
}

async fn remove_content_css(tab: &mut Tab, frame: FrameId, id: u64) -> Result<(), TabError> {
    tab.renderer_request(command::RemoveContentCss { frame, id })
        .await
}

impl EvaluateCommand {
    async fn serve(self, tab: &mut Tab) {
        answer(self.reply, evaluate(tab, self.frame, self.source).await);
    }
}

async fn evaluate(tab: &mut Tab, frame: FrameId, source: String) -> Result<String, TabError> {
    tab.renderer_request(command::Evaluate { frame, source })
        .await
}

// https://w3c.github.io/webdriver-bidi/#command-script-addPreloadScript
async fn install_context_script(
    tab: &mut Tab,
    id: crate::InitScriptId,
    source: Arc<renderer::ScriptSource>,
) -> Result<(), TabError> {
    if let Some(pending) = tab.binding.pending_mut()
        && !pending
            .mount
            .head
            .init_scripts
            .iter()
            .any(|(script, _)| *script == id)
    {
        pending
            .mount
            .head
            .init_scripts
            .push((id, Arc::clone(&source)));
    }
    if !tab.binding.is_attached() {
        return Ok(());
    }
    tab.renderer_request(command::AddInitScript {
        id,
        source,
        timing: ScriptInstallTiming::OnlyNextDocument,
    })
    .await
}

async fn add_init_script(
    tab: &mut Tab,
    source: renderer::ScriptSource,
    timing: ScriptInstallTiming,
) -> Result<crate::InitScriptId, TabError> {
    let id = crate::InitScriptId::Tab(tab.next_init_script);
    tab.next_init_script = tab
        .next_init_script
        .checked_add(1)
        .expect("init script id counter overflow");
    let source = Arc::new(source);
    tab.init_scripts.push((id, Arc::clone(&source)));
    if tab.binding.is_attached() {
        tab.renderer_request(command::AddInitScript { id, source, timing })
            .await
            .map(|()| id)
    } else {
        Ok(id)
    }
}

async fn remove_init_script(tab: &mut Tab, id: crate::InitScriptId) -> Result<(), TabError> {
    tab.init_scripts.retain(|(script_id, _)| *script_id != id);
    if let Some(pending) = tab.binding.pending_mut() {
        pending
            .mount
            .head
            .init_scripts
            .retain(|(script_id, _)| *script_id != id);
    }
    if tab.binding.is_attached() {
        tab.renderer_request(command::RemoveInitScript { id }).await
    } else {
        Ok(())
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding
async fn add_binding(
    tab: &mut Tab,
    name: String,
    timing: ScriptInstallTiming,
) -> Result<(), TabError> {
    if !tab.bindings.contains(&name) {
        tab.bindings.push(name.clone());
    }
    if timing == ScriptInstallTiming::AlsoCurrentDocument && tab.binding.crashed() {
        return Err(TabError::RendererCrashed);
    }
    if timing == ScriptInstallTiming::AlsoCurrentDocument && !tab.binding.is_attached() {
        tab.mount_virtual().await?;
    }
    if tab.binding.is_attached() {
        tab.renderer_request(command::AddBinding { name, timing })
            .await
    } else {
        Ok(())
    }
}

async fn set_viewport(
    tab: &mut Tab,
    frame: FrameId,
    viewport: renderer::Viewport,
) -> Result<(), TabError> {
    let result = tab
        .renderer_request(command::SetViewport { frame, viewport })
        .await;
    if result.is_ok() {
        tab.viewport = viewport;
    }
    result
}

async fn set_identity(tab: &mut Tab, identity: Option<net::ValidIdentity>) -> Result<(), TabError> {
    tab.network.set_identity(identity);
    sync_identity(tab).await
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setUserAgentOverride
async fn sync_identity(tab: &mut Tab) -> Result<(), TabError> {
    let effective = tab.network.identity();
    if tab.binding.is_attached() {
        tab.renderer_request(command::SetIdentity {
            identity: Box::new(effective),
        })
        .await?;
    }
    Ok(())
}

// https://w3c.github.io/webdriver-bidi/#get-webdriver-configuration-value
async fn sync_emulation(tab: &mut Tab) -> Result<(), TabError> {
    let emulation = tab.emulation();
    if let Some(mount) = tab.binding.pending_mut() {
        mount.mount.tab.emulation.clone_from(&emulation);
    }
    if tab.binding.is_attached() {
        tab.renderer_request(command::SetEmulation {
            emulation: Box::new(emulation),
        })
        .await?;
    }
    Ok(())
}

// https://html.spec.whatwg.org/multipage/interaction.html#system-visibility-state
async fn set_page_state(tab: &mut Tab, state: renderer::PageState) -> Result<(), TabError> {
    tab.page_state = state;
    if let Some(mount) = tab.binding.pending_mut() {
        mount.mount.tab.page = state;
    }
    if tab.binding.is_attached() {
        tab.renderer_request(command::SetPageState { state })
            .await?;
    }
    Ok(())
}

async fn set_time_zone(
    tab: &mut Tab,
    time_zone: Option<renderer::TimeZone>,
) -> Result<(), TabError> {
    tab.tabs.set_time_zone(tab.id, time_zone)?;
    sync_time_zone(tab).await
}

// https://w3c.github.io/webdriver-bidi/#command-emulation-setTimezoneOverride
async fn sync_time_zone(tab: &mut Tab) -> Result<(), TabError> {
    let time_zone = tab.time_zone();
    if let Some(pending) = tab.binding.pending_mut() {
        pending.mount.tab.time_zone.clone_from(&time_zone);
    }
    if tab.binding.is_attached() {
        let time_zone = time_zone.map_or(Override::Clear, Override::Set);
        tab.renderer_request(command::SetTimeZone { time_zone })
            .await?;
    }
    Ok(())
}

fn shutdown(tab: &mut Tab, reply: ReplySender<()>) -> TabOutcome {
    tab.stop_renderer();
    let _result = reply.send(Ok(()));
    TabOutcome::Shutdown
}

async fn screenshot_frame(
    tab: &mut Tab,
    frame: FrameId,
    request: renderer::ScreenshotRequest,
) -> Result<Vec<u8>, TabError> {
    tab.renderer_request_bytes(command::Screenshot { frame, request })
        .await
}

async fn start_screencast(
    tab: &mut Tab,
    options: renderer::ScreencastOptions,
) -> Result<(), TabError> {
    tab.renderer_request(command::Screencast::Start { options })
        .await
}

async fn stop_screencast(tab: &mut Tab) -> Result<(), TabError> {
    tab.renderer_request(command::Screencast::Stop).await
}

async fn screencast_frame_ack(tab: &mut Tab, session_id: u64) -> Result<(), TabError> {
    tab.renderer_request(command::Screencast::FrameAck { session_id })
        .await
}

async fn render_frame(tab: &mut Tab, frame: FrameId) -> Result<crate::wire::RgbaFrame, TabError> {
    let request = renderer::RenderRequest {
        viewport_width: tab.viewport.width,
        viewport_height: tab.viewport.height,
        clip: None,
        omit_background: false,
    };
    tab.renderer_request_rgba(command::Render { frame, request })
        .await
}

async fn render_frame_delta(
    tab: &mut Tab,
    frame: FrameId,
) -> Result<renderer::FrameDelta, TabError> {
    let request = renderer::RenderRequest {
        viewport_width: tab.viewport.width,
        viewport_height: tab.viewport.height,
        clip: None,
        omit_background: false,
    };
    tab.renderer_request_rgba_delta(command::RenderDelta { frame, request })
        .await
}

async fn serve_content_size(tab: &mut Tab, frame: FrameId, reply: ReplySender<(f32, f32)>) {
    answer(
        reply,
        tab.renderer_request(command::ContentSize { frame }).await,
    );
}

async fn serve_document_generation(tab: &mut Tab, frame: FrameId, reply: ReplySender<u64>) {
    answer(
        reply,
        tab.renderer_request(command::DocumentGeneration { frame })
            .await,
    );
}

// https://tc39.es/ecma262/#sec-math.random
async fn reseed_random(tab: &mut Tab, seed: u64) -> Result<(), TabError> {
    if !tab.binding.is_attached() {
        return Ok(());
    }
    tab.renderer_request(command::ReseedRandom { seed }).await
}

async fn serve_schedule_state(tab: &mut Tab, reply: ReplySender<renderer::ScheduleState>) {
    // https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm — a worker starting in another renderer is work this tab's paused-clock host must not skip past, so it reports as worker activity.
    let pending = tab.partition.service_workers.has_pending_work();
    let navigating = usize::from(tab.navigation.active().is_some());
    if !tab.binding.is_attached() {
        answer(
            reply,
            Ok(renderer::ScheduleState {
                next_task_nanos: None,
                next_frame_nanos: None,
                pending_dials: navigating,
                pending_images: false,
                active_workers: pending,
            }),
        );
        return;
    }
    let schedule = tab
        .renderer_request(command::ScheduleState)
        .await
        .map(|mut schedule| {
            schedule.active_workers |= pending;
            schedule.pending_dials += navigating;
            schedule
        });
    answer(reply, schedule);
}

async fn serve_dom(
    tab: &mut Tab,
    frame: FrameId,
    request: renderer::DomRequest,
    reply: ReplySender<renderer::DomReply>,
) {
    let result = tab.renderer_request(command::Dom { frame, request }).await;
    let _result = reply.send(result);
}

enum InputCommand {
    ResolveActionOrigin {
        frame: FrameId,
        origin: renderer::ActionOrigin,
        offset: [f64; 2],
        pointer_id: Option<String>,
        reply: ReplySender<Result<renderer::ResolvedActionOrigin, renderer::ActionOriginError>>,
    },
    DispatchInput {
        frame: FrameId,
        events: Vec<renderer::InputEvent>,
        timeout: Option<Duration>,
        reply: ReplySender<()>,
    },
}

impl InputCommand {
    fn abandoned(&self) -> bool {
        match self {
            Self::ResolveActionOrigin { reply, .. } => reply.is_closed(),
            Self::DispatchInput { reply, .. } => reply.is_closed(),
        }
    }

    async fn serve(self, tab: &mut Tab) {
        match self {
            Self::ResolveActionOrigin {
                frame,
                origin,
                offset,
                pointer_id,
                reply,
            } => {
                let result = tab
                    .renderer_request(command::ResolveActionOrigin {
                        frame,
                        origin,
                        offset,
                        pointer_id,
                    })
                    .await;
                let _result = reply.send(result);
            }
            Self::DispatchInput {
                frame,
                events,
                timeout,
                reply,
            } => {
                let timeout_ms = timeout.map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
                let result = tab
                    .renderer_request(command::DispatchInput {
                        frame,
                        events,
                        timeout_ms,
                    })
                    .await;
                let _result = reply.send(result);
            }
        }
    }
}

async fn serve_js_waiter(
    tab: &mut Tab,
    waiters: &mut Vec<Waiter>,
    id: RequestId,
    target: ExecutionTarget,
    source: renderer::ScriptSource,
    timeout: Option<Duration>,
    reply: ReplySender<Option<RemoteValue>>,
) -> bool {
    let renderer_id = id.get();
    let registered = tab
        .renderer_request(command::WaitForJs {
            id: renderer_id,
            target,
            source,
        })
        .await;
    match registered {
        Ok(()) => {
            if retain_js_waiter(waiters, id, target, renderer_id, timeout, reply) {
                return true;
            }
            let _result = tab
                .renderer_request(command::CancelWait { id: renderer_id })
                .await;
            false
        }
        Err(error) => {
            let _result = reply.send(Err(error));
            false
        }
    }
}

const fn retained(retained: bool) -> TabOutcome {
    if retained {
        TabOutcome::Retained
    } else {
        TabOutcome::Continue
    }
}

fn retain_load_waiter(
    waiters: &mut Vec<Waiter>,
    id: RequestId,
    timeout: Duration,
    reply: ReplySender<Option<RemoteValue>>,
) -> bool {
    retain_waiter(
        waiters,
        Waiter {
            id,
            deadline: Some(Instant::now() + timeout),
            kind: WaiterKind::Load,
            reply,
        },
    )
}

fn retain_js_waiter(
    waiters: &mut Vec<Waiter>,
    id: RequestId,
    target: ExecutionTarget,
    renderer_id: u64,
    timeout: Option<Duration>,
    reply: ReplySender<Option<RemoteValue>>,
) -> bool {
    retain_waiter(
        waiters,
        Waiter {
            id,
            deadline: timeout.map(|timeout| Instant::now() + timeout),
            kind: WaiterKind::Js {
                renderer_id,
                target,
            },
            reply,
        },
    )
}

fn retain_waiter(waiters: &mut Vec<Waiter>, waiter: Waiter) -> bool {
    if waiter.reply.is_closed() {
        return false;
    }
    if waiters.len() < MAX_WAITERS {
        waiters.push(waiter);
        return true;
    }
    let error = TabError::ResourceLimit {
        resource: ResourceLimit::TabWaiters,
    };
    let _result = waiter.reply.send(Err(error));
    false
}

async fn fail_waiters(
    tab: &mut Tab,
    server: &TabServer,
    waiters: &mut Vec<Waiter>,
    error: &TabError,
) {
    for waiter in waiters.drain(..) {
        if tab.binding.is_attached()
            && let Some(id) = waiter.renderer_waiter()
        {
            let _result = tab.renderer_request(command::CancelWait { id }).await;
        }
        let _result = waiter.reply.send(Err(error.clone()));
        let _ack = server.reply(waiter.id, (), Queue::Data).await;
    }
}

async fn resolve_frame_waiters(
    tab: &mut Tab,
    server: &TabServer,
    waiters: &mut Vec<Waiter>,
    frame: FrameId,
) {
    let mut pending = Vec::new();
    for waiter in std::mem::take(waiters) {
        let navigated = matches!(
            waiter.kind,
            WaiterKind::Js {
                target,
                ..
            } if target == ExecutionTarget::Frame(frame)
        );
        if navigated {
            cancel_renderer_waiter(tab, &waiter).await;
            let _result = waiter.reply.send(Ok(None));
            let _ack = server.reply(waiter.id, (), Queue::Data).await;
        } else {
            pending.push(waiter);
        }
    }
    *waiters = pending;
}

async fn resolve_waiters(tab: &mut Tab, server: &TabServer, waiters: &mut Vec<Waiter>) {
    let now = Instant::now();
    let mut pending = Vec::new();
    for waiter in std::mem::take(waiters) {
        if waiter.reply.is_closed() {
            cancel_renderer_waiter(tab, &waiter).await;
            continue;
        }
        let result = match waiter.kind {
            WaiterKind::Load if !tab.waiting_for_load() => Some(Ok(Some(RemoteValue::Bool(true)))),
            WaiterKind::Load | WaiterKind::Js { .. }
                if waiter.deadline.is_some_and(|deadline| now >= deadline) =>
            {
                Some(Ok(None))
            }
            WaiterKind::Load | WaiterKind::Js { .. } => None,
        };
        if let Some(result) = result {
            if result == Ok(None) {
                cancel_renderer_waiter(tab, &waiter).await;
            }
            let _result = waiter.reply.send(result);
            let _ack = server.reply(waiter.id, (), Queue::Data).await;
        } else {
            pending.push(waiter);
        }
    }
    *waiters = pending;
}

async fn settle_waiter(
    server: &TabServer,
    waiters: &mut Vec<Waiter>,
    renderer_id: u64,
    value: RemoteValue,
) {
    let Some(index) = waiters
        .iter()
        .position(|waiter| waiter.renderer_waiter() == Some(renderer_id))
    else {
        return;
    };
    let waiter = waiters.remove(index);
    let _result = waiter.reply.send(Ok(Some(value)));
    let _ack = server.reply(waiter.id, (), Queue::Data).await;
}

async fn cancel_renderer_waiter(tab: &mut Tab, waiter: &Waiter) {
    if let Some(id) = waiter.renderer_waiter() {
        let _result = tab.renderer_request(command::CancelWait { id }).await;
    }
}

// https://url.spec.whatwg.org/#concept-url-parser
// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
enum ResolveUrlError {
    Invalid,
    Unsupported(Url),
}

fn renderer_unavailable(message: &str) -> TabError {
    TabError::RendererUnavailable {
        message: message.to_owned(),
    }
}

fn answer<T>(reply: ReplySender<T>, result: Result<T, TabError>) {
    let _result = reply.send(result);
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate-to-a-fragment — a fragment navigation does not create a new document, so a URL that differs only by its fragment names the document the browser already has.
fn same_document(expected: &Url, reported: &str) -> bool {
    let Ok(mut reported) = Url::parse(reported) else {
        return false;
    };
    let mut expected = expected.clone();
    expected.set_fragment(None);
    reported.set_fragment(None);
    expected == reported
}

struct AddedChild {
    frame: FrameId,
    url: NavigableUrl,
    entry: EntryId,
    position: Option<u32>,
    restores: Option<FrameId>,
}

// https://html.spec.whatwg.org/multipage/document-sequences.html#create-a-new-child-navigable — the frame registered with the initial about:blank document, and a network commit may already have replaced its URL by the time this event arrives.
// https://developer.chrome.com/docs/extensions/reference/manifest/content-scripts#frames — a late frame-added event must not overwrite the committed URL the frame's content scripts are matched against, so only history is seeded.
fn seed_child_navigable(
    tabs: &TabRegistry,
    history: &mut SessionHistory,
    tab: TabId,
    child: AddedChild,
) -> Option<TabEvent> {
    let AddedChild {
        frame,
        url,
        entry,
        position,
        restores,
    } = child;
    let parent = tabs.frame_parent(tab, frame)?;
    let attached = TabEvent::FrameAttached {
        frame,
        parent,
        url: url.to_string(),
    };
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#nested-history
    let restored = restores.is_some_and(|retained| history.restore_frame(retained, frame, parent));
    if !restored {
        history.add_frame(frame, parent, position, url, entry);
    }
    Some(attached)
}

// https://html.spec.whatwg.org/multipage/document-sequences.html#determining-the-origin
// https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-origin-browsing-context-flag
fn frame_document_origin(
    tab: TabId,
    frame: FrameId,
    document_origin: &url::Origin,
    tabs: &TabRegistry,
    history: &SessionHistory,
) -> Option<url::Origin> {
    let mut frame = frame;
    loop {
        if tabs.frame_sandbox(tab, frame)?.origin_is_opaque() {
            return Some(url::Origin::new_opaque());
        }
        if frame == FrameId::MAIN {
            return Some(document_origin.clone());
        }
        let url = history
            .active_entry(frame)
            .and_then(|entry| history.entry_url(entry))?;
        if !(url.scheme() == "about" && matches!(url.path(), "blank" | "srcdoc")) {
            return Some(web_origin::from_url(url));
        }
        frame = tabs.frame_parent(tab, frame)?;
    }
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#can-have-its-url-rewritten
// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps — document.open keeps a document whose URL and origin disagree (an about:blank popup opened by a tuple-origin document), so an origin-equal URL stays rewritable here.
fn frame_url_can_be_rewritten(origin: &url::Origin, current: Option<&Url>, url: &Url) -> bool {
    current.is_some_and(|current| renderer::can_have_url_rewritten(current, url))
        || matches!(origin, url::Origin::Tuple(..)) && web_origin::from_url(url) == *origin
}

// https://html.spec.whatwg.org/multipage/browsers.html#concept-document-origin
// https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-origin-browsing-context-flag
fn unmounted_document_origin(
    frame: FrameId,
    document_origin: &url::Origin,
    popup_sandbox: renderer::SandboxFlags,
) -> Result<renderer::SerializedOrigin, TabError> {
    if frame != FrameId::MAIN {
        return Err(TabError::UnknownFrame { frame: frame.get() });
    }
    if popup_sandbox.origin_is_opaque() {
        return Ok(renderer::SerializedOrigin::Opaque);
    }
    Ok(renderer::SerializedOrigin::from(document_origin))
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use url::Url;

    use super::{
        AddedChild, TabError, TabEvent, TabId, TabTask, frame_document_origin,
        frame_url_can_be_rewritten, main_navigation_claim, same_document, seed_child_navigable,
        unmounted_document_origin,
    };
    use crate::browser::TabRegistry;
    use crate::history::SessionHistory;
    use crate::navigable::NavigableUrl;
    use crate::site::Site;
    use renderer::{EntryId, FrameId, SandboxFlags};

    // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-origin
    // https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-origin-browsing-context-flag
    #[test]
    fn an_unmounted_tab_reports_its_document_origin_instead_of_parsing_about_blank() {
        let creator = Url::parse("https://creator.test/")
            .expect("creator url")
            .origin();
        assert_eq!(
            unmounted_document_origin(
                renderer::FrameId::MAIN,
                &creator,
                renderer::SandboxFlags::empty()
            )
            .expect("origin")
            .to_string(),
            "https://creator.test"
        );
        assert_eq!(
            unmounted_document_origin(
                renderer::FrameId::MAIN,
                &creator,
                renderer::SandboxFlags::parse(Some("allow-scripts"))
            )
            .expect("origin")
            .to_string(),
            "null"
        );
        assert_eq!(
            unmounted_document_origin(
                renderer::FrameId::MAIN,
                &url::Origin::new_opaque(),
                renderer::SandboxFlags::empty()
            )
            .expect("origin")
            .to_string(),
            "null"
        );
        assert_eq!(
            unmounted_document_origin(
                renderer::FrameId::new(2),
                &creator,
                renderer::SandboxFlags::empty()
            ),
            Err(TabError::UnknownFrame { frame: 2 })
        );
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#can-have-its-url-rewritten
    #[test]
    fn a_sandboxed_document_may_update_its_own_url() {
        let current = Url::parse("https://a.test/page?q#top").expect("url");
        let opaque = url::Origin::new_opaque();
        let same = Url::parse("https://a.test/page?q#pushed").expect("url");
        let other_path = Url::parse("https://a.test/other").expect("url");
        assert!(frame_url_can_be_rewritten(
            &opaque,
            Some(&current),
            &current
        ));
        assert!(frame_url_can_be_rewritten(&opaque, Some(&current), &same));
        assert!(frame_url_can_be_rewritten(
            &opaque,
            Some(&current),
            &other_path
        ));
        assert!(!frame_url_can_be_rewritten(
            &opaque,
            Some(&current),
            &Url::parse("https://b.test/page").expect("url"),
        ));
        assert!(!frame_url_can_be_rewritten(&opaque, None, &same));
        let tuple = current.origin();
        assert!(frame_url_can_be_rewritten(&tuple, None, &other_path));
        assert!(!frame_url_can_be_rewritten(
            &tuple,
            None,
            &Url::parse("https://b.test/page").expect("url"),
        ));
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate-to-a-fragment
    #[test]
    fn a_blank_document_with_an_inherited_origin_records_a_fragment() {
        let creator = Url::parse("https://a.test/page").expect("url").origin();
        let current = Url::parse("about:blank").expect("url");
        let fragment = Url::parse("about:blank#frag").expect("url");
        assert!(frame_url_can_be_rewritten(
            &creator,
            Some(&current),
            &fragment
        ));
        assert!(!frame_url_can_be_rewritten(
            &creator,
            Some(&current),
            &Url::parse("about:blank?q").expect("url"),
        ));
        let data = Url::parse("data:text/html,<p>a</p>").expect("url");
        let fragment = Url::parse("data:text/html,<p>a</p>#frag").expect("url");
        assert!(frame_url_can_be_rewritten(
            &data.origin(),
            Some(&data),
            &fragment
        ));
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#can-have-its-url-rewritten — Chromium registers chrome-extension as a standard scheme, so an extension page records a path or query change.
    #[test]
    fn an_extension_document_records_a_path_change() {
        let page = Url::parse("chrome-extension://abcdefghijklmnopabcdefghijklmnop/page.html")
            .expect("url");
        let origin = web_origin::from_url(&page);
        let dashboard =
            Url::parse("chrome-extension://abcdefghijklmnopabcdefghijklmnop/dashboard.html")
                .expect("url");
        assert!(frame_url_can_be_rewritten(&origin, Some(&page), &dashboard));
        assert!(!frame_url_can_be_rewritten(
            &origin,
            Some(&page),
            &Url::parse("chrome-extension://ponmlkjihgfedcbaponmlkjihgfedcba/dashboard.html")
                .expect("url"),
        ));
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#determining-the-origin
    // https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-origin-browsing-context-flag
    #[tokio::test]
    async fn a_sandboxed_blank_child_does_not_inherit_its_parent_origin() {
        let tab = TabId::new(1);
        let tabs = TabRegistry::new();
        tabs.add_fixture(tab);
        let host = crate::wire::RendererAssignmentId::new(1);
        let sandboxed = FrameId::new(2);
        let sandboxed_real_url = FrameId::new(3);
        let inheriting = FrameId::new(4);
        let unsandboxed = FrameId::new(5);
        for (frame, sandbox) in [
            (sandboxed, Some("")),
            (sandboxed_real_url, Some("")),
            (inheriting, Some("allow-same-origin")),
            (unsandboxed, None),
        ] {
            assert!(
                tabs.register_frame(
                    tab,
                    frame,
                    FrameId::MAIN,
                    SandboxFlags::parse(sandbox),
                    host,
                )
                .expect("a fixture tab registers frames")
            );
        }
        let mut history = SessionHistory::new(NavigableUrl::about_blank(), None);
        history.add_frame(
            sandboxed,
            FrameId::MAIN,
            None,
            NavigableUrl::about_blank(),
            EntryId::new(1),
        );
        history.add_frame(
            sandboxed_real_url,
            FrameId::MAIN,
            None,
            NavigableUrl::from_url(Url::parse("https://child.test/").expect("child url"))
                .expect("navigable"),
            EntryId::new(2),
        );
        history.add_frame(
            inheriting,
            FrameId::MAIN,
            None,
            NavigableUrl::about_blank(),
            EntryId::new(3),
        );
        history.add_frame(
            unsandboxed,
            FrameId::MAIN,
            None,
            NavigableUrl::about_blank(),
            EntryId::new(4),
        );
        let parent = Url::parse("https://parent.test/page")
            .expect("parent url")
            .origin();
        let origin = |frame| {
            frame_document_origin(tab, frame, &parent, &tabs, &history)
                .map(|origin| origin.unicode_serialization())
        };
        assert_eq!(
            origin(sandboxed),
            Some("null".to_owned()),
            "a sandboxed about:blank child has an opaque origin, not its parent's"
        );
        assert_eq!(
            origin(sandboxed_real_url),
            Some("null".to_owned()),
            "a sandboxed child has an opaque origin whatever its URL"
        );
        assert_eq!(
            origin(inheriting),
            Some("https://parent.test".to_owned()),
            "allow-same-origin keeps the inherited origin"
        );
        assert_eq!(
            origin(unsandboxed),
            Some("https://parent.test".to_owned()),
            "an unsandboxed about:blank child inherits the parent origin"
        );
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#create-a-new-child-navigable
    // https://developer.chrome.com/docs/extensions/reference/manifest/content-scripts#frames — the child's content scripts match the URL its commit recorded, so a late frame-added event must not rewind it to about:blank.
    #[tokio::test]
    async fn a_frame_added_event_after_the_commit_keeps_the_committed_url() {
        let tab = TabId::new(1);
        let tabs = TabRegistry::new();
        tabs.add_fixture(tab);
        let host = crate::wire::RendererAssignmentId::new(1);
        let child = FrameId::new(2);
        assert!(
            tabs.register_frame(tab, child, FrameId::MAIN, SandboxFlags::empty(), host,)
                .expect("a fixture tab registers frames")
        );
        let committed = Url::parse("http://127.0.0.1/frame.html").expect("frame url");
        tabs.commit_child_frame(
            tab,
            child,
            &committed,
            SandboxFlags::empty(),
            net::AddressSpace::Local,
        )
        .expect("a fixture tab commits frames");
        let mut history = SessionHistory::new(NavigableUrl::about_blank(), None);
        let attached = seed_child_navigable(
            &tabs,
            &mut history,
            tab,
            AddedChild {
                frame: child,
                url: NavigableUrl::about_blank(),
                entry: EntryId::new(1),
                position: None,
                restores: None,
            },
        );
        assert_eq!(
            attached,
            Some(TabEvent::FrameAttached {
                frame: child,
                parent: FrameId::MAIN,
                url: "about:blank".to_owned(),
            }),
            "the attach event still names the initial about:blank document"
        );
        assert_eq!(
            tabs.hosted_frame(tab, host, child)
                .and_then(|hosted| hosted.url),
            Some(committed.to_string()),
            "the frame keeps the URL its network commit recorded"
        );
        assert_eq!(
            history
                .active_entry(child)
                .and_then(|entry| history.entry_url(entry))
                .map(Url::as_str),
            Some("about:blank"),
            "history is seeded with the initial about:blank entry"
        );
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-origin
    // https://html.spec.whatwg.org/multipage/browsers.html#popup-sandboxing-flag-set
    #[tokio::test]
    async fn an_unmounted_popup_reports_its_document_origin() {
        let tab = TabId::new(1);
        let tabs = TabRegistry::new();
        tabs.add_fixture(tab);
        let history = SessionHistory::new(NavigableUrl::about_blank(), None);
        let creator = Url::parse("https://creator.test/")
            .expect("creator url")
            .origin();
        let origin = |tabs: &TabRegistry| {
            frame_document_origin(tab, FrameId::MAIN, &creator, tabs, &history)
                .map(|origin| origin.unicode_serialization())
        };
        assert_eq!(
            origin(&tabs),
            Some("https://creator.test".to_owned()),
            "an unsandboxed popup's about:blank document keeps the creator's origin"
        );
        tabs.set_sandbox(tab, SandboxFlags::parse(Some("allow-scripts")))
            .expect("a fixture tab accepts a sandbox");
        assert_eq!(
            origin(&tabs),
            Some("null".to_owned()),
            "the popup sandbox makes the main document origin opaque"
        );
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationStarted
    #[test]
    fn a_main_navigation_claim_is_checked_against_the_renderer_site() {
        let site = Site::for_url(&Url::parse("https://a.test/").expect("url")).expect("site");
        let claim = |site: Option<&Site>, frame: FrameId, url: &str| {
            main_navigation_claim(site, frame, url).map(|url| url.to_string())
        };
        assert_eq!(
            claim(Some(&site), FrameId::MAIN, "https://sub.a.test/next"),
            Some("https://sub.a.test/next".to_owned()),
            "a same-site claim is reported"
        );
        assert_eq!(
            claim(Some(&site), FrameId::MAIN, "https://b.test/"),
            Some("https://b.test/".to_owned()),
            "the browser fetches the page and picks its renderer, so any site may be claimed"
        );
        assert_eq!(
            claim(Some(&site), FrameId::MAIN, "data:text/html,x"),
            None,
            "an opaque url is outside a tuple site"
        );
        assert_eq!(
            claim(Some(&site), FrameId::new(2), "https://a.test/next"),
            None,
            "a child frame cannot claim a main frame navigation"
        );
        assert_eq!(
            claim(Some(&site), FrameId::MAIN, "javascript:void(0)"),
            None,
            "a url the browser cannot navigate to is dropped"
        );
        assert_eq!(
            claim(None, FrameId::MAIN, "mailto:person@a.test"),
            None,
            "an external protocol is not navigable, so a claim naming it is dropped"
        );
        assert_eq!(claim(Some(&site), FrameId::MAIN, "not a url"), None);
        let opaque = Site::opaque(TabId::new(1));
        assert_eq!(
            claim(Some(&opaque), FrameId::MAIN, "about:blank"),
            Some("about:blank".to_owned()),
            "an opaque site may navigate to about:blank"
        );
        assert_eq!(
            claim(None, FrameId::MAIN, "https://b.test/"),
            Some("https://b.test/".to_owned()),
            "a tab without a site skips the site check, matching commit_main_navigation"
        );
    }

    #[test]
    fn a_fragment_navigation_still_names_the_loaded_document() {
        let expected = Url::parse("http://web-platform.test/a.html?x=1").expect("base url");
        assert!(same_document(
            &expected,
            "http://web-platform.test/a.html?x=1#f"
        ));
        assert!(same_document(
            &expected,
            "http://web-platform.test/a.html?x=1"
        ));
        assert!(same_document(
            &expected,
            "http://web-platform.test/a.html?x=1#other"
        ));
        assert!(!same_document(
            &expected,
            "http://web-platform.test/a.html#f"
        ));
        assert!(!same_document(
            &expected,
            "http://web-platform.test/b.html#f"
        ));
        assert!(!same_document(
            &expected,
            "https://web-platform.test/a.html?x=1#f"
        ));
        assert!(!same_document(&expected, "not a url"));
    }

    #[tokio::test]
    async fn is_closed_tracks_the_tab_lifetime() {
        let task = TabTask::fixture(TabId::new(1));
        let handle = task.handle.clone();
        assert!(!handle.is_closed());
        drop(task);
        assert!(handle.is_closed(), "dropping the tab closes every handle");
    }
}
