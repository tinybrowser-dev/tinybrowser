use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, UNIX_EPOCH};

use ::extensions::{
    ActionApiCall, ActionApiEvent, ActionColor, Alarm, AlarmCreateInfo, AlarmsApiCall,
    AlarmsApiEvent, ApiResultEvent, CommandInfo, CommandsApiCall, CommandsApiEvent, ContentScript,
    ContentScriptInjection, ContentScriptRequest, Cookie, CookieChangeCause, CookieGetAllDetails,
    CookieGetDetails, CookiePartitionKey, CookieRemoveDetails, CookieSameSite, CookieSetDetails,
    CookieStore, CookiesApiCall, CookiesApiEvent, Debuggee, DebuggerApiCall,
    DeclarativeNetRequestApiCall, DetachReason, ExtensionApiCall, ExtensionApiEvent,
    ExtensionApiReply, ExtensionId, ExtensionNamespaceApiCall, ExtensionPackage, I18nApiCall,
    InstallReason, InstalledDetails, MatchPattern, MessageSender, Method, NotificationOptions,
    NotificationsApiCall, Permission, PermissionsApiCall, PermissionsApiEvent, PermissionsSet,
    RegexOptions, RegisteredContentScript, RegisteredUserScript, RunAt, RuntimeApiCall,
    RuntimeApiEvent, ScriptingApiCall, StorageAccessLevel, StorageApiCall, StorageApiEvent,
    StorageAreaName, StorageQuery, StorageValueChange, StructuredValue, Tab, TabGroup,
    TabGroupOptions, TabGroupsApiCall, TabGroupsApiEvent, TabMessageOptions, TabMoveProperties,
    TabsApiCall, TabsApiEvent, TestApiCall, TestApiEvent, TestMatchRequest, UpdateRuleOptions,
    UserScriptSource, UserScriptWorld, UserScriptsApiCall, WakeableEvent, WebNavigationApiCall,
    WebNavigationApiEvent, WebNavigationFrameInfo, World, WorldProperties, filter_scripts,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use tokio::sync::{Notify, broadcast};
use url::Url;

use super::TabGroups;
use super::action::{ExtensionActionState, ExtensionActionView};
use super::events::ExtensionEventHub;
use super::grant::GrantedPermissions;
use super::navigation::NavigationState;
use super::prefs::{ExtensionPrefs, event_listener_name};
use super::registry::ExtensionRegistry;
use super::test::{ExtensionTestConfig, ExtensionTestEvent, TestState};
use crate::actor::TabId;
use crate::browser::{TabChange, TabRegistry, TabSnapshot};
use crate::profile::store::ProfileStorage;
use crate::storage::CookieStores;
use crate::wire::RendererAssignmentId;

// https://developer.chrome.com/docs/extensions/reference/api/storage#property-local-QUOTA_BYTES
const LOCAL_QUOTA_BYTES: usize = 10 * 1024 * 1024;
// https://developer.chrome.com/docs/extensions/reference/api/storage#property-sync-QUOTA_BYTES
const SYNC_QUOTA_BYTES: usize = 102_400;
// https://developer.chrome.com/docs/extensions/reference/api/storage#property-sync-QUOTA_BYTES_PER_ITEM
const SYNC_QUOTA_BYTES_PER_ITEM: usize = 8192;
// https://developer.chrome.com/docs/extensions/reference/api/storage#property-sync-MAX_ITEMS
const SYNC_MAX_ITEMS: usize = 512;

// https://developer.chrome.com/docs/extensions/reference/api/alarms — 30 seconds is the minimum the extension platform accepts, and Chrome clamps smaller periods.
const MINIMUM_ALARM_MINUTES: f64 = 0.5;

// https://developer.chrome.com/docs/extensions/reference/api/storage — only the local and sync areas follow the profile; session and managed stay in memory.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct StorageData {
    #[serde(default)]
    pub(crate) persisted:
        BTreeMap<ExtensionId, BTreeMap<StorageAreaName, BTreeMap<String, StructuredValue>>>,
    #[serde(skip)]
    pub(crate) session: BTreeMap<ExtensionId, BTreeMap<String, StructuredValue>>,
}

// https://developer.chrome.com/docs/extensions/reference/api/permissions#type-Permissions
pub struct PermissionRequest {
    pub extension: ExtensionId,
    pub permissions: PermissionsSet,
}

pub type PermissionRequestHandler = dyn Fn(PermissionRequest) -> bool + Send + Sync;

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/messaging/message_service.cc — kReceivingEndDoesntExistError
const RECEIVING_END_DOES_NOT_EXIST: &str =
    "Could not establish connection. Receiving end does not exist.";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExtensionContextKind {
    Document,
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/event_router.cc — AddLazyListener accepts a service-worker listener from that extension's own worker only
    ServiceWorker,
    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds — a content script runs in a world the browser recorded for the frame it speaks for.
    ContentScript,
}

impl ExtensionContextKind {
    #[must_use]
    fn is_content_script(self) -> bool {
        matches!(self, Self::ContentScript)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ExtensionCaller {
    pub(crate) extension: ExtensionId,
    pub(crate) assignment: RendererAssignmentId,
    pub(crate) tab: Option<u64>,
    pub(crate) frame: Option<u64>,
    pub(crate) url: Option<String>,
    pub(crate) kind: ExtensionContextKind,
}

struct PendingMessage {
    extension: ExtensionId,
    source: RendererAssignmentId,
    remaining: usize,
    reply: PendingReply,
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs#method-sendMessage — a tab message settles the awaiting API promise, not a runtime message listener.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PendingReply {
    Runtime,
    Api,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PortRole {
    Source,
    Target,
}

#[derive(Clone, Debug)]
struct PortEndpoint {
    owner: RendererAssignmentId,
    role: PortRole,
    connection: u64,
}

#[derive(Clone, Debug)]
struct PortConnection {
    extension: ExtensionId,
    source: u64,
    target: u64,
}

#[derive(Default)]
struct PortState {
    endpoints: BTreeMap<u64, PortEndpoint>,
    connections: BTreeMap<u64, PortConnection>,
}

pub(crate) struct ExtensionApi {
    registry: Arc<ExtensionRegistry>,
    profile: Arc<dyn ProfileStorage>,
    clock: rt::Clock,
    languages: Vec<String>,
    permission_request: Option<Arc<PermissionRequestHandler>>,
    hub: Arc<ExtensionEventHub>,
    tabs: TabRegistry,
    cookies: Arc<CookieStores>,
    debugger: Mutex<Option<Arc<dyn super::DebuggerTransport>>>,
    navigation: Mutex<NavigationState>,
    tab_groups: Mutex<TabGroups>,
    worker_broker: Mutex<Option<std::sync::Weak<crate::service_worker::ServiceWorkerBroker>>>,
    prefs: Mutex<ExtensionPrefs>,
    // https://developer.chrome.com/docs/extensions/reference/api/scripting#method-registerContentScripts — a script registered without `persistAcrossSessions` lives only for this session, so the full list stays here and only the persistent part is written to prefs.
    registrations: Mutex<BTreeMap<ExtensionId, Vec<RegisteredContentScript>>>,
    storage: Mutex<StorageData>,
    alarms: Mutex<BTreeMap<(ExtensionId, String), Alarm>>,
    notifications: Mutex<BTreeMap<(ExtensionId, String), NotificationOptions>>,
    uninstall_urls: Mutex<BTreeMap<ExtensionId, String>>,
    pending_startup: Mutex<BTreeMap<ExtensionId, Vec<ExtensionApiEvent>>>,
    messages: Mutex<BTreeMap<u64, PendingMessage>>,
    ports: Mutex<PortState>,
    next_id: AtomicU64,
    dirty: AtomicBool,
    alarm_wake: Arc<Notify>,
    test_enabled: bool,
    // https://developer.chrome.com/docs/extensions/reference/api/userScripts — the userScripts API stays off until the embedder enables it, default off.
    user_scripts_enabled: bool,
    test: TestState,
    test_events: broadcast::Sender<ExtensionTestEvent>,
    actions: ExtensionActionState,
    // https://developer.chrome.com/docs/extensions/develop/concepts/activeTab — invoking the action grants one tab's origin until that tab navigates elsewhere.
    active_tabs: Mutex<BTreeMap<(ExtensionId, TabId), String>>,
}

impl Drop for ExtensionApi {
    fn drop(&mut self) {
        self.alarm_wake.notify_one();
    }
}

impl ExtensionApi {
    #[expect(
        clippy::too_many_arguments,
        reason = "the API owns the registry, storage and browser state every namespace reads"
    )]
    pub(crate) fn open(
        registry: Arc<ExtensionRegistry>,
        profile: Arc<dyn ProfileStorage>,
        clock: rt::Clock,
        languages: Vec<String>,
        permission_request: Option<Arc<PermissionRequestHandler>>,
        test_enabled: bool,
        user_scripts_enabled: bool,
        tabs: TabRegistry,
        cookies: Arc<CookieStores>,
    ) -> io::Result<Arc<Self>> {
        let mut storage = StorageData::default();
        profile.load_extension_storage(&mut storage)?;
        let mut prefs = ExtensionPrefs::default();
        profile.load_extension_prefs(&mut prefs)?;
        let registrations = prefs.registered_content_scripts.clone();
        let (test_events, _) = broadcast::channel(64);
        let api = Arc::new(Self {
            registry,
            profile,
            clock,
            languages,
            permission_request,
            hub: Arc::new(ExtensionEventHub::default()),
            tabs,
            cookies,
            debugger: Mutex::new(None),
            navigation: Mutex::new(NavigationState::default()),
            tab_groups: Mutex::new(TabGroups::default()),
            worker_broker: Mutex::new(None),
            prefs: Mutex::new(prefs),
            registrations: Mutex::new(registrations),
            storage: Mutex::new(storage),
            alarms: Mutex::new(BTreeMap::new()),
            notifications: Mutex::new(BTreeMap::new()),
            uninstall_urls: Mutex::new(BTreeMap::new()),
            pending_startup: Mutex::new(BTreeMap::new()),
            messages: Mutex::new(BTreeMap::new()),
            ports: Mutex::new(PortState::default()),
            next_id: AtomicU64::new(1),
            dirty: AtomicBool::new(false),
            alarm_wake: Arc::new(Notify::new()),
            test_enabled,
            user_scripts_enabled,
            test: TestState::default(),
            test_events,
            actions: ExtensionActionState::default(),
            active_tabs: Mutex::new(BTreeMap::new()),
        });
        api.spawn_alarm_loop();
        Ok(api)
    }

    #[must_use]
    pub(crate) fn hub(&self) -> &Arc<ExtensionEventHub> {
        &self.hub
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — the browser registers the task queue once its partition exists, after the API opened
    pub(crate) fn attach_worker_broker(
        &self,
        broker: std::sync::Weak<crate::service_worker::ServiceWorkerBroker>,
    ) {
        *self
            .worker_broker
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(broker);
    }

    // https://developer.chrome.com/docs/extensions/reference/api/debugger — the CDP transport lives outside this crate so the browser keeps owning the extension-facing checks.
    pub(crate) fn attach_debugger_transport(&self, transport: Arc<dyn super::DebuggerTransport>) {
        *self.debugger.lock().unwrap_or_else(PoisonError::into_inner) = Some(transport);
    }

    pub(crate) fn detach_debugger_transport(&self) {
        let transport = self
            .debugger
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        drop(transport);
    }

    fn debugger_transport(&self) -> Option<Arc<dyn super::DebuggerTransport>> {
        self.debugger
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/render_frame_devtools_agent_host.cc — OnNavigationRequestWillBeSent checks the request URL, and ReadyToCommitNavigation, DidFinishNavigation and same-document commits re-run ShouldAllowSession; a client that may no longer attach is detached with target_closed.
    pub(crate) fn debugger_navigation(&self, tab: crate::actor::TabId, request: Option<&str>) {
        let Some(transport) = self.debugger_transport() else {
            return;
        };
        let Some(extension) = transport.attached_client(tab) else {
            return;
        };
        // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/render_frame_devtools_agent_host.cc — a javascript: request runs in the committed document, so the committed URL is what is checked.
        let request = request
            .filter(|url| Url::parse(url).map_or(true, |parsed| parsed.scheme() != "javascript"));
        let allowed = self.debugger_client(extension).is_some_and(|client| {
            request
                .map_or(Ok(()), |url| client.may_attach_to_url_or_inner_url(url))
                .and_then(|()| self.debugger_may_attach_to_tab(&client, tab))
                .is_ok()
        });
        if !allowed {
            transport.force_detach(tab, extension, DetachReason::TargetClosed);
        }
    }

    // https://developer.chrome.com/docs/extensions/reference/api/webNavigation — the tab actor reports each navigation step; every extension that registered the event, running or stopped, sees it.
    pub(crate) fn web_navigation(
        &self,
        tab: crate::actor::TabId,
        event: &crate::actor::TabEvent,
        main_url: Option<&str>,
    ) {
        let timestamp = self
            .clock
            .now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |elapsed| elapsed.as_secs_f64() * 1000.0);
        let events = self
            .navigation
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .observe(tab, event, timestamp, main_url);
        for event in events {
            self.broadcast_web_navigation(event);
        }
    }

    fn broadcast_web_navigation(&self, event: WebNavigationApiEvent) {
        let url = web_navigation_url(&event).to_owned();
        let event = ExtensionApiEvent::WebNavigation(event);
        for installed in self.registry.installed() {
            let Some(stored) = self.registry.stored(installed.id) else {
                continue;
            };
            // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/web_navigation/web_navigation_api.cc — an extension only hears about frames its host permissions cover.
            let allowed = stored.granted.allows_api(Permission::WebNavigation)
                && url_host_allowed(&stored.granted, &url);
            if allowed {
                let _delivered = self.broadcast(installed.id, None, &event);
            }
        }
    }

    pub(crate) fn forget_navigation(&self, tab: crate::actor::TabId) {
        self.navigation
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .forget(tab);
    }

    // https://developer.chrome.com/docs/extensions/reference/api/webNavigation#event-onCreatedNavigationTarget — the opener and its frame are known when the browsing context is created, before the new document commits.
    pub(crate) fn created_navigation_target(
        &self,
        source_tab: crate::actor::TabId,
        source_frame: renderer::FrameId,
        tab: crate::actor::TabId,
        url: &url::Url,
    ) {
        let timestamp = self
            .clock
            .now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |elapsed| elapsed.as_secs_f64() * 1000.0);
        let event = WebNavigationApiEvent::CreatedNavigationTarget {
            source_tab_id: i64::try_from(source_tab.get()).unwrap_or(i64::MAX),
            source_process_id: super::renderer_process_id(),
            source_frame_id: i64::try_from(source_frame.get()).unwrap_or(i64::MAX),
            tab_id: i64::try_from(tab.get()).unwrap_or(i64::MAX),
            url: url.to_string(),
            time_stamp: timestamp,
        };
        self.broadcast_web_navigation(event);
    }

    fn worker_broker(&self) -> Option<Arc<crate::service_worker::ServiceWorkerBroker>> {
        self.worker_broker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .and_then(std::sync::Weak::upgrade)
    }

    #[must_use]
    pub(crate) fn actions(&self) -> &ExtensionActionState {
        &self.actions
    }

    // https://developer.chrome.com/docs/extensions/reference/api/action — the embedder reads the effective per-tab state and draws the toolbar entry itself.
    #[must_use]
    pub(crate) fn action_view(
        &self,
        extension: ExtensionId,
        tab: Option<TabId>,
    ) -> ExtensionActionView {
        let mut view = self.actions.view(extension, tab);
        if let Some(package) = self.registry.package(extension)
            && let Some(action) = package.manifest().action.as_ref()
        {
            if view.title.is_none() {
                view.title = Some(
                    action
                        .default_title
                        .as_ref()
                        .map_or_else(|| package.display_name(), |title| package.localize(title)),
                );
            }
            if view.popup.is_none() {
                view.popup.clone_from(&action.default_popup);
            }
        }
        view
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#events — every installed extension receives the change it is allowed to read.
    pub(crate) fn attach_tabs(self: &Arc<Self>, tabs: &TabRegistry) {
        let api = Arc::downgrade(self);
        let mut changes = tabs.changes();
        rt::spawn(async move {
            while let Ok(change) = changes.recv().await {
                let Some(api) = api.upgrade() else {
                    return;
                };
                api.publish_tab_change(&change);
            }
        });
    }

    fn publish_tab_change(&self, change: &TabChange) {
        for installed in self.registry.installed() {
            let event = match change {
                TabChange::Created { tab } => {
                    let tab = self.tab_view(installed.id, tab);
                    ExtensionApiEvent::Tabs(TabsApiEvent::Created { tab })
                }
                TabChange::Updated { tab, change } => {
                    let view = self.tab_view(installed.id, tab);
                    let mut change = change.clone();
                    // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/tabs/tabs_api.cc — changeInfo carries the same privileged url and title, so it is redacted with them.
                    if view.url.is_none() {
                        change.url = None;
                        change.title = None;
                        change.favicon_url = None;
                    }
                    ExtensionApiEvent::Tabs(TabsApiEvent::Updated {
                        tab_id: view.id,
                        change,
                        tab: view,
                    })
                }
                TabChange::Removed {
                    tab_id,
                    window_id,
                    is_window_closing,
                } => ExtensionApiEvent::Tabs(TabsApiEvent::Removed {
                    tab_id: i64::try_from(tab_id.get()).unwrap_or(i64::MAX),
                    window_id: *window_id,
                    is_window_closing: *is_window_closing,
                }),
                TabChange::Activated { tab } => {
                    let tab = self.tab_view(installed.id, tab);
                    ExtensionApiEvent::Tabs(TabsApiEvent::Activated {
                        tab_id: tab.id,
                        window_id: tab.window_id,
                    })
                }
            };
            let _ = self.broadcast(installed.id, None, &event);
        }
        match change {
            TabChange::Updated { tab, .. } => self.revoke_stale_active_tab(tab.id, &tab.url),
            TabChange::Removed { tab_id, .. } => {
                self.active_tabs
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .retain(|(_, tab), _| tab != tab_id);
            }
            TabChange::Created { .. } | TabChange::Activated { .. } => {}
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/permissions/permissions_data.cc — an installed extension reads its granted API and host permissions.
    fn granted(&self, extension: ExtensionId) -> GrantedPermissions {
        self.registry
            .installed()
            .into_iter()
            .find(|installed| installed.id == extension)
            .map_or_default(|installed| installed.granted)
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/activeTab — the grant dies when the tab leaves the origin the user invoked the action on.
    fn revoke_stale_active_tab(&self, tab: TabId, url: &str) {
        let Some(origin) = tab_origin(url) else {
            return;
        };
        self.active_tabs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|(_, granted_tab), granted_origin| {
                *granted_tab != tab || *granted_origin == origin
            });
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/activeTab — invoking the action on a tab grants its origin until the tab navigates elsewhere.
    pub(crate) fn grant_active_tab(&self, extension: ExtensionId, tab: TabId, url: &str) {
        let Some(package) = self.registry.package(extension) else {
            return;
        };
        let granted = self.granted(extension);
        if !granted.allows_api(Permission::ActiveTab) || package.manifest().action.is_none() {
            return;
        }
        let Some(origin) = tab_origin(url) else {
            return;
        };
        self.active_tabs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert((extension, tab), origin);
    }

    pub(crate) fn active_tab_allows(&self, extension: ExtensionId, tab_id: i64, url: &str) -> bool {
        let Ok(raw) = u64::try_from(tab_id) else {
            return false;
        };
        let tab = TabId::new(raw);
        let Some(origin) = tab_origin(url) else {
            return false;
        };
        self.active_tabs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(extension, tab))
            .is_some_and(|granted| *granted == origin)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#type-Tab — the sensitive fields appear only for an extension that may read them.
    fn tab_view(&self, extension: ExtensionId, snapshot: &TabSnapshot) -> Tab {
        let granted = self.granted(extension);
        let url_visible = self.tab_url_visible(extension, &granted, snapshot, &snapshot.url);
        let pending_visible = snapshot
            .pending_url
            .as_ref()
            .is_some_and(|pending| self.tab_url_visible(extension, &granted, snapshot, pending));
        tab_view_unscrubbed(snapshot, url_visible, pending_visible)
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/messaging/chrome_messaging_delegate.cc — MaybeGetTabInfo creates the sender tab with kDontScrubTab so the extension can validate who messages it.
    fn sender_tab_view(snapshot: &TabSnapshot) -> Tab {
        tab_view_unscrubbed(snapshot, true, true)
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/tabs/tabs_api.cc — "title" and "url" are privileged data, readable only through the tabs permission, a matching host permission, or an activeTab grant.
    fn tab_url_visible(
        &self,
        extension: ExtensionId,
        granted: &GrantedPermissions,
        snapshot: &TabSnapshot,
        url: &str,
    ) -> bool {
        if granted.allows_api(Permission::Tabs) {
            return true;
        }
        if let Ok(parsed) = Url::parse(url)
            && granted
                .hosts()
                .iter()
                .any(|pattern| pattern.matches(&parsed))
        {
            return true;
        }
        self.active_tab_allows(
            extension,
            i64::try_from(snapshot.id.get()).unwrap_or(i64::MAX),
            url,
        )
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/permissions/permissions_data.cc — capture needs <all_urls> (or a matching host grant) or an activeTab grant on the tab.
    #[must_use]
    pub(crate) fn can_capture_visible_page(
        &self,
        extension: ExtensionId,
        snapshot: &TabSnapshot,
    ) -> bool {
        let granted = self.granted(extension);
        let Ok(url) = Url::parse(&snapshot.url) else {
            return false;
        };
        if granted.hosts().iter().any(|pattern| pattern.matches(&url)) {
            return true;
        }
        granted.allows_api(Permission::ActiveTab)
            && self.active_tab_allows(
                extension,
                i64::try_from(snapshot.id.get()).unwrap_or(i64::MAX),
                &snapshot.url,
            )
    }

    // https://developer.chrome.com/docs/extensions/reference/api — an asynchronous API reply settles the exact context that awaited it.
    pub(crate) fn respond(
        &self,
        extension: ExtensionId,
        assignment: RendererAssignmentId,
        request_id: u64,
        reply: ExtensionApiReply,
    ) {
        let (response, error) = match reply {
            ExtensionApiReply::Value(value) => (Some(value), None),
            ExtensionApiReply::Error { message } => (None, Some(message)),
            ExtensionApiReply::Pending(_) => (Some(StructuredValue::Null), None),
        };
        let event = ExtensionApiEvent::Runtime(RuntimeApiEvent::ApiResponse {
            request_id,
            response,
            error,
        });
        let delivered = self.hub.deliver_to(extension, assignment, &event);
        if let Some(broker) = self.worker_broker() {
            broker.dispatch_extension_reply(extension, assignment, &event);
        }
        if !delivered {
            logging::debug!(
                target: "browser::extension",
                "an asynchronous reply had no extension context waiting for it"
            );
        }
    }

    // https://developer.chrome.com/docs/extensions/reference/api/action#event-onClicked — an action with no popup reports the click to every context of the extension.
    pub(crate) fn action_clicked(&self, extension: ExtensionId, snapshot: &TabSnapshot) {
        let event = ExtensionApiEvent::Action(ActionApiEvent::Clicked {
            tab: self.tab_view(extension, snapshot),
        });
        let _ = self.broadcast(extension, None, &event);
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-get — an extension sees one tab's metadata only if the tab exists in this browser.
    pub(crate) fn tab_snapshot_view(&self, extension: ExtensionId, snapshot: &TabSnapshot) -> Tab {
        self.tab_view(extension, snapshot)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/runtime#method-sendMessage — an extension service worker is a receiver even while stopped when its last run listened for the event.
    pub(crate) fn broadcast(
        &self,
        extension: ExtensionId,
        source: Option<RendererAssignmentId>,
        event: &ExtensionApiEvent,
    ) -> usize {
        let delivered = self.hub.broadcast(extension, source, event);
        delivered + self.dispatch_to_worker(extension, source, event)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/runtime#method-sendMessage — runtime.sendMessage and runtime.connect reach the extension's pages and worker, never its content scripts.
    fn broadcast_to_extension_contexts(
        &self,
        extension: ExtensionId,
        source: Option<RendererAssignmentId>,
        event: &ExtensionApiEvent,
    ) -> usize {
        let listening = event_listener_name(event);
        let delivered = self
            .hub
            .broadcast_to_extension_contexts(extension, source, listening, event);
        delivered + self.dispatch_to_worker(extension, source, event)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/runtime#method-sendMessage — an extension service worker is a receiver even while stopped when its last run listened for the event.
    fn dispatch_to_worker(
        &self,
        extension: ExtensionId,
        source: Option<RendererAssignmentId>,
        event: &ExtensionApiEvent,
    ) -> usize {
        // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — install and update start the worker to deliver onInstalled even though it has registered no listener yet
        let install_bootstrap = matches!(
            event,
            ExtensionApiEvent::Runtime(RuntimeApiEvent::Installed { .. })
        );
        // https://developer.chrome.com/docs/extensions/reference/api/scripting — a pending result settles a promise the running worker is awaiting, so it is not gated on a registered listener.
        let pending_result = matches!(event, ExtensionApiEvent::Scripting(_));
        let listens = install_bootstrap || pending_result || self.worker_listens(extension, event);
        self.worker_broker().map_or(0, |broker| {
            usize::from(broker.dispatch_extension_event(extension, source, event, listens))
        })
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/event_router.cc — a listener added in the worker's top-level run is saved so the next event can wake it
    pub(crate) fn set_service_worker_listener(
        &self,
        extension: ExtensionId,
        event: WakeableEvent,
        added: bool,
    ) {
        let mut prefs = self.prefs.lock().unwrap_or_else(PoisonError::into_inner);
        if !prefs.set_listener(extension, event, added) {
            return;
        }
        if let Err(error) = self.profile.save_extension_prefs(&prefs) {
            logging::warn!(
                target: "browser::extension",
                "could not persist the service worker listeners: {error}"
            );
        }
    }

    #[must_use]
    pub(crate) fn worker_listens(&self, extension: ExtensionId, event: &ExtensionApiEvent) -> bool {
        let Some(name) = event_listener_name(event) else {
            return false;
        };
        self.prefs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .listens(extension, name)
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — DeactivateExtension forgets the worker's registration and listeners
    pub(crate) fn forget_extension(&self, extension: ExtensionId) {
        self.registrations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&extension);
        {
            let mut prefs = self.prefs.lock().unwrap_or_else(PoisonError::into_inner);
            if prefs.clear(extension)
                && let Err(error) = self.profile.save_extension_prefs(&prefs)
            {
                logging::warn!(
                    target: "browser::extension",
                    "could not persist the service worker listeners: {error}"
                );
            }
        }
        let dispatcher = self.worker_broker();
        if let Some(broker) = dispatcher {
            broker.unregister_extension_worker(extension);
        }
        if let Some(transport) = self.debugger_transport() {
            transport.detach_extension(extension);
        }
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/service-workers/lifecycle — at profile start Chrome starts a worker whose last run registered onStartup
    pub(crate) fn wake_workers_for_startup(&self) {
        let Some(broker) = self.worker_broker() else {
            return;
        };
        let extensions: Vec<ExtensionId> = self
            .prefs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .service_worker_listeners
            .iter()
            .filter(|(_, listeners)| listeners.contains(&WakeableEvent::RuntimeStartup))
            .map(|(extension, _)| *extension)
            .collect();
        for extension in extensions {
            broker.wake_extension_worker(extension);
        }
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts — the browser matches every installed declaration against the document and resolves the file bodies.
    pub(crate) fn content_scripts(
        &self,
        request: &ContentScriptRequest,
        initiator: Option<&Url>,
    ) -> Vec<ContentScriptInjection> {
        let mut injections = Vec::new();
        for installed in self.registry.installed() {
            let Some(package) = self.registry.package(installed.id) else {
                continue;
            };
            let manifest = package.manifest();
            for script in &manifest.content_scripts {
                // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts — a statically declared script is authorized by its own match patterns, not by host permissions; Chrome runs it on every matching document.
                if !request.matches(script, initiator) {
                    continue;
                }
                let (Some(js), Some(css)) = (
                    resolve_sources(&package, &script.js),
                    resolve_sources(&package, &script.css),
                ) else {
                    continue;
                };
                if js.is_empty() && css.is_empty() {
                    continue;
                }
                injections.push(ContentScriptInjection {
                    extension: installed.id,
                    name: package.display_name(),
                    run_at: script.run_at,
                    world: script.world,
                    world_id: None,
                    js,
                    css,
                });
            }
            for script in self.registered_content_scripts(installed.id) {
                let Some(declaration) = content_script_declaration(&script) else {
                    continue;
                };
                if !request.matches(&declaration, initiator) {
                    continue;
                }
                // https://developer.chrome.com/docs/extensions/reference/api/scripting#method-registerContentScripts — a dynamically registered script needs a host grant for the document it runs in, unlike a manifest declaration.
                let url = request.injection_url(&declaration, initiator);
                if !scripting_host_allowed(&installed.granted, installed.id, &url) {
                    continue;
                }
                let (Some(js), Some(css)) = (
                    resolve_sources(&package, &declaration.js),
                    resolve_sources(&package, &declaration.css),
                ) else {
                    continue;
                };
                if js.is_empty() && css.is_empty() {
                    continue;
                }
                injections.push(ContentScriptInjection {
                    extension: installed.id,
                    name: package.display_name(),
                    run_at: declaration.run_at,
                    world: declaration.world,
                    world_id: None,
                    js,
                    css,
                });
            }
            for script in self.registered_user_scripts(installed.id) {
                let Some(declaration) = user_script_declaration(&script) else {
                    continue;
                };
                if !request.matches(&declaration, initiator) {
                    continue;
                }
                // https://developer.chrome.com/docs/extensions/reference/api/userScripts — a user script also needs a host grant for the document it runs in.
                let url = request.injection_url(&declaration, initiator);
                if !scripting_host_allowed(&installed.granted, installed.id, &url) {
                    continue;
                }
                let Ok(js) = user_script_bodies(&package, &script) else {
                    continue;
                };
                let css = script.css.clone().unwrap_or_default();
                if js.is_empty() && css.is_empty() {
                    continue;
                }
                injections.push(ContentScriptInjection {
                    extension: installed.id,
                    name: package.display_name(),
                    run_at: declaration.run_at,
                    world: declaration.world,
                    world_id: user_script_world_id(&script),
                    js,
                    css,
                });
            }
        }
        injections
    }

    fn registered_content_scripts(&self, extension: ExtensionId) -> Vec<RegisteredContentScript> {
        self.registrations
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&extension)
            .cloned()
            .unwrap_or_default()
    }

    fn registered_user_scripts(&self, extension: ExtensionId) -> Vec<RegisteredUserScript> {
        self.prefs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .registered_user_scripts
            .get(&extension)
            .cloned()
            .unwrap_or_default()
    }

    #[must_use]
    pub(crate) fn scripting_host_allowed(&self, extension: ExtensionId, url: &Url) -> bool {
        let Some(stored) = self.registry.stored(extension) else {
            return false;
        };
        scripting_host_allowed(&stored.granted, extension, url)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-query — scripting and tabs share one browser-side host check, so an activeTab grant on the target tab counts like a matching host permission.
    #[must_use]
    pub(crate) fn scripting_frame_allowed(
        &self,
        extension: ExtensionId,
        tab: TabId,
        url: &Url,
    ) -> bool {
        if self.scripting_host_allowed(extension, url) {
            return true;
        }
        let Ok(tab_id) = i64::try_from(tab.get()) else {
            return false;
        };
        self.active_tab_allows(extension, tab_id, url.as_str())
    }

    // https://developer.chrome.com/docs/extensions/reference/api/scripting — the browser answers a call from an extension context only when the manifest grants the API.
    pub(crate) fn require_scripting(
        &self,
        caller: &ExtensionCaller,
    ) -> Result<(), ExtensionApiReply> {
        self.require(caller.extension, Permission::Scripting)
    }

    pub(crate) fn require_user_scripts(
        &self,
        caller: &ExtensionCaller,
    ) -> Result<(), ExtensionApiReply> {
        self.require(caller.extension, Permission::UserScripts)?;
        if !self.user_scripts_enabled {
            return Err(ExtensionApiReply::Error {
                message: "The userScripts API is not available. The user must enable user scripts for this extension.".to_owned(),
            });
        }
        Ok(())
    }

    pub(crate) fn require_offscreen(
        &self,
        caller: &ExtensionCaller,
    ) -> Result<(), ExtensionApiReply> {
        self.require(caller.extension, Permission::Offscreen)
    }

    #[must_use]
    pub(crate) fn extension_name(&self, extension: ExtensionId) -> String {
        self.registry
            .package(extension)
            .map_or_else(String::new, |package| package.display_name())
    }

    // https://developer.chrome.com/docs/extensions/reference/api/scripting#method-executeScript — a declared file path is relative to the extension root.
    pub(crate) fn resolve_script_files(
        &self,
        extension: ExtensionId,
        paths: &[String],
    ) -> Result<Vec<String>, String> {
        let package = self.registry.package(extension).ok_or_else(|| {
            "Could not load file: the extension is no longer installed.".to_owned()
        })?;
        paths
            .iter()
            .map(|path| {
                let normalized = path.trim_start_matches('/');
                package
                    .resource(normalized)
                    .and_then(|bytes| std::str::from_utf8(bytes).ok())
                    .map(ToOwned::to_owned)
                    .ok_or_else(|| format!("Could not load file: '{path}'."))
            })
            .collect()
    }

    pub(crate) fn resolve_user_script_sources(
        &self,
        extension: ExtensionId,
        sources: &[UserScriptSource],
    ) -> Result<Vec<String>, String> {
        validate_user_script_sources(None, sources)?;
        let package = self.registry.package(extension).ok_or_else(|| {
            "Could not load file: the extension is no longer installed.".to_owned()
        })?;
        user_script_bodies(
            &package,
            &RegisteredUserScript {
                id: String::new(),
                matches: None,
                exclude_matches: None,
                include_globs: None,
                exclude_globs: None,
                js: Some(sources.to_vec()),
                css: None,
                all_frames: None,
                match_origin_as_fallback: None,
                run_at: None,
                world: None,
                world_id: None,
            },
        )
    }

    // https://developer.chrome.com/docs/extensions/reference/api/scripting — a call that must wait for another renderer answers its promise from an event once the work settles.
    pub(crate) fn resolve_pending(
        &self,
        extension: ExtensionId,
        request_id: u64,
        value: Option<StructuredValue>,
        error: Option<String>,
    ) {
        let event = ExtensionApiEvent::Scripting(ApiResultEvent {
            request_id,
            value,
            error,
        });
        let _delivered = self.broadcast(extension, None, &event);
    }

    fn scripting(&self, caller: &ExtensionCaller, call: ScriptingApiCall) -> ExtensionApiReply {
        if let Err(reply) = self.require_scripting(caller) {
            return reply;
        }
        let extension = caller.extension;
        match call {
            ScriptingApiCall::RegisterContentScripts { scripts } => {
                match self.register_content_scripts(extension, scripts) {
                    Ok(()) => ExtensionApiReply::Value(StructuredValue::Null),
                    Err(message) => ExtensionApiReply::Error { message },
                }
            }
            ScriptingApiCall::GetRegisteredContentScripts { ids } => {
                ExtensionApiReply::Value(StructuredValue::Array(
                    filter_scripts(self.registered_content_scripts(extension), ids.as_deref())
                        .iter()
                        .map(RegisteredContentScript::to_structured)
                        .collect(),
                ))
            }
            ScriptingApiCall::UpdateContentScripts { scripts } => {
                match self.update_content_scripts(extension, scripts) {
                    Ok(()) => ExtensionApiReply::Value(StructuredValue::Null),
                    Err(message) => ExtensionApiReply::Error { message },
                }
            }
            ScriptingApiCall::UnregisterContentScripts { ids } => {
                match self.unregister_content_scripts(extension, ids.as_deref()) {
                    Ok(()) => ExtensionApiReply::Value(StructuredValue::Null),
                    Err(message) => ExtensionApiReply::Error { message },
                }
            }
            ScriptingApiCall::ExecuteScript(_)
            | ScriptingApiCall::InsertCss(_)
            | ScriptingApiCall::RemoveCss(_) => ExtensionApiReply::Error {
                message: "The browser answers this call from the tab registry.".to_owned(),
            },
        }
    }

    fn user_scripts(
        &self,
        caller: &ExtensionCaller,
        call: UserScriptsApiCall,
    ) -> ExtensionApiReply {
        if let Err(reply) = self.require_user_scripts(caller) {
            return reply;
        }
        let extension = caller.extension;
        match call {
            UserScriptsApiCall::Register { scripts } => {
                match self.register_user_scripts(extension, scripts) {
                    Ok(()) => ExtensionApiReply::Value(StructuredValue::Null),
                    Err(message) => ExtensionApiReply::Error { message },
                }
            }
            UserScriptsApiCall::GetScripts { ids } => {
                ExtensionApiReply::Value(StructuredValue::Array(
                    filter_scripts(self.registered_user_scripts(extension), ids.as_deref())
                        .iter()
                        .map(RegisteredUserScript::to_structured)
                        .collect(),
                ))
            }
            UserScriptsApiCall::Unregister { ids } => {
                match self.unregister_user_scripts(extension, ids.as_deref()) {
                    Ok(()) => ExtensionApiReply::Value(StructuredValue::Null),
                    Err(message) => ExtensionApiReply::Error { message },
                }
            }
            UserScriptsApiCall::Update { scripts } => {
                match self.update_user_scripts(extension, scripts) {
                    Ok(()) => ExtensionApiReply::Value(StructuredValue::Null),
                    Err(message) => ExtensionApiReply::Error { message },
                }
            }
            UserScriptsApiCall::ConfigureWorld { properties } => {
                match self.configure_user_script_world(extension, properties) {
                    Ok(count) => ExtensionApiReply::Value(count.into()),
                    Err(message) => ExtensionApiReply::Error { message },
                }
            }
            UserScriptsApiCall::GetWorldConfigurations => {
                ExtensionApiReply::Value(StructuredValue::Array(
                    self.user_script_worlds(extension)
                        .iter()
                        .map(WorldProperties::to_structured)
                        .collect(),
                ))
            }
            UserScriptsApiCall::ResetWorldConfiguration { world_id } => {
                match self.reset_user_script_world(extension, world_id.as_deref()) {
                    Ok(()) => ExtensionApiReply::Value(StructuredValue::Null),
                    Err(message) => ExtensionApiReply::Error { message },
                }
            }
            UserScriptsApiCall::Execute(_) => ExtensionApiReply::Error {
                message: "The browser answers this call from the tab registry.".to_owned(),
            },
        }
    }

    fn register_content_scripts(
        &self,
        extension: ExtensionId,
        scripts: Vec<RegisteredContentScript>,
    ) -> Result<(), String> {
        let package = self
            .registry
            .package(extension)
            .ok_or_else(|| "The extension is no longer installed.".to_owned())?;
        let mut incoming = Vec::with_capacity(scripts.len());
        let mut seen = BTreeSet::new();
        for script in scripts {
            let script = normalized_content_script(&package, script)?;
            if !seen.insert(script.id.clone()) {
                return Err(format!("Duplicate script ID '{}'", script.id));
            }
            incoming.push(script);
        }
        let mut all = self.registered_content_scripts(extension);
        for script in &incoming {
            if all.iter().any(|existing| existing.id == script.id) {
                return Err(format!("Duplicate script ID '{}'", script.id));
            }
        }
        all.extend(incoming);
        self.store_content_scripts(extension, all);
        Ok(())
    }

    fn update_content_scripts(
        &self,
        extension: ExtensionId,
        scripts: Vec<RegisteredContentScript>,
    ) -> Result<(), String> {
        let package = self
            .registry
            .package(extension)
            .ok_or_else(|| "The extension is no longer installed.".to_owned())?;
        let all = self.registered_content_scripts(extension);
        let mut incoming = Vec::with_capacity(scripts.len());
        let mut seen = BTreeSet::new();
        for script in scripts {
            if !seen.insert(script.id.clone()) {
                return Err(format!("Duplicate script ID '{}'", script.id));
            }
            let Some(existing) = all.iter().find(|existing| existing.id == script.id) else {
                return Err(format!(
                    "Script with ID '{}' does not exist or is not fully registered",
                    script.id
                ));
            };
            // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/scripting/scripting_api.cc — an update replaces the properties it names and keeps the rest.
            let merged = RegisteredContentScript {
                id: existing.id.clone(),
                matches: script.matches.or_else(|| existing.matches.clone()),
                exclude_matches: script
                    .exclude_matches
                    .or_else(|| existing.exclude_matches.clone()),
                include_globs: script
                    .include_globs
                    .or_else(|| existing.include_globs.clone()),
                exclude_globs: script
                    .exclude_globs
                    .or_else(|| existing.exclude_globs.clone()),
                js: script.js.or_else(|| existing.js.clone()),
                css: script.css.or_else(|| existing.css.clone()),
                all_frames: script.all_frames.or(existing.all_frames),
                match_origin_as_fallback: script
                    .match_origin_as_fallback
                    .or(existing.match_origin_as_fallback),
                run_at: script.run_at.or(existing.run_at),
                world: script.world.or(existing.world),
                persist_across_sessions: script
                    .persist_across_sessions
                    .or(existing.persist_across_sessions),
            };
            incoming.push(normalized_content_script(&package, merged)?);
        }
        let mut updated = all;
        for script in incoming {
            if let Some(slot) = updated.iter_mut().find(|existing| existing.id == script.id) {
                *slot = script;
            }
        }
        self.store_content_scripts(extension, updated);
        Ok(())
    }

    fn unregister_content_scripts(
        &self,
        extension: ExtensionId,
        ids: Option<&[String]>,
    ) -> Result<(), String> {
        let all = self.registered_content_scripts(extension);
        let Some(ids) = ids else {
            self.store_content_scripts(extension, Vec::new());
            return Ok(());
        };
        for id in ids {
            validate_script_id(id)?;
            if !all.iter().any(|script| script.id == *id) {
                return Err(format!("Nonexistent script ID '{id}'"));
            }
        }
        let remaining = all
            .into_iter()
            .filter(|script| !ids.contains(&script.id))
            .collect();
        self.store_content_scripts(extension, remaining);
        Ok(())
    }

    fn store_content_scripts(&self, extension: ExtensionId, scripts: Vec<RegisteredContentScript>) {
        let persisted: Vec<RegisteredContentScript> = scripts
            .iter()
            .filter(|script| script.persist_across_sessions.unwrap_or(true))
            .cloned()
            .collect();
        {
            let mut registrations = self
                .registrations
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if scripts.is_empty() {
                registrations.remove(&extension);
            } else {
                registrations.insert(extension, scripts);
            }
        }
        let mut prefs = self.prefs.lock().unwrap_or_else(PoisonError::into_inner);
        if persisted.is_empty() {
            prefs.registered_content_scripts.remove(&extension);
        } else {
            prefs
                .registered_content_scripts
                .insert(extension, persisted);
        }
        if let Err(error) = self.profile.save_extension_prefs(&prefs) {
            logging::warn!(
                target: "browser::extension",
                "could not persist the registered content scripts: {error}"
            );
        }
    }

    fn register_user_scripts(
        &self,
        extension: ExtensionId,
        scripts: Vec<RegisteredUserScript>,
    ) -> Result<(), String> {
        let package = self
            .registry
            .package(extension)
            .ok_or_else(|| "The extension is no longer installed.".to_owned())?;
        let mut incoming = Vec::with_capacity(scripts.len());
        let mut seen = BTreeSet::new();
        for script in scripts {
            let script = normalized_user_script(&package, script)?;
            if !seen.insert(script.id.clone()) {
                return Err(format!("Duplicate script ID '{}'", script.id));
            }
            incoming.push(script);
        }
        let mut all = self.registered_user_scripts(extension);
        for script in &incoming {
            if all.iter().any(|existing| existing.id == script.id) {
                return Err(format!("Duplicate script ID '{}'", script.id));
            }
        }
        all.extend(incoming);
        self.store_user_scripts(extension, all);
        Ok(())
    }

    fn update_user_scripts(
        &self,
        extension: ExtensionId,
        scripts: Vec<RegisteredUserScript>,
    ) -> Result<(), String> {
        let package = self
            .registry
            .package(extension)
            .ok_or_else(|| "The extension is no longer installed.".to_owned())?;
        let all = self.registered_user_scripts(extension);
        let mut incoming = Vec::with_capacity(scripts.len());
        let mut seen = BTreeSet::new();
        for script in scripts {
            if !seen.insert(script.id.clone()) {
                return Err(format!("Duplicate script ID '{}'", script.id));
            }
            let Some(existing) = all.iter().find(|existing| existing.id == script.id) else {
                return Err(format!(
                    "Script with ID '{}' does not exist or is not fully registered",
                    script.id
                ));
            };
            // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/user_scripts/user_scripts_api.cc — an update replaces the properties it names and keeps the rest.
            let merged = RegisteredUserScript {
                id: existing.id.clone(),
                matches: script.matches.or_else(|| existing.matches.clone()),
                exclude_matches: script
                    .exclude_matches
                    .or_else(|| existing.exclude_matches.clone()),
                include_globs: script
                    .include_globs
                    .or_else(|| existing.include_globs.clone()),
                exclude_globs: script
                    .exclude_globs
                    .or_else(|| existing.exclude_globs.clone()),
                js: script.js.or_else(|| existing.js.clone()),
                css: script.css.or_else(|| existing.css.clone()),
                all_frames: script.all_frames.or(existing.all_frames),
                match_origin_as_fallback: script
                    .match_origin_as_fallback
                    .or(existing.match_origin_as_fallback),
                run_at: script.run_at.or(existing.run_at),
                world: script.world.or(existing.world),
                world_id: script.world_id.or_else(|| existing.world_id.clone()),
            };
            incoming.push(normalized_user_script(&package, merged)?);
        }
        let mut updated = all;
        for script in incoming {
            if let Some(slot) = updated.iter_mut().find(|existing| existing.id == script.id) {
                *slot = script;
            }
        }
        self.store_user_scripts(extension, updated);
        Ok(())
    }

    fn unregister_user_scripts(
        &self,
        extension: ExtensionId,
        ids: Option<&[String]>,
    ) -> Result<(), String> {
        let all = self.registered_user_scripts(extension);
        let Some(ids) = ids else {
            self.store_user_scripts(extension, Vec::new());
            return Ok(());
        };
        for id in ids {
            validate_script_id(id)?;
            if !all.iter().any(|script| script.id == *id) {
                return Err(format!("Nonexistent script ID '{id}'"));
            }
        }
        let remaining = all
            .into_iter()
            .filter(|script| !ids.contains(&script.id))
            .collect();
        self.store_user_scripts(extension, remaining);
        Ok(())
    }

    fn store_user_scripts(&self, extension: ExtensionId, scripts: Vec<RegisteredUserScript>) {
        let mut prefs = self.prefs.lock().unwrap_or_else(PoisonError::into_inner);
        if scripts.is_empty() {
            prefs.registered_user_scripts.remove(&extension);
        } else {
            prefs.registered_user_scripts.insert(extension, scripts);
        }
        if let Err(error) = self.profile.save_extension_prefs(&prefs) {
            logging::warn!(
                target: "browser::extension",
                "could not persist the user scripts: {error}"
            );
        }
    }

    fn user_script_worlds(&self, extension: ExtensionId) -> Vec<WorldProperties> {
        self.prefs
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .user_script_worlds
            .get(&extension)
            .cloned()
            .unwrap_or_default()
    }

    fn configure_user_script_world(
        &self,
        extension: ExtensionId,
        properties: WorldProperties,
    ) -> Result<usize, String> {
        validate_world_id(properties.world_id.as_deref())?;
        let mut prefs = self.prefs.lock().unwrap_or_else(PoisonError::into_inner);
        let worlds = prefs.user_script_worlds.entry(extension).or_default();
        if let Some(slot) = worlds
            .iter_mut()
            .find(|world| world.world_id == properties.world_id)
        {
            *slot = properties;
        } else {
            worlds.push(properties);
        }
        let count = worlds.len();
        if let Err(error) = self.profile.save_extension_prefs(&prefs) {
            logging::warn!(
                target: "browser::extension",
                "could not persist the user script worlds: {error}"
            );
        }
        Ok(count)
    }

    fn reset_user_script_world(
        &self,
        extension: ExtensionId,
        world_id: Option<&str>,
    ) -> Result<(), String> {
        let world_id = world_id.filter(|world_id| !world_id.is_empty());
        validate_world_id(world_id)?;
        let mut prefs = self.prefs.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(worlds) = prefs.user_script_worlds.get_mut(&extension) {
            worlds.retain(|world| world.world_id.as_deref() != world_id);
        }
        if let Err(error) = self.profile.save_extension_prefs(&prefs) {
            logging::warn!(
                target: "browser::extension",
                "could not persist the user script worlds: {error}"
            );
        }
        Ok(())
    }

    #[must_use]
    pub(crate) fn test_enabled(&self) -> bool {
        self.test_enabled
    }

    #[must_use]
    pub(crate) fn subscribe_test_events(&self) -> broadcast::Receiver<ExtensionTestEvent> {
        self.test_events.subscribe()
    }

    pub(crate) fn configure_test(&self, config: ExtensionTestConfig) {
        self.test.set_config(config);
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/test/test_api.cc — a test message waits for the browser-side listener to answer; an absent listener answers with the empty string.
    pub(crate) fn reply_test_message(
        &self,
        id: u64,
        response: Option<String>,
        error: Option<String>,
    ) -> bool {
        let Some(pending) = self.test.remove_pending(id) else {
            return false;
        };
        let event = ExtensionApiEvent::Test(TestApiEvent::MessageResponse {
            request_id: id,
            response: response.map(StructuredValue::String),
            error,
        });
        let _delivered = self.broadcast(pending.extension, None, &event);
        true
    }

    pub(crate) fn send_test_message(
        &self,
        extension: ExtensionId,
        data: String,
        last_message: bool,
    ) -> bool {
        let event = ExtensionApiEvent::Test(TestApiEvent::Message { data, last_message });
        self.broadcast(extension, None, &event) != 0
    }

    // https://developer.chrome.com/docs/extensions/reference/api/runtime#method-openOptionsPage
    #[must_use]
    pub(crate) fn options_page(&self, extension: ExtensionId) -> Option<String> {
        let package = self.registry.package(extension)?;
        let manifest = package.manifest();
        manifest
            .options_ui
            .as_ref()
            .map(|ui| ui.page.clone())
            .or_else(|| manifest.options_page.clone())
    }

    #[must_use]
    pub(crate) fn next_id(&self) -> u64 {
        self.next_id.fetch_add(1, Ordering::Relaxed)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/runtime — a chrome.* call is answered from extension state the browser owns, never from a value the renderer names.
    pub(crate) fn dispatch(
        self: &Arc<Self>,
        caller: &ExtensionCaller,
        call: ExtensionApiCall,
    ) -> ExtensionApiReply {
        if caller.kind.is_content_script() && !content_script_allows(&call) {
            return ExtensionApiReply::Error {
                message: "This API is not available to content scripts.".to_owned(),
            };
        }
        match call {
            ExtensionApiCall::Runtime(call) => self.runtime(caller, call),
            ExtensionApiCall::Storage(call) => self.storage(caller, call),
            ExtensionApiCall::I18n(call) => self.i18n(caller, call),
            ExtensionApiCall::Alarms(call) => self.alarms(caller, call),
            ExtensionApiCall::Permissions(call) => self.permissions(caller, call),
            ExtensionApiCall::DeclarativeNetRequest(call) => {
                self.declarative_net_request(caller, call)
            }
            ExtensionApiCall::Tabs(call) => self.tabs(caller, call),
            ExtensionApiCall::Action(call) => self.action(caller, call),
            ExtensionApiCall::Notifications(call) => self.notifications(caller, call),
            ExtensionApiCall::Scripting(call) => self.scripting(caller, call),
            ExtensionApiCall::UserScripts(call) => self.user_scripts(caller, call),
            // https://developer.chrome.com/docs/extensions/reference/api/offscreen — the browser owns the hidden document, so the surface dispatches it where it can reach the tab registry.
            ExtensionApiCall::Offscreen(_) => ExtensionApiReply::Error {
                message: "The offscreen API is not available in this context.".to_owned(),
            },
            ExtensionApiCall::Debugger(call) => self.debugger(caller, call),
            ExtensionApiCall::WebNavigation(call) => self.web_navigation_api(caller, call),
            ExtensionApiCall::Cookies(call) => self.cookies_api(caller, call),
            ExtensionApiCall::TabGroups(call) => self.tab_groups_api(caller, call),
            // https://developer.chrome.com/docs/extensions/reference/api/windows — windows need the tab registry, so the link answers them before this point.
            ExtensionApiCall::Windows(_) => ExtensionApiReply::Error {
                message: "The windows API needs a browser tab surface.".to_owned(),
            },
            ExtensionApiCall::ExtensionNamespace(call) => Self::extension_namespace(&call),
            ExtensionApiCall::Commands(call) => self.commands(caller, &call),
            ExtensionApiCall::Test(call) => self.test(caller, call),
        }
    }

    // https://developer.chrome.com/docs/extensions/reference/api/commands#method-getAll — the manifest names each command, and an embedder without extension keyboard shortcuts reports an empty active shortcut.
    fn commands(&self, caller: &ExtensionCaller, call: &CommandsApiCall) -> ExtensionApiReply {
        let Some(package) = self.registry.package(caller.extension) else {
            return ExtensionApiReply::Error {
                message: "Extension context invalidated.".to_owned(),
            };
        };
        match call {
            CommandsApiCall::GetAll => {
                let commands = package
                    .manifest()
                    .commands
                    .iter()
                    .map(|(name, command)| {
                        CommandInfo {
                            name: name.clone(),
                            description: command
                                .description
                                .as_ref()
                                .map_or_else(String::new, |description| {
                                    description.resolve(package.messages())
                                }),
                            shortcut: String::new(),
                            global: false,
                        }
                        .to_structured()
                    })
                    .collect();
                ExtensionApiReply::Value(StructuredValue::Array(commands))
            }
        }
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-sendMessage — the message reaches the addressed tab's content scripts; the browser keeps the reply pending.
    fn tabs(&self, caller: &ExtensionCaller, call: TabsApiCall) -> ExtensionApiReply {
        match call {
            TabsApiCall::SendMessage {
                tab_id,
                message,
                options,
            } => self.tabs_send_message(caller, tab_id, message, &options),
            TabsApiCall::Connect {
                tab_id,
                name,
                frame_id,
                document_id,
            } => self.tabs_connect(caller, tab_id, name, frame_id, document_id),
            TabsApiCall::Group { options } => self.tabs_group(&options),
            TabsApiCall::Ungroup { tab_ids } => self.tabs_ungroup(&tab_ids),
            TabsApiCall::Move {
                tab_ids,
                properties,
            } => self.tabs_move(caller, &tab_ids, &properties),
            TabsApiCall::Get { .. }
            | TabsApiCall::GetCurrent
            | TabsApiCall::Query { .. }
            | TabsApiCall::Create { .. }
            | TabsApiCall::Update { .. }
            | TabsApiCall::Remove { .. }
            | TabsApiCall::Reload { .. }
            | TabsApiCall::CaptureVisibleTab { .. }
            | TabsApiCall::GetZoom { .. } => ExtensionApiReply::Error {
                message: "Extension context invalidated.".to_owned(),
            },
        }
    }

    fn extension_namespace(call: &ExtensionNamespaceApiCall) -> ExtensionApiReply {
        match call {
            ExtensionNamespaceApiCall::IsAllowedFileSchemeAccess
            | ExtensionNamespaceApiCall::IsAllowedIncognitoAccess => {
                ExtensionApiReply::Value(StructuredValue::Bool(false))
            }
        }
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-group — every grouped tab must be in the group's window, and a new group starts at its first tab.
    fn tabs_group(&self, options: &TabGroupOptions) -> ExtensionApiReply {
        if options.tab_ids.is_empty() {
            return ExtensionApiReply::Error {
                message: "No tabs were passed to tabs.group".to_owned(),
            };
        }
        let mut tabs = Vec::with_capacity(options.tab_ids.len());
        for tab_id in &options.tab_ids {
            let Some(raw) = u64::try_from(*tab_id).ok() else {
                return Self::no_tab(*tab_id);
            };
            let id = TabId::new(raw);
            let Some(snapshot) = self.tabs.snapshot(id) else {
                return Self::no_tab(*tab_id);
            };
            if let Some(window_id) = options.create_properties.as_ref().and_then(|p| p.window_id)
                && snapshot.window_id != window_id
            {
                return Self::no_tab(*tab_id);
            }
            tabs.push((id, snapshot));
        }
        let window_id = tabs[0].1.window_id;
        if tabs
            .iter()
            .any(|(_, snapshot)| snapshot.window_id != window_id)
        {
            return ExtensionApiReply::Error {
                message: "Tabs can only be grouped in the same window.".to_owned(),
            };
        }
        let mut created = None;
        let group_id = if let Some(group_id) = options.group_id {
            let Ok(group) = self.tab_groups_get(group_id) else {
                return ExtensionApiReply::Error {
                    message: format!("No group with id: {group_id}."),
                };
            };
            if group.window_id != window_id {
                return ExtensionApiReply::Error {
                    message: "Tabs can only be grouped in the same window.".to_owned(),
                };
            }
            group_id
        } else {
            let index = tabs
                .iter()
                .map(|(_, snapshot)| snapshot.index)
                .min()
                .unwrap_or(0);
            let group = self
                .tab_groups
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .create(window_id, index);
            let group_id = group.id;
            created = Some(group);
            group_id
        };
        let ids: Vec<TabId> = tabs.iter().map(|(id, _)| *id).collect();
        if let Err(error) = self.tabs.set_group(&ids, group_id) {
            return ExtensionApiReply::Error {
                message: error.to_string(),
            };
        }
        if let Some(group) = created {
            self.broadcast_tab_group(TabGroupsApiEvent::Created { group });
        }
        ExtensionApiReply::Value(StructuredValue::Number(id_number(group_id)))
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-ungroup — the last tab leaving a group removes it.
    fn tabs_ungroup(&self, tab_ids: &[i64]) -> ExtensionApiReply {
        let mut groups = BTreeSet::new();
        for tab_id in tab_ids {
            let Some(raw) = u64::try_from(*tab_id).ok() else {
                return Self::no_tab(*tab_id);
            };
            let id = TabId::new(raw);
            let Some(snapshot) = self.tabs.snapshot(id) else {
                return Self::no_tab(*tab_id);
            };
            if snapshot.group_id != -1 {
                groups.insert(snapshot.group_id);
            }
            if let Err(error) = self.tabs.set_group(&[id], -1) {
                return ExtensionApiReply::Error {
                    message: error.to_string(),
                };
            }
        }
        for group_id in groups {
            if !self.tabs.tabs_in_group(group_id).is_empty() {
                continue;
            }
            if let Some(group) = self
                .tab_groups
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(group_id)
            {
                self.broadcast_tab_group(TabGroupsApiEvent::Removed { group });
            }
        }
        ExtensionApiReply::Value(StructuredValue::Null)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-move
    fn tabs_move(
        &self,
        caller: &ExtensionCaller,
        tab_ids: &[i64],
        properties: &TabMoveProperties,
    ) -> ExtensionApiReply {
        let mut ids = Vec::with_capacity(tab_ids.len());
        let mut window_id = properties.window_id;
        for tab_id in tab_ids {
            let Some(raw) = u64::try_from(*tab_id).ok() else {
                return Self::no_tab(*tab_id);
            };
            let id = TabId::new(raw);
            let Some(snapshot) = self.tabs.snapshot(id) else {
                return Self::no_tab(*tab_id);
            };
            window_id.get_or_insert(snapshot.window_id);
            ids.push(id);
        }
        let Some(window_id) = window_id else {
            return ExtensionApiReply::Value(StructuredValue::Null);
        };
        match self.tabs.move_tabs(&ids, window_id, properties.index) {
            Ok(snapshots) => {
                let views: Vec<StructuredValue> = snapshots
                    .iter()
                    .map(|snapshot| {
                        self.tab_snapshot_view(caller.extension, snapshot)
                            .to_structured()
                    })
                    .collect();
                if tab_ids.len() == 1 {
                    views
                        .into_iter()
                        .next()
                        .map_or_else(|| Self::no_tab(tab_ids[0]), ExtensionApiReply::Value)
                } else {
                    ExtensionApiReply::Value(StructuredValue::Array(views))
                }
            }
            Err(error) => ExtensionApiReply::Error {
                message: error.to_string(),
            },
        }
    }

    fn no_tab(tab_id: i64) -> ExtensionApiReply {
        ExtensionApiReply::Error {
            message: format!("No tab with id: {tab_id}."),
        }
    }

    fn tabs_send_message(
        &self,
        caller: &ExtensionCaller,
        tab_id: i64,
        message: StructuredValue,
        options: &TabMessageOptions,
    ) -> ExtensionApiReply {
        if self.registry.package(caller.extension).is_none() {
            return ExtensionApiReply::Error {
                message: "Extension context invalidated.".to_owned(),
            };
        }
        let Ok(raw) = u64::try_from(tab_id) else {
            return ExtensionApiReply::Error {
                message: format!("No tab with id: {tab_id}."),
            };
        };
        let tab = TabId::new(raw);
        let frame = options.frame_id.map(renderer::FrameId::new);
        let request_id = self.next_id();
        let event = ExtensionApiEvent::Runtime(RuntimeApiEvent::Message {
            request_id,
            message,
            sender: self.sender(caller),
        });
        let delivered = self
            .hub
            .broadcast_in_tab(caller.extension, tab, frame, &event);
        if delivered == 0 {
            return ExtensionApiReply::Error {
                message: RECEIVING_END_DOES_NOT_EXIST.to_owned(),
            };
        }
        self.messages
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                request_id,
                PendingMessage {
                    extension: caller.extension,
                    source: caller.assignment,
                    remaining: delivered,
                    reply: PendingReply::Api,
                },
            );
        ExtensionApiReply::Pending(request_id)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-connect — the source port reaches the content scripts of the addressed tab.
    fn tabs_connect(
        &self,
        caller: &ExtensionCaller,
        tab_id: i64,
        name: Option<String>,
        frame_id: Option<u64>,
        _document_id: Option<String>,
    ) -> ExtensionApiReply {
        if self.registry.package(caller.extension).is_none() {
            return ExtensionApiReply::Error {
                message: "Extension context invalidated.".to_owned(),
            };
        }
        let Ok(raw) = u64::try_from(tab_id) else {
            return ExtensionApiReply::Error {
                message: format!("No tab with id: {tab_id}."),
            };
        };
        let tab = TabId::new(raw);
        let frame = frame_id.map(renderer::FrameId::new);
        let source = self.next_id();
        let target = self.next_id();
        let connection = self.next_id();
        {
            let mut ports = self.ports.lock().unwrap_or_else(PoisonError::into_inner);
            ports.endpoints.insert(
                source,
                PortEndpoint {
                    owner: caller.assignment,
                    role: PortRole::Source,
                    connection,
                },
            );
            ports.endpoints.insert(
                target,
                PortEndpoint {
                    owner: caller.assignment,
                    role: PortRole::Target,
                    connection,
                },
            );
            ports.connections.insert(
                connection,
                PortConnection {
                    extension: caller.extension,
                    source,
                    target,
                },
            );
        }
        let event = ExtensionApiEvent::Runtime(RuntimeApiEvent::PortConnect {
            endpoint: target,
            name,
            sender: self.sender(caller),
        });
        let delivered = self
            .hub
            .broadcast_in_tab(caller.extension, tab, frame, &event);
        if delivered == 0 {
            self.disconnect_port(source);
            return ExtensionApiReply::Error {
                message: RECEIVING_END_DOES_NOT_EXIST.to_owned(),
            };
        }
        ExtensionApiReply::Value(StructuredValue::from(source))
    }

    // https://developer.chrome.com/docs/extensions/reference/api/action — the badge, icon, title, popup and enabled state are per-tab values layered over global values.
    fn action(&self, caller: &ExtensionCaller, call: ActionApiCall) -> ExtensionApiReply {
        let extension = caller.extension;
        let Some(package) = self.registry.package(extension) else {
            return ExtensionApiReply::Error {
                message: "Extension context invalidated.".to_owned(),
            };
        };
        if package.manifest().action.is_none() {
            return ExtensionApiReply::Error {
                message: "This extension has no action specified.".to_owned(),
            };
        }
        let tab_of =
            |tab_id: Option<i64>| tab_id.and_then(|id| u64::try_from(id).ok()).map(TabId::new);
        match call {
            ActionApiCall::SetBadgeText { tab_id, text } => {
                self.set_action_badge_text(extension, tab_of(tab_id), text)
            }
            ActionApiCall::GetBadgeText { tab_id } => ExtensionApiReply::Value(
                StructuredValue::String(self.action_view(extension, tab_of(tab_id)).badge_text),
            ),
            ActionApiCall::SetBadgeBackgroundColor { tab_id, color } => {
                self.set_action_color(extension, tab_of(tab_id), color, false)
            }
            ActionApiCall::GetBadgeBackgroundColor { tab_id } => {
                let color = self
                    .action_view(extension, tab_of(tab_id))
                    .badge_background_color
                    .unwrap_or([0, 0, 0, 0]);
                ExtensionApiReply::Value(color_value(color))
            }
            ActionApiCall::SetBadgeTextColor { tab_id, color } => {
                self.set_action_color(extension, tab_of(tab_id), color, true)
            }
            ActionApiCall::GetBadgeTextColor { tab_id } => {
                let color = self
                    .action_view(extension, tab_of(tab_id))
                    .badge_text_color
                    .unwrap_or([0, 0, 0, 0]);
                ExtensionApiReply::Value(color_value(color))
            }
            ActionApiCall::SetIcon { tab_id, icon } => {
                self.actions.set_icon(extension, tab_of(tab_id), icon);
                ExtensionApiReply::Value(StructuredValue::Null)
            }
            ActionApiCall::SetTitle { tab_id, title } => {
                self.actions.set_title(extension, tab_of(tab_id), title);
                ExtensionApiReply::Value(StructuredValue::Null)
            }
            ActionApiCall::GetTitle { tab_id } => {
                ExtensionApiReply::Value(StructuredValue::String(
                    self.action_view(extension, tab_of(tab_id))
                        .title
                        .unwrap_or_default(),
                ))
            }
            ActionApiCall::SetPopup { tab_id, popup } => {
                self.set_action_popup(extension, tab_of(tab_id), &popup)
            }
            ActionApiCall::GetPopup { tab_id } => {
                ExtensionApiReply::Value(StructuredValue::String(
                    self.action_view(extension, tab_of(tab_id))
                        .popup
                        .unwrap_or_default(),
                ))
            }
            ActionApiCall::Enable { tab_id } => {
                self.actions.set_enabled(extension, tab_of(tab_id), true);
                ExtensionApiReply::Value(StructuredValue::Null)
            }
            ActionApiCall::Disable { tab_id } => {
                self.actions.set_enabled(extension, tab_of(tab_id), false);
                ExtensionApiReply::Value(StructuredValue::Null)
            }
            ActionApiCall::IsEnabled { tab_id } => ExtensionApiReply::Value(StructuredValue::Bool(
                self.action_view(extension, tab_of(tab_id)).enabled,
            )),
            ActionApiCall::GetUserSettings => {
                let mut settings = BTreeMap::new();
                settings.insert("isOnToolbar".to_owned(), StructuredValue::Bool(true));
                ExtensionApiReply::Value(StructuredValue::Object(settings))
            }
            // https://developer.chrome.com/docs/extensions/reference/api/action#method-openPopup — only the browser can open a tab, so the tab service answers this call.
            ActionApiCall::OpenPopup { .. } => ExtensionApiReply::Error {
                message: "Could not find an active browser window.".to_owned(),
            },
        }
    }

    // https://developer.chrome.com/docs/extensions/reference/api/notifications — the browser keeps the notifications it was asked to show; an embedder decides how to present them.
    fn notifications(
        &self,
        caller: &ExtensionCaller,
        call: NotificationsApiCall,
    ) -> ExtensionApiReply {
        let extension = caller.extension;
        match call {
            NotificationsApiCall::GetPermissionLevel => {
                let granted = self
                    .registry
                    .stored(extension)
                    .is_some_and(|stored| stored.granted.allows_api(Permission::Notifications));
                ExtensionApiReply::Value(StructuredValue::String(
                    if granted { "granted" } else { "denied" }.to_owned(),
                ))
            }
            NotificationsApiCall::Create {
                notification_id,
                options,
            } => {
                if let Err(reply) = self.require(extension, Permission::Notifications) {
                    return reply;
                }
                if let Err(message) = validate_notification(&options) {
                    return ExtensionApiReply::Error { message };
                }
                let notification_id = notification_id
                    .filter(|id| !id.is_empty())
                    .unwrap_or_else(|| format!("notification-{}", self.next_id()));
                self.notifications
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert((extension, notification_id.clone()), options);
                ExtensionApiReply::Value(StructuredValue::String(notification_id))
            }
            NotificationsApiCall::Clear { notification_id } => {
                if let Err(reply) = self.require(extension, Permission::Notifications) {
                    return reply;
                }
                let removed = self
                    .notifications
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&(extension, notification_id))
                    .is_some();
                ExtensionApiReply::Value(StructuredValue::Bool(removed))
            }
        }
    }

    fn set_action_badge_text(
        &self,
        extension: ExtensionId,
        tab: Option<TabId>,
        text: Option<String>,
    ) -> ExtensionApiReply {
        let text = text.unwrap_or_default();
        let size = text.len();
        if size > 100 {
            return ExtensionApiReply::Error {
                message: format!(
                    "Badge text size is {size} bytes which exceeds the limit of 100 bytes."
                ),
            };
        }
        self.actions.set_badge_text(extension, tab, text);
        ExtensionApiReply::Value(StructuredValue::Null)
    }

    fn set_action_color(
        &self,
        extension: ExtensionId,
        tab: Option<TabId>,
        color: ActionColor,
        text_color: bool,
    ) -> ExtensionApiReply {
        let Some(color) = action_color(color) else {
            return invalid_color();
        };
        if text_color {
            if color[3] == 0 {
                return invalid_color();
            }
            self.actions.set_badge_text_color(extension, tab, color);
        } else {
            self.actions
                .set_badge_background_color(extension, tab, color);
        }
        ExtensionApiReply::Value(StructuredValue::Null)
    }

    fn set_action_popup(
        &self,
        extension: ExtensionId,
        tab: Option<TabId>,
        popup: &str,
    ) -> ExtensionApiReply {
        let popup = if popup.is_empty() {
            String::new()
        } else {
            let resolved = extension_url(extension, popup);
            let Ok(url) = Url::parse(&resolved) else {
                return invalid_popup();
            };
            if url.scheme() != "chrome-extension"
                || url.host_str() != Some(extension.host().as_str())
            {
                return invalid_popup();
            }
            resolved
        };
        self.actions.set_popup(extension, tab, popup);
        ExtensionApiReply::Value(StructuredValue::Null)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest — the namespace exists only when the manifest grants one of the two DNR permissions, but the browser checks the grant on every call
    fn declarative_net_request(
        &self,
        caller: &ExtensionCaller,
        call: DeclarativeNetRequestApiCall,
    ) -> ExtensionApiReply {
        if let Err(reply) = self.require_declarative_net_request(caller.extension) {
            return reply;
        }
        let extension = caller.extension;
        match call {
            DeclarativeNetRequestApiCall::UpdateDynamicRules(options) => {
                self.update_dnr_rules(extension, dnr::RulesetKind::Dynamic, &options)
            }
            DeclarativeNetRequestApiCall::GetDynamicRules { rule_ids } => {
                self.get_dnr_rules(extension, dnr::RulesetKind::Dynamic, rule_ids.as_deref())
            }
            DeclarativeNetRequestApiCall::UpdateSessionRules(options) => {
                self.update_dnr_rules(extension, dnr::RulesetKind::Session, &options)
            }
            DeclarativeNetRequestApiCall::GetSessionRules { rule_ids } => {
                self.get_dnr_rules(extension, dnr::RulesetKind::Session, rule_ids.as_deref())
            }
            DeclarativeNetRequestApiCall::UpdateEnabledRulesets(options) => {
                let result = self.registry.update_enabled_rulesets(
                    extension,
                    &options.enable_ruleset_ids,
                    &options.disable_ruleset_ids,
                );
                match result {
                    Ok(()) => ExtensionApiReply::Value(StructuredValue::Null),
                    Err(error) => ExtensionApiReply::Error {
                        message: error.enabled_rulesets_message(),
                    },
                }
            }
            DeclarativeNetRequestApiCall::GetEnabledRulesets => {
                match self.registry.enabled_static_rulesets(extension) {
                    Ok(rulesets) => ExtensionApiReply::Value(StructuredValue::Array(
                        rulesets.into_iter().map(StructuredValue::String).collect(),
                    )),
                    Err(error) => ExtensionApiReply::Error {
                        message: error.api_message(),
                    },
                }
            }
            DeclarativeNetRequestApiCall::UpdateStaticRules(options) => {
                let disable = rule_ids(&options.disable_rule_ids);
                let enable = rule_ids(&options.enable_rule_ids);
                match self.registry.update_static_rules(
                    extension,
                    &options.ruleset_id,
                    &disable,
                    &enable,
                ) {
                    Ok(()) => ExtensionApiReply::Value(StructuredValue::Null),
                    Err(error) => ExtensionApiReply::Error {
                        message: error.api_message(),
                    },
                }
            }
            DeclarativeNetRequestApiCall::GetDisabledRuleIds { ruleset_id } => {
                match self.registry.disabled_rule_ids(extension, &ruleset_id) {
                    Ok(ids) => ExtensionApiReply::Value(StructuredValue::Array(
                        ids.iter()
                            .map(|id| StructuredValue::Number(f64::from(id.get())))
                            .collect(),
                    )),
                    Err(error) => ExtensionApiReply::Error {
                        message: error.api_message(),
                    },
                }
            }
            DeclarativeNetRequestApiCall::GetAvailableStaticRuleCount => {
                match self.registry.available_static_rule_count(extension) {
                    Ok(count) => ExtensionApiReply::Value(StructuredValue::Number(f64::from(
                        u32::try_from(count).expect("a static rule count fits in u32"),
                    ))),
                    Err(error) => ExtensionApiReply::Error {
                        message: error.api_message(),
                    },
                }
            }
            DeclarativeNetRequestApiCall::IsRegexSupported(options) => is_regex_supported(&options),
            DeclarativeNetRequestApiCall::TestMatchOutcome(request) => {
                self.test_match_outcome(extension, request)
            }
            DeclarativeNetRequestApiCall::SetExtensionActionOptions(options) => {
                // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/declarative_net_request_api.cc;l=729 — a tab update cannot land without the action count shown as badge text, and this browser has no action badge to update
                if options.tab_update.is_some() {
                    return ExtensionApiReply::Error {
                        message:
                            "Cannot increment action count unless displaying action count as badge text."
                                .to_owned(),
                    };
                }
                ExtensionApiReply::Value(StructuredValue::Null)
            }
        }
    }

    fn require_declarative_net_request(
        &self,
        extension: ExtensionId,
    ) -> Result<(), ExtensionApiReply> {
        match self.registry.stored(extension) {
            Some(stored)
                if stored.granted.allows_api(Permission::DeclarativeNetRequest)
                    || stored
                        .granted
                        .allows_api(Permission::DeclarativeNetRequestWithHostAccess) =>
            {
                Ok(())
            }
            Some(_) => Err(ExtensionApiReply::Error {
                message: "You do not have permission to use this function.".to_owned(),
            }),
            None => Err(ExtensionApiReply::Error {
                message: "Extension context invalidated.".to_owned(),
            }),
        }
    }

    fn update_dnr_rules(
        &self,
        extension: ExtensionId,
        kind: dnr::RulesetKind,
        options: &UpdateRuleOptions,
    ) -> ExtensionApiReply {
        let mut values: Vec<serde_json::Value> = options
            .add_rules
            .iter()
            .map(StructuredValue::to_json)
            .collect();
        let add = match parse_dnr_rules(kind, extension, &mut values) {
            Ok(add) => add,
            Err(message) => return ExtensionApiReply::Error { message },
        };
        let remove = rule_ids(&options.remove_rule_ids);
        let result = match kind {
            dnr::RulesetKind::Dynamic => {
                self.registry.update_dynamic_rules(extension, &remove, add)
            }
            dnr::RulesetKind::Session => {
                self.registry.update_session_rules(extension, &remove, add)
            }
            dnr::RulesetKind::Static => unreachable!("static rulesets are updated by id"),
        };
        match result {
            Ok(()) => ExtensionApiReply::Value(StructuredValue::Null),
            Err(error) => ExtensionApiReply::Error {
                message: error.api_message(),
            },
        }
    }

    fn get_dnr_rules(
        &self,
        extension: ExtensionId,
        kind: dnr::RulesetKind,
        rule_ids: Option<&[u32]>,
    ) -> ExtensionApiReply {
        let rules = match kind {
            dnr::RulesetKind::Dynamic => self.registry.get_dynamic_rules(extension),
            dnr::RulesetKind::Session => self.registry.get_session_rules(extension),
            dnr::RulesetKind::Static => unreachable!("static rulesets are listed by id"),
        };
        match rules {
            Ok(rules) => ExtensionApiReply::Value(StructuredValue::Array(
                rules
                    .iter()
                    .filter(|rule| {
                        rule_ids
                            .as_ref()
                            .is_none_or(|ids| ids.contains(&rule.id().get()))
                    })
                    .map(|rule| StructuredValue::from_json(&rule.to_value()))
                    .collect(),
            )),
            Err(error) => ExtensionApiReply::Error {
                message: error.api_message(),
            },
        }
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#method-testMatchOutcome
    fn test_match_outcome(
        &self,
        extension: ExtensionId,
        request: TestMatchRequest,
    ) -> ExtensionApiReply {
        // https://chromium.googlesource.com/chromium/src/+/main/extensions/common/api/declarative_net_request.webidl — "non-http" is internal to the matcher and is not one of the API's RequestMethod values
        if request.method == Method::NonHttp {
            return ExtensionApiReply::Error {
                message: "Invalid test request method.".to_owned(),
            };
        }
        let url = match Url::parse(&request.url) {
            Ok(url) if !url.cannot_be_a_base() => url,
            _ => {
                return ExtensionApiReply::Error {
                    message: "Invalid test request URL.".to_owned(),
                };
            }
        };
        let initiator = match request.initiator {
            None => None,
            Some(initiator) => match Url::parse(&initiator) {
                Ok(url) if !url.cannot_be_a_base() => Some(url),
                _ => {
                    return ExtensionApiReply::Error {
                        message: "Invalid test request initiator.".to_owned(),
                    };
                }
            },
        };
        // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/declarative_net_request_api.cc;l=575 — a tab id below zero is not a tab
        if request.tab_id.is_some_and(|tab_id| tab_id < 0) {
            return ExtensionApiReply::Error {
                message: "Invalid test request tab ID.".to_owned(),
            };
        }
        let top_url = match request.top_url {
            None => None,
            Some(top_url) => match Url::parse(&top_url) {
                Ok(url) if !url.cannot_be_a_base() => Some(url),
                _ => {
                    return ExtensionApiReply::Error {
                        message: "Invalid test request top URL.".to_owned(),
                    };
                }
            },
        };
        let mut dnr_request = dnr::Request::new(url, request.method, request.resource_type);
        if let Some(initiator) = initiator {
            dnr_request = dnr_request.initiator(initiator);
        }
        if let Some(top_url) = top_url {
            dnr_request = dnr_request.top_frame(top_url);
        }
        if let Some(tab_id) = request.tab_id {
            dnr_request = dnr_request.tab_id(tab_id);
        }
        let response_headers = request.response_headers.map(|headers| {
            dnr::ResponseHeaders::from_pairs(headers.into_iter().flat_map(|(name, values)| {
                values.into_iter().map(move |value| (name.clone(), value))
            }))
        });
        match self
            .registry
            .test_match_outcome(extension, &dnr_request, response_headers.as_ref())
        {
            Ok(matched) => ExtensionApiReply::Value(StructuredValue::from_json(&json!({
                "matchedRules": matched
                    .iter()
                    .map(|rule| json!({
                        "ruleId": rule.rule.get(),
                        "rulesetId": rule.ruleset.as_str(),
                    }))
                    .collect::<Vec<_>>(),
            }))),
            Err(error) => ExtensionApiReply::Error {
                message: error.api_message(),
            },
        }
    }

    // https://developer.chrome.com/docs/extensions/reference/api/test
    fn test(&self, caller: &ExtensionCaller, call: TestApiCall) -> ExtensionApiReply {
        if !self.test_enabled {
            return ExtensionApiReply::Error {
                message: "The chrome.test namespace is only available in tests.".to_owned(),
            };
        }
        match call {
            TestApiCall::IsEnabled => ExtensionApiReply::Value(StructuredValue::Bool(true)),
            TestApiCall::GetConfig => ExtensionApiReply::Value(self.test.config().to_structured()),
            TestApiCall::NotifyPass { message } => {
                let _ = self.test_events.send(ExtensionTestEvent::Result {
                    passed: true,
                    message,
                });
                ExtensionApiReply::Value(StructuredValue::Null)
            }
            TestApiCall::NotifyFail { message } => {
                let _ = self.test_events.send(ExtensionTestEvent::Result {
                    passed: false,
                    message: Some(message),
                });
                ExtensionApiReply::Value(StructuredValue::Null)
            }
            TestApiCall::SendMessage { message } => {
                let request_id = self.next_id();
                self.test.insert_pending(request_id, caller.extension);
                let _ = self.test_events.send(ExtensionTestEvent::Message {
                    id: request_id,
                    message,
                });
                ExtensionApiReply::Pending(request_id)
            }
            TestApiCall::Log { message } => {
                let _ = self.test_events.send(ExtensionTestEvent::Log { message });
                ExtensionApiReply::Value(StructuredValue::Null)
            }
            TestApiCall::SendScriptResult { result } => {
                let _ = self
                    .test_events
                    .send(ExtensionTestEvent::ScriptResult { result });
                ExtensionApiReply::Value(StructuredValue::Null)
            }
            TestApiCall::NotifyTestStarted { test_name } => {
                let _ = self.test_events.send(ExtensionTestEvent::TestStarted {
                    test_name: test_name.clone(),
                });
                let event = ExtensionApiEvent::Test(TestApiEvent::TestStarted { test_name });
                let _delivered = self.broadcast(caller.extension, Some(caller.assignment), &event);
                ExtensionApiReply::Value(StructuredValue::Null)
            }
            TestApiCall::NotifyTestFinished {
                test_name,
                passed,
                remaining_tests,
                assertion_description,
                message,
            } => {
                let _ = self.test_events.send(ExtensionTestEvent::TestFinished {
                    test_name: test_name.clone(),
                    passed,
                    remaining_tests,
                    assertion_description: assertion_description.clone(),
                    message: message.clone(),
                });
                let event = ExtensionApiEvent::Test(TestApiEvent::TestFinished {
                    test_name,
                    passed,
                    remaining_tests,
                    assertion_description,
                    message,
                });
                let _delivered = self.broadcast(caller.extension, Some(caller.assignment), &event);
                ExtensionApiReply::Value(StructuredValue::Null)
            }
        }
    }

    fn runtime(&self, caller: &ExtensionCaller, call: RuntimeApiCall) -> ExtensionApiReply {
        let Some(package) = self.registry.package(caller.extension) else {
            return ExtensionApiReply::Error {
                message: "Extension context invalidated.".to_owned(),
            };
        };
        match call {
            RuntimeApiCall::GetPlatformInfo => ExtensionApiReply::Value(platform_info()),
            RuntimeApiCall::GetManifest => {
                ExtensionApiReply::Value(StructuredValue::from_json(package.manifest_value()))
            }
            RuntimeApiCall::GetUrl { path } => ExtensionApiReply::Value(StructuredValue::String(
                extension_url(caller.extension, &path),
            )),
            RuntimeApiCall::SetUninstallUrl { url } => {
                self.set_uninstall_url(caller.extension, url)
            }
            RuntimeApiCall::SendMessage { message } => self.send_message(caller, message),
            RuntimeApiCall::SendResponse {
                request_id,
                response,
                handled,
            } => self.send_response(caller, request_id, response, handled),
            RuntimeApiCall::Connect { name } => self.connect(caller, name),
            RuntimeApiCall::PostPortMessage { endpoint, message } => {
                self.post_port_message(caller, endpoint, message)
            }
            RuntimeApiCall::DisconnectPort { endpoint } => {
                self.disconnect_port(endpoint);
                ExtensionApiReply::Value(StructuredValue::Null)
            }
            RuntimeApiCall::TakeStartupEvents => {
                let events = self.startup_events_for(caller);
                ExtensionApiReply::Value(StructuredValue::Array(
                    events
                        .iter()
                        .map(|event| StructuredValue::from_json(&event.to_json()))
                        .collect(),
                ))
            }
            // https://chromium.googlesource.com/chromium/src/+/main/extensions/docs/events.md — every extension context reports its listeners; a worker's are persisted so they can wake it, a page's route runtime.connect and runtime.sendMessage to it
            RuntimeApiCall::ListenerRegistered { event, added } => {
                match caller.kind {
                    ExtensionContextKind::ServiceWorker => {
                        self.set_service_worker_listener(caller.extension, event, added);
                    }
                    ExtensionContextKind::Document => {
                        self.hub
                            .set_listener(caller.extension, caller.assignment, event, added);
                    }
                    // https://developer.chrome.com/docs/extensions/develop/concepts/messaging — runtime.connect and runtime.sendMessage never reach a content script
                    ExtensionContextKind::ContentScript => {
                        return ExtensionApiReply::Error {
                            message: "Listener registration is only available in the extension's service worker and pages."
                                .to_owned(),
                        };
                    }
                }
                ExtensionApiReply::Value(StructuredValue::Null)
            }
            RuntimeApiCall::OpenOptionsPage => ExtensionApiReply::Error {
                message: "openOptionsPage is handled by the browser tab surface.".to_owned(),
            },
            RuntimeApiCall::Reload => ExtensionApiReply::Error {
                message: "reload is handled by the browser tab surface.".to_owned(),
            },
        }
    }

    fn set_uninstall_url(&self, extension: ExtensionId, url: Option<String>) -> ExtensionApiReply {
        let mut urls = self
            .uninstall_urls
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match url {
            None => {
                urls.remove(&extension);
            }
            Some(url) => {
                if Url::parse(&url).is_err() {
                    return ExtensionApiReply::Error {
                        message: "Invalid value for argument 1. Property 'url': Invalid URL."
                            .to_owned(),
                    };
                }
                urls.insert(extension, url);
            }
        }
        ExtensionApiReply::Value(StructuredValue::Null)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/runtime#method-sendMessage — the browser assigns the request id and pushes the message to every other context of the extension.
    fn send_message(
        &self,
        caller: &ExtensionCaller,
        message: StructuredValue,
    ) -> ExtensionApiReply {
        if self.registry.package(caller.extension).is_none() {
            return ExtensionApiReply::Error {
                message: "Extension context invalidated.".to_owned(),
            };
        }
        let request_id = self.next_id();
        let event = ExtensionApiEvent::Runtime(RuntimeApiEvent::Message {
            request_id,
            message,
            sender: self.sender(caller),
        });
        let delivered =
            self.broadcast_to_extension_contexts(caller.extension, Some(caller.assignment), &event);
        if delivered == 0 {
            return ExtensionApiReply::Error {
                message: RECEIVING_END_DOES_NOT_EXIST.to_owned(),
            };
        }
        self.messages
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                request_id,
                PendingMessage {
                    extension: caller.extension,
                    source: caller.assignment,
                    remaining: delivered,
                    reply: PendingReply::Runtime,
                },
            );
        ExtensionApiReply::Pending(request_id)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/runtime#type-onMessage — the first listener to answer settles the sender, and every listener that declines brings the port one step closer to closing.
    fn send_response(
        &self,
        caller: &ExtensionCaller,
        request_id: u64,
        response: Option<StructuredValue>,
        handled: bool,
    ) -> ExtensionApiReply {
        let mut messages = self.messages.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(pending) = messages.get_mut(&request_id) else {
            return ExtensionApiReply::Value(StructuredValue::Null);
        };
        if pending.extension != caller.extension {
            return ExtensionApiReply::Error {
                message: "Extension context invalidated.".to_owned(),
            };
        }
        let reply = pending.reply;
        let extension = pending.extension;
        let source = pending.source;
        if handled {
            messages.remove(&request_id);
            drop(messages);
            match reply {
                PendingReply::Runtime => {
                    let event = ExtensionApiEvent::Runtime(RuntimeApiEvent::MessageResponse {
                        request_id,
                        response,
                        error: None,
                    });
                    let _delivered =
                        self.broadcast(caller.extension, Some(caller.assignment), &event);
                }
                PendingReply::Api => {
                    let event = ExtensionApiEvent::Runtime(RuntimeApiEvent::ApiResponse {
                        request_id,
                        response,
                        error: None,
                    });
                    let _delivered = self.hub.deliver_to(extension, source, &event);
                }
            }
        } else {
            pending.remaining = pending.remaining.saturating_sub(1);
            if pending.remaining == 0 {
                messages.remove(&request_id);
                drop(messages);
                let error = "The message port closed before a response was received.".to_owned();
                match reply {
                    PendingReply::Runtime => {
                        let event = ExtensionApiEvent::Runtime(RuntimeApiEvent::MessageResponse {
                            request_id,
                            response: None,
                            error: Some(error),
                        });
                        let _delivered =
                            self.broadcast(caller.extension, Some(caller.assignment), &event);
                    }
                    PendingReply::Api => {
                        let event = ExtensionApiEvent::Runtime(RuntimeApiEvent::ApiResponse {
                            request_id,
                            response: None,
                            error: Some(error),
                        });
                        let _delivered = self.hub.deliver_to(extension, source, &event);
                    }
                }
            }
        }
        ExtensionApiReply::Value(StructuredValue::Null)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/runtime#method-connect — the source port and one target port share a connection; the target endpoint reaches every context that has an onConnect listener.
    fn connect(&self, caller: &ExtensionCaller, name: Option<String>) -> ExtensionApiReply {
        if self.registry.package(caller.extension).is_none() {
            return ExtensionApiReply::Error {
                message: "Extension context invalidated.".to_owned(),
            };
        }
        let source = self.next_id();
        let target = self.next_id();
        let connection = self.next_id();
        {
            let mut ports = self.ports.lock().unwrap_or_else(PoisonError::into_inner);
            ports.endpoints.insert(
                source,
                PortEndpoint {
                    owner: caller.assignment,
                    role: PortRole::Source,
                    connection,
                },
            );
            ports.endpoints.insert(
                target,
                PortEndpoint {
                    owner: caller.assignment,
                    role: PortRole::Target,
                    connection,
                },
            );
            ports.connections.insert(
                connection,
                PortConnection {
                    extension: caller.extension,
                    source,
                    target,
                },
            );
        }
        let event = ExtensionApiEvent::Runtime(RuntimeApiEvent::PortConnect {
            endpoint: target,
            name,
            sender: self.sender(caller),
        });
        let delivered =
            self.broadcast_to_extension_contexts(caller.extension, Some(caller.assignment), &event);
        if delivered == 0 {
            self.close_unconnected_source(caller, source);
        }
        ExtensionApiReply::Value(StructuredValue::from(source))
    }

    // https://developer.chrome.com/docs/extensions/reference/api/runtime#method-connect — a connection with no runtime.onConnect listener at the other end fires onDisconnect at the opener with the receiving-end error.
    fn close_unconnected_source(&self, caller: &ExtensionCaller, source: u64) {
        {
            let mut ports = self.ports.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(endpoint) = ports.endpoints.remove(&source)
                && let Some(connection) = ports.connections.remove(&endpoint.connection)
            {
                ports.endpoints.remove(&connection.source);
                ports.endpoints.remove(&connection.target);
            }
        }
        let event = ExtensionApiEvent::Runtime(RuntimeApiEvent::PortDisconnect {
            endpoint: source,
            error: Some(RECEIVING_END_DOES_NOT_EXIST.to_owned()),
        });
        let _delivered = self
            .hub
            .deliver_to(caller.extension, caller.assignment, &event);
    }

    fn post_port_message(
        &self,
        caller: &ExtensionCaller,
        endpoint: u64,
        message: StructuredValue,
    ) -> ExtensionApiReply {
        let (peer, extension) = {
            let ports = self.ports.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(endpoint) = ports.endpoints.get(&endpoint) else {
                return ExtensionApiReply::Value(StructuredValue::Null);
            };
            if endpoint.owner != caller.assignment && endpoint.role == PortRole::Source {
                return ExtensionApiReply::Error {
                    message: "Extension context invalidated.".to_owned(),
                };
            }
            let Some(connection) = ports.connections.get(&endpoint.connection) else {
                return ExtensionApiReply::Value(StructuredValue::Null);
            };
            let peer = if endpoint.role == PortRole::Source {
                connection.target
            } else {
                connection.source
            };
            (peer, connection.extension)
        };
        let event = ExtensionApiEvent::Runtime(RuntimeApiEvent::PortMessage {
            endpoint: peer,
            message,
        });
        let _delivered = self.broadcast(extension, Some(caller.assignment), &event);
        ExtensionApiReply::Value(StructuredValue::Null)
    }

    fn disconnect_port(&self, endpoint: u64) {
        let (peer, extension) = {
            let mut ports = self.ports.lock().unwrap_or_else(PoisonError::into_inner);
            let Some(endpoint) = ports.endpoints.remove(&endpoint) else {
                return;
            };
            let Some(connection) = ports.connections.remove(&endpoint.connection) else {
                return;
            };
            ports.endpoints.remove(&connection.source);
            ports.endpoints.remove(&connection.target);
            let peer = if endpoint.role == PortRole::Source {
                connection.target
            } else {
                connection.source
            };
            (peer, connection.extension)
        };
        let event = ExtensionApiEvent::Runtime(RuntimeApiEvent::PortDisconnect {
            endpoint: peer,
            error: None,
        });
        let _delivered = self.broadcast(extension, None, &event);
    }

    // https://developer.chrome.com/docs/extensions/reference/api/runtime#type-MessageSender — `tab` is the sending tab as a tabs.Tab, absent for a worker, an action popup, or an offscreen document.
    fn sender(&self, caller: &ExtensionCaller) -> MessageSender {
        let tab = caller
            .tab
            .map(TabId::new)
            .filter(|tab| self.actions.tied_tab(*tab).is_none())
            .and_then(|tab| self.tabs.snapshot(tab))
            .map(|snapshot| Self::sender_tab_view(&snapshot));
        MessageSender {
            id: caller.extension,
            url: caller.url.clone(),
            origin: caller
                .url
                .as_deref()
                .and_then(|url| Url::parse(url).ok())
                .map(|url| web_origin::serialize(&web_origin::from_url(&url))),
            tab,
            frame_id: caller.frame,
        }
    }

    fn storage(&self, caller: &ExtensionCaller, call: StorageApiCall) -> ExtensionApiReply {
        if let Err(reply) = self.require(caller.extension, Permission::Storage) {
            return reply;
        }
        // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/storage/storage_api.cc — a content script may not change an access level, and it reads an area only when the extension widened it to untrusted contexts
        if caller.kind.is_content_script() {
            if matches!(call, StorageApiCall::SetAccessLevel { .. }) {
                return ExtensionApiReply::Error {
                    message: "Context cannot set the storage access level".to_owned(),
                };
            }
            let area = storage_area(&call);
            let allowed = self
                .prefs
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .access_level(caller.extension, area)
                == StorageAccessLevel::TrustedAndUntrustedContexts;
            if !allowed {
                return ExtensionApiReply::Error {
                    message: "Access to storage is not allowed from this context.".to_owned(),
                };
            }
        }
        let Some(package) = self.registry.package(caller.extension) else {
            return ExtensionApiReply::Error {
                message: "Extension context invalidated.".to_owned(),
            };
        };
        if storage_area(&call) == StorageAreaName::Managed {
            return match call {
                StorageApiCall::Get { .. } => {
                    ExtensionApiReply::Value(StructuredValue::Object(BTreeMap::new()))
                }
                StorageApiCall::GetKeys { .. } => {
                    ExtensionApiReply::Value(StructuredValue::Array(Vec::new()))
                }
                StorageApiCall::GetBytesInUse { .. } => {
                    ExtensionApiReply::Value(StructuredValue::Number(0.0))
                }
                StorageApiCall::Set { .. }
                | StorageApiCall::Remove { .. }
                | StorageApiCall::Clear { .. } => ExtensionApiReply::Error {
                    message: "This is not allowed for the managed storage area.".to_owned(),
                },
                // https://developer.chrome.com/docs/extensions/reference/api/storage/StorageArea#method-StorageArea-setAccessLevel — the read-only managed area still takes an access level.
                StorageApiCall::SetAccessLevel { area, access_level } => {
                    self.set_storage_access_level(caller.extension, area, access_level)
                }
            };
        }
        match call {
            StorageApiCall::Get { area, query } => {
                let data = self.storage.lock().unwrap_or_else(PoisonError::into_inner);
                ExtensionApiReply::Value(StructuredValue::Object(storage_get(
                    &data,
                    caller.extension,
                    area,
                    query,
                )))
            }
            StorageApiCall::Set { area, items } => {
                self.storage_write(caller.extension, area, items, package.manifest())
            }
            StorageApiCall::Remove { area, keys } => {
                self.storage_remove(caller.extension, area, keys)
            }
            StorageApiCall::Clear { area } => self.storage_clear(caller.extension, area),
            StorageApiCall::GetBytesInUse { area, keys } => {
                let data = self.storage.lock().unwrap_or_else(PoisonError::into_inner);
                let bytes = storage_bytes(&data, caller.extension, area, keys.as_deref());
                ExtensionApiReply::Value(StructuredValue::from(bytes))
            }
            StorageApiCall::GetKeys { area } => {
                let data = self.storage.lock().unwrap_or_else(PoisonError::into_inner);
                ExtensionApiReply::Value(StructuredValue::Array(
                    storage_keys(&data, caller.extension, area)
                        .into_iter()
                        .map(StructuredValue::String)
                        .collect(),
                ))
            }
            StorageApiCall::SetAccessLevel { area, access_level } => {
                self.set_storage_access_level(caller.extension, area, access_level)
            }
        }
    }

    // https://developer.chrome.com/docs/extensions/reference/api/storage#method-StorageArea-setAccessLevel
    fn set_storage_access_level(
        &self,
        extension: ExtensionId,
        area: StorageAreaName,
        access_level: StorageAccessLevel,
    ) -> ExtensionApiReply {
        let mut prefs = self.prefs.lock().unwrap_or_else(PoisonError::into_inner);
        if prefs.set_access_level(extension, area, access_level)
            && let Err(error) = self.profile.save_extension_prefs(&prefs)
        {
            return ExtensionApiReply::Error {
                message: error.to_string(),
            };
        }
        ExtensionApiReply::Value(StructuredValue::Null)
    }

    fn storage_write(
        &self,
        extension: ExtensionId,
        area: StorageAreaName,
        items: BTreeMap<String, StructuredValue>,
        manifest: &::extensions::Manifest,
    ) -> ExtensionApiReply {
        let unlimited = manifest
            .permissions
            .api
            .contains(&Permission::UnlimitedStorage);
        let mut data = self.storage.lock().unwrap_or_else(PoisonError::into_inner);
        let before = area_map(&data, extension, area).clone();
        let mut changes = BTreeMap::new();
        {
            let map = area_map_mut(&mut data, extension, area);
            for (key, value) in items {
                let old_value = map.insert(key.clone(), value.clone());
                changes.insert(
                    key,
                    StorageValueChange {
                        old_value,
                        new_value: Some(value),
                    },
                );
            }
            if let Err(quota) = check_quota(area, map, unlimited) {
                *area_map_mut(&mut data, extension, area) = before;
                return ExtensionApiReply::Error { message: quota };
            }
        }
        if let Err(error) = self.persist(area, &data) {
            *area_map_mut(&mut data, extension, area) = before;
            return ExtensionApiReply::Error {
                message: error.to_string(),
            };
        }
        drop(data);
        self.emit_storage(extension, area, changes);
        ExtensionApiReply::Value(StructuredValue::Null)
    }

    fn storage_remove(
        &self,
        extension: ExtensionId,
        area: StorageAreaName,
        keys: Vec<String>,
    ) -> ExtensionApiReply {
        let mut data = self.storage.lock().unwrap_or_else(PoisonError::into_inner);
        let before = area_map(&data, extension, area).clone();
        let mut changes = BTreeMap::new();
        {
            let map = area_map_mut(&mut data, extension, area);
            for key in keys {
                if let Some(old_value) = map.remove(&key) {
                    changes.insert(
                        key,
                        StorageValueChange {
                            old_value: Some(old_value),
                            new_value: None,
                        },
                    );
                }
            }
        }
        if let Err(error) = self.persist(area, &data) {
            *area_map_mut(&mut data, extension, area) = before;
            return ExtensionApiReply::Error {
                message: error.to_string(),
            };
        }
        drop(data);
        self.emit_storage(extension, area, changes);
        ExtensionApiReply::Value(StructuredValue::Null)
    }

    fn storage_clear(&self, extension: ExtensionId, area: StorageAreaName) -> ExtensionApiReply {
        let mut data = self.storage.lock().unwrap_or_else(PoisonError::into_inner);
        let before = area_map(&data, extension, area).clone();
        let mut changes = BTreeMap::new();
        {
            let map = area_map_mut(&mut data, extension, area);
            for (key, value) in std::mem::take(map) {
                changes.insert(
                    key,
                    StorageValueChange {
                        old_value: Some(value),
                        new_value: None,
                    },
                );
            }
        }
        if let Err(error) = self.persist(area, &data) {
            *area_map_mut(&mut data, extension, area) = before;
            return ExtensionApiReply::Error {
                message: error.to_string(),
            };
        }
        drop(data);
        self.emit_storage(extension, area, changes);
        ExtensionApiReply::Value(StructuredValue::Null)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/storage#property-session-QUOTA_BYTES — the session area lives in memory for the browser session, so a session change never reaches the profile.
    fn persist(&self, area: StorageAreaName, data: &StorageData) -> io::Result<()> {
        if area == StorageAreaName::Session {
            return Ok(());
        }
        self.profile.save_extension_storage(data)?;
        self.dirty.store(false, Ordering::Release);
        Ok(())
    }

    fn emit_storage(
        &self,
        extension: ExtensionId,
        area: StorageAreaName,
        changes: BTreeMap<String, StorageValueChange>,
    ) {
        if changes.is_empty() {
            return;
        }
        let event = ExtensionApiEvent::Storage(StorageApiEvent::Changed { area, changes });
        let _delivered = self.broadcast(extension, None, &event);
    }

    // https://developer.chrome.com/docs/extensions/reference/api/i18n#method-getUILanguage — the embedder's first language is the browser UI language.
    fn ui_language(&self) -> String {
        self.languages
            .first()
            .cloned()
            .unwrap_or_else(|| "en-US".to_owned())
    }

    // https://developer.chrome.com/docs/extensions/reference/api/i18n#method-getMessage — a message that does not exist answers with the empty string, never an error.
    fn i18n(&self, caller: &ExtensionCaller, call: I18nApiCall) -> ExtensionApiReply {
        let Some(package) = self.registry.package(caller.extension) else {
            return ExtensionApiReply::Error {
                message: "Extension context invalidated.".to_owned(),
            };
        };
        match call {
            I18nApiCall::GetMessage {
                name,
                substitutions,
            } => ExtensionApiReply::Value(StructuredValue::String(
                ::extensions::reserved_message(
                    &name,
                    &caller.extension.to_string(),
                    &self.ui_language(),
                )
                .or_else(|| package.messages().resolve(&name, &substitutions))
                .unwrap_or_default(),
            )),
            I18nApiCall::GetUILanguage => {
                ExtensionApiReply::Value(StructuredValue::String(self.ui_language()))
            }
            I18nApiCall::GetAcceptLanguages => ExtensionApiReply::Value(StructuredValue::Array(
                self.languages
                    .iter()
                    .cloned()
                    .map(StructuredValue::String)
                    .collect(),
            )),
            // https://developer.chrome.com/docs/extensions/reference/api/i18n#method-detectLanguage — language detection is a network service in Chrome, so the browser reports an unreliable empty result.
            I18nApiCall::DetectLanguage { .. } => {
                let mut object = BTreeMap::new();
                object.insert("isReliable".to_owned(), StructuredValue::Bool(false));
                object.insert("languages".to_owned(), StructuredValue::Array(Vec::new()));
                ExtensionApiReply::Value(StructuredValue::Object(object))
            }
        }
    }

    fn alarms(&self, caller: &ExtensionCaller, call: AlarmsApiCall) -> ExtensionApiReply {
        if let Err(reply) = self.require(caller.extension, Permission::Alarms) {
            return reply;
        }
        match call {
            AlarmsApiCall::Create { name, info } => {
                if let Err(message) = validate_alarm(&info) {
                    return ExtensionApiReply::Error { message };
                }
                let alarm = self.build_alarm(name, &info);
                self.alarms
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .insert((caller.extension, alarm.name.clone()), alarm);
                self.alarm_wake.notify_one();
                ExtensionApiReply::Value(StructuredValue::Null)
            }
            AlarmsApiCall::Get { name } => {
                let alarms = self.alarms.lock().unwrap_or_else(PoisonError::into_inner);
                ExtensionApiReply::Value(
                    alarms
                        .get(&(caller.extension, name))
                        .map_or(StructuredValue::Null, renderer::Alarm::to_structured),
                )
            }
            AlarmsApiCall::GetAll => {
                let alarms = self.alarms.lock().unwrap_or_else(PoisonError::into_inner);
                ExtensionApiReply::Value(StructuredValue::Array(
                    alarms
                        .iter()
                        .filter(|((extension, _), _)| *extension == caller.extension)
                        .map(|(_, alarm)| alarm.to_structured())
                        .collect(),
                ))
            }
            AlarmsApiCall::Clear { name } => {
                let removed = self
                    .alarms
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .remove(&(caller.extension, name))
                    .is_some();
                ExtensionApiReply::Value(StructuredValue::Bool(removed))
            }
            AlarmsApiCall::ClearAll => {
                let mut alarms = self.alarms.lock().unwrap_or_else(PoisonError::into_inner);
                let before = alarms.len();
                alarms.retain(|(extension, _), _| *extension != caller.extension);
                let removed = alarms.len() != before;
                ExtensionApiReply::Value(StructuredValue::Bool(removed))
            }
        }
    }

    fn build_alarm(&self, name: String, info: &AlarmCreateInfo) -> Alarm {
        let now = now_millis(&self.clock);
        let period = info
            .period_in_minutes
            .map(|period| period.max(MINIMUM_ALARM_MINUTES));
        let scheduled_time = match (info.when, info.delay_in_minutes) {
            (Some(when), _) => when,
            (None, Some(delay)) => now + delay.max(0.0) * 60_000.0,
            (None, None) => now + period.unwrap_or(0.0) * 60_000.0,
        };
        Alarm {
            name,
            scheduled_time,
            period_in_minutes: period,
        }
    }

    fn next_alarm_deadline(&self) -> Option<std::time::Instant> {
        let alarms = self.alarms.lock().unwrap_or_else(PoisonError::into_inner);
        let earliest = alarms
            .values()
            .map(|alarm| alarm.scheduled_time)
            .min_by(f64::total_cmp)?;
        let delta = (earliest - now_millis(&self.clock)).max(0.0);
        Some(self.clock.monotonic() + Duration::from_secs_f64(delta / 1000.0))
    }

    fn fire_due(&self) {
        let now = now_millis(&self.clock);
        let mut due = Vec::new();
        {
            let mut alarms = self.alarms.lock().unwrap_or_else(PoisonError::into_inner);
            let keys: Vec<(ExtensionId, String)> = alarms
                .iter()
                .filter(|(_, alarm)| alarm.scheduled_time <= now)
                .map(|(key, _)| key.clone())
                .collect();
            for key in keys {
                let Some(alarm) = alarms.get_mut(&key) else {
                    continue;
                };
                due.push((key.clone(), alarm.clone()));
                if let Some(period) = alarm.period_in_minutes {
                    alarm.scheduled_time = now + period * 60_000.0;
                } else {
                    alarms.remove(&key);
                }
            }
        }
        for ((extension, _), alarm) in due {
            let event = ExtensionApiEvent::Alarms(AlarmsApiEvent::Alarm { alarm });
            let _delivered = self.broadcast(extension, None, &event);
        }
    }

    fn spawn_alarm_loop(self: &Arc<Self>) {
        if self.clock.is_manual() || !rt::available() {
            return;
        }
        let weak = Arc::downgrade(self);
        let wake = Arc::clone(&self.alarm_wake);
        rt::spawn(async move {
            loop {
                let deadline = weak.upgrade().and_then(|api| api.next_alarm_deadline());
                match deadline {
                    Some(deadline) => {
                        tokio::select! {
                            () = rt::sleep_until(deadline) => {}
                            () = wake.notified() => {}
                        }
                    }
                    None => wake.notified().await,
                }
                let Some(api) = weak.upgrade() else {
                    return;
                };
                api.fire_due();
            }
        });
    }

    fn permissions(&self, caller: &ExtensionCaller, call: PermissionsApiCall) -> ExtensionApiReply {
        let Some(stored) = self.registry.stored(caller.extension) else {
            return ExtensionApiReply::Error {
                message: "Extension context invalidated.".to_owned(),
            };
        };
        match call {
            PermissionsApiCall::Contains { requested } => ExtensionApiReply::Value(
                StructuredValue::Bool(contains(&stored.granted, &requested)),
            ),
            PermissionsApiCall::GetAll => ExtensionApiReply::Value(granted_value(&stored.granted)),
            PermissionsApiCall::Request {
                requested,
                user_gesture,
            } => self.request_permissions(caller.extension, &requested, user_gesture),
            PermissionsApiCall::Remove { requested } => {
                self.remove_permissions(caller.extension, &requested)
            }
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/permissions/permissions_api.cc — PermissionsRequestFunction::Run: a request names only what the manifest declares, required host permissions included, and answers true without a prompt when everything it names is already active.
    fn request_permissions(
        &self,
        extension: ExtensionId,
        requested: &PermissionsSet,
        user_gesture: bool,
    ) -> ExtensionApiReply {
        if !user_gesture {
            return ExtensionApiReply::Error {
                message: "This function must be called during a user gesture.".to_owned(),
            };
        }
        let Some(stored) = self.registry.stored(extension) else {
            return ExtensionApiReply::Error {
                message: "Extension context invalidated.".to_owned(),
            };
        };
        let manifest = stored.package.manifest();
        let Some(api) = parse_api_permissions(&requested.permissions) else {
            return ExtensionApiReply::Error {
                message: "Unknown permission.".to_owned(),
            };
        };
        let Some(origins) = parse_origins(&requested.origins) else {
            return ExtensionApiReply::Error {
                message: "Invalid origin pattern.".to_owned(),
            };
        };
        let unpacked = unpack_requested_permissions(manifest, api, origins);
        if unpacked.unlisted {
            return ExtensionApiReply::Error {
                message: "Only permissions specified in the manifest may be requested.".to_owned(),
            };
        }
        let new_api: BTreeSet<Permission> = unpacked
            .optional_api
            .into_iter()
            .filter(|permission| !stored.granted.allows_api(*permission))
            .collect();
        let new_hosts: Vec<MatchPattern> = unpacked
            .hosts
            .into_iter()
            .filter(|host| {
                !stored
                    .granted
                    .hosts()
                    .iter()
                    .any(|granted| granted.contains(host))
            })
            .collect();
        if new_api.is_empty() && new_hosts.is_empty() {
            return ExtensionApiReply::Value(StructuredValue::Bool(true));
        }
        let added = PermissionsSet {
            permissions: new_api
                .iter()
                .map(|permission| permission.name().to_owned())
                .collect(),
            origins: new_hosts
                .iter()
                .map(|host| host.as_str().to_owned())
                .collect(),
        };
        let Some(handler) = &self.permission_request else {
            return ExtensionApiReply::Value(StructuredValue::Bool(false));
        };
        if !handler(PermissionRequest {
            extension,
            permissions: added.clone(),
        }) {
            return ExtensionApiReply::Value(StructuredValue::Bool(false));
        }
        if let Err(error) = self.registry.grant(extension, new_api, new_hosts) {
            return ExtensionApiReply::Error {
                message: error.to_string(),
            };
        }
        // https://developer.chrome.com/docs/extensions/reference/api/permissions#event-onAdded — the event names the permissions that were just added.
        let event =
            ExtensionApiEvent::Permissions(PermissionsApiEvent::Added { permissions: added });
        let _delivered = self.broadcast(extension, None, &event);
        ExtensionApiReply::Value(StructuredValue::Bool(true))
    }

    fn remove_permissions(
        &self,
        extension: ExtensionId,
        requested: &PermissionsSet,
    ) -> ExtensionApiReply {
        let Some(stored) = self.registry.stored(extension) else {
            return ExtensionApiReply::Error {
                message: "Extension context invalidated.".to_owned(),
            };
        };
        let Some(api) = parse_api_permissions(&requested.permissions) else {
            return ExtensionApiReply::Error {
                message: "Unknown permission.".to_owned(),
            };
        };
        let Some(origins) = parse_origins(&requested.origins) else {
            return ExtensionApiReply::Error {
                message: "Invalid origin pattern.".to_owned(),
            };
        };
        let required: BTreeSet<Permission> = stored
            .package
            .manifest()
            .permissions
            .api
            .iter()
            .copied()
            .collect();
        let removable: BTreeSet<Permission> = api.difference(&required).copied().collect();
        let removable_origins: Vec<MatchPattern> = origins
            .into_iter()
            .filter(|origin| {
                !stored
                    .package
                    .manifest()
                    .host_permissions
                    .hosts
                    .iter()
                    .any(|required| required == origin)
            })
            .collect();
        if removable.is_empty() && removable_origins.is_empty() {
            return ExtensionApiReply::Value(StructuredValue::Bool(false));
        }
        if let Err(error) = self
            .registry
            .revoke(extension, &removable, &removable_origins)
        {
            return ExtensionApiReply::Error {
                message: error.to_string(),
            };
        }
        let granted = self.registry.stored(extension).map(|stored| stored.granted);
        if let Some(granted) = granted {
            let event = ExtensionApiEvent::Permissions(PermissionsApiEvent::Removed {
                permissions: granted_value_set(&granted),
            });
            let _delivered = self.broadcast(extension, None, &event);
        }
        ExtensionApiReply::Value(StructuredValue::Bool(true))
    }

    // https://developer.chrome.com/docs/extensions/reference/api/debugger — the browser routes the extension-facing calls; the injected transport owns the protocol session.
    fn debugger(
        self: &Arc<Self>,
        caller: &ExtensionCaller,
        call: DebuggerApiCall,
    ) -> ExtensionApiReply {
        if let Err(reply) = self.require(caller.extension, Permission::Debugger) {
            return reply;
        }
        let Some(transport) = self.debugger_transport() else {
            return ExtensionApiReply::Error {
                message: "Cannot attach to this target.".to_owned(),
            };
        };
        match call {
            DebuggerApiCall::Attach {
                target,
                required_version,
            } => {
                if let Err(message) = check_protocol_version(&required_version) {
                    return ExtensionApiReply::Error { message };
                }
                let tab = match self.debugger_tab(&target) {
                    Ok(tab) => tab,
                    Err(message) => return ExtensionApiReply::Error { message },
                };
                let Some(client) = self.debugger_client(caller.extension) else {
                    return ExtensionApiReply::Error {
                        message: "Extension context invalidated.".to_owned(),
                    };
                };
                if let Err(message) = self.debugger_may_attach_to_tab(&client, tab) {
                    return ExtensionApiReply::Error { message };
                }
                let debuggee = debuggee_for_tab(tab);
                let request_id = self.next_id();
                let sink = Arc::new(super::ExtensionDebuggerSink::new(
                    Arc::clone(self),
                    caller.extension,
                    debuggee,
                ));
                match transport.attach(tab, caller.extension, request_id, sink) {
                    Ok(()) => ExtensionApiReply::Pending(request_id),
                    Err(message) => ExtensionApiReply::Error { message },
                }
            }
            DebuggerApiCall::Detach { target } => {
                let tab = match self.debugger_tab(&target) {
                    Ok(tab) => tab,
                    Err(message) => return ExtensionApiReply::Error { message },
                };
                let request_id = self.next_id();
                match transport.detach(tab, caller.extension, request_id) {
                    Ok(()) => ExtensionApiReply::Pending(request_id),
                    Err(message) => ExtensionApiReply::Error { message },
                }
            }
            DebuggerApiCall::SendCommand {
                target,
                method,
                params,
            } => {
                let tab = match self.debugger_tab(&target.debuggee) {
                    Ok(tab) => tab,
                    Err(message) => return ExtensionApiReply::Error { message },
                };
                let params = params.map(|params| params.to_json());
                let Some(client) = self.debugger_client(caller.extension) else {
                    return ExtensionApiReply::Error {
                        message: "Extension context invalidated.".to_owned(),
                    };
                };
                if let Err(message) =
                    client.check_command(&tab.get().to_string(), &method, params.as_ref())
                {
                    return ExtensionApiReply::Error { message };
                }
                let request_id = self.next_id();
                match transport.send(
                    tab,
                    caller.extension,
                    request_id,
                    target.session_id.as_deref(),
                    &method,
                    params.as_ref(),
                ) {
                    Ok(()) => ExtensionApiReply::Pending(request_id),
                    Err(message) => ExtensionApiReply::Error { message },
                }
            }
            DebuggerApiCall::GetTargets => {
                let request_id = self.next_id();
                let sink = Arc::new(super::ExtensionDebuggerSink::new(
                    Arc::clone(self),
                    caller.extension,
                    Debuggee::default(),
                ));
                transport.targets(request_id, sink);
                ExtensionApiReply::Pending(request_id)
            }
        }
    }

    fn debugger_client(&self, extension: ExtensionId) -> Option<super::DebuggerClient> {
        let stored = self.registry.stored(extension)?;
        Some(super::DebuggerClient::new(
            extension,
            stored.granted.allows_api(Permission::Tabs),
        ))
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/debugger/debugger_api.cc — ExtensionMayAttachToWebContents
    fn debugger_may_attach_to_tab(
        &self,
        client: &super::DebuggerClient,
        tab: crate::actor::TabId,
    ) -> Result<(), String> {
        let Some(snapshot) = self.tabs.snapshot(tab) else {
            return Err(format!("No tab with given id {}.", tab.get()));
        };
        let frames = self.tabs.frame_snapshot(tab);
        client.may_attach_to_tab(
            &snapshot.url,
            snapshot.pending_url.as_deref(),
            frames.iter().map(|frame| frame.url.as_str()),
        )
    }

    fn debugger_tab(&self, target: &Debuggee) -> Result<crate::actor::TabId, String> {
        if let Some(tab) = target.tab_id {
            let tab = u64::try_from(tab)
                .ok()
                .map(crate::actor::TabId::new)
                .ok_or_else(|| format!("No tab with given id {tab}."))?;
            if !self.tabs.ids().contains(&tab) {
                return Err(format!("No tab with given id {}.", tab.get()));
            }
            return Ok(tab);
        }
        if let Some(target_id) = &target.target_id {
            let raw = target_id
                .parse::<u64>()
                .map_err(|_| format!("No target with given id {target_id}."))?;
            let tab = crate::actor::TabId::new(raw);
            if !self.tabs.ids().contains(&tab) {
                return Err(format!("No target with given id {target_id}."));
            }
            return Ok(tab);
        }
        if target.extension_id.is_some() {
            return Err("Cannot attach to this target.".to_owned());
        }
        Err("Either tab id or extension id must be specified.".to_owned())
    }

    // https://developer.chrome.com/docs/extensions/reference/api/webNavigation — the query API reads the same document ids the events carry.
    fn web_navigation_api(
        &self,
        caller: &ExtensionCaller,
        call: WebNavigationApiCall,
    ) -> ExtensionApiReply {
        if let Err(reply) = self.require(caller.extension, Permission::WebNavigation) {
            return reply;
        }
        match call {
            WebNavigationApiCall::GetFrame { details } => {
                if let Some(document_id) = &details.document_id {
                    return self
                        .navigation
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .find_document(document_id)
                        .map_or(ExtensionApiReply::Value(StructuredValue::Null), |frame| {
                            ExtensionApiReply::Value(frame.to_structured())
                        });
                }
                let (Some(tab), Some(frame)) = (details.tab_id, details.frame_id) else {
                    return ExtensionApiReply::Error {
                        message: "Either documentId or both tabId and frameId must be specified."
                            .to_owned(),
                    };
                };
                let Ok(tab) = u64::try_from(tab) else {
                    return ExtensionApiReply::Error {
                        message: format!("No tab with given id {tab}."),
                    };
                };
                let tab = crate::actor::TabId::new(tab);
                if !self.tabs.ids().contains(&tab) {
                    return ExtensionApiReply::Error {
                        message: format!("No tab with id: {}.", tab.get()),
                    };
                }
                let Ok(frame) = u64::try_from(frame) else {
                    return ExtensionApiReply::Error {
                        message: format!("No frame with id {frame}."),
                    };
                };
                let frame = renderer::FrameId::new(frame);
                let found = self
                    .navigation
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .frame(tab, frame);
                match found {
                    Some(frame) => ExtensionApiReply::Value(frame.to_structured()),
                    None => ExtensionApiReply::Value(StructuredValue::Null),
                }
            }
            WebNavigationApiCall::GetAllFrames { tab_id } => {
                let Ok(tab) = u64::try_from(tab_id) else {
                    return ExtensionApiReply::Error {
                        message: format!("No tab with id: {tab_id}."),
                    };
                };
                let tab = crate::actor::TabId::new(tab);
                if !self.tabs.ids().contains(&tab) {
                    return ExtensionApiReply::Error {
                        message: format!("No tab with id: {}.", tab.get()),
                    };
                }
                let frames = self.navigation_frames(tab);
                ExtensionApiReply::Value(StructuredValue::Array(
                    frames
                        .iter()
                        .map(WebNavigationFrameInfo::to_structured)
                        .collect(),
                ))
            }
        }
    }

    fn navigation_frames(&self, tab: crate::actor::TabId) -> Vec<WebNavigationFrameInfo> {
        let frames = self
            .navigation
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .frames(tab);
        if !frames.is_empty() {
            return frames;
        }
        // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/web_navigation/frame_navigation_state.cc — a tab always has its top frame, even before the first navigation.
        let Some(frame) = self
            .tabs
            .frame_snapshot(tab)
            .into_iter()
            .find(|frame| frame.id == renderer::FrameId::MAIN)
        else {
            return Vec::new();
        };
        vec![WebNavigationFrameInfo {
            tab_id: i64::try_from(tab.get()).unwrap_or(i64::MAX),
            frame_id: 0,
            parent_frame_id: -1,
            url: frame.url,
            process_id: super::renderer_process_id(),
            document_id: format!("tinybrowser-tab-{}", tab.get()),
            parent_document_id: None,
            frame_type: ::extensions::WebNavigationFrameType::OutermostFrame,
            document_lifecycle: ::extensions::WebNavigationDocumentLifecycle::Active,
            error_occurred: false,
        }]
    }

    // https://developer.chrome.com/docs/extensions/reference/api/cookies — every call names a cookie store and a URL the extension may reach, and the browser re-checks both.
    fn cookies_api(
        self: &Arc<Self>,
        caller: &ExtensionCaller,
        call: CookiesApiCall,
    ) -> ExtensionApiReply {
        if let Err(reply) = self.require(caller.extension, Permission::Cookies) {
            return reply;
        }
        let granted = self
            .registry
            .stored(caller.extension)
            .map(|stored| stored.granted);
        let Some(granted) = granted else {
            return ExtensionApiReply::Error {
                message: "Extension context invalidated.".to_owned(),
            };
        };
        let result = match call {
            CookiesApiCall::Get(details) => self.cookie_get(&granted, &details),
            CookiesApiCall::GetAll(details) => self.cookie_get_all(&granted, &details),
            CookiesApiCall::Set(details) => self.cookie_set(&granted, &details),
            CookiesApiCall::Remove(details) => self.cookie_remove(&granted, &details),
            CookiesApiCall::GetAllCookieStores => Ok(self.cookie_stores()),
        };
        match result {
            Ok(value) => ExtensionApiReply::Value(value),
            Err(message) => ExtensionApiReply::Error { message },
        }
    }

    fn cookie_get(
        &self,
        granted: &GrantedPermissions,
        details: &CookieGetDetails,
    ) -> Result<StructuredValue, String> {
        let url = cookie_url(&details.url)?;
        check_cookie_host(granted, &url)?;
        let (store_id, store) = self.cookie_store(details.store_id.as_deref())?;
        let partition = details
            .partition_key
            .as_ref()
            .and_then(cookie_partition_site);
        let cookie = store
            .cookie_store_records(&url, partition.as_ref().map(ToString::to_string).as_deref())
            .into_iter()
            .find(|cookie| cookie.key.name == details.name)
            .map(|cookie| api_script_cookie(&cookie, &store_id));
        Ok(cookie.map_or(StructuredValue::Null, |cookie| cookie.to_structured()))
    }

    fn cookie_get_all(
        &self,
        granted: &GrantedPermissions,
        details: &CookieGetAllDetails,
    ) -> Result<StructuredValue, String> {
        let (store_id, store) = self.cookie_store(details.store_id.as_deref())?;
        let partition = details
            .partition_key
            .as_ref()
            .and_then(cookie_partition_site);
        let cookies: Vec<Cookie> = if let Some(raw) = &details.url {
            let url = cookie_url(raw)?;
            store
                .cookie_store_records(&url, partition.as_ref().map(ToString::to_string).as_deref())
                .into_iter()
                .filter(|cookie| cookie_matches(&cookie.key, &cookie.state, details))
                .map(|cookie| api_script_cookie(&cookie, &store_id))
                .filter(|cookie| cookie_host_allowed(granted, cookie))
                .collect()
        } else {
            store
                .all_records()
                .iter()
                .filter(|cookie| cookie_matches(&cookie.key(), &cookie.state(), details))
                .map(|cookie| api_net_cookie(cookie, &store_id))
                .filter(|cookie| cookie_host_allowed(granted, cookie))
                .collect()
        };
        Ok(StructuredValue::Array(
            cookies.iter().map(Cookie::to_structured).collect(),
        ))
    }

    fn cookie_set(
        &self,
        granted: &GrantedPermissions,
        details: &CookieSetDetails,
    ) -> Result<StructuredValue, String> {
        let url = cookie_url(&details.url)?;
        check_cookie_host(granted, &url)?;
        let (store_id, store) = self.cookie_store(details.store_id.as_deref())?;
        let Some(direct) = direct_cookie(details, &url) else {
            return Err(format!(
                "Failed to parse or set cookie named \"{}\".",
                details.name
            ));
        };
        let partition = details
            .partition_key
            .as_ref()
            .and_then(cookie_partition_site);
        let previous = store
            .cookie_store_records(&url, partition.as_ref().map(ToString::to_string).as_deref())
            .into_iter()
            .find(|cookie| cookie.key.name == details.name)
            .map(|cookie| api_script_cookie(&cookie, &store_id));
        if !store.set_direct(direct) {
            return Err(format!(
                "Failed to parse or set cookie named \"{}\".",
                details.name
            ));
        }
        let cookie = store
            .cookie_store_records(&url, partition.as_ref().map(ToString::to_string).as_deref())
            .into_iter()
            .find(|cookie| cookie.key.name == details.name)
            .map(|cookie| api_script_cookie(&cookie, &store_id))
            .or(previous.clone());
        if let Some(cookie) = &cookie {
            let cause = if previous.is_some() {
                CookieChangeCause::Overwrite
            } else {
                CookieChangeCause::Explicit
            };
            self.broadcast_cookie_change(false, cookie, cause);
        }
        Ok(cookie.map_or(StructuredValue::Null, |cookie| cookie.to_structured()))
    }

    fn cookie_remove(
        &self,
        granted: &GrantedPermissions,
        details: &CookieRemoveDetails,
    ) -> Result<StructuredValue, String> {
        let url = cookie_url(&details.url)?;
        check_cookie_host(granted, &url)?;
        let (store_id, store) = self.cookie_store(details.store_id.as_deref())?;
        let partition = details
            .partition_key
            .as_ref()
            .and_then(cookie_partition_site);
        let partition_key = partition.as_ref().map(ToString::to_string);
        let previous = store
            .cookie_store_records(&url, partition_key.as_deref())
            .into_iter()
            .find(|cookie| cookie.key.name == details.name)
            .map(|cookie| api_script_cookie(&cookie, &store_id));
        store.delete_for_url(&url, Some(&details.name), partition_key.as_deref());
        if let Some(cookie) = &previous {
            self.broadcast_cookie_change(true, cookie, CookieChangeCause::Explicit);
        }
        Ok(previous.map_or(StructuredValue::Null, |cookie| {
            cookie_removed(&cookie).to_structured()
        }))
    }

    fn cookie_store(
        &self,
        store_id: Option<&str>,
    ) -> Result<(String, Arc<crate::storage::CookieStore>), String> {
        let store_id = store_id.unwrap_or(DEFAULT_COOKIE_STORE);
        let store = self
            .cookies
            .store(store_id)
            .ok_or_else(|| format!("Invalid cookie store id: \"{store_id}\"."))?;
        Ok((store_id.to_owned(), store))
    }

    fn cookie_stores(&self) -> StructuredValue {
        let stores: Vec<CookieStore> = self
            .cookies
            .entries()
            .into_iter()
            .map(|(store_id, context, _store)| {
                let tab_ids = match crate::context::UserContextId::parse(context) {
                    Some(context) => self
                        .tabs
                        .ids_in(&context)
                        .into_iter()
                        .map(|tab| i64::try_from(tab.get()).unwrap_or(i64::MAX))
                        .collect(),
                    None => Vec::new(),
                };
                CookieStore {
                    id: store_id,
                    tab_ids,
                }
            })
            .collect();
        StructuredValue::Array(stores.iter().map(CookieStore::to_structured).collect())
    }

    fn broadcast_cookie_change(&self, removed: bool, cookie: &Cookie, cause: CookieChangeCause) {
        let event = ExtensionApiEvent::Cookies(CookiesApiEvent::Changed {
            removed,
            cookie: cookie.clone(),
            cause,
        });
        for installed in self.registry.installed() {
            let Some(stored) = self.registry.stored(installed.id) else {
                continue;
            };
            if stored.granted.allows_api(Permission::Cookies)
                && cookie_host_allowed(&stored.granted, cookie)
            {
                let _delivered = self.broadcast(installed.id, None, &event);
            }
        }
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabGroups — the group model exists in the browser; creating a group belongs to chrome.tabs, which this tree does not yet expose.
    fn tab_groups_api(
        &self,
        caller: &ExtensionCaller,
        call: TabGroupsApiCall,
    ) -> ExtensionApiReply {
        if let Err(reply) = self.require(caller.extension, Permission::TabGroups) {
            return reply;
        }
        let result = match call {
            TabGroupsApiCall::Get { group_id } => match self.tab_groups_get(group_id) {
                Ok(group) => Ok(group.to_structured()),
                Err(message) => Err(message),
            },
            TabGroupsApiCall::Query { query } => Ok(StructuredValue::Array(
                self.tab_groups
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .query(&query)
                    .iter()
                    .map(TabGroup::to_structured)
                    .collect(),
            )),
            TabGroupsApiCall::Update { group_id, update } => {
                let updated = self
                    .tab_groups
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .update(group_id, &update);
                match updated {
                    Some(group) => {
                        self.broadcast_tab_group(TabGroupsApiEvent::Updated {
                            group: group.clone(),
                        });
                        Ok(group.to_structured())
                    }
                    None => Err(format!("No group with id: {group_id}.")),
                }
            }
            TabGroupsApiCall::Move { group_id, mov } => {
                if let Some(window_id) = mov.window_id
                    && self.tabs.window_context(window_id).is_none()
                {
                    return ExtensionApiReply::Error {
                        message: format!("No window with id: {window_id}."),
                    };
                }
                let moved = self
                    .tab_groups
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .move_group(group_id, mov.window_id, mov.index);
                match moved {
                    Some(group) => {
                        self.broadcast_tab_group(TabGroupsApiEvent::Moved {
                            group: group.clone(),
                        });
                        Ok(group.to_structured())
                    }
                    None => Err(format!("No group with id: {group_id}.")),
                }
            }
        };
        match result {
            Ok(value) => ExtensionApiReply::Value(value),
            Err(message) => ExtensionApiReply::Error { message },
        }
    }

    fn tab_groups_get(&self, group_id: i64) -> Result<TabGroup, String> {
        self.tab_groups
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(group_id)
            .ok_or_else(|| format!("No group with id: {group_id}."))
    }

    fn broadcast_tab_group(&self, event: TabGroupsApiEvent) {
        let event = ExtensionApiEvent::TabGroups(event);
        for installed in self.registry.installed() {
            if self
                .registry
                .stored(installed.id)
                .is_some_and(|stored| stored.granted.allows_api(Permission::TabGroups))
            {
                let _delivered = self.broadcast(installed.id, None, &event);
            }
        }
    }

    fn require(
        &self,
        extension: ExtensionId,
        permission: Permission,
    ) -> Result<(), ExtensionApiReply> {
        match self.registry.stored(extension) {
            Some(stored) if stored.granted.allows_api(permission) => Ok(()),
            Some(_) => Err(ExtensionApiReply::Error {
                message: "You do not have permission to use this function.".to_owned(),
            }),
            None => Err(ExtensionApiReply::Error {
                message: "Extension context invalidated.".to_owned(),
            }),
        }
    }

    // https://developer.chrome.com/docs/extensions/reference/api/runtime#event-onStartup — the first context of an extension to start receives the startup event once.
    pub(crate) fn mark_startup(&self) {
        let mut pending = self
            .pending_startup
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for installed in self.registry.installed() {
            pending
                .entry(installed.id)
                .or_default()
                .push(ExtensionApiEvent::Runtime(RuntimeApiEvent::Startup));
        }
    }

    pub(crate) fn take_startup_events(&self, extension: ExtensionId) -> Vec<ExtensionApiEvent> {
        self.pending_startup
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&extension)
            .unwrap_or_default()
    }

    // https://developer.chrome.com/docs/extensions/reference/api/runtime#event-onStartup — the worker that registered onStartup owns the startup event, so a document that loads while the worker starts cannot take it first.
    pub(crate) fn startup_events_for(&self, caller: &ExtensionCaller) -> Vec<ExtensionApiEvent> {
        let startup = ExtensionApiEvent::Runtime(RuntimeApiEvent::Startup);
        if caller.kind != ExtensionContextKind::ServiceWorker
            && self.worker_listens(caller.extension, &startup)
        {
            return Vec::new();
        }
        self.take_startup_events(caller.extension)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/runtime#event-onInstalled — every running context of the extension hears the install or update.
    pub(crate) fn installed(
        &self,
        extension: ExtensionId,
        reason: InstallReason,
        previous_version: Option<String>,
    ) {
        let event = ExtensionApiEvent::Runtime(RuntimeApiEvent::Installed {
            details: InstalledDetails {
                reason,
                previous_version,
            },
        });
        let _delivered = self.broadcast(extension, None, &event);
        self.record_activation(extension);
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/extension_registrar.cc — the running install records that the version received its event, so a later profile load does not deliver it twice
    fn record_activation(&self, extension: ExtensionId) {
        let Some(package) = self.registry.package(extension) else {
            return;
        };
        let version = package.manifest().version.to_string();
        let mut prefs = self.prefs.lock().unwrap_or_else(PoisonError::into_inner);
        if prefs.record_activation(extension, &version)
            && let Err(error) = self.profile.save_extension_prefs(&prefs)
        {
            logging::warn!(
                target: "browser::extension",
                "could not persist the extension activation: {error}"
            );
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/extension_registrar.cc — an install or update recorded in a profile the browser was not running for activates on the next profile load, and a worker starts to hear onInstalled
    pub(crate) fn wake_pending_installs(&self) {
        let mut pending = Vec::new();
        for installed in self.registry.installed() {
            let Some(package) = self.registry.package(installed.id) else {
                continue;
            };
            if package.manifest().background.is_none() {
                continue;
            }
            let version = package.manifest().version.to_string();
            let activation = self
                .prefs
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .activation(installed.id)
                .map(ToOwned::to_owned);
            let pending_install = match activation {
                Some(activated) if activated == version => None,
                Some(previous) => Some((installed.id, InstallReason::Update, Some(previous))),
                None => Some((installed.id, InstallReason::Install, None)),
            };
            if let Some(pending_install) = pending_install {
                pending.push(pending_install);
            }
        }
        for (extension, reason, previous_version) in pending {
            self.installed(extension, reason, previous_version);
        }
    }

    // https://developer.chrome.com/docs/extensions/reference/api/commands#event-onCommand — the embedder reports a shortcut press, and only a command the manifest declares reaches the extension.
    pub(crate) fn dispatch_extension_command(
        &self,
        extension: ExtensionId,
        command: &str,
        snapshot: Option<&TabSnapshot>,
    ) -> bool {
        let Some(package) = self.registry.package(extension) else {
            return false;
        };
        if !package.manifest().commands.contains_key(command) {
            return false;
        }
        let event = ExtensionApiEvent::Commands(CommandsApiEvent::Command {
            command: command.to_owned(),
            tab: snapshot.map(|snapshot| self.tab_view(extension, snapshot)),
        });
        self.broadcast(extension, None, &event) != 0
    }

    pub(crate) fn release_assignment(&self, assignment: RendererAssignmentId) {
        {
            let mut messages = self.messages.lock().unwrap_or_else(PoisonError::into_inner);
            messages.retain(|_, pending| pending.source != assignment);
        }
        let connections = {
            let mut ports = self.ports.lock().unwrap_or_else(PoisonError::into_inner);
            let closing: Vec<u64> = ports
                .endpoints
                .iter()
                .filter(|(_, endpoint)| endpoint.owner == assignment)
                .map(|(id, _)| *id)
                .collect();
            let mut events = Vec::new();
            for endpoint in closing {
                let Some(endpoint_state) = ports.endpoints.get(&endpoint) else {
                    continue;
                };
                let connection_id = endpoint_state.connection;
                let Some(connection) = ports.connections.get(&connection_id).cloned() else {
                    continue;
                };
                let peer = if connection.source == endpoint {
                    connection.target
                } else {
                    connection.source
                };
                ports.endpoints.remove(&connection.source);
                ports.endpoints.remove(&connection.target);
                ports.connections.remove(&connection_id);
                events.push((connection.extension, peer));
            }
            events
        };
        for (extension, peer) in connections {
            let event = ExtensionApiEvent::Runtime(RuntimeApiEvent::PortDisconnect {
                endpoint: peer,
                error: None,
            });
            let _delivered = self.broadcast(extension, None, &event);
        }
    }
}

pub(crate) fn extension_url(extension: ExtensionId, path: &str) -> String {
    format!("{}/{}", extension.host(), path.trim_start_matches('/'))
}

// https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts — a declared path is relative to the extension root; a missing or non-UTF-8 file fails that declaration.
fn resolve_sources(package: &ExtensionPackage, paths: &[String]) -> Option<Vec<String>> {
    paths
        .iter()
        .map(|path| {
            let path = path.trim_start_matches('/');
            let bytes = package.resource(path)?;
            std::str::from_utf8(bytes).ok().map(ToOwned::to_owned)
        })
        .collect()
}

// https://developer.chrome.com/docs/extensions/reference/api/userScripts — a user script world is named after the extension and the configured world id.
fn user_script_world_id(script: &RegisteredUserScript) -> Option<String> {
    (script.world.unwrap_or(UserScriptWorld::UserScript) == UserScriptWorld::UserScript)
        .then(|| script.world_id.clone())
        .flatten()
}

fn content_script_declaration(script: &RegisteredContentScript) -> Option<ContentScript> {
    Some(ContentScript {
        matches: parse_patterns(script.matches.as_deref().unwrap_or_default())?,
        exclude_matches: parse_patterns(script.exclude_matches.as_deref().unwrap_or_default())?,
        include_globs: script.include_globs.clone().unwrap_or_default(),
        exclude_globs: script.exclude_globs.clone().unwrap_or_default(),
        js: script.js.clone().unwrap_or_default(),
        css: script.css.clone().unwrap_or_default(),
        all_frames: script.all_frames.unwrap_or(false),
        match_about_blank: false,
        match_origin_as_fallback: script.match_origin_as_fallback.unwrap_or(false),
        run_at: script.run_at.unwrap_or(RunAt::DocumentIdle),
        world: script.world.unwrap_or(World::Isolated),
    })
}

fn user_script_declaration(script: &RegisteredUserScript) -> Option<ContentScript> {
    Some(ContentScript {
        matches: parse_patterns(script.matches.as_deref().unwrap_or_default())?,
        exclude_matches: parse_patterns(script.exclude_matches.as_deref().unwrap_or_default())?,
        include_globs: script.include_globs.clone().unwrap_or_default(),
        exclude_globs: script.exclude_globs.clone().unwrap_or_default(),
        js: Vec::new(),
        css: Vec::new(),
        all_frames: script.all_frames.unwrap_or(false),
        match_about_blank: false,
        match_origin_as_fallback: script.match_origin_as_fallback.unwrap_or(false),
        run_at: script.run_at.unwrap_or(RunAt::DocumentIdle),
        world: match script.world.unwrap_or(UserScriptWorld::UserScript) {
            UserScriptWorld::Main => World::Main,
            UserScriptWorld::UserScript => World::UserScript,
        },
    })
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/utils/content_script_utils.cc — registered content and user scripts match only UserScript::ValidUserScriptSchemes.
fn parse_patterns(patterns: &[String]) -> Option<Vec<MatchPattern>> {
    patterns
        .iter()
        .map(|pattern| MatchPattern::parse_content_script(pattern).ok())
        .collect()
}

fn validate_script_id(id: &str) -> Result<(), String> {
    if id.is_empty() {
        return Err("Script's ID must not be empty".to_owned());
    }
    if id.starts_with('_') {
        return Err(format!("Script's ID '{id}' must not start with '_'"));
    }
    Ok(())
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/utils/content_script_utils.cc — a registered script names the failing pattern by property and index, then the URL pattern parser's reason.
fn validate_match_patterns(
    script_id: &str,
    matches: &[String],
    exclude_matches: &[String],
) -> Result<(), String> {
    for (property, patterns) in [("matches", matches), ("exclude_matches", exclude_matches)] {
        for (index, pattern) in patterns.iter().enumerate() {
            if let Err(error) = MatchPattern::parse_content_script(pattern) {
                return Err(format!(
                    "Script with ID '{script_id}' has invalid value for {property}[{index}]: {}",
                    error.reason()
                ));
            }
        }
    }
    Ok(())
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/manifest_constants.h — an origin has no path, so a pattern used for the fallback origin must match every path.
fn validate_match_origin_as_fallback(matches: &[String], enabled: bool) -> Result<(), String> {
    if !enabled {
        return Ok(());
    }
    for pattern in matches {
        if MatchPattern::parse_content_script(pattern).is_ok_and(|parsed| parsed.path() != "/*") {
            return Err(
                "The path component for scripts with 'match_origin_as_fallback' must be '*'."
                    .to_owned(),
            );
        }
    }
    Ok(())
}

// https://developer.chrome.com/docs/extensions/reference/api/userScripts#type-ScriptSource — a source carries inline code or one file, never both and never neither.
fn validate_user_script_sources(
    script_id: Option<&str>,
    sources: &[UserScriptSource],
) -> Result<(), String> {
    let label = script_id.map_or_else(
        || "User script".to_owned(),
        |id| format!("User script with ID '{id}'"),
    );
    if sources.is_empty() {
        return Err(format!("{label} must specify at least one js source."));
    }
    for source in sources {
        if source.code.is_some() == source.file.is_some() {
            return Err(format!(
                "{label} must specify exactly one of 'code' or 'file' as a js source."
            ));
        }
    }
    Ok(())
}

pub(crate) fn validate_world_id(world_id: Option<&str>) -> Result<(), String> {
    let Some(world_id) = world_id else {
        return Ok(());
    };
    if world_id.starts_with('_') {
        return Err("World IDs beginning with '_' are reserved.".to_owned());
    }
    if world_id.chars().count() > 256 {
        return Err("World IDs must be at most 256 characters.".to_owned());
    }
    Ok(())
}

fn normalize_file_path(path: &str) -> String {
    path.trim_start_matches('/').to_owned()
}

fn normalized_content_script(
    package: &ExtensionPackage,
    script: RegisteredContentScript,
) -> Result<RegisteredContentScript, String> {
    validate_script_id(&script.id)?;
    let Some(matches) = script.matches.as_deref() else {
        return Err(format!(
            "Script with ID '{}' must specify 'matches'.",
            script.id
        ));
    };
    if matches.is_empty() {
        return Err(format!(
            "Script with ID '{}' must specify 'matches'.",
            script.id
        ));
    }
    validate_match_patterns(
        &script.id,
        matches,
        script.exclude_matches.as_deref().unwrap_or_default(),
    )?;
    let match_origin_as_fallback = script.match_origin_as_fallback.unwrap_or(false);
    validate_match_origin_as_fallback(matches, match_origin_as_fallback)?;
    let js = script.js.clone().unwrap_or_default();
    let css = script.css.clone().unwrap_or_default();
    if js.is_empty() && css.is_empty() {
        return Err(format!(
            "Script with ID '{}' must specify at least one js or css file.",
            script.id
        ));
    }
    for file in &js {
        if package.resource(&normalize_file_path(file)).is_none() {
            return Err(format!("Could not load javascript '{file}' for script."));
        }
    }
    for file in &css {
        if package.resource(&normalize_file_path(file)).is_none() {
            return Err(format!("Could not load css '{file}' for script."));
        }
    }
    Ok(RegisteredContentScript {
        id: script.id,
        matches: Some(matches.to_vec()),
        exclude_matches: script.exclude_matches,
        include_globs: script.include_globs,
        exclude_globs: script.exclude_globs,
        js: Some(
            js.into_iter()
                .map(|file| normalize_file_path(&file))
                .collect(),
        ),
        css: Some(
            css.into_iter()
                .map(|file| normalize_file_path(&file))
                .collect(),
        ),
        all_frames: Some(script.all_frames.unwrap_or(false)),
        match_origin_as_fallback: Some(match_origin_as_fallback),
        run_at: Some(script.run_at.unwrap_or(RunAt::DocumentIdle)),
        world: Some(script.world.unwrap_or(World::Isolated)),
        persist_across_sessions: Some(script.persist_across_sessions.unwrap_or(true)),
    })
}

fn normalized_user_script(
    package: &ExtensionPackage,
    script: RegisteredUserScript,
) -> Result<RegisteredUserScript, String> {
    validate_script_id(&script.id)?;
    let Some(matches) = script.matches.as_deref() else {
        return Err(format!(
            "User script with ID '{}' must specify 'matches'.",
            script.id
        ));
    };
    if matches.is_empty() {
        return Err(format!(
            "User script with ID '{}' must specify 'matches'.",
            script.id
        ));
    }
    validate_match_patterns(
        &script.id,
        matches,
        script.exclude_matches.as_deref().unwrap_or_default(),
    )?;
    let match_origin_as_fallback = script.match_origin_as_fallback.unwrap_or(false);
    validate_match_origin_as_fallback(matches, match_origin_as_fallback)?;
    validate_world_id(script.world_id.as_deref())?;
    let world_id = script.world_id.clone().filter(|id| !id.is_empty());
    let world = script.world.unwrap_or(UserScriptWorld::UserScript);
    if world_id.is_some() && world != UserScriptWorld::UserScript {
        return Err("World ID can only be specified for USER_SCRIPT worlds.".to_owned());
    }
    let js = script.js.clone().unwrap_or_default();
    let css = script.css.clone().unwrap_or_default();
    validate_user_script_sources(Some(&script.id), &js)?;
    user_script_bodies(package, &script)?;
    Ok(RegisteredUserScript {
        id: script.id,
        matches: Some(matches.to_vec()),
        exclude_matches: script.exclude_matches,
        include_globs: script.include_globs,
        exclude_globs: script.exclude_globs,
        js: Some(
            js.into_iter()
                .map(|source| UserScriptSource {
                    code: source.code,
                    file: source.file.map(|file| normalize_file_path(&file)),
                })
                .collect(),
        ),
        css: Some(css),
        all_frames: Some(script.all_frames.unwrap_or(false)),
        match_origin_as_fallback: Some(match_origin_as_fallback),
        run_at: Some(script.run_at.unwrap_or(RunAt::DocumentIdle)),
        world: Some(world),
        world_id,
    })
}

// https://developer.chrome.com/docs/extensions/reference/api/userScripts#type-ScriptSource — a source is either inline code or one file from the extension package.
fn user_script_bodies(
    package: &ExtensionPackage,
    script: &RegisteredUserScript,
) -> Result<Vec<String>, String> {
    let sources = script.js.clone().unwrap_or_default();
    sources
        .iter()
        .map(|source| match (&source.code, &source.file) {
            (Some(code), None) => Ok(code.clone()),
            (None, Some(file)) => package
                .resource(&normalize_file_path(file))
                .and_then(|bytes| std::str::from_utf8(bytes).ok())
                .map(ToOwned::to_owned)
                .ok_or_else(|| format!("Could not load javascript '{file}' for script.")),
            (Some(_), Some(_)) | (None, None) => Err(
                "User script must specify exactly one of 'code' or 'file' as a js source."
                    .to_owned(),
            ),
        })
        .collect()
}

// https://developer.chrome.com/docs/extensions/reference/api/scripting#method-executeScript — one browser-side check decides whether a manifest declaration may touch a frame's committed URL.
fn scripting_host_allowed(granted: &GrantedPermissions, extension: ExtensionId, url: &Url) -> bool {
    if url.host_str() == Some(extension.host().as_str()) && url.scheme() == "chrome-extension" {
        return true;
    }
    granted.hosts().iter().any(|pattern| pattern.matches(url))
}

// https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#understand-content-script-capabilities — a content script reaches runtime messaging and the extension's own storage, and nothing else.
fn content_script_allows(call: &ExtensionApiCall) -> bool {
    match call {
        ExtensionApiCall::Runtime(call) => matches!(
            call,
            RuntimeApiCall::GetManifest
                | RuntimeApiCall::GetUrl { .. }
                | RuntimeApiCall::SendMessage { .. }
                | RuntimeApiCall::SendResponse { .. }
                | RuntimeApiCall::Connect { .. }
                | RuntimeApiCall::PostPortMessage { .. }
                | RuntimeApiCall::DisconnectPort { .. }
        ),
        ExtensionApiCall::Storage(_) | ExtensionApiCall::I18n(_) | ExtensionApiCall::Test(_) => {
            true
        }
        ExtensionApiCall::Alarms(_)
        | ExtensionApiCall::Permissions(_)
        | ExtensionApiCall::DeclarativeNetRequest(_)
        | ExtensionApiCall::Tabs(_)
        | ExtensionApiCall::Action(_)
        | ExtensionApiCall::Notifications(_)
        | ExtensionApiCall::Scripting(_)
        | ExtensionApiCall::UserScripts(_)
        | ExtensionApiCall::Offscreen(_)
        | ExtensionApiCall::Debugger(_)
        | ExtensionApiCall::WebNavigation(_)
        | ExtensionApiCall::Cookies(_)
        | ExtensionApiCall::TabGroups(_)
        | ExtensionApiCall::Windows(_)
        | ExtensionApiCall::ExtensionNamespace(_)
        | ExtensionApiCall::Commands(_) => false,
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a tab, group or window id is far below the 2^53 a JavaScript number represents exactly"
)]
fn id_number(value: i64) -> f64 {
    value as f64
}

fn tab_view_unscrubbed(snapshot: &TabSnapshot, url_visible: bool, pending_visible: bool) -> Tab {
    Tab {
        id: i64::try_from(snapshot.id.get()).unwrap_or(i64::MAX),
        index: snapshot.index,
        window_id: snapshot.window_id,
        opener_tab_id: snapshot.opener_tab_id,
        active: snapshot.active,
        highlighted: snapshot.highlighted,
        pinned: snapshot.pinned,
        audible: snapshot.audible,
        muted: snapshot.muted,
        frozen: snapshot.frozen,
        discarded: snapshot.discarded,
        auto_discardable: snapshot.auto_discardable,
        group_id: snapshot.group_id,
        status: snapshot.status,
        incognito: snapshot.incognito,
        url: url_visible.then(|| snapshot.url.clone()),
        pending_url: pending_visible
            .then(|| snapshot.pending_url.clone())
            .flatten(),
        title: url_visible.then(|| snapshot.title.clone()),
        favicon_url: url_visible.then(|| snapshot.favicon_url.clone()).flatten(),
    }
}

// https://developer.chrome.com/docs/extensions/develop/concepts/activeTab — a grant is bound to the origin of the tab at invocation time.
fn tab_origin(url: &str) -> Option<String> {
    let url = Url::parse(url).ok()?;
    if !matches!(url.scheme(), "http" | "https" | "ftp" | "ws" | "wss") {
        return None;
    }
    Some(web_origin::serialize(&web_origin::from_url(&url)))
}

// https://developer.chrome.com/docs/extensions/reference/api/action#type-ColorArray
fn action_color(color: ActionColor) -> Option<[u8; 4]> {
    match color {
        ActionColor::Rgba(color) => Some(color),
        ActionColor::Css(text) => parse_css_color(&text),
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/action#type-ColorArray — the API accepts a CSS color, and the browser answers with the parsed array.
fn parse_css_color(text: &str) -> Option<[u8; 4]> {
    let text = text.trim();
    if let Some(hex) = text.strip_prefix('#') {
        let digits: Vec<u8> = hex
            .chars()
            .map(|digit| {
                digit
                    .to_digit(16)
                    .and_then(|value| u8::try_from(value).ok())
            })
            .collect::<Option<Vec<_>>>()?;
        return match digits.as_slice() {
            [r, g, b] => Some([r * 17, g * 17, b * 17, 255]),
            [r, g, b, a] => Some([r * 17, g * 17, b * 17, a * 17]),
            [r1, r2, g1, g2, b1, b2] => Some([r1 * 16 + r2, g1 * 16 + g2, b1 * 16 + b2, 255]),
            [r1, r2, g1, g2, b1, b2, a1, a2] => {
                Some([r1 * 16 + r2, g1 * 16 + g2, b1 * 16 + b2, a1 * 16 + a2])
            }
            _ => None,
        };
    }
    let (name, arguments) = text.split_once('(')?;
    let arguments = arguments.strip_suffix(')')?;
    let channels: Vec<f64> = arguments
        .split([',', '/', ' '])
        .filter(|part| !part.trim().is_empty())
        .map(|part| {
            let part = part.trim();
            if let Some(percent) = part.strip_suffix('%') {
                percent.parse::<f64>().ok().map(|value| value * 2.55)
            } else {
                part.parse::<f64>().ok()
            }
        })
        .collect::<Option<Vec<_>>>()?;
    let alpha_channel = |value: Option<&f64>| value.map_or(255, |alpha| channel(alpha * 255.0));
    match (
        name.trim().to_ascii_lowercase().as_str(),
        channels.as_slice(),
    ) {
        ("rgb" | "rgba", [red, green, blue]) => {
            Some([channel(*red), channel(*green), channel(*blue), 255])
        }
        ("rgb" | "rgba", [red, green, blue, alpha]) => Some([
            channel(*red),
            channel(*green),
            channel(*blue),
            alpha_channel(Some(alpha)),
        ]),
        _ => None,
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the channel is clamped to the 0..=255 the wire array carries"
)]
fn channel(value: f64) -> u8 {
    value.round().clamp(0.0, 255.0) as u8
}

fn color_value(color: [u8; 4]) -> StructuredValue {
    StructuredValue::Array(
        color
            .iter()
            .map(|channel| StructuredValue::Number(f64::from(*channel)))
            .collect(),
    )
}

fn invalid_color() -> ExtensionApiReply {
    ExtensionApiReply::Error {
        message: "The color specification could not be parsed.".to_owned(),
    }
}

fn invalid_popup() -> ExtensionApiReply {
    ExtensionApiReply::Error {
        message:
            "The specified popup path is invalid. Ensure it is a path to a file in this extension."
                .to_owned(),
    }
}

fn platform_info() -> StructuredValue {
    let os = match std::env::consts::OS {
        "macos" => "mac",
        "windows" => "win",
        "android" => "android",
        "linux" => "linux",
        "openbsd" => "openbsd",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "x86" => "x86-32",
        "x86_64" => "x86-64",
        "aarch64" => "arm64",
        "arm" => "arm",
        other => other,
    };
    let mut object = BTreeMap::new();
    object.insert("os".to_owned(), StructuredValue::String(os.to_owned()));
    object.insert("arch".to_owned(), StructuredValue::String(arch.to_owned()));
    StructuredValue::Object(object)
}

fn now_millis(clock: &rt::Clock) -> f64 {
    clock
        .now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
        * 1000.0
}

fn validate_alarm(info: &AlarmCreateInfo) -> Result<(), String> {
    if info.delay_in_minutes.is_some_and(|delay| delay < 0.0) {
        return Err("delayInMinutes cannot be negative.".to_owned());
    }
    if info.period_in_minutes.is_some_and(|period| period < 0.0) {
        return Err("periodInMinutes cannot be negative.".to_owned());
    }
    Ok(())
}

// https://developer.chrome.com/docs/extensions/reference/api/notifications#method-create
fn validate_notification(options: &NotificationOptions) -> Result<(), String> {
    if options.icon_url.trim().is_empty() {
        return Err("The notification iconUrl is required.".to_owned());
    }
    if options.title.trim().is_empty() {
        return Err("The notification title is required.".to_owned());
    }
    if options.message.trim().is_empty() {
        return Err("The notification message is required.".to_owned());
    }
    if options
        .priority
        .is_some_and(|priority| !(-2..=2).contains(&priority))
    {
        return Err("The notification priority must be between -2 and 2.".to_owned());
    }
    Ok(())
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#method-isRegexSupported
fn is_regex_supported(options: &RegexOptions) -> ExtensionApiReply {
    let result = match dnr::regex_support(
        &options.regex,
        options.is_case_sensitive,
        options.require_capturing,
    ) {
        dnr::RegexSupport::Supported => serde_json::json!({"isSupported": true}),
        dnr::RegexSupport::SyntaxError => {
            serde_json::json!({"isSupported": false, "reason": "syntaxError"})
        }
        dnr::RegexSupport::MemoryLimitExceeded => {
            serde_json::json!({"isSupported": false, "reason": "memoryLimitExceeded"})
        }
    };
    ExtensionApiReply::Value(StructuredValue::from_json(&result))
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/declarative_net_request_api.cc;l=300 — a rule id the caller sends is filtered to the ids the browser can hold
fn rule_ids(ids: &[u32]) -> Vec<dnr::RuleId> {
    ids.iter().filter_map(|id| dnr::RuleId::new(*id)).collect()
}

fn parse_dnr_rules(
    kind: dnr::RulesetKind,
    extension: ExtensionId,
    values: &mut [serde_json::Value],
) -> Result<Vec<dnr::Rule>, String> {
    let base_url =
        Url::parse(&format!("{}/", extension.host())).expect("an extension host is a valid url");
    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest — every rule number is an integer, but the renderer wire carries numbers as doubles
    for value in values.iter_mut() {
        normalize_integral_numbers(value);
    }
    dnr::parse_rule_values(kind, &base_url, values).map_err(|error| error.api_message())
}

fn normalize_integral_numbers(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Array(items) => {
            for item in items {
                normalize_integral_numbers(item);
            }
        }
        serde_json::Value::Object(entries) => {
            for entry in entries.values_mut() {
                normalize_integral_numbers(entry);
            }
        }
        serde_json::Value::Number(number) => {
            const EXACT_INTEGER_LIMIT: f64 = 9_007_199_254_740_992.0;
            let Some(value) = number.as_f64() else {
                return;
            };
            // https://chromium.googlesource.com/chromium/src/+/main/extensions/common/api/declarative_net_request.webidl — Rule.id and Rule.priority are `long`s; a fractional number is rejected by the parser, never rounded
            if value.fract() == 0.0 && (-EXACT_INTEGER_LIMIT..=EXACT_INTEGER_LIMIT).contains(&value)
            {
                #[expect(
                    clippy::cast_possible_truncation,
                    reason = "fract() == 0 and the 2^53 bound make the cast exact"
                )]
                let integer = value as i64;
                *number = serde_json::Number::from(integer);
            }
        }
        _ => {}
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/debugger/debugger_api.cc — the protocol version is a major/minor pair; this engine speaks 1.3.
fn check_protocol_version(required: &str) -> Result<(), String> {
    let invalid = || format!("Requested protocol version is not supported: {required}.");
    let (major, minor) = required.split_once('.').ok_or_else(invalid)?;
    let major: u32 = major.parse().map_err(|_| invalid())?;
    let minor: u32 = minor.parse().map_err(|_| invalid())?;
    if major == 1 && minor <= 3 {
        Ok(())
    } else {
        Err(invalid())
    }
}

fn debuggee_for_tab(tab: crate::actor::TabId) -> Debuggee {
    Debuggee {
        tab_id: i64::try_from(tab.get()).ok(),
        extension_id: None,
        target_id: None,
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/cookies/cookies_api.cc — the default profile store is "0".
const DEFAULT_COOKIE_STORE: &str = "0";

fn cookie_url(raw: &str) -> Result<Url, String> {
    let url = Url::parse(raw).map_err(|_| format!("Invalid url: \"{raw}\"."))?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return Err(format!("Invalid url: \"{raw}\"."));
    }
    Ok(url)
}

fn check_cookie_host(granted: &GrantedPermissions, url: &Url) -> Result<(), String> {
    if granted.hosts().iter().any(|pattern| pattern.matches(url)) {
        Ok(())
    } else {
        Err(format!(
            "No host permissions for cookies at url: \"{url}\"."
        ))
    }
}

fn cookie_host_allowed(granted: &GrantedPermissions, cookie: &Cookie) -> bool {
    let scheme = if cookie.secure { "https" } else { "http" };
    let Ok(url) = Url::parse(&format!("{scheme}://{}/", cookie.domain)) else {
        return false;
    };
    granted.hosts().iter().any(|pattern| pattern.matches(&url))
}

fn cookie_partition_site(key: &CookiePartitionKey) -> Option<net::Site> {
    key.top_level_site.as_deref().and_then(net::Site::parse)
}

fn direct_cookie(details: &CookieSetDetails, url: &Url) -> Option<net::DirectCookie> {
    let domain = match &details.domain {
        Some(domain) => net::CookieDomain::from_attribute(domain)?,
        None => net::CookieDomain::HostOnly(url.host_str()?.to_owned()),
    };
    let expiry = details
        .expiration_date
        .filter(|seconds| *seconds > 0.0)
        .and_then(|seconds| UNIX_EPOCH.checked_add(Duration::from_secs_f64(seconds)));
    Some(net::DirectCookie {
        name: details.name.clone(),
        value: details.value.clone(),
        domain,
        path: details.path.clone().unwrap_or_else(|| "/".to_owned()),
        secure: details.secure.unwrap_or(false),
        http_only: details.http_only.unwrap_or(false),
        same_site: details
            .same_site
            .map_or(net::SameSite::Default, net_same_site),
        expiry,
        partition_key: details
            .partition_key
            .as_ref()
            .and_then(cookie_partition_site),
    })
}

fn net_same_site(same_site: CookieSameSite) -> net::SameSite {
    match same_site {
        CookieSameSite::NoRestriction => net::SameSite::None,
        CookieSameSite::Lax => net::SameSite::Lax,
        CookieSameSite::Strict => net::SameSite::Strict,
        CookieSameSite::Unspecified => net::SameSite::Default,
    }
}

fn api_same_site(same_site: net::SameSite) -> CookieSameSite {
    match same_site {
        net::SameSite::None => CookieSameSite::NoRestriction,
        net::SameSite::Lax => CookieSameSite::Lax,
        net::SameSite::Strict => CookieSameSite::Strict,
        net::SameSite::Default => CookieSameSite::Unspecified,
    }
}

fn api_script_cookie(cookie: &renderer::ScriptCookie, store_id: &str) -> Cookie {
    api_cookie_parts(&cookie.key, &cookie.state, store_id)
}

fn api_net_cookie(cookie: &net::Cookie, store_id: &str) -> Cookie {
    api_cookie_parts(&cookie.key(), &cookie.state(), store_id)
}

fn api_cookie_parts(key: &net::CookieKey, state: &net::CookieState, store_id: &str) -> Cookie {
    Cookie {
        name: key.name.clone(),
        value: state.value.clone(),
        domain: key.domain.host().to_owned(),
        host_only: key.domain.is_host_only(),
        path: key.path.clone(),
        secure: state.secure,
        http_only: state.http_only,
        same_site: api_same_site(state.same_site),
        session: state.expiry.is_none(),
        expiration_date: state.expiry.and_then(system_seconds),
        store_id: store_id.to_owned(),
        partition_key: key.partition_key.as_ref().map(|site| CookiePartitionKey {
            top_level_site: Some(site.to_string()),
            has_cross_site_ancestor: Some(false),
        }),
    }
}

fn system_seconds(time: std::time::SystemTime) -> Option<f64> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|elapsed| elapsed.as_secs_f64())
}

fn cookie_matches(
    key: &net::CookieKey,
    state: &net::CookieState,
    details: &CookieGetAllDetails,
) -> bool {
    if details.name.as_ref().is_some_and(|name| &key.name != name) {
        return false;
    }
    if details
        .domain
        .as_ref()
        .is_some_and(|domain| key.domain.host() != domain.trim_start_matches('.'))
    {
        return false;
    }
    if details.path.as_ref().is_some_and(|path| &key.path != path) {
        return false;
    }
    if details.secure.is_some_and(|secure| state.secure != secure) {
        return false;
    }
    if details
        .session
        .is_some_and(|session| state.expiry.is_none() != session)
    {
        return false;
    }
    if let Some(partition) = &details.partition_key
        && let Some(site) = &partition.top_level_site
    {
        let Some(key_site) = key.partition_key.as_ref() else {
            return false;
        };
        if key_site.to_string() != *site {
            return false;
        }
    }
    true
}

fn cookie_removed(cookie: &Cookie) -> ::extensions::CookieRemoved {
    let scheme = if cookie.secure { "https" } else { "http" };
    ::extensions::CookieRemoved {
        name: cookie.name.clone(),
        url: format!("{scheme}://{}{}", cookie.domain, cookie.path),
        store_id: cookie.store_id.clone(),
        partition_key: cookie.partition_key.clone(),
    }
}

fn web_navigation_url(event: &WebNavigationApiEvent) -> &str {
    match event {
        WebNavigationApiEvent::BeforeNavigate { frame }
        | WebNavigationApiEvent::DomContentLoaded { frame }
        | WebNavigationApiEvent::Completed { frame }
        | WebNavigationApiEvent::Committed { frame, .. }
        | WebNavigationApiEvent::ErrorOccurred { frame, .. }
        | WebNavigationApiEvent::HistoryStateUpdated { frame, .. }
        | WebNavigationApiEvent::ReferenceFragmentUpdated { frame, .. } => &frame.url,
        WebNavigationApiEvent::CreatedNavigationTarget { url, .. } => url,
    }
}

fn url_host_allowed(granted: &GrantedPermissions, raw: &str) -> bool {
    Url::parse(raw).is_ok_and(|url| granted.hosts().iter().any(|pattern| pattern.matches(&url)))
}

fn contains(granted: &GrantedPermissions, requested: &PermissionsSet) -> bool {
    let Some(api) = parse_api_permissions(&requested.permissions) else {
        return false;
    };
    let Some(origins) = parse_origins(&requested.origins) else {
        return false;
    };
    api.iter().all(|permission| granted.allows_api(*permission))
        && origins.iter().all(|origin| granted.allows_host(origin))
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/permissions/permissions_api_helpers.cc — UnpackPermissionSet sorts each requested permission into the required, optional or unlisted set.
struct UnpackedPermissions {
    optional_api: BTreeSet<Permission>,
    hosts: Vec<MatchPattern>,
    unlisted: bool,
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/permissions/permissions_api_helpers.cc — an origin is requestable when a required explicit host, an optional host, or a content script match contains it.
fn unpack_requested_permissions(
    manifest: &::extensions::Manifest,
    api: BTreeSet<Permission>,
    origins: Vec<MatchPattern>,
) -> UnpackedPermissions {
    let mut unlisted = false;
    let mut optional_api = BTreeSet::new();
    for permission in api {
        if manifest.permissions.api.contains(&permission) {
            continue;
        }
        if manifest.optional_permissions.api.contains(&permission) {
            optional_api.insert(permission);
        } else {
            unlisted = true;
        }
    }
    let required_hosts: Vec<&MatchPattern> = manifest
        .permissions
        .hosts
        .iter()
        .chain(manifest.host_permissions.hosts.iter())
        .collect();
    let scriptable_hosts: Vec<&MatchPattern> = manifest
        .content_scripts
        .iter()
        .flat_map(|script| script.matches.iter())
        .collect();
    let mut hosts = Vec::new();
    for origin in origins {
        let listed = required_hosts.iter().any(|host| host.contains(&origin))
            || manifest
                .optional_host_permissions
                .hosts
                .iter()
                .any(|host| host.contains(&origin))
            || scriptable_hosts.iter().any(|host| host.contains(&origin));
        if listed {
            hosts.push(origin);
        } else {
            unlisted = true;
        }
    }
    UnpackedPermissions {
        optional_api,
        hosts,
        unlisted,
    }
}

fn parse_api_permissions(names: &[String]) -> Option<BTreeSet<Permission>> {
    names
        .iter()
        .map(|name| Permission::from_name(name))
        .collect()
}

fn parse_origins(names: &[String]) -> Option<Vec<MatchPattern>> {
    names
        .iter()
        .map(|name| MatchPattern::parse(name).ok())
        .collect()
}

fn granted_value(granted: &GrantedPermissions) -> StructuredValue {
    granted_value_set(granted).to_structured()
}

fn granted_value_set(granted: &GrantedPermissions) -> PermissionsSet {
    PermissionsSet {
        permissions: granted
            .api()
            .map(|permission| permission.name().to_owned())
            .collect(),
        origins: granted.hosts().iter().map(ToString::to_string).collect(),
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/storage — every StorageArea method names the area it operates on.
fn storage_area(call: &StorageApiCall) -> StorageAreaName {
    match call {
        StorageApiCall::Get { area, .. }
        | StorageApiCall::Set { area, .. }
        | StorageApiCall::Remove { area, .. }
        | StorageApiCall::Clear { area }
        | StorageApiCall::GetBytesInUse { area, .. }
        | StorageApiCall::GetKeys { area }
        | StorageApiCall::SetAccessLevel { area, .. } => *area,
    }
}

fn area_map(
    data: &StorageData,
    extension: ExtensionId,
    area: StorageAreaName,
) -> &BTreeMap<String, StructuredValue> {
    static EMPTY: std::sync::OnceLock<BTreeMap<String, StructuredValue>> =
        std::sync::OnceLock::new();
    match area {
        StorageAreaName::Session => data
            .session
            .get(&extension)
            .unwrap_or_else(|| EMPTY.get_or_init(BTreeMap::new)),
        StorageAreaName::Local | StorageAreaName::Sync | StorageAreaName::Managed => data
            .persisted
            .get(&extension)
            .and_then(|areas| areas.get(&area))
            .unwrap_or_else(|| EMPTY.get_or_init(BTreeMap::new)),
    }
}

fn area_map_mut(
    data: &mut StorageData,
    extension: ExtensionId,
    area: StorageAreaName,
) -> &mut BTreeMap<String, StructuredValue> {
    match area {
        StorageAreaName::Session => data.session.entry(extension).or_default(),
        StorageAreaName::Local | StorageAreaName::Sync | StorageAreaName::Managed => data
            .persisted
            .entry(extension)
            .or_default()
            .entry(area)
            .or_default(),
    }
}

fn storage_get(
    data: &StorageData,
    extension: ExtensionId,
    area: StorageAreaName,
    query: StorageQuery,
) -> BTreeMap<String, StructuredValue> {
    let map = area_map(data, extension, area);
    match query {
        StorageQuery::All => map.clone(),
        StorageQuery::Keys(keys) => {
            let mut out = BTreeMap::new();
            for key in keys {
                if let Some(value) = map.get(&key) {
                    out.insert(key, value.clone());
                }
            }
            out
        }
        StorageQuery::Defaults(defaults) => {
            let mut out = defaults;
            for (key, value) in map {
                out.insert(key.clone(), value.clone());
            }
            out
        }
    }
}

fn storage_keys(data: &StorageData, extension: ExtensionId, area: StorageAreaName) -> Vec<String> {
    area_map(data, extension, area).keys().cloned().collect()
}

fn storage_bytes(
    data: &StorageData,
    extension: ExtensionId,
    area: StorageAreaName,
    keys: Option<&[String]>,
) -> usize {
    let map = area_map(data, extension, area);
    match keys {
        None => map.iter().map(|(key, value)| item_bytes(key, value)).sum(),
        Some(keys) => keys
            .iter()
            .filter_map(|key| map.get(key).map(|value| item_bytes(key, value)))
            .sum(),
    }
}

fn item_bytes(key: &str, value: &StructuredValue) -> usize {
    key.len() + serde_json::to_vec(&value.to_json()).map_or(0, |bytes| bytes.len())
}

fn check_quota(
    area: StorageAreaName,
    map: &BTreeMap<String, StructuredValue>,
    unlimited: bool,
) -> Result<(), String> {
    match area {
        StorageAreaName::Local | StorageAreaName::Managed => {
            if !unlimited {
                let total: usize = map.iter().map(|(key, value)| item_bytes(key, value)).sum();
                if total > LOCAL_QUOTA_BYTES {
                    return Err("QUOTA_BYTES quota exceeded".to_owned());
                }
            }
            Ok(())
        }
        StorageAreaName::Session => Ok(()),
        StorageAreaName::Sync => {
            if map.len() > SYNC_MAX_ITEMS {
                return Err("MAX_ITEMS quota exceeded".to_owned());
            }
            let mut total = 0;
            for (key, value) in map {
                let bytes = item_bytes(key, value);
                if bytes > SYNC_QUOTA_BYTES_PER_ITEM {
                    return Err("QUOTA_BYTES_PER_ITEM quota exceeded".to_owned());
                }
                total += bytes;
            }
            if total > SYNC_QUOTA_BYTES {
                return Err("QUOTA_BYTES quota exceeded".to_owned());
            }
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex, PoisonError};
    use std::time::{Duration, Instant, SystemTime};

    use ::extensions::{
        AlarmCreateInfo, AlarmsApiCall, CommandsApiCall, DeclarativeNetRequestApiCall,
        ExtensionActionOptions, ExtensionApiCall, ExtensionApiEvent, ExtensionApiReply,
        ExtensionId, FileMap, I18nApiCall, InstallReason, Method, PackagePath, PermissionsApiCall,
        PermissionsSet, RegexOptions, ResourceType, RuntimeApiCall, RuntimeApiEvent,
        StorageApiCall, StorageAreaName, StorageQuery, StructuredValue, TabActionCountUpdate,
        TestMatchRequest, UnpackedRootPath, UpdateRuleOptions, UpdateRulesetOptions,
        UpdateStaticRulesOptions, WakeableEvent,
    };

    use super::{
        ExtensionApi, ExtensionCaller, ExtensionContextKind, PermissionRequestHandler, StorageData,
    };
    use crate::extension::grant::GrantedPermissions;
    use crate::extension::registry::ExtensionRegistry;
    use crate::extension::source::ExtensionInstallSource;
    use crate::extension::store::InstallLifetime;
    use crate::profile::store::MemoryProfileStorage;
    use crate::wire::RendererAssignmentId;

    const ROOT: &str = "/tmp/tinybrowser-extension-api-test";

    struct Unreachable;

    impl net::Transport for Unreachable {
        fn exchange(
            &self,
            _request: net::WireRequest,
            _budget: net::HopBudget,
        ) -> Pin<Box<dyn Future<Output = Result<net::WireResponse, net::NetError>> + Send + '_>>
        {
            Box::pin(async { Err(net::NetError::RejectedRequest) })
        }

        fn websocket(
            &self,
            _request: net::WireWebSocketRequest,
            _budget: net::HopBudget,
        ) -> Pin<Box<dyn Future<Output = Result<net::WireWebSocket, net::NetError>> + Send + '_>>
        {
            Box::pin(async { Err(net::NetError::RejectedRequest) })
        }
    }

    struct ManualClock {
        epoch: SystemTime,
        base: Instant,
        offset: AtomicU64,
    }

    impl ManualClock {
        fn new() -> Self {
            Self {
                epoch: SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000),
                base: Instant::now(),
                offset: AtomicU64::new(0),
            }
        }

        fn advance(&self, millis: u64) {
            self.offset.fetch_add(millis, Ordering::Relaxed);
        }

        fn elapsed(&self) -> Duration {
            Duration::from_millis(self.offset.load(Ordering::Relaxed))
        }
    }

    impl rt::ClockSource for ManualClock {
        fn wall(&self) -> SystemTime {
            self.epoch + self.elapsed()
        }

        fn monotonic(&self) -> Instant {
            self.base + self.elapsed()
        }

        fn is_manual(&self) -> bool {
            true
        }
    }

    fn manifest() -> Vec<u8> {
        br#"{"manifest_version": 3, "name": "Api", "version": "1.0",
            "permissions": ["storage", "alarms"],
            "optional_permissions": ["tabs"],
            "optional_host_permissions": ["https://b.test/*"],
            "commands": {"probe": {"description": "Probe command"}},
            "options_page": "options.html"}"#
            .to_vec()
    }

    fn files() -> FileMap {
        let mut files = FileMap::new();
        files
            .insert(
                PackagePath::parse("manifest.json").expect("path"),
                manifest(),
            )
            .expect("unique");
        files
            .insert(
                PackagePath::parse("options.html").expect("path"),
                b"<!doctype html><title>Options</title>".to_vec(),
            )
            .expect("unique");
        files
    }

    fn install_source() -> ExtensionInstallSource {
        ExtensionInstallSource::UnpackedFiles {
            root_path_for_id: UnpackedRootPath::new(ROOT.into()).expect("root"),
            files: files(),
        }
    }

    fn caller(extension: ExtensionId, assignment: u64) -> ExtensionCaller {
        ExtensionCaller {
            extension,
            assignment: RendererAssignmentId::new(assignment),
            tab: Some(assignment.saturating_add(10)),
            frame: Some(0),
            url: Some(format!("{}/page.html", extension.host())),
            kind: ExtensionContextKind::Document,
        }
    }

    struct Seen {
        events: Arc<Mutex<Vec<ExtensionApiEvent>>>,
        _subscription: crate::extension::ExtensionEventSubscription,
    }

    impl Seen {
        fn lock(&self) -> std::sync::MutexGuard<'_, Vec<ExtensionApiEvent>> {
            self.events.lock().unwrap_or_else(PoisonError::into_inner)
        }
    }

    const OBSERVER: u64 = 1_000_000;

    fn events(api: &Arc<ExtensionApi>, extension: ExtensionId) -> Seen {
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        let subscription = api.hub().subscribe(
            extension,
            RendererAssignmentId::new(OBSERVER),
            super::super::ExtensionListenerKind::ExtensionContext,
            Box::new(move |event, _frame| {
                sink.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(event.clone());
                true
            }),
        );
        for event in [WakeableEvent::RuntimeConnect, WakeableEvent::RuntimeMessage] {
            value(api.dispatch(
                &caller(extension, OBSERVER),
                ExtensionApiCall::Runtime(RuntimeApiCall::ListenerRegistered {
                    event,
                    added: true,
                }),
            ));
        }
        Seen {
            events,
            _subscription: subscription,
        }
    }

    async fn api_with(
        clock: rt::Clock,
        permission_request: Option<Arc<PermissionRequestHandler>>,
    ) -> (Arc<ExtensionApi>, ExtensionId) {
        let registry = Arc::new(
            ExtensionRegistry::open(
                Arc::new(MemoryProfileStorage),
                net::Agent::with_transport(
                    net::AgentOptions {
                        clock: clock.clone(),
                        ..net::AgentOptions::default()
                    },
                    Arc::new(Unreachable),
                ),
            )
            .expect("registry"),
        );
        let (id, _) = registry
            .install(
                install_source(),
                GrantedPermissions::new(
                    [
                        ::extensions::Permission::Storage,
                        ::extensions::Permission::Alarms,
                    ],
                    [],
                ),
                InstallLifetime::Session,
            )
            .await
            .expect("install");
        let api = ExtensionApi::open(
            registry,
            Arc::new(MemoryProfileStorage),
            clock,
            vec!["en-US".to_owned(), "en".to_owned()],
            permission_request,
            false,
            false,
            crate::browser::TabRegistry::new(),
            Arc::new(crate::storage::CookieStores::default()),
        )
        .expect("api");
        (api, id)
    }

    async fn api() -> (Arc<ExtensionApi>, ExtensionId) {
        api_with(rt::Clock::default(), None).await
    }

    async fn api_with_dnr() -> (Arc<ExtensionApi>, ExtensionId) {
        let registry = Arc::new(
            ExtensionRegistry::open(
                Arc::new(MemoryProfileStorage),
                net::Agent::with_transport(
                    net::AgentOptions {
                        clock: rt::Clock::default(),
                        ..net::AgentOptions::default()
                    },
                    Arc::new(Unreachable),
                ),
            )
            .expect("registry"),
        );
        let (id, _) = registry
            .install(
                crate::extension::test_support::dnr_install_source(),
                GrantedPermissions::new(
                    [::extensions::Permission::DeclarativeNetRequest],
                    [::extensions::MatchPattern::parse("<all_urls>").expect("pattern")],
                ),
                InstallLifetime::Session,
            )
            .await
            .expect("install");
        let api = ExtensionApi::open(
            registry,
            Arc::new(MemoryProfileStorage),
            rt::Clock::default(),
            vec!["en-US".to_owned(), "en".to_owned()],
            None,
            false,
            false,
            crate::browser::TabRegistry::new(),
            Arc::new(crate::storage::CookieStores::default()),
        )
        .expect("api");
        (api, id)
    }

    fn dnr(value: DeclarativeNetRequestApiCall) -> ExtensionApiCall {
        ExtensionApiCall::DeclarativeNetRequest(value)
    }

    fn value(reply: ExtensionApiReply) -> StructuredValue {
        match reply {
            ExtensionApiReply::Value(value) => value,
            other => panic!("expected a value, got {other:?}"),
        }
    }

    fn object(entries: &[(&str, StructuredValue)]) -> StructuredValue {
        StructuredValue::Object(
            entries
                .iter()
                .map(|(key, value)| ((*key).to_owned(), value.clone()))
                .collect(),
        )
    }

    // https://developer.chrome.com/docs/extensions/reference/api/commands — getAll reports the manifest's commands, and onCommand carries the declared name.
    #[tokio::test]
    async fn commands_get_all_reports_the_manifest_and_on_command_reaches_the_extension() {
        let (api, id) = api().await;
        let caller = caller(id, 1);
        assert_eq!(
            value(api.dispatch(&caller, ExtensionApiCall::Commands(CommandsApiCall::GetAll))),
            StructuredValue::Array(vec![object(&[
                ("name", StructuredValue::String("probe".to_owned())),
                (
                    "description",
                    StructuredValue::String("Probe command".to_owned())
                ),
                ("shortcut", StructuredValue::String(String::new())),
                ("global", StructuredValue::Bool(false)),
            ])])
        );

        let seen = events(&api, id);
        assert!(api.dispatch_extension_command(id, "probe", None));
        assert!(!api.dispatch_extension_command(id, "unknown", None));
        let seen = seen.lock();
        assert!(matches!(
            seen.as_slice(),
            [ExtensionApiEvent::Commands(
                ::extensions::CommandsApiEvent::Command { command, tab }
            )] if command == "probe" && tab.is_none()
        ));
    }

    #[tokio::test]
    async fn a_document_listener_routes_connects_without_waking_the_worker() {
        let (api, id) = api().await;
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        let _subscription = api.hub().subscribe(
            id,
            RendererAssignmentId::new(1),
            super::super::ExtensionListenerKind::ExtensionContext,
            Box::new(move |event, _frame| {
                sink.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(event.clone());
                true
            }),
        );
        value(api.dispatch(
            &caller(id, 1),
            ExtensionApiCall::Runtime(RuntimeApiCall::ListenerRegistered {
                event: WakeableEvent::RuntimeConnect,
                added: true,
            }),
        ));
        value(api.dispatch(
            &caller(id, 2),
            ExtensionApiCall::Runtime(RuntimeApiCall::Connect { name: None }),
        ));
        assert!(matches!(
            seen.lock().unwrap_or_else(PoisonError::into_inner).last(),
            Some(ExtensionApiEvent::Runtime(
                RuntimeApiEvent::PortConnect { .. }
            ))
        ));
        assert!(
            !api.prefs
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .listens(id, WakeableEvent::RuntimeConnect)
        );
    }

    #[tokio::test]
    async fn a_service_worker_registers_a_wake_listener() {
        let (api, id) = api().await;
        let mut worker = caller(id, 1);
        worker.kind = ExtensionContextKind::ServiceWorker;
        value(api.dispatch(
            &worker,
            ExtensionApiCall::Runtime(RuntimeApiCall::ListenerRegistered {
                event: WakeableEvent::RuntimeStartup,
                added: true,
            }),
        ));
        assert!(api.worker_listens(id, &ExtensionApiEvent::Runtime(RuntimeApiEvent::Startup)));
        value(api.dispatch(
            &worker,
            ExtensionApiCall::Runtime(RuntimeApiCall::ListenerRegistered {
                event: WakeableEvent::RuntimeStartup,
                added: false,
            }),
        ));
        assert!(!api.worker_listens(id, &ExtensionApiEvent::Runtime(RuntimeApiEvent::Startup)));
    }

    #[tokio::test]
    async fn a_content_script_kind_gets_only_the_documented_subset() {
        let (api, id) = api().await;
        let mut script = caller(id, 1);
        script.kind = ExtensionContextKind::ContentScript;
        // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#understand-content-script-capabilities — the single caller kind decides every gate.
        for call in [
            ExtensionApiCall::Runtime(RuntimeApiCall::OpenOptionsPage),
            ExtensionApiCall::Runtime(RuntimeApiCall::ListenerRegistered {
                event: WakeableEvent::RuntimeStartup,
                added: true,
            }),
            ExtensionApiCall::Alarms(AlarmsApiCall::GetAll),
        ] {
            let reply = api.dispatch(&script, call);
            assert!(
                matches!(reply, ExtensionApiReply::Error { .. }),
                "{reply:?}"
            );
        }
        assert!(!api.worker_listens(id, &ExtensionApiEvent::Runtime(RuntimeApiEvent::Startup)));
        assert!(matches!(
            api.dispatch(
                &script,
                ExtensionApiCall::Runtime(RuntimeApiCall::GetManifest)
            ),
            ExtensionApiReply::Value(_)
        ));
    }

    #[tokio::test]
    async fn a_document_does_not_take_a_worker_startup_event() {
        let (api, id) = api().await;
        let mut worker = caller(id, 1);
        worker.kind = ExtensionContextKind::ServiceWorker;
        value(api.dispatch(
            &worker,
            ExtensionApiCall::Runtime(RuntimeApiCall::ListenerRegistered {
                event: WakeableEvent::RuntimeStartup,
                added: true,
            }),
        ));
        api.mark_startup();
        assert!(matches!(
            api.startup_events_for(&caller(id, 2)).as_slice(),
            []
        ));
        assert!(matches!(
            api.startup_events_for(&worker).as_slice(),
            [ExtensionApiEvent::Runtime(RuntimeApiEvent::Startup)]
        ));
        assert!(matches!(api.startup_events_for(&worker).as_slice(), []));
    }

    #[tokio::test]
    async fn storage_round_trips_and_reports_changes() {
        let (api, id) = api().await;
        let caller = caller(id, 1);
        let seen = events(&api, id);
        let StructuredValue::Object(items) = object(&[
            ("name", StructuredValue::String("tiny".to_owned())),
            ("count", StructuredValue::Number(2.0)),
        ]) else {
            unreachable!()
        };
        value(api.dispatch(
            &caller,
            ExtensionApiCall::Storage(StorageApiCall::Set {
                area: StorageAreaName::Local,
                items,
            }),
        ));
        assert_eq!(
            value(api.dispatch(
                &caller,
                ExtensionApiCall::Storage(StorageApiCall::Get {
                    area: StorageAreaName::Local,
                    query: StorageQuery::Keys(vec!["name".to_owned()]),
                }),
            )),
            object(&[("name", StructuredValue::String("tiny".to_owned()))])
        );
        assert_eq!(
            value(api.dispatch(
                &caller,
                ExtensionApiCall::Storage(StorageApiCall::GetBytesInUse {
                    area: StorageAreaName::Local,
                    keys: None,
                }),
            )),
            // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/storage/settings_storage_quota_enforcer.cc — an item costs its key length plus its JSON length, and the integral number 2 serializes as "2".
            StructuredValue::Number(16.0)
        );
        value(api.dispatch(
            &caller,
            ExtensionApiCall::Storage(StorageApiCall::Remove {
                area: StorageAreaName::Local,
                keys: vec!["count".to_owned()],
            }),
        ));
        let seen = seen.lock();
        assert_eq!(seen.len(), 2);
        let ExtensionApiEvent::Storage(::extensions::StorageApiEvent::Changed { changes, .. }) =
            &seen[0]
        else {
            panic!("expected a storage change");
        };
        assert_eq!(
            changes["name"].new_value,
            Some(StructuredValue::String("tiny".to_owned()))
        );
        assert_eq!(
            changes["count"].new_value,
            Some(StructuredValue::Number(2.0))
        );
    }

    #[tokio::test]
    async fn sync_quotas_reject_oversized_values() {
        let (api, id) = api().await;
        let caller = caller(id, 1);
        let huge = "x".repeat(9000);
        let reply = api.dispatch(
            &caller,
            ExtensionApiCall::Storage(StorageApiCall::Set {
                area: StorageAreaName::Sync,
                items: [("big".to_owned(), StructuredValue::String(huge))].into(),
            }),
        );
        assert!(matches!(
            reply,
            ExtensionApiReply::Error { ref message } if message == "QUOTA_BYTES_PER_ITEM quota exceeded"
        ));
    }

    #[tokio::test]
    async fn the_managed_area_is_read_only() {
        let (api, id) = api().await;
        let caller = caller(id, 1);
        assert_eq!(
            value(api.dispatch(
                &caller,
                ExtensionApiCall::Storage(StorageApiCall::Get {
                    area: StorageAreaName::Managed,
                    query: StorageQuery::All,
                }),
            )),
            StructuredValue::Object(BTreeMap::default())
        );
        assert!(matches!(
            api.dispatch(
                &caller,
                ExtensionApiCall::Storage(StorageApiCall::Clear {
                    area: StorageAreaName::Managed,
                }),
            ),
            ExtensionApiReply::Error { .. }
        ));
    }

    #[tokio::test]
    async fn alarms_fire_and_reschedule_on_the_manual_clock() {
        let clock = Arc::new(ManualClock::new());
        let (api, id) = api_with(rt::Clock::new(Arc::clone(&clock)), None).await;
        let caller = caller(id, 1);
        let seen = events(&api, id);
        value(api.dispatch(
            &caller,
            ExtensionApiCall::Alarms(AlarmsApiCall::Create {
                name: "tick".to_owned(),
                info: AlarmCreateInfo {
                    when: Some(1_700_000_001_000.0),
                    delay_in_minutes: None,
                    period_in_minutes: Some(1.0),
                },
            }),
        ));
        assert_eq!(
            value(api.dispatch(&caller, ExtensionApiCall::Alarms(AlarmsApiCall::GetAll))),
            StructuredValue::Array(vec![object(&[
                ("name", StructuredValue::String("tick".to_owned())),
                (
                    "scheduledTime",
                    StructuredValue::Number(1_700_000_001_000.0)
                ),
                ("periodInMinutes", StructuredValue::Number(1.0)),
            ])])
        );
        clock.advance(1000);
        api.fire_due();
        {
            let seen = seen.lock();
            assert!(matches!(
                seen.as_slice(),
                [ExtensionApiEvent::Alarms(::extensions::AlarmsApiEvent::Alarm { alarm })]
                    if alarm.name == "tick" && (alarm.scheduled_time - 1_700_000_001_000.0).abs() < 0.5
            ));
        }
        assert_eq!(
            value(api.dispatch(&caller, ExtensionApiCall::Alarms(AlarmsApiCall::GetAll))),
            StructuredValue::Array(vec![object(&[
                ("name", StructuredValue::String("tick".to_owned())),
                (
                    "scheduledTime",
                    StructuredValue::Number(1_700_000_061_000.0)
                ),
                ("periodInMinutes", StructuredValue::Number(1.0)),
            ])])
        );
    }

    #[tokio::test]
    async fn optional_permissions_need_a_gesture_and_an_embedder_decision() {
        let handler: Arc<PermissionRequestHandler> = Arc::new(|request| {
            request
                .permissions
                .permissions
                .iter()
                .all(|permission| permission == "tabs")
        });
        let (api, id) = api_with(rt::Clock::default(), Some(handler)).await;
        let caller = caller(id, 1);
        let tabs = PermissionsSet {
            permissions: vec!["tabs".to_owned()],
            origins: Vec::new(),
        };
        assert_eq!(
            value(api.dispatch(
                &caller,
                ExtensionApiCall::Permissions(PermissionsApiCall::Contains {
                    requested: tabs.clone(),
                }),
            )),
            StructuredValue::Bool(false)
        );
        assert!(matches!(
            api.dispatch(
                &caller,
                ExtensionApiCall::Permissions(PermissionsApiCall::Request {
                    requested: tabs.clone(),
                    user_gesture: false,
                }),
            ),
            ExtensionApiReply::Error { ref message }
                if message == "This function must be called during a user gesture."
        ));
        assert_eq!(
            value(api.dispatch(
                &caller,
                ExtensionApiCall::Permissions(PermissionsApiCall::Request {
                    requested: tabs.clone(),
                    user_gesture: true,
                }),
            )),
            StructuredValue::Bool(true)
        );
        assert_eq!(
            value(api.dispatch(
                &caller,
                ExtensionApiCall::Permissions(PermissionsApiCall::Contains {
                    requested: tabs.clone(),
                }),
            )),
            StructuredValue::Bool(true)
        );
        assert_eq!(
            value(api.dispatch(
                &caller,
                ExtensionApiCall::Permissions(PermissionsApiCall::Remove { requested: tabs }),
            )),
            StructuredValue::Bool(true)
        );
    }

    #[tokio::test]
    async fn a_permission_the_manifest_did_not_declare_is_not_requestable() {
        let handler: Arc<PermissionRequestHandler> = Arc::new(|_| true);
        let (api, id) = api_with(rt::Clock::default(), Some(handler)).await;
        let caller = caller(id, 1);
        assert!(matches!(
            api.dispatch(
                &caller,
                ExtensionApiCall::Permissions(PermissionsApiCall::Request {
                    requested: PermissionsSet {
                        permissions: vec!["history".to_owned()],
                        origins: Vec::new(),
                    },
                    user_gesture: true,
                }),
            ),
            ExtensionApiReply::Error { ref message }
                if message == "Only permissions specified in the manifest may be requested."
        ));
    }

    #[tokio::test]
    async fn without_an_embedder_handler_a_request_is_denied() {
        let (api, id) = api_with(rt::Clock::default(), None).await;
        let caller = caller(id, 1);
        assert_eq!(
            value(api.dispatch(
                &caller,
                ExtensionApiCall::Permissions(PermissionsApiCall::Request {
                    requested: PermissionsSet {
                        permissions: vec!["tabs".to_owned()],
                        origins: Vec::new(),
                    },
                    user_gesture: true,
                }),
            )),
            StructuredValue::Bool(false)
        );
    }

    #[tokio::test]
    async fn runtime_values_come_from_the_browser() {
        let (api, id) = api().await;
        let caller = caller(id, 1);
        assert_eq!(
            value(api.dispatch(
                &caller,
                ExtensionApiCall::Runtime(RuntimeApiCall::GetUrl {
                    path: "page.html".to_owned(),
                }),
            )),
            StructuredValue::String(format!("{}/page.html", id.host()))
        );
        let manifest = value(api.dispatch(
            &caller,
            ExtensionApiCall::Runtime(RuntimeApiCall::GetManifest),
        ));
        assert_eq!(
            manifest.as_object().expect("manifest object")["name"],
            StructuredValue::String("Api".to_owned())
        );
        assert_eq!(
            value(api.dispatch(
                &caller,
                ExtensionApiCall::Runtime(RuntimeApiCall::GetPlatformInfo),
            ))
            .as_object()
            .expect("platform object")
            .len(),
            2
        );
        assert_eq!(
            value(api.dispatch(
                &caller,
                ExtensionApiCall::I18n(I18nApiCall::GetMessage {
                    name: "absent".to_owned(),
                    substitutions: Vec::new(),
                })
            )),
            StructuredValue::String(String::new())
        );
        assert_eq!(
            value(api.dispatch(&caller, ExtensionApiCall::I18n(I18nApiCall::GetUILanguage))),
            StructuredValue::String("en-US".to_owned())
        );
    }

    #[tokio::test]
    async fn a_message_reaches_the_other_context_and_answers_the_sender() {
        let (api, id) = api().await;
        let sender = caller(id, 1);
        let receiver = caller(id, 2);
        let seen = events(&api, id);
        let reply = api.dispatch(
            &sender,
            ExtensionApiCall::Runtime(RuntimeApiCall::SendMessage {
                message: StructuredValue::String("hello".to_owned()),
            }),
        );
        let request_id = match reply {
            ExtensionApiReply::Pending(id) => id,
            other => panic!("expected a pending message, got {other:?}"),
        };
        let seen_message = seen.lock().clone();
        let ExtensionApiEvent::Runtime(RuntimeApiEvent::Message {
            request_id: delivered,
            message,
            sender: message_sender,
        }) = &seen_message[0]
        else {
            panic!("expected a message event");
        };
        assert_eq!(*delivered, request_id);
        assert_eq!(*message, StructuredValue::String("hello".to_owned()));
        assert_eq!(message_sender.id, id);
        value(api.dispatch(
            &receiver,
            ExtensionApiCall::Runtime(RuntimeApiCall::SendResponse {
                request_id,
                response: Some(StructuredValue::String("hi".to_owned())),
                handled: true,
            }),
        ));
        let seen = seen.lock();
        assert!(matches!(
            seen.last(),
            Some(ExtensionApiEvent::Runtime(RuntimeApiEvent::MessageResponse {
                request_id: answered,
                response: Some(StructuredValue::String(response)),
                error: None,
            })) if *answered == request_id && response == "hi"
        ));
    }

    #[tokio::test]
    async fn a_message_with_no_receiver_reports_the_chrome_error() {
        let (api, id) = api().await;
        let error = api.dispatch(
            &caller(id, 1),
            ExtensionApiCall::Runtime(RuntimeApiCall::SendMessage {
                message: StructuredValue::Null,
            }),
        );
        assert!(matches!(
            error,
            ExtensionApiReply::Error { ref message }
                if message == "Could not establish connection. Receiving end does not exist."
        ));
    }

    #[tokio::test]
    async fn ports_deliver_messages_both_ways() {
        let (api, id) = api().await;
        let source = caller(id, 1);
        let seen = events(&api, id);
        let endpoint = match api.dispatch(
            &source,
            ExtensionApiCall::Runtime(RuntimeApiCall::Connect {
                name: Some("work".to_owned()),
            }),
        ) {
            ExtensionApiReply::Value(StructuredValue::Number(endpoint)) => {
                #[expect(
                    clippy::cast_possible_truncation,
                    clippy::cast_sign_loss,
                    reason = "a port endpoint id is a small positive integer"
                )]
                let endpoint = endpoint as u64;
                endpoint
            }
            other => panic!("expected a port, got {other:?}"),
        };
        let target = {
            let seen = seen.lock();
            match seen.first() {
                Some(ExtensionApiEvent::Runtime(RuntimeApiEvent::PortConnect {
                    endpoint,
                    name,
                    ..
                })) => {
                    assert_eq!(name.as_deref(), Some("work"));
                    *endpoint
                }
                other => panic!("expected a connect event, got {other:?}"),
            }
        };
        value(api.dispatch(
            &source,
            ExtensionApiCall::Runtime(RuntimeApiCall::PostPortMessage {
                endpoint,
                message: StructuredValue::String("one".to_owned()),
            }),
        ));
        assert!(matches!(
            seen.lock().last(),
            Some(ExtensionApiEvent::Runtime(RuntimeApiEvent::PortMessage {
                endpoint: delivered,
                ..
            })) if *delivered == target
        ));
        value(api.dispatch(
            &caller(id, 2),
            ExtensionApiCall::Runtime(RuntimeApiCall::PostPortMessage {
                endpoint: target,
                message: StructuredValue::String("two".to_owned()),
            }),
        ));
        assert!(matches!(
            seen.lock().last(),
            Some(ExtensionApiEvent::Runtime(RuntimeApiEvent::PortMessage {
                endpoint: delivered,
                ..
            })) if *delivered == endpoint
        ));
        value(api.dispatch(
            &source,
            ExtensionApiCall::Runtime(RuntimeApiCall::DisconnectPort { endpoint }),
        ));
        assert!(matches!(
            seen.lock().last(),
            Some(ExtensionApiEvent::Runtime(RuntimeApiEvent::PortDisconnect {
                endpoint: delivered,
                error: None,
            })) if *delivered == target
        ));
    }

    #[tokio::test]
    async fn a_connect_with_no_listener_disconnects_the_opener() {
        let (api, id) = api().await;
        let seen = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&seen);
        let _subscription = api.hub().subscribe(
            id,
            RendererAssignmentId::new(1),
            super::super::ExtensionListenerKind::ExtensionContext,
            Box::new(move |event, _frame| {
                sink.lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(event.clone());
                true
            }),
        );
        let reply = api.dispatch(
            &caller(id, 1),
            ExtensionApiCall::Runtime(RuntimeApiCall::Connect {
                name: Some("work".to_owned()),
            }),
        );
        let StructuredValue::Number(source) = value(reply) else {
            panic!("expected a port");
        };
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "a port endpoint id is a small positive integer"
        )]
        let source = source as u64;
        assert!(matches!(
            seen.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .last(),
            Some(ExtensionApiEvent::Runtime(RuntimeApiEvent::PortDisconnect {
                endpoint,
                error: Some(message),
            })) if *endpoint == source
                && message == "Could not establish connection. Receiving end does not exist."
        ));
        assert!(
            !api.ports
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .endpoints
                .contains_key(&source)
        );
    }

    #[tokio::test]
    async fn assignment_release_disconnects_its_ports() {
        let (api, id) = api().await;
        let seen = events(&api, id);
        let _ = api.dispatch(
            &caller(id, 1),
            ExtensionApiCall::Runtime(RuntimeApiCall::Connect { name: None }),
        );
        api.release_assignment(RendererAssignmentId::new(1));
        assert!(matches!(
            seen.lock().last(),
            Some(ExtensionApiEvent::Runtime(
                RuntimeApiEvent::PortDisconnect { .. }
            ))
        ));
    }

    #[tokio::test]
    async fn startup_events_wait_for_a_context() {
        let (api, id) = api().await;
        api.mark_startup();
        let events = api.take_startup_events(id);
        assert!(matches!(
            events.as_slice(),
            [ExtensionApiEvent::Runtime(RuntimeApiEvent::Startup)]
        ));
        assert_eq!(api.take_startup_events(id), []);
    }

    #[tokio::test]
    async fn an_install_event_reaches_a_running_context() {
        let (api, id) = api().await;
        let seen = events(&api, id);
        api.installed(id, InstallReason::Update, Some("0.9".to_owned()));
        assert!(matches!(
            seen.lock().last(),
            Some(ExtensionApiEvent::Runtime(RuntimeApiEvent::Installed { details }))
                if details.reason == InstallReason::Update
                    && details.previous_version.as_deref() == Some("0.9")
        ));
    }

    #[test]
    fn storage_data_keeps_the_session_area_out_of_the_profile() {
        let mut data = StorageData::default();
        data.session
            .entry(ExtensionId::from_path(std::path::Path::new(ROOT)))
            .or_default()
            .insert("key".to_owned(), StructuredValue::Bool(true));
        let encoded = serde_json::to_string(&data).expect("encode");
        assert!(!encoded.contains("key"));
    }

    fn rule(value: &serde_json::Value) -> StructuredValue {
        StructuredValue::from_json(value)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#method-updateDynamicRules
    #[tokio::test]
    async fn declarative_rules_need_the_grant_and_round_trip_normalized() {
        let (plain, plain_id) = api().await;
        let denied = plain.dispatch(
            &caller(plain_id, 1),
            dnr(DeclarativeNetRequestApiCall::UpdateDynamicRules(
                UpdateRuleOptions {
                    remove_rule_ids: Vec::new(),
                    add_rules: vec![rule(&serde_json::json!({
                        "id": 1,
                        "action": {"type": "block"},
                        "condition": {"urlFilter": "blocked.example"}
                    }))],
                },
            )),
        );
        assert!(matches!(
            denied,
            ExtensionApiReply::Error { ref message }
                if message == "You do not have permission to use this function."
        ));

        let (api, id) = api_with_dnr().await;
        let caller = caller(id, 1);
        value(api.dispatch(
            &caller,
            dnr(DeclarativeNetRequestApiCall::UpdateDynamicRules(
                UpdateRuleOptions {
                    remove_rule_ids: Vec::new(),
                    add_rules: vec![rule(&serde_json::json!({
                        "id": 1,
                        "action": {"type": "block"},
                        "condition": {"urlFilter": "blocked.example"}
                    }))],
                },
            )),
        ));
        assert_eq!(
            value(api.dispatch(
                &caller,
                dnr(DeclarativeNetRequestApiCall::GetDynamicRules { rule_ids: None }),
            )),
            StructuredValue::Array(vec![rule(&serde_json::json!({
                "id": 1,
                "action": {"type": "block"},
                "condition": {"urlFilter": "blocked.example"}
            }))])
        );
        assert_eq!(
            value(api.dispatch(
                &caller,
                dnr(DeclarativeNetRequestApiCall::GetDynamicRules {
                    rule_ids: Some(vec![2]),
                }),
            )),
            StructuredValue::Array(Vec::new())
        );
        assert_eq!(
            value(api.dispatch(
                &caller,
                dnr(DeclarativeNetRequestApiCall::GetDynamicRules {
                    rule_ids: Some(Vec::new()),
                }),
            )),
            StructuredValue::Array(Vec::new())
        );
    }

    #[tokio::test]
    async fn a_fractional_rule_id_is_rejected_instead_of_rounded() {
        let (api, id) = api_with_dnr().await;
        let caller = caller(id, 1);
        let reply = api.dispatch(
            &caller,
            dnr(DeclarativeNetRequestApiCall::UpdateDynamicRules(
                UpdateRuleOptions {
                    remove_rule_ids: Vec::new(),
                    add_rules: vec![rule(&serde_json::json!({
                        "id": 1.5,
                        "action": {"type": "block"},
                        "condition": {"urlFilter": "blocked.example"}
                    }))],
                },
            )),
        );
        assert!(matches!(
            reply,
            ExtensionApiReply::Error { ref message }
                if message == "Rule with id 0 specifies an incorrect value for the \"id\" key."
        ));
        assert_eq!(
            value(api.dispatch(
                &caller,
                dnr(DeclarativeNetRequestApiCall::GetDynamicRules { rule_ids: None }),
            )),
            StructuredValue::Array(Vec::new()),
            "a fractional id must not be stored"
        );
    }

    #[tokio::test]
    async fn dynamic_rules_enforce_the_unsafe_rule_limit() {
        let (api, id) = api_with_dnr().await;
        let rules = (1..=5001)
            .map(|rule_id| {
                rule(&serde_json::json!({
                    "id": rule_id,
                    "action": {"type": "redirect", "redirect": {"url": "https://example.test/"}},
                    "condition": {"urlFilter": "x"}
                }))
            })
            .collect();
        let reply = api.dispatch(
            &caller(id, 1),
            dnr(DeclarativeNetRequestApiCall::UpdateDynamicRules(
                UpdateRuleOptions {
                    remove_rule_ids: Vec::new(),
                    add_rules: rules,
                },
            )),
        );
        assert!(matches!(
            reply,
            ExtensionApiReply::Error { ref message }
                if message == "Dynamic unsafe rule count exceeded."
        ));
    }

    #[tokio::test]
    async fn session_rules_match_requests_and_regex_support_reports() {
        let (api, id) = api_with_dnr().await;
        let caller = caller(id, 1);
        value(api.dispatch(
            &caller,
            dnr(DeclarativeNetRequestApiCall::UpdateSessionRules(
                UpdateRuleOptions {
                    remove_rule_ids: Vec::new(),
                    add_rules: vec![rule(&serde_json::json!({
                        "id": 7,
                        "action": {"type": "block"},
                        "condition": {"requestDomains": ["blocked.example"], "tabIds": [31337]}
                    }))],
                },
            )),
        ));
        let matched = value(api.dispatch(
            &caller,
            dnr(DeclarativeNetRequestApiCall::TestMatchOutcome(
                TestMatchRequest {
                    url: "https://blocked.example/path".to_owned(),
                    initiator: None,
                    method: Method::Get,
                    resource_type: ResourceType::Image,
                    tab_id: Some(31337),
                    top_url: None,
                    response_headers: None,
                },
            )),
        ));
        assert_eq!(
            matched,
            rule(&serde_json::json!({
                "matchedRules": [{"ruleId": 7, "rulesetId": "_session"}]
            }))
        );
        let wrong_tab = value(api.dispatch(
            &caller,
            dnr(DeclarativeNetRequestApiCall::TestMatchOutcome(
                TestMatchRequest {
                    url: "https://blocked.example/path".to_owned(),
                    initiator: None,
                    method: Method::Get,
                    resource_type: ResourceType::Image,
                    tab_id: Some(1),
                    top_url: None,
                    response_headers: None,
                },
            )),
        ));
        assert_eq!(wrong_tab, rule(&serde_json::json!({"matchedRules": []})));
        assert!(matches!(
            api.dispatch(
                &caller,
                dnr(DeclarativeNetRequestApiCall::TestMatchOutcome(
                    TestMatchRequest {
                        url: "http:://example.example".to_owned(),
                        initiator: None,
                        method: Method::Get,
                        resource_type: ResourceType::SubFrame,
                        tab_id: None,
                        top_url: None,
                        response_headers: None,
                    },
                )),
            ),
            ExtensionApiReply::Error { ref message } if message == "Invalid test request URL."
        ));
        assert_eq!(
            value(api.dispatch(
                &caller,
                dnr(DeclarativeNetRequestApiCall::IsRegexSupported(
                    RegexOptions {
                        regex: "[0-9]+".to_owned(),
                        is_case_sensitive: true,
                        require_capturing: false,
                    }
                )),
            )),
            rule(&serde_json::json!({"isSupported": true}))
        );
        assert_eq!(
            value(api.dispatch(
                &caller,
                dnr(DeclarativeNetRequestApiCall::IsRegexSupported(
                    RegexOptions {
                        regex: "[a-9]+".to_owned(),
                        is_case_sensitive: true,
                        require_capturing: false,
                    }
                )),
            )),
            rule(&serde_json::json!({"isSupported": false, "reason": "syntaxError"}))
        );
    }

    #[tokio::test]
    async fn test_match_outcome_rejects_the_internal_non_http_method() {
        let (api, id) = api_with_dnr().await;
        assert!(matches!(
            api.dispatch(
                &caller(id, 1),
                dnr(DeclarativeNetRequestApiCall::TestMatchOutcome(
                    TestMatchRequest {
                        url: "https://blocked.example/path".to_owned(),
                        initiator: None,
                        method: Method::NonHttp,
                        resource_type: ResourceType::SubFrame,
                        tab_id: None,
                        top_url: None,
                        response_headers: None,
                    },
                )),
            ),
            ExtensionApiReply::Error { ref message }
                if message == "Invalid test request method."
        ));
    }

    #[tokio::test]
    async fn static_ruleset_state_is_updated_and_read_back() {
        let (api, id) = api_with_dnr().await;
        let caller = caller(id, 1);
        assert_eq!(
            value(api.dispatch(
                &caller,
                dnr(DeclarativeNetRequestApiCall::GetEnabledRulesets),
            )),
            StructuredValue::Array(vec![StructuredValue::String("main".to_owned())])
        );
        value(api.dispatch(
            &caller,
            dnr(DeclarativeNetRequestApiCall::UpdateEnabledRulesets(
                UpdateRulesetOptions {
                    disable_ruleset_ids: vec!["main".to_owned()],
                    enable_ruleset_ids: Vec::new(),
                },
            )),
        ));
        assert_eq!(
            value(api.dispatch(
                &caller,
                dnr(DeclarativeNetRequestApiCall::GetEnabledRulesets),
            )),
            StructuredValue::Array(Vec::new())
        );
        assert!(matches!(
            api.dispatch(
                &caller,
                dnr(DeclarativeNetRequestApiCall::UpdateEnabledRulesets(
                    UpdateRulesetOptions {
                        disable_ruleset_ids: Vec::new(),
                        enable_ruleset_ids: vec!["invalid_rules".to_owned()],
                    },
                )),
            ),
            ExtensionApiReply::Error { ref message } if message == "Invalid ruleset id: invalid_rules."
        ));
        value(api.dispatch(
            &caller,
            dnr(DeclarativeNetRequestApiCall::UpdateStaticRules(
                UpdateStaticRulesOptions {
                    ruleset_id: "main".to_owned(),
                    disable_rule_ids: vec![3],
                    enable_rule_ids: Vec::new(),
                },
            )),
        ));
        assert_eq!(
            value(api.dispatch(
                &caller,
                dnr(DeclarativeNetRequestApiCall::GetDisabledRuleIds {
                    ruleset_id: "main".to_owned(),
                }),
            )),
            StructuredValue::Array(vec![StructuredValue::Number(3.0)])
        );
        assert!(matches!(
            api.dispatch(
                &caller,
                dnr(DeclarativeNetRequestApiCall::GetDisabledRuleIds {
                    ruleset_id: "invalid_rules".to_owned(),
                }),
            ),
            ExtensionApiReply::Error { ref message } if message == "Invalid ruleset id: invalid_rules."
        ));
        let available = value(api.dispatch(
            &caller,
            dnr(DeclarativeNetRequestApiCall::GetAvailableStaticRuleCount),
        ));
        assert_eq!(
            available,
            StructuredValue::Number(330_000.0),
            "a fresh extension sees its guaranteed minimum plus the whole global pool"
        );
    }

    #[test]
    fn an_action_count_update_without_badge_text_is_rejected() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        runtime.block_on(async {
            let (api, id) = api_with_dnr().await;
            let reply = api.dispatch(
                &caller(id, 1),
                dnr(DeclarativeNetRequestApiCall::SetExtensionActionOptions(
                    ExtensionActionOptions {
                        display_action_count_as_badge_text: None,
                        tab_update: Some(TabActionCountUpdate {
                            tab_id: 1,
                            increment: 1,
                        }),
                    },
                )),
            );
            assert!(matches!(
                reply,
                ExtensionApiReply::Error { ref message }
                    if message == "Cannot increment action count unless displaying action count as badge text."
            ));
        });
    }

    #[test]
    fn a_registered_script_names_the_pattern_that_failed() {
        assert_eq!(
            super::validate_match_patterns("s", &["invalid**match////".to_owned()], &[]),
            Err(
                "Script with ID 's' has invalid value for matches[0]: Missing scheme separator."
                    .to_owned()
            )
        );
        assert_eq!(
            super::validate_match_patterns(
                "s",
                &["chrome://newtab/".to_owned()],
                &["https://example/*".to_owned()]
            ),
            Err("Script with ID 's' has invalid value for matches[0]: Invalid scheme.".to_owned())
        );
        assert_eq!(
            super::validate_match_patterns(
                "s",
                &["https://example/*".to_owned()],
                &["chrome-extension://abcdefghijklmnopabcdefghijklmnop/".to_owned()]
            ),
            Err(
                "Script with ID 's' has invalid value for exclude_matches[0]: Invalid scheme."
                    .to_owned()
            )
        );
        assert!(
            super::validate_match_patterns("s", &["*://example.com/*".to_owned()], &[]).is_ok()
        );
    }

    #[test]
    fn a_fallback_origin_pattern_must_match_every_path() {
        assert_eq!(
            super::validate_match_origin_as_fallback(&["https://example/path".to_owned()], true),
            Err(
                "The path component for scripts with 'match_origin_as_fallback' must be '*'."
                    .to_owned()
            )
        );
        assert!(
            super::validate_match_origin_as_fallback(&["https://example/*".to_owned()], true)
                .is_ok()
        );
        assert!(
            super::validate_match_origin_as_fallback(&["https://example/path".to_owned()], false)
                .is_ok()
        );
    }
}
