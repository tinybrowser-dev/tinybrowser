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
