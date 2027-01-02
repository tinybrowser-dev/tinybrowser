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
    #[derive(Hash, serde::Serialize, serde::Deserialize)]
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
    #[derive(Default, Hash, serde::Serialize, serde::Deserialize)]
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
    // https://fetch.spec.whatwg.org/#concept-filtered-response
    #[must_use]
    pub fn filtering(self, credentials_include: bool) -> Filtering {
        match self {
            Self::Basic => Filtering::Basic,
            Self::Cors => Filtering::Cors {
                credentials_include,
            },
            Self::Opaque => Filtering::Opaque,
            Self::OpaqueRedirect => Filtering::OpaqueRedirect,
        }
    }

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
