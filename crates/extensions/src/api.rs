use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::id::ExtensionId;
use crate::net_request::{Method, ResourceType};

// https://developer.chrome.com/docs/extensions/reference/api — the browser names the extension context from where the call was made, never from a value the renderer supplies.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExtensionContext {
    Page,
    ContentScript { extension: ExtensionId },
}

// https://developer.chrome.com/docs/extensions/reference/api
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ExtensionApiCall {
    Runtime(RuntimeApiCall),
    Storage(StorageApiCall),
    I18n(I18nApiCall),
    Alarms(AlarmsApiCall),
    Permissions(PermissionsApiCall),
    DeclarativeNetRequest(DeclarativeNetRequestApiCall),
    Tabs(TabsApiCall),
    Action(ActionApiCall),
    Notifications(NotificationsApiCall),
    Scripting(crate::scripting::ScriptingApiCall),
    UserScripts(crate::scripting::UserScriptsApiCall),
    Offscreen(crate::scripting::OffscreenApiCall),
    Debugger(DebuggerApiCall),
    WebNavigation(WebNavigationApiCall),
    Cookies(CookiesApiCall),
    TabGroups(TabGroupsApiCall),
    Windows(WindowsApiCall),
    ExtensionNamespace(ExtensionNamespaceApiCall),
    Commands(CommandsApiCall),
    Test(TestApiCall),
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/event_router.cc — kRegisteredServiceWorkerEvents is the closed set of events that can wake a stopped worker
wire_enum! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
    pub enum WakeableEvent {
        RuntimeStartup => "runtime.onStartup",
        RuntimeInstalled => "runtime.onInstalled",
        RuntimeMessage => "runtime.onMessage",
        RuntimeConnect => "runtime.onConnect",
        StorageChanged => "storage.onChanged",
        AlarmsAlarm => "alarms.onAlarm",
        PermissionsAdded => "permissions.onAdded",
        PermissionsRemoved => "permissions.onRemoved",
        TabsCreated => "tabs.onCreated",
        TabsUpdated => "tabs.onUpdated",
        TabsRemoved => "tabs.onRemoved",
        TabsActivated => "tabs.onActivated",
        TabsReplaced => "tabs.onReplaced",
        TabsAttached => "tabs.onAttached",
        TabsDetached => "tabs.onDetached",
        WindowsFocusChanged => "windows.onFocusChanged",
        WindowsRemoved => "windows.onRemoved",
        ActionClicked => "action.onClicked",
        NotificationsClicked => "notifications.onClicked",
        DebuggerEvent => "debugger.onEvent",
        DebuggerDetach => "debugger.onDetach",
        WebNavigationBeforeNavigate => "webNavigation.onBeforeNavigate",
        WebNavigationCommitted => "webNavigation.onCommitted",
        WebNavigationDomContentLoaded => "webNavigation.onDOMContentLoaded",
        WebNavigationCompleted => "webNavigation.onCompleted",
        WebNavigationErrorOccurred => "webNavigation.onErrorOccurred",
        WebNavigationHistoryStateUpdated => "webNavigation.onHistoryStateUpdated",
        WebNavigationReferenceFragmentUpdated => "webNavigation.onReferenceFragmentUpdated",
        WebNavigationCreatedNavigationTarget => "webNavigation.onCreatedNavigationTarget",
        CookiesChanged => "cookies.onChanged",
        TabGroupsCreated => "tabGroups.onCreated",
        TabGroupsUpdated => "tabGroups.onUpdated",
        TabGroupsMoved => "tabGroups.onMoved",
        TabGroupsRemoved => "tabGroups.onRemoved",
        CommandsOnCommand => "commands.onCommand",
        TestMessage => "test.onMessage",
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/runtime
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum RuntimeApiCall {
    GetPlatformInfo,
    GetManifest,
    GetUrl {
        path: String,
    },
    SetUninstallUrl {
        url: Option<String>,
    },
    OpenOptionsPage,
    Reload,
    SendMessage {
        message: StructuredValue,
    },
    SendResponse {
        request_id: u64,
        response: Option<StructuredValue>,
        handled: bool,
    },
    Connect {
        name: Option<String>,
    },
    PostPortMessage {
        endpoint: u64,
        message: StructuredValue,
    },
    DisconnectPort {
        endpoint: u64,
    },
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/event_router.cc — internal to the context shim, which reports a top-level listener so the profile can wake the worker for it later.
    ListenerRegistered {
        event: WakeableEvent,
        added: bool,
    },
    // https://developer.chrome.com/docs/extensions/reference/api/runtime#event-onStartup — internal to the context shim, which asks for the startup events it missed before it installed listeners.
    TakeStartupEvents,
}

wire_enum! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
    pub enum StorageAreaName preserve_serde_names {
        Local => "local",
        Session => "session",
        Sync => "sync",
        Managed => "managed",
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/storage
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum StorageApiCall {
    Get {
        area: StorageAreaName,
        query: StorageQuery,
    },
    Set {
        area: StorageAreaName,
        items: BTreeMap<String, StructuredValue>,
    },
    Remove {
        area: StorageAreaName,
        keys: Vec<String>,
    },
    Clear {
        area: StorageAreaName,
    },
    GetBytesInUse {
        area: StorageAreaName,
        keys: Option<Vec<String>>,
    },
    GetKeys {
        area: StorageAreaName,
    },
    // https://developer.chrome.com/docs/extensions/reference/api/storage#method-StorageArea-setAccessLevel — the level decides whether a content script may read the area, and only trusted contexts may change it.
    SetAccessLevel {
        area: StorageAreaName,
        access_level: StorageAccessLevel,
    },
}

// https://developer.chrome.com/docs/extensions/reference/api/storage#type-AccessLevel — local, sync and managed default to both kinds of context; session defaults to trusted contexts only.
wire_enum! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub enum StorageAccessLevel {
        TrustedContexts => "TRUSTED_CONTEXTS",
        TrustedAndUntrustedContexts => "TRUSTED_AND_UNTRUSTED_CONTEXTS",
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/storage#method-StorageArea-get
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum StorageQuery {
    All,
    Keys(Vec<String>),
    Defaults(BTreeMap<String, StructuredValue>),
}

// https://developer.chrome.com/docs/extensions/reference/api/i18n
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum I18nApiCall {
    GetMessage {
        name: String,
        substitutions: Vec<String>,
    },
    GetUILanguage,
    GetAcceptLanguages,
    DetectLanguage {
        text: String,
    },
}

// https://developer.chrome.com/docs/extensions/reference/api/alarms
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AlarmCreateInfo {
    pub when: Option<f64>,
    pub delay_in_minutes: Option<f64>,
    pub period_in_minutes: Option<f64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AlarmsApiCall {
    Create { name: String, info: AlarmCreateInfo },
    Get { name: String },
    GetAll,
    Clear { name: String },
    ClearAll,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Alarm {
    pub name: String,
    // https://developer.chrome.com/docs/extensions/reference/api/alarms#type-Alarm — milliseconds since the epoch.
    pub scheduled_time: f64,
    pub period_in_minutes: Option<f64>,
}

// https://developer.chrome.com/docs/extensions/reference/api/permissions
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionsSet {
    pub permissions: Vec<String>,
    pub origins: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PermissionsApiCall {
    Contains {
        requested: PermissionsSet,
    },
    GetAll,
    Request {
        requested: PermissionsSet,
        user_gesture: bool,
    },
    Remove {
        requested: PermissionsSet,
    },
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum DeclarativeNetRequestApiCall {
    UpdateDynamicRules(UpdateRuleOptions),
    GetDynamicRules { rule_ids: Option<Vec<u32>> },
    UpdateSessionRules(UpdateRuleOptions),
    GetSessionRules { rule_ids: Option<Vec<u32>> },
    UpdateEnabledRulesets(UpdateRulesetOptions),
    GetEnabledRulesets,
    UpdateStaticRules(UpdateStaticRulesOptions),
    GetDisabledRuleIds { ruleset_id: String },
    GetAvailableStaticRuleCount,
    IsRegexSupported(RegexOptions),
    TestMatchOutcome(TestMatchRequest),
    SetExtensionActionOptions(ExtensionActionOptions),
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-UpdateRuleOptions
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct UpdateRuleOptions {
    pub remove_rule_ids: Vec<u32>,
    pub add_rules: Vec<StructuredValue>,
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-UpdateRulesetOptions
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateRulesetOptions {
    pub disable_ruleset_ids: Vec<String>,
    pub enable_ruleset_ids: Vec<String>,
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-UpdateStaticRulesOptions
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateStaticRulesOptions {
    pub ruleset_id: String,
    pub disable_rule_ids: Vec<u32>,
    pub enable_rule_ids: Vec<u32>,
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-RegexOptions
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RegexOptions {
    pub regex: String,
    pub is_case_sensitive: bool,
    pub require_capturing: bool,
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-TestMatchRequestDetails
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TestMatchRequest {
    pub url: String,
    pub initiator: Option<String>,
    pub method: Method,
    pub resource_type: ResourceType,
    pub tab_id: Option<i64>,
    pub top_url: Option<String>,
    pub response_headers: Option<BTreeMap<String, Vec<String>>>,
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-ExtensionActionOptions
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExtensionActionOptions {
    pub display_action_count_as_badge_text: Option<bool>,
    pub tab_update: Option<TabActionCountUpdate>,
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-TabActionCountUpdate
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabActionCountUpdate {
    pub tab_id: i64,
    pub increment: i64,
}

// https://developer.chrome.com/docs/extensions/reference/api/debugger#type-Debuggee
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Debuggee {
    pub tab_id: Option<i64>,
    pub extension_id: Option<String>,
    pub target_id: Option<String>,
}

// https://developer.chrome.com/docs/extensions/reference/api/debugger#type-DebuggerSession
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DebuggerSession {
    pub debuggee: Debuggee,
    pub session_id: Option<String>,
}

// https://developer.chrome.com/docs/extensions/reference/api/debugger
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum DebuggerApiCall {
    Attach {
        target: Debuggee,
        required_version: String,
    },
    Detach {
        target: Debuggee,
    },
    SendCommand {
        target: DebuggerSession,
        method: String,
        params: Option<StructuredValue>,
    },
    GetTargets,
}

// https://developer.chrome.com/docs/extensions/reference/api/debugger#type-DetachReason
wire_enum! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub enum DetachReason {
        TargetClosed => "target_closed",
        CanceledByUser => "canceled_by_user",
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/debugger#type-TargetInfoType
wire_enum! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub enum DebuggerTargetType {
        Page => "page",
        BackgroundPage => "background_page",
        Worker => "worker",
        Other => "other",
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/debugger#type-TargetInfo
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DebuggerTargetInfo {
    pub target_type: DebuggerTargetType,
    pub id: String,
    pub tab_id: Option<i64>,
    pub extension_id: Option<String>,
    pub attached: bool,
    pub title: String,
    pub url: String,
    pub favicon_url: Option<String>,
}

impl DebuggerTargetInfo {
    #[must_use]
    pub fn to_structured(&self) -> StructuredValue {
        let mut object = StructuredObject::new();
        object.set("type", self.target_type.name());
        object.set("id", self.id.as_str());
        object.set_optional("tabId", self.tab_id);
        object.set_optional("extensionId", self.extension_id.as_deref());
        object.set("attached", self.attached);
        object.set("title", self.title.as_str());
        object.set("url", self.url.as_str());
        object.set_optional("faviconUrl", self.favicon_url.as_deref());
        object.build()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum DebuggerApiEvent {
    Event {
        target: Debuggee,
        session_id: Option<String>,
        method: String,
        params: Option<StructuredValue>,
    },
    Detach {
        target: Debuggee,
        reason: DetachReason,
    },
    CommandResult {
        request_id: u64,
        result: Option<StructuredValue>,
        error: Option<String>,
    },
}

// https://developer.chrome.com/docs/extensions/reference/api/webNavigation#method-getFrame
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GetFrameDetails {
    pub document_id: Option<String>,
    pub tab_id: Option<i64>,
    pub frame_id: Option<i64>,
}

// https://developer.chrome.com/docs/extensions/reference/api/webNavigation
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum WebNavigationApiCall {
    GetFrame { details: GetFrameDetails },
    GetAllFrames { tab_id: i64 },
}

// https://developer.chrome.com/docs/extensions/reference/api/webNavigation#type-FrameType
wire_enum! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub enum WebNavigationFrameType {
        OutermostFrame => "outermost_frame",
        SubFrame => "sub_frame",
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/webNavigation#type-DocumentLifecycle
wire_enum! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub enum WebNavigationDocumentLifecycle {
        Active => "active",
        Prerender => "prerender",
        Cached => "cached",
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/webNavigation#type-TransitionType
wire_enum! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub enum WebNavigationTransitionType {
        Link => "link",
        Typed => "typed",
        AutoBookmark => "auto_bookmark",
        AutoSubframe => "auto_subframe",
        ManualSubframe => "manual_subframe",
        Generated => "generated",
        StartPage => "start_page",
        FormSubmit => "form_submit",
        Reload => "reload",
        Keyword => "keyword",
        KeywordGenerated => "keyword_generated",
        Other => "other",
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/webNavigation#type-TransitionQualifier
wire_enum! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub enum WebNavigationTransitionQualifier {
        ClientRedirect => "client_redirect",
        ServerRedirect => "server_redirect",
        ForwardBack => "forward_back",
        FromAddressBar => "from_address_bar",
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/webNavigation#type-Details
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WebNavigationFrameDetails {
    pub tab_id: i64,
    pub frame_id: i64,
    pub parent_frame_id: i64,
    pub url: String,
    pub time_stamp: f64,
    pub process_id: i64,
    pub document_id: Option<String>,
    pub parent_document_id: Option<String>,
    pub frame_type: WebNavigationFrameType,
    pub document_lifecycle: WebNavigationDocumentLifecycle,
}

impl WebNavigationFrameDetails {
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        use serde_json::{Value, json};
        let mut object = serde_json::Map::new();
        object.insert("tabId".to_owned(), json!(self.tab_id));
        object.insert("frameId".to_owned(), json!(self.frame_id));
        object.insert("parentFrameId".to_owned(), json!(self.parent_frame_id));
        object.insert("url".to_owned(), json!(self.url));
        object.insert("timeStamp".to_owned(), json!(self.time_stamp));
        object.insert("processId".to_owned(), json!(self.process_id));
        if let Some(document_id) = &self.document_id {
            object.insert("documentId".to_owned(), json!(document_id));
        }
        if let Some(parent) = &self.parent_document_id {
            object.insert("parentDocumentId".to_owned(), json!(parent));
        }
        object.insert("frameType".to_owned(), json!(self.frame_type.name()));
        object.insert(
            "documentLifecycle".to_owned(),
            json!(self.document_lifecycle.name()),
        );
        Value::Object(object)
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/webNavigation#type-Details
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WebNavigationFrameInfo {
    pub tab_id: i64,
    pub frame_id: i64,
    pub parent_frame_id: i64,
    pub url: String,
    pub process_id: i64,
    pub document_id: String,
    pub parent_document_id: Option<String>,
    pub frame_type: WebNavigationFrameType,
    pub document_lifecycle: WebNavigationDocumentLifecycle,
    pub error_occurred: bool,
}

impl WebNavigationFrameInfo {
    #[must_use]
    pub fn to_structured(&self) -> StructuredValue {
        let mut object = StructuredObject::new();
        object.set("tabId", self.tab_id);
        object.set("frameId", self.frame_id);
        object.set("parentFrameId", self.parent_frame_id);
        object.set("url", self.url.as_str());
        object.set("processId", self.process_id);
        object.set("documentId", self.document_id.as_str());
        object.set_optional("parentDocumentId", self.parent_document_id.as_deref());
        object.set("frameType", self.frame_type.name());
        object.set("documentLifecycle", self.document_lifecycle.name());
        object.set("errorOccurred", self.error_occurred);
        object.build()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum WebNavigationApiEvent {
    BeforeNavigate {
        frame: WebNavigationFrameDetails,
    },
    Committed {
        frame: WebNavigationFrameDetails,
        transition_type: WebNavigationTransitionType,
        transition_qualifiers: Vec<WebNavigationTransitionQualifier>,
    },
    DomContentLoaded {
        frame: WebNavigationFrameDetails,
    },
    Completed {
        frame: WebNavigationFrameDetails,
    },
    ErrorOccurred {
        frame: WebNavigationFrameDetails,
        error: String,
    },
    HistoryStateUpdated {
        frame: WebNavigationFrameDetails,
        transition_type: WebNavigationTransitionType,
        transition_qualifiers: Vec<WebNavigationTransitionQualifier>,
    },
    ReferenceFragmentUpdated {
        frame: WebNavigationFrameDetails,
        transition_type: WebNavigationTransitionType,
        transition_qualifiers: Vec<WebNavigationTransitionQualifier>,
    },
    CreatedNavigationTarget {
        source_tab_id: i64,
        source_process_id: i64,
        source_frame_id: i64,
        tab_id: i64,
        url: String,
        time_stamp: f64,
    },
}

// https://developer.chrome.com/docs/extensions/reference/api/cookies#type-CookieStore
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CookieStore {
    pub id: String,
    pub tab_ids: Vec<i64>,
}

impl CookieStore {
    #[must_use]
    pub fn to_structured(&self) -> StructuredValue {
        let mut object = StructuredObject::new();
        object.set("id", self.id.as_str());
        object.set(
            "tabIds",
            StructuredValue::Array(
                self.tab_ids
                    .iter()
                    .map(|id| StructuredValue::from(*id))
                    .collect(),
            ),
        );
        object.build()
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/cookies#type-CookiePartitionKey
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CookiePartitionKey {
    pub top_level_site: Option<String>,
    pub has_cross_site_ancestor: Option<bool>,
}

impl CookiePartitionKey {
    #[must_use]
    pub fn to_structured(&self) -> StructuredValue {
        let mut object = StructuredObject::new();
        object.set_optional("topLevelSite", self.top_level_site.as_deref());
        object.set_optional("hasCrossSiteAncestor", self.has_cross_site_ancestor);
        object.build()
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/cookies#type-SameSiteStatus
wire_enum! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub enum CookieSameSite {
        NoRestriction => "no_restriction",
        Lax => "lax",
        Strict => "strict",
        Unspecified => "unspecified",
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/cookies#type-Cookie
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool mirrors an independent Cookie attribute in the Chrome wire shape"
)]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    pub host_only: bool,
    pub path: String,
    pub secure: bool,
    pub http_only: bool,
    pub same_site: CookieSameSite,
    pub session: bool,
    pub expiration_date: Option<f64>,
    pub store_id: String,
    pub partition_key: Option<CookiePartitionKey>,
}

impl Cookie {
    // https://developer.chrome.com/docs/extensions/reference/api/cookies#type-Cookie
    #[must_use]
    pub fn to_structured(&self) -> StructuredValue {
        let mut object = StructuredObject::new();
        object.set("name", self.name.as_str());
        object.set("value", self.value.as_str());
        object.set("domain", self.domain.as_str());
        object.set("hostOnly", self.host_only);
        object.set("path", self.path.as_str());
        object.set("secure", self.secure);
        object.set("httpOnly", self.http_only);
        object.set("sameSite", self.same_site.name());
        object.set("session", self.session);
        if let Some(expiration) = self.expiration_date {
            object.set_number("expirationDate", expiration);
        }
        object.set("storeId", self.store_id.as_str());
        object.set_optional(
            "partitionKey",
            self.partition_key
                .as_ref()
                .map(CookiePartitionKey::to_structured),
        );
        object.build()
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/cookies#type-CookieDetails
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CookieGetDetails {
    pub url: String,
    pub name: String,
    pub store_id: Option<String>,
    pub partition_key: Option<CookiePartitionKey>,
}

// https://developer.chrome.com/docs/extensions/reference/api/cookies#type-GetAllCookieDetails
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CookieGetAllDetails {
    pub url: Option<String>,
    pub name: Option<String>,
    pub domain: Option<String>,
    pub path: Option<String>,
    pub secure: Option<bool>,
    pub session: Option<bool>,
    pub store_id: Option<String>,
    pub partition_key: Option<CookiePartitionKey>,
}

// https://developer.chrome.com/docs/extensions/reference/api/cookies#type-SetDetails
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CookieSetDetails {
    pub url: String,
    pub name: String,
    pub value: String,
    pub domain: Option<String>,
    pub path: Option<String>,
    pub secure: Option<bool>,
    pub http_only: Option<bool>,
    pub same_site: Option<CookieSameSite>,
    pub expiration_date: Option<f64>,
    pub store_id: Option<String>,
    pub partition_key: Option<CookiePartitionKey>,
}

// https://developer.chrome.com/docs/extensions/reference/api/cookies#type-DeleteDetails
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CookieRemoveDetails {
    pub url: String,
    pub name: String,
    pub store_id: Option<String>,
    pub partition_key: Option<CookiePartitionKey>,
}

// https://developer.chrome.com/docs/extensions/reference/api/cookies#type-CookieStore
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CookiesApiCall {
    Get(CookieGetDetails),
    GetAll(CookieGetAllDetails),
    Set(CookieSetDetails),
    Remove(CookieRemoveDetails),
    GetAllCookieStores,
}

// https://developer.chrome.com/docs/extensions/reference/api/cookies#type-CookieChangeCause
wire_enum! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub enum CookieChangeCause {
        Explicit => "explicit",
        Overwrite => "overwrite",
        Expired => "expired",
        Evicted => "evicted",
        ExpiredOverwrite => "expired_overwrite",
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/cookies#type-CookieRemoved
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CookieRemoved {
    pub name: String,
    pub url: String,
    pub store_id: String,
    pub partition_key: Option<CookiePartitionKey>,
}

impl CookieRemoved {
    #[must_use]
    pub fn to_structured(&self) -> StructuredValue {
        let mut object = StructuredObject::new();
        object.set("name", self.name.as_str());
        object.set("url", self.url.as_str());
        object.set("storeId", self.store_id.as_str());
        object.set_optional(
            "partitionKey",
            self.partition_key
                .as_ref()
                .map(CookiePartitionKey::to_structured),
        );
        object.build()
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CookiesApiEvent {
    Changed {
        removed: bool,
        cookie: Cookie,
        cause: CookieChangeCause,
    },
}

// https://developer.chrome.com/docs/extensions/reference/api/tabGroups#type-Color
wire_enum! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub enum TabGroupColor {
        Grey => "grey",
        Blue => "blue",
        Red => "red",
        Yellow => "yellow",
        Green => "green",
        Pink => "pink",
        Purple => "purple",
        Cyan => "cyan",
        Orange => "orange",
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/tabGroups#type-TabGroup
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabGroup {
    pub id: i64,
    pub collapsed: bool,
    pub color: TabGroupColor,
    pub title: Option<String>,
    pub window_id: i64,
    pub shared: bool,
}

impl TabGroup {
    #[must_use]
    pub fn to_structured(&self) -> StructuredValue {
        let mut object = StructuredObject::new();
        object.set("id", self.id);
        object.set("collapsed", self.collapsed);
        object.set("color", self.color.name());
        object.set_optional("title", self.title.as_deref());
        object.set("windowId", self.window_id);
        object.set("shared", self.shared);
        object.build()
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/tabGroups#method-query
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabGroupQuery {
    pub collapsed: Option<bool>,
    pub color: Option<TabGroupColor>,
    pub title: Option<String>,
    pub shared: Option<bool>,
    pub window_id: Option<i64>,
}

// https://developer.chrome.com/docs/extensions/reference/api/tabGroups#method-update
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabGroupUpdate {
    pub collapsed: Option<bool>,
    pub color: Option<TabGroupColor>,
    pub title: Option<String>,
}

// https://developer.chrome.com/docs/extensions/reference/api/tabGroups#method-move
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabGroupMove {
    pub window_id: Option<i64>,
    pub index: i64,
}

// https://developer.chrome.com/docs/extensions/reference/api/tabGroups
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TabGroupsApiCall {
    Get {
        group_id: i64,
    },
    Query {
        query: TabGroupQuery,
    },
    Update {
        group_id: i64,
        update: TabGroupUpdate,
    },
    Move {
        group_id: i64,
        mov: TabGroupMove,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TabGroupsApiEvent {
    Created { group: TabGroup },
    Updated { group: TabGroup },
    Moved { group: TabGroup },
    Removed { group: TabGroup },
}

// https://developer.chrome.com/docs/extensions/reference/api/test
// https://developer.chrome.com/docs/extensions/reference/api/tabs#type-TabStatus
wire_enum! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    pub enum TabStatus {
        Unloaded => "unloaded",
        Loading => "loading",
        Complete => "complete",
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs#type-Tab — the browser fills the sensitive fields only for an extension that may see them.
#[expect(
    clippy::struct_excessive_bools,
    reason = "the Tab type mirrors the Chrome wire shape, whose state flags are independent booleans"
)]
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tab {
    pub id: i64,
    pub index: i64,
    pub window_id: i64,
    pub opener_tab_id: Option<i64>,
    pub active: bool,
    pub highlighted: bool,
    pub pinned: bool,
    pub audible: bool,
    pub muted: bool,
    pub frozen: bool,
    pub discarded: bool,
    pub auto_discardable: bool,
    pub group_id: i64,
    pub status: TabStatus,
    pub incognito: bool,
    pub url: Option<String>,
    pub pending_url: Option<String>,
    pub title: Option<String>,
    pub favicon_url: Option<String>,
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs#type-Tab — a tab id and an index are far below the 2^53 a JavaScript number represents exactly.
#[expect(
    clippy::cast_precision_loss,
    reason = "a tab id and index are far below the 2^53 a JavaScript number represents exactly"
)]
fn tab_number(value: i64) -> StructuredValue {
    StructuredValue::Number(value as f64)
}

impl Tab {
    // https://developer.chrome.com/docs/extensions/reference/api/tabs#type-Tab
    #[must_use]
    pub fn to_structured(&self) -> StructuredValue {
        let mut object = StructuredObject::new();
        object.set("id", tab_number(self.id));
        object.set("index", tab_number(self.index));
        object.set("windowId", tab_number(self.window_id));
        object.set_optional("openerTabId", self.opener_tab_id.map(tab_number));
        object.set("active", self.active);
        object.set("selected", self.active);
        object.set("highlighted", self.highlighted);
        object.set("pinned", self.pinned);
        object.set("audible", self.audible);
        object.set("frozen", self.frozen);
        object.set("discarded", self.discarded);
        object.set("autoDiscardable", self.auto_discardable);
        object.set("groupId", tab_number(self.group_id));
        object.set("status", self.status.name());
        object.set("incognito", self.incognito);
        object.set_optional("url", self.url.as_deref());
        object.set_optional("pendingUrl", self.pending_url.as_deref());
        object.set_optional("title", self.title.as_deref());
        object.set_optional("favIconUrl", self.favicon_url.as_deref());
        object.build()
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs#type-onUpdated — changeInfo names only the properties that changed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TabChangeInfo {
    pub status: Option<TabStatus>,
    pub url: Option<String>,
    pub title: Option<String>,
    pub favicon_url: Option<String>,
    pub pinned: Option<bool>,
    pub audible: Option<bool>,
    pub muted: Option<bool>,
    pub discarded: Option<bool>,
    pub auto_discardable: Option<bool>,
    pub group_id: Option<i64>,
}

impl TabChangeInfo {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.status.is_none()
            && self.url.is_none()
            && self.title.is_none()
            && self.favicon_url.is_none()
            && self.pinned.is_none()
            && self.audible.is_none()
            && self.muted.is_none()
            && self.discarded.is_none()
            && self.auto_discardable.is_none()
            && self.group_id.is_none()
    }

    #[must_use]
    pub fn to_structured(&self) -> StructuredValue {
        let mut object = StructuredObject::new();
        object.set_optional("status", self.status.map(TabStatus::name));
        object.set_optional("url", self.url.as_deref());
        object.set_optional("title", self.title.as_deref());
        object.set_optional("favIconUrl", self.favicon_url.as_deref());
        object.set_optional("pinned", self.pinned);
        object.set_optional("audible", self.audible);
        object.set_optional("muted", self.muted);
        object.set_optional("discarded", self.discarded);
        object.set_optional("autoDiscardable", self.auto_discardable);
        object.set_optional("groupId", self.group_id.map(tab_number));
        object.build()
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs#method-query
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TabQuery {
    pub active: Option<bool>,
    pub pinned: Option<bool>,
    pub audible: Option<bool>,
    pub muted: Option<bool>,
    pub highlighted: Option<bool>,
    pub frozen: Option<bool>,
    pub discarded: Option<bool>,
    pub auto_discardable: Option<bool>,
    pub current_window: Option<bool>,
    pub last_focused_window: Option<bool>,
    pub status: Option<TabStatus>,
    pub title: Option<String>,
    pub url: Vec<String>,
    pub group_id: Option<i64>,
    pub split_view_id: Option<i64>,
    pub window_id: Option<i64>,
    pub window_type: Option<String>,
    pub index: Option<i64>,
}

// https://developer.chrome.com/docs/extensions/reference/api/action#type-ColorArray — the renderer sends either an RGBA tuple or the CSS text the extension passed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ActionColor {
    Rgba([u8; 4]),
    Css(String),
}

// https://developer.chrome.com/docs/extensions/reference/api/action#method-setIcon
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ActionIconPath {
    Single(String),
    Sized(BTreeMap<String, String>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActionIcon {
    pub path: Option<ActionIconPath>,
    pub image_data: Option<StructuredValue>,
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs#method-create
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TabCreateProperties {
    pub window_id: Option<i64>,
    pub index: Option<i64>,
    pub url: Option<String>,
    pub active: Option<bool>,
    pub pinned: Option<bool>,
    pub opener_tab_id: Option<i64>,
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs#method-update
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TabUpdateProperties {
    pub url: Option<String>,
    pub active: Option<bool>,
    pub highlighted: Option<bool>,
    pub pinned: Option<bool>,
    pub muted: Option<bool>,
    pub opener_tab_id: Option<i64>,
    pub auto_discardable: Option<bool>,
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs#method-sendMessage
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabMessageOptions {
    pub frame_id: Option<u64>,
    pub document_id: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageFormat {
    Png,
    Jpeg,
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum TabsApiCall {
    Get {
        tab_id: i64,
    },
    GetCurrent,
    Query {
        query: TabQuery,
    },
    Create {
        properties: TabCreateProperties,
    },
    Update {
        tab_id: Option<i64>,
        properties: TabUpdateProperties,
    },
    Remove {
        tab_ids: Vec<i64>,
    },
    Reload {
        tab_id: Option<i64>,
        bypass_cache: bool,
    },
    SendMessage {
        tab_id: i64,
        message: StructuredValue,
        options: TabMessageOptions,
    },
    Connect {
        tab_id: i64,
        name: Option<String>,
        frame_id: Option<u64>,
        document_id: Option<String>,
    },
    CaptureVisibleTab {
        window_id: Option<i64>,
        format: ImageFormat,
        quality: Option<u8>,
    },
    GetZoom {
        tab_id: Option<i64>,
    },
    Group {
        options: TabGroupOptions,
    },
    Ungroup {
        tab_ids: Vec<i64>,
    },
    Move {
        tab_ids: Vec<i64>,
        properties: TabMoveProperties,
    },
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs#method-group
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TabGroupOptions {
    pub tab_ids: Vec<i64>,
    pub group_id: Option<i64>,
    pub create_properties: Option<TabGroupCreateProperties>,
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs#method-group
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabGroupCreateProperties {
    pub window_id: Option<i64>,
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs#method-move
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabMoveProperties {
    pub window_id: Option<i64>,
    pub index: i64,
}

// https://developer.chrome.com/docs/extensions/reference/api/action
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ActionApiCall {
    SetBadgeText {
        tab_id: Option<i64>,
        text: Option<String>,
    },
    GetBadgeText {
        tab_id: Option<i64>,
    },
    SetBadgeBackgroundColor {
        tab_id: Option<i64>,
        color: ActionColor,
    },
    GetBadgeBackgroundColor {
        tab_id: Option<i64>,
    },
    SetBadgeTextColor {
        tab_id: Option<i64>,
        color: ActionColor,
    },
    GetBadgeTextColor {
        tab_id: Option<i64>,
    },
    SetIcon {
        tab_id: Option<i64>,
        icon: ActionIcon,
    },
    SetTitle {
        tab_id: Option<i64>,
        title: String,
    },
    GetTitle {
        tab_id: Option<i64>,
    },
    SetPopup {
        tab_id: Option<i64>,
        popup: String,
    },
    GetPopup {
        tab_id: Option<i64>,
    },
    Enable {
        tab_id: Option<i64>,
    },
    Disable {
        tab_id: Option<i64>,
    },
    IsEnabled {
        tab_id: Option<i64>,
    },
    GetUserSettings,
    OpenPopup {
        window_id: Option<i64>,
    },
}

// https://developer.chrome.com/docs/extensions/reference/api/notifications#method-create
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum NotificationsApiCall {
    Create {
        notification_id: Option<String>,
        options: NotificationOptions,
    },
    Clear {
        notification_id: String,
    },
    GetPermissionLevel,
}

// https://developer.chrome.com/docs/extensions/reference/api/notifications#type-TemplateType
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NotificationType {
    Basic,
    Image,
    List,
    Progress,
}

// https://developer.chrome.com/docs/extensions/reference/api/notifications#type-NotificationOptions
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationOptions {
    #[serde(rename = "type")]
    pub template: NotificationType,
    pub icon_url: String,
    pub title: String,
    pub message: String,
    pub context_message: Option<String>,
    pub priority: Option<i32>,
    pub require_interaction: Option<bool>,
    pub silent: Option<bool>,
    pub is_clickable: Option<bool>,
    pub event_time: Option<f64>,
}

// https://developer.chrome.com/docs/extensions/reference/api/windows#type-WindowType
wire_enum! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
    pub enum WindowType {
        Normal => "normal",
        Popup => "popup",
        Panel => "panel",
        App => "app",
        Devtools => "devtools",
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/windows#type-WindowState
wire_enum! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "lowercase")]
    pub enum WindowState preserve_serde_names {
        Normal => "normal",
        Minimized => "minimized",
        Maximized => "maximized",
        Fullscreen => "fullscreen",
        LockedFullscreen => "locked-fullscreen",
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/windows#type-Window — a window is a top-level tab group; the embedder has no on-screen frame, so the geometry properties are absent.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Window {
    pub id: i64,
    pub focused: bool,
    pub incognito: bool,
    pub kind: WindowType,
    pub state: WindowState,
    pub always_on_top: bool,
    pub tabs: Option<Vec<Tab>>,
}

impl Window {
    // https://developer.chrome.com/docs/extensions/reference/api/windows#type-Window
    #[must_use]
    pub fn to_structured(&self) -> StructuredValue {
        let mut object = StructuredObject::new();
        object.set("id", tab_number(self.id));
        object.set("focused", self.focused);
        object.set("incognito", self.incognito);
        object.set("type", self.kind.name());
        object.set("state", self.state.name());
        object.set("alwaysOnTop", self.always_on_top);
        object.set_optional(
            "tabs",
            self.tabs
                .as_ref()
                .map(|tabs| StructuredValue::Array(tabs.iter().map(Tab::to_structured).collect())),
        );
        object.build()
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/windows#method-create
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WindowCreateData {
    pub tab_id: Option<i64>,
    pub kind: Option<WindowType>,
    pub url: Vec<String>,
    pub focused: Option<bool>,
    pub incognito: Option<bool>,
    pub left: Option<i64>,
    pub top: Option<i64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub state: Option<WindowState>,
    pub set_self_as_opener: Option<bool>,
}

// https://developer.chrome.com/docs/extensions/reference/api/windows#method-update
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct WindowUpdateInfo {
    pub focused: Option<bool>,
    pub draw_attention: Option<bool>,
    pub state: Option<WindowState>,
    pub left: Option<i64>,
    pub top: Option<i64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
}

// https://developer.chrome.com/docs/extensions/reference/api/windows
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum WindowsApiCall {
    Get {
        window_id: i64,
        populate: bool,
    },
    GetCurrent {
        populate: bool,
    },
    GetLastFocused {
        populate: bool,
    },
    GetAll {
        populate: bool,
        window_types: Vec<WindowType>,
    },
    Create(WindowCreateData),
    Update {
        window_id: i64,
        info: WindowUpdateInfo,
    },
    Remove {
        window_id: i64,
    },
}

// https://developer.chrome.com/docs/extensions/reference/api/commands#type-Command — shortcut is the active key binding, and an embedder without extension keyboard shortcuts leaves it empty.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommandInfo {
    pub name: String,
    pub description: String,
    pub shortcut: String,
    pub global: bool,
}

impl CommandInfo {
    #[must_use]
    pub fn to_structured(&self) -> StructuredValue {
        let mut object = StructuredObject::new();
        object.set("name", self.name.as_str());
        object.set("description", self.description.as_str());
        object.set("shortcut", self.shortcut.as_str());
        object.set("global", self.global);
        object.build()
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/commands
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CommandsApiCall {
    GetAll,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum TestApiCall {
    IsEnabled,
    GetConfig,
    NotifyPass {
        message: Option<String>,
    },
    NotifyFail {
        message: String,
    },
    SendMessage {
        message: String,
    },
    Log {
        message: String,
    },
    SendScriptResult {
        result: StructuredValue,
    },
    NotifyTestStarted {
        test_name: String,
    },
    NotifyTestFinished {
        test_name: String,
        passed: bool,
        remaining_tests: u64,
        assertion_description: String,
        message: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ExtensionApiReply {
    Value(StructuredValue),
    Pending(u64),
    Error { message: String },
}

// https://developer.chrome.com/docs/extensions/reference/api/runtime#event-onInstalled
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum InstallReason {
    Install,
    Update,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InstalledDetails {
    pub reason: InstallReason,
    pub previous_version: Option<String>,
}

// https://developer.chrome.com/docs/extensions/reference/api/runtime#type-MessageSender
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MessageSender {
    pub id: ExtensionId,
    pub url: Option<String>,
    pub origin: Option<String>,
    pub tab: Option<Tab>,
    pub frame_id: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum RuntimeApiEvent {
    Startup,
    Installed {
        details: InstalledDetails,
    },
    Message {
        request_id: u64,
        message: StructuredValue,
        sender: MessageSender,
    },
    MessageResponse {
        request_id: u64,
        response: Option<StructuredValue>,
        error: Option<String>,
    },
    // https://developer.chrome.com/docs/extensions/reference/api — an API call the browser settles after an asynchronous browser operation resolves the caller with its typed result.
    ApiResponse {
        request_id: u64,
        response: Option<StructuredValue>,
        error: Option<String>,
    },
    PortConnect {
        endpoint: u64,
        name: Option<String>,
        sender: MessageSender,
    },
    PortMessage {
        endpoint: u64,
        message: StructuredValue,
    },
    PortDisconnect {
        endpoint: u64,
        error: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct StorageValueChange {
    pub old_value: Option<StructuredValue>,
    pub new_value: Option<StructuredValue>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum StorageApiEvent {
    Changed {
        area: StorageAreaName,
        changes: BTreeMap<String, StorageValueChange>,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AlarmsApiEvent {
    Alarm { alarm: Alarm },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PermissionsApiEvent {
    Added { permissions: PermissionsSet },
    Removed { permissions: PermissionsSet },
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs#events
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum TabsApiEvent {
    Created {
        tab: Tab,
    },
    Updated {
        tab_id: i64,
        change: TabChangeInfo,
        tab: Tab,
    },
    Removed {
        tab_id: i64,
        window_id: i64,
        is_window_closing: bool,
    },
    Activated {
        tab_id: i64,
        window_id: i64,
    },
    Replaced {
        added_tab_id: i64,
        removed_tab_id: i64,
    },
    Attached {
        tab_id: i64,
        new_window_id: i64,
        new_position: i64,
    },
    Detached {
        tab_id: i64,
        old_window_id: i64,
        old_position: i64,
    },
}

// https://developer.chrome.com/docs/extensions/reference/api/windows#event-onFocusChanged
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WindowsApiEvent {
    FocusChanged { window_id: i64 },
    Removed { window_id: i64 },
}

// https://developer.chrome.com/docs/extensions/reference/api/extension
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExtensionNamespaceApiCall {
    IsAllowedFileSchemeAccess,
    IsAllowedIncognitoAccess,
}

// https://developer.chrome.com/docs/extensions/reference/api/action#event-onClicked
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ActionApiEvent {
    Clicked { tab: Tab },
}

// https://developer.chrome.com/docs/extensions/reference/api/notifications#event-onClicked
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotificationsApiEvent {
    Clicked { notification_id: String },
}

// https://developer.chrome.com/docs/extensions/reference/api/commands#event-onCommand — the listener receives the command name and the tab that was active when the shortcut fired.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum CommandsApiEvent {
    Command { command: String, tab: Option<Tab> },
}

// https://developer.chrome.com/docs/extensions/reference/api/test
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum TestApiEvent {
    Message {
        data: String,
        last_message: bool,
    },
    MessageResponse {
        request_id: u64,
        response: Option<StructuredValue>,
        error: Option<String>,
    },
    TestStarted {
        test_name: String,
    },
    TestFinished {
        test_name: String,
        passed: bool,
        remaining_tests: u64,
        assertion_description: String,
        message: Option<String>,
    },
}

// https://developer.chrome.com/docs/extensions/reference/api/scripting — an execution that needs another renderer cannot answer the caller synchronously, so the browser answers the promise with an event that names the pending call.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ApiResultEvent {
    pub request_id: u64,
    pub value: Option<StructuredValue>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ExtensionApiEvent {
    Runtime(RuntimeApiEvent),
    Storage(StorageApiEvent),
    Alarms(AlarmsApiEvent),
    Permissions(PermissionsApiEvent),
    Tabs(TabsApiEvent),
    Action(ActionApiEvent),
    Notifications(NotificationsApiEvent),
    Scripting(ApiResultEvent),
    Debugger(DebuggerApiEvent),
    WebNavigation(WebNavigationApiEvent),
    Cookies(CookiesApiEvent),
    TabGroups(TabGroupsApiEvent),
    Windows(WindowsApiEvent),
    Commands(CommandsApiEvent),
    Test(TestApiEvent),
}

// https://developer.chrome.com/docs/extensions/develop/concepts/messaging — a message and a storage item are JSON, so the enum crosses the wire typed and becomes a JSON value only at the JavaScript boundary.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum StructuredValue {
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Array(Vec<StructuredValue>),
    Object(BTreeMap<String, StructuredValue>),
}

impl StructuredValue {
    #[must_use]
    pub fn from_json(value: &serde_json::Value) -> Self {
        match value {
            serde_json::Value::Null => Self::Null,
            serde_json::Value::Bool(value) => Self::Bool(*value),
            serde_json::Value::Number(value) => Self::Number(value.as_f64().unwrap_or(f64::NAN)),
            serde_json::Value::String(value) => Self::String(value.clone()),
            serde_json::Value::Array(values) => {
                Self::Array(values.iter().map(Self::from_json).collect())
            }
            serde_json::Value::Object(values) => Self::Object(
                values
                    .iter()
                    .map(|(key, value)| (key.clone(), Self::from_json(value)))
                    .collect(),
            ),
        }
    }

    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        match self {
            Self::Null => serde_json::Value::Null,
            Self::Bool(value) => serde_json::Value::Bool(*value),
            // https://tc39.es/ecma262/#sec-numeric-types-number-tostring — an integral Number serializes without a fractional part, so a round trip through JSON keeps a CDP integer param an integer.
            Self::Number(value) => {
                json_number(*value).map_or(serde_json::Value::Null, serde_json::Value::Number)
            }
            Self::String(value) => serde_json::Value::String(value.clone()),
            Self::Array(values) => {
                serde_json::Value::Array(values.iter().map(Self::to_json).collect())
            }
            Self::Object(values) => serde_json::Value::Object(
                values
                    .iter()
                    .map(|(key, value)| (key.clone(), value.to_json()))
                    .collect(),
            ),
        }
    }

    #[must_use]
    pub fn as_object(&self) -> Option<&BTreeMap<String, StructuredValue>> {
        match self {
            Self::Object(values) => Some(values),
            Self::Null | Self::Bool(_) | Self::Number(_) | Self::String(_) | Self::Array(_) => None,
        }
    }
}

#[derive(Default)]
pub(crate) struct StructuredObject {
    fields: BTreeMap<String, StructuredValue>,
}

impl StructuredObject {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn set(&mut self, key: &str, value: impl Into<StructuredValue>) {
        self.fields.insert(key.to_owned(), value.into());
    }

    pub(crate) fn set_optional<T: Into<StructuredValue>>(&mut self, key: &str, value: Option<T>) {
        if let Some(value) = value {
            self.set(key, value);
        }
    }

    pub(crate) fn set_number(&mut self, key: &str, value: f64) {
        self.fields
            .insert(key.to_owned(), StructuredValue::Number(value));
    }

    pub(crate) fn build(self) -> StructuredValue {
        StructuredValue::Object(self.fields)
    }
}

// https://tc39.es/ecma262/#sec-numeric-types-number-tostring — an integral Number serializes without a fractional part. Only safe integers take the integer path; larger doubles are already exact.
fn json_number(value: f64) -> Option<serde_json::Number> {
    const MAX_SAFE_INTEGER: f64 = 9_007_199_254_740_991.0;
    if value.is_finite() && value.fract() == 0.0 && value.abs() <= MAX_SAFE_INTEGER {
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the bound keeps the value inside the exactly representable integer range"
        )]
        let integer = value as i64;
        return Some(serde_json::Number::from(integer));
    }
    serde_json::Number::from_f64(value)
}

impl From<bool> for StructuredValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<u64> for StructuredValue {
    fn from(value: u64) -> Self {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a JavaScript number is an IEEE-754 double, so a typed wire number converts at that precision"
        )]
        Self::Number(value as f64)
    }
}

impl From<usize> for StructuredValue {
    fn from(value: usize) -> Self {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a JavaScript number is an IEEE-754 double, so a typed wire number converts at that precision"
        )]
        Self::Number(value as f64)
    }
}

impl From<i64> for StructuredValue {
    fn from(value: i64) -> Self {
        #[expect(
            clippy::cast_precision_loss,
            reason = "a JavaScript number is an IEEE-754 double, so a typed wire number converts at that precision"
        )]
        Self::Number(value as f64)
    }
}

impl From<String> for StructuredValue {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<&str> for StructuredValue {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

impl From<Vec<String>> for StructuredValue {
    fn from(value: Vec<String>) -> Self {
        Self::Array(value.into_iter().map(Self::String).collect())
    }
}

impl From<Option<StructuredValue>> for StructuredValue {
    fn from(value: Option<StructuredValue>) -> Self {
        value.unwrap_or(Self::Null)
    }
}

impl Alarm {
    // https://developer.chrome.com/docs/extensions/reference/api/alarms#type-Alarm
    #[must_use]
    pub fn to_structured(&self) -> StructuredValue {
        let mut object = StructuredObject::new();
        object.set("name", self.name.as_str());
        object.set_number("scheduledTime", self.scheduled_time);
        if let Some(period) = self.period_in_minutes {
            object.set_number("periodInMinutes", period);
        }
        object.build()
    }
}

impl PermissionsSet {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.permissions.is_empty() && self.origins.is_empty()
    }

    #[must_use]
    pub fn to_structured(&self) -> StructuredValue {
        let mut object = StructuredObject::new();
        object.set("permissions", self.permissions.clone());
        object.set("origins", self.origins.clone());
        object.build()
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/runtime#events
fn runtime_event_json(event: &RuntimeApiEvent) -> serde_json::Value {
    use serde_json::{Value, json};
    match event {
        RuntimeApiEvent::Startup => json!({"event": "runtime.startup"}),
        RuntimeApiEvent::Installed { details } => json!({
            "event": "runtime.installed",
            "details": {
                "reason": match details.reason {
                    InstallReason::Install => "install",
                    InstallReason::Update => "update",
                },
                "previousVersion": details.previous_version,
            }
        }),
        RuntimeApiEvent::Message {
            request_id,
            message,
            sender,
        } => json!({
            "event": "runtime.message",
            "requestId": request_id,
            "message": message.to_json(),
            "sender": sender.to_structured().to_json(),
        }),
        RuntimeApiEvent::MessageResponse {
            request_id,
            response,
            error,
        } => json!({
            "event": "runtime.messageResponse",
            "requestId": request_id,
            "response": response.as_ref().map_or(Value::Null, StructuredValue::to_json),
            "error": error,
        }),
        RuntimeApiEvent::ApiResponse {
            request_id,
            response,
            error,
        } => json!({
            "event": "runtime.apiResponse",
            "requestId": request_id,
            "response": response.as_ref().map_or(Value::Null, StructuredValue::to_json),
            "error": error,
        }),
        RuntimeApiEvent::PortConnect {
            endpoint,
            name,
            sender,
        } => json!({
            "event": "runtime.portConnect",
            "endpoint": endpoint,
            "name": name,
            "sender": sender.to_structured().to_json(),
        }),
        RuntimeApiEvent::PortMessage { endpoint, message } => json!({
            "event": "runtime.portMessage",
            "endpoint": endpoint,
            "message": message.to_json(),
        }),
        RuntimeApiEvent::PortDisconnect { endpoint, error } => json!({
            "event": "runtime.portDisconnect",
            "endpoint": endpoint,
            "error": error,
        }),
    }
}

impl ExtensionApiEvent {
    // https://developer.chrome.com/docs/extensions/reference/api — a listener receives the event object Chrome documents, built once here so the renderer and the browser agree.
    #[must_use]
    pub fn to_json(&self) -> serde_json::Value {
        use serde_json::{Value, json};
        match self {
            Self::Runtime(event) => runtime_event_json(event),
            Self::Storage(StorageApiEvent::Changed { area, changes }) => {
                let changes: serde_json::Map<String, Value> = changes
                    .iter()
                    .map(|(key, change)| {
                        let mut entry = serde_json::Map::new();
                        if let Some(old_value) = &change.old_value {
                            entry.insert("oldValue".to_owned(), old_value.to_json());
                        }
                        if let Some(new_value) = &change.new_value {
                            entry.insert("newValue".to_owned(), new_value.to_json());
                        }
                        (key.clone(), Value::Object(entry))
                    })
                    .collect();
                json!({"event": "storage.changed", "area": area.name(), "changes": changes})
            }
            Self::Alarms(AlarmsApiEvent::Alarm { alarm }) => {
                json!({"event": "alarms.alarm", "alarm": alarm.to_structured().to_json()})
            }
            Self::Permissions(PermissionsApiEvent::Added { permissions }) => {
                json!({"event": "permissions.added", "permissions": permissions.to_structured().to_json()})
            }
            Self::Permissions(PermissionsApiEvent::Removed { permissions }) => {
                json!({"event": "permissions.removed", "permissions": permissions.to_structured().to_json()})
            }
            Self::Tabs(event) => tabs_event_json(event),
            Self::Action(ActionApiEvent::Clicked { tab }) => {
                json!({"event": "action.clicked", "tab": tab.to_structured().to_json()})
            }
            Self::Notifications(NotificationsApiEvent::Clicked { notification_id }) => {
                json!({"event": "notifications.clicked", "notificationId": notification_id})
            }
            Self::Scripting(ApiResultEvent {
                request_id,
                value,
                error,
            }) => json!({
                "event": "api.result",
                "requestId": request_id,
                "value": value.as_ref().map_or(Value::Null, StructuredValue::to_json),
                "error": error,
            }),
            Self::Debugger(event) => debugger_event_json(event),
            Self::WebNavigation(event) => web_navigation_event_json(event),
            Self::Cookies(CookiesApiEvent::Changed {
                removed,
                cookie,
                cause,
            }) => json!({
                "event": "cookies.changed",
                "removed": removed,
                "cookie": cookie.to_structured().to_json(),
                "cause": cause.name(),
            }),
            Self::TabGroups(event) => tab_groups_event_json(event),
            Self::Windows(event) => windows_event_json(event),
            Self::Commands(CommandsApiEvent::Command { command, tab }) => json!({
                "event": "commands.command",
                "command": command,
                "tab": tab.as_ref().map(|tab| tab.to_structured().to_json()),
            }),
            Self::Test(event) => test_event_json(event),
        }
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs#events
fn tabs_event_json(event: &TabsApiEvent) -> serde_json::Value {
    use serde_json::json;
    match event {
        TabsApiEvent::Created { tab } => {
            json!({"event": "tabs.created", "tab": tab.to_structured().to_json()})
        }
        TabsApiEvent::Updated {
            tab_id,
            change,
            tab,
        } => json!({
            "event": "tabs.updated",
            "tabId": tab_id,
            "changeInfo": change.to_structured().to_json(),
            "tab": tab.to_structured().to_json(),
        }),
        TabsApiEvent::Removed {
            tab_id,
            window_id,
            is_window_closing,
        } => json!({
            "event": "tabs.removed",
            "tabId": tab_id,
            "removeInfo": {
                "windowId": window_id,
                "isWindowClosing": is_window_closing,
            },
        }),
        TabsApiEvent::Activated { tab_id, window_id } => json!({
            "event": "tabs.activated",
            "tabId": tab_id,
            "windowId": window_id,
        }),
        TabsApiEvent::Replaced {
            added_tab_id,
            removed_tab_id,
        } => json!({
            "event": "tabs.replaced",
            "addedTabId": added_tab_id,
            "removedTabId": removed_tab_id,
        }),
        TabsApiEvent::Attached {
            tab_id,
            new_window_id,
            new_position,
        } => json!({
            "event": "tabs.attached",
            "tabId": tab_id,
            "attachInfo": {
                "newWindowId": new_window_id,
                "newPosition": new_position,
            },
        }),
        TabsApiEvent::Detached {
            tab_id,
            old_window_id,
            old_position,
        } => json!({
            "event": "tabs.detached",
            "tabId": tab_id,
            "detachInfo": {
                "oldWindowId": old_window_id,
                "oldPosition": old_position,
            },
        }),
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/windows#events
fn windows_event_json(event: &WindowsApiEvent) -> serde_json::Value {
    match event {
        WindowsApiEvent::FocusChanged { window_id } => {
            serde_json::json!({"event": "windows.focusChanged", "windowId": window_id})
        }
        WindowsApiEvent::Removed { window_id } => {
            serde_json::json!({"event": "windows.removed", "windowId": window_id})
        }
    }
}

fn debugger_target_json(target: &Debuggee) -> serde_json::Value {
    let mut object = serde_json::Map::new();
    if let Some(tab_id) = target.tab_id {
        object.insert("tabId".to_owned(), serde_json::json!(tab_id));
    }
    if let Some(extension_id) = &target.extension_id {
        object.insert("extensionId".to_owned(), serde_json::json!(extension_id));
    }
    if let Some(target_id) = &target.target_id {
        object.insert("targetId".to_owned(), serde_json::json!(target_id));
    }
    serde_json::Value::Object(object)
}

fn debugger_event_json(event: &DebuggerApiEvent) -> serde_json::Value {
    use serde_json::{Value, json};
    match event {
        DebuggerApiEvent::Event {
            target,
            session_id,
            method,
            params,
        } => json!({
            "event": "debugger.event",
            "target": debugger_target_json(target),
            "sessionId": session_id,
            "method": method,
            "params": params.as_ref().map_or(Value::Null, StructuredValue::to_json),
        }),
        DebuggerApiEvent::Detach { target, reason } => json!({
            "event": "debugger.detach",
            "target": debugger_target_json(target),
            "reason": reason.name(),
        }),
        DebuggerApiEvent::CommandResult {
            request_id,
            result,
            error,
        } => json!({
            "event": "debugger.commandResult",
            "requestId": request_id,
            "result": result.as_ref().map_or(Value::Null, StructuredValue::to_json),
            "error": error,
        }),
    }
}

fn web_navigation_event_json(event: &WebNavigationApiEvent) -> serde_json::Value {
    use serde_json::{Value, json};
    let mut value = match event {
        WebNavigationApiEvent::BeforeNavigate { frame } => {
            let mut value = frame.to_json();
            value["event"] = json!("webNavigation.beforeNavigate");
            value
        }
        WebNavigationApiEvent::Committed {
            frame,
            transition_type,
            transition_qualifiers,
        } => with_transition(
            "webNavigation.committed",
            frame,
            *transition_type,
            transition_qualifiers,
        ),
        WebNavigationApiEvent::DomContentLoaded { frame } => {
            let mut value = frame.to_json();
            value["event"] = json!("webNavigation.domContentLoaded");
            value
        }
        WebNavigationApiEvent::Completed { frame } => {
            let mut value = frame.to_json();
            value["event"] = json!("webNavigation.completed");
            value
        }
        WebNavigationApiEvent::ErrorOccurred { frame, error } => {
            let mut value = frame.to_json();
            value["event"] = json!("webNavigation.errorOccurred");
            value["error"] = json!(error);
            value
        }
        WebNavigationApiEvent::HistoryStateUpdated {
            frame,
            transition_type,
            transition_qualifiers,
        } => with_transition(
            "webNavigation.historyStateUpdated",
            frame,
            *transition_type,
            transition_qualifiers,
        ),
        WebNavigationApiEvent::ReferenceFragmentUpdated {
            frame,
            transition_type,
            transition_qualifiers,
        } => with_transition(
            "webNavigation.referenceFragmentUpdated",
            frame,
            *transition_type,
            transition_qualifiers,
        ),
        WebNavigationApiEvent::CreatedNavigationTarget {
            source_tab_id,
            source_process_id,
            source_frame_id,
            tab_id,
            url,
            time_stamp,
        } => json!({
            "event": "webNavigation.createdNavigationTarget",
            "sourceTabId": source_tab_id,
            "sourceProcessId": source_process_id,
            "sourceFrameId": source_frame_id,
            "tabId": tab_id,
            "url": url,
            "timeStamp": time_stamp,
        }),
    };
    if let Value::Object(object) = &mut value {
        object.entry("event").or_insert_with(|| Value::Null);
    }
    value
}

fn with_transition(
    name: &str,
    frame: &WebNavigationFrameDetails,
    transition_type: WebNavigationTransitionType,
    qualifiers: &[WebNavigationTransitionQualifier],
) -> serde_json::Value {
    let mut value = frame.to_json();
    value["event"] = serde_json::json!(name);
    value["transitionType"] = serde_json::json!(transition_type.name());
    value["transitionQualifiers"] = serde_json::json!(
        qualifiers
            .iter()
            .map(|qualifier| qualifier.name())
            .collect::<Vec<_>>()
    );
    value
}

fn tab_groups_event_json(event: &TabGroupsApiEvent) -> serde_json::Value {
    use serde_json::json;
    match event {
        TabGroupsApiEvent::Created { group } => {
            json!({"event": "tabGroups.created", "group": group.to_structured().to_json()})
        }
        TabGroupsApiEvent::Updated { group } => {
            json!({"event": "tabGroups.updated", "group": group.to_structured().to_json()})
        }
        TabGroupsApiEvent::Moved { group } => {
            json!({"event": "tabGroups.moved", "group": group.to_structured().to_json()})
        }
        TabGroupsApiEvent::Removed { group } => {
            json!({"event": "tabGroups.removed", "group": group.to_structured().to_json()})
        }
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/test
fn test_event_json(event: &TestApiEvent) -> serde_json::Value {
    use serde_json::{Value, json};
    match event {
        TestApiEvent::Message { data, last_message } => json!({
            "event": "test.message",
            "data": data,
            "lastMessage": last_message,
        }),
        TestApiEvent::MessageResponse {
            request_id,
            response,
            error,
        } => json!({
            "event": "test.messageResponse",
            "requestId": request_id,
            "response": response.as_ref().map_or(Value::Null, StructuredValue::to_json),
            "error": error,
        }),
        TestApiEvent::TestStarted { test_name } => json!({
            "event": "test.testStarted",
            "testName": test_name,
        }),
        TestApiEvent::TestFinished {
            test_name,
            passed,
            remaining_tests,
            assertion_description,
            message,
        } => json!({
            "event": "test.testFinished",
            "testName": test_name,
            "result": passed,
            "remainingTests": remaining_tests,
            "assertionDescription": assertion_description,
            "message": message,
        }),
    }
}

impl MessageSender {
    #[must_use]
    pub fn to_structured(&self) -> StructuredValue {
        let mut object = StructuredObject::new();
        object.set("id", self.id.to_string());
        object.set_optional("url", self.url.as_deref());
        object.set_optional("origin", self.origin.as_deref());
        object.set_optional("tab", self.tab.as_ref().map(Tab::to_structured));
        // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — a message from a content script names the frame it ran in.
        object.set_optional("frameId", self.frame_id);
        object.build()
    }
}
