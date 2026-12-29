use rt::SyncMutex;
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

use bytes::Bytes;
use dial::body::{BodyEvent, BodyMode, BodyReader};
use dial::{BodyStream, DialDelivery, DialHead, Dialer, StreamInput};
use net::{Agent, AgentOptions, Method, Request, Transport};
use renderer::{
    BodyPart, DialFailure, DialKind, DialOutcome, DialRequest, ResponseBody, StreamId, UploadId,
    UploadPart,
};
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

struct TabBodySink<'a> {
    handle: &'a TabNetworkHandle,
    owner: RendererAssignmentId,
    request_id: Option<NetworkRequestId>,
}

struct StreamStart<'a> {
    request: &'a DialRequest,
    owner: RendererAssignmentId,
    response: net::Response,
    request_id: Option<NetworkRequestId>,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#create-navigation-params-by-fetching — a navigation response is settled from its head, so its body stays unread until then.
struct HeldBody {
    id: StreamId,
    response: net::Response,
    completion: Option<ResponseMeta>,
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

impl BodyStream for HeldBodySink<'_> {
    fn start(&self, input: StreamInput<'_>) -> DialOutcome {
        let StreamInput { request, response } = input;
        let mut outcome = DialHead::for_policy(request.policy, &response)
            .into_outcome(ResponseBody::Bytes(Vec::new()));
        let id = self.handle.mint_stream();
        *self.slot.body.lock() = Some(HeldBody {
            id,
            response: *response,
            completion: None,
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
            completion,
            ..
        }) = held
        else {
            return Ok(outcome);
        };
        let recorded = request_meta
            .as_ref()
            .map(|meta| (meta.request_id, meta.tab));
        let completion = BodyCompletion {
            pending: AbortedDial {
                broker: Arc::clone(&broker),
                meta: request_meta,
            },
            response: completion,
            url: outcome.final_url.clone(),
        };
        match dial::read_body(response, None).await {
            Ok(body) => {
                let length = match &body {
                    ResponseBody::Bytes(bytes) => {
                        if let Some((request_id, tab)) = recorded {
                            broker.record_body(request_id, tab, bytes);
                        }
                        bytes.len()
                    }
                    ResponseBody::Undecodable | ResponseBody::Streamed(_) => 0,
                };
                completion.finish(length);
                outcome.body = body;
                Ok(outcome)
            }
            Err(failure) => {
                completion.fail(failure);
                Err(failure)
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#navigate-html — the document parses its body as the bytes arrive, so the held body becomes a stream the renderer reads.
    pub(crate) fn into_stream(
        self,
        network: &TabNetworkHandle,
        owner: RendererAssignmentId,
        kind: DialKind,
    ) -> DialOutcome {
        let Self {
            outcome,
            held,
            request_meta,
            broker,
        } = self;
        if let Some(HeldBody {
            id,
            response,
            completion,
        }) = held
        {
            network.open_stream(StreamSource {
                id,
                owner,
                response,
                integrity: None,
                kind,
                url: crate::actor::log_url(&outcome.final_url),
                record: request_meta
                    .as_ref()
                    .map(|meta| (meta.request_id, meta.tab)),
                completion: Some(BodyCompletion {
                    pending: AbortedDial {
                        broker,
                        meta: request_meta,
                    },
                    response: completion,
                    url: outcome.final_url.clone(),
                }),
            });
        }
        outcome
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

impl BodyStream for TabBodySink<'_> {
    fn start(&self, input: StreamInput<'_>) -> DialOutcome {
        self.handle.start_stream(StreamStart {
            request: input.request,
            owner: self.owner,
            response: *input.response,
            request_id: self.request_id,
        })
    }
}

enum StreamMessage {
    Chunk(Vec<u8>),
    End,
    Error(DialFailure),
}

const STREAM_CHUNK_DEPTH: usize = 16;
const STREAM_PART_BYTES: usize = 64 * 1024;

struct StreamEntry {
    owner: RendererAssignmentId,
    reader: Arc<tokio::sync::Mutex<StreamReader>>,
    task: rt::JoinHandle<()>,
}

struct StreamReader {
    messages: tokio::sync::mpsc::Receiver<StreamMessage>,
    failure: Option<DialFailure>,
}

impl StreamReader {
    // https://fetch.spec.whatwg.org/#concept-body-stream — one read takes every chunk that already arrived, so a body that is complete ends in the same task as its bytes.
    async fn next(&mut self) -> Result<BodyPart, DialFailure> {
        if let Some(failure) = self.failure.take() {
            return Err(failure);
        }
        let mut part = BodyPart {
            bytes: Vec::new(),
            ended: false,
        };
        match self.messages.recv().await {
            Some(StreamMessage::Chunk(bytes)) => part.bytes = bytes,
            Some(StreamMessage::End) | None => part.ended = true,
            Some(StreamMessage::Error(failure)) => return Err(failure),
        }
        while !part.ended
            && part.bytes.len() < STREAM_PART_BYTES
            && let Ok(message) = self.messages.try_recv()
        {
            match message {
                StreamMessage::Chunk(bytes) => part.bytes.extend_from_slice(&bytes),
                StreamMessage::End => part.ended = true,
                StreamMessage::Error(failure) => {
                    self.failure = Some(failure);
                    break;
                }
            }
        }
        Ok(part)
    }
}

type StreamMap = Arc<SyncMutex<HashMap<StreamId, StreamEntry>>>;

// https://fetch.spec.whatwg.org/#concept-request-transmit-body
struct UploadEntry {
    chunks: Arc<tokio::sync::Mutex<tokio::sync::mpsc::Sender<net::RequestChunk>>>,
    stream: net::RequestStream,
}

type UploadMap = Arc<SyncMutex<HashMap<(RendererAssignmentId, UploadId), UploadEntry>>>;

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
    pub final_method: net::Method,
    pub headers: Vec<(String, String)>,
    pub request_meta: Option<RequestMeta>,
    pub dnr: Option<Box<DnrDocument>>,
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
    streams: StreamMap,
    uploads: UploadMap,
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
        Self {
            agent: Agent::with_transport(options, transport),
            streams: Arc::new(SyncMutex::new(HashMap::new())),
            uploads: Arc::new(SyncMutex::new(HashMap::new())),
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
            dialer: Dialer::new(self.agent.clone()),
            keepalive: Arc::new(AtomicUsize::new(0)),
            streams: Arc::clone(&self.streams),
            uploads: Arc::clone(&self.uploads),
            next_stream: Arc::clone(&self.next_stream),
            broker: Arc::clone(&self.broker),
            user_context: self.user_context.clone(),
            tab_id: None,
            overrides: Arc::new(SyncMutex::new(net::RequestOverrides::default())),
            subresources_bypass_cache: Arc::default(),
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
        self.agent.cache().clear();
    }

    pub(crate) fn set_cache_disabled(&self, disabled: bool) {
        self.agent.cache().set_disabled(disabled);
    }
}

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
    keepalive: Arc<AtomicUsize>,
    streams: StreamMap,
    uploads: UploadMap,
    next_stream: Arc<AtomicU64>,
    broker: Arc<NetworkBroker>,
    user_context: crate::context::UserContextId,
    tab_id: Option<TabId>,
    overrides: Arc<SyncMutex<net::RequestOverrides>>,
    subresources_bypass_cache: Arc<AtomicBool>,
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

    pub(crate) fn set_subresources_bypass_cache(&self, bypass: bool) {
        self.subresources_bypass_cache
            .store(bypass, Ordering::Relaxed);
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

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/api/web_request/extension_web_request_event_router.cc;l=1240 — a rule with a response header condition acts once the headers arrive
    fn dnr_after_response(
        &self,
        preflight: &mut DnrPreflight,
        headers: &mut Vec<(String, String)>,
    ) -> DnrResponse {
        let evaluation = self.dnr_evaluate_response(
            &preflight.engine,
            &preflight.request,
            &mut preflight.state,
            headers,
        );
        if matches!(
            evaluation.action,
            Some(dnr::ActionMatch {
                action: dnr::ActionKind::Block,
                ..
            })
        ) {
            return DnrResponse::Block;
        }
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
        DnrResponse::Deliver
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
        fetch: NavigationFetch,
        reply: UnboundedSender<(u64, Result<NavOutcome, DialFailure>)>,
        mut cancel: tokio::sync::watch::Receiver<bool>,
    ) -> rt::JoinHandle<()> {
        let network = self.clone();
        rt::spawn(async move {
            let result = tokio::select! {
                biased;
                _ = cancel.changed() => Err(DialFailure::Cancelled),
                result = network.navigate(
                    &fetch.url,
                    fetch.initiator.as_ref(),
                    &fetch.payload,
                    fetch.cache,
                ) => result,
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
        cache: net::RequestCache,
        deadline: Instant,
    ) -> Option<RequestMeta> {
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
            body: (!navigation.body.is_empty()).then(|| Bytes::copy_from_slice(&navigation.body)),
        })?;
        let probe = self.build_nav_request(
            PreparedNavRequest {
                url: url.clone(),
                method: navigation.method.clone(),
                headers: None,
                header_modifications: Vec::new(),
                body: (!navigation.body.is_empty()).then(|| navigation.body.clone()),
                content_type: navigation.content_type.clone(),
                cache,
                credentials: None,
                cookie_header: None,
            },
            source,
            deadline,
        );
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
        cache: net::RequestCache,
    ) -> Result<NavOutcome, DialFailure> {
        let started = Instant::now();
        let redacted = crate::actor::log_url(url);
        logging::trace!(target: "browser::net", "nav start {redacted}");
        let deadline = self.dialer.agent().clock().monotonic() + dial::PAGE_FETCH_TIMEOUT;
        let tab = self.tab_id();
        let mut request_meta = self.begin_navigation(url, source, navigation, cache, deadline);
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
        // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#property-Redirect-extensionPath
        if preflight.url.scheme() == crate::extension::EXTENSION_SCHEME {
            return self.extension_navigation(&preflight.url, source, request_meta);
        }
        if let Some(meta) = request_meta.as_mut() {
            meta.url = preflight.url.clone();
        }
        let prepared = PreparedNavRequest {
            url: preflight.url,
            method: navigation.method.clone(),
            headers: None,
            header_modifications: preflight.header_modifications,
            body: (!navigation.body.is_empty()).then(|| navigation.body.clone()),
            content_type: navigation.content_type.clone(),
            cache,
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
                self.build_nav_request(attempt.prepared.clone(), attempt.source, attempt.deadline);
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
                        url,
                        method,
                    } = *retry;
                    attempt
                        .prepared
                        .retry_with_credentials(url, method, credentials);
                    attempt.request_meta = request_meta;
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
                let probe = self.build_nav_request(prepared.clone(), source, deadline);
                NavIntercept::Synthetic(Box::new(self.synthetic_nav_outcome(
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
    ) -> Request {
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
        request.client = source.map(|source| source.client.clone());
        request.method = prepared.method;
        request.cache = prepared.cache;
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
            request.body = Some(body.into());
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
        request.header_modifications = prepared.header_modifications;
        request
    }

    fn dnr_document(
        &self,
        preflight: &DnrPreflight,
        nav: &NavResponse,
        method: &Method,
    ) -> DnrDocument {
        DnrDocument {
            request: self.dnr_request(
                nav.final_url.clone(),
                method,
                dnr::ResourceType::MainFrame,
                preflight.request.initiator_url(),
                None,
                Some(renderer::FrameId::MAIN),
            ),
            headers: nav.headers.clone(),
        }
    }

    async fn finish_nav_response(
        &self,
        response: net::Response,
        request: &net::Request,
        request_meta: Option<RequestMeta>,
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
                            url: resp_meta.url,
                            method: final_method,
                        }))
                    }
                    NavAuth::Done(outcome) => NavStep::Done(outcome),
                });
            }
        }
        if self.dnr_after_response(dnr, &mut nav.headers) == DnrResponse::Block {
            if let Some(meta) = request_meta.as_ref() {
                self.broker
                    .fetch_error(meta, &nav.final_url, "net::ERR_BLOCKED_BY_CLIENT");
            }
            return Err(DialFailure::Cancelled);
        }
        nav.apply(None, None, None);
        let document = self.dnr_document(dnr, &nav, &final_method);
        let body = response.into_body().await;
        Ok(NavStep::Done(Box::new(NavOutcome {
            final_method,
            head: nav.head,
            body: NavBody::Stream(body),
            status: nav.status,
            status_text: nav.status_text,
            final_url: nav.final_url,
            headers: nav.headers,
            request_meta,
            dnr: Some(Box::new(document)),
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
            final_method: net::Method::GET,
            head,
            body: NavBody::Bytes(served.body),
            status: 200,
            status_text: "OK".to_owned(),
            final_url: url.clone(),
            headers: served.headers,
            request_meta,
            dnr: Some(Box::new(dnr)),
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
        let method = request.method.clone();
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
            final_method: method,
            head,
            body: NavBody::Bytes(resp.body),
            status: resp.status,
            status_text: resp.reason_phrase,
            final_url: resp.url,
            headers: resp.headers,
            request_meta: Some(meta),
            dnr: Some(Box::new(dnr)),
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
            body: request
                .has_body()
                .then(|| Bytes::copy_from_slice(&request.body)),
        });
        if let Some(ref meta) = request_meta {
            // https://w3c.github.io/webdriver-bidi/#clone-network-request-body
            self.broker.record_request_body(meta);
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
            final_method: outcome.final_method,
            head,
            body,
            status: outcome.status,
            status_text: outcome.status_text,
            final_url: outcome.final_url,
            headers: outcome.headers,
            request_meta,
            dnr: Some(Box::new(dnr)),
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
            // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#property-Redirect-extensionPath
            if current.url.scheme() == crate::extension::EXTENSION_SCHEME {
                return self.extension_dial(&current, initiator, request_meta.as_ref());
            }
            if let Some(meta) = request_meta.as_mut() {
                meta.url = current.url.clone();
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
            let mut effective = modified_request.map_or(*current, |next| *next);
            // https://source.chromium.org/chromium/chromium/src/+/main:third_party/blink/renderer/core/loader/frame_fetch_context.cc — `ResourceRequestCachePolicy`: a reload that bypasses the cache does so for every request until load
            if effective.cache == net::RequestCache::Default
                && self.subresources_bypass_cache.load(Ordering::Relaxed)
            {
                effective.cache = net::RequestCache::Reload;
            }
            if let Some(meta) = request_meta.as_mut() {
                meta.body = effective
                    .has_body()
                    .then(|| Bytes::copy_from_slice(&effective.body));
                self.broker.record_request_body(meta);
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
            upload: None,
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
            let mut options = self.dial_options(current, initiator, credentials.as_ref());
            options.upload = current
                .upload
                .and_then(|upload| self.upload_stream(owner, upload));
            let delivery = match (&held, current.delivery) {
                (Some(held), _) => DialDelivery::Streamed(held),
                (None, renderer::BodyDelivery::Stream) => DialDelivery::Streamed(&sink),
                (None, renderer::BodyDelivery::Buffer) => DialDelivery::Buffered,
            };
            let result = self
                .dialer
                .dial(current, initiator, options, delivery)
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
                            },
                        )
                        .await
                    {
                        Ok(DialStep::Done {
                            outcome,
                            completion,
                        }) => self.deliver_dial_response(
                            &mut dnr,
                            owner,
                            *outcome,
                            request_meta.as_ref().zip(completion.as_deref()),
                            bodies,
                        ),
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

    fn deliver_dial_response(
        &self,
        dnr: &mut DnrPreflight,
        owner: RendererAssignmentId,
        mut outcome: DialOutcome,
        completion: Option<(&RequestMeta, &ResponseMeta)>,
        bodies: ResponseBodies<'_>,
    ) -> Result<DialOutcome, DialFailure> {
        match self.dnr_after_response(dnr, &mut outcome.headers) {
            DnrResponse::Block => {
                if let ResponseBody::Streamed(stream) = outcome.body {
                    self.cancel_stream(owner, stream);
                }
                if let Some((meta, _)) = completion {
                    self.broker
                        .fetch_error(meta, &outcome.final_url, "net::ERR_BLOCKED_BY_CLIENT");
                }
                Err(DialFailure::Cancelled)
            }
            DnrResponse::Deliver => {
                if let Some((meta, response)) = completion {
                    self.record_dial_completed(meta, &outcome, response, bodies);
                }
                outcome.content_type = net::combined_header_in(&outcome.headers, "content-type");
                Ok(outcome)
            }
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
            return Ok(DialStep::delivered(outcome));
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
                Ok(DialStep::delivered(self.synthetic_dial_outcome(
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
                )))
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
            AuthOutcome::Deliver => Ok(DialStep::Done {
                outcome: Box::new(outcome),
                completion: Some(Box::new(resp)),
            }),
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
                Ok(DialStep::delivered(self.synthetic_dial_outcome(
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
                )))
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
            owner,
            response,
            request_id,
        } = start;
        let head = DialHead::for_policy(request.policy, &response);
        let opaque = head.null_body();
        let mut outcome = head.into_outcome(ResponseBody::Bytes(Vec::new()));
        // https://fetch.spec.whatwg.org/#concept-filtered-response-opaque
        if opaque {
            return outcome;
        }
        let id = self.mint_stream();
        self.open_stream(StreamSource {
            id,
            owner,
            response,
            integrity: request.integrity.clone(),
            kind: request.policy.kind(),
            url: crate::actor::log_url(&request.url),
            record: request_id.map(|request_id| (request_id, self.tab_id)),
            completion: None,
        });
        outcome.body = ResponseBody::Streamed(id);
        outcome
    }

    fn open_stream(&self, source: StreamSource) {
        let StreamSource {
            id,
            owner,
            response,
            integrity,
            kind,
            url,
            record,
            completion,
        } = source;
        let (tx, rx) = tokio::sync::mpsc::channel(STREAM_CHUNK_DEPTH);
        let task = spawn_stream_body(StreamJob {
            response,
            integrity,
            kind,
            url,
            tx,
            broker: Arc::clone(&self.broker),
            record: record.filter(|_| self.broker.is_active()),
            completion,
        });
        self.streams.lock().insert(
            id,
            StreamEntry {
                owner,
                reader: Arc::new(tokio::sync::Mutex::new(StreamReader {
                    messages: rx,
                    failure: None,
                })),
                task,
            },
        );
    }

    fn mint_stream(&self) -> StreamId {
        StreamId::mint(self.next_stream.fetch_add(1, Ordering::Relaxed))
    }

    pub(crate) async fn read_stream(
        &self,
        owner: RendererAssignmentId,
        id: StreamId,
    ) -> Result<BodyPart, DialFailure> {
        let reader = self
            .streams
            .lock()
            .get(&id)
            .filter(|entry| entry.owner == owner)
            .map(|entry| Arc::clone(&entry.reader));
        let Some(reader) = reader else {
            return Ok(BodyPart {
                bytes: Vec::new(),
                ended: true,
            });
        };
        // https://fetch.spec.whatwg.org/#concept-http-network-fetch — a body has one reader, so a second read while one waits is a misuse that fails instead of piling up.
        let Ok(mut reader) = reader.try_lock() else {
            return Err(DialFailure::Connect);
        };
        let read = reader.next().await;
        if !matches!(&read, Ok(part) if !part.ended) {
            self.remove_stream(id);
        }
        read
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

    pub(crate) fn open_upload(&self, owner: RendererAssignmentId, id: UploadId) {
        let (chunks, stream) = net::request_stream();
        self.uploads.lock().insert(
            (owner, id),
            UploadEntry {
                chunks: Arc::new(tokio::sync::Mutex::new(chunks)),
                stream,
            },
        );
    }

    fn upload_stream(
        &self,
        owner: RendererAssignmentId,
        id: UploadId,
    ) -> Option<net::RequestStream> {
        self.uploads
            .lock()
            .get(&(owner, id))
            .map(|entry| entry.stream.clone())
    }

    // https://fetch.spec.whatwg.org/#concept-request-transmit-body — a server may answer before it has read the whole body, so only a failed fetch, or an answer that came without the network, ends the upload.
    pub(crate) fn settle_upload(&self, owner: RendererAssignmentId, id: UploadId, failed: bool) {
        let mut uploads = self.uploads.lock();
        if failed
            || uploads
                .get(&(owner, id))
                .is_some_and(|entry| entry.stream.is_unread())
        {
            uploads.remove(&(owner, id));
        }
    }

    // https://fetch.spec.whatwg.org/#concept-request-transmit-body
    pub(crate) async fn send_upload(
        &self,
        owner: RendererAssignmentId,
        id: UploadId,
        part: UploadPart,
    ) -> bool {
        let chunks = self
            .uploads
            .lock()
            .get(&(owner, id))
            .map(|entry| Arc::clone(&entry.chunks));
        let Some(chunks) = chunks else {
            return false;
        };
        // https://fetch.spec.whatwg.org/#concept-request-transmit-body — the page sends a chunk after the network took the last one, so a second one in flight is a misuse that fails instead of piling up.
        let Ok(chunks) = chunks.try_lock() else {
            return false;
        };
        let accepted = match part {
            UploadPart::Chunk(bytes) => chunks.send(Ok(bytes.into())).await.is_ok(),
            UploadPart::Abort => {
                let _sent = chunks.send(Err(net::RequestAborted)).await;
                false
            }
            UploadPart::End => false,
        };
        if !accepted {
            self.uploads.lock().remove(&(owner, id));
        }
        accepted
    }

    pub(crate) fn release_streams(&self, owner: RendererAssignmentId) {
        self.uploads.lock().retain(|(entry, _), _| *entry != owner);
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
}

struct StreamSource {
    id: StreamId,
    owner: RendererAssignmentId,
    response: net::Response,
    integrity: Option<String>,
    kind: DialKind,
    url: String,
    record: Option<(NetworkRequestId, Option<TabId>)>,
    completion: Option<BodyCompletion>,
}

struct StreamJob {
    response: net::Response,
    integrity: Option<String>,
    kind: DialKind,
    url: String,
    tx: tokio::sync::mpsc::Sender<StreamMessage>,
    broker: Arc<NetworkBroker>,
    record: Option<(NetworkRequestId, Option<TabId>)>,
    completion: Option<BodyCompletion>,
}

fn spawn_stream_body(job: StreamJob) -> rt::JoinHandle<()> {
    let StreamJob {
        response,
        integrity,
        kind,
        url,
        tx,
        broker,
        record,
        completion,
    } = job;
    rt::spawn(async move {
        let mode = if integrity.is_some() {
            BodyMode::Buffer { integrity }
        } else {
            BodyMode::Stream
        };
        let mut recorded = record.map(|_| Vec::new());
        let mut length: usize = 0;
        let mut reader = BodyReader::new(response, mode).await;
        loop {
            match reader.next().await {
                BodyEvent::Chunk(chunk) => {
                    length = length.saturating_add(chunk.len());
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
                BodyEvent::Done(_) => {
                    if let (Some(bytes), Some((request_id, tab))) = (recorded, record) {
                        broker.record_body(request_id, tab, &bytes);
                    }
                    if let Some(completion) = completion {
                        completion.finish(length);
                    }
                    let _ = tx.send(StreamMessage::End).await;
                    logging::trace!(target: "browser::net", "stream done {kind:?} {url}");
                    return;
                }
                BodyEvent::DecodeError => {
                    if let Some(completion) = completion {
                        completion.finish(0);
                    }
                    let _ = tx.send(StreamMessage::Error(DialFailure::Connect)).await;
                    logging::trace!(target: "browser::net", "stream decode error {kind:?} {url}");
                    return;
                }
                BodyEvent::Failed(failure) => {
                    if let Some(completion) = completion {
                        completion.fail(failure);
                    }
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
    cache: net::RequestCache,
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
    // https://w3c.github.io/webdriver-bidi/#type-network-ResponseData
    from_cache: bool,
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
            from_cache: response.from_cache(),
        }
    }

    fn meta(&self) -> ResponseMeta {
        ResponseMeta {
            url: self.final_url.clone(),
            status: self.status,
            status_text: self.status_text.clone(),
            headers: self.headers.clone(),
            mime_type: mime_from_headers(&self.headers),
            from_cache: self.from_cache,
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DnrResponse {
    Deliver,
    Block,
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

pub(crate) struct NavigationFetch {
    pub(crate) url: Url,
    pub(crate) initiator: Option<NavigationInitiator>,
    pub(crate) payload: renderer::NavigationPayload,
    pub(crate) cache: net::RequestCache,
}

struct NavAttempt<'a> {
    prepared: PreparedNavRequest,
    source: Option<&'a NavigationInitiator>,
    deadline: Instant,
    request_meta: Option<RequestMeta>,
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

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#rule-evaluation — run the operations against a sentinel per touched header so `set`, `append` and `remove` keep their cross-extension precedence, then hand the net layer a plan it applies to the wire headers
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
    names
        .into_iter()
        .filter_map(|name| {
            let operation = match list.values(name).next() {
                None => net::HeaderModificationOperation::Remove,
                Some(value) => match value.strip_prefix(SENTINEL) {
                    None => net::HeaderModificationOperation::Set {
                        value: value.to_owned(),
                    },
                    Some(appended) => {
                        let separator = dnr::request_append_separator(name)?;
                        net::HeaderModificationOperation::Append {
                            separator: separator.to_owned(),
                            value: appended.strip_prefix(separator)?.to_owned(),
                        }
                    }
                },
            };
            Some(net::HeaderModification {
                name: name.to_owned(),
                operation,
            })
        })
        .collect()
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
        DialKind::Object => dnr::ResourceType::Object,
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
    Done {
        outcome: Box<DialOutcome>,
        completion: Option<Box<ResponseMeta>>,
    },
    RetryWithCredentials(Box<DialRetry>),
}

impl DialStep {
    fn delivered(outcome: DialOutcome) -> Self {
        Self::Done {
            outcome: Box::new(outcome),
            completion: None,
        }
    }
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

// https://w3c.github.io/webdriver-bidi/#event-network-responseCompleted — a held body reports how it ended; one dropped before its end reports an abort.
struct BodyCompletion {
    pending: AbortedDial,
    response: Option<ResponseMeta>,
    url: Url,
}

impl BodyCompletion {
    fn finish(mut self, length: usize) {
        if let Some((meta, response)) = self.pending.meta.take().zip(self.response.as_ref()) {
            self.pending
                .broker
                .response_completed(&meta, response, length);
        }
    }

    fn fail(mut self, failure: DialFailure) {
        if let Some(meta) = self.pending.meta.take() {
            self.pending
                .broker
                .fetch_error(&meta, &self.url, &format!("{failure:?}"));
        }
    }
}

#[derive(Clone, Copy)]
struct InterceptedDial<'a> {
    request: &'a DialRequest,
    initiator: dial::Initiator<'a>,
    // https://w3c.github.io/webdriver-bidi/#type-network-ResponseData
    from_cache: bool,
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
        DialKind::Image | DialKind::Object => ResourceType::Image,
        DialKind::Font => ResourceType::Font,
        DialKind::JsFetch => ResourceType::Fetch,
        DialKind::Ping => ResourceType::Ping,
        DialKind::CspReport => ResourceType::Other,
    }
}
