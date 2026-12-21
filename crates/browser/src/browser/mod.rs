mod task;

pub(crate) use self::task::{RegistryError, TabChange, TabRegistry, TabSnapshot};

use std::fmt;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use tokio::sync::{broadcast, mpsc, oneshot, watch};
use url::Url;

use self::task::{BrowserTask, Subsystems};
use crate::actor::{NavigationInitiator, TabHandle, TabId};
use crate::automation::{AutomationSession, AutomationSessionId};
use crate::carrier::RendererCarrier;
use crate::config::BrowserConfig;
use crate::context::{
    BrowserContext, ExtensionOptions, ResolvedUserContextOptions, UserContextId, UserContextOptions,
};
use crate::intercept::NetworkBroker;
use crate::manager::{RendererProcessManager, RendererState, SpawnError};
use crate::network::{TransportConfig, TransportOverrides, UnsupportedTransportOption};
use crate::profile::ProfilePersistence;
use crate::prompt::PromptBroker;
use crate::storage::{
    OriginStorage, StorageState, changed_origins, group_origin_rows, origin_storage_rows,
};
use crate::window::{TabPlacement, TabSlot, Window, WindowError, WindowId, WindowStateRequest};
use renderer::InitScriptId;
use webstorage::{StorageChange, StorageKey, StorageKind};

const BROWSER_COMMAND_CAPACITY: usize = 256;
const LIFECYCLE_EVENT_CAPACITY: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BrowserLifecycleEvent {
    TabCreated {
        tab: TabId,
        window: WindowId,
        user_context: UserContextId,
        opener: Option<TabId>,
        // https://w3c.github.io/webdriver-bidi/#original-opener
        original_opener: Option<(TabId, renderer::FrameId)>,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Inspector/#event-targetCrashed
    RendererCrashed {
        tab: TabId,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Inspector/#event-targetReloadedAfterCrash
    RendererReloadedAfterCrash {
        tab: TabId,
    },
    TabClosed {
        tab: TabId,
        window: WindowId,
        user_context: UserContextId,
        // https://w3c.github.io/webdriver-bidi/#original-opener
        original_opener: Option<(TabId, renderer::FrameId)>,
        // https://w3c.github.io/webdriver-bidi/#event-browsingContext-contextDestroyed — the frame tree as it was just before the tab closed.
        frames: Vec<crate::FrameInfo>,
    },
}

#[derive(Clone)]
pub(crate) struct LifecycleNotifier {
    events: broadcast::Sender<BrowserLifecycleEvent>,
}

impl LifecycleNotifier {
    fn new() -> Self {
        Self {
            events: broadcast::Sender::new(LIFECYCLE_EVENT_CAPACITY),
        }
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<BrowserLifecycleEvent> {
        self.events.subscribe()
    }

    pub(crate) fn notify(&self, event: BrowserLifecycleEvent) {
        let _ = self.events.send(event);
    }
}

#[derive(Clone)]
pub struct BrowserOptions {
    pub config: BrowserConfig,
    pub persistence: ProfilePersistence,
    pub transport: TransportConfig,
    pub carrier: Arc<dyn RendererCarrier>,
    // https://developer.chrome.com/docs/extensions/reference/api/permissions#method-request — the embedder decides whether an optional permission is granted; without a handler the browser denies.
    pub permission_request: Option<Arc<crate::extension::PermissionRequestHandler>>,
    // https://developer.chrome.com/docs/extensions/reference/api/test — chrome.test exists only when the embedder runs a test corpus.
    pub extension_test: bool,
}

impl fmt::Debug for BrowserOptions {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("BrowserOptions")
            .field("config", &self.config)
            .field("persistence", &self.persistence)
            .finish_non_exhaustive()
    }
}

pub struct Browser {
    handle: BrowserHandle,
}

#[derive(Clone)]
pub(crate) struct BrowserServices {
    commands: mpsc::Sender<Command>,
    closed: watch::Receiver<bool>,
    context: Arc<BrowserContext>,
    tabs: TabRegistry,
    prompt_broker: Arc<PromptBroker>,
}

#[derive(Clone)]
pub struct BrowserHandle {
    services: BrowserServices,
    renderers: Arc<RendererProcessManager>,
    // https://wicg.github.io/ua-client-hints/#http-ua-hints
    identity: Arc<net::ValidIdentity>,
    lifecycle: LifecycleNotifier,
    network_broker: Arc<NetworkBroker>,
    next_automation_session: Arc<AtomicU64>,
    // https://w3c.github.io/webdriver-bidi/#command-browser-setClientWindowState — the viewports of one transition are set before the next one starts.
    window_transition: Arc<tokio::sync::Mutex<()>>,
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — an inspector names a running extension worker by its script and scope
#[derive(Clone, Debug)]
pub struct ExtensionServiceWorker {
    pub worker: u64,
    pub extension: ::extensions::ExtensionId,
    pub script_url: String,
    pub scope: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewTabOptions {
    pub user_context: UserContextId,
    pub placement: TabPlacement,
    // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-create — an active tab is selected in its window, and the window takes focus.
    pub active: bool,
    pub index: Option<i64>,
}

impl NewTabOptions {
    #[must_use]
    pub const fn in_current_window(user_context: UserContextId) -> Self {
        Self {
            user_context,
            placement: TabPlacement::CurrentWindow,
            active: true,
            index: None,
        }
    }
}

pub(crate) struct OpenWindowOptions {
    pub(crate) url: Option<Url>,
    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#submit-as-entity-body
    pub(crate) payload: renderer::NavigationPayload,
    pub(crate) target: renderer::TargetName,
    pub(crate) source: Option<TabId>,
    // https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-navigation-browsing-context-flag
    pub(crate) source_frame: renderer::FrameId,
    pub(crate) opener: renderer::OpenerPolicy,
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
    pub(crate) initiator: NavigationInitiator,
    // https://html.spec.whatwg.org/multipage/browsers.html#popup-sandboxing-flag-set
    pub(crate) popup_sandbox: renderer::SandboxFlags,
    // https://html.spec.whatwg.org/multipage/browsers.html#process-isolation
    pub(crate) opener_assignment: Option<Arc<crate::assignment::Assignment>>,
}

pub(crate) struct OpenedTab {
    pub(crate) handle: TabHandle,
    pub(crate) local: Option<renderer::LocalWindowInit>,
}

pub(super) enum Command {
    CreateTab {
        user_context: UserContextId,
        slot: TabSlot,
        reply: oneshot::Sender<Result<TabHandle, BrowserError>>,
    },
    CloseTab {
        id: TabId,
        reply: oneshot::Sender<Result<(), BrowserError>>,
    },
    CreateUserContext {
        options: Box<ResolvedUserContextOptions>,
        reply: oneshot::Sender<UserContextId>,
    },
    RemoveUserContext {
        id: UserContextId,
        reply: oneshot::Sender<Result<(), BrowserError>>,
    },
    OpenWindow {
        options: Box<OpenWindowOptions>,
        reply: oneshot::Sender<Result<OpenedTab, BrowserError>>,
    },
    // https://developer.chrome.com/docs/extensions/reference/api/offscreen — the browser owns the hidden document, so create and close go through the task that owns the tab registry.
    CreateOffscreen {
        extension: ::extensions::ExtensionId,
        url: Url,
        reply: oneshot::Sender<Result<TabId, BrowserError>>,
    },
    CloseOffscreen {
        extension: ::extensions::ExtensionId,
        reply: oneshot::Sender<Result<bool, BrowserError>>,
    },
    Close {
        accepted: oneshot::Sender<()>,
        reply: oneshot::Sender<io::Result<()>>,
    },
    RequestClose,
}

impl Browser {
    pub fn new(options: BrowserOptions) -> Result<Self, BrowserOpenError> {
        if !rt::available() {
            return Err(BrowserOpenError::RuntimeUnavailable);
        }
        let store = options
            .persistence
            .open(&options.config.profile)
            .map_err(BrowserOpenError::Profile)?;
        let transport = options.transport.clone();
        let carrier = Arc::clone(&options.carrier);
        let renderer_call_policy = options.config.renderer_call_policy;
        let network_broker = Arc::new(NetworkBroker::new());
        let prompt_broker = Arc::new(PromptBroker::new());
        let tabs = TabRegistry::new();
        let context = Arc::new(
            BrowserContext::open(
                store,
                options.config.network,
                transport,
                Arc::clone(&network_broker),
                ExtensionOptions {
                    permission_request: options.permission_request.clone(),
                    test_enabled: options.extension_test,
                    allow_user_scripts: options.config.allow_user_scripts,
                },
                options.config.service_worker_idle_timeout.duration(),
                tabs.clone(),
            )
            .map_err(BrowserOpenError::Profile)?,
        );
        context.extension_api().mark_startup();
        let identity = Arc::new(context.identity());
        let (commands, commands_rx) = mpsc::channel(BROWSER_COMMAND_CAPACITY);
        let (closed_tx, closed) = watch::channel(false);
        let lifecycle = LifecycleNotifier::new();
        let services = BrowserServices {
            commands,
            closed,
            context: Arc::clone(&context),
            tabs: tabs.clone(),
            prompt_broker: Arc::clone(&prompt_broker),
        };
        let renderers = Arc::new(RendererProcessManager::new(
            context.session_storage(),
            services.clone(),
            tabs.clone(),
            (*identity).clone(),
            context.clock(),
            carrier,
            renderer_call_policy,
        ));
        let handle = BrowserHandle {
            services,
            renderers: Arc::clone(&renderers),
            identity: Arc::clone(&identity),
            lifecycle: lifecycle.clone(),
            network_broker: Arc::clone(&network_broker),
            next_automation_session: Arc::new(AtomicU64::new(1)),
            window_transition: Arc::new(tokio::sync::Mutex::new(())),
        };
        context.extension_api().attach_tabs(&tabs);
        let task = BrowserTask::new(
            commands_rx,
            closed_tx,
            Subsystems {
                context,
                tabs,
                renderers,
                lifecycle,
                network_broker,
                prompt_broker,
            },
        );
        rt::spawn(task.run());
        Ok(Self { handle })
    }

    #[must_use]
    pub fn handle(&self) -> &BrowserHandle {
        &self.handle
    }

    pub async fn close(self) -> io::Result<()> {
        self.handle.close().await
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        self.handle.request_close();
    }
}

impl BrowserServices {
    #[must_use]
    pub(crate) fn is_closed(&self) -> bool {
        *self.closed.borrow() || self.commands.is_closed()
    }

    fn ensure_open(&self) -> Result<(), BrowserError> {
        if self.is_closed() {
            Err(BrowserError::Stopped)
        } else {
            Ok(())
        }
    }

    async fn call<T>(
        &self,
        build: impl FnOnce(oneshot::Sender<T>) -> Command,
    ) -> Result<T, BrowserError> {
        let (tx, rx) = oneshot::channel();
        self.commands
            .send(build(tx))
            .await
            .map_err(|_| BrowserError::Stopped)?;
        rx.await.map_err(|_| BrowserError::Stopped)
    }

    #[must_use]
    pub(crate) fn prompt_broker(&self) -> &Arc<PromptBroker> {
        &self.prompt_broker
    }

    #[must_use]
    pub(crate) fn extension_api(&self) -> &Arc<crate::extension::ExtensionApi> {
        self.context.extension_api()
    }

    pub(crate) fn tab(&self, id: TabId) -> Result<TabHandle, BrowserError> {
        self.ensure_open()?;
        self.tabs.tab(id).ok_or(BrowserError::UnknownTab)
    }

    pub(crate) async fn create_tab(
        &self,
        user_context: &UserContextId,
    ) -> Result<TabHandle, BrowserError> {
        self.create_tab_with(NewTabOptions::in_current_window(user_context.clone()))
            .await
    }

    pub(crate) async fn create_tab_with(
        &self,
        options: NewTabOptions,
    ) -> Result<TabHandle, BrowserError> {
        let NewTabOptions {
            user_context,
            placement,
            active,
            index,
        } = options;
        self.call(|reply| Command::CreateTab {
            user_context,
            slot: TabSlot {
                placement,
                active,
                index,
            },
            reply,
        })
        .await?
    }

    pub(crate) async fn close_tab(&self, id: TabId) -> Result<(), BrowserError> {
        self.call(|reply| Command::CloseTab { id, reply }).await??;
        self.context.extension_api().actions().tab_closed(id);
        Ok(())
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#close-a-top-level-traversable
    pub(crate) async fn close_tab_unless_canceled(
        &self,
        id: TabId,
    ) -> Result<TabClose, TabCloseError> {
        let permit = self
            .tab(id)
            .map_err(TabCloseError::Browser)?
            .prompt_to_unload(renderer::FrameId::MAIN)
            .await
            .map_err(TabCloseError::UnloadCheck)?;
        if permit.is_none() {
            return Ok(TabClose::Canceled);
        }
        self.close_tab(id).await.map_err(TabCloseError::Browser)?;
        Ok(TabClose::Closed)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/offscreen — the browser creates and closes the hidden extension page, and no caller names its tab.
    pub(crate) async fn create_offscreen_document(
        &self,
        extension: ::extensions::ExtensionId,
        url: Url,
    ) -> Result<TabId, BrowserError> {
        self.call(|reply| Command::CreateOffscreen {
            extension,
            url,
            reply,
        })
        .await?
    }

    pub(crate) async fn close_offscreen_document(
        &self,
        extension: ::extensions::ExtensionId,
    ) -> Result<bool, BrowserError> {
        self.call(|reply| Command::CloseOffscreen { extension, reply })
            .await?
    }

    #[must_use]
    pub(crate) fn has_offscreen_document(&self, extension: ::extensions::ExtensionId) -> bool {
        self.tabs.offscreen_tab(extension).is_some()
    }

    pub(crate) async fn open_window(
        &self,
        options: OpenWindowOptions,
    ) -> Result<OpenedTab, BrowserError> {
        self.call(|reply| Command::OpenWindow {
            options: Box::new(options),
            reply,
        })
        .await?
    }

    // https://developer.chrome.com/docs/extensions/reference/api/action#event-onClicked
    pub(crate) async fn trigger_extension_action(
        &self,
        id: ::extensions::ExtensionId,
        tab: TabId,
    ) -> Result<crate::extension::ExtensionActionResult, crate::extension::ExtensionTriggerError>
    {
        self.ensure_open()?;
        let source = self
            .tabs
            .tab(tab)
            .ok_or(crate::extension::ExtensionTriggerError::UnknownTab(tab))?;
        // https://developer.chrome.com/docs/extensions/develop/concepts/activeTab — invoking the action grants this tab's origin until it navigates elsewhere.
        if let Some(snapshot) = self.tabs.snapshot(tab) {
            self.context
                .extension_api()
                .grant_active_tab(id, tab, &snapshot.url);
        }
        let popup = self
            .context
            .extension_api()
            .action_view(id, Some(tab))
            .popup;
        if popup.is_none() {
            // https://developer.chrome.com/docs/extensions/reference/api/action#method-setPopup — an unknown extension still reports itself.
            self.context.extensions().action_popup(id)?;
        }
        let Some(popup_path) = popup else {
            let click = crate::extension::ExtensionActionClick { extension: id, tab };
            if let Some(snapshot) = self.tabs.snapshot(tab) {
                self.context.extension_api().action_clicked(id, &snapshot);
            }
            return Ok(crate::extension::ExtensionActionResult::Clicked(click));
        };
        // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/ui/views/extensions/extension_popup.cc — the popup is its own window, so the tab that opened it stays the active tab of the normal window.
        let popup = self
            .create_tab_with(NewTabOptions {
                user_context: source.user_context().clone(),
                placement: self.tabs.placement_beside(tab),
                active: false,
                index: None,
            })
            .await?;
        self.context.extension_api().actions().tie(popup.id(), tab);
        // https://developer.chrome.com/docs/extensions/reference/api/action#method-setPopup — a popup set from the API is already an absolute extension URL; a manifest one is a relative path.
        let url = if popup_path.starts_with("chrome-extension://") {
            popup_path
        } else {
            format!("{}/{}", id.host(), popup_path.trim_start_matches('/'))
        };
        let navigation = popup.goto(&url).await;
        if let Err(error) = navigation {
            self.context
                .extension_api()
                .actions()
                .tab_closed(popup.id());
            let _ = self.close_tab(popup.id()).await;
            return Err(error.into());
        }
        Ok(crate::extension::ExtensionActionResult::Popup(popup))
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-query — the popup answers the tab its action was triggered from
    #[must_use]
    pub(crate) fn extension_popup_tied_tab(&self, popup: TabId) -> Option<TabId> {
        self.context.extension_api().actions().tied_tab(popup)
    }
}

impl BrowserHandle {
    // https://wicg.github.io/ua-client-hints/#http-ua-hints
    #[must_use]
    pub fn identity(&self) -> &net::ValidIdentity {
        &self.identity
    }

    #[must_use]
    pub fn subscribe(&self) -> broadcast::Receiver<BrowserLifecycleEvent> {
        self.lifecycle.subscribe()
    }

    #[must_use]
    pub fn subscribe_extension_test_events(
        &self,
    ) -> broadcast::Receiver<crate::extension::ExtensionTestEvent> {
        self.services
            .context
            .extension_api()
            .subscribe_test_events()
    }

    #[must_use]
    pub fn extension_test_enabled(&self) -> bool {
        self.services.context.extension_api().test_enabled()
    }

    pub fn configure_extension_test(&self, config: crate::extension::ExtensionTestConfig) {
        self.services.context.extension_api().configure_test(config);
    }

    #[must_use]
    pub fn reply_extension_test_message(
        &self,
        id: u64,
        response: Option<String>,
        error: Option<String>,
    ) -> bool {
        self.services
            .context
            .extension_api()
            .reply_test_message(id, response, error)
    }

    #[must_use]
    pub fn send_extension_test_message(
        &self,
        extension: ::extensions::ExtensionId,
        data: String,
        last_message: bool,
    ) -> bool {
        self.services
            .context
            .extension_api()
            .send_test_message(extension, data, last_message)
    }

    #[must_use]
    pub fn network_broker(&self) -> &Arc<NetworkBroker> {
        &self.network_broker
    }

    #[must_use]
    pub fn prompt_broker(&self) -> &Arc<PromptBroker> {
        &self.services.prompt_broker
    }

    pub async fn register_font(&self, bytes: Vec<u8>) -> Result<(), BrowserError> {
        self.ensure_open()?;
        self.renderers.register_font(bytes).await;
        Ok(())
    }

    // https://w3c.github.io/webdriver-bidi/#command-webExtension-install
    pub async fn install_extension(
        &self,
        source: crate::extension::ExtensionInstallSource,
        granted: crate::extension::GrantedPermissions,
        lifetime: crate::extension::InstallLifetime,
    ) -> Result<::extensions::ExtensionId, crate::extension::ExtensionInstallError> {
        let (id, previous_version) = self
            .services
            .context
            .extensions()
            .install(source, granted, lifetime)
            .await?;
        self.services.context.extension_api().forget_extension(id);
        self.services.context.register_extension_worker(id).await;
        let reason = if previous_version.is_some() {
            ::extensions::InstallReason::Update
        } else {
            ::extensions::InstallReason::Install
        };
        self.services
            .context
            .extension_api()
            .installed(id, reason, previous_version);
        Ok(id)
    }

    // https://w3c.github.io/webdriver-bidi/#command-webExtension-install — the command has no grant field, so the install grants the manifest's own declaration
    pub async fn install_extension_declared(
        &self,
        source: crate::extension::ExtensionInstallSource,
        lifetime: crate::extension::InstallLifetime,
    ) -> Result<::extensions::ExtensionId, crate::extension::ExtensionInstallError> {
        let (id, previous_version) = self
            .services
            .context
            .extensions()
            .install_declared(source, lifetime)
            .await?;
        self.services.context.extension_api().forget_extension(id);
        self.services.context.register_extension_worker(id).await;
        let reason = if previous_version.is_some() {
            ::extensions::InstallReason::Update
        } else {
            ::extensions::InstallReason::Install
        };
        self.services
            .context
            .extension_api()
            .installed(id, reason, previous_version);
        Ok(id)
    }

    // https://w3c.github.io/webdriver-bidi/#command-webExtension-uninstall
    pub fn uninstall_extension(
        &self,
        id: ::extensions::ExtensionId,
    ) -> Result<(), crate::extension::ExtensionUninstallError> {
        let result = self.services.context.extensions().uninstall(id);
        if result.is_ok() {
            self.services.context.extension_api().forget_extension(id);
            // https://developer.chrome.com/docs/extensions/reference/api/offscreen — an offscreen document closes with its extension.
            if let Some(tab) = self.services.tabs.remove_offscreen_tab(id) {
                let handle = self.clone();
                rt::spawn(async move {
                    let _result = handle.close_tab(tab).await;
                });
            }
        }
        result
    }

    #[must_use]
    pub fn extensions(&self) -> Vec<crate::extension::InstalledExtension> {
        self.services.context.extensions().installed()
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — the inspector lists each running extension worker as its own target
    #[must_use]
    pub fn extension_service_workers(&self) -> Vec<ExtensionServiceWorker> {
        let Some(partition) = self
            .services
            .context
            .partition_services(&UserContextId::default_context())
        else {
            return Vec::new();
        };
        partition
            .service_workers
            .running_extension_workers()
            .into_iter()
            .map(|target| ExtensionServiceWorker {
                worker: target.worker,
                extension: target.extension,
                script_url: target.script_url,
                scope: target.scope,
            })
            .collect()
    }

    // https://w3c.github.io/ServiceWorker/#start-register-algorithm — a browser-owned registration has no client document, so the caller waits for the job instead of a page promise.
    pub async fn register_service_worker(
        &self,
        user_context: &UserContextId,
        storage_key: &str,
        input: service_workers::RegisterInput,
    ) -> Result<service_workers::RegistrationSnapshot, BrowserError> {
        self.ensure_open()?;
        let key =
            service_workers::StorageKey::parse(storage_key).ok_or(BrowserError::InvalidOrigin)?;
        let partition = self
            .services
            .context
            .partition_services(user_context)
            .ok_or(BrowserError::UnknownUserContext)?;
        let broker = Arc::clone(&partition.service_workers);
        broker
            .register_clientless(&key, input)
            .await
            .map_err(BrowserError::ServiceWorker)
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — an automation session evaluates in a running extension worker's global
    pub async fn execute_extension_worker_script(
        &self,
        worker: u64,
        source: renderer::ScriptSource,
        timeout: Option<std::time::Duration>,
    ) -> Result<renderer::RemoteValue, renderer::TabError> {
        let Some(partition) = self
            .services
            .context
            .partition_services(&UserContextId::default_context())
        else {
            return Err(renderer::TabError::UnknownFrame { frame: worker });
        };
        partition
            .service_workers
            .execute_extension_worker_script(worker, source, timeout)
            .await
    }

    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate — an awaited promise in an extension worker settles in that worker's own event loop
    pub async fn wait_for_extension_worker_js(
        &self,
        worker: u64,
        source: renderer::ScriptSource,
    ) -> Result<bool, renderer::TabError> {
        let Some(partition) = self
            .services
            .context
            .partition_services(&UserContextId::default_context())
        else {
            return Err(renderer::TabError::UnknownFrame { frame: worker });
        };
        partition
            .service_workers
            .wait_for_extension_worker_js(worker, source)
            .await
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#method-getDynamicRules
    pub fn get_dynamic_rules(
        &self,
        id: ::extensions::ExtensionId,
    ) -> Result<Vec<dnr::Rule>, crate::extension::DnrApiError> {
        self.services.context.extensions().get_dynamic_rules(id)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#method-updateDynamicRules
    pub fn update_dynamic_rules(
        &self,
        id: ::extensions::ExtensionId,
        remove: &[dnr::RuleId],
        add: Vec<dnr::Rule>,
    ) -> Result<(), crate::extension::DnrApiError> {
        self.services
            .context
            .extensions()
            .update_dynamic_rules(id, remove, add)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#method-getSessionRules
    pub fn get_session_rules(
        &self,
        id: ::extensions::ExtensionId,
    ) -> Result<Vec<dnr::Rule>, crate::extension::DnrApiError> {
        self.services.context.extensions().get_session_rules(id)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#method-updateSessionRules
    pub fn update_session_rules(
        &self,
        id: ::extensions::ExtensionId,
        remove: &[dnr::RuleId],
        add: Vec<dnr::Rule>,
    ) -> Result<(), crate::extension::DnrApiError> {
        self.services
            .context
            .extensions()
            .update_session_rules(id, remove, add)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#method-getEnabledRulesets
    pub fn static_rulesets(
        &self,
        id: ::extensions::ExtensionId,
    ) -> Result<Vec<crate::extension::RulesetSummary>, crate::extension::DnrApiError> {
        self.services.context.extensions().static_rulesets(id)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#method-updateEnabledRulesets
    pub fn update_enabled_rulesets(
        &self,
        id: ::extensions::ExtensionId,
        enable: &[String],
        disable: &[String],
    ) -> Result<(), crate::extension::DnrApiError> {
        self.services
            .context
            .extensions()
            .update_enabled_rulesets(id, enable, disable)
    }

    #[must_use]
    pub fn has_extension(&self, id: ::extensions::ExtensionId) -> bool {
        self.services.context.extensions().contains(id)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/action#event-onClicked
    pub async fn trigger_extension_action(
        &self,
        id: ::extensions::ExtensionId,
        tab: TabId,
    ) -> Result<crate::extension::ExtensionActionResult, crate::extension::ExtensionTriggerError>
    {
        self.services.trigger_extension_action(id, tab).await
    }

    #[must_use]
    pub fn extension_popup_tied_tab(&self, popup: TabId) -> Option<TabId> {
        self.services.extension_popup_tied_tab(popup)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/commands#event-onCommand — an embedder reports a keyboard shortcut, and Chrome hands the listener the tab that was active when it fired.
    #[must_use]
    pub fn dispatch_extension_command(
        &self,
        id: ::extensions::ExtensionId,
        command: &str,
        tab: Option<TabId>,
    ) -> bool {
        let snapshot = tab
            .or_else(|| {
                let windows = self.services.tabs.windows();
                windows
                    .current_in(&UserContextId::default_context())
                    .and_then(|window| windows.selected_tab(window))
            })
            .and_then(|tab| self.services.tabs.snapshot(tab));
        self.services
            .context
            .extension_api()
            .dispatch_extension_command(id, command, snapshot.as_ref())
    }

    // https://developer.chrome.com/docs/extensions/reference/api/action — an embedder reads the effective state (per-tab layered over global) and draws the toolbar entry.
    #[must_use]
    pub fn extension_action_view(
        &self,
        id: ::extensions::ExtensionId,
        tab: Option<TabId>,
    ) -> crate::extension::ExtensionActionView {
        self.services.context.extension_api().action_view(id, tab)
    }

    #[must_use]
    pub fn open_automation_session(&self) -> AutomationSession {
        let raw = self.next_automation_session.fetch_add(1, Ordering::Relaxed);
        AutomationSession::new(AutomationSessionId::new(raw), self.clone())
    }

    fn ensure_open(&self) -> Result<(), BrowserError> {
        self.services.ensure_open()
    }

    async fn call<T>(
        &self,
        build: impl FnOnce(oneshot::Sender<T>) -> Command,
    ) -> Result<T, BrowserError> {
        self.services.call(build).await
    }

    pub async fn create_tab(
        &self,
        user_context: &UserContextId,
    ) -> Result<TabHandle, BrowserError> {
        self.create_tab_with(NewTabOptions::in_current_window(user_context.clone()))
            .await
    }

    pub async fn create_tab_with(&self, options: NewTabOptions) -> Result<TabHandle, BrowserError> {
        self.services.create_tab_with(options).await
    }

    #[must_use]
    pub fn window_of(&self, tab: TabId) -> Option<WindowId> {
        self.services.tabs.windows().window_of(tab)
    }

    // https://w3c.github.io/webdriver-bidi/#command-browsingContext-activate
    pub async fn activate_tab(&self, tab: TabId) -> Result<(), BrowserError> {
        self.services.tabs.set_active(tab)?;
        self.sync_page_states().await;
        Ok(())
    }

    // https://w3c.github.io/webdriver-bidi/#get-the-client-window-info — the window is as large as the viewport of its selected tab.
    pub async fn window(&self, id: WindowId) -> Result<Window, WindowError> {
        let size = self.window_size(id).await?;
        self.services
            .tabs
            .windows()
            .view(id, size)
            .ok_or(WindowError::UnknownWindow(id))
    }

    // https://w3c.github.io/webdriver-bidi/#command-browser-getClientWindows
    pub async fn windows(&self) -> Result<Vec<Window>, BrowserError> {
        self.ensure_open()?;
        let ids = self.services.tabs.windows().ids();
        let mut windows = Vec::with_capacity(ids.len());
        for id in ids {
            match self.window(id).await {
                Ok(window) => windows.push(window),
                Err(error) => {
                    logging::debug!(target: "browser::window", "window {id} closed while it was listed: {error}");
                }
            }
        }
        Ok(windows)
    }

    // https://w3c.github.io/webdriver-bidi/#command-browser-setClientWindowState
    pub async fn set_window_state(
        &self,
        id: WindowId,
        request: WindowStateRequest,
    ) -> Result<Window, WindowError> {
        let transition = self.window_transition.lock().await;
        let current = self.window_size(id).await?;
        let size = self
            .services
            .tabs
            .windows()
            .transition(id, request, current)
            .ok_or(WindowError::UnknownWindow(id))?;
        if size != current {
            self.resize_window(id, size).await?;
        }
        drop(transition);
        self.sync_page_states().await;
        self.window(id).await
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#system-visibility-state — a client that manages windows tells each page whether its window shows it. Headless Chromium also reports every page as visible until then.
    pub async fn sync_page_states(&self) {
        let changes = self.services.tabs.windows().take_page_state_changes();
        for (tab, page) in changes {
            let Ok(handle) = self.tab(tab) else {
                continue;
            };
            if let Err(error) = handle.notify_page_state(page).await {
                logging::debug!(target: "browser::window", "tab {tab} closed before it learned its page state: {error}");
            }
        }
    }

    async fn window_size(&self, id: WindowId) -> Result<(u32, u32), WindowError> {
        let handle = self
            .services
            .tabs
            .windows()
            .selected_tab(id)
            .and_then(|tab| self.tab(tab).ok())
            .ok_or(WindowError::UnknownWindow(id))?;
        let viewport = handle.viewport().await.map_err(WindowError::Tab)?;
        Ok((viewport.width, viewport.height))
    }

    async fn resize_window(
        &self,
        id: WindowId,
        (width, height): (u32, u32),
    ) -> Result<(), WindowError> {
        let tabs = self.services.tabs.windows().tabs(id);
        for tab in tabs {
            let Ok(handle) = self.tab(tab) else {
                continue;
            };
            let viewport = handle.viewport().await.map_err(WindowError::Tab)?;
            handle
                .set_viewport(viewport.with_size(width, height))
                .await
                .map_err(WindowError::Tab)?;
        }
        Ok(())
    }

    pub fn all_tabs(&self) -> Result<Vec<TabId>, BrowserError> {
        self.ensure_open()?;
        Ok(self.services.tabs.ids())
    }

    pub fn tabs(&self, user_context: &UserContextId) -> Result<Vec<TabId>, BrowserError> {
        self.ensure_open()?;
        Ok(self.services.tabs.ids_in(user_context))
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — expose running service worker schedule state in a user context so paused-clock hosts observe worker timers and dials.
    pub async fn service_worker_schedule_state(
        &self,
        user_context: &UserContextId,
    ) -> renderer::ScheduleState {
        let Some(partition) = self.services.context.partition_services(user_context) else {
            return renderer::ScheduleState::default();
        };
        partition.service_workers.schedule_state().await
    }

    // https://tc39.es/ecma262/#sec-math.random
    pub async fn reseed_random(&self, seed: u64) -> Result<(), ReseedRandomError> {
        self.ensure_open().map_err(ReseedRandomError::Browser)?;
        let mut tabs = self.services.tabs.ids();
        tabs.sort_unstable();
        let mut index = 0_u64;
        for id in tabs {
            if let Some(tab) = self.services.tabs.tab(id) {
                tab.reseed_random(renderer::derive_random_seed(seed, index))
                    .await
                    .map_err(|error| ReseedRandomError::Tab { tab: id, error })?;
            }
            index += 1;
        }
        let mut user_contexts = self.services.context.user_contexts();
        user_contexts.sort_unstable_by(|left, right| left.as_str().cmp(right.as_str()));
        for user_context in user_contexts {
            if let Some(partition) = self.services.context.partition_services(&user_context) {
                partition
                    .service_workers
                    .reseed_random(renderer::derive_random_seed(seed, index))
                    .await
                    .map_err(|error| ReseedRandomError::ServiceWorkers {
                        user_context: user_context.clone(),
                        error,
                    })?;
            }
            index += 1;
        }
        Ok(())
    }

    // https://w3c.github.io/webdriver-bidi/#original-opener
    #[must_use]
    pub fn original_opener(&self, id: TabId) -> Option<(TabId, renderer::FrameId)> {
        self.services.tabs.original_opener(id)
    }

    pub fn tab(&self, id: TabId) -> Result<TabHandle, BrowserError> {
        self.services.tab(id)
    }

    pub async fn create_offscreen_document(
        &self,
        extension: ::extensions::ExtensionId,
        url: Url,
    ) -> Result<TabId, BrowserError> {
        self.services
            .create_offscreen_document(extension, url)
            .await
    }

    pub async fn close_offscreen_document(
        &self,
        extension: ::extensions::ExtensionId,
    ) -> Result<bool, BrowserError> {
        self.services.close_offscreen_document(extension).await
    }

    #[must_use]
    pub fn has_offscreen_document(&self, extension: ::extensions::ExtensionId) -> bool {
        self.services.has_offscreen_document(extension)
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#definitely-close-a-top-level-traversable
    pub async fn close_tab(&self, id: TabId) -> Result<(), BrowserError> {
        self.services.close_tab(id).await
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#close-a-top-level-traversable
    pub async fn close_tab_unless_canceled(&self, id: TabId) -> Result<TabClose, TabCloseError> {
        self.services.close_tab_unless_canceled(id).await
    }

    pub async fn create_user_context(&self) -> Result<UserContextId, BrowserError> {
        self.create_user_context_with(UserContextOptions::default())
            .await
    }

    pub async fn create_user_context_with(
        &self,
        options: UserContextOptions,
    ) -> Result<UserContextId, BrowserError> {
        let options = resolve_user_context_options(options)?;
        self.services
            .context
            .check_user_context_options(&options)
            .map_err(BrowserError::UnsupportedUserContextOption)?;
        self.call(|reply| Command::CreateUserContext {
            options: Box::new(options),
            reply,
        })
        .await
    }

    pub fn user_context_identity(
        &self,
        user_context: &UserContextId,
    ) -> Result<net::ValidIdentity, BrowserError> {
        self.ensure_open()?;
        self.services
            .context
            .user_context_identity(user_context)
            .ok_or(BrowserError::UnknownUserContext)
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setTimezoneOverride
    pub fn set_user_context_time_zone(
        &self,
        user_context: &UserContextId,
        time_zone: renderer::Override<renderer::TimeZone>,
    ) -> Result<(), BrowserError> {
        self.ensure_open()?;
        if self
            .services
            .context
            .set_user_context_time_zone(user_context, time_zone)
        {
            Ok(())
        } else {
            Err(BrowserError::UnknownUserContext)
        }
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setUserAgentOverride
    pub fn set_user_context_identity_override(
        &self,
        user_context: &UserContextId,
        identity: renderer::Override<net::ValidIdentity>,
    ) -> Result<(), BrowserError> {
        self.ensure_open()?;
        if self
            .services
            .context
            .set_user_context_identity_override(user_context, identity)
        {
            Ok(())
        } else {
            Err(BrowserError::UnknownUserContext)
        }
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setUserAgentOverride
    pub fn set_global_identity_override(
        &self,
        identity: renderer::Override<net::ValidIdentity>,
    ) -> Result<(), BrowserError> {
        self.ensure_open()?;
        self.services.context.set_global_identity_override(identity);
        Ok(())
    }

    // https://w3c.github.io/webdriver-bidi/#store-webdriver-configuration
    pub fn store_emulation(
        &self,
        target: crate::Target,
        update: crate::EmulationUpdate,
    ) -> Result<(), BrowserError> {
        self.ensure_open()?;
        if self.services.context.store_emulation(target, update) {
            Ok(())
        } else {
            Err(BrowserError::UnknownUserContext)
        }
    }

    // https://w3c.github.io/webdriver-bidi/#store-webdriver-configuration
    pub fn store_locale(
        &self,
        target: crate::Target,
        locale: Option<net::LanguageTag>,
    ) -> Result<(), BrowserError> {
        self.ensure_open()?;
        if self.services.context.store_locale(target, locale) {
            Ok(())
        } else {
            Err(BrowserError::UnknownUserContext)
        }
    }

    // https://w3c.github.io/webdriver-bidi/#command-browser-setDownloadBehavior
    // https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-setDownloadBehavior
    pub fn set_download_behavior(
        &self,
        target: crate::Target,
        behavior: Option<crate::DownloadBehavior>,
    ) -> Result<(), BrowserError> {
        self.ensure_open()?;
        if self
            .services
            .context
            .set_download_behavior(target, behavior)
        {
            Ok(())
        } else {
            Err(BrowserError::UnknownUserContext)
        }
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-downloadWillBegin
    // https://chromedevtools.github.io/devtools-protocol/tot/Browser/#event-downloadProgress
    #[must_use]
    pub fn subscribe_downloads(&self) -> broadcast::Receiver<crate::DownloadEvent> {
        self.services.context.downloads().subscribe()
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Browser/#method-cancelDownload
    pub fn cancel_download(&self, download: crate::DownloadId) -> Result<(), BrowserError> {
        self.ensure_open()?;
        known_download(self.services.context.downloads().cancel(download))
    }

    pub fn pause_download(&self, download: crate::DownloadId) -> Result<(), BrowserError> {
        self.ensure_open()?;
        known_download(self.services.context.downloads().pause(download))
    }

    pub fn resume_download(&self, download: crate::DownloadId) -> Result<(), BrowserError> {
        self.ensure_open()?;
        known_download(self.services.context.downloads().resume(download))
    }

    pub async fn add_context_init_script(
        &self,
        user_context: &UserContextId,
        source: String,
    ) -> Result<InitScriptId, BrowserError> {
        self.add_context_init_script_source(user_context, renderer::ScriptSource::Page(source))
            .await
    }

    // https://w3c.github.io/webdriver-bidi/#command-script-addPreloadScript
    pub async fn add_context_init_script_source(
        &self,
        user_context: &UserContextId,
        source: renderer::ScriptSource,
    ) -> Result<InitScriptId, BrowserError> {
        self.ensure_open()?;
        let id = self
            .services
            .context
            .add_context_init_script(user_context, source)
            .ok_or(BrowserError::UnknownUserContext)?;
        let Some(source) = self.services.context.context_init_script(user_context, id) else {
            return Ok(id);
        };
        for tab in self.services.tabs.ids_in(user_context) {
            let Ok(tab) = self.services.tab(tab) else {
                continue;
            };
            if let Err(error) = tab.install_context_script(id, Arc::clone(&source)).await {
                logging::debug!(target: "browser::init_scripts", "context script not pushed to tab {}: {error}", tab.id());
            }
        }
        Ok(id)
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding
    pub fn add_context_binding(
        &self,
        user_context: &UserContextId,
        name: &str,
    ) -> Result<(), BrowserError> {
        self.ensure_open()?;
        self.services
            .context
            .add_context_binding(user_context, name)
            .ok_or(BrowserError::UnknownUserContext)
    }

    // https://w3c.github.io/webdriver-bidi/#command-script-removePreloadScript
    pub async fn remove_context_init_script(
        &self,
        user_context: &UserContextId,
        id: InitScriptId,
    ) -> Result<bool, BrowserError> {
        self.ensure_open()?;
        let removed = self
            .services
            .context
            .remove_context_init_script(user_context, id)
            .ok_or(BrowserError::UnknownUserContext)?;
        if !removed {
            return Ok(false);
        }
        for tab in self.services.tabs.ids_in(user_context) {
            let Ok(tab) = self.services.tab(tab) else {
                continue;
            };
            if let Err(error) = tab.remove_context_script(id).await {
                logging::debug!(target: "browser::init_scripts", "context script not withdrawn from tab {}: {error}", tab.id());
            }
        }
        Ok(true)
    }

    pub async fn remove_user_context(&self, id: &UserContextId) -> Result<(), BrowserError> {
        self.call(|reply| Command::RemoveUserContext {
            id: id.clone(),
            reply,
        })
        .await?
    }

    pub fn user_contexts(&self) -> Result<Vec<UserContextId>, BrowserError> {
        self.ensure_open()?;
        Ok(self.services.context.user_contexts())
    }

    #[must_use]
    pub fn is_closed(&self) -> bool {
        self.services.is_closed()
    }

    pub async fn ensure_renderer_ready(&self) -> io::Result<()> {
        if self.is_closed() {
            return Err(stopped());
        }
        self.renderers.ensure_ready().await.map_err(io::Error::from)
    }

    pub fn warm_spare_renderer(&self) {
        self.renderers.warm_spare();
    }

    // https://developer.chrome.com/docs/extensions/reference/api/debugger — the embedder supplies the CDP transport, because this crate cannot name the protocol engine that depends on it.
    pub fn install_debugger_transport(
        &self,
        transport: Arc<dyn crate::extension::DebuggerTransport>,
    ) {
        self.services
            .context
            .extension_api()
            .attach_debugger_transport(transport);
    }

    pub async fn renderer_health(&self) -> RendererState {
        if self.is_closed() {
            return RendererState::Failed(SpawnError::Stopped);
        }
        self.renderers.health().await
    }

    pub fn cookie_records(
        &self,
        user_context: &UserContextId,
        url: &Url,
    ) -> Result<Vec<net::Cookie>, BrowserError> {
        self.ensure_open()?;
        Ok(self.services.context.cookie_records(user_context, url))
    }

    pub fn all_cookie_records(
        &self,
        user_context: &UserContextId,
    ) -> Result<Vec<net::Cookie>, BrowserError> {
        self.ensure_open()?;
        Ok(self.services.context.all_cookie_records(user_context))
    }

    pub fn matching_cookie_records(
        &self,
        user_context: &UserContextId,
        filter: &net::CookieFilter,
    ) -> Result<Vec<net::Cookie>, BrowserError> {
        self.ensure_open()?;
        Ok(self
            .services
            .context
            .matching_cookie_records(user_context, filter))
    }

    pub fn clear_cookies(&self, user_context: &UserContextId) -> Result<(), BrowserError> {
        self.ensure_open()?;
        self.services.context.clear_cookies(user_context);
        Ok(())
    }

    pub fn local_storage(
        &self,
        user_context: &UserContextId,
        origin: &str,
    ) -> Result<Vec<(String, String)>, BrowserError> {
        self.ensure_open()?;
        let key = StorageKey::parse(origin).ok_or(BrowserError::InvalidOrigin)?;
        let partition = self
            .services
            .context
            .partition_services(user_context)
            .ok_or(BrowserError::UnknownUserContext)?;
        Ok(partition.local_storage.sorted_entries(&key))
    }

    pub fn clear_local_storage(
        &self,
        user_context: &UserContextId,
        origin: &str,
    ) -> Result<(), BrowserError> {
        self.ensure_open()?;
        let key = StorageKey::parse(origin).ok_or(BrowserError::InvalidOrigin)?;
        let partition = self
            .services
            .context
            .partition_services(user_context)
            .ok_or(BrowserError::UnknownUserContext)?;
        if let Some(change) = partition.local_storage.clear(&key) {
            self.services.context.broadcast_storage_change(
                user_context,
                &key,
                StorageKind::Local,
                &change,
            );
        }
        Ok(())
    }

    pub fn session_storage(
        &self,
        tab: TabId,
        origin: &str,
    ) -> Result<Vec<(String, String)>, BrowserError> {
        self.ensure_open()?;
        let key = StorageKey::parse(origin).ok_or(BrowserError::InvalidOrigin)?;
        Ok(self
            .services
            .context
            .session_storage()
            .sorted_entries(tab, &key))
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#the-sessionstorage-attribute
    pub fn clear_session_storage(&self, tab: TabId, origin: &str) -> Result<(), BrowserError> {
        self.ensure_open()?;
        let key = StorageKey::parse(origin).ok_or(BrowserError::InvalidOrigin)?;
        self.services.context.session_storage().clear(tab, &key);
        Ok(())
    }

    pub fn export_session_storage(&self, tab: TabId) -> Result<Vec<OriginStorage>, BrowserError> {
        self.ensure_open()?;
        Ok(group_origin_rows(
            self.services.context.session_storage().export(tab),
        ))
    }

    pub fn import_session_storage(
        &self,
        tab: TabId,
        state: Vec<OriginStorage>,
    ) -> Result<(), BrowserError> {
        self.ensure_open()?;
        let rows = origin_storage_rows(state).ok_or(BrowserError::InvalidOrigin)?;
        self.services.context.session_storage().import(tab, rows);
        Ok(())
    }

    pub fn export_storage_state(
        &self,
        user_context: &UserContextId,
    ) -> Result<StorageState, BrowserError> {
        self.ensure_open()?;
        let partition = self
            .services
            .context
            .partition_services(user_context)
            .ok_or(BrowserError::UnknownUserContext)?;
        Ok(StorageState {
            cookies: partition.cookies.all_records(),
            local_storage: group_origin_rows(partition.local_storage.export()),
            indexed_db: group_origin_rows(partition.indexed_db.export()),
        })
    }

    pub async fn import_storage_state(
        &self,
        user_context: &UserContextId,
        state: StorageState,
    ) -> Result<(), BrowserError> {
        self.ensure_open()?;
        let partition = self
            .services
            .context
            .partition_services(user_context)
            .ok_or(BrowserError::UnknownUserContext)?;
        let local_storage =
            origin_storage_rows(state.local_storage).ok_or(BrowserError::InvalidOrigin)?;
        let indexed_db =
            origin_storage_rows(state.indexed_db).ok_or(BrowserError::InvalidOrigin)?;
        if !partition.cookies.can_restore(&state.cookies) {
            return Err(BrowserError::InvalidStorageState);
        }
        let previous = partition.local_storage.export();
        partition.local_storage.import(local_storage);
        partition.indexed_db.import(indexed_db);
        partition.cookies.clear();
        partition.cookies.import(state.cookies);
        let current = partition.local_storage.export();
        for origin in changed_origins(&previous, &current) {
            let Some(key) = StorageKey::parse(&origin) else {
                continue;
            };
            let change = StorageChange::Clear;
            self.services.context.broadcast_storage_change(
                user_context,
                &key,
                StorageKind::Local,
                &change,
            );
        }
        if user_context.is_default() {
            self.services
                .context
                .persist()
                .await
                .map_err(|_| BrowserError::PersistFailed)?;
        }
        Ok(())
    }

    pub fn clear_cache(&self, user_context: &UserContextId) -> Result<(), BrowserError> {
        self.ensure_open()?;
        self.services.context.clear_cache(user_context);
        Ok(())
    }

    pub fn set_cache_disabled(
        &self,
        user_context: &UserContextId,
        disabled: bool,
    ) -> Result<(), BrowserError> {
        self.ensure_open()?;
        self.services
            .context
            .set_cache_disabled(user_context, disabled);
        Ok(())
    }

    pub fn add_cookie(
        &self,
        user_context: &UserContextId,
        cookie: &str,
        url: &Url,
    ) -> Result<bool, BrowserError> {
        self.ensure_open()?;
        Ok(self.services.context.add_cookie(user_context, cookie, url))
    }

    pub fn set_direct_cookie(
        &self,
        user_context: &UserContextId,
        cookie: &net::DirectCookie,
    ) -> Result<bool, BrowserError> {
        self.ensure_open()?;
        Ok(self
            .services
            .context
            .set_direct_cookie(user_context, cookie))
    }

    pub fn delete_cookies(
        &self,
        user_context: &UserContextId,
        filter: &net::CookieFilter,
    ) -> Result<usize, BrowserError> {
        self.ensure_open()?;
        Ok(self.services.context.delete_cookies(user_context, filter))
    }

    pub fn delete_cookies_for_url(
        &self,
        user_context: &UserContextId,
        url: &Url,
        name: Option<&str>,
    ) -> Result<usize, BrowserError> {
        self.ensure_open()?;
        Ok(self
            .services
            .context
            .delete_cookies_for_url(user_context, url, name))
    }

    pub async fn wait_closed(&self) {
        let mut closed = self.services.closed.clone();
        while !*closed.borrow_and_update() {
            if closed.changed().await.is_err() {
                break;
            }
        }
    }

    pub async fn close(&self) -> io::Result<()> {
        let (accepted, accepted_rx) = oneshot::channel();
        let (reply, reply_rx) = oneshot::channel();
        // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — this bounds the command queue, so a run loop stuck in a page turn cannot hold the host that asked to close.
        let queued = async {
            self.services
                .commands
                .send(Command::Close { accepted, reply })
                .await
                .map_err(|_| stopped())?;
            accepted_rx.await.map_err(|_| stopped())
        };
        match rt::timeout(crate::SHUTDOWN_TIMEOUT * 4, queued).await {
            Ok(result) => result?,
            Err(_) => {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "browser close timed out",
                ));
            }
        }
        // https://source.chromium.org/chromium/chromium/src/+/main:services/network/network_context.cc — once the actor accepts, teardown bounds its own phases and the profile write blocks shutdown, as the BLOCK_SHUTDOWN cookie store does
        let result = reply_rx.await.map_err(|_| stopped())?;
        self.wait_closed().await;
        result
    }

    fn request_close(&self) {
        let _result = self.services.commands.try_send(Command::RequestClose);
    }
}

fn stopped() -> io::Error {
    io::Error::new(io::ErrorKind::BrokenPipe, "browser stopped")
}

// https://tc39.es/ecma262/#sec-parsetimezoneidentifier
fn resolve_user_context_options(
    options: UserContextOptions,
) -> Result<ResolvedUserContextOptions, BrowserError> {
    let time_zone = options
        .time_zone
        .map(|identifier| renderer::TimeZone::parse(&identifier))
        .transpose()
        .map_err(|_| BrowserError::InvalidTimeZone)?;
    Ok(ResolvedUserContextOptions {
        identity: options.identity,
        time_zone,
        transport: TransportOverrides {
            accept_insecure_certs: options.accept_insecure_certs,
            proxy: options.proxy,
        },
        prompt_behavior: options.prompt_behavior,
    })
}

#[derive(Debug)]
pub enum BrowserOpenError {
    Profile(io::Error),
    RuntimeUnavailable,
}

impl fmt::Display for BrowserOpenError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Profile(error) => write!(formatter, "profile failed: {error}"),
            Self::RuntimeUnavailable => formatter.write_str("browser runtime unavailable"),
        }
    }
}

impl std::error::Error for BrowserOpenError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Profile(error) => Some(error),
            Self::RuntimeUnavailable => None,
        }
    }
}

impl From<BrowserOpenError> for io::Error {
    fn from(error: BrowserOpenError) -> Self {
        match error {
            BrowserOpenError::Profile(error) => {
                Self::new(error.kind(), format!("profile failed: {error}"))
            }
            BrowserOpenError::RuntimeUnavailable => Self::other("browser runtime unavailable"),
        }
    }
}

// https://html.spec.whatwg.org/multipage/document-sequences.html#close-a-top-level-traversable
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabClose {
    Closed,
    Canceled,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TabCloseError {
    Browser(BrowserError),
    UnloadCheck(renderer::TabError),
}

impl fmt::Display for TabCloseError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Browser(error) => write!(formatter, "{error}"),
            Self::UnloadCheck(error) => write!(formatter, "beforeunload failed: {error}"),
        }
    }
}

impl std::error::Error for TabCloseError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BrowserError {
    UnknownTab,
    UnknownWindow,
    UnknownUserContext,
    InvalidOrigin,
    InvalidStorageState,
    PersistFailed,
    TabIdExhausted,
    TooManyTabs,
    InvalidTimeZone,
    UnsupportedUserContextOption(UnsupportedTransportOption),
    OffscreenExists,
    UnknownDownload,
    Stopped,
    ServiceWorker(service_workers::JobError),
}

impl fmt::Display for BrowserError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownTab => formatter.write_str("unknown tab"),
            Self::UnknownWindow => formatter.write_str("unknown window"),
            Self::UnknownUserContext => formatter.write_str("unknown user context"),
            Self::InvalidOrigin => formatter.write_str("invalid storage origin"),
            Self::InvalidStorageState => formatter.write_str("invalid storage state"),
            Self::PersistFailed => formatter.write_str("storage state persistence failed"),
            Self::TabIdExhausted => formatter.write_str("tab identity space exhausted"),
            Self::TooManyTabs => formatter.write_str("script-created tab limit reached"),
            Self::InvalidTimeZone => formatter.write_str("invalid time zone identifier"),
            Self::UnsupportedUserContextOption(option) => write!(formatter, "{option}"),
            Self::UnknownDownload => formatter.write_str("unknown or finished download"),
            Self::Stopped => formatter.write_str("browser stopped"),
            Self::OffscreenExists => formatter.write_str("an offscreen document already exists"),
            Self::ServiceWorker(error) => write!(formatter, "service worker rejected: {error:?}"),
        }
    }
}

impl std::error::Error for BrowserError {}

fn known_download(known: bool) -> Result<(), BrowserError> {
    if known {
        Ok(())
    } else {
        Err(BrowserError::UnknownDownload)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReseedRandomError {
    Browser(BrowserError),
    Tab {
        tab: TabId,
        error: renderer::TabError,
    },
    ServiceWorkers {
        user_context: UserContextId,
        error: renderer::TabError,
    },
}

impl fmt::Display for ReseedRandomError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Browser(error) => write!(formatter, "{error}"),
            Self::Tab { tab, error } => {
                write!(formatter, "reseeding tab {} failed: {error}", tab.get())
            }
            Self::ServiceWorkers {
                user_context,
                error,
            } => write!(
                formatter,
                "reseeding the service workers of user context {} failed: {error}",
                user_context.as_str()
            ),
        }
    }
}

impl std::error::Error for ReseedRandomError {}

#[cfg(test)]
mod tests {
    use std::future::Future;
    use std::io;
    use std::pin::Pin;
    use std::sync::atomic::AtomicU64;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, SystemTime};

    use net::{Cookie, SameSite};
    use tokio::sync::{mpsc, watch};
    use webstorage::{StorageKey, StorageKind};

    use super::{
        Browser, BrowserContext, BrowserError, BrowserHandle, BrowserOptions, BrowserServices,
        Command, LifecycleNotifier, RendererProcessManager, TabRegistry, UserContextId,
        UserContextOptions,
    };
    use crate::actor::TabId;
    use crate::broadcast::ContextEvent;
    use crate::carrier::{RendererCarrier, RendererLink};
    use crate::config::BrowserConfig;
    use crate::intercept::NetworkBroker;
    use crate::link::RendererCallPolicy;
    use crate::network::{TransportConfig, UnsupportedTransportOption};
    use crate::profile::store::MemoryProfileStorage;
    use crate::profile::{Profile, ProfilePersistence};
    use crate::prompt::PromptBroker;
    use crate::storage::{OriginStorage, StorageState};

    fn test_handle() -> (BrowserHandle, mpsc::Receiver<Command>) {
        let context = Arc::new(
            BrowserContext::open(
                Arc::new(MemoryProfileStorage),
                net::AgentOptions::default(),
                TransportConfig::native(net::NativeOptions::default()),
                Arc::new(NetworkBroker::new()),
                crate::context::ExtensionOptions {
                    permission_request: None,
                    test_enabled: false,
                    allow_user_scripts: false,
                },
                std::time::Duration::from_secs(30),
                crate::browser::TabRegistry::new(),
            )
            .expect("open storage context"),
        );
        let identity = Arc::new(context.identity());
        let (commands, commands_rx) = mpsc::channel(4);
        let (_closed_tx, closed) = watch::channel(false);
        let lifecycle = LifecycleNotifier::new();
        let tabs = TabRegistry::new();
        let services = BrowserServices {
            commands,
            closed,
            context: Arc::clone(&context),
            tabs: tabs.clone(),
            prompt_broker: Arc::new(PromptBroker::new()),
        };
        let renderers = Arc::new(RendererProcessManager::new(
            context.session_storage(),
            services.clone(),
            tabs,
            (*identity).clone(),
            context.clock(),
            Arc::new(NoRenderer),
            RendererCallPolicy::default(),
        ));
        let handle = BrowserHandle {
            services,
            renderers,
            identity,
            lifecycle,
            network_broker: Arc::new(NetworkBroker::new()),
            next_automation_session: Arc::new(AtomicU64::new(1)),
            window_transition: Arc::new(tokio::sync::Mutex::new(())),
        };
        (handle, commands_rx)
    }

    fn cookie(name: &str, value: &str) -> Cookie {
        let now = SystemTime::now();
        Cookie {
            name: name.to_owned(),
            value: value.to_owned(),
            expiry: Some(now + Duration::from_hours(1)),
            domain: net::CookieDomain::HostOnly("app.test".to_owned()),
            path: "/".to_owned(),
            created: now,
            last_access: now,
            secure: false,
            http_only: false,
            same_site: SameSite::Lax,
            partition_key: None,
        }
    }

    fn sample_state() -> StorageState {
        StorageState {
            cookies: vec![cookie("sid", "abc")],
            local_storage: vec![OriginStorage {
                origin: "https://app.test".to_owned(),
                entries: vec![
                    ("a".to_owned(), "1".to_owned()),
                    ("b".to_owned(), "2".to_owned()),
                ],
            }],
            indexed_db: vec![OriginStorage {
                origin: "https://data.test".to_owned(),
                entries: vec![("db".to_owned(), "{}".to_owned())],
            }],
        }
    }

    #[tokio::test]
    async fn local_storage_returns_sorted_entries_and_clear_empties_the_origin() {
        let (handle, _commands) = test_handle();
        let context = UserContextId::default_context();
        let partition = handle
            .services
            .context
            .partition_services(&context)
            .expect("default partition");
        let key = StorageKey::parse("https://app.test").expect("origin");
        let _ = partition.local_storage.set(&key, "z", "26");
        let _ = partition.local_storage.set(&key, "a", "1");

        assert_eq!(
            handle
                .local_storage(&context, "https://app.test")
                .expect("entries"),
            vec![
                ("a".to_owned(), "1".to_owned()),
                ("z".to_owned(), "26".to_owned()),
            ]
        );
        handle
            .clear_local_storage(&context, "https://app.test")
            .expect("clear");
        assert_eq!(
            handle
                .local_storage(&context, "https://app.test")
                .expect("entries"),
            Vec::new()
        );
    }

    #[tokio::test]
    async fn session_storage_is_per_tab_and_clear_empties_only_its_namespace() {
        let (handle, _commands) = test_handle();
        let first = TabId::new(1);
        let second = TabId::new(2);
        handle.services.context.create_tab(first);
        handle.services.context.create_tab(second);
        let key = StorageKey::parse("https://app.test").expect("origin");
        let sessions = handle.services.context.session_storage();
        let _ = sessions.set(first, &key, "b", "2");
        let _ = sessions.set(first, &key, "a", "1");
        let _ = sessions.set(second, &key, "a", "9");

        assert_eq!(
            handle
                .session_storage(first, "https://app.test")
                .expect("entries"),
            vec![
                ("a".to_owned(), "1".to_owned()),
                ("b".to_owned(), "2".to_owned()),
            ]
        );
        handle
            .clear_session_storage(first, "https://app.test")
            .expect("clear");
        assert_eq!(
            handle
                .session_storage(first, "https://app.test")
                .expect("entries"),
            Vec::new()
        );
        assert_eq!(
            handle
                .session_storage(second, "https://app.test")
                .expect("entries"),
            vec![("a".to_owned(), "9".to_owned())]
        );
    }

    #[tokio::test]
    async fn storage_state_round_trips_cookies_local_storage_and_indexed_db() {
        let (handle, _commands) = test_handle();
        let context = UserContextId::default_context();
        let state = sample_state();
        handle
            .import_storage_state(&context, state.clone())
            .await
            .expect("import");
        assert_eq!(
            handle.export_storage_state(&context).expect("export"),
            state
        );
    }

    #[tokio::test]
    async fn import_validates_before_mutating_and_keeps_existing_state() {
        let (handle, _commands) = test_handle();
        let context = UserContextId::default_context();
        let state = sample_state();
        handle
            .import_storage_state(&context, state.clone())
            .await
            .expect("import");
        let before = handle.export_storage_state(&context).expect("export");

        let mut broken_origin = state.clone();
        broken_origin.local_storage.push(OriginStorage {
            origin: "not an origin".to_owned(),
            entries: vec![("x".to_owned(), "1".to_owned())],
        });
        assert_eq!(
            handle.import_storage_state(&context, broken_origin).await,
            Err(BrowserError::InvalidOrigin)
        );
        assert_eq!(
            handle.export_storage_state(&context).expect("export"),
            before
        );

        let mut broken_cookie = state;
        broken_cookie.cookies = vec![cookie("bad;name", "1")];
        assert_eq!(
            handle.import_storage_state(&context, broken_cookie).await,
            Err(BrowserError::InvalidStorageState)
        );
        assert_eq!(
            handle.export_storage_state(&context).expect("export"),
            before
        );
    }

    #[tokio::test]
    async fn import_skips_an_expired_cookie_but_rejects_a_malformed_one() {
        let (handle, _commands) = test_handle();
        let context = UserContextId::default_context();
        let mut state = sample_state();
        let expired = Cookie {
            expiry: Some(SystemTime::now() - Duration::from_hours(1)),
            ..cookie("old", "1")
        };
        state.cookies.push(expired);
        handle
            .import_storage_state(&context, state)
            .await
            .expect("an expired cookie is dropped, not rejected");
        let exported = handle.export_storage_state(&context).expect("export");
        assert_eq!(exported.cookies.len(), 1, "the expired cookie was dropped");
        assert_eq!(exported.cookies[0].name, "sid");

        let mut malformed = sample_state();
        malformed.cookies = vec![cookie("bad;name", "1")];
        assert_eq!(
            handle.import_storage_state(&context, malformed).await,
            Err(BrowserError::InvalidStorageState)
        );
        assert_eq!(
            handle.export_storage_state(&context).expect("export"),
            exported,
            "the rejected import did not mutate the store"
        );
    }

    #[tokio::test]
    async fn clearing_local_storage_broadcasts_events_but_session_storage_stays_tab_scoped() {
        let (handle, _commands) = test_handle();
        let context = UserContextId::default_context();
        let partition = handle
            .services
            .context
            .partition_services(&context)
            .expect("default partition");
        let events = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&events);
        let _subscription = partition.events.subscribe(Box::new(move |event| {
            if let ContextEvent::Storage(event) = event {
                sink.lock().expect("events").push(event.kind);
            }
            true
        }));
        let key = StorageKey::parse("https://app.test").expect("origin");
        let _ = partition.local_storage.set(&key, "a", "1");
        handle
            .clear_local_storage(&context, "https://app.test")
            .expect("clear local");

        let tab = TabId::new(7);
        handle.services.context.create_tab(tab);
        let _ = handle
            .services
            .context
            .session_storage()
            .set(tab, &key, "a", "1");
        handle
            .clear_session_storage(tab, "https://app.test")
            .expect("clear session");

        assert_eq!(*events.lock().expect("events"), vec![StorageKind::Local]);
    }

    struct HoldingDebuggerTransport {
        _browser: BrowserHandle,
    }

    impl crate::extension::DebuggerTransport for HoldingDebuggerTransport {
        fn attach(
            &self,
            _tab: TabId,
            _extension: ::extensions::ExtensionId,
            _request_id: u64,
            _sink: Arc<dyn crate::extension::DebuggerSink>,
        ) -> Result<(), String> {
            Err("unused".to_owned())
        }

        fn detach(
            &self,
            _tab: TabId,
            _extension: ::extensions::ExtensionId,
            _request_id: u64,
        ) -> Result<(), String> {
            Err("unused".to_owned())
        }

        fn send(
            &self,
            _tab: TabId,
            _extension: ::extensions::ExtensionId,
            _request_id: u64,
            _session_id: Option<&str>,
            _method: &str,
            _params: Option<&serde_json::Value>,
        ) -> Result<(), String> {
            Err("unused".to_owned())
        }

        fn targets(&self, _request_id: u64, _sink: Arc<dyn crate::extension::DebuggerSink>) {}

        fn attached_client(&self, _tab: TabId) -> Option<::extensions::ExtensionId> {
            None
        }

        fn force_detach(
            &self,
            _tab: TabId,
            _extension: ::extensions::ExtensionId,
            _reason: ::extensions::DetachReason,
        ) {
        }

        fn detach_extension(&self, _extension: ::extensions::ExtensionId) {}
    }

    struct NoRenderer;

    impl RendererCarrier for NoRenderer {
        fn renderer_limit(&self) -> usize {
            1
        }

        fn spawn(
            &self,
            _kill: watch::Receiver<bool>,
        ) -> Pin<Box<dyn Future<Output = io::Result<RendererLink>> + Send + '_>> {
            Box::pin(async { Err(io::Error::other("no renderer in this test")) })
        }
    }

    fn browser() -> Browser {
        Browser::new(BrowserOptions {
            config: BrowserConfig {
                profile: Profile::default(),

                network: net::AgentOptions::default(),

                renderer_call_policy: RendererCallPolicy::default(),

                ..BrowserConfig::default()
            },

            persistence: ProfilePersistence::memory(),

            transport: TransportConfig::native(net::NativeOptions::default()),
            carrier: Arc::new(NoRenderer),
            permission_request: None,
            extension_test: false,
        })
        .expect("test browser")
    }

    fn temp_data_home(prefix: &str) -> std::path::PathBuf {
        let data_home = std::env::temp_dir().join(format!(
            "tinybrowser-{prefix}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&data_home).expect("data home");
        data_home
    }

    fn file_options(data_home: &std::path::Path) -> BrowserOptions {
        BrowserOptions {
            config: BrowserConfig {
                profile: Profile::default(),
                network: net::AgentOptions::default(),
                renderer_call_policy: RendererCallPolicy::default(),
                ..BrowserConfig::default()
            },
            persistence: ProfilePersistence::directory(data_home.to_path_buf()),
            transport: TransportConfig::native(net::NativeOptions::default()),
            carrier: Arc::new(NoRenderer),
            permission_request: None,
            extension_test: false,
        }
    }

    #[tokio::test]
    async fn closing_a_browser_releases_its_profile_lock() {
        let data_home = temp_data_home("close-lock");
        let options = file_options(&data_home);
        let browser = Browser::new(options.clone()).expect("first browser");
        browser
            .handle()
            .add_cookie(
                &UserContextId::default_context(),
                "sid=abc; Path=/",
                &url::Url::parse("https://app.test/").expect("url"),
            )
            .expect("cookie");
        browser.close().await.expect("close");
        let reopened = Browser::new(options).expect("the profile lock is free after close");
        reopened.close().await.expect("close");
        let _ = std::fs::remove_dir_all(data_home);
    }

    #[tokio::test]
    async fn closing_a_browser_drops_an_installed_debugger_transport() {
        let data_home = temp_data_home("close-debugger");
        let options = file_options(&data_home);
        let browser = Browser::new(options.clone()).expect("first browser");
        let transport = Arc::new(HoldingDebuggerTransport {
            _browser: browser.handle().clone(),
        });
        browser.handle().install_debugger_transport(transport);
        browser.close().await.expect("close");
        let reopened = Browser::new(options).expect("the profile lock is free after close");
        reopened.close().await.expect("close");
        let _ = std::fs::remove_dir_all(data_home);
    }

    // https://w3c.github.io/webdriver-bidi/#command-browser-createUserContext
    #[tokio::test]
    async fn a_custom_transport_rejects_options_it_cannot_apply() {
        let browser = Browser::new(BrowserOptions {
            config: BrowserConfig {
                profile: Profile::default(),
                network: net::AgentOptions::default(),
                renderer_call_policy: RendererCallPolicy::default(),
                ..BrowserConfig::default()
            },
            persistence: ProfilePersistence::memory(),
            transport: TransportConfig::Custom(Arc::new(|| {
                net::native_transport(&net::NativeOptions::default())
            })),
            carrier: Arc::new(NoRenderer),
            permission_request: None,
            extension_test: false,
        })
        .expect("test browser");
        let handle = browser.handle();
        let rejected = handle
            .create_user_context_with(UserContextOptions {
                accept_insecure_certs: Some(true),
                ..UserContextOptions::default()
            })
            .await;
        assert!(matches!(
            rejected,
            Err(BrowserError::UnsupportedUserContextOption(
                UnsupportedTransportOption::AcceptInsecureCerts
            ))
        ));
        let proxy = handle
            .create_user_context_with(UserContextOptions {
                proxy: Some(net::ProxyRules {
                    http: Some("http://127.0.0.1:1".parse().expect("proxy")),
                    ..net::ProxyRules::default()
                }),
                ..UserContextOptions::default()
            })
            .await;
        assert!(matches!(
            proxy,
            Err(BrowserError::UnsupportedUserContextOption(
                UnsupportedTransportOption::Proxy
            ))
        ));
        handle
            .create_user_context_with(UserContextOptions {
                accept_insecure_certs: Some(false),
                proxy: Some(net::ProxyRules::default()),
                ..UserContextOptions::default()
            })
            .await
            .expect("a transport validates certificates and connects directly by default");
        assert_eq!(
            handle.user_contexts().expect("contexts").len(),
            2,
            "only the rejected contexts are absent"
        );
        browser.close().await.expect("close");
    }

    #[tokio::test]
    async fn an_invalid_time_zone_is_rejected_before_a_context_exists() {
        let browser = browser();
        let handle = browser.handle();
        let before = handle.user_contexts().expect("contexts").len();
        let result = handle
            .create_user_context_with(UserContextOptions {
                identity: None,
                time_zone: Some("Mars/Olympus".to_owned()),
                ..UserContextOptions::default()
            })
            .await;

        assert!(matches!(result, Err(BrowserError::InvalidTimeZone)));
        assert_eq!(
            handle.user_contexts().expect("contexts").len(),
            before,
            "the rejected context was never created"
        );
        browser.close().await.expect("close");
    }
}
