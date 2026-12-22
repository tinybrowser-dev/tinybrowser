// https://w3c.github.io/webappsec-secure-contexts/#is-url-trustworthy

use url::{Host, Origin, Url};

// https://w3c.github.io/webappsec-secure-contexts/#is-url-trustworthy
#[must_use]
pub fn is_potentially_trustworthy(url: &Url) -> bool {
    match url.scheme() {
        "about" => matches!(url.path(), "blank" | "srcdoc"),
        // https://source.chromium.org/chromium/chromium/src/+/main:url/url_util.cc — an extension page is a secure context
        "data" | "file" | "chrome-extension" => true,
        "blob" => is_trustworthy_origin(&url.origin()) || blob_creator_is_file(url),
        _ => is_trustworthy_origin(&url.origin()),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CreatorContext {
    None,
    Secure,
    Insecure,
}

// https://html.spec.whatwg.org/multipage/webappapis.html#secure-contexts
#[must_use]
pub fn is_secure_environment(url: &Url, creator: CreatorContext) -> bool {
    if url.scheme() == "data" {
        return false;
    }
    if !is_potentially_trustworthy(url) {
        return false;
    }
    match creator {
        CreatorContext::None | CreatorContext::Secure => true,
        CreatorContext::Insecure => false,
    }
}

// https://w3c.github.io/webappsec-secure-contexts/#is-origin-trustworthy
#[must_use]
pub fn is_potentially_trustworthy_origin(origin: &Origin) -> bool {
    is_trustworthy_origin(origin)
}

// https://w3c.github.io/webappsec-secure-contexts/#is-origin-trustworthy
fn is_trustworthy_origin(origin: &Origin) -> bool {
    let Origin::Tuple(scheme, host, _) = origin else {
        return false;
    };
    matches!(scheme.as_str(), "https" | "wss") || is_localhost_host(host)
}

// https://w3c.github.io/webappsec-secure-contexts/#is-origin-trustworthy
#[must_use]
pub fn is_localhost(url: &Url) -> bool {
    let Origin::Tuple(_, host, _) = url.origin() else {
        return false;
    };
    is_localhost_host(&host)
}

// https://w3c.github.io/webappsec-secure-contexts/#is-origin-trustworthy
fn is_localhost_host(host: &Host<String>) -> bool {
    match host {
        Host::Ipv4(address) => address.is_loopback(),
        Host::Ipv6(address) => address.is_loopback(),
        Host::Domain(host) => {
            let host = host.trim_end_matches('.').to_ascii_lowercase();
            host == "localhost" || host.ends_with(".localhost")
        }
    }
}

fn blob_creator_is_file(url: &Url) -> bool {
    url.as_str()
        .strip_prefix("blob:")
        .and_then(|inner| Url::parse(inner).ok())
        .is_some_and(|inner| inner.scheme() == "file")
}
