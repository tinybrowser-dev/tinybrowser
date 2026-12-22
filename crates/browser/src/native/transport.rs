use std::sync::Arc;

use net::{NativeOptions, Transport};

use crate::config::BrowserConfig;
use crate::network::{ConfigurableTransport, TransportConfig, TransportOverrides};

struct NativeTransport(NativeOptions);

impl ConfigurableTransport for NativeTransport {
    fn build(&self, overrides: &TransportOverrides) -> Arc<dyn Transport> {
        let mut options = self.0.clone();
        if let Some(accept) = overrides.accept_insecure_certs {
            options.accept_invalid_certs = accept;
        }
        if let Some(proxy) = &overrides.proxy {
            options.proxy = net::ProxyConfig::Rules(Box::new(proxy.clone()));
        }
        net::native_transport(&options)
    }
}

impl TransportConfig {
    #[must_use]
    pub fn native(options: NativeOptions) -> Self {
        Self::Configurable(Arc::new(NativeTransport(options)))
    }
}

impl BrowserConfig {
    #[must_use]
    pub fn native_transport(&self) -> TransportConfig {
        TransportConfig::native(NativeOptions {
            proxy: self.proxy.clone(),
            accept_invalid_certs: false,
            resolve: self.resolve.clone(),
            tls_cas: self.tls_ca.clone(),
        })
    }
}
