use std::sync::Arc;

use ::extensions::{
    ExtensionApiCall, ExtensionApiReply, ExtensionId, ImageFormat, MatchPattern, StructuredValue,
    Tab, TabCreateProperties, TabQuery, TabUpdateProperties, TabsApiCall,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use url::Url;

use crate::actor::{TabHandle, TabId};
use crate::browser::{BrowserServices, NewTabOptions, RegistryError, TabRegistry, TabSnapshot};
use crate::context::UserContextId;
use crate::extension::{ExtensionApi, ExtensionApiReplyExt, ExtensionCaller, extension_url};
use crate::window::{TabPlacement, WindowId};

// https://developer.chrome.com/docs/extensions/reference/api/tabs — the tab service owns the browser operations; the extension layer owns the protocol types and the per-extension redaction.
pub(crate) struct TabsService<'a> {
    pub(crate) registry: &'a TabRegistry,
    pub(crate) browser: &'a BrowserServices,
    pub(crate) api: &'a Arc<ExtensionApi>,
}

impl TabsService<'_> {
    pub(crate) fn call(&self, caller: &ExtensionCaller, call: TabsApiCall) -> ExtensionApiReply {
        match call {
            // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-group — messaging and group membership live with the extension state the API owns.
            TabsApiCall::SendMessage { .. }
            | TabsApiCall::Connect { .. }
            | TabsApiCall::Group { .. }
            | TabsApiCall::Ungroup { .. }
            | TabsApiCall::Move { .. } => self.api.dispatch(caller, ExtensionApiCall::Tabs(call)),
            TabsApiCall::Get { tab_id } => self.get(caller, tab_id),
            TabsApiCall::GetCurrent => self.get_current(caller),
            TabsApiCall::Query { query } => self.query(caller, &query),
            TabsApiCall::Create { properties } => self.create(caller, properties),
            TabsApiCall::Update { tab_id, properties } => self.update(caller, tab_id, properties),
            TabsApiCall::Remove { tab_ids } => self.remove(caller, tab_ids),
            TabsApiCall::Reload {
                tab_id,
                bypass_cache,
            } => self.reload(caller, tab_id, bypass_cache),
            TabsApiCall::CaptureVisibleTab {
                window_id,
                format,
                quality,
            } => self.capture_visible_tab(caller, window_id, format, quality),
            TabsApiCall::GetZoom { tab_id } => self.get_zoom(caller, tab_id),
        }
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-getZoom — this embedder has no zoom control, so every document renders at the default factor.
    fn get_zoom(&self, caller: &ExtensionCaller, tab_id: Option<i64>) -> ExtensionApiReply {
        if let Some(tab_id) = tab_id {
            if self.lookup(tab_id).is_none() {
                return no_tab(tab_id);
            }
        } else if self.caller_active_tab(caller).is_none() {
            return ExtensionApiReply::error("No active web contents to read a zoom factor from");
        }
        ExtensionApiReply::Value(StructuredValue::Number(1.0))
    }

    fn get(&self, caller: &ExtensionCaller, tab_id: i64) -> ExtensionApiReply {
        let Some(tab) = self.lookup(tab_id) else {
            return no_tab(tab_id);
        };
        let Some(snapshot) = self.registry.snapshot(tab) else {
            return no_tab(tab_id);
        };
        ExtensionApiReply::Value(self.view(caller.extension, &snapshot).to_structured())
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-getCurrent — the calling tab answers, and a worker or popup view answers no tab.
    fn get_current(&self, caller: &ExtensionCaller) -> ExtensionApiReply {
        let Some(tab) = caller.tab else {
            return ExtensionApiReply::Value(StructuredValue::Null);
        };
        if self.browser.extension_popup_tied_tab(tab).is_some() {
            return ExtensionApiReply::Value(StructuredValue::Null);
        }
        let Some(snapshot) = self.registry.snapshot(tab) else {
            return ExtensionApiReply::Value(StructuredValue::Null);
        };
        ExtensionApiReply::Value(self.view(caller.extension, &snapshot).to_structured())
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-query — a tab the extension cannot read never matches url or title, exactly as Chromium treats privileged data.
    fn query(&self, caller: &ExtensionCaller, query: &TabQuery) -> ExtensionApiReply {
        let patterns = match query
            .url
            .iter()
            .map(|pattern| MatchPattern::parse(pattern))
            .collect::<Result<Vec<_>, _>>()
        {
            Ok(patterns) => patterns,
            Err(error) => {
                return ExtensionApiReply::error(error.to_string());
            }
        };
        let caller_window =
            caller_window(self.registry, self.browser, caller).map(WindowId::to_wire);
        // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/tabs/tabs_api.cc — an action popup is not a tab, so it never matches and the tab it is tied to answers as active.
        let popup = caller
            .tab
            .filter(|tab| self.browser.extension_popup_tied_tab(*tab).is_some());
        let tied = popup.and_then(|tab| self.browser.extension_popup_tied_tab(tab));
        let mut tabs = Vec::new();
        for snapshot in self.registry.snapshots() {
            if Some(snapshot.id) == popup {
                continue;
            }
            let mut tab = self.view(caller.extension, &snapshot);
            if Some(snapshot.id) == tied {
                tab.active = true;
            }
            if !matches_query(query, &tab, &snapshot, caller_window) {
                continue;
            }
            if !patterns.is_empty() {
                let Some(url) = tab.url.as_deref().and_then(|url| Url::parse(url).ok()) else {
                    continue;
                };
                if !patterns.iter().any(|pattern| pattern.matches(&url)) {
                    continue;
                }
            }
            if let Some(title) = &query.title
                && !tab
                    .title
                    .as_deref()
                    .is_some_and(|actual| glob_matches(title, actual))
            {
                continue;
            }
            tabs.push(tab.to_structured());
        }
        ExtensionApiReply::Value(StructuredValue::Array(tabs))
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-create
    #[expect(
        clippy::needless_pass_by_value,
        reason = "the properties move into the spawned browser task"
    )]
    fn create(
        &self,
        caller: &ExtensionCaller,
        properties: TabCreateProperties,
    ) -> ExtensionApiReply {
        let extension = caller.extension;
        let window = properties
            .window_id
            .map(WindowId::from_wire)
            .or_else(|| caller_window(self.registry, self.browser, caller));
        let (user_context, placement) = match window {
            Some(window) => match self.registry.windows().user_context(window) {
                Some(user_context) => (user_context, TabPlacement::Window(window)),
                None => return no_window(window.to_wire()),
            },
            None => (
                UserContextId::default_context(),
                TabPlacement::CurrentWindow,
            ),
        };
        let url = match properties.url.as_deref() {
            Some(spec) => match resolve_url(extension, spec) {
                Ok(url) => Some(url),
                Err(message) => return ExtensionApiReply::error(message),
            },
            None => None,
        };
        let active = properties.active.unwrap_or(true);
        let pinned = properties.pinned.unwrap_or(false);
        let opener = match properties.opener_tab_id {
            Some(opener) => match self.lookup(opener) {
                Some(tab) => Some(tab),
                None => return no_tab(opener),
            },
            None => None,
        };
        let browser = self.browser.clone();
        let registry = self.registry.clone();
        let api = Arc::clone(self.api);
        let assignment = caller.assignment;
        let request_id = self.api.next_id();
        rt::spawn(async move {
            let reply = match browser
                .create_tab_with(NewTabOptions {
                    user_context,
                    placement,
                    active,
                    index: properties.index,
                })
                .await
            {
                Ok(handle) => create_reply(&api, &registry, extension, handle, url, pinned, opener),
                Err(error) => error_reply(error),
            };
            api.respond(extension, assignment, request_id, reply);
        });
        ExtensionApiReply::Pending(request_id)
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "the properties move into the spawned browser task"
    )]
    fn update(
        &self,
        caller: &ExtensionCaller,
        tab_id: Option<i64>,
        properties: TabUpdateProperties,
    ) -> ExtensionApiReply {
        let extension = caller.extension;
        let tab = match tab_id {
            Some(tab_id) => match self.lookup(tab_id) {
                Some(tab) => tab,
                None => return no_tab(tab_id),
            },
            None => match self.caller_active_tab(caller) {
                Some(tab) => tab,
                None => return no_current_window(),
            },
        };
        let url = match properties.url.as_deref() {
            Some(spec) => match resolve_url(extension, spec) {
                Ok(url) => Some(url),
                Err(message) => return ExtensionApiReply::error(message),
            },
            None => None,
        };
        let opener = match properties.opener_tab_id {
            Some(opener) => match self.lookup(opener) {
                Some(tab) => Some(tab),
                None => return no_tab(opener),
            },
            None => None,
        };
        let registry = self.registry.clone();
        let api = Arc::clone(self.api);
        let assignment = caller.assignment;
        let request_id = self.api.next_id();
        rt::spawn(async move {
            let reply = match registry.snapshot(tab) {
                Some(_) => {
                    let mut failure = None;
                    let mut record = |result: Result<(), RegistryError>| {
                        if let Err(error) = result {
                            failure = Some(error.to_string());
                        }
                    };
                    if let Some(active) = properties.active {
                        record(apply_active(&registry, tab, active));
                    }
                    if let Some(pinned) = properties.pinned {
                        record(registry.set_pinned(tab, pinned));
                    }
                    if let Some(muted) = properties.muted {
                        record(registry.set_muted(tab, muted));
                    }
                    if let Some(auto) = properties.auto_discardable {
                        record(registry.set_auto_discardable(tab, auto));
                    }
                    if properties.highlighted == Some(true) {
                        record(apply_active(&registry, tab, true));
                    }
                    if let Some(opener) = opener {
                        record(registry.set_opener(tab, opener, renderer::FrameId::MAIN));
                    }
                    if let Some(url) = &url {
                        record(registry.begin_navigation(tab, url));
                    }
                    match (failure, url) {
                        (Some(message), _) => ExtensionApiReply::error(message),
                        (None, Some(url)) => {
                            let handle = handle_for(&registry, tab);
                            rt::spawn(async move {
                                if let Some(handle) = handle {
                                    let _ = handle.goto(&url).await;
                                }
                            });
                            snapshot_reply(&api, &registry, extension, tab)
                        }
                        (None, None) => snapshot_reply(&api, &registry, extension, tab),
                    }
                }
                None => no_tab(tab.to_wire()),
            };
            api.respond(extension, assignment, request_id, reply);
        });
        ExtensionApiReply::Pending(request_id)
    }

    fn remove(&self, caller: &ExtensionCaller, tab_ids: Vec<i64>) -> ExtensionApiReply {
        let extension = caller.extension;
        let mut tabs = Vec::with_capacity(tab_ids.len());
        for tab_id in tab_ids {
            match self.lookup(tab_id) {
                Some(tab) => tabs.push(tab),
                None => return no_tab(tab_id),
            }
        }
        let browser = self.browser.clone();
        let api = Arc::clone(self.api);
        let assignment = caller.assignment;
        let request_id = self.api.next_id();
        rt::spawn(async move {
            let mut reply = ExtensionApiReply::Value(StructuredValue::Null);
            for tab in tabs {
                if let Err(error) = browser.close_tab(tab).await {
                    reply = error_reply(error);
                    break;
                }
            }
            api.respond(extension, assignment, request_id, reply);
        });
        ExtensionApiReply::Pending(request_id)
    }

    fn reload(
        &self,
        caller: &ExtensionCaller,
        tab_id: Option<i64>,
        bypass_cache: bool,
    ) -> ExtensionApiReply {
        let tab = match tab_id {
            Some(tab_id) => match self.lookup(tab_id) {
                Some(tab) => tab,
                None => return no_tab(tab_id),
            },
            None => match self.caller_active_tab(caller) {
                Some(tab) => tab,
                None => return no_current_window(),
            },
        };
        let Some(handle) = self.registry.tab(tab) else {
            return no_tab(tab.to_wire());
        };
        let extension = caller.extension;
        let api = Arc::clone(self.api);
        let assignment = caller.assignment;
        let request_id = self.api.next_id();
        rt::spawn(async move {
            let reply = ExtensionApiReply::from_result(
                handle
                    .reload(crate::ReloadCache::from_bypass(bypass_cache))
                    .await
                    .map(|()| StructuredValue::Null)
                    .map_err(|error| error.to_string()),
            );
            api.respond(extension, assignment, request_id, reply);
        });
        ExtensionApiReply::Pending(request_id)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-captureVisibleTab — the caller must hold activeTab or a host permission for the visible page.
    fn capture_visible_tab(
        &self,
        caller: &ExtensionCaller,
        window_id: Option<i64>,
        format: ImageFormat,
        quality: Option<u8>,
    ) -> ExtensionApiReply {
        let active = match window_id {
            Some(window_id) => {
                match self
                    .registry
                    .windows()
                    .selected_tab(WindowId::from_wire(window_id))
                {
                    Some(tab) => tab,
                    None => return no_window(window_id),
                }
            }
            None => match self.caller_active_tab(caller) {
                Some(tab) => tab,
                None => return no_active_contents(),
            },
        };
        // https://developer.chrome.com/docs/extensions/reference/api/action — an action popup is not a tab, so the page the popup covers is the visible tab of its window.
        let tab = self
            .browser
            .extension_popup_tied_tab(active)
            .unwrap_or(active);
        let Some(snapshot) = self.registry.snapshot(tab) else {
            return no_active_contents();
        };
        if !self
            .api
            .can_capture_visible_page(caller.extension, &snapshot)
        {
            return ExtensionApiReply::error(
                "Either the '<all_urls>' or 'activeTab' permission is required.",
            );
        }
        let Some(handle) = self.registry.tab(tab) else {
            return no_active_contents();
        };
        let extension = caller.extension;
        let api = Arc::clone(self.api);
        let assignment = caller.assignment;
        let request_id = self.api.next_id();
        rt::spawn(async move {
            let reply = capture(&handle, format, quality).await;
            api.respond(extension, assignment, request_id, reply);
        });
        ExtensionApiReply::Pending(request_id)
    }

    fn lookup(&self, tab_id: i64) -> Option<TabId> {
        let tab = TabId::try_from(tab_id).ok()?;
        self.registry.snapshot(tab).map(|_| tab)
    }

    fn caller_active_tab(&self, caller: &ExtensionCaller) -> Option<TabId> {
        let window = caller_window(self.registry, self.browser, caller)?;
        self.registry.windows().selected_tab(window)
    }

    fn view(&self, extension: ExtensionId, snapshot: &TabSnapshot) -> Tab {
        self.api.tab_snapshot_view(extension, snapshot)
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/windows#the-current-window — a caller without a window of its own, such as a service worker, acts on the last focused window.
pub(super) fn caller_window(
    registry: &TabRegistry,
    browser: &BrowserServices,
    caller: &ExtensionCaller,
) -> Option<WindowId> {
    let tab = caller
        .tab
        .map(|tab| browser.extension_popup_tied_tab(tab).unwrap_or(tab));
    let windows = registry.windows();
    tab.and_then(|tab| windows.window_of(tab))
        .or_else(|| windows.last_focused())
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs#method-query
fn matches_query(
    query: &TabQuery,
    tab: &Tab,
    snapshot: &TabSnapshot,
    caller_window: Option<i64>,
) -> bool {
    if query.current_window.unwrap_or(false) && Some(snapshot.window_id) != caller_window {
        return false;
    }
    if query.last_focused_window.unwrap_or(false) && Some(snapshot.window_id) != caller_window {
        return false;
    }
    if let Some(window_id) = query.window_id
        && snapshot.window_id != window_id
    {
        return false;
    }
    if query
        .window_type
        .as_deref()
        .is_some_and(|kind| kind != "normal")
    {
        return false;
    }
    if let Some(index) = query.index
        && tab.index != index
    {
        return false;
    }
    if let Some(group_id) = query.group_id
        && tab.group_id != group_id
    {
        return false;
    }
    if let Some(split_view_id) = query.split_view_id
        && split_view_id != -1
    {
        return false;
    }
    if !bool_matches(query.active, tab.active)
        || !bool_matches(query.pinned, tab.pinned)
        || !bool_matches(query.audible, tab.audible)
        || !bool_matches(query.muted, tab.muted)
        || !bool_matches(query.highlighted, tab.highlighted)
        || !bool_matches(query.frozen, tab.frozen)
        || !bool_matches(query.discarded, tab.discarded)
        || !bool_matches(query.auto_discardable, tab.auto_discardable)
    {
        return false;
    }
    if let Some(status) = query.status
        && tab.status != status
    {
        return false;
    }
    true
}

fn bool_matches(filter: Option<bool>, value: bool) -> bool {
    filter.is_none_or(|filter| filter == value)
}

// https://source.chromium.org/chromium/chromium/src/+/main:base/strings/pattern.cc — url and title filters are glob patterns.
fn glob_matches(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let text: Vec<char> = text.chars().collect();
    let (mut p, mut t) = (0, 0);
    let (mut star, mut resume) = (None, 0);
    while t < text.len() {
        if p < pattern.len() && (pattern[p] == '?' || pattern[p] == text[t]) {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern[p] == '*' {
            star = Some(p);
            resume = t;
            p += 1;
        } else if let Some(position) = star {
            p = position + 1;
            resume += 1;
            t = resume;
        } else {
            return false;
        }
    }
    while p < pattern.len() && pattern[p] == '*' {
        p += 1;
    }
    p == pattern.len()
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/common/extension_tab_util.cc — an API navigation accepts a relative extension path and rejects a javascript URL.
pub(super) fn resolve_url(extension: ExtensionId, spec: &str) -> Result<String, String> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return Ok("about:blank".to_owned());
    }
    let url = if let Ok(url) = Url::parse(trimmed) {
        url
    } else {
        let base = Url::parse(&extension_url(extension, "/"))
            .map_err(|_| format!("Invalid url: \"{spec}\"."))?;
        base.join(trimmed)
            .map_err(|_| format!("Invalid url: \"{spec}\"."))?
    };
    if url.scheme() == "javascript" {
        return Err("JavaScript URLs are not allowed in API based extension navigations. Use chrome.scripting.executeScript instead.".to_owned());
    }
    if matches!(url.scheme(), "chrome" | "devtools" | "chrome-untrusted") {
        return Err(format!(
            "Cannot navigate to a {scheme} URL.",
            scheme = url.scheme()
        ));
    }
    Ok(url.to_string())
}

fn apply_active(registry: &TabRegistry, tab: TabId, active: bool) -> Result<(), RegistryError> {
    if active {
        registry.set_active(tab)
    } else {
        Ok(())
    }
}

fn handle_for(registry: &TabRegistry, tab: TabId) -> Option<TabHandle> {
    registry.tab(tab)
}

fn create_reply(
    api: &Arc<ExtensionApi>,
    registry: &TabRegistry,
    extension: ExtensionId,
    handle: TabHandle,
    url: Option<String>,
    pinned: bool,
    opener: Option<TabId>,
) -> ExtensionApiReply {
    let tab = handle.id();
    if let Err(error) = prepare_created(registry, tab, pinned, opener, url.as_deref()) {
        return ExtensionApiReply::error(error.to_string());
    }
    if let Some(url) = url {
        rt::spawn(async move {
            let _ = handle.goto(&url).await;
        });
    }
    snapshot_reply(api, registry, extension, tab)
}

fn prepare_created(
    registry: &TabRegistry,
    tab: TabId,
    pinned: bool,
    opener: Option<TabId>,
    url: Option<&str>,
) -> Result<(), RegistryError> {
    if pinned {
        registry.set_pinned(tab, true)?;
    }
    if let Some(opener) = opener {
        registry.set_opener(tab, opener, renderer::FrameId::MAIN)?;
    }
    if let Some(url) = url {
        registry.begin_navigation(tab, url)?;
    }
    Ok(())
}

fn snapshot_reply(
    api: &Arc<ExtensionApi>,
    registry: &TabRegistry,
    extension: ExtensionId,
    tab: TabId,
) -> ExtensionApiReply {
    match registry.snapshot(tab) {
        Some(snapshot) => {
            ExtensionApiReply::Value(api.tab_snapshot_view(extension, &snapshot).to_structured())
        }
        None => no_tab(tab.to_wire()),
    }
}

async fn capture(
    handle: &TabHandle,
    format: ImageFormat,
    quality: Option<u8>,
) -> ExtensionApiReply {
    let viewport = match handle.viewport().await {
        Ok(viewport) => viewport,
        Err(error) => {
            return ExtensionApiReply::error(format!("Failed to capture tab: {error}"));
        }
    };
    let format = match format {
        ImageFormat::Png => renderer::ScreenshotFormat::Png,
        ImageFormat::Jpeg => renderer::ScreenshotFormat::Jpeg {
            quality: quality.unwrap_or(80),
        },
    };
    let request = renderer::ScreenshotRequest {
        render: renderer::RenderRequest {
            viewport_width: viewport.width,
            viewport_height: viewport.height,
            clip: None,
            omit_background: false,
        },
        format,
    };
    match handle.screenshot(renderer::FrameId::MAIN, request).await {
        Ok(bytes) => {
            // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-captureVisibleTab — the callback receives a data URL that an extension page can assign to an image source.
            let media_type = match format {
                renderer::ScreenshotFormat::Png => "image/png",
                renderer::ScreenshotFormat::Jpeg { .. } => "image/jpeg",
                renderer::ScreenshotFormat::Webp => "image/webp",
            };
            ExtensionApiReply::Value(StructuredValue::String(format!(
                "data:{media_type};base64,{}",
                BASE64_STANDARD.encode(bytes)
            )))
        }
        Err(error) => ExtensionApiReply::error(format!("Failed to capture tab: {error}")),
    }
}

fn no_tab(tab_id: i64) -> ExtensionApiReply {
    ExtensionApiReply::error(format!("No tab with id: {tab_id}."))
}

fn no_active_contents() -> ExtensionApiReply {
    ExtensionApiReply::error("No active web contents to capture")
}

pub(super) fn no_window(window_id: i64) -> ExtensionApiReply {
    ExtensionApiReply::error(format!("No window with id: {window_id}."))
}

pub(super) fn no_current_window() -> ExtensionApiReply {
    ExtensionApiReply::error("No current window")
}

fn error_reply(error: crate::BrowserError) -> ExtensionApiReply {
    ExtensionApiReply::error(error.to_string())
}
