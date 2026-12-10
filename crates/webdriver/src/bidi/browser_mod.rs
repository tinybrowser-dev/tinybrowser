// https://w3c.github.io/webdriver-bidi/#module-browser

use std::sync::Arc;

use browser::{FrameId, UserContextId, UserContextOptions};
#[cfg(not(target_family = "wasm"))]
use browser::{Proxy, ProxyRules, SocksProxy, SocksVersion};
use serde_json::{Value, json};

use crate::bidi::BidiState;
use crate::bidi::protocol::{BidiError, BidiResult, optional_bool, require_object, require_str};
use crate::session::{
    CapabilityError, format_context_id, is_safe_i64, parse_bidi_prompt_handler, parse_context_id,
    validate_proxy_object,
};

// https://w3c.github.io/webdriver-bidi/#command-browser-close
pub(crate) fn close(state: &Arc<BidiState>) -> Value {
    state.flow.request_shutdown();
    json!({})
}

// https://w3c.github.io/webdriver-bidi/#command-browser-createUserContext
pub(crate) async fn create_user_context(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let accept_insecure_certs = optional_bool(map, "acceptInsecureCerts")?;
    if let Some(proxy) = map.get("proxy") {
        validate_proxy_object(proxy).map_err(capability_error)?;
        #[cfg(target_family = "wasm")]
        wasm_proxy(proxy)?;
    }
    let prompt_behavior = map
        .get("unhandledPromptBehavior")
        .map(parse_bidi_prompt_handler)
        .transpose()
        .map_err(capability_error)?;
    let options = UserContextOptions {
        accept_insecure_certs,
        prompt_behavior,
        ..UserContextOptions::default()
    };
    #[cfg(not(target_family = "wasm"))]
    let options = UserContextOptions {
        proxy: map.get("proxy").map(proxy_rules).transpose()?.flatten(),
        ..options
    };
    let id = state
        .browser
        .create_user_context_with(options)
        .await
        .map_err(user_context_error)?;
    crate::bidi::script::apply_global_preload_scripts(state, &id).await;
    Ok(json!({ "userContext": id.as_str() }))
}

fn capability_error(err: CapabilityError) -> BidiError {
    match err {
        CapabilityError::InvalidArgument(msg) | CapabilityError::SessionNotCreated(msg) => {
            BidiError::invalid_argument(msg)
        }
    }
}

fn user_context_error(error: browser::BrowserError) -> BidiError {
    match error {
        browser::BrowserError::UnsupportedUserContextOption => {
            BidiError::unsupported_operation(error.to_string())
        }
        browser::BrowserError::UnknownTab
        | browser::BrowserError::UnknownUserContext
        | browser::BrowserError::InvalidOrigin
        | browser::BrowserError::InvalidStorageState
        | browser::BrowserError::PersistFailed
        | browser::BrowserError::TabIdExhausted
        | browser::BrowserError::TooManyTabs
        | browser::BrowserError::InvalidTimeZone
        | browser::BrowserError::Stopped => BidiError::unknown_error(error.to_string()),
    }
}

// https://w3c.github.io/webdriver-bidi/#command-browser-createUserContext
#[cfg(target_family = "wasm")]
fn wasm_proxy(value: &Value) -> Result<(), BidiError> {
    match value.get("proxyType").and_then(Value::as_str) {
        Some("system" | "direct") => Ok(()),
        _ => Err(BidiError::unsupported_operation(
            "this build cannot configure a proxy per user context",
        )),
    }
}

// https://w3c.github.io/webdriver/#proxy
// https://w3c.github.io/webdriver-bidi/#type-session-ProxyConfiguration — None keeps the browser's own proxy settings.
#[cfg(not(target_family = "wasm"))]
fn proxy_rules(value: &Value) -> Result<Option<ProxyRules>, BidiError> {
    let proxy_type = value
        .get("proxyType")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match proxy_type {
        "system" => Ok(None),
        "direct" => Ok(Some(ProxyRules::default())),
        "manual" => {
            let http_proxy = |field: &str| -> Result<Option<Proxy>, BidiError> {
                value
                    .get(field)
                    .and_then(Value::as_str)
                    .map(|host| {
                        format!("http://{host}").parse::<Proxy>().map_err(|_| {
                            BidiError::unsupported_operation(format!("unsupported {field}: {host}"))
                        })
                    })
                    .transpose()
            };
            let socks = match value.get("socksProxy").and_then(Value::as_str) {
                Some(host) => {
                    let version = match value.get("socksVersion").and_then(Value::as_u64) {
                        Some(4) => SocksVersion::V4,
                        Some(5) => SocksVersion::V5,
                        other => {
                            return Err(BidiError::unsupported_operation(format!(
                                "unsupported socksVersion: {}",
                                other.map_or_else(|| "none".to_owned(), |v| v.to_string())
                            )));
                        }
                    };
                    Some(SocksProxy::new(host, version).map_err(|_| {
                        BidiError::unsupported_operation(format!("unsupported socksProxy: {host}"))
                    })?)
                }
                None => None,
            };
            let bypass =
                value
                    .get("noProxy")
                    .and_then(Value::as_array)
                    .map_or_else(Vec::new, |entries| {
                        entries
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_owned)
                            .collect()
                    });
            Ok(Some(ProxyRules {
                http: http_proxy("httpProxy")?,
                https: http_proxy("sslProxy")?,
                socks,
                bypass,
            }))
        }
        other => Err(BidiError::unsupported_operation(format!(
            "proxyType {other} is not supported"
        ))),
    }
}

// https://w3c.github.io/webdriver-bidi/#command-browser-getUserContexts
pub(crate) fn get_user_contexts(state: &Arc<BidiState>) -> BidiResult {
    let contexts = state
        .browser
        .user_contexts()
        .map_err(|err| BidiError::unknown_error(err.to_string()))?;
    let list: Vec<Value> = contexts
        .into_iter()
        .map(|uc| json!({ "userContext": uc.as_str() }))
        .collect();
    Ok(json!({ "userContexts": list }))
}

// https://w3c.github.io/webdriver-bidi/#command-browser-removeUserContext
pub(crate) async fn remove_user_context(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let raw = require_str(map, "userContext")?;
    let Some(id) = UserContextId::parse(raw) else {
        return Err(BidiError::no_such_user_context(format!(
            "unknown user context: {raw}"
        )));
    };
    if id.is_default() {
        return Err(BidiError::invalid_argument(
            "cannot remove default user context",
        ));
    }
    state
        .browser
        .remove_user_context(&id)
        .await
        .map_err(|err| match err {
            browser::BrowserError::UnknownUserContext => {
                BidiError::no_such_user_context(format!("unknown user context: {raw}"))
            }
            other => BidiError::unknown_error(other.to_string()),
        })?;
    Ok(json!({}))
}

// https://w3c.github.io/webdriver-bidi/#command-browser-getClientWindows
pub(crate) async fn get_client_windows(state: &Arc<BidiState>) -> BidiResult {
    let ids = state
        .browser
        .all_tabs()
        .map_err(|err| BidiError::unknown_error(err.to_string()))?;
    let mut windows = Vec::with_capacity(ids.len());
    for (idx, id) in ids.into_iter().enumerate() {
        let viewport = if let Ok(tab) = state.browser.tab(id) {
            tab.viewport().await.unwrap_or(browser::DEFAULT_VIEWPORT)
        } else {
            browser::DEFAULT_VIEWPORT
        };
        windows.push(json!({
            "active": idx == 0,
            "clientWindow": format_context_id(id, FrameId::MAIN),
            "height": viewport.height,
            "state": "normal",
            "width": viewport.width,
            "x": 0,
            "y": 0,
        }));
    }
    Ok(json!({ "clientWindows": windows }))
}

fn parse_js_int(val: &Value, field: &str, non_negative: bool) -> Result<i64, BidiError> {
    let n = if let Some(v) = val.as_i64() {
        v
    } else if let Some(v) = val.as_u64() {
        i64::try_from(v)
            .map_err(|_| BidiError::invalid_argument(format!("{field} out of range")))?
    } else {
        return Err(BidiError::invalid_argument(format!(
            "{field} must be an integer"
        )));
    };
    if !is_safe_i64(n) || (non_negative && n < 0) {
        return Err(BidiError::invalid_argument(format!("{field} out of range")));
    }
    Ok(n)
}

// https://w3c.github.io/webdriver-bidi/#command-browser-setClientWindowState
pub(crate) async fn set_client_window_state(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let window_id = require_str(map, "clientWindow")?;
    let window_state = require_str(map, "state")?;
    if !matches!(
        window_state,
        "fullscreen" | "maximized" | "minimized" | "normal"
    ) {
        return Err(BidiError::invalid_argument(format!(
            "invalid client window state: {window_state}"
        )));
    }
    let width = match map.get("width") {
        None => None,
        Some(v) => Some(parse_js_int(v, "width", true)?),
    };
    let height = match map.get("height") {
        None => None,
        Some(v) => Some(parse_js_int(v, "height", true)?),
    };
    let x = match map.get("x") {
        None => 0,
        Some(v) => parse_js_int(v, "x", false)?,
    };
    let y = match map.get("y") {
        None => 0,
        Some(v) => parse_js_int(v, "y", false)?,
    };
    let Some((tab_id, FrameId::MAIN)) = parse_context_id(window_id) else {
        return Err(BidiError::unknown_error(format!(
            "unknown clientWindow: {window_id}"
        )));
    };
    let tab = state
        .browser
        .tab(tab_id)
        .map_err(|_| BidiError::unknown_error(format!("unknown clientWindow: {window_id}")))?;
    let current = tab.viewport().await.unwrap_or(browser::DEFAULT_VIEWPORT);
    let new_w = width
        .and_then(|v| u32::try_from(v).ok())
        .filter(|v| *v > 0)
        .unwrap_or(current.width);
    let new_h = height
        .and_then(|v| u32::try_from(v).ok())
        .filter(|v| *v > 0)
        .unwrap_or(current.height);
    if window_state == "normal" && (width.is_some() || height.is_some()) {
        let _ = tab.set_viewport(current.with_size(new_w, new_h)).await;
    }
    let viewport = tab
        .viewport()
        .await
        .unwrap_or(current.with_size(new_w, new_h));
    Ok(json!({
        "active": true,
        "clientWindow": window_id,
        "height": viewport.height,
        "state": window_state,
        "width": viewport.width,
        "x": x,
        "y": y,
    }))
}

// https://w3c.github.io/webdriver-bidi/#command-browser-setDownloadBehavior
pub(crate) fn set_download_behavior(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let Some(behavior) = map.get("downloadBehavior") else {
        return Err(BidiError::invalid_argument("downloadBehavior is required"));
    };
    let behavior = match behavior {
        Value::Null => None,
        Value::Object(obj) => {
            let kind = require_str(obj, "type")?;
            match kind {
                "allowed" => {
                    let folder = require_str(obj, "destinationFolder")?;
                    Some(browser::DownloadBehavior::Allowed {
                        destination_folder: std::path::PathBuf::from(folder),
                    })
                }
                "denied" => Some(browser::DownloadBehavior::Denied),
                other => {
                    return Err(BidiError::invalid_argument(format!(
                        "invalid downloadBehavior type: {other}"
                    )));
                }
            }
        }
        _ => {
            return Err(BidiError::invalid_argument(
                "downloadBehavior must be an object or null",
            ));
        }
    };
    let targets = match map.get("userContexts") {
        None => vec![browser::Target::Global],
        Some(ucs) => {
            let Some(arr) = ucs.as_array() else {
                return Err(BidiError::invalid_argument("userContexts must be an array"));
            };
            if arr.is_empty() {
                return Err(BidiError::invalid_argument(
                    "userContexts must not be empty",
                ));
            }
            let known = state.browser.user_contexts().unwrap_or_default();
            let mut targets = Vec::with_capacity(arr.len());
            for item in arr {
                let Some(raw) = item.as_str() else {
                    return Err(BidiError::invalid_argument("userContext must be a string"));
                };
                let Some(uc) = UserContextId::parse(raw) else {
                    return Err(BidiError::no_such_user_context(format!(
                        "unknown user context: {raw}"
                    )));
                };
                if !known.contains(&uc) {
                    return Err(BidiError::no_such_user_context(format!(
                        "unknown user context: {raw}"
                    )));
                }
                targets.push(browser::Target::UserContext(uc));
            }
            targets
        }
    };
    // https://w3c.github.io/webdriver-bidi/#store-webdriver-configuration
    for target in targets {
        state
            .browser
            .store_emulation(
                target,
                browser::EmulationUpdate::DownloadBehavior(behavior.clone()),
            )
            .map_err(|error| BidiError::unknown_error(error.to_string()))?;
    }
    Ok(json!({}))
}
