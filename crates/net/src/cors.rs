// https://fetch.spec.whatwg.org/#http-cors-protocol

use std::collections::HashMap;
use std::time::{Duration, Instant};

use enumerated::Enumerated;
use http::header::{self, HeaderValue};

use crate::protocol::{HeaderMap, Method};

// https://fetch.spec.whatwg.org/#concept-request-mode
#[derive(
    Clone, Copy, Debug, Default, Hash, PartialEq, Eq, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum RequestMode {
    Navigate,
    #[default]
    NoCors,
    SameOrigin,
    Cors,
}

impl RequestMode {
    // https://fetch.spec.whatwg.org/#requestinit
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Navigate => "navigate",
            Self::NoCors => "no-cors",
            Self::SameOrigin => "same-origin",
            Self::Cors => "cors",
        }
    }
}

enumerated::enumerated! {
    // https://fetch.spec.whatwg.org/#concept-request-credentials-mode
    #[derive(Default, Hash, serde::Serialize, serde::Deserialize)]
    #[serde(rename_all = "kebab-case")]
    pub CredentialsMode {
        Omit => "omit",
        #[default]
        SameOrigin => "same-origin",
        Include => "include",
    }
}

impl CredentialsMode {
    #[must_use]
    pub fn includes(self) -> bool {
        matches!(self, Self::Include)
    }

    // https://fetch.spec.whatwg.org/#requestinit
    #[must_use]
    pub fn from_idl(value: &str) -> Option<Self> {
        Self::KEYWORDS
            .iter()
            .copied()
            .find(|mode| mode.keyword() == value)
    }
}

enumerated::enumerated! {
    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#cors-settings-attributes
    #[derive(serde::Serialize, serde::Deserialize)]
    #[serde(rename_all = "kebab-case")]
    pub CrossOrigin {
        Anonymous => "anonymous",
        UseCredentials => "use-credentials",
    }
}

impl CrossOrigin {
    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#cors-settings-attributes
    #[must_use]
    pub fn credentials(self) -> CredentialsMode {
        match self {
            Self::Anonymous => CredentialsMode::SameOrigin,
            Self::UseCredentials => CredentialsMode::Include,
        }
    }
}

// https://fetch.spec.whatwg.org/#concept-request-credentials-mode
#[must_use]
pub fn credentials_admitted(mode: CredentialsMode, cross_origin: bool) -> bool {
    match mode {
        CredentialsMode::Omit => false,
        CredentialsMode::SameOrigin => !cross_origin,
        CredentialsMode::Include => true,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CorsParameters {
    // https://fetch.spec.whatwg.org/#concept-request-mode
    pub mode: RequestMode,
    // https://fetch.spec.whatwg.org/#concept-request-credentials-mode
    pub credentials: CredentialsMode,
    // https://fetch.spec.whatwg.org/#concept-request-redirect-mode
    pub redirect: RedirectMode,
}

impl CorsParameters {
    #[must_use]
    pub fn with_origin(self, origin: url::Origin) -> CorsSettings {
        CorsSettings {
            mode: self.mode,
            credentials: self.credentials,
            redirect: self.redirect,
            origin,
        }
    }
}

// https://fetch.spec.whatwg.org/#concept-filtered-response
// https://fetch.spec.whatwg.org/#concept-internal-response
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Filtering {
    Basic,
    Cors { credentials_include: bool },
    Opaque,
    OpaqueRedirect,
}

impl Filtering {
    // https://fetch.spec.whatwg.org/#concept-response-type
    #[must_use]
    pub fn response_type(self) -> ResponseType {
        match self {
            Self::Basic => ResponseType::Basic,
            Self::Cors { .. } => ResponseType::Cors,
            Self::Opaque => ResponseType::Opaque,
            Self::OpaqueRedirect => ResponseType::OpaqueRedirect,
        }
    }

    #[must_use]
    pub fn is_opaque(self) -> bool {
        matches!(self, Self::Opaque | Self::OpaqueRedirect)
    }
}

enumerated::enumerated! {
    // https://fetch.spec.whatwg.org/#concept-request-redirect-mode
    #[derive(Default, serde::Serialize, serde::Deserialize)]
    #[serde(rename_all = "kebab-case")]
    pub RedirectMode {
        #[default]
        Follow => "follow",
        Error => "error",
        Manual => "manual",
    }
}

impl RedirectMode {
    // https://fetch.spec.whatwg.org/#requestinit
    #[must_use]
    pub fn from_idl(value: &str) -> Option<Self> {
        Self::KEYWORDS
            .iter()
            .copied()
            .find(|mode| mode.keyword() == value)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CorsSettings {
    pub mode: RequestMode,
    pub credentials: CredentialsMode,
    pub redirect: RedirectMode,
    pub origin: url::Origin,
}

// https://fetch.spec.whatwg.org/#concept-response-type
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ResponseType {
    #[default]
    Basic,
    Cors,
    Opaque,
    OpaqueRedirect,
}

impl ResponseType {
    // https://fetch.spec.whatwg.org/#dom-response-type
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Basic => "basic",
            Self::Cors => "cors",
            Self::Opaque => "opaque",
            Self::OpaqueRedirect => "opaqueredirect",
        }
    }

    #[must_use]
    pub fn is_opaque(self) -> bool {
        matches!(self, Self::Opaque | Self::OpaqueRedirect)
    }
}

#[must_use]
pub fn is_cors_safelisted_method(method: &Method) -> bool {
    matches!(method.as_str(), "GET" | "HEAD" | "POST")
}

fn is_cors_unsafe_byte(byte: u8) -> bool {
    (byte < 0x20 && byte != 0x09)
        || matches!(
            byte,
            b'"' | b'('
                | b')'
                | b':'
                | b'<'
                | b'>'
                | b'?'
                | b'@'
                | b'['
                | b'\\'
                | b']'
                | b'{'
                | b'}'
                | 0x7F
        )
}

fn contains_unsafe_byte(value: &[u8]) -> bool {
    value.iter().any(|&byte| is_cors_unsafe_byte(byte))
}

// https://fetch.spec.whatwg.org/#cors-safelisted-request-header
#[must_use]
fn is_cors_safelisted_request_header(name: &str, value: &[u8]) -> bool {
    if value.len() > 128 {
        return false;
    }
    match name.to_ascii_lowercase().as_str() {
        "accept" => !contains_unsafe_byte(value),
        "accept-language" | "content-language" => value.iter().all(|&byte| {
            byte.is_ascii_alphanumeric()
                || matches!(byte, b' ' | b'*' | b',' | b'-' | b'.' | b';' | b'=')
        }),
        "content-type" => {
            if contains_unsafe_byte(value) {
                return false;
            }
            // https://mimesniff.spec.whatwg.org/#mime-type-essence
            let essence = String::from_utf8_lossy(value)
                .split(';')
                .next()
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            matches!(
                essence.as_str(),
                "application/x-www-form-urlencoded" | "multipart/form-data" | "text/plain"
            )
        }
        "range" => is_simple_range(value),
        _ => false,
    }
}

// https://fetch.spec.whatwg.org/#no-cors-safelisted-request-header
// https://fetch.spec.whatwg.org/#concept-headers-guard
#[must_use]
pub fn is_no_cors_safelisted_request_header(name: &str, value: &[u8]) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "accept" | "accept-language" | "content-language" | "content-type"
    ) && is_cors_safelisted_request_header(name, value)
}

// https://fetch.spec.whatwg.org/#simple-range-header-value
fn is_simple_range(value: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(value) else {
        return false;
    };
    let Some(rest) = text.strip_prefix("bytes=") else {
        return false;
    };
    let Some((start, end)) = rest.split_once('-') else {
        return false;
    };
    if start.is_empty() || !start.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }
    end.is_empty() || end.bytes().all(|byte| byte.is_ascii_digit())
}

// https://fetch.spec.whatwg.org/#forbidden-request-header
#[must_use]
fn is_forbidden_request_header_name(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    if name.starts_with("proxy-") || name.starts_with("sec-") {
        return true;
    }
    matches!(
        name.as_str(),
        "accept-charset"
            | "accept-encoding"
            | "access-control-request-headers"
            | "access-control-request-method"
            | "connection"
            | "content-length"
            | "cookie"
            | "cookie2"
            | "date"
            | "dnt"
            | "expect"
            | "host"
            | "keep-alive"
            | "origin"
            | "referer"
            | "set-cookie"
            | "te"
            | "trailer"
            | "transfer-encoding"
            | "upgrade"
            | "via"
    )
}

// https://fetch.spec.whatwg.org/#forbidden-request-header
#[must_use]
pub fn is_forbidden_request_header(name: &str, value: &[u8]) -> bool {
    is_forbidden_request_header_name(name) || is_forbidden_method_header(name, value)
}

// https://fetch.spec.whatwg.org/#forbidden-request-header
#[must_use]
fn is_forbidden_method_header(name: &str, value: &[u8]) -> bool {
    if !matches!(
        name.to_ascii_lowercase().as_str(),
        "x-http-method-override" | "x-http-method" | "x-method-override"
    ) {
        return false;
    }
    crate::split_header_value(&crate::isomorphic_decode(value))
        .iter()
        .any(|method| Method::parse(method).is_ok_and(|method| method.is_forbidden()))
}

// https://fetch.spec.whatwg.org/#cors-unsafe-request-header-names
#[must_use]
pub fn unsafe_request_header_names(headers: &HeaderMap) -> Vec<String> {
    let mut unsafe_names = Vec::new();
    let mut potentially_unsafe = Vec::new();
    let mut safelist_value_size = 0usize;
    for (name, value) in headers.iter() {
        if is_forbidden_request_header_name(name) {
            continue;
        }
        if is_cors_safelisted_request_header(name, value) {
            potentially_unsafe.push(name.to_ascii_lowercase());
            safelist_value_size += value.len();
        } else {
            unsafe_names.push(name.to_ascii_lowercase());
        }
    }
    if safelist_value_size > 1024 {
        unsafe_names.append(&mut potentially_unsafe);
    }
    unsafe_names.sort();
    unsafe_names.dedup();
    unsafe_names
}

// https://fetch.spec.whatwg.org/#cors-preflight-fetch
#[must_use]
pub fn needs_preflight(method: &Method, unsafe_names: &[String]) -> bool {
    !is_cors_safelisted_method(method) || !unsafe_names.is_empty()
}

// https://fetch.spec.whatwg.org/#concept-header-list-get
fn header(headers: &HeaderMap, name: &str) -> Option<String> {
    let mut combined: Option<String> = None;
    for value in headers.get_all(name) {
        let text = std::str::from_utf8(value).ok()?;
        match &mut combined {
            Some(existing) => {
                existing.push_str(", ");
                existing.push_str(text);
            }
            None => combined = Some(text.to_owned()),
        }
    }
    combined
}

// https://fetch.spec.whatwg.org/#header-value-get-decode-and-split
fn list_values(headers: &HeaderMap, name: &str) -> Vec<String> {
    crate::get_decode_split(headers, name)
        .unwrap_or_default()
        .into_iter()
        .filter(|value| !value.is_empty())
        .collect()
}

// https://fetch.spec.whatwg.org/#cors-check
#[must_use]
pub fn cors_check(headers: &HeaderMap, origin: &str, credentials_include: bool) -> bool {
    let Some(allow_origin) = header(headers, "access-control-allow-origin") else {
        return false;
    };
    let allow_origin = allow_origin.trim();
    if !credentials_include && allow_origin == "*" {
        return true;
    }
    if allow_origin != origin {
        return false;
    }
    if !credentials_include {
        return true;
    }
    header(headers, "access-control-allow-credentials")
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("true"))
}

fn list_methods(headers: &HeaderMap, name: &str) -> Option<Vec<http::Method>> {
    list_values(headers, name)
        .into_iter()
        .map(|item| http::Method::from_bytes(item.as_bytes()).ok())
        .collect()
}

fn list_header_names(headers: &HeaderMap, name: &str) -> Option<Vec<header::HeaderName>> {
    list_values(headers, name)
        .into_iter()
        .map(|item| header::HeaderName::from_bytes(item.as_bytes()).ok())
        .collect()
}

// https://fetch.spec.whatwg.org/#cors-preflight-fetch
#[derive(Clone, Debug)]
#[must_use]
pub struct PreflightGrant {
    methods: Vec<http::Method>,
    headers: Vec<header::HeaderName>,
    max_age: u64,
}

impl PreflightGrant {
    // https://fetch.spec.whatwg.org/#cors-preflight-fetch
    #[must_use]
    pub fn parse(
        status: u16,
        headers: &HeaderMap,
        origin: &str,
        credentials_include: bool,
        method: &Method,
        unsafe_names: &[String],
    ) -> Option<Self> {
        if !(200..=299).contains(&status) || !cors_check(headers, origin, credentials_include) {
            return None;
        }
        let methods = list_methods(headers, "access-control-allow-methods")?;
        let header_names = list_header_names(headers, "access-control-allow-headers")?;
        let grant = Self {
            methods,
            headers: header_names,
            // https://fetch.spec.whatwg.org/#cors-preflight-fetch
            max_age: parse_max_age(headers).min(PreflightCache::MAX_AGE_CAP_SECS),
        };
        grant
            .allows(credentials_include, method, unsafe_names)
            .then_some(grant)
    }

    // https://fetch.spec.whatwg.org/#cors-preflight-fetch
    #[must_use]
    pub fn allows(
        &self,
        credentials_include: bool,
        method: &Method,
        unsafe_names: &[String],
    ) -> bool {
        let wildcard_ok = !credentials_include;
        let method_allowed = self.methods.iter().any(|value| value == method.as_http())
            || is_cors_safelisted_method(method)
            || (wildcard_ok && self.methods.iter().any(|value| value.as_str() == "*"));
        if !method_allowed {
            return false;
        }
        let listed = |name: &str| self.headers.iter().any(|value| value.as_str() == name);
        if unsafe_names.iter().any(|name| name == "authorization") && !listed("authorization") {
            return false;
        }
        let wildcard = wildcard_ok && listed("*");
        wildcard || unsafe_names.iter().all(|name| listed(name))
    }
}

// https://fetch.spec.whatwg.org/#concept-cache
#[derive(Clone, Debug, Hash, PartialEq, Eq)]
pub struct PreflightKey {
    partition: Option<String>,
    origin: String,
    url: String,
    credentials: bool,
}

impl PreflightKey {
    // https://fetch.spec.whatwg.org/#concept-cache
    // https://fetch.spec.whatwg.org/#cors-preflight-cache-create-entry
    #[must_use]
    pub fn new(
        partition: Option<&str>,
        origin: &str,
        url: &str,
        credentials: CredentialsMode,
    ) -> Self {
        Self {
            partition: partition.map(str::to_owned),
            origin: origin.to_owned(),
            url: url.to_owned(),
            credentials: credentials.includes(),
        }
    }
}

// https://fetch.spec.whatwg.org/#concept-cache-entry
#[derive(Clone, Debug)]
struct PreflightEntry {
    grant: PreflightGrant,
    expires: Instant,
}

// https://fetch.spec.whatwg.org/#cors-preflight-cache
#[derive(Debug, Default)]
pub struct PreflightCache {
    entries: HashMap<PreflightKey, PreflightEntry>,
}

impl PreflightCache {
    // https://fetch.spec.whatwg.org/#cors-preflight-fetch — default 5s max-age when header is absent/invalid, capped at 7200s (matching Chromium)
    const DEFAULT_MAX_AGE_SECS: u64 = 5;
    const MAX_AGE_CAP_SECS: u64 = 7200;
    const MAX_ENTRIES: usize = 512;

    // https://fetch.spec.whatwg.org/#concept-cache
    #[must_use]
    pub fn allows(
        &mut self,
        key: &PreflightKey,
        method: &Method,
        unsafe_names: &[String],
        now: Instant,
    ) -> bool {
        let Some(entry) = self.entries.get(key) else {
            return false;
        };
        if entry.expires <= now {
            self.entries.remove(key);
            return false;
        }
        entry.grant.allows(key.credentials, method, unsafe_names)
    }

    // https://fetch.spec.whatwg.org/#concept-cache
    pub fn store(&mut self, key: PreflightKey, grant: PreflightGrant, now: Instant) {
        if grant.max_age == 0 {
            self.entries.remove(&key);
            return;
        }
        self.entries.retain(|_, entry| entry.expires > now);
        if self.entries.len() >= Self::MAX_ENTRIES && !self.entries.contains_key(&key) {
            // https://fetch.spec.whatwg.org/#concept-cache-entry
            if let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.expires)
                .map(|(key, _)| key.clone())
            {
                self.entries.remove(&oldest);
            }
        }
        self.entries.insert(
            key,
            PreflightEntry {
                expires: now + Duration::from_secs(grant.max_age),
                grant,
            },
        );
    }

    // https://fetch.spec.whatwg.org/#concept-cache-clear
    pub fn clear(&mut self, key: &PreflightKey) {
        for credentials in [false, true] {
            self.entries.remove(&PreflightKey {
                credentials,
                ..key.clone()
            });
        }
    }
}

// https://fetch.spec.whatwg.org/#cors-preflight-fetch
fn parse_max_age(headers: &HeaderMap) -> u64 {
    let values = list_values(headers, "access-control-max-age");
    if values.len() != 1 {
        return PreflightCache::DEFAULT_MAX_AGE_SECS;
    }
    let raw = values[0].trim();
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return PreflightCache::DEFAULT_MAX_AGE_SECS;
    }
    raw.parse::<u64>()
        .unwrap_or(PreflightCache::MAX_AGE_CAP_SECS)
}

// https://fetch.spec.whatwg.org/#cors-preflight-fetch
pub(crate) fn preflight_headers(
    method: &Method,
    unsafe_names: &[String],
    origin: &HeaderValue,
) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.append_header(header::ACCEPT, HeaderValue::from_static("*/*"));
    headers.append_header(header::ORIGIN, origin.clone());
    headers.append_header(
        header::ACCESS_CONTROL_REQUEST_METHOD,
        HeaderValue::from_str(method.as_str()).expect("a method is an HTTP token"),
    );
    if !unsafe_names.is_empty() {
        headers.append_header(
            header::ACCESS_CONTROL_REQUEST_HEADERS,
            HeaderValue::from_str(&unsafe_names.join(",")).expect("a field name is an HTTP token"),
        );
    }
    headers
}

// https://fetch.spec.whatwg.org/#forbidden-response-header-name
#[must_use]
pub fn is_forbidden_response_header(name: &str) -> bool {
    name.eq_ignore_ascii_case("set-cookie") || name.eq_ignore_ascii_case("set-cookie2")
}

fn is_cors_safelisted_response_header(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "cache-control"
            | "content-language"
            | "content-length"
            | "content-type"
            | "expires"
            | "last-modified"
            | "pragma"
    )
}

// https://fetch.spec.whatwg.org/#cors-safelisted-response-header-name
pub struct ExposedHeaders {
    names: Vec<String>,
    expose_all: bool,
}

impl ExposedHeaders {
    #[must_use]
    pub fn new(headers: &HeaderMap, credentials_include: bool) -> Self {
        let names: Vec<String> = list_values(headers, "access-control-expose-headers")
            .iter()
            .map(|name| name.to_ascii_lowercase())
            .collect();
        let expose_all = !credentials_include && names.iter().any(|name| name == "*");
        Self { names, expose_all }
    }

    #[must_use]
    pub fn keeps(&self, name: &str) -> bool {
        if is_forbidden_response_header(name) {
            return false;
        }
        let name = name.to_ascii_lowercase();
        is_cors_safelisted_response_header(&name)
            || self.expose_all
            || self.names.iter().any(|exposed| exposed == &name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn preflight_ok(
        status: u16,
        headers: &HeaderMap,
        origin: &str,
        credentials_include: bool,
        method: &Method,
        unsafe_names: &[String],
    ) -> bool {
        PreflightGrant::parse(
            status,
            headers,
            origin,
            credentials_include,
            method,
            unsafe_names,
        )
        .is_some()
    }

    fn allows(
        cache: &mut PreflightCache,
        origin: &str,
        url: &str,
        credentials: CredentialsMode,
        method: &Method,
        unsafe_names: &[String],
        now: Instant,
    ) -> bool {
        cache.allows(
            &PreflightKey::new(None, origin, url, credentials),
            method,
            unsafe_names,
            now,
        )
    }

    fn store(
        cache: &mut PreflightCache,
        origin: &str,
        url: &str,
        credentials: CredentialsMode,
        response: &HeaderMap,
        now: Instant,
    ) {
        let grant = PreflightGrant::parse(
            200,
            response,
            origin,
            credentials.includes(),
            &Method::PUT,
            &[],
        )
        .expect("a successful preflight");
        cache.store(
            PreflightKey::new(None, origin, url, credentials),
            grant,
            now,
        );
    }

    fn headers(pairs: &[(&str, &str)]) -> HeaderMap {
        let mut map = HeaderMap::new();
        for (name, value) in pairs {
            let _ = map.append(name, value.as_bytes());
        }
        map
    }

    #[test]
    fn safelisted_methods_and_headers() {
        assert!(is_cors_safelisted_method(&Method::GET));
        assert!(is_cors_safelisted_method(&Method::POST));
        assert!(!is_cors_safelisted_method(&Method::PUT));
        assert!(is_cors_safelisted_request_header(
            "Content-Type",
            b"text/plain"
        ));
        assert!(is_cors_safelisted_request_header(
            "content-type",
            b"text/plain;charset=UTF-8"
        ));
        assert!(!is_cors_safelisted_request_header(
            "content-type",
            b"application/json"
        ));
        assert!(!is_cors_safelisted_request_header("X-Custom", b"1"));
        assert!(!is_cors_safelisted_request_header(
            "content-language",
            b"a@b"
        ));
    }

    #[test]
    fn no_cors_safelist_is_names_and_values() {
        assert!(is_no_cors_safelisted_request_header(
            "Accept",
            b"text/plain"
        ));
        assert!(is_no_cors_safelisted_request_header(
            "content-type",
            b"application/x-www-form-urlencoded"
        ));
        assert!(!is_no_cors_safelisted_request_header(
            "content-type",
            b"application/json"
        ));
        assert!(!is_no_cors_safelisted_request_header("X-Custom", b"1"));
        assert!(!is_no_cors_safelisted_request_header("range", b"bytes 0-"));
    }

    #[test]
    fn method_override_members_use_the_header_value_splitter() {
        assert!(is_forbidden_method_header("x-http-method", b" trace , get"));
        assert!(is_forbidden_method_header("x-http-method", b"\ttrack\t"));
        assert!(is_forbidden_method_header("x-http-method", b"get,TRACK"));
        assert!(!is_forbidden_method_header("x-method-override", b"get"));
        assert!(!is_forbidden_method_header(
            "X-HTTP-Method-Override",
            b"connect foo"
        ));
        assert!(!is_forbidden_method_header(
            "x-http-method-override",
            b"connect\x0b"
        ));
        assert!(!is_forbidden_method_header(
            "x-http-method-override",
            br#""a,trace""#
        ));
    }

    #[test]
    fn unsafe_names_are_sorted_lowercase() {
        let list = headers(&[
            ("X-B", "1"),
            ("Content-Type", "application/json"),
            ("X-A", "1"),
        ]);
        assert_eq!(
            unsafe_request_header_names(&list),
            vec![
                "content-type".to_owned(),
                "x-a".to_owned(),
                "x-b".to_owned()
            ]
        );
        assert!(needs_preflight(
            &Method::GET,
            &unsafe_request_header_names(&list)
        ));
        assert!(!needs_preflight(&Method::GET, &[]));
        assert!(needs_preflight(&Method::DELETE, &[]));
    }

    #[test]
    fn cors_check_wildcard_and_credentials() {
        let wildcard = headers(&[("Access-Control-Allow-Origin", "*")]);
        assert!(cors_check(&wildcard, "https://a.test", false));
        assert!(!cors_check(&wildcard, "https://a.test", true));
        // https://fetch.spec.whatwg.org/#cors-check
        let echo = headers(&[("Access-Control-Allow-Origin", "https://a.test")]);
        assert!(!cors_check(&echo, "https://a.test", true));
        assert!(!cors_check(&echo, "https://b.test", false));
        let credentialed = headers(&[
            ("Access-Control-Allow-Origin", "https://a.test"),
            ("Access-Control-Allow-Credentials", "true"),
        ]);
        assert!(cors_check(&credentialed, "https://a.test", true));
        assert!(!cors_check(&headers(&[]), "https://a.test", false));
    }

    #[test]
    fn preflight_requires_method_and_headers() {
        let response = headers(&[
            ("Access-Control-Allow-Origin", "https://a.test"),
            ("Access-Control-Allow-Methods", "PUT, DELETE"),
            ("Access-Control-Allow-Headers", "X-Custom"),
        ]);
        assert!(preflight_ok(
            204,
            &response,
            "https://a.test",
            false,
            &Method::PUT,
            &["x-custom".to_owned()]
        ));
        assert!(!preflight_ok(
            204,
            &response,
            "https://a.test",
            false,
            &Method::PATCH,
            &[]
        ));
        assert!(!preflight_ok(
            204,
            &response,
            "https://a.test",
            false,
            &Method::PUT,
            &["x-other".to_owned()]
        ));
        assert!(!preflight_ok(
            204,
            &response,
            "https://a.test",
            true,
            &Method::PUT,
            &["x-custom".to_owned()]
        ));
    }

    #[test]
    fn preflight_wildcards_decline_authorization() {
        let response = headers(&[
            ("Access-Control-Allow-Origin", "https://a.test"),
            ("Access-Control-Allow-Methods", "*"),
            ("Access-Control-Allow-Headers", "*"),
        ]);
        assert!(preflight_ok(
            200,
            &response,
            "https://a.test",
            false,
            &Method::PATCH,
            &["x-custom".to_owned()]
        ));
        assert!(!preflight_ok(
            200,
            &response,
            "https://a.test",
            false,
            &Method::PATCH,
            &["authorization".to_owned()]
        ));
    }

    #[test]
    fn preflight_safelisted_method_needs_no_allow_methods() {
        let response = headers(&[
            ("Access-Control-Allow-Origin", "*"),
            ("Access-Control-Allow-Headers", "x-custom"),
        ]);
        assert!(preflight_ok(
            200,
            &response,
            "https://a.test",
            false,
            &Method::GET,
            &["x-custom".to_owned()]
        ));
        assert!(!preflight_ok(
            200,
            &response,
            "https://a.test",
            false,
            &Method::PUT,
            &[]
        ));
    }

    #[test]
    fn preflight_authorization_needs_explicit_listing() {
        let response = headers(&[
            ("Access-Control-Allow-Origin", "*"),
            ("Access-Control-Allow-Headers", "*, Authorization"),
        ]);
        assert!(preflight_ok(
            200,
            &response,
            "https://a.test",
            false,
            &Method::GET,
            &["authorization".to_owned()]
        ));
    }

    #[test]
    fn malformed_allow_headers_or_methods_fails() {
        let bad_headers = headers(&[
            ("Access-Control-Allow-Origin", "*"),
            (
                "Access-Control-Allow-Headers",
                "x-force-preflight, Bad value",
            ),
        ]);
        assert!(!preflight_ok(
            200,
            &bad_headers,
            "https://a.test",
            false,
            &Method::GET,
            &["x-force-preflight".to_owned()]
        ));
        let bad_methods = headers(&[
            ("Access-Control-Allow-Origin", "*"),
            ("Access-Control-Allow-Methods", "Bad value"),
        ]);
        assert!(!preflight_ok(
            200,
            &bad_methods,
            "https://a.test",
            false,
            &Method::PUT,
            &[]
        ));
    }

    #[test]
    fn preflight_request_carries_accept() {
        let request = preflight_headers(
            &Method::PUT,
            &["x-custom".to_owned()],
            &HeaderValue::from_static("https://a.test"),
        );
        assert_eq!(request.get("accept"), Some(b"*/*".as_slice()));
        assert_eq!(request.get("origin"), Some(b"https://a.test".as_slice()));
        assert_eq!(
            request.get("access-control-request-method"),
            Some(b"PUT".as_slice())
        );
        assert_eq!(
            request.get("access-control-request-headers"),
            Some(b"x-custom".as_slice())
        );
    }

    #[test]
    fn forbidden_names_do_not_trigger_a_preflight() {
        // https://fetch.spec.whatwg.org/#forbidden-request-header
        let request = headers(&[("Referer", "https://a.test/"), ("Sec-Fetch-Mode", "cors")]);
        assert_eq!(unsafe_request_header_names(&request), [] as [String; 0]);
        let request = headers(&[("X-Custom", "1")]);
        assert_eq!(
            unsafe_request_header_names(&request),
            vec!["x-custom".to_owned()]
        );
    }

    #[test]
    fn exposed_headers_filter_and_hide_set_cookie() {
        let response = headers(&[
            ("Content-Type", "application/json"),
            ("Cache-Control", "no-store"),
            ("X-Exposed", "1"),
            ("X-Hidden", "2"),
            ("Access-Control-Expose-Headers", "X-Exposed"),
            ("Set-Cookie", "a=b"),
        ]);
        let rule = ExposedHeaders::new(&response, false);
        assert!(rule.keeps("content-type"));
        assert!(rule.keeps("x-exposed"), "an exposed name is readable");
        assert!(!rule.keeps("x-hidden"));
        assert!(!rule.keeps("set-cookie"));
        assert!(!rule.keeps("access-control-expose-headers"));
    }

    #[test]
    fn expose_star_is_literal_with_credentials() {
        let response = headers(&[("X-Thing", "1"), ("Access-Control-Expose-Headers", "*")]);
        assert!(ExposedHeaders::new(&response, false).keeps("x-thing"));
        assert!(
            !ExposedHeaders::new(&response, true).keeps("x-thing"),
            "a credentialed request treats `*` as a literal name"
        );
    }

    #[test]
    fn preflight_cache_reuses_valid_entries_and_respects_max_age_and_auth() {
        let now = Instant::now();
        let mut cache = PreflightCache::default();
        let response = headers(&[
            ("Access-Control-Allow-Origin", "*"),
            ("Access-Control-Allow-Methods", "PUT, *"),
            ("Access-Control-Allow-Headers", "X-Custom, *"),
            ("Access-Control-Max-Age", "60"),
        ]);
        store(
            &mut cache,
            "https://a.test",
            "https://b.test/api",
            CredentialsMode::SameOrigin,
            &response,
            now,
        );
        assert!(allows(
            &mut cache,
            "https://a.test",
            "https://b.test/api",
            CredentialsMode::SameOrigin,
            &Method::PUT,
            &["x-custom".to_owned()],
            now + Duration::from_secs(30),
        ));
        assert!(
            !allows(
                &mut cache,
                "https://a.test",
                "https://b.test/api",
                CredentialsMode::SameOrigin,
                &Method::PUT,
                &["authorization".to_owned()],
                now + Duration::from_secs(30),
            ),
            "wildcard never caches authorization"
        );
        assert!(
            !allows(
                &mut cache,
                "https://a.test",
                "https://b.test/api",
                CredentialsMode::SameOrigin,
                &Method::PUT,
                &["x-custom".to_owned()],
                now + Duration::from_secs(61),
            ),
            "expired entry misses"
        );
        let zero = headers(&[
            ("Access-Control-Allow-Origin", "*"),
            ("Access-Control-Allow-Methods", "PUT"),
            ("Access-Control-Max-Age", "0"),
        ]);
        store(
            &mut cache,
            "https://a.test",
            "https://b.test/api",
            CredentialsMode::SameOrigin,
            &zero,
            now,
        );
        assert!(
            !allows(
                &mut cache,
                "https://a.test",
                "https://b.test/api",
                CredentialsMode::SameOrigin,
                &Method::PUT,
                &[],
                now,
            ),
            "max-age: 0 evicts the cache entry"
        );
    }

    #[test]
    fn credentialed_wildcards_are_literal_in_the_cache() {
        let now = Instant::now();
        let mut cache = PreflightCache::default();
        let response = headers(&[
            ("Access-Control-Allow-Origin", "https://a.test"),
            ("Access-Control-Allow-Credentials", "true"),
            ("Access-Control-Allow-Methods", "PUT, *"),
            ("Access-Control-Allow-Headers", "X-Custom, *"),
            ("Access-Control-Max-Age", "60"),
        ]);
        store(
            &mut cache,
            "https://a.test",
            "https://b.test/api",
            CredentialsMode::Include,
            &response,
            now,
        );
        assert!(allows(
            &mut cache,
            "https://a.test",
            "https://b.test/api",
            CredentialsMode::Include,
            &Method::PUT,
            &["x-custom".to_owned()],
            now + Duration::from_secs(10),
        ));
        assert!(
            !allows(
                &mut cache,
                "https://a.test",
                "https://b.test/api",
                CredentialsMode::Include,
                &Method::DELETE,
                &[],
                now + Duration::from_secs(10),
            ),
            "wildcard method is literal with credentials"
        );
        assert!(
            !allows(
                &mut cache,
                "https://a.test",
                "https://b.test/api",
                CredentialsMode::Include,
                &Method::PUT,
                &["x-other".to_owned()],
                now + Duration::from_secs(10),
            ),
            "wildcard header is literal with credentials"
        );
    }

    #[test]
    fn entries_are_keyed_by_url() {
        let now = Instant::now();
        let mut cache = PreflightCache::default();
        let response = headers(&[
            ("Access-Control-Allow-Origin", "*"),
            ("Access-Control-Allow-Methods", "PUT"),
            ("Access-Control-Max-Age", "60"),
        ]);
        store(
            &mut cache,
            "https://a.test",
            "https://b.test/api",
            CredentialsMode::SameOrigin,
            &response,
            now,
        );
        assert!(allows(
            &mut cache,
            "https://a.test",
            "https://b.test/api",
            CredentialsMode::SameOrigin,
            &Method::PUT,
            &[],
            now + Duration::from_secs(1),
        ));
        assert!(!allows(
            &mut cache,
            "https://a.test",
            "https://b.test/other",
            CredentialsMode::SameOrigin,
            &Method::PUT,
            &[],
            now + Duration::from_secs(1),
        ));
    }

    #[test]
    fn missing_or_bad_max_age_lasts_five_seconds() {
        let now = Instant::now();
        for header in [None, Some("abc"), Some("")] {
            let mut cache = PreflightCache::default();
            let mut raw = vec![
                ("Access-Control-Allow-Origin", "*"),
                ("Access-Control-Allow-Methods", "PUT"),
            ];
            if let Some(value) = header {
                raw.push(("Access-Control-Max-Age", value));
            }
            let response = headers(&raw);
            store(
                &mut cache,
                "https://a.test",
                "https://b.test/api",
                CredentialsMode::SameOrigin,
                &response,
                now,
            );
            assert!(
                allows(
                    &mut cache,
                    "https://a.test",
                    "https://b.test/api",
                    CredentialsMode::SameOrigin,
                    &Method::PUT,
                    &[],
                    now + Duration::from_secs(4),
                ),
                "max-age={header:?} should hit at +4s"
            );
            assert!(
                !allows(
                    &mut cache,
                    "https://a.test",
                    "https://b.test/api",
                    CredentialsMode::SameOrigin,
                    &Method::PUT,
                    &[],
                    now + Duration::from_secs(6),
                ),
                "max-age={header:?} should miss at +6s"
            );
        }
    }

    #[test]
    fn max_age_is_capped_at_two_hours() {
        let now = Instant::now();
        let mut cache = PreflightCache::default();
        let response = headers(&[
            ("Access-Control-Allow-Origin", "*"),
            ("Access-Control-Allow-Methods", "PUT"),
            ("Access-Control-Max-Age", "86400"),
        ]);
        store(
            &mut cache,
            "https://a.test",
            "https://b.test/api",
            CredentialsMode::SameOrigin,
            &response,
            now,
        );
        assert!(allows(
            &mut cache,
            "https://a.test",
            "https://b.test/api",
            CredentialsMode::SameOrigin,
            &Method::PUT,
            &[],
            now + Duration::from_secs(7199),
        ));
        assert!(!allows(
            &mut cache,
            "https://a.test",
            "https://b.test/api",
            CredentialsMode::SameOrigin,
            &Method::PUT,
            &[],
            now + Duration::from_secs(7201),
        ));
    }

    #[test]
    fn entry_count_is_bounded() {
        let now = Instant::now();
        let mut cache = PreflightCache::default();
        let response = headers(&[
            ("Access-Control-Allow-Origin", "*"),
            ("Access-Control-Allow-Methods", "PUT"),
            ("Access-Control-Max-Age", "60"),
        ]);
        for idx in 0..(PreflightCache::MAX_ENTRIES + 10) {
            store(
                &mut cache,
                "https://a.test",
                &format!("https://b.test/api/{idx}"),
                CredentialsMode::SameOrigin,
                &response,
                now,
            );
        }
        assert_eq!(cache.entries.len(), PreflightCache::MAX_ENTRIES);
    }

    // https://fetch.spec.whatwg.org/#concept-cache-entry
    #[test]
    fn the_cache_is_partitioned() {
        let now = Instant::now();
        let mut cache = PreflightCache::default();
        let response = headers(&[
            ("Access-Control-Allow-Origin", "*"),
            ("Access-Control-Allow-Methods", "PUT"),
            ("Access-Control-Max-Age", "60"),
        ]);
        let grant =
            PreflightGrant::parse(200, &response, "https://a.test", false, &Method::PUT, &[])
                .expect("a successful preflight");
        cache.store(
            PreflightKey::new(
                Some("https://top.test"),
                "https://a.test",
                "https://b.test/api",
                CredentialsMode::SameOrigin,
            ),
            grant,
            now,
        );
        assert!(cache.allows(
            &PreflightKey::new(
                Some("https://top.test"),
                "https://a.test",
                "https://b.test/api",
                CredentialsMode::SameOrigin
            ),
            &Method::PUT,
            &[],
            now,
        ));
        assert!(
            !cache.allows(
                &PreflightKey::new(
                    Some("https://other.test"),
                    "https://a.test",
                    "https://b.test/api",
                    CredentialsMode::SameOrigin
                ),
                &Method::PUT,
                &[],
                now,
            ),
            "another network partition never matches"
        );
    }

    // https://fetch.spec.whatwg.org/#concept-cache-clear
    #[test]
    fn clear_removes_both_credentials_modes() {
        let now = Instant::now();
        let mut cache = PreflightCache::default();
        let open = headers(&[
            ("Access-Control-Allow-Origin", "*"),
            ("Access-Control-Allow-Methods", "PUT"),
            ("Access-Control-Max-Age", "60"),
        ]);
        let credentialed = headers(&[
            ("Access-Control-Allow-Origin", "https://a.test"),
            ("Access-Control-Allow-Credentials", "true"),
            ("Access-Control-Allow-Methods", "PUT"),
            ("Access-Control-Max-Age", "60"),
        ]);
        let url = "https://b.test/api";
        cache.store(
            PreflightKey::new(None, "https://a.test", url, CredentialsMode::SameOrigin),
            PreflightGrant::parse(200, &open, "https://a.test", false, &Method::PUT, &[])
                .expect("preflight"),
            now,
        );
        cache.store(
            PreflightKey::new(None, "https://a.test", url, CredentialsMode::Include),
            PreflightGrant::parse(
                200,
                &credentialed,
                "https://a.test",
                true,
                &Method::PUT,
                &[],
            )
            .expect("preflight"),
            now,
        );
        cache.store(
            PreflightKey::new(
                None,
                "https://a.test",
                "https://b.test/other",
                CredentialsMode::SameOrigin,
            ),
            PreflightGrant::parse(200, &open, "https://a.test", false, &Method::PUT, &[])
                .expect("preflight"),
            now,
        );
        cache.clear(&PreflightKey::new(
            None,
            "https://a.test",
            url,
            CredentialsMode::SameOrigin,
        ));
        assert!(!allows(
            &mut cache,
            "https://a.test",
            url,
            CredentialsMode::SameOrigin,
            &Method::PUT,
            &[],
            now,
        ));
        assert!(!allows(
            &mut cache,
            "https://a.test",
            url,
            CredentialsMode::Include,
            &Method::PUT,
            &[],
            now,
        ));
        assert!(
            allows(
                &mut cache,
                "https://a.test",
                "https://b.test/other",
                CredentialsMode::SameOrigin,
                &Method::PUT,
                &[],
                now,
            ),
            "clear touches only the named URL"
        );
    }

    // https://fetch.spec.whatwg.org/#concept-cache-entry
    #[test]
    fn eviction_drops_the_entry_that_expires_first() {
        let now = Instant::now();
        let mut cache = PreflightCache::default();
        for idx in 0..PreflightCache::MAX_ENTRIES {
            let max_age = format!("{}", 60 + idx);
            let response = headers(&[
                ("Access-Control-Allow-Origin", "*"),
                ("Access-Control-Allow-Methods", "PUT"),
                ("Access-Control-Max-Age", &max_age),
            ]);
            store(
                &mut cache,
                "https://a.test",
                &format!("https://b.test/api/{idx}"),
                CredentialsMode::SameOrigin,
                &response,
                now,
            );
        }
        let last = headers(&[
            ("Access-Control-Allow-Origin", "*"),
            ("Access-Control-Allow-Methods", "PUT"),
            ("Access-Control-Max-Age", "60"),
        ]);
        store(
            &mut cache,
            "https://a.test",
            "https://b.test/extra",
            CredentialsMode::SameOrigin,
            &last,
            now,
        );
        assert!(!allows(
            &mut cache,
            "https://a.test",
            "https://b.test/api/0",
            CredentialsMode::SameOrigin,
            &Method::PUT,
            &[],
            now,
        ));
        assert!(allows(
            &mut cache,
            "https://a.test",
            "https://b.test/api/1",
            CredentialsMode::SameOrigin,
            &Method::PUT,
            &[],
            now,
        ));
    }
}
