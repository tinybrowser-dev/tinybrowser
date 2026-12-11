use std::fmt;
use std::str::FromStr;

use http::header::HeaderValue;

use crate::protocol::basic_authorization;

// https://w3c.github.io/webdriver-bidi/#user-context-to-proxy-configuration-map
#[derive(Clone, Debug, Default)]
pub enum ProxyConfig {
    #[default]
    None,
    All(Proxy),
    Rules(Box<ProxyRules>),
}

#[derive(Clone)]
pub struct Proxy {
    destination: http::Uri,
    auth: Option<HeaderValue>,
}

impl Proxy {
    #[must_use]
    pub fn destination(&self) -> &http::Uri {
        &self.destination
    }

    #[must_use]
    pub fn authorization(&self) -> Option<&HeaderValue> {
        self.auth.as_ref()
    }
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("proxy URI must be an http:// HTTP CONNECT authority")]
pub struct InvalidProxy;

impl FromStr for Proxy {
    type Err = InvalidProxy;

    fn from_str(proxy: &str) -> Result<Self, Self::Err> {
        let url = url::Url::parse(proxy).map_err(|_| InvalidProxy)?;
        if url.scheme() != "http" {
            return Err(InvalidProxy);
        }
        if url.path() != "/" || url.query().is_some() || url.fragment().is_some() {
            return Err(InvalidProxy);
        }
        let host = url.host_str().ok_or(InvalidProxy)?;
        if url.password().is_some() && url.username().is_empty() {
            return Err(InvalidProxy);
        }
        let port = url.port().unwrap_or(80);
        let destination = http::Uri::builder()
            .scheme("http")
            .authority(format!("{host}:{port}"))
            .path_and_query("/")
            .build()
            .map_err(|_| InvalidProxy)?;
        let auth = if url.username().is_empty() {
            None
        } else {
            let username = percent_encoding::percent_decode_str(url.username())
                .decode_utf8()
                .map_err(|_| InvalidProxy)?;
            let password = url
                .password()
                .map(|password| {
                    percent_encoding::percent_decode_str(password)
                        .decode_utf8()
                        .map_err(|_| InvalidProxy)
                })
                .transpose()?
                .unwrap_or_default();
            let mut value = HeaderValue::from_str(&basic_authorization(&username, &password))
                .map_err(|_| InvalidProxy)?;
            value.set_sensitive(true);
            Some(value)
        };
        Ok(Self { destination, auth })
    }
}

impl fmt::Debug for Proxy {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("Proxy")
            .field("destination", &self.destination)
            .field("has_auth", &self.auth.is_some())
            .finish()
    }
}

// https://www.rfc-editor.org/rfc/rfc1928
// https://www.openssh.com/txt/socks4.protocol
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SocksVersion {
    V4,
    V5,
}

#[derive(Clone, Debug)]
pub struct SocksProxy {
    destination: http::Uri,
    version: SocksVersion,
}

impl SocksProxy {
    #[must_use]
    pub fn destination(&self) -> &http::Uri {
        &self.destination
    }

    #[must_use]
    pub fn version(&self) -> SocksVersion {
        self.version
    }
}

impl SocksProxy {
    // https://w3c.github.io/webdriver/#dfn-socksproxy
    pub fn new(authority: &str, version: SocksVersion) -> Result<Self, InvalidProxy> {
        let url = url::Url::parse(&format!("http://{authority}")).map_err(|_| InvalidProxy)?;
        if url.path() != "/" || url.query().is_some() || !url.username().is_empty() {
            return Err(InvalidProxy);
        }
        let host = url.host_str().ok_or(InvalidProxy)?;
        let port = url.port().unwrap_or(1080);
        let destination = http::Uri::builder()
            .scheme("http")
            .authority(format!("{host}:{port}"))
            .path_and_query("/")
            .build()
            .map_err(|_| InvalidProxy)?;
        Ok(Self {
            destination,
            version,
        })
    }
}

// https://w3c.github.io/webdriver/#proxy
#[derive(Clone, Debug, Default)]
pub struct ProxyRules {
    pub http: Option<Proxy>,
    pub https: Option<Proxy>,
    pub socks: Option<SocksProxy>,
    pub bypass: Vec<String>,
}

impl ProxyRules {
    #[must_use]
    pub fn all(proxy: Proxy) -> Self {
        Self {
            http: Some(proxy.clone()),
            https: Some(proxy),
            socks: None,
            bypass: Vec::new(),
        }
    }

    #[cfg(feature = "native")]
    pub(crate) fn is_empty(&self) -> bool {
        self.http.is_none() && self.https.is_none() && self.socks.is_none()
    }

    // https://w3c.github.io/webdriver/#dfn-noproxy
    #[cfg(feature = "native")]
    pub(crate) fn bypasses(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.').to_ascii_lowercase();
        let host = host
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
            .unwrap_or(&host);
        self.bypass.iter().any(|entry| {
            let entry = entry.trim().to_ascii_lowercase();
            let entry = entry
                .strip_prefix('[')
                .and_then(|rest| rest.strip_suffix(']'))
                .unwrap_or(&entry);
            if entry == "*" {
                return true;
            }
            let suffix = entry.strip_prefix('*').unwrap_or(entry);
            match suffix.strip_prefix('.') {
                Some(domain) => host == domain || host.ends_with(suffix),
                None => host == suffix,
            }
        })
    }
}

#[cfg(feature = "native")]
#[derive(Clone)]
pub struct TrustedCa(native_tls::Certificate);

#[cfg(feature = "native")]
#[derive(Debug, thiserror::Error)]
#[error("invalid certificate authority: {0}")]
pub struct InvalidCa(#[source] native_tls::Error);

#[cfg(feature = "native")]
impl TrustedCa {
    pub fn from_pem(pem: &[u8]) -> Result<Self, InvalidCa> {
        native_tls::Certificate::from_pem(pem)
            .map(Self)
            .map_err(InvalidCa)
    }

    pub(crate) fn native(&self) -> native_tls::Certificate {
        self.0.clone()
    }
}

#[cfg(not(feature = "native"))]
#[derive(Clone, Debug)]
pub struct TrustedCa;

#[cfg(not(feature = "native"))]
#[derive(Clone, Debug, thiserror::Error)]
#[error("invalid certificate authority")]
pub struct InvalidCa;

#[cfg(not(feature = "native"))]
impl TrustedCa {
    pub fn from_pem(pem: &[u8]) -> Result<Self, InvalidCa> {
        let text = std::str::from_utf8(pem).map_err(|_| InvalidCa)?;
        if !text.contains("-----BEGIN CERTIFICATE-----") {
            return Err(InvalidCa);
        }
        Ok(Self)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
#[error("resolve spec {0:?} must be PATTERN=IPv4 or PATTERN=fail")]
pub struct InvalidResolveRule(Box<str>);

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ResolveRule {
    pub(crate) pattern: Box<str>,
    pub(crate) target: Target,
}

impl FromStr for ResolveRule {
    type Err = InvalidResolveRule;

    fn from_str(spec: &str) -> Result<Self, Self::Err> {
        let Some((pattern, addr)) = spec.split_once('=') else {
            return Err(InvalidResolveRule(spec.into()));
        };
        if pattern.is_empty() || addr.is_empty() {
            return Err(InvalidResolveRule(spec.into()));
        }
        let pattern = pattern.to_ascii_lowercase().into_boxed_str();
        let target = if addr.eq_ignore_ascii_case("fail") {
            Target::Fail
        } else {
            let ip = addr
                .parse::<std::net::Ipv4Addr>()
                .map_err(|_| InvalidResolveRule(spec.into()))?;
            Target::Addr(ip)
        };
        Ok(Self { pattern, target })
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Target {
    Addr(std::net::Ipv4Addr),
    Fail,
}

#[cfg(feature = "native")]
impl fmt::Debug for TrustedCa {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("TrustedCa")
    }
}

#[cfg(test)]
mod tests {
    use super::{InvalidProxy, Proxy, ProxyConfig, ProxyRules};

    #[test]
    fn a_proxy_requires_an_http_authority() {
        for spec in ["https://proxy.test", "http://proxy.test/path", "proxy.test"] {
            assert!(
                spec.parse::<Proxy>().is_err(),
                "{spec} must not parse as a proxy"
            );
        }
        assert_eq!(
            "http://proxy.test:8080"
                .parse::<Proxy>()
                .unwrap()
                .destination,
            "http://proxy.test:8080/".parse::<http::Uri>().unwrap()
        );
    }

    #[test]
    fn proxy_userinfo_becomes_basic_authorization() {
        let proxy = "http://user:pass@proxy.test"
            .parse::<Proxy>()
            .expect("proxy");
        assert_eq!(
            proxy.auth.unwrap(),
            http::HeaderValue::from_static("Basic dXNlcjpwYXNz")
        );
    }

    #[test]
    fn an_unparseable_proxy_reports_the_shared_error() {
        assert_eq!(
            "ftp://proxy.test".parse::<Proxy>().unwrap_err(),
            InvalidProxy
        );
    }

    #[test]
    fn a_proxy_config_is_empty_until_a_rule_exists() {
        assert!(ProxyRules::default().is_empty());
        assert!(!matches!(
            ProxyConfig::All("http://p.test".parse().unwrap()),
            ProxyConfig::None
        ));
    }
}
