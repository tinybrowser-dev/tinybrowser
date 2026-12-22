// https://w3c.github.io/webdriver-bidi/#module-browser

use crate::bidi::protocol::encode;
use serde_json::Value;
use std::sync::Arc;

use bidi_protocol::browser::{
    ClientWindow, ClientWindowInfo, ClientWindowInfoState, CreateUserContextParameters,
    CreateUserContextResult, GetClientWindowsResult, GetUserContextsResult,
    RemoveUserContextParameters, SetClientWindowStateParameters, SetDownloadBehaviorParameters,
    UserContextInfo,
};
use bidi_protocol::session::{ProxyConfiguration, UserPromptHandler, UserPromptHandlerType};
use bidi_protocol::{EmptyResult, JsInt, JsUint, NonEmpty, Nullable};
use browser::{
    PromptBehavior, PromptBehaviorMap, UserContextId, UserContextOptions, Window, WindowBounds,
    WindowId, WindowState, WindowStateRequest,
};
#[cfg(not(target_family = "wasm"))]
use browser::{Proxy, ProxyRules, SocksProxy, SocksVersion};

use crate::bidi::BidiState;
use crate::bidi::protocol::{BidiError, BidiResult, user_context_id};
use crate::session::is_valid_proxy_host;

// https://w3c.github.io/webdriver-bidi/#module-browser
pub(crate) async fn dispatch(
    state: &Arc<BidiState>,
    command: bidi_protocol::browser::Command,
) -> BidiResult<Value> {
    match command {
        bidi_protocol::browser::Command::Close(_) => encode(Ok(close(state))),
        bidi_protocol::browser::Command::CreateUserContext(params) => {
            encode(create_user_context(state, params).await)
        }
        bidi_protocol::browser::Command::GetUserContexts(_) => encode(get_user_contexts(state)),
        bidi_protocol::browser::Command::RemoveUserContext(params) => {
            encode(remove_user_context(state, params).await)
        }
        bidi_protocol::browser::Command::GetClientWindows(_) => {
            encode(get_client_windows(state).await)
        }
        bidi_protocol::browser::Command::SetClientWindowState(params) => {
            encode(set_client_window_state(state, params).await)
        }
        bidi_protocol::browser::Command::SetDownloadBehavior(params) => {
            encode(set_download_behavior(state, params).await)
        }
    }
}

// https://w3c.github.io/webdriver-bidi/#command-browser-close
pub(crate) fn close(state: &Arc<BidiState>) -> EmptyResult {
    state.flow.request_shutdown();
    EmptyResult::default()
}

// https://w3c.github.io/webdriver-bidi/#command-browser-createUserContext
pub(crate) async fn create_user_context(
    state: &Arc<BidiState>,
    params: CreateUserContextParameters,
) -> BidiResult<CreateUserContextResult> {
    if let Some(proxy) = &params.proxy {
        validate_proxy(proxy)?;
        #[cfg(target_family = "wasm")]
        wasm_proxy(proxy)?;
    }
    let prompt_behavior = params
        .unhandled_prompt_behavior
        .as_ref()
        .map(prompt_behavior_map);
    let options = UserContextOptions {
        accept_insecure_certs: params.accept_insecure_certs,
        prompt_behavior,
        ..UserContextOptions::default()
    };
    #[cfg(not(target_family = "wasm"))]
    let options = UserContextOptions {
        proxy: params
            .proxy
            .as_ref()
            .map(proxy_rules)
            .transpose()?
            .flatten(),
        ..options
    };
    let id = state
        .browser
        .create_user_context_with(options)
        .await
        .map_err(user_context_error)?;
    crate::bidi::script::apply_global_preload_scripts(state, &id).await;
    Ok(UserContextInfo {
        user_context: user_context_id(&id),
    })
}

fn user_context_error(error: browser::BrowserError) -> BidiError {
    match error {
        browser::BrowserError::UnsupportedUserContextOption => {
            BidiError::unsupported_operation(error.to_string())
        }
        browser::BrowserError::UnknownTab
        | browser::BrowserError::UnknownWindow
        | browser::BrowserError::UnknownUserContext
        | browser::BrowserError::InvalidOrigin
        | browser::BrowserError::InvalidStorageState
        | browser::BrowserError::PersistFailed
        | browser::BrowserError::TabIdExhausted
        | browser::BrowserError::TooManyTabs
        | browser::BrowserError::InvalidTimeZone
        | browser::BrowserError::OffscreenExists
        | browser::BrowserError::UnknownDownload
        | browser::BrowserError::ServiceWorker(_)
        | browser::BrowserError::Stopped => BidiError::unknown_error(error.to_string()),
    }
}

// https://w3c.github.io/webdriver-bidi/#type-session-UserPromptHandler
fn prompt_behavior_map(handler: &UserPromptHandler) -> PromptBehaviorMap {
    fn behavior(handler: UserPromptHandlerType) -> PromptBehavior {
        match handler {
            UserPromptHandlerType::Accept => PromptBehavior::Accept,
            UserPromptHandlerType::Dismiss => PromptBehavior::Dismiss,
            UserPromptHandlerType::Ignore => PromptBehavior::Ignore,
        }
    }
    PromptBehaviorMap {
        alert: handler.alert.map(behavior),
        before_unload: handler.before_unload.map(behavior),
        confirm: handler.confirm.map(behavior),
        default: handler.default.map(behavior),
        file: handler.file.map(behavior),
        prompt: handler.prompt.map(behavior),
        fallback_default: None,
    }
}

// https://w3c.github.io/webdriver/#proxy
// https://w3c.github.io/webdriver-bidi/#type-session-ProxyConfiguration — socksProxy and socksVersion are a pair in the CDDL group, which the generated type splits into two optional fields.
fn validate_proxy(proxy: &ProxyConfiguration) -> Result<(), BidiError> {
    match proxy {
        ProxyConfiguration::ManualProxyConfiguration(manual) => {
            for (field, host) in [
                ("httpProxy", manual.http_proxy.as_deref()),
                ("sslProxy", manual.ssl_proxy.as_deref()),
            ] {
                if let Some(host) = host
                    && !is_valid_proxy_host(host)
                {
                    return Err(BidiError::invalid_argument(format!(
                        "invalid {field}: {host}"
                    )));
                }
            }
            if manual.socks_proxy.is_some() != manual.socks_version.is_some() {
                return Err(BidiError::invalid_argument(
                    "socksProxy and socksVersion must be provided together",
                ));
            }
            if let Some(host) = manual.socks_proxy.as_deref()
                && !is_valid_proxy_host(host)
            {
                return Err(BidiError::invalid_argument(format!(
                    "invalid socksProxy: {host}"
                )));
            }
            Ok(())
        }
        ProxyConfiguration::AutodetectProxyConfiguration(_)
        | ProxyConfiguration::DirectProxyConfiguration(_)
        | ProxyConfiguration::PacProxyConfiguration(_)
        | ProxyConfiguration::SystemProxyConfiguration(_) => Ok(()),
    }
}

// https://w3c.github.io/webdriver-bidi/#command-browser-createUserContext
#[cfg(target_family = "wasm")]
fn wasm_proxy(proxy: &ProxyConfiguration) -> Result<(), BidiError> {
    match proxy {
        ProxyConfiguration::SystemProxyConfiguration(_)
        | ProxyConfiguration::DirectProxyConfiguration(_) => Ok(()),
        ProxyConfiguration::AutodetectProxyConfiguration(_)
        | ProxyConfiguration::ManualProxyConfiguration(_)
        | ProxyConfiguration::PacProxyConfiguration(_) => Err(BidiError::unsupported_operation(
            "this build cannot configure a proxy per user context",
        )),
    }
}

// https://w3c.github.io/webdriver/#proxy
// https://w3c.github.io/webdriver-bidi/#type-session-ProxyConfiguration — None keeps the browser's own proxy settings.
#[cfg(not(target_family = "wasm"))]
fn proxy_rules(proxy: &ProxyConfiguration) -> Result<Option<ProxyRules>, BidiError> {
    match proxy {
        ProxyConfiguration::SystemProxyConfiguration(_) => Ok(None),
        ProxyConfiguration::DirectProxyConfiguration(_) => Ok(Some(ProxyRules::default())),
        ProxyConfiguration::ManualProxyConfiguration(manual) => {
            let http_proxy =
                |field: &str, host: Option<&str>| -> Result<Option<Proxy>, BidiError> {
                    host.map(|host| {
                        format!("http://{host}").parse::<Proxy>().map_err(|_| {
                            BidiError::unsupported_operation(format!("unsupported {field}: {host}"))
                        })
                    })
                    .transpose()
                };
            let socks = match manual.socks_proxy.as_deref() {
                Some(host) => {
                    let version = match manual
                        .socks_version
                        .map(bidi_protocol::session::ManualProxyConfigurationSocksVersion::get)
                    {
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
            Ok(Some(ProxyRules {
                http: http_proxy("httpProxy", manual.http_proxy.as_deref())?,
                https: http_proxy("sslProxy", manual.ssl_proxy.as_deref())?,
                socks,
                bypass: manual.no_proxy.clone().unwrap_or_default(),
            }))
        }
        ProxyConfiguration::AutodetectProxyConfiguration(_) => Err(
            BidiError::unsupported_operation("proxyType autodetect is not supported"),
        ),
        ProxyConfiguration::PacProxyConfiguration(_) => Err(BidiError::unsupported_operation(
            "proxyType pac is not supported",
        )),
    }
}

// https://w3c.github.io/webdriver-bidi/#command-browser-getUserContexts
pub(crate) fn get_user_contexts(state: &Arc<BidiState>) -> BidiResult<GetUserContextsResult> {
    let contexts = state
        .browser
        .user_contexts()
        .map_err(|err| BidiError::unknown_error(err.to_string()))?;
    let list: Vec<UserContextInfo> = contexts
        .into_iter()
        .map(|uc| UserContextInfo {
            user_context: user_context_id(&uc),
        })
        .collect();
    let user_contexts =
        NonEmpty::new(list).ok_or_else(|| BidiError::unknown_error("no user contexts"))?;
    Ok(GetUserContextsResult { user_contexts })
}

// https://w3c.github.io/webdriver-bidi/#command-browser-removeUserContext
pub(crate) async fn remove_user_context(
    state: &Arc<BidiState>,
    params: RemoveUserContextParameters,
) -> BidiResult<EmptyResult> {
    let raw = params.user_context.0;
    let Some(id) = UserContextId::parse(raw.as_str()) else {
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
    Ok(EmptyResult::default())
}

// https://w3c.github.io/webdriver-bidi/#type-browser-ClientWindowInfo
fn client_window_info(window: Window) -> ClientWindowInfo {
    ClientWindowInfo {
        active: window.focused,
        client_window: client_window(window.id),
        height: JsUint::from(window.height),
        state: match window.state {
            WindowState::Fullscreen => ClientWindowInfoState::Fullscreen,
            WindowState::Maximized => ClientWindowInfoState::Maximized,
            WindowState::Minimized => ClientWindowInfoState::Minimized,
            WindowState::Normal => ClientWindowInfoState::Normal,
        },
        width: JsUint::from(window.width),
        x: JsInt::saturating(window.x),
        y: JsInt::saturating(window.y),
    }
}

// https://w3c.github.io/webdriver-bidi/#type-browser-ClientWindow
pub(crate) fn client_window(id: WindowId) -> ClientWindow {
    ClientWindow(id.to_string())
}

// https://w3c.github.io/webdriver-bidi/#command-browser-getClientWindows
pub(crate) async fn get_client_windows(
    state: &Arc<BidiState>,
) -> BidiResult<GetClientWindowsResult> {
    let windows = state
        .browser
        .windows()
        .await
        .map_err(|err| BidiError::unknown_error(err.to_string()))?;
    Ok(GetClientWindowsResult {
        client_windows: windows.into_iter().map(client_window_info).collect(),
    })
}

fn window_size(value: Option<JsUint>, field: &str) -> Result<Option<u32>, BidiError> {
    let Some(value) = value else {
        return Ok(None);
    };
    let size = u32::try_from(value.get())
        .map_err(|_| BidiError::invalid_argument(format!("{field} out of range")))?;
    Ok((size > 0).then_some(size))
}

// https://w3c.github.io/webdriver-bidi/#command-browser-setClientWindowState — WPT set_client_window_state/invalid.py expects "unknown error", not "no such client window", for an unknown clientWindow.
pub(crate) async fn set_client_window_state(
    state: &Arc<BidiState>,
    params: SetClientWindowStateParameters,
) -> BidiResult<ClientWindowInfo> {
    use bidi_protocol::browser::SetClientWindowStateParametersVariant1State as NamedState;
    let (raw, request) = match params {
        SetClientWindowStateParameters::Variant1(variant) => (
            variant.client_window.0,
            match variant.state {
                NamedState::Fullscreen => WindowStateRequest::Fullscreen,
                NamedState::Maximized => WindowStateRequest::Maximized,
                NamedState::Minimized => WindowStateRequest::Minimized,
            },
        ),
        SetClientWindowStateParameters::Variant2(variant) => (
            variant.client_window.0,
            WindowStateRequest::Normal(WindowBounds {
                x: variant.x.map(JsInt::get),
                y: variant.y.map(JsInt::get),
                width: window_size(variant.width, "width")?,
                height: window_size(variant.height, "height")?,
            }),
        ),
    };
    let id = WindowId::parse(&raw)
        .ok_or_else(|| BidiError::unknown_error(format!("unknown clientWindow: {raw}")))?;
    state
        .browser
        .set_window_state(id, request)
        .await
        .map(client_window_info)
        .map_err(|err| BidiError::unknown_error(err.to_string()))
}

// https://w3c.github.io/webdriver-bidi/#command-browser-setDownloadBehavior
pub(crate) async fn set_download_behavior(
    state: &Arc<BidiState>,
    params: SetDownloadBehaviorParameters,
) -> BidiResult<EmptyResult> {
    let behavior = match params.download_behavior {
        Nullable::Null => None,
        Nullable::Value(bidi_protocol::browser::DownloadBehavior::DownloadBehaviorAllowed(
            allowed,
        )) => Some(browser::DownloadBehavior::Allowed {
            destination_folder: std::path::PathBuf::from(allowed.destination_folder),
            naming: browser::DownloadNaming::SuggestedFilename,
        }),
        Nullable::Value(bidi_protocol::browser::DownloadBehavior::DownloadBehaviorDenied(_)) => {
            Some(browser::DownloadBehavior::Denied)
        }
    };
    let targets = crate::bidi::emulation::resolve_configuration_targets(
        state,
        None,
        params.user_contexts.as_ref(),
    )
    .await?;
    #[cfg(target_family = "wasm")]
    if matches!(behavior, Some(browser::DownloadBehavior::Allowed { .. })) {
        return Err(BidiError::unsupported_operation(
            "this build cannot save downloads: downloadBehavior \"allowed\" needs a filesystem",
        ));
    }
    // https://w3c.github.io/webdriver-bidi/#store-webdriver-configuration
    crate::bidi::emulation::store_configuration(
        state,
        targets,
        crate::bidi::emulation::Configuration::DownloadBehavior(behavior),
    )
    .await
}
