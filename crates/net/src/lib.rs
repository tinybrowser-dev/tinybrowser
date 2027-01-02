// https://fetch.spec.whatwg.org/

mod cache;
mod client;
mod config;
pub mod cors;
pub mod csp;
mod disposition;
mod error;
pub mod fetch;
mod identity;
pub mod mime;
pub mod orb;
mod protocol;
pub mod referrer;
mod request_body;
mod transport;
pub mod websocket;
mod wildcard;
pub mod wire_bytes;

pub use cache::{CacheCleared, HttpCache};
pub use client::{
    Agent, AgentOptions, BasicCredentials, Body, RedirectDecision, Request, RequestOverrides,
    Response,
};
pub use config::{
    InvalidProxy, InvalidResolveRule, Proxy, ProxyConfig, ProxyRules, ResolveRule, SocksProxy,
    SocksVersion,
};
pub use cookies::{
    Cookie, CookieDomain, CookieFilter, CookieJar, CookieKey, CookieOp, CookieState, DirectCookie,
    InitiatorKind, MethodSafety, RedirectContext, RetrievalKind, SameSite, SameSiteCookiePolicy,
    ScriptCookieWrite, ScriptLifetime, Site, is_public_suffix, origins_same_site,
    schemeful_same_site, site, site_for_origin, unix_millis,
};
pub use csp::{CspHeaders, RedirectGate, RequestCheck, integrity_verifies};
pub use disposition::ContentDisposition;
pub use error::{NetError, TimeoutKind, TransportError};
pub use fetch::{
    AddressSpace, AncestorMixedContent, BodyDelivery, BodyPart, CorsMode, CorsRequest, Destination,
    DialFailure, DialKind, DialOutcome, DialRequest, ExecutionTarget, FrameId, HeaderModification,
    HeaderModificationOperation, ImageInitiator, MAX_RESPONSE_BODY_BYTES, Navigation,
    ReferrerRequest, RequestCache, RequestInitiator, RequestPolicy, RequestTimeout, ResponseBody,
    SandboxFlag, SandboxFlags, SerializedOrigin, StreamId, WorkerId, classify_ip,
    cross_origin_credentials,
};
pub use identity::{
    Brand, CHROME_FULL_VERSION, ClientHints, Identity, IdentitySpec, InvalidIdentity, LanguageTag,
    UserAgent, ValidIdentity,
};
pub use protocol::{
    HeaderError, HeaderMap, InvalidMethod, Method, basic_authorization, combined_header,
    combined_header_in, get_decode_split, get_decode_split_decoded, isomorphic_decode,
    isomorphic_encode, split_header_value,
};
pub use referrer::{Referrer, ReferrerClient, ReferrerPolicy, determine_referrer};
#[cfg(feature = "native")]
pub use transport::native::{NativeOptions, native_transport};
#[cfg(feature = "native")]
pub use transport::sockets::{ConnectionKey, SocketLimit, SocketSlot};

pub use request_body::{
    RequestAborted, RequestBody, RequestChunk, RequestStream, RequestStreamBody, request_stream,
};
pub use transport::{
    ConnectionScope, HopBudget, InvalidCa, NetworkPartition, Transport, TrustedCa, WireBody,
    WireRequest, WireResponse, buffered_body,
};
pub use websocket::{
    WebSocketRequest, WireWebSocket, WireWebSocketPayload, WireWebSocketReceived,
    WireWebSocketRequest,
};
pub use wildcard::wildcard_matches;

pub use web_origin::{
    EXTENSION_SCHEME, from_url as origin_from_url, parse as parse_origin,
    serialize as serialize_origin,
};

#[must_use]
pub fn origin_url(origin: &url::Origin) -> Option<url::Url> {
    let url::Origin::Tuple(..) = origin else {
        return None;
    };
    Some(url::Url::parse(&serialize_origin(origin)).expect("a tuple origin serializes as a URL"))
}

// https://www.rfc-editor.org/rfc/rfc6761#section-6.3
#[must_use]
pub fn is_local_hostname(host: &str) -> bool {
    let host = host.strip_suffix('.').unwrap_or(host);
    host.eq_ignore_ascii_case("localhost")
        || host
            .rsplit_once('.')
            .is_some_and(|(_, label)| label.eq_ignore_ascii_case("localhost"))
}

#[must_use]
pub fn about_blank() -> url::Url {
    static ABOUT_BLANK: std::sync::LazyLock<url::Url> = std::sync::LazyLock::new(|| {
        url::Url::parse("about:blank").expect("about:blank is a valid URL")
    });
    ABOUT_BLANK.clone()
}

// https://wicg.github.io/scroll-to-text-fragment/#fragment-directive-delimiter
const FRAGMENT_DIRECTIVE_DELIMITER: &str = ":~:";

// https://wicg.github.io/scroll-to-text-fragment/#remove-the-fragment-directive — an empty fragment stays, Chromium removes its "#".
#[must_use]
pub fn without_fragment_directive(mut url: url::Url) -> url::Url {
    let fragment = url
        .fragment()
        .and_then(|fragment| fragment.split_once(FRAGMENT_DIRECTIVE_DELIMITER))
        .map(|(fragment, _directive)| fragment.to_owned());
    if let Some(fragment) = fragment {
        url.set_fragment(Some(&fragment));
    }
    url
}
