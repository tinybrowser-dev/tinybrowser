use std::time::Duration;

use browser::{
    BrowserHandle, DomReply, DomRequest, FrameId, FrameInfo, GotoOutcome, NavigationId, TabError,
    TabEvent, TabHandle, TabId, UserContextId,
};
use cdp_protocol as protocol;
use serde_json::Value;
use tokio::sync::mpsc;

use crate::core::files::BoxFuture;

pub(crate) const MAX_SCREENSHOT_DIM: f64 = 4096.0;

#[derive(Clone)]
pub(crate) enum Target {
    Page(TabHandle),
    Browser,
}

impl Target {
    // https://chromedevtools.github.io/devtools-protocol/tot/Target/#type-TargetInfo — a target type without the command's domain answers as if the method did not exist
    pub(crate) fn page(&self) -> Result<&TabHandle, DispatchError> {
        match self {
            Self::Page(tab) => Ok(tab),
            Self::Browser => Err(DispatchError::MethodNotFound),
        }
    }

    pub(crate) fn browser(&self) -> Result<(), DispatchError> {
        match self {
            Self::Browser => Ok(()),
            Self::Page(_) => Err(DispatchError::MethodNotFound),
        }
    }

    pub(crate) fn user_context(&self) -> UserContextId {
        match self {
            Self::Page(tab) => tab.user_context().clone(),
            Self::Browser => UserContextId::default_context(),
        }
    }
}

// https://chromedevtools.github.io/devtools-protocol/
pub(crate) struct Request {
    id: Value,
    method: String,
    session: Option<String>,
}

impl Request {
    // https://www.jsonrpc.org/specification#error_object — a message that is not a command is answered with the error value itself
    pub(crate) fn parse(text: &str) -> Result<(Self, Option<Value>), Value> {
        let message: Value = serde_json::from_str(text)
            .map_err(|error| error_reply(&Value::Null, None, -32700, error.to_string()))?;
        let id = message.get("id").cloned().unwrap_or(Value::Null);
        let Some(method) = message.get("method").and_then(Value::as_str) else {
            return Err(error_reply(&id, None, -32600, "missing method".to_owned()));
        };
        let request = Self {
            id,
            method: method.to_owned(),
            session: message
                .get("sessionId")
                .and_then(Value::as_str)
                .map(str::to_owned),
        };
        let params = message
            .get("params")
            .filter(|params| !params.is_null())
            .cloned();
        Ok((request, params))
    }

    pub(crate) fn method(&self) -> &str {
        &self.method
    }

    pub(crate) fn session(&self) -> Option<&str> {
        self.session.as_deref()
    }

    pub(crate) fn reply(&self, outcome: Result<Value, DispatchError>) -> Value {
        reply_message(&self.id, self.session.as_deref(), &self.method, outcome)
    }
}

pub(crate) type Outcome = Result<Value, DispatchError>;

pub(crate) enum DispatchResult {
    Immediate(Value),
    Evaluation {
        frame: FrameId,
        result: Value,
    },
    Deferred(BoxFuture<'static, Outcome>),
    DeferredEvaluation {
        frame: FrameId,
        outcome: BoxFuture<'static, Outcome>,
    },
}

#[expect(
    clippy::needless_pass_by_value,
    clippy::unnecessary_wraps,
    reason = "domain handlers move the constructed result struct into reply() and return Result<Value, DispatchError> uniformly"
)]
pub(crate) fn reply<M: protocol::Method>(result: M::Result) -> Outcome {
    Ok(protocol::ToValue::to_value(&result))
}

pub(crate) fn immediate<M: protocol::Method>(
    result: M::Result,
) -> Result<DispatchResult, DispatchError> {
    reply::<M>(result).map(DispatchResult::Immediate)
}

#[expect(
    clippy::needless_pass_by_value,
    clippy::unnecessary_wraps,
    reason = "domain handlers move the constructed result struct into evaluation_reply() and return Result<DispatchResult, DispatchError> uniformly"
)]
pub(crate) fn evaluation_reply<M: protocol::Method>(
    frame: FrameId,
    result: M::Result,
) -> Result<DispatchResult, DispatchError> {
    Ok(DispatchResult::Evaluation {
        frame,
        result: protocol::ToValue::to_value(&result),
    })
}

// https://chromedevtools.github.io/devtools-protocol/ — an event carries its method, its params, and the session it belongs to
pub(crate) fn push_event<E: protocol::Event>(
    messages: &mut Vec<Value>,
    session: Option<&str>,
    event: &E,
) {
    let message = protocol::EventMessage {
        method: E::METHOD.to_owned(),
        params: event,
        session_id: session.map(str::to_owned),
    };
    messages.push(protocol::ToValue::to_value(&message));
}

// https://chromedevtools.github.io/devtools-protocol/ — a reply carries the request id, the session it came on, and either a result or an error
fn reply_message(
    id: &Value,
    session: Option<&str>,
    method: &str,
    outcome: Result<Value, DispatchError>,
) -> Value {
    let reply: protocol::Reply<Value> = match outcome {
        Ok(result) => protocol::Reply::Success {
            id: id.clone(),
            result,
            session_id: session.map(str::to_owned),
        },
        Err(error) => protocol::Reply::Error {
            id: id.clone(),
            error: protocol::Error {
                code: i64::from(error.code()),
                message: error.message(method),
                data: None,
            },
            session_id: session.map(str::to_owned),
        },
    };
    envelope(&reply)
}

// https://www.jsonrpc.org/specification#error-object
fn error_reply(id: &Value, session: Option<&str>, code: i64, message: String) -> Value {
    envelope(&protocol::Reply::<Value>::Error {
        id: id.clone(),
        error: protocol::Error {
            code,
            message,
            data: None,
        },
        session_id: session.map(str::to_owned),
    })
}

// https://chromedevtools.github.io/devtools-protocol/ — a reply carries the request id, the session it came on, and either a result or an error
fn envelope<T: protocol::ToValue>(message: &T) -> Value {
    message.to_value()
}

pub(crate) fn protocol_integer<T>(value: T) -> Result<i64, DispatchError>
where
    T: TryInto<i64> + Copy + std::fmt::Display,
{
    value
        .try_into()
        .map_err(|_| DispatchError::Failed(format!("{value} does not fit a protocol integer")))
}

// https://chromedevtools.github.io/devtools-protocol/tot/Network/#event-loadingFinished — encodedDataLength is a JSON number
#[expect(
    clippy::cast_precision_loss,
    reason = "a body length is far below 2^53 bytes, where f64 stops being exact"
)]
pub(crate) fn byte_count(length: usize) -> f64 {
    length as f64
}

pub(crate) fn engine_id(value: i64, name: &str) -> Result<u64, DispatchError> {
    u64::try_from(value).map_err(|_| DispatchError::InvalidParams(name.to_owned()))
}

pub(crate) fn cdp_frame_id(tab: TabId, frame: FrameId) -> String {
    if frame == FrameId::MAIN {
        tab.to_string()
    } else {
        format!("{tab}.{}", frame.get())
    }
}

pub(crate) fn url_security_origin(url: &str) -> String {
    let Ok(url) = url::Url::parse(url) else {
        return "null".to_owned();
    };
    net::origin_url(&url.origin()).map_or_else(
        || "null".to_owned(),
        |origin| origin[..url::Position::BeforePath].to_owned(),
    )
}

// https://source.chromium.org/chromium/chromium/src/+/main:third_party/blink/renderer/core/inspector/inspector_page_agent.cc — CreateProtocolSecureContextType
pub(crate) fn secure_context_type(
    url: &str,
    insecure_ancestor: bool,
) -> protocol::page::SecureContextType {
    let Ok(url) = url::Url::parse(url) else {
        return protocol::page::SecureContextType::InsecureScheme;
    };
    if !secure_context::is_potentially_trustworthy(&url) {
        return protocol::page::SecureContextType::InsecureScheme;
    }
    if insecure_ancestor {
        return protocol::page::SecureContextType::InsecureAncestor;
    }
    if secure_context::is_localhost(&url) {
        protocol::page::SecureContextType::SecureLocalhost
    } else {
        protocol::page::SecureContextType::Secure
    }
}

// https://w3c.github.io/webappsec-secure-contexts/#is-url-trustworthy
// https://source.chromium.org/chromium/chromium/src/+/main:third_party/blink/renderer/core/inspector/inspector_page_agent.cc — the secure context mode is inherited from every ancestor frame
pub(crate) fn is_potentially_trustworthy(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|url| secure_context::is_potentially_trustworthy(&url))
}

// https://source.chromium.org/chromium/chromium/src/+/main:third_party/blink/renderer/core/inspector/inspector_page_agent.cc — a frame inherits its secure context from every ancestor frame
pub(crate) fn insecure_ancestor(frame: &FrameInfo, all: &[FrameInfo]) -> bool {
    let mut parent = frame.parent;
    while let Some(id) = parent {
        let Some(ancestor) = all.iter().find(|candidate| candidate.id == id) else {
            return false;
        };
        if !is_potentially_trustworthy(&ancestor.url) {
            return true;
        }
        parent = ancestor.parent;
    }
    false
}

// https://source.chromium.org/chromium/chromium/src/+/main:third_party/blink/renderer/core/inspector/inspector_page_agent.cc — BuildObjectForFrame passes the document URL's host to GetDomainAndRegistry
// https://source.chromium.org/chromium/chromium/src/+/main:net/base/registry_controlled_domains/registry_controlled_domain.cc — GetDomainAndRegistry reports no registry for an IP address or a host without a dot
pub(crate) fn frame_domain_and_registry(url: &str) -> String {
    let Ok(url) = url::Url::parse(url) else {
        return String::new();
    };
    let Some(url::Host::Domain(host)) = url.host() else {
        return String::new();
    };
    if !host.contains('.') {
        return String::new();
    }
    cookies::registrable_domain(host)
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#type-Frame
pub(crate) fn frame_object(
    id: &str,
    parent: Option<&str>,
    loader_id: &str,
    url: &str,
    secure_context: protocol::page::SecureContextType,
) -> protocol::page::Frame {
    protocol::page::Frame {
        id: protocol::page::FrameId(id.to_owned()),
        parent_id: parent.map(|parent| protocol::page::FrameId(parent.to_owned())),
        loader_id: protocol::network::LoaderId(loader_id.to_owned()),
        name: None,
        url: url.to_owned(),
        url_fragment: None,
        domain_and_registry: frame_domain_and_registry(url),
        security_origin: url_security_origin(url),
        security_origin_details: None,
        mime_type: "text/html".to_owned(),
        unreachable_url: None,
        ad_frame_status: None,
        secure_context_type: secure_context,
        cross_origin_isolated_context_type:
            protocol::page::CrossOriginIsolatedContextType::NotIsolated,
        gated_api_features: Vec::new(),
    }
}

pub(crate) fn isolated_world_of_handle(object_id: &str) -> Option<&str> {
    let rest = object_id.strip_prefix("iw:")?;
    let (world, _) = rest.rsplit_once(':')?;
    (!world.is_empty()).then_some(world)
}

pub(crate) async fn dom_request(
    tab: &TabHandle,
    request: DomRequest,
) -> Result<DomReply, DispatchError> {
    tab.dom(FrameId::MAIN, request)
        .await
        .map_err(|error| DispatchError::Failed(error.to_string()))
}

pub(crate) fn requested_frame(
    tab: &TabHandle,
    raw: Option<&str>,
) -> Result<FrameId, DispatchError> {
    let Some(raw) = raw else {
        return Ok(FrameId::MAIN);
    };
    let target_id = tab.id().to_string();
    if raw == target_id || raw == "main" {
        return Ok(FrameId::MAIN);
    }
    let (_, renderer_frame) = raw
        .split_once('.')
        .filter(|(target, renderer_frame)| {
            *target == target_id && !renderer_frame.is_empty() && !renderer_frame.contains('.')
        })
        .ok_or_else(|| DispatchError::Failed("invalid frameId".into()))?;
    let renderer_frame = renderer_frame
        .parse::<u64>()
        .map_err(|_| DispatchError::Failed("invalid frameId".into()))?;
    if renderer_frame == FrameId::MAIN.get() {
        return Err(DispatchError::Failed("invalid frameId".into()));
    }
    Ok(FrameId::new(renderer_frame))
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-navigate
#[derive(Default)]
pub(crate) struct AwaitedNavigation {
    pub(crate) error_text: Option<&'static str>,
    pub(crate) is_download: bool,
}

impl AwaitedNavigation {
    fn failed(error_text: &'static str) -> Self {
        Self {
            error_text: Some(error_text),
            is_download: false,
        }
    }
}

pub(crate) async fn wait_for_navigation(
    mut events: mpsc::Receiver<TabEvent>,
    awaited: NavigationId,
    timeout: Duration,
) -> AwaitedNavigation {
    let mut began = false;
    let navigation = async {
        while let Some(event) = events.recv().await {
            match event {
                TabEvent::NavigationBegan { navigation, .. } if navigation == awaited => {
                    began = true;
                }
                TabEvent::Navigated { navigation } if navigation == awaited => {
                    return AwaitedNavigation::default();
                }
                TabEvent::NavigationBecameDownload { navigation, .. } if navigation == awaited => {
                    return AwaitedNavigation {
                        error_text: Some("net::ERR_ABORTED"),
                        is_download: true,
                    };
                }
                TabEvent::NavigationFailed { navigation, reason } if navigation == awaited => {
                    return AwaitedNavigation::failed(match reason {
                        browser::NavigationFailure::Aborted => "net::ERR_ABORTED",
                        browser::NavigationFailure::ConnectionRefused => {
                            "net::ERR_CONNECTION_REFUSED"
                        }
                        browser::NavigationFailure::CertAuthorityInvalid => {
                            "net::ERR_CERT_AUTHORITY_INVALID"
                        }
                        browser::NavigationFailure::Failed => "net::ERR_FAILED",
                    });
                }
                // https://html.spec.whatwg.org/multipage/browsing-the-web.html#set-the-ongoing-navigation — a tab has one ongoing navigation, so another one's request or commit means it replaced this one
                TabEvent::NavigationRequested { navigation, .. }
                | TabEvent::Navigated { navigation }
                    if began && navigation != awaited =>
                {
                    return AwaitedNavigation::failed("net::ERR_ABORTED");
                }
                _ => {}
            }
        }
        AwaitedNavigation::failed("net::ERR_ABORTED")
    };
    rt::timeout(timeout, navigation)
        .await
        .unwrap_or_else(|_| AwaitedNavigation::failed("net::ERR_TIMED_OUT"))
}

pub(crate) async fn open_url(tab: &TabHandle, url: &str) -> Result<(), DispatchError> {
    if url.is_empty() {
        return tab
            .load_html("<!doctype html><title></title>")
            .await
            .map_err(|error| DispatchError::Failed(error.to_string()));
    }
    goto(tab, url, None).await.map(|_outcome| ())
}

pub(crate) async fn goto(
    tab: &TabHandle,
    url: &str,
    referrer: Option<&str>,
) -> Result<GotoOutcome, DispatchError> {
    tab.goto_with_referrer(url, referrer)
        .await
        .map_err(|error| match error {
            TabError::InvalidUrl { .. } => {
                DispatchError::Failed("Cannot navigate to invalid URL".to_owned())
            }
            other => DispatchError::Failed(other.to_string()),
        })
}

pub(crate) fn json_string(value: &str) -> String {
    Value::String(value.to_owned()).to_string()
}

pub(crate) const RUNTIME_CLEAR_HANDLES: &str = "host.__tb_clear_handles()";

// https://chromedevtools.github.io/devtools-protocol/tot/Target/#type-TargetInfo
pub(crate) fn target_info(
    browser: &BrowserHandle,
    id: TabId,
    browser_context_id: &str,
) -> protocol::target::TargetInfo {
    let (url, title, opener) = browser
        .tab(id)
        .ok()
        .and_then(|tab| tab.target_info())
        .map_or_else(
            || ("about:blank".into(), String::new(), None),
            |info| (info.url, info.title, info.opener),
        );
    protocol::target::TargetInfo {
        target_id: protocol::target::TargetId(id.to_string()),
        r#type: "page".to_owned(),
        title,
        url,
        attached: false,
        parent_id: None,
        opener_id: opener.map(|opener| protocol::target::TargetId(opener.to_string())),
        can_access_opener: opener.is_some(),
        opener_frame_id: None,
        parent_frame_id: None,
        browser_context_id: Some(protocol::browser::BrowserContextId(
            browser_context_id.to_owned(),
        )),
        subtype: None,
        embedder_data: None,
    }
}

pub(crate) fn target_id(raw: &str) -> Result<TabId, DispatchError> {
    let id = raw
        .parse::<u32>()
        .map_err(|_| DispatchError::InvalidParams("targetId".to_owned()))?;
    Ok(TabId::new(id))
}

#[derive(Debug)]
pub(crate) enum DispatchError {
    MethodNotFound,
    InvalidParams(String),
    BadHelperReply(&'static str),
    HelperShape {
        helper: &'static str,
        error: protocol::ParseError,
    },
    Failed(String),
    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/devtools/devtools_session.cc — kTargetClosedMessage
    TargetClosed,
}

impl From<protocol::CommandError> for DispatchError {
    fn from(error: protocol::CommandError) -> Self {
        match error {
            protocol::CommandError::MethodNotFound => Self::MethodNotFound,
            protocol::CommandError::ParamsNotObject => {
                Self::InvalidParams("params must be an object".to_owned())
            }
            protocol::CommandError::InvalidParams(error) => Self::InvalidParams(error.to_string()),
        }
    }
}

impl DispatchError {
    // https://www.jsonrpc.org/specification#error_object
    pub(crate) fn code(&self) -> i32 {
        match self {
            Self::MethodNotFound => -32601,
            Self::InvalidParams(_) => -32602,
            Self::BadHelperReply(_)
            | Self::HelperShape { .. }
            | Self::Failed(_)
            | Self::TargetClosed => -32000,
        }
    }

    pub(crate) fn message(&self, method: &str) -> String {
        match self {
            Self::MethodNotFound => format!("'{method}' wasn't found"),
            Self::InvalidParams(name) => format!("Invalid params: {name}"),
            Self::BadHelperReply(helper) => {
                format!("the {helper} helper did not return a string result")
            }
            Self::HelperShape { helper, error } => {
                format!("the {helper} helper returned a value outside the protocol: {error}")
            }
            Self::Failed(message) => message.clone(),
            Self::TargetClosed => "Inspected target navigated or closed".to_owned(),
        }
    }
}
