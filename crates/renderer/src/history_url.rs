use url::Url;

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#can-have-its-url-rewritten
#[must_use]
pub fn can_have_url_rewritten(document_url: &Url, target: &Url) -> bool {
    if document_url.scheme() != target.scheme()
        || document_url.username() != target.username()
        || document_url.password() != target.password()
        || document_url.host() != target.host()
        || document_url.port() != target.port()
    {
        return false;
    }
    if matches!(target.scheme(), "http" | "https") {
        return true;
    }
    if target.scheme() == "file" {
        return document_url.path() == target.path();
    }
    document_url.path() == target.path() && document_url.query() == target.query()
}

#[cfg(test)]
mod tests {
    use super::can_have_url_rewritten;
    use url::Url;

    fn url(spec: &str) -> Url {
        Url::parse(spec).expect("url")
    }

    #[test]
    fn rewrite_table_matches_the_spec_examples() {
        let cases = [
            (
                "https://example.com/home",
                "https://example.com/home#about",
                true,
            ),
            (
                "https://example.com/home",
                "https://example.com/home?page=shop",
                true,
            ),
            ("https://example.com/home", "https://example.com/shop", true),
            (
                "https://example.com/home",
                "https://user:pass@example.com/home",
                false,
            ),
            ("https://example.com/home", "http://example.com/home", false),
            ("file:///path/to/x", "file:///path/to/x#hash", true),
            ("file:///path/to/x", "file:///path/to/x?search", true),
            ("file:///path/to/x", "file:///path/to/y", false),
            ("about:blank", "about:blank#hash", true),
            ("about:blank", "about:blank?search", false),
            ("about:blank", "about:srcdoc", false),
            ("data:text/html,foo", "data:text/html,foo#hash", true),
            ("data:text/html,foo", "data:text/html,foo?search", false),
            ("data:text/html,foo", "data:text/html,bar", false),
            ("data:text/html,foo", "data:bar", false),
        ];
        for (document, target, expected) in cases {
            assert_eq!(
                can_have_url_rewritten(&url(document), &url(target)),
                expected,
                "{document} -> {target}"
            );
        }
    }

    #[test]
    fn a_blank_document_with_an_inherited_origin_takes_a_fragment() {
        let blank = url("about:blank");
        assert!(can_have_url_rewritten(&blank, &url("about:blank#a")));
        assert!(!can_have_url_rewritten(
            &blank,
            &url("https://example.com/")
        ));
        let srcdoc = url("about:srcdoc");
        assert!(can_have_url_rewritten(&srcdoc, &url("about:srcdoc#a")));
    }

    #[test]
    fn blob_urls_take_only_a_fragment() {
        let blob = url("blob:https://example.com/1d0e");
        assert!(can_have_url_rewritten(
            &blob,
            &url("blob:https://example.com/1d0e#a")
        ));
        assert!(!can_have_url_rewritten(
            &blob,
            &url("blob:https://example.com/2f1a")
        ));
        assert!(!can_have_url_rewritten(&url("https://example.com/"), &blob));
    }
}
