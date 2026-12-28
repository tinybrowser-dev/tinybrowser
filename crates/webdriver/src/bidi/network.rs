// https://w3c.github.io/webdriver-bidi/#module-network

use crate::bidi::protocol::encode;
use serde_json::Value;
use std::collections::HashSet;
use std::sync::Arc;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use bidi_protocol::browser::UserContext;
use bidi_protocol::browsing_context::BrowsingContext;
use bidi_protocol::network::{
    AddDataCollectorParameters, AddDataCollectorResult, AddInterceptParameters, AddInterceptResult,
    AuthCredentials as BidiAuthCredentials, Base64Value, Base64ValueType, BytesValue,
    ContinueRequestParameters, ContinueResponseParameters, ContinueWithAuthParameters,
    ContinueWithAuthParametersVariant2Action, CookieHeader, DataType, DisownDataParameters,
    FailRequestParameters, GetDataParameters, GetDataResult, Header,
    InterceptPhase as BidiInterceptPhase, ProvideResponseParameters, RemoveDataCollectorParameters,
    RemoveInterceptParameters, SetCacheBehaviorParameters, SetCacheBehaviorParametersCacheBehavior,
    SetCookieHeader, SetExtraHeadersParameters, StringValue, StringValueType,
    UrlPattern as BidiUrlPattern,
};
use bidi_protocol::{EmptyResult, ErrorCode, JsUint, NonEmpty};
use browser::{
    AuthAction, AuthCredentials, FrameId, InterceptDecision, InterceptId, InterceptPhase,
    InterceptResolveError, InterceptScope, NetworkRequestId, TabHandle, TabId, UrlPattern,
    UserContextId,
};

use crate::bidi::browsing_context::{resolve_context, resolve_user_contexts};
use crate::bidi::protocol::{BidiError, BidiResult};
use crate::bidi::{BidiState, CollectorScope, DataCollector};
use crate::session::{parse_context_id, random_id};

// https://w3c.github.io/webdriver-bidi/#module-network
pub(crate) async fn dispatch(
    state: &Arc<BidiState>,
    command: bidi_protocol::network::Command,
) -> BidiResult<Value> {
    match command {
        bidi_protocol::network::Command::AddIntercept(params) => {
            encode(add_intercept(state, params).await)
        }
        bidi_protocol::network::Command::RemoveIntercept(params) => {
            encode(remove_intercept(state, &params))
        }
        bidi_protocol::network::Command::ContinueRequest(params) => {
            encode(continue_request(state, params))
        }
        bidi_protocol::network::Command::ContinueResponse(params) => {
            encode(continue_response(state, params))
        }
        bidi_protocol::network::Command::ContinueWithAuth(params) => {
            encode(continue_with_auth(state, params))
        }
        bidi_protocol::network::Command::ProvideResponse(params) => {
            encode(provide_response(state, params))
        }
        bidi_protocol::network::Command::FailRequest(params) => {
            encode(fail_request(state, &params))
        }
        bidi_protocol::network::Command::SetCacheBehavior(params) => {
            encode(set_cache_behavior(state, params))
        }
        bidi_protocol::network::Command::SetExtraHeaders(params) => {
            encode(set_extra_headers(state, params).await)
        }
        bidi_protocol::network::Command::AddDataCollector(params) => {
            encode(add_data_collector(state, params).await)
        }
        bidi_protocol::network::Command::RemoveDataCollector(params) => {
            encode(remove_data_collector(state, &params).await)
        }
        bidi_protocol::network::Command::DisownData(params) => {
            encode(disown_data(state, &params).await)
        }
        bidi_protocol::network::Command::GetData(params) => encode(get_data(state, params).await),
    }
}

// https://w3c.github.io/webdriver-bidi/#command-network-addIntercept
pub(crate) async fn add_intercept(
    state: &Arc<BidiState>,
    params: AddInterceptParameters,
) -> BidiResult<AddInterceptResult> {
    let phases = params
        .phases
        .into_vec()
        .into_iter()
        .map(|phase| match phase {
            BidiInterceptPhase::BeforeRequestSent => InterceptPhase::BeforeRequestSent,
            BidiInterceptPhase::ResponseStarted => InterceptPhase::ResponseStarted,
            BidiInterceptPhase::AuthRequired => InterceptPhase::AuthRequired,
        })
        .collect();
    let contexts = match &params.contexts {
        None => None,
        Some(contexts) => {
            let mut list = Vec::with_capacity(contexts.as_slice().len());
            for context in contexts.as_slice() {
                let (tab, frame) = resolve_context(state, &context.0).await?;
                if frame != FrameId::MAIN {
                    return Err(BidiError::invalid_argument(
                        "intercept context must be top-level",
                    ));
                }
                list.push(tab.id());
            }
            Some(list)
        }
    };
    let mut patterns = Vec::new();
    if let Some(patterns_params) = &params.url_patterns {
        for pattern in patterns_params {
            patterns.push(parse_url_pattern(pattern)?);
        }
    }
    let scope = match contexts {
        Some(tabs) => InterceptScope::Tabs(tabs),
        None => InterceptScope::Global,
    };
    let id = state.automation.add_intercept(phases, scope, patterns);
    Ok(AddInterceptResult {
        intercept: bidi_protocol::network::Intercept(id.to_string()),
    })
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

fn push_pattern_protocol(raw: Option<&str>, url: &mut String) -> Result<(), BidiError> {
    let Some(raw) = raw else {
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
    raw: Option<&str>,
    scheme: &str,
    url: &mut String,
) -> Result<(), BidiError> {
    let Some(raw) = raw else {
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

fn push_pattern_port(raw: Option<&str>, url: &mut String) -> Result<Option<u16>, BidiError> {
    let Some(raw) = raw else {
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

fn push_pattern_pathname(raw: Option<&str>, url: &mut String) -> Result<(), BidiError> {
    let Some(raw) = raw else {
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

fn push_pattern_search(raw: Option<&str>, url: &mut String) -> Result<(), BidiError> {
    let Some(raw) = raw else {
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
fn parse_url_pattern(pattern: &BidiUrlPattern) -> Result<UrlPattern, BidiError> {
    let (pattern_url, pattern_port, has_protocol, has_hostname, has_port, has_pathname, has_search) =
        match pattern {
            BidiUrlPattern::UrlPatternString(value) => (
                unescape_url_pattern(&value.pattern)?,
                None,
                true,
                true,
                true,
                true,
                true,
            ),
            BidiUrlPattern::UrlPatternPattern(value) => {
                let mut url = String::new();
                push_pattern_protocol(value.protocol.as_deref(), &mut url)?;
                let scheme = url.to_ascii_lowercase();
                url.push(':');
                if is_special_scheme(&scheme) {
                    url.push_str("//");
                }
                push_pattern_hostname(value.hostname.as_deref(), &scheme, &mut url)?;
                let port = push_pattern_port(value.port.as_deref(), &mut url)?;
                push_pattern_pathname(value.pathname.as_deref(), &mut url)?;
                push_pattern_search(value.search.as_deref(), &mut url)?;
                (
                    url,
                    port,
                    value.protocol.is_some(),
                    value.hostname.is_some(),
                    value.port.is_some(),
                    value.pathname.is_some(),
                    value.search.is_some(),
                )
            }
        };
    let url = url::Url::parse(&pattern_url)
        .map_err(|e| BidiError::invalid_argument(format!("invalid URL pattern: {e}")))?;
    // https://w3c.github.io/webdriver-bidi/#parse-url-pattern — the current step maps an omitted-protocol default port to "", which makes port "80" match any special scheme's default; keep the literal port instead.
    let port = if has_port {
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
        protocol: has_protocol.then(|| url.scheme().to_owned()),
        hostname: if has_hostname {
            url.host_str().map(str::to_owned)
        } else {
            None
        },
        port,
        pathname: (has_pathname && !url.path().is_empty()).then(|| url.path().to_owned()),
        search: has_search.then(|| url.query().unwrap_or_default().to_owned()),
    })
}

// https://w3c.github.io/webdriver-bidi/#command-network-removeIntercept
pub(crate) fn remove_intercept(
    state: &Arc<BidiState>,
    params: &RemoveInterceptParameters,
) -> BidiResult<EmptyResult> {
    let raw = &params.intercept.0;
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
    Ok(EmptyResult::default())
}

fn parse_request_id(
    request: &bidi_protocol::network::Request,
) -> Result<NetworkRequestId, BidiError> {
    let raw = &request.0;
    let n = raw
        .parse::<u64>()
        .map_err(|_| BidiError::no_such_request(format!("unknown request: {raw}")))?;
    Ok(NetworkRequestId::new(n))
}

fn parse_bidi_headers(headers: &[Header]) -> Result<Vec<(String, String)>, BidiError> {
    let mut out = Vec::with_capacity(headers.len());
    for header in headers {
        let bytes = decode_bytes_value(&header.value)?;
        let text = String::from_utf8(bytes)
            .map_err(|_| BidiError::invalid_argument("header value must be UTF-8"))?;
        out.push((header.name.clone(), text));
    }
    Ok(out)
}

pub(crate) fn decode_bytes_value(value: &BytesValue) -> Result<Vec<u8>, BidiError> {
    match value {
        BytesValue::StringValue(value) => Ok(value.value.as_bytes().to_vec()),
        BytesValue::Base64Value(value) => BASE64
            .decode(&value.value)
            .map_err(|_| BidiError::invalid_argument("invalid base64 value")),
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

// https://w3c.github.io/webdriver-bidi/#type-network-CookieHeader
fn cookie_pair(name: &str, value: &BytesValue) -> Result<String, BidiError> {
    let value = String::from_utf8(decode_bytes_value(value)?)
        .map_err(|_| BidiError::invalid_argument("cookie value must be UTF-8"))?;
    Ok(format!("{name}={value}"))
}

// https://w3c.github.io/webdriver-bidi/#command-network-continueRequest
fn parse_cookie_headers(cookies: &[CookieHeader]) -> Result<String, BidiError> {
    let mut header = String::new();
    for cookie in cookies {
        if !header.is_empty() {
            header.push(';');
        }
        header.push_str(&cookie_pair(&cookie.name, &cookie.value)?);
    }
    Ok(header)
}

// https://w3c.github.io/webdriver-bidi/#type-network-SetCookieHeader
// https://w3c.github.io/webdriver-bidi/#serialize-set-cookie-header
fn parse_set_cookie_headers(cookies: &[SetCookieHeader]) -> Result<Vec<String>, BidiError> {
    let mut out = Vec::new();
    for cookie in cookies {
        let mut header = cookie_pair(&cookie.name, &cookie.value)?;
        if let Some(expiry) = &cookie.expiry {
            header.push_str(";Expires=");
            header.push_str(expiry);
        }
        if let Some(max_age) = cookie.max_age {
            header.push_str(";Max-Age=");
            header.push_str(&max_age.get().to_string());
        }
        if let Some(domain) = &cookie.domain {
            header.push_str(";Domain=");
            header.push_str(domain);
        }
        if let Some(path) = &cookie.path {
            header.push_str(";Path=");
            header.push_str(path);
        }
        if cookie.secure == Some(true) {
            header.push_str(";Secure");
        }
        if cookie.http_only == Some(true) {
            header.push_str(";HttpOnly");
        }
        if let Some(same_site) = cookie.same_site {
            header.push_str(";SameSite=");
            header.push_str(same_site.as_str());
        }
        out.push(header);
    }
    Ok(out)
}

fn status_code(code: JsUint) -> Result<u16, BidiError> {
    u16::try_from(code.get()).map_err(|_| BidiError::invalid_argument("invalid statusCode"))
}

// https://w3c.github.io/webdriver-bidi/#command-network-continueRequest
pub(crate) fn continue_request(
    state: &Arc<BidiState>,
    params: ContinueRequestParameters,
) -> BidiResult<EmptyResult> {
    let request_id = parse_request_id(&params.request)?;
    if let Some(url) = &params.url
        && url::Url::parse(url).is_err()
    {
        return Err(BidiError::invalid_argument("invalid url"));
    }
    let headers = params
        .headers
        .as_ref()
        .map(|headers| parse_bidi_headers(headers))
        .transpose()?;
    let body = params.body.as_ref().map(decode_bytes_value).transpose()?;
    let cookie_header = match &params.cookies {
        Some(cookies) => Some(parse_cookie_headers(cookies)?),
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
                url: params.url,
                method: params.method,
                headers,
                body,
                cookie_header,
            },
        )
        .map_err(map_resolve_error)?;
    Ok(EmptyResult::default())
}

// https://w3c.github.io/webdriver-bidi/#type-network-AuthCredentials
fn auth_credentials(credentials: &BidiAuthCredentials) -> AuthCredentials {
    AuthCredentials {
        username: credentials.username.clone(),
        password: credentials.password.clone(),
    }
}

// https://w3c.github.io/webdriver-bidi/#command-network-continueResponse
pub(crate) fn continue_response(
    state: &Arc<BidiState>,
    params: ContinueResponseParameters,
) -> BidiResult<EmptyResult> {
    let request_id = parse_request_id(&params.request)?;
    let status = params.status_code.map(status_code).transpose()?;
    let headers = params
        .headers
        .as_ref()
        .map(|headers| parse_bidi_headers(headers))
        .transpose()?;
    let cookies = params
        .cookies
        .as_ref()
        .map(|cookies| parse_set_cookie_headers(cookies))
        .transpose()?;
    let credentials = params.credentials.as_ref().map(auth_credentials);
    state
        .automation
        .resolve_intercept(
            request_id,
            InterceptDecision::ContinueResponse {
                status,
                reason_phrase: params.reason_phrase,
                headers,
                cookies,
                credentials,
            },
        )
        .map_err(map_resolve_error)?;
    Ok(EmptyResult::default())
}

// https://w3c.github.io/webdriver-bidi/#command-network-continueWithAuth
pub(crate) fn continue_with_auth(
    state: &Arc<BidiState>,
    params: ContinueWithAuthParameters,
) -> BidiResult<EmptyResult> {
    let (request_id, action) = match params {
        ContinueWithAuthParameters::Credentials(params) => (
            parse_request_id(&params.request)?,
            AuthAction::ProvideCredentials(auth_credentials(&params.credentials)),
        ),
        ContinueWithAuthParameters::Variant2(params) => (
            parse_request_id(&params.request)?,
            match params.action {
                ContinueWithAuthParametersVariant2Action::Default => AuthAction::Default,
                ContinueWithAuthParametersVariant2Action::Cancel => AuthAction::Cancel,
            },
        ),
    };
    state
        .automation
        .resolve_intercept(request_id, InterceptDecision::ContinueWithAuth(action))
        .map_err(map_resolve_error)?;
    Ok(EmptyResult::default())
}

// https://w3c.github.io/webdriver-bidi/#command-network-provideResponse
pub(crate) fn provide_response(
    state: &Arc<BidiState>,
    params: ProvideResponseParameters,
) -> BidiResult<EmptyResult> {
    let request_id = parse_request_id(&params.request)?;
    let status = params
        .status_code
        .map(status_code)
        .transpose()?
        .unwrap_or(200);
    let reason_phrase = params.reason_phrase.unwrap_or_else(|| "OK".to_owned());
    let mut headers = params
        .headers
        .as_ref()
        .map(|headers| parse_bidi_headers(headers))
        .transpose()?
        .unwrap_or_default();
    // https://w3c.github.io/webdriver-bidi/#update-the-response
    if let Some(cookies) = &params.cookies {
        headers.extend(
            parse_set_cookie_headers(cookies)?
                .into_iter()
                .map(|value| ("Set-Cookie".to_owned(), value)),
        );
    }
    let body = params
        .body
        .as_ref()
        .map(decode_bytes_value)
        .transpose()?
        .unwrap_or_default();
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
    Ok(EmptyResult::default())
}

// https://w3c.github.io/webdriver-bidi/#command-network-failRequest
pub(crate) fn fail_request(
    state: &Arc<BidiState>,
    params: &FailRequestParameters,
) -> BidiResult<EmptyResult> {
    let request_id = parse_request_id(&params.request)?;
    state
        .automation
        .resolve_intercept(request_id, InterceptDecision::FailRequest)
        .map_err(map_resolve_error)?;
    Ok(EmptyResult::default())
}

// https://w3c.github.io/webdriver-bidi/#command-network-setCacheBehavior
pub(crate) fn set_cache_behavior(
    state: &Arc<BidiState>,
    params: SetCacheBehaviorParameters,
) -> BidiResult<EmptyResult> {
    let disabled = match params.cache_behavior {
        SetCacheBehaviorParametersCacheBehavior::Default => false,
        SetCacheBehaviorParametersCacheBehavior::Bypass => true,
    };
    if let Some(contexts) = params.contexts {
        for context in contexts.as_slice() {
            let raw = &context.0;
            let Some((tab_id, frame)) = parse_context_id(raw) else {
                return Err(BidiError::no_such_frame(raw.as_str()));
            };
            if frame != FrameId::MAIN {
                return Err(BidiError::invalid_argument(
                    "cacheBehavior context must be top-level",
                ));
            }
            let tab = state
                .browser
                .tab(tab_id)
                .map_err(|_| BidiError::no_such_frame(raw.as_str()))?;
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
    Ok(EmptyResult::default())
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
    contexts: Option<&NonEmpty<BrowsingContext>>,
    user_contexts: Option<&NonEmpty<UserContext>>,
) -> Result<(CollectorScope, Vec<TabHandle>), BidiError> {
    match (contexts, user_contexts) {
        (Some(_), Some(_)) => Err(BidiError::invalid_argument(
            "cannot specify both contexts and userContexts",
        )),
        (Some(contexts), None) => {
            let mut ids = HashSet::with_capacity(contexts.as_slice().len());
            let mut tabs = Vec::with_capacity(contexts.as_slice().len());
            for context in contexts.as_slice() {
                let (tab, frame) = resolve_context(state, &context.0).await?;
                if frame != FrameId::MAIN {
                    return Err(BidiError::invalid_argument(
                        "context must be a top-level browsing context",
                    ));
                }
                ids.insert(tab.id());
                tabs.push(tab);
            }
            Ok((CollectorScope::Contexts(ids), tabs))
        }
        (None, Some(user_contexts)) => {
            let resolved = resolve_user_contexts(state, user_contexts)?;
            let mut ucs = HashSet::with_capacity(resolved.len());
            let mut tabs = Vec::new();
            for uc in resolved {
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
        }
        (None, None) => {
            let mut tabs = Vec::new();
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
}

// https://w3c.github.io/webdriver-bidi/#command-network-setExtraHeaders
pub(crate) async fn set_extra_headers(
    state: &Arc<BidiState>,
    params: SetExtraHeadersParameters,
) -> BidiResult<EmptyResult> {
    let headers = parse_bidi_headers(&params.headers)?;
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
    let (_scope, tabs) = resolve_optional_scope(
        state,
        params.contexts.as_ref(),
        params.user_contexts.as_ref(),
    )
    .await?;
    for tab in tabs {
        tab.set_extra_headers(headers.clone())
            .await
            .map_err(|err| BidiError::invalid_argument(err.to_string()))?;
    }
    Ok(EmptyResult::default())
}

const MAX_COLLECTOR_ENCODED_DATA_SIZE: u64 = 100_000_000;

// https://w3c.github.io/webdriver-bidi/#command-network-addDataCollector
pub(crate) async fn add_data_collector(
    state: &Arc<BidiState>,
    params: AddDataCollectorParameters,
) -> BidiResult<AddDataCollectorResult> {
    let data_types: Vec<String> = params
        .data_types
        .into_vec()
        .into_iter()
        .map(|data_type| data_type.as_str().to_owned())
        .collect();
    let max_size = params.max_encoded_data_size.get();
    if max_size == 0 || max_size > MAX_COLLECTOR_ENCODED_DATA_SIZE {
        return Err(BidiError::invalid_argument(
            "maxEncodedDataSize out of range",
        ));
    }
    let (scope, _tabs) = resolve_optional_scope(
        state,
        params.contexts.as_ref(),
        params.user_contexts.as_ref(),
    )
    .await?;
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
    Ok(AddDataCollectorResult {
        collector: bidi_protocol::network::Collector(id),
    })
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
pub(crate) async fn remove_data_collector(
    state: &Arc<BidiState>,
    params: &RemoveDataCollectorParameters,
) -> BidiResult<EmptyResult> {
    let collector_id = &params.collector.0;
    if state
        .data_collectors
        .lock()
        .await
        .remove(collector_id)
        .is_none()
    {
        return Err(BidiError::new(
            ErrorCode::NoSuchNetworkCollector,
            format!("unknown collector: {collector_id}"),
        ));
    }
    Ok(EmptyResult::default())
}

// https://w3c.github.io/webdriver-bidi/#command-network-disownData
pub(crate) async fn disown_data(
    state: &Arc<BidiState>,
    params: &DisownDataParameters,
) -> BidiResult<EmptyResult> {
    let data_type = params.data_type.as_str();
    let collector_id = &params.collector.0;
    let mut collectors = state.data_collectors.lock().await;
    let Some(collector) = collectors.get_mut(collector_id) else {
        return Err(BidiError::new(
            ErrorCode::NoSuchNetworkCollector,
            format!("unknown collector: {collector_id}"),
        ));
    };
    if params.data_type == DataType::Request {
        return Err(BidiError::new(
            ErrorCode::NoSuchNetworkData,
            "request body collection is unavailable",
        ));
    }
    let req_raw = &params.request.0;
    let Ok(req_num) = req_raw.parse::<u64>() else {
        return Err(BidiError::new(
            ErrorCode::NoSuchNetworkData,
            format!("unknown request: {req_raw}"),
        ));
    };
    let request_id = NetworkRequestId::new(req_num);
    if !collector.data_types.iter().any(|t| t == data_type) {
        return Err(BidiError::new(
            ErrorCode::NoSuchNetworkData,
            "collector does not collect this dataType",
        ));
    }
    let key = (data_type.to_owned(), request_id);
    if collector.disowned.contains(&key) {
        return Err(BidiError::new(
            ErrorCode::NoSuchNetworkData,
            "data already disowned",
        ));
    }
    let Some((body_tab, bytes)) = state
        .browser
        .network_broker()
        .response_body_with_tab(request_id)
    else {
        return Err(BidiError::new(
            ErrorCode::NoSuchNetworkData,
            "network data unavailable",
        ));
    };
    if !collector_matches_tab(state, collector, body_tab) {
        return Err(BidiError::new(
            ErrorCode::NoSuchNetworkData,
            "request is outside collector scope",
        ));
    }
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > collector.max_encoded_data_size {
        return Err(BidiError::new(
            ErrorCode::NoSuchNetworkData,
            "data exceeded collector limit",
        ));
    }
    collector.disowned.insert(key);
    Ok(EmptyResult::default())
}

fn encode_network_bytes(bytes: &[u8]) -> BytesValue {
    match std::str::from_utf8(bytes) {
        Ok(text) => BytesValue::StringValue(StringValue {
            r#type: StringValueType::String,
            value: text.to_owned(),
        }),
        Err(_) => BytesValue::Base64Value(Base64Value {
            r#type: Base64ValueType::Base64,
            value: BASE64.encode(bytes),
        }),
    }
}

// https://w3c.github.io/webdriver-bidi/#get-collected-data
fn collected_body(
    state: &Arc<BidiState>,
    data_type: &str,
    request_id: NetworkRequestId,
) -> Option<(Option<TabId>, bytes::Bytes)> {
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
) -> BidiResult<BytesValue> {
    let key = (data_type.to_owned(), request_id);
    if !collector.data_types.iter().any(|t| t == data_type) || collector.disowned.contains(&key) {
        return Err(BidiError::new(
            ErrorCode::NoSuchNetworkData,
            "network data unavailable for collector",
        ));
    }
    let Some((body_tab, bytes)) = collected_body(state, data_type, request_id) else {
        return Err(BidiError::new(
            ErrorCode::NoSuchNetworkData,
            "network data unavailable",
        ));
    };
    if !collector_matches_tab(state, collector, body_tab) {
        return Err(BidiError::new(
            ErrorCode::NoSuchNetworkData,
            "request is outside collector scope",
        ));
    }
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > collector.max_encoded_data_size {
        return Err(BidiError::new(
            ErrorCode::NoSuchNetworkData,
            "data exceeded collector limit",
        ));
    }
    if disown {
        collector.disowned.insert(key);
    }
    Ok(encode_network_bytes(&bytes))
}

// https://w3c.github.io/webdriver-bidi/#command-network-getData
pub(crate) async fn get_data(
    state: &Arc<BidiState>,
    params: GetDataParameters,
) -> BidiResult<GetDataResult> {
    let data_type = params.data_type.as_str();
    let disown = params.disown.unwrap_or(false);
    if disown && params.collector.is_none() {
        return Err(BidiError::invalid_argument(
            "disown requires collector to be specified",
        ));
    }
    let req_raw = &params.request.0;
    let Ok(req_num) = req_raw.parse::<u64>() else {
        return Err(BidiError::new(
            ErrorCode::NoSuchNetworkData,
            format!("unknown request: {req_raw}"),
        ));
    };
    let request_id = NetworkRequestId::new(req_num);
    let mut collectors = state.data_collectors.lock().await;
    if let Some(collector_id) = params.collector.as_ref() {
        let collector_id = &collector_id.0;
        let Some(collector) = collectors.get_mut(collector_id) else {
            return Err(BidiError::new(
                ErrorCode::NoSuchNetworkCollector,
                format!("unknown collector: {collector_id}"),
            ));
        };
        let bytes = get_data_for_collector(state, collector, data_type, request_id, disown)?;
        return Ok(GetDataResult { bytes });
    }
    let Some((body_tab, bytes)) = collected_body(state, data_type, request_id) else {
        return Err(BidiError::new(
            ErrorCode::NoSuchNetworkData,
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
            ErrorCode::NoSuchNetworkData,
            "no active collector holds data for request",
        ));
    }
    drop(collectors);
    Ok(GetDataResult {
        bytes: encode_network_bytes(&bytes),
    })
}
