use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use dial::body::{BodyEvent, BodyMode, BodyReader};
use dial::{Admission, BodyStream, DialDelivery, DialHead, Dialer, HttpCache, StreamInput};
use net::{Agent, AgentOptions, Method, Request, Transport};
use renderer::{DialFailure, DialKind, DialOutcome, DialRequest, ResponseBody, StreamId};
use tokio::sync::Semaphore;
use tokio::sync::mpsc::UnboundedSender;
use url::Url;

use crate::actor::{NavigationInitiator, TabId};
use crate::intercept::{
    AuthCredentials, AuthOutcome, AuthPromptEligibility, BeforeRequestAction, NetworkBroker,
    RequestMeta, ResponseAction, ResponseMeta,
};
use crate::wire::RendererAssignmentId;

// https://fetch.spec.whatwg.org/#keepalive-flag
const KEEPALIVE_QUOTA: usize = 65_536;

struct KeepaliveReservation {
    counter: Arc<AtomicUsize>,
    bytes: usize,
}

impl KeepaliveReservation {
    fn acquire(
        counter: &Arc<AtomicUsize>,
        request: &DialRequest,
    ) -> Result<Option<Self>, DialFailure> {
        if !request.keepalive {
            return Ok(None);
        }
        let Ok(length) = usize::try_from(request.body_len) else {
            return Err(DialFailure::Limit);
        };
        if length > KEEPALIVE_QUOTA {
            return Err(DialFailure::Limit);
        }
        let mut current = counter.load(Ordering::Relaxed);
        loop {
            let Some(next) = current.checked_add(length) else {
                return Err(DialFailure::Limit);
            };
            if next > KEEPALIVE_QUOTA {
                return Err(DialFailure::Limit);
            }
            match counter.compare_exchange_weak(current, next, Ordering::AcqRel, Ordering::Relaxed)
            {
                Ok(_) => {
                    return Ok(Some(Self {
                        counter: Arc::clone(counter),
                        bytes: length,
                    }));
                }
                Err(observed) => current = observed,
            }
        }
    }
}

impl Drop for KeepaliveReservation {
    fn drop(&mut self) {
        self.counter.fetch_sub(self.bytes, Ordering::AcqRel);
    }
}

pub(crate) use dial::dial_failure;

struct DialPermits {
    _global: tokio::sync::OwnedSemaphorePermit,
    _tab: tokio::sync::OwnedSemaphorePermit,
}

struct TabAdmission<'a> {
    global: &'a Arc<Semaphore>,
    tab: &'a Arc<Semaphore>,
}

impl Admission for TabAdmission<'_> {
    type Permit = DialPermits;

    async fn acquire(&self, deadline: Instant) -> Result<DialPermits, DialFailure> {
        let global = TabNetworkHandle::acquire(self.global, deadline).await?;
        let tab = TabNetworkHandle::acquire(self.tab, deadline).await?;
        Ok(DialPermits {
            _global: global,
            _tab: tab,
        })
    }
}

struct TabBodySink<'a> {
    handle: &'a TabNetworkHandle,
    owner: RendererAssignmentId,
}

fn dial_delivery<'a>(
    delivery: renderer::BodyDelivery,
    sink: &'a TabBodySink<'a>,
) -> DialDelivery<'a, DialPermits> {
    match delivery {
        renderer::BodyDelivery::Buffer => DialDelivery::Buffered,
        renderer::BodyDelivery::Stream => DialDelivery::Streamed(sink),
    }
}

impl BodyStream<DialPermits> for TabBodySink<'_> {
    fn start(&self, input: StreamInput<'_, DialPermits>) -> DialOutcome {
        self.handle.start_stream(
            input.request,
            input.sent,
            input.initiator,
            self.owner,
            *input.response,
            input.permit,
        )
    }
}

#[cfg(test)]
fn stored_bytes(outcome: &DialOutcome) -> usize {
    match &outcome.body {
        ResponseBody::Bytes(bytes) => bytes.len(),
        ResponseBody::Undecodable | ResponseBody::Streamed(_) => 0,
    }
}

enum StreamMessage {
    Chunk(Vec<u8>),
    End,
    Error(DialFailure),
}

const STREAM_CHUNK_DEPTH: usize = 16;

struct StreamEntry {
    owner: RendererAssignmentId,
    rx: Arc<tokio::sync::Mutex<tokio::sync::mpsc::Receiver<StreamMessage>>>,
    task: rt::JoinHandle<()>,
}

type StreamMap = Arc<Mutex<HashMap<StreamId, StreamEntry>>>;

fn abort_stream(entry: Option<StreamEntry>) {
    if let Some(entry) = entry {
        entry.task.abort();
    }
}

pub(crate) enum NavBody {
    Stream(net::Body),
    Bytes(Vec<u8>),
}

pub(crate) struct NavOutcome {
    pub head: renderer::ResponseHead,
    pub body: NavBody,
    pub status: u16,
    pub status_text: String,
    pub final_url: Url,
    pub headers: Vec<(String, String)>,
    pub request_meta: Option<RequestMeta>,
    _permit: Option<tokio::sync::OwnedSemaphorePermit>,
}

pub type TransportFactory = Arc<dyn Fn() -> Arc<dyn Transport> + Send + Sync>;

#[derive(Clone)]
pub enum TransportConfig {
    #[cfg(not(target_family = "wasm"))]
    Native(net::NativeOptions),
    Custom(TransportFactory),
}

impl TransportConfig {
    pub(crate) fn build(&self) -> Arc<dyn Transport> {
        match self {
            #[cfg(not(target_family = "wasm"))]
            Self::Native(native) => net::native_transport(native),
            Self::Custom(factory) => factory(),
        }
    }
}

impl TransportConfig {
    // https://w3c.github.io/webdriver-bidi/#command-browser-createUserContext
    pub(crate) fn for_user_context(&self) -> Self {
        match self {
            #[cfg(not(target_family = "wasm"))]
            Self::Native(native) => Self::Native(native.clone()),
            Self::Custom(factory) => Self::Custom(Arc::clone(factory)),
        }
    }
}

pub(crate) struct NetworkContext {
    agent: Agent,
    permits: NetworkPermits,
    cache: Arc<HttpCache>,
    streams: StreamMap,
    next_stream: Arc<AtomicU64>,
    broker: Arc<NetworkBroker>,
    user_context: crate::context::UserContextId,
    emulation: Arc<crate::context::ContextEmulation>,
    extensions: Arc<crate::extension::ExtensionRegistry>,
}

impl NetworkContext {
    pub(crate) fn new(
        mut options: AgentOptions,
        transport: Arc<dyn Transport>,
        broker: Arc<NetworkBroker>,
        user_context: crate::context::UserContextId,
        emulation: Arc<crate::context::ContextEmulation>,
        extensions: Arc<crate::extension::ExtensionRegistry>,
    ) -> Self {
        if options.timeout_per_call.is_none() {
            options.timeout_per_call = Some(dial::PAGE_FETCH_TIMEOUT);
        }
        let clock = options.clock.clone();
        Self {
            agent: Agent::with_transport(options, transport),
            cache: Arc::new(HttpCache::new(clock)),
            permits: NetworkPermits::new(),
            streams: Arc::new(Mutex::new(HashMap::new())),
            next_stream: Arc::new(AtomicU64::new(1)),
            broker,
            user_context,
            emulation,
            extensions,
        }
    }

    #[must_use]
    pub(crate) fn tab_handle(&self) -> TabNetworkHandle {
        TabNetworkHandle {
            dialer: Dialer::new(self.agent.clone(), Arc::clone(&self.cache)),
            permits: self.permits.clone(),
            tab: Arc::new(Semaphore::new(MAX_TAB_DIALS)),
            keepalive: Arc::new(AtomicUsize::new(0)),
            streams: Arc::clone(&self.streams),
            next_stream: Arc::clone(&self.next_stream),
            broker: Arc::clone(&self.broker),
            user_context: self.user_context.clone(),
            tab_id: None,
            overrides: Arc::new(Mutex::new(net::RequestOverrides::default())),
            emulation: Arc::clone(&self.emulation),
            extensions: Arc::clone(&self.extensions),
        }
    }

    pub(crate) fn identity(&self) -> net::ValidIdentity {
        self.agent.identity().clone()
    }

    pub(crate) fn clear_cache(&self) {
        self.cache.clear();
    }

    pub(crate) fn set_cache_disabled(&self, disabled: bool) {
        self.cache.set_disabled(disabled);
    }
}

#[derive(Clone)]
struct NetworkPermits {
    global: Arc<Semaphore>,
    navigation: Arc<Semaphore>,
}

impl NetworkPermits {
    fn new() -> Self {
        Self {
            global: Arc::new(Semaphore::new(MAX_GLOBAL_DIALS)),
            navigation: Arc::new(Semaphore::new(MAX_NAVIGATION_DIALS)),
        }
    }
}

const MAX_GLOBAL_DIALS: usize = 32;
const MAX_NAVIGATION_DIALS: usize = 8;
const MAX_TAB_DIALS: usize = 8;

#[derive(Clone)]
pub(crate) struct TabNetworkHandle {
    dialer: Dialer,
    permits: NetworkPermits,
    tab: Arc<Semaphore>,
    keepalive: Arc<AtomicUsize>,
    streams: StreamMap,
    next_stream: Arc<AtomicU64>,
    broker: Arc<NetworkBroker>,
    user_context: crate::context::UserContextId,
    tab_id: Option<TabId>,
    overrides: Arc<Mutex<net::RequestOverrides>>,
    emulation: Arc<crate::context::ContextEmulation>,
    extensions: Arc<crate::extension::ExtensionRegistry>,
}

impl TabNetworkHandle {
    #[must_use]
    pub(crate) fn with_tab(mut self, tab: crate::TabId) -> Self {
        self.tab_id = Some(tab);
        self.dialer = self.dialer.with_owner(tab.get());
        self
    }

    #[must_use]
    pub(crate) fn broker(&self) -> &Arc<NetworkBroker> {
        &self.broker
    }

    fn tab_id(&self) -> Option<TabId> {
        self.tab_id
    }

    fn current_overrides(&self) -> net::RequestOverrides {
        let mut overrides = self
            .overrides
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        if overrides.identity.is_none() {
            overrides.identity = self.emulation.identity();
        }
        // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-emulated-language
        if let Some(locale) = self.emulation.locale(self.tab_id) {
            let base = overrides
                .identity
                .take()
                .unwrap_or_else(|| self.dialer.agent().identity().clone());
            overrides.identity = Some(base.localized(&locale));
        }
        overrides
    }

    // https://w3c.github.io/webdriver-bidi/#command-emulation-setUserAgentOverride
    #[must_use]
    pub(crate) fn identity_override(&self) -> Option<net::ValidIdentity> {
        self.current_overrides().identity
    }

    pub(crate) fn set_identity(&self, identity: Option<net::ValidIdentity>) {
        self.overrides
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .identity = identity;
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setExtraHTTPHeaders
    pub(crate) fn set_extra_headers(
        &self,
        headers: &[(String, String)],
    ) -> Result<(), net::HeaderError> {
        let parsed = net::RequestOverrides::parse_extra_headers(headers)?;
        self.overrides
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .extra_headers = parsed;
        Ok(())
    }

    #[must_use]
    pub(crate) fn identity(&self) -> net::ValidIdentity {
        self.identity_override()
            .unwrap_or_else(|| self.dialer.agent().identity().clone())
    }

    pub(crate) fn dial_navigation(
        &self,
        epoch: u64,
        url: Url,
        initiator: Option<NavigationInitiator>,
        reply: UnboundedSender<(u64, Result<NavOutcome, DialFailure>)>,
        mut cancel: tokio::sync::watch::Receiver<bool>,
    ) -> rt::JoinHandle<()> {
        let network = self.clone();
        rt::spawn(async move {
            let result = tokio::select! {
                biased;
                _ = cancel.changed() => Err(DialFailure::Cancelled),
                result = network.navigate(&url, initiator.as_ref()) => result,
            };
            let _send_result = reply.send((epoch, result));
        })
    }

    // https://w3c.github.io/webdriver-bidi/#get-the-request-data
    fn begin_navigation(
        &self,
        url: &Url,
        source: Option<&NavigationInitiator>,
        deadline: Instant,
    ) -> Option<RequestMeta> {
        let mut meta = self.broker.is_active().then(|| RequestMeta {
            request_id: self.broker.next_request_id(),
            tab: self.tab_id(),
            user_context: self.user_context.clone(),
            frame: renderer::FrameId::MAIN,
            is_navigation: true,
            url: url.clone(),
            method: Method::GET.as_str().to_owned(),
            headers: Vec::new(),
            cookies: Vec::new(),
            resource_type: "Document".to_owned(),
        })?;
        let probe = self.build_nav_request(
            PreparedNavRequest {
                url: url.clone(),
                method: Method::GET,
                headers: None,
                body: None,
                credentials: None,
                cookie_header: None,
            },
            source,
            deadline,
        );
        if let Some((cookie, records)) = self.dialer.agent().outbound_cookies(&probe) {
            set_cookie_header(&mut meta.headers, &cookie);
            meta.cookies = records;
        }
        Some(meta)
    }

    async fn navigate(
        &self,
        url: &Url,
        source: Option<&NavigationInitiator>,
    ) -> Result<NavOutcome, DialFailure> {
        let started = Instant::now();
        let redacted = crate::actor::log_url(url);
        logging::trace!(target: "browser::net", "nav start {redacted}");
        let deadline = self.dialer.agent().clock().monotonic() + dial::PAGE_FETCH_TIMEOUT;
        let permits =
            Self::acquire(&self.permits.navigation, started + dial::PAGE_FETCH_TIMEOUT).await?;
        let tab = self.tab_id();
        let mut request_meta = self.begin_navigation(url, source, deadline);
        if self.broker.is_blocked_url(tab, url.as_str()) {
            if let Some(ref meta) = request_meta {
                self.broker.emit_before_request_unblocked(meta);
                self.broker
                    .fetch_error(meta, url, "net::ERR_BLOCKED_BY_CLIENT");
            }
            return Err(DialFailure::Cancelled);
        }
        if url.scheme() == crate::extension::EXTENSION_SCHEME {
            return self.extension_navigation(url, source, request_meta);
        }
        let mut prepared = match self
            .intercept_before_nav(request_meta.as_mut(), url, source, deadline)
            .await?
        {
            NavIntercept::Synthetic(outcome) => return Ok(*outcome),
            NavIntercept::Request(prepared) => *prepared,
        };
        let target_url = prepared.url.clone();
        let request_origin =
            source.map_or_else(url::Origin::new_opaque, |source| source.origin.clone());
        let mut permits = permits;
        loop {
            let request = self.build_nav_request(prepared.clone(), source, deadline);
            let probe = request.clone();
            let response = match self.dialer.agent().send(request).await {
                Ok(response) => response,
                Err(error) => {
                    logging::trace!(
                        target: "browser::net",
                        "nav failed {redacted} in {:?}: {error:?}",
                        started.elapsed()
                    );
                    let failure = dial_failure(&error);
                    if let Some(ref meta) = request_meta {
                        self.broker
                            .fetch_error(meta, &target_url, &format!("{failure:?}"));
                    }
                    return Err(failure);
                }
            };
            logging::trace!(
                target: "browser::net",
                "nav head {redacted} -> {} {} in {:?}",
                response.status(),
                crate::actor::log_url(response.final_url()),
                started.elapsed()
            );
            match self
                .finish_nav_response(response, &probe, request_meta, permits, &request_origin)
                .await?
            {
                NavStep::Done(outcome) => return Ok(*outcome),
                NavStep::RetryWithCredentials(retry) => {
                    let NavRetry {
                        credentials,
                        request_meta: meta,
                        permits: held,
                        url,
                        method,
                    } = *retry;
                    prepared.retry_with_credentials(url, method, credentials);
                    request_meta = meta;
                    permits = held;
                }
            }
        }
    }

    async fn intercept_before_nav(
        &self,
        request_meta: Option<&mut RequestMeta>,
        url: &Url,
        source: Option<&NavigationInitiator>,
        deadline: Instant,
    ) -> Result<NavIntercept, DialFailure> {
        let mut prepared = PreparedNavRequest {
            url: url.clone(),
            method: Method::GET,
            headers: None,
            body: None,
            credentials: None,
            cookie_header: None,
        };
        let Some(meta) = request_meta else {
            return Ok(NavIntercept::Request(Box::new(prepared)));
        };
        match self.broker.before_request_sent(meta).await {
            BeforeRequestAction::Proceed => Ok(NavIntercept::Request(Box::new(prepared))),
            BeforeRequestAction::Continue {
                url: next_url,
                method: next_method,
                headers,
                body,
                cookie_header,
            } => {
                if let Some(spec) = next_url
                    && let Ok(parsed) = Url::parse(&spec)
                {
                    prepared.url = parsed.clone();
                    meta.url = parsed;
                }
                if let Some(name) = next_method
                    && let Ok(parsed) = Method::parse(&name)
                {
                    parsed.as_str().clone_into(&mut meta.method);
                    prepared.method = parsed;
                }
                if let Some(ref hdrs) = headers {
                    meta.headers.clone_from(hdrs);
                }
                prepared.headers = headers;
                prepared.body = body;
                if let Some(ref cookie) = cookie_header {
                    set_cookie_header(&mut meta.headers, cookie);
                    filter_request_cookies(&mut meta.cookies, cookie);
                }
                prepared.cookie_header = cookie_header;
                Ok(NavIntercept::Request(Box::new(prepared)))
            }
            BeforeRequestAction::ProvideResponse {
                status,
                reason_phrase,
                headers,
                body,
            } => {
                let probe = self.build_nav_request(prepared.clone(), source, deadline);
                Ok(NavIntercept::Synthetic(Box::new(
                    self.synthetic_nav_outcome(
                        &probe,
                        meta.clone(),
                        SyntheticResponse {
                            url: prepared.url,
                            status,
                            reason_phrase,
                            headers,
                            body,
                            emit_started: true,
                        },
                    ),
                )))
            }
            BeforeRequestAction::Fail => {
                self.broker
                    .fetch_error(meta, &prepared.url, "net::ERR_FAILED");
                Err(DialFailure::Connect)
            }
        }
    }

    fn build_nav_request(
        &self,
        prepared: PreparedNavRequest,
        source: Option<&NavigationInitiator>,
        deadline: Instant,
    ) -> Request {
        let navigation =
            net::Navigation::document(source.is_none_or(|source| source.user_activated));
        let mut request = dial::navigation_request(
            &prepared.url,
            source.map(|source| &source.origin),
            deadline,
            navigation,
        );
        request.method = prepared.method;
        request.credentials = prepared
            .credentials
            .map(|credentials| net::BasicCredentials {
                username: credentials.username,
                password: credentials.password,
            });
        request.overrides = self.current_overrides();
        request.owner = self.tab_id().map(TabId::get);
        if let Some(headers) = prepared.headers {
            for (name, value) in headers {
                let _ = request.headers.append(&name, value);
            }
        }
        if let Some(body) = prepared.body {
            request.body = Some(body);
        }
        request.cookie_header = prepared.cookie_header;
        if let Some(source) = source {
            // https://w3c.github.io/webappsec-referrer-policy/#determine-requests-referrer
            request.referrer = match &source.referrer {
                Some(referrer) => net::Referrer::Client(net::ReferrerClient {
                    origin: source.origin.clone(),
                    url: referrer.clone(),
                }),
                None => net::Referrer::NoReferrer,
            };
            request.referrer_policy = source.referrer_policy;
        }
        request
    }

    async fn finish_nav_response(
        &self,
        response: net::Response,
        request: &net::Request,
        request_meta: Option<RequestMeta>,
        permits: tokio::sync::OwnedSemaphorePermit,
        request_origin: &url::Origin,
    ) -> Result<NavStep, DialFailure> {
        // https://fetch.spec.whatwg.org/#concept-request-response-tainting
        let tainting = response.response_type();
        // https://fetch.spec.whatwg.org/#http-redirect-fetch
        let final_method = response.final_method().clone();
        let mut nav = NavResponse::new(&response);
        if let Some(ref meta) = request_meta {
            match self.broker.response_started(meta, &nav.meta()).await {
                ResponseAction::Proceed => {}
                ResponseAction::Modify {
                    status,
                    reason_phrase,
                    headers: new_headers,
                } => {
                    if let Some(ref next) = new_headers {
                        self.store_intercepted_cookies(request, &nav.final_url, &nav.headers, next);
                    }
                    nav.apply(status, reason_phrase, new_headers);
                }
                ResponseAction::ProvideResponse {
                    status,
                    reason_phrase,
                    headers,
                    body,
                } => {
                    return Ok(NavStep::Done(Box::new(self.synthetic_nav_outcome(
                        request,
                        meta.clone(),
                        SyntheticResponse {
                            url: nav.final_url,
                            status,
                            reason_phrase,
                            headers,
                            body,
                            emit_started: false,
                        },
                    ))));
                }
                ResponseAction::Fail => {
                    self.broker
                        .fetch_error(meta, &nav.final_url, "net::ERR_FAILED");
                    return Err(DialFailure::Connect);
                }
            }
            let resp_meta = nav.meta();
            let eligibility = AuthPromptEligibility::for_response(
                request_origin,
                net::cors::CredentialsMode::Include,
                &resp_meta.url,
                tainting,
                true,
            );
            if let Some(step) = self
                .authenticate_nav_response(request, meta, &resp_meta, eligibility)
                .await?
            {
                drop(response);
                return Ok(match step {
                    NavAuth::Retry(credentials) => {
                        NavStep::RetryWithCredentials(Box::new(NavRetry {
                            credentials,
                            request_meta,
                            permits,
                            url: resp_meta.url,
                            method: final_method,
                        }))
                    }
                    NavAuth::Done(outcome) => NavStep::Done(outcome),
                });
            }
        }
        let body = response.into_body().await;
        Ok(NavStep::Done(Box::new(NavOutcome {
            head: nav.head,
            body: NavBody::Stream(body),
            status: nav.status,
            status_text: nav.status_text,
            final_url: nav.final_url,
            headers: nav.headers,
            request_meta,
            _permit: Some(permits),
        })))
    }

    async fn authenticate_nav_response(
        &self,
        request: &net::Request,
        meta: &RequestMeta,
        resp: &ResponseMeta,
        eligibility: AuthPromptEligibility,
    ) -> Result<Option<NavAuth>, DialFailure> {
        match self.broker.auth_required(meta, resp, eligibility).await {
            AuthOutcome::Deliver => Ok(None),
            AuthOutcome::Retry(credentials) => Ok(Some(NavAuth::Retry(credentials))),
            AuthOutcome::ProvideResponse {
                status,
                reason_phrase,
                headers,
                body,
            } => Ok(Some(NavAuth::Done(Box::new(self.synthetic_nav_outcome(
                request,
                meta.clone(),
                SyntheticResponse {
                    url: resp.url.clone(),
                    status,
                    reason_phrase,
                    headers,
                    body,
                    emit_started: false,
                },
            ))))),
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/extension_protocols.cc — the browser answers a chrome-extension navigation from the installed package
    fn extension_navigation(
        &self,
        url: &Url,
        source: Option<&NavigationInitiator>,
        request_meta: Option<RequestMeta>,
    ) -> Result<NavOutcome, DialFailure> {
        let requester = crate::extension::ExtensionRequester::from_initiator(
            source.map(|source| &source.origin),
        );
        let served = match self.extensions.serve(url, &requester) {
            Ok(served) => served,
            Err(error) => {
                if let Some(ref meta) = request_meta {
                    self.broker.emit_before_request_unblocked(meta);
                    self.broker.fetch_error(meta, url, error.net_error());
                }
                logging::debug!(
                    target: "browser::net",
                    "extension navigation failed for {}: {error}",
                    crate::actor::log_url(url)
                );
                return Err(DialFailure::Cancelled);
            }
        };
        if let Some(ref meta) = request_meta {
            self.emit_extension_response(meta, url, &served.headers, &served.body);
        }
        let head = renderer::ResponseHead::http(
            200,
            url.clone(),
            Some(served.content_type),
            &served.headers,
            net::AddressSpace::Local,
        );
        Ok(NavOutcome {
            head,
            body: NavBody::Bytes(served.body),
            status: 200,
            status_text: "OK".to_owned(),
            final_url: url.clone(),
            headers: served.headers,
            request_meta,
            _permit: None,
        })
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/extension_protocols.cc — the browser answers a chrome-extension subresource from the installed package
    fn extension_dial(
        &self,
        request: &DialRequest,
        initiator: &url::Origin,
        request_meta: Option<&RequestMeta>,
    ) -> Result<DialOutcome, DialFailure> {
        let requester = crate::extension::ExtensionRequester::from_initiator(Some(initiator));
        let served = match self.extensions.serve(&request.url, &requester) {
            Ok(served) => served,
            Err(error) => {
                if let Some(meta) = request_meta {
                    self.broker.emit_before_request_unblocked(meta);
                    self.broker
                        .fetch_error(meta, &request.url, error.net_error());
                }
                logging::debug!(
                    target: "browser::net",
                    "extension request failed for {}: {error}",
                    crate::actor::log_url(&request.url)
                );
                return Err(DialFailure::Cancelled);
            }
        };
        if let Some(meta) = request_meta {
            self.emit_extension_response(meta, &request.url, &served.headers, &served.body);
        }
        Ok(DialOutcome {
            status: 200,
            status_text: "OK".to_owned(),
            final_url: request.url.clone(),
            final_method: request.method.clone(),
            content_type: Some(served.content_type),
            headers: served.headers,
            body: ResponseBody::Bytes(served.body),
            response_type: net::cors::ResponseType::Basic,
            crossed_origin: served.crossed_origin,
            redirect_count: 0,
            cookies_stored: false,
            referrer: None,
            address_space: net::AddressSpace::Local,
        })
    }

    fn emit_extension_response(
        &self,
        meta: &RequestMeta,
        url: &Url,
        headers: &[(String, String)],
        body: &[u8],
    ) {
        let response = ResponseMeta {
            url: url.clone(),
            status: 200,
            status_text: "OK".to_owned(),
            headers: headers.to_vec(),
            mime_type: mime_from_headers(headers),
            from_cache: false,
        };
        self.broker.emit_before_request_unblocked(meta);
        self.broker.emit_response_started_unblocked(meta, &response);
        self.broker.record_body(meta.request_id, meta.tab, body);
        self.broker.response_completed(meta, &response, body.len());
    }

    fn synthetic_nav_outcome(
        &self,
        request: &net::Request,
        meta: RequestMeta,
        resp: SyntheticResponse,
    ) -> NavOutcome {
        self.store_intercepted_cookies(request, &resp.url, &[], &resp.headers);
        let ct = net::combined_header_in(&resp.headers, "content-type");
        let mime = mime_from_headers(&resp.headers);
        let head = renderer::ResponseHead::http(
            resp.status,
            resp.url.clone(),
            ct,
            &resp.headers,
            net::AddressSpace::Public,
        );
        let resp_meta = ResponseMeta {
            url: resp.url.clone(),
            status: resp.status,
            status_text: resp.reason_phrase.clone(),
            headers: resp.headers.clone(),
            mime_type: mime,
            from_cache: false,
        };
        if resp.emit_started {
            self.broker
                .emit_response_started_unblocked(&meta, &resp_meta);
        }
        self.broker
            .record_body(meta.request_id, meta.tab, &resp.body);
        self.broker
            .response_completed(&meta, &resp_meta, resp.body.len());
        NavOutcome {
            head,
            body: NavBody::Bytes(resp.body),
            status: resp.status,
            status_text: resp.reason_phrase,
            final_url: resp.url,
            headers: resp.headers,
            request_meta: Some(meta),
            _permit: None,
        }
    }

    fn begin_dial(
        &self,
        request: &DialRequest,
    ) -> Result<(Option<RequestMeta>, Option<KeepaliveReservation>), DialFailure> {
        let keepalive = KeepaliveReservation::acquire(&self.keepalive, request)?;
        let tab = self.tab_id();
        let frame = request.frame.unwrap_or(renderer::FrameId::MAIN);
        let is_navigation = request.policy == renderer::RequestPolicy::FrameLoad;
        let request_meta = self.broker.is_active().then(|| RequestMeta {
            request_id: self.broker.next_request_id(),
            tab,
            user_context: self.user_context.clone(),
            frame,
            is_navigation,
            url: request.url.clone(),
            method: request.method.as_str().to_owned(),
            headers: request.headers.clone(),
            cookies: Vec::new(),
            resource_type: resource_type_for(request.policy.kind()).to_owned(),
        });
        if self.broker.is_blocked_url(tab, request.url.as_str()) {
            if let Some(ref meta) = request_meta {
                self.broker.emit_before_request_unblocked(meta);
                self.broker
                    .fetch_error(meta, &request.url, "net::ERR_BLOCKED_BY_CLIENT");
            }
            return Err(DialFailure::Cancelled);
        }
        Ok((request_meta, keepalive))
    }

    // https://websockets.spec.whatwg.org/#websocket-opening-handshake
    pub(crate) async fn websocket(
        &self,
        mut request: net::WebSocketRequest,
    ) -> Result<net::WireWebSocket, DialFailure> {
        let deadline = Instant::now() + dial::PAGE_FETCH_TIMEOUT;
        let admission = TabAdmission {
            global: &self.permits.global,
            tab: &self.tab,
        };
        let _permit = admission.acquire(deadline).await?;
        // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch — the opening handshake shares the page's fetch budget
        request.deadline = Some(deadline);
        self.dialer
            .agent()
            .websocket(request)
            .await
            .map_err(|error| dial_failure(&error))
    }

    pub(crate) async fn dial_request(
        &self,
        request: &DialRequest,
        initiator: &url::Origin,
        initiator_space: net::AddressSpace,
        owner: RendererAssignmentId,
        redirect: Option<&net::RequestRedirectGate>,
    ) -> Result<DialOutcome, DialFailure> {
        let started = Instant::now();
        let (mut request_meta, _keepalive) = self.begin_dial(request)?;
        if request.url.scheme() == crate::extension::EXTENSION_SCHEME {
            return self.extension_dial(request, initiator, request_meta.as_ref());
        }
        let dial_initiator = dial::Initiator {
            origin: initiator,
            space: initiator_space,
            redirect,
        };
        if let Some(meta) = request_meta.as_mut() {
            self.record_request_cookies(meta, request, dial_initiator, started);
        }
        logging::trace!(
            target: "browser::net",
            "request start {:?} {}",
            request.policy.kind(),
            crate::actor::log_url(&request.url)
        );
        let modified_request = match self
            .intercept_before_dial(request_meta.as_mut(), request, dial_initiator)
            .await?
        {
            DialIntercept::Synthetic(outcome) => return Ok(outcome),
            DialIntercept::Continue(modified) => modified,
        };
        let effective = modified_request.as_ref().unwrap_or(request);
        let admission = TabAdmission {
            global: &self.permits.global,
            tab: &self.tab,
        };
        let sink = TabBodySink {
            handle: self,
            owner,
        };
        let mut retry: Option<DialRequest> = None;
        let mut credentials: Option<AuthCredentials> = None;
        loop {
            let current = retry.as_ref().unwrap_or(effective);
            let basic = credentials
                .as_ref()
                .map(|credentials| net::BasicCredentials {
                    username: credentials.username.clone(),
                    password: credentials.password.clone(),
                });
            let options = dial::DialOptions {
                overrides: self.current_overrides(),
                credentials: basic,
            };
            let delivery = dial_delivery(current.delivery, &sink);
            let result = self
                .dialer
                .dial(
                    current,
                    dial_initiator,
                    owner.get(),
                    options,
                    &admission,
                    delivery,
                )
                .await;
            let result = match result {
                Ok(outcome) => {
                    match self
                        .intercept_dial_response(
                            request_meta.as_ref(),
                            owner,
                            outcome,
                            InterceptedDial {
                                request: current,
                                initiator: dial_initiator,
                            },
                        )
                        .await
                    {
                        Ok(DialStep::Done(outcome)) => Ok(*outcome),
                        Ok(DialStep::RetryWithCredentials(retry_step)) => {
                            let mut next = current.clone();
                            retry_dial_request(&mut next, &retry_step);
                            credentials = Some(retry_step.credentials.clone());
                            retry = Some(next);
                            continue;
                        }
                        Err(failure) => Err(failure),
                    }
                }
                Err(failure) => {
                    if let Some(ref meta) = request_meta {
                        self.broker
                            .fetch_error(meta, &current.url, &format!("{failure:?}"));
                    }
                    Err(failure)
                }
            };
            trace_dial_result(current, started, result.as_ref());
            return result;
        }
    }

    // https://w3c.github.io/webdriver-bidi/#get-the-request-data
    fn record_request_cookies(
        &self,
        meta: &mut RequestMeta,
        request: &DialRequest,
        initiator: dial::Initiator<'_>,
        started: Instant,
    ) {
        if let Ok(probe) = dial::outbound_request(
            request,
            initiator,
            started + dial::PAGE_FETCH_TIMEOUT,
            &HashMap::new(),
        ) && let Some((cookie, records)) = self.dialer.agent().outbound_cookies(&probe)
        {
            set_cookie_header(&mut meta.headers, &cookie);
            meta.cookies = records;
        }
    }

    async fn intercept_before_dial(
        &self,
        request_meta: Option<&mut RequestMeta>,
        request: &DialRequest,
        initiator: dial::Initiator<'_>,
    ) -> Result<DialIntercept, DialFailure> {
        let Some(meta) = request_meta else {
            return Ok(DialIntercept::Continue(None));
        };
        match self.broker.before_request_sent(meta).await {
            BeforeRequestAction::Proceed => Ok(DialIntercept::Continue(None)),
            BeforeRequestAction::Continue {
                url,
                method,
                headers,
                body,
                cookie_header,
            } => {
                let mut next = request.clone();
                if let Some(spec) = url
                    && let Ok(parsed) = Url::parse(&spec)
                {
                    meta.url = parsed.clone();
                    next.url = parsed;
                }
                if let Some(name) = method
                    && let Ok(parsed) = Method::parse(&name)
                {
                    parsed.as_str().clone_into(&mut meta.method);
                    next.method = parsed;
                }
                if let Some(hdrs) = headers {
                    meta.headers.clone_from(&hdrs);
                    next.headers = hdrs;
                }
                if let Some(bytes) = body {
                    next.body = bytes;
                }
                if let Some(ref cookie) = cookie_header {
                    set_cookie_header(&mut meta.headers, cookie);
                    filter_request_cookies(&mut meta.cookies, cookie);
                }
                next.cookie_header = cookie_header;
                Ok(DialIntercept::Continue(Some(next)))
            }
            BeforeRequestAction::ProvideResponse {
                status,
                reason_phrase,
                headers,
                body,
            } => {
                let probe = self.outbound_probe(request, initiator);
                Ok(DialIntercept::Synthetic(self.synthetic_dial_outcome(
                    probe.as_ref(),
                    meta,
                    SyntheticResponse {
                        url: request.url.clone(),
                        status,
                        reason_phrase,
                        headers,
                        body,
                        emit_started: true,
                    },
                )))
            }
            BeforeRequestAction::Fail => {
                self.broker
                    .fetch_error(meta, &request.url, "net::ERR_FAILED");
                Err(DialFailure::Connect)
            }
        }
    }

    async fn intercept_dial_response(
        &self,
        request_meta: Option<&RequestMeta>,
        owner: RendererAssignmentId,
        mut outcome: DialOutcome,
        source: InterceptedDial<'_>,
    ) -> Result<DialStep, DialFailure> {
        let Some(meta) = request_meta else {
            return Ok(DialStep::Done(Box::new(outcome)));
        };
        let eligibility = AuthPromptEligibility::for_response(
            source.initiator.origin,
            source.request.policy.cors().credentials,
            &outcome.final_url,
            outcome.response_type,
            source.request.user_prompts,
        );
        let mime = mime_from_headers(&outcome.headers);
        let resp_meta = ResponseMeta {
            url: outcome.final_url.clone(),
            status: outcome.status,
            status_text: outcome.status_text.clone(),
            headers: outcome.headers.clone(),
            mime_type: mime,
            from_cache: false,
        };
        match self.broker.response_started(meta, &resp_meta).await {
            ResponseAction::Proceed => {
                self.authenticate_dial_response(
                    meta,
                    owner,
                    outcome,
                    resp_meta,
                    eligibility,
                    source,
                )
                .await
            }
            ResponseAction::Modify {
                status,
                reason_phrase,
                headers,
            } => {
                if let Some(code) = status {
                    outcome.status = code;
                }
                if let Some(phrase) = reason_phrase {
                    outcome.status_text = phrase;
                }
                if let Some(hdrs) = headers {
                    if self.store_dial_intercepted_cookies(source, &outcome, &hdrs) {
                        outcome.cookies_stored = true;
                    }
                    outcome.content_type = net::combined_header_in(&hdrs, "content-type");
                    outcome.headers = hdrs;
                }
                let updated = ResponseMeta {
                    url: outcome.final_url.clone(),
                    status: outcome.status,
                    status_text: outcome.status_text.clone(),
                    headers: outcome.headers.clone(),
                    mime_type: mime_from_headers(&outcome.headers),
                    from_cache: false,
                };
                self.authenticate_dial_response(meta, owner, outcome, updated, eligibility, source)
                    .await
            }
            ResponseAction::ProvideResponse {
                status,
                reason_phrase,
                headers,
                body,
            } => {
                if let ResponseBody::Streamed(stream) = outcome.body {
                    self.cancel_stream(owner, stream);
                }
                let probe = self.outbound_probe(source.request, source.initiator);
                Ok(DialStep::Done(Box::new(self.synthetic_dial_outcome(
                    probe.as_ref(),
                    meta,
                    SyntheticResponse {
                        url: outcome.final_url,
                        status,
                        reason_phrase,
                        headers,
                        body,
                        emit_started: false,
                    },
                ))))
            }
            ResponseAction::Fail => {
                if let ResponseBody::Streamed(stream) = outcome.body {
                    self.cancel_stream(owner, stream);
                }
                self.broker
                    .fetch_error(meta, &outcome.final_url, "net::ERR_FAILED");
                Err(DialFailure::Connect)
            }
        }
    }

    async fn authenticate_dial_response(
        &self,
        meta: &RequestMeta,
        owner: RendererAssignmentId,
        outcome: DialOutcome,
        resp: ResponseMeta,
        eligibility: AuthPromptEligibility,
        source: InterceptedDial<'_>,
    ) -> Result<DialStep, DialFailure> {
        match self.broker.auth_required(meta, &resp, eligibility).await {
            AuthOutcome::Deliver => {
                self.record_dial_completed(meta, &outcome, &resp);
                Ok(DialStep::Done(Box::new(outcome)))
            }
            AuthOutcome::Retry(credentials) => {
                let final_method = outcome.final_method.clone();
                if let ResponseBody::Streamed(stream) = outcome.body {
                    self.cancel_stream(owner, stream);
                }
                Ok(DialStep::RetryWithCredentials(Box::new(DialRetry {
                    credentials,
                    url: resp.url,
                    method: final_method,
                })))
            }
            AuthOutcome::ProvideResponse {
                status,
                reason_phrase,
                headers,
                body,
            } => {
                if let ResponseBody::Streamed(stream) = outcome.body {
                    self.cancel_stream(owner, stream);
                }
                let probe = self.outbound_probe(source.request, source.initiator);
                Ok(DialStep::Done(Box::new(self.synthetic_dial_outcome(
                    probe.as_ref(),
                    meta,
                    SyntheticResponse {
                        url: outcome.final_url,
                        status,
                        reason_phrase,
                        headers,
                        body,
                        emit_started: false,
                    },
                ))))
            }
        }
    }

    fn record_dial_completed(
        &self,
        meta: &RequestMeta,
        outcome: &DialOutcome,
        resp: &ResponseMeta,
    ) {
        let body_len = match &outcome.body {
            ResponseBody::Bytes(bytes) => {
                self.broker.record_body(meta.request_id, meta.tab, bytes);
                bytes.len()
            }
            ResponseBody::Undecodable | ResponseBody::Streamed(_) => 0,
        };
        self.broker.response_completed(meta, resp, body_len);
    }

    fn synthetic_dial_outcome(
        &self,
        request: Option<&net::Request>,
        meta: &RequestMeta,
        resp: SyntheticResponse,
    ) -> DialOutcome {
        let cookies_stored = request.is_some_and(|request| {
            self.store_intercepted_cookies(request, &resp.url, &[], &resp.headers)
        });
        let content_type = net::combined_header_in(&resp.headers, "content-type");
        let mime = mime_from_headers(&resp.headers);
        let resp_meta = ResponseMeta {
            url: resp.url.clone(),
            status: resp.status,
            status_text: resp.reason_phrase.clone(),
            headers: resp.headers.clone(),
            mime_type: mime,
            from_cache: false,
        };
        if resp.emit_started {
            self.broker
                .emit_response_started_unblocked(meta, &resp_meta);
        }
        self.broker
            .record_body(meta.request_id, meta.tab, &resp.body);
        self.broker
            .response_completed(meta, &resp_meta, resp.body.len());
        DialOutcome {
            status: resp.status,
            status_text: resp.reason_phrase,
            final_url: resp.url,
            final_method: Method::GET,
            content_type,
            headers: resp.headers,
            body: ResponseBody::Bytes(resp.body),
            response_type: net::cors::ResponseType::Basic,
            crossed_origin: false,
            redirect_count: 0,
            cookies_stored,
            referrer: None,
            address_space: net::AddressSpace::Public,
        }
    }

    fn outbound_probe(
        &self,
        request: &DialRequest,
        initiator: dial::Initiator<'_>,
    ) -> Option<net::Request> {
        dial::outbound_request(
            request,
            initiator,
            self.dialer.agent().clock().monotonic() + dial::PAGE_FETCH_TIMEOUT,
            &HashMap::new(),
        )
        .ok()
    }

    fn store_dial_intercepted_cookies(
        &self,
        source: InterceptedDial<'_>,
        outcome: &DialOutcome,
        delivered: &[(String, String)],
    ) -> bool {
        self.outbound_probe(source.request, source.initiator)
            .is_some_and(|probe| {
                self.store_intercepted_cookies(
                    &probe,
                    &outcome.final_url,
                    &outcome.headers,
                    delivered,
                )
            })
    }

    // https://w3c.github.io/webdriver-bidi/#update-the-response
    fn store_intercepted_cookies(
        &self,
        request: &net::Request,
        url: &Url,
        received: &[(String, String)],
        delivered: &[(String, String)],
    ) -> bool {
        let mut already: Vec<&str> = received
            .iter()
            .filter(|(name, _)| name.eq_ignore_ascii_case("set-cookie"))
            .map(|(_, value)| value.as_str())
            .collect();
        let mut added = Vec::new();
        for (name, value) in delivered {
            if !name.eq_ignore_ascii_case("set-cookie") {
                continue;
            }
            match already.iter().position(|seen| *seen == value) {
                Some(pos) => {
                    already.swap_remove(pos);
                }
                None => added.push(value.clone()),
            }
        }
        !added.is_empty()
            && self
                .dialer
                .agent()
                .store_response_cookies(request, url, &added)
    }

    fn start_stream(
        &self,
        request: &DialRequest,
        sent: &[(String, String)],
        initiator: &url::Origin,
        owner: RendererAssignmentId,
        response: net::Response,
        permits: DialPermits,
    ) -> DialOutcome {
        let cache = self.dialer.cache();
        let head = DialHead::for_policy(request.policy, &response);
        let opaque = head.null_body();
        let mut outcome = head.into_outcome(ResponseBody::Bytes(Vec::new()));
        // https://www.rfc-editor.org/rfc/rfc9111#section-4.4
        cache.invalidate_unsafe(request, owner.get(), &outcome);
        // https://fetch.spec.whatwg.org/#concept-filtered-response-opaque
        if opaque {
            return outcome;
        }
        let (tx, rx) = tokio::sync::mpsc::channel(STREAM_CHUNK_DEPTH);
        let store = cache
            .may_store(request, sent, &outcome)
            .then(|| PendingStore {
                outcome: outcome.clone(),
                cache: Arc::clone(cache),
                request: request.clone(),
                sent: sent.to_vec(),
                initiator: initiator.clone(),
                partition: owner.get(),
            });
        let task = spawn_stream_body(StreamJob {
            response,
            integrity: request.integrity.clone(),
            store,
            permits,
            kind: request.policy.kind(),
            url: crate::actor::log_url(&request.url),
            tx,
        });
        let id = StreamId::mint(self.next_stream.fetch_add(1, Ordering::Relaxed));
        self.streams
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(
                id,
                StreamEntry {
                    owner,
                    rx: Arc::new(tokio::sync::Mutex::new(rx)),
                    task,
                },
            );
        outcome.body = ResponseBody::Streamed(id);
        outcome
    }

    pub(crate) async fn read_stream(
        &self,
        owner: RendererAssignmentId,
        id: StreamId,
    ) -> Result<Option<Vec<u8>>, DialFailure> {
        let rx = self
            .streams
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&id)
            .filter(|entry| entry.owner == owner)
            .map(|entry| Arc::clone(&entry.rx));
        let Some(rx) = rx else {
            return Ok(None);
        };
        let mut rx = rx.lock().await;
        match rx.recv().await {
            Some(StreamMessage::Chunk(bytes)) => Ok(Some(bytes)),
            Some(StreamMessage::End) | None => {
                self.remove_stream(id);
                Ok(None)
            }
            Some(StreamMessage::Error(failure)) => {
                self.remove_stream(id);
                Err(failure)
            }
        }
    }

    pub(crate) fn cancel_stream(&self, owner: RendererAssignmentId, id: StreamId) {
        use std::collections::hash_map::Entry;
        let mut streams = self
            .streams
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Entry::Occupied(entry) = streams.entry(id)
            && entry.get().owner == owner
        {
            abort_stream(Some(entry.remove()));
        }
    }

    fn remove_stream(&self, id: StreamId) {
        let mut streams = self
            .streams
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        abort_stream(streams.remove(&id));
    }

    pub(crate) fn release_streams(&self, owner: RendererAssignmentId) {
        let mut streams = self
            .streams
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let abandoned: Vec<StreamId> = streams
            .iter()
            .filter(|(_, entry)| entry.owner == owner)
            .map(|(id, _)| *id)
            .collect();
        for id in abandoned {
            abort_stream(streams.remove(&id));
        }
    }

    async fn acquire(
        semaphore: &Arc<Semaphore>,
        deadline: Instant,
    ) -> Result<tokio::sync::OwnedSemaphorePermit, DialFailure> {
        let permit = rt::timeout_at(deadline, Arc::clone(semaphore).acquire_owned()).await;
        match permit {
            Ok(Ok(permit)) => Ok(permit),
            Ok(Err(_)) => Err(DialFailure::Cancelled),
            Err(_) => Err(DialFailure::QueueFull),
        }
    }
}

struct PendingStore {
    outcome: DialOutcome,
    cache: Arc<HttpCache>,
    request: DialRequest,
    sent: Vec<(String, String)>,
    initiator: url::Origin,
    partition: u64,
}

struct StreamJob {
    response: net::Response,
    integrity: Option<String>,
    store: Option<PendingStore>,
    permits: DialPermits,
    kind: DialKind,
    url: String,
    tx: tokio::sync::mpsc::Sender<StreamMessage>,
}

fn spawn_stream_body(job: StreamJob) -> rt::JoinHandle<()> {
    let StreamJob {
        response,
        integrity,
        store,
        permits,
        kind,
        url,
        tx,
    } = job;
    rt::spawn(async move {
        let _permits = permits;
        let collect = store.is_some() || integrity.is_some();
        let mode = if collect {
            BodyMode::Buffer { integrity }
        } else {
            BodyMode::Stream
        };
        let mut reader = BodyReader::new(response, mode).await;
        loop {
            match reader.next().await {
                BodyEvent::Chunk(chunk) => {
                    if tx.send(StreamMessage::Chunk(chunk)).await.is_err() {
                        return;
                    }
                }
                BodyEvent::Done(body) => {
                    if let Some(mut store) = store {
                        store.outcome.body = ResponseBody::Bytes(body);
                        store.cache.remember(
                            &store.request,
                            &store.sent,
                            &store.initiator,
                            store.partition,
                            &store.outcome,
                        );
                    }
                    let _ = tx.send(StreamMessage::End).await;
                    logging::trace!(target: "browser::net", "stream done {kind:?} {url}");
                    return;
                }
                BodyEvent::DecodeError => {
                    let _ = tx.send(StreamMessage::Error(DialFailure::Connect)).await;
                    logging::trace!(target: "browser::net", "stream decode error {kind:?} {url}");
                    return;
                }
                BodyEvent::Failed(failure) => {
                    let _ = tx.send(StreamMessage::Error(failure)).await;
                    logging::trace!(
                        target: "browser::net",
                        "stream failed {kind:?} {url}: {failure:?}"
                    );
                    return;
                }
            }
        }
    })
}

fn trace_dial_result(
    request: &DialRequest,
    started: Instant,
    result: Result<&DialOutcome, &DialFailure>,
) {
    let url = crate::actor::log_url(&request.url);
    match result {
        Ok(outcome) => logging::trace!(
            target: "browser::net",
            "request done {:?} {url} -> {} in {:?}",
            request.policy.kind(),
            outcome.status,
            started.elapsed()
        ),
        Err(failure) => logging::trace!(
            target: "browser::net",
            "request failed {:?} {url} in {:?}: {failure:?}",
            request.policy.kind(),
            started.elapsed()
        ),
    }
}

// https://w3c.github.io/webdriver-bidi/#command-network-continueRequest
fn set_cookie_header(headers: &mut Vec<(String, String)>, value: &str) {
    if let Some(pos) = headers
        .iter()
        .position(|(name, _)| name.eq_ignore_ascii_case("cookie"))
    {
        if value.is_empty() {
            headers.remove(pos);
        } else {
            value.clone_into(&mut headers[pos].1);
        }
    } else if !value.is_empty() {
        headers.push(("Cookie".to_owned(), value.to_owned()));
    }
}

// https://w3c.github.io/webdriver-bidi/#get-the-request-data
fn filter_request_cookies(cookies: &mut Vec<net::Cookie>, cookie_header: &str) {
    if cookie_header.trim().is_empty() {
        cookies.clear();
        return;
    }
    let names: Vec<&str> = cookie_header
        .split(';')
        .map(str::trim)
        .filter(|pair| !pair.is_empty())
        .map(|pair| pair.split_once('=').map_or("", |(name, _)| name.trim()))
        .collect();
    cookies.retain(|cookie| names.contains(&cookie.name.as_str()));
}

#[derive(Clone)]
struct PreparedNavRequest {
    url: Url,
    method: Method,
    headers: Option<Vec<(String, String)>>,
    body: Option<Vec<u8>>,
    credentials: Option<AuthCredentials>,
    cookie_header: Option<String>,
}

impl PreparedNavRequest {
    // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
    fn retry_with_credentials(&mut self, url: Url, method: Method, credentials: AuthCredentials) {
        let bodyless = method != self.method;
        if bodyless {
            self.body = None;
            if let Some(headers) = self.headers.as_mut() {
                headers.retain(|(name, _)| !is_body_header(name));
            }
        }
        if url.origin() != self.url.origin()
            && let Some(headers) = self.headers.as_mut()
        {
            headers.retain(|(name, _)| !is_origin_bound_header(name));
        }
        self.url = url;
        self.method = method;
        self.credentials = Some(credentials);
    }
}

// https://fetch.spec.whatwg.org/#http-redirect-fetch
fn is_body_header(name: &str) -> bool {
    [
        "content-encoding",
        "content-language",
        "content-location",
        "content-type",
        "content-length",
        "transfer-encoding",
    ]
    .iter()
    .any(|header| name.eq_ignore_ascii_case(header))
}

// https://fetch.spec.whatwg.org/#http-redirect-fetch
fn is_origin_bound_header(name: &str) -> bool {
    ["authorization", "cookie", "host"]
        .iter()
        .any(|header| name.eq_ignore_ascii_case(header))
}

// https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
fn retry_dial_request(request: &mut DialRequest, retry: &DialRetry) {
    if retry.method != request.method {
        request.body.clear();
        request.body_len = 0;
        request.content_type = None;
        request.headers.retain(|(name, _)| !is_body_header(name));
    }
    request
        .headers
        .retain(|(name, _)| !name.eq_ignore_ascii_case("authorization"));
    if retry.url.origin() != request.url.origin() {
        request
            .headers
            .retain(|(name, _)| !is_origin_bound_header(name));
    }
    request.url = retry.url.clone();
    request.method = retry.method.clone();
}

enum NavStep {
    Done(Box<NavOutcome>),
    // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
    RetryWithCredentials(Box<NavRetry>),
}

enum NavAuth {
    Retry(AuthCredentials),
    Done(Box<NavOutcome>),
}

struct NavRetry {
    credentials: AuthCredentials,
    request_meta: Option<RequestMeta>,
    permits: tokio::sync::OwnedSemaphorePermit,
    url: Url,
    method: Method,
}

struct NavResponse {
    status: u16,
    status_text: String,
    headers: Vec<(String, String)>,
    head: renderer::ResponseHead,
    final_url: Url,
    address_space: net::AddressSpace,
}

impl NavResponse {
    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#initialise-the-document-object
    fn new(response: &net::Response) -> Self {
        let net_head = DialHead::internal(response);
        let status_text = net_head.status_text().to_owned();
        let headers = net_head.headers().to_vec();
        let address_space = net_head.address_space();
        let (status, final_url, content_type, http_headers) = net_head.into_http_parts();
        let head = renderer::ResponseHead::http(
            status,
            final_url.clone(),
            content_type,
            &http_headers,
            address_space,
        );
        Self {
            status,
            status_text,
            headers,
            head,
            final_url,
            address_space,
        }
    }

    fn meta(&self) -> ResponseMeta {
        ResponseMeta {
            url: self.final_url.clone(),
            status: self.status,
            status_text: self.status_text.clone(),
            headers: self.headers.clone(),
            mime_type: mime_from_headers(&self.headers),
            from_cache: false,
        }
    }

    fn apply(
        &mut self,
        status: Option<u16>,
        status_text: Option<String>,
        headers: Option<Vec<(String, String)>>,
    ) {
        if let Some(code) = status {
            self.status = code;
        }
        if let Some(phrase) = status_text {
            self.status_text = phrase;
        }
        if let Some(next) = headers {
            self.headers = next;
        }
        self.head = renderer::ResponseHead::http(
            self.status,
            self.final_url.clone(),
            net::combined_header_in(&self.headers, "content-type"),
            &self.headers,
            self.address_space,
        );
    }
}

enum NavIntercept {
    Request(Box<PreparedNavRequest>),
    Synthetic(Box<NavOutcome>),
}

enum DialStep {
    Done(Box<DialOutcome>),
    RetryWithCredentials(Box<DialRetry>),
}

struct DialRetry {
    credentials: AuthCredentials,
    url: Url,
    method: Method,
}

#[derive(Clone, Copy)]
struct InterceptedDial<'a> {
    request: &'a DialRequest,
    initiator: dial::Initiator<'a>,
}

enum DialIntercept {
    Continue(Option<DialRequest>),
    Synthetic(DialOutcome),
}

struct SyntheticResponse {
    url: Url,
    status: u16,
    reason_phrase: String,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
    emit_started: bool,
}

#[must_use]
pub fn mime_from_headers(headers: &[(String, String)]) -> String {
    net::combined_header_in(headers, "content-type").map_or_default(|raw| {
        raw.split(';')
            .next()
            .map_or("", str::trim)
            .to_ascii_lowercase()
    })
}

fn resource_type_for(kind: DialKind) -> &'static str {
    match kind {
        DialKind::FrameLoad => "Document",
        DialKind::ClassicScript | DialKind::ModuleScript => "Script",
        DialKind::Stylesheet => "Stylesheet",
        DialKind::Image => "Image",
        DialKind::Font => "Font",
        DialKind::JsFetch => "Fetch",
        DialKind::CspReport => "Other",
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use dial::dialer::orb_filter;
    use dial::outbound_request;
    use renderer::BodyDelivery;
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
    use tokio::net::TcpListener;

    use super::*;
    use crate::automation::AutomationSessionId;
    use crate::intercept::{
        AuthAction, InterceptDecision, InterceptPhase, InterceptScope, NetworkEvent,
    };
    use dial::referrer_authorized;
    use renderer::RequestPolicy;
    use std::time::Duration;

    fn context() -> NetworkContext {
        let options = AgentOptions::default();
        let transport = net::native_transport(&net::NativeOptions::default());
        let extensions = Arc::new(
            crate::extension::ExtensionRegistry::open(
                Arc::new(crate::profile::store::MemoryProfileStorage),
                net::Agent::with_transport(options.clone(), Arc::clone(&transport)),
            )
            .expect("extension registry"),
        );
        NetworkContext::new(
            options,
            transport,
            Arc::new(NetworkBroker::new()),
            crate::context::UserContextId::default_context(),
            Arc::new(crate::context::ContextEmulation::default()),
            extensions,
        )
    }

    fn dial(policy: RequestPolicy, url: &str) -> DialRequest {
        let url = Url::parse(url).expect("dial URL");
        let initiator = Url::parse("http://a.test/page").expect("page URL");
        DialRequest::new(policy, &url, &initiator.origin())
    }

    // https://w3c.github.io/webappsec-referrer-policy/#integration-with-css
    #[test]
    fn a_sheet_referrer_belongs_to_the_document_that_loaded_it() {
        let loader = Url::parse("http://a.test/page").expect("page URL").origin();
        let other = Url::parse("http://b.test/page").expect("page URL").origin();
        let sheet = Url::parse("http://cdn.test/site.css").expect("sheet URL");
        let mut sheets = HashMap::new();
        sheets.insert(loader.clone(), HashSet::from([sheet.clone()]));

        assert!(
            referrer_authorized(&sheet, &loader, &sheets),
            "the document that loaded the sheet may name it"
        );
        assert!(
            !referrer_authorized(&sheet, &other, &sheets),
            "another origin in the tab may not borrow it"
        );
        let fragment = Url::parse("http://cdn.test/site.css#x").expect("sheet URL");
        assert!(
            referrer_authorized(&fragment, &loader, &sheets),
            "the comparison is on the fragment-stripped URL"
        );
    }

    // https://github.com/annevk/orb
    #[test]
    fn orb_stops_an_opaque_document_and_trims_an_opaque_head() {
        fn opaque(content_type: &str, body: &[u8]) -> DialOutcome {
            DialOutcome {
                status: 200,
                status_text: "OK".into(),
                final_url: Url::parse("http://b.test/img").expect("image URL"),
                final_method: net::Method::GET,
                content_type: Some(content_type.to_owned()),
                headers: vec![
                    ("content-type".to_owned(), content_type.to_owned()),
                    ("set-cookie".to_owned(), "leak=1".to_owned()),
                    ("cache-control".to_owned(), "max-age=60".to_owned()),
                ],
                body: ResponseBody::Bytes(body.to_vec()),
                response_type: net::cors::ResponseType::Opaque,
                crossed_origin: true,
                redirect_count: 0,
                cookies_stored: false,
                referrer: None,
                address_space: net::AddressSpace::Public,
            }
        }

        let request = dial(
            RequestPolicy::Image { crossorigin: None },
            "http://b.test/img",
        );
        let blocked = orb_filter(&request, opaque("image/png", b"<!doctype html>"));
        assert!(
            matches!(&blocked.body, ResponseBody::Bytes(bytes) if bytes.is_empty()),
            "a document labelled as an image keeps no body"
        );
        assert!(blocked.headers.is_empty(), "a blocked response has no head");
        assert_eq!(blocked.content_type, None);

        let kept = orb_filter(
            &request,
            opaque("image/png", b"\x89PNG\r\n\x1a\nimage bytes"),
        );
        assert!(
            matches!(&kept.body, ResponseBody::Bytes(bytes) if !bytes.is_empty()),
            "a real image keeps its body"
        );
        assert_eq!(
            kept.headers,
            [("content-type".to_owned(), "image/png".to_owned())],
            "an opaque head keeps only what decides how the body is read"
        );

        let fetch = dial(
            RequestPolicy::Fetch(renderer::CorsRequest {
                mode: renderer::CorsMode::NoCors,
                credentials: net::cors::CredentialsMode::Include,
                redirect: net::cors::RedirectMode::Follow,
            }),
            "http://b.test/img",
        );
        let untouched = orb_filter(&fetch, opaque("text/html", b"<!doctype html>"));
        assert!(
            matches!(&untouched.body, ResponseBody::Bytes(bytes) if !bytes.is_empty()),
            "the page-facing path keeps its own filtering"
        );
    }

    fn js_fetch(mode: renderer::CorsMode, url: &str) -> DialRequest {
        dial(
            RequestPolicy::Fetch(renderer::CorsRequest {
                mode,
                credentials: net::cors::CredentialsMode::SameOrigin,
                redirect: net::cors::RedirectMode::Follow,
            }),
            url,
        )
    }

    type WireCase = (
        RequestPolicy,
        net::cors::RequestMode,
        net::cors::CredentialsMode,
        net::cors::RedirectMode,
        &'static str,
        &'static str,
    );

    fn wire_table() -> Vec<WireCase> {
        use net::cors::{CredentialsMode, RedirectMode, RequestMode};

        let anonymous = Some(net::cors::CrossOrigin::Anonymous);
        let fetch = |mode, credentials| {
            RequestPolicy::Fetch(renderer::CorsRequest {
                mode,
                credentials,
                redirect: RedirectMode::Follow,
            })
        };
        let mut table = vec![
            (
                fetch(renderer::CorsMode::NoCors, CredentialsMode::Omit),
                RequestMode::NoCors,
                CredentialsMode::Omit,
                RedirectMode::Follow,
                "no-cors",
                "empty",
            ),
            (
                RequestPolicy::ClassicScript { crossorigin: None },
                RequestMode::NoCors,
                CredentialsMode::Include,
                RedirectMode::Follow,
                "no-cors",
                "script",
            ),
            (
                RequestPolicy::ClassicScript {
                    crossorigin: anonymous,
                },
                RequestMode::Cors,
                CredentialsMode::SameOrigin,
                RedirectMode::Follow,
                "cors",
                "script",
            ),
            (
                RequestPolicy::Stylesheet { crossorigin: None },
                RequestMode::NoCors,
                CredentialsMode::Include,
                RedirectMode::Follow,
                "no-cors",
                "style",
            ),
            (
                RequestPolicy::Image {
                    crossorigin: anonymous,
                },
                RequestMode::Cors,
                CredentialsMode::SameOrigin,
                RedirectMode::Follow,
                "cors",
                "image",
            ),
            (
                RequestPolicy::Font,
                RequestMode::Cors,
                CredentialsMode::SameOrigin,
                RedirectMode::Follow,
                "cors",
                "font",
            ),
            (
                RequestPolicy::FrameLoad,
                RequestMode::Navigate,
                CredentialsMode::Include,
                RedirectMode::Follow,
                "navigate",
                "iframe",
            ),
            (
                RequestPolicy::CspReportTo,
                RequestMode::Cors,
                CredentialsMode::SameOrigin,
                RedirectMode::Follow,
                "cors",
                "report",
            ),
            (
                RequestPolicy::CspReportUri,
                RequestMode::NoCors,
                CredentialsMode::SameOrigin,
                RedirectMode::Error,
                "no-cors",
                "report",
            ),
        ];
        table.extend(wire_module_table());
        table
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-a-single-module-script
    fn wire_module_table() -> [WireCase; 2] {
        use net::cors::{CredentialsMode, RedirectMode, RequestMode};

        [
            (
                RequestPolicy::ModuleScript {
                    credentials: CredentialsMode::Include,
                },
                RequestMode::Cors,
                CredentialsMode::Include,
                RedirectMode::Follow,
                "cors",
                "script",
            ),
            (
                RequestPolicy::ModuleWorkerScript {
                    credentials: CredentialsMode::Include,
                },
                RequestMode::SameOrigin,
                CredentialsMode::Include,
                RedirectMode::Follow,
                "same-origin",
                "script",
            ),
        ]
    }

    #[test]
    fn every_policy_reaches_the_wire_with_its_own_parameters() {
        let initiator = Url::parse("http://a.test/page").expect("page URL").origin();
        let deadline = Instant::now() + Duration::from_secs(5);
        let sheets = HashMap::new();
        for (policy, mode, credentials, redirect, fetch_mode, destination) in wire_table() {
            let request = dial(policy, "http://b.test/x");
            let outbound = outbound_request(
                &request,
                dial::Initiator {
                    origin: &initiator,
                    space: net::AddressSpace::Public,
                    redirect: None,
                },
                deadline,
                &sheets,
            )
            .expect("outbound request");
            assert_eq!(outbound.cors.mode, mode, "{:?}", policy.kind());
            assert_eq!(
                outbound.cors.credentials,
                credentials,
                "{:?}",
                policy.kind()
            );
            assert_eq!(outbound.cors.redirect, redirect, "{:?}", policy.kind());
            assert_eq!(
                outbound.cors.origin,
                initiator.clone(),
                "the browser fills in the origin it authorized"
            );
            assert_eq!(
                outbound.headers.get("sec-fetch-mode"),
                Some(fetch_mode.as_bytes()),
                "{:?}",
                policy.kind()
            );
            assert_eq!(
                outbound.headers.get("sec-fetch-dest"),
                Some(destination.as_bytes()),
                "{:?}",
                policy.kind()
            );
        }
    }

    // https://fetch.spec.whatwg.org/#concept-headers-guard
    #[test]
    fn a_no_cors_body_cannot_smuggle_a_non_safelisted_content_type() {
        use net::cors::{CredentialsMode, RedirectMode};

        let initiator = Url::parse("http://a.test/page").expect("page URL").origin();
        let deadline = Instant::now() + Duration::from_secs(5);
        let sheets = HashMap::new();
        let mut request = dial(
            RequestPolicy::Fetch(renderer::CorsRequest {
                mode: renderer::CorsMode::NoCors,
                credentials: CredentialsMode::Include,
                redirect: RedirectMode::Follow,
            }),
            "http://b.test/x",
        );
        request.method = net::Method::POST;
        request.content_type = Some("application/json".to_owned());
        let outbound = outbound_request(
            &request,
            dial::Initiator {
                origin: &initiator,
                space: net::AddressSpace::Public,
                redirect: None,
            },
            deadline,
            &sheets,
        )
        .expect("outbound request");
        assert!(
            outbound.headers.get("content-type").is_none(),
            "a JSON type would have needed a preflight"
        );

        request.content_type = Some("text/plain;charset=UTF-8".to_owned());
        let outbound = outbound_request(
            &request,
            dial::Initiator {
                origin: &initiator,
                space: net::AddressSpace::Public,
                redirect: None,
            },
            deadline,
            &sheets,
        )
        .expect("outbound request");
        assert_eq!(
            outbound.headers.get("content-type"),
            Some(b"text/plain;charset=UTF-8".as_slice()),
            "a safelisted type still reaches the wire"
        );

        let mut report = dial(RequestPolicy::CspReportUri, "http://b.test/report");
        report.method = net::Method::POST;
        report.content_type = Some("application/csp-report".to_owned());
        let outbound = outbound_request(
            &report,
            dial::Initiator {
                origin: &initiator,
                space: net::AddressSpace::Public,
                redirect: None,
            },
            deadline,
            &sheets,
        )
        .expect("outbound report");
        assert_eq!(
            outbound.headers.get("content-type"),
            Some(b"application/csp-report".as_slice()),
            "an engine-built request keeps the type its spec names"
        );
    }

    #[tokio::test]
    async fn a_cancelled_stream_releases_its_permit_for_the_next_dial() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let mut context = context();
        context.permits.global = Arc::new(Semaphore::new(1));
        let handle = context.tab_handle();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let origin = format!("http://{address}");
        let server = rt::spawn(async move {
            for index in 0..2 {
                let (mut socket, _) = listener.accept().await.expect("accept");
                rt::spawn(async move {
                    let mut buffer = [0u8; 1024];
                    let _ = socket.read(&mut buffer).await;
                    if index == 0 {
                        socket
                            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 1024\r\n\r\npartial")
                            .await
                            .expect("stalled head");
                        rt::sleep(Duration::from_secs(30)).await;
                    } else {
                        socket
                            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok")
                            .await
                            .expect("complete head");
                    }
                });
            }
        });
        let initiator = Url::parse(&format!("{origin}/page")).expect("page URL");
        let owner = RendererAssignmentId::new(1);
        let mut stream_request =
            js_fetch(renderer::CorsMode::SameOrigin, &format!("{origin}/stream"));
        stream_request.initiator = renderer::SerializedOrigin::from(&initiator.origin());
        stream_request.referrer = renderer::ReferrerRequest::Client {
            url: initiator.clone(),
        };
        stream_request.delivery = BodyDelivery::Stream;
        let outcome = handle
            .dial_request(
                &stream_request,
                &initiator.origin(),
                net::AddressSpace::Local,
                owner,
                None,
            )
            .await
            .expect("stream head");
        let ResponseBody::Streamed(stream) = outcome.body else {
            panic!("the outcome is a stream");
        };
        assert_eq!(
            handle.permits.global.available_permits(),
            0,
            "the body task holds the permits"
        );
        handle.cancel_stream(owner, stream);
        rt::timeout(Duration::from_secs(1), async {
            while handle.permits.global.available_permits() == 0 {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("cancelling the stream releases the permit");

        let mut next_request = js_fetch(renderer::CorsMode::SameOrigin, &format!("{origin}/done"));
        next_request.initiator = renderer::SerializedOrigin::from(&initiator.origin());
        next_request.referrer = renderer::ReferrerRequest::Client {
            url: initiator.clone(),
        };
        let next = rt::timeout(
            Duration::from_secs(1),
            Box::pin(handle.dial_request(
                &next_request,
                &initiator.origin(),
                net::AddressSpace::Local,
                owner,
                None,
            )),
        )
        .await
        .expect("the next dial gets the released permit")
        .expect("next dial");
        assert!(
            matches!(&next.body, ResponseBody::Bytes(body) if body == b"ok"),
            "the next dial reads its body"
        );
        server.abort();
    }

    // https://github.com/annevk/orb
    #[tokio::test]
    async fn orb_blocks_a_cross_origin_document_before_the_engine_reads_it() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let body: &[u8] = b"<!doctype html><p>secret</p>";
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let server = rt::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            rt::spawn(async move {
                let mut buffer = [0u8; 1024];
                let _ = socket.read(&mut buffer).await;
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: text/html\r\nSet-Cookie: a=1\r\n\r\n",
                    body.len()
                );
                socket
                    .write_all(head.as_bytes())
                    .await
                    .expect("response head");
                socket.write_all(body).await.expect("response body");
            });
        });
        let context = context();
        let handle = context.tab_handle();
        let initiator = Url::parse("http://localhost/page")
            .expect("page URL")
            .origin();
        let owner = RendererAssignmentId::new(1);

        let image = dial(
            RequestPolicy::Image { crossorigin: None },
            &format!("http://{address}/doc"),
        );
        let outcome = handle
            .dial_request(&image, &initiator, net::AddressSpace::Local, owner, None)
            .await
            .expect("image dial");
        assert!(
            matches!(&outcome.body, ResponseBody::Bytes(body) if body.is_empty()),
            "a document labelled as an image reaches the engine empty"
        );
        assert_eq!(outcome.content_type, None, "a blocked response has no type");
        assert!(
            outcome.headers.is_empty(),
            "a blocked response has no header list"
        );
        server.abort();
    }

    // https://fetch.spec.whatwg.org/#concept-internal-response
    #[tokio::test]
    async fn an_opaque_subresource_is_readable_by_the_engine_and_not_by_script() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let server = rt::spawn(async move {
            for _ in 0..2 {
                let (mut socket, _) = listener.accept().await.expect("accept");
                rt::spawn(async move {
                    let mut buffer = [0u8; 1024];
                    let _ = socket.read(&mut buffer).await;
                    socket
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nContent-Length: 3\r\nContent-Type: image/png\r\nSet-Cookie: a=1\r\n\r\npng",
                        )
                        .await
                        .expect("response");
                });
            }
        });
        let context = context();
        let handle = context.tab_handle();
        let initiator = Url::parse("http://localhost/page")
            .expect("page URL")
            .origin();
        let owner = RendererAssignmentId::new(1);
        let url = format!("http://{address}/img");

        let image = dial(RequestPolicy::Image { crossorigin: None }, &url);
        let outcome = handle
            .dial_request(&image, &initiator, net::AddressSpace::Local, owner, None)
            .await
            .expect("image dial");
        assert_eq!(
            outcome.response_type,
            net::cors::ResponseType::Opaque,
            "a cross-origin no-cors image is opaque"
        );
        assert_eq!(outcome.status, 200, "the engine reads the unsafe status");
        assert_eq!(
            outcome.content_type.as_deref(),
            Some("image/png"),
            "the image decoder needs the served type"
        );
        assert!(
            matches!(&outcome.body, ResponseBody::Bytes(body) if body == b"png"),
            "the engine reads the unsafe body"
        );
        assert!(
            outcome
                .headers
                .iter()
                .all(|(name, _)| !name.eq_ignore_ascii_case("set-cookie")),
            "an HttpOnly cookie value must not reach the renderer"
        );

        let page = js_fetch(renderer::CorsMode::NoCors, &url);
        let outcome = handle
            .dial_request(&page, &initiator, net::AddressSpace::Local, owner, None)
            .await
            .expect("page dial");
        assert_eq!(
            outcome.status, 0,
            "an opaque filtered response has no status"
        );
        assert!(
            matches!(&outcome.body, ResponseBody::Bytes(body) if body.is_empty()),
            "an opaque filtered response has a null body"
        );
        assert!(
            outcome.headers.is_empty(),
            "an opaque filtered response has no headers"
        );
        server.abort();
    }

    #[tokio::test]
    async fn revalidation_sends_a_non_ascii_etag_as_one_byte_per_code_point() {
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

        let context = context();
        let handle = context.tab_handle();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("address");
        let origin = format!("http://{address}");
        let (replayed_tx, replayed_rx) = tokio::sync::oneshot::channel();
        let server = rt::spawn(async move {
            let mut replayed_tx = Some(replayed_tx);
            for index in 0..2 {
                let (mut socket, _) = listener.accept().await.expect("accept");
                let mut buffer = [0u8; 2048];
                let read = socket.read(&mut buffer).await.expect("request");
                if index == 0 {
                    socket
                        .write_all(
                            b"HTTP/1.1 200 OK\r\nETag: \"\xE9\"\r\nSet-Cookie: sid=secret; HttpOnly\r\nContent-Length: 2\r\n\r\nhi",
                        )
                        .await
                        .expect("first response");
                } else {
                    let _ = replayed_tx
                        .take()
                        .expect("one replay")
                        .send(buffer[..read].to_vec());
                    socket
                        .write_all(
                            b"HTTP/1.1 304 Not Modified\r\nETag: \"\xE9\"\r\nSet-Cookie: sid=secret; HttpOnly\r\n\r\n",
                        )
                        .await
                        .expect("304");
                }
            }
        });
        let initiator = Url::parse(&format!("{origin}/page")).expect("page URL");
        let owner = RendererAssignmentId::new(1);
        let mut request = js_fetch(renderer::CorsMode::SameOrigin, &format!("{origin}/etag"));
        request.initiator = renderer::SerializedOrigin::from(&initiator.origin());
        request.referrer = renderer::ReferrerRequest::Client {
            url: initiator.clone(),
        };
        let first = handle
            .dial_request(
                &request,
                &initiator.origin(),
                net::AddressSpace::Local,
                owner,
                None,
            )
            .await
            .expect("first dial");
        assert_eq!(first.status, 200);
        assert!(
            !first
                .headers
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("set-cookie")),
            "an HttpOnly cookie value must not reach page script"
        );

        let revalidated = handle
            .dial_request(
                &request,
                &initiator.origin(),
                net::AddressSpace::Local,
                owner,
                None,
            )
            .await
            .expect("revalidation");
        assert_eq!(revalidated.status, 200, "a 304 merges into the stored head");
        assert_eq!(stored_bytes(&revalidated), 2);
        assert!(matches!(&revalidated.body, ResponseBody::Bytes(body) if body == b"hi"));
        assert!(
            !revalidated
                .headers
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("set-cookie")),
            "a 304 merge must not add the cookie the page path filtered out"
        );

        let replayed = replayed_rx.await.expect("second request");
        assert!(
            replayed
                .windows(b"if-none-match: \"\xE9\"".len())
                .any(|window| window == b"if-none-match: \"\xE9\""),
            "the validator went back as the bytes the server sent: {:?}",
            String::from_utf8_lossy(&replayed)
        );
        server.abort();
    }

    #[tokio::test]
    async fn exhausted_permits_fail_with_queue_full_before_the_deadline() {
        let permits = Arc::new(Semaphore::new(1));
        let _held = Arc::clone(&permits).acquire_owned().await.expect("permit");

        let error = TabNetworkHandle::acquire(&permits, Instant::now() + Duration::from_millis(50))
            .await
            .expect_err("second permit must time out");
        assert_eq!(error, DialFailure::QueueFull);
    }

    #[tokio::test]
    async fn released_permits_are_reusable() {
        let permits = Arc::new(Semaphore::new(1));
        {
            let _held = Arc::clone(&permits).acquire_owned().await.expect("permit");
            let error =
                TabNetworkHandle::acquire(&permits, Instant::now() + Duration::from_millis(20))
                    .await
                    .expect_err("held permit");
            assert_eq!(error, DialFailure::QueueFull);
        }
        let _again =
            TabNetworkHandle::acquire(&permits, Instant::now() + Duration::from_millis(50))
                .await
                .expect("permit after release");
    }

    // https://wicg.github.io/user-preference-media-features-headers/#sec-ch-prefers-color-scheme
    #[test]
    fn chrome_navigation_headers_are_limited_to_trustworthy_urls() {
        let secure = Url::parse("https://example.com/").expect("https url");
        let secure_request = dial::navigation_request(
            &secure,
            None,
            Instant::now(),
            net::Navigation::document(true),
        );
        assert!(
            secure_request
                .headers
                .get("sec-ch-prefers-color-scheme")
                .is_some(),
            "the preference hint reaches a trustworthy URL"
        );

        let insecure = Url::parse("http://example.com/").expect("http url");
        let insecure_request = dial::navigation_request(
            &insecure,
            None,
            Instant::now(),
            net::Navigation::document(true),
        );
        assert!(
            insecure_request
                .headers
                .get("sec-ch-prefers-color-scheme")
                .is_none(),
            "the preference hint stays off plain http"
        );
        assert!(
            secure_request.headers.get("sec-fetch-mode").is_some(),
            "the Fetch metadata group is built here and reaches trustworthy hops"
        );
        assert!(insecure_request.headers.get("accept").is_some());
        // https://w3c.github.io/webappsec-fetch-metadata/#fetch-integration
    }

    struct TestOrigin {
        url: String,
        requests: Arc<Mutex<Vec<String>>>,
        task: rt::JoinHandle<()>,
    }

    async fn serve(responses: Vec<Vec<u8>>) -> TestOrigin {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = listener.local_addr().expect("address");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&requests);
        let task = rt::spawn(async move {
            for response in responses {
                let (mut socket, _) = listener.accept().await.expect("accept");
                let mut buffer = [0u8; 4096];
                let read = socket.read(&mut buffer).await.expect("read");
                log.lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buffer[..read]).into_owned());
                socket.write_all(&response).await.expect("write");
                socket.shutdown().await.expect("shutdown");
            }
        });
        TestOrigin {
            url: format!("http://{address}"),
            requests,
            task,
        }
    }

    fn unauthorized_response() -> Vec<u8> {
        b"HTTP/1.1 401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"test\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
    }

    fn ok_response(body: &str) -> Vec<u8> {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    }

    fn redirect_response(location: &str) -> Vec<u8> {
        format!(
            "HTTP/1.1 302 Found\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
        .into_bytes()
    }

    // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
    #[tokio::test]
    async fn a_redirected_challenge_retries_only_the_hop_that_challenged() {
        let target = serve(vec![unauthorized_response(), ok_response("ok")]).await;
        let start = serve(vec![redirect_response(&format!("{}/auth", target.url))]).await;
        let context = context();
        let broker = Arc::clone(&context.broker);
        let owner = AutomationSessionId::new(1);
        broker.add_intercept(
            owner,
            vec![InterceptPhase::AuthRequired],
            InterceptScope::Global,
            Vec::new(),
        );
        let mut events = broker.subscribe();
        let resolver = rt::spawn(async move {
            let request_id = loop {
                match events.recv().await.expect("event") {
                    NetworkEvent::AuthRequired { request_id, .. } => break request_id,
                    NetworkEvent::BeforeRequestSent { .. }
                    | NetworkEvent::ResponseStarted { .. }
                    | NetworkEvent::ResponseCompleted { .. }
                    | NetworkEvent::FetchError { .. } => {}
                }
            };
            broker
                .resolve_intercept(
                    owner,
                    request_id,
                    InterceptDecision::ContinueWithAuth(AuthAction::ProvideCredentials(
                        AuthCredentials {
                            username: "user".to_owned(),
                            password: "password".to_owned(),
                        },
                    )),
                )
                .expect("resolve");
        });

        let handle = context.tab_handle();
        let url = Url::parse(&format!("{}/start", start.url)).expect("start URL");
        let outcome = rt::timeout(Duration::from_secs(5), handle.navigate(&url, None))
            .await
            .expect("the retry finishes")
            .expect("navigation");
        assert_eq!(outcome.status, 200);
        resolver.await.expect("resolver");
        start.task.await.expect("start server");
        target.task.await.expect("target server");

        let start_requests = start
            .requests
            .lock()
            .unwrap()
            .join("\n")
            .to_ascii_lowercase();
        assert!(
            !start_requests.contains("authorization"),
            "the redirecting origin never sees the challenge credentials"
        );
        let target_requests = target.requests.lock().unwrap();
        assert_eq!(target_requests.len(), 2, "the challenge is retried once");
        assert!(
            !target_requests[0]
                .to_ascii_lowercase()
                .contains("authorization"),
            "the challenged request carries no credentials"
        );
        assert!(
            target_requests[1]
                .to_ascii_lowercase()
                .contains("authorization: basic dxnlcjpwyxnzd29yza=="),
            "the retry carries the credentials to the challenged hop"
        );
    }

    // https://fetch.spec.whatwg.org/#concept-request-credentials-mode
    #[tokio::test]
    async fn omitted_credentials_never_prompt_or_send_authorization() {
        let server = serve(vec![unauthorized_response()]).await;
        let context = context();
        let broker = Arc::clone(&context.broker);
        let owner = AutomationSessionId::new(1);
        broker.add_intercept(
            owner,
            vec![InterceptPhase::AuthRequired],
            InterceptScope::Global,
            Vec::new(),
        );
        let mut events = broker.subscribe();

        let url = Url::parse(&format!("{}/auth", server.url)).expect("auth URL");
        let origin = url.origin();
        let request = DialRequest::new(
            RequestPolicy::Fetch(renderer::CorsRequest {
                mode: renderer::CorsMode::Cors,
                credentials: net::cors::CredentialsMode::Omit,
                redirect: net::cors::RedirectMode::Follow,
            }),
            &url,
            &origin,
        );
        let outcome = rt::timeout(
            Duration::from_secs(2),
            Box::pin(context.tab_handle().dial_request(
                &request,
                &origin,
                net::AddressSpace::Local,
                RendererAssignmentId::new(1),
                None,
            )),
        )
        .await
        .expect("no prompt blocks the dial")
        .expect("the 401 is delivered");
        assert_eq!(outcome.status, 401);
        server.task.await.expect("server");

        assert!(
            !server
                .requests
                .lock()
                .unwrap()
                .join("\n")
                .to_ascii_lowercase()
                .contains("authorization"),
            "an omitted credential mode never sends authorization"
        );
        let mut prompted = false;
        while let Ok(event) = events.try_recv() {
            prompted |= matches!(event, NetworkEvent::AuthRequired { .. });
        }
        assert!(!prompted, "an omitted credential mode never prompts");
    }

    // https://w3c.github.io/webdriver-bidi/#get-the-request-data
    #[test]
    fn continuing_with_overridden_cookies_filters_recorded_store_cookies() {
        let cookie = |name: &str, value: &str| net::Cookie {
            name: name.to_owned(),
            value: value.to_owned(),
            expiry: None,
            domain: net::CookieDomain::from_attribute("example.test").expect("domain"),
            path: "/".to_owned(),
            created: std::time::SystemTime::UNIX_EPOCH,
            last_access: std::time::SystemTime::UNIX_EPOCH,
            secure: false,
            http_only: false,
            same_site: net::SameSite::Default,
            partition_key: None,
        };
        let mut cookies = vec![cookie("a", "from-store-a"), cookie("b", "from-store-b")];
        filter_request_cookies(&mut cookies, "b=from-command-b; c=from-command-c");
        assert_eq!(cookies.len(), 1);
        assert_eq!(cookies[0].name, "b");
        assert_eq!(cookies[0].value, "from-store-b");

        filter_request_cookies(&mut cookies, "");
        assert_eq!(
            cookies.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(),
            Vec::<&str>::new()
        );
    }
}
