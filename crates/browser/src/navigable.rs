// https://url.spec.whatwg.org/#concept-url
// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate

use std::fmt;
use std::ops::Deref;

use url::Url;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct NavigableUrl(Url);

impl NavigableUrl {
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate — UA-defined navigable scheme set
    pub fn from_url(url: Url) -> Result<Self, Url> {
        if supported_navigation_scheme(&url) {
            Ok(Self(url))
        } else {
            Err(url)
        }
    }

    // https://url.spec.whatwg.org/#concept-url-parser
    #[must_use]
    pub fn parse(spec: &str) -> Option<Self> {
        Self::from_url(Url::parse(spec).ok()?).ok()
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#about:blank
    #[must_use]
    pub fn about_blank() -> Self {
        Self::from_url(net::about_blank()).expect("about:blank is navigable")
    }

    #[must_use]
    pub fn as_url(&self) -> &Url {
        &self.0
    }

    #[must_use]
    pub fn into_url(self) -> Url {
        self.0
    }
}

impl Deref for NavigableUrl {
    type Target = Url;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl fmt::Display for NavigableUrl {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate — UA-defined navigable scheme set
fn supported_navigation_scheme(url: &Url) -> bool {
    matches!(
        url.scheme(),
        "http" | "https" | "data" | "blob" | web_origin::EXTENSION_SCHEME
    ) || (url.scheme() == "about" && url.path() == "blank")
}

#[cfg(test)]
mod tests {
    use super::NavigableUrl;

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate — UA-defined navigable scheme set
    #[test]
    fn only_a_navigable_scheme_constructs() {
        assert!(NavigableUrl::parse("https://example.test/page#fragment").is_some());
        assert!(NavigableUrl::parse("data:text/html,x").is_some());
        assert!(NavigableUrl::parse("about:blank").is_some());
        assert!(NavigableUrl::parse("javascript:alert(1)").is_none());
        assert!(NavigableUrl::parse("about:config").is_none());
        assert!(NavigableUrl::parse("mailto:person@example.test").is_none());
    }
}
