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
    Scripting(crate::scripting::ScriptingApiCall),
    UserScripts(crate::scripting::UserScriptsApiCall),
    Offscreen(crate::scripting::OffscreenApiCall),
    Test(TestApiCall),
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/event_router.cc — kRegisteredServiceWorkerEvents is the closed set of events that can wake a stopped worker
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum WakeableEvent {
    #[serde(rename = "runtime.onStartup")]
    RuntimeStartup,
    #[serde(rename = "runtime.onInstalled")]
    RuntimeInstalled,
    #[serde(rename = "runtime.onMessage")]
    RuntimeMessage,
    #[serde(rename = "runtime.onConnect")]
    RuntimeConnect,
    #[serde(rename = "storage.onChanged")]
    StorageChanged,
    #[serde(rename = "alarms.onAlarm")]
    AlarmsAlarm,
    #[serde(rename = "permissions.onAdded")]
    PermissionsAdded,
    #[serde(rename = "permissions.onRemoved")]
    PermissionsRemoved,
    #[serde(rename = "tabs.onCreated")]
    TabsCreated,
    #[serde(rename = "tabs.onUpdated")]
    TabsUpdated,
    #[serde(rename = "tabs.onRemoved")]
    TabsRemoved,
    #[serde(rename = "tabs.onActivated")]
    TabsActivated,
    #[serde(rename = "tabs.onReplaced")]
    TabsReplaced,
    #[serde(rename = "action.onClicked")]
    ActionClicked,
    #[serde(rename = "test.onMessage")]
    TestMessage,
}

impl WakeableEvent {
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "runtime.onStartup" => Some(Self::RuntimeStartup),
            "runtime.onInstalled" => Some(Self::RuntimeInstalled),
            "runtime.onMessage" => Some(Self::RuntimeMessage),
            "runtime.onConnect" => Some(Self::RuntimeConnect),
            "storage.onChanged" => Some(Self::StorageChanged),
            "alarms.onAlarm" => Some(Self::AlarmsAlarm),
            "permissions.onAdded" => Some(Self::PermissionsAdded),
            "permissions.onRemoved" => Some(Self::PermissionsRemoved),
            "tabs.onCreated" => Some(Self::TabsCreated),
            "tabs.onUpdated" => Some(Self::TabsUpdated),
            "tabs.onRemoved" => Some(Self::TabsRemoved),
            "tabs.onActivated" => Some(Self::TabsActivated),
            "tabs.onReplaced" => Some(Self::TabsReplaced),
            "action.onClicked" => Some(Self::ActionClicked),
            "test.onMessage" => Some(Self::TestMessage),
            _ => None,
        }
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

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum StorageAreaName {
    Local,
    Session,
    Sync,
    Managed,
}

impl StorageAreaName {
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Session => "session",
            Self::Sync => "sync",
            Self::Managed => "managed",
        }
    }

    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "local" => Some(Self::Local),
            "session" => Some(Self::Session),
            "sync" => Some(Self::Sync),
            "managed" => Some(Self::Managed),
            _ => None,
        }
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

// https://developer.chrome.com/docs/extensions/reference/api/test
// https://developer.chrome.com/docs/extensions/reference/api/tabs#type-TabStatus
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TabStatus {
    Unloaded,
    Loading,
    Complete,
}

impl TabStatus {
    #[must_use]
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "unloaded" => Some(Self::Unloaded),
            "loading" => Some(Self::Loading),
            "complete" => Some(Self::Complete),
            _ => None,
        }
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Unloaded => "unloaded",
            Self::Loading => "loading",
            Self::Complete => "complete",
        }
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs#type-Tab — the browser fills the sensitive fields only for an extension that may see them.
#[expect(
    clippy::struct_excessive_bools,
    reason = "the Tab type mirrors the Chrome wire shape, whose state flags are independent booleans"
)]
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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
        let mut object = BTreeMap::new();
        let mut insert = |key: &str, value: StructuredValue| {
            object.insert(key.to_owned(), value);
        };
        insert("id", tab_number(self.id));
        insert("index", tab_number(self.index));
        insert("windowId", tab_number(self.window_id));
        if let Some(opener) = self.opener_tab_id {
            insert("openerTabId", tab_number(opener));
        }
        insert("active", StructuredValue::Bool(self.active));
        insert("selected", StructuredValue::Bool(self.active));
        insert("highlighted", StructuredValue::Bool(self.highlighted));
        insert("pinned", StructuredValue::Bool(self.pinned));
        insert("audible", StructuredValue::Bool(self.audible));
        insert("frozen", StructuredValue::Bool(self.frozen));
        insert("discarded", StructuredValue::Bool(self.discarded));
        insert(
            "autoDiscardable",
            StructuredValue::Bool(self.auto_discardable),
        );
        insert("groupId", tab_number(self.group_id));
        insert(
            "status",
            StructuredValue::String(self.status.name().to_owned()),
        );
        insert("incognito", StructuredValue::Bool(self.incognito));
        if let Some(url) = &self.url {
            insert("url", StructuredValue::String(url.clone()));
        }
        if let Some(url) = &self.pending_url {
            insert("pendingUrl", StructuredValue::String(url.clone()));
        }
        if let Some(title) = &self.title {
            insert("title", StructuredValue::String(title.clone()));
        }
        if let Some(url) = &self.favicon_url {
            insert("favIconUrl", StructuredValue::String(url.clone()));
        }
        StructuredValue::Object(object)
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
        let mut object = BTreeMap::new();
        if let Some(status) = self.status {
            object.insert(
                "status".to_owned(),
                StructuredValue::String(status.name().to_owned()),
            );
        }
        if let Some(url) = &self.url {
            object.insert("url".to_owned(), StructuredValue::String(url.clone()));
        }
        if let Some(title) = &self.title {
            object.insert("title".to_owned(), StructuredValue::String(title.clone()));
        }
        if let Some(url) = &self.favicon_url {
            object.insert(
                "favIconUrl".to_owned(),
                StructuredValue::String(url.clone()),
            );
        }
        if let Some(pinned) = self.pinned {
            object.insert("pinned".to_owned(), StructuredValue::Bool(pinned));
        }
        if let Some(audible) = self.audible {
            object.insert("audible".to_owned(), StructuredValue::Bool(audible));
        }
        if let Some(muted) = self.muted {
            object.insert("muted".to_owned(), StructuredValue::Bool(muted));
        }
        if let Some(discarded) = self.discarded {
            object.insert("discarded".to_owned(), StructuredValue::Bool(discarded));
        }
        if let Some(auto) = self.auto_discardable {
            object.insert("autoDiscardable".to_owned(), StructuredValue::Bool(auto));
        }
        if let Some(group) = self.group_id {
            object.insert("groupId".to_owned(), tab_number(group));
        }
        StructuredValue::Object(object)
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
    pub tab: Option<u64>,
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
}

// https://developer.chrome.com/docs/extensions/reference/api/action#event-onClicked
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ActionApiEvent {
    Clicked { tab: Tab },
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
    Scripting(ApiResultEvent),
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
            Self::Number(value) => serde_json::Number::from_f64(*value)
                .map_or(serde_json::Value::Null, serde_json::Value::Number),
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
        let mut object = BTreeMap::new();
        object.insert(
            "name".to_owned(),
            StructuredValue::String(self.name.clone()),
        );
        object.insert(
            "scheduledTime".to_owned(),
            StructuredValue::Number(self.scheduled_time),
        );
        if let Some(period) = self.period_in_minutes {
            object.insert(
                "periodInMinutes".to_owned(),
                StructuredValue::Number(period),
            );
        }
        StructuredValue::Object(object)
    }
}

impl PermissionsSet {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.permissions.is_empty() && self.origins.is_empty()
    }

    #[must_use]
    pub fn to_structured(&self) -> StructuredValue {
        let mut object = BTreeMap::new();
        object.insert(
            "permissions".to_owned(),
            StructuredValue::from(self.permissions.clone()),
        );
        object.insert(
            "origins".to_owned(),
            StructuredValue::from(self.origins.clone()),
        );
        StructuredValue::Object(object)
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
        let mut object = BTreeMap::new();
        object.insert(
            "id".to_owned(),
            StructuredValue::String(self.id.to_string()),
        );
        if let Some(url) = &self.url {
            object.insert("url".to_owned(), StructuredValue::String(url.clone()));
        }
        if let Some(origin) = &self.origin {
            object.insert("origin".to_owned(), StructuredValue::String(origin.clone()));
        }
        if let Some(tab) = self.tab {
            #[expect(
                clippy::cast_precision_loss,
                reason = "a tab id is far below the 2^53 a JavaScript number represents exactly"
            )]
            object.insert("tab".to_owned(), StructuredValue::Number(tab as f64));
        }
        // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — a message from a content script names the frame it ran in.
        if let Some(frame_id) = self.frame_id {
            #[expect(
                clippy::cast_precision_loss,
                reason = "a frame id is far below the 2^53 a JavaScript number represents exactly"
            )]
            object.insert(
                "frameId".to_owned(),
                StructuredValue::Number(frame_id as f64),
            );
        }
        StructuredValue::Object(object)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{ExtensionApiEvent, StorageAreaName, StructuredValue, TestApiEvent, WakeableEvent};

    #[test]
    fn wakeable_events_use_the_chrome_names_on_the_wire() {
        let events = [
            (WakeableEvent::RuntimeStartup, "runtime.onStartup"),
            (WakeableEvent::RuntimeInstalled, "runtime.onInstalled"),
            (WakeableEvent::RuntimeMessage, "runtime.onMessage"),
            (WakeableEvent::RuntimeConnect, "runtime.onConnect"),
            (WakeableEvent::StorageChanged, "storage.onChanged"),
            (WakeableEvent::AlarmsAlarm, "alarms.onAlarm"),
            (WakeableEvent::PermissionsAdded, "permissions.onAdded"),
            (WakeableEvent::PermissionsRemoved, "permissions.onRemoved"),
            (WakeableEvent::TabsCreated, "tabs.onCreated"),
            (WakeableEvent::TabsUpdated, "tabs.onUpdated"),
            (WakeableEvent::TabsRemoved, "tabs.onRemoved"),
            (WakeableEvent::TabsActivated, "tabs.onActivated"),
            (WakeableEvent::TabsReplaced, "tabs.onReplaced"),
            (WakeableEvent::ActionClicked, "action.onClicked"),
            (WakeableEvent::TestMessage, "test.onMessage"),
        ];
        for (event, name) in events {
            assert_eq!(
                serde_json::to_value(event).unwrap(),
                serde_json::json!(name)
            );
            assert_eq!(
                serde_json::from_value::<WakeableEvent>(serde_json::json!(name)).unwrap(),
                event
            );
            assert_eq!(WakeableEvent::parse(name), Some(event));
        }
        assert_eq!(WakeableEvent::parse("runtime.onSuspend"), None);
    }

    #[test]
    fn test_api_events_reach_the_renderer_as_json() {
        let started = ExtensionApiEvent::Test(TestApiEvent::TestStarted {
            test_name: "loads".to_owned(),
        });
        assert_eq!(
            started.to_json(),
            serde_json::json!({"event": "test.testStarted", "testName": "loads"})
        );
        let finished = ExtensionApiEvent::Test(TestApiEvent::TestFinished {
            test_name: "loads".to_owned(),
            passed: false,
            remaining_tests: 2,
            assertion_description: "loads FAIL".to_owned(),
            message: Some("boom".to_owned()),
        });
        assert_eq!(
            finished.to_json(),
            serde_json::json!({
                "event": "test.testFinished",
                "testName": "loads",
                "result": false,
                "remainingTests": 2,
                "assertionDescription": "loads FAIL",
                "message": "boom",
            })
        );
    }

    #[test]
    fn structured_values_round_trip_through_json() {
        let mut object = BTreeMap::new();
        object.insert("name".to_owned(), StructuredValue::String("x".to_owned()));
        object.insert(
            "items".to_owned(),
            StructuredValue::Array(vec![
                StructuredValue::Number(1.5),
                StructuredValue::Bool(true),
                StructuredValue::Null,
            ]),
        );
        let value = StructuredValue::Object(object);
        let json = value.to_json();
        assert_eq!(json["name"], serde_json::json!("x"));
        assert_eq!(json["items"], serde_json::json!([1.5, true, null]));
        assert_eq!(StructuredValue::from_json(&json), value);
    }

    #[test]
    fn storage_area_names_round_trip() {
        for name in [
            StorageAreaName::Local,
            StorageAreaName::Session,
            StorageAreaName::Sync,
            StorageAreaName::Managed,
        ] {
            assert_eq!(StorageAreaName::parse(name.name()), Some(name));
        }
        assert_eq!(StorageAreaName::parse("elsewhere"), None);
    }
}
