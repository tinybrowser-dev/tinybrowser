use std::sync::Arc;

use ::extensions::{
    ExtensionApiCall, ExtensionApiReply, ExtensionId, ImageFormat, MatchPattern, StructuredValue,
    Tab, TabCreateProperties, TabQuery, TabUpdateProperties, TabsApiCall,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use url::Url;

use crate::actor::{TabHandle, TabId};
use crate::browser::{BrowserHandle, TabRegistry, TabSnapshot};
use crate::context::UserContextId;
use crate::extension::{ExtensionApi, ExtensionCaller, extension_url};

// https://developer.chrome.com/docs/extensions/reference/api/tabs — the tab service owns the browser operations; the extension layer owns the protocol types and the per-extension redaction.
pub(crate) struct TabsService<'a> {
    pub(crate) registry: &'a TabRegistry,
    pub(crate) browser: &'a BrowserHandle,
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
        match tab_id {
            Some(tab_id) => match self.lookup(tab_id) {
                Some(_) => ExtensionApiReply::Value(StructuredValue::Number(1.0)),
                None => no_tab(tab_id),
            },
            None => {
                let context = self.caller_context(caller);
                match self.registry.active_tab(&context) {
                    Some(_) => ExtensionApiReply::Value(StructuredValue::Number(1.0)),
                    None => ExtensionApiReply::Error {
                        message: "No active web contents to read a zoom factor from".to_owned(),
                    },
                }
            }
        }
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
        let Some(raw) = caller.tab else {
            return ExtensionApiReply::Value(StructuredValue::Null);
        };
        let tab = TabId::new(raw);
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
                return ExtensionApiReply::Error {
                    message: error.to_string(),
                };
            }
        };
        let caller_context = self.caller_context(caller);
        let caller_window = self.registry.window_id(&caller_context);
        // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/tabs/tabs_api.cc — an action popup is not a tab, so it never matches and the tab it is tied to answers as active.
        let popup = caller
            .tab
            .map(TabId::new)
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
        let context = match properties.window_id {
            Some(window_id) => match self.registry.window_context(window_id) {
                Some(context) => context,
                None => return no_window(window_id),
            },
            None => self.caller_context(caller),
        };
        let url = match properties.url.as_deref() {
            Some(spec) => match resolve_url(extension, spec) {
                Ok(url) => Some(url),
                Err(message) => return ExtensionApiReply::Error { message },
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
                .create_tab_at(&context, active, properties.index)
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
                Err(message) => return ExtensionApiReply::Error { message },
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
                    if let Some(active) = properties.active
                        && let Err(error) = apply_active(&registry, tab, active)
                    {
                        failure = Some(error);
                    }
                    if let Some(pinned) = properties.pinned
                        && let Err(error) = registry.set_pinned(tab, pinned)
                    {
                        failure = Some(error.to_string());
                    }
                    if let Some(muted) = properties.muted
                        && let Err(error) = registry.set_muted(tab, muted)
                    {
                        failure = Some(error.to_string());
                    }
                    if let Some(auto) = properties.auto_discardable
                        && let Err(error) = registry.set_auto_discardable(tab, auto)
                    {
                        failure = Some(error.to_string());
                    }
                    if let Some(highlighted) = properties.highlighted
                        && highlighted
                        && let Err(error) = apply_active(&registry, tab, true)
                    {
                        failure = Some(error);
                    }
                    if let Some(opener) = opener
                        && let Err(error) =
                            registry.set_opener(tab, opener, renderer::FrameId::MAIN)
                    {
                        failure = Some(error.to_string());
                    }
                    match (failure, url) {
                        (Some(message), _) => ExtensionApiReply::Error { message },
                        (None, Some(url)) => {
                            let _ = registry.begin_navigation(tab, &url);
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
                None => no_tab(i64::try_from(tab.get()).unwrap_or(i64::MAX)),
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
        _bypass_cache: bool,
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
            return no_tab(i64::try_from(tab.get()).unwrap_or(i64::MAX));
        };
        let extension = caller.extension;
        let api = Arc::clone(self.api);
        let assignment = caller.assignment;
        let request_id = self.api.next_id();
        rt::spawn(async move {
            let reply = match handle.reload().await {
                Ok(()) => ExtensionApiReply::Value(StructuredValue::Null),
                Err(error) => ExtensionApiReply::Error {
                    message: error.to_string(),
                },
            };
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
        let context = match window_id {
            Some(window_id) => match self.registry.window_context(window_id) {
                Some(context) => context,
                None => return no_window(window_id),
            },
            None => self.caller_context(caller),
        };
        let Some(active) = self.registry.active_tab(&context) else {
            return ExtensionApiReply::Error {
                message: "No active web contents to capture".to_owned(),
            };
        };
        // https://developer.chrome.com/docs/extensions/reference/api/action — an action popup is not a tab, so the page the popup covers is the visible tab of its window.
        let tab = self
            .browser
            .extension_popup_tied_tab(active)
            .unwrap_or(active);
        let Some(snapshot) = self.registry.snapshot(tab) else {
            return ExtensionApiReply::Error {
                message: "No active web contents to capture".to_owned(),
            };
        };
        if !self
            .api
            .can_capture_visible_page(caller.extension, &snapshot)
        {
            return ExtensionApiReply::Error {
                message: "Either the '<all_urls>' or 'activeTab' permission is required."
                    .to_owned(),
            };
        }
        let Some(handle) = self.registry.tab(tab) else {
            return ExtensionApiReply::Error {
                message: "No active web contents to capture".to_owned(),
            };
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
        let raw = u64::try_from(tab_id).ok()?;
        let tab = TabId::new(raw);
        self.registry.snapshot(tab).map(|_| tab)
    }

    fn caller_context(&self, caller: &ExtensionCaller) -> UserContextId {
        caller
            .tab
            .map_or_else(UserContextId::default_context, |tab| {
                self.registry.user_context(TabId::new(tab))
            })
    }

    fn caller_active_tab(&self, caller: &ExtensionCaller) -> Option<TabId> {
        let context = self.caller_context(caller);
        self.registry.active_tab(&context)
    }

    fn view(&self, extension: ExtensionId, snapshot: &TabSnapshot) -> Tab {
        self.api.tab_snapshot_view(extension, snapshot)
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs#method-query
fn matches_query(query: &TabQuery, tab: &Tab, snapshot: &TabSnapshot, caller_window: i64) -> bool {
    if query.current_window.unwrap_or(false) && snapshot.window_id != caller_window {
        return false;
    }
    if query.last_focused_window.unwrap_or(false) && snapshot.window_id != caller_window {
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

fn apply_active(registry: &TabRegistry, tab: TabId, active: bool) -> Result<(), String> {
    if active {
        registry.set_active(tab).map_err(|error| error.to_string())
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
    if pinned {
        let _ = registry.set_pinned(tab, true);
    }
    if let Some(opener) = opener {
        let _ = registry.set_opener(tab, opener, renderer::FrameId::MAIN);
    }
    if let Some(url) = url {
        let _ = registry.begin_navigation(tab, &url);
        rt::spawn(async move {
            let _ = handle.goto(&url).await;
        });
    }
    snapshot_reply(api, registry, extension, tab)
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
        None => no_tab(i64::try_from(tab.get()).unwrap_or(i64::MAX)),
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
            return ExtensionApiReply::Error {
                message: format!("Failed to capture tab: {error}"),
            };
        }
    };
    let format = match format {
        ImageFormat::Png => renderer::ScreenshotFormat::Png,
        ImageFormat::Jpeg => renderer::ScreenshotFormat::Jpeg {
            quality: quality.unwrap_or(80),
        },
    };
    let request = renderer::ScreenshotRequest {
        viewport_width: viewport.width,
        viewport_height: viewport.height,
        clip: None,
        format,
        omit_background: false,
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
        Err(error) => ExtensionApiReply::Error {
            message: format!("Failed to capture tab: {error}"),
        },
    }
}

fn no_tab(tab_id: i64) -> ExtensionApiReply {
    ExtensionApiReply::Error {
        message: format!("No tab with id: {tab_id}."),
    }
}

fn no_window(window_id: i64) -> ExtensionApiReply {
    ExtensionApiReply::Error {
        message: format!("No window with id: {window_id}."),
    }
}

fn no_current_window() -> ExtensionApiReply {
    ExtensionApiReply::Error {
        message: "No current window".to_owned(),
    }
}

fn error_reply(error: crate::BrowserError) -> ExtensionApiReply {
    ExtensionApiReply::Error {
        message: error.to_string(),
    }
}
