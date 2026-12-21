use std::collections::HashMap;
use std::fmt;
use std::io;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::actor::TabId;
use crate::broadcast::RendererEventHub;
use crate::download::{DownloadBehavior, DownloadManager};
use crate::emulation::{EmulationConfig, EmulationUpdate, Target};
use crate::extension::{ExtensionApi, ExtensionRegistry};
use crate::intercept::NetworkBroker;
use crate::network::{NetworkContext, TabNetworkHandle, TransportConfig};
use crate::profile::store::ProfileStorage;
use crate::storage::{CookieStore, SessionStorage, StorageAreas};

// https://w3c.github.io/webdriver-bidi/#type-browser-UserContext
pub const DEFAULT_USER_CONTEXT: &str = "default";

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(transparent)]
pub struct UserContextId(String);

impl<'de> Deserialize<'de> for UserContextId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(raw)
            .ok_or_else(|| serde::de::Error::custom("user context id must not be empty"))
    }
}

impl UserContextId {
    #[must_use]
    pub fn default_context() -> Self {
        Self(DEFAULT_USER_CONTEXT.to_owned())
    }

    #[must_use]
    pub fn parse(id: impl Into<String>) -> Option<Self> {
        let raw = id.into();
        if raw.is_empty() {
            None
        } else {
            Some(Self(raw))
        }
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    #[must_use]
    pub fn is_default(&self) -> bool {
        self.0 == DEFAULT_USER_CONTEXT
    }
}

impl Default for UserContextId {
    fn default() -> Self {
        Self::default_context()
    }
}

impl fmt::Display for UserContextId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

// https://w3c.github.io/webdriver-bidi/#command-browser-createUserContext
#[derive(Clone, Debug, Default)]
pub struct UserContextOptions {
    pub identity: Option<net::ValidIdentity>,
    pub time_zone: Option<String>,
    pub accept_insecure_certs: Option<bool>,
    pub proxy: Option<net::ProxyRules>,
    pub prompt_behavior: Option<crate::prompt::PromptBehaviorMap>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct ResolvedUserContextOptions {
    pub(crate) identity: Option<net::ValidIdentity>,
    pub(crate) time_zone: Option<renderer::TimeZone>,
    pub(crate) accept_insecure_certs: Option<bool>,
    pub(crate) proxy: Option<net::ProxyRules>,
    pub(crate) prompt_behavior: Option<crate::prompt::PromptBehaviorMap>,
}

impl ResolvedUserContextOptions {
    // https://w3c.github.io/webdriver-bidi/#command-browser-createUserContext
    pub(crate) fn supports_transport(&self, transport: &TransportConfig) -> bool {
        match transport {
            #[cfg(not(target_family = "wasm"))]
            TransportConfig::Native(_) => true,
            TransportConfig::Custom(_) => {
                self.accept_insecure_certs != Some(true) && self.proxy.is_none()
            }
        }
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-addScriptToEvaluateOnNewDocument
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct InitScriptId(u64);

impl InitScriptId {
    const CONTEXT_BASE: u64 = 1 << 63;

    fn context(raw: u64) -> Self {
        Self(Self::CONTEXT_BASE | raw)
    }

    #[must_use]
    pub fn get(self) -> u64 {
        self.0
    }

    #[must_use]
    pub const fn from_raw(raw: u64) -> Self {
        Self(raw)
    }
}

// https://w3c.github.io/webdriver-bidi/#command-script-addPreloadScript — `None` means every tab in the user context.
type ContextInitScript = (InitScriptId, renderer::ScriptSource, Option<crate::TabId>);

#[derive(Default)]
pub(crate) struct ContextInitScripts {
    // https://w3c.github.io/webdriver-bidi/#command-script-addPreloadScript — insertion order is the order a tab runs them in.
    scripts: Mutex<Vec<ContextInitScript>>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding
    bindings: Mutex<Vec<String>>,
    next: AtomicU64,
}

impl ContextInitScripts {
    pub(crate) fn add_scoped(
        &self,
        source: renderer::ScriptSource,
        only: Option<crate::TabId>,
    ) -> InitScriptId {
        let id = InitScriptId::context(self.next.fetch_add(1, Ordering::Relaxed));
        self.lock().push((id, source, only));
        id
    }

    pub(crate) fn remove(&self, id: InitScriptId) -> bool {
        let mut scripts = self.lock();
        let before = scripts.len();
        scripts.retain(|(script, _, _)| *script != id);
        scripts.len() != before
    }

    pub(crate) fn add_binding(&self, name: &str) {
        let mut bindings = self.bindings.lock().unwrap_or_else(PoisonError::into_inner);
        if !bindings.iter().any(|binding| binding == name) {
            bindings.push(name.to_owned());
        }
    }

    pub(crate) fn compose_bindings(&self, tab_bindings: &[String]) -> Vec<String> {
        let mut mounted = self
            .bindings
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        for name in tab_bindings {
            if !mounted.contains(name) {
                mounted.push(name.clone());
            }
        }
        mounted
    }

    pub(crate) fn compose(
        &self,
        tab: crate::TabId,
        tab_scripts: &[(u64, renderer::ScriptSource)],
    ) -> Vec<(u64, renderer::ScriptSource)> {
        let context_scripts = self.lock();
        let mut mounted = Vec::with_capacity(context_scripts.len() + tab_scripts.len());
        mounted.extend(
            context_scripts
                .iter()
                .filter(|(_, _, only)| only.is_none_or(|only| only == tab))
                .map(|(id, source, _)| (id.get(), source.clone())),
        );
        mounted.extend(tab_scripts.iter().cloned());
        mounted
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<ContextInitScript>> {
        self.scripts.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

// https://w3c.github.io/webdriver-bidi/#module-emulation
pub(crate) struct ContextEmulation {
    // https://w3c.github.io/webdriver-bidi/#type-browser-UserContext
    user_context: UserContextId,
    // https://tc39.es/ecma262/#sec-systemtimezoneidentifier
    default_time_zone: Option<renderer::TimeZone>,
    // https://w3c.github.io/webdriver-bidi/#timezone-overrides-map
    time_zone: RwLock<Option<renderer::TimeZone>>,
    // https://w3c.github.io/webdriver-bidi/#webdriver-configuration
    config: Arc<RwLock<EmulationConfig>>,
}

impl Default for ContextEmulation {
    fn default() -> Self {
        Self::new(
            UserContextId::default_context(),
            None,
            Arc::new(RwLock::new(EmulationConfig::default())),
        )
    }
}

impl ContextEmulation {
    fn new(
        user_context: UserContextId,
        default_time_zone: Option<renderer::TimeZone>,
        config: Arc<RwLock<EmulationConfig>>,
    ) -> Self {
        Self {
            user_context,
            default_time_zone,
            time_zone: RwLock::new(None),
            config,
        }
    }

    // https://w3c.github.io/webdriver-bidi/#get-webdriver-configuration-value
    #[must_use]
    pub(crate) fn resolve(&self, tab: Option<TabId>) -> renderer::Emulation {
        self.config
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .resolve(tab, &self.user_context)
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-emulated-language
    #[must_use]
    pub(crate) fn locale(&self, tab: Option<TabId>) -> Option<net::LanguageTag> {
        self.config
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .locale(tab, &self.user_context)
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-network-is-offline
    #[must_use]
    pub(crate) fn offline(&self, tab: Option<TabId>) -> bool {
        self.config
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .offline(tab, &self.user_context)
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setTimezoneOverride
    #[must_use]
    pub(crate) fn time_zone(&self) -> Option<renderer::TimeZone> {
        self.time_zone
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .or_else(|| self.default_time_zone.clone())
    }

    fn set_time_zone(&self, time_zone: Option<renderer::TimeZone>) {
        *self
            .time_zone
            .write()
            .unwrap_or_else(PoisonError::into_inner) = time_zone;
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setUserAgentOverride
    #[must_use]
    pub(crate) fn identity(&self) -> Option<net::ValidIdentity> {
        self.config
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .identity(&self.user_context)
    }

    fn set_identity(&self, identity: Option<net::ValidIdentity>) {
        self.config
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .store_identity(Target::UserContext(self.user_context.clone()), identity);
    }
}

#[derive(Clone)]
pub(crate) struct PartitionServices {
    pub(crate) cookies: Arc<CookieStore>,
    pub(crate) local_storage: Arc<StorageAreas>,
    pub(crate) indexed_db: Arc<StorageAreas>,
    pub(crate) object_urls: Arc<webstorage::ObjectUrlStore<crate::wire::RendererAssignmentId>>,
    pub(crate) events: Arc<RendererEventHub>,
    pub(crate) init_scripts: Arc<ContextInitScripts>,
    pub(crate) emulation: Arc<ContextEmulation>,
    pub(crate) downloads: Arc<DownloadManager>,
    pub(crate) extensions: Arc<ExtensionApi>,
    // https://w3c.github.io/ServiceWorker/#service-worker-registration-concept — registrations belong to a storage partition, not a renderer.
    pub(crate) service_workers: Arc<crate::service_worker::ServiceWorkerBroker>,
}

struct StoragePartition {
    network: NetworkContext,
    services: PartitionServices,
    identity: net::ValidIdentity,
}

// https://developer.chrome.com/docs/extensions/reference/api/userScripts — these switches belong to the whole browser, so one value names all three.
pub(crate) struct ExtensionOptions {
    pub permission_request: Option<Arc<crate::extension::PermissionRequestHandler>>,
    pub test_enabled: bool,
    pub allow_user_scripts: bool,
}

pub(crate) struct BrowserContext {
    store: Arc<dyn ProfileStorage>,
    base_network: net::AgentOptions,
    transport: TransportConfig,
    broker: Arc<NetworkBroker>,
    extensions: Arc<ExtensionRegistry>,
    extension_api: Arc<ExtensionApi>,
    default_partition: Arc<StoragePartition>,
    cookie_stores: Arc<crate::storage::CookieStores>,
    ephemeral: RwLock<HashMap<UserContextId, Arc<StoragePartition>>>,
    next_user_context: AtomicU64,
    sessions: Arc<SessionStorage>,
    // https://w3c.github.io/webdriver-bidi/#webdriver-configuration
    emulation: Arc<RwLock<EmulationConfig>>,
    downloads: Arc<DownloadManager>,
    // https://developer.chrome.com/docs/extensions/develop/concepts/service-workers/lifecycle — every user context of this browser shares the configured idle limit
    service_worker_idle_timeout: std::time::Duration,
}

impl BrowserContext {
    pub(crate) fn open(
        store: Arc<dyn ProfileStorage>,
        network_options: net::AgentOptions,
        transport: TransportConfig,
        broker: Arc<NetworkBroker>,
        ExtensionOptions {
            permission_request,
            test_enabled,
            allow_user_scripts,
        }: ExtensionOptions,
        service_worker_idle_timeout: std::time::Duration,
        tabs: crate::browser::TabRegistry,
    ) -> io::Result<Self> {
        let cookies = Arc::new(CookieStore::new(network_options.clock.clone()));
        store.load_cookies(&cookies)?;
        let cookie_stores = Arc::new(crate::storage::CookieStores::default());
        cookie_stores.register(
            UserContextId::default_context().as_str(),
            Arc::clone(&cookies),
        );
        let mut default_options = network_options.clone();
        default_options.cookie_jar = Some(cookies.jar());
        let default_transport = transport.build();
        let extensions = Arc::new(ExtensionRegistry::open(
            Arc::clone(&store),
            net::Agent::with_transport(
                {
                    let mut options = network_options.clone();
                    options.cookie_jar = None;
                    options
                },
                transport.build(),
            ),
        )?);
        let extension_api = ExtensionApi::open(
            Arc::clone(&extensions),
            Arc::clone(&store),
            network_options.clock.clone(),
            network_options.identity.as_identity().languages.clone(),
            permission_request,
            test_enabled,
            allow_user_scripts,
            tabs,
            Arc::clone(&cookie_stores),
        )?;
        let config = Arc::new(RwLock::new(EmulationConfig::default()));
        let downloads = Arc::new(DownloadManager::default());
        let emulation = Arc::new(ContextEmulation::new(
            UserContextId::default_context(),
            None,
            Arc::clone(&config),
        ));
        let network = NetworkContext::new(
            default_options,
            default_transport,
            Arc::clone(&broker),
            UserContextId::default_context(),
            Arc::clone(&emulation),
            Arc::clone(&extensions),
        );
        let identity = network.identity();
        let local_storage = Arc::new(StorageAreas::default());
        store.load_local_storage(&local_storage)?;
        let indexed_db = Arc::new(StorageAreas::default());
        store.load_indexed_db(&indexed_db)?;
        let service_workers = Arc::new(
            crate::service_worker::ServiceWorkerBroker::with_idle_timeout(
                service_worker_idle_timeout,
            ),
        );
        // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — the extension API hands an event to the profile's single worker broker
        extension_api.attach_worker_broker(Arc::downgrade(&service_workers));
        Ok(Self {
            store,
            base_network: network_options,
            transport,
            broker,
            extensions,
            extension_api: Arc::clone(&extension_api),
            default_partition: Arc::new(StoragePartition {
                network,
                identity,
                services: PartitionServices {
                    cookies,
                    local_storage,
                    indexed_db,
                    object_urls: Arc::new(webstorage::ObjectUrlStore::default()),
                    events: Arc::new(RendererEventHub::default()),
                    init_scripts: Arc::new(ContextInitScripts::default()),
                    emulation,
                    downloads: Arc::clone(&downloads),
                    extensions: extension_api,
                    service_workers,
                },
            }),
            ephemeral: RwLock::new(HashMap::new()),
            cookie_stores,
            next_user_context: AtomicU64::new(1),
            sessions: Arc::new(SessionStorage::default()),
            emulation: config,
            downloads,
            service_worker_idle_timeout,
        })
    }

    fn partition(&self, context: &UserContextId) -> Option<Arc<StoragePartition>> {
        if context.is_default() {
            Some(Arc::clone(&self.default_partition))
        } else {
            self.ephemeral
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .get(context)
                .cloned()
        }
    }

    // https://w3c.github.io/webdriver-bidi/#command-browser-createUserContext
    pub(crate) fn supports_user_context_options(
        &self,
        options: &ResolvedUserContextOptions,
    ) -> bool {
        options.supports_transport(&self.transport)
    }

    pub(crate) fn create_user_context(&self, options: ResolvedUserContextOptions) -> UserContextId {
        let raw = self.next_user_context.fetch_add(1, Ordering::Relaxed);
        let id = UserContextId(format!("user-context-{raw}"));
        let cookies = Arc::new(CookieStore::new(self.base_network.clock.clone()));
        let identity = options
            .identity
            .unwrap_or_else(|| self.base_network.identity.clone());
        let mut agent_options = self.base_network.clone();
        agent_options.identity = identity.clone();
        agent_options.cookie_jar = Some(cookies.jar());
        #[cfg(not(target_family = "wasm"))]
        let transport = {
            let mut transport = self.transport.for_user_context();
            if let TransportConfig::Native(native) = &mut transport {
                if let Some(accept) = options.accept_insecure_certs {
                    native.accept_invalid_certs = accept;
                }
                if let Some(proxy) = options.proxy {
                    native.proxy = net::ProxyConfig::Rules(Box::new(proxy));
                }
            }
            transport.build()
        };
        #[cfg(target_family = "wasm")]
        let transport = self.transport.for_user_context().build();
        let emulation = Arc::new(ContextEmulation::new(
            id.clone(),
            options.time_zone,
            Arc::clone(&self.emulation),
        ));
        let network = NetworkContext::new(
            agent_options,
            transport,
            Arc::clone(&self.broker),
            id.clone(),
            Arc::clone(&emulation),
            Arc::clone(&self.extensions),
        );
        self.cookie_stores
            .register(id.as_str(), Arc::clone(&cookies));
        self.ephemeral
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                id.clone(),
                Arc::new(StoragePartition {
                    network,
                    identity,
                    services: PartitionServices {
                        cookies,
                        local_storage: Arc::new(StorageAreas::default()),
                        indexed_db: Arc::new(StorageAreas::default()),
                        object_urls: Arc::new(webstorage::ObjectUrlStore::default()),
                        events: Arc::new(RendererEventHub::default()),
                        init_scripts: Arc::new(ContextInitScripts::default()),
                        emulation,
                        downloads: Arc::clone(&self.downloads),
                        extensions: Arc::clone(&self.extension_api),
                        service_workers: Arc::new(
                            crate::service_worker::ServiceWorkerBroker::with_idle_timeout(
                                self.service_worker_idle_timeout,
                            ),
                        ),
                    },
                }),
            );
        id
    }

    pub(crate) fn remove_user_context(&self, id: &UserContextId) -> bool {
        if id.is_default() {
            return false;
        }
        let removed = self
            .ephemeral
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(id);
        let Some(partition) = removed else {
            return false;
        };
        // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/storage_partition_impl.cc — destroying a temporary profile destroys its storage partition, and that stops the partition's service workers before its services go away.
        partition.services.service_workers.shutdown();
        self.cookie_stores.unregister(id.as_str());
        self.emulation
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .forget_user_context(id);
        self.downloads.forget_user_context(id);
        true
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/storage_partition_impl.cc — every storage partition of the context is destroyed at browser shutdown, so every one of their service workers stops here.
    pub(crate) fn shutdown_service_workers(&self) {
        self.downloads.cancel_all();
        self.default_partition.services.service_workers.shutdown();
        let ephemeral: Vec<Arc<StoragePartition>> = self
            .ephemeral
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .cloned()
            .collect();
        for partition in ephemeral {
            partition.services.service_workers.shutdown();
        }
    }

    #[must_use]
    pub(crate) fn has_user_context(&self, id: &UserContextId) -> bool {
        id.is_default()
            || self
                .ephemeral
                .read()
                .unwrap_or_else(PoisonError::into_inner)
                .contains_key(id)
    }

    #[must_use]
    pub(crate) fn user_contexts(&self) -> Vec<UserContextId> {
        let ephemeral = self
            .ephemeral
            .read()
            .unwrap_or_else(PoisonError::into_inner);
        let mut list = Vec::with_capacity(1 + ephemeral.len());
        list.push(UserContextId::default_context());
        let mut extra: Vec<UserContextId> = ephemeral.keys().cloned().collect();
        extra.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        list.extend(extra);
        list
    }

    #[must_use]
    pub(crate) fn identity(&self) -> net::ValidIdentity {
        self.default_partition.network.identity()
    }

    #[must_use]
    pub(crate) fn user_context_identity(
        &self,
        context: &UserContextId,
    ) -> Option<net::ValidIdentity> {
        self.partition(context)
            .map(|partition| partition.identity.clone())
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setTimezoneOverride
    #[must_use]
    pub(crate) fn set_user_context_time_zone(
        &self,
        context: &UserContextId,
        time_zone: renderer::Override<renderer::TimeZone>,
    ) -> bool {
        let time_zone = match time_zone {
            renderer::Override::Set(time_zone) => Some(time_zone),
            renderer::Override::Clear => None,
        };
        self.partition(context)
            .map(|partition| partition.services.emulation.set_time_zone(time_zone))
            .is_some()
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setUserAgentOverride
    #[must_use]
    pub(crate) fn set_user_context_identity_override(
        &self,
        context: &UserContextId,
        identity: renderer::Override<net::ValidIdentity>,
    ) -> bool {
        let identity = match identity {
            renderer::Override::Set(identity) => Some(identity),
            renderer::Override::Clear => None,
        };
        self.partition(context)
            .map(|partition| partition.services.emulation.set_identity(identity))
            .is_some()
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setUserAgentOverride
    pub(crate) fn set_global_identity_override(
        &self,
        identity: renderer::Override<net::ValidIdentity>,
    ) {
        let identity = match identity {
            renderer::Override::Set(identity) => Some(identity),
            renderer::Override::Clear => None,
        };
        self.emulation
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .store_identity(Target::Global, identity);
    }

    // https://w3c.github.io/webdriver-bidi/#store-webdriver-configuration
    #[must_use]
    pub(crate) fn store_emulation(&self, target: Target, update: EmulationUpdate) -> bool {
        if let Target::UserContext(context) = &target
            && !self.has_user_context(context)
        {
            return false;
        }
        self.emulation
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .store(target, update);
        true
    }

    // https://w3c.github.io/webdriver-bidi/#store-webdriver-configuration
    #[must_use]
    pub(crate) fn store_locale(&self, target: Target, locale: Option<net::LanguageTag>) -> bool {
        if let Target::UserContext(context) = &target
            && !self.has_user_context(context)
        {
            return false;
        }
        self.emulation
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .store_locale(target, locale);
        true
    }

    // https://w3c.github.io/webdriver-bidi/#command-browser-setDownloadBehavior
    #[must_use]
    pub(crate) fn set_download_behavior(
        &self,
        target: Target,
        behavior: Option<DownloadBehavior>,
    ) -> bool {
        if let Target::UserContext(context) = &target
            && !self.has_user_context(context)
        {
            return false;
        }
        self.downloads.set_behavior(target, behavior);
        true
    }

    pub(crate) fn add_context_init_script(
        &self,
        context: &UserContextId,
        source: renderer::ScriptSource,
        only: Option<crate::TabId>,
    ) -> Option<InitScriptId> {
        self.partition(context)
            .map(|partition| partition.services.init_scripts.add_scoped(source, only))
    }

    pub(crate) fn add_context_binding(&self, context: &UserContextId, name: &str) -> Option<()> {
        self.partition(context)
            .map(|partition| partition.services.init_scripts.add_binding(name))
    }

    pub(crate) fn remove_context_init_script(
        &self,
        context: &UserContextId,
        id: InitScriptId,
    ) -> Option<bool> {
        self.partition(context)
            .map(|partition| partition.services.init_scripts.remove(id))
    }

    #[must_use]
    pub(crate) fn tab_network(&self, context: &UserContextId) -> Option<TabNetworkHandle> {
        self.partition(context)
            .map(|partition| partition.network.tab_handle())
    }

    #[must_use]
    pub(crate) fn partition_services(&self, context: &UserContextId) -> Option<PartitionServices> {
        self.partition(context)
            .map(|partition| partition.services.clone())
    }

    // https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm — a worker's renderer needs the partition's network and storage services, not a tab's.
    pub(crate) fn service_worker_partition(
        &self,
        context: &UserContextId,
    ) -> Option<(crate::network::TabNetworkHandle, PartitionServices)> {
        self.partition(context)
            .map(|partition| (partition.network.tab_handle(), partition.services.clone()))
    }

    // https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm — the browser, not a client renderer, assigns the renderer that hosts a worker.
    pub(crate) fn install_service_worker_hosts(
        self: &Arc<Self>,
        context: &UserContextId,
        renderers: std::sync::Weak<crate::manager::RendererProcessManager>,
    ) {
        let Some(partition) = self.partition(context) else {
            return;
        };
        partition.services.service_workers.attach_hosts(Arc::new(
            crate::service_worker::BrowserRendererHosts::new(
                Arc::downgrade(self),
                renderers,
                context.clone(),
            ),
        ));
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — ActivateExtension starts the manifest's background script as the extension's service worker
    pub(crate) async fn register_extension_worker(
        self: &Arc<Self>,
        extension: ::extensions::ExtensionId,
    ) {
        let Some(package) = self.extensions.package(extension) else {
            return;
        };
        let Some(background) = package.manifest().background.clone() else {
            return;
        };
        let Some(partition) = self.partition(&UserContextId::default_context()) else {
            return;
        };
        let Some(script_url) = Url::parse(&crate::extension::extension_url(
            extension,
            &background.service_worker,
        ))
        .ok() else {
            logging::warn!(
                target: "browser::extension",
                "extension {extension} has an invalid background script"
            );
            return;
        };
        let Some(scope) = Url::parse(&crate::extension::extension_url(extension, "/")).ok() else {
            return;
        };
        let worker_type = if background.module {
            service_workers::WorkerType::Module
        } else {
            service_workers::WorkerType::Classic
        };
        if let Err(error) = partition
            .services
            .service_workers
            .register_extension_worker(extension, script_url, scope, worker_type)
            .await
        {
            logging::warn!(
                target: "browser::extension",
                "extension {extension} background worker failed to install: {error:?}"
            );
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — a profile load verifies the stored registration instead of reinstalling it
    pub(crate) fn restore_extension_workers(&self) {
        let Some(partition) = self.partition(&UserContextId::default_context()) else {
            return;
        };
        for installed in self.extensions.installed() {
            let extension = installed.id;
            let Some(stored) = self.extensions.stored(extension) else {
                continue;
            };
            let Some(background) = stored.package.manifest().background.clone() else {
                continue;
            };
            let Ok(script_url) = Url::parse(&crate::extension::extension_url(
                extension,
                &background.service_worker,
            )) else {
                continue;
            };
            let Ok(scope) = Url::parse(&crate::extension::extension_url(extension, "/")) else {
                continue;
            };
            let worker_type = if background.module {
                service_workers::WorkerType::Module
            } else {
                service_workers::WorkerType::Classic
            };
            partition.services.service_workers.restore_extension_worker(
                extension,
                script_url,
                scope,
                worker_type,
            );
        }
    }

    #[must_use]
    pub(crate) fn session_storage(&self) -> Arc<SessionStorage> {
        Arc::clone(&self.sessions)
    }

    #[must_use]
    pub(crate) fn clock(&self) -> rt::Clock {
        self.base_network.clock.clone()
    }

    pub(crate) fn create_tab(&self, tab: TabId) {
        self.sessions.create(tab);
    }

    pub(crate) fn copy_session(&self, source: TabId, target: TabId) -> bool {
        self.sessions.copy(source, target)
    }

    pub(crate) fn close_tab(&self, tab: TabId) {
        self.sessions.remove_namespace(tab);
        self.emulation
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .forget_tab(tab);
        self.downloads.forget_tab(tab);
        self.default_partition.network.dnr_forget_tab(tab);
        for partition in self
            .ephemeral
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
        {
            partition.network.dnr_forget_tab(tab);
        }
    }

    pub(crate) async fn persist(&self) -> io::Result<()> {
        let store = Arc::clone(&self.store);
        let cookies = Arc::clone(&self.default_partition.services.cookies);
        let local_storage = Arc::clone(&self.default_partition.services.local_storage);
        let indexed_db = Arc::clone(&self.default_partition.services.indexed_db);
        crate::profile::save::persist(store, cookies, local_storage, indexed_db).await
    }

    #[must_use]
    pub(crate) fn extensions(&self) -> &Arc<ExtensionRegistry> {
        &self.extensions
    }

    #[must_use]
    pub(crate) fn extension_api(&self) -> &Arc<ExtensionApi> {
        &self.extension_api
    }

    #[must_use]
    pub(crate) fn cookie_records(&self, context: &UserContextId, url: &Url) -> Vec<net::Cookie> {
        self.partition(context)
            .map_or_default(|partition| partition.services.cookies.cookie_records(url))
    }

    #[must_use]
    pub(crate) fn all_cookie_records(&self, context: &UserContextId) -> Vec<net::Cookie> {
        self.partition(context)
            .map_or_default(|partition| partition.services.cookies.all_records())
    }

    #[must_use]
    pub(crate) fn matching_cookie_records(
        &self,
        context: &UserContextId,
        filter: &net::CookieFilter,
    ) -> Vec<net::Cookie> {
        self.partition(context)
            .map_or_default(|partition| partition.services.cookies.matching_records(filter))
    }

    pub(crate) fn clear_cookies(&self, context: &UserContextId) {
        if let Some(partition) = self.partition(context) {
            partition.services.cookies.clear();
        }
    }

    pub(crate) fn clear_cache(&self, context: &UserContextId) {
        if let Some(partition) = self.partition(context) {
            partition.network.clear_cache();
        }
    }

    pub(crate) fn set_cache_disabled(&self, context: &UserContextId, disabled: bool) {
        if let Some(partition) = self.partition(context) {
            partition.network.set_cache_disabled(disabled);
        }
    }

    pub(crate) fn add_cookie(&self, context: &UserContextId, cookie: &str, url: &Url) -> bool {
        self.partition(context)
            .is_some_and(|partition| partition.services.cookies.add_cookie(cookie, url))
    }

    pub(crate) fn set_direct_cookie(
        &self,
        context: &UserContextId,
        cookie: &net::DirectCookie,
    ) -> bool {
        self.partition(context)
            .is_some_and(|partition| partition.services.cookies.set_direct(cookie.clone()))
    }

    pub(crate) fn delete_cookies(
        &self,
        context: &UserContextId,
        filter: &net::CookieFilter,
    ) -> usize {
        self.partition(context).map_or(0, |partition| {
            partition.services.cookies.delete_matching(filter)
        })
    }

    pub(crate) fn delete_cookies_for_url(
        &self,
        context: &UserContextId,
        url: &Url,
        name: Option<&str>,
    ) -> usize {
        self.partition(context).map_or(0, |partition| {
            partition.services.cookies.delete_for_url(url, name, None)
        })
    }

    pub(crate) fn broadcast_storage_change(
        &self,
        context: &UserContextId,
        origin: &webstorage::StorageKey,
        kind: webstorage::StorageKind,
        change: &webstorage::StorageChange,
    ) {
        if let Some(partition) = self.partition(context) {
            crate::storage::broadcast_storage_change(&partition.services, origin, kind, change);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{
        BrowserContext, ContextInitScripts, ExtensionOptions, ResolvedUserContextOptions,
        UserContextId,
    };
    use crate::actor::TabId;
    use crate::emulation::{EmulationUpdate, Target};
    use crate::intercept::NetworkBroker;
    use crate::network::TransportConfig;
    use crate::profile::store::MemoryProfileStorage;

    fn context() -> BrowserContext {
        BrowserContext::open(
            Arc::new(MemoryProfileStorage),
            net::AgentOptions::default(),
            TransportConfig::Native(net::NativeOptions::default()),
            Arc::new(NetworkBroker::new()),
            ExtensionOptions {
                permission_request: None,
                test_enabled: false,
                allow_user_scripts: false,
            },
            std::time::Duration::from_secs(30),
            crate::browser::TabRegistry::new(),
        )
        .expect("context")
    }

    fn identity(value: &str) -> net::ValidIdentity {
        net::ValidIdentity::try_from(net::IdentitySpec::Custom(
            net::UserAgent::parse(value).expect("user agent"),
        ))
        .expect("valid identity")
    }

    fn emulation(
        context: &BrowserContext,
        user_context: &UserContextId,
    ) -> Arc<super::ContextEmulation> {
        context
            .partition_services(user_context)
            .expect("partition")
            .emulation
    }

    fn emulation_fixture() -> (BrowserContext, UserContextId, TabId) {
        let context = context();
        let user_context = context.create_user_context(ResolvedUserContextOptions::default());
        (context, user_context, TabId::new(1))
    }

    fn resolve_emulation(
        context: &BrowserContext,
        user_context: &UserContextId,
        tab: TabId,
    ) -> renderer::Emulation {
        emulation(context, user_context).resolve(Some(tab))
    }

    #[test]
    fn a_user_context_keeps_its_own_identity() {
        let context = context();
        let base = context.identity();
        let custom = identity("context-agent/1.0");
        let user_context = context.create_user_context(ResolvedUserContextOptions {
            identity: Some(custom.clone()),
            time_zone: None,
            ..ResolvedUserContextOptions::default()
        });

        assert_eq!(
            context.user_context_identity(&user_context),
            Some(custom.clone()),
            "the context uses the identity it was created with"
        );
        assert_eq!(
            context
                .tab_network(&user_context)
                .expect("context network")
                .identity(),
            custom,
            "the partition agent carries the context identity"
        );
        assert_eq!(
            context.user_context_identity(&UserContextId::default_context()),
            Some(base),
            "the default context keeps the browser identity"
        );
    }

    #[test]
    fn a_user_context_keeps_its_default_time_zone() {
        let context = context();
        let zone = renderer::TimeZone::parse("Asia/Jakarta").expect("time zone");
        let user_context = context.create_user_context(ResolvedUserContextOptions {
            identity: None,
            time_zone: Some(zone.clone()),
            ..ResolvedUserContextOptions::default()
        });

        assert_eq!(emulation(&context, &user_context).time_zone(), Some(zone));
        assert_eq!(
            emulation(&context, &UserContextId::default_context()).time_zone(),
            None,
            "the default context keeps the host zone"
        );
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setTimezoneOverride
    #[test]
    fn a_time_zone_override_shadows_the_context_default_until_cleared() {
        let context = context();
        let default = renderer::TimeZone::parse("Asia/Jakarta").expect("time zone");
        let emulated = renderer::TimeZone::parse("Europe/Berlin").expect("time zone");
        let user_context = context.create_user_context(ResolvedUserContextOptions {
            identity: None,
            time_zone: Some(default.clone()),
            ..ResolvedUserContextOptions::default()
        });
        let other = context.create_user_context(ResolvedUserContextOptions::default());

        assert!(
            context.set_user_context_time_zone(
                &user_context,
                renderer::Override::Set(emulated.clone())
            )
        );
        assert_eq!(
            emulation(&context, &user_context).time_zone(),
            Some(emulated)
        );
        assert_eq!(
            emulation(&context, &other).time_zone(),
            None,
            "an override stays inside its user context"
        );
        assert!(context.set_user_context_time_zone(&user_context, renderer::Override::Clear));
        assert_eq!(
            emulation(&context, &user_context).time_zone(),
            Some(default),
            "clearing the override restores the context default"
        );
    }

    // https://w3c.github.io/webdriver-bidi/#get-webdriver-configuration-value
    #[test]
    fn emulation_overrides_follow_the_tab_context_and_global_precedence() {
        let (context, user_context, tab) = emulation_fixture();
        let other = TabId::new(2);
        let position =
            renderer::GeolocationEmulation::Position(Box::new(renderer::GeolocationCoordinates {
                latitude: renderer::FiniteF64::new(4.0).expect("finite"),
                longitude: renderer::FiniteF64::new(2.0).expect("finite"),
                accuracy: renderer::FiniteF64::new(1.0).expect("finite"),
                altitude: None,
                altitude_accuracy: None,
                heading: None,
                speed: None,
            }));
        let orientation =
            renderer::ScreenOrientation::new(renderer::OrientationType::PortraitSecondary, false);
        assert!(context.store_emulation(
            Target::Global,
            EmulationUpdate::Geolocation(Some(position.clone()))
        ));
        assert!(context.store_emulation(
            Target::UserContext(user_context.clone()),
            EmulationUpdate::ScreenOrientation(Some(orientation))
        ));
        assert!(context.store_emulation(
            Target::Tab(tab),
            EmulationUpdate::ForcedColors(Some(renderer::ForcedColorsTheme::Dark))
        ));

        let resolved = resolve_emulation(&context, &user_context, tab);
        assert_eq!(resolved.geolocation, Some(position.clone()));
        assert_eq!(resolved.screen_orientation, Some(orientation));
        assert_eq!(
            resolved.forced_colors,
            Some(renderer::ForcedColorsTheme::Dark)
        );
        let sibling = resolve_emulation(&context, &user_context, other);
        assert_eq!(sibling.geolocation, Some(position));
        assert_eq!(sibling.screen_orientation, Some(orientation));
        assert_eq!(
            sibling.forced_colors, None,
            "a tab override stays with its navigable"
        );

        context.close_tab(tab);
        assert_eq!(
            resolve_emulation(&context, &user_context, tab).forced_colors,
            None,
            "closing a tab forgets its override"
        );
        assert!(context.remove_user_context(&user_context));
        assert_eq!(
            resolve_emulation(&context, &UserContextId::default_context(), tab).screen_orientation,
            None,
            "removing a user context forgets its override"
        );
    }

    // https://w3c.github.io/webdriver-bidi/#store-webdriver-configuration
    #[test]
    fn clearing_a_target_restores_the_value_stored_at_the_scope_below_it() {
        let (context, user_context, tab) = emulation_fixture();
        let global =
            renderer::ScreenOrientation::new(renderer::OrientationType::LandscapePrimary, false);
        let inherited =
            renderer::ScreenOrientation::new(renderer::OrientationType::PortraitPrimary, false);
        let own =
            renderer::ScreenOrientation::new(renderer::OrientationType::PortraitSecondary, false);
        for (target, orientation) in [
            (Target::Global, global),
            (Target::UserContext(user_context.clone()), inherited),
            (Target::Tab(tab), own),
        ] {
            assert!(context.store_emulation(
                target,
                EmulationUpdate::ScreenOrientation(Some(orientation))
            ));
        }
        let orientation = |tab| resolve_emulation(&context, &user_context, tab).screen_orientation;
        assert_eq!(orientation(tab), Some(own));
        assert!(
            context.store_emulation(Target::Tab(tab), EmulationUpdate::ScreenOrientation(None))
        );
        assert_eq!(
            orientation(tab),
            Some(inherited),
            "clearing a tab override falls back to its user context"
        );
        assert!(context.store_emulation(
            Target::UserContext(user_context.clone()),
            EmulationUpdate::ScreenOrientation(None)
        ));
        assert_eq!(
            orientation(tab),
            Some(global),
            "clearing a user context override falls back to the global value"
        );
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setUserAgentOverride
    #[test]
    fn an_identity_override_reaches_tabs_created_after_it() {
        let context = context();
        let custom = identity("emulated-agent/2.0");
        let user_context = context.create_user_context(ResolvedUserContextOptions::default());
        let before = context.tab_network(&user_context).expect("network");
        let base = before.identity();

        assert!(context.set_user_context_identity_override(
            &user_context,
            renderer::Override::Set(custom.clone())
        ));
        let after = context.tab_network(&user_context).expect("network");
        assert_eq!(after.identity(), custom, "a later tab reads the override");
        assert_eq!(before.identity(), custom, "an existing tab reads it too");
        assert_eq!(
            context
                .tab_network(&UserContextId::default_context())
                .expect("network")
                .identity(),
            context.identity(),
            "an override stays inside its user context"
        );

        let own = identity("tab-agent/3.0");
        after.set_identity(Some(own.clone()));
        assert_eq!(after.identity(), own, "a tab override takes precedence");
        after.set_identity(None);
        assert_eq!(after.identity(), custom);

        assert!(
            context.set_user_context_identity_override(&user_context, renderer::Override::Clear)
        );
        assert_eq!(after.identity(), base);
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setUserAgentOverride
    #[test]
    fn an_identity_override_resolves_global_then_user_context_then_tab() {
        let context = context();
        let global = identity("global-agent/1.0");
        let user_context = context.create_user_context(ResolvedUserContextOptions::default());
        let handle = context.tab_network(&user_context).expect("network");
        let base = context
            .user_context_identity(&user_context)
            .expect("user context identity");

        context.set_global_identity_override(renderer::Override::Set(global.clone()));
        assert_eq!(handle.identity(), global, "a tab reads the global override");
        assert_eq!(
            context
                .tab_network(&UserContextId::default_context())
                .expect("network")
                .identity(),
            global,
            "the global override reaches every user context"
        );

        let scoped = identity("context-agent/2.0");
        assert!(context.set_user_context_identity_override(
            &user_context,
            renderer::Override::Set(scoped.clone())
        ));
        assert_eq!(handle.identity(), scoped, "a user context beats global");

        let own = identity("tab-agent/3.0");
        handle.set_identity(Some(own.clone()));
        assert_eq!(handle.identity(), own, "a tab beats its user context");
        handle.set_identity(None);
        assert_eq!(handle.identity(), scoped);

        assert!(
            context.set_user_context_identity_override(&user_context, renderer::Override::Clear)
        );
        assert_eq!(handle.identity(), global, "clearing falls back to global");

        context.set_global_identity_override(renderer::Override::Clear);
        assert_eq!(handle.identity(), base);
    }

    #[test]
    fn a_missing_user_context_takes_no_emulation_override() {
        let context = context();
        let missing = UserContextId::parse("user-context-999").expect("user context id");
        assert!(!context.set_user_context_time_zone(&missing, renderer::Override::Clear));
        assert!(!context.set_user_context_identity_override(&missing, renderer::Override::Clear));
    }

    #[test]
    fn context_init_scripts_precede_tab_scripts_and_remove_by_id() {
        let page = |source: &str| renderer::ScriptSource::Page(source.to_owned());
        let scripts = ContextInitScripts::default();
        let first = scripts.add_scoped(page("context-one"), None);
        let second = scripts.add_scoped(page("context-two"), None);
        let tab = crate::TabId::new(1);
        let mounted = scripts.compose(tab, &[(7, page("tab"))]);

        assert_eq!(
            mounted,
            vec![
                (first.get(), page("context-one")),
                (second.get(), page("context-two")),
                (7, page("tab")),
            ],
            "context scripts run before the tab's own scripts"
        );
        assert!(scripts.remove(first));
        assert!(
            !scripts.remove(first),
            "removing a missing script reports false"
        );
        assert_eq!(
            scripts.compose(tab, &[]),
            vec![(second.get(), page("context-two"))]
        );
    }

    #[test]
    fn a_tab_scoped_context_script_mounts_only_in_its_tab_and_keeps_its_place() {
        let page = |source: &str| renderer::ScriptSource::Page(source.to_owned());
        let scripts = ContextInitScripts::default();
        let one = crate::TabId::new(1);
        let two = crate::TabId::new(2);
        let first = scripts.add_scoped(page("global"), None);
        let scoped = scripts.add_scoped(page("only-one"), Some(one));
        let last = scripts.add_scoped(page("global-two"), None);
        assert_eq!(
            scripts.compose(one, &[]),
            vec![
                (first.get(), page("global")),
                (scoped.get(), page("only-one")),
                (last.get(), page("global-two")),
            ]
        );
        assert_eq!(
            scripts.compose(two, &[]),
            vec![
                (first.get(), page("global")),
                (last.get(), page("global-two"))
            ]
        );
    }

    #[test]
    fn context_bindings_precede_tab_bindings_without_duplicates() {
        let scripts = ContextInitScripts::default();
        scripts.add_binding("shared");
        scripts.add_binding("shared");
        assert_eq!(
            scripts.compose_bindings(&["shared".to_owned(), "tab".to_owned()]),
            vec!["shared".to_owned(), "tab".to_owned()]
        );
    }

    #[test]
    fn a_missing_user_context_owns_no_identity_or_scripts() {
        let context = context();
        let missing = UserContextId::parse("missing").expect("name");
        assert_eq!(context.user_context_identity(&missing), None);
        assert_eq!(
            context.add_context_init_script(
                &missing,
                renderer::ScriptSource::Page("script".to_owned()),
                None
            ),
            None
        );
    }
}
