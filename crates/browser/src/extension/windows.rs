use std::sync::Arc;

use ::extensions::{
    ExtensionApiEvent, ExtensionApiReply, ExtensionId, StructuredValue, Tab, Window,
    WindowCreateData, WindowState, WindowType, WindowUpdateInfo, WindowsApiCall, WindowsApiEvent,
};

use crate::actor::TabId;
use crate::browser::{BrowserHandle, TabRegistry};
use crate::context::UserContextId;
use crate::extension::{ExtensionApi, ExtensionCaller};

use super::tabs::resolve_url;

// https://developer.chrome.com/docs/extensions/reference/api/windows — the embedder owns one window per user context and has no on-screen frame, so window ids come from the tab registry rather than a second map.
pub(crate) struct WindowsService<'a> {
    pub(crate) registry: &'a TabRegistry,
    pub(crate) browser: &'a BrowserHandle,
    pub(crate) api: &'a Arc<ExtensionApi>,
}

impl WindowsService<'_> {
    pub(crate) fn call(&self, caller: &ExtensionCaller, call: WindowsApiCall) -> ExtensionApiReply {
        match call {
            WindowsApiCall::Get {
                window_id,
                populate,
            } => self.get(caller, window_id, populate),
            WindowsApiCall::GetCurrent { populate }
            | WindowsApiCall::GetLastFocused { populate } => {
                let context = self.caller_context(caller);
                self.current(caller, &context, populate)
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
        let window_id = self.resolve_window(caller, window_id);
        let Some(context) = self.registry.window_context(window_id) else {
            return no_window(window_id);
        };
        ExtensionApiReply::Value(
            self.view(caller, window_id, &context, populate)
                .to_structured(),
        )
    }

    // https://developer.chrome.com/docs/extensions/reference/api/windows#method-getCurrent — the current window holds the context the call came from, and a worker with no tab answers the default window.
    fn current(
        &self,
        caller: &ExtensionCaller,
        context: &UserContextId,
        populate: bool,
    ) -> ExtensionApiReply {
        let window_id = self.registry.window_id(context);
        ExtensionApiReply::Value(
            self.view(caller, window_id, context, populate)
                .to_structured(),
        )
    }

    // https://developer.chrome.com/docs/extensions/reference/api/windows#method-getAll — windowTypes defaults to normal and popup; there is no filter when the list is empty.
    fn get_all(
        &self,
        caller: &ExtensionCaller,
        populate: bool,
        window_types: &[WindowType],
    ) -> ExtensionApiReply {
        let focused = self.registry.window_id(&self.caller_context(caller));
        let mut windows = Vec::new();
        for window_id in self.registry.window_ids() {
            let Some(context) = self.registry.window_context(window_id) else {
                continue;
            };
            if !window_types.is_empty() && !window_types.contains(&WindowType::Normal) {
                continue;
            }
            windows.push(
                window_view(
                    self.api,
                    self.registry,
                    caller.extension,
                    window_id,
                    &context,
                    populate,
                    window_id == focused,
                )
                .to_structured(),
            );
        }
        ExtensionApiReply::Value(StructuredValue::Array(windows))
    }

    // https://developer.chrome.com/docs/extensions/reference/api/windows#method-create — the embedder has no independent windows, so the URLs open as tabs in the caller's window and that window is the result.
    fn create(&self, caller: &ExtensionCaller, data: &WindowCreateData) -> ExtensionApiReply {
        if let Some(option) = unsupported_create_option(data) {
            return unsupported("create", option);
        }
        let context = self.caller_context(caller);
        let mut urls = Vec::with_capacity(data.url.len());
        for spec in &data.url {
            match resolve_url(caller.extension, spec) {
                Ok(url) => urls.push(url),
                Err(message) => return ExtensionApiReply::Error { message },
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
            for (index, url) in urls.into_iter().enumerate() {
                let handle = match browser.create_tab_at(&context, index == 0, None).await {
                    Ok(handle) => handle,
                    Err(error) => {
                        let reply = ExtensionApiReply::Error {
                            message: error.to_string(),
                        };
                        api.respond(extension, assignment, request_id, reply);
                        return;
                    }
                };
                // https://developer.chrome.com/docs/extensions/reference/api/windows#method-create — the reply describes a loading window, so each navigation continues after it is sent.
                let _ = registry.begin_navigation(handle.id(), &url);
                rt::spawn(async move {
                    let _ = handle.goto(&url).await;
                });
            }
            let window_id = registry.window_id(&context);
            let reply = ExtensionApiReply::Value(
                window_view(&api, &registry, extension, window_id, &context, true, true)
                    .to_structured(),
            );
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
        let window_id = self.resolve_window(caller, window_id);
        let Some(context) = self.registry.window_context(window_id) else {
            return no_window(window_id);
        };
        if info.focused == Some(true)
            && let Some(tab) = self
                .registry
                .active_tab(&context)
                .or_else(|| first_tab(self.registry, window_id))
            && let Err(error) = self.registry.set_active(tab)
        {
            return ExtensionApiReply::Error {
                message: error.to_string(),
            };
        }
        // https://developer.chrome.com/docs/extensions/reference/api/windows#event-onFocusChanged — the embedder has one window per user context, so focusing a window focuses the browser.
        if info.focused == Some(true) {
            let event = ExtensionApiEvent::Windows(WindowsApiEvent::FocusChanged { window_id });
            let _ = self.api.broadcast(caller.extension, None, &event);
        }
        ExtensionApiReply::Value(
            self.view(caller, window_id, &context, false)
                .to_structured(),
        )
    }

    // https://developer.chrome.com/docs/extensions/reference/api/windows#method-remove — closing a window closes every tab it holds.
    fn remove(&self, caller: &ExtensionCaller, window_id: i64) -> ExtensionApiReply {
        let window_id = self.resolve_window(caller, window_id);
        if self.registry.window_context(window_id).is_none() {
            return no_window(window_id);
        }
        let tabs: Vec<TabId> = self
            .registry
            .snapshots()
            .into_iter()
            .filter(|snapshot| snapshot.window_id == window_id)
            .map(|snapshot| snapshot.id)
            .collect();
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
                    reply = ExtensionApiReply::Error {
                        message: error.to_string(),
                    };
                    break;
                }
            }
            if matches!(reply, ExtensionApiReply::Value(_))
                && registry.remove_window(window_id).is_some()
            {
                // https://developer.chrome.com/docs/extensions/reference/api/windows#event-onRemoved — a removed window fires the event once with its id.
                let event = ExtensionApiEvent::Windows(WindowsApiEvent::Removed { window_id });
                let _ = api.broadcast(extension, None, &event);
            }
            api.respond(extension, assignment, request_id, reply);
        });
        ExtensionApiReply::Pending(request_id)
    }

    fn view(
        &self,
        caller: &ExtensionCaller,
        window_id: i64,
        context: &UserContextId,
        populate: bool,
    ) -> Window {
        let focused = self.registry.window_id(&self.caller_context(caller)) == window_id;
        window_view(
            self.api,
            self.registry,
            caller.extension,
            window_id,
            context,
            populate,
            focused,
        )
    }

    fn caller_context(&self, caller: &ExtensionCaller) -> UserContextId {
        caller.tab.map_or_else(
            || self.registry.last_focused_context(),
            |tab| {
                let tab = TabId::new(tab);
                let tab = self.browser.extension_popup_tied_tab(tab).unwrap_or(tab);
                self.registry.user_context(tab)
            },
        )
    }

    // https://developer.chrome.com/docs/extensions/reference/api/windows#property-WINDOW_ID_CURRENT — the renderer cannot know the caller's window, so the browser resolves it here for every method.
    fn resolve_window(&self, caller: &ExtensionCaller, window_id: i64) -> i64 {
        if window_id == -2 {
            self.registry.window_id(&self.caller_context(caller))
        } else {
            window_id
        }
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/windows#type-Window — every window this embedder reports is normal; a user context other than the default one is its incognito profile.
fn window_view(
    api: &ExtensionApi,
    registry: &TabRegistry,
    extension: ExtensionId,
    window_id: i64,
    context: &UserContextId,
    populate: bool,
    focused: bool,
) -> Window {
    let tabs: Option<Vec<Tab>> = populate.then(|| {
        registry
            .snapshots()
            .into_iter()
            .filter(|snapshot| snapshot.window_id == window_id)
            .map(|snapshot| api.tab_snapshot_view(extension, &snapshot))
            .collect()
    });
    Window {
        id: window_id,
        focused,
        incognito: !context.is_default(),
        kind: WindowType::Normal,
        state: WindowState::Normal,
        always_on_top: false,
        tabs,
    }
}

fn first_tab(registry: &TabRegistry, window_id: i64) -> Option<TabId> {
    registry
        .snapshots()
        .into_iter()
        .find(|snapshot| snapshot.window_id == window_id)
        .map(|snapshot| snapshot.id)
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
    ExtensionApiReply::Error {
        message: format!(
            "chrome.windows.{method} does not support the {option} option in tinybrowser; the embedder has no on-screen window."
        ),
    }
}

fn no_window(window_id: i64) -> ExtensionApiReply {
    ExtensionApiReply::Error {
        message: format!("No window with id: {window_id}."),
    }
}
