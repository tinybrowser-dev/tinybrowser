use rt::SyncMutex;
use std::borrow::Cow;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, MutexGuard};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use crate::Destination;
use crate::cache::{CacheRequest, HttpCache, Lookup, Received, SharedRecording};
use crate::error::{NetError, TimeoutKind, TransportError};
use crate::fetch::RequestCache;
use crate::protocol::{HeaderMap, Method, basic_authorization};
use crate::referrer::{Referrer, ReferrerPolicy, determine_referrer};
use crate::transport::{
    CallBudget, ConnectionScope, HopBudget, NetworkPartition, Transport, WireBody, WireRequest,
    WireResponse,
};
use async_compression::tokio::bufread::{BrotliDecoder, DeflateDecoder, GzipDecoder, ZlibDecoder};
use bytes::Bytes;
use cookies::{
    CookieJar, CookieOp, InitiatorKind, MethodSafety, RedirectContext, RetrievalKind,
    SameSiteCookiePolicy, Site,
};
use http::header::{self, HeaderName, HeaderValue};
use http_body::Body as _;
use percent_encoding::percent_decode_str;
use rt::Clock;
use tokio::io::{AsyncBufReadExt as _, AsyncRead, AsyncReadExt as _, BufReader, ReadBuf};
use url::Url;

const DEFAULT_MAX_REDIRECTS: u32 = 20;

#[derive(Clone)]
pub struct AgentOptions {
    pub identity: crate::ValidIdentity,
    pub timeout_global: Option<Duration>,
    pub timeout_per_call: Option<Duration>,
    pub max_redirects: u32,
    pub clock: Clock,
    pub cookie_jar: Option<Arc<SyncMutex<CookieJar>>>,
    pub cache_cleared: Option<crate::cache::CacheCleared>,
}

impl std::fmt::Debug for AgentOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AgentOptions")
            .field("timeout_global", &self.timeout_global)
            .field("timeout_per_call", &self.timeout_per_call)
            .field("max_redirects", &self.max_redirects)
            .finish_non_exhaustive()
    }
}

impl Default for AgentOptions {
    fn default() -> Self {
        Self {
            identity: crate::ValidIdentity::default(),
            timeout_global: None,
            timeout_per_call: None,
            max_redirects: DEFAULT_MAX_REDIRECTS,
            clock: Clock::default(),
            cookie_jar: None,
            cache_cleared: None,
        }
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setExtraHTTPHeaders
#[derive(Clone, Debug, Default)]
pub struct RequestOverrides {
    pub identity: Option<crate::ValidIdentity>,
    pub extra_headers: Vec<(HeaderName, HeaderValue)>,
}

impl RequestOverrides {
    fn selected_identity<'a>(
        &'a self,
        default: &'a crate::ValidIdentity,
    ) -> &'a crate::ValidIdentity {
        self.identity.as_ref().unwrap_or(default)
    }

    pub fn parse_extra_headers(
        headers: &[(String, String)],
    ) -> Result<Vec<(HeaderName, HeaderValue)>, crate::HeaderError> {
        let mut parsed = Vec::with_capacity(headers.len());
        for (name, value) in headers {
            let header_name = HeaderName::from_bytes(name.as_bytes())
                .map_err(|_| crate::HeaderError::InvalidName(name.as_str().into()))?;
            let header_value = HeaderValue::from_str(value)
                .map_err(|_| crate::HeaderError::InvalidValue(value.as_str().into()))?;
            parsed.push((header_name, header_value));
        }
        Ok(parsed)
    }
}

#[derive(Clone)]
pub struct Agent {
    transport: Arc<dyn Transport>,
    identity: crate::ValidIdentity,
    preflight_cache: Arc<SyncMutex<crate::cors::PreflightCache>>,
    max_redirects: u32,
    jar: Arc<SyncMutex<CookieJar>>,
    // https://fetch.spec.whatwg.org/#http-cache-partitions
    cache: Arc<HttpCache>,
    clock: Clock,
    timeout_global: Option<Duration>,
    timeout_per_call: Option<Duration>,
}

impl std::fmt::Debug for Agent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Agent")
            .field("max_redirects", &self.max_redirects)
            .field("jar", &self.jar)
            .field("timeout_global", &self.timeout_global)
            .field("timeout_per_call", &self.timeout_per_call)
            .finish_non_exhaustive()
    }
}

impl Agent {
    // https://fetch.spec.whatwg.org/#concept-http-network-fetch
    #[must_use]
    pub fn with_transport(options: AgentOptions, transport: Arc<dyn Transport>) -> Agent {
        let clock = options.clock.clone();
        Agent {
            transport,
            identity: options.identity,
            preflight_cache: Arc::new(SyncMutex::new(crate::cors::PreflightCache::default())),
            max_redirects: options.max_redirects,
            jar: options
                .cookie_jar
                .unwrap_or_else(|| Arc::new(SyncMutex::new(CookieJar::default()))),
            cache: Arc::new(HttpCache::new(clock.clone(), options.cache_cleared)),
            clock,
            timeout_global: options.timeout_global,
            timeout_per_call: options.timeout_per_call,
        }
    }

    fn call_budget(&self) -> CallBudget {
        CallBudget::new(
            self.timeout_global,
            self.timeout_per_call,
            self.clock.clone(),
        )
    }

    #[must_use]
    pub fn identity(&self) -> &crate::ValidIdentity {
        &self.identity
    }

    #[must_use]
    pub fn cache(&self) -> &HttpCache {
        &self.cache
    }

    // https://w3c.github.io/hr-time/#dfn-monotonic-clock
    #[must_use]
    pub fn clock(&self) -> &Clock {
        &self.clock
    }

    fn jar(&self) -> MutexGuard<'_, CookieJar> {
        self.jar.lock()
    }

    fn fetch_op<'a>(
        &self,
        url: &'a Url,
        origin: &'a url::Origin,
        kind: RetrievalKind,
        partition_key: Option<&'a str>,
    ) -> CookieOp<'a> {
        CookieOp {
            url,
            now: self.clock.now(),
            kind,
            initiator_kind: InitiatorKind::Fetch,
            method_safety: MethodSafety::Safe,
            initiator: Some(origin),
            redirect_context: RedirectContext::FirstParty,
            same_site_policy: SameSiteCookiePolicy::All,
            partition_key: partition_key.and_then(Site::parse),
        }
    }

    #[must_use]
    pub fn cookies_for_partition(&self, uri: &Url, partition_key: Option<&str>) -> String {
        let origin = uri.origin();
        self.jar().cookie_header_and_touch(&self.fetch_op(
            uri,
            &origin,
            RetrievalKind::NonHttp,
            partition_key,
        ))
    }

    #[must_use]
    pub fn cookies_for(&self, uri: &Url) -> String {
        self.cookies_for_partition(uri, None)
    }

    pub fn set_cookie_partition(
        &self,
        value: &str,
        uri: &Url,
        partition_key: Option<&str>,
    ) -> bool {
        let origin = uri.origin();
        self.jar().store(
            value,
            &self.fetch_op(uri, &origin, RetrievalKind::NonHttp, partition_key),
        )
    }

    pub fn set_cookie(&self, value: &str, uri: &Url) {
        let _stored = self.set_cookie_partition(value, uri, None);
    }

    // https://w3c.github.io/webdriver/#get-all-cookies
    #[must_use]
    pub fn cookie_records(&self, uri: &Url) -> Vec<crate::Cookie> {
        self.cookie_records_partition(uri, None)
    }

    #[must_use]
    pub fn cookie_records_partition(
        &self,
        uri: &Url,
        partition_key: Option<&str>,
    ) -> Vec<crate::Cookie> {
        let origin = uri.origin();
        self.jar().records_for_and_touch(&self.fetch_op(
            uri,
            &origin,
            RetrievalKind::Http,
            partition_key,
        ))
    }

    // https://w3c.github.io/webdriver/#get-all-cookies
    #[must_use]
    pub fn all_cookie_records(&self) -> Vec<crate::Cookie> {
        self.jar().all_records(self.clock.now())
    }

    // https://w3c.github.io/webdriver/#delete-all-cookies
    pub fn clear_cookies(&self) {
        self.jar().clear();
    }

    // https://w3c.github.io/webdriver-bidi/#get-the-request-data
    #[must_use]
    pub fn outbound_cookies(&self, request: &Request) -> Option<(String, Vec<crate::Cookie>)> {
        let operation = self.request_cookie_operation(request, &request.url)?;
        let (cookie, records) = self.jar().cookie_header_and_records_and_touch(&operation);
        (!cookie.is_empty()).then_some((cookie, records))
    }

    // https://websockets.spec.whatwg.org/#websocket-opening-handshake
    pub async fn websocket(
        &self,
        request: crate::websocket::WebSocketRequest,
    ) -> Result<crate::websocket::WireWebSocket, NetError> {
        // https://fetch.spec.whatwg.org/#block-bad-port
        if request
            .url
            .port_or_known_default()
            .is_none_or(crate::websocket::is_blocked_port)
        {
            return Err(NetError::RejectedRequest);
        }
        let mut probe = Request::new(Method::GET, request.url.clone());
        probe.cors = crate::cors::CorsSettings {
            mode: crate::cors::RequestMode::NoCors,
            credentials: crate::cors::CredentialsMode::Include,
            redirect: crate::cors::RedirectMode::Follow,
            origin: request.origin.clone(),
        };
        probe.initiator = Some(request.origin.clone());
        probe.destination = request.destination;
        probe.partition_key = request.partition_key.clone();
        probe.same_site_cookie_policy = SameSiteCookiePolicy::All;
        let cookie_header = request.cookie_header.clone().or_else(|| {
            self.outbound_cookies(&probe)
                .map(|(header, _records)| header)
        });
        let mut budget = self.call_budget();
        if let Some(deadline) = request.deadline {
            budget.tighten_global(deadline);
        }
        let socket = self
            .transport
            .websocket(
                crate::websocket::WireWebSocketRequest {
                    url: request.url.clone(),
                    origin: crate::serialize_origin(&request.origin),
                    protocols: request.protocols,
                    cookie_header,
                    header_modifications: request.header_modifications,
                    initiator_space: request.initiator_space,
                    destination: request.destination,
                    owner: request.owner,
                    max_message_bytes: request.max_message_bytes,
                },
                budget.start_hop(),
            )
            .await?;
        let set_cookie: Vec<String> = socket
            .response_headers
            .get_all("set-cookie")
            .map(crate::isomorphic_decode)
            .collect();
        if !set_cookie.is_empty() {
            let _stored = self.store_response_cookies(&probe, &request.url, &set_cookie);
        }
        Ok(socket)
    }

    // https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-cookie-header
    pub fn store_response_cookies(
        &self,
        request: &Request,
        url: &Url,
        set_cookie_headers: &[String],
    ) -> bool {
        let Some(operation) = self.request_cookie_operation(request, url) else {
            return false;
        };
        self.store_set_cookie_lines(&operation, set_cookie_headers)
    }

    // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
    fn request_cookie_operation<'a>(
        &'a self,
        request: &'a Request,
        url: &'a Url,
    ) -> Option<CookieOp<'a>> {
        let cross_origin = request.cors.origin != url.origin();
        if !crate::cors::credentials_admitted(request.cors.credentials, cross_origin) {
            return None;
        }
        Some(self.cookie_operation(&CookieContext {
            url,
            method: &request.method,
            destination: request.destination,
            client: request.client.as_ref().or(request.initiator.as_ref()),
            same_site_policy: request.same_site_cookie_policy,
            partition_key: request.partition_key.as_deref(),
            cross_site_redirect: false,
        }))
    }

    // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
    fn cookie_operation<'a>(&'a self, context: &CookieContext<'a>) -> CookieOp<'a> {
        CookieOp {
            url: context.url,
            now: self.clock.now(),
            kind: RetrievalKind::Http,
            initiator_kind: if context.destination.is_top_level_navigation() {
                InitiatorKind::Navigation
            } else {
                InitiatorKind::Fetch
            },
            method_safety: if context.method.is_safe() {
                MethodSafety::Safe
            } else {
                MethodSafety::Unsafe
            },
            initiator: context.client,
            redirect_context: if context.cross_site_redirect {
                RedirectContext::CrossSite
            } else {
                RedirectContext::FirstParty
            },
            same_site_policy: context.same_site_policy,
            partition_key: context.partition(),
        }
    }

    fn prepare_outbound(
        &self,
        identity: &crate::ValidIdentity,
        headers: &mut HeaderMap,
        operation: &CookieOp<'_>,
    ) -> Result<(), NetError> {
        headers.remove("cookie");
        let cookie = self.jar().cookie_header_and_touch(operation);
        if !cookie.is_empty() {
            let value = HeaderValue::from_str(&cookie).map_err(|_| NetError::RejectedRequest)?;
            headers.set(header::COOKIE, value);
        }
        if headers.value("user-agent").is_none() {
            headers.append_header(header::USER_AGENT, identity.user_agent().header().clone());
        }
        Ok(())
    }

    fn finish_outbound_headers(
        &self,
        dial: &Dial<'_>,
        url: &Url,
        credentials: Option<&BasicCredentials>,
        cookie_override: Option<String>,
        headers: &mut HeaderMap,
        operation: &CookieOp<'_>,
    ) -> Result<(), NetError> {
        self.prepare_outbound(dial.identity, headers, operation)?;
        layer_cache_headers(dial.cache, headers);
        apply_cookie_override(headers, cookie_override)?;
        let cross_origin = dial.cors.origin != url.origin();
        prepare_credentials(dial, url, cross_origin, credentials, headers)
    }

    // https://fetch.spec.whatwg.org/#cors-preflight-fetch
    async fn cors_preflight(
        &self,
        dial: &Dial<'_>,
        origin_header: &HeaderValue,
        hop: &Hop,
        headers: &HeaderMap,
        wire: &Url,
        budget: HopBudget,
    ) -> Result<(), NetError> {
        let settings = dial.cors;
        let method = &hop.method;
        let unsafe_names = crate::cors::unsafe_request_header_names(headers);
        if !hop.use_cors_preflight && !crate::cors::needs_preflight(method, &unsafe_names) {
            return Ok(());
        }
        let origin = origin_header
            .to_str()
            .map_err(|_| NetError::RejectedRequest)?;
        let key = crate::cors::PreflightKey::new(
            dial.partition_key,
            origin,
            wire.as_str(),
            settings.credentials,
        );
        let now = self.clock.monotonic();
        let cached = self
            .preflight_cache
            .lock()
            .allows(&key, method, &unsafe_names, now);
        if cached {
            return Ok(());
        }
        let mut preflight = crate::cors::preflight_headers(method, &unsafe_names, origin_header);
        if let Some(referrer) = headers.value("referer") {
            // https://w3c.github.io/webappsec-referrer-policy/#determine-requests-referrer
            let referrer = referrer.to_str().map_err(|_| NetError::RejectedRequest)?;
            let referrer = referrer.strip_suffix('/').unwrap_or(referrer);
            preflight.append_header(
                header::REFERER,
                HeaderValue::from_str(referrer).map_err(|_| NetError::RejectedRequest)?,
            );
        }
        preflight.append_header(
            header::USER_AGENT,
            dial.identity.user_agent().header().clone(),
        );
        let preflight_response = match self
            .transport
            .exchange(
                WireRequest {
                    method: Method::OPTIONS,
                    url: wire.clone(),
                    headers: preflight,
                    body: None,
                    initiator_space: dial.initiator_space,
                    destination: dial.destination,
                    owner: dial.owner,
                    // https://fetch.spec.whatwg.org/#cors-preflight-fetch — the credentials mode of the preflight is "same-origin", so a cross-origin preflight never includes credentials
                    connection: ConnectionScope {
                        partition: dial.network_partition(wire),
                        credentials: false,
                    },
                },
                budget,
            )
            .await
        {
            Ok(response) => response,
            Err(error) => {
                // https://fetch.spec.whatwg.org/#main-fetch
                self.preflight_cache.lock().clear(&key);
                return Err(error);
            }
        };
        let status = preflight_response.status;
        let preflight_headers = preflight_response.headers;
        drop(preflight_response.body);
        let Some(grant) = crate::cors::PreflightGrant::parse(
            status,
            &preflight_headers,
            origin,
            settings.credentials.includes(),
            method,
            &unsafe_names,
        ) else {
            // https://fetch.spec.whatwg.org/#main-fetch
            self.preflight_cache.lock().clear(&key);
            return Err(NetError::RejectedRequest);
        };
        self.preflight_cache.lock().store(key, grant, now);
        Ok(())
    }

    // https://w3c.github.io/webdriver-bidi/#type-network-RequestData
    #[must_use]
    pub fn preview_request_headers(&self, request: &Request) -> Option<Vec<(String, String)>> {
        let identity = request.overrides.selected_identity(&self.identity);
        let empty_body = request
            .body
            .as_ref()
            .is_none_or(crate::RequestBody::is_empty);
        let mut hop = hop(
            request.method.clone(),
            request.headers.clone(),
            None,
            request.referrer_policy,
            request.cookie_header.clone(),
            request.header_modifications.clone(),
        );
        layer_initial_headers(identity, request, &mut hop, empty_body).ok()?;
        let dial = Dial {
            cors: &request.cors,
            identity,
            destination: request.destination,
            initiator_space: request.initiator_space,
            client: request.client.as_ref().or(request.initiator.as_ref()),
            on_redirect: None,
            same_site_cookie_policy: request.same_site_cookie_policy,
            partition_key: request.partition_key.as_deref(),
            owner: request.owner,
            cache: request.cache,
            cors_exempt: request.cors_exempt,
        };
        apply_tainting(&dial, &request.url, &mut hop).ok()?;
        let mut headers = hop.headers.clone();
        let wire = wire_url(&request.url);
        let operation = self.cookie_operation(&CookieContext {
            url: &request.url,
            method: &hop.method,
            destination: dial.destination,
            client: dial.client,
            same_site_policy: dial.same_site_cookie_policy,
            partition_key: dial.partition_key,
            cross_site_redirect: false,
        });
        Self::apply_origin(&dial, &hop, &wire, &mut headers).ok()?;
        self.finish_outbound_headers(
            &dial,
            &wire,
            request.credentials.as_ref(),
            hop.cookie_override.take(),
            &mut headers,
            &operation,
        )
        .ok()?;
        hop.apply_extension_changes(&mut headers).ok()?;
        Some(
            headers
                .iter()
                .map(|(name, value)| (name.to_owned(), String::from_utf8_lossy(value).into_owned()))
                .collect(),
        )
    }

    // https://fetch.spec.whatwg.org/#append-a-request-origin-header — step 3 keeps Origin on a same-origin cors POST after 307/308; Chrome and Firefox fail the same WPT subtests
    fn apply_origin(
        dial: &Dial<'_>,
        hop: &Hop,
        wire: &Url,
        headers: &mut HeaderMap,
    ) -> Result<HeaderValue, NetError> {
        let serialized_origin = hop.append_origin(dial.cors, wire);
        let origin_header =
            HeaderValue::from_str(&serialized_origin).map_err(|_| NetError::RejectedRequest)?;
        if hop.response_type == crate::cors::ResponseType::Cors
            || !matches!(hop.method.as_str(), "GET" | "HEAD")
        {
            headers.set(header::ORIGIN, origin_header.clone());
        }
        Ok(origin_header)
    }

    // https://fetch.spec.whatwg.org/#http-fetch
    async fn apply_cors_request(
        &self,
        dial: &Dial<'_>,
        hop: &Hop,
        wire: &Url,
        headers: &mut HeaderMap,
        budget: HopBudget,
    ) -> Result<(), NetError> {
        let origin_header = Self::apply_origin(dial, hop, wire, headers)?;
        // https://fetch.spec.whatwg.org/#main-fetch — CSP report-uri sends no-cors with redirect mode "error" and refuses 3xx on response, matching Chromium
        if hop.response_type == crate::cors::ResponseType::Cors {
            self.cors_preflight(dial, &origin_header, hop, headers, wire, budget)
                .await?;
        }
        Ok(())
    }

    // https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#section-5.6
    fn store_set_cookie_lines(
        &self,
        operation: &CookieOp<'_>,
        lines: impl IntoIterator<Item = impl AsRef<str>>,
    ) -> bool {
        let mut jar = self.jar();
        let now = self.clock.now();
        let mut stored = false;
        for line in lines {
            stored |= jar.store(
                line.as_ref(),
                &CookieOp {
                    now,
                    ..operation.clone()
                },
            );
        }
        stored
    }

    // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
    fn start_hop(
        &self,
        request: &mut Request,
    ) -> Result<(Hop, Option<FetchSite>, FetchMetadata, Option<Url>), NetError> {
        let empty_body = request
            .body
            .as_ref()
            .is_none_or(crate::RequestBody::is_empty);
        let mut hop = hop(
            request.method.clone(),
            std::mem::take(&mut request.headers),
            request.body.take(),
            request.referrer_policy,
            request.cookie_header.take(),
            std::mem::take(&mut request.header_modifications),
        );
        let identity = request.overrides.selected_identity(&self.identity);
        let (fetch_site, fetch_metadata, determined) =
            layer_initial_headers(identity, request, &mut hop, empty_body)?;
        Ok((hop, fetch_site, fetch_metadata, determined))
    }

    // https://fetch.spec.whatwg.org/#http-redirect-fetch
    pub async fn send(&self, mut request: Request) -> Result<Response, NetError> {
        if !matches!(request.url.scheme(), "http" | "https") {
            return Err(NetError::RejectedRequest);
        }
        let (mut hop, mut fetch_site, fetch_metadata, mut determined) =
            self.start_hop(&mut request)?;
        let identity = request.overrides.selected_identity(&self.identity);
        let dial = Dial {
            cors: &request.cors,
            identity,
            destination: request.destination,
            initiator_space: request.initiator_space,
            client: request.client.as_ref().or(request.initiator.as_ref()),
            on_redirect: request.on_redirect.as_ref(),
            same_site_cookie_policy: request.same_site_cookie_policy,
            partition_key: request.partition_key.as_deref(),
            owner: request.owner,
            cache: request.cache,
            cors_exempt: request.cors_exempt,
        };
        let mut url = request.url;
        // https://fetch.spec.whatwg.org/#main-fetch — CSP report-uri sends no-cors with redirect mode "error" and refuses 3xx on response, matching Chromium
        let mut referrer;
        let mut referrer_policy = request.referrer_policy;
        let mut followed = 0u32;
        let mut cross_site_redirect = false;
        // https://www.rfc-editor.org/rfc/rfc6265bis.html#section-5.2
        let mut stored_any = false;
        let mut budget = self.call_budget();
        if let Some(deadline) = request.deadline {
            budget.tighten_global(deadline);
        }
        // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch — prompted credentials belong to the hop that challenged, never to a later redirect
        let mut credentials = request.credentials;
        let mut upgraded_redirect: Option<Url> = None;

        loop {
            let prompted = credentials.take();
            let mut response = self
                .exchange(
                    &dial,
                    &url,
                    &mut hop,
                    cross_site_redirect,
                    budget.clone(),
                    prompted.as_ref(),
                )
                .await?;
            response.redirect_count = followed;
            response.referrer.clone_from(&determined);
            stored_any |= response.cookies_stored();
            let hop_status = response.status();
            // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
            if hop_status == 401
                && hop.has_null_source()
                && hop.response_type != crate::cors::ResponseType::Cors
                && crate::cors::credentials_admitted(dial.cors.credentials, hop.crossed_origin)
            {
                return Err(NetError::RejectedRequest);
            }
            if self.max_redirects == 0 {
                cors_gate(&self.preflight_cache, &response, &dial, &hop)?;
                response.cookies_stored = stored_any;
                return Ok(response);
            }
            // https://w3c.github.io/webappsec-referrer-policy/#set-requests-referrer-policy-on-redirect
            let redirect_policy = ReferrerPolicy::from_header(
                response
                    .internal_headers()
                    .get_all("referrer-policy")
                    .filter_map(|value| std::str::from_utf8(value).ok()),
            );
            let mut next =
                match classify_response(&self.preflight_cache, response, &url, &dial, &hop)? {
                    HopOutcome::Final(mut response) => {
                        response.cookies_stored = stored_any;
                        response.upgraded_redirect = upgraded_redirect;
                        return Ok(*response);
                    }
                    HopOutcome::Redirect { next } => next,
                };
            if let Some(policy) = redirect_policy {
                referrer_policy = policy;
                hop.referrer_policy = policy;
            }
            if followed == self.max_redirects {
                return Err(NetError::RedirectLimit);
            }
            if let Some(gate) = dial.on_redirect {
                next = apply_redirect_gate(gate, next, followed + 1, &mut upgraded_redirect)?;
            }
            cross_site_redirect |= !cookies::schemeful_same_site(&url, &next);
            apply_redirect_policy(hop_status, &url, &next, &mut hop)?;
            fetch_site = FetchSite::widen(fetch_site, request.initiator.as_ref(), &next);
            fetch_metadata.append(&mut hop.headers, &next, fetch_site);
            // https://fetch.spec.whatwg.org/#main-fetch — CSP report-uri sends no-cors with redirect mode "error" and refuses 3xx on response, matching Chromium
            // https://w3c.github.io/webappsec-referrer-policy/#determine-requests-referrer
            referrer = match determined.take() {
                Some(url) => Referrer::Url(url),
                None => Referrer::NoReferrer,
            };
            determined = determine_referrer(referrer_policy, &referrer, &next);
            Self::write_referer(&mut hop.headers, determined.as_ref())?;
            url = next;
            followed += 1;
        }
    }

    fn write_referer(headers: &mut HeaderMap, referrer: Option<&Url>) -> Result<(), NetError> {
        match referrer {
            Some(referrer) => {
                let value = HeaderValue::from_str(referrer.as_str())
                    .map_err(|_| NetError::RejectedRequest)?;
                headers.set(header::REFERER, value);
            }
            None => headers.remove("referer"),
        }
        Ok(())
    }

    // https://www.rfc-editor.org/rfc/rfc9112.html#section-9.3.1
    async fn send_with_retry(
        &self,
        dial: &Dial<'_>,
        hop: &Hop,
        url: Url,
        headers: HeaderMap,
        connection: &ConnectionScope,
        budget: &HopBudget,
    ) -> Result<WireResponse, NetError> {
        let mut retried = false;
        loop {
            let request = WireRequest {
                method: hop.method.clone(),
                url: url.clone(),
                headers: headers.clone(),
                body: hop.body.clone(),
                initiator_space: dial.initiator_space,
                destination: dial.destination,
                owner: dial.owner,
                connection: connection.clone(),
            };
            match self.transport.exchange(request, budget.clone()).await {
                Err(error) if !retried && retry_on_closed_connection(&error, hop) => {
                    retried = true;
                }
                outcome => return outcome,
            }
        }
    }

    // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
    async fn network_or_cache(
        &self,
        dial: &Dial<'_>,
        hop: &Hop,
        request: &CacheRequest<'_>,
        operation: &CookieOp<'_>,
        budget: &HopBudget,
    ) -> Result<(Received, bool), NetError> {
        let mut revalidation = match self.cache.lookup(request) {
            Lookup::Stored(response) => return Ok((Received::stored(response), false)),
            Lookup::NetworkError => return Err(NetError::RejectedRequest),
            Lookup::Fetch(revalidation) => revalidation,
        };
        let connection = ConnectionScope {
            partition: dial.network_partition(request.url),
            credentials: request.credentialed,
        };
        let mut cookies_stored = false;
        loop {
            let mut headers = request.headers.clone();
            if let Some(revalidation) = &revalidation {
                revalidation.apply(&mut headers);
            }
            let response = self
                .send_with_retry(dial, hop, request.url.clone(), headers, &connection, budget)
                .await?;
            if request.credentialed {
                cookies_stored |= self.store_set_cookie_lines(
                    operation,
                    response
                        .headers
                        .get_all("set-cookie")
                        .filter_map(|value| std::str::from_utf8(value).ok()),
                );
            }
            if let Some(received) = self.cache.receive(request, revalidation.take(), response) {
                return Ok((received, cookies_stored));
            }
        }
    }

    // https://fetch.spec.whatwg.org/#http-fetch
    async fn exchange(
        &self,
        dial: &Dial<'_>,
        url: &Url,
        hop: &mut Hop,
        cross_site_redirect: bool,
        budget: CallBudget,
        credentials: Option<&BasicCredentials>,
    ) -> Result<Response, NetError> {
        apply_tainting(dial, url, hop)?;
        if budget.is_expired() {
            return Err(NetError::Transport(TransportError::Timeout(
                TimeoutKind::Global,
            )));
        }
        let budget = budget.start_hop();
        let wire = wire_url(url);
        let cross_origin = dial.cors.origin != wire.origin();
        let context = CookieContext {
            url,
            method: &hop.method,
            destination: dial.destination,
            client: dial.client,
            same_site_policy: dial.same_site_cookie_policy,
            partition_key: dial.partition_key,
            cross_site_redirect,
        };
        let operation = self.cookie_operation(&context);
        let mut hop_headers = hop.headers.clone();
        self.apply_cors_request(dial, hop, &wire, &mut hop_headers, budget.clone())
            .await?;
        self.finish_outbound_headers(
            dial,
            url,
            credentials,
            hop.cookie_override.take(),
            &mut hop_headers,
            &operation,
        )?;
        hop.apply_extension_changes(&mut hop_headers)?;
        let (
            Received {
                response,
                recording,
                from_cache,
            },
            cookies_stored,
        ) = self
            .network_or_cache(
                dial,
                hop,
                &CacheRequest {
                    method: &hop.method,
                    url: &wire,
                    headers: &hop_headers,
                    partition: context.partition(),
                    credentialed: crate::cors::credentials_admitted(
                        dial.cors.credentials,
                        cross_origin,
                    ),
                    // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch — an authentication fetch answers a challenge, so the stored challenge cannot answer it
                    mode: if credentials.is_some() {
                        RequestCache::Reload
                    } else {
                        dial.cache
                    },
                    required_space: dial.destination.required_space(dial.initiator_space),
                },
                &operation,
                &budget,
            )
            .await?;
        let WireResponse {
            status,
            headers: response_headers,
            body: reader,
            http2,
            address_space,
        } = response;
        let content_encoding = parse_content_encoding(&response_headers)?;
        Ok(Response {
            status,
            status_text: reason_phrase(status, http2),
            headers: response_headers,
            final_url: url.clone(),
            // https://fetch.spec.whatwg.org/#http-redirect-fetch — the method of the hop that produced this response
            final_method: hop.method.clone(),
            body: RawBody {
                inner: reader,
                current: None,
                offset: 0,
                shared_error: Arc::new(SyncMutex::new(None)),
                shared_input: Arc::new(AtomicBool::new(false)),
                lifted: budget.lift_flag(),
            },
            content_encoding,
            redirect_count: 0,
            filtering: hop.response_type.filtering(dial.credentials_include()),
            referrer: None,
            crossed_origin: hop.crossed_origin,
            cookies_stored,
            address_space,
            upgraded_redirect: None,
            recording,
            from_cache,
        })
    }
}

// https://fetch.spec.whatwg.org/#http-redirect-fetch
pub enum RedirectDecision {
    Follow,
    Block { url: Url },
    // https://www.w3.org/TR/upgrade-insecure-requests/#upgrade-request — an insecure redirect hop is rewritten to https and followed.
    Upgrade { url: Url },
}

pub type RedirectGate = Arc<dyn Fn(&Url, u32) -> RedirectDecision + Send + Sync>;

// https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
fn layer_initial_headers(
    identity: &crate::ValidIdentity,
    request: &Request,
    hop: &mut Hop,
    empty_body: bool,
) -> Result<(Option<FetchSite>, FetchMetadata, Option<Url>), NetError> {
    layer_standard_headers(
        identity,
        &mut hop.headers,
        &hop.method,
        empty_body,
        &request.overrides.extra_headers,
    );
    layer_metadata_headers(
        &mut hop.headers,
        request.initiator.as_ref(),
        &request.url,
        &request.referrer,
        request.referrer_policy,
    )
}

// https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
fn layer_cache_headers(mode: RequestCache, headers: &mut HeaderMap) {
    let mut add = |name: HeaderName, value: &'static str| {
        if headers.value(name.as_str()).is_none() {
            headers.append_header(name, HeaderValue::from_static(value));
        }
    };
    match mode {
        RequestCache::NoCache => add(header::CACHE_CONTROL, "max-age=0"),
        RequestCache::NoStore | RequestCache::Reload => {
            add(header::PRAGMA, "no-cache");
            add(header::CACHE_CONTROL, "no-cache");
        }
        RequestCache::Default | RequestCache::ForceCache | RequestCache::OnlyIfCached => {}
    }
}

fn wire_url(url: &Url) -> Url {
    let mut wire = url.clone();
    wire.set_fragment(None);
    wire
}

fn layer_standard_headers(
    identity: &crate::ValidIdentity,
    headers: &mut HeaderMap,
    method: &Method,
    empty_body: bool,
    extra: &[(HeaderName, HeaderValue)],
) {
    // https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setExtraHTTPHeaders
    for (name, value) in extra {
        headers.set(name.clone(), value.clone());
    }
    if headers.value("accept").is_none() {
        headers.append_header(header::ACCEPT, HeaderValue::from_static("*/*"));
    }
    if headers.value("accept-language").is_none() {
        headers.append_header(header::ACCEPT_LANGUAGE, identity.accept_language().clone());
    }
    if empty_body
        && (*method == Method::POST || *method == Method::PUT || *method == Method::PATCH)
        && headers.value("content-length").is_none()
    {
        headers.append_header(header::CONTENT_LENGTH, HeaderValue::from_static("0"));
    }
}

// https://w3c.github.io/webappsec-fetch-metadata/#abstract-opdef-set-site
// https://w3c.github.io/webappsec-referrer-policy/#determine-requests-referrer
fn layer_metadata_headers(
    headers: &mut HeaderMap,
    initiator: Option<&url::Origin>,
    url: &Url,
    referrer: &Referrer,
    referrer_policy: ReferrerPolicy,
) -> Result<(Option<FetchSite>, FetchMetadata, Option<Url>), NetError> {
    let fetch_site = initiator.map(|origin| FetchSite::between(origin, url));
    let fetch_metadata = FetchMetadata::capture(headers);
    fetch_metadata.append(headers, url, fetch_site);
    let determined = determine_referrer(referrer_policy, referrer, url);
    Agent::write_referer(headers, determined.as_ref())?;
    Ok((fetch_site, fetch_metadata, determined))
}

// https://fetch.spec.whatwg.org/#concept-request-response-tainting
// https://fetch.spec.whatwg.org/#concept-request-tainted-origin
fn hop(
    method: Method,
    headers: HeaderMap,
    body: Option<crate::RequestBody>,
    referrer_policy: ReferrerPolicy,
    cookie_override: Option<String>,
    header_modifications: Vec<crate::HeaderModification>,
) -> Hop {
    Hop {
        method,
        headers,
        // https://fetch.spec.whatwg.org/#dom-request — step 38 sets the flag for a body with a null source.
        use_cors_preflight: body
            .as_ref()
            .is_some_and(crate::RequestBody::has_null_source),
        body,
        // https://fetch.spec.whatwg.org/#main-fetch — CSP report-uri sends no-cors with redirect mode "error" and refuses 3xx on response, matching Chromium
        response_type: crate::cors::ResponseType::Basic,
        previous_url: None,
        origin_tainted: false,
        crossed_origin: false,
        referrer_policy,
        cookie_override,
        header_modifications,
    }
}

fn apply_tainting(dial: &Dial<'_>, url: &Url, hop: &mut Hop) -> Result<(), NetError> {
    let taint = hop_taint(dial.cors, dial.cors_exempt, url)?;
    if taint != crate::cors::ResponseType::Basic {
        hop.response_type = taint;
    }
    if url.origin() != dial.cors.origin {
        hop.crossed_origin = true;
    }
    if let Some(previous) = hop.previous_url.as_ref()
        && previous.origin() != url.origin()
        && dial.cors.origin != previous.origin()
    {
        hop.origin_tainted = true;
    }
    hop.previous_url = Some(url.clone());
    Ok(())
}

// https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BasicCredentials {
    pub username: String,
    pub password: String,
}

// https://w3c.github.io/webdriver-bidi/#command-network-continueRequest
fn apply_cookie_override(headers: &mut HeaderMap, cookie: Option<String>) -> Result<(), NetError> {
    let Some(cookie) = cookie else {
        return Ok(());
    };
    headers.remove("cookie");
    if !cookie.is_empty() {
        let value = HeaderValue::from_str(&cookie).map_err(|_| NetError::RejectedRequest)?;
        headers.set(header::COOKIE, value);
    }
    Ok(())
}

#[derive(Clone)]
pub struct Request {
    pub method: Method,
    pub url: Url,
    pub headers: HeaderMap,
    // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
    pub credentials: Option<BasicCredentials>,
    // https://fetch.spec.whatwg.org/#concept-request-destination
    pub destination: Destination,
    // https://wicg.github.io/private-network-access/#ip-address-space
    pub initiator_space: crate::AddressSpace,
    // https://w3c.github.io/webappsec-fetch-metadata/#abstract-opdef-set-site
    // https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html#name-same-site-requests
    pub initiator: Option<url::Origin>,
    // https://fetch.spec.whatwg.org/#concept-request-client — the same as `initiator` when it is not set
    pub client: Option<url::Origin>,
    pub body: Option<crate::RequestBody>,
    pub deadline: Option<Instant>,
    // https://fetch.spec.whatwg.org/#concept-request-cache-mode
    pub cache: RequestCache,
    pub cors: crate::cors::CorsSettings,
    pub on_redirect: Option<RedirectGate>,
    // https://fetch.spec.whatwg.org/#concept-request-referrer
    pub referrer: Referrer,
    pub referrer_policy: ReferrerPolicy,
    // https://privacycg.github.io/saa-non-cookie-storage/#shared-worker
    pub same_site_cookie_policy: SameSiteCookiePolicy,
    // https://github.com/privacycg/CHIPS#computing-the-cookie-partition-key
    pub partition_key: Option<String>,
    pub overrides: RequestOverrides,
    pub owner: Option<u64>,
    // https://w3c.github.io/webdriver-bidi/#command-network-continueRequest
    pub cookie_header: Option<String>,
    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-ModifyHeaderInfo
    pub header_modifications: Vec<crate::HeaderModification>,
    // https://developer.chrome.com/docs/extensions/develop/concepts/network-requests — an extension request with host permission skips the CORS check and keeps a basic response
    pub cors_exempt: bool,
}

impl std::fmt::Debug for Request {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("Request")
            .field("method", &self.method)
            .field("url", &self.url)
            .field("headers", &self.headers)
            .field("has_credentials", &self.credentials.is_some())
            .field("destination", &self.destination)
            .field("initiator_space", &self.initiator_space)
            .field("initiator", &self.initiator)
            .field("client", &self.client)
            .field("body", &self.body)
            .field("deadline", &self.deadline)
            .field("cache", &self.cache)
            .field("cors", &self.cors)
            .field("on_redirect", &self.on_redirect.is_some())
            .field("referrer", &self.referrer)
            .field("referrer_policy", &self.referrer_policy)
            .field("same_site_cookie_policy", &self.same_site_cookie_policy)
            .field("partition_key", &self.partition_key)
            .field("overrides", &self.overrides)
            .field("owner", &self.owner)
            .field("cookie_header", &self.cookie_header)
            .field("header_modifications", &self.header_modifications)
            .field("cors_exempt", &self.cors_exempt)
            .finish()
    }
}

impl Request {
    #[must_use]
    pub fn new(method: Method, url: Url) -> Self {
        let cors = crate::cors::CorsSettings {
            mode: crate::cors::RequestMode::Navigate,
            credentials: crate::cors::CredentialsMode::Include,
            redirect: crate::cors::RedirectMode::Follow,
            origin: url.origin(),
        };
        Self {
            method,
            url,
            headers: HeaderMap::new(),
            credentials: None,
            destination: Destination::Subresource,
            initiator_space: crate::AddressSpace::Public,
            initiator: None,
            client: None,
            body: None,
            deadline: None,
            cache: RequestCache::Default,
            cors,
            on_redirect: None,
            referrer: Referrer::NoReferrer,
            referrer_policy: ReferrerPolicy::default(),
            same_site_cookie_policy: SameSiteCookiePolicy::All,
            partition_key: None,
            overrides: RequestOverrides::default(),
            owner: None,
            cookie_header: None,
            header_modifications: Vec::new(),
            cors_exempt: false,
        }
    }
}

fn followable_location(status: u16, headers: &HeaderMap) -> Option<Vec<u8>> {
    if !matches!(status, 301 | 302 | 303 | 307 | 308) {
        return None;
    }
    headers.get("location").map(<[u8]>::to_vec)
}

// https://fetch.spec.whatwg.org/#http-redirect-fetch
fn resolve_location(current: &Url, location: &[u8]) -> Result<Url, NetError> {
    // https://fetch.spec.whatwg.org/#concept-location-url
    let location = location
        .iter()
        .map(|byte| {
            if byte.is_ascii() {
                char::from(*byte).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect::<String>();
    let mut next = current
        .join(&location)
        .map_err(|_| NetError::RejectedRequest)?;
    if !matches!(next.scheme(), "http" | "https") {
        return Err(NetError::RejectedRequest);
    }
    if next.fragment().is_none()
        && let Some(fragment) = current.fragment()
    {
        next.set_fragment(Some(fragment));
    }
    Ok(next)
}

// https://fetch.spec.whatwg.org/#http-redirect-fetch
fn redirect_to_bodyless_get(status: u16, method: &Method) -> bool {
    (matches!(status, 301 | 302) && method == &Method::POST)
        || (status == 303 && method != &Method::GET && method != &Method::HEAD)
}

// https://fetch.spec.whatwg.org/#http-redirect-fetch
fn apply_redirect_gate(
    gate: &RedirectGate,
    next: Url,
    hop: u32,
    upgraded_redirect: &mut Option<Url>,
) -> Result<Url, NetError> {
    match gate(&next, hop) {
        RedirectDecision::Follow => Ok(next),
        RedirectDecision::Block { url } => Err(NetError::RedirectBlocked { url }),
        RedirectDecision::Upgrade { mut url } => {
            upgraded_redirect.get_or_insert_with(|| url.clone());
            if url.set_scheme("https").is_err() {
                return Err(NetError::RedirectBlocked { url });
            }
            Ok(url)
        }
    }
}

fn apply_redirect_policy(
    status: u16,
    current: &Url,
    next: &Url,
    hop: &mut Hop,
) -> Result<(), NetError> {
    // https://fetch.spec.whatwg.org/#http-redirect-fetch
    if status != 303 && hop.has_null_source() {
        return Err(NetError::RejectedRequest);
    }
    if redirect_to_bodyless_get(status, &hop.method) {
        hop.method = Method::GET;
        hop.body = None;
        hop.drop_headers(&[
            "content-encoding",
            "content-language",
            "content-location",
            "content-type",
            "content-length",
            "transfer-encoding",
        ]);
    }
    if current.origin() != next.origin() {
        hop.drop_headers(&["authorization", "cookie", "host"]);
    }
    // https://wicg.github.io/ua-client-hints/#secure-transport
    // https://wicg.github.io/ua-client-hints/#http-ua-hints
    if !secure_context::is_potentially_trustworthy(next) {
        hop.headers.remove("sec-ch-prefers-color-scheme");
    }
    Ok(())
}

enum HopOutcome {
    Final(Box<Response>),
    Redirect { next: Url },
}

// https://w3c.github.io/webappsec-fetch-metadata/#abstract-opdef-set-site
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum FetchSite {
    SameOrigin,
    SameSite,
    CrossSite,
}

impl FetchSite {
    fn between(origin: &url::Origin, target: &Url) -> Self {
        let target = target.origin();
        if *origin == target {
            Self::SameOrigin
        } else if cookies::origins_same_site(origin, &target) {
            Self::SameSite
        } else {
            Self::CrossSite
        }
    }

    fn widen(current: Option<Self>, initiator: Option<&url::Origin>, target: &Url) -> Option<Self> {
        current.map(|current| match initiator {
            Some(origin) => current.max(Self::between(origin, target)),
            None => current,
        })
    }

    const fn token(self) -> &'static str {
        match self {
            Self::SameOrigin => "same-origin",
            Self::SameSite => "same-site",
            Self::CrossSite => "cross-site",
        }
    }
}

fn write_fetch_site(headers: &mut HeaderMap, site: Option<FetchSite>) {
    headers.set(
        header::HeaderName::from_static("sec-fetch-site"),
        HeaderValue::from_static(site.map_or("none", FetchSite::token)),
    );
}

// https://w3c.github.io/webappsec-fetch-metadata/#fetch-integration
struct FetchMetadata {
    mode: Option<HeaderValue>,
    dest: Option<HeaderValue>,
    user: Option<HeaderValue>,
}

impl FetchMetadata {
    fn capture(headers: &HeaderMap) -> Self {
        Self {
            mode: headers.value("sec-fetch-mode").cloned(),
            dest: headers.value("sec-fetch-dest").cloned(),
            user: headers.value("sec-fetch-user").cloned(),
        }
    }

    fn append(&self, headers: &mut HeaderMap, url: &Url, site: Option<FetchSite>) {
        if !secure_context::is_potentially_trustworthy(url) {
            for name in [
                "sec-fetch-site",
                "sec-fetch-mode",
                "sec-fetch-dest",
                "sec-fetch-user",
            ] {
                headers.remove(name);
            }
            return;
        }
        write_fetch_site(headers, site);
        for (name, value) in [
            ("sec-fetch-mode", &self.mode),
            ("sec-fetch-dest", &self.dest),
            ("sec-fetch-user", &self.user),
        ] {
            match value {
                Some(value) => headers.set(header::HeaderName::from_static(name), value.clone()),
                None => headers.remove(name),
            }
        }
    }
}

// https://fetch.spec.whatwg.org/#concept-request-credentials-mode
// https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
// https://wicg.github.io/ua-client-hints/#http-ua-hints
// https://wicg.github.io/private-network-access/#determine-the-ip-address-space
fn prepare_credentials(
    dial: &Dial<'_>,
    url: &Url,
    cross_origin: bool,
    credentials: Option<&BasicCredentials>,
    headers: &mut HeaderMap,
) -> Result<(), NetError> {
    if crate::cors::credentials_admitted(dial.cors.credentials, cross_origin) {
        match credentials {
            // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch — the prompted credentials replace the rejected header for this hop only
            Some(credentials) => apply_basic_credentials(headers, credentials)?,
            None => apply_url_credentials(headers, url)?,
        }
    } else {
        headers.remove("cookie");
    }
    dial.identity.hints().write(headers, url);
    Ok(())
}

struct Dial<'a> {
    cors: &'a crate::cors::CorsSettings,
    identity: &'a crate::ValidIdentity,
    destination: Destination,
    initiator_space: crate::AddressSpace,
    client: Option<&'a url::Origin>,
    on_redirect: Option<&'a RedirectGate>,
    same_site_cookie_policy: SameSiteCookiePolicy,
    partition_key: Option<&'a str>,
    owner: Option<u64>,
    cache: RequestCache,
    // https://developer.chrome.com/docs/extensions/develop/concepts/network-requests — an extension request with host permission is not a CORS request at all
    cors_exempt: bool,
}

impl Dial<'_> {
    // https://fetch.spec.whatwg.org/#concept-request-credentials-mode
    fn credentials_include(&self) -> bool {
        self.cors.credentials.includes()
    }

    // https://fetch.spec.whatwg.org/#determine-the-network-partition-key
    fn network_partition(&self, url: &Url) -> NetworkPartition {
        match (
            partition_site(self.destination, url, self.partition_key),
            self.owner,
        ) {
            (Some(site), _) => NetworkPartition::Site(site),
            (None, Some(owner)) => NetworkPartition::Opaque { owner },
            (None, None) => NetworkPartition::Null,
        }
    }
}

// https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
struct CookieContext<'a> {
    url: &'a Url,
    method: &'a Method,
    destination: Destination,
    client: Option<&'a url::Origin>,
    same_site_policy: SameSiteCookiePolicy,
    partition_key: Option<&'a str>,
    cross_site_redirect: bool,
}

impl CookieContext<'_> {
    // https://github.com/privacycg/CHIPS#computing-the-cookie-partition-key
    fn partition(&self) -> Option<Site> {
        partition_site(self.destination, self.url, self.partition_key)
    }
}

// https://fetch.spec.whatwg.org/#determine-the-network-partition-key — a top-level navigation is partitioned by the site it is loading, at every redirect
fn partition_site(
    destination: Destination,
    url: &Url,
    partition_key: Option<&str>,
) -> Option<Site> {
    if destination.is_top_level_navigation() {
        Site::for_url(url)
    } else {
        partition_key.and_then(Site::parse)
    }
}

// https://www.rfc-editor.org/rfc/rfc9112.html#section-9.3.1 — a safe request is retransmitted once; a non-safe method might already have been applied.
fn retry_on_closed_connection(error: &NetError, hop: &Hop) -> bool {
    hop.method.is_safe() && matches!(error, NetError::Transport(TransportError::Closed(_)))
}

struct Hop {
    method: Method,
    headers: HeaderMap,
    body: Option<crate::RequestBody>,
    // https://fetch.spec.whatwg.org/#use-cors-preflight-flag
    use_cors_preflight: bool,
    response_type: crate::cors::ResponseType,
    // https://fetch.spec.whatwg.org/#concept-request-tainted-origin
    previous_url: Option<Url>,
    // https://fetch.spec.whatwg.org/#serializing-a-request-origin
    origin_tainted: bool,
    // https://fetch.spec.whatwg.org/#concept-request-response-tainting
    crossed_origin: bool,
    // https://fetch.spec.whatwg.org/#append-a-request-origin-header — step 3 keeps Origin on a same-origin cors POST after 307/308; Chrome and Firefox fail the same WPT subtests
    // https://w3c.github.io/webappsec-referrer-policy/#set-requests-referrer-policy-on-redirect
    referrer_policy: ReferrerPolicy,
    // https://w3c.github.io/webdriver-bidi/#command-network-continueRequest
    cookie_override: Option<String>,
    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-ModifyHeaderInfo
    header_modifications: Vec<crate::HeaderModification>,
}

impl Hop {
    // https://fetch.spec.whatwg.org/#concept-body-source
    fn has_null_source(&self) -> bool {
        self.body
            .as_ref()
            .is_some_and(crate::RequestBody::has_null_source)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-ModifyHeaderInfo
    fn apply_extension_changes(&self, headers: &mut HeaderMap) -> Result<(), NetError> {
        headers
            .apply_modifications(&self.header_modifications)
            .map_err(|_| NetError::RejectedRequest)
    }

    // https://fetch.spec.whatwg.org/#http-redirect-fetch
    fn drop_headers(&mut self, names: &[&str]) {
        for name in names {
            self.headers.remove(name);
        }
        self.header_modifications
            .retain(|modification| !names.contains(&modification.name.as_str()));
    }

    // https://fetch.spec.whatwg.org/#serializing-a-request-origin
    fn serialized_origin<'a>(&self, settings: &'a crate::cors::CorsSettings) -> Cow<'a, str> {
        if self.origin_tainted {
            Cow::Borrowed("null")
        } else {
            Cow::Owned(crate::serialize_origin(&settings.origin))
        }
    }

    // https://fetch.spec.whatwg.org/#append-a-request-origin-header — step 3 keeps Origin on a same-origin cors POST after 307/308; Chrome and Firefox fail the same WPT subtests
    fn append_origin<'a>(
        &self,
        settings: &'a crate::cors::CorsSettings,
        url: &Url,
    ) -> Cow<'a, str> {
        let origin = self.serialized_origin(settings);
        if origin == "null"
            || self.response_type == crate::cors::ResponseType::Cors
            || matches!(self.method.as_str(), "GET" | "HEAD")
        {
            return origin;
        }
        let null = match self.referrer_policy {
            ReferrerPolicy::NoReferrer => true,
            ReferrerPolicy::NoReferrerWhenDowngrade
            | ReferrerPolicy::StrictOrigin
            | ReferrerPolicy::StrictOriginWhenCrossOrigin => {
                crate::origin_url(&settings.origin).is_some_and(|origin| origin.scheme() == "https")
                    && url.scheme() != "https"
            }
            ReferrerPolicy::SameOrigin => settings.origin != url.origin(),
            ReferrerPolicy::Origin
            | ReferrerPolicy::OriginWhenCrossOrigin
            | ReferrerPolicy::UnsafeUrl => false,
        };
        if null { Cow::Borrowed("null") } else { origin }
    }
}

// https://fetch.spec.whatwg.org/#concept-request-response-tainting
fn hop_taint(
    settings: &crate::cors::CorsSettings,
    cors_exempt: bool,
    url: &Url,
) -> Result<crate::cors::ResponseType, NetError> {
    if settings.origin == url.origin() || cors_exempt {
        return Ok(crate::cors::ResponseType::Basic);
    }
    match settings.mode {
        crate::cors::RequestMode::Navigate => Ok(crate::cors::ResponseType::Basic),
        crate::cors::RequestMode::SameOrigin => Err(NetError::RejectedRequest),
        crate::cors::RequestMode::Cors => Ok(crate::cors::ResponseType::Cors),
        // https://fetch.spec.whatwg.org/#main-fetch — CSP report-uri sends no-cors with redirect mode "error" and refuses 3xx on response, matching Chromium
        crate::cors::RequestMode::NoCors => match settings.redirect {
            crate::cors::RedirectMode::Manual => Err(NetError::RejectedRequest),
            crate::cors::RedirectMode::Follow | crate::cors::RedirectMode::Error => {
                Ok(crate::cors::ResponseType::Opaque)
            }
        },
    }
}

// https://fetch.spec.whatwg.org/#concept-filtered-response
pub struct FilteredResponse<'a> {
    response: &'a Response,
}

impl<'a> FilteredResponse<'a> {
    #[must_use]
    pub fn status(&self) -> u16 {
        if self.response.is_opaque() {
            0
        } else {
            self.response.status
        }
    }

    #[must_use]
    pub fn status_text(&self) -> &'a str {
        if self.response.is_opaque() {
            ""
        } else {
            &self.response.status_text
        }
    }

    // https://fetch.spec.whatwg.org/#concept-filtered-response-opaque
    #[must_use]
    pub fn url(&self) -> Option<&'a Url> {
        if self.response.filtering == crate::cors::Filtering::Opaque {
            None
        } else {
            Some(&self.response.final_url)
        }
    }

    #[must_use]
    pub fn response_type(&self) -> crate::cors::ResponseType {
        self.response.response_type()
    }

    // https://fetch.spec.whatwg.org/#concept-filtered-response
    #[must_use]
    pub fn headers(&self) -> Vec<(&'a str, &'a [u8])> {
        match self.response.filtering {
            crate::cors::Filtering::Basic => self
                .response
                .headers
                .iter()
                .filter(|(name, _)| !crate::cors::is_forbidden_response_header(name))
                .collect(),
            crate::cors::Filtering::Cors {
                credentials_include,
            } => {
                let rule =
                    crate::cors::ExposedHeaders::new(&self.response.headers, credentials_include);
                self.response
                    .headers
                    .iter()
                    .filter(|(name, _)| rule.keeps(name))
                    .collect()
            }
            crate::cors::Filtering::Opaque | crate::cors::Filtering::OpaqueRedirect => Vec::new(),
        }
    }
}

// https://fetch.spec.whatwg.org/#cors-check
// https://fetch.spec.whatwg.org/#main-fetch
fn cors_gate(
    preflight_cache: &SyncMutex<crate::cors::PreflightCache>,
    response: &Response,
    dial: &Dial<'_>,
    hop: &Hop,
) -> Result<(), NetError> {
    if hop.response_type != crate::cors::ResponseType::Cors {
        return Ok(());
    }
    let origin = hop.serialized_origin(dial.cors);
    if crate::cors::cors_check(
        response.internal_headers(),
        &origin,
        dial.credentials_include(),
    ) {
        return Ok(());
    }
    preflight_cache
        .lock()
        .clear(&crate::cors::PreflightKey::new(
            dial.partition_key,
            &origin,
            response.final_url().as_str(),
            dial.cors.credentials,
        ));
    Err(NetError::RejectedRequest)
}

// https://fetch.spec.whatwg.org/#http-fetch
// https://fetch.spec.whatwg.org/#http-redirect-fetch
fn classify_response(
    preflight_cache: &SyncMutex<crate::cors::PreflightCache>,
    response: Response,
    current_url: &Url,
    dial: &Dial<'_>,
    hop: &Hop,
) -> Result<HopOutcome, NetError> {
    cors_gate(preflight_cache, &response, dial, hop)?;
    let settings = dial.cors;
    // https://fetch.spec.whatwg.org/#http-redirect-fetch
    if settings.redirect == crate::cors::RedirectMode::Manual
        && matches!(response.status(), 301 | 302 | 303 | 307 | 308)
    {
        let mut response = response;
        response.filtering = crate::cors::Filtering::OpaqueRedirect;
        return Ok(HopOutcome::Final(Box::new(response)));
    }
    let Some(location) = followable_location(response.status(), response.internal_headers()) else {
        return Ok(HopOutcome::Final(Box::new(response)));
    };
    let next = resolve_location(current_url, &location)?;
    // https://fetch.spec.whatwg.org/#http-redirect-fetch
    let redirects_with_credentials = !next.username().is_empty() || next.password().is_some();
    if redirects_with_credentials
        && (hop.response_type == crate::cors::ResponseType::Cors
            || (settings.mode == crate::cors::RequestMode::Cors
                && settings.origin != next.origin()))
    {
        return Err(NetError::RejectedRequest);
    }
    match settings.redirect {
        crate::cors::RedirectMode::Error => {
            return Err(NetError::RejectedRequest);
        }
        crate::cors::RedirectMode::Manual | crate::cors::RedirectMode::Follow => {}
    }
    Ok(HopOutcome::Redirect { next })
}

// https://fetch.spec.whatwg.org/#concept-response-status-message
fn reason_phrase(status: u16, http2: bool) -> String {
    if http2 {
        return String::new();
    }
    http::StatusCode::from_u16(status)
        .ok()
        .and_then(|status| status.canonical_reason())
        .unwrap_or("")
        .to_owned()
}

fn apply_url_credentials(headers: &mut HeaderMap, url: &Url) -> Result<(), NetError> {
    // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
    if headers.value("authorization").is_some() || url.username().is_empty() {
        return Ok(());
    }
    let username = percent_decode_str(url.username()).decode_utf8_lossy();
    let password = url
        .password()
        .map_or_default(|password| percent_decode_str(password).decode_utf8_lossy());
    apply_basic_credentials(
        headers,
        &BasicCredentials {
            username: username.into_owned(),
            password: password.into_owned(),
        },
    )
}

// https://www.rfc-editor.org/rfc/rfc7617#section-2
fn apply_basic_credentials(
    headers: &mut HeaderMap,
    credentials: &BasicCredentials,
) -> Result<(), NetError> {
    let value = basic_authorization(&credentials.username, &credentials.password);
    let value = HeaderValue::from_str(&value).map_err(|_| NetError::RejectedRequest)?;
    headers.set(header::AUTHORIZATION, value);
    Ok(())
}

// https://www.rfc-editor.org/rfc/rfc9110#section-8.4 — UA-defined cap matching Chromium's decoding filter limit to prevent stack overflow on chained encodings
const MAX_CONTENT_ENCODING_LAYERS: usize = 5;

fn parse_content_encoding(headers: &HeaderMap) -> Result<Vec<String>, NetError> {
    let codings: Vec<String> = crate::get_decode_split(headers, "content-encoding")
        .into_iter()
        .flatten()
        .map(|coding| coding.to_ascii_lowercase())
        .filter(|coding| !coding.is_empty())
        .collect();
    if codings
        .iter()
        .filter(|coding| coding.as_str() != "identity")
        .count()
        > MAX_CONTENT_ENCODING_LAYERS
    {
        return Err(NetError::Decode("too many content-encoding layers".into()));
    }
    Ok(codings)
}

pub struct Body {
    reader: Box<dyn AsyncRead + Send + Unpin>,
    shared_error: Arc<SyncMutex<Option<NetError>>>,
    shared_input: Arc<AtomicBool>,
    lifted: Arc<AtomicBool>,
    recording: Option<SharedRecording>,
}

impl std::fmt::Debug for Body {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Body").finish_non_exhaustive()
    }
}

impl Body {
    async fn decoded(raw: RawBody, codings: &[String], recording: Option<SharedRecording>) -> Self {
        let shared_error = Arc::clone(&raw.shared_error);
        let shared_input = Arc::clone(&raw.shared_input);
        let lifted = Arc::clone(&raw.lifted);
        let mut body = Self::wrap(Box::new(raw), codings, shared_error, shared_input, lifted).await;
        body.recording = recording;
        body
    }

    // https://www.rfc-editor.org/rfc/rfc9111#section-3.3
    fn finish_recording(&mut self) {
        if let Some(recording) = self
            .recording
            .take()
            .and_then(|recording| recording.lock().take())
        {
            recording.commit();
        }
    }

    // https://html.spec.whatwg.org/multipage/links.html#handle-as-a-download — a download reads its body for as long as the user lets it run, so the page fetch deadline no longer applies.
    pub fn lift_deadline(&self) {
        self.lifted.store(true, Ordering::Release);
    }

    async fn wrap(
        mut reader: Box<dyn AsyncRead + Send + Unpin>,
        codings: &[String],
        shared_error: Arc<SyncMutex<Option<NetError>>>,
        shared_input: Arc<AtomicBool>,
        lifted: Arc<AtomicBool>,
    ) -> Self {
        let mut applied = 0usize;
        for coding in codings.iter().rev() {
            if coding != "identity" {
                if applied >= MAX_CONTENT_ENCODING_LAYERS {
                    set_body_error(
                        &shared_error,
                        NetError::Decode("too many content-encoding layers".into()),
                    );
                    break;
                }
                applied += 1;
            }
            match coding.as_str() {
                "identity" => {}
                "gzip" | "x-gzip" => {
                    let mut decoder = GzipDecoder::new(BufReader::new(reader));
                    // https://www.rfc-editor.org/rfc/rfc7230#section-4.1.3
                    decoder.multiple_members(true);
                    reader = Box::new(decoder);
                }
                "br" => {
                    reader = Box::new(BrotliDecoder::new(BufReader::new(reader)));
                }
                "deflate" => {
                    let mut buffered = BufReader::new(reader);
                    let zlib = match buffered.fill_buf().await {
                        Ok(header) => {
                            header.len() >= 2
                                && (header[0] & 0x0f) == 8
                                && (u16::from(header[0]) << 8 | u16::from(header[1])) % 31 == 0
                        }
                        Err(error) => {
                            set_body_error(
                                &shared_error,
                                NetError::Decode(error.to_string().into()),
                            );
                            false
                        }
                    };
                    reader = if zlib {
                        Box::new(ZlibDecoder::new(buffered))
                    } else {
                        Box::new(DeflateDecoder::new(buffered))
                    };
                }
                // https://fetch.spec.whatwg.org/#concept-http-network-fetch
                _ => break,
            }
        }
        Self {
            reader,
            shared_error,
            shared_input,
            lifted,
            recording: None,
        }
    }

    pub async fn read_chunk(&mut self) -> Result<Option<Vec<u8>>, NetError> {
        let mut buffer = vec![0; 16 * 1024];
        match self.reader.read(&mut buffer).await {
            Ok(0) => {
                self.finish_recording();
                Ok(None)
            }
            Ok(read) => {
                buffer.truncate(read);
                Ok(Some(buffer))
            }
            Err(error) => {
                let shared = self.shared_error.lock().take();
                if shared.is_none()
                    && error.kind() == std::io::ErrorKind::UnexpectedEof
                    && !self.shared_input.load(Ordering::Relaxed)
                {
                    self.finish_recording();
                    return Ok(None);
                }
                Err(shared.unwrap_or_else(|| NetError::Decode(error.to_string().into())))
            }
        }
    }
}

struct RawBody {
    inner: WireBody,
    current: Option<Bytes>,
    offset: usize,
    shared_error: Arc<SyncMutex<Option<NetError>>>,
    shared_input: Arc<AtomicBool>,
    lifted: Arc<AtomicBool>,
}

impl std::fmt::Debug for RawBody {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RawBody").finish_non_exhaustive()
    }
}

impl AsyncRead for RawBody {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let this = self.get_mut();
        loop {
            if let Some(current) = this.current.as_ref() {
                if this.offset < current.len() {
                    let remaining = &current[this.offset..];
                    let take = remaining.len().min(buffer.remaining());
                    buffer.put_slice(&remaining[..take]);
                    this.offset += take;
                    return Poll::Ready(Ok(()));
                }
                this.current = None;
                this.offset = 0;
            }
            match Pin::new(&mut this.inner).poll_frame(cx) {
                Poll::Pending => return Poll::Pending,
                Poll::Ready(Some(Ok(frame))) => {
                    if let Ok(data) = frame.into_data() {
                        this.shared_input.store(true, Ordering::Relaxed);
                        this.current = Some(data);
                        this.offset = 0;
                    }
                }
                Poll::Ready(Some(Err(error))) => {
                    set_body_error(&this.shared_error, error);
                    return Poll::Ready(Err(std::io::Error::other("body read failed")));
                }
                Poll::Ready(None) => return Poll::Ready(Ok(())),
            }
        }
    }
}

fn set_body_error(slot: &SyncMutex<Option<NetError>>, error: NetError) {
    let mut slot = slot.lock();
    if slot.is_none() {
        *slot = Some(error);
    }
}

#[derive(Debug)]
pub struct Response {
    status: u16,
    status_text: String,
    headers: HeaderMap,
    final_url: Url,
    final_method: Method,
    body: RawBody,
    content_encoding: Vec<String>,
    redirect_count: u32,
    filtering: crate::cors::Filtering,
    referrer: Option<Url>,
    crossed_origin: bool,
    cookies_stored: bool,
    // https://wicg.github.io/private-network-access/#ip-address-space
    address_space: crate::AddressSpace,
    // https://www.w3.org/TR/upgrade-insecure-requests/#upgrade-request — pre-upgrade URL of an insecure redirect hop for Report-Only CSP.
    upgraded_redirect: Option<Url>,
    recording: Option<SharedRecording>,
    from_cache: bool,
}

impl Response {
    // https://w3c.github.io/webdriver-bidi/#type-network-ResponseData
    #[must_use]
    pub fn from_cache(&self) -> bool {
        self.from_cache
    }

    #[must_use]
    pub fn upgraded_redirect(&self) -> Option<&Url> {
        self.upgraded_redirect.as_ref()
    }

    #[must_use]
    pub fn status(&self) -> u16 {
        self.status
    }

    #[must_use]
    pub fn status_text(&self) -> &str {
        &self.status_text
    }

    // https://fetch.spec.whatwg.org/#concept-response-type
    #[must_use]
    pub fn response_type(&self) -> crate::cors::ResponseType {
        self.filtering.response_type()
    }

    // https://fetch.spec.whatwg.org/#concept-filtered-response-opaque
    #[must_use]
    pub fn is_opaque(&self) -> bool {
        self.filtering.is_opaque()
    }

    // https://fetch.spec.whatwg.org/#concept-request-response-tainting
    #[must_use]
    pub fn crossed_origin(&self) -> bool {
        self.crossed_origin
    }

    // https://fetch.spec.whatwg.org/#concept-internal-response
    #[must_use]
    pub fn internal_headers(&self) -> &HeaderMap {
        &self.headers
    }

    // https://fetch.spec.whatwg.org/#concept-filtered-response
    #[must_use]
    pub fn filtered(&self) -> FilteredResponse<'_> {
        FilteredResponse { response: self }
    }

    #[must_use]
    pub fn final_url(&self) -> &Url {
        &self.final_url
    }

    #[must_use]
    pub fn final_method(&self) -> &Method {
        &self.final_method
    }

    #[must_use]
    pub fn redirect_count(&self) -> u32 {
        self.redirect_count
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#creating-and-initializing-a-document-object
    #[must_use]
    pub fn referrer(&self) -> Option<&Url> {
        self.referrer.as_ref()
    }

    #[must_use]
    pub fn cookies_stored(&self) -> bool {
        self.cookies_stored
    }

    // https://wicg.github.io/private-network-access/#ip-address-space
    #[must_use]
    pub fn address_space(&self) -> crate::AddressSpace {
        self.address_space
    }

    // https://fetch.spec.whatwg.org/#concept-filtered-response-opaque
    pub async fn into_body(self) -> Body {
        Body::decoded(self.body, &self.content_encoding, self.recording).await
    }
}
