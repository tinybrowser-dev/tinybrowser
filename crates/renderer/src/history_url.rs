use url::Url;

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#can-have-its-url-rewritten — Chromium registers chrome-extension as a standard scheme, so CanChangeToUrlForHistoryApi lets an extension page rewrite its path and query.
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
    if target.scheme() == web_origin::EXTENSION_SCHEME {
        return true;
    }
    if target.scheme() == "file" {
        return document_url.path() == target.path();
    }
    document_url.path() == target.path() && document_url.query() == target.query()
}
