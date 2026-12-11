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
            #[cfg(not(target_family = "wasm"))]
            TransportConfig::Native(_) => None,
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

    #[cfg(not(target_family = "wasm"))]
    #[must_use]
    pub fn native_transport(&self) -> TransportConfig {
        TransportConfig::Native(net::NativeOptions {
            proxy: self.proxy.clone(),
            accept_invalid_certs: false,
            resolve: self.resolve.clone(),
            tls_cas: self.tls_ca.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{BrowserConfig, TransportConfig, TransportOnlyOption};

    fn custom() -> TransportConfig {
        TransportConfig::Custom(Arc::new(|| unreachable!("no network in the test")))
    }

    #[test]
    fn a_custom_transport_rejects_network_options_it_cannot_apply() {
        let mut config = BrowserConfig::default();
        assert_eq!(config.unsupported_option(&custom()), None);

        config.proxy = net::ProxyConfig::All("http://proxy.test:8080".parse().unwrap());
        assert_eq!(
            config.unsupported_option(&custom()),
            Some(TransportOnlyOption::Proxy)
        );

        config.proxy = net::ProxyConfig::None;
        config.resolve = vec!["example.test=127.0.0.1".parse().unwrap()];
        assert_eq!(
            config.unsupported_option(&custom()),
            Some(TransportOnlyOption::Resolve)
        );

        config.resolve.clear();
        config.tls_ca = vec![
            net::TrustedCa::from_pem(include_bytes!(
                "../../../tests/fixtures/tls/loopback-127.0.0.1.crt.pem"
            ))
            .expect("test certificate"),
        ];
        assert_eq!(
            config.unsupported_option(&custom()),
            Some(TransportOnlyOption::TlsCa)
        );
    }
}
