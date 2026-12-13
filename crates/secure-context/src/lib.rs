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

#[cfg(test)]
mod tests {
    use super::{CreatorContext, is_potentially_trustworthy, is_secure_environment};
    use url::Url;

    fn url(value: &str) -> Url {
        Url::parse(value).expect("url")
    }

    fn trustworthy(value: &str) -> bool {
        is_potentially_trustworthy(&url(value))
    }

    #[test]
    fn local_documents_without_an_http_response_are_trustworthy() {
        assert!(trustworthy("about:srcdoc"));
        assert!(trustworthy("file:///tmp/page.html"));
        assert!(trustworthy("blob:https://example.com/uuid"));
        assert!(trustworthy("blob:http://localhost/uuid"));
        assert!(trustworthy("blob:file:///tmp/page.html"));
    }

    #[test]
    fn a_data_url_is_trustworthy_but_never_a_secure_environment() {
        // https://w3c.github.io/webappsec-secure-contexts/#is-url-trustworthy
        assert!(trustworthy("data:,x"));
        assert!(!is_secure_environment(
            &url("data:,x"),
            CreatorContext::None
        ));
        assert!(!is_secure_environment(
            &url("data:,x"),
            CreatorContext::Secure
        ));
    }

    #[test]
    fn an_environment_is_secure_only_inside_a_secure_creator() {
        assert!(is_secure_environment(
            &url("https://a.test/"),
            CreatorContext::None
        ));
        assert!(is_secure_environment(
            &url("https://a.test/"),
            CreatorContext::Secure
        ));
        assert!(!is_secure_environment(
            &url("https://a.test/"),
            CreatorContext::Insecure
        ));
        assert!(!is_secure_environment(
            &url("http://a.test/"),
            CreatorContext::None
        ));
        assert!(is_secure_environment(
            &url("http://localhost/"),
            CreatorContext::None
        ));
    }

    #[test]
    fn a_blob_url_answers_for_its_creator() {
        // https://url.spec.whatwg.org/#origin
        assert!(!trustworthy("blob:data:,x"));
        assert!(!trustworthy("blob:http://a.test/uuid"));
    }

    #[test]
    fn trustworthy_hosts_table() {
        // https://w3c.github.io/webappsec-secure-contexts/#is-origin-trustworthy
        let cases = [
            ("https://a.test/", true),
            ("wss://a.test/socket", true),
            ("http://a.test/", false),
            ("ws://a.test/socket", false),
            ("http://localhost/", true),
            ("http://localhost./", true),
            ("http://app.localhost/", true),
            ("http://app.localhost./", true),
            ("http://notlocalhost/", false),
            ("http://127.0.0.1/", true),
            ("http://127.0.0.2/", true),
            ("http://[::1]/", true),
            ("http://[2001:db8::1]/", false),
            ("about:blank", true),
            ("about:srcdoc", true),
            ("about:config", false),
            ("blob:https://a.test/uuid", true),
            ("blob:http://a.test/uuid", false),
        ];
        for (spec, expected) in cases {
            assert_eq!(trustworthy(spec), expected, "{spec}");
        }
    }

    #[test]
    fn about_config_is_neither_trustworthy_nor_a_secure_environment() {
        // https://w3c.github.io/webappsec-secure-contexts/#is-url-trustworthy
        assert!(!trustworthy("about:config"));
        assert!(!is_secure_environment(
            &url("about:config"),
            CreatorContext::None
        ));
        assert!(is_secure_environment(
            &url("about:blank"),
            CreatorContext::None
        ));
    }
}
