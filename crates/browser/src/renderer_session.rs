use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Arc;
use std::time::{Duration, Instant};

use renderer::{
    BrowsingContextHost, DialCancellation, DialCompletion, DialRequest, Engine, EngineGroup,
    ExtensionApiCall, ExtensionApiEvent, ExtensionApiReply, ExtensionContext, ExtensionHost,
    FrameId, MAX_RESPONSE_BODY_BYTES, MessagingHost, NetworkHost, ServiceWorkerHost,
    ServiceWorkerOutcome, Stop, StorageChange, StorageError, StorageHost, StorageKind,
    TURN_SCRIPT_BUDGET, TabError,
};
use service_workers::{JobError, RegistrationSnapshot, UpdateViaCache, WorkerType};
use tokio::sync::Notify;
use url::Url;

use crate::exchange::{Frame, RequestId};
use crate::extension::ExtensionApiReplyExt;
use crate::wire::MAX_BODY_CHUNK_BYTES;
use crate::wire::{
    BodyChunk, BrowserCall, BrowsingContextCall, Command, FromRenderer, HostNotice, MessagingCall,
    NetworkCall, RendererAssignmentId, RendererCall, RendererNotice, RendererReply,
    RendererRequest, ReplyPayload, ResponseStart, ServiceCall, ServiceReply, ServiceWorkerCall,
    ServiceWorkerReply, StorageCall, ToRenderer, WebSocketCall, WebSocketOpen, command,
};
use renderer::{OpenerPolicy, WindowId};

pub(crate) struct BrowserToRenderer;

impl crate::exchange::Direction for BrowserToRenderer {
    type Call = RendererCall;
    type Reply = ServiceReply;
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
}

pub(crate) struct Pump {
    pub(crate) ran: bool,
    pub(crate) next_deadline: Option<Instant>,
    pub(crate) failed: bool,
}

pub(crate) trait HostClient: Send + Sync + 'static {
    fn call(&self, assignment: RendererAssignmentId, call: ServiceCall) -> Option<ServiceReply>;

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

    #[cfg(target_family = "wasm")]
    fn dial_blocking(
        &self,
        _assignment: RendererAssignmentId,
        _request: DialRequest,
        _timeout: Duration,
    ) -> Result<renderer::DialOutcome, renderer::DialFailure> {
        Err(renderer::DialFailure::Timeout)
    }

    #[cfg(not(target_family = "wasm"))]
    fn dial_blocking(
        &self,
        assignment: RendererAssignmentId,
        request: DialRequest,
        timeout: Duration,
    ) -> Result<renderer::DialOutcome, renderer::DialFailure> {
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        let cancel = self.start_dial(
            assignment,
            request,
            Box::new(move |outcome| {
                let _ = send.send(outcome);
            }),
        );
        if let Ok(outcome) = receive.recv_timeout(timeout) {
            outcome
        } else {
            cancel();
            Err(renderer::DialFailure::Timeout)
        }
    }
}

pub(crate) trait SyncServiceHost: Send + Sync + 'static {
    fn call(&self, assignment: RendererAssignmentId, call: ServiceCall) -> Option<ServiceReply>;

    // https://w3c.github.io/hr-time/#dfn-monotonic-clock
    fn clock(&self) -> rt::Clock;
}

pub(crate) struct HostServices {
    assignment: RendererAssignmentId,
    client: Arc<dyn HostClient>,
}

impl HostServices {
    pub(crate) fn new(assignment: RendererAssignmentId, client: Arc<dyn HostClient>) -> Self {
        Self { assignment, client }
    }

    fn call(&self, call: ServiceCall) -> Option<ServiceReply> {
        self.client.call(self.assignment, call)
    }
}

macro_rules! host_reply {
    (
        fn $name:ident(&self $(, $arg:ident: $ty:ty)*) -> $ret:ty,
        $call:expr,
        $reply:pat => $result:expr,
        $default:expr
    ) => {
        fn $name(&self $(, $arg: $ty)*) -> $ret {
            match self.call($call) {
                $reply => $result,
                _ => $default,
            }
        }
    };
}

macro_rules! host_send {
    (
        fn $name:ident(&self $(, $arg:ident: $ty:ty)*),
        $call:expr
    ) => {
        fn $name(&self $(, $arg: $ty)*) {
            let _result = self.call($call);
        }
    };
}

macro_rules! host_bool {
    (
        fn $name:ident(&self $(, $arg:ident: $ty:ty)*) -> bool,
        $call:expr,
        $pattern:pat
    ) => {
        fn $name(&self $(, $arg: $ty)*) -> bool {
            matches!(self.call($call), $pattern)
        }
    };
}

macro_rules! network {
    ($call:expr) => {
        ServiceCall::Network($call)
    };
}

macro_rules! websocket {
    ($call:expr) => {
        ServiceCall::WebSocket($call)
    };
}

macro_rules! storage {
    ($call:expr) => {
        ServiceCall::Storage($call)
    };
}

macro_rules! browsing {
    ($call:expr) => {
        ServiceCall::BrowsingContext($call)
    };
}

macro_rules! messaging {
    ($call:expr) => {
        ServiceCall::Messaging($call)
    };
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

    host_reply!(
        fn dial_read(&self, stream: renderer::StreamId) -> Result<Option<Vec<u8>>, renderer::DialFailure>,
        network!(NetworkCall::DialRead { id: stream }),
        Some(ServiceReply::StreamChunk(result)) =>
            result.map(|chunk| chunk.map(BodyChunk::into_bytes)),
        Err(renderer::DialFailure::Connect)
    );

    host_send!(
        fn cancel_stream(&self, stream: renderer::StreamId),
        network!(NetworkCall::CancelStream { id: stream })
    );

    host_reply!(
        fn dial_sync(&self, request: renderer::DialRequest) -> Result<renderer::DialOutcome, renderer::DialFailure>,
        network!(NetworkCall::Dial(Box::new(request))),
        Some(ServiceReply::Dial(outcome)) => *outcome,
        Err(renderer::DialFailure::Connect)
    );

    // https://websockets.spec.whatwg.org/#concept-websocket-establish
    host_bool!(
        fn websocket_open(&self, request: renderer::WebSocketOpenRequest) -> bool,
        websocket!(WebSocketCall::Open(Box::new(WebSocketOpen {
            id: request.id,
            target: request.target,
            url: request.url,
            initiator: request.initiator,
            protocols: request.protocols,
        }))),
        Some(ServiceReply::Unit)
    );

    // https://websockets.spec.whatwg.org/#dom-websocket-send
    host_bool!(
        fn websocket_send(&self, id: renderer::WebSocketId, payload: renderer::WebSocketPayload) -> bool,
        websocket!(WebSocketCall::Send { id, payload }),
        Some(ServiceReply::Unit)
    );

    // https://websockets.spec.whatwg.org/#dom-websocket-close
    host_send!(
        fn websocket_close(&self, id: renderer::WebSocketId, code: u16, reason: &str),
        websocket!(WebSocketCall::Close { id, code, reason: reason.to_owned() })
    );

    // https://websockets.spec.whatwg.org/#close-the-websocket
    host_send!(
        fn websocket_cancel(&self, id: renderer::WebSocketId),
        websocket!(WebSocketCall::Cancel { id })
    );
}

fn claim(origin: &renderer::StorageKey) -> renderer::SerializedOrigin {
    renderer::SerializedOrigin::from(origin.origin())
}

impl StorageHost for HostServices {
    host_reply!(
        fn cookies_for(&self, url: &Url, partition_key: Option<&str>) -> String,
        storage!(StorageCall::CookieGet {
            url: url.to_string(),
            partition_key: partition_key.map(str::to_owned),
        }),
        Some(ServiceReply::Cookie(value)) => value,
        String::new()
    );

    host_send!(
        fn set_cookie(&self, value: &str, url: &Url, partition_key: Option<&str>),
        storage!(StorageCall::CookieSet {
            value: value.to_owned(),
            url: url.to_string(),
            partition_key: partition_key.map(str::to_owned),
        })
    );

    host_reply!(
        fn cookie_store_records(&self, url: &Url, partition_key: Option<&str>) -> Vec<renderer::ScriptCookie>,
        storage!(StorageCall::CookieStoreGet {
            url: url.to_string(),
            partition_key: partition_key.map(str::to_owned),
        }),
        Some(ServiceReply::CookieStore(records)) => records,
        Vec::new()
    );

    host_send!(
        fn cookie_store_store(&self, write: &net::ScriptCookieWrite, url: &Url, partition_key: Option<&str>),
        storage!(StorageCall::CookieStoreSet {
            write: write.clone(),
            url: url.to_string(),
            partition_key: partition_key.map(str::to_owned),
        })
    );

    host_reply!(
        fn remote_session_get(&self, window: WindowId, origin: &renderer::StorageKey, key: &str) -> Option<String>,
        storage!(StorageCall::RemoteSessionGet {
            window,
            origin: claim(origin),
            key: key.to_owned(),
        }),
        Some(ServiceReply::StorageValue(value)) => value,
        None
    );

    host_reply!(
        fn storage_get(&self, kind: StorageKind, origin: &renderer::StorageKey, key: &str) -> Option<String>,
        storage!(StorageCall::Get {
            kind,
            origin: claim(origin),
            key: key.to_owned(),
        }),
        Some(ServiceReply::StorageValue(value)) => value,
        None
    );

    host_reply!(
        fn storage_keys(&self, kind: StorageKind, origin: &renderer::StorageKey) -> Vec<String>,
        storage!(StorageCall::Keys { kind, origin: claim(origin) }),
        Some(ServiceReply::StorageKeys(keys)) => keys,
        Vec::new()
    );

    host_reply!(
        fn storage_set(&self, kind: StorageKind, origin: &renderer::StorageKey, url: &str, key: &str, value: &str, source: FrameId) -> Result<Option<StorageChange>, StorageError>,
        storage!(StorageCall::Set {
            kind,
            origin: claim(origin),
            url: url.to_owned(),
            key: key.to_owned(),
            value: value.to_owned(),
            source,
        }),
        Some(ServiceReply::StorageChanged(change)) => change,
        Ok(None)
    );

    host_reply!(
        fn storage_remove(&self, kind: StorageKind, origin: &renderer::StorageKey, url: &str, key: &str, source: FrameId) -> Option<StorageChange>,
        storage!(StorageCall::Remove {
            kind,
            origin: claim(origin),
            url: url.to_owned(),
            key: key.to_owned(),
            source,
        }),
        Some(ServiceReply::StorageChanged(Ok(change))) => change,
        None
    );

    host_reply!(
        fn storage_clear(&self, kind: StorageKind, origin: &renderer::StorageKey, url: &str, source: FrameId) -> Option<StorageChange>,
        storage!(StorageCall::Clear {
            kind,
            origin: claim(origin),
            url: url.to_owned(),
            source,
        }),
        Some(ServiceReply::StorageChanged(Ok(change))) => change,
        None
    );

    host_reply!(
        fn create_object_url(&self, scope: u64, origin: &renderer::SerializedOrigin, contents: Vec<u8>, content_type: String) -> Option<String>,
        storage!(StorageCall::BlobCreate {
            scope,
            origin: origin.clone(),
            contents,
            content_type,
        }),
        Some(ServiceReply::BlobUrl(url)) => url,
        None
    );

    host_reply!(
        fn resolve_object_url(&self, scope: u64, origin: &renderer::SerializedOrigin, url: &str) -> Option<renderer::BlobRecord>,
        storage!(StorageCall::BlobResolve {
            scope,
            origin: origin.clone(),
            url: url.to_owned(),
        }),
        Some(ServiceReply::Blob(record)) => record,
        None
    );

    host_send!(
        fn revoke_object_url(&self, scope: u64, origin: &renderer::SerializedOrigin, url: &str),
        storage!(StorageCall::BlobRevoke {
            scope,
            origin: origin.clone(),
            url: url.to_owned(),
        })
    );

    host_send!(
        fn unload_object_urls(&self, scope: u64),
        storage!(StorageCall::BlobUnload { scope })
    );
}

impl BrowsingContextHost for HostServices {
    host_reply!(
        fn window_open(&self, url: Option<&Url>, target: &renderer::TargetName, opener: OpenerPolicy, source: &renderer::NavigationSource, payload: &renderer::NavigationPayload) -> Option<renderer::OpenedWindow>,
        browsing!(BrowsingContextCall::WindowOpen {
            url: url.cloned(),
            target: target.clone(),
            opener,
            source: source.clone(),
            payload: payload.clone(),
        }),
        Some(ServiceReply::OpenedWindow(window)) => window,
        None
    );

    fn for_assignment(&self, assignment: u64) -> Option<Arc<dyn renderer::BrowserServices>> {
        Some(Arc::new(HostServices::new(
            RendererAssignmentId::new(assignment),
            Arc::clone(&self.client),
        )))
    }

    fn opens_window_as_tab(&self) -> bool {
        renderer::protocol::NoBrowsingContextHost.opens_window_as_tab()
    }

    host_reply!(
        fn navigate_named(&self, name: &renderer::ContextName, url: Option<&Url>, opener: OpenerPolicy, source: &renderer::NavigationSource, payload: &renderer::NavigationPayload) -> Option<WindowId>,
        browsing!(BrowsingContextCall::NavigateNamed {
            name: name.clone(),
            url: url.cloned(),
            opener,
            source: source.clone(),
            payload: payload.clone(),
        }),
        Some(ServiceReply::Window(tab)) => tab,
        None
    );

    host_bool!(
        fn navigate_top_level(&self, url: &Url, source: &renderer::NavigationSource, payload: &renderer::NavigationPayload) -> bool,
        browsing!(BrowsingContextCall::NavigateTopLevel {
            url: url.clone(),
            source: source.clone(),
            payload: payload.clone(),
        }),
        Some(ServiceReply::Unit)
    );

    host_send!(
        fn frame_created(&self, frame: FrameId, parent: FrameId, kind: renderer::FrameKind, sandbox: renderer::SandboxFlags),
        browsing!(BrowsingContextCall::FrameCreated {
            frame,
            parent,
            kind,
            sandbox,
        })
    );

    host_send!(
        fn frame_destroyed(&self, frame: FrameId),
        browsing!(BrowsingContextCall::FrameDestroyed { frame })
    );

    host_send!(
        fn set_window_name(&self, change: renderer::NameChange),
        browsing!(BrowsingContextCall::WindowName { change })
    );

    host_send!(
        fn window_close(&self, window: WindowId),
        browsing!(BrowsingContextCall::WindowClose { window })
    );

    host_reply!(
        fn window_opener(&self) -> Option<WindowId>,
        browsing!(BrowsingContextCall::Opener),
        Some(ServiceReply::Window(tab)) => tab,
        None
    );

    host_send!(
        fn window_post_message(&self, window: WindowId, message: renderer::PostedMessage),
        browsing!(BrowsingContextCall::WindowMessage { window, message })
    );

    host_reply!(
        fn user_prompt(&self, frame: FrameId, kind: renderer::PromptKind, message: &str, default_value: Option<&str>) -> renderer::PromptOutcome,
        browsing!(BrowsingContextCall::UserPrompt {
            frame,
            kind,
            message: message.to_owned(),
            default_value: default_value.map(str::to_owned),
        }),
        Some(ServiceReply::Prompt(outcome)) => outcome,
        renderer::PromptOutcome::Dismissed
    );
}

impl MessagingHost for HostServices {
    host_send!(
        fn broadcast_post(&self, origin: &renderer::StorageKey, name: &str, payload: &str, channel: u64),
        messaging!(MessagingCall::BroadcastPost {
            origin: claim(origin),
            name: name.to_owned(),
            payload: payload.to_owned(),
            channel,
        })
    );
}

impl ExtensionHost for HostServices {
    host_reply!(
        fn extension_call(&self, context: ExtensionContext, frame: FrameId, call: ExtensionApiCall) -> ExtensionApiReply,
        ServiceCall::Extension {
            context,
            frame,
            call,
        },
        Some(ServiceReply::Extension(reply)) => reply,
        ExtensionApiReply::error("extension APIs are unavailable")
    );

    host_reply!(
        fn document_content_scripts(&self, frame: FrameId, url: &url::Url) -> Vec<::extensions::ContentScriptInjection>,
        ServiceCall::ContentScripts {
            frame,
            url: url.clone(),
        },
        Some(ServiceReply::ContentScripts(injections)) => injections,
        Vec::new()
    );
}

impl ServiceWorkerHost for HostServices {
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — the task reached the worker, so the browser can restart its idle timer
    fn service_worker_extension_dispatched(&self, worker: u64) {
        let _reply = self.call(ServiceCall::ServiceWorker(
            ServiceWorkerCall::ExtensionEventDispatched { worker },
        ));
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
        match self.call(ServiceCall::ServiceWorker(
            ServiceWorkerCall::ClientCreated {
                frame,
                client_url: client_url.to_owned(),
                frame_type: frame_type.to_owned(),
                focused,
                visibility_state: visibility_state.to_owned(),
            },
        )) {
            Some(ServiceReply::ServiceWorker(ServiceWorkerReply::ClientCreated(client))) => client,
            _ => None,
        }
    }

    // https://w3c.github.io/ServiceWorker/#clients-matchall
    fn service_worker_clients(
        &self,
        worker: u64,
        include_uncontrolled: bool,
        client_type: Option<&str>,
    ) -> Vec<service_workers::ClientInfo> {
        match self.call(ServiceCall::ServiceWorker(ServiceWorkerCall::Clients {
            worker,
            include_uncontrolled,
            client_type: client_type.map(str::to_owned),
        })) {
            Some(ServiceReply::ServiceWorker(ServiceWorkerReply::Clients(clients))) => clients,
            _ => Vec::new(),
        }
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-client-concept
    fn service_worker_worker_client(
        &self,
        frame: FrameId,
        client_url: &str,
        client_type: &str,
    ) -> Option<service_workers::RegisteredClient> {
        match self.call(ServiceCall::ServiceWorker(
            ServiceWorkerCall::WorkerClientCreated {
                frame,
                client_url: client_url.to_owned(),
                client_type: client_type.to_owned(),
            },
        )) {
            Some(ServiceReply::ServiceWorker(ServiceWorkerReply::ClientCreated(client))) => client,
            _ => None,
        }
    }

    // https://w3c.github.io/ServiceWorker/#clients-claim-algorithm
    fn service_worker_claim(&self, worker: u64) {
        let _reply = self.call(ServiceCall::ServiceWorker(ServiceWorkerCall::Claim {
            worker,
        }));
    }

    fn register_service_worker(
        &self,
        frame: FrameId,
        script_url: &str,
        scope: Option<&str>,
        worker_type: WorkerType,
        update_via_cache: UpdateViaCache,
        client_url: &str,
    ) -> Result<ServiceWorkerOutcome, JobError> {
        match self.call(ServiceCall::ServiceWorker(ServiceWorkerCall::Register {
            frame,
            script_url: script_url.to_owned(),
            scope: scope.map(str::to_owned),
            worker_type,
            update_via_cache,
            client_url: client_url.to_owned(),
        })) {
            Some(ServiceReply::ServiceWorker(ServiceWorkerReply::Resolved(registration))) => {
                Ok(ServiceWorkerOutcome::Registration(registration))
            }
            Some(ServiceReply::ServiceWorker(ServiceWorkerReply::Queued { job })) => {
                Ok(ServiceWorkerOutcome::Job(job))
            }
            Some(ServiceReply::ServiceWorker(ServiceWorkerReply::Error(error))) => Err(error),
            _ => Err(JobError::NotFound),
        }
    }

    fn service_worker_registration(
        &self,
        frame: FrameId,
        client_url: &str,
    ) -> Option<RegistrationSnapshot> {
        match self.call(ServiceCall::ServiceWorker(
            ServiceWorkerCall::GetRegistration {
                frame,
                client_url: client_url.to_owned(),
            },
        )) {
            Some(ServiceReply::ServiceWorker(ServiceWorkerReply::Registration(registration))) => {
                registration
            }
            _ => None,
        }
    }

    fn service_worker_registrations(
        &self,
        frame: FrameId,
        client_url: &str,
    ) -> Vec<RegistrationSnapshot> {
        match self.call(ServiceCall::ServiceWorker(
            ServiceWorkerCall::GetRegistrations {
                frame,
                client_url: client_url.to_owned(),
            },
        )) {
            Some(ServiceReply::ServiceWorker(ServiceWorkerReply::Registrations(registrations))) => {
                registrations
            }
            _ => Vec::new(),
        }
    }

    fn update_service_worker(
        &self,
        frame: FrameId,
        scope: &str,
        client_url: &str,
    ) -> Result<u64, JobError> {
        match self.call(ServiceCall::ServiceWorker(ServiceWorkerCall::Update {
            frame,
            scope: scope.to_owned(),
            client_url: client_url.to_owned(),
        })) {
            Some(ServiceReply::ServiceWorker(ServiceWorkerReply::Queued { job })) => Ok(job),
            Some(ServiceReply::ServiceWorker(ServiceWorkerReply::Error(error))) => Err(error),
            _ => Err(JobError::NotFound),
        }
    }

    fn unregister_service_worker(
        &self,
        frame: FrameId,
        scope: &str,
        client_url: &str,
    ) -> Result<u64, JobError> {
        match self.call(ServiceCall::ServiceWorker(ServiceWorkerCall::Unregister {
            frame,
            scope: scope.to_owned(),
            client_url: client_url.to_owned(),
        })) {
            Some(ServiceReply::ServiceWorker(ServiceWorkerReply::Queued { job })) => Ok(job),
            Some(ServiceReply::ServiceWorker(ServiceWorkerReply::Error(error))) => Err(error),
            _ => Err(JobError::NotFound),
        }
    }

    fn post_service_worker_message(
        &self,
        frame: FrameId,
        scope: &str,
        data: &str,
        client_url: &str,
        ports: &[String],
        worker_id: Option<u64>,
    ) -> bool {
        matches!(
            self.call(ServiceCall::ServiceWorker(ServiceWorkerCall::PostMessage {
                frame,
                scope: scope.to_owned(),
                data: data.to_owned(),
                client_url: client_url.to_owned(),
                ports: ports.to_vec(),
                worker_id,
            })),
            Some(ServiceReply::ServiceWorker(ServiceWorkerReply::Posted))
        )
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport
    fn service_worker_port_register(
        &self,
        frame: FrameId,
        client_url: &str,
        endpoint: Option<u64>,
    ) -> Option<String> {
        match self.call(ServiceCall::ServiceWorker(
            ServiceWorkerCall::PortRegister {
                frame,
                client_url: client_url.to_owned(),
                endpoint,
            },
        )) {
            Some(ServiceReply::ServiceWorker(ServiceWorkerReply::PortRegistered(token))) => token,
            _ => None,
        }
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport
    fn service_worker_worker_port_register(
        &self,
        worker: u64,
        client: &service_workers::ClientId,
        endpoint: Option<u64>,
    ) -> Option<String> {
        match self.call(ServiceCall::ServiceWorker(
            ServiceWorkerCall::WorkerPortRegister {
                worker,
                client: client.clone(),
                endpoint,
            },
        )) {
            Some(ServiceReply::ServiceWorker(ServiceWorkerReply::PortRegistered(token))) => token,
            _ => None,
        }
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#messageport
    fn service_worker_port_post(&self, token: &str, data: &str) {
        let _reply = self.call(ServiceCall::ServiceWorker(ServiceWorkerCall::PortPost {
            token: token.to_owned(),
            data: data.to_owned(),
        }));
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#dom-window-focus
    fn service_worker_focus_frame(&self, frame: FrameId) {
        let _reply = self.call(ServiceCall::ServiceWorker(ServiceWorkerCall::FocusFrame {
            frame,
        }));
    }

    fn skip_service_worker_waiting(&self, worker: u64) {
        let _reply = self.call(ServiceCall::ServiceWorker(ServiceWorkerCall::SkipWaiting {
            worker,
        }));
    }

    fn post_client_message(
        &self,
        worker: u64,
        client: &service_workers::ClientId,
        data: &str,
        ports: &[String],
    ) {
        let _reply = self.call(ServiceCall::ServiceWorker(
            ServiceWorkerCall::ClientMessage {
                worker,
                client: client.clone(),
                data: data.to_owned(),
                ports: ports.to_vec(),
            },
        ));
    }

    fn service_worker_script_loaded(&self, worker: u64, loaded: bool) {
        let _reply = self.call(ServiceCall::ServiceWorker(
            ServiceWorkerCall::ScriptLoaded { worker, loaded },
        ));
    }

    fn service_worker_install_finished(&self, worker: u64, success: bool) {
        let _reply = self.call(ServiceCall::ServiceWorker(
            ServiceWorkerCall::InstallFinished { worker, success },
        ));
    }

    fn service_worker_activate_finished(&self, worker: u64) {
        let _reply = self.call(ServiceCall::ServiceWorker(
            ServiceWorkerCall::ActivateFinished { worker },
        ));
    }

    fn service_worker_worker_stopped(&self, worker: u64) {
        let _reply = self.call(ServiceCall::ServiceWorker(
            ServiceWorkerCall::WorkerStopped { worker },
        ));
    }
}

pub(crate) struct Session {
    group: EngineGroup,
    fonts: renderer::Fonts,
    engines: HashMap<RendererAssignmentId, Engine>,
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
        let fonts = renderer::Fonts::system();
        Self {
            group: EngineGroup::new(&fonts, worker_hosting),
            fonts,
            engines: HashMap::new(),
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
        match input {
            Some(Frame::Notify(notice)) => self.handle_notice(notice),
            Some(Frame::Call {
                id,
                body: RendererCall::Assign { assignment },
            }) => self.handle_assign(out, id, assignment),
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
    ) -> bool {
        self.generations.insert(assignment, 0);
        self.assign_engine(assignment);
        reply_result(out, id, (assignment, Ok(())))
    }

    fn handle_notice(&mut self, notice: HostNotice) -> bool {
        match notice {
            HostNotice::Hello { identity } => {
                self.identity = *identity;
                true
            }
            HostNotice::Release { assignment } => {
                self.responses.release(assignment, &mut self.engines);
                self.generations.remove(&assignment);
                if let Some(mut engine) = self.engines.remove(&assignment) {
                    engine.release();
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
            crate::wire::ServiceWorkerTarget::Worker { assignment, frame } => {
                if let Some(engine) = self.engines.get_mut(&assignment) {
                    engine.receive_service_worker(notice.event, frame);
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
        outbox_has_room: bool,
    ) -> Pump {
        self.drain_pending_windows();
        let yield_deadline = now + DRAIN_SLICE;
        let script_deadline = now + self.turn_budget;
        let mut ran = false;
        let mut failed = false;
        let mut blocked = false;
        for (assignment, engine) in &mut self.engines {
            if Instant::now() >= yield_deadline {
                ran = true;
                break;
            }
            // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — a host that has not drained the previous turn must not let the page run further turns into the same bounded buffer.
            if !outbox_has_room && engine.has_pending_events() {
                blocked = true;
                continue;
            }
            if engine.drain_ready_slice(yield_deadline, script_deadline) {
                ran = true;
            }
            for (id, result) in engine.take_worker_script_results() {
                if !out(Frame::Reply {
                    id: RequestId::new(id),
                    body: RendererReply {
                        assignment: *assignment,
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
            let generation = self.generations.get(assignment).copied().unwrap_or(0);
            if !publish(*assignment, generation, engine, out, outbox_has_room) {
                failed = true;
                break;
            }
            if engine.has_ready_work() {
                ran = true;
            }
        }
        let next_deadline = if blocked {
            Some(now + EVENT_RETRY)
        } else {
            self.engines
                .values()
                .filter_map(Engine::next_deadline)
                .min()
        };
        Pump {
            ran,
            next_deadline,
            failed,
        }
    }

    pub(crate) fn shutdown(&mut self) {
        for (_, mut engine) in self.engines.drain() {
            engine.shutdown();
        }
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
                    if !publish(result.0, generation, engine, out, true) {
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
        if !publish(assignment, generation, engine, out, true) {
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
        }
    }

    fn assign_engine(&mut self, assignment: RendererAssignmentId) {
        if self.engines.contains_key(&assignment) {
            return;
        }
        let assignment_services = Arc::new(HostServices::new(assignment, Arc::clone(&self.client)));
        self.engines.insert(
            assignment,
            Engine::in_group(
                &self.group,
                assignment_services,
                Arc::clone(&self.stop),
                Arc::clone(&self.wake),
                self.identity.clone(),
            ),
        );
    }

    fn drain_pending_windows(&mut self) {
        for (assignment, engine) in self.group.take_pending_windows() {
            self.engines
                .entry(RendererAssignmentId::new(assignment))
                .or_insert(engine);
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

// https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — a renderer whose host queue is full waits for the host to drain it instead of dropping or disconnecting.
const EVENT_RETRY: Duration = Duration::from_millis(1);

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
        engines: &mut HashMap<RendererAssignmentId, Engine>,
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
        engines: &mut HashMap<RendererAssignmentId, Engine>,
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
        engines: &mut HashMap<RendererAssignmentId, Engine>,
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

    fn cancel(&mut self, id: RequestId, engines: &mut HashMap<RendererAssignmentId, Engine>) {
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
        engines: &mut HashMap<RendererAssignmentId, Engine>,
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
    engines: &mut HashMap<RendererAssignmentId, Engine>,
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
        Command::WaitForJs(request) => answer(engine, request),
        Command::CancelWait(request) => answer(engine, request),
        Command::Screencast(request) => answer(engine, request),
        Command::DocumentGeneration(request) => answer(engine, request),
        Command::WindowMessage(request) => answer(engine, request),
        Command::HistoryTraverse(request) => answer(engine, request),
        Command::NavigateFragment(request) => answer(engine, request),
        Command::HistoryTraverseFrame(request) => answer(engine, request),
        Command::HistoryEvicted(request) => answer(engine, request),
        Command::SetHistory(request) => answer(engine, request),
        Command::StopLoading(request) => answer(engine, request),
        Command::PromptToUnload(request) => answer(engine, request),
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

impl Apply for command::WaitForJs {
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.add_js_waiter(self.id, self.frame, self.source)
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
        engine.receive_remote_window_message(self.message);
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
    fn apply(self, engine: &mut Engine) -> Result<(), TabError> {
        engine.traverse_frame_history(
            self.frame,
            self.entry,
            &self.url,
            &self.history,
            self.same_document,
            self.reload,
        )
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
        engine.set_history(self.frame, &self.history);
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
    if request.frame.as_worker().is_some() {
        return match engine.start_worker_execute(id, request.frame, source, timeout) {
            Ok(()) => Handled::Deferred,
            Err(error) => reply::<command::ExecuteScript>(&Err(error)),
        };
    }
    reply::<command::ExecuteScript>(&engine.execute_remote_in(request.frame, source, timeout))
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
    outbox_has_room: bool,
) -> bool {
    let settled = engine.settle_js_waiters();
    if outbox_has_room {
        let events = match engine.take_renderer_events() {
            Ok(events) => events,
            Err(overflow) => {
                logging::error!(target: "browser::renderer", "retained renderer events overflowed: {overflow}");
                return false;
            }
        };
        for events in crate::wire::event_batches(events) {
            if !out(Frame::Notify(RendererNotice::Events {
                assignment,
                generation,
                events,
            })) {
                return false;
            }
        }
        for frame in engine.take_screencast_frames() {
            if !out(Frame::Notify(RendererNotice::ScreencastFrame {
                assignment,
                frame,
            })) {
                return false;
            }
        }
    }
    for id in settled {
        if !out(Frame::Notify(RendererNotice::WaiterSettled {
            assignment,
            id,
        })) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use renderer::{RemoteValue, ResponseHead, ScriptSource, TabState};
    use test_support::wait_until;
    use url::Url;

    struct NullHost;

    impl HostClient for NullHost {
        fn call(
            &self,
            _assignment: RendererAssignmentId,
            _call: ServiceCall,
        ) -> Option<ServiceReply> {
            None
        }

        fn start_dial(
            &self,
            _assignment: RendererAssignmentId,
            _request: DialRequest,
            completion: DialCompletion,
        ) -> DialCancellation {
            completion(Err(renderer::DialFailure::Connect));
            Box::new(|| {})
        }
    }

    fn session() -> Session {
        Session::new(
            Arc::new(Stop::new()),
            Arc::new(Notify::new()),
            Arc::new(NullHost),
            renderer::WorkerHosting::Threads,
        )
    }

    fn assign(session: &mut Session, id: u64) {
        let assignment = RendererAssignmentId::new(id);
        let mut out = |_message| true;
        assert!(session.handle(
            Some(Frame::Call {
                id: RequestId::new(0),
                body: RendererCall::Assign { assignment },
            }),
            &mut out
        ));
    }

    fn mount(
        session: &mut Session,
        request: u64,
        assignment: RendererAssignmentId,
        url: &str,
        body: &str,
        out: &mut impl FnMut(FromRenderer) -> bool,
    ) {
        let id = RequestId::new(request);
        let response = ResponseStart {
            assignment,
            frame: FrameId::MAIN,
            generation: 0,
            head: ResponseHead::local(
                Url::parse(url).expect("URL"),
                Some("text/html".to_owned()),
                None,
            ),
            tab: TabState::default(),
        };
        assert!(session.handle(
            Some(Frame::Call {
                id,
                body: RendererCall::Response {
                    response: Box::new(response),
                },
            }),
            out,
        ));
        assert!(session.handle(
            Some(Frame::RequestChunk {
                id,
                bytes: body.as_bytes().to_vec(),
            }),
            out,
        ));
        assert!(session.handle(Some(Frame::RequestEnd { id, error: None }), out,));
    }

    fn pump_until_idle(session: &mut Session, out: &mut impl FnMut(FromRenderer) -> bool) {
        loop {
            let pumped = session.pump(Instant::now(), out, true);
            assert!(!pumped.failed, "the in-memory sink never fails");
            if !pumped.ran {
                return;
            }
        }
    }

    fn execute(
        session: &mut Session,
        request: u64,
        assignment: RendererAssignmentId,
        source: &str,
        out: &mut impl FnMut(FromRenderer) -> bool,
    ) {
        assert!(session.handle(
            Some(Frame::Call {
                id: RequestId::new(request),
                body: RendererCall::Command {
                    assignment,
                    command: Command::ExecuteScript(command::ExecuteScript {
                        frame: FrameId::MAIN,
                        source: ScriptSource::Page(source.to_owned()),
                        timeout_ms: None,
                    }),
                },
            }),
            out,
        ));
    }

    fn assert_string_reply(out: &[FromRenderer], request: u64, expected: &str) {
        let reply = out
            .iter()
            .find_map(|message| match message {
                Frame::Reply { id, body } if id.get() == request => Some(&body.reply),
                Frame::Call { .. }
                | Frame::Reply { .. }
                | Frame::Notify(_)
                | Frame::RequestChunk { .. }
                | Frame::RequestEnd { .. }
                | Frame::ResponseChunk { .. }
                | Frame::Cancel { .. } => None,
            })
            .expect("reply");
        match reply.decode::<command::ExecuteScript>() {
            Ok(Ok(RemoteValue::String(actual))) => assert_eq!(actual, expected),
            other => panic!("unexpected reply: {other:?}"),
        }
    }

    #[test]
    fn a_session_steps_engines_without_tokio() {
        let mut session = session();
        let assignment = RendererAssignmentId::new(1);
        let mut out = Vec::new();
        let mut sink = |message| {
            out.push(message);
            true
        };
        assign(&mut session, 1);
        mount(
            &mut session,
            1,
            assignment,
            "https://example.test/page",
            "<!doctype html><script>setTimeout(() => { document.title = 'stepped'; }, 0);</script>",
            &mut sink,
        );
        pump_until_idle(&mut session, &mut sink);
        execute(&mut session, 2, assignment, "document.title", &mut sink);
        drop(sink);
        assert_string_reply(&out, 2, "stepped");
    }

    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate
    #[test]
    fn a_worker_script_reply_is_deferred_until_the_worker_answers() {
        let mut session = session();
        let assignment = RendererAssignmentId::new(1);
        let mut out = Vec::new();
        let answered = std::cell::Cell::new(false);
        let started = std::cell::Cell::new(None);
        let request = 3;
        let mut sink = |message: FromRenderer| {
            if matches!(&message, Frame::Reply { id, .. } if id.get() == request) {
                answered.set(true);
            }
            if let Frame::Notify(RendererNotice::Events { events, .. }) = &message {
                for (_, event) in events {
                    if let renderer::RendererEvent::Browser(
                        renderer::BrowserEvent::WorkerStarted(start),
                    ) = event
                    {
                        started.set(Some(start.worker));
                    }
                }
            }
            out.push(message);
            true
        };
        assign(&mut session, 1);
        mount(
            &mut session,
            1,
            assignment,
            "https://example.test/worker",
            "<!doctype html><body>",
            &mut sink,
        );
        pump_until_idle(&mut session, &mut sink);
        execute(
            &mut session,
            2,
            assignment,
            "window.w = new Worker('data:text/javascript,self.counter%3D41')",
            &mut sink,
        );
        pump_until_idle(&mut session, &mut sink);
        let worker = wait_until("a started worker", Duration::from_secs(10), || {
            pump_until_idle(&mut session, &mut sink);
            started.get()
        });
        assert!(session.handle(
            Some(Frame::Call {
                id: RequestId::new(request),
                body: RendererCall::Command {
                    assignment,
                    command: Command::ExecuteScript(command::ExecuteScript {
                        frame: FrameId::worker(worker),
                        source: ScriptSource::BrowserStrict("'w' + (self.counter + 1)".to_owned()),
                        timeout_ms: Some(5_000),
                    }),
                },
            }),
            &mut sink,
        ));
        assert!(
            !answered.get(),
            "a worker script must not answer on the renderer thread"
        );
        wait_until("the worker script reply", Duration::from_secs(10), || {
            pump_until_idle(&mut session, &mut sink);
            answered.get().then_some(())
        });
        drop(sink);
        assert_string_reply(&out, request, "w42");
    }

    #[test]
    fn a_console_flood_publishes_bounded_event_frames() {
        let mut session = session();
        let assignment = RendererAssignmentId::new(1);
        let mut out = Vec::new();
        let mut sink = |message| {
            out.push(message);
            true
        };
        assign(&mut session, 1);
        mount(
            &mut session,
            1,
            assignment,
            "https://example.test/flood",
            "<!doctype html><script>for (let i = 0; i < 200; i++) console.log('x'.repeat(100000));</script>",
            &mut sink,
        );
        pump_until_idle(&mut session, &mut sink);
        drop(sink);
        let frames = out
            .iter()
            .filter_map(|message| match message {
                Frame::Notify(RendererNotice::Events { events, .. }) => Some(events.len()),
                Frame::Call { .. }
                | Frame::Reply { .. }
                | Frame::Notify(_)
                | Frame::RequestChunk { .. }
                | Frame::RequestEnd { .. }
                | Frame::ResponseChunk { .. }
                | Frame::Cancel { .. } => None,
            })
            .collect::<Vec<_>>();
        assert!(
            frames.len() > 1,
            "a 20 MB console flood must split across control frames, got {frames:?}"
        );
        for message in &out {
            let encoded = postcard::to_allocvec(message).expect("encoded frame");
            assert!(
                encoded.len() <= crate::wire::MAX_CONTROL_BYTES,
                "a published control frame encodes to {} bytes",
                encoded.len()
            );
        }
    }

    #[test]
    fn synchronous_script_events_precede_the_command_reply() {
        let mut session = session();
        let assignment = RendererAssignmentId::new(1);
        let mut setup = Vec::new();
        let mut setup_sink = |message| {
            setup.push(message);
            true
        };
        assign(&mut session, 1);
        mount(
            &mut session,
            1,
            assignment,
            "https://example.test/console",
            "<!doctype html><title>console</title>",
            &mut setup_sink,
        );
        drop(setup_sink);
        let mut out = Vec::new();
        let mut sink = |message| {
            out.push(message);
            true
        };
        execute(
            &mut session,
            2,
            assignment,
            "console.log('press'); 'done'",
            &mut sink,
        );
        drop(sink);
        let events_index = out
            .iter()
            .position(|message| matches!(message, Frame::Notify(RendererNotice::Events { .. })))
            .expect("console events published before reply");
        let reply_index = out
            .iter()
            .position(|message| matches!(message, Frame::Reply { id, .. } if id.get() == 2))
            .expect("command reply");
        assert!(
            events_index < reply_index,
            "renderer events must precede the command reply: {out:?}"
        );
    }

    #[test]
    fn leftover_chunks_after_cancel_are_ignored() {
        for id in [RequestId::new(1), RequestId::new(7)] {
            let mut streams = ResponseStreams::default();
            let mut engines = HashMap::new();
            streams.cancel(id, &mut engines);
            assert!(streams.push(id, b"leftover", &mut engines).is_ok());
            assert!(streams.is_cancelled(id));
        }
    }
}
