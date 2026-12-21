use http::{HeaderMap, HeaderValue, Request, StatusCode, header};
use url::{Host, Url};

use crate::{Response, text};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum GuardRejection {
    NonLoopbackHost,
    Origin,
    BrowserFetchMetadata,
}

impl GuardRejection {
    pub(crate) const fn message(self) -> &'static str {
        match self {
            Self::NonLoopbackHost => "non-loopback Host header rejected",
            Self::Origin => "Origin header rejected",
            Self::BrowserFetchMetadata => "Sec-Fetch-* header rejected",
        }
    }

    // https://w3c.github.io/webdriver/#dfn-send-a-response
    pub(crate) fn response(self) -> Response {
        let mut response = text(StatusCode::FORBIDDEN, self.message());
        response
            .headers_mut()
            .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
        response
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/devtools_http_handler.cc
pub(crate) struct LoopbackGuard;

impl LoopbackGuard {
    pub(crate) fn check<B>(request: &Request<B>) -> Result<(), GuardRejection> {
        if !is_loopback_host(request) {
            return Err(GuardRejection::NonLoopbackHost);
        }
        if request.headers().contains_key(header::ORIGIN) {
            return Err(GuardRejection::Origin);
        }
        if has_browser_fetch_metadata(request.headers()) {
            return Err(GuardRejection::BrowserFetchMetadata);
        }
        Ok(())
    }
}

// https://www.rfc-editor.org/rfc/rfc9110#section-7.2
fn is_loopback_host<B>(request: &Request<B>) -> bool {
    let authority = match request.headers().get(header::HOST) {
        Some(value) => value.to_str().ok(),
        None => request.uri().authority().map(http::uri::Authority::as_str),
    };
    authority.is_some_and(is_loopback_authority)
}

// https://url.spec.whatwg.org/#host-parsing
fn is_loopback_authority(authority: &str) -> bool {
    if authority.is_empty() || authority.contains(['/', '\\', '?', '#', '@']) {
        return false;
    }
    let Ok(url) = Url::parse(&format!("http://{authority}/")) else {
        return false;
    };
    match url.host() {
        Some(Host::Domain(domain)) => domain == "localhost",
        Some(Host::Ipv4(address)) => address.is_loopback(),
        Some(Host::Ipv6(address)) => address.is_loopback(),
        None => false,
    }
}

// https://w3c.github.io/webappsec-fetch-metadata/#sec-fetch-site-header
fn has_browser_fetch_metadata(headers: &HeaderMap) -> bool {
    let value = |name: &str| {
        headers
            .get(name)
            .map(|value| value.to_str().map_or_default(str::trim))
    };
    if headers.contains_key("sec-fetch-user") {
        return true;
    }
    if value("sec-fetch-site").is_some_and(|site| site != "none") {
        return true;
    }
    if value("sec-fetch-mode").is_some_and(|mode| !matches!(mode, "cors" | "websocket")) {
        return true;
    }
    value("sec-fetch-dest").is_some_and(|dest| dest != "empty")
}

#[cfg(test)]
mod tests {
    use http::Request;
    use serde_json::Value;

    use super::{GuardRejection, LoopbackGuard};

    const VECTORS: &str = include_str!("../testdata/loopback-guard.json");

    fn expected(name: &str) -> Option<Result<(), GuardRejection>> {
        match name {
            "allow" => Some(Ok(())),
            "host" => Some(Err(GuardRejection::NonLoopbackHost)),
            "origin" => Some(Err(GuardRejection::Origin)),
            "fetch-metadata" => Some(Err(GuardRejection::BrowserFetchMetadata)),
            _ => None,
        }
    }

    #[test]
    fn the_guard_matches_the_shared_vectors() {
        let vectors: Value = serde_json::from_str(VECTORS).expect("vectors parse");
        let cases = vectors["cases"].as_array().expect("cases");
        assert_ne!(cases.as_slice(), &[] as &[Value]);
        for case in cases {
            let mut builder = Request::builder().uri("/");
            if let Some(host) = case["host"].as_str() {
                builder = builder.header("host", host);
            }
            for (name, value) in case["headers"].as_object().expect("headers") {
                builder = builder.header(name, value.as_str().expect("header value"));
            }
            let request = builder.body(()).expect("request");
            let want =
                expected(case["expect"].as_str().expect("expect")).expect("known expectation");
            assert_eq!(LoopbackGuard::check(&request), want, "{case}");
        }
    }
}
