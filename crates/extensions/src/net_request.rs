// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest

use serde::{Deserialize, Serialize};

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-ResourceType
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u16)]
pub enum ResourceType {
    MainFrame = 0,
    SubFrame = 1,
    Stylesheet = 2,
    Script = 3,
    Image = 4,
    Font = 5,
    Object = 6,
    XmlHttpRequest = 7,
    Ping = 8,
    CspReport = 9,
    Media = 10,
    WebSocket = 11,
    WebTransport = 12,
    WebBundle = 13,
    Other = 14,
}

impl ResourceType {
    pub const ALL: [Self; 15] = [
        Self::MainFrame,
        Self::SubFrame,
        Self::Stylesheet,
        Self::Script,
        Self::Image,
        Self::Font,
        Self::Object,
        Self::XmlHttpRequest,
        Self::Ping,
        Self::CspReport,
        Self::Media,
        Self::WebSocket,
        Self::WebTransport,
        Self::WebBundle,
        Self::Other,
    ];

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "main_frame" => Self::MainFrame,
            "sub_frame" => Self::SubFrame,
            "stylesheet" => Self::Stylesheet,
            "script" => Self::Script,
            "image" => Self::Image,
            "font" => Self::Font,
            "object" => Self::Object,
            "xmlhttprequest" => Self::XmlHttpRequest,
            "ping" => Self::Ping,
            "csp_report" => Self::CspReport,
            "media" => Self::Media,
            "websocket" => Self::WebSocket,
            "webtransport" => Self::WebTransport,
            "webbundle" => Self::WebBundle,
            "other" => Self::Other,
            _ => return None,
        })
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MainFrame => "main_frame",
            Self::SubFrame => "sub_frame",
            Self::Stylesheet => "stylesheet",
            Self::Script => "script",
            Self::Image => "image",
            Self::Font => "font",
            Self::Object => "object",
            Self::XmlHttpRequest => "xmlhttprequest",
            Self::Ping => "ping",
            Self::CspReport => "csp_report",
            Self::Media => "media",
            Self::WebSocket => "websocket",
            Self::WebTransport => "webtransport",
            Self::WebBundle => "webbundle",
            Self::Other => "other",
        }
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-RequestMethod
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u16)]
pub enum Method {
    // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#type-RequestMethod — non-http is an engine-internal value for requests with no HTTP method; the API never accepts it
    NonHttp = 0,
    Connect = 1,
    Delete = 2,
    Get = 3,
    Head = 4,
    Options = 5,
    Patch = 6,
    Post = 7,
    Put = 8,
    Other = 9,
}

impl Method {
    pub const ALL: [Self; 10] = [
        Self::NonHttp,
        Self::Connect,
        Self::Delete,
        Self::Get,
        Self::Head,
        Self::Options,
        Self::Patch,
        Self::Post,
        Self::Put,
        Self::Other,
    ];

    #[must_use]
    pub fn from_http_name(name: &str) -> Self {
        match name.to_ascii_uppercase().as_str() {
            "CONNECT" => Self::Connect,
            "DELETE" => Self::Delete,
            "GET" => Self::Get,
            "HEAD" => Self::Head,
            "OPTIONS" => Self::Options,
            "PATCH" => Self::Patch,
            "POST" => Self::Post,
            "PUT" => Self::Put,
            _ => Self::Other,
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "connect" => Self::Connect,
            "delete" => Self::Delete,
            "get" => Self::Get,
            "head" => Self::Head,
            "options" => Self::Options,
            "patch" => Self::Patch,
            "post" => Self::Post,
            "put" => Self::Put,
            "other" => Self::Other,
            _ => return None,
        })
    }

    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NonHttp => "non-http",
            Self::Connect => "connect",
            Self::Delete => "delete",
            Self::Get => "get",
            Self::Head => "head",
            Self::Options => "options",
            Self::Patch => "patch",
            Self::Post => "post",
            Self::Put => "put",
            Self::Other => "other",
        }
    }
}
