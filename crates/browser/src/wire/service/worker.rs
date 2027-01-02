use renderer::{ExecutionTarget, FrameId};
use serde::{Deserialize, Serialize};

// https://w3c.github.io/ServiceWorker/#navigator-service-worker-register
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Register {
    pub client: ExecutionTarget,
    pub script_url: String,
    pub scope: Option<String>,
    pub worker_type: service_workers::WorkerType,
    pub update_via_cache: service_workers::UpdateViaCache,
    pub client_url: String,
}

// https://w3c.github.io/ServiceWorker/#navigator-service-worker-getRegistration
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GetRegistration {
    pub client: ExecutionTarget,
    pub client_url: String,
}

// https://w3c.github.io/ServiceWorker/#navigator-service-worker-getRegistrations
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GetRegistrations {
    pub client: ExecutionTarget,
    pub client_url: String,
}

// https://w3c.github.io/ServiceWorker/#navigator-service-worker-update
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Update {
    pub client: ExecutionTarget,
    pub scope: String,
    pub client_url: String,
}

// https://w3c.github.io/ServiceWorker/#navigator-service-worker-unregister
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Unregister {
    pub client: ExecutionTarget,
    pub scope: String,
    pub client_url: String,
}

// https://w3c.github.io/ServiceWorker/#service-worker-postmessage
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PostMessage {
    pub client: ExecutionTarget,
    pub scope: String,
    pub data: String,
    pub client_url: String,
    pub ports: Vec<String>,
    pub worker_id: Option<u64>,
}

// https://html.spec.whatwg.org/multipage/web-messaging.html#messageport
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PortRegister {
    pub client: ExecutionTarget,
    pub client_url: String,
    pub endpoint: Option<u64>,
}

// https://html.spec.whatwg.org/multipage/web-messaging.html#messageport
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkerPortRegister {
    pub worker: u64,
    pub client: service_workers::ClientId,
    pub endpoint: Option<u64>,
}

// https://html.spec.whatwg.org/multipage/web-messaging.html#messageport
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PortPost {
    pub token: String,
    pub data: String,
}

// https://w3c.github.io/ServiceWorker/#service-worker-global-scope-skipwaiting
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SkipWaiting {
    pub worker: u64,
}

// https://w3c.github.io/ServiceWorker/#client-postmessage
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClientMessage {
    pub worker: u64,
    pub client: service_workers::ClientId,
    pub data: String,
    pub ports: Vec<String>,
}

// https://w3c.github.io/ServiceWorker/#update-algorithm — step 8
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScriptLoaded {
    pub worker: u64,
    pub loaded: Result<(), service_workers::JobError>,
}

// https://w3c.github.io/ServiceWorker/#installation-algorithm — steps 10-21
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InstallFinished {
    pub worker: u64,
    pub success: bool,
}

// https://w3c.github.io/ServiceWorker/#activation-algorithm — step 11
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ActivateFinished {
    pub worker: u64,
}

// https://w3c.github.io/ServiceWorker/#terminate-service-worker-algorithm
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkerStopped {
    pub worker: u64,
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — the renderer reports that a queued extension task reached the worker, and the browser restarts the idle timer then
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExtensionEventDispatched {
    pub worker: u64,
}

// https://w3c.github.io/ServiceWorker/#service-worker-client-concept
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClientCreated {
    pub frame: FrameId,
    pub client_url: String,
    pub frame_type: String,
    pub focused: bool,
    pub visibility_state: String,
}

// https://w3c.github.io/ServiceWorker/#clients-matchall
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Clients {
    pub worker: u64,
    pub include_uncontrolled: bool,
    pub client_type: Option<String>,
}

// https://w3c.github.io/ServiceWorker/#service-worker-client-concept
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkerClientCreated {
    pub client: ExecutionTarget,
    pub client_url: String,
    pub client_type: String,
}

// https://w3c.github.io/ServiceWorker/#clients-claim-algorithm
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Claim {
    pub worker: u64,
}

// https://html.spec.whatwg.org/multipage/interaction.html#dom-window-focus
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FocusFrame {
    pub frame: FrameId,
}
