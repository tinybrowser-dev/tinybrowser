use renderer::{
    FrameId, NavigationPayload, NavigationSource, OpenerPolicy, PostedMessage, TargetName, WindowId,
};
use serde::{Deserialize, Serialize};
use url::Url;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WindowOpen {
    pub url: Option<Url>,
    // https://html.spec.whatwg.org/multipage/document-sequences.html#the-rules-for-choosing-a-navigable
    pub target: TargetName,
    pub opener: OpenerPolicy,
    // https://w3c.github.io/webappsec-fetch-metadata/#abstract-opdef-set-site
    // https://w3c.github.io/webappsec-referrer-policy/#determine-requests-referrer
    // https://html.spec.whatwg.org/multipage/browsers.html#sandboxing
    pub source: NavigationSource,
    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#submit-as-entity-body
    pub payload: NavigationPayload,
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-name
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WindowName {
    pub change: renderer::NameChange,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct NavigateNamed {
    pub name: renderer::ContextName,
    pub url: Option<Url>,
    pub opener: OpenerPolicy,
    pub source: NavigationSource,
    pub payload: NavigationPayload,
}

// https://html.spec.whatwg.org/multipage/browsers.html#determining-the-creation-sandboxing-flags
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FrameCreated {
    pub frame: FrameId,
    pub parent: FrameId,
    pub sandbox: renderer::SandboxFlags,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FrameDestroyed {
    pub frame: FrameId,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WindowClose {
    pub window: WindowId,
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-window-closed
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WindowClosed {
    pub window: WindowId,
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-opener
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Opener;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DisownOpener;

// https://html.spec.whatwg.org/multipage/browsers.html#one-permitted-sandboxed-navigator
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Creator;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WindowMessage {
    pub window: WindowId,
    pub message: PostedMessage,
}

// https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#simple-dialogs
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct UserPrompt {
    pub frame: FrameId,
    pub kind: renderer::PromptKind,
    pub message: String,
    pub default_value: Option<String>,
}
