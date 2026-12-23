use std::sync::Arc;
use std::time::SystemTime;

use browser::PromptHandler;
use browser::{
    Browser, BrowserOptions, EmbeddedCarrier, ExtensionId, ExtensionInstallSource,
    ExtensionSourceKind, GrantedPermissions, InstallLifetime, MatchPattern, Permission, Profile,
    ProfilePersistence, RendererCallPolicy, ServiceWorkerIdleTimeout, TabId, TransportConfig,
    TransportOnlyOption,
};
use logging::Level;
use net::{IdentitySpec, UserAgent, ValidIdentity};

use crate::bindings::exports::tinybrowser::browser::engine::{
    BindError, BrowserOptions as WireBrowserOptions, CdpSession as ExportCdpSession,
    ExtensionAction, ExtensionGrant, ExtensionInstallError as WireExtensionInstallError,
    ExtensionSource, FetchError, FetchResponse, GuestBrowser,
    InstallLifetime as WireInstallLifetime, InstalledExtension, PrepareSnapshotOptions,
    SnapshotError, SnapshotManifest, UserContext as ExportUserContext,
    UserContextOptions as WireUserContextOptions, WebdriverCore as ExportWebdriverCore,
};
use crate::bindings::tinybrowser::browser::types::IdentitySpec as WireIdentitySpec;
use crate::bindings::tinybrowser::browser::types::{
    ExtensionFiles, ExtensionGrantLists, ExtensionMissingPermissions,
    FileReadError as WireFileReadError, WebsocketMessage, WebsocketOpen,
};
use crate::context::{ContextState, UserContextBinding};
use crate::host_transport::HostTransport;
use crate::protocol::{CdpSession, WebdriverCore};
use crate::runtime;
use crate::snapshot::{self, LiveBrowser};

const SURFACE: &str = "wasm";

pub(crate) struct BrowserResource {
    live: Arc<LiveBrowser>,
}

impl BrowserResource {
    pub(crate) const fn from_live(live: Arc<LiveBrowser>) -> Self {
        Self { live }
    }
}

fn ensure_thawed() -> Result<(), String> {
    if runtime::is_frozen() {
        Err(runtime::FROZEN_ERROR.to_owned())
    } else {
        Ok(())
    }
}

fn identity(
    spec: Option<WireIdentitySpec>,
    user_agent: Option<String>,
) -> Result<ValidIdentity, String> {
    match (spec, user_agent) {
        (Some(spec), None) => {
            crate::identity::valid(spec).map_err(|error| format!("identity: {error}"))
        }
        (None, Some(user_agent)) => {
            let user_agent =
                UserAgent::parse(&user_agent).map_err(|error| format!("userAgent: {error}"))?;
            ValidIdentity::try_from(IdentitySpec::Custom(user_agent))
                .map_err(|error| format!("userAgent: {error}"))
        }
        (Some(_), Some(_)) => Err("identity and userAgent cannot be used together".to_owned()),
        (None, None) => Ok(ValidIdentity::default()),
    }
}

fn log_level(value: &str) -> Result<Level, String> {
    value.parse().map_err(|error| format!("logLevel: {error}"))
}

fn install_logger(level: Level) -> Result<(), String> {
    match logging::install(
        level,
        Box::new(crate::log_sink::HostLogSink::new()),
        SystemTime::now,
    ) {
        Ok(()) => Ok(()),
        Err(logging::InstallError::AlreadyInstalled) => {
            logging::set_level(level);
            Ok(())
        }
        Err(error) => Err(format!("logLevel: {error}")),
    }
}

fn extension_source(source: ExtensionSource) -> Result<ExtensionInstallSource, String> {
    match source {
        ExtensionSource::Archive(bytes) => Ok(ExtensionInstallSource::Archive { bytes }),
        ExtensionSource::Files(files) => ExtensionInstallSource::unpacked(
            std::path::PathBuf::from(files.root_path_for_id),
            files.files,
        )
        .map_err(|error| error.to_string()),
    }
}

fn extension_grant(lists: ExtensionGrantLists) -> Result<GrantedPermissions, String> {
    let mut api = Vec::with_capacity(lists.permissions.len());
    for name in lists.permissions {
        let permission =
            Permission::from_name(&name).ok_or_else(|| format!("unknown permission {name:?}"))?;
        api.push(permission);
    }
    let mut hosts = Vec::with_capacity(lists.host_permissions.len());
    for pattern in lists.host_permissions {
        hosts.push(
            MatchPattern::parse(&pattern)
                .map_err(|error| format!("hostPermissions {pattern:?}: {error}"))?,
        );
    }
    Ok(GrantedPermissions::new(api, hosts))
}

fn extension_install_error(error: browser::ExtensionInstallError) -> WireExtensionInstallError {
    match error {
        browser::ExtensionInstallError::MissingPermissions(missing) => {
            WireExtensionInstallError::MissingPermissions(ExtensionMissingPermissions {
                permissions: missing
                    .api
                    .iter()
                    .map(|permission| permission.name().to_owned())
                    .collect(),
                hosts: missing
                    .hosts
                    .iter()
                    .map(|pattern| pattern.as_str().to_owned())
                    .collect(),
            })
        }
        error @ browser::ExtensionInstallError::Package(_) => {
            WireExtensionInstallError::InvalidPackage(error.to_string())
        }
        error @ browser::ExtensionInstallError::Persist(_) => {
            WireExtensionInstallError::Persist(error.to_string())
        }
        error => WireExtensionInstallError::InvalidPackage(error.to_string()),
    }
}

fn install_lifetime(lifetime: InstallLifetime) -> WireInstallLifetime {
    match lifetime {
        InstallLifetime::Persistent => WireInstallLifetime::Persistent,
        InstallLifetime::Session => WireInstallLifetime::Session,
    }
}

fn extension_source_kind(kind: ExtensionSourceKind) -> &'static str {
    kind.protocol_name()
}

pub(crate) fn extension_id(raw: &str) -> Result<ExtensionId, String> {
    ExtensionId::parse(raw).map_err(|error| format!("extension id {raw:?}: {error}"))
}

fn browser_config(options: WireBrowserOptions) -> Result<browser::BrowserConfig, String> {
    let WireBrowserOptions {
        profile,
        identity: identity_spec,
        user_agent,
        proxy,
        resolve,
        tls_ca,
        log_level: level,
        renderer_request_timeout_ms,
        service_worker_idle_timeout_ms,
        js_heap_limit_mib,
        extension_test_api,
        allow_user_scripts,
    } = options;
    let profile = Profile::parse(&profile).map_err(|error| format!("profile: {error}"))?;
    if extension_test_api {
        return Err("extensionTestApi is not supported by the wasm surface".to_owned());
    }
    let identity = identity(identity_spec, user_agent)?;
    let proxy = proxy
        .map(|spec| spec.parse::<net::Proxy>().map(net::ProxyConfig::All))
        .transpose()
        .map_err(|error| format!("proxy: {error}"))?
        .unwrap_or(net::ProxyConfig::None);
    let resolve = resolve
        .into_iter()
        .map(|spec| spec.parse::<net::ResolveRule>())
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("resolve: {error}"))?;
    let tls_ca = tls_ca
        .into_iter()
        .map(|pem| net::TrustedCa::from_pem(pem.as_bytes()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("tlsCa: {error}"))?;
    let level = log_level(&level)?;
    let renderer_call_policy = renderer_request_timeout_ms
        .map(RendererCallPolicy::with_request_timeout_millis)
        .transpose()
        .map_err(|error| format!("rendererRequestTimeoutMs: {error}"))?
        .unwrap_or_default();
    let service_worker_idle_timeout = service_worker_idle_timeout_ms
        .map(ServiceWorkerIdleTimeout::with_millis)
        .transpose()
        .map_err(|error| format!("serviceWorkerIdleTimeoutMs: {error}"))?
        .unwrap_or_default();
    let js_heap_limit = js_heap_limit_mib
        .map(renderer::JsHeapLimit::from_mebibytes)
        .transpose()
        .map_err(|error| format!("jsHeapLimitMib: {error}"))?
        .unwrap_or_default();
    Ok(browser::BrowserConfig {
        profile,
        network: net::AgentOptions {
            identity,
            ..net::AgentOptions::default()
        },
        proxy,
        resolve,
        tls_ca,
        log_level: level,
        renderer_call_policy,
        service_worker_idle_timeout,
        js_heap_limit,
        allow_user_scripts,
    })
}

impl GuestBrowser for BrowserResource {
    fn new(options: WireBrowserOptions) -> Result<Self, String> {
        let config = browser_config(options)?;
        let level = config.log_level;
        let transport = Arc::new(HostTransport::new(
            u64::try_from(renderer::MAX_RESPONSE_BODY_BYTES).unwrap_or(u64::MAX),
        ));
        let transport_config: TransportConfig = {
            let transport = Arc::clone(&transport);
            TransportConfig::Custom(Arc::new(move || {
                Arc::clone(&transport) as Arc<dyn net::Transport>
            }))
        };
        if let Some(option) = config.unsupported_option(&transport_config) {
            let option = match option {
                TransportOnlyOption::Proxy => "proxy",
                TransportOnlyOption::Resolve => "resolve",
                TransportOnlyOption::TlsCa => "tlsCa",
            };
            return Err(format!(
                "{option} is not supported by the {SURFACE} surface"
            ));
        }
        install_logger(level)?;
        let prompt: Arc<PromptHandler> =
            Arc::new(|request: browser::PromptRequest| runtime::host_prompt(&request));
        let browser = Browser::new(BrowserOptions {
            config,
            persistence: ProfilePersistence::memory(),
            transport: transport_config,
            carrier: Arc::new(EmbeddedCarrier::new().with_prompt_handler(prompt)),
            permission_request: None,
            extension_test: false,
        })
        .map_err(|error| error.to_string())?;
        browser
            .handle()
            .install_debugger_transport(cdp::debugger_transport(browser.handle().clone()));
        runtime::drive_sync(browser.handle().ensure_renderer_ready())
            .map_err(|_| "the renderer did not settle without host input".to_owned())?
            .map_err(|error| error.to_string())?;
        Ok(Self::from_live(LiveBrowser::new(browser, transport)))
    }

    fn create_user_context(
        &self,
        options: WireUserContextOptions,
    ) -> Result<ExportUserContext, String> {
        let identity = options.identity.map(crate::identity::valid).transpose()?;
        let context = ContextState::open(self.live.handle.clone(), identity, options.time_zone)?;
        self.live.registry.insert_context(Arc::clone(&context));
        Ok(ExportUserContext::new(UserContextBinding::new(
            context,
            Arc::clone(&self.live.registry),
        )))
    }

    fn create_cdp_session(&self, target_tab: Option<u64>) -> Result<ExportCdpSession, String> {
        ensure_thawed()?;
        let session = CdpSession::new(
            self.live.handle.clone(),
            Arc::clone(&self.live.transport),
            self.live.files.clone(),
            target_tab,
            self.live.sessions.track_cdp(),
        )?;
        Ok(ExportCdpSession::new(session))
    }

    fn create_webdriver_core(
        &self,
        ws_base_url: Option<String>,
    ) -> Result<ExportWebdriverCore, String> {
        ensure_thawed()?;
        let core = WebdriverCore::new(
            self.live.handle.clone(),
            Arc::clone(&self.live.transport),
            self.live.files.clone(),
            ws_base_url,
            self.live.sessions.track_webdriver(),
        );
        Ok(ExportWebdriverCore::new(core))
    }

    fn install_extension(
        &self,
        source: ExtensionSource,
        grant: ExtensionGrant,
    ) -> Result<String, WireExtensionInstallError> {
        let handle = &self.live.handle;
        let source = extension_source(source).map_err(WireExtensionInstallError::InvalidPackage)?;
        let installed = match grant {
            ExtensionGrant::Declared => runtime::drive_sync(
                handle.install_extension_declared(source, InstallLifetime::Persistent),
            )
            .map_err(WireExtensionInstallError::InvalidPackage)?,
            ExtensionGrant::Listed(lists) => {
                let granted = extension_grant(lists).map_err(|error| {
                    WireExtensionInstallError::InvalidPackage(format!("grant: {error}"))
                })?;
                runtime::drive_sync(handle.install_extension(
                    source,
                    granted,
                    InstallLifetime::Persistent,
                ))
                .map_err(WireExtensionInstallError::InvalidPackage)?
            }
        };
        installed
            .map(|id| id.to_string())
            .map_err(extension_install_error)
    }

    fn uninstall_extension(&self, id: String) -> Result<(), String> {
        ensure_thawed()?;
        let handle = &self.live.handle;
        let id = extension_id(&id)?;
        handle
            .uninstall_extension(id)
            .map_err(|error| error.to_string())
    }

    fn extensions(&self) -> Vec<InstalledExtension> {
        self.live
            .handle
            .extensions()
            .into_iter()
            .map(|extension| InstalledExtension {
                id: extension.id.to_string(),
                name: extension.name,
                version: extension.version.to_string(),
                lifetime: install_lifetime(extension.lifetime),
                source: extension_source_kind(extension.source).to_owned(),
            })
            .collect()
    }

    // https://developer.chrome.com/docs/extensions/reference/api/action — the embedder polls the effective state and draws the badge itself.
    fn extension_action_view(
        &self,
        id: String,
        tab: Option<u64>,
    ) -> Result<ExtensionAction, String> {
        let handle = &self.live.handle;
        let id = extension_id(&id)?;
        if handle
            .extensions()
            .iter()
            .all(|extension| extension.id != id)
        {
            return Err(format!("no such extension: {id}"));
        }
        let view = handle.extension_action_view(
            id,
            tab.map(|raw| TabId::try_from(raw).map_err(|_| format!("unknown tab {raw}")))
                .transpose()?,
        );
        Ok(ExtensionAction {
            extension: view.extension.to_string(),
            tab,
            badge_text: view.badge_text,
            badge_background_color: view.badge_background_color.map(|color| color.to_vec()),
            badge_text_color: view.badge_text_color.map(|color| color.to_vec()),
            title: view.title,
            popup: view.popup,
            enabled: view.enabled,
        })
    }

    fn register_font(&self, data: Vec<u8>) -> u32 {
        let count = renderer::Fonts::system().register_fallback_font(data.clone());
        if count == 0 {
            return 0;
        }
        let registered = runtime::drive_sync(self.live.handle.register_font(data))
            .and_then(|result| result.map_err(|error| error.to_string()));
        if let Err(error) = registered {
            logging::debug!(target: "wasm::fonts", "font registration skipped: {error}");
        }
        let added = u32::try_from(count).unwrap_or(u32::MAX);
        self.live.add_font_families(added);
        added
    }

    fn complete_fetch(&self, id: u64, outcome: Result<FetchResponse, FetchError>) -> bool {
        if !self.live.transport.complete(id, outcome) {
            return false;
        }
        let _ = runtime::pump();
        true
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-setFileInputFiles
    fn complete_file_read(
        &self,
        id: u64,
        outcome: Result<Vec<(String, Vec<u8>)>, WireFileReadError>,
    ) -> bool {
        if !self.live.files.complete_files(id, outcome) {
            return false;
        }
        let _ = runtime::pump();
        true
    }

    // https://w3c.github.io/webdriver-bidi/#command-webExtension-install
    fn complete_extension_read(
        &self,
        id: u64,
        outcome: Result<ExtensionFiles, WireFileReadError>,
    ) -> bool {
        if !self.live.files.complete_extension(id, outcome) {
            return false;
        }
        let _ = runtime::pump();
        true
    }

    // https://websockets.spec.whatwg.org/#websocket-opening-handshake
    fn complete_websocket(&self, id: u64, outcome: Result<WebsocketOpen, FetchError>) -> bool {
        if !self.live.transport.complete_websocket(id, outcome) {
            return false;
        }
        let _ = runtime::pump();
        true
    }

    // https://websockets.spec.whatwg.org/#receiving-a-message
    fn receive_websocket(&self, id: u64, message: WebsocketMessage) -> bool {
        if !self.live.transport.receive_websocket(id, message) {
            return false;
        }
        let _ = runtime::pump();
        true
    }

    // https://websockets.spec.whatwg.org/#close-handshake
    fn closed_websocket(&self, id: u64, clean: bool, code: u16, reason: String) -> bool {
        if !self
            .live
            .transport
            .closed_websocket(id, clean, code, reason)
        {
            return false;
        }
        let _ = runtime::pump();
        true
    }

    fn step(&self) -> Option<u64> {
        runtime::step_all()
    }

    fn cdp_json_version(&self, ws_host: String) -> String {
        crate::protocol::cdp_json_version(&self.live.handle, &ws_host)
    }

    fn cdp_json_list(&self, ws_host: String) -> String {
        crate::protocol::cdp_json_list(&self.live.handle, &ws_host)
    }

    fn cdp_json_protocol(&self) -> String {
        crate::protocol::cdp_json_protocol()
    }

    fn prepare_snapshot(
        &self,
        options: PrepareSnapshotOptions,
    ) -> Result<SnapshotManifest, SnapshotError> {
        snapshot::prepare(&self.live, options)
    }

    fn unfreeze_snapshot(&self) -> Result<(), SnapshotError> {
        snapshot::unfreeze(&self.live)
    }

    fn user_context_ids(&self) -> Vec<String> {
        self.live.registry.context_ids()
    }

    fn bind_user_context(&self, id: String) -> Result<ExportUserContext, BindError> {
        if runtime::is_frozen() {
            return Err(BindError::Frozen);
        }
        let context = self
            .live
            .registry
            .context(&id)
            .ok_or(BindError::NoSuchUserContext(id))?;
        Ok(ExportUserContext::new(UserContextBinding::new(
            context,
            Arc::clone(&self.live.registry),
        )))
    }
}

impl Drop for BrowserResource {
    fn drop(&mut self) {
        snapshot::discard(&self.live);
        if let Some(browser) = self.live.take_browser() {
            let _ = runtime::drive_sync(browser.close());
        }
    }
}
