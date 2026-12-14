use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use url::Url;

use crate::protocol::{
    BrowsingContextHost, ClientId, DialCancellation, DialCompletion, DialFailure, DialRequest,
    FrameId, MessagingHost, NetworkHost, ServiceWorkerHost, ServiceWorkerOutcome, StorageChange,
    StorageError, StorageHost, StorageKind,
};
use service_workers::{JobError, RegistrationSnapshot, UpdateViaCache, WorkerType};

pub(crate) struct ManualClock {
    epoch: std::time::SystemTime,
    monotonic_base: std::time::Instant,
    offset: std::sync::atomic::AtomicU64,
}

impl ManualClock {
    pub(crate) fn new() -> Self {
        Self {
            epoch: std::time::SystemTime::now(),
            monotonic_base: std::time::Instant::now(),
            offset: std::sync::atomic::AtomicU64::new(0),
        }
    }

    pub(crate) fn advance_ms(&self, millis: u64) {
        self.offset
            .fetch_add(millis, std::sync::atomic::Ordering::Relaxed);
    }

    fn elapsed(&self) -> std::time::Duration {
        std::time::Duration::from_millis(self.offset.load(std::sync::atomic::Ordering::Relaxed))
    }
}

impl rt::ClockSource for ManualClock {
    fn wall(&self) -> std::time::SystemTime {
        self.epoch + self.elapsed()
    }

    fn monotonic(&self) -> std::time::Instant {
        self.monotonic_base + self.elapsed()
    }

    fn is_manual(&self) -> bool {
        true
    }
}

pub(crate) struct TickingClock {
    epoch: std::time::SystemTime,
    monotonic_base: std::time::Instant,
    ticks: std::sync::atomic::AtomicU64,
}

impl TickingClock {
    pub(crate) fn new() -> Self {
        Self {
            epoch: std::time::SystemTime::now(),
            monotonic_base: std::time::Instant::now(),
            ticks: std::sync::atomic::AtomicU64::new(0),
        }
    }
}

impl rt::ClockSource for TickingClock {
    fn wall(&self) -> std::time::SystemTime {
        self.epoch
    }

    fn monotonic(&self) -> std::time::Instant {
        self.monotonic_base
            + std::time::Duration::from_millis(
                self.ticks
                    .fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            )
    }

    fn is_manual(&self) -> bool {
        true
    }
}

// https://html.spec.whatwg.org/multipage/scripting.html#list-of-scripts-that-will-execute-when-the-document-has-finished-parsing
#[derive(Default)]
pub(crate) struct HeldScripts {
    bodies: HashMap<String, Vec<u8>>,
    pending: Mutex<Vec<(DialRequest, crate::protocol::DialCompletion)>>,
}

impl HeldScripts {
    pub(crate) fn new(bodies: &[(&str, &str)]) -> Self {
        Self {
            bodies: bodies
                .iter()
                .map(|(url, body)| ((*url).to_owned(), body.as_bytes().to_vec()))
                .collect(),
            pending: Mutex::new(Vec::new()),
        }
    }

    pub(crate) fn request_urls(&self) -> Vec<String> {
        self.pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(request, _)| request.url.to_string())
            .collect()
    }

    pub(crate) fn release(&self) {
        let pending =
            std::mem::take(&mut *self.pending.lock().unwrap_or_else(PoisonError::into_inner));
        for (request, completion) in pending {
            let body = self
                .bodies
                .get(request.url.as_str())
                .cloned()
                .unwrap_or_default();
            completion(Ok(crate::protocol::DialOutcome {
                status: 200,
                status_text: "OK".to_owned(),
                final_url: request.url,
                final_method: net::Method::GET,
                content_type: Some("text/javascript".to_owned()),
                headers: vec![("content-type".to_owned(), "text/javascript".to_owned())],
                body: crate::protocol::ResponseBody::Bytes(body),
                response_type: net::cors::ResponseType::Basic,
                crossed_origin: false,
                redirect_count: 0,
                cookies_stored: false,
                referrer: None,
                address_space: net::AddressSpace::Public,
            }));
        }
    }
}

#[derive(Default)]
pub(crate) struct NullServices {
    storage: Mutex<HashMap<(StorageKind, crate::protocol::StorageKey, String), String>>,
    object_urls: webstorage::ObjectUrlStore<()>,
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
    local_window: Mutex<Option<crate::protocol::LocalWindowInit>>,
    hanging_dial: Option<(Arc<AtomicBool>, Arc<AtomicBool>)>,
    held_scripts: Option<Arc<HeldScripts>>,
    clock: rt::Clock,
    service_worker_events: Mutex<Vec<ServiceWorkerHostEvent>>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
    before_unload_outcome: Mutex<Option<crate::protocol::PromptOutcome>>,
    before_unload_prompts: Mutex<Vec<FrameId>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ServiceWorkerHostEvent {
    ScriptLoaded { worker: u64, loaded: bool },
    InstallFinished { worker: u64, success: bool },
    ActivateFinished { worker: u64 },
    Stopped { worker: u64 },
}

impl NullServices {
    pub(crate) fn with_clock(clock: rt::Clock) -> Self {
        Self {
            clock,
            ..Self::default()
        }
    }

    pub(crate) fn hanging_dial(started: Arc<AtomicBool>, cancelled: Arc<AtomicBool>) -> Self {
        Self {
            hanging_dial: Some((started, cancelled)),
            ..Self::default()
        }
    }

    pub(crate) fn hanging_dial_on_clock(
        started: Arc<AtomicBool>,
        cancelled: Arc<AtomicBool>,
        clock: rt::Clock,
    ) -> Self {
        Self {
            hanging_dial: Some((started, cancelled)),
            clock,
            ..Self::default()
        }
    }

    pub(crate) fn holding_scripts(held: Arc<HeldScripts>) -> Self {
        Self {
            held_scripts: Some(held),
            ..Self::default()
        }
    }

    pub(crate) fn service_worker_events(&self) -> Vec<ServiceWorkerHostEvent> {
        self.service_worker_events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
    pub(crate) fn answering_before_unload(outcome: crate::protocol::PromptOutcome) -> Self {
        Self {
            before_unload_outcome: Mutex::new(Some(outcome)),
            ..Self::default()
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
    pub(crate) fn before_unload_prompts(&self) -> Vec<FrameId> {
        self.before_unload_prompts
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub(crate) fn opening_local_window(
        assignment: u64,
        tab: crate::protocol::TabState,
        navigates: bool,
    ) -> Self {
        let services = Self::default();
        *services
            .local_window
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = Some(crate::protocol::LocalWindowInit {
            assignment,
            tab,
            navigates,
            scripts: Box::default(),
        });
        services
    }
}

impl NetworkHost for NullServices {
    fn clock(&self) -> rt::Clock {
        self.clock.clone()
    }

    fn start_dial(&self, request: DialRequest, completion: DialCompletion) -> DialCancellation {
        if let Some(held) = &self.held_scripts {
            held.pending
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push((request, completion));
            return Box::new(|| {});
        }
        if let Some((started, cancelled)) = &self.hanging_dial {
            started.store(true, Ordering::Release);
            let cancelled = Arc::clone(cancelled);
            return Box::new(move || {
                cancelled.store(true, Ordering::Release);
            });
        }
        completion(Err(DialFailure::Connect));
        Box::new(|| {})
    }

    fn dial_blocking(
        &self,
        request: DialRequest,
        timeout: std::time::Duration,
    ) -> Result<crate::protocol::DialOutcome, DialFailure> {
        let (send, receive) = std::sync::mpsc::sync_channel(1);
        let cancel = self.start_dial(
            request,
            Box::new(move |outcome| {
                let _ = send.send(outcome);
            }),
        );
        if let Ok(outcome) = receive.recv_timeout(timeout) {
            outcome
        } else {
            cancel();
            Err(DialFailure::Timeout)
        }
    }

    fn dial_read(&self, stream: crate::protocol::StreamId) -> Result<Option<Vec<u8>>, DialFailure> {
        crate::protocol::NoNetwork.dial_read(stream)
    }

    fn cancel_stream(&self, stream: crate::protocol::StreamId) {
        crate::protocol::NoNetwork.cancel_stream(stream);
    }

    fn dial_sync(&self, request: DialRequest) -> Result<crate::protocol::DialOutcome, DialFailure> {
        crate::protocol::NoNetwork.dial_sync(request)
    }
}

impl StorageHost for NullServices {
    fn storage_get(
        &self,
        kind: StorageKind,
        origin: &crate::protocol::StorageKey,
        key: &str,
    ) -> Option<String> {
        self.storage
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&(kind, origin.clone(), key.to_owned()))
            .cloned()
    }

    fn storage_keys(&self, kind: StorageKind, origin: &crate::protocol::StorageKey) -> Vec<String> {
        let storage = self.storage.lock().unwrap_or_else(PoisonError::into_inner);
        let mut keys: Vec<String> = storage
            .keys()
            .filter(|(key_kind, key_origin, _)| *key_kind == kind && key_origin == origin)
            .map(|(_, _, key)| key.clone())
            .collect();
        keys.sort();
        keys
    }

    fn storage_set(
        &self,
        kind: StorageKind,
        origin: &crate::protocol::StorageKey,
        _url: &str,
        key: &str,
        value: &str,
        _source: FrameId,
    ) -> Result<Option<StorageChange>, StorageError> {
        let mut storage = self.storage.lock().unwrap_or_else(PoisonError::into_inner);
        let old_value = storage.insert((kind, origin.clone(), key.to_owned()), value.to_owned());
        if old_value.as_deref() == Some(value) {
            return Ok(None);
        }
        Ok(Some(StorageChange::Set {
            key: key.to_owned(),
            old_value,
            new_value: value.to_owned(),
        }))
    }

    fn storage_remove(
        &self,
        kind: StorageKind,
        origin: &crate::protocol::StorageKey,
        _url: &str,
        key: &str,
        _source: FrameId,
    ) -> Option<StorageChange> {
        let mut storage = self.storage.lock().unwrap_or_else(PoisonError::into_inner);
        let old_value = storage.remove(&(kind, origin.clone(), key.to_owned()))?;
        Some(StorageChange::Remove {
            key: key.to_owned(),
            old_value,
        })
    }

    fn storage_clear(
        &self,
        kind: StorageKind,
        origin: &crate::protocol::StorageKey,
        _url: &str,
        _source: FrameId,
    ) -> Option<StorageChange> {
        let mut storage = self.storage.lock().unwrap_or_else(PoisonError::into_inner);
        let keys: Vec<(StorageKind, crate::protocol::StorageKey, String)> = storage
            .keys()
            .filter(|(key_kind, key_origin, _)| *key_kind == kind && key_origin == origin)
            .cloned()
            .collect();
        if keys.is_empty() {
            return None;
        }
        for key in &keys {
            storage.remove(key);
        }
        Some(StorageChange::Clear)
    }

    fn remote_session_get(
        &self,
        _window: crate::protocol::WindowId,
        _origin: &crate::protocol::StorageKey,
        _key: &str,
    ) -> Option<String> {
        None
    }

    fn cookies_for(&self, _url: &Url, _partition_key: Option<&str>) -> String {
        String::new()
    }

    fn set_cookie(&self, _value: &str, _url: &Url, _partition_key: Option<&str>) {}

    fn cookie_store_records(
        &self,
        _url: &Url,
        _partition_key: Option<&str>,
    ) -> Vec<crate::protocol::ScriptCookie> {
        Vec::new()
    }

    fn cookie_store_store(
        &self,
        _write: &net::ScriptCookieWrite,
        _url: &Url,
        _partition_key: Option<&str>,
    ) {
    }

    fn create_object_url(
        &self,
        scope: u64,
        origin: &crate::protocol::SerializedOrigin,
        contents: Vec<u8>,
        content_type: String,
    ) -> Option<String> {
        let origin = match origin {
            crate::protocol::SerializedOrigin::Tuple(origin) => Some(origin.clone()),
            crate::protocol::SerializedOrigin::Opaque => None,
        };
        self.object_urls
            .create((), scope, origin, contents, content_type)
            .ok()
    }

    fn resolve_object_url(
        &self,
        scope: u64,
        origin: &crate::protocol::SerializedOrigin,
        url: &str,
    ) -> Option<crate::protocol::BlobRecord> {
        let origin = match origin {
            crate::protocol::SerializedOrigin::Tuple(origin) => Some(origin),
            crate::protocol::SerializedOrigin::Opaque => None,
        };
        self.object_urls.resolve((), scope, origin, url)
    }

    fn revoke_object_url(&self, scope: u64, origin: &crate::protocol::SerializedOrigin, url: &str) {
        let origin = match origin {
            crate::protocol::SerializedOrigin::Tuple(origin) => Some(origin),
            crate::protocol::SerializedOrigin::Opaque => None,
        };
        self.object_urls.revoke((), scope, origin, url);
    }

    fn unload_object_urls(&self, scope: u64) {
        self.object_urls.unload_scope((), scope);
    }
}

impl BrowsingContextHost for NullServices {
    fn user_prompt(
        &self,
        frame: FrameId,
        kind: crate::protocol::PromptKind,
        message: &str,
        default_value: Option<&str>,
    ) -> crate::protocol::PromptOutcome {
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
        if kind == crate::protocol::PromptKind::BeforeUnload {
            self.before_unload_prompts
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(frame);
            if let Some(outcome) = self
                .before_unload_outcome
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
            {
                return outcome;
            }
        }
        crate::protocol::NoBrowsingContextHost.user_prompt(frame, kind, message, default_value)
    }

    fn window_open(
        &self,
        _url: Option<&Url>,
        _target: &crate::protocol::TargetName,
        _opener: crate::protocol::OpenerPolicy,
        _source: &crate::protocol::NavigationSource,
        _payload: &crate::protocol::NavigationPayload,
    ) -> Option<crate::protocol::OpenedWindow> {
        let local = self
            .local_window
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()?;
        Some(crate::protocol::OpenedWindow {
            id: local.tab.id?,
            local: Some(local),
        })
    }

    fn for_assignment(
        &self,
        _assignment: u64,
    ) -> Option<std::sync::Arc<dyn crate::protocol::BrowserServices>> {
        Some(std::sync::Arc::new(Self::default()))
    }

    fn opens_window_as_tab(&self) -> bool {
        crate::protocol::NoBrowsingContextHost.opens_window_as_tab()
    }

    fn frame_created(
        &self,
        frame: FrameId,
        parent: FrameId,
        kind: crate::protocol::FrameKind,
        sandbox: crate::protocol::SandboxFlags,
    ) {
        crate::protocol::NoBrowsingContextHost.frame_created(frame, parent, kind, sandbox);
    }

    fn frame_destroyed(&self, frame: FrameId) {
        crate::protocol::NoBrowsingContextHost.frame_destroyed(frame);
    }

    fn navigate_named(
        &self,
        _name: &crate::protocol::ContextName,
        _url: Option<&Url>,
        _opener: crate::protocol::OpenerPolicy,
        _source: &crate::protocol::NavigationSource,
        _payload: &crate::protocol::NavigationPayload,
    ) -> Option<crate::protocol::WindowId> {
        None
    }

    fn navigate_top_level(&self, url: &Url, source: &crate::protocol::NavigationSource) -> bool {
        crate::protocol::NoBrowsingContextHost.navigate_top_level(url, source)
    }

    fn set_window_name(&self, _change: crate::protocol::NameChange) {}

    fn window_close(&self, _window: crate::protocol::WindowId) {}

    fn window_opener(&self) -> Option<crate::protocol::WindowId> {
        None
    }

    fn window_post_message(
        &self,
        _window: crate::protocol::WindowId,
        _message: crate::protocol::PostedMessage,
    ) {
    }
}

impl MessagingHost for NullServices {
    fn broadcast_post(
        &self,
        _origin: &crate::protocol::StorageKey,
        _name: &str,
        _payload: &str,
        _channel: u64,
    ) {
    }
}

impl crate::protocol::ExtensionHost for NullServices {
    fn extension_call(
        &self,
        _context: crate::ExtensionContext,
        _frame: FrameId,
        _call: crate::ExtensionApiCall,
    ) -> crate::ExtensionApiReply {
        crate::ExtensionApiReply::Error {
            message: "extension APIs are unavailable".to_owned(),
        }
    }

    fn document_content_scripts(
        &self,
        _frame: FrameId,
        _url: &url::Url,
    ) -> Vec<crate::ContentScriptInjection> {
        Vec::new()
    }
}

impl ServiceWorkerHost for NullServices {
    fn register_service_worker(
        &self,
        _frame: FrameId,
        _script_url: &str,
        _scope: Option<&str>,
        _worker_type: WorkerType,
        _update_via_cache: UpdateViaCache,
        _client_url: &str,
    ) -> Result<ServiceWorkerOutcome, JobError> {
        Err(JobError::NotFound)
    }

    fn service_worker_registration(
        &self,
        _frame: FrameId,
        _client_url: &str,
    ) -> Option<RegistrationSnapshot> {
        None
    }

    fn service_worker_registrations(
        &self,
        _frame: FrameId,
        _client_url: &str,
    ) -> Vec<RegistrationSnapshot> {
        Vec::new()
    }

    fn update_service_worker(
        &self,
        _frame: FrameId,
        _scope: &str,
        _client_url: &str,
    ) -> Result<u64, JobError> {
        Err(JobError::NotFound)
    }

    fn unregister_service_worker(
        &self,
        _frame: FrameId,
        _scope: &str,
        _client_url: &str,
    ) -> Result<u64, JobError> {
        Err(JobError::NotFound)
    }

    fn post_service_worker_message(
        &self,
        _frame: FrameId,
        _scope: &str,
        _data: &str,
        _client_url: &str,
    ) -> bool {
        false
    }

    fn skip_service_worker_waiting(&self, _worker: u64) {}

    fn post_client_message(&self, _worker: u64, _client: &ClientId, _data: &str) {}

    fn service_worker_script_loaded(&self, worker: u64, loaded: bool) {
        self.service_worker_events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(ServiceWorkerHostEvent::ScriptLoaded { worker, loaded });
    }

    fn service_worker_install_finished(&self, worker: u64, success: bool) {
        self.service_worker_events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(ServiceWorkerHostEvent::InstallFinished { worker, success });
    }

    fn service_worker_activate_finished(&self, worker: u64) {
        self.service_worker_events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(ServiceWorkerHostEvent::ActivateFinished { worker });
    }

    fn service_worker_worker_stopped(&self, worker: u64) {
        self.service_worker_events
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(ServiceWorkerHostEvent::Stopped { worker });
    }

    fn service_worker_extension_dispatched(&self, _worker: u64) {}
}
