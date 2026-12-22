// https://w3c.github.io/webdriver-bidi/#module-browser

use crate::bidi::protocol::encode;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

use bidi_protocol::browser::{
    ClientWindowInfo, ClientWindowInfoState, CreateUserContextParameters, CreateUserContextResult,
    GetClientWindowsResult, GetUserContextsResult, RemoveUserContextParameters,
    SetClientWindowStateParameters, SetDownloadBehaviorParameters, UserContextInfo,
};
use bidi_protocol::session::{ProxyConfiguration, UserPromptHandler, UserPromptHandlerType};
use bidi_protocol::{EmptyResult, JsInt, JsUint, NonEmpty, Nullable};
use browser::{
    FrameId, PromptBehavior, PromptBehaviorMap, TabId, UserContextId, UserContextOptions,
};
#[cfg(not(target_family = "wasm"))]
use browser::{Proxy, ProxyRules, SocksProxy, SocksVersion};

use crate::bidi::BidiState;
use crate::bidi::protocol::{BidiError, BidiResult, user_context_id};
use crate::session::{SCREEN_SIZE, format_context_id, is_valid_proxy_host, parse_context_id};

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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WindowState {
    Fullscreen { restore_size: (u32, u32) },
    Maximized { restore_size: (u32, u32) },
    Minimized,
    Normal,
}

impl WindowState {
    const fn info_state(self) -> ClientWindowInfoState {
        match self {
            Self::Fullscreen { .. } => ClientWindowInfoState::Fullscreen,
            Self::Maximized { .. } => ClientWindowInfoState::Maximized,
            Self::Minimized => ClientWindowInfoState::Minimized,
            Self::Normal => ClientWindowInfoState::Normal,
        }
    }

    const fn fills_screen(self) -> bool {
        matches!(self, Self::Fullscreen { .. } | Self::Maximized { .. })
    }

    const fn is_minimized(self) -> bool {
        matches!(self, Self::Minimized)
    }

    const fn restore_size(self) -> Option<(u32, u32)> {
        match self {
            Self::Fullscreen { restore_size } | Self::Maximized { restore_size } => {
                Some(restore_size)
            }
            Self::Minimized | Self::Normal => None,
        }
    }
}

// https://w3c.github.io/webdriver-bidi/#command-browser-setClientWindowState
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RequestedState {
    Fullscreen,
    Maximized,
    Minimized,
    Normal,
}

// https://w3c.github.io/webdriver-bidi/#cddl-type-browserclientwindowrectstate
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct ClientWindowRect {
    width: Option<u32>,
    height: Option<u32>,
    x: Option<i64>,
    y: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ClientWindow {
    state: WindowState,
    x: i64,
    y: i64,
}

impl Default for ClientWindow {
    fn default() -> Self {
        Self {
            state: WindowState::Normal,
            x: 0,
            y: 0,
        }
    }
}

impl ClientWindow {
    // https://w3c.github.io/webdriver-bidi/#command-browser-setClientWindowState
    pub(crate) fn transition(
        self,
        target: RequestedState,
        rect: ClientWindowRect,
        current_size: (u32, u32),
    ) -> (Self, (u32, u32)) {
        match target {
            RequestedState::Fullscreen => (
                Self {
                    state: WindowState::Fullscreen {
                        restore_size: self.state.restore_size().unwrap_or(current_size),
                    },
                    ..self
                },
                SCREEN_SIZE,
            ),
            RequestedState::Maximized => (
                Self {
                    state: WindowState::Maximized {
                        restore_size: self.state.restore_size().unwrap_or(current_size),
                    },
                    ..self
                },
                SCREEN_SIZE,
            ),
            RequestedState::Minimized => (
                Self {
                    state: WindowState::Minimized,
                    ..self
                },
                current_size,
            ),
            RequestedState::Normal => {
                let restore_size = self.state.restore_size().unwrap_or(current_size);
                (
                    Self {
                        state: WindowState::Normal,
                        x: rect.x.unwrap_or(self.x),
                        y: rect.y.unwrap_or(self.y),
                    },
                    (
                        rect.width.unwrap_or(restore_size.0),
                        rect.height.unwrap_or(restore_size.1),
                    ),
                )
            }
        }
    }

    // https://w3c.github.io/webdriver-bidi/#command-browsingContext-activate
    const fn reactivate(self) -> Self {
        match self.state {
            WindowState::Minimized => Self {
                state: WindowState::Normal,
                ..self
            },
            _ => self,
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct ClientWindows {
    windows: HashMap<TabId, ClientWindow>,
    active: Option<TabId>,
    // https://w3c.github.io/webdriver-bidi/#command-browsingContext-create — a "tab" joins the tab strip of the active tab, a "window" starts its own.
    strips: HashMap<TabId, TabId>,
    // https://html.spec.whatwg.org/multipage/interaction.html#system-visibility-state
    selected: HashMap<TabId, TabId>,
    pushed: HashMap<TabId, browser::PageState>,
}

impl ClientWindows {
    pub(crate) fn active(&mut self, live: &[TabId]) -> Option<TabId> {
        let current = self
            .active
            .filter(|tab| live.contains(tab) && !self.get(*tab).state.is_minimized());
        let next = current.or_else(|| {
            live.iter()
                .copied()
                .find(|tab| !self.get(*tab).state.is_minimized())
        });
        self.active = next;
        next
    }

    pub(crate) fn retain_live(&mut self, live: &[TabId]) {
        self.windows.retain(|tab, _| live.contains(tab));
    }

    pub(crate) fn activate(&mut self, tab: TabId) {
        self.active = Some(tab);
        self.selected.insert(self.strip_of(tab), tab);
        if let Some(window) = self.windows.get_mut(&tab) {
            *window = window.reactivate();
        }
    }

    // https://w3c.github.io/webdriver-bidi/#command-browsingContext-create
    pub(crate) fn open(
        &mut self,
        tab: TabId,
        in_tab_strip: bool,
        background: bool,
        live: &[TabId],
    ) {
        let opener = self.active(live).filter(|active| *active != tab);
        let strip = match opener {
            Some(active) if in_tab_strip => {
                let strip = self.strip_of(active);
                self.selected.entry(strip).or_insert(active);
                strip
            }
            _ => tab,
        };
        self.strips.insert(tab, strip);
        if background {
            self.selected.entry(strip).or_insert(tab);
        } else {
            self.activate(tab);
        }
    }

    fn strip_of(&self, tab: TabId) -> TabId {
        self.strips.get(&tab).copied().unwrap_or(tab)
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#system-visibility-state
    pub(crate) fn page_focus_changes(
        &mut self,
        live: &[TabId],
    ) -> Vec<(TabId, browser::PageState)> {
        let active = self.active(live);
        let mut changes = Vec::new();
        for &tab in live {
            let strip = self.strip_of(tab);
            let selected = self
                .selected
                .get(&strip)
                .copied()
                .filter(|selected| live.contains(selected))
                .or_else(|| {
                    live.iter()
                        .copied()
                        .find(|other| self.strip_of(*other) == strip)
                });
            let focus = browser::PageState {
                hidden: selected != Some(tab) || self.get(tab).state.is_minimized(),
                unfocused: active != Some(tab),
            };
            if self.pushed.get(&tab) != Some(&focus) {
                self.pushed.insert(tab, focus);
                changes.push((tab, focus));
            }
        }
        changes
    }

    pub(crate) fn set(&mut self, tab: TabId, window: ClientWindow) {
        if window.state.is_minimized() && self.active == Some(tab) {
            self.active = None;
        }
        self.windows.insert(tab, window);
    }

    pub(crate) fn remove(&mut self, tab: TabId) {
        self.windows.remove(&tab);
        if self.active == Some(tab) {
            self.active = None;
        }
        let strip = self.strip_of(tab);
        self.strips.remove(&tab);
        self.pushed.remove(&tab);
        if self.selected.get(&strip) == Some(&tab) {
            self.selected.remove(&strip);
        }
    }

    fn get(&self, tab: TabId) -> ClientWindow {
        self.windows.get(&tab).copied().unwrap_or_default()
    }
}

fn client_window_info(
    tab: TabId,
    window: ClientWindow,
    viewport: browser::Viewport,
    active: bool,
) -> ClientWindowInfo {
    let (x, y) = if window.state.fills_screen() {
        (0, 0)
    } else {
        (window.x, window.y)
    };
    ClientWindowInfo {
        active,
        client_window: bidi_protocol::browser::ClientWindow(format_context_id(tab, FrameId::MAIN)),
        height: JsUint::from(viewport.height),
        state: window.state.info_state(),
        width: JsUint::from(viewport.width),
        x: JsInt::saturating(x),
        y: JsInt::saturating(y),
    }
}

// https://w3c.github.io/webdriver-bidi/#command-browser-getClientWindows
pub(crate) async fn get_client_windows(
    state: &Arc<BidiState>,
) -> BidiResult<GetClientWindowsResult> {
    let ids = state
        .browser
        .all_tabs()
        .map_err(|err| BidiError::unknown_error(err.to_string()))?;
    let (active, records) = {
        let mut windows = state.client_windows.lock();
        windows.retain_live(&ids);
        let active = windows.active(&ids);
        let records: Vec<ClientWindow> = ids.iter().map(|id| windows.get(*id)).collect();
        (active, records)
    };
    let mut out = Vec::with_capacity(ids.len());
    for (id, window) in ids.into_iter().zip(records) {
        let viewport = if let Ok(tab) = state.browser.tab(id) {
            tab.viewport().await.unwrap_or(browser::DEFAULT_VIEWPORT)
        } else {
            browser::DEFAULT_VIEWPORT
        };
        out.push(client_window_info(id, window, viewport, active == Some(id)));
    }
    Ok(GetClientWindowsResult {
        client_windows: out,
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
    let (window_id, target, rect) = match params {
        SetClientWindowStateParameters::Variant1(variant) => (
            variant.client_window.0,
            match variant.state {
                bidi_protocol::browser::SetClientWindowStateParametersVariant1State::Fullscreen => {
                    RequestedState::Fullscreen
                }
                bidi_protocol::browser::SetClientWindowStateParametersVariant1State::Maximized => {
                    RequestedState::Maximized
                }
                bidi_protocol::browser::SetClientWindowStateParametersVariant1State::Minimized => {
                    RequestedState::Minimized
                }
            },
            ClientWindowRect::default(),
        ),
        SetClientWindowStateParameters::Variant2(variant) => (
            variant.client_window.0,
            RequestedState::Normal,
            ClientWindowRect {
                width: window_size(variant.width, "width")?,
                height: window_size(variant.height, "height")?,
                x: variant.x.map(bidi_protocol::JsInt::get),
                y: variant.y.map(bidi_protocol::JsInt::get),
            },
        ),
    };
    let Some((tab_id, FrameId::MAIN)) = parse_context_id(&window_id) else {
        return Err(BidiError::unknown_error(format!(
            "unknown clientWindow: {window_id}"
        )));
    };
    let tab = state
        .browser
        .tab(tab_id)
        .map_err(|_| BidiError::unknown_error(format!("unknown clientWindow: {window_id}")))?;
    let _transition = state.client_window_transition.lock().await;
    let current = tab
        .viewport()
        .await
        .map_err(|err| BidiError::unknown_error(err.to_string()))?;
    let (window, target_size) = {
        let windows = state.client_windows.lock();
        windows
            .get(tab_id)
            .transition(target, rect, (current.width, current.height))
    };
    let ids = state
        .browser
        .all_tabs()
        .map_err(|err| BidiError::unknown_error(err.to_string()))?;
    if target_size != (current.width, current.height) {
        tab.set_viewport(current.with_size(target_size.0, target_size.1))
            .await
            .map_err(|err| BidiError::unknown_error(err.to_string()))?;
    }
    let active = {
        let mut windows = state.client_windows.lock();
        windows.set(tab_id, window);
        windows.active(&ids) == Some(tab_id)
    };
    sync_page_focus(state).await;
    let viewport = tab
        .viewport()
        .await
        .map_err(|err| BidiError::unknown_error(err.to_string()))?;
    Ok(client_window_info(tab_id, window, viewport, active))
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

// https://html.spec.whatwg.org/multipage/interaction.html#system-visibility-state
pub(crate) async fn sync_page_focus(state: &Arc<BidiState>) {
    let Ok(live) = state.browser.all_tabs() else {
        return;
    };
    let changes = state.client_windows.lock().page_focus_changes(&live);
    if changes.is_empty() {
        return;
    }
    for (tab, page) in changes {
        if let Ok(handle) = state.browser.tab(tab) {
            let _ = handle.set_page_state(page).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NORMAL_SIZE: (u32, u32) = (800, 600);

    fn focus(visible: bool, focused: bool) -> browser::PageState {
        browser::PageState {
            hidden: !visible,
            unfocused: !focused,
        }
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#system-visibility-state
    #[test]
    fn a_tab_hides_the_tab_it_shares_a_strip_with_and_a_window_does_not() {
        let (top, tab, window) = (TabId::new(1), TabId::new(2), TabId::new(3));
        let mut windows = ClientWindows::default();
        assert_eq!(
            windows.page_focus_changes(&[top]),
            vec![(top, focus(true, true))]
        );
        windows.open(tab, true, false, &[top, tab]);
        assert_eq!(
            windows.page_focus_changes(&[top, tab]),
            vec![(top, focus(false, false)), (tab, focus(true, true))]
        );
        windows.activate(top);
        windows.open(window, false, false, &[top, tab, window]);
        assert_eq!(
            windows.page_focus_changes(&[top, tab, window]),
            vec![
                (top, focus(true, false)),
                (tab, focus(false, false)),
                (window, focus(true, true)),
            ]
        );
        windows.remove(window);
        assert_eq!(
            windows.page_focus_changes(&[top, tab]),
            vec![(top, focus(true, true))]
        );
    }

    // https://w3c.github.io/webdriver-bidi/#command-browsingContext-create
    #[test]
    fn a_background_tab_stays_hidden_behind_the_active_tab() {
        let (top, first, second) = (TabId::new(1), TabId::new(2), TabId::new(3));
        let mut windows = ClientWindows::default();
        windows.open(first, true, true, &[top, first]);
        windows.open(second, true, true, &[top, first, second]);
        assert_eq!(
            windows.page_focus_changes(&[top, first, second]),
            vec![
                (top, focus(true, true)),
                (first, focus(false, false)),
                (second, focus(false, false)),
            ]
        );
    }

    // https://w3c.github.io/webdriver-bidi/#command-browser-getClientWindows
    #[test]
    fn active_window_follows_activation_and_close() {
        let (a, b) = (TabId::new(1), TabId::new(2));
        let mut windows = ClientWindows::default();
        assert_eq!(windows.active(&[a]), Some(a));
        windows.activate(b);
        assert_eq!(windows.active(&[a, b]), Some(b));
        windows.activate(a);
        assert_eq!(windows.active(&[a, b]), Some(a));
        windows.activate(b);
        windows.remove(b);
        assert_eq!(windows.active(&[a]), Some(a));
        assert_eq!(windows.active(&[]), None);
    }

    // https://w3c.github.io/webdriver-bidi/#type-browser-ClientWindowInfo
    #[test]
    fn window_info_pins_position_in_screen_filling_states() {
        let tab = TabId::new(3);
        let viewport = browser::DEFAULT_VIEWPORT;
        let mut window = ClientWindow {
            x: 150,
            y: 250,
            ..ClientWindow::default()
        };
        let info = client_window_info(tab, window, viewport, true);
        assert_eq!((info.x.get(), info.y.get()), (150, 250));
        assert_eq!(info.state, ClientWindowInfoState::Normal);
        for (state, pinned, expected) in [
            (
                WindowState::Maximized {
                    restore_size: NORMAL_SIZE,
                },
                true,
                ClientWindowInfoState::Maximized,
            ),
            (
                WindowState::Fullscreen {
                    restore_size: NORMAL_SIZE,
                },
                true,
                ClientWindowInfoState::Fullscreen,
            ),
            (
                WindowState::Minimized,
                false,
                ClientWindowInfoState::Minimized,
            ),
        ] {
            window.state = state;
            let info = client_window_info(tab, window, viewport, false);
            assert_eq!(info.state, expected);
            assert_eq!(info.x.get() == 0, pinned);
            assert!(!info.active);
        }
    }

    // https://w3c.github.io/webdriver-bidi/#command-browser-setClientWindowState
    #[test]
    fn maximize_then_normal_restores_the_saved_size() {
        let (maximized, size) = ClientWindow::default().transition(
            RequestedState::Maximized,
            ClientWindowRect::default(),
            NORMAL_SIZE,
        );
        assert_eq!(
            maximized.state,
            WindowState::Maximized {
                restore_size: NORMAL_SIZE,
            }
        );
        assert_eq!(size, SCREEN_SIZE);
        let (normal, size) = maximized.transition(
            RequestedState::Normal,
            ClientWindowRect::default(),
            SCREEN_SIZE,
        );
        assert_eq!(normal.state, WindowState::Normal);
        assert_eq!(size, NORMAL_SIZE);
    }

    // https://w3c.github.io/webdriver-bidi/#command-browser-setClientWindowState
    #[test]
    fn fullscreen_to_maximized_keeps_the_saved_size() {
        let (fullscreen, _) = ClientWindow::default().transition(
            RequestedState::Fullscreen,
            ClientWindowRect::default(),
            NORMAL_SIZE,
        );
        let (maximized, size) = fullscreen.transition(
            RequestedState::Maximized,
            ClientWindowRect::default(),
            SCREEN_SIZE,
        );
        assert_eq!(
            maximized.state,
            WindowState::Maximized {
                restore_size: NORMAL_SIZE,
            }
        );
        assert_eq!(size, SCREEN_SIZE);
    }

    // https://w3c.github.io/webdriver-bidi/#command-browser-setClientWindowState
    #[test]
    fn maximized_to_maximized_keeps_the_first_saved_size() {
        let (maximized, _) = ClientWindow::default().transition(
            RequestedState::Maximized,
            ClientWindowRect::default(),
            NORMAL_SIZE,
        );
        let (again, _) = maximized.transition(
            RequestedState::Maximized,
            ClientWindowRect::default(),
            SCREEN_SIZE,
        );
        assert_eq!(again.state, maximized.state);
    }

    // https://w3c.github.io/webdriver-bidi/#command-browser-setClientWindowState
    #[test]
    fn named_states_ignore_the_rect_and_keep_the_position() {
        let rect = ClientWindowRect {
            width: Some(1),
            height: Some(2),
            x: Some(3),
            y: Some(4),
        };
        let positioned = ClientWindow {
            x: 150,
            y: 250,
            ..ClientWindow::default()
        };
        for (target, expected_size) in [
            (RequestedState::Fullscreen, SCREEN_SIZE),
            (RequestedState::Maximized, SCREEN_SIZE),
            (RequestedState::Minimized, NORMAL_SIZE),
        ] {
            let (window, size) = positioned.transition(target, rect, NORMAL_SIZE);
            assert_eq!((window.x, window.y), (150, 250));
            assert_eq!(size, expected_size);
        }
    }

    // https://w3c.github.io/webdriver-bidi/#command-browser-setClientWindowState
    #[test]
    fn normal_state_applies_the_rect_and_keeps_omitted_fields() {
        let (window, size) = ClientWindow {
            x: 150,
            y: 250,
            ..ClientWindow::default()
        }
        .transition(
            RequestedState::Normal,
            ClientWindowRect {
                width: Some(650),
                height: None,
                x: Some(30),
                y: None,
            },
            NORMAL_SIZE,
        );
        assert_eq!(window.state, WindowState::Normal);
        assert_eq!((window.x, window.y), (30, 250));
        assert_eq!(size, (650, NORMAL_SIZE.1));
    }

    // https://w3c.github.io/webdriver-bidi/#command-browser-setClientWindowState
    #[test]
    fn minimized_keeps_the_current_size_and_position() {
        let (window, size) = ClientWindow {
            x: 150,
            y: 250,
            ..ClientWindow::default()
        }
        .transition(
            RequestedState::Minimized,
            ClientWindowRect::default(),
            NORMAL_SIZE,
        );
        assert_eq!(window.state, WindowState::Minimized);
        assert_eq!((window.x, window.y), (150, 250));
        assert_eq!(size, NORMAL_SIZE);
        let (restored, size) = window.transition(
            RequestedState::Normal,
            ClientWindowRect::default(),
            NORMAL_SIZE,
        );
        assert_eq!(restored.state, WindowState::Normal);
        assert_eq!(size, NORMAL_SIZE);
    }

    // https://w3c.github.io/webdriver-bidi/#command-browser-getClientWindows
    #[test]
    fn minimized_windows_are_never_active() {
        let (a, b) = (TabId::new(1), TabId::new(2));
        let mut windows = ClientWindows::default();
        windows.activate(a);
        let (minimized, _) = ClientWindow::default().transition(
            RequestedState::Minimized,
            ClientWindowRect::default(),
            NORMAL_SIZE,
        );
        windows.set(a, minimized);
        assert_eq!(windows.active(&[a]), None);
        assert_eq!(windows.active(&[a, b]), Some(b));
    }

    // https://w3c.github.io/webdriver-bidi/#command-browsingContext-activate
    #[test]
    fn activation_restores_a_minimized_window_to_normal() {
        let tab = TabId::new(1);
        let mut windows = ClientWindows::default();
        let (minimized, _) = ClientWindow {
            x: 150,
            y: 250,
            ..ClientWindow::default()
        }
        .transition(
            RequestedState::Minimized,
            ClientWindowRect::default(),
            NORMAL_SIZE,
        );
        windows.set(tab, minimized);
        assert_eq!(windows.get(tab).state, WindowState::Minimized);
        windows.activate(tab);
        assert_eq!(windows.get(tab).state, WindowState::Normal);
        assert_eq!((windows.get(tab).x, windows.get(tab).y), (150, 250));
        assert_eq!(windows.active(&[tab]), Some(tab));
    }
}
