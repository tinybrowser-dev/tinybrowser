// https://source.chromium.org/chromium/chromium/src/+/main:mojo/public/cpp/bindings/README.md — the reply type is part of the request's definition, so a caller cannot pair a command with the wrong answer.

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use renderer::{EntryId, FrameId, RemoteValue, TabError};

use super::RgbaSize;

pub trait RendererRequest: Into<Command> {
    type Reply: Serialize + DeserializeOwned;
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExecuteScript {
    pub frame: FrameId,
    pub source: renderer::ScriptSource,
    pub timeout_ms: Option<u64>,
}

// https://developer.chrome.com/docs/extensions/reference/api/scripting#method-insertCSS — the browser names the insertion so a later removeCSS from any target frame can withdraw it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct InsertContentCss {
    pub frame: FrameId,
    pub id: u64,
    pub css: String,
    pub origin: ::extensions::StyleOrigin,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RemoveContentCss {
    pub frame: FrameId,
    pub id: u64,
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — an inspector reaches an extension worker by the browser's worker id, which has no frame
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExecuteServiceWorkerScript {
    pub worker: u64,
    pub source: renderer::ScriptSource,
    pub timeout_ms: Option<u64>,
}

// https://tc39.es/ecma262/#sec-tostring
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Evaluate {
    pub frame: FrameId,
    pub source: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Screenshot {
    pub frame: FrameId,
    pub request: renderer::ScreenshotRequest,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum Screencast {
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast
    Start {
        options: renderer::ScreencastOptions,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-stopScreencast
    Stop,
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-screencastFrameAck
    FrameAck {
        session_id: u64,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Render {
    pub frame: FrameId,
    pub request: renderer::ScreenshotRequest,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DocumentGeneration {
    pub frame: FrameId,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WaitForJs {
    pub id: u64,
    pub frame: FrameId,
    pub source: renderer::ScriptSource,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CancelWait {
    pub id: u64,
}

// https://html.spec.whatwg.org/multipage/web-messaging.html#window-post-message-steps
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WindowMessage {
    pub message: renderer::PostedMessage,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryTraverse {
    pub url: String,
    pub history: renderer::HistorySnapshot,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate-to-a-fragment
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NavigateFragment {
    pub url: String,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#apply-the-history-step
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryTraverseFrame {
    pub frame: FrameId,
    pub entry: EntryId,
    pub url: String,
    pub history: renderer::HistorySnapshot,
    pub same_document: bool,
    pub reload: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryEvicted {
    pub entries: Vec<EntryId>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SetHistory {
    pub frame: FrameId,
    pub history: renderer::HistorySnapshot,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#stop-document-loading
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct StopLoading {
    pub frame: FrameId,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PromptToUnload {
    pub frame: FrameId,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NavigateFrame {
    pub frame: FrameId,
    pub url: String,
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-addScriptToEvaluateOnNewDocument
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AddInitScript {
    pub id: u64,
    pub source: Box<renderer::ScriptSource>,
    pub timing: renderer::ScriptInstallTiming,
}

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AddBinding {
    pub name: String,
    pub timing: renderer::ScriptInstallTiming,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RemoveInitScript {
    pub id: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SetViewport {
    pub frame: FrameId,
    pub viewport: renderer::Viewport,
}

// https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setUserAgentOverride
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SetIdentity {
    pub identity: Box<net::ValidIdentity>,
}

// https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setTimezoneOverride
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SetTimeZone {
    pub time_zone: renderer::Override<renderer::TimeZone>,
}

// https://tc39.es/ecma262/#sec-math.random
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReseedRandom {
    pub seed: u64,
}

// https://w3c.github.io/webdriver-bidi/#module-emulation
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SetEmulation {
    pub emulation: Box<renderer::Emulation>,
}

// https://html.spec.whatwg.org/multipage/interaction.html#system-visibility-state
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SetPageState {
    pub state: renderer::PageState,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ContentSize {
    pub frame: FrameId,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DocumentState {
    pub frame: FrameId,
}

// https://html.spec.whatwg.org/multipage/webappapis.html#event-loops
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ScheduleState;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Dom {
    pub frame: FrameId,
    pub request: renderer::DomRequest,
}

// https://html.spec.whatwg.org/multipage/input.html#common-input-element-apis:show-the-picker,-if-applicable
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CancelFilePicker {
    pub frame: FrameId,
    pub picker: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Command {
    ExecuteScript(ExecuteScript),
    InsertContentCss(InsertContentCss),
    RemoveContentCss(RemoveContentCss),
    ExecuteServiceWorkerScript(ExecuteServiceWorkerScript),
    Evaluate(Evaluate),
    Screenshot(Screenshot),
    Screencast(Screencast),
    Render(Render),
    DocumentGeneration(DocumentGeneration),
    WaitForJs(WaitForJs),
    CancelWait(CancelWait),
    WindowMessage(WindowMessage),
    HistoryTraverse(HistoryTraverse),
    NavigateFragment(NavigateFragment),
    HistoryTraverseFrame(HistoryTraverseFrame),
    HistoryEvicted(HistoryEvicted),
    SetHistory(SetHistory),
    StopLoading(StopLoading),
    PromptToUnload(PromptToUnload),
    NavigateFrame(NavigateFrame),
    AddInitScript(AddInitScript),
    AddBinding(AddBinding),
    RemoveInitScript(RemoveInitScript),
    SetViewport(SetViewport),
    SetIdentity(SetIdentity),
    SetTimeZone(SetTimeZone),
    ReseedRandom(ReseedRandom),
    SetEmulation(SetEmulation),
    SetPageState(SetPageState),
    ContentSize(ContentSize),
    DocumentState(DocumentState),
    ScheduleState(ScheduleState),
    Dom(Dom),
    CancelFilePicker(CancelFilePicker),
}

macro_rules! renderer_requests {
    ($($request:ident => $reply:ty;)*) => {
        $(
            impl From<$request> for Command {
                fn from(request: $request) -> Self {
                    Self::$request(request)
                }
            }

            impl RendererRequest for $request {
                type Reply = $reply;
            }
        )*
    };
}

renderer_requests! {
    ExecuteScript => RemoteValue;
    InsertContentCss => ();
    RemoveContentCss => ();
    ExecuteServiceWorkerScript => RemoteValue;
    Evaluate => String;
    Screenshot => u32;
    Screencast => ();
    Render => RgbaSize;
    DocumentGeneration => u64;
    WaitForJs => ();
    CancelWait => ();
    WindowMessage => ();
    HistoryTraverse => ();
    NavigateFragment => ();
    HistoryTraverseFrame => ();
    HistoryEvicted => ();
    SetHistory => ();
    StopLoading => ();
    PromptToUnload => renderer::protocol::UnloadCheck;
    NavigateFrame => ();
    AddInitScript => ();
    AddBinding => ();
    RemoveInitScript => ();
    SetViewport => ();
    SetIdentity => ();
    SetTimeZone => ();
    ReseedRandom => ();
    SetEmulation => ();
    SetPageState => ();
    ContentSize => (f32, f32);
    DocumentState => renderer::DocumentLoadState;
    ScheduleState => renderer::ScheduleState;
    Dom => renderer::DomReply;
    CancelFilePicker => ();
}

// https://source.chromium.org/chromium/chromium/src/+/main:mojo/public/cpp/bindings/lib/message.cc — the envelope carries the reply as bytes; only the caller, which knows the request, decodes them.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ReplyPayload(#[serde(with = "net::wire_bytes::vec_u8")] Vec<u8>);

impl ReplyPayload {
    pub(crate) fn reply<R: RendererRequest>(result: &Result<R::Reply, TabError>) -> Self {
        Self::encode(result)
    }

    pub(crate) fn unit(result: &Result<(), TabError>) -> Self {
        Self::encode(result)
    }

    pub(crate) fn error(error: TabError) -> Self {
        Self::encode(&Err::<(), TabError>(error))
    }

    fn encode<T: Serialize>(result: &Result<T, TabError>) -> Self {
        match postcard::to_allocvec(result) {
            Ok(bytes) => Self(bytes),
            Err(error) => Self(
                postcard::to_allocvec(&Err::<(), TabError>(TabError::ProtocolMismatch {
                    message: format!("reply did not encode: {error}"),
                }))
                .unwrap_or_default(),
            ),
        }
    }

    pub(crate) fn decode<R: RendererRequest>(
        &self,
    ) -> Result<Result<R::Reply, TabError>, ReplyMismatch> {
        self.decode_as::<R::Reply>()
    }

    pub(crate) fn decode_unit(&self) -> Result<Result<(), TabError>, ReplyMismatch> {
        self.decode_as::<()>()
    }

    fn decode_as<T: DeserializeOwned>(&self) -> Result<Result<T, TabError>, ReplyMismatch> {
        let mismatch = |detail: String| ReplyMismatch {
            message: format!(
                "reply did not decode as {}: {detail}",
                std::any::type_name::<T>()
            ),
        };
        match postcard::take_from_bytes::<Result<T, TabError>>(&self.0) {
            Ok((result, [])) => Ok(result),
            Ok((_, trailing)) => Err(mismatch(format!("{} trailing bytes", trailing.len()))),
            Err(error) => Err(mismatch(error.to_string())),
        }
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:content/browser/bad_message.h — a reply that does not match its request is a renderer protocol violation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReplyMismatch {
    pub message: String,
}

impl From<ReplyMismatch> for TabError {
    fn from(ReplyMismatch { message }: ReplyMismatch) -> Self {
        Self::ProtocolMismatch { message }
    }
}

#[cfg(test)]
mod tests {
    use renderer::TabError;

    use super::{ContentSize, DocumentGeneration, Evaluate, ReplyPayload};

    #[test]
    fn a_reply_decodes_as_its_request_reply() {
        let payload = ReplyPayload::reply::<ContentSize>(&Ok((800.0, 600.0)));
        assert_eq!(payload.decode::<ContentSize>(), Ok(Ok((800.0, 600.0))));
    }

    #[test]
    fn an_error_decodes_for_any_request() {
        let payload = ReplyPayload::error(TabError::ActorStopped);
        assert_eq!(
            payload.decode::<Evaluate>(),
            Ok(Err(TabError::ActorStopped))
        );
        assert_eq!(
            payload.decode::<ContentSize>(),
            Ok(Err(TabError::ActorStopped))
        );
        assert_eq!(payload.decode_unit(), Ok(Err(TabError::ActorStopped)));
    }

    #[test]
    fn a_reply_for_another_request_is_a_mismatch() {
        let payload = ReplyPayload::reply::<Evaluate>(&Ok("text".to_owned()));
        assert!(payload.decode::<ContentSize>().is_err());
        let generation = ReplyPayload::reply::<DocumentGeneration>(&Ok(7));
        assert!(generation.decode_unit().is_err());
    }
}
