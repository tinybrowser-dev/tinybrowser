use crate::link::RendererCallPolicy;
use crate::network::TransportConfig;
use crate::profile::Profile;

#[derive(Clone, Debug)]
pub struct BrowserConfig {
    pub profile: Profile,
    pub network: net::AgentOptions,
    pub proxy: net::ProxyConfig,
    pub resolve: Vec<net::ResolveRule>,
    pub tls_ca: Vec<net::TrustedCa>,
    pub log_level: logging::Level,
    pub renderer_call_policy: RendererCallPolicy,
    pub service_worker_idle_timeout: ServiceWorkerIdleTimeout,
    pub js_heap_limit: renderer::JsHeapLimit,
    // https://developer.chrome.com/docs/extensions/reference/api/userScripts — the API stays off until the embedder turns it on, and it defaults off.
    pub allow_user_scripts: bool,
}

// https://developer.chrome.com/docs/extensions/develop/concepts/service-workers/lifecycle — Chrome terminates an extension worker after 30 seconds without an event or extension API call
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ServiceWorkerIdleTimeout(std::time::Duration);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ZeroServiceWorkerIdleTimeout;

impl std::fmt::Display for ZeroServiceWorkerIdleTimeout {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("expected a positive number of milliseconds")
    }
}

impl std::error::Error for ZeroServiceWorkerIdleTimeout {}

impl ServiceWorkerIdleTimeout {
    pub const fn with_millis(millis: u64) -> Result<Self, ZeroServiceWorkerIdleTimeout> {
        if millis == 0 {
            return Err(ZeroServiceWorkerIdleTimeout);
        }
        Ok(Self(std::time::Duration::from_millis(millis)))
    }

    #[must_use]
    pub const fn duration(self) -> std::time::Duration {
        self.0
    }
}

impl Default for ServiceWorkerIdleTimeout {
    fn default() -> Self {
        Self(crate::service_worker::DEFAULT_IDLE_TIMEOUT)
    }
}

impl Default for BrowserConfig {
    fn default() -> Self {
        Self {
            profile: Profile::default(),
            network: net::AgentOptions::default(),
            proxy: net::ProxyConfig::default(),
            resolve: Vec::new(),
            tls_ca: Vec::new(),
            log_level: logging::Level::Info,
            renderer_call_policy: RendererCallPolicy::default(),
            service_worker_idle_timeout: ServiceWorkerIdleTimeout::default(),
            js_heap_limit: renderer::JsHeapLimit::default(),
            allow_user_scripts: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportOnlyOption {
    Proxy,
    Resolve,
    TlsCa,
}

impl BrowserConfig {
    #[must_use]
    pub fn unsupported_option(&self, transport: &TransportConfig) -> Option<TransportOnlyOption> {
        match transport {
            TransportConfig::Configurable(_) => None,
            TransportConfig::Custom(_) => {
                if !matches!(self.proxy, net::ProxyConfig::None) {
                    Some(TransportOnlyOption::Proxy)
                } else if !self.resolve.is_empty() {
                    Some(TransportOnlyOption::Resolve)
                } else if !self.tls_ca.is_empty() {
                    Some(TransportOnlyOption::TlsCa)
                } else {
                    None
                }
            }
        }
    }
}
