// https://url.spec.whatwg.org/#origin — `url::Url::origin` returns an opaque origin for every scheme it does not know. A browser that serves chrome-extension resources from its own store gives that scheme a tuple origin, so every place that derives, serializes or parses an origin goes through this module.
pub const EXTENSION_SCHEME: &str = "chrome-extension";

// https://url.spec.whatwg.org/#origin
#[must_use]
pub fn from_url(url: &url::Url) -> url::Origin {
    if url.scheme() != EXTENSION_SCHEME {
        return url.origin();
    }
    let Some(host) = url.host_str() else {
        return url::Origin::new_opaque();
    };
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/extension_id.h — the id alphabet is lowercase; the non-special URL parser keeps the case it was given
    url::Origin::Tuple(
        EXTENSION_SCHEME.to_owned(),
        url::Host::Domain(host.to_ascii_lowercase()),
        0,
    )
}

// https://url.spec.whatwg.org/#serialize-an-origin
#[must_use]
pub fn serialize(origin: &url::Origin) -> String {
    match origin {
        url::Origin::Tuple(scheme, host, 0) if scheme == EXTENSION_SCHEME => {
            format!("{scheme}://{host}")
        }
        url::Origin::Tuple(..) | url::Origin::Opaque(_) => origin.ascii_serialization(),
    }
}

// https://url.spec.whatwg.org/#concept-url-origin
#[must_use]
pub fn parse(spec: &str) -> Option<url::Origin> {
    let url = url::Url::parse(spec).ok()?;
    if url.scheme() != EXTENSION_SCHEME {
        return Some(url.origin());
    }
    let canonical = url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && matches!(url.path(), "" | "/");
    canonical.then(|| from_url(&url))
}

#[cfg(test)]
mod tests {
    use super::{EXTENSION_SCHEME, from_url, parse, serialize};
    use url::Url;

    fn url(spec: &str) -> Url {
        Url::parse(spec).expect("url")
    }

    #[test]
    fn the_extension_scheme_is_the_one_non_special_tuple_origin() {
        let origin = from_url(&url(
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/page.html",
        ));
        assert!(matches!(origin, url::Origin::Tuple(..)));
        assert_eq!(
            serialize(&origin),
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop"
        );
        assert_eq!(
            origin,
            from_url(&url(
                "CHROME-EXTENSION://ABCDEFGHIJKLMNOPABCDEFGHIJKLMNOP/other"
            )),
            "an id is case-insensitive"
        );
    }

    #[test]
    fn other_schemes_keep_the_whatwg_origin() {
        assert_eq!(
            from_url(&url("https://www.example.test/a")),
            url("https://www.example.test/").origin()
        );
        assert_eq!(
            serialize(&url("https://www.example.test/").origin()),
            "https://www.example.test"
        );
        assert!(matches!(
            from_url(&url("about:blank")),
            url::Origin::Opaque(_)
        ));
        assert!(matches!(
            from_url(&url("file:///tmp/x")),
            url::Origin::Opaque(_)
        ));
    }

    #[test]
    fn an_extension_origin_round_trips_through_its_serialization() {
        let origin = from_url(&url(
            "chrome-extension://abcdefghijklmnopabcdefghijklmnop/page.html",
        ));
        assert_eq!(parse(&serialize(&origin)), Some(origin.clone()));
        assert_eq!(parse("null"), None);
        assert_eq!(
            parse("chrome-extension://abcdefghijklmnopabcdefghijklmnop/"),
            Some(origin)
        );
        assert!(parse("chrome-extension://abcdefghijklmnopabcdefghijklmnop:99").is_none());
        assert!(parse("chrome-extension://abcdefghijklmnopabcdefghijklmnop/a").is_none());
        assert!(parse("chrome-extension://user@abcdefghijklmnopabcdefghijklmnop").is_none());
    }

    #[test]
    fn the_scheme_constant_names_the_extension_url_scheme() {
        assert_eq!(
            url(&format!("{EXTENSION_SCHEME}://id/")).scheme(),
            EXTENSION_SCHEME
        );
    }
}
