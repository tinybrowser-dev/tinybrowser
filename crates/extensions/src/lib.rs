mod api;
mod content_script;
mod crx;
mod error;
mod i18n;
mod id;
mod manifest;
mod match_pattern;
mod net_request;
mod package;
mod permission;
mod scripting;
mod source;
mod wire;
mod zip;

#[cfg(test)]
mod fixture;

pub use api::{
    ActionApiCall, ActionApiEvent, ActionColor, ActionIcon, ActionIconPath, Alarm, AlarmCreateInfo,
    AlarmsApiCall, AlarmsApiEvent, ApiResultEvent, CommandInfo, CommandsApiCall, CommandsApiEvent,
    Cookie, CookieChangeCause, CookieGetAllDetails, CookieGetDetails, CookiePartitionKey,
    CookieRemoveDetails, CookieRemoved, CookieSameSite, CookieSetDetails, CookieStore,
    CookiesApiCall, CookiesApiEvent, Debuggee, DebuggerApiCall, DebuggerApiEvent, DebuggerSession,
    DebuggerTargetInfo, DebuggerTargetType, DeclarativeNetRequestApiCall, DetachReason,
    ExtensionActionOptions, ExtensionApiCall, ExtensionApiEvent, ExtensionApiReply,
    ExtensionContext, ExtensionNamespaceApiCall, GetFrameDetails, I18nApiCall, ImageFormat,
    InstallReason, InstalledDetails, MessageSender, NotificationOptions, NotificationType,
    NotificationsApiCall, NotificationsApiEvent, PermissionsApiCall, PermissionsApiEvent,
    PermissionsSet, RegexOptions, RuntimeApiCall, RuntimeApiEvent, StorageAccessLevel,
    StorageApiCall, StorageApiEvent, StorageAreaName, StorageQuery, StorageValueChange,
    StructuredValue, Tab, TabActionCountUpdate, TabChangeInfo, TabCreateProperties, TabGroup,
    TabGroupColor, TabGroupCreateProperties, TabGroupMove, TabGroupOptions, TabGroupQuery,
    TabGroupUpdate, TabGroupsApiCall, TabGroupsApiEvent, TabMessageOptions, TabMoveProperties,
    TabQuery, TabStatus, TabUpdateProperties, TabsApiCall, TabsApiEvent, TestApiCall, TestApiEvent,
    TestMatchRequest, UpdateRuleOptions, UpdateRulesetOptions, UpdateStaticRulesOptions,
    WakeableEvent, WebNavigationApiCall, WebNavigationApiEvent, WebNavigationDocumentLifecycle,
    WebNavigationFrameDetails, WebNavigationFrameInfo, WebNavigationFrameType,
    WebNavigationTransitionQualifier, WebNavigationTransitionType, Window, WindowCreateData,
    WindowState, WindowType, WindowUpdateInfo, WindowsApiCall, WindowsApiEvent,
};
pub use content_script::{ContentScriptInjection, ContentScriptRequest};
pub use crx::{CRX3_MAGIC, VerifiedCrx3, is_crx3, verify_crx3};
pub use error::{
    CrxError, ExtensionIdError, I18nError, InstallError, ManifestError, MatchPatternError,
    PackagePathError, SourceError, WireError, ZipError,
};
pub use i18n::{I18nMessages, reserved_message};
pub use id::ExtensionId;
pub use manifest::{
    ActionManifest, BackgroundManifest, Command, ContentScript, ContentSecurityPolicy,
    ExtensionVersion, IconPath, Incognito, LocalizedString, Manifest, ManifestIcon, MessageKey,
    OptionsUi, PermissionSet, RuleResource, RunAt, SuggestedKey, WebAccessibleResource, World,
};
pub use match_pattern::MatchPattern;
pub use net_request::{Method, ResourceType};
pub use package::{ExtensionPackage, FileMap, PackagePath};
pub use permission::{ALL_PERMISSIONS, Permission};
pub use scripting::{
    CssInjection, InjectionResult, InjectionTarget, OffscreenApiCall, RegisteredContentScript,
    RegisteredScript, RegisteredUserScript, ScriptInjection, ScriptingApiCall, StyleOrigin,
    UserScriptInjection, UserScriptSource, UserScriptWorld, UserScriptsApiCall, WorldProperties,
    filter_scripts, run_at_name, user_script_world_name, world_name,
};
pub use source::{ExtensionSource, UnpackedRootPath, WebStoreExtensionId, web_store_download_url};
