use std::sync::Arc;

use ::extensions::{
    ExtensionApiEvent, ExtensionApiReply, ExtensionId, StructuredValue, Tab, Window,
    WindowCreateData, WindowState, WindowType, WindowUpdateInfo, WindowsApiCall, WindowsApiEvent,
};

use crate::browser::{BrowserServices, NewTabOptions, TabRegistry};
use crate::context::UserContextId;
use crate::extension::{ExtensionApi, ExtensionApiReplyExt, ExtensionCaller};
use crate::window::{TabPlacement, WindowId};

use super::tabs::{caller_window, no_current_window, no_window, resolve_url};

// https://developer.chrome.com/docs/extensions/reference/api/windows
pub(crate) struct WindowsService<'a> {
    pub(crate) registry: &'a TabRegistry,
    pub(crate) browser: &'a BrowserServices,
    pub(crate) api: &'a Arc<ExtensionApi>,
}

impl WindowsService<'_> {
    pub(crate) fn call(&self, caller: &ExtensionCaller, call: WindowsApiCall) -> ExtensionApiReply {
        match call {
            WindowsApiCall::Get {
                window_id,
                populate,
            } => self.get(caller, window_id, populate),
            WindowsApiCall::GetCurrent { populate } => self.view(
                caller,
                caller_window(self.registry, self.browser, caller),
                populate,
            ),
            WindowsApiCall::GetLastFocused { populate } => {
                let window = self.registry.windows().last_focused();
                self.view(caller, window, populate)
            }
            WindowsApiCall::GetAll {
                populate,
                window_types,
            } => self.get_all(caller, populate, &window_types),
            WindowsApiCall::Create(data) => self.create(caller, &data),
            WindowsApiCall::Update { window_id, info } => self.update(caller, window_id, &info),
            WindowsApiCall::Remove { window_id } => self.remove(caller, window_id),
        }
    }

    // https://developer.chrome.com/docs/extensions/reference/api/windows#method-get
    fn get(&self, caller: &ExtensionCaller, window_id: i64, populate: bool) -> ExtensionApiReply {
        let window = self.resolve_window(caller, window_id);
        if window.is_some_and(|window| self.registry.windows().state(window).is_none()) {
            return no_window(window_id);
        }
        self.view(caller, window, populate)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/windows#method-getAll — windowTypes defaults to normal and popup; there is no filter when the list is empty.
    fn get_all(
        &self,
        caller: &ExtensionCaller,
        populate: bool,
        window_types: &[WindowType],
    ) -> ExtensionApiReply {
        let ids = if window_types.is_empty() || window_types.contains(&WindowType::Normal) {
            self.registry.windows().ids()
        } else {
            Vec::new()
        };
        let windows = ids
            .into_iter()
            .filter_map(|id| window_view(self.api, self.registry, caller.extension, id, populate))
            .map(|window| window.to_structured())
            .collect();
        ExtensionApiReply::Value(StructuredValue::Array(windows))
    }

    // https://developer.chrome.com/docs/extensions/reference/api/windows#method-create — the URLs open as tabs of one new window in the user context of the caller.
    fn create(&self, caller: &ExtensionCaller, data: &WindowCreateData) -> ExtensionApiReply {
        if let Some(option) = unsupported_create_option(data) {
            return unsupported("create", option);
        }
        let user_context = {
            let window = caller_window(self.registry, self.browser, caller);
            let windows = self.registry.windows();
            window
                .and_then(|window| windows.user_context(window))
                .unwrap_or_else(UserContextId::default_context)
        };
        let mut urls = Vec::with_capacity(data.url.len());
        for spec in &data.url {
            match resolve_url(caller.extension, spec) {
                Ok(url) => urls.push(url),
                Err(message) => return ExtensionApiReply::error(message),
            }
        }
        if urls.is_empty() {
            urls.push("about:blank".to_owned());
        }
        let extension = caller.extension;
        let browser = self.browser.clone();
        let registry = self.registry.clone();
        let api = Arc::clone(self.api);
        let assignment = caller.assignment;
        let request_id = self.api.next_id();
        rt::spawn(async move {
            let mut window = None;
            for url in urls {
                let options = NewTabOptions {
                    user_context: user_context.clone(),
                    placement: window.map_or(TabPlacement::NewWindow, TabPlacement::Window),
                    active: window.is_none(),
                    index: None,
                };
                let handle = match browser.create_tab_with(options).await {
                    Ok(handle) => handle,
                    Err(error) => {
                        let reply = ExtensionApiReply::error(error.to_string());
                        api.respond(extension, assignment, request_id, reply);
                        return;
                    }
                };
                window = registry.windows().window_of(handle.id());
                // https://developer.chrome.com/docs/extensions/reference/api/windows#method-create — the reply describes a loading window, so each navigation continues after it is sent.
                if let Err(error) = registry.begin_navigation(handle.id(), &url) {
                    logging::debug!(target: "browser::extension", "window tab closed before it loaded: {error}");
                    continue;
                }
                rt::spawn(async move {
                    let _ = handle.goto(&url).await;
                });
            }
            let reply = window
                .and_then(|window| window_view(&api, &registry, extension, window, true))
                .map_or_else(no_current_window, |window| {
                    ExtensionApiReply::Value(window.to_structured())
                });
            api.respond(extension, assignment, request_id, reply);
        });
        ExtensionApiReply::Pending(request_id)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/windows#method-update — focus brings the window's active tab forward; geometry and window state need an on-screen frame this embedder does not have.
    fn update(
        &self,
        caller: &ExtensionCaller,
        window_id: i64,
        info: &WindowUpdateInfo,
    ) -> ExtensionApiReply {
        if let Some(option) = unsupported_update_option(info) {
            return unsupported("update", option);
        }
        let window = self.resolve_window(caller, window_id);
        let selected = window.and_then(|window| self.registry.windows().selected_tab(window));
        let (Some(window), Some(tab)) = (window, selected) else {
            return no_window(window_id);
        };
        if info.focused == Some(true) {
            if let Err(error) = self.registry.set_active(tab) {
                return ExtensionApiReply::error(error.to_string());
            }
            // https://developer.chrome.com/docs/extensions/reference/api/windows#event-onFocusChanged
            let event = ExtensionApiEvent::Windows(WindowsApiEvent::FocusChanged {
                window_id: window.to_wire(),
            });
            let _ = self.api.broadcast(caller.extension, None, &event);
        }
        self.view(caller, Some(window), false)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/windows#method-remove — closing a window closes every tab it holds.
    fn remove(&self, caller: &ExtensionCaller, window_id: i64) -> ExtensionApiReply {
        let window = self.resolve_window(caller, window_id);
        let tabs = window.map_or_else(Vec::new, |window| self.registry.windows().tabs(window));
        let (Some(window), false) = (window, tabs.is_empty()) else {
            return no_window(window_id);
        };
        let extension = caller.extension;
        let browser = self.browser.clone();
        let registry = self.registry.clone();
        let api = Arc::clone(self.api);
        let assignment = caller.assignment;
        let request_id = self.api.next_id();
        rt::spawn(async move {
            let mut reply = ExtensionApiReply::Value(StructuredValue::Null);
            for tab in tabs {
                if let Err(error) = browser.close_tab(tab).await {
                    reply = ExtensionApiReply::error(error.to_string());
                    break;
                }
            }
            if registry.windows().state(window).is_none() {
                // https://developer.chrome.com/docs/extensions/reference/api/windows#event-onRemoved — a removed window fires the event once with its id.
                let event = ExtensionApiEvent::Windows(WindowsApiEvent::Removed {
                    window_id: window.to_wire(),
                });
                let _ = api.broadcast(extension, None, &event);
            }
            api.respond(extension, assignment, request_id, reply);
        });
        ExtensionApiReply::Pending(request_id)
    }

    fn view(
        &self,
        caller: &ExtensionCaller,
        window: Option<WindowId>,
        populate: bool,
    ) -> ExtensionApiReply {
        window
            .and_then(|window| {
                window_view(self.api, self.registry, caller.extension, window, populate)
            })
            .map_or_else(no_current_window, |window| {
                ExtensionApiReply::Value(window.to_structured())
            })
    }

    // https://developer.chrome.com/docs/extensions/reference/api/windows#property-WINDOW_ID_CURRENT — the renderer cannot know the caller's window, so the browser resolves it here for every method.
    fn resolve_window(&self, caller: &ExtensionCaller, window_id: i64) -> Option<WindowId> {
        if window_id == -2 {
            caller_window(self.registry, self.browser, caller)
        } else {
            Some(WindowId::from_wire(window_id))
        }
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/windows#type-Window — every window this embedder reports is normal; a user context other than the default one is its incognito profile.
fn window_view(
    api: &ExtensionApi,
    registry: &TabRegistry,
    extension: ExtensionId,
    id: WindowId,
    populate: bool,
) -> Option<Window> {
    let (state, user_context, focused) = {
        let windows = registry.windows();
        (
            windows.state(id)?,
            windows.user_context(id)?,
            windows.focused() == Some(id),
        )
    };
    let tabs: Option<Vec<Tab>> = populate.then(|| {
        registry
            .snapshots()
            .into_iter()
            .filter(|snapshot| snapshot.window_id == id.to_wire())
            .map(|snapshot| api.tab_snapshot_view(extension, &snapshot))
            .collect()
    });
    Some(Window {
        id: id.to_wire(),
        focused,
        incognito: !user_context.is_default(),
        kind: WindowType::Normal,
        state: match state {
            crate::window::WindowState::Fullscreen => WindowState::Fullscreen,
            crate::window::WindowState::Maximized => WindowState::Maximized,
            crate::window::WindowState::Minimized => WindowState::Minimized,
            crate::window::WindowState::Normal => WindowState::Normal,
        },
        always_on_top: false,
        tabs,
    })
}

// https://developer.chrome.com/docs/extensions/reference/api/windows#method-create — every option is either answered by the embedder or rejected by name.
fn unsupported_create_option(data: &WindowCreateData) -> Option<&'static str> {
    if data.tab_id.is_some() {
        return Some("tabId");
    }
    if data.kind.is_some_and(|kind| kind != WindowType::Normal) {
        return Some("type");
    }
    if data.incognito == Some(true) {
        return Some("incognito");
    }
    if data.focused == Some(false) {
        return Some("focused");
    }
    if let Some(option) = unsupported_bounds(data.left, data.top, data.width, data.height) {
        return Some(option);
    }
    if data.state.is_some_and(|state| state != WindowState::Normal) {
        return Some("state");
    }
    if data.set_self_as_opener == Some(true) {
        return Some("setSelfAsOpener");
    }
    None
}

// https://developer.chrome.com/docs/extensions/reference/api/windows#method-update — only focus is meaningful without an on-screen frame.
fn unsupported_update_option(info: &WindowUpdateInfo) -> Option<&'static str> {
    if info.draw_attention == Some(true) {
        return Some("drawAttention");
    }
    if info.state.is_some_and(|state| state != WindowState::Normal) {
        return Some("state");
    }
    if let Some(option) = unsupported_bounds(info.left, info.top, info.width, info.height) {
        return Some(option);
    }
    if info.focused == Some(false) {
        return Some("focused");
    }
    None
}

// https://developer.chrome.com/docs/extensions/reference/api/windows#type-Window — left, top, width and height place an on-screen frame.
fn unsupported_bounds(
    left: Option<i64>,
    top: Option<i64>,
    width: Option<i64>,
    height: Option<i64>,
) -> Option<&'static str> {
    [
        ("left", left),
        ("top", top),
        ("width", width),
        ("height", height),
    ]
    .into_iter()
    .find_map(|(name, value)| value.map(|_| name))
}

fn unsupported(method: &str, option: &str) -> ExtensionApiReply {
    ExtensionApiReply::error(format!(
        "chrome.windows.{method} does not support the {option} option in tinybrowser; the embedder has no on-screen window."
    ))
}
