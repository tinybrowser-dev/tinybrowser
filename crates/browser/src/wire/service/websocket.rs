use renderer::WebSocketPayload;
use serde::{Deserialize, Serialize};
use url::Url;

// https://websockets.spec.whatwg.org/#concept-websocket-establish
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Open {
    pub id: renderer::WebSocketId,
    pub target: renderer::WebSocketTarget,
    pub url: Url,
    // https://fetch.spec.whatwg.org/#concept-request-origin
    pub initiator: renderer::SerializedOrigin,
    // https://www.w3.org/TR/mixed-content/#categorize-settings-object
    pub ancestor_restricts_mixed_content: bool,
    pub protocols: Vec<String>,
}

// https://websockets.spec.whatwg.org/#dom-websocket-send
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Send {
    pub id: renderer::WebSocketId,
    pub payload: WebSocketPayload,
}

// https://websockets.spec.whatwg.org/#dom-websocket-close
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Close {
    pub id: renderer::WebSocketId,
    pub code: u16,
    pub reason: String,
}

// https://websockets.spec.whatwg.org/#close-the-websocket
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cancel {
    pub id: renderer::WebSocketId,
}
