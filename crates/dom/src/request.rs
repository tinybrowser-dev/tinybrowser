pub use bytes::Bytes;
pub use http::{self, HeaderMap, Method};
use serde::{
    Serialize,
    ser::{SerializeSeq, SerializeTuple},
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::{ops::Deref, path::PathBuf};
pub use url::Url;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResponseInfo {
    // https://html.spec.whatwg.org/multipage/canvas.html#the-image-argument
    pub origin_clean: bool,
    // https://drafts.csswg.org/css-syntax-3/#protocol-encoding
    pub charset: Option<&'static encoding_rs::Encoding>,
}

// https://html.spec.whatwg.org/multipage/urls-and-fetching.html#cors-settings-attributes
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CorsSetting {
    Anonymous,
    UseCredentials,
}

impl CorsSetting {
    #[must_use]
    pub fn parse(value: &str) -> Self {
        if value.eq_ignore_ascii_case("use-credentials") {
            Self::UseCredentials
        } else {
            Self::Anonymous
        }
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#dom-crossorigin
    #[must_use]
    pub fn keyword(self) -> &'static str {
        match self {
            Self::Anonymous => "anonymous",
            Self::UseCredentials => "use-credentials",
        }
    }
}

// https://html.spec.whatwg.org/multipage/urls-and-fetching.html#referrer-policy-attribute
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReferrerPolicy {
    NoReferrer,
    NoReferrerWhenDowngrade,
    Origin,
    OriginWhenCrossOrigin,
    SameOrigin,
    StrictOrigin,
    StrictOriginWhenCrossOrigin,
    UnsafeUrl,
}

impl ReferrerPolicy {
    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        let keyword = value;
        let policy = if keyword.eq_ignore_ascii_case("no-referrer") {
            Self::NoReferrer
        } else if keyword.eq_ignore_ascii_case("no-referrer-when-downgrade") {
            Self::NoReferrerWhenDowngrade
        } else if keyword.eq_ignore_ascii_case("origin") {
            Self::Origin
        } else if keyword.eq_ignore_ascii_case("origin-when-cross-origin") {
            Self::OriginWhenCrossOrigin
        } else if keyword.eq_ignore_ascii_case("same-origin") {
            Self::SameOrigin
        } else if keyword.eq_ignore_ascii_case("strict-origin") {
            Self::StrictOrigin
        } else if keyword.eq_ignore_ascii_case("strict-origin-when-cross-origin") {
            Self::StrictOriginWhenCrossOrigin
        } else if keyword.eq_ignore_ascii_case("unsafe-url") {
            Self::UnsafeUrl
        } else {
            return None;
        };
        Some(policy)
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#dom-referrerpolicy
    #[must_use]
    pub fn keyword(self) -> &'static str {
        match self {
            Self::NoReferrer => "no-referrer",
            Self::NoReferrerWhenDowngrade => "no-referrer-when-downgrade",
            Self::Origin => "origin",
            Self::OriginWhenCrossOrigin => "origin-when-cross-origin",
            Self::SameOrigin => "same-origin",
            Self::StrictOrigin => "strict-origin",
            Self::StrictOriginWhenCrossOrigin => "strict-origin-when-cross-origin",
            Self::UnsafeUrl => "unsafe-url",
        }
    }
}

#[non_exhaustive]
#[derive(Debug, Clone)]
// https://fetch.spec.whatwg.org/#requests
pub struct Request {
    pub url: Url,
    pub method: Method,
    pub content_type: Option<String>,
    pub headers: HeaderMap,
    pub body: Body,
    pub signal: Option<AbortSignal>,
    // https://fetch.spec.whatwg.org/#concept-request-destination
    pub kind: RequestKind,
    // https://fetch.spec.whatwg.org/#concept-request-client
    pub node: Option<crate::node_id::NodeId>,
    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#cors-settings-attributes
    pub crossorigin: Option<CorsSetting>,
    // https://fetch.spec.whatwg.org/#concept-request-integrity-metadata
    pub integrity: Option<String>,
    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#referrer-policy-attribute
    pub referrer_policy: Option<ReferrerPolicy>,
    pub style_sheet: Option<Url>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RequestKind {
    #[default]
    Other,
    Stylesheet,
    Image,
    Font,
    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-object-element
    Object,
}

impl Request {
    #[must_use]
    pub fn get(url: Url) -> Self {
        Self {
            url,
            method: Method::GET,
            content_type: None,
            headers: HeaderMap::new(),
            body: Body::Empty,
            signal: None,
            kind: RequestKind::Other,
            node: None,
            crossorigin: None,
            integrity: None,
            referrer_policy: None,
            style_sheet: None,
        }
    }

    #[must_use]
    pub fn signal(mut self, signal: AbortSignal) -> Self {
        self.signal = Some(signal);
        self
    }

    #[must_use]
    pub fn kind(mut self, kind: RequestKind) -> Self {
        self.kind = kind;
        self
    }

    #[must_use]
    pub fn node(mut self, node: crate::node_id::NodeId) -> Self {
        self.node = Some(node);
        self
    }

    #[must_use]
    pub fn crossorigin(mut self, value: CorsSetting) -> Self {
        self.crossorigin = Some(value);
        self
    }

    #[must_use]
    pub fn referrer_policy(mut self, value: ReferrerPolicy) -> Self {
        self.referrer_policy = Some(value);
        self
    }

    #[must_use]
    pub fn style_sheet(mut self, url: Option<Url>) -> Self {
        self.style_sheet = url;
        self
    }
}

#[derive(Debug, Clone)]
pub enum Body {
    Bytes(Bytes),
    Form(FormData),
    Empty,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct FormData(pub Vec<Entry>);
impl FormData {
    #[must_use]
    pub fn new() -> Self {
        FormData(Vec::new())
    }
}
impl Serialize for FormData {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let mut seq_serializer = serializer.serialize_seq(Some(self.len()))?;
        for entry in &self.0 {
            seq_serializer.serialize_element(entry)?;
        }
        seq_serializer.end()
    }
}
impl Deref for FormData {
    type Target = Vec<Entry>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    pub value: EntryValue,
}
impl Serialize for Entry {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let mut serializer = serializer.serialize_tuple(2)?;
        serializer.serialize_element(&self.name)?;
        match &self.value {
            EntryValue::String(s) => serializer.serialize_element(s)?,
            EntryValue::File(p) => serializer.serialize_element(p.to_str().unwrap_or_default())?,
            EntryValue::EmptyFile => serializer.serialize_element("")?,
        }
        serializer.end()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum EntryValue {
    String(String),
    File(PathBuf),
    EmptyFile,
}
impl AsRef<str> for EntryValue {
    fn as_ref(&self) -> &str {
        match self {
            EntryValue::String(s) => s,
            EntryValue::File(p) => p.to_str().unwrap_or_default(),
            EntryValue::EmptyFile => "",
        }
    }
}

impl From<&str> for EntryValue {
    fn from(value: &str) -> Self {
        EntryValue::String(value.to_string())
    }
}
impl From<PathBuf> for EntryValue {
    fn from(value: PathBuf) -> Self {
        EntryValue::File(value)
    }
}

/// <https://developer.mozilla.org/en-US/docs/Web/API/AbortController>
#[derive(Debug, Default)]
pub struct AbortController {
    pub signal: AbortSignal,
}

impl AbortController {
    /// <https://developer.mozilla.org/en-US/docs/Web/API/AbortController/abort>
    pub fn abort(self) {
        self.signal.0.store(true, Ordering::SeqCst);
    }
}

/// <https://developer.mozilla.org/en-US/docs/Web/API/AbortSignal>
#[derive(Debug, Default, Clone)]
pub struct AbortSignal(Arc<AtomicBool>);

impl AbortSignal {
    /// <https://developer.mozilla.org/en-US/docs/Web/API/AbortSignal/aborted>
    #[must_use]
    pub fn aborted(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}
