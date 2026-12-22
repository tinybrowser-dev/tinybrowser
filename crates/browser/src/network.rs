use rt::SyncMutex;
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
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
    AuthCredentials, AuthOutcome, AuthPromptEligibility, BeforeRequestAction,
    MAX_CACHED_BODY_BYTES, NetworkBroker, NetworkRequestId, RequestMeta, ResourceType,
    ResponseAction, ResponseMeta,
};
use crate::wire::RendererAssignmentId;

// https://source.chromium.org/chromium/chromium/src/+/main:net/url_request/url_request.cc — net follows at most 20 redirects for one request
const DNR_MAX_REDIRECTS: usize = 20;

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
        let Ok(length) = usize::try_from(request.body_len.unwrap_or(0)) else {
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
    request_id: Option<NetworkRequestId>,
}

struct StreamStart<'a> {
    request: &'a DialRequest,
    sent: &'a [(String, String)],
    initiator: &'a url::Origin,
    owner: RendererAssignmentId,
    response: net::Response,
    permits: DialPermits,
    request_id: Option<NetworkRequestId>,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#create-navigation-params-by-fetching — a navigation response is settled from its head, so its body stays unread until then.
struct HeldBody {
    id: StreamId,
    response: net::Response,
    store: Option<PendingStore>,
    completion: Option<ResponseMeta>,
    _permits: DialPermits,
}

#[derive(Default)]
struct HeldSlot {
    body: SyncMutex<Option<HeldBody>>,
    request_meta: SyncMutex<Option<RequestMeta>>,
}

#[derive(Clone, Copy)]
enum ResponseBodies<'a> {
    Deliver,
    Hold(&'a HeldSlot),
}

impl ResponseBodies<'_> {
    fn note_request(self, meta: Option<&RequestMeta>) {
        if let Self::Hold(slot) = self {
            *slot.request_meta.lock() = meta.cloned();
        }
    }

    fn begin_attempt(self) {
        if let Self::Hold(slot) = self {
            drop(slot.body.lock().take());
        }
    }

    // https://w3c.github.io/webdriver-bidi/#event-network-responseCompleted — a held body completes when it is read.
    fn defers_completion(self, meta: &RequestMeta, response: &ResponseMeta, id: StreamId) -> bool {
        let Self::Hold(slot) = self else {
            return false;
        };
        let HeldSlot { body, request_meta } = slot;
        let mut body = body.lock();
        let Some(held) = body.as_mut().filter(|held| held.id == id) else {
            return false;
        };
        held.completion = Some(response.clone());
        *request_meta.lock() = Some(meta.clone());
        true
    }
}

struct HeldBodySink<'a> {
    handle: &'a TabNetworkHandle,
    slot: &'a HeldSlot,
}

impl BodyStream<DialPermits> for HeldBodySink<'_> {
    fn start(&self, input: StreamInput<'_, DialPermits>) -> DialOutcome {
        let StreamInput {
            request,
            sent,
            initiator,
            partition,
            response,
            permit,
            cache,
        } = input;
        let mut outcome = DialHead::for_policy(request.policy, &response)
            .into_outcome(ResponseBody::Bytes(Vec::new()));
        // https://www.rfc-editor.org/rfc/rfc9111#section-4.4
        cache.invalidate_unsafe(request, partition, &outcome);
        let store = PendingStore::new(cache, request, sent, initiator, partition, &outcome);
        let id = self.handle.mint_stream();
        *self.slot.body.lock() = Some(HeldBody {
            id,
            response: *response,
            store,
            completion: None,
            _permits: permit,
        });
        outcome.body = ResponseBody::Streamed(id);
        outcome
    }
}

pub(crate) struct NavigationResponse {
    pub(crate) outcome: DialOutcome,
    held: Option<HeldBody>,
    request_meta: Option<RequestMeta>,
    broker: Arc<NetworkBroker>,
}

impl NavigationResponse {
    // https://fetch.spec.whatwg.org/#body-fully-read
    pub(crate) async fn read(self) -> Result<DialOutcome, DialFailure> {
        let Self {
            mut outcome,
            held,
            request_meta,
            broker,
        } = self;
        let Some(HeldBody {
            response,
            store,
            completion,
            _permits,
            ..
        }) = held
        else {
            return Ok(outcome);
        };
        let pending = AbortedDial {
            broker: Arc::clone(&broker),
            meta: request_meta.clone(),
        };
        let body = dial::read_body(response, None).await;
        pending.settle();
        match body {
            Ok(body) => {
                if let Some(store) = store {
                    store.remember(body.clone());
                }
                if let Some((meta, response)) = request_meta.zip(completion) {
                    let length = match &body {
                        ResponseBody::Bytes(bytes) => {
                            broker.record_body(meta.request_id, meta.tab, bytes);
                            bytes.len()
                        }
                        ResponseBody::Undecodable | ResponseBody::Streamed(_) => 0,
                    };
                    broker.response_completed(&meta, &response, length);
                }
                outcome.body = body;
                Ok(outcome)
            }
            Err(failure) => {
                if let Some(meta) = request_meta {
                    broker.fetch_error(&meta, &outcome.final_url, &format!("{failure:?}"));
                }
                Err(failure)
            }
        }
    }

    pub(crate) fn abort(self, net_error: &str) {
        if self.held.is_some()
            && let Some(meta) = self.request_meta
        {
            self.broker
                .fetch_error(&meta, &self.outcome.final_url, net_error);
        }
    }

    async fn into_body(self) -> (DialOutcome, NavBody, Option<RequestMeta>) {
        let Self {
            mut outcome,
            held,
            request_meta,
            ..
        } = self;
        let body = match held {
            Some(held) => NavBody::Stream(held.response.into_body().await),
            None => match std::mem::replace(&mut outcome.body, ResponseBody::Undecodable) {
                ResponseBody::Bytes(bytes) => NavBody::Bytes(bytes),
                ResponseBody::Undecodable | ResponseBody::Streamed(_) => NavBody::Bytes(Vec::new()),
            },
        };
        (outcome, body, request_meta)
    }
}

pub(crate) struct DownloadResponse {
    pub(crate) status: u16,
    pub(crate) status_text: String,
    pub(crate) final_url: Url,
    pub(crate) headers: Vec<(String, String)>,
    pub(crate) body: NavBody,
    pub(crate) request_meta: Option<RequestMeta>,
}

impl DownloadResponse {
    pub(crate) async fn from_navigation(response: NavigationResponse) -> Self {
        let (outcome, body, request_meta) = response.into_body().await;
        Self {
            status: outcome.status,
            status_text: outcome.status_text,
            final_url: outcome.final_url,
            headers: outcome.headers,
            body,
            request_meta,
        }
    }
}

impl From<NavOutcome> for DownloadResponse {
    fn from(outcome: NavOutcome) -> Self {
        Self {
            status: outcome.status,
            status_text: outcome.status_text,
            final_url: outcome.final_url,
            headers: outcome.headers,
            body: outcome.body,
            request_meta: outcome.request_meta,
        }
    }
}

impl BodyStream<DialPermits> for TabBodySink<'_> {
    fn start(&self, input: StreamInput<'_, DialPermits>) -> DialOutcome {
        self.handle.start_stream(StreamStart {
            request: input.request,
            sent: input.sent,
            initiator: input.initiator,
            owner: self.owner,
            response: *input.response,
            permits: input.permit,
            request_id: self.request_id,
        })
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

type StreamMap = Arc<SyncMutex<HashMap<StreamId, StreamEntry>>>;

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
    pub dnr: Option<Box<DnrDocument>>,
    _permit: Option<tokio::sync::OwnedSemaphorePermit>,
}

pub(crate) struct DnrDocument {
    pub request: dnr::Request,
    pub headers: Vec<(String, String)>,
}

pub type TransportFactory = Arc<dyn Fn() -> Arc<dyn Transport> + Send + Sync>;

// https://w3c.github.io/webdriver-bidi/#command-browser-createUserContext
#[derive(Clone, Debug, Default)]
pub struct TransportOverrides {
    pub accept_insecure_certs: Option<bool>,
    pub proxy: Option<net::ProxyRules>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnsupportedTransportOption {
    AcceptInsecureCerts,
    Proxy,
}

impl fmt::Display for UnsupportedTransportOption {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Self::AcceptInsecureCerts => "acceptInsecureCerts",
            Self::Proxy => "proxy",
        };
        write!(
            formatter,
            "the user context option \"{name}\" is not supported by an embedder-provided transport"
        )
    }
}

pub trait ConfigurableTransport: Send + Sync {
    fn build(&self, overrides: &TransportOverrides) -> Arc<dyn Transport>;
}

#[derive(Clone)]
pub enum TransportConfig {
    Configurable(Arc<dyn ConfigurableTransport>),
    Custom(TransportFactory),
}

impl TransportConfig {
    pub(crate) fn build(&self, overrides: &TransportOverrides) -> Arc<dyn Transport> {
        match self {
            Self::Configurable(transport) => transport.build(overrides),
            Self::Custom(factory) => factory(),
        }
    }

    pub(crate) fn check(
        &self,
        overrides: &TransportOverrides,
    ) -> Result<(), UnsupportedTransportOption> {
        match self {
            Self::Configurable(_) => Ok(()),
            Self::Custom(_) => {
                if overrides.accept_insecure_certs == Some(true) {
                    return Err(UnsupportedTransportOption::AcceptInsecureCerts);
                }
                match &overrides.proxy {
                    Some(proxy) if !proxy.is_direct() => Err(UnsupportedTransportOption::Proxy),
                    Some(_) | None => Ok(()),
                }
            }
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
    dnr_frames: Arc<SyncMutex<HashMap<TabId, dnr::FrameState>>>,
    cookies: Option<Arc<crate::storage::CookieStore>>,
}

impl NetworkContext {
    pub(crate) fn new(
        mut options: AgentOptions,
        transport: Arc<dyn Transport>,
        broker: Arc<NetworkBroker>,
        user_context: crate::context::UserContextId,
        emulation: Arc<crate::context::ContextEmulation>,
        extensions: Arc<crate::extension::ExtensionRegistry>,
        cookies: Option<Arc<crate::storage::CookieStore>>,
    ) -> Self {
        if options.timeout_per_call.is_none() {
            options.timeout_per_call = Some(dial::PAGE_FETCH_TIMEOUT);
        }
        let clock = options.clock.clone();
        Self {
            agent: Agent::with_transport(options, transport),
            cache: Arc::new(HttpCache::new(clock)),
            permits: NetworkPermits::new(),
            streams: Arc::new(SyncMutex::new(HashMap::new())),
            next_stream: Arc::new(AtomicU64::new(1)),
            broker,
            user_context,
            emulation,
            extensions,
            dnr_frames: Arc::new(SyncMutex::new(HashMap::new())),
            cookies,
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
            overrides: Arc::new(SyncMutex::new(net::RequestOverrides::default())),
            emulation: Arc::clone(&self.emulation),
            extensions: Arc::clone(&self.extensions),
            dnr_frames: Arc::clone(&self.dnr_frames),
            cookies: self.cookies.clone(),
        }
    }

    pub(crate) fn dnr_forget_tab(&self, tab: TabId) {
        self.dnr_frames.lock().remove(&tab);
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

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/extension_protocols.cc — a served package file becomes the response a renderer sees
fn extension_outcome(
    request: &DialRequest,
    served: crate::extension::ServedExtension,
) -> DialOutcome {
    DialOutcome {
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
        upgraded_redirect: None,
    }
}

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
    overrides: Arc<SyncMutex<net::RequestOverrides>>,
    emulation: Arc<crate::context::ContextEmulation>,
    extensions: Arc<crate::extension::ExtensionRegistry>,
    dnr_frames: Arc<SyncMutex<HashMap<TabId, dnr::FrameState>>>,
    cookies: Option<Arc<crate::storage::CookieStore>>,
}

impl TabNetworkHandle {
    fn flush_cookies(&self) {
        if let Some(cookies) = &self.cookies {
            cookies.flush_if_dirty();
        }
    }
    #[must_use]
    pub(crate) fn with_tab(mut self, tab: crate::TabId) -> Self {
        self.tab_id = Some(tab);
        self.dialer = self.dialer.with_owner(u64::from(tab.get()));
        self
    }

    #[must_use]
    pub(crate) fn broker(&self) -> &Arc<NetworkBroker> {
        &self.broker
    }

    fn tab_id(&self) -> Option<TabId> {
        self.tab_id
    }

    fn dnr_engine(&self) -> Result<Arc<dnr::Engine>, crate::extension::DnrApiError> {
        self.extensions.dnr_engine()
    }

    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-Request
    pub(crate) fn dnr_request(
        &self,
        url: Url,
        method: &Method,
        resource_type: dnr::ResourceType,
        initiator: Option<&Url>,
        top_frame: Option<&Url>,
        frame: Option<renderer::FrameId>,
    ) -> dnr::Request {
        let mut request = dnr::Request::new(url, dnr_method(method), resource_type);
        if let Some(initiator) = initiator {
            request = request.initiator(initiator.clone());
        }
        if let Some(top_frame) = top_frame {
            request = request.top_frame(top_frame.clone());
        }
        if let Some(tab) = self.tab_id() {
            request = request.tab_id(tab.to_wire());
        }
        if let Some(frame) = frame {
            request = request.frame(dnr::FrameId::new(frame.get()));
        }
        request
    }

    fn dnr_evaluate(
        &self,
        engine: &dnr::Engine,
        request: &dnr::Request,
        state: &mut dnr::RequestState,
    ) -> dnr::Evaluation {
        let Some(tab) = self.tab_id() else {
            return engine.evaluate(request, &dnr::FrameState::new(), state);
        };
        let mut frames = self.dnr_frames.lock();
        engine.evaluate(request, frames.entry(tab).or_default(), state)
    }

    fn dnr_evaluate_response(
        &self,
        engine: &dnr::Engine,
        request: &dnr::Request,
        state: &mut dnr::RequestState,
        headers: &[(String, String)],
    ) -> dnr::Evaluation {
        let response = dnr::ResponseHeaders::from_pairs(headers.iter().cloned());
        let Some(tab) = self.tab_id() else {
            return engine.evaluate_response(request, &response, &dnr::FrameState::new(), state);
        };
        let mut frames = self.dnr_frames.lock();
        let state_for_frames = frames.entry(tab).or_default();
        engine.evaluate_response(request, &response, state_for_frames, state)
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/ruleset_manager.cc;l=285 — allowAllRequests state is recorded when a frame navigation commits
    pub(crate) fn dnr_record_document(
        &self,
        frame: renderer::FrameId,
        parent: Option<renderer::FrameId>,
        document: dnr::DocumentKind,
        request: &dnr::Request,
        headers: &[(String, String)],
    ) {
        let Some(tab) = self.tab_id() else {
            return;
        };
        let Ok(engine) = self.dnr_engine() else {
            return;
        };
        let response = dnr::ResponseHeaders::from_pairs(headers.iter().cloned());
        let mut frames = self.dnr_frames.lock();
        let state = frames.entry(tab).or_default();
        if frame == renderer::FrameId::MAIN {
            *state = dnr::FrameState::new();
        }
        engine.record_navigation(
            state,
            dnr::FrameId::new(frame.get()),
            parent.map(|parent| dnr::FrameId::new(parent.get())),
            document,
            request,
            Some(&response),
        );
    }

    pub(crate) fn dnr_forget_frame(&self, frame: renderer::FrameId) {
        let Some(tab) = self.tab_id() else {
            return;
        };
        let Ok(engine) = self.dnr_engine() else {
            return;
        };
        let mut frames = self.dnr_frames.lock();
        engine.remove_frame(
            frames.entry(tab).or_default(),
            dnr::FrameId::new(frame.get()),
        );
    }

    pub(crate) fn dnr_reset_tab(&self) {
        let Some(tab) = self.tab_id() else {
            return;
        };
        self.dnr_frames.lock().remove(&tab);
    }

    pub(crate) fn dnr_take_tab_state(&self) -> Option<dnr::FrameState> {
        let tab = self.tab_id()?;
        self.dnr_frames.lock().remove(&tab)
    }

    pub(crate) fn dnr_restore_tab_state(&self, state: Option<dnr::FrameState>) {
        let Some(tab) = self.tab_id() else {
            return;
        };
        let mut frames = self.dnr_frames.lock();
        match state {
            Some(state) => {
                frames.insert(tab, state);
            }
            None => {
                frames.remove(&tab);
            }
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/ruleset_manager.cc;l=524 — devtools interception runs inside the webRequest proxy, so DNR sees the request first
    fn dnr_before_request(
        &self,
        engine: &dnr::Engine,
        input: &mut DnrBeforeRequestInput<'_>,
        state: &mut dnr::RequestState,
    ) -> DnrBeforeRequest {
        let request = self.dnr_request(
            input.url.clone(),
            input.method,
            input.resource_type,
            input.initiator,
            input.top_frame,
            input.frame,
        );
        let evaluation = self.dnr_evaluate(engine, &request, state);
        let Some(action) = evaluation.action else {
            return DnrBeforeRequest::Proceed(Box::new(request), evaluation.header_operations);
        };
        match action.action {
            dnr::ActionKind::Block => DnrBeforeRequest::Block,
            dnr::ActionKind::Allow | dnr::ActionKind::AllowAllRequests => {
                DnrBeforeRequest::Proceed(Box::new(request), evaluation.header_operations)
            }
            dnr::ActionKind::Redirect { url } | dnr::ActionKind::UpgradeScheme { url } => {
                DnrBeforeRequest::Redirect(url)
            }
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/web_request/web_request_proxying_url_loader_factory.cc;l=279 — a redirect derives a new request, so the allow-rule cache starts empty at every hop
    fn dnr_hop(
        &self,
        engine: &dnr::Engine,
        input: &mut DnrBeforeRequestInput<'_>,
        state: &mut dnr::RequestState,
    ) -> DnrBeforeRequest {
        *state = dnr::RequestState::new();
        self.dnr_before_request(engine, input, state)
    }

    fn dnr_stop(&self, request_meta: Option<&RequestMeta>, url: &Url, net_error: &str) {
        if let Some(meta) = request_meta {
            self.broker.emit_before_request_unblocked(meta);
            self.broker.fetch_error(meta, url, net_error);
        }
    }

    fn dnr_engine_or_fail(
        &self,
        request_meta: Option<&RequestMeta>,
        url: &Url,
    ) -> Result<Arc<dnr::Engine>, DialFailure> {
        match self.dnr_engine() {
            Ok(engine) => Ok(engine),
            Err(error) => {
                logging::error!(
                    target: "browser::dnr",
                    "cannot build the declarative net request engine: {error}"
                );
                self.dnr_stop(request_meta, url, "net::ERR_FAILED");
                Err(DialFailure::Connect)
            }
        }
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/ruleset_manager.cc;l=536 — an allow rule still lets the request through; a redirect restarts evaluation at the target
    fn dnr_navigation_preflight(
        &self,
        mut url: Url,
        initiator: Option<&Url>,
        request_meta: Option<&RequestMeta>,
    ) -> Result<NavPreflight, DialFailure> {
        let engine = self.dnr_engine_or_fail(request_meta, &url)?;
        let mut cookie_header = None;
        let mut state = dnr::RequestState::new();
        let mut redirects = 0;
        loop {
            let mut input = DnrBeforeRequestInput {
                url: &url,
                method: &Method::GET,
                resource_type: dnr::ResourceType::MainFrame,
                initiator,
                top_frame: None,
                frame: None,
            };
            match self.dnr_hop(&engine, &mut input, &mut state) {
                DnrBeforeRequest::Proceed(request, operations) => {
                    let header_modifications = request_header_modifications(&operations);
                    apply_cookie_operations(&mut cookie_header, &operations);
                    break Ok(NavPreflight {
                        dnr: DnrPreflight {
                            engine,
                            request,
                            state,
                        },
                        url,
                        header_modifications,
                        cookie_header,
                    });
                }
                DnrBeforeRequest::Redirect(next) => {
                    redirects += 1;
                    if redirects > DNR_MAX_REDIRECTS {
                        self.dnr_stop(request_meta, &url, "net::ERR_TOO_MANY_REDIRECTS");
                        break Err(DialFailure::Limit);
                    }
                    url = next;
                }
                DnrBeforeRequest::Block => {
                    self.dnr_stop(request_meta, &url, "net::ERR_BLOCKED_BY_CLIENT");
                    break Err(DialFailure::Cancelled);
                }
            }
        }
    }

    fn dnr_dial_preflight(
        &self,
        request: &DialRequest,
        resource_type: dnr::ResourceType,
        initiator: Option<&Url>,
        top_frame: Option<&Url>,
        request_meta: Option<&RequestMeta>,
    ) -> Result<DnrDialPreflight, DialFailure> {
        let engine = self.dnr_engine_or_fail(request_meta, &request.url)?;
        let mut current = request.clone();
        let mut state = dnr::RequestState::new();
        let mut tainted = false;
        let mut redirects = 0;
        loop {
            let mut input = DnrBeforeRequestInput {
                url: &current.url,
                method: &current.method,
                resource_type,
                initiator,
                top_frame,
                frame: request.frame,
            };
            match self.dnr_hop(&engine, &mut input, &mut state) {
                DnrBeforeRequest::Proceed(request, operations) => {
                    current.origin_tainted = tainted;
                    current.header_modifications = request_header_modifications(&operations);
                    apply_cookie_operations(&mut current.cookie_header, &operations);
                    break Ok(DnrDialPreflight::Proceed(
                        Box::new(DnrPreflight {
                            engine,
                            request,
                            state,
                        }),
                        Box::new(current),
                    ));
                }
                DnrBeforeRequest::Redirect(next) => {
                    // https://source.chromium.org/chromium/chromium/src/+/main:services/network/cors/cors_url_loader.cc;l=1130 — a manual redirect becomes an opaque-redirect response; "error" aborts the request
                    match request.policy.cors().redirect {
                        net::cors::RedirectMode::Error => {
                            self.dnr_stop(request_meta, &current.url, "net::ERR_FAILED");
                            break Err(DialFailure::Connect);
                        }
                        net::cors::RedirectMode::Manual => {
                            break Ok(DnrDialPreflight::OpaqueRedirect(next));
                        }
                        net::cors::RedirectMode::Follow => {}
                    }
                    tainted |= dnr_redirect_taints(&current.url, &next, initiator);
                    redirects += 1;
                    if redirects > DNR_MAX_REDIRECTS {
                        self.dnr_stop(request_meta, &current.url, "net::ERR_TOO_MANY_REDIRECTS");
                        break Err(DialFailure::Limit);
                    }
                    current.url = next;
                }
                DnrBeforeRequest::Block => {
                    self.dnr_stop(request_meta, &current.url, "net::ERR_BLOCKED_BY_CLIENT");
                    break Err(DialFailure::Cancelled);
                }
            }
        }
    }

    fn dnr_after_response(
        &self,
        preflight: &mut DnrPreflight,
        headers: &mut Vec<(String, String)>,
    ) {
        let evaluation = self.dnr_evaluate_response(
            &preflight.engine,
            &preflight.request,
            &mut preflight.state,
            headers,
        );
        let mut list = dnr::HeaderList::from_pairs(headers.iter().cloned());
        let operations: Vec<dnr::HeaderOperationRecord> = evaluation
            .header_operations
            .into_iter()
            .filter(|operation| operation.target == dnr::HeaderTarget::Response)
            .collect();
        list.apply(&operations);
        if !operations.is_empty() {
            *headers = list.into_entries();
        }
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-network-is-offline
    fn offline(&self) -> bool {
        self.emulation.offline(self.tab_id)
    }

    fn current_overrides(&self) -> net::RequestOverrides {
        let mut overrides = self.overrides.lock().clone();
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
        self.overrides.lock().identity = identity;
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Network/#method-setExtraHTTPHeaders
    pub(crate) fn set_extra_headers(
        &self,
        headers: &[(String, String)],
    ) -> Result<(), net::HeaderError> {
        let parsed = net::RequestOverrides::parse_extra_headers(headers)?;
        self.overrides.lock().extra_headers = parsed;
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
        navigation: renderer::NavigationPayload,
        reply: UnboundedSender<(u64, Result<NavOutcome, DialFailure>)>,
        mut cancel: tokio::sync::watch::Receiver<bool>,
    ) -> rt::JoinHandle<()> {
        let network = self.clone();
        rt::spawn(async move {
            let result = tokio::select! {
                biased;
                _ = cancel.changed() => Err(DialFailure::Cancelled),
                result = network.navigate(&url, initiator.as_ref(), &navigation) => result,
            };
            let _send_result = reply.send((epoch, result));
        })
    }

    // https://w3c.github.io/webdriver-bidi/#get-the-request-data
    fn begin_navigation(
        &self,
        url: &Url,
        source: Option<&NavigationInitiator>,
        navigation: &renderer::NavigationPayload,
        deadline: Instant,
    ) -> Option<RequestMeta> {
        let body_size = (!navigation.body.is_empty())
            .then(|| u64::try_from(navigation.body.len()).ok())
            .flatten();
        let mut meta = self.broker.is_active().then(|| RequestMeta {
            request_id: self.broker.next_request_id(),
            tab: self.tab_id(),
            user_context: self.user_context.clone(),
            frame: renderer::FrameId::MAIN,
            is_navigation: true,
            url: url.clone(),
            method: navigation.method.as_str().to_owned(),
            headers: Vec::new(),
            cookies: Vec::new(),
            resource_type: ResourceType::Document,
            initiator_type: None,
            body_size,
        })?;
        let Ok(probe) = self.build_nav_request(
            PreparedNavRequest {
                url: url.clone(),
                method: navigation.method.clone(),
                headers: None,
                header_modifications: Vec::new(),
                body: (!navigation.body.is_empty()).then(|| navigation.body.clone()),
                content_type: navigation.content_type.clone(),
                credentials: None,
                cookie_header: None,
            },
            source,
            deadline,
        ) else {
            return None;
        };
        if let Some(headers) = self.dialer.agent().preview_request_headers(&probe) {
            meta.headers = headers;
        }
        if let Some((_, records)) = self.dialer.agent().outbound_cookies(&probe) {
            meta.cookies = records;
        }
        Some(meta)
    }

    pub(crate) async fn navigate(
        &self,
        url: &Url,
        source: Option<&NavigationInitiator>,
        navigation: &renderer::NavigationPayload,
    ) -> Result<NavOutcome, DialFailure> {
        let started = Instant::now();
        let redacted = crate::actor::log_url(url);
        logging::trace!(target: "browser::net", "nav start {redacted}");
        let deadline = self.dialer.agent().clock().monotonic() + dial::PAGE_FETCH_TIMEOUT;
        let permits =
            Self::acquire(&self.permits.navigation, started + dial::PAGE_FETCH_TIMEOUT).await?;
        let tab = self.tab_id();
        let mut request_meta = self.begin_navigation(url, source, navigation, deadline);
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
        let dnr_initiator = source.and_then(|source| origin_url(&source.origin));
        let preflight = self.dnr_navigation_preflight(
            url.clone(),
            dnr_initiator.as_ref(),
            request_meta.as_ref(),
        )?;
        let prepared = PreparedNavRequest {
            url: preflight.url,
            method: navigation.method.clone(),
            headers: None,
            header_modifications: preflight.header_modifications,
            body: (!navigation.body.is_empty()).then(|| navigation.body.clone()),
            content_type: navigation.content_type.clone(),
            credentials: None,
            cookie_header: preflight.cookie_header,
        };
        let prepared = match self
            .intercept_before_nav(request_meta.as_mut(), prepared, source, deadline)
            .await?
        {
            NavIntercept::Synthetic(outcome) => return Ok(*outcome),
            NavIntercept::Request(prepared) => *prepared,
        };
        let target_url = prepared.url.clone();
        let request_origin =
            source.map_or_else(url::Origin::new_opaque, |source| source.origin.clone());
        self.drive_navigation(NavAttempt {
            prepared,
            source,
            deadline,
            request_meta,
            permits,
            request_origin,
            dnr: preflight.dnr,
            target_url,
            redacted,
            started,
        })
        .await
    }

    async fn drive_navigation(
        &self,
        mut attempt: NavAttempt<'_>,
    ) -> Result<NavOutcome, DialFailure> {
        loop {
            let request =
                self.build_nav_request(attempt.prepared.clone(), attempt.source, attempt.deadline)?;
            let probe = request.clone();
            let response = match self.dialer.agent().send(request).await {
                Ok(response) => {
                    self.flush_cookies();
                    response
                }
                Err(error) => {
                    logging::trace!(
                        target: "browser::net",
                        "nav failed {} in {:?}: {error:?}",
                        attempt.redacted,
                        attempt.started.elapsed()
                    );
                    let failure = dial_failure(&error);
                    if let Some(meta) = attempt.request_meta.as_ref() {
                        self.broker
                            .fetch_error(meta, &attempt.target_url, &format!("{failure:?}"));
                    }
                    return Err(failure);
                }
            };
            logging::trace!(
                target: "browser::net",
                "nav head {} -> {} {} in {:?}",
                attempt.redacted,
                response.status(),
                crate::actor::log_url(response.final_url()),
                attempt.started.elapsed()
            );
            match self
                .finish_nav_response(
                    response,
                    &probe,
                    attempt.request_meta.take(),
                    attempt.permits,
                    &attempt.request_origin,
                    &mut attempt.dnr,
                )
                .await?
            {
                NavStep::Done(outcome) => return Ok(*outcome),
                NavStep::RetryWithCredentials(retry) => {
                    let NavRetry {
                        credentials,
                        request_meta,
                        permits,
                        url,
                        method,
                    } = *retry;
                    attempt
                        .prepared
                        .retry_with_credentials(url, method, credentials);
                    attempt.request_meta = request_meta;
                    attempt.permits = permits;
                }
            }
        }
    }

    async fn intercept_before_nav(
        &self,
        request_meta: Option<&mut RequestMeta>,
        mut prepared: PreparedNavRequest,
        source: Option<&NavigationInitiator>,
        deadline: Instant,
    ) -> Result<NavIntercept, DialFailure> {
        let Some(meta) = request_meta else {
            // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-network-is-offline
            return if self.offline() {
                Err(DialFailure::Connect)
            } else {
                Ok(NavIntercept::Request(Box::new(prepared)))
            };
        };
        let intercept = match self.broker.before_request_sent(meta).await {
            BeforeRequestAction::Proceed => NavIntercept::Request(Box::new(prepared)),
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
                    prepared.headers = Some(hdrs.clone());
                }
                prepared.body = body;
                if let Some(ref cookie) = cookie_header {
                    set_cookie_header(&mut meta.headers, cookie);
                    filter_request_cookies(&mut meta.cookies, cookie);
                }
                prepared.cookie_header = cookie_header;
                NavIntercept::Request(Box::new(prepared))
            }
            BeforeRequestAction::ProvideResponse {
                status,
                reason_phrase,
                headers,
                body,
            } => {
                let probe = self
                    .build_nav_request(prepared.clone(), source, deadline)
                    .ok();
                NavIntercept::Synthetic(Box::new(self.synthetic_nav_outcome(
                    probe.as_ref(),
                    meta.clone(),
                    SyntheticResponse {
                        url: prepared.url,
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
                    .fetch_error(meta, &prepared.url, "net::ERR_FAILED");
                return Err(DialFailure::Connect);
            }
        };
        // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-network-is-offline
        if matches!(&intercept, NavIntercept::Request(_)) && self.offline() {
            self.broker
                .fetch_error(meta, &meta.url, "net::ERR_INTERNET_DISCONNECTED");
            return Err(DialFailure::Connect);
        }
        Ok(intercept)
    }

    fn build_nav_request(
        &self,
        prepared: PreparedNavRequest,
        source: Option<&NavigationInitiator>,
        deadline: Instant,
    ) -> Result<Request, DialFailure> {
        // https://html.spec.whatwg.org/multipage/links.html#downloading-hyperlinks
        let navigation = if source.is_some_and(|source| source.download) {
            net::Navigation::download()
        } else {
            net::Navigation::document(source.is_none_or(|source| source.user_activated))
        };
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
        request.owner = self.tab_id().map(|tab| u64::from(tab.get()));
        if let Some(headers) = prepared.headers {
            for (name, value) in headers {
                let _ = request.headers.append(&name, value);
            }
        }
        if let Some(body) = prepared.body {
            request.body = Some(body);
        }
        if let Some(content_type) = prepared.content_type {
            request.headers.remove("content-type");
            let _ = request.headers.append("Content-Type", content_type);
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
        // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-ModifyHeaderInfo — extension header changes sit below the fetch header guard, so a navigation may carry a header the page cannot set
        request
            .headers
            .apply_modifications(&prepared.header_modifications)
            .map_err(|_| DialFailure::Connect)?;
        Ok(request)
    }

    async fn finish_nav_response(
        &self,
        response: net::Response,
        request: &net::Request,
        request_meta: Option<RequestMeta>,
        permits: tokio::sync::OwnedSemaphorePermit,
        request_origin: &url::Origin,
        dnr: &mut DnrPreflight,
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
                        Some(request),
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
        self.dnr_after_response(dnr, &mut nav.headers);
        nav.apply(None, None, None);
        let document = DnrDocument {
            request: self.dnr_request(
                nav.final_url.clone(),
                &final_method,
                dnr::ResourceType::MainFrame,
                dnr.request.initiator_url(),
                None,
                Some(renderer::FrameId::MAIN),
            ),
            headers: nav.headers.clone(),
        };
        let body = response.into_body().await;
        Ok(NavStep::Done(Box::new(NavOutcome {
            head: nav.head,
            body: NavBody::Stream(body),
            status: nav.status,
            status_text: nav.status_text,
            final_url: nav.final_url,
            headers: nav.headers,
            request_meta,
            dnr: Some(Box::new(document)),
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
                Some(request),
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
        let dnr = DnrDocument {
            request: self.dnr_request(
                url.clone(),
                &Method::GET,
                dnr::ResourceType::MainFrame,
                None,
                None,
                Some(renderer::FrameId::MAIN),
            ),
            headers: served.headers.clone(),
        };
        Ok(NavOutcome {
            head,
            body: NavBody::Bytes(served.body),
            status: 200,
            status_text: "OK".to_owned(),
            final_url: url.clone(),
            headers: served.headers,
            request_meta,
            dnr: Some(Box::new(dnr)),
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
        Ok(extension_outcome(request, served))
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/extension_protocols.cc — a synchronous extension import reads the same installed package with the same checks, without a network round trip.
    pub(crate) fn extension_dial_sync(
        &self,
        request: &DialRequest,
        initiator: &url::Origin,
    ) -> Result<DialOutcome, DialFailure> {
        let requester = crate::extension::ExtensionRequester::from_initiator(Some(initiator));
        let served = self
            .extensions
            .serve(&request.url, &requester)
            .map_err(|_| DialFailure::Cancelled)?;
        Ok(extension_outcome(request, served))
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
        request: Option<&net::Request>,
        meta: RequestMeta,
        resp: SyntheticResponse,
    ) -> NavOutcome {
        if let Some(request) = request {
            self.store_intercepted_cookies(request, &resp.url, &[], &resp.headers);
        }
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
        let method = request.map_or(Method::GET, |request| request.method.clone());
        let dnr = DnrDocument {
            request: self.dnr_request(
                resp.url.clone(),
                &method,
                dnr::ResourceType::MainFrame,
                None,
                None,
                Some(renderer::FrameId::MAIN),
            ),
            headers: resp.headers.clone(),
        };
        NavOutcome {
            head,
            body: NavBody::Bytes(resp.body),
            status: resp.status,
            status_text: resp.reason_phrase,
            final_url: resp.url,
            headers: resp.headers,
            request_meta: Some(meta),
            dnr: Some(Box::new(dnr)),
            _permit: None,
        }
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/network-requests — an extension whose manifest grants the host reaches it without a CORS check, the way Chrome exempts every extension request that has host permission
    fn extension_cors_exempt(&self, url: &Url, initiator: &url::Origin) -> bool {
        let Some(id) = crate::extension::extension_id_of_origin(initiator) else {
            return false;
        };
        self.extensions.stored(id).is_some_and(|stored| {
            stored
                .granted
                .hosts()
                .iter()
                .any(|pattern| pattern.matches(url))
        })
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
            resource_type: resource_type_for(request.policy.kind()),
            initiator_type: request.initiator_type,
            body_size: request
                .has_body()
                .then(|| u64::try_from(request.body.len()).unwrap_or(u64::MAX)),
        });
        if let Some(ref meta) = request_meta {
            // https://w3c.github.io/webdriver-bidi/#clone-network-request-body
            self.broker
                .record_request_body(meta.request_id, meta.tab, request);
        }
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
        frame: Option<renderer::FrameId>,
    ) -> Result<net::WireWebSocket, DialFailure> {
        // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-ResourceType — the opening handshake is a `websocket` request
        let engine = self.dnr_engine_or_fail(None, &request.url)?;
        let initiator_url = origin_url(&request.origin);
        let mut state = dnr::RequestState::new();
        let mut input = DnrBeforeRequestInput {
            url: &request.url,
            method: &Method::GET,
            resource_type: dnr::ResourceType::WebSocket,
            initiator: initiator_url.as_ref(),
            top_frame: None,
            frame,
        };
        match self.dnr_hop(&engine, &mut input, &mut state) {
            DnrBeforeRequest::Proceed(_, operations) => {
                request.header_modifications = request_header_modifications(&operations);
                let mut cookie = request.cookie_header.take();
                apply_cookie_operations(&mut cookie, &operations);
                request.cookie_header = cookie;
            }
            // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/ruleset_matcher_base.cc;l=418 — redirecting a WebSocket handshake is prohibited, so only block can reach here
            DnrBeforeRequest::Redirect(_) | DnrBeforeRequest::Block => {
                return Err(DialFailure::Cancelled);
            }
        }
        let deadline = Instant::now() + dial::PAGE_FETCH_TIMEOUT;
        let admission = TabAdmission {
            global: &self.permits.global,
            tab: &self.tab,
        };
        let _permit = admission.acquire(deadline).await?;
        // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-network-is-offline
        if self.offline() {
            return Err(DialFailure::Connect);
        }
        // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch — the opening handshake shares the page's fetch budget
        request.deadline = Some(deadline);
        let result = self
            .dialer
            .agent()
            .websocket(request)
            .await
            .map_err(|error| dial_failure(&error));
        self.flush_cookies();
        result
    }

    pub(crate) async fn dial_request(
        &self,
        request: &DialRequest,
        initiator: &url::Origin,
        initiator_space: net::AddressSpace,
        owner: RendererAssignmentId,
        top_frame: Option<&Url>,
    ) -> Result<DialOutcome, DialFailure> {
        let source = DialSource {
            initiator: dial::Initiator {
                origin: initiator,
                space: initiator_space,
            },
            owner,
            top_frame,
        };
        self.fetch(request, source, ResponseBodies::Deliver).await
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#create-navigation-params-by-fetching
    pub(crate) async fn dial_page_navigation(
        &self,
        request: &DialRequest,
        source: DialSource<'_>,
    ) -> Result<NavigationResponse, DialFailure> {
        let slot = HeldSlot::default();
        let outcome = self
            .fetch(request, source, ResponseBodies::Hold(&slot))
            .await?;
        let HeldSlot { body, request_meta } = slot;
        let held = body
            .into_inner()
            .filter(|held| matches!(outcome.body, ResponseBody::Streamed(id) if id == held.id));
        Ok(NavigationResponse {
            outcome,
            held,
            request_meta: request_meta.into_inner(),
            broker: Arc::clone(&self.broker),
        })
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#create-navigation-params-by-fetching
    pub(crate) async fn main_document(
        &self,
        response: NavigationResponse,
        initiator: &url::Origin,
    ) -> NavOutcome {
        let (outcome, body, request_meta) = response.into_body().await;
        let mut head = renderer::ResponseHead::http(
            outcome.status,
            outcome.final_url.clone(),
            outcome.content_type,
            &outcome.headers,
            outcome.address_space,
        );
        head.referrer = outcome.referrer;
        let dnr = DnrDocument {
            request: self.dnr_request(
                outcome.final_url.clone(),
                &outcome.final_method,
                dnr::ResourceType::MainFrame,
                origin_url(initiator).as_ref(),
                None,
                Some(renderer::FrameId::MAIN),
            ),
            headers: outcome.headers.clone(),
        };
        NavOutcome {
            head,
            body,
            status: outcome.status,
            status_text: outcome.status_text,
            final_url: outcome.final_url,
            headers: outcome.headers,
            request_meta,
            dnr: Some(Box::new(dnr)),
            _permit: None,
        }
    }

    async fn fetch(
        &self,
        request: &DialRequest,
        source: DialSource<'_>,
        bodies: ResponseBodies<'_>,
    ) -> Result<DialOutcome, DialFailure> {
        let DialSource {
            initiator: dial_initiator,
            owner,
            top_frame,
        } = source;
        let initiator = dial_initiator.origin;
        let started = Instant::now();
        let (mut request_meta, _keepalive) = self.begin_dial(request)?;
        bodies.note_request(request_meta.as_ref());
        let pending = AbortedDial {
            broker: Arc::clone(&self.broker),
            meta: request_meta.clone(),
        };
        let result = async {
            if request.url.scheme() == crate::extension::EXTENSION_SCHEME {
                return self.extension_dial(request, initiator, request_meta.as_ref());
            }
            let resource_type = dnr_resource_type(request.policy, request.frame);
            let initiator_url = origin_url(initiator);
            let (dnr, current) = match self.dnr_dial_preflight(
                request,
                resource_type,
                initiator_url.as_ref(),
                top_frame,
                request_meta.as_ref(),
            )? {
                DnrDialPreflight::Proceed(dnr, current) => (dnr, current),
                // https://fetch.spec.whatwg.org/#concept-filtered-response-opaque-redirect
                DnrDialPreflight::OpaqueRedirect(url) => {
                    return Ok(DialOutcome::opaque_redirect(url, request.method.clone()));
                }
            };
            if let Some(meta) = request_meta.as_mut() {
                self.record_request_cookies(meta, &current, dial_initiator, started);
            }
            logging::trace!(
                target: "browser::net",
                "request start {:?} {}",
                request.policy.kind(),
                crate::actor::log_url(&current.url)
            );
            let modified_request = match self
                .intercept_before_dial(request_meta.as_mut(), &current, dial_initiator)
                .await?
            {
                DialIntercept::Synthetic(outcome) => return Ok(*outcome),
                DialIntercept::Continue(modified) => modified,
            };
            let effective = modified_request.map_or(*current, |next| *next);
            if let Some(meta) = request_meta.as_mut() {
                meta.body_size = effective
                    .has_body()
                    .then(|| u64::try_from(effective.body.len()).unwrap_or(u64::MAX));
                self.broker
                    .record_request_body(meta.request_id, meta.tab, &effective);
            }
            self.exchange(DialExchange {
                request: &effective,
                initiator: dial_initiator,
                owner,
                started,
                request_meta,
                dnr: *dnr,
                bodies,
            })
            .await
        }
        .await;
        pending.settle();
        result
    }

    fn dial_options(
        &self,
        request: &DialRequest,
        initiator: dial::Initiator<'_>,
        credentials: Option<&AuthCredentials>,
    ) -> dial::DialOptions {
        dial::DialOptions {
            overrides: self.current_overrides(),
            credentials: credentials.map(|credentials| net::BasicCredentials {
                username: credentials.username.clone(),
                password: credentials.password.clone(),
            }),
            cors_exempt: self.extension_cors_exempt(&request.url, initiator.origin),
        }
    }

    async fn exchange(&self, exchange: DialExchange<'_>) -> Result<DialOutcome, DialFailure> {
        let DialExchange {
            request,
            initiator,
            owner,
            started,
            request_meta,
            mut dnr,
            bodies,
        } = exchange;
        let admission = TabAdmission {
            global: &self.permits.global,
            tab: &self.tab,
        };
        let sink = TabBodySink {
            handle: self,
            owner,
            request_id: request_meta.as_ref().map(|meta| meta.request_id),
        };
        let held = match bodies {
            ResponseBodies::Deliver => None,
            ResponseBodies::Hold(slot) => Some(HeldBodySink { handle: self, slot }),
        };
        let mut retry: Option<DialRequest> = None;
        let mut credentials: Option<AuthCredentials> = None;
        loop {
            bodies.begin_attempt();
            let current = retry.as_ref().unwrap_or(request);
            let options = self.dial_options(current, initiator, credentials.as_ref());
            let delivery = match (&held, current.delivery) {
                (Some(held), _) => DialDelivery::Streamed(held),
                (None, renderer::BodyDelivery::Stream) => DialDelivery::Streamed(&sink),
                (None, renderer::BodyDelivery::Buffer) => DialDelivery::Buffered,
            };
            let result = self
                .dialer
                .dial(
                    current,
                    initiator,
                    owner.get(),
                    options,
                    &admission,
                    delivery,
                )
                .await;
            let result = match result {
                Ok(dial::Dialed {
                    outcome,
                    from_cache,
                }) => {
                    if outcome.cookies_stored {
                        self.flush_cookies();
                    }
                    match self
                        .intercept_dial_response(
                            request_meta.as_ref(),
                            owner,
                            outcome,
                            InterceptedDial {
                                request: current,
                                initiator,
                                from_cache,
                                bodies,
                            },
                        )
                        .await
                    {
                        Ok(DialStep::Done(mut done)) => {
                            self.dnr_after_response(&mut dnr, &mut done.headers);
                            done.content_type =
                                net::combined_header_in(&done.headers, "content-type");
                            Ok(*done)
                        }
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
                    if let Some(meta) = request_meta.as_ref() {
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
        let Ok(probe) = dial::outbound_request(
            request,
            initiator,
            started + dial::PAGE_FETCH_TIMEOUT,
            &HashMap::new(),
        ) else {
            return;
        };
        if let Some(headers) = self.dialer.agent().preview_request_headers(&probe) {
            meta.headers = headers;
        }
        if let Some((_, records)) = self.dialer.agent().outbound_cookies(&probe) {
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
            // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-network-is-offline
            return if self.offline() {
                Err(DialFailure::Connect)
            } else {
                Ok(DialIntercept::Continue(None))
            };
        };
        let intercept = match self.broker.before_request_sent(meta).await {
            BeforeRequestAction::Proceed => DialIntercept::Continue(None),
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
                DialIntercept::Continue(Some(Box::new(next)))
            }
            BeforeRequestAction::ProvideResponse {
                status,
                reason_phrase,
                headers,
                body,
            } => {
                let probe = self.outbound_probe(request, initiator);
                DialIntercept::Synthetic(Box::new(self.synthetic_dial_outcome(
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
                return Err(DialFailure::Connect);
            }
        };
        // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-network-is-offline
        if matches!(&intercept, DialIntercept::Continue(_)) && self.offline() {
            self.broker
                .fetch_error(meta, &meta.url, "net::ERR_INTERNET_DISCONNECTED");
            return Err(DialFailure::Connect);
        }
        Ok(intercept)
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
            from_cache: source.from_cache,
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
                    from_cache: source.from_cache,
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
                self.record_dial_completed(meta, &outcome, &resp, source.bodies);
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
        bodies: ResponseBodies<'_>,
    ) {
        if let ResponseBody::Streamed(id) = outcome.body
            && bodies.defers_completion(meta, resp, id)
        {
            return;
        }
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
            upgraded_redirect: None,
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
        let stored = !added.is_empty()
            && self
                .dialer
                .agent()
                .store_response_cookies(request, url, &added);
        if stored {
            self.flush_cookies();
        }
        stored
    }

    fn start_stream(&self, start: StreamStart<'_>) -> DialOutcome {
        let StreamStart {
            request,
            sent,
            initiator,
            owner,
            response,
            permits,
            request_id,
        } = start;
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
        let store = PendingStore::new(cache, request, sent, initiator, owner.get(), &outcome);
        let task = spawn_stream_body(StreamJob {
            response,
            integrity: request.integrity.clone(),
            store,
            permits,
            kind: request.policy.kind(),
            url: crate::actor::log_url(&request.url),
            tx,
            broker: Arc::clone(&self.broker),
            record: request_id
                .filter(|_| self.broker.is_active())
                .map(|request_id| (request_id, self.tab_id)),
        });
        let id = self.mint_stream();
        self.streams.lock().insert(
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

    fn mint_stream(&self) -> StreamId {
        StreamId::mint(self.next_stream.fetch_add(1, Ordering::Relaxed))
    }

    pub(crate) async fn read_stream(
        &self,
        owner: RendererAssignmentId,
        id: StreamId,
    ) -> Result<Option<Vec<u8>>, DialFailure> {
        let rx = self
            .streams
            .lock()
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
        let mut streams = self.streams.lock();
        if let Entry::Occupied(entry) = streams.entry(id)
            && entry.get().owner == owner
        {
            abort_stream(Some(entry.remove()));
        }
    }

    fn remove_stream(&self, id: StreamId) {
        let mut streams = self.streams.lock();
        abort_stream(streams.remove(&id));
    }

    pub(crate) fn release_streams(&self, owner: RendererAssignmentId) {
        let mut streams = self.streams.lock();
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

// https://www.rfc-editor.org/rfc/rfc9111#section-3
impl PendingStore {
    fn new(
        cache: &Arc<HttpCache>,
        request: &DialRequest,
        sent: &[(String, String)],
        initiator: &url::Origin,
        partition: u64,
        outcome: &DialOutcome,
    ) -> Option<Self> {
        cache.may_store(request, sent, outcome).then(|| Self {
            outcome: outcome.clone(),
            cache: Arc::clone(cache),
            request: request.clone(),
            sent: sent.to_vec(),
            initiator: initiator.clone(),
            partition,
        })
    }

    fn remember(self, body: ResponseBody) {
        let mut outcome = self.outcome;
        outcome.body = body;
        self.cache.remember(
            &self.request,
            &self.sent,
            &self.initiator,
            self.partition,
            &outcome,
        );
    }
}

struct StreamJob {
    response: net::Response,
    integrity: Option<String>,
    store: Option<PendingStore>,
    permits: DialPermits,
    kind: DialKind,
    url: String,
    tx: tokio::sync::mpsc::Sender<StreamMessage>,
    broker: Arc<NetworkBroker>,
    record: Option<(NetworkRequestId, Option<TabId>)>,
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
        broker,
        record,
    } = job;
    rt::spawn(async move {
        let _permits = permits;
        let collect = store.is_some() || integrity.is_some();
        let mode = if collect {
            BodyMode::Buffer { integrity }
        } else {
            BodyMode::Stream
        };
        let mut recorded = record.map(|_| Vec::new());
        let mut reader = BodyReader::new(response, mode).await;
        loop {
            match reader.next().await {
                BodyEvent::Chunk(chunk) => {
                    if let Some(bytes) = recorded.as_mut() {
                        if bytes.len().saturating_add(chunk.len()) <= MAX_CACHED_BODY_BYTES {
                            bytes.extend_from_slice(&chunk);
                        } else {
                            recorded = None;
                        }
                    }
                    if tx.send(StreamMessage::Chunk(chunk)).await.is_err() {
                        return;
                    }
                }
                BodyEvent::Done(body) => {
                    if let (Some(bytes), Some((request_id, tab))) = (recorded, record) {
                        broker.record_body(request_id, tab, &bytes);
                    }
                    if let Some(store) = store {
                        store.remember(ResponseBody::Bytes(body));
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
    header_modifications: Vec<net::HeaderModification>,
    body: Option<Vec<u8>>,
    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#submit-as-entity-body
    content_type: Option<String>,
    credentials: Option<AuthCredentials>,
    cookie_header: Option<String>,
}

impl PreparedNavRequest {
    // https://fetch.spec.whatwg.org/#http-network-or-cache-fetch
    fn retry_with_credentials(&mut self, url: Url, method: Method, credentials: AuthCredentials) {
        let bodyless = method != self.method;
        if bodyless {
            self.body = None;
            self.content_type = None;
            if let Some(headers) = self.headers.as_mut() {
                headers.retain(|(name, _)| !is_body_header(name));
            }
        }
        if web_origin::from_url(&url) != web_origin::from_url(&self.url)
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
        request.body_len = None;
        request.content_type = None;
        request.headers.retain(|(name, _)| !is_body_header(name));
    }
    request
        .headers
        .retain(|(name, _)| !name.eq_ignore_ascii_case("authorization"));
    if web_origin::from_url(&retry.url) != web_origin::from_url(&request.url) {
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
        let mut head = renderer::ResponseHead::http(
            status,
            final_url.clone(),
            content_type,
            &http_headers,
            address_space,
        );
        head.referrer = response.referrer().cloned();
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
        let referrer = self.head.referrer.take();
        self.head = renderer::ResponseHead::http(
            self.status,
            self.final_url.clone(),
            net::combined_header_in(&self.headers, "content-type"),
            &self.headers,
            self.address_space,
        );
        self.head.referrer = referrer;
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/declarative_net_request/ruleset_manager.cc;l=536
enum DnrBeforeRequest {
    Proceed(Box<dnr::Request>, Vec<dnr::HeaderOperationRecord>),
    Redirect(Url),
    Block,
}

struct DnrBeforeRequestInput<'a> {
    url: &'a Url,
    method: &'a Method,
    resource_type: dnr::ResourceType,
    initiator: Option<&'a Url>,
    top_frame: Option<&'a Url>,
    frame: Option<renderer::FrameId>,
}

struct DnrPreflight {
    engine: Arc<dnr::Engine>,
    request: Box<dnr::Request>,
    state: dnr::RequestState,
}

enum DnrDialPreflight {
    Proceed(Box<DnrPreflight>, Box<DialRequest>),
    OpaqueRedirect(Url),
}

struct NavPreflight {
    dnr: DnrPreflight,
    url: Url,
    header_modifications: Vec<net::HeaderModification>,
    cookie_header: Option<String>,
}

struct NavAttempt<'a> {
    prepared: PreparedNavRequest,
    source: Option<&'a NavigationInitiator>,
    deadline: Instant,
    request_meta: Option<RequestMeta>,
    permits: tokio::sync::OwnedSemaphorePermit,
    request_origin: url::Origin,
    dnr: DnrPreflight,
    target_url: Url,
    redacted: String,
    started: Instant,
}

struct DialExchange<'a> {
    request: &'a DialRequest,
    initiator: dial::Initiator<'a>,
    owner: RendererAssignmentId,
    started: Instant,
    request_meta: Option<RequestMeta>,
    dnr: DnrPreflight,
    bodies: ResponseBodies<'a>,
}

#[derive(Clone, Copy)]
pub(crate) struct DialSource<'a> {
    pub(crate) initiator: dial::Initiator<'a>,
    pub(crate) owner: RendererAssignmentId,
    pub(crate) top_frame: Option<&'a Url>,
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#rule-evaluation — run the operations against a sentinel per touched header so `set`, `append` and `remove` keep their cross-extension precedence, then hand the net layer a plan it applies after the fetch header guard
fn request_header_modifications(
    operations: &[dnr::HeaderOperationRecord],
) -> Vec<net::HeaderModification> {
    const SENTINEL: &str = "\u{1}dnr";
    let request: Vec<dnr::HeaderOperationRecord> = operations
        .iter()
        .filter(|operation| {
            operation.target == dnr::HeaderTarget::Request
                && !operation.header.eq_ignore_ascii_case("cookie")
        })
        .cloned()
        .collect();
    if request.is_empty() {
        return Vec::new();
    }
    let mut names: Vec<&str> = Vec::new();
    let mut list = dnr::HeaderList::new();
    for operation in &request {
        if !header_name_seen(&names, &operation.header) {
            names.push(&operation.header);
            list.push(&operation.header, SENTINEL);
        }
    }
    list.apply(&request);
    let entries = list.into_entries();
    let mut modifications = Vec::new();
    for name in names {
        let values: Vec<&str> = entries
            .iter()
            .filter(|(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
            .collect();
        if values.contains(&SENTINEL) {
            for value in values.iter().filter(|value| **value != SENTINEL) {
                modifications.push(net::HeaderModification {
                    name: name.to_owned(),
                    operation: net::HeaderModificationOperation::Append,
                    value: Some((*value).to_owned()),
                });
            }
        } else if let Some(value) = values.first() {
            modifications.push(net::HeaderModification {
                name: name.to_owned(),
                operation: net::HeaderModificationOperation::Set,
                value: Some((*value).to_owned()),
            });
        } else {
            modifications.push(net::HeaderModification {
                name: name.to_owned(),
                operation: net::HeaderModificationOperation::Remove,
                value: None,
            });
        }
    }
    modifications
}

fn header_name_seen(names: &[&str], name: &str) -> bool {
    names.iter().any(|seen| seen.eq_ignore_ascii_case(name))
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#rule-evaluation — a cookie operation becomes the explicit cookie override because the jar fills that header later
fn apply_cookie_operations(cookie: &mut Option<String>, operations: &[dnr::HeaderOperationRecord]) {
    let mut appended: Option<String> = None;
    for operation in operations.iter().filter(|operation| {
        operation.target == dnr::HeaderTarget::Request
            && operation.header.eq_ignore_ascii_case("cookie")
    }) {
        match operation.operation {
            dnr::HeaderOperation::Remove if appended.is_none() => {
                *cookie = Some(String::new());
                return;
            }
            dnr::HeaderOperation::Set if appended.is_none() => {
                *cookie = Some(operation.value.clone().unwrap_or_default());
                return;
            }
            dnr::HeaderOperation::Append => {
                let value = appended.get_or_insert_with(|| cookie.clone().unwrap_or_default());
                if !value.is_empty() {
                    value.push_str("; ");
                }
                value.push_str(operation.value.as_deref().unwrap_or_default());
            }
            dnr::HeaderOperation::Remove | dnr::HeaderOperation::Set => {}
        }
    }
    if let Some(value) = appended {
        *cookie = Some(value);
    }
}

// https://fetch.spec.whatwg.org/#http-redirect-fetch — an internal redirect to a cross-origin URL taints the request origin unless the initiator shares the current URL's origin
fn dnr_redirect_taints(current: &Url, next: &Url, initiator: Option<&Url>) -> bool {
    web_origin::from_url(current) != web_origin::from_url(next)
        && initiator.is_some_and(|initiator| {
            web_origin::from_url(initiator) != web_origin::from_url(current)
        })
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-ResourceType
fn dnr_resource_type(
    policy: renderer::RequestPolicy,
    frame: Option<renderer::FrameId>,
) -> dnr::ResourceType {
    match policy.kind() {
        DialKind::JsFetch => dnr::ResourceType::XmlHttpRequest,
        DialKind::Ping => dnr::ResourceType::Ping,
        DialKind::ClassicScript | DialKind::ModuleScript => dnr::ResourceType::Script,
        DialKind::Stylesheet => dnr::ResourceType::Stylesheet,
        DialKind::Image => dnr::ResourceType::Image,
        DialKind::Font => dnr::ResourceType::Font,
        DialKind::CspReport => dnr::ResourceType::CspReport,
        DialKind::FrameLoad => {
            if frame == Some(renderer::FrameId::MAIN) {
                dnr::ResourceType::MainFrame
            } else {
                dnr::ResourceType::SubFrame
            }
        }
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-RequestMethod
fn dnr_method(method: &Method) -> dnr::Method {
    match method.as_str() {
        "CONNECT" => dnr::Method::Connect,
        "DELETE" => dnr::Method::Delete,
        "GET" => dnr::Method::Get,
        "HEAD" => dnr::Method::Head,
        "OPTIONS" => dnr::Method::Options,
        "PATCH" => dnr::Method::Patch,
        "POST" => dnr::Method::Post,
        "PUT" => dnr::Method::Put,
        _ => dnr::Method::Other,
    }
}

// https://url.spec.whatwg.org/#serialize-an-origin
pub(crate) fn origin_url(origin: &url::Origin) -> Option<Url> {
    if matches!(origin, url::Origin::Opaque(_)) {
        return None;
    }
    Url::parse(&web_origin::serialize(origin)).ok()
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

// https://fetch.spec.whatwg.org/#fetch-controller-abort
struct AbortedDial {
    broker: Arc<NetworkBroker>,
    meta: Option<RequestMeta>,
}

impl AbortedDial {
    fn settle(mut self) {
        self.meta = None;
    }
}

impl Drop for AbortedDial {
    fn drop(&mut self) {
        if let Some(meta) = self.meta.take() {
            self.broker
                .fetch_error(&meta, &meta.url, "net::ERR_ABORTED");
        }
    }
}

#[derive(Clone, Copy)]
struct InterceptedDial<'a> {
    request: &'a DialRequest,
    initiator: dial::Initiator<'a>,
    // https://w3c.github.io/webdriver-bidi/#type-network-ResponseData
    from_cache: bool,
    bodies: ResponseBodies<'a>,
}

enum DialIntercept {
    Continue(Option<Box<DialRequest>>),
    Synthetic(Box<DialOutcome>),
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

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#type-ResourceType
fn resource_type_for(kind: DialKind) -> ResourceType {
    match kind {
        DialKind::FrameLoad => ResourceType::Document,
        DialKind::ClassicScript | DialKind::ModuleScript => ResourceType::Script,
        DialKind::Stylesheet => ResourceType::Stylesheet,
        DialKind::Image => ResourceType::Image,
        DialKind::Font => ResourceType::Font,
        DialKind::JsFetch => ResourceType::Fetch,
        DialKind::Ping => ResourceType::Ping,
        DialKind::CspReport => ResourceType::Other,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{HashSet, VecDeque};

    use crate::extension::{GrantedPermissions, InstallLifetime};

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
            None,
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
                upgraded_redirect: None,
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
        use net::cors::{CredentialsMode as C, CrossOrigin, RedirectMode as R, RequestMode as M};

        let anon = Some(CrossOrigin::Anonymous);
        let no_cors = RequestPolicy::Fetch(renderer::CorsRequest {
            mode: renderer::CorsMode::NoCors,
            credentials: C::Omit,
            redirect: R::Follow,
        });
        let row = |p, m, c, r, fm, d| (p, m, c, r, fm, d);
        vec![
            row(no_cors, M::NoCors, C::Omit, R::Follow, "no-cors", "empty"),
            row(
                RequestPolicy::ClassicScript { crossorigin: None },
                M::NoCors,
                C::Include,
                R::Follow,
                "no-cors",
                "script",
            ),
            row(
                RequestPolicy::ClassicScript { crossorigin: anon },
                M::Cors,
                C::SameOrigin,
                R::Follow,
                "cors",
                "script",
            ),
            row(
                RequestPolicy::Stylesheet { crossorigin: None },
                M::NoCors,
                C::Include,
                R::Follow,
                "no-cors",
                "style",
            ),
            row(
                RequestPolicy::Image { crossorigin: anon },
                M::Cors,
                C::SameOrigin,
                R::Follow,
                "cors",
                "image",
            ),
            row(
                RequestPolicy::Font,
                M::Cors,
                C::SameOrigin,
                R::Follow,
                "cors",
                "font",
            ),
            row(
                RequestPolicy::FrameLoad,
                M::Navigate,
                C::Include,
                R::Follow,
                "navigate",
                "iframe",
            ),
            row(
                RequestPolicy::CspReportTo,
                M::Cors,
                C::SameOrigin,
                R::Follow,
                "cors",
                "report",
            ),
            row(
                RequestPolicy::CspReportUri,
                M::NoCors,
                C::SameOrigin,
                R::Error,
                "no-cors",
                "report",
            ),
            // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-a-single-module-script
            row(
                RequestPolicy::ModuleScript {
                    credentials: C::Include,
                },
                M::Cors,
                C::Include,
                R::Follow,
                "cors",
                "script",
            ),
            row(
                RequestPolicy::ModuleWorkerScript {
                    credentials: C::Include,
                },
                M::SameOrigin,
                C::Include,
                R::Follow,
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

    // https://w3c.github.io/webdriver-bidi/#command-network-addDataCollector
    #[tokio::test]
    async fn a_streamed_response_body_is_recorded_for_network_data() {
        let context = context();
        let handle = context.tab_handle();
        let mut events = handle.broker().subscribe();
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = listener.local_addr().expect("address");
        let origin = format!("http://{address}");
        let server = rt::spawn(async move {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut buffer = [0u8; 1024];
            let _ = socket.read(&mut buffer).await;
            socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nCache-Control: no-store\r\nContent-Length: 11\r\n\r\n{\"ok\":true}",
                )
                .await
                .expect("response");
        });
        let initiator = Url::parse(&format!("{origin}/page")).expect("page URL");
        let owner = RendererAssignmentId::new(1);
        let mut request = js_fetch(
            renderer::CorsMode::SameOrigin,
            &format!("{origin}/data.json"),
        );
        request.initiator = renderer::SerializedOrigin::from(&initiator.origin());
        request.referrer = renderer::ReferrerRequest::Client {
            url: initiator.clone(),
        };
        request.delivery = BodyDelivery::Stream;
        let outcome = handle
            .dial_request(
                &request,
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
        let mut body = Vec::new();
        while let Some(chunk) = handle
            .read_stream(owner, stream)
            .await
            .expect("stream chunk")
        {
            body.extend_from_slice(&chunk);
        }
        assert_eq!(body, b"{\"ok\":true}");
        let request_id = loop {
            if let NetworkEvent::BeforeRequestSent { request_id, .. } =
                events.try_recv().expect("network event")
            {
                break request_id;
            }
        };
        let (tab, recorded) = handle
            .broker()
            .response_body_with_tab(request_id)
            .expect("the streamed body is recorded");
        assert_eq!(recorded, b"{\"ok\":true}");
        assert_eq!(tab, handle.tab_id());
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
                    // https://www.rfc-editor.org/rfc/rfc9112.html#section-9.3.1 — an idle keep-alive connection closes after a moment, so the revalidation must survive a request that the close beats.
                    rt::sleep(std::time::Duration::from_millis(50)).await;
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
        requests: Arc<SyncMutex<Vec<String>>>,
        task: rt::JoinHandle<()>,
    }

    async fn serve(responses: Vec<Vec<u8>>) -> TestOrigin {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let address = listener.local_addr().expect("address");
        let requests = Arc::new(SyncMutex::new(Vec::new()));
        let log = Arc::clone(&requests);
        let task = rt::spawn(async move {
            for response in responses {
                let (mut socket, _) = listener.accept().await.expect("accept");
                let mut buffer = [0u8; 4096];
                let read = socket.read(&mut buffer).await.expect("read");
                log.lock()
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

    #[derive(Debug, PartialEq, Eq)]
    struct SeenRequest {
        method: String,
        url: String,
        headers: Vec<(String, String)>,
    }

    type ScriptedResponse = (u16, Vec<(String, String)>);

    #[derive(Default)]
    struct ScriptedTransport {
        script: SyncMutex<VecDeque<ScriptedResponse>>,
        seen: SyncMutex<Vec<SeenRequest>>,
        websocket_seen: SyncMutex<Vec<net::WireWebSocketRequest>>,
    }

    impl net::Transport for ScriptedTransport {
        fn exchange(
            &self,
            request: net::WireRequest,
            _budget: net::HopBudget,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<Output = Result<net::WireResponse, net::NetError>>
                    + Send
                    + '_,
            >,
        > {
            self.seen.lock().push(SeenRequest {
                method: request.method.as_str().to_owned(),
                url: request.url.to_string(),
                headers: request
                    .headers
                    .iter()
                    .map(|(name, value)| {
                        (name.to_owned(), String::from_utf8_lossy(value).into_owned())
                    })
                    .collect(),
            });
            let (status, headers) = self
                .script
                .lock()
                .pop_front()
                .expect("one scripted response per exchange");
            Box::pin(async move {
                let mut map = net::HeaderMap::new();
                for (name, value) in headers {
                    map.append(&name, value).expect("a static header value");
                }
                Ok(net::WireResponse {
                    status,
                    headers: map,
                    body: net::buffered_body(bytes::Bytes::from_static(b"body")),
                    http2: false,
                    address_space: net::AddressSpace::Public,
                })
            })
        }

        fn websocket(
            &self,
            request: net::WireWebSocketRequest,
            _budget: net::HopBudget,
        ) -> std::pin::Pin<
            Box<
                dyn std::future::Future<Output = Result<net::WireWebSocket, net::NetError>>
                    + Send
                    + '_,
            >,
        > {
            self.websocket_seen.lock().push(request);
            Box::pin(async { Err(net::NetError::RejectedRequest) })
        }
    }

    struct DnrHarness {
        context: NetworkContext,
        registry: Arc<crate::extension::ExtensionRegistry>,
        transport: Arc<ScriptedTransport>,
    }

    async fn dnr_harness() -> (DnrHarness, ::extensions::ExtensionId) {
        let transport = Arc::new(ScriptedTransport::default());
        let options = AgentOptions::default();
        let registry = Arc::new(
            crate::extension::ExtensionRegistry::open(
                Arc::new(crate::profile::store::MemoryProfileStorage),
                net::Agent::with_transport(options.clone(), transport.clone()),
            )
            .expect("extension registry"),
        );
        let (id, _) = registry
            .install(
                crate::extension::test_support::dnr_install_source(),
                GrantedPermissions::new(
                    [::extensions::Permission::DeclarativeNetRequest],
                    [::extensions::MatchPattern::parse("<all_urls>").expect("pattern")],
                ),
                InstallLifetime::Session,
            )
            .await
            .expect("install the DNR fixture");
        assert_eq!(id, crate::extension::test_support::dnr_id());
        let context = NetworkContext::new(
            options,
            transport.clone(),
            Arc::new(NetworkBroker::new()),
            crate::context::UserContextId::default_context(),
            Arc::new(crate::context::ContextEmulation::default()),
            Arc::clone(&registry),
            None,
        );
        (
            DnrHarness {
                context,
                registry,
                transport,
            },
            id,
        )
    }

    fn install_rules(
        harness: &DnrHarness,
        id: ::extensions::ExtensionId,
        rules: &[serde_json::Value],
    ) {
        let base = Url::parse("chrome-extension://abcdefghijklmnopqrstuvwxyzabcdef/")
            .expect("extension base");
        let rules = dnr::parse_rule_values(dnr::RulesetKind::Dynamic, &base, rules)
            .expect("valid dynamic rules");
        harness
            .registry
            .update_dynamic_rules(id, &[], rules)
            .expect("dynamic rules");
    }

    async fn dial_script(
        harness: &DnrHarness,
        url: &str,
        frame: renderer::FrameId,
    ) -> Result<DialOutcome, DialFailure> {
        let initiator = Url::parse("http://a.test/page").expect("page URL").origin();
        let mut request = dial(RequestPolicy::ClassicScript { crossorigin: None }, url);
        request.frame = Some(frame);
        harness
            .context
            .tab_handle()
            .with_tab(TabId::new(1))
            .dial_request(
                &request,
                &initiator,
                net::AddressSpace::Local,
                RendererAssignmentId::new(1),
                None,
            )
            .await
    }

    #[test]
    fn a_dial_kind_maps_to_its_declarative_rule_resource_type() {
        let script = RequestPolicy::ClassicScript { crossorigin: None };
        let module = RequestPolicy::ModuleScript {
            credentials: net::cors::CredentialsMode::SameOrigin,
        };
        let cases = [
            (
                RequestPolicy::Fetch(net::CorsRequest {
                    mode: net::CorsMode::Cors,
                    credentials: net::cors::CredentialsMode::SameOrigin,
                    redirect: net::cors::RedirectMode::Follow,
                }),
                None,
                dnr::ResourceType::XmlHttpRequest,
            ),
            (script, None, dnr::ResourceType::Script),
            (module, None, dnr::ResourceType::Script),
            (
                RequestPolicy::Ping(net::CorsRequest {
                    mode: net::CorsMode::NoCors,
                    credentials: net::cors::CredentialsMode::Include,
                    redirect: net::cors::RedirectMode::Follow,
                }),
                None,
                // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-ResourceType
                dnr::ResourceType::Ping,
            ),
            (
                RequestPolicy::Stylesheet { crossorigin: None },
                None,
                dnr::ResourceType::Stylesheet,
            ),
            (
                RequestPolicy::Image { crossorigin: None },
                None,
                dnr::ResourceType::Image,
            ),
            (RequestPolicy::Font, None, dnr::ResourceType::Font),
            (
                RequestPolicy::CspReportTo,
                None,
                dnr::ResourceType::CspReport,
            ),
            (
                RequestPolicy::FrameLoad,
                Some(renderer::FrameId::MAIN),
                dnr::ResourceType::MainFrame,
            ),
            (
                RequestPolicy::FrameLoad,
                Some(renderer::FrameId::new(2)),
                dnr::ResourceType::SubFrame,
            ),
        ];
        for (policy, frame, expected) in cases {
            assert_eq!(dnr_resource_type(policy, frame), expected, "{policy:?}");
        }
    }

    #[test]
    fn a_cross_origin_declarative_redirect_taints_the_request_origin() {
        let current = Url::parse("http://a.test/page").expect("url");
        let next = Url::parse("http://b.test/other").expect("url");
        let same_origin_initiator = Url::parse("http://a.test/page").expect("url");
        assert!(
            !dnr_redirect_taints(&current, &next, Some(&same_origin_initiator)),
            "a same-origin initiator keeps its origin through a cross-origin redirect"
        );
        let same_origin_next = Url::parse("http://a.test/other").expect("url");
        assert!(!dnr_redirect_taints(
            &current,
            &same_origin_next,
            Some(&same_origin_initiator)
        ));
        let cross_origin_initiator = Url::parse("http://c.test/page").expect("url");
        assert!(
            dnr_redirect_taints(&current, &next, Some(&cross_origin_initiator)),
            "a cross-origin initiator becomes opaque on a cross-origin redirect"
        );
    }

    #[tokio::test]
    async fn a_blocked_subresource_never_reaches_the_transport() {
        let (harness, id) = dnr_harness().await;
        install_rules(
            &harness,
            id,
            &[serde_json::json!({
                "id": 1,
                "priority": 1,
                "action": {"type": "block"},
                "condition": {"urlFilter": "||a.test/blocked.js"}
            })],
        );
        let blocked = dial_script(
            &harness,
            "http://a.test/blocked.js",
            renderer::FrameId::MAIN,
        )
        .await
        .expect_err("the rule blocks the script");
        assert_eq!(blocked, DialFailure::Cancelled);
        assert!(
            harness.transport.seen.lock().is_empty(),
            "a blocked request never reaches the transport"
        );

        harness.transport.script.lock().push_back((200, Vec::new()));
        let allowed = dial_script(
            &harness,
            "http://a.test/allowed.js",
            renderer::FrameId::MAIN,
        )
        .await
        .expect("an unmatched script still loads");
        assert_eq!(allowed.status, 200);
        assert_eq!(
            harness.transport.seen.lock().len(),
            1,
            "only the unblocked request opens a connection"
        );
    }

    #[tokio::test]
    async fn a_redirect_rule_retargets_the_request_before_it_is_sent() {
        let (harness, id) = dnr_harness().await;
        install_rules(
            &harness,
            id,
            &[serde_json::json!({
                "id": 1,
                "priority": 1,
                "action": {"type": "redirect", "redirect": {"url": "http://a.test/final.js"}},
                "condition": {"urlFilter": "||a.test/start.js"}
            })],
        );
        harness.transport.script.lock().push_back((200, Vec::new()));
        let outcome = dial_script(&harness, "http://a.test/start.js", renderer::FrameId::MAIN)
            .await
            .expect("the redirect target loads");
        assert_eq!(outcome.final_url.as_str(), "http://a.test/final.js");
        let seen = harness.transport.seen.lock();
        assert_eq!(seen.len(), 1, "the redirect is internal");
        assert_eq!(seen[0].url, "http://a.test/final.js");
    }

    #[tokio::test]
    async fn a_redirect_rule_under_manual_redirect_mode_reports_an_opaque_redirect() {
        let (harness, id) = dnr_harness().await;
        install_rules(
            &harness,
            id,
            &[serde_json::json!({
                "id": 1,
                "priority": 1,
                "action": {"type": "redirect", "redirect": {"url": "http://b.test/away.json"}},
                "condition": {"urlFilter": "||a.test/start.json"}
            })],
        );
        let initiator = Url::parse("http://a.test/page").expect("page URL").origin();
        let mut request = dial(
            RequestPolicy::Fetch(net::CorsRequest {
                mode: net::CorsMode::Cors,
                credentials: net::cors::CredentialsMode::SameOrigin,
                redirect: net::cors::RedirectMode::Manual,
            }),
            "http://a.test/start.json",
        );
        request.frame = Some(renderer::FrameId::MAIN);
        let outcome = harness
            .context
            .tab_handle()
            .with_tab(TabId::new(1))
            .dial_request(
                &request,
                &initiator,
                net::AddressSpace::Local,
                RendererAssignmentId::new(1),
                None,
            )
            .await
            .expect("a manual redirect is a response, not a failure");
        assert_eq!(
            outcome.response_type,
            net::cors::ResponseType::OpaqueRedirect
        );
        assert_eq!(outcome.status, 0);
        assert_eq!(outcome.headers, Vec::new());
        assert!(matches!(
            outcome.body,
            net::ResponseBody::Bytes(ref bytes) if bytes.is_empty()
        ));
        assert_eq!(outcome.final_url.as_str(), "http://b.test/away.json");
        assert!(
            harness.transport.seen.lock().is_empty(),
            "the synthetic opaque redirect never opens a connection"
        );
    }

    #[tokio::test]
    async fn a_websocket_block_rule_never_opens_the_handshake() {
        let (harness, id) = dnr_harness().await;
        install_rules(
            &harness,
            id,
            &[serde_json::json!({
                "id": 1,
                "priority": 1,
                "action": {"type": "block"},
                "condition": {"urlFilter": "||a.test/socket", "resourceTypes": ["websocket"]}
            })],
        );
        let failure = harness
            .context
            .tab_handle()
            .with_tab(TabId::new(1))
            .websocket(
                websocket_request("ws://a.test/socket"),
                Some(renderer::FrameId::MAIN),
            )
            .await
            .err()
            .expect("the rule blocks the handshake");
        assert_eq!(failure, DialFailure::Cancelled);
        assert!(
            harness.transport.websocket_seen.lock().is_empty(),
            "a blocked handshake never reaches the transport"
        );
    }

    #[tokio::test]
    async fn websocket_header_rules_reach_the_wire() {
        let (harness, id) = dnr_harness().await;
        install_rules(
            &harness,
            id,
            &[serde_json::json!({
                "id": 1,
                "priority": 1,
                "action": {
                    "type": "modifyHeaders",
                    "requestHeaders": [{"header": "x-dnr-socket", "operation": "set", "value": "yes"}]
                },
                "condition": {"urlFilter": "||a.test/socket", "resourceTypes": ["websocket"]}
            })],
        );
        harness
            .context
            .tab_handle()
            .with_tab(TabId::new(1))
            .websocket(
                websocket_request("ws://a.test/socket"),
                Some(renderer::FrameId::MAIN),
            )
            .await
            .err()
            .expect("the scripted transport refuses the handshake");
        let seen = harness.transport.websocket_seen.lock();
        assert_eq!(seen.len(), 1);
        assert_eq!(
            seen[0].header_modifications,
            vec![net::HeaderModification {
                name: "x-dnr-socket".to_owned(),
                operation: net::HeaderModificationOperation::Set,
                value: Some("yes".to_owned()),
            }]
        );
    }

    fn websocket_request(url: &str) -> net::WebSocketRequest {
        net::WebSocketRequest {
            url: Url::parse(url).expect("socket URL"),
            origin: Url::parse("http://a.test/page").expect("page URL").origin(),
            protocols: Vec::new(),
            initiator_space: net::AddressSpace::Local,
            destination: net::Destination::Subresource,
            partition_key: None,
            owner: None,
            header_modifications: Vec::new(),
            cookie_header: None,
            deadline: None,
            max_message_bytes: 1 << 20,
        }
    }

    #[tokio::test]
    async fn header_rules_apply_to_the_outgoing_request_and_the_response() {
        let (harness, id) = dnr_harness().await;
        install_rules(
            &harness,
            id,
            &[
                serde_json::json!({
                    "id": 1,
                    "priority": 1,
                    "action": {
                        "type": "modifyHeaders",
                        "requestHeaders": [{"header": "x-dnr-request", "operation": "set", "value": "yes"}]
                    },
                    "condition": {"urlFilter": "||a.test/header.js"}
                }),
                serde_json::json!({
                    "id": 2,
                    "priority": 1,
                    "action": {
                        "type": "modifyHeaders",
                        "responseHeaders": [{"header": "x-dnr-response", "operation": "set", "value": "yes"}]
                    },
                    "condition": {"urlFilter": "||a.test/header.js"}
                }),
            ],
        );
        harness.transport.script.lock().push_back((
            200,
            vec![("x-dnr-response".to_owned(), "original".to_owned())],
        ));
        let outcome = dial_script(&harness, "http://a.test/header.js", renderer::FrameId::MAIN)
            .await
            .expect("the script loads");
        let seen = harness.transport.seen.lock();
        assert!(
            seen[0]
                .headers
                .iter()
                .any(|(name, value)| name == "x-dnr-request" && value == "yes"),
            "the request header reaches the wire: {:?}",
            seen[0].headers
        );
        assert_eq!(
            outcome
                .headers
                .iter()
                .find(|(name, _)| name == "x-dnr-response")
                .map(|(_, value)| value.as_str()),
            Some("yes"),
            "the response header reaches the renderer"
        );
    }

    #[tokio::test]
    async fn allow_all_requests_extends_from_a_frame_to_its_children() {
        let (harness, id) = dnr_harness().await;
        install_rules(
            &harness,
            id,
            &[
                serde_json::json!({
                    "id": 1,
                    "priority": 10,
                    "action": {"type": "allowAllRequests"},
                    "condition": {"urlFilter": "||a.test/page", "resourceTypes": ["main_frame"]}
                }),
                serde_json::json!({
                    "id": 2,
                    "priority": 1,
                    "action": {"type": "block"},
                    "condition": {"urlFilter": "||a.test/blocked.js"}
                }),
            ],
        );
        let handle = harness.context.tab_handle().with_tab(TabId::new(1));
        let initiator = Url::parse("http://a.test/page").expect("page URL").origin();
        let page = Url::parse("http://a.test/page").expect("page URL");
        let initiator_url = origin_url(&initiator);
        let page_request = handle.dnr_request(
            page.clone(),
            &Method::GET,
            dnr::ResourceType::MainFrame,
            initiator_url.as_ref(),
            Some(&page),
            Some(renderer::FrameId::MAIN),
        );
        handle.dnr_record_document(
            renderer::FrameId::MAIN,
            None,
            dnr::DocumentKind::Committed,
            &page_request,
            &[],
        );

        harness.transport.script.lock().push_back((200, Vec::new()));
        dial_script(
            &harness,
            "http://a.test/blocked.js",
            renderer::FrameId::MAIN,
        )
        .await
        .expect("the main frame is allowlisted");

        let child = renderer::FrameId::new(2);
        let child_url = Url::parse("http://a.test/frame").expect("frame URL");
        let child_request = handle.dnr_request(
            child_url.clone(),
            &Method::GET,
            dnr::ResourceType::SubFrame,
            initiator_url.as_ref(),
            Some(&page),
            Some(child),
        );
        handle.dnr_record_document(
            child,
            Some(renderer::FrameId::MAIN),
            dnr::DocumentKind::Committed,
            &child_request,
            &[],
        );
        harness.transport.script.lock().push_back((200, Vec::new()));
        dial_script(&harness, "http://a.test/blocked.js", child)
            .await
            .expect("the child frame inherits the allowlist");
        assert_eq!(
            harness.transport.seen.lock().len(),
            2,
            "both the frame and its child reach the transport"
        );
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
        let outcome = rt::timeout(
            Duration::from_secs(5),
            Box::pin(handle.navigate(&url, None, &renderer::NavigationPayload::get())),
        )
        .await
        .expect("the retry finishes")
        .expect("navigation");
        assert_eq!(outcome.status, 200);
        resolver.await.expect("resolver");
        start.task.await.expect("start server");
        target.task.await.expect("target server");

        let start_requests = start.requests.lock().join("\n").to_ascii_lowercase();
        assert!(
            !start_requests.contains("authorization"),
            "the redirecting origin never sees the challenge credentials"
        );
        let target_requests = target.requests.lock();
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
