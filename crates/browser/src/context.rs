use renderer::InitScriptId;
use rt::{SyncMutex, SyncRwLock};
use std::collections::HashMap;
use std::fmt;
use std::io;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use url::Url;

use crate::actor::TabId;
use crate::broadcast::RendererEventHub;
use crate::download::{DownloadBehavior, DownloadManager};
use crate::emulation::{EmulationConfig, EmulationUpdate, Target};
use crate::extension::{ExtensionApi, ExtensionRegistry};
use crate::intercept::NetworkBroker;
use crate::network::{
    NetworkContext, TabNetworkHandle, TransportConfig, TransportOverrides,
    UnsupportedTransportOption,
};
use crate::profile::store::{ProfileStorage, indexed_db_persistence, local_storage_persistence};
use crate::script_cache::{MemoryScriptCache, ScriptCache};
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
    pub(crate) transport: TransportOverrides,
    pub(crate) prompt_behavior: Option<crate::prompt::PromptBehaviorMap>,
}

// https://w3c.github.io/webdriver-bidi/#command-script-addPreloadScript — context-wide scripts only; tab-scoped scripts live on `Tab`.

#[derive(Default)]
pub(crate) struct ContextInitScripts {
    // https://w3c.github.io/webdriver-bidi/#command-script-addPreloadScript — insertion order is the order a tab runs them in.
    scripts: SyncMutex<Vec<renderer::InitScript>>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding
    bindings: SyncMutex<Vec<String>>,
    next: AtomicU64,
}

impl ContextInitScripts {
    pub(crate) fn add(&self, source: renderer::ScriptSource) -> InitScriptId {
        let id = InitScriptId::Context(self.next.fetch_add(1, Ordering::Relaxed));
        self.lock().push((id, Arc::new(source)));
        id
    }

    pub(crate) fn remove(&self, id: InitScriptId) -> bool {
        let mut scripts = self.lock();
        let before = scripts.len();
        scripts.retain(|(script, _)| *script != id);
        scripts.len() != before
    }

    pub(crate) fn add_binding(&self, name: &str) {
        let mut bindings = self.bindings.lock();
        if !bindings.iter().any(|binding| binding == name) {
            bindings.push(name.to_owned());
        }
    }

    pub(crate) fn compose_bindings(&self, tab_bindings: &[String]) -> Vec<String> {
        let mut mounted = self.bindings.lock().clone();
        for name in tab_bindings {
            if !mounted.contains(name) {
                mounted.push(name.clone());
            }
        }
        mounted
    }

    pub(crate) fn compose(
        &self,
        tab_scripts: &[renderer::InitScript],
    ) -> Vec<renderer::InitScript> {
        let context_scripts = self.lock();
        let mut mounted = Vec::with_capacity(context_scripts.len() + tab_scripts.len());
        mounted.extend(
            context_scripts
                .iter()
                .map(|(id, source)| (*id, Arc::clone(source))),
        );
        mounted.extend(
            tab_scripts
                .iter()
                .map(|(id, source)| (*id, Arc::clone(source))),
        );
        mounted
    }

    pub(crate) fn source(&self, id: InitScriptId) -> Option<Arc<renderer::ScriptSource>> {
        self.lock()
            .iter()
            .find(|(script, _)| *script == id)
            .map(|(_, source)| Arc::clone(source))
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<renderer::InitScript>> {
        self.scripts.lock()
    }
}

// https://w3c.github.io/webdriver-bidi/#module-emulation
pub(crate) struct ContextEmulation {
    // https://w3c.github.io/webdriver-bidi/#type-browser-UserContext
    user_context: UserContextId,
    // https://tc39.es/ecma262/#sec-systemtimezoneidentifier
    default_time_zone: Option<renderer::TimeZone>,
    // https://w3c.github.io/webdriver-bidi/#timezone-overrides-map
    time_zone: SyncRwLock<Option<renderer::TimeZone>>,
    // https://w3c.github.io/webdriver-bidi/#webdriver-configuration
    config: Arc<SyncRwLock<EmulationConfig>>,
}

impl Default for ContextEmulation {
    fn default() -> Self {
        Self::new(
            UserContextId::default_context(),
            None,
            Arc::new(SyncRwLock::new(EmulationConfig::default())),
        )
    }
}

impl ContextEmulation {
    fn new(
        user_context: UserContextId,
        default_time_zone: Option<renderer::TimeZone>,
        config: Arc<SyncRwLock<EmulationConfig>>,
    ) -> Self {
        Self {
            user_context,
            default_time_zone,
            time_zone: SyncRwLock::new(None),
            config,
        }
    }

    // https://w3c.github.io/webdriver-bidi/#get-webdriver-configuration-value
    #[must_use]
    pub(crate) fn resolve(&self, tab: Option<TabId>) -> renderer::Emulation {
        self.config.read().resolve(tab, &self.user_context)
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-emulated-language
    #[must_use]
    pub(crate) fn locale(&self, tab: Option<TabId>) -> Option<net::LanguageTag> {
        self.config.read().locale(tab, &self.user_context)
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-network-is-offline
    #[must_use]
    pub(crate) fn offline(&self, tab: Option<TabId>) -> bool {
        self.config.read().offline(tab, &self.user_context)
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setTimezoneOverride
    #[must_use]
    pub(crate) fn time_zone(&self) -> Option<renderer::TimeZone> {
        self.time_zone
            .read()
            .clone()
            .or_else(|| self.default_time_zone.clone())
    }

    fn set_time_zone(&self, time_zone: Option<renderer::TimeZone>) {
        *self.time_zone.write() = time_zone;
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setUserAgentOverride
    #[must_use]
    pub(crate) fn identity(&self) -> Option<net::ValidIdentity> {
        self.config.read().identity(&self.user_context)
    }

    fn set_identity(&self, identity: Option<net::ValidIdentity>) {
        self.config
            .write()
            .store_identity(Target::UserContext(self.user_context.clone()), identity);
    }
}

#[derive(Clone)]
pub(crate) struct PartitionServices {
    pub(crate) cookies: Arc<CookieStore>,
    pub(crate) local_storage: Arc<StorageAreas>,
    pub(crate) indexed_db: Arc<StorageAreas>,
    pub(crate) object_urls:
        Arc<webstorage::ObjectUrlStore<crate::wire::RendererAssignmentId, crate::site::Site>>,
    pub(crate) events: Arc<RendererEventHub>,
    pub(crate) init_scripts: Arc<ContextInitScripts>,
    pub(crate) emulation: Arc<ContextEmulation>,
    pub(crate) downloads: Arc<DownloadManager>,
    pub(crate) extensions: Arc<ExtensionApi>,
    // https://w3c.github.io/ServiceWorker/#service-worker-registration-concept — registrations belong to a storage partition, not a renderer.
    pub(crate) service_workers: Arc<crate::service_worker::ServiceWorkerBroker>,
    pub(crate) script_cache: Arc<dyn ScriptCache>,
}

// https://w3c.github.io/webappsec-clear-site-data/#clear-cache — "cache" also covers script caches
fn clear_scripts_with(script_cache: &Arc<dyn ScriptCache>) -> net::CacheCleared {
    let script_cache = Arc::clone(script_cache);
    Arc::new(move |partition| script_cache.clear_partition(&partition.to_string()))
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
    ephemeral: SyncRwLock<HashMap<UserContextId, Arc<StoragePartition>>>,
    next_user_context: AtomicU64,
    sessions: Arc<SessionStorage>,
    // https://w3c.github.io/webdriver-bidi/#webdriver-configuration
    emulation: Arc<SyncRwLock<EmulationConfig>>,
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
        let cookies = Arc::new(CookieStore::with_persistence(
            network_options.clock.clone(),
            Arc::clone(&store),
        ));
        store.load_cookies(&cookies)?;
        let cookie_stores = Arc::new(crate::storage::CookieStores::default());
        cookie_stores.register(
            UserContextId::default_context().as_str(),
            Arc::clone(&cookies),
        );
        let mut default_options = network_options.clone();
        default_options.cookie_jar = Some(cookies.jar());
        let script_cache = store.script_cache();
        default_options.cache_cleared = Some(clear_scripts_with(&script_cache));
        let default_transport = transport.build(&TransportOverrides::default());
        let extensions = Arc::new(ExtensionRegistry::open(
            Arc::clone(&store),
            net::Agent::with_transport(
                {
                    let mut options = network_options.clone();
                    options.cookie_jar = None;
                    options
                },
                transport.build(&TransportOverrides::default()),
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
        let config = Arc::new(SyncRwLock::new(EmulationConfig::default()));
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
            Some(Arc::clone(&cookies)),
        );
        let identity = network.identity();
        let local_storage = Arc::new(StorageAreas::with_persistence(local_storage_persistence(
            Arc::clone(&store),
        )));
        store.load_local_storage(&local_storage)?;
        let indexed_db = Arc::new(StorageAreas::with_persistence(indexed_db_persistence(
            Arc::clone(&store),
        )));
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
                    script_cache,
                },
            }),
            ephemeral: SyncRwLock::new(HashMap::new()),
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
            self.ephemeral.read().get(context).cloned()
        }
    }

    // https://w3c.github.io/webdriver-bidi/#command-browser-createUserContext
    pub(crate) fn check_user_context_options(
        &self,
        options: &ResolvedUserContextOptions,
    ) -> Result<(), UnsupportedTransportOption> {
        self.transport.check(&options.transport)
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
        let script_cache: Arc<dyn ScriptCache> = Arc::new(MemoryScriptCache::default());
        agent_options.cache_cleared = Some(clear_scripts_with(&script_cache));
        let transport = self.transport.build(&options.transport);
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
            None,
        );
        self.cookie_stores
            .register(id.as_str(), Arc::clone(&cookies));
        self.ephemeral.write().insert(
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
                    script_cache,
                },
            }),
        );
        id
    }

    pub(crate) fn remove_user_context(&self, id: &UserContextId) -> bool {
        if id.is_default() {
            return false;
        }
        let removed = self.ephemeral.write().remove(id);
        let Some(partition) = removed else {
            return false;
        };
        // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/storage_partition_impl.cc — destroying a temporary profile destroys its storage partition, and that stops the partition's service workers before its services go away.
        partition.services.service_workers.shutdown();
        self.cookie_stores.unregister(id.as_str());
        self.emulation.write().forget_user_context(id);
        self.downloads.forget_user_context(id);
        true
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/storage_partition_impl.cc — every storage partition of the context is destroyed at browser shutdown, so every one of their service workers stops here.
    pub(crate) fn shutdown_service_workers(&self) {
        self.downloads.cancel_all();
        self.default_partition.services.service_workers.shutdown();
        let ephemeral: Vec<Arc<StoragePartition>> =
            self.ephemeral.read().values().cloned().collect();
        for partition in ephemeral {
            partition.services.service_workers.shutdown();
        }
    }

    #[must_use]
    pub(crate) fn has_user_context(&self, id: &UserContextId) -> bool {
        id.is_default() || self.ephemeral.read().contains_key(id)
    }

    #[must_use]
    pub(crate) fn user_contexts(&self) -> Vec<UserContextId> {
        let ephemeral = self.ephemeral.read();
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
        self.emulation.write().store(target, update);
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
        self.emulation.write().store_locale(target, locale);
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

    #[must_use]
    pub(crate) fn downloads(&self) -> &DownloadManager {
        &self.downloads
    }

    pub(crate) fn add_context_init_script(
        &self,
        context: &UserContextId,
        source: renderer::ScriptSource,
    ) -> Option<InitScriptId> {
        self.partition(context)
            .map(|partition| partition.services.init_scripts.add(source))
    }

    pub(crate) fn context_init_script(
        &self,
        context: &UserContextId,
        id: InitScriptId,
    ) -> Option<Arc<renderer::ScriptSource>> {
        self.partition(context)
            .and_then(|partition| partition.services.init_scripts.source(id))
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
        self.emulation.write().forget_tab(tab);
        self.downloads.forget_tab(tab);
        self.default_partition.network.dnr_forget_tab(tab);
        for partition in self.ephemeral.read().values() {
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
            // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/browsing_data/browsing_data_remover_impl.cc — clearing the cache clears compiled scripts too
            partition.services.script_cache.clear();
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
