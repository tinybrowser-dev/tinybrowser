use std::sync::Arc;
use std::time::SystemTime;

use browser::PromptHandler;
use browser::{
    Browser, BrowserHandle, BrowserOptions, EmbeddedCarrier, ExtensionId, ExtensionInstallSource,
    ExtensionSourceKind, GrantedPermissions, InstallLifetime, MatchPattern, Permission, Profile,
    ProfilePersistence, RendererCallPolicy, ServiceWorkerIdleTimeout, TabId, TransportConfig,
    TransportOnlyOption,
};
use logging::Level;
use net::{IdentitySpec, UserAgent, ValidIdentity};

use crate::bindings::exports::tinybrowser::browser::engine::{
    BrowserOptions as WireBrowserOptions, CdpSession as ExportCdpSession, ExtensionAction,
    ExtensionGrant, ExtensionInstallError as WireExtensionInstallError, ExtensionSource,
    FetchError, FetchResponse, GuestBrowser, InstallLifetime as WireInstallLifetime,
    InstalledExtension, Tab as ExportTab, UserContext as ExportUserContext,
    UserContextOptions as WireUserContextOptions, WebdriverCore as ExportWebdriverCore,
};
use crate::bindings::tinybrowser::browser::types::IdentitySpec as WireIdentitySpec;
use crate::bindings::tinybrowser::browser::types::{
    ExtensionFiles, ExtensionGrantLists, ExtensionMissingPermissions,
    FileReadError as WireFileReadError, WebsocketMessage, WebsocketOpen,
};
use crate::context::UserContext;
use crate::host_files::HostFiles;
use crate::host_transport::HostTransport;
use crate::protocol::{CdpSession, WebdriverCore};
use crate::runtime;
use crate::tab::Tab;

const SURFACE: &str = "wasm";

pub(crate) struct BrowserResource {
    browser: Option<Browser>,
    handle: BrowserHandle,
    transport: Arc<HostTransport>,
    files: HostFiles,
}

impl BrowserResource {
    fn browser(&self) -> BrowserHandle {
        self.handle.clone()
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
    match logging::install(level, None, SystemTime::now) {
        Ok(()) => Ok(()),
        Err(logging::InstallError::AlreadyInstalled) if logging::level() == Some(level) => Ok(()),
        Err(logging::InstallError::AlreadyInstalled) => {
            Err("logLevel cannot change after the first TinyBrowser is created".to_owned())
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

fn extension_id(raw: &str) -> Result<ExtensionId, String> {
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
            persistence: ProfilePersistence::Memory,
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
        let handle = browser.handle().clone();
        Ok(Self {
            browser: Some(browser),
            handle,
            transport,
            files: HostFiles::new(),
        })
    }

    fn create_user_context(
        &self,
        options: WireUserContextOptions,
    ) -> Result<ExportUserContext, String> {
        let browser = self.browser();
        let identity = options.identity.map(crate::identity::valid).transpose()?;
        let context = UserContext::open(browser, identity, options.time_zone)?;
        Ok(ExportUserContext::new(context))
    }

    fn create_cdp_session(&self, target_tab: Option<u64>) -> Result<ExportCdpSession, String> {
        let session = CdpSession::new(
            self.browser(),
            Arc::clone(&self.transport),
            self.files.clone(),
            target_tab,
        )?;
        Ok(ExportCdpSession::new(session))
    }

    fn create_webdriver_core(
        &self,
        ws_base_url: Option<String>,
    ) -> Result<ExportWebdriverCore, String> {
        let core = WebdriverCore::new(
            self.browser(),
            Arc::clone(&self.transport),
            self.files.clone(),
            ws_base_url,
        );
        Ok(ExportWebdriverCore::new(core))
    }

    fn install_extension(
        &self,
        source: ExtensionSource,
        grant: ExtensionGrant,
    ) -> Result<String, WireExtensionInstallError> {
        let source = extension_source(source).map_err(WireExtensionInstallError::InvalidPackage)?;
        let installed = match grant {
            ExtensionGrant::Declared => runtime::drive_sync(
                self.handle
                    .install_extension_declared(source, InstallLifetime::Persistent),
            )
            .map_err(WireExtensionInstallError::InvalidPackage)?,
            ExtensionGrant::Listed(lists) => {
                let granted = extension_grant(lists).map_err(|error| {
                    WireExtensionInstallError::InvalidPackage(format!("grant: {error}"))
                })?;
                runtime::drive_sync(self.handle.install_extension(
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
        let id = extension_id(&id)?;
        self.handle
            .uninstall_extension(id)
            .map_err(|error| error.to_string())
    }

    fn extensions(&self) -> Vec<InstalledExtension> {
        self.handle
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

    fn trigger_extension_action(&self, id: String, tab: u64) -> Result<Option<ExportTab>, String> {
        let id = extension_id(&id)?;
        let result =
            runtime::drive_sync(self.handle.trigger_extension_action(id, TabId::new(tab)))?;
        let result = result.map_err(|error| error.to_string())?;
        Ok(match result {
            browser::ExtensionActionResult::Popup(popup) => {
                Some(ExportTab::new(Tab::new(popup, self.browser())))
            }
            browser::ExtensionActionResult::Clicked(_) => None,
        })
    }

    // https://developer.chrome.com/docs/extensions/reference/api/action — the embedder polls the effective state and draws the badge itself.
    fn extension_action_view(
        &self,
        id: String,
        tab: Option<u64>,
    ) -> Result<ExtensionAction, String> {
        let id = extension_id(&id)?;
        if self
            .handle
            .extensions()
            .iter()
            .all(|extension| extension.id != id)
        {
            return Err(format!("no such extension: {id}"));
        }
        let view = self.handle.extension_action_view(id, tab.map(TabId::new));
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
        let _ = self.handle.register_font(data);
        u32::try_from(count).unwrap_or(u32::MAX)
    }

    fn complete_fetch(&self, id: u64, outcome: Result<FetchResponse, FetchError>) -> bool {
        if !self.transport.complete(id, outcome) {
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
        if !self.files.complete_files(id, outcome) {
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
        if !self.files.complete_extension(id, outcome) {
            return false;
        }
        let _ = runtime::pump();
        true
    }

    // https://websockets.spec.whatwg.org/#websocket-opening-handshake
    fn complete_websocket(&self, id: u64, outcome: Result<WebsocketOpen, FetchError>) -> bool {
        if !self.transport.complete_websocket(id, outcome) {
            return false;
        }
        let _ = runtime::pump();
        true
    }

    // https://websockets.spec.whatwg.org/#receiving-a-message
    fn receive_websocket(&self, id: u64, message: WebsocketMessage) -> bool {
        if !self.transport.receive_websocket(id, message) {
            return false;
        }
        let _ = runtime::pump();
        true
    }

    // https://websockets.spec.whatwg.org/#close-handshake
    fn closed_websocket(&self, id: u64, clean: bool, code: u16, reason: String) -> bool {
        if !self.transport.closed_websocket(id, clean, code, reason) {
            return false;
        }
        let _ = runtime::pump();
        true
    }

    fn step(&self) -> Option<u64> {
        runtime::step_all()
    }

    fn cdp_json_version(&self, ws_host: String) -> String {
        crate::protocol::cdp_json_version(&self.handle, &ws_host)
    }

    fn cdp_json_list(&self, ws_host: String) -> String {
        crate::protocol::cdp_json_list(&self.handle, &ws_host)
    }

    fn cdp_json_protocol(&self) -> String {
        crate::protocol::cdp_json_protocol()
    }
}

impl Drop for BrowserResource {
    fn drop(&mut self) {
        if let Some(browser) = self.browser.take() {
            let _ = runtime::drive_sync(browser.close());
        }
    }
}
