#![recursion_limit = "256"]

mod actor;
mod assignment;
mod automation;
mod broadcast;
mod browser;
mod carrier;
#[cfg(not(target_family = "wasm"))]
pub mod child;
mod config;
mod context;
mod download;
mod emulation;
mod exchange;
mod extension;
mod frames;
mod history;
mod intercept;
mod link;
mod manager;
mod navigable;
mod network;
#[cfg(not(target_family = "wasm"))]
pub mod private_fs;
mod profile;
mod prompt;
mod renderer_session;
mod sandbox;
mod service_worker;
mod site;
mod storage;
mod unload;
mod websocket;
mod window;
mod wire;

use std::time::Duration;

// https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — UA-defined: teardown of one browser caps each phase (the tab actor, then the renderer tasks it owns), so a page turn that ignores its deadline cannot hold the host.
pub(crate) const SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(2);

pub use ::extensions::DetachReason;
pub use ::extensions::{ExtensionId, MatchPattern, Permission};
pub use actor::{
    ExecuteScriptOptions, GotoOutcome, NavigationFailure, NavigationId, RunUntilJsTrueOptions,
    SameDocumentKind, TabEvent, TabHandle, TabId, TabTargetInfo,
};
pub use automation::{AutomationSession, AutomationSessionId};
pub use browser::{
    Browser, BrowserError, BrowserHandle, BrowserLifecycleEvent, BrowserOpenError, BrowserOptions,
    ExtensionServiceWorker, NewTabOptions, ReseedRandomError, TabClose, TabCloseError,
};
pub use carrier::{RendererCarrier, RendererLink};
pub use config::{
    BrowserConfig, ServiceWorkerIdleTimeout, TransportOnlyOption, ZeroServiceWorkerIdleTimeout,
};
pub use context::{DEFAULT_USER_CONTEXT, InitScriptId, UserContextId, UserContextOptions};
pub use dnr;
pub use download::{
    Download, DownloadBehavior, DownloadEvent, DownloadId, DownloadNaming, DownloadOutcome,
    DownloadProgress,
};
pub use emulation::{EmulationUpdate, MediaFeatures, Target};
#[cfg(not(target_family = "wasm"))]
pub use extension::ExtensionProfile;
#[cfg(not(target_family = "wasm"))]
pub use extension::extension_requirements;
#[cfg(not(target_family = "wasm"))]
pub use extension::read_unpacked_extension;
pub use extension::{
    DYNAMIC_RULESET_ID, DebuggerSink, DebuggerTransport, DnrApiError, ExtensionActionClick,
    ExtensionActionError, ExtensionActionResult, ExtensionActionView, ExtensionInstallError,
    ExtensionInstallSource, ExtensionRequirements, ExtensionSourceKind, ExtensionTestConfig,
    ExtensionTestEvent, ExtensionTriggerError, ExtensionUninstallError,
    GUARANTEED_MINIMUM_STATIC_RULES, GrantedPermissions, InstallLifetime, InstalledExtension,
    MAX_NUMBER_OF_DYNAMIC_RULES, MAX_NUMBER_OF_ENABLED_STATIC_RULESETS, MAX_NUMBER_OF_REGEX_RULES,
    MAX_NUMBER_OF_SESSION_RULES, MAX_NUMBER_OF_STATIC_RULESETS, MAX_NUMBER_OF_UNSAFE_DYNAMIC_RULES,
    MAX_NUMBER_OF_UNSAFE_SESSION_RULES, MissingExtensionPermissions, PermissionRequest,
    PermissionRequestHandler, RulesetSummary, SESSION_RULESET_ID, UnpackedExtensionError,
};
pub use frames::FrameInfo;
pub use history::{EntryId, HistoryEntry, HistorySnapshot, ImportedHistoryEntry};
pub use intercept::{
    AuthAction, AuthChallenge, AuthCredentials, InterceptDecision, InterceptId, InterceptPhase,
    InterceptResolveError, InterceptRule, InterceptScope, NetworkBroker, NetworkEvent,
    NetworkRequestId, ResourceType, UrlPattern, extract_auth_challenges, now_millis,
    wildcard_matches,
};
pub use link::embedded::EmbeddedCarrier;
#[cfg(not(target_family = "wasm"))]
pub use link::process::{ProcessCarrier, ProcessCarrierOptions};
pub use link::{DEFAULT_RENDERER_REQUEST_TIMEOUT, RendererCallPolicy, ZeroRendererRequestTimeout};
pub use manager::{RendererState, SpawnError};
pub use navigable::NavigableUrl;
#[cfg(not(target_family = "wasm"))]
pub use net::NativeOptions;
pub use net::{
    Agent, AgentOptions, Brand, Cookie, CookieDomain, CookieFilter, DirectCookie, Identity,
    IdentitySpec, InvalidIdentity, LanguageTag, SameSite, Site, UserAgent, ValidIdentity,
};
pub use net::{
    InvalidCa, InvalidProxy, InvalidResolveRule, Proxy, ProxyConfig, ProxyRules, ResolveRule,
    SocksProxy, SocksVersion, TrustedCa,
};
pub use network::{TransportConfig, TransportFactory, mime_from_headers};
pub use profile::{Profile, ProfileError, ProfileName, ProfilePersistence};
pub use prompt::{
    ActivePromptInfo, PromptBehavior, PromptBehaviorMap, PromptBroker, PromptEvent, PromptHandler,
    PromptRequest, PromptType,
};
pub use renderer::{
    ActionElementRef, ActionOrigin, ActionOriginError, AxNode, AxProperty, AxPropertyValue,
    AxTreeOptions, ConsoleLevel, ContextName, DEFAULT_VIEWPORT, DeviceScaleFactor, DomBoxModel,
    DomNode, DomNodeState, DomRect, DomRemoteNode, DomReply, DomRequest, DomStyleSheet,
    DriverScript, EventOverflow, FiniteF64, FontConfig, ForcedColorsTheme, FrameId,
    GeolocationCoordinates, GeolocationEmulation, InputEvent, MediaFeature, MediaFeatureValue,
    MediaKeyword, MediaMatch, NodeFlag, NodeFlags, OrientationType, Override, PageState,
    PointerActionProps, PromptKind, PromptOutcome, RemoteValue, RenderRequest, RequestInitiator,
    ResolvedActionOrigin, ResourceLimit, ScreenOrientation, ScreencastFormat, ScreencastFrame,
    ScreencastMetadata, ScreencastOptions, ScreenshotClip, ScreenshotFormat, ScreenshotRequest,
    ScriptFailure, ScriptInstallTiming, ScriptSource, SerializedOrigin, StackFrame, TabError,
    TimeZone, Viewport, WorkerOwner, WorkerStart, is_structurally_valid_language_tag,
};
pub use sandbox::RendererSandbox;
pub use service_workers::{
    JobError as ServiceWorkerError, RegisterInput, RegistrationSnapshot,
    UpdateViaCache as ServiceWorkerUpdateViaCache, WorkerType as ServiceWorkerType,
};
pub use storage::{OriginStorage, StorageState};
pub use window::{
    SCREEN_SIZE, TabPlacement, Window, WindowBounds, WindowError, WindowId, WindowState,
    WindowStateRequest,
};
pub use wire::RgbaFrame;
