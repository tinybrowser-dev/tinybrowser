pub mod browsing;
pub mod messaging;
pub mod network;
pub mod storage;
pub mod websocket;
pub mod worker;

use renderer::{
    DialFailure, DialOutcome, ExecutionTarget, FrameId, StorageChange, StorageError, WindowId,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use super::BodyChunk;
use super::payload::{self, ReplyMismatch};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ServiceCall {
    Network(NetworkCall),
    Storage(StorageCall),
    BrowsingContext(BrowsingContextCall),
    Messaging(MessagingCall),
    WebSocket(WebSocketCall),
    Extension(Extension),
    ContentScripts(ContentScripts),
    ServiceWorker(ServiceWorkerCall),
}

// https://developer.chrome.com/docs/extensions/reference/api — the caller context and frame name the extension identity, which the browser validates.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Extension {
    pub context: ::extensions::ExtensionContext,
    pub caller: ExecutionTarget,
    pub call: ::extensions::ExtensionApiCall,
}

// https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts — the renderer asks the browser which declared scripts a document runs, naming the URL it committed for a document the browser did not commit itself.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ContentScripts {
    pub frame: FrameId,
    pub url: url::Url,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum NetworkCall {
    Dial(network::Dial),
    CancelDial(network::CancelDial),
    DialRead(network::DialRead),
    CancelStream(network::CancelStream),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum StorageCall {
    Get(storage::Get),
    Keys(storage::Keys),
    Set(storage::Set),
    Remove(storage::Remove),
    Clear(storage::Clear),
    RemoteSessionGet(storage::RemoteSessionGet),
    CookieGet(storage::CookieGet),
    CookieSet(storage::CookieSet),
    CookieStoreGet(storage::CookieStoreGet),
    CookieStoreSet(storage::CookieStoreSet),
    BlobCreate(storage::BlobCreate),
    BlobResolve(storage::BlobResolve),
    BlobRevoke(storage::BlobRevoke),
    BlobUnload(storage::BlobUnload),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum BrowsingContextCall {
    WindowOpen(browsing::WindowOpen),
    WindowName(browsing::WindowName),
    NavigateNamed(browsing::NavigateNamed),
    NavigateTopLevel(browsing::NavigateTopLevel),
    FrameCreated(browsing::FrameCreated),
    FrameDestroyed(browsing::FrameDestroyed),
    WindowClose(browsing::WindowClose),
    Opener(browsing::Opener),
    WindowMessage(browsing::WindowMessage),
    UserPrompt(browsing::UserPrompt),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum MessagingCall {
    BroadcastPost(messaging::BroadcastPost),
}

// https://websockets.spec.whatwg.org/#the-websocket-interface
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum WebSocketCall {
    Open(Box<websocket::Open>),
    Send(websocket::Send),
    Close(websocket::Close),
    Cancel(websocket::Cancel),
}

// https://w3c.github.io/ServiceWorker/#serviceworkercontainer-interface
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum ServiceWorkerCall {
    Register(worker::Register),
    GetRegistration(worker::GetRegistration),
    GetRegistrations(worker::GetRegistrations),
    Update(worker::Update),
    Unregister(worker::Unregister),
    PostMessage(worker::PostMessage),
    PortRegister(worker::PortRegister),
    WorkerPortRegister(worker::WorkerPortRegister),
    PortPost(worker::PortPost),
    SkipWaiting(worker::SkipWaiting),
    ClientMessage(worker::ClientMessage),
    ScriptLoaded(worker::ScriptLoaded),
    InstallFinished(worker::InstallFinished),
    ActivateFinished(worker::ActivateFinished),
    WorkerStopped(worker::WorkerStopped),
    ExtensionEventDispatched(worker::ExtensionEventDispatched),
    ClientCreated(worker::ClientCreated),
    Clients(worker::Clients),
    WorkerClientCreated(worker::WorkerClientCreated),
    Claim(worker::Claim),
    FocusFrame(worker::FocusFrame),
}

pub trait ServiceRequest: Into<ServiceCall> {
    type Reply: Serialize + DeserializeOwned;
}

macro_rules! service_requests {
    ($module:ident in $group:ident as $variant:ident { $($request:ident => $reply:ty,)* }) => {
        $(
            impl From<$module::$request> for ServiceCall {
                fn from(request: $module::$request) -> Self {
                    Self::$variant($group::$request(request.into()))
                }
            }

            impl ServiceRequest for $module::$request {
                type Reply = $reply;
            }
        )*
    };
}

service_requests!(network in NetworkCall as Network {
    Dial => Result<DialOutcome, DialFailure>,
    CancelDial => (),
    DialRead => Result<Option<BodyChunk>, DialFailure>,
    CancelStream => (),
});

service_requests!(storage in StorageCall as Storage {
    Get => Option<String>,
    Keys => Vec<String>,
    Set => Result<Option<StorageChange>, StorageError>,
    Remove => Option<StorageChange>,
    Clear => Option<StorageChange>,
    RemoteSessionGet => Option<String>,
    CookieGet => String,
    CookieSet => (),
    CookieStoreGet => Vec<renderer::ScriptCookie>,
    CookieStoreSet => (),
    BlobCreate => Option<String>,
    BlobResolve => Option<renderer::BlobRecord>,
    BlobRevoke => (),
    BlobUnload => (),
});

service_requests!(browsing in BrowsingContextCall as BrowsingContext {
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
    WindowOpen => Option<renderer::OpenedWindow>,
    WindowName => (),
    NavigateNamed => Option<WindowId>,
    NavigateTopLevel => (),
    FrameCreated => (),
    FrameDestroyed => (),
    WindowClose => (),
    Opener => Option<WindowId>,
    WindowMessage => (),
    UserPrompt => renderer::PromptOutcome,
});

service_requests!(messaging in MessagingCall as Messaging {
    BroadcastPost => (),
});

service_requests!(websocket in WebSocketCall as WebSocket {
    Open => (),
    Send => (),
    Close => (),
    Cancel => (),
});

service_requests!(worker in ServiceWorkerCall as ServiceWorker {
    Register => Result<renderer::ServiceWorkerOutcome, service_workers::JobError>,
    GetRegistration => Option<service_workers::RegistrationSnapshot>,
    GetRegistrations => Vec<service_workers::RegistrationSnapshot>,
    Update => Result<u64, service_workers::JobError>,
    Unregister => Result<u64, service_workers::JobError>,
    // https://w3c.github.io/ServiceWorker/#service-worker-postmessage — true when a worker received the message.
    PostMessage => bool,
    PortRegister => Option<String>,
    WorkerPortRegister => Option<String>,
    PortPost => (),
    SkipWaiting => (),
    ClientMessage => (),
    ScriptLoaded => (),
    InstallFinished => (),
    ActivateFinished => (),
    WorkerStopped => (),
    ExtensionEventDispatched => (),
    ClientCreated => Option<service_workers::RegisteredClient>,
    Clients => Vec<service_workers::ClientInfo>,
    WorkerClientCreated => Option<service_workers::RegisteredClient>,
    Claim => (),
    FocusFrame => (),
});

impl From<Extension> for ServiceCall {
    fn from(request: Extension) -> Self {
        Self::Extension(request)
    }
}

impl ServiceRequest for Extension {
    type Reply = ::extensions::ExtensionApiReply;
}

impl From<ContentScripts> for ServiceCall {
    fn from(request: ContentScripts) -> Self {
        Self::ContentScripts(request)
    }
}

impl ServiceRequest for ContentScripts {
    type Reply = Vec<::extensions::ContentScriptInjection>;
}

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/renderer_host/render_process_host_impl.cc — a call for an assignment the browser already released gets no answer from any service.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssignmentReleased;

// https://source.chromium.org/chromium/chromium/src/+/main:mojo/public/cpp/bindings/lib/message.cc — the envelope carries the reply as bytes; only the caller, which knows the call, decodes them.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ServicePayload(#[serde(with = "net::wire_bytes::vec_u8")] Vec<u8>);

impl ServicePayload {
    pub(crate) fn reply<C: ServiceRequest>(reply: &C::Reply) -> Self {
        Self(payload::encode(&Ok::<&C::Reply, AssignmentReleased>(reply)))
    }

    pub(crate) fn released() -> Self {
        Self(payload::encode(&Err::<(), AssignmentReleased>(
            AssignmentReleased,
        )))
    }

    pub(crate) fn decode<C: ServiceRequest>(
        &self,
    ) -> Result<Result<C::Reply, AssignmentReleased>, ReplyMismatch> {
        payload::decode(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::{AssignmentReleased, ServicePayload, storage};

    #[test]
    fn a_reply_decodes_as_its_call_reply() {
        let payload = ServicePayload::reply::<storage::CookieGet>(&"a=1".to_owned());
        assert_eq!(
            payload.decode::<storage::CookieGet>(),
            Ok(Ok("a=1".to_owned()))
        );
    }

    #[test]
    fn a_release_decodes_for_any_call() {
        let payload = ServicePayload::released();
        assert_eq!(
            payload.decode::<storage::CookieGet>(),
            Ok(Err(AssignmentReleased))
        );
        assert_eq!(
            payload.decode::<storage::Keys>(),
            Ok(Err(AssignmentReleased))
        );
        assert_eq!(
            payload.decode::<storage::CookieSet>(),
            Ok(Err(AssignmentReleased))
        );
    }

    #[test]
    fn a_reply_for_another_call_is_a_mismatch() {
        let payload = ServicePayload::reply::<storage::CookieGet>(&"a=1".to_owned());
        assert!(payload.decode::<storage::Keys>().is_err());
        assert!(payload.decode::<storage::CookieSet>().is_err());
    }
}
