use rt::SyncMutex;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::ops::Bound;
use std::sync::Arc;
use std::time::{Duration, Instant};

use renderer::{
    BodyReadCompletion, BrowsingContextHost, DialCancellation, DialCompletion, DialRequest, Engine,
    EngineGroup, ExecutionTarget, ExtensionApiCall, ExtensionApiEvent, ExtensionApiReply,
    ExtensionContext, ExtensionHost, FrameId, MAX_RESPONSE_BODY_BYTES, MessagingHost, NetworkHost,
    ScriptCacheHost, ScriptKey, ScriptLookup, ServiceWorkerHost, ServiceWorkerOutcome, Stop,
    StorageChange, StorageError, StorageHost, StorageKind, TURN_SCRIPT_BUDGET, TabError,
};
use service_workers::{JobError, RegistrationSnapshot, UpdateViaCache, WorkerType};
use tokio::sync::Notify;
use url::Url;

use crate::exchange::{Frame, RequestId};
use crate::extension::ExtensionApiReplyExt;
use crate::wire::MAX_BODY_CHUNK_BYTES;
use crate::wire::service::{
    self, browsing, messaging, network, script_cache, storage, websocket, worker,
};
use crate::wire::{
    AssignmentReleased, BrowserCall, Command, FromRenderer, HostNotice, RendererAssignmentId,
    RendererCall, RendererGroup, RendererNotice, RendererReply, RendererRequest, ReplyMismatch,
    ReplyPayload, ResponseStart, ServiceCall, ServicePayload, ServiceRequest, ToRenderer, command,
};
use renderer::{OpenerPolicy, WindowId};

pub(crate) struct BrowserToRenderer;

impl crate::exchange::Direction for BrowserToRenderer {
    type Call = RendererCall;
    type Reply = ServicePayload;
    type Notice = HostNotice;
}

pub(crate) struct RendererToBrowser;

impl crate::exchange::Direction for RendererToBrowser {
    type Call = BrowserCall;
    type Reply = RendererReply;
    type Notice = RendererNotice;
}

const MAX_CANCELLED_STREAMS: usize = 256;

enum Handled {
    Reply(ReplyPayload),
    Deferred,
    Screenshot(Vec<u8>),
    Render(renderer::RgbaImage),
    RenderDelta(renderer::FrameDelta),
}

pub(crate) struct Pump {
    pub(crate) ran: bool,
    pub(crate) next_deadline: Option<Instant>,
    pub(crate) failed: bool,
}

pub(crate) type ServiceCompletion = Box<dyn FnOnce(Option<ServicePayload>) + Send + 'static>;

pub(crate) trait HostClient: Send + Sync + 'static {
    fn call(&self, assignment: RendererAssignmentId, call: ServiceCall) -> Option<ServicePayload>;

    // https://w3c.github.io/hr-time/#dfn-monotonic-clock
    fn clock(&self) -> rt::Clock {
        rt::Clock::default()
    }

    fn expose_gc(&self) -> bool {
        false
    }

    fn start_dial(
        &self,
        assignment: RendererAssignmentId,
        request: DialRequest,
        completion: DialCompletion,
    ) -> DialCancellation;

    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — a call whose answer waits on the network must not block the event loop; None means that the browser is gone.
    fn call_with(
        &self,
        assignment: RendererAssignmentId,
        call: ServiceCall,
        completion: ServiceCompletion,
    );

    fn dial_blocking(
        &self,
        assignment: RendererAssignmentId,
        request: DialRequest,
        timeout: Duration,
    ) -> Result<renderer::DialOutcome, renderer::DialFailure> {
        let (reply, receiver) = rt::blocking_reply();
        let cancel = self.start_dial(assignment, request, Box::new(reply));
        if let Some(outcome) = receiver.wait(timeout) {
            outcome
        } else {
            cancel();
            Err(renderer::DialFailure::Timeout)
        }
    }
}

pub(crate) trait SyncServiceHost: Send + Sync + 'static {
    fn call(&self, assignment: RendererAssignmentId, call: ServiceCall) -> Option<ServicePayload>;

    // https://w3c.github.io/hr-time/#dfn-monotonic-clock
    fn clock(&self) -> rt::Clock;
}

#[derive(Debug)]
pub(crate) enum HostError {
    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/renderer_host/render_process_host_impl.cc — the link to the browser closed, or the browser released this assignment.
    Gone,
    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/bad_message.h — the browser answered with a reply of another call.
    WrongReply(ReplyMismatch),
}

pub(crate) fn service_reply<C: ServiceRequest>(
    payload: Option<ServicePayload>,
) -> Result<C::Reply, HostError> {
    let Some(payload) = payload else {
        return Err(HostError::Gone);
    };
    match payload.decode::<C>() {
        Ok(Ok(reply)) => Ok(reply),
        Ok(Err(AssignmentReleased)) => Err(HostError::Gone),
        Err(mismatch) => Err(HostError::WrongReply(mismatch)),
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/renderer_host/render_process_host_impl.cc — a document whose browser is gone sees every service as empty; a wrong reply is a browser bug, so it is logged before the same answer.
pub(crate) fn or_unavailable<T>(
    result: Result<T, HostError>,
    unavailable: impl FnOnce() -> T,
) -> T {
    match result {
        Ok(reply) => reply,
        Err(HostError::Gone) => unavailable(),
        Err(HostError::WrongReply(mismatch)) => {
            logging::error!(target: "browser::renderer", "host reply mismatch: {}", mismatch.message);
            unavailable()
        }
    }
}

pub(crate) fn dial_unavailable<T>() -> Result<T, renderer::DialFailure> {
    Err(renderer::DialFailure::Connect)
}

pub(crate) struct HostServices {
    assignment: RendererAssignmentId,
    client: Arc<dyn HostClient>,
}

impl HostServices {
    pub(crate) fn new(assignment: RendererAssignmentId, client: Arc<dyn HostClient>) -> Self {
        Self { assignment, client }
    }

    fn request<C: ServiceRequest>(&self, call: C) -> Result<C::Reply, HostError> {
        service_reply::<C>(self.client.call(self.assignment, call.into()))
    }

    fn send<C: ServiceRequest<Reply = ()>>(&self, call: C) {
        or_unavailable(self.request(call), || ());
    }

    fn delivered<C: ServiceRequest<Reply = ()>>(&self, call: C) -> bool {
        or_unavailable(self.request(call).map(|()| true), || false)
    }
}

impl NetworkHost for HostServices {
    fn clock(&self) -> rt::Clock {
        self.client.clock()
    }

    fn expose_gc(&self) -> bool {
        self.client.expose_gc()
    }

    fn start_dial(&self, request: DialRequest, completion: DialCompletion) -> DialCancellation {
        self.client.start_dial(self.assignment, request, completion)
    }

    fn dial_blocking(
        &self,
        request: DialRequest,
        timeout: Duration,
    ) -> Result<renderer::DialOutcome, renderer::DialFailure> {
        self.client.dial_blocking(self.assignment, request, timeout)
    }

    fn read_body(&self, stream: renderer::StreamId, completion: BodyReadCompletion) {
        self.client.call_with(
            self.assignment,
            network::ReadBody { id: stream }.into(),
            Box::new(move |reply| {
                completion(or_unavailable(
                    service_reply::<network::ReadBody>(reply),
                    dial_unavailable,
                ));
            }),
        );
    }

    fn send_upload(
        &self,
        upload: renderer::UploadId,
        part: renderer::UploadPart,
        completion: renderer::UploadCompletion,
    ) {
        self.client.call_with(
            self.assignment,
            network::SendUpload { id: upload, part }.into(),
            Box::new(move |reply| {
                completion(or_unavailable(
                    service_reply::<network::SendUpload>(reply),
                    || false,
                ));
            }),
        );
    }

    fn cancel_stream(&self, stream: renderer::StreamId) {
        self.send(network::CancelStream { id: stream });
    }

    fn dial_sync(
        &self,
        request: renderer::DialRequest,
    ) -> Result<renderer::DialOutcome, renderer::DialFailure> {
        or_unavailable(
            self.request(network::Dial(Box::new(request))),
            dial_unavailable,
        )
    }

    // https://websockets.spec.whatwg.org/#concept-websocket-establish
    fn websocket_open(&self, request: renderer::WebSocketOpenRequest) -> bool {
        self.delivered(websocket::Open {
            id: request.id,
            target: request.target,
            url: request.url,
            initiator: request.initiator,
            ancestor_restricts_mixed_content: request.ancestor_restricts_mixed_content,
            protocols: request.protocols,
        })
    }

    // https://websockets.spec.whatwg.org/#dom-websocket-send
    fn websocket_send(
        &self,
        id: renderer::WebSocketId,
        payload: renderer::WebSocketPayload,
    ) -> bool {
        self.delivered(websocket::Send { id, payload })
    }

    // https://websockets.spec.whatwg.org/#dom-websocket-close
    fn websocket_close(&self, id: renderer::WebSocketId, code: u16, reason: &str) {
        self.send(websocket::Close {
            id,
            code,
            reason: reason.to_owned(),
        });
    }

    // https://websockets.spec.whatwg.org/#close-the-websocket
    fn websocket_cancel(&self, id: renderer::WebSocketId) {
        self.send(websocket::Cancel { id });
    }
}

fn claim(origin: &renderer::StorageKey) -> renderer::SerializedOrigin {
    renderer::SerializedOrigin::from(origin.origin())
}

impl StorageHost for HostServices {
    fn cookies_for(&self, url: &Url, partition_key: Option<&str>) -> String {
        or_unavailable(
            self.request(storage::CookieGet {
                url: url.to_string(),
                partition_key: partition_key.map(str::to_owned),
            }),
            String::new,
        )
    }

    fn set_cookie(&self, value: &str, url: &Url, partition_key: Option<&str>) {
        self.send(storage::CookieSet {
            value: value.to_owned(),
            url: url.to_string(),
            partition_key: partition_key.map(str::to_owned),
        });
    }

    fn cookie_store_records(
        &self,
        url: &Url,
        partition_key: Option<&str>,
    ) -> Vec<renderer::ScriptCookie> {
        or_unavailable(
            self.request(storage::CookieStoreGet {
                url: url.to_string(),
                partition_key: partition_key.map(str::to_owned),
            }),
            Vec::new,
        )
    }

    fn cookie_store_store(
        &self,
        write: &net::ScriptCookieWrite,
        url: &Url,
        partition_key: Option<&str>,
    ) {
        self.send(storage::CookieStoreSet {
            write: write.clone(),
            url: url.to_string(),
            partition_key: partition_key.map(str::to_owned),
        });
    }

    fn remote_session_get(
        &self,
        window: WindowId,
        origin: &renderer::StorageKey,
        key: &str,
    ) -> Option<String> {
        or_unavailable(
            self.request(storage::RemoteSessionGet {
                window,
                origin: claim(origin),
                key: key.to_owned(),
            }),
            || None,
        )
    }

    fn storage_get(
        &self,
        kind: StorageKind,
        origin: &renderer::StorageKey,
        key: &str,
    ) -> Option<String> {
        or_unavailable(
            self.request(storage::Get {
                kind,
                origin: claim(origin),
                key: key.to_owned(),
            }),
            || None,
        )
    }

    fn storage_keys(&self, kind: StorageKind, origin: &renderer::StorageKey) -> Vec<String> {
        or_unavailable(
            self.request(storage::Keys {
                kind,
                origin: claim(origin),
            }),
            Vec::new,
        )
    }

    fn storage_set(
        &self,
        kind: StorageKind,
        origin: &renderer::StorageKey,
        url: &str,
        key: &str,
        value: &str,
        source: ExecutionTarget,
    ) -> Result<Option<StorageChange>, StorageError> {
        or_unavailable(
            self.request(storage::Set {
                kind,
                origin: claim(origin),
                url: url.to_owned(),
                key: key.to_owned(),
                value: value.to_owned(),
                source,
            }),
            || Ok(None),
        )
    }

    fn storage_remove(
        &self,
        kind: StorageKind,
        origin: &renderer::StorageKey,
        url: &str,
        key: &str,
        source: ExecutionTarget,
    ) -> Option<StorageChange> {
        or_unavailable(
            self.request(storage::Remove {
                kind,
                origin: claim(origin),
                url: url.to_owned(),
                key: key.to_owned(),
                source,
            }),
            || None,
        )
    }

    fn storage_clear(
        &self,
        kind: StorageKind,
        origin: &renderer::StorageKey,
        url: &str,
        source: ExecutionTarget,
    ) -> Option<StorageChange> {
        or_unavailable(
            self.request(storage::Clear {
                kind,
                origin: claim(origin),
                url: url.to_owned(),
                source,
            }),
            || None,
        )
    }

    fn create_object_url(
        &self,
        scope: u64,
        origin: &renderer::SerializedOrigin,
        contents: Vec<u8>,
        content_type: String,
    ) -> Option<String> {
        or_unavailable(
            self.request(storage::BlobCreate {
                scope,
                origin: origin.clone(),
                contents,
                content_type,
            }),
            || None,
        )
    }

    fn resolve_object_url(
        &self,
        scope: u64,
        origin: &renderer::SerializedOrigin,
        requester: renderer::BlobRequester,
        url: &str,
    ) -> Option<renderer::BlobRecord> {
        or_unavailable(
            self.request(storage::BlobResolve {
                scope,
                origin: origin.clone(),
                requester,
                url: url.to_owned(),
            }),
            || None,
        )
    }

    fn object_url_is_same_origin(
        &self,
        scope: u64,
        origin: &renderer::SerializedOrigin,
        url: &str,
    ) -> bool {
        or_unavailable(
            self.request(storage::BlobSameOrigin {
                scope,
                origin: origin.clone(),
                url: url.to_owned(),
            }),
            || false,
        )
    }

    fn revoke_object_url(&self, scope: u64, origin: &renderer::SerializedOrigin, url: &str) {
        self.send(storage::BlobRevoke {
            scope,
            origin: origin.clone(),
            url: url.to_owned(),
        });
    }

    fn unload_object_urls(&self, scope: u64) {
        self.send(storage::BlobUnload { scope });
    }
}

impl BrowsingContextHost for HostServices {
    fn window_open(
        &self,
        url: Option<&Url>,
        target: &renderer::TargetName,
        opener: OpenerPolicy,
        source: &renderer::NavigationSource,
        payload: &renderer::NavigationPayload,
    ) -> Option<renderer::OpenedWindow> {
        or_unavailable(
            self.request(browsing::WindowOpen {
                url: url.cloned(),
                target: target.clone(),
                opener,
                source: source.clone(),
                payload: payload.clone(),
            }),
            || None,
        )
    }

    fn for_assignment(&self, assignment: u64) -> Option<Arc<dyn renderer::BrowserServices>> {
        Some(Arc::new(HostServices::new(
            RendererAssignmentId::new(assignment),
            Arc::clone(&self.client),
        )))
    }

    fn navigate_named(
        &self,
        name: &renderer::ContextName,
        url: Option<&Url>,
        opener: OpenerPolicy,
        source: &renderer::NavigationSource,
        payload: &renderer::NavigationPayload,
    ) -> Option<WindowId> {
        or_unavailable(
            self.request(browsing::NavigateNamed {
                name: name.clone(),
                url: url.cloned(),
                opener,
                source: source.clone(),
                payload: payload.clone(),
            }),
            || None,
        )
    }

    fn frame_created(&self, frame: FrameId, parent: FrameId, sandbox: renderer::SandboxFlags) {
        self.send(browsing::FrameCreated {
            frame,
            parent,
            sandbox,
        });
    }

    fn frame_destroyed(&self, frame: FrameId) {
        self.send(browsing::FrameDestroyed { frame });
    }

    fn set_window_name(&self, change: renderer::NameChange) {
        self.send(browsing::WindowName { change });
    }

    fn window_close(&self, window: WindowId) {
        self.send(browsing::WindowClose { window });
    }

    fn window_is_closed(&self, window: WindowId) -> bool {
        or_unavailable(self.request(browsing::WindowClosed { window }), || true)
    }

    fn window_opener(&self) -> Option<WindowId> {
        or_unavailable(self.request(browsing::Opener), || None)
    }

    fn disown_opener(&self) {
        self.send(browsing::DisownOpener);
    }

    fn window_creator(&self) -> Option<WindowId> {
        or_unavailable(self.request(browsing::Creator), || None)
    }

    fn window_post_message(&self, window: WindowId, message: renderer::PostedMessage) {
        self.send(browsing::WindowMessage { window, message });
    }

    fn user_prompt(
        &self,
        frame: FrameId,
        kind: renderer::PromptKind,
        message: &str,
        default_value: Option<&str>,
    ) -> renderer::PromptOutcome {
        or_unavailable(
            self.request(browsing::UserPrompt {
                frame,
                kind,
                message: message.to_owned(),
                default_value: default_value.map(str::to_owned),
            }),
            || renderer::PromptOutcome::Dismissed,
        )
    }
}

impl ScriptCacheHost for HostServices {
    fn cached_script(&self, key: &ScriptKey) -> ScriptLookup {
        or_unavailable(self.request(script_cache::Load { key: *key }), || {
            ScriptLookup::Unavailable
        })
    }

    fn cache_script(&self, key: &ScriptKey, bytecode: Vec<u8>) {
        self.send(script_cache::Store {
            key: *key,
            bytecode,
        });
    }
}

impl MessagingHost for HostServices {
    fn broadcast_post(
        &self,
        origin: &renderer::StorageKey,
        name: &str,
        payload: &str,
        channel: u64,
    ) {
        self.send(messaging::BroadcastPost {
            origin: claim(origin),
            name: name.to_owned(),
            payload: payload.to_owned(),
            channel,
        });
    }
}

impl ExtensionHost for HostServices {
    fn extension_call(
        &self,
        context: ExtensionContext,
        caller: ExecutionTarget,
        call: ExtensionApiCall,
    ) -> ExtensionApiReply {
        or_unavailable(
            self.request(service::Extension {
                context,
                caller,
                call,
            }),
            || ExtensionApiReply::error("extension APIs are unavailable"),
        )
    }

    fn document_content_scripts(
        &self,
        frame: FrameId,
        url: &url::Url,
    ) -> Vec<::extensions::ContentScriptInjection> {
        or_unavailable(
            self.request(service::ContentScripts {
                frame,
                url: url.clone(),
            }),
            Vec::new,
        )
    }
}

impl ServiceWorkerHost for HostServices {
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — the task reached the worker, so the browser can restart its idle timer
    fn service_worker_extension_dispatched(&self, worker: u64) {
        self.send(worker::ExtensionEventDispatched { worker });
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-client-concept
    fn service_worker_client(
        &self,
        frame: FrameId,
        client_url: &str,
        frame_type: &str,
        focused: bool,
        visibility_state: &str,
    ) -> Option<service_workers::RegisteredClient> {
        or_unavailable(
            self.request(worker::ClientCreated {
                frame,
                client_url: client_url.to_owned(),
                frame_type: frame_type.to_owned(),
                focused,
                visibility_state: visibility_state.to_owned(),
            }),
            || None,
        )
    }

    // https://w3c.github.io/ServiceWorker/#clients-matchall
    fn service_worker_clients(
        &self,
        worker: u64,
        include_uncontrolled: bool,
        client_type: Option<&str>,
    ) -> Vec<service_workers::ClientInfo> {
        or_unavailable(
            self.request(worker::Clients {
                worker,
                include_uncontrolled,
                client_type: client_type.map(str::to_owned),
            }),
            Vec::new,
        )
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-client-concept
    fn service_worker_worker_client(
        &self,
        client: ExecutionTarget,
        client_url: &str,
        client_type: &str,
    ) -> Option<service_workers::RegisteredClient> {
        or_unavailable(
            self.request(worker::WorkerClientCreated {
                client,
                client_url: client_url.to_owned(),
                client_type: client_type.to_owned(),
            }),
            || None,
        )
    }

    // https://w3c.github.io/ServiceWorker/#clients-claim-algorithm
    fn service_worker_claim(&self, worker: u64) {
        self.send(worker::Claim { worker });
    }

    fn register_service_worker(
        &self,
        client: ExecutionTarget,
        script_url: &str,
        scope: Option<&str>,
        worker_type: WorkerType,
        update_via_cache: UpdateViaCache,
        client_url: &str,
    ) -> Result<ServiceWorkerOutcome, JobError> {
        or_unavailable(
            self.request(worker::Register {
                client,
                script_url: script_url.to_owned(),
                scope: scope.map(str::to_owned),
                worker_type,
                update_via_cache,
                client_url: client_url.to_owned(),
            }),
            || Err(JobError::NotFound),
        )
    }

    fn service_worker_registration(
        &self,
        client: ExecutionTarget,
        client_url: &str,
    ) -> Option<RegistrationSnapshot> {
        or_unavailable(
            self.request(worker::GetRegistration {
                client,
                client_url: client_url.to_owned(),
            }),
            || None,
        )
    }

    fn service_worker_registrations(
        &self,
        client: ExecutionTarget,
        client_url: &str,
    ) -> Vec<RegistrationSnapshot> {
        or_unavailable(
            self.request(worker::GetRegistrations {
                client,
                client_url: client_url.to_owned(),
            }),
            Vec::new,
        )
    }

    fn update_service_worker(
        &self,
        client: ExecutionTarget,
        scope: &str,
        client_url: &str,
    ) -> Result<u64, JobError> {
        or_unavailable(
            self.request(worker::Update {
                client,
                scope: scope.to_owned(),
                client_url: client_url.to_owned(),
            }),
            || Err(JobError::NotFound),
        )
    }

    fn unregister_service_worker(
        &self,
        client: ExecutionTarget,
        scope: &str,
        client_url: &str,
    ) -> Result<u64, JobError> {
        or_unavailable(
            self.request(worker::Unregister {
                client,
                scope: scope.to_owned(),
                client_url: client_url.to_owned(),
            }),
            || Err(JobError::NotFound),
        )
    }

    fn post_service_worker_message(
        &self,
        client: ExecutionTarget,
        scope: &str,
        data: &str,
        client_url: &str,
        ports: &[String],
        worker_id: Option<u64>,
    ) -> bool {
        or_unavailable(
            self.request(worker::PostMessage {
                client,
                scope: scope.to_owned(),
                data: data.to_owned(),
                client_url: client_url.to_owned(),
                ports: ports.to_vec(),
                worker_id,
            }),
            || false,
        )
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport
    fn service_worker_port_register(
        &self,
        client: ExecutionTarget,
        client_url: &str,
        endpoint: Option<u64>,
    ) -> Option<String> {
        or_unavailable(
            self.request(worker::PortRegister {
                client,
                client_url: client_url.to_owned(),
                endpoint,
            }),
            || None,
        )
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport
    fn service_worker_worker_port_register(
        &self,
        worker: u64,
        client: &service_workers::ClientId,
        endpoint: Option<u64>,
    ) -> Option<String> {
        or_unavailable(
            self.request(worker::WorkerPortRegister {
                worker,
                client: client.clone(),
                endpoint,
            }),
            || None,
        )
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport
    fn service_worker_port_post(&self, token: &str, data: &str) {
        self.send(worker::PortPost {
            token: token.to_owned(),
            data: data.to_owned(),
        });
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#dom-window-focus
    fn service_worker_focus_frame(&self, frame: FrameId) {
        self.send(worker::FocusFrame { frame });
    }

    fn skip_service_worker_waiting(&self, worker: u64) {
        self.send(worker::SkipWaiting { worker });
    }

    fn post_client_message(
        &self,
        worker: u64,
        client: &service_workers::ClientId,
        data: &str,
        ports: &[String],
    ) {
        self.send(worker::ClientMessage {
            worker,
            client: client.clone(),
            data: data.to_owned(),
            ports: ports.to_vec(),
        });
    }

    fn service_worker_script_loaded(&self, worker: u64, loaded: bool) {
        self.send(worker::ScriptLoaded { worker, loaded });
    }

    fn service_worker_install_finished(&self, worker: u64, success: bool) {
        self.send(worker::InstallFinished { worker, success });
    }

    fn service_worker_activate_finished(&self, worker: u64) {
        self.send(worker::ActivateFinished { worker });
    }

    fn service_worker_worker_stopped(&self, worker: u64) {
        self.send(worker::WorkerStopped { worker });
    }
}

pub(crate) struct Session {
    // https://html.spec.whatwg.org/multipage/webappapis.html#integration-with-the-javascript-agent-cluster-formalism — each browsing context group owns its own JS runtime, timezone, and DOM store inside a shared site renderer.
    groups: HashMap<RendererGroup, EngineGroup>,
    engine_groups: HashMap<RendererAssignmentId, RendererGroup>,
    group_stops: Arc<SyncMutex<HashMap<RendererGroup, Arc<Stop>>>>,
    fonts: renderer::Fonts,
    worker_hosting: renderer::WorkerHosting,
    js_heap_limit: renderer::JsHeapLimit,
    engines: BTreeMap<RendererAssignmentId, Engine>,
    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — a slice that ran out of time continues with the page it did not reach, so a busy page cannot starve the pages after it.
    resume_at: Option<RendererAssignmentId>,
    quiet_since: Option<Instant>,
    responses: ResponseStreams,
    identity: net::ValidIdentity,
    generations: HashMap<RendererAssignmentId, u64>,
    stop: Arc<Stop>,
    wake: Arc<Notify>,
    client: Arc<dyn HostClient>,
    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — a host that drives the clock pins one script turn's wall-clock budget here.
    turn_budget: Duration,
}

impl Session {
    pub(crate) fn new(
        stop: Arc<Stop>,
        wake: Arc<Notify>,
        client: Arc<dyn HostClient>,
        worker_hosting: renderer::WorkerHosting,
    ) -> Self {
        Self::with_group_stops(
            stop,
            Arc::new(SyncMutex::new(HashMap::new())),
            wake,
            client,
            worker_hosting,
        )
    }

    pub(crate) fn with_group_stops(
        stop: Arc<Stop>,
        group_stops: Arc<SyncMutex<HashMap<RendererGroup, Arc<Stop>>>>,
        wake: Arc<Notify>,
        client: Arc<dyn HostClient>,
        worker_hosting: renderer::WorkerHosting,
    ) -> Self {
        let fonts = renderer::Fonts::system();
        Self {
            groups: HashMap::new(),
            engine_groups: HashMap::new(),
            group_stops,
            fonts,
            worker_hosting,
            js_heap_limit: renderer::JsHeapLimit::default(),
            engines: BTreeMap::new(),
            resume_at: None,
            quiet_since: None,
            responses: ResponseStreams::default(),
            identity: net::ValidIdentity::default(),
            generations: HashMap::new(),
            stop,
            wake,
            client,
            turn_budget: TURN_SCRIPT_BUDGET,
        }
    }

    pub(crate) fn with_turn_budget(mut self, turn_budget: Duration) -> Self {
        self.turn_budget = turn_budget;
        self
    }

    pub(crate) fn handle(
        &mut self,
        input: Option<ToRenderer>,
        out: &mut impl FnMut(FromRenderer) -> bool,
    ) -> bool {
        // https://html.spec.whatwg.org/multipage/document-sequences.html#creating-a-new-browsing-context — a local popup's engine is queued from the opener's script, and the browser may address its first response before the next page turn.
        self.drain_pending_windows();
        self.quiet_since = None;
        match input {
            Some(Frame::Notify(notice)) => self.handle_notice(notice),
            Some(Frame::Call {
                id,
                body: RendererCall::Assign { assignment, group },
            }) => self.handle_assign(out, id, assignment, group),
            Some(Frame::Call {
                id,
                body:
                    RendererCall::Command {
                        assignment,
                        command,
                    },
            }) => self.handle_request(out, id, assignment, command),
            Some(Frame::Call {
                id,
                body: RendererCall::Response { response },
            }) => self.handle_response_start(out, id, &response),
            Some(Frame::RequestChunk { id, bytes }) => {
                match self.responses.push(id, &bytes, &mut self.engines) {
                    Ok(()) => true,
                    Err((assignment, error)) => reply_result(out, id, (assignment, Err(error))),
                }
            }
            Some(Frame::RequestEnd { id, error }) => {
                self.handle_request_end(out, id, error.as_deref())
            }
            Some(Frame::Cancel { id }) => {
                self.responses.cancel(id, &mut self.engines);
                true
            }
            Some(Frame::Reply { .. } | Frame::ResponseChunk { .. }) | None => false,
        }
    }

    fn handle_assign(
        &mut self,
        out: &mut impl FnMut(FromRenderer) -> bool,
        id: RequestId,
        assignment: RendererAssignmentId,
        group: RendererGroup,
    ) -> bool {
        self.generations.insert(assignment, 0);
        self.assign_engine(assignment, group);
        reply_result(out, id, (assignment, Ok(())))
    }

    fn handle_notice(&mut self, notice: HostNotice) -> bool {
        match notice {
            HostNotice::Hello {
                identity,
                js_heap_limit,
            } => {
                self.identity = *identity;
                self.js_heap_limit = js_heap_limit;
                for engine_group in self.groups.values() {
                    engine_group.set_js_heap_limit(js_heap_limit);
                }
                true
            }
            HostNotice::Adopt { assignment, opener } => {
                if let Some(&group) = self.engine_groups.get(&opener) {
                    self.engine_groups.insert(assignment, group);
                }
                true
            }
            HostNotice::Release { assignment } => {
                self.responses.release(assignment, &mut self.engines);
                self.generations.remove(&assignment);
                if let Some(mut engine) = self.engines.remove(&assignment) {
                    engine.release();
                }
                if let Some(group) = self.engine_groups.remove(&assignment) {
                    self.reclaim_group_if_empty(group);
                }
                true
            }
            HostNotice::StorageEvent {
                origin,
                kind,
                key,
                old_value,
                new_value,
                url,
                source,
            } => {
                self.queue_storage_event(
                    &renderer::PendingStorageEvent::broadcast(
                        origin, kind, key, old_value, new_value, url,
                    ),
                    source,
                );
                true
            }
            HostNotice::BroadcastMessage {
                origin,
                name,
                payload,
                source,
            } => {
                self.queue_broadcast_message(&origin, &name, &payload, source);
                true
            }
            HostNotice::ExtensionEvent {
                extension,
                target,
                frame,
                event,
            } => {
                self.queue_extension_event(&extension, target, frame, &event);
                true
            }
            HostNotice::RegisterFont { bytes } => {
                let _families = self.fonts.register_fallback_font(bytes);
                true
            }
            HostNotice::WebSocketEvent {
                assignment,
                target,
                id,
                event,
            } => {
                self.receive_websocket_event(assignment, target, id, event);
                true
            }
            HostNotice::ServiceWorker(notice) => {
                self.receive_service_worker_notice(notice);
                true
            }
            HostNotice::Shutdown => false,
        }
    }

    // https://websockets.spec.whatwg.org/#feedback-from-the-protocol — the event names the assignment that owns the socket.    // https://websockets.spec.whatwg.org/#feedback-from-the-protocol — the event names the assignment that owns the socket.
    fn receive_websocket_event(
        &mut self,
        assignment: RendererAssignmentId,
        target: renderer::WebSocketTarget,
        id: renderer::WebSocketId,
        event: renderer::WebSocketEvent,
    ) {
        if let Some(engine) = self.engines.get_mut(&assignment) {
            engine.receive_websocket_event(target, id, event);
        }
    }

    // https://w3c.github.io/ServiceWorker/#update-worker-state-algorithm — a worker event names its assignment; a registration event reaches every engine.
    fn receive_service_worker_notice(&mut self, notice: crate::wire::ServiceWorkerNotice) {
        match notice.target {
            crate::wire::ServiceWorkerTarget::Worker { assignment, client } => {
                if let Some(engine) = self.engines.get_mut(&assignment) {
                    engine.receive_service_worker(notice.event, client);
                }
            }
            crate::wire::ServiceWorkerTarget::Registration => {
                for engine in self.engines.values_mut() {
                    engine.receive_service_worker(notice.event.clone(), None);
                }
            }
        }
    }

    pub(crate) fn pump(
        &mut self,
        now: Instant,
        out: &mut impl FnMut(FromRenderer) -> bool,
        should_yield: &mut impl FnMut() -> bool,
    ) -> Pump {
        self.drain_pending_windows();
        let yield_deadline = now + DRAIN_SLICE;
        let yield_after = now + YIELD_GRACE;
        let script_deadline = now + self.turn_budget;
        let mut ran = self.resume_at.is_some();
        let mut failed = false;
        // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — pages take their turn in creation order, so a window opened first also runs first.
        let mut next = self
            .resume_at
            .take()
            .map_or(Bound::Unbounded, Bound::Included);
        while let Some((&assignment, engine)) =
            self.engines.range_mut((next, Bound::Unbounded)).next()
        {
            let now = Instant::now();
            if now >= yield_deadline || (ran && now >= yield_after && should_yield()) {
                self.resume_at = Some(assignment);
                ran = true;
                break;
            }
            next = Bound::Excluded(assignment);
            let mut yield_when_busy = || Instant::now() >= yield_after && should_yield();
            if engine.drain_ready_slice_yielding(
                yield_deadline,
                script_deadline,
                &mut yield_when_busy,
            ) {
                ran = true;
            }
            for (id, result) in engine.take_worker_script_results() {
                if !out(Frame::Reply {
                    id: RequestId::new(id),
                    body: RendererReply {
                        assignment,
                        reply: ReplyPayload::reply::<command::ExecuteScript>(&result),
                    },
                }) {
                    failed = true;
                    break;
                }
            }
            if failed {
                break;
            }
            let generation = self.generations.get(&assignment).copied().unwrap_or(0);
            if !publish(assignment, generation, engine, out) {
                failed = true;
                break;
            }
            if engine.has_ready_work() {
                ran = true;
            }
            // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate — a window this page just opened starts its navigation in the same pump.
            self.drain_pending_windows();
        }
        let collection = self.collect_when_quiet(now, ran);
        let next_deadline = self
            .engines
            .values()
            .filter_map(Engine::next_deadline)
            .chain(collection)
            .min();
        Pump {
            ran,
            next_deadline,
            failed,
        }
    }

    fn collect_when_quiet(&mut self, now: Instant, ran: bool) -> Option<Instant> {
        if ran
            || !self.groups.values().any(EngineGroup::has_released_realms)
            || self
                .engines
                .values()
                .any(|engine| engine.pending_dials() > 0)
        {
            self.quiet_since = None;
            return None;
        }
        let due = *self.quiet_since.get_or_insert(now) + QUIET_BEFORE_COLLECTION;
        if now < due {
            return Some(due);
        }
        self.quiet_since = None;
        for engine_group in self.groups.values() {
            engine_group.collect_released_realms();
        }
        None
    }

    pub(crate) fn shutdown(&mut self) {
        for mut engine in std::mem::take(&mut self.engines).into_values() {
            engine.shutdown();
        }
        self.engine_groups.clear();
        self.groups.clear();
    }

    fn handle_request_end(
        &mut self,
        out: &mut impl FnMut(FromRenderer) -> bool,
        id: RequestId,
        error: Option<&str>,
    ) -> bool {
        if self.responses.is_cancelled(id) {
            return true;
        }
        let result = match error {
            None => {
                let result = self.responses.finish(id, &mut self.engines);
                if let Some(engine) = self.engines.get_mut(&result.0) {
                    let generation = self.generations.get(&result.0).copied().unwrap_or(0);
                    if !publish(result.0, generation, engine, out) {
                        return false;
                    }
                }
                result
            }
            Some(error) => self.responses.abort(id, error, &mut self.engines),
        };
        reply_result(out, id, result)
    }

    fn handle_response_start(
        &mut self,
        out: &mut impl FnMut(FromRenderer) -> bool,
        id: RequestId,
        response: &ResponseStart,
    ) -> bool {
        let Some(engine) = self.engines.get_mut(&response.assignment) else {
            self.responses.cancel(id, &mut self.engines);
            return reply_result(
                out,
                id,
                (
                    response.assignment,
                    Err(stream_error("response assignment is gone")),
                ),
            );
        };
        if response.frame == FrameId::MAIN {
            if let Err(overflow) = engine.take_browser_events() {
                logging::error!(target: "browser::renderer", "retained renderer events overflowed: {overflow}");
            }
            self.generations
                .insert(response.assignment, response.generation);
        }
        match self.responses.start(id, response, engine) {
            Ok(()) => true,
            Err(error) => reply_result(out, id, (response.assignment, Err(error))),
        }
    }

    fn handle_request(
        &mut self,
        out: &mut impl FnMut(FromRenderer) -> bool,
        id: RequestId,
        assignment: RendererAssignmentId,
        command: Command,
    ) -> bool {
        let Some(engine) = self.engines.get_mut(&assignment) else {
            let reply = ReplyPayload::error(stream_error("unknown assignment"));
            return out(Frame::Reply {
                id,
                body: RendererReply { assignment, reply },
            });
        };
        let handled = handle_command(engine, id.get(), command);
        // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-consoleAPICalled — publish synchronous renderer events before the command reply so causal order holds on the FIFO wire.
        let generation = self.generations.get(&assignment).copied().unwrap_or(0);
        if !publish(assignment, generation, engine, out) {
            return false;
        }
        match handled {
            Handled::Reply(reply) => out(Frame::Reply {
                id,
                body: RendererReply { assignment, reply },
            }),
            Handled::Deferred => true,
            Handled::Screenshot(png) => stream_screenshot(out, id, assignment, &png),
            Handled::Render(image) => stream_render(out, id, assignment, &image),
            Handled::RenderDelta(delta) => stream_render_delta(out, id, assignment, &delta),
        }
    }

    fn assign_engine(&mut self, assignment: RendererAssignmentId, group: RendererGroup) {
        if self.engines.contains_key(&assignment) {
            return;
        }
        let engine_group = self.groups.entry(group).or_insert_with(|| {
            let created = EngineGroup::new(&self.fonts, self.worker_hosting);
            created.set_js_heap_limit(self.js_heap_limit);
            created
        });
        let stop = {
            let mut stops = self.group_stops.lock();
            Arc::clone(stops.entry(group).or_insert_with(|| {
                let stop = Arc::new(Stop::new());
                if self.stop.is_set() {
                    stop.request();
                }
                stop
            }))
        };
        let assignment_services = Arc::new(HostServices::new(assignment, Arc::clone(&self.client)));
        self.engine_groups.insert(assignment, group);
        self.engines.insert(
            assignment,
            Engine::in_group(
                engine_group,
                assignment_services,
                stop,
                Arc::clone(&self.wake),
                self.identity.clone(),
            ),
        );
    }

    fn reclaim_group_if_empty(&mut self, group: RendererGroup) {
        if self
            .engine_groups
            .values()
            .any(|candidate| *candidate == group)
        {
            return;
        }
        self.groups.remove(&group);
        self.group_stops.lock().remove(&group);
    }

    fn drain_pending_windows(&mut self) {
        let mut pending = Vec::new();
        for (&group, engine_group) in &self.groups {
            for (assignment, engine) in engine_group.take_pending_windows() {
                pending.push((group, RendererAssignmentId::new(assignment), engine));
            }
        }
        for (group, assignment, engine) in pending {
            self.engine_groups.insert(assignment, group);
            self.engines.entry(assignment).or_insert(engine);
        }
    }

    fn queue_broadcast_message(
        &mut self,
        origin: &renderer::StorageKey,
        name: &str,
        payload: &str,
        source: Option<(RendererAssignmentId, u64)>,
    ) {
        for (assignment, engine) in &mut self.engines {
            let source_channel = source.and_then(|(source_assignment, channel)| {
                (source_assignment == *assignment).then_some(channel)
            });
            engine.receive_broadcast_message(origin, name, payload, source_channel);
        }
    }

    fn queue_storage_event(
        &mut self,
        event: &renderer::PendingStorageEvent,
        source: Option<(RendererAssignmentId, FrameId)>,
    ) {
        for (assignment, engine) in &mut self.engines {
            let mut event = event.clone();
            event.source = source.and_then(|(source_assignment, frame)| {
                (source_assignment == *assignment).then_some(frame)
            });
            engine.receive_storage_event(event);
        }
    }

    fn queue_extension_event(
        &mut self,
        extension: &::extensions::ExtensionId,
        target: RendererAssignmentId,
        frame: Option<FrameId>,
        event: &ExtensionApiEvent,
    ) {
        let Some(engine) = self.engines.get_mut(&target) else {
            return;
        };
        engine.receive_extension_event(extension, frame, event);
    }
}

fn reply_result(
    out: &mut impl FnMut(FromRenderer) -> bool,
    id: RequestId,
    (assignment, result): (RendererAssignmentId, Result<(), TabError>),
) -> bool {
    out(Frame::Reply {
        id,
        body: RendererReply {
            assignment,
            reply: ReplyPayload::unit(&result),
        },
    })
}

const DRAIN_SLICE: Duration = Duration::from_millis(50);
const YIELD_GRACE: Duration = Duration::from_millis(2);

const QUIET_BEFORE_COLLECTION: Duration = Duration::from_millis(100);

struct ActiveResponse {
    assignment: RendererAssignmentId,
    frame: FrameId,
    bytes: usize,
}

#[derive(Default)]
struct ResponseStreams {
    active: HashMap<RequestId, ActiveResponse>,
    cancelled: HashSet<RequestId>,
    cancelled_order: VecDeque<RequestId>,
}

impl ResponseStreams {
    fn is_cancelled(&self, id: RequestId) -> bool {
        self.cancelled.contains(&id)
    }

    fn tombstone(&mut self, id: RequestId) {
        if self.cancelled.insert(id) {
            self.cancelled_order.push_back(id);
        }
        while self.cancelled.len() > MAX_CANCELLED_STREAMS {
            let Some(oldest) = self.cancelled_order.pop_front() else {
                break;
            };
            self.cancelled.remove(&oldest);
        }
    }

    fn start(
        &mut self,
        id: RequestId,
        response: &ResponseStart,
        engine: &mut Engine,
    ) -> Result<(), TabError> {
        if self.cancelled.contains(&id) {
            return Ok(());
        }
        if self.active.contains_key(&id) {
            return Err(stream_error("duplicate response start"));
        }
        engine.open_body(response.frame, &response.head, &response.tab)?;
        self.active.insert(
            id,
            ActiveResponse {
                assignment: response.assignment,
                frame: response.frame,
                bytes: 0,
            },
        );
        Ok(())
    }

    fn push(
        &mut self,
        id: RequestId,
        bytes: &[u8],
        engines: &mut BTreeMap<RendererAssignmentId, Engine>,
    ) -> Result<(), (RendererAssignmentId, TabError)> {
        if self.cancelled.contains(&id) {
            return Ok(());
        }
        let Some(response) = self.active.get_mut(&id) else {
            return Ok(());
        };
        response.bytes = response.bytes.saturating_add(bytes.len());
        if response.bytes > MAX_RESPONSE_BODY_BYTES {
            let assignment = response.assignment;
            let frame = response.frame;
            self.active.remove(&id);
            self.tombstone(id);
            if let Some(engine) = engines.get_mut(&assignment) {
                let _result = engine.abort_body(frame);
            }
            return Err((
                assignment,
                stream_error("streamed response exceeds body limit"),
            ));
        }
        let assignment = response.assignment;
        let frame = response.frame;
        let result = match engines.get_mut(&assignment) {
            Some(engine) => engine
                .write_body(frame, bytes)
                .map_err(|error| (assignment, error)),
            None => Err((assignment, stream_error("response assignment is gone"))),
        };
        if result.is_err() {
            self.active.remove(&id);
            self.tombstone(id);
            if let Some(engine) = engines.get_mut(&assignment) {
                let _result = engine.abort_body(frame);
            }
        }
        result
    }

    fn finish(
        &mut self,
        id: RequestId,
        engines: &mut BTreeMap<RendererAssignmentId, Engine>,
    ) -> (RendererAssignmentId, Result<(), TabError>) {
        let response = match self.take(id, "response end without start") {
            Ok(response) => response,
            Err((assignment, error)) => return (assignment, Err(error)),
        };
        let assignment = response.assignment;
        let result =
            engine_mut(engines, assignment).and_then(|engine| engine.end_body(response.frame));
        (assignment, result)
    }

    fn abort(
        &mut self,
        id: RequestId,
        failure: &str,
        engines: &mut BTreeMap<RendererAssignmentId, Engine>,
    ) -> (RendererAssignmentId, Result<(), TabError>) {
        let response = match self.take(id, "response error without start") {
            Ok(response) => response,
            Err((assignment, error)) => return (assignment, Err(error)),
        };
        if let Ok(engine) = engine_mut(engines, response.assignment) {
            let _ = engine.abort_body(response.frame);
        }
        (
            response.assignment,
            Err(stream_error(&format!(
                "streamed response failed: {failure}"
            ))),
        )
    }

    fn cancel(&mut self, id: RequestId, engines: &mut BTreeMap<RendererAssignmentId, Engine>) {
        if let Some(response) = self.active.remove(&id)
            && let Some(engine) = engines.get_mut(&response.assignment)
        {
            let _result = engine.abort_body(response.frame);
        }
        self.tombstone(id);
    }

    fn take(
        &mut self,
        id: RequestId,
        missing_start: &str,
    ) -> Result<ActiveResponse, (RendererAssignmentId, TabError)> {
        self.active
            .remove(&id)
            .ok_or_else(|| (RendererAssignmentId::new(0), stream_error(missing_start)))
    }

    fn release(
        &mut self,
        assignment: RendererAssignmentId,
        engines: &mut BTreeMap<RendererAssignmentId, Engine>,
    ) {
        let stale: Vec<_> = self
            .active
            .iter()
            .filter(|(_, response)| response.assignment == assignment)
            .map(|(&id, response)| (id, response.frame))
            .collect();
        for (id, frame) in stale {
            self.active.remove(&id);
            self.tombstone(id);
            if let Some(engine) = engines.get_mut(&assignment) {
                let _result = engine.abort_body(frame);
            }
        }
    }
}

fn engine_mut(
    engines: &mut BTreeMap<RendererAssignmentId, Engine>,
    assignment: RendererAssignmentId,
) -> Result<&mut Engine, TabError> {
    engines
        .get_mut(&assignment)
        .ok_or_else(|| stream_error("response assignment is gone"))
}

fn stream_error(message: &str) -> TabError {
    TabError::RendererUnavailable {
        message: message.to_owned(),
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc
fn execute_service_worker_script(
    engine: &mut Engine,
    id: u64,
    request: &command::ExecuteServiceWorkerScript,
) -> Handled {
    let timeout = request.timeout_ms.map(Duration::from_millis);
    let source = request.source.as_ref();
    match engine.start_service_worker_execute(id, request.worker, source, timeout) {
        Ok(()) => Handled::Deferred,
        Err(error) => reply::<command::ExecuteServiceWorkerScript>(&Err(error)),
    }
}

fn reply<R: RendererRequest>(result: &Result<R::Reply, TabError>) -> Handled {
    Handled::Reply(ReplyPayload::reply::<R>(result))
}

trait Apply: RendererRequest + Sized {
    fn apply(self, engine: &mut Engine) -> Result<Self::Reply, TabError>;
}

fn answer<R: Apply>(engine: &mut Engine, request: R) -> Handled {
    reply::<R>(&request.apply(engine))
}

fn handle_command(engine: &mut Engine, id: u64, command: Command) -> Handled {
    match command {
        Command::ExecuteScript(request) => execute_script(engine, id, &request),
        Command::ExecuteServiceWorkerScript(request) => {
            execute_service_worker_script(engine, id, &request)
        }
        Command::Screenshot(request) => screenshot(engine, &request),
        Command::Render(request) => render(engine, &request),
        Command::RenderDelta(request) => render_delta(engine, &request),
        Command::InsertContentCss(request) => answer(engine, request),
        Command::RemoveContentCss(request) => answer(engine, request),
        Command::Evaluate(request) => answer(engine, request),
        Command::AddInitScript(request) => answer(engine, request),
        Command::AddBinding(request) => answer(engine, request),
        Command::RemoveInitScript(request) => answer(engine, request),
        Command::SetViewport(request) => answer(engine, request),
        Command::SetIdentity(request) => answer(engine, request),
        Command::SetTimeZone(request) => answer(engine, request),
        Command::ReseedRandom(request) => answer(engine, request),
        Command::SetEmulation(request) => answer(engine, request),
        Command::SetPageState(request) => answer(engine, request),
        Command::ContentSize(request) => answer(engine, request),
        Command::DocumentState(request) => answer(engine, request),
        Command::ScheduleState(request) => answer(engine, request),
        Command::Dom(request) => answer(engine, request),
        Command::ResolveActionOrigin(request) => answer(engine, request),
        Command::DispatchInput(request) => answer(engine, request),
        Command::WaitForJs(request) => answer(engine, request),
        Command::WaitForServiceWorkerJs(request) => answer(engine, request),
        Command::CancelWait(request) => answer(engine, request),
        Command::Screencast(request) => answer(engine, request),
        Command::DocumentGeneration(request) => answer(engine, request),
        Command::WindowMessage(request) => answer(engine, request),
        Command::HistoryTraverse(request) => answer(engine, request),
        Command::NavigateFragment(request) => answer(engine, request),
        Command::HistoryTraverseFrame(request) => answer(engine, request),
        Command::FinishHistoryTraversal(request) => answer(engine, request),
        Command::HistoryEvicted(request) => answer(engine, request),
        Command::SetHistory(request) => answer(engine, request),
        Command::StopLoading(request) => answer(engine, request),
        Command::PromptToUnload(request) => answer(engine, request),
        Command::Unload(request) => answer(engine, request),
        Command::NavigateFrame(request) => answer(engine, request),
        Command::CancelFilePicker(request) => answer(engine, request),
    }
}

impl Apply for command::InsertContentCss {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.insert_content_css(self.frame, self.id, &self.css, self.origin)
    }
}

impl Apply for command::RemoveContentCss {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.remove_content_css(self.frame, self.id)
    }
}

impl Apply for command::Evaluate {
    fn apply(self, engine: &mut Engine) -> Result<String, TabError> {
        engine.eval_in(self.frame, &self.source)
    }
}

impl Apply for command::AddInitScript {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.add_init_script(self.id, &self.source, self.timing);
        Ok(())
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding
impl Apply for command::AddBinding {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.add_binding(&self.name, self.timing);
        Ok(())
    }
}

impl Apply for command::RemoveInitScript {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.remove_init_script(self.id);
        Ok(())
    }
}

impl Apply for command::SetViewport {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.set_viewport(self.frame, self.viewport)
    }
}

impl Apply for command::SetIdentity {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.set_identity(*self.identity);
        Ok(())
    }
}

impl Apply for command::SetTimeZone {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.set_time_zone(self.time_zone);
        Ok(())
    }
}

impl Apply for command::ReseedRandom {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.reseed_random(self.seed);
        Ok(())
    }
}

impl Apply for command::SetEmulation {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.set_emulation(*self.emulation);
        Ok(())
    }
}

impl Apply for command::SetPageState {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.set_page_state(self.state);
        Ok(())
    }
}

impl Apply for command::ContentSize {
    fn apply(self, engine: &mut Engine) -> Result<(f32, f32), TabError> {
        engine.content_size(self.frame)
    }
}

impl Apply for command::DocumentState {
    fn apply(self, engine: &mut Engine) -> Result<renderer::DocumentLoadState, TabError> {
        engine.document_state(self.frame)
    }
}

impl Apply for command::ScheduleState {
    fn apply(self, engine: &mut Engine) -> Result<renderer::ScheduleState, TabError> {
        Ok(engine.schedule_state())
    }
}

impl Apply for command::Dom {
    fn apply(self, engine: &mut Engine) -> Result<renderer::DomReply, TabError> {
        engine.dom(self.frame, &self.request)
    }
}

// https://w3c.github.io/webdriver/#dfn-get-coordinates-relative-to-an-origin
impl Apply for command::ResolveActionOrigin {
    fn apply(
        self,
        engine: &mut Engine,
    ) -> Result<Result<renderer::ResolvedActionOrigin, renderer::ActionOriginError>, TabError> {
        engine.resolve_action_origin(
            self.frame,
            &self.origin,
            self.offset,
            self.pointer_id.as_deref(),
        )
    }
}

// https://w3c.github.io/webdriver/#dfn-dispatch-tick-actions
impl Apply for command::DispatchInput {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.dispatch_input(
            self.frame,
            &self.events,
            self.timeout_ms.map(Duration::from_millis),
        )
    }
}

impl Apply for command::WaitForJs {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.add_js_waiter(self.id, self.target, self.source)
    }
}

impl Apply for command::WaitForServiceWorkerJs {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.add_service_worker_js_waiter(self.id, self.worker, self.source)
    }
}

impl Apply for command::CancelWait {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.cancel_js_waiter(self.id);
        Ok(())
    }
}

impl Apply for command::Screencast {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        match self {
            Self::Start { options } => engine.start_screencast(&options),
            Self::Stop => {
                engine.stop_screencast();
                Ok(())
            }
            Self::FrameAck { session_id } => {
                engine.screencast_frame_ack(session_id);
                Ok(())
            }
        }
    }
}

impl Apply for command::DocumentGeneration {
    fn apply(self, engine: &mut Engine) -> Result<u64, TabError> {
        engine.document_generation(self.frame)
    }
}

impl Apply for command::WindowMessage {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.receive_remote_window_message(self.sender, self.message);
        Ok(())
    }
}

impl Apply for command::HistoryTraverse {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.traverse_history(&self.url, &self.history)
    }
}

impl Apply for command::NavigateFragment {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.navigate_fragment(&self.url)
    }
}

impl Apply for command::HistoryTraverseFrame {
    fn apply(self, engine: &mut Engine) -> Result<bool, TabError> {
        engine.traverse_frame_history(self.frame, self.entry, &self.url, &self.history, &self.step)
    }
}

impl Apply for command::FinishHistoryTraversal {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.finish_history_traversal(self.traversal);
        Ok(())
    }
}

impl Apply for command::HistoryEvicted {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.evict_history_entries(&self.entries);
        Ok(())
    }
}

impl Apply for command::SetHistory {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.set_history(&self.history, &self.states);
        Ok(())
    }
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#stop-document-loading
impl Apply for command::StopLoading {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.stop_loading(self.frame)
    }
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
impl Apply for command::PromptToUnload {
    fn apply(self, engine: &mut Engine) -> Result<renderer::protocol::UnloadCheck, TabError> {
        Ok(engine.prompt_to_unload(self.frame))
    }
}

// https://html.spec.whatwg.org/multipage/document-sequences.html#definitely-close
impl Apply for command::Unload {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.unload(self.frame);
        Ok(())
    }
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
impl Apply for command::NavigateFrame {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.navigate_frame_to(self.frame, &self.url)
    }
}

// https://html.spec.whatwg.org/multipage/input.html#common-input-element-apis:show-the-picker,-if-applicable
impl Apply for command::CancelFilePicker {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.cancel_file_picker(self.frame, self.picker)
    }
}

fn execute_script(engine: &mut Engine, id: u64, request: &command::ExecuteScript) -> Handled {
    let timeout = request.timeout_ms.map(Duration::from_millis);
    let source = request.source.as_ref();
    match request.target {
        ExecutionTarget::Worker(worker) => {
            match engine.start_worker_execute(id, worker, source, timeout) {
                Ok(()) => Handled::Deferred,
                Err(error) => reply::<command::ExecuteScript>(&Err(error)),
            }
        }
        ExecutionTarget::Frame(frame) => {
            reply::<command::ExecuteScript>(&engine.execute_remote_in(frame, source, timeout))
        }
    }
}

fn screenshot(engine: &mut Engine, request: &command::Screenshot) -> Handled {
    match engine.screenshot_frame(request.frame, &request.request) {
        Ok(png) => Handled::Screenshot(png),
        Err(error) => reply::<command::Screenshot>(&Err(error)),
    }
}

fn render(engine: &mut Engine, request: &command::Render) -> Handled {
    match engine.render_frame(request.frame, &request.request) {
        Ok(image) => Handled::Render(image),
        Err(error) => reply::<command::Render>(&Err(error)),
    }
}

fn render_delta(engine: &mut Engine, request: &command::RenderDelta) -> Handled {
    match engine.render_frame_delta(request.frame, &request.request) {
        Ok(delta) => Handled::RenderDelta(delta),
        Err(error) => reply::<command::RenderDelta>(&Err(error)),
    }
}

fn stream_screenshot(
    out: &mut impl FnMut(FromRenderer) -> bool,
    id: RequestId,
    assignment: RendererAssignmentId,
    png: &[u8],
) -> bool {
    let Ok(len) = u32::try_from(png.len()) else {
        return out(Frame::Reply {
            id,
            body: RendererReply {
                assignment,
                reply: ReplyPayload::reply::<command::Screenshot>(&Err(stream_error(
                    "screenshot exceeds the IPC length cap",
                ))),
            },
        });
    };
    if !stream_payload(out, id, png) {
        return false;
    }
    out(Frame::Reply {
        id,
        body: RendererReply {
            assignment,
            reply: ReplyPayload::reply::<command::Screenshot>(&Ok(len)),
        },
    })
}

fn stream_render(
    out: &mut impl FnMut(FromRenderer) -> bool,
    id: RequestId,
    assignment: RendererAssignmentId,
    image: &renderer::RgbaImage,
) -> bool {
    if u32::try_from(image.data.len()).is_err() {
        return out(Frame::Reply {
            id,
            body: RendererReply {
                assignment,
                reply: ReplyPayload::reply::<command::Render>(&Err(stream_error(
                    "rendered frame exceeds the IPC length cap",
                ))),
            },
        });
    }
    if !stream_payload(out, id, &image.data) {
        return false;
    }
    out(Frame::Reply {
        id,
        body: RendererReply {
            assignment,
            reply: ReplyPayload::reply::<command::Render>(&Ok(crate::wire::RgbaSize {
                width: image.width,
                height: image.height,
            })),
        },
    })
}

fn stream_render_delta(
    out: &mut impl FnMut(FromRenderer) -> bool,
    id: RequestId,
    assignment: RendererAssignmentId,
    delta: &renderer::FrameDelta,
) -> bool {
    let total_bytes: usize = delta.patches.iter().map(|patch| patch.data.len()).sum();
    if u32::try_from(total_bytes).is_err() {
        return out(Frame::Reply {
            id,
            body: RendererReply {
                assignment,
                reply: ReplyPayload::reply::<command::RenderDelta>(&Err(stream_error(
                    "rendered delta exceeds the IPC length cap",
                ))),
            },
        });
    }
    for patch in &delta.patches {
        if !patch.data.is_empty() && !stream_payload(out, id, &patch.data) {
            return false;
        }
    }
    let rects = delta
        .patches
        .iter()
        .map(|patch| crate::wire::PatchRect {
            x: patch.x,
            y: patch.y,
            width: patch.width,
            height: patch.height,
        })
        .collect();
    out(Frame::Reply {
        id,
        body: RendererReply {
            assignment,
            reply: ReplyPayload::reply::<command::RenderDelta>(&Ok(crate::wire::DeltaHeader {
                width: delta.width,
                height: delta.height,
                full_frame: delta.full_frame,
                scroll_dx: delta.scroll_dx,
                scroll_dy: delta.scroll_dy,
                rects,
            })),
        },
    })
}

fn stream_payload(
    out: &mut impl FnMut(FromRenderer) -> bool,
    id: RequestId,
    payload: &[u8],
) -> bool {
    if payload.len() <= MAX_BODY_CHUNK_BYTES {
        return out(Frame::ResponseChunk {
            id,
            bytes: payload.to_vec(),
        });
    }
    for chunk in payload.chunks(MAX_BODY_CHUNK_BYTES) {
        if !out(Frame::ResponseChunk {
            id,
            bytes: chunk.to_vec(),
        }) {
            return false;
        }
    }
    true
}

fn publish(
    assignment: RendererAssignmentId,
    generation: u64,
    engine: &mut Engine,
    out: &mut impl FnMut(FromRenderer) -> bool,
) -> bool {
    let settled = engine.settle_js_waiters();
    let mut events = match engine.take_renderer_events() {
        Ok(events) => events,
        Err(overflow) => {
            logging::error!(target: "browser::renderer", "retained renderer events overflowed: {overflow}");
            return false;
        }
    };
    // https://w3c.github.io/webdriver-bidi/#await-a-promise — a promise which settled in this turn is reported before a navigation the same turn asked for can replace its realm
    let navigation = events
        .iter()
        .position(|(_, event)| {
            matches!(event, renderer::RendererEvent::Browser(event) if event.starts_navigation())
        })
        .unwrap_or(events.len());
    let from_navigation = events.split_off(navigation);
    if !send_events(assignment, generation, events, out) {
        return false;
    }
    for (id, value) in settled {
        if !out(Frame::Notify(RendererNotice::WaiterSettled {
            assignment,
            id,
            value,
        })) {
            return false;
        }
    }
    if !send_events(assignment, generation, from_navigation, out) {
        return false;
    }
    for frame in engine.take_screencast_frames() {
        if !out(Frame::Notify(RendererNotice::ScreencastFrame {
            assignment,
            frame,
        })) {
            return false;
        }
    }
    true
}

fn send_events(
    assignment: RendererAssignmentId,
    generation: u64,
    events: Vec<(FrameId, renderer::RendererEvent)>,
    out: &mut impl FnMut(FromRenderer) -> bool,
) -> bool {
    crate::wire::event_batches(events)
        .into_iter()
        .all(|events| {
            out(Frame::Notify(RendererNotice::Events {
                assignment,
                generation,
                events,
            }))
        })
}
