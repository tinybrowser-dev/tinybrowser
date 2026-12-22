// https://fetch.spec.whatwg.org/#concept-request
// https://fetch.spec.whatwg.org/#concept-response

pub mod body;
pub mod cache;
pub mod dialer;

pub use dialer::{
    Admission, BodyStream, DialDelivery, DialOptions, Dialed, Dialer, StreamInput, Unlimited,
    read_body,
};

fn document_url(origin: &url::Origin) -> Option<Url> {
    net::origin_url(origin)
}

// https://w3c.github.io/webappsec-csp/#should-request-be-blocked-by-content-security-policy
// https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks
pub fn watch_redirects(request: &DialRequest, initiator: &url::Origin, outbound: &mut Request) {
    let csp = request.csp.clone();
    // https://www.w3.org/TR/mixed-content/#should-block-response — dials carry Destination::Document only for top-level navigations, which the algorithm exempts.
    let mixed_prohibits = request_restricts_mixed_content(request, initiator);
    // https://www.w3.org/TR/upgrade-insecure-requests/#upgrade-request — an upgradeable image or a UIR-upgraded request rewrites its insecure redirect hops instead of blocking them.
    let upgrade_redirects = (request.policy.kind() == DialKind::Image
        && !request.image_initiator.is_imageset())
        || csp
            .as_ref()
            .is_some_and(|gate| gate.upgrades_insecure_requests());
    if csp.is_none() && !mixed_prohibits {
        return;
    }
    let document_url = document_url(initiator).unwrap_or_else(net::about_blank);
    outbound.on_redirect = Some(Arc::new(move |next, redirects| {
        if let Some(csp) = &csp
            && !csp.allows(&document_url, next, redirects)
        {
            return net::RedirectDecision::Block { url: next.clone() };
        }
        if mixed_prohibits && !secure_context::is_potentially_trustworthy(next) {
            return if upgrade_redirects {
                net::RedirectDecision::Upgrade { url: next.clone() }
            } else {
                net::RedirectDecision::Block { url: next.clone() }
            };
        }
        net::RedirectDecision::Follow
    }));
}

pub use cache::{CacheDecision, HttpCache, Validators};

use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;
use std::sync::Arc;
use std::time::{Duration, Instant};

use net::{
    Destination, DialFailure, DialKind, DialOutcome, DialRequest, Navigation, ReferrerRequest,
    Request, RequestCache, ResponseBody, integrity_verifies, isomorphic_decode, isomorphic_encode,
};
use url::Url;

// https://fetch.spec.whatwg.org/#concept-response
#[derive(Clone)]
pub struct DialHead {
    status: u16,
    status_text: String,
    final_url: Url,
    final_method: net::Method,
    content_type: Option<String>,
    headers: Vec<(String, String)>,
    response_type: net::cors::ResponseType,
    crossed_origin: bool,
    redirect_count: u32,
    referrer: Option<Url>,
    cookies_stored: bool,
    // https://wicg.github.io/private-network-access/#ip-address-space
    address_space: net::AddressSpace,
    // https://fetch.spec.whatwg.org/#concept-filtered-response-opaque
    null_body: bool,
    upgraded_redirect: Option<Url>,
}

impl DialHead {
    // https://fetch.spec.whatwg.org/#concept-internal-response
    #[must_use]
    pub fn internal(response: &net::Response) -> Self {
        Self {
            status: response.status(),
            status_text: response.status_text().to_owned(),
            final_url: response.final_url().clone(),
            final_method: response.final_method().clone(),
            content_type: content_type_header(response.internal_headers().iter()),
            headers: internal_headers(response),
            response_type: response.response_type(),
            crossed_origin: response.crossed_origin(),
            redirect_count: response.redirect_count(),
            referrer: response.referrer().cloned(),
            cookies_stored: response.cookies_stored(),
            address_space: response.address_space(),
            null_body: false,
            upgraded_redirect: response.upgraded_redirect().cloned(),
        }
    }

    // https://fetch.spec.whatwg.org/#concept-filtered-response
    #[must_use]
    pub fn filtered(response: &net::Response) -> Self {
        let filtered = response.filtered();
        let visible = filtered.headers();
        let content_type = content_type_header(visible.iter().copied());
        let headers = visible
            .into_iter()
            .map(|(name, value)| (name.to_owned(), isomorphic_decode(value)))
            .collect();
        Self {
            status: filtered.status(),
            status_text: filtered.status_text().to_owned(),
            final_url: response.final_url().clone(),
            final_method: response.final_method().clone(),
            content_type,
            headers,
            response_type: filtered.response_type(),
            crossed_origin: response.crossed_origin(),
            redirect_count: if filtered.response_type().is_opaque() {
                0
            } else {
                response.redirect_count()
            },
            referrer: response.referrer().cloned(),
            cookies_stored: response.cookies_stored(),
            address_space: response.address_space(),
            null_body: filtered.response_type().is_opaque(),
            upgraded_redirect: response.upgraded_redirect().cloned(),
        }
    }

    #[must_use]
    pub fn null_body(&self) -> bool {
        self.null_body
    }

    // https://wicg.github.io/private-network-access/#ip-address-space
    #[must_use]
    pub fn address_space(&self) -> net::AddressSpace {
        self.address_space
    }

    #[must_use]
    pub fn for_policy(policy: net::RequestPolicy, response: &net::Response) -> Self {
        if policy.exposes_response() {
            Self::filtered(response)
        } else {
            Self::internal(response)
        }
    }

    #[must_use]
    pub fn status(&self) -> u16 {
        self.status
    }

    #[must_use]
    pub fn status_text(&self) -> &str {
        &self.status_text
    }

    #[must_use]
    pub fn final_url(&self) -> &Url {
        &self.final_url
    }

    #[must_use]
    pub fn headers(&self) -> &[(String, String)] {
        &self.headers
    }

    #[must_use]
    pub fn content_type(&self) -> Option<&str> {
        self.content_type.as_deref()
    }

    #[must_use]
    pub fn into_http_parts(self) -> (u16, Url, Option<String>, Vec<(String, String)>) {
        (self.status, self.final_url, self.content_type, self.headers)
    }

    #[must_use]
    pub fn into_outcome(self, body: ResponseBody) -> DialOutcome {
        DialOutcome {
            status: self.status,
            status_text: self.status_text,
            final_url: self.final_url,
            final_method: self.final_method,
            content_type: self.content_type,
            headers: self.headers,
            body,
            response_type: self.response_type,
            crossed_origin: self.crossed_origin,
            redirect_count: self.redirect_count,
            cookies_stored: self.cookies_stored,
            referrer: self.referrer,
            address_space: self.address_space,
            upgraded_redirect: self.upgraded_redirect,
        }
    }
}

// https://wicg.github.io/private-network-access/#integration-with-fetch
#[derive(Clone, Copy)]
pub struct Initiator<'a> {
    pub origin: &'a url::Origin,
    pub space: net::AddressSpace,
}

// https://www.w3.org/TR/mixed-content/#upgrade-algorithm — an upgradeable image request rewrites an http URL to https unless its host is an IP address.
// https://www.w3.org/TR/mixed-content/#should-block-fetch — dials carry Destination::Document only for top-level navigations, which the algorithm exempts; ancestor navigables are not consulted.
// https://www.w3.org/TR/mixed-content/#categorize-settings-object — only an https initiator restricts mixed content; http://127.0.0.1 and http://localhost are potentially trustworthy for secure contexts, not mixed-content-prohibiting contexts.
fn initiator_restricts_mixed_content(initiator: &url::Origin) -> bool {
    matches!(initiator, url::Origin::Tuple(scheme, _, _) if scheme == "https")
}

fn request_restricts_mixed_content(request: &DialRequest, initiator: &url::Origin) -> bool {
    if matches!(request.destination, Destination::Document { .. }) {
        return false;
    }
    if matches!(request.destination, Destination::Iframe)
        && let Some(ancestor) = request.ancestor_restricts_mixed_content
    {
        return ancestor;
    }
    initiator_restricts_mixed_content(initiator)
}

fn mixed_content_url(
    request: &DialRequest,
    initiator: &url::Origin,
    mut url: Url,
) -> Result<Url, DialFailure> {
    if !request_restricts_mixed_content(request, initiator)
        || secure_context::is_potentially_trustworthy(&url)
    {
        return Ok(url);
    }
    let upgradeable_image = request.policy.kind() == DialKind::Image
        && !request.image_initiator.is_imageset()
        && url.scheme() == "http"
        && !matches!(url.host(), Some(url::Host::Ipv4(_) | url::Host::Ipv6(_)));
    if upgradeable_image {
        if url.set_scheme("https").is_err() {
            return Err(DialFailure::Connect);
        }
        return Ok(url);
    }
    Err(DialFailure::Connect)
}

pub fn outbound_request<S: BuildHasher>(
    request: &DialRequest,
    initiator: Initiator<'_>,
    deadline: Instant,
    sheets: &HashMap<url::Origin, HashSet<Url, S>, S>,
) -> Result<Request, DialFailure> {
    let mut url = request.url.clone();
    let kind = request.policy.kind();
    // https://fetch.spec.whatwg.org/#forbidden-method
    if matches!(kind, DialKind::JsFetch | DialKind::Ping) && request.method.is_forbidden() {
        return Err(DialFailure::Connect);
    }
    url = mixed_content_url(request, initiator.origin, url)?;
    let cors = request.policy.cors();
    // https://fetch.spec.whatwg.org/#concept-headers-guard
    // https://w3c.github.io/webappsec-csp/#report-violation
    let page_no_cors =
        request.policy.exposes_response() && cors.mode == net::cors::RequestMode::NoCors;
    if page_no_cors && !net::cors::is_cors_safelisted_method(&request.method) {
        return Err(DialFailure::Connect);
    }
    let mut outbound = Request::new(request.method.clone(), url);
    // https://fetch.spec.whatwg.org/#http-redirect-fetch — a cross-origin internal redirect sets the request origin to a new opaque origin
    let cors_origin = if request.origin_tainted {
        url::Origin::new_opaque()
    } else {
        initiator.origin.clone()
    };
    // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks
    outbound.cors = cors.with_origin(cors_origin);
    if let Some(content_type) = &request.content_type {
        let content_type = isomorphic_encode(content_type).ok_or(DialFailure::Connect)?;
        // https://fetch.spec.whatwg.org/#dom-request
        // https://fetch.spec.whatwg.org/#concept-headers-guard
        if !page_no_cors
            || net::cors::is_no_cors_safelisted_request_header("content-type", &content_type)
        {
            outbound
                .headers
                .append("Content-Type", content_type)
                .map_err(|_| DialFailure::Connect)?;
        }
    }
    for (name, value) in &request.headers {
        let encoded = isomorphic_encode(value).ok_or(DialFailure::Connect)?;
        if net::cors::is_forbidden_request_header(name, &encoded) {
            continue;
        }
        if page_no_cors && !net::cors::is_no_cors_safelisted_request_header(name, &encoded) {
            continue;
        }
        outbound
            .headers
            .append(name, encoded)
            .map_err(|_| DialFailure::Connect)?;
    }
    // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
    cache_mode_headers(request, &mut outbound);
    let destination = request.destination;
    if kind == DialKind::FrameLoad {
        // https://fetch.spec.whatwg.org/#concept-main-fetch
        static_header(&mut outbound, "Accept", NAVIGATION_ACCEPT);
        // https://w3c.github.io/webappsec-cspee/#set-the-sec-required-csp-header
        if let Some(required) = &request.required_csp {
            static_header(&mut outbound, "Sec-Required-CSP", required);
        }
    }
    if destination.user_activated() {
        // https://w3c.github.io/webappsec-fetch-metadata/#sec-fetch-user-header
        static_header(&mut outbound, "Sec-Fetch-User", "?1");
    }
    if matches!(destination, Destination::Document { .. }) {
        color_scheme_hint(&mut outbound);
    }
    static_header(
        &mut outbound,
        "Sec-Fetch-Dest",
        sec_fetch_dest(destination, kind),
    );
    static_header(&mut outbound, "Sec-Fetch-Mode", cors.mode.as_str());
    if !request.body.is_empty() {
        outbound.body = Some(request.body.clone());
    }
    outbound.destination = destination;
    outbound.initiator_space = initiator.space;
    outbound.initiator = Some(initiator.origin.clone());
    outbound.deadline = Some(deadline);
    // https://fetch.spec.whatwg.org/#concept-request-referrer
    // https://w3c.github.io/webappsec-referrer-policy/#integration-with-css
    outbound.referrer = match &request.referrer {
        ReferrerRequest::Client { url } if url.origin() == *initiator.origin => {
            net::Referrer::Client(net::ReferrerClient {
                origin: initiator.origin.clone(),
                url: url.clone(),
            })
        }
        ReferrerRequest::Url(url) if referrer_authorized(url, initiator.origin, sheets) => {
            net::Referrer::Url(url.clone())
        }
        ReferrerRequest::NoReferrer | ReferrerRequest::Client { .. } | ReferrerRequest::Url(_) => {
            net::Referrer::NoReferrer
        }
    };
    outbound.referrer_policy = request.referrer_policy;
    outbound.same_site_cookie_policy = request.cookie_policy;
    outbound.partition_key.clone_from(&request.partition_key);
    outbound.cookie_header.clone_from(&request.cookie_header);
    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-ModifyHeaderInfo — extension header changes sit below the fetch header guard, so a no-cors request may carry a header the page cannot set
    outbound
        .headers
        .apply_modifications(&request.header_modifications)
        .map_err(|_| DialFailure::Connect)?;
    Ok(outbound)
}

pub const PAGE_FETCH_TIMEOUT: Duration = Duration::from_secs(30);

// https://fetch.spec.whatwg.org/#concept-request
#[must_use]
pub fn budget(request: &DialRequest) -> Duration {
    match request.timeout {
        net::RequestTimeout::PageDefault => PAGE_FETCH_TIMEOUT,
        net::RequestTimeout::At(timeout) => PAGE_FETCH_TIMEOUT.min(timeout),
    }
}

#[must_use]
pub fn dial_failure(error: &net::NetError) -> DialFailure {
    use net::{NetError, TransportError};
    match error {
        NetError::Transport(TransportError::Dns(_)) => DialFailure::Dns,
        NetError::Transport(TransportError::Capacity) => DialFailure::QueueFull,
        NetError::Transport(TransportError::Tls(_)) => DialFailure::Tls,
        NetError::Transport(TransportError::Timeout(_)) => DialFailure::Timeout,
        NetError::Transport(TransportError::BodyTooLarge) | NetError::RedirectLimit => {
            DialFailure::Limit
        }
        NetError::Transport(
            TransportError::Connect(_) | TransportError::Closed(_) | TransportError::Io(_),
        )
        | NetError::RejectedRequest
        | NetError::RedirectBlocked { .. }
        | NetError::Decode(_) => DialFailure::Connect,
    }
}

// https://w3c.github.io/webappsec-referrer-policy/#integration-with-css
#[must_use]
pub fn referrer_authorized<S: BuildHasher>(
    referrer: &Url,
    initiator: &url::Origin,
    sheets: &HashMap<url::Origin, HashSet<Url, S>, S>,
) -> bool {
    if referrer.origin() == *initiator {
        return true;
    }
    let Some(loaded) = sheets.get(initiator) else {
        return false;
    };
    let mut stripped = referrer.clone();
    stripped.set_fragment(None);
    loaded.contains(&stripped)
}

// https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
fn cache_mode_headers(request: &DialRequest, outbound: &mut Request) {
    let add = |outbound: &mut Request, name: &str, value: &str| {
        if net::combined_header_in(&request.headers, name).is_none() {
            static_header(outbound, name, value);
        }
    };
    match request.cache {
        RequestCache::NoCache => add(outbound, "Cache-Control", "max-age=0"),
        RequestCache::NoStore | RequestCache::Reload => {
            add(outbound, "Pragma", "no-cache");
            add(outbound, "Cache-Control", "no-cache");
        }
        RequestCache::Default | RequestCache::ForceCache | RequestCache::OnlyIfCached => {}
    }
}

// https://w3c.github.io/webappsec-fetch-metadata/#sec-fetch-dest-header
fn sec_fetch_dest(destination: Destination, kind: DialKind) -> &'static str {
    match destination {
        Destination::Document { .. } => "document",
        Destination::Iframe => "iframe",
        Destination::Subresource => match kind {
            DialKind::JsFetch | DialKind::Ping => "empty",
            DialKind::ClassicScript | DialKind::ModuleScript => "script",
            DialKind::Stylesheet => "style",
            DialKind::Image => "image",
            DialKind::Font => "font",
            DialKind::FrameLoad => "iframe",
            DialKind::CspReport => "report",
        },
    }
}

// https://wicg.github.io/user-preference-media-features-headers/#sec-ch-prefers-color-scheme
// https://wicg.github.io/ua-client-hints/#secure-transport
fn color_scheme_hint(request: &mut Request) {
    if secure_context::is_potentially_trustworthy(&request.url) {
        static_header(request, "Sec-CH-Prefers-Color-Scheme", "dark");
    }
}

// https://fetch.spec.whatwg.org/#concept-main-fetch
const NAVIGATION_ACCEPT: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,image/apng,*/*;q=0.8";

// https://www.w3.org/TR/upgrade-insecure-requests/#preference
// https://w3c.github.io/webappsec-fetch-metadata/
// https://wicg.github.io/ua-client-hints/#sec-ch-ua
// https://w3c.github.io/webappsec-secure-contexts/#is-url-trustworthy
#[must_use]
pub fn navigation_request(
    url: &Url,
    initiator: Option<&url::Origin>,
    deadline: Instant,
    navigation: Navigation,
) -> Request {
    let mut request = Request::new(net::Method::GET, url.clone());
    request.destination = navigation.destination();
    request.initiator = initiator.cloned();
    // https://html.spec.whatwg.org/multipage/links.html#downloading-hyperlinks — a download fetch is a no-cors subresource fetch, not a navigation.
    let download = navigation.is_download();
    request.cors = net::cors::CorsSettings {
        mode: if download {
            net::cors::RequestMode::NoCors
        } else {
            net::cors::RequestMode::Navigate
        },
        credentials: net::cors::CredentialsMode::Include,
        redirect: net::cors::RedirectMode::Follow,
        origin: initiator.cloned().unwrap_or_else(url::Origin::new_opaque),
    };
    request.deadline = Some(deadline);
    if !download {
        static_header(&mut request, "Upgrade-Insecure-Requests", "1");
        static_header(&mut request, "Accept", NAVIGATION_ACCEPT);
    }
    static_header(
        &mut request,
        "Sec-Fetch-Mode",
        if download { "no-cors" } else { "navigate" },
    );
    static_header(&mut request, "Sec-Fetch-Dest", navigation.sec_fetch_dest());
    if navigation.user_activated() {
        // https://w3c.github.io/webappsec-fetch-metadata/#sec-fetch-user-header
        static_header(&mut request, "Sec-Fetch-User", "?1");
    }
    color_scheme_hint(&mut request);
    request
}

// https://fetch.spec.whatwg.org/#concept-main-fetch
#[must_use]
pub fn integrity_ok(request: &DialRequest, outcome: &DialOutcome) -> bool {
    let Some(integrity) = request.integrity.as_deref() else {
        return true;
    };
    match &outcome.body {
        ResponseBody::Bytes(body) => {
            !outcome.response_type.is_opaque() && integrity_verifies(integrity, body)
        }
        ResponseBody::Undecodable | ResponseBody::Streamed(_) => false,
    }
}

// https://www.rfc-editor.org/rfc/rfc9111#section-4.1
#[must_use]
pub fn sent_headers(request: &Request) -> Vec<(String, String)> {
    request
        .headers
        .iter()
        .map(|(name, value)| (name.to_owned(), isomorphic_decode(value)))
        .collect()
}

fn static_header(request: &mut Request, name: &str, value: &str) {
    request
        .headers
        .append(name, value)
        .unwrap_or_else(|_| panic!("{name}: {value:?} is not a header value"));
}

// https://fetch.spec.whatwg.org/#concept-header-list-get-decode-split
// https://infra.spec.whatwg.org/#isomorphic-decode
// https://fetch.spec.whatwg.org/#concept-header-extract-mime-type
fn content_type_header<'a>(headers: impl Iterator<Item = (&'a str, &'a [u8])>) -> Option<String> {
    let values: Vec<String> = headers
        .filter(|(name, _)| name.eq_ignore_ascii_case("content-type"))
        .map(|(_, value)| isomorphic_decode(value))
        .collect();
    net::combined_header(values.iter().map(String::as_str))
}

// https://fetch.spec.whatwg.org/#forbidden-response-header-name
fn internal_headers(response: &net::Response) -> Vec<(String, String)> {
    response
        .internal_headers()
        .iter()
        .filter(|(name, _)| !net::cors::is_forbidden_response_header(name))
        .map(|(name, value)| (name.to_owned(), isomorphic_decode(value)))
        .collect()
}
