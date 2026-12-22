// https://fetch.spec.whatwg.org/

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
mod transport;
pub mod websocket;
mod wildcard;
pub mod wire_bytes;

pub use client::{
    Agent, AgentOptions, BasicCredentials, Body, RedirectDecision,
    RedirectGate as RequestRedirectGate, Request, RequestOverrides, Response,
    redirect_to_bodyless_get,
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
    AddressSpace, BodyDelivery, CorsMode, CorsRequest, Destination, DialFailure, DialKind,
    DialOutcome, DialRequest, ExecutionTarget, FrameId, HeaderModification,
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

pub use transport::{
    HopBudget, InvalidCa, Transport, TrustedCa, WireBody, WireRequest, WireResponse, buffered_body,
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

#[cfg(test)]
mod tests {
    use url::Url;

    #[test]
    fn an_origin_produces_its_url_or_nothing() {
        let page = Url::parse("https://a.test:8443/page").expect("URL");
        assert_eq!(
            super::origin_url(&page.origin())
                .expect("tuple origin")
                .as_str(),
            "https://a.test:8443/"
        );
        assert!(super::origin_url(&url::Origin::new_opaque()).is_none());
    }
}
