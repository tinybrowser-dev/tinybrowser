use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use browser::{
    ExecuteScriptOptions, ExecutionTarget, FrameId, FrameInfo, GotoOutcome, PromptBehavior,
    PromptBehaviorMap, RenderRequest, ScreencastFormat, ScreencastOptions, ScreenshotClip,
    ScreenshotFormat, ScreenshotRequest, ScriptInstallTiming, TabHandle, TabId,
};
use cdp_protocol::dom::Rect;
use cdp_protocol::network::LoaderId;
use cdp_protocol::page as cdp;
use cdp_protocol::runtime::{ExecutionContextCreatedEvent, ExecutionContextDescription};

use crate::core::dispatch::{
    DispatchError, DispatchResult, MAX_SCREENSHOT_DIM, Request, Target, cdp_frame_id, frame_object,
    insecure_ancestor, json_string, open_url_with_referrer, protocol_integer, reply,
    requested_frame, secure_context_type,
};
use crate::core::session::{ScreencastState, Session, context_aux_data, context_unique_id};

impl Session {
    pub(super) async fn page(
        &mut self,
        command: cdp::Command,
        target: &Target,
        request: Request<'_>,
    ) -> Result<DispatchResult, DispatchError> {
        let tab = target.page()?;
        match command {
            cdp::Command::Enable(_) => {
                self.page_enable(tab, request.session)?;
                reply::<cdp::EnableParams>(cdp::EnableResult {})
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-disable — Chromium's PageHandler::Disable stops an active screencast.
            cdp::Command::Disable(_) => {
                self.page_disable(tab, request.session).await;
                reply::<cdp::DisableParams>(cdp::DisableResult {})
            }
            cdp::Command::Navigate(params) => self.navigate(tab, params, request).await,
            cdp::Command::NavigateToHistoryEntry(params) => {
                navigate_to_history_entry(tab, &params).await?;
                reply::<cdp::NavigateToHistoryEntryParams>(cdp::NavigateToHistoryEntryResult {})
            }
            cdp::Command::SetDocumentContent(params) => {
                set_document_content(tab, &params).await?;
                reply::<cdp::SetDocumentContentParams>(cdp::SetDocumentContentResult {})
            }
            cdp::Command::HandleJavaScriptDialog(params) => {
                self.handle_javascript_dialog(tab, params)?;
                reply::<cdp::HandleJavaScriptDialogParams>(cdp::HandleJavaScriptDialogResult {})
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-bringToFront — focus is page state the engine already reports as focused
            cdp::Command::BringToFront(_) => {
                reply::<cdp::BringToFrontParams>(cdp::BringToFrontResult {})
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-stopLoading
            cdp::Command::StopLoading(_) => {
                tab.stop_loading()
                    .await
                    .map_err(|error| DispatchError::Failed(error.to_string()))?;
                reply::<cdp::StopLoadingParams>(cdp::StopLoadingResult {})
            }
            cdp::Command::CaptureScreenshot(params) => {
                let omit_background = self.omit_background.get(&tab.id()) == Some(&true);
                reply::<cdp::CaptureScreenshotParams>(
                    capture_screenshot(tab, &params, omit_background).await?,
                )
            }
            cdp::Command::StartScreencast(params) => {
                self.start_screencast(tab, &params, request.session).await?;
                reply::<cdp::StartScreencastParams>(cdp::StartScreencastResult {})
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-stopScreencast
            cdp::Command::StopScreencast(_) => {
                self.stop_owned_screencast(tab, request.session).await;
                reply::<cdp::StopScreencastParams>(cdp::StopScreencastResult {})
            }
            cdp::Command::ScreencastFrameAck(params) => {
                self.screencast_frame_ack(tab, &params, request.session)
                    .await?;
                reply::<cdp::ScreencastFrameAckParams>(cdp::ScreencastFrameAckResult {})
            }
            cdp::Command::CreateIsolatedWorld(params) => reply::<cdp::CreateIsolatedWorldParams>(
                self.create_isolated_world(tab, params, request.session)?,
            ),
            cdp::Command::SetLifecycleEventsEnabled(params) => {
                self.set_lifecycle_events_enabled(params.enabled);
                reply::<cdp::SetLifecycleEventsEnabledParams>(
                    cdp::SetLifecycleEventsEnabledResult {},
                )
            }
            cdp::Command::GetFrameTree(_) => {
                reply::<cdp::GetFrameTreeParams>(cdp::GetFrameTreeResult {
                    frame_tree: frame_tree(tab).await?,
                })
            }
            cdp::Command::GetResourceTree(_) => {
                reply::<cdp::GetResourceTreeParams>(cdp::GetResourceTreeResult {
                    frame_tree: resource_tree(tab).await?,
                })
            }
            cdp::Command::GetLayoutMetrics(_) => {
                reply::<cdp::GetLayoutMetricsParams>(layout_metrics(tab).await?)
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-reload
            cdp::Command::Reload(_) => {
                tab.reload()
                    .await
                    .map_err(|error| DispatchError::Failed(error.to_string()))?;
                reply::<cdp::ReloadParams>(cdp::ReloadResult {})
            }
            cdp::Command::AddScriptToEvaluateOnNewDocument(params) => {
                reply::<cdp::AddScriptToEvaluateOnNewDocumentParams>(
                    add_init_script(tab, params).await?,
                )
            }
            cdp::Command::RemoveScriptToEvaluateOnNewDocument(params) => {
                remove_init_script(tab, &params).await?;
                reply::<cdp::RemoveScriptToEvaluateOnNewDocumentParams>(
                    cdp::RemoveScriptToEvaluateOnNewDocumentResult {},
                )
            }
            cdp::Command::GetNavigationHistory(_) => {
                reply::<cdp::GetNavigationHistoryParams>(navigation_history(tab).await?)
            }
            // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-setFontFamilies — the renderer resolves generic families from its own font set
            cdp::Command::SetFontFamilies(_) => {
                reply::<cdp::SetFontFamiliesParams>(cdp::SetFontFamiliesResult {})
            }
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-enable
    fn page_enable(&mut self, tab: &TabHandle, session: Option<&str>) -> Result<(), DispatchError> {
        self.subscribe_tab(tab, session)?;
        self.prompt_tabs.insert(tab.id());
        if self.prompt_rx.is_none() {
            self.prompt_rx = Some(self.automation.subscribe_prompts());
        }
        self.automation.set_tab_prompt_behavior(
            tab.id(),
            Some(PromptBehaviorMap::uniform(PromptBehavior::Ignore)),
        );
        Ok(())
    }

    async fn page_disable(&mut self, tab: &TabHandle, session: Option<&str>) {
        self.stop_owned_screencast(tab, session).await;
        self.prompt_tabs.remove(&tab.id());
        if !self.network_enabled.contains(&tab.id()) {
            self.unsubscribe_tab(tab.id(), session);
        }
        self.automation.clear_tab_prompt(tab.id());
        if self.prompt_tabs.is_empty() {
            self.prompt_rx = None;
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-navigate
    async fn navigate(
        &mut self,
        tab: &TabHandle,
        params: cdp::NavigateParams,
        request: Request<'_>,
    ) -> Result<DispatchResult, DispatchError> {
        if let Some(frame) = &params.frame_id
            && requested_frame(tab, Some(&frame.0))? != FrameId::MAIN
        {
            return Err(DispatchError::Failed(
                "Page.navigate frameId of a child frame is not supported by the CDP surface"
                    .to_owned(),
            ));
        }
        let url = if params.url.is_empty() {
            "about:blank"
        } else {
            params.url.as_str()
        };
        let frame_id = cdp::FrameId(tab.id().to_string());
        let events = tab
            .subscribe()
            .map_err(|error| DispatchError::Failed(error.to_string()))?;
        let outcome = open_url_with_referrer(tab, url, params.referrer.as_deref()).await?;
        if outcome == GotoOutcome::Fragment {
            return reply::<cdp::NavigateParams>(cdp::NavigateResult {
                frame_id,
                loader_id: None,
                error_text: None,
                is_download: None,
            });
        }
        let request = request.to_owned();
        let tab_id = tab.id();
        let fallback_loader = self
            .current_loaders
            .get(&tab_id)
            .map_or_default(ToString::to_string);
        self.defer(async move {
            let ended =
                crate::core::dispatch::wait_for_navigation_with_id(events, Duration::from_secs(30))
                    .await;
            let loader_id = ended
                .navigation
                .map_or(fallback_loader, |id| id.to_string());
            request.reply::<cdp::NavigateParams>(cdp::NavigateResult {
                frame_id,
                loader_id: Some(LoaderId(loader_id)),
                error_text: ended.error_text.map(str::to_owned),
                is_download: ended.is_download.then_some(true),
            })
        });
        Ok(DispatchResult::Deferred)
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast
    async fn start_screencast(
        &mut self,
        tab: &TabHandle,
        params: &cdp::StartScreencastParams,
        session: Option<&str>,
    ) -> Result<(), DispatchError> {
        if params.send_last_frame == Some(true) {
            return Err(DispatchError::Failed(
                "Page.startScreencast: final sendLastFrame option is not supported".to_owned(),
            ));
        }
        if params.max_frames_in_flight.is_some_and(|count| count != 1) {
            return Err(DispatchError::Failed(
                "Page.startScreencast: maxFramesInFlight other than 1 is not supported".to_owned(),
            ));
        }
        if self.screencast.contains_key(&tab.id()) {
            return Err(DispatchError::Failed(
                "Page.startScreencast: a screencast is already running".to_owned(),
            ));
        }
        self.next_screencast = self.next_screencast.saturating_add(1);
        let session_id = self.next_screencast;
        let options = screencast_options(params, session_id)?;
        let subscribed = !self.has_subscription(tab.id(), session);
        if subscribed {
            self.subscribe_tab(tab, session)?;
        }
        if let Err(error) = tab.start_screencast(options).await {
            if subscribed {
                self.unsubscribe_tab(tab.id(), session);
            }
            return Err(DispatchError::Failed(error.to_string()));
        }
        self.screencast.insert(
            tab.id(),
            ScreencastState {
                tab: tab.clone(),
                session: session.map(str::to_owned),
                session_id,
                subscribed,
            },
        );
        Ok(())
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-screencastFrameAck
    async fn screencast_frame_ack(
        &mut self,
        tab: &TabHandle,
        params: &cdp::ScreencastFrameAckParams,
        session: Option<&str>,
    ) -> Result<(), DispatchError> {
        let Some(state) = self.screencast.get(&tab.id()) else {
            return Ok(());
        };
        if state.session.as_deref() != session {
            return Ok(());
        }
        let session_id = u64::try_from(params.session_id)
            .map_err(|_| DispatchError::InvalidParams("sessionId".to_owned()))?;
        tab.screencast_frame_ack(session_id)
            .await
            .map_err(|error| DispatchError::Failed(error.to_string()))
    }

    pub(super) async fn stop_owned_screencast(&mut self, tab: &TabHandle, session: Option<&str>) {
        let owned = self
            .screencast
            .get(&tab.id())
            .is_some_and(|state| state.session.as_deref() == session);
        if !owned {
            return;
        }
        let Some(state) = self.screencast.remove(&tab.id()) else {
            return;
        };
        if state.subscribed {
            self.unsubscribe_tab(tab.id(), session);
        }
        if let Err(error) = state.tab.stop_screencast().await {
            logging::warn!(target: "cdp", "stopping screencast failed: {error}");
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-handleJavaScriptDialog
    fn handle_javascript_dialog(
        &self,
        tab: &TabHandle,
        params: cdp::HandleJavaScriptDialogParams,
    ) -> Result<(), DispatchError> {
        if self
            .browser
            .prompt_broker()
            .handle_prompt(tab.id(), params.accept, params.prompt_text)
        {
            Ok(())
        } else {
            Err(DispatchError::Failed("No dialog is showing".to_owned()))
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld
    fn create_isolated_world(
        &mut self,
        tab: &TabHandle,
        params: cdp::CreateIsolatedWorldParams,
        session: Option<&str>,
    ) -> Result<cdp::CreateIsolatedWorldResult, DispatchError> {
        let frame = requested_frame(tab, Some(&params.frame_id.0))?;
        let id = self.next_context_id();
        let name = params.world_name.unwrap_or_default();
        if !name.is_empty() {
            let worlds = self.isolated_worlds.entry((tab.id(), frame)).or_default();
            if !worlds.contains(&name) {
                worlds.push(name.clone());
            }
            self.isolated_contexts
                .insert(id, (tab.id(), frame, name.clone()));
        }
        self.push_event(
            session,
            &ExecutionContextCreatedEvent {
                context: ExecutionContextDescription {
                    id,
                    origin: "://".to_owned(),
                    name,
                    unique_id: context_unique_id(id),
                    aux_data: Some(context_aux_data(false, &cdp_frame_id(tab.id(), frame))),
                },
            },
        );
        Ok(cdp::CreateIsolatedWorldResult {
            execution_context_id: id,
        })
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-setLifecycleEventsEnabled — networkAlmostIdle and networkIdle need the network stream even when the Network domain is off
    fn set_lifecycle_events_enabled(&mut self, enabled: bool) {
        self.lifecycle_events = enabled;
        if enabled {
            self.ensure_network_rx();
        } else {
            self.idle_states.clear();
            self.maybe_drop_network_rx();
        }
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-setDocumentContent
async fn set_document_content(
    tab: &TabHandle,
    params: &cdp::SetDocumentContentParams,
) -> Result<(), DispatchError> {
    let frame = requested_frame(tab, Some(&params.frame_id.0))?;
    if frame == FrameId::MAIN {
        return tab
            .load_html(&params.html)
            .await
            .map_err(|error| DispatchError::Failed(error.to_string()));
    }
    let script = format!(
        "(() => {{ document.open(); document.write({}); document.close(); }})()",
        json_string(&params.html)
    );
    tab.execute_script(ExecuteScriptOptions {
        target: ExecutionTarget::Frame(frame),
        source: browser::ScriptSource::BrowserStrict(&script),
        timeout: None,
    })
    .await
    .map_err(|error| DispatchError::Failed(error.to_string()))?;
    Ok(())
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-addScriptToEvaluateOnNewDocument
async fn add_init_script(
    tab: &TabHandle,
    params: cdp::AddScriptToEvaluateOnNewDocumentParams,
) -> Result<cdp::AddScriptToEvaluateOnNewDocumentResult, DispatchError> {
    let timing = if params.run_immediately.unwrap_or(false) {
        ScriptInstallTiming::AlsoCurrentDocument
    } else {
        ScriptInstallTiming::OnlyNextDocument
    };
    let id = tab
        .add_init_script(params.source, timing)
        .await
        .map_err(|error| DispatchError::Failed(error.to_string()))?;
    let browser::InitScriptId::Tab(id) = id else {
        return Err(DispatchError::Failed(format!(
            "tab returned a user-context script id {id:?}"
        )));
    };
    Ok(cdp::AddScriptToEvaluateOnNewDocumentResult {
        identifier: cdp::ScriptIdentifier(id.to_string()),
    })
}

fn tree_frame(tab: TabId, frame: &FrameInfo, all: &[FrameInfo]) -> cdp::Frame {
    let id = cdp_frame_id(tab, frame.id);
    let parent = frame.parent.map(|parent| cdp_frame_id(tab, parent));
    frame_object(
        &id,
        parent.as_deref(),
        "",
        &frame.url,
        secure_context_type(&frame.url, insecure_ancestor(frame, all)),
    )
}

async fn main_frame_without_tree(tab: &TabHandle) -> Result<cdp::Frame, DispatchError> {
    let url = tab
        .document_url(FrameId::MAIN)
        .await
        .map_err(|error| DispatchError::Failed(error.to_string()))?;
    Ok(frame_object(
        &tab.id().to_string(),
        None,
        "",
        &url,
        secure_context_type(&url, false),
    ))
}

fn frame_tree_node(tab: TabId, frame: &FrameInfo, all: &[FrameInfo]) -> cdp::FrameTree {
    let children: Vec<cdp::FrameTree> = all
        .iter()
        .filter(|child| child.parent == Some(frame.id))
        .map(|child| frame_tree_node(tab, child, all))
        .collect();
    cdp::FrameTree {
        frame: tree_frame(tab, frame, all),
        child_frames: (!children.is_empty()).then_some(children),
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-getFrameTree
async fn frame_tree(tab: &TabHandle) -> Result<cdp::FrameTree, DispatchError> {
    let frames = tab
        .frames()
        .await
        .map_err(|error| DispatchError::Failed(error.to_string()))?;
    if let Some(main) = frames.iter().find(|frame| frame.id == FrameId::MAIN) {
        return Ok(frame_tree_node(tab.id(), main, &frames));
    }
    Ok(cdp::FrameTree {
        frame: main_frame_without_tree(tab).await?,
        child_frames: None,
    })
}

fn resource_tree_node(tab: TabId, frame: &FrameInfo, all: &[FrameInfo]) -> cdp::FrameResourceTree {
    let children: Vec<cdp::FrameResourceTree> = all
        .iter()
        .filter(|child| child.parent == Some(frame.id))
        .map(|child| resource_tree_node(tab, child, all))
        .collect();
    cdp::FrameResourceTree {
        frame: tree_frame(tab, frame, all),
        child_frames: (!children.is_empty()).then_some(children),
        resources: Vec::new(),
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-getResourceTree — the engine keeps no per-frame resource list, so resources is empty
async fn resource_tree(tab: &TabHandle) -> Result<cdp::FrameResourceTree, DispatchError> {
    let frames = tab
        .frames()
        .await
        .map_err(|error| DispatchError::Failed(error.to_string()))?;
    if let Some(main) = frames.iter().find(|frame| frame.id == FrameId::MAIN) {
        return Ok(resource_tree_node(tab.id(), main, &frames));
    }
    Ok(cdp::FrameResourceTree {
        frame: main_frame_without_tree(tab).await?,
        child_frames: None,
        resources: Vec::new(),
    })
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-getLayoutMetrics
async fn layout_metrics(tab: &TabHandle) -> Result<cdp::GetLayoutMetricsResult, DispatchError> {
    let viewport = tab
        .viewport()
        .await
        .map_err(|error| DispatchError::Failed(error.to_string()))?;
    let (content_width, content_height) = tab
        .content_size(FrameId::MAIN)
        .await
        .map_err(|error| DispatchError::Failed(error.to_string()))?;
    let layout_viewport = cdp::LayoutViewport {
        page_x: 0,
        page_y: 0,
        client_width: i64::from(viewport.width),
        client_height: i64::from(viewport.height),
    };
    let visual_viewport = cdp::VisualViewport {
        offset_x: 0.0,
        offset_y: 0.0,
        page_x: 0.0,
        page_y: 0.0,
        client_width: f64::from(viewport.width),
        client_height: f64::from(viewport.height),
        scale: 1.0,
        zoom: None,
    };
    let content_size = Rect {
        x: 0.0,
        y: 0.0,
        width: f64::from(content_width),
        height: f64::from(content_height),
    };
    Ok(cdp::GetLayoutMetricsResult {
        layout_viewport: layout_viewport.clone(),
        visual_viewport: visual_viewport.clone(),
        content_size: content_size.clone(),
        css_layout_viewport: layout_viewport,
        css_visual_viewport: visual_viewport,
        css_content_size: content_size,
    })
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-getNavigationHistory
async fn navigation_history(
    tab: &TabHandle,
) -> Result<cdp::GetNavigationHistoryResult, DispatchError> {
    let history = tab
        .history()
        .await
        .map_err(|error| DispatchError::Failed(error.to_string()))?;
    let entries = history
        .entries()
        .iter()
        .map(|entry| {
            Ok(cdp::NavigationEntry {
                id: protocol_integer(entry.id().get())?,
                url: entry.url().as_str().to_owned(),
                user_typed_url: entry.url().as_str().to_owned(),
                title: entry.title().to_owned(),
                transition_type: cdp::TransitionType::Other,
            })
        })
        .collect::<Result<Vec<_>, DispatchError>>()?;
    Ok(cdp::GetNavigationHistoryResult {
        current_index: protocol_integer(history.current_index())?,
        entries,
    })
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-captureScreenshot
async fn capture_screenshot(
    tab: &TabHandle,
    params: &cdp::CaptureScreenshotParams,
    omit_background: bool,
) -> Result<cdp::CaptureScreenshotResult, DispatchError> {
    let format = match params.format.unwrap_or(cdp::CaptureScreenshotFormat::Png) {
        cdp::CaptureScreenshotFormat::Png => ScreenshotFormat::Png,
        cdp::CaptureScreenshotFormat::Jpeg => ScreenshotFormat::Jpeg {
            quality: quality(params.quality)?,
        },
        cdp::CaptureScreenshotFormat::Webp => ScreenshotFormat::Webp,
    };
    let clip = params.clip.as_ref().map(|clip| ScreenshotClip {
        x: clip_coordinate(clip.x),
        y: clip_coordinate(clip.y),
        width: clip_coordinate(clip.width),
        height: clip_coordinate(clip.height),
    });
    let (viewport_width, viewport_height) = if let Some(clip) = clip {
        (
            capture_side(f64::from(clip.x + clip.width)),
            capture_side(f64::from(clip.y + clip.height)),
        )
    } else {
        let viewport = tab
            .viewport()
            .await
            .map_err(|error| DispatchError::Failed(error.to_string()))?;
        (viewport.width, viewport.height)
    };
    let image = tab
        .screenshot(
            FrameId::MAIN,
            ScreenshotRequest {
                render: RenderRequest {
                    viewport_width,
                    viewport_height,
                    clip,
                    omit_background,
                },
                format,
            },
        )
        .await
        .map_err(|error| DispatchError::Failed(error.to_string()))?;
    Ok(cdp::CaptureScreenshotResult {
        data: BASE64_STANDARD.encode(&image),
    })
}

fn quality(quality: Option<i64>) -> Result<u8, DispatchError> {
    quality.map_or(Ok(80), |quality| {
        u8::try_from(quality).map_err(|_| DispatchError::InvalidParams("quality".to_owned()))
    })
}

fn clip_coordinate(value: f64) -> f32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "screenshot clips are CSS pixels far inside f32 range; out-of-range values saturate"
    )]
    return value as f32;
}

pub(super) fn capture_side(extent: f64) -> u32 {
    if !extent.is_finite() || extent < 1.0 {
        return 1;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "extent is finite, positive, and capped at MAX_SCREENSHOT_DIM"
    )]
    return extent.min(MAX_SCREENSHOT_DIM) as u32;
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast
fn screencast_options(
    params: &cdp::StartScreencastParams,
    session_id: u64,
) -> Result<ScreencastOptions, DispatchError> {
    let format = match params.format {
        Some(cdp::StartScreencastFormat::Jpeg) => ScreencastFormat::Jpeg {
            quality: quality(params.quality)?,
        },
        Some(cdp::StartScreencastFormat::Png) | None => ScreencastFormat::Png,
    };
    let dimension = |value: Option<i64>, name: &str| {
        value
            .map(|value| {
                u32::try_from(value).map_err(|_| DispatchError::InvalidParams(name.to_owned()))
            })
            .transpose()
    };
    let every_nth_frame = u32::try_from(params.every_nth_frame.unwrap_or(1))
        .ok()
        .and_then(std::num::NonZeroU32::new)
        .ok_or_else(|| {
            DispatchError::Failed(
                "Page.startScreencast: everyNthFrame must be a positive integer".to_owned(),
            )
        })?;
    Ok(ScreencastOptions {
        session_id,
        format,
        max_width: dimension(params.max_width, "maxWidth")?,
        max_height: dimension(params.max_height, "maxHeight")?,
        every_nth_frame,
    })
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-navigateToHistoryEntry
async fn navigate_to_history_entry(
    tab: &TabHandle,
    params: &cdp::NavigateToHistoryEntryParams,
) -> Result<(), DispatchError> {
    let entry = u64::try_from(params.entry_id)
        .map_err(|_| DispatchError::InvalidParams("entryId".to_owned()))?;
    tab.traverse_to_entry(browser::EntryId::new(entry))
        .await
        .map_err(|error| DispatchError::Failed(error.to_string()))
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-removeScriptToEvaluateOnNewDocument
async fn remove_init_script(
    tab: &TabHandle,
    params: &cdp::RemoveScriptToEvaluateOnNewDocumentParams,
) -> Result<(), DispatchError> {
    let id = params
        .identifier
        .0
        .parse::<u64>()
        .map_err(|_| DispatchError::InvalidParams("identifier".to_owned()))?;
    tab.remove_init_script(browser::InitScriptId::Tab(id))
        .await
        .map_err(|error| DispatchError::Failed(error.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-captureScreenshot
    #[test]
    fn capture_sides_are_bounded() {
        assert_eq!(capture_side(f64::NAN), 1);
        assert_eq!(capture_side(0.0), 1);
        assert_eq!(capture_side(1500.0), 1500);
        assert_eq!(capture_side(10_000.0), 4096);
    }
}
