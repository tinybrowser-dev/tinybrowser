// https://w3c.github.io/webdriver-bidi/#module-network

use std::collections::HashSet;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use browser::{
    AuthAction, AuthCredentials, FrameId, InterceptDecision, InterceptId, InterceptPhase,
    InterceptResolveError, InterceptScope, NetworkRequestId, TabHandle, TabId, UrlPattern,
    UserContextId,
};
use serde_json::{Value, json};

use crate::bidi::browsing_context::resolve_context;
use crate::bidi::protocol::{
    BidiError, BidiResult, optional_bool, optional_str, require_object, require_str,
};
use crate::bidi::storage;
use crate::bidi::{BidiState, CollectorScope, DataCollector};
use crate::session::{parse_context_id, random_id};

// https://w3c.github.io/webdriver-bidi/#command-network-addIntercept
pub(crate) async fn add_intercept(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let Some(phases_arr) = map.get("phases").and_then(Value::as_array) else {
        return Err(BidiError::invalid_argument("phases must be an array"));
    };
    if phases_arr.is_empty() {
        return Err(BidiError::invalid_argument("phases must not be empty"));
    }
    let mut phases = Vec::with_capacity(phases_arr.len());
    for item in phases_arr {
        let Some(phase) = item.as_str() else {
            return Err(BidiError::invalid_argument("phase must be a string"));
        };
        match phase {
            "beforeRequestSent" => phases.push(InterceptPhase::BeforeRequestSent),
            "responseStarted" => phases.push(InterceptPhase::ResponseStarted),
            "authRequired" => phases.push(InterceptPhase::AuthRequired),
            other => {
                return Err(BidiError::invalid_argument(format!(
                    "invalid intercept phase: {other}"
                )));
            }
        }
    }
    let contexts: Option<Vec<TabId>> = match map.get("contexts") {
        None => None,
        Some(Value::Array(arr)) if !arr.is_empty() => {
            let mut list = Vec::with_capacity(arr.len());
            for item in arr {
                let Some(raw) = item.as_str() else {
                    return Err(BidiError::invalid_argument("context must be a string"));
                };
                let (tab, frame) = resolve_context(state, raw).await?;
                if frame != FrameId::MAIN {
                    return Err(BidiError::invalid_argument(
                        "intercept context must be top-level",
                    ));
                }
                list.push(tab.id());
            }
            Some(list)
        }
        Some(_) => {
            return Err(BidiError::invalid_argument(
                "contexts must be a non-empty array",
            ));
        }
    };
    let patterns = match map.get("urlPatterns") {
        None => Vec::new(),
        Some(Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                out.push(parse_url_pattern(item)?);
            }
            out
        }
        Some(_) => {
            return Err(BidiError::invalid_argument("urlPatterns must be an array"));
        }
    };
    let scope = match contexts {
        Some(tabs) => InterceptScope::Tabs(tabs),
        None => InterceptScope::Global,
    };
    let id = state.automation.add_intercept(phases, scope, patterns);
    Ok(json!({ "intercept": id.to_string() }))
}

// https://w3c.github.io/webdriver-bidi/#unescape-url-pattern
fn unescape_url_pattern(pattern: &str) -> Result<String, BidiError> {
    let mut result = String::with_capacity(pattern.len());
    let mut escaped = false;
    for c in pattern.chars() {
        if !escaped {
            if matches!(c, '(' | ')' | '*' | '{' | '}') {
                return Err(BidiError::invalid_argument(format!(
                    "unescaped {c:?} in URL pattern"
                )));
            }
            if c == '\\' {
                escaped = true;
                continue;
            }
        }
        result.push(c);
        escaped = false;
    }
    Ok(result)
}

fn is_special_scheme(scheme: &str) -> bool {
    matches!(scheme, "ftp" | "file" | "http" | "https" | "ws" | "wss")
}

fn push_pattern_protocol(
    obj: &serde_json::Map<String, Value>,
    url: &mut String,
) -> Result<(), BidiError> {
    let Some(raw) = optional_str(obj, "protocol")? else {
        url.push_str("http");
        return Ok(());
    };
    if raw.is_empty() {
        return Err(BidiError::invalid_argument("protocol must not be empty"));
    }
    let protocol = unescape_url_pattern(raw)?;
    if !protocol
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        return Err(BidiError::invalid_argument(format!(
            "invalid protocol: {raw}"
        )));
    }
    url.push_str(&protocol);
    Ok(())
}

fn push_pattern_hostname(
    obj: &serde_json::Map<String, Value>,
    scheme: &str,
    url: &mut String,
) -> Result<(), BidiError> {
    let Some(raw) = optional_str(obj, "hostname")? else {
        if scheme != "file" {
            url.push_str("placeholder");
        }
        return Ok(());
    };
    if raw.is_empty() {
        return Err(BidiError::invalid_argument("hostname must not be empty"));
    }
    if scheme == "file" {
        return Err(BidiError::invalid_argument(
            "hostname is not allowed for file URLs",
        ));
    }
    let hostname = unescape_url_pattern(raw)?;
    let mut inside_brackets = false;
    for c in hostname.chars() {
        if matches!(c, '/' | '?' | '#') || (!inside_brackets && c == ':') {
            return Err(BidiError::invalid_argument(format!(
                "invalid hostname: {raw}"
            )));
        }
        if c == '[' {
            inside_brackets = true;
        } else if c == ']' {
            inside_brackets = false;
        }
    }
    url.push_str(&hostname);
    Ok(())
}

fn push_pattern_port(
    obj: &serde_json::Map<String, Value>,
    url: &mut String,
) -> Result<Option<u16>, BidiError> {
    let Some(raw) = optional_str(obj, "port")? else {
        return Ok(None);
    };
    if raw.is_empty() {
        return Err(BidiError::invalid_argument("port must not be empty"));
    }
    let port = unescape_url_pattern(raw)?;
    url.push(':');
    if !port.chars().all(|c| c.is_ascii_digit()) {
        return Err(BidiError::invalid_argument(format!("invalid port: {raw}")));
    }
    let number = port
        .parse::<u16>()
        .map_err(|_| BidiError::invalid_argument(format!("invalid port: {raw}")))?;
    url.push_str(&port);
    Ok(Some(number))
}

fn push_pattern_pathname(
    obj: &serde_json::Map<String, Value>,
    url: &mut String,
) -> Result<(), BidiError> {
    let Some(raw) = optional_str(obj, "pathname")? else {
        return Ok(());
    };
    let pathname = unescape_url_pattern(raw)?;
    if !pathname.starts_with('/') {
        url.push('/');
    }
    if pathname.contains(['?', '#']) {
        return Err(BidiError::invalid_argument(format!(
            "invalid pathname: {raw}"
        )));
    }
    url.push_str(&pathname);
    Ok(())
}

fn push_pattern_search(
    obj: &serde_json::Map<String, Value>,
    url: &mut String,
) -> Result<(), BidiError> {
    let Some(raw) = optional_str(obj, "search")? else {
        return Ok(());
    };
    let search = unescape_url_pattern(raw)?;
    if !search.starts_with('?') {
        url.push('?');
    }
    if search.contains('#') {
        return Err(BidiError::invalid_argument(format!(
            "invalid search: {raw}"
        )));
    }
    url.push_str(&search);
    Ok(())
}

// https://w3c.github.io/webdriver-bidi/#parse-url-pattern
fn pattern_url(
    typ: &str,
    obj: &serde_json::Map<String, Value>,
) -> Result<(String, Option<u16>), BidiError> {
    match typ {
        "string" => Ok((unescape_url_pattern(require_str(obj, "pattern")?)?, None)),
        "pattern" => {
            let mut url = String::new();
            push_pattern_protocol(obj, &mut url)?;
            let scheme = url.to_ascii_lowercase();
            url.push(':');
            if is_special_scheme(&scheme) {
                url.push_str("//");
            }
            push_pattern_hostname(obj, &scheme, &mut url)?;
            let port = push_pattern_port(obj, &mut url)?;
            push_pattern_pathname(obj, &mut url)?;
            push_pattern_search(obj, &mut url)?;
            Ok((url, port))
        }
        other => Err(BidiError::invalid_argument(format!(
            "invalid urlPattern type: {other}"
        ))),
    }
}

// https://w3c.github.io/webdriver-bidi/#parse-url-pattern
fn parse_url_pattern(val: &Value) -> Result<UrlPattern, BidiError> {
    let obj = require_object(val, "urlPattern")?;
    let typ = require_str(obj, "type")?;
    let (pattern_url, pattern_port) = pattern_url(typ, obj)?;
    let url = url::Url::parse(&pattern_url)
        .map_err(|e| BidiError::invalid_argument(format!("invalid URL pattern: {e}")))?;
    let has = |key: &str| typ == "string" || obj.contains_key(key);
    // https://w3c.github.io/webdriver-bidi/#parse-url-pattern — the current step maps an omitted-protocol default port to "", which makes port "80" match any special scheme's default; keep the literal port instead.
    let has_protocol = typ == "string" || obj.contains_key("protocol");
    let port = if has("port") {
        match url.port() {
            Some(port) => Some(port.to_string()),
            None if url.port_or_known_default().is_some() => {
                if has_protocol {
                    Some(String::new())
                } else {
                    pattern_port.map(|port| port.to_string())
                }
            }
            None => None,
        }
    } else {
        None
    };
    Ok(UrlPattern::Pattern {
        protocol: has("protocol").then(|| url.scheme().to_owned()),
        hostname: if has("hostname") {
            url.host_str().map(str::to_owned)
        } else {
            None
        },
        port,
        pathname: (has("pathname") && !url.path().is_empty()).then(|| url.path().to_owned()),
        search: has("search").then(|| url.query().unwrap_or_default().to_owned()),
    })
}

// https://w3c.github.io/webdriver-bidi/#command-network-removeIntercept
pub(crate) fn remove_intercept(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let raw = require_str(map, "intercept")?;
    let id = raw
        .strip_prefix("intercept-")
        .and_then(|s| s.parse::<u64>().ok())
        .map(InterceptId::new)
        .ok_or_else(|| BidiError::no_such_intercept(format!("unknown intercept: {raw}")))?;
    if !state.automation.remove_intercept(id) {
        return Err(BidiError::no_such_intercept(format!(
            "unknown intercept: {raw}"
        )));
    }
    Ok(json!({}))
}

fn parse_request_id(map: &serde_json::Map<String, Value>) -> Result<NetworkRequestId, BidiError> {
    let raw = require_str(map, "request")?;
    let n = raw
        .parse::<u64>()
        .map_err(|_| BidiError::no_such_request(format!("unknown request: {raw}")))?;
    Ok(NetworkRequestId::new(n))
}

fn parse_bidi_headers(val: &Value) -> Result<Vec<(String, String)>, BidiError> {
    let Some(arr) = val.as_array() else {
        return Err(BidiError::invalid_argument("headers must be an array"));
    };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let obj = require_object(item, "header")?;
        let name = require_str(obj, "name")?;
        let val_obj = obj
            .get("value")
            .ok_or_else(|| BidiError::invalid_argument("header.value is required"))?;
        let bytes = decode_bytes_value(val_obj)?;
        let text = String::from_utf8(bytes)
            .map_err(|_| BidiError::invalid_argument("header value must be UTF-8"))?;
        out.push((name.to_owned(), text));
    }
    Ok(out)
}

pub(crate) fn decode_bytes_value(val: &Value) -> Result<Vec<u8>, BidiError> {
    let obj = require_object(val, "bytesValue")?;
    let typ = require_str(obj, "type")?;
    let raw = require_str(obj, "value")?;
    match typ {
        "string" => Ok(raw.as_bytes().to_vec()),
        "base64" => BASE64
            .decode(raw)
            .map_err(|_| BidiError::invalid_argument("invalid base64 value")),
        other => Err(BidiError::invalid_argument(format!(
            "invalid bytesValue type: {other}"
        ))),
    }
}

fn map_resolve_error(err: InterceptResolveError) -> BidiError {
    match err {
        InterceptResolveError::NotFound | InterceptResolveError::NotOwned => {
            BidiError::no_such_request("no blocked request")
        }
        InterceptResolveError::WrongPhase => {
            BidiError::invalid_argument("request is not blocked in the expected phase")
        }
    }
}

fn cookie_list(val: &Value) -> Result<&Vec<Value>, BidiError> {
    val.as_array()
        .ok_or_else(|| BidiError::invalid_argument("cookies must be an array"))
}

// https://w3c.github.io/webdriver-bidi/#type-network-CookieHeader
fn parse_cookie_name_value(
    item: &Value,
) -> Result<(&serde_json::Map<String, Value>, String), BidiError> {
    let obj = require_object(item, "cookie")?;
    let (name, value) = storage::cookie_name_and_value(obj)?;
    Ok((obj, format!("{name}={value}")))
}

// https://w3c.github.io/webdriver-bidi/#command-network-continueRequest
fn parse_cookie_headers(val: &Value) -> Result<String, BidiError> {
    let mut header = String::new();
    for item in cookie_list(val)? {
        let (_, pair) = parse_cookie_name_value(item)?;
        if !header.is_empty() {
            header.push(';');
        }
        header.push_str(&pair);
    }
    Ok(header)
}

// https://w3c.github.io/webdriver-bidi/#type-network-SetCookieHeader
// https://w3c.github.io/webdriver-bidi/#serialize-set-cookie-header
fn parse_set_cookie_headers(val: &Value) -> Result<Vec<String>, BidiError> {
    let mut out = Vec::new();
    for item in cookie_list(val)? {
        let (obj, mut header) = parse_cookie_name_value(item)?;
        let domain = optional_str(obj, "domain")?;
        let http_only = optional_bool(obj, "httpOnly")?;
        let expiry = optional_str(obj, "expiry")?;
        let max_age = match obj.get("maxAge") {
            None => None,
            Some(v) => Some(
                v.as_i64()
                    .filter(|n| crate::session::is_safe_i64(*n))
                    .ok_or_else(|| BidiError::invalid_argument("maxAge must be an integer"))?,
            ),
        };
        let path = optional_str(obj, "path")?;
        let same_site = optional_str(obj, "sameSite")?
            .map(storage::parse_same_site)
            .transpose()?;
        let secure = optional_bool(obj, "secure")?;
        if let Some(expiry) = expiry {
            header.push_str(";Expires=");
            header.push_str(expiry);
        }
        if let Some(max_age) = max_age {
            header.push_str(";Max-Age=");
            header.push_str(&max_age.to_string());
        }
        if let Some(domain) = domain {
            header.push_str(";Domain=");
            header.push_str(domain);
        }
        if let Some(path) = path {
            header.push_str(";Path=");
            header.push_str(path);
        }
        if secure == Some(true) {
            header.push_str(";Secure");
        }
        if http_only == Some(true) {
            header.push_str(";HttpOnly");
        }
        if let Some(same_site) = same_site {
            header.push_str(";SameSite=");
            header.push_str(storage::same_site_str(same_site));
        }
        out.push(header);
    }
    Ok(out)
}

// https://w3c.github.io/webdriver-bidi/#command-network-continueRequest
pub(crate) fn continue_request(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let request_id = parse_request_id(map)?;
    let url = optional_str(map, "url")?.map(str::to_owned);
    if let Some(ref u) = url
        && url::Url::parse(u).is_err()
    {
        return Err(BidiError::invalid_argument("invalid url"));
    }
    let method = optional_str(map, "method")?.map(str::to_owned);
    let headers = match map.get("headers") {
        None => None,
        Some(v) => Some(parse_bidi_headers(v)?),
    };
    let body = match map.get("body") {
        None => None,
        Some(v) => Some(decode_bytes_value(v)?),
    };
    let cookie_header = match map.get("cookies") {
        Some(v) => Some(parse_cookie_headers(v)?),
        None => headers.as_ref().map(|list| {
            list.iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("cookie"))
                .map_or_else(String::new, |(_, value)| value.clone())
        }),
    };
    state
        .automation
        .resolve_intercept(
            request_id,
            InterceptDecision::ContinueRequest {
                url,
                method,
                headers,
                body,
                cookie_header,
            },
        )
        .map_err(map_resolve_error)?;
    Ok(json!({}))
}

// https://w3c.github.io/webdriver-bidi/#command-network-continueResponse
pub(crate) fn continue_response(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let request_id = parse_request_id(map)?;
    let status = match map.get("statusCode") {
        None => None,
        Some(v) => {
            let code = v
                .as_u64()
                .and_then(|n| u16::try_from(n).ok())
                .ok_or_else(|| BidiError::invalid_argument("invalid statusCode"))?;
            Some(code)
        }
    };
    let reason_phrase = optional_str(map, "reasonPhrase")?.map(str::to_owned);
    let headers = match map.get("headers") {
        None => None,
        Some(v) => Some(parse_bidi_headers(v)?),
    };
    let cookies = match map.get("cookies") {
        None => None,
        Some(v) => Some(parse_set_cookie_headers(v)?),
    };
    let credentials = match map.get("credentials") {
        None => None,
        Some(v) => Some(parse_auth_credentials(v)?),
    };
    state
        .automation
        .resolve_intercept(
            request_id,
            InterceptDecision::ContinueResponse {
                status,
                reason_phrase,
                headers,
                cookies,
                credentials,
            },
        )
        .map_err(map_resolve_error)?;
    Ok(json!({}))
}

// https://w3c.github.io/webdriver-bidi/#type-network-AuthCredentials
fn parse_auth_credentials(val: &Value) -> Result<AuthCredentials, BidiError> {
    let obj = require_object(val, "credentials")?;
    if require_str(obj, "type")? != "password" {
        return Err(BidiError::invalid_argument(
            "credentials.type must be \"password\"",
        ));
    }
    Ok(AuthCredentials {
        username: require_str(obj, "username")?.to_owned(),
        password: require_str(obj, "password")?.to_owned(),
    })
}

// https://w3c.github.io/webdriver-bidi/#command-network-continueWithAuth
pub(crate) fn continue_with_auth(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let request_id = parse_request_id(map)?;
    let action = match require_str(map, "action")? {
        "provideCredentials" => {
            let credentials = map
                .get("credentials")
                .ok_or_else(|| BidiError::invalid_argument("credentials is required"))?;
            AuthAction::ProvideCredentials(parse_auth_credentials(credentials)?)
        }
        "default" => AuthAction::Default,
        "cancel" => AuthAction::Cancel,
        other => {
            return Err(BidiError::invalid_argument(format!(
                "invalid action: {other}"
            )));
        }
    };
    state
        .automation
        .resolve_intercept(request_id, InterceptDecision::ContinueWithAuth(action))
        .map_err(map_resolve_error)?;
    Ok(json!({}))
}

// https://w3c.github.io/webdriver-bidi/#command-network-provideResponse
pub(crate) fn provide_response(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let request_id = parse_request_id(map)?;
    let status = match map.get("statusCode") {
        None => 200,
        Some(v) => v
            .as_u64()
            .and_then(|n| u16::try_from(n).ok())
            .ok_or_else(|| BidiError::invalid_argument("invalid statusCode"))?,
    };
    let reason_phrase = optional_str(map, "reasonPhrase")?
        .unwrap_or("OK")
        .to_owned();
    let mut headers = match map.get("headers") {
        None => Vec::new(),
        Some(v) => parse_bidi_headers(v)?,
    };
    // https://w3c.github.io/webdriver-bidi/#update-the-response
    if let Some(v) = map.get("cookies") {
        headers.extend(
            parse_set_cookie_headers(v)?
                .into_iter()
                .map(|value| ("Set-Cookie".to_owned(), value)),
        );
    }
    let body = match map.get("body") {
        None => Vec::new(),
        Some(v) => decode_bytes_value(v)?,
    };
    state
        .automation
        .resolve_intercept(
            request_id,
            InterceptDecision::ProvideResponse {
                status,
                reason_phrase,
                headers,
                body,
            },
        )
        .map_err(map_resolve_error)?;
    Ok(json!({}))
}

// https://w3c.github.io/webdriver-bidi/#command-network-failRequest
pub(crate) fn fail_request(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let request_id = parse_request_id(map)?;
    state
        .automation
        .resolve_intercept(request_id, InterceptDecision::FailRequest)
        .map_err(map_resolve_error)?;
    Ok(json!({}))
}

// https://w3c.github.io/webdriver-bidi/#command-network-setCacheBehavior
pub(crate) fn set_cache_behavior(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let behavior = require_str(map, "cacheBehavior")?;
    let disabled = match behavior {
        "default" => false,
        "bypass" => true,
        other => {
            return Err(BidiError::invalid_argument(format!(
                "invalid cacheBehavior: {other}"
            )));
        }
    };
    if let Some(ctxs) = map.get("contexts") {
        let Some(arr) = ctxs.as_array() else {
            return Err(BidiError::invalid_argument("contexts must be an array"));
        };
        if arr.is_empty() {
            return Err(BidiError::invalid_argument("contexts must not be empty"));
        }
        for item in arr {
            let Some(raw) = item.as_str() else {
                return Err(BidiError::invalid_argument("context must be a string"));
            };
            let Some((tab_id, frame)) = parse_context_id(raw) else {
                return Err(BidiError::no_such_frame(raw));
            };
            if frame != FrameId::MAIN {
                return Err(BidiError::invalid_argument(
                    "cacheBehavior context must be top-level",
                ));
            }
            let tab = state
                .browser
                .tab(tab_id)
                .map_err(|_| BidiError::no_such_frame(raw))?;
            let _ = state
                .browser
                .set_cache_disabled(tab.user_context(), disabled);
        }
    } else {
        for uc in state
            .browser
            .user_contexts()
            .unwrap_or_else(|_| vec![UserContextId::default_context()])
        {
            let _ = state.browser.set_cache_disabled(&uc, disabled);
        }
    }
    Ok(json!({}))
}

// https://fetch.spec.whatwg.org/#header-name
// https://www.rfc-editor.org/rfc/rfc9110#name-field-names
fn is_valid_header_name(name: &str) -> bool {
    !name.is_empty()
        && name.bytes().all(|byte| {
            matches!(
                byte,
                b'!' | b'#'
                    | b'$'
                    | b'%'
                    | b'&'
                    | b'\''
                    | b'*'
                    | b'+'
                    | b'-'
                    | b'.'
                    | b'^'
                    | b'_'
                    | b'`'
                    | b'|'
                    | b'~'
                    | b'0'..=b'9'
                    | b'a'..=b'z'
                    | b'A'..=b'Z'
            )
        })
}

// https://fetch.spec.whatwg.org/#header-value
// https://www.rfc-editor.org/rfc/rfc9110#name-field-values
fn is_valid_header_value(value: &str) -> bool {
    !value.starts_with([' ', '\t'])
        && !value.ends_with([' ', '\t'])
        && value
            .bytes()
            .all(|byte| byte == b'\t' || (byte >= 0x20 && byte != 0x7f))
}

async fn resolve_optional_scope(
    state: &Arc<BidiState>,
    map: &serde_json::Map<String, Value>,
) -> Result<(CollectorScope, Vec<TabHandle>), BidiError> {
    let has_ctx = map.contains_key("contexts");
    let has_uc = map.contains_key("userContexts");
    if has_ctx && has_uc {
        return Err(BidiError::invalid_argument(
            "cannot specify both contexts and userContexts",
        ));
    }
    let mut tabs = Vec::new();
    if let Some(val) = map.get("contexts") {
        let Some(arr) = val.as_array() else {
            return Err(BidiError::invalid_argument("contexts must be an array"));
        };
        if arr.is_empty() {
            return Err(BidiError::invalid_argument("contexts must not be empty"));
        }
        let mut ids = HashSet::with_capacity(arr.len());
        for item in arr {
            let Some(raw) = item.as_str() else {
                return Err(BidiError::invalid_argument("context must be a string"));
            };
            let (tab, frame) = resolve_context(state, raw).await?;
            if frame != FrameId::MAIN {
                return Err(BidiError::invalid_argument(
                    "context must be a top-level browsing context",
                ));
            }
            ids.insert(tab.id());
            tabs.push(tab);
        }
        Ok((CollectorScope::Contexts(ids), tabs))
    } else if let Some(val) = map.get("userContexts") {
        let Some(arr) = val.as_array() else {
            return Err(BidiError::invalid_argument("userContexts must be an array"));
        };
        if arr.is_empty() {
            return Err(BidiError::invalid_argument(
                "userContexts must not be empty",
            ));
        }
        let known = state.browser.user_contexts().unwrap_or_default();
        let mut ucs = HashSet::with_capacity(arr.len());
        for item in arr {
            let Some(raw) = item.as_str() else {
                return Err(BidiError::invalid_argument("userContext must be a string"));
            };
            let Some(uc) = UserContextId::parse(raw) else {
                return Err(BidiError::no_such_user_context(raw));
            };
            if !known.contains(&uc) {
                return Err(BidiError::no_such_user_context(raw));
            }
            if let Ok(ids) = state.browser.tabs(&uc) {
                for id in ids {
                    if let Ok(tab) = state.browser.tab(id) {
                        tabs.push(tab);
                    }
                }
            }
            ucs.insert(uc);
        }
        Ok((CollectorScope::UserContexts(ucs), tabs))
    } else {
        if let Ok(ids) = state.browser.all_tabs() {
            for id in ids {
                if let Ok(tab) = state.browser.tab(id) {
                    tabs.push(tab);
                }
            }
        }
        Ok((CollectorScope::Global, tabs))
    }
}

// https://w3c.github.io/webdriver-bidi/#command-network-setExtraHeaders
pub(crate) async fn set_extra_headers(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let Some(headers_val) = map.get("headers") else {
        return Err(BidiError::invalid_argument("headers is required"));
    };
    let headers = parse_bidi_headers(headers_val)?;
    for (name, value) in &headers {
        if !is_valid_header_name(name) {
            return Err(BidiError::invalid_argument(format!(
                "invalid header name: {name}"
            )));
        }
        if !is_valid_header_value(value) {
            return Err(BidiError::invalid_argument(format!(
                "invalid header value for {name}"
            )));
        }
    }
    let (_scope, tabs) = resolve_optional_scope(state, map).await?;
    for tab in tabs {
        tab.set_extra_headers(headers.clone())
            .await
            .map_err(|err| BidiError::invalid_argument(err.to_string()))?;
    }
    Ok(json!({}))
}

const MAX_COLLECTOR_ENCODED_DATA_SIZE: u64 = 100_000_000;

// https://w3c.github.io/webdriver-bidi/#command-network-addDataCollector
pub(crate) async fn add_data_collector(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let Some(dt_arr) = map.get("dataTypes").and_then(Value::as_array) else {
        return Err(BidiError::invalid_argument("dataTypes must be an array"));
    };
    if dt_arr.is_empty() {
        return Err(BidiError::invalid_argument("dataTypes must not be empty"));
    }
    let mut data_types = Vec::with_capacity(dt_arr.len());
    for item in dt_arr {
        let Some(dt) = item.as_str() else {
            return Err(BidiError::invalid_argument("dataType must be a string"));
        };
        if !matches!(dt, "request" | "response") {
            return Err(BidiError::invalid_argument(format!(
                "invalid dataType: {dt}"
            )));
        }
        data_types.push(dt.to_owned());
    }
    let Some(max_size) = map.get("maxEncodedDataSize").and_then(Value::as_u64) else {
        return Err(BidiError::invalid_argument(
            "maxEncodedDataSize must be a positive integer",
        ));
    };
    if max_size == 0 || max_size > MAX_COLLECTOR_ENCODED_DATA_SIZE {
        return Err(BidiError::invalid_argument(
            "maxEncodedDataSize out of range",
        ));
    }
    if let Some(ct) = optional_str(map, "collectorType")?
        && ct != "blob"
    {
        return Err(BidiError::invalid_argument(format!(
            "invalid collectorType: {ct}"
        )));
    }
    let (scope, _tabs) = resolve_optional_scope(state, map).await?;
    let id = random_id().unwrap_or_else(|_| "collector-1".to_owned());
    state.data_collectors.lock().await.insert(
        id.clone(),
        DataCollector {
            data_types,
            max_encoded_data_size: max_size,
            scope,
            disowned: HashSet::new(),
        },
    );
    Ok(json!({ "collector": id }))
}

fn collector_matches_tab(
    state: &Arc<BidiState>,
    collector: &DataCollector,
    tab: Option<TabId>,
) -> bool {
    match &collector.scope {
        CollectorScope::Global => true,
        CollectorScope::Contexts(set) => tab.is_some_and(|t| set.contains(&t)),
        CollectorScope::UserContexts(set) => {
            let Some(tab_id) = tab else {
                return false;
            };
            state
                .browser
                .tab(tab_id)
                .is_ok_and(|handle| set.contains(handle.user_context()))
        }
    }
}

// https://w3c.github.io/webdriver-bidi/#command-network-removeDataCollector
pub(crate) async fn remove_data_collector(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let collector_id = require_str(map, "collector")?;
    if state
        .data_collectors
        .lock()
        .await
        .remove(collector_id)
        .is_none()
    {
        return Err(BidiError::new(
            "no such network collector",
            format!("unknown collector: {collector_id}"),
        ));
    }
    Ok(json!({}))
}

// https://w3c.github.io/webdriver-bidi/#command-network-disownData
pub(crate) async fn disown_data(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let data_type = require_str(map, "dataType")?;
    if !matches!(data_type, "request" | "response") {
        return Err(BidiError::invalid_argument(format!(
            "invalid dataType: {data_type}"
        )));
    }
    let collector_id = require_str(map, "collector")?;
    let req_raw = require_str(map, "request")?;
    let mut collectors = state.data_collectors.lock().await;
    let Some(collector) = collectors.get_mut(collector_id) else {
        return Err(BidiError::new(
            "no such network collector",
            format!("unknown collector: {collector_id}"),
        ));
    };
    if data_type == "request" {
        return Err(BidiError::new(
            "no such network data",
            "request body collection is unavailable",
        ));
    }
    let Ok(req_num) = req_raw.parse::<u64>() else {
        return Err(BidiError::new(
            "no such network data",
            format!("unknown request: {req_raw}"),
        ));
    };
    let request_id = NetworkRequestId::new(req_num);
    if !collector.data_types.iter().any(|t| t == data_type) {
        return Err(BidiError::new(
            "no such network data",
            "collector does not collect this dataType",
        ));
    }
    let key = (data_type.to_owned(), request_id);
    if collector.disowned.contains(&key) {
        return Err(BidiError::new(
            "no such network data",
            "data already disowned",
        ));
    }
    let Some((body_tab, bytes)) = state
        .browser
        .network_broker()
        .response_body_with_tab(request_id)
    else {
        return Err(BidiError::new(
            "no such network data",
            "network data unavailable",
        ));
    };
    if !collector_matches_tab(state, collector, body_tab) {
        return Err(BidiError::new(
            "no such network data",
            "request is outside collector scope",
        ));
    }
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > collector.max_encoded_data_size {
        return Err(BidiError::new(
            "no such network data",
            "data exceeded collector limit",
        ));
    }
    collector.disowned.insert(key);
    Ok(json!({}))
}

fn encode_network_bytes(bytes: &[u8]) -> Value {
    match std::str::from_utf8(bytes) {
        Ok(text) => json!({ "bytes": { "type": "string", "value": text } }),
        Err(_) => json!({ "bytes": { "type": "base64", "value": BASE64.encode(bytes) } }),
    }
}

// https://w3c.github.io/webdriver-bidi/#get-collected-data
fn collected_body(
    state: &Arc<BidiState>,
    data_type: &str,
    request_id: NetworkRequestId,
) -> Option<(Option<TabId>, Vec<u8>)> {
    let broker = state.browser.network_broker();
    if data_type == "request" {
        broker.request_body_with_tab(request_id)
    } else {
        broker.response_body_with_tab(request_id)
    }
}

fn get_data_for_collector(
    state: &Arc<BidiState>,
    collector: &mut DataCollector,
    data_type: &str,
    request_id: NetworkRequestId,
    disown: bool,
) -> BidiResult {
    let key = (data_type.to_owned(), request_id);
    if !collector.data_types.iter().any(|t| t == data_type) || collector.disowned.contains(&key) {
        return Err(BidiError::new(
            "no such network data",
            "network data unavailable for collector",
        ));
    }
    let Some((body_tab, bytes)) = collected_body(state, data_type, request_id) else {
        return Err(BidiError::new(
            "no such network data",
            "network data unavailable",
        ));
    };
    if !collector_matches_tab(state, collector, body_tab) {
        return Err(BidiError::new(
            "no such network data",
            "request is outside collector scope",
        ));
    }
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > collector.max_encoded_data_size {
        return Err(BidiError::new(
            "no such network data",
            "data exceeded collector limit",
        ));
    }
    if disown {
        collector.disowned.insert(key);
    }
    Ok(encode_network_bytes(&bytes))
}

// https://w3c.github.io/webdriver-bidi/#command-network-getData
pub(crate) async fn get_data(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let data_type = require_str(map, "dataType")?;
    if !matches!(data_type, "request" | "response") {
        return Err(BidiError::invalid_argument(format!(
            "invalid dataType: {data_type}"
        )));
    }
    let collector_id = optional_str(map, "collector")?;
    let disown = optional_bool(map, "disown")?.unwrap_or(false);
    if disown && collector_id.is_none() {
        return Err(BidiError::invalid_argument(
            "disown requires collector to be specified",
        ));
    }
    let req_raw = require_str(map, "request")?;
    let Ok(req_num) = req_raw.parse::<u64>() else {
        return Err(BidiError::new(
            "no such network data",
            format!("unknown request: {req_raw}"),
        ));
    };
    let request_id = NetworkRequestId::new(req_num);
    let mut collectors = state.data_collectors.lock().await;
    if let Some(cid) = collector_id {
        let Some(collector) = collectors.get_mut(cid) else {
            return Err(BidiError::new(
                "no such network collector",
                format!("unknown collector: {cid}"),
            ));
        };
        return get_data_for_collector(state, collector, data_type, request_id, disown);
    }
    let Some((body_tab, bytes)) = collected_body(state, data_type, request_id) else {
        return Err(BidiError::new(
            "no such network data",
            "network data unavailable",
        ));
    };
    let key = (data_type.to_owned(), request_id);
    let body_len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    let mut allowed = false;
    for collector in collectors.values() {
        if collector.data_types.iter().any(|t| t == data_type)
            && !collector.disowned.contains(&key)
            && body_len <= collector.max_encoded_data_size
            && collector_matches_tab(state, collector, body_tab)
        {
            allowed = true;
            break;
        }
    }
    if !allowed {
        return Err(BidiError::new(
            "no such network data",
            "no active collector holds data for request",
        ));
    }
    drop(collectors);
    Ok(encode_network_bytes(&bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(val: &Value) -> Result<UrlPattern, BidiError> {
        parse_url_pattern(val)
    }

    fn pattern(
        protocol: Option<&str>,
        hostname: Option<&str>,
        port: Option<&str>,
        pathname: Option<&str>,
        search: Option<&str>,
    ) -> UrlPattern {
        UrlPattern::Pattern {
            protocol: protocol.map(str::to_owned),
            hostname: hostname.map(str::to_owned),
            port: port.map(str::to_owned),
            pathname: pathname.map(str::to_owned),
            search: search.map(str::to_owned),
        }
    }

    #[test]
    fn string_pattern_parses_every_component() {
        assert_eq!(
            parse(&json!({"type": "string", "pattern": "HTTPS://Example.com:443/a?b#c"})).ok(),
            Some(pattern(
                Some("https"),
                Some("example.com"),
                Some(""),
                Some("/a"),
                Some("b")
            ))
        );
    }

    #[test]
    fn cookie_headers_serialize_into_one_cookie_header() {
        let cookies = json!([
            { "name": "a", "value": { "type": "string", "value": "1" } },
            { "name": "b", "value": { "type": "base64", "value": "Mg==" } },
        ]);
        assert_eq!(parse_cookie_headers(&cookies).expect("cookies"), "a=1;b=2");
        assert_eq!(parse_cookie_headers(&json!([])).expect("empty"), "");
    }

    #[test]
    fn set_cookie_headers_serialize_attributes_in_spec_order() {
        let cookies = json!([{
            "name": "foo",
            "value": { "type": "string", "value": "bar" },
            "sameSite": "lax",
            "httpOnly": true,
            "secure": true,
            "path": "/p",
            "domain": "example.test",
            "maxAge": 60,
            "expiry": "Tue, 01 Jan 2030 00:00:00 GMT",
        }]);
        assert_eq!(
            parse_set_cookie_headers(&cookies).expect("cookies"),
            vec![
                "foo=bar;Expires=Tue, 01 Jan 2030 00:00:00 GMT;Max-Age=60;\
                 Domain=example.test;Path=/p;Secure;HttpOnly;SameSite=lax"
                    .to_owned()
            ]
        );
    }

    #[test]
    fn pattern_keeps_only_given_components() {
        assert_eq!(
            parse(&json!({"type": "pattern", "hostname": "example.com", "port": "8080"})).ok(),
            Some(pattern(None, Some("example.com"), Some("8080"), None, None))
        );
        assert_eq!(
            parse(&json!({"type": "pattern", "protocol": "file", "pathname": "x"})).ok(),
            Some(pattern(Some("file"), None, None, Some("/x"), None))
        );
        assert_eq!(
            parse(&json!({"type": "pattern", "pathname": "\\*"})).ok(),
            Some(pattern(None, None, None, Some("/*"), None))
        );
    }

    #[test]
    fn an_omitted_protocol_keeps_the_literal_port() {
        assert_eq!(
            parse(&json!({"type": "pattern", "port": "80"})).ok(),
            Some(pattern(None, None, Some("80"), None, None))
        );
        assert_eq!(
            parse(&json!({"type": "pattern", "protocol": "http", "port": "80"})).ok(),
            Some(pattern(Some("http"), None, Some(""), None, None))
        );
        assert_eq!(
            parse(&json!({"type": "pattern", "protocol": "https", "port": "443"})).ok(),
            Some(pattern(Some("https"), None, Some(""), None, None))
        );
    }

    #[test]
    fn invalid_patterns_are_rejected() {
        for val in [
            json!({"type": "string", "pattern": "foo"}),
            json!({"type": "string", "pattern": "*"}),
            json!({"type": "string", "pattern": "https://example.com:port/"}),
            json!({"type": "pattern", "protocol": ""}),
            json!({"type": "pattern", "protocol": "http:"}),
            json!({"type": "pattern", "protocol": "file", "hostname": "example.com"}),
            json!({"type": "pattern", "hostname": "abc:com"}),
            json!({"type": "pattern", "hostname": "{"}),
            json!({"type": "pattern", "port": "65536"}),
            json!({"type": "pattern", "port": "-1"}),
            json!({"type": "pattern", "pathname": "path?"}),
            json!({"type": "pattern", "search": "search#"}),
        ] {
            assert!(parse(&val).is_err(), "{val} should be rejected");
        }
        assert!(parse(&json!({"type": "pattern", "hostname": "[::1]"})).is_ok());
    }

    #[test]
    fn set_cookie_headers_reject_invalid_fields() {
        let base = json!({ "name": "a", "value": { "type": "string", "value": "1" } });
        for (key, bad) in [
            ("sameSite", json!("foo")),
            ("sameSite", json!("")),
            ("maxAge", json!(4.3)),
            ("maxAge", json!("1")),
            ("httpOnly", json!(42)),
            ("domain", json!(false)),
        ] {
            let mut cookie = base.clone();
            cookie[key] = bad;
            assert!(parse_set_cookie_headers(&json!([cookie])).is_err(), "{key}");
        }
        assert!(parse_set_cookie_headers(&json!({})).is_err());
        assert!(parse_cookie_headers(&json!([{ "name": "a" }])).is_err());
    }
}
