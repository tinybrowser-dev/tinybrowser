pub use ::dom::{dom_string, names};
pub use ::layout::{
    INVALID_BASE_URL, Parsed, ReadyState, documents, html_parse, parse_html, web_dom as dom, xml,
};
pub use ::style::css;
pub use ::style::css::color::parse_rgba as parse_css_color;
pub use net::csp::{RedirectGate, integrity_verifies};
pub use protocol::{NoBrowsingContextHost, NoNetwork};

pub mod accessibility;
mod body_streams;
pub mod csp;
mod document;
pub mod emulation;
mod engine;
mod fonts;
mod history_url;
mod js;
mod links;
mod locale;
mod messaging;
pub mod protocol;
mod remote;
mod render;
mod scheduler;
mod scroll_position;
pub mod sniff;
mod storage;
mod tab_history;
pub(crate) mod task_queue;
#[cfg(test)]
mod test_services;
pub mod time_zone;
mod timers;
mod window_features;
mod worker;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct DocumentLoadState {
    pub ready_state: ReadyState,
    pub url: String,
    // https://html.spec.whatwg.org/multipage/browsers.html#concept-document-origin
    pub origin: protocol::SerializedOrigin,
}

// https://html.spec.whatwg.org/multipage/webappapis.html#event-loops
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ScheduleState {
    pub pending_dials: usize,
    pub active_workers: bool,
    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model
    pub next_task_nanos: Option<u64>,
    // https://html.spec.whatwg.org/multipage/webappapis.html#rendering-opportunity
    pub next_frame_nanos: Option<u64>,
    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering
    pub pending_images: bool,
}

pub use document::EventOverflow;
pub use engine::{
    DEFAULT_VIEWPORT, Engine, EngineGroup, Override, ScriptInstallTiming, decode_data_url,
    decode_data_url_bounded,
};
pub use fonts::{FontConfig, Fonts, font_config, install_font_config};
pub use history_url::can_have_url_rewritten;
pub use locale::is_structurally_valid_language_tag;
pub use render::{FrameDelta, RgbaImage, RgbaPatch};
pub use worker::WorkerHosting;

pub use extensions::{
    ActionApiCall, ActionColor, ActionIcon, ActionIconPath, Alarm, AlarmCreateInfo, AlarmsApiCall,
    AlarmsApiEvent, ApiResultEvent, CommandInfo, CommandsApiCall, CommandsApiEvent,
    ContentScriptInjection, ContentScriptRequest, CookieGetAllDetails, CookieGetDetails,
    CookiePartitionKey, CookieRemoveDetails, CookieSetDetails, CookiesApiCall, CssInjection,
    Debuggee, DebuggerApiCall, DebuggerSession, DeclarativeNetRequestApiCall,
    ExtensionActionOptions, ExtensionApiCall, ExtensionApiEvent, ExtensionApiReply,
    ExtensionContext, ExtensionNamespaceApiCall, GetFrameDetails, I18nApiCall, ImageFormat,
    InjectionTarget, InstallReason, InstalledDetails, MessageSender, Method, NotificationOptions,
    NotificationsApiCall, OffscreenApiCall, PermissionsApiCall, PermissionsApiEvent,
    PermissionsSet, RegexOptions, RegisteredContentScript, RegisteredUserScript, ResourceType,
    RunAt, RuntimeApiCall, RuntimeApiEvent, ScriptInjection, ScriptingApiCall, StorageAccessLevel,
    StorageApiCall, StorageApiEvent, StorageAreaName, StorageQuery, StorageValueChange,
    StructuredValue, StyleOrigin, Tab, TabActionCountUpdate, TabChangeInfo, TabCreateProperties,
    TabGroupColor, TabGroupCreateProperties, TabGroupMove, TabGroupOptions, TabGroupQuery,
    TabGroupUpdate, TabGroupsApiCall, TabMessageOptions, TabMoveProperties, TabQuery, TabStatus,
    TabUpdateProperties, TabsApiCall, TabsApiEvent, TestApiCall, TestApiEvent, TestMatchRequest,
    UpdateRuleOptions, UpdateRulesetOptions, UpdateStaticRulesOptions, UserScriptInjection,
    UserScriptSource, UserScriptWorld, UserScriptsApiCall, WakeableEvent, WebNavigationApiCall,
    Window, WindowCreateData, WindowState, WindowType, WindowUpdateInfo, WindowsApiCall, World,
    WorldProperties,
};
pub use js::{Stop, TURN_SCRIPT_BUDGET, derive_random_seed};
pub use protocol::{
    ActionElementRef, ActionOrigin, ActionOriginError, AxNode, AxProperty, AxPropertyValue,
    AxTreeOptions, BlobRecord, BlobRequester, BodyDelivery, BodyPart, BodyRead, BodyReadCompletion,
    BrowserEvent, BrowserServices, BrowsingContextHost, ConsoleLevel, ContextName, CorsMode,
    CorsRequest, DeviceScaleFactor, DialCancellation, DialCompletion, DialFailure, DialKind,
    DialOutcome, DialRequest, DocumentRequest, DocumentRestore, DomBoxModel, DomNode, DomNodeState,
    DomRect, DomRemoteNode, DomReply, DomRequest, DomStyleSheet, DriverScript, Emulation, EntryId,
    ExecutionTarget, ExtensionHost, FiniteF64, ForcedColorsTheme, FrameHistoryStep, FrameId,
    GeolocationCoordinates, GeolocationEmulation, HistoryHandling, HistorySnapshot,
    HistoryUpdateKind, HttpHead, HyperlinkDownload, InitScript, InitScriptId, InputEvent,
    InvalidJsHeapLimit, JointHistory, JointHistorySnapshot, JsHeapLimit, LocalWindowInit,
    LocalWindowScripts, MAX_HISTORY_STATE_BYTES, MAX_HISTORY_STEPS, MAX_HISTORY_URL_BYTES,
    MAX_RESPONSE_BODY_BYTES, MAX_SCROLL_REGIONS, MainNavigationHistory, MediaFeature,
    MediaFeatureValue, MediaKeyword, MediaMatch, MessagingHost, Modifiers, Mount, NameChange,
    NavigationPayload, NavigationSource, NavigationType, NestedHistory, NestedLoad,
    NestedNavigable, NetworkHost, NoExtensionHost, NodeFlag, NodeFlags, OpenedWindow, OpenerPolicy,
    OrientationType, PageState, PersistedState, PointerActionProps, PolicyContainer, PostedMessage,
    PromptKind, PromptOutcome, QueuedTraversal, ReferrerRequest, RenderRequest, RendererEvent,
    RequestCache, RequestInitiator, RequestPolicy, ResolvedActionOrigin, ResourceLimit,
    ResponseBody, ResponseHead, ResponseSource, STORAGE_QUOTA_BYTES, SandboxFlags,
    ScreenOrientation, ScreencastFormat, ScreencastFrame, ScreencastMetadata, ScreencastOptions,
    ScreenshotClip, ScreenshotFormat, ScreenshotRequest, ScriptCacheHost, ScriptCookie,
    ScriptFailure, ScriptKey, ScriptKind, ScriptLookup, ScriptSource, ScrollPositionData,
    ScrollRestoration, SerializedOrigin, ServiceWorkerClient, ServiceWorkerHost,
    ServiceWorkerOutcome, StackFrame, StorageChange, StorageError, StorageHost, StorageKey,
    StorageKind, StreamId, TabError, TabState, TargetName, TargetOrigin, TimeZone, TimerId,
    TreeStep, UnloadCheck, UploadCompletion, UploadId, UploadPart, Viewport, WebSocketEvent,
    WebSocketId, WebSocketOpenRequest, WebSocketPayload, WebSocketTarget, WindowId, WorkerId,
    WorkerOwner, WorkerStart,
};
pub use remote::RemoteValue;
pub use rquickjs::qjs::BYTECODE_ID as SCRIPT_BYTECODE_ID;
pub use storage::PendingStorageEvent;
