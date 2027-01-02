use rt::SyncMutex;
use std::ops::Deref;
use std::sync::Arc;
use std::time::Duration;

use browser::{
    AutomationSession, BrowserHandle, ExecuteScriptOptions, FrameInfo, ImportedHistoryEntry,
    InitScriptId, NavigableUrl, Override, ScriptInstallTiming, TabEvent, TabHandle, UserContextId,
};
use renderer::{ExecutionTarget, FrameId, HistoryHandling, RemoteValue, ScriptSource};

use crate::ax;
use crate::bindings::exports::tinybrowser::browser::engine::{
    AxNode, AxTree, AxTreeOptions, ContentSize, DomError, Event, Exception as WitException,
    Frame as WitFrame, FrameEvent, GotoOutcome as WitGotoOutcome, GuestTab,
    HistoryEntry as WitHistoryEntry, HistoryHandling as WitHistoryHandling, InputEvent,
    NavigationResponse, NavigationStart, NodeHandle, NodeState, OriginStorage, Rect, RenderedDelta,
    RenderedFrame, RenderedPatch, ScreenshotFormat, ScreenshotRequest, StorageEntry,
    TabState as WitTabState, UploadFile,
};
use crate::bindings::tinybrowser::browser::types::IdentitySpec as WireIdentitySpec;
use crate::input;
use crate::registry::Registry;
use crate::runtime;

pub(crate) struct TabState {
    browser: BrowserHandle,
    handle: TabHandle,
    automation: AutomationSession,
    events: SyncMutex<Option<tokio::sync::mpsc::Receiver<TabEvent>>>,
    pending_events: SyncMutex<Vec<FrameEvent>>,
    last_response: SyncMutex<Option<NavigationResponse>>,
}

impl TabState {
    pub(crate) fn open(tab: TabHandle, browser: BrowserHandle) -> Arc<Self> {
        let automation = browser.open_automation_session();
        let events = tab.subscribe().ok();
        Arc::new(Self {
            browser,
            handle: tab,
            automation,
            events: SyncMutex::new(events),
            pending_events: SyncMutex::new(Vec::new()),
            last_response: SyncMutex::new(None),
        })
    }

    pub(crate) fn id(&self) -> u64 {
        u64::from(self.handle.id().get())
    }

    pub(crate) fn user_context(&self) -> &UserContextId {
        self.handle.user_context()
    }

    fn ensure_open(&self) -> Result<(), String> {
        if self.handle.is_closed() {
            Err("tab is closed".to_owned())
        } else {
            Ok(())
        }
    }

    fn drain_events(&self) {
        let mut receiver = self.events.lock();
        let Some(receiver) = receiver.as_mut() else {
            return;
        };
        while let Ok(event) = receiver.try_recv() {
            if let TabEvent::NavigationResponded {
                status,
                url,
                headers,
                ..
            } = &event
            {
                *self.last_response.lock() = Some(NavigationResponse {
                    url: url.clone(),
                    status: *status,
                    headers: headers
                        .iter()
                        .map(
                            |(name, value)| crate::bindings::tinybrowser::browser::types::Header {
                                name: name.clone(),
                                value: value.clone(),
                            },
                        )
                        .collect(),
                });
            }
            let url = if matches!(event, TabEvent::Navigated { .. }) {
                runtime::drive_sync(self.handle.document_url(FrameId::MAIN))
                    .ok()
                    .and_then(Result::ok)
            } else {
                None
            };
            if let Some(entry) = map_event(event, url) {
                self.pending_events.lock().push(entry);
            }
        }
    }

    fn pump_events(&self) {
        self.drain_events();
    }

    fn history(&self) -> Result<browser::HistorySnapshot, String> {
        runtime::drive_sync(self.handle.history())?.map_err(|error| error.to_string())
    }
}

fn map_event(event: TabEvent, url: Option<String>) -> Option<FrameEvent> {
    let main = FrameId::MAIN;
    let (frame, event) = match event {
        TabEvent::Navigated { .. } => (main, Event::Navigated(url.unwrap_or_default())),
        TabEvent::NavigationBegan { frame, url, .. } => (frame, Event::NavigationBegan(url)),
        TabEvent::SameDocumentNavigation { .. }
        | TabEvent::DocumentCommitted { .. }
        | TabEvent::NavigationRequested { .. }
        | TabEvent::NavigationResponded { .. }
        | TabEvent::FrameNavigated { .. }
        | TabEvent::FileDialogOpened { .. }
        | TabEvent::NavigationBecameDownload { .. }
        | TabEvent::WorkerStarted { .. }
        | TabEvent::WorkerOwnerAdded { .. }
        | TabEvent::WorkerStopped { .. }
        | TabEvent::ContentScriptWorld { .. }
        | TabEvent::ScreencastFrame(..)
        | TabEvent::Crashed => return None,
        TabEvent::NavigationStarted {
            url,
            replace,
            pending,
            ..
        } => (
            main,
            Event::NavigationStarted(NavigationStart {
                url,
                replace,
                pending,
            }),
        ),
        TabEvent::HistoryUpdated {
            url,
            state,
            handling,
        } => {
            let handling = match handling {
                HistoryHandling::Push => WitHistoryHandling::Push,
                HistoryHandling::Replace => WitHistoryHandling::Replace,
            };
            (main, Event::HistoryUpdated((url, state, handling)))
        }
        TabEvent::HistoryTraversal { delta } => (main, Event::HistoryTraversal(delta)),
        TabEvent::Load => (main, Event::Load),
        TabEvent::LoadStopped => (main, Event::LoadStopped),
        TabEvent::DomContentLoaded => (main, Event::DomContentLoaded),
        TabEvent::NavigationFailed { reason, .. } => {
            (main, Event::NavigationFailed(format!("{reason:?}")))
        }
        TabEvent::DocumentOpened => (main, Event::DocumentOpened),
        TabEvent::Binding { name, payload, .. } => (main, Event::Binding((name, payload))),
        TabEvent::Console { level, args, .. } => {
            (main, Event::Console((crate::console_level(level), args)))
        }
        TabEvent::FrameAttached { frame, .. } | TabEvent::FrameDetached { frame, .. }
            if frame == main =>
        {
            return None;
        }
        TabEvent::FrameAttached { frame, url, .. } => (frame, Event::FrameAdded(url)),
        TabEvent::FrameDetached { frame, .. } => (frame, Event::FrameRemoved),
        TabEvent::FrameDomContentLoaded { frame, .. } => (frame, Event::DomContentLoaded),
        TabEvent::FrameLoad { frame, .. } => (frame, Event::Load),
        TabEvent::ExceptionThrown {
            text,
            filename,
            line,
            column,
            ..
        } => (
            main,
            Event::ExceptionThrown(WitException {
                text,
                filename,
                line,
                column,
            }),
        ),
        TabEvent::Timer(id) => (main, Event::Timer(id)),
        TabEvent::Fetch { status } => (main, Event::Fetch(status)),
        TabEvent::FetchFailed => (main, Event::FetchFailed),
        TabEvent::ScriptFailed => (main, Event::ScriptFailed),
        TabEvent::WindowOpened(id) => (main, Event::WindowOpened(id)),
    };
    Some(FrameEvent {
        frame: frame.get(),
        event,
    })
}

pub(crate) struct TabBinding {
    state: Arc<TabState>,
    registry: Arc<Registry>,
}

impl TabBinding {
    pub(crate) const fn new(state: Arc<TabState>, registry: Arc<Registry>) -> Self {
        Self { state, registry }
    }
}

impl Deref for TabBinding {
    type Target = TabState;

    fn deref(&self) -> &TabState {
        &self.state
    }
}

impl GuestTab for TabBinding {
    // https://w3c.github.io/webdriver-bidi/#command-browsingContext-close
    fn close(&self) -> Result<(), String> {
        self.ensure_open()?;
        runtime::drive_sync(self.browser.close_tab(self.handle.id()))?
            .map_err(|error| error.to_string())?;
        self.registry.remove_tab(self.id());
        Ok(())
    }

    fn set_content(&self, html: String, url: String) -> Result<(), String> {
        self.ensure_open()?;
        let parsed = url::Url::parse(&url).map_err(|_| format!("invalid url: {url}"))?;
        runtime::drive_sync(self.handle.load_html_at(parsed, html))?
            .map_err(|error| error.to_string())
    }

    fn navigate(&self, url: String) -> Result<WitGotoOutcome, String> {
        self.ensure_open()?;
        let outcome =
            runtime::drive_sync(self.handle.goto(&url))?.map_err(|error| error.to_string())?;
        Ok(match outcome {
            browser::GotoOutcome::CrossDocument(_) => WitGotoOutcome::CrossDocument,
            browser::GotoOutcome::Fragment => WitGotoOutcome::Fragment,
        })
    }

    fn traverse_history(&self, delta: i32) -> Result<bool, String> {
        self.ensure_open()?;
        if delta == 0 {
            return Ok(false);
        }
        let history = self.history()?;
        let target = history.current_index().checked_add_signed(delta as isize);
        let Some(target) = target else {
            return Ok(false);
        };
        if target >= history.entries().len() {
            return Ok(false);
        }
        runtime::drive_sync(self.handle.traverse_history(delta))?
            .map_err(|error| error.to_string())?;
        Ok(true)
    }

    fn reload(&self) -> Result<(), String> {
        self.ensure_open()?;
        runtime::drive_sync(self.handle.reload(browser::ReloadCache::Revalidate))?
            .map_err(|error| error.to_string())
    }

    fn can_go_back(&self) -> bool {
        self.history()
            .is_ok_and(|history| history.current_index() > 0)
    }

    fn can_go_forward(&self) -> bool {
        self.history()
            .is_ok_and(|history| history.current_index() + 1 < history.entries().len())
    }

    fn owner(&self) -> u64 {
        u64::from(self.handle.id().get())
    }

    fn url(&self) -> Result<String, String> {
        self.ensure_open()?;
        runtime::drive_sync(self.handle.document_url(FrameId::MAIN))?
            .map_err(|error| error.to_string())
    }

    fn last_response(&self) -> Option<NavigationResponse> {
        self.pump_events();
        self.last_response.lock().clone()
    }

    // https://w3c.github.io/webdriver-bidi/#command-script-addPreloadScript
    fn add_preload_script(&self, script: String) -> Result<u64, String> {
        self.ensure_open()?;
        let id = runtime::drive_sync(
            self.handle
                .add_init_script(script, ScriptInstallTiming::OnlyNextDocument),
        )?
        .map_err(|error| error.to_string())?;
        match id {
            InitScriptId::Tab(id) => Ok(id),
            InitScriptId::Context(_) => {
                Err(format!("tab returned a user-context script id {id:?}"))
            }
        }
    }

    // https://w3c.github.io/webdriver-bidi/#command-script-removePreloadScript
    fn remove_preload_script(&self, id: u64) -> Result<(), String> {
        self.ensure_open()?;
        runtime::drive_sync(self.handle.remove_init_script(InitScriptId::Tab(id)))?
            .map_err(|error| error.to_string())
    }

    fn add_binding(&self, name: String) {
        let _ = runtime::drive_sync(
            self.handle
                .add_binding(&name, ScriptInstallTiming::AlsoCurrentDocument),
        );
    }

    fn evaluate(
        &self,
        expression: String,
        frame: Option<u64>,
        timeout_ms: Option<u64>,
    ) -> Result<String, String> {
        self.ensure_open()?;
        let frame = FrameId::new(frame.unwrap_or_else(|| FrameId::MAIN.get()));
        let Some(timeout_ms) = timeout_ms else {
            return runtime::drive_sync(self.handle.evaluate_text(frame, &expression))?
                .map_err(|error| error.to_string());
        };
        if timeout_ms == 0 {
            return Err("evaluate timeoutMs must be a positive integer".to_owned());
        }
        let value = runtime::drive_sync(self.handle.execute_script(ExecuteScriptOptions {
            target: ExecutionTarget::Frame(frame),
            source: ScriptSource::Page(&expression),
            timeout: Some(Duration::from_millis(timeout_ms)),
        }))?;
        value
            .map(|value| crate::format_remote_value(&value))
            .map_err(|error| error.to_string())
    }

    fn frames(&self) -> Result<Vec<WitFrame>, String> {
        self.ensure_open()?;
        let frames =
            runtime::drive_sync(self.handle.frames())?.map_err(|error| error.to_string())?;
        Ok(frames.into_iter().map(frame_info).collect())
    }

    fn content_size(&self, frame: u64) -> Result<ContentSize, String> {
        self.ensure_open()?;
        let (width, height) = runtime::drive_sync(self.handle.content_size(FrameId::new(frame)))?
            .map_err(|error| error.to_string())?;
        Ok(ContentSize {
            width: f64::from(width),
            height: f64::from(height),
        })
    }

    fn document_generation(&self, frame: u64) -> Result<u64, String> {
        self.ensure_open()?;
        runtime::drive_sync(self.handle.document_generation(FrameId::new(frame)))?
            .map_err(|error| error.to_string())
    }

    fn get_full_ax_tree(&self, options: Option<AxTreeOptions>) -> Result<AxTree, String> {
        ax::ax_tree(&self.handle, options)
    }

    fn get_partial_ax_tree(&self, node: NodeHandle) -> Result<AxNode, DomError> {
        ax::ax_node(&self.handle, node)
    }

    fn node_box(&self, node: NodeHandle) -> Result<Option<Rect>, DomError> {
        ax::node_box(&self.handle, node)
    }

    fn node_quads(&self, node: NodeHandle) -> Result<Vec<Rect>, DomError> {
        ax::node_quads(&self.handle, node)
    }

    fn node_state(&self, node: NodeHandle) -> Result<NodeState, DomError> {
        ax::node_state(&self.handle, node)
    }

    fn node_attributes(&self, node: NodeHandle) -> Result<Vec<(String, String)>, DomError> {
        ax::node_attributes(&self.handle, node)
    }

    fn scroll_into_view(&self, node: NodeHandle) -> Result<(), DomError> {
        ax::scroll_into_view(&self.handle, node)
    }

    fn focus_node(&self, node: NodeHandle) -> Result<Option<NodeHandle>, DomError> {
        ax::focus_node(&self.handle, node)
    }

    fn hit_test(&self, x: f64, y: f64) -> Result<Option<NodeHandle>, String> {
        ax::hit_test(&self.handle, x, y)
    }

    fn query_selector(
        &self,
        root: Option<NodeHandle>,
        selector: String,
    ) -> Result<Option<NodeHandle>, DomError> {
        ax::query_selector(&self.handle, root, &selector)
    }

    fn query_selector_all(
        &self,
        root: Option<NodeHandle>,
        selector: String,
    ) -> Result<Vec<NodeHandle>, DomError> {
        ax::query_selector_all(&self.handle, root, &selector)
    }

    fn set_file_input_files(
        &self,
        selector: String,
        files: Vec<UploadFile>,
        append: bool,
    ) -> Result<(), String> {
        self.ensure_open()?;
        let script = input::upload_script(&selector, &files, append)?;
        let value = runtime::drive_sync(self.handle.execute_script(ExecuteScriptOptions {
            target: ExecutionTarget::MAIN,
            source: ScriptSource::BrowserStrict(&script),
            timeout: None,
        }))?
        .map_err(|error| error.to_string())?;
        match value {
            RemoteValue::String(status) if status == "ok" => Ok(()),
            RemoteValue::String(status) => Err(format!("set-file-input: {status}")),
            other => Err(format!("set-file-input: unexpected {other:?}")),
        }
    }

    fn set_extra_http_headers(
        &self,
        headers: Vec<crate::bindings::tinybrowser::browser::types::Header>,
    ) -> Result<(), String> {
        self.ensure_open()?;
        let pairs: Vec<(String, String)> = headers
            .into_iter()
            .map(|header| (header.name, header.value))
            .collect();
        runtime::drive_sync(self.handle.set_extra_headers(pairs))?
            .map_err(|error| error.to_string())
    }

    fn set_blocked_urls(&self, patterns: Vec<String>) {
        self.automation.set_blocked_urls(self.handle.id(), patterns);
    }

    fn stop_loading(&self) {
        let _ = runtime::drive_sync(self.handle.stop_loading());
    }

    fn capture_screenshot(&self, request: ScreenshotRequest) -> Result<Vec<u8>, String> {
        self.ensure_open()?;
        if request.width == 0 || request.height == 0 {
            return Err("viewport dimensions must be positive".into());
        }
        let format = match request.format {
            ScreenshotFormat::Png => renderer::ScreenshotFormat::Png,
            ScreenshotFormat::Jpeg(quality) => renderer::ScreenshotFormat::Jpeg { quality },
        };
        let clip = request.clip.map(|clip| renderer::ScreenshotClip {
            x: clip.x,
            y: clip.y,
            width: clip.width,
            height: clip.height,
        });
        runtime::drive_sync(self.handle.screenshot(
            FrameId::new(request.frame),
            renderer::ScreenshotRequest {
                render: renderer::RenderRequest {
                    viewport_width: request.width,
                    viewport_height: request.height,
                    clip,
                    omit_background: request.omit_background,
                },
                format,
            },
        ))?
        .map_err(|error| error.to_string())
    }

    fn dispatch_input(&self, event: InputEvent) -> Result<(), String> {
        self.ensure_open()?;
        let events = input::input_events(&event)?;
        runtime::drive_sync(self.handle.dispatch_input(FrameId::MAIN, events, None))?
            .map_err(|error| error.to_string())
    }

    fn set_user_agent_override(&self, value: Option<WireIdentitySpec>) -> Result<(), String> {
        self.ensure_open()?;
        let identity = value.map(crate::identity::valid).transpose()?;
        runtime::drive_sync(
            self.handle
                .set_identity(identity.map_or(Override::Clear, Override::Set)),
        )?
        .map_err(|error| error.to_string())
    }

    fn user_agent(&self) -> String {
        runtime::drive_sync(self.handle.identity())
            .ok()
            .and_then(Result::ok)
            .map_or_default(|identity| identity.as_identity().user_agent.as_str().to_owned())
    }

    fn set_viewport(&self, width: u32, height: u32) -> Result<(), String> {
        self.ensure_open()?;
        if width == 0 || height == 0 {
            return Err("viewport dimensions must be positive".into());
        }
        let viewport = runtime::drive_sync(self.handle.viewport())?
            .map_err(|error| error.to_string())?
            .with_size(width, height);
        runtime::drive_sync(self.handle.set_viewport(viewport))?.map_err(|error| error.to_string())
    }

    fn set_device_scale_factor(&self, value: f64) -> Result<(), String> {
        self.ensure_open()?;
        let scale = renderer::DeviceScaleFactor::new(value)
            .ok_or_else(|| "device scale factor must be a positive finite number".to_owned())?;
        let mut viewport =
            runtime::drive_sync(self.handle.viewport())?.map_err(|error| error.to_string())?;
        viewport.device_scale_factor = scale;
        runtime::drive_sync(self.handle.set_viewport(viewport))?.map_err(|error| error.to_string())
    }

    fn device_scale_factor(&self) -> f64 {
        runtime::drive_sync(self.handle.viewport())
            .ok()
            .and_then(Result::ok)
            .map_or(1.0, |viewport| viewport.device_scale_factor.get())
    }

    fn render(&self, width: u32, height: u32) -> Result<RenderedFrame, String> {
        self.ensure_open()?;
        if width == 0 || height == 0 {
            return Err("viewport dimensions must be positive".into());
        }
        let original =
            runtime::drive_sync(self.handle.viewport())?.map_err(|error| error.to_string())?;
        let resized = original.width != width || original.height != height;
        if resized {
            runtime::drive_sync(self.handle.set_viewport(original.with_size(width, height)))?
                .map_err(|error| error.to_string())?;
        }
        let rendered = runtime::drive_sync(self.handle.render(FrameId::MAIN));
        if resized {
            let _ = runtime::drive_sync(self.handle.set_viewport(original));
        }
        let frame = rendered?.map_err(|error| error.to_string())?;
        Ok(RenderedFrame {
            width: frame.width,
            height: frame.height,
            rgba: frame.pixels,
        })
    }

    fn render_delta(&self, width: u32, height: u32) -> Result<RenderedDelta, String> {
        self.ensure_open()?;
        if width == 0 || height == 0 {
            return Err("viewport dimensions must be positive".into());
        }
        let original =
            runtime::drive_sync(self.handle.viewport())?.map_err(|error| error.to_string())?;
        let resized = original.width != width || original.height != height;
        if resized {
            runtime::drive_sync(self.handle.set_viewport(original.with_size(width, height)))?
                .map_err(|error| error.to_string())?;
        }
        let rendered = runtime::drive_sync(self.handle.render_delta(FrameId::MAIN));
        if resized {
            let _ = runtime::drive_sync(self.handle.set_viewport(original));
        }
        let delta = rendered?.map_err(|error| error.to_string())?;
        Ok(RenderedDelta {
            width: delta.width,
            height: delta.height,
            full_frame: delta.full_frame,
            scroll_dx: delta.scroll_dx,
            scroll_dy: delta.scroll_dy,
            patches: delta
                .patches
                .into_iter()
                .map(|patch| RenderedPatch {
                    x: patch.x,
                    y: patch.y,
                    width: patch.width,
                    height: patch.height,
                    rgba: patch.data,
                })
                .collect(),
        })
    }

    fn step(&self) -> Option<u64> {
        if self.handle.is_closed() {
            return None;
        }
        runtime::step_all()
    }

    fn events(&self) -> Result<Vec<FrameEvent>, String> {
        if self.handle.is_closed() {
            return Ok(Vec::new());
        }
        self.pump_events();
        Ok(std::mem::take(&mut *self.pending_events.lock()))
    }

    fn title(&self) -> Result<String, String> {
        self.ensure_open()?;
        runtime::drive_sync(self.handle.document_title(FrameId::MAIN))?
            .map_err(|error| error.to_string())
    }

    fn text(&self) -> Result<String, String> {
        self.ensure_open()?;
        runtime::drive_sync(self.handle.evaluate_text(
            FrameId::MAIN,
            "document.body === null ? '' : document.body.innerText",
        ))?
        .map_err(|error| error.to_string())
    }

    fn session_storage(&self, origin: String) -> Vec<StorageEntry> {
        self.browser
            .session_storage(self.handle.id(), &origin)
            .unwrap_or_default()
            .into_iter()
            .map(|(key, value)| StorageEntry { key, value })
            .collect()
    }

    fn clear_session_storage(&self, origin: String) {
        let _ = self
            .browser
            .clear_session_storage(self.handle.id(), &origin);
    }

    fn export_tab_state(&self) -> Result<WitTabState, String> {
        let history = self.history()?;
        let history_index = u32::try_from(history.current_index())
            .map_err(|_| "history index exceeds u32".to_owned())?;
        let entries: Vec<WitHistoryEntry> = history
            .entries()
            .iter()
            .map(|entry| match entry.local_html() {
                Some(html) => WitHistoryEntry::Local((entry.url().to_string(), html.to_owned())),
                None => WitHistoryEntry::Remote(entry.url().to_string()),
            })
            .collect();
        let current = history
            .entries()
            .get(history.current_index())
            .map_or_default(|entry| entry.url().to_string());
        let url = runtime::drive_sync(self.handle.document_url(FrameId::MAIN))
            .ok()
            .and_then(Result::ok)
            .filter(|url| !url.is_empty())
            .unwrap_or(current);
        let session_storage = self
            .browser
            .export_session_storage(self.handle.id())
            .unwrap_or_default()
            .into_iter()
            .map(crate::origin_storage_from)
            .collect();
        Ok(WitTabState {
            url,
            history: entries,
            history_index,
            session_storage,
        })
    }

    fn import_tab_state(&self, state: WitTabState) -> Result<(), String> {
        self.ensure_open()?;
        if !state.url.is_empty() {
            NavigableUrl::parse(&state.url).ok_or_else(|| format!("invalid url: {}", state.url))?;
        }
        let mut entries: Vec<ImportedHistoryEntry> = Vec::with_capacity(state.history.len());
        for entry in state.history {
            let entry = match entry {
                WitHistoryEntry::Remote(url) => ImportedHistoryEntry::Remote {
                    url: NavigableUrl::parse(&url)
                        .ok_or_else(|| format!("invalid history url: {url}"))?,
                },
                WitHistoryEntry::Local((url, html)) => ImportedHistoryEntry::Local {
                    url: NavigableUrl::parse(&url)
                        .ok_or_else(|| format!("invalid history url: {url}"))?,
                    html,
                },
            };
            entries.push(entry);
        }
        for group in &state.session_storage {
            self.browser
                .session_storage(self.handle.id(), &group.origin)
                .map_err(|error| error.to_string())?;
        }
        let index = if entries.is_empty() {
            if state.url.is_empty() {
                return Err("tab state has no url and no history".to_owned());
            }
            entries.push(ImportedHistoryEntry::Remote {
                url: NavigableUrl::parse(&state.url)
                    .ok_or_else(|| format!("invalid url: {}", state.url))?,
            });
            0
        } else {
            let index = usize::try_from(state.history_index)
                .map_err(|_| format!("invalid history index: {}", state.history_index))?;
            if index >= entries.len() {
                return Err(format!(
                    "history index {index} is out of range for {} entries",
                    entries.len()
                ));
            }
            index
        };
        let session_storage: Vec<OriginStorage> = state
            .session_storage
            .into_iter()
            .map(|group| OriginStorage {
                origin: group.origin,
                entries: group.entries,
            })
            .collect();
        runtime::drive_sync(self.handle.import_history(entries, index))?
            .map_err(|error| error.to_string())?;
        self.browser
            .import_session_storage(self.handle.id(), crate::storage_rows_from(session_storage))
            .map_err(|error| error.to_string())
    }

    fn window_id(&self) -> Option<u64> {
        Some(u64::from(self.handle.id().get()))
    }

    fn window_opener(&self) -> Option<u64> {
        runtime::drive_sync(self.handle.opener())
            .ok()
            .and_then(Result::ok)
            .flatten()
            .map(|opener| u64::from(opener.get()))
    }

    fn is_closed(&self) -> bool {
        self.handle.is_closed()
    }
}

fn frame_info(frame: FrameInfo) -> WitFrame {
    WitFrame {
        id: frame.id.get(),
        parent: frame.parent.map(FrameId::get),
        url: frame.url,
    }
}
