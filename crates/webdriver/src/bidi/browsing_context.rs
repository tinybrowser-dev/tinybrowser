// https://w3c.github.io/webdriver-bidi/#module-browsingContext

use crate::bidi::protocol::encode;
use std::sync::Arc;
use std::time::Duration;

use bidi_protocol::browser::UserContext;
use bidi_protocol::browsing_context::{
    ActivateParameters, CaptureScreenshotParameters, CaptureScreenshotParametersOrigin,
    CaptureScreenshotResult, ClipRectangle, CloseParameters, CreateParameters, CreateResult,
    CreateType, GetTreeParameters, GetTreeResult, HandleUserPromptParameters, ImageFormat, Info,
    LocateNodesParameters, LocateNodesResult, Locator, NavigateParameters, NavigateResult,
    Navigation, ReloadParameters, SetBypassCspParameters, SetBypassCspParametersBypass,
    SetViewportParameters, TraverseHistoryParameters,
};
use bidi_protocol::script::NodeRemoteValue;
use bidi_protocol::{EmptyResult, ErrorCode, NonEmpty, Nullable};
use browser::{
    EmulationUpdate, FrameId, FrameInfo, NewTabOptions, RemoteValue, RenderRequest, ScreenshotClip,
    ScreenshotFormat, ScreenshotRequest, TabClose, TabCloseError, TabError, TabHandle, TabId,
    TabPlacement, UserContextId, WindowId,
};
use serde_json::{Value, json};

use crate::bidi::emulation::{
    Configuration, Targets, resolve_configuration_targets, store_configuration,
};
use crate::bidi::protocol::{
    BidiError, BidiResult, browsing_context_id, runtime_js, user_context_id,
};
use crate::bidi::script::{SerializationDefaults, serialization_options};
use crate::bidi::{BidiState, NavigationEnd, WaitCondition};
use crate::session::{format_context_id, parse_context_id};

// https://w3c.github.io/webdriver-bidi/#module-browsingContext
pub(crate) async fn dispatch(
    state: &Arc<BidiState>,
    command: bidi_protocol::browsing_context::Command,
) -> BidiResult<Value> {
    match command {
        bidi_protocol::browsing_context::Command::Create(params) => {
            encode(create(state, params).await)
        }
        bidi_protocol::browsing_context::Command::Close(params) => {
            encode(close(state, params).await)
        }
        bidi_protocol::browsing_context::Command::GetTree(params) => {
            encode(get_tree(state, params).await)
        }
        bidi_protocol::browsing_context::Command::Navigate(params) => {
            encode(navigate(state, params).await)
        }
        bidi_protocol::browsing_context::Command::Reload(params) => {
            encode(reload(state, params).await)
        }
        bidi_protocol::browsing_context::Command::TraverseHistory(params) => {
            encode(traverse_history(state, params).await)
        }
        bidi_protocol::browsing_context::Command::Activate(params) => {
            encode(activate(state, params).await)
        }
        bidi_protocol::browsing_context::Command::SetViewport(params) => {
            encode(set_viewport(state, params).await)
        }
        bidi_protocol::browsing_context::Command::CaptureScreenshot(params) => {
            encode(capture_screenshot(state, params).await)
        }
        bidi_protocol::browsing_context::Command::LocateNodes(params) => {
            encode(locate_nodes(state, params).await)
        }
        bidi_protocol::browsing_context::Command::HandleUserPrompt(params) => {
            encode(handle_user_prompt(state, params).await)
        }
        bidi_protocol::browsing_context::Command::SetBypassCsp(params) => {
            encode(set_bypass_csp(state, params).await)
        }
    }
}

pub(crate) async fn resolve_context(
    state: &Arc<BidiState>,
    raw: &str,
) -> Result<(TabHandle, FrameId), BidiError> {
    let Some((tab_id, frame_id)) = parse_context_id(raw) else {
        return Err(BidiError::no_such_frame(format!("unknown context: {raw}")));
    };
    let tab = state
        .browser
        .tab(tab_id)
        .map_err(|_| BidiError::no_such_frame(format!("unknown context: {raw}")))?;
    // https://w3c.github.io/webdriver-bidi/#command-browsingContext-handleUserPrompt — read the frame tree without waiting on the tab, which can be held by a document blocked in a user prompt.
    if frame_id != FrameId::MAIN && !tab.has_frame(frame_id) {
        return Err(BidiError::no_such_frame(format!("unknown frame: {raw}")));
    }
    Ok((tab, frame_id))
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-create
pub(crate) async fn create(
    state: &Arc<BidiState>,
    params: CreateParameters,
) -> BidiResult<CreateResult> {
    let background = params.background.unwrap_or(false);
    let ref_tab = if let Some(ref_ctx) = params.reference_context.as_ref() {
        let (tab, frame) = resolve_context(state, &ref_ctx.0).await?;
        if frame != FrameId::MAIN {
            return Err(BidiError::invalid_argument(
                "referenceContext must be a top-level browsing context",
            ));
        }
        Some(tab)
    } else {
        None
    };
    let user_context = match params.user_context {
        Some(raw) => {
            let Some(uc) = UserContextId::parse(raw.0.clone()) else {
                return Err(BidiError::no_such_user_context(format!(
                    "unknown user context: {}",
                    raw.0
                )));
            };
            let known = state.browser.user_contexts().unwrap_or_default();
            if !known.contains(&uc) {
                return Err(BidiError::no_such_user_context(format!(
                    "unknown user context: {}",
                    raw.0
                )));
            }
            uc
        }
        None => ref_tab
            .as_ref()
            .map_or_else(UserContextId::default_context, |tab| {
                tab.user_context().clone()
            }),
    };
    // https://w3c.github.io/webdriver-bidi/#command-browsingContext-create — a "tab" joins the window of the reference context, and a "window" is a new one.
    let placement = match params.r#type {
        CreateType::Window => TabPlacement::NewWindow,
        CreateType::Tab => ref_tab
            .filter(|tab| *tab.user_context() == user_context)
            .and_then(|tab| state.browser.window_of(tab.id()))
            .map_or(TabPlacement::CurrentWindow, TabPlacement::Window),
    };
    let tab = state
        .browser
        .create_tab_with(NewTabOptions {
            user_context: user_context.clone(),
            placement,
            active: !background,
            index: None,
        })
        .await
        .map_err(|err| BidiError::unknown_error(err.to_string()))?;
    let _ = tab.load_html("<!doctype html><title></title>").await;
    state.attach_tab(tab.id(), crate::bidi::TabAttach::Created);
    state.browser.sync_page_states().await;
    Ok(CreateResult {
        context: browsing_context_id(tab.id(), FrameId::MAIN),
        user_context: Some(user_context_id(&user_context)),
    })
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-close
pub(crate) async fn close(
    state: &Arc<BidiState>,
    params: CloseParameters,
) -> BidiResult<EmptyResult> {
    let ctx = params.context.0.as_str();
    let prompt_unload = params.prompt_unload.unwrap_or(false);
    let (tab, frame) = resolve_context(state, ctx).await?;
    if frame != FrameId::MAIN {
        return Err(BidiError::invalid_argument(
            "cannot close a non-top-level browsing context",
        ));
    }
    // https://html.spec.whatwg.org/multipage/document-sequences.html#close-a-top-level-traversable
    if prompt_unload {
        return match state.browser.close_tab_unless_canceled(tab.id()).await {
            Ok(TabClose::Closed | TabClose::Canceled) => Ok(EmptyResult::default()),
            Err(TabCloseError::Browser(_)) => {
                Err(BidiError::no_such_frame(format!("unknown context: {ctx}")))
            }
            Err(error @ TabCloseError::UnloadCheck(_)) => {
                Err(BidiError::unknown_error(error.to_string()))
            }
        };
    }
    state
        .browser
        .close_tab(tab.id())
        .await
        .map_err(|_| BidiError::no_such_frame(format!("unknown context: {ctx}")))?;
    Ok(EmptyResult::default())
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-getTree
pub(crate) async fn get_tree(
    state: &Arc<BidiState>,
    params: GetTreeParameters,
) -> BidiResult<GetTreeResult> {
    let max_depth = params
        .max_depth
        .map(|depth| usize::try_from(depth.get()).unwrap_or(usize::MAX));
    let root = params.root.as_ref().map(|root| root.0.as_str());
    let contexts = if let Some(root_id) = root {
        let (tab, frame) = resolve_context(state, root_id).await?;
        vec![build_tree_info(state, &tab, frame, max_depth, 0).await?]
    } else {
        let ids = state
            .browser
            .all_tabs()
            .map_err(|err| BidiError::unknown_error(err.to_string()))?;
        let mut out = Vec::with_capacity(ids.len());
        for id in ids {
            if let Ok(tab) = state.browser.tab(id) {
                out.push(build_tree_info(state, &tab, FrameId::MAIN, max_depth, 0).await?);
            }
        }
        out
    };
    Ok(GetTreeResult { contexts })
}

async fn build_tree_info(
    state: &Arc<BidiState>,
    tab: &TabHandle,
    root: FrameId,
    max_depth: Option<usize>,
    depth: usize,
) -> Result<Info, BidiError> {
    let frames = tab
        .frames()
        .await
        .map_err(|err| BidiError::unknown_error(err.to_string()))?;
    let tab_id = tab.id();
    let opener = state.browser.original_opener(tab_id);
    let window = state
        .browser
        .window_of(tab_id)
        .ok_or_else(|| BidiError::no_such_frame("the tab closed"))?;
    let uc = tab.user_context();
    let Some(node) = frames.iter().find(|f| f.id == root) else {
        return Err(BidiError::no_such_frame("frame not found"));
    };
    Ok(navigable_info(
        (tab_id, window),
        uc,
        opener,
        node,
        &frames,
        max_depth,
        depth,
    ))
}

// https://w3c.github.io/webdriver-bidi/#get-the-navigable-info — depth 0 is the root, which carries its parent id; max_depth None is no limit.
pub(crate) fn navigable_info(
    (tab_id, window): (TabId, WindowId),
    user_context: &UserContextId,
    original_opener: Option<(TabId, FrameId)>,
    frame: &FrameInfo,
    all: &[FrameInfo],
    max_depth: Option<usize>,
    depth: usize,
) -> Info {
    let children = if max_depth.is_some_and(|max| depth >= max) {
        Nullable::Null
    } else {
        Nullable::Value(
            all.iter()
                .filter(|f| f.parent == Some(frame.id))
                .map(|child| {
                    navigable_info(
                        (tab_id, window),
                        user_context,
                        None,
                        child,
                        all,
                        max_depth,
                        depth + 1,
                    )
                })
                .collect(),
        )
    };
    let parent = (depth == 0).then(|| match frame.parent {
        Some(parent) => Nullable::Value(browsing_context_id(tab_id, parent)),
        None => Nullable::Null,
    });
    // https://w3c.github.io/webdriver-bidi/#original-opener
    let original_opener = match original_opener {
        Some((tab, opener_frame)) if frame.id == FrameId::MAIN => {
            Nullable::Value(browsing_context_id(tab, opener_frame))
        }
        _ => Nullable::Null,
    };
    Info {
        children,
        client_window: crate::bidi::browser_mod::client_window(window),
        context: browsing_context_id(tab_id, frame.id),
        original_opener,
        url: frame.url.clone(),
        user_context: user_context_id(user_context),
        parent,
        title: None,
    }
}

// https://w3c.github.io/webdriver-bidi/#type-browser-UserContext
pub(crate) fn resolve_user_contexts(
    state: &Arc<BidiState>,
    user_contexts: &NonEmpty<UserContext>,
) -> Result<Vec<UserContextId>, BidiError> {
    let known = state.browser.user_contexts().unwrap_or_default();
    user_contexts
        .as_slice()
        .iter()
        .map(|user_context| {
            UserContextId::parse(&user_context.0)
                .filter(|id| known.contains(id))
                .ok_or_else(|| BidiError::no_such_user_context(user_context.0.as_str()))
        })
        .collect()
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-navigate
pub(crate) async fn navigate(
    state: &Arc<BidiState>,
    params: NavigateParameters,
) -> BidiResult<NavigateResult> {
    let ctx = params.context.0.as_str();
    let url_spec = params.url.as_str();
    let (tab, frame) = resolve_context(state, ctx).await?;
    let base_str = tab
        .document_url(frame)
        .await
        .unwrap_or_else(|_| "about:blank".to_owned());
    let resolved = url::Url::parse(url_spec)
        .or_else(|_| url::Url::parse(&base_str).and_then(|base| base.join(url_spec)))
        .map_err(|_| BidiError::invalid_argument(format!("invalid url: {url_spec}")))?;
    let (nav_id, ended) = state.navigations.lock().await.request(
        tab.id(),
        frame,
        resolved.as_str(),
        WaitCondition::from_readiness(params.wait),
    );

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
    let begun = tab.navigate_as(nav_id, frame, resolved.as_str()).await;
    if let Err(err) = begun {
        if matches!(err, TabError::NavigationCanceled) {
            // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationFailed
            let _ = rt::timeout(Duration::from_secs(5), ended).await;
        }
        state.navigations.lock().await.forget(nav_id);
        return Err(match err {
            TabError::InvalidUrl { spec } => BidiError::unknown_error(spec),
            other => BidiError::unknown_error(other.to_string()),
        });
    }
    let url = await_navigation(state, nav_id, ended).await?;
    Ok(NavigateResult {
        navigation: Nullable::Value(Navigation(nav_id.to_string())),
        url,
    })
}

// https://w3c.github.io/webdriver-bidi/#await-a-navigation
async fn await_navigation(
    state: &Arc<BidiState>,
    nav_id: browser::NavigationId,
    ended: tokio::sync::oneshot::Receiver<NavigationEnd>,
) -> Result<String, BidiError> {
    let end = ended.await;
    state.navigations.lock().await.forget(nav_id);
    navigation_end(
        end.map_err(|_| BidiError::unknown_error("the navigation ended without a status"))?,
    )
}

fn navigation_end(end: NavigationEnd) -> Result<String, BidiError> {
    match end {
        NavigationEnd::Aborted { url }
        | NavigationEnd::Committed { url }
        | NavigationEnd::DomContentLoaded { url }
        | NavigationEnd::Loaded { url }
        | NavigationEnd::FragmentNavigated { url }
        | NavigationEnd::DownloadStarted { url } => Ok(url),
        NavigationEnd::Failed => Err(BidiError::unknown_error("navigation failed")),
    }
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-reload
pub(crate) async fn reload(
    state: &Arc<BidiState>,
    params: ReloadParameters,
) -> BidiResult<NavigateResult> {
    let ctx = params.context.0.as_str();
    let (tab, frame) = resolve_context(state, ctx).await?;
    let url = tab
        .document_url(frame)
        .await
        .map_err(|err| BidiError::unknown_error(err.to_string()))?;
    let (nav_id, ended) = state.navigations.lock().await.request(
        tab.id(),
        frame,
        &url,
        WaitCondition::from_readiness(params.wait),
    );
    let begun = tab.reload_as(nav_id, frame).await;
    if let Err(err) = begun {
        state.navigations.lock().await.forget(nav_id);
        return Err(BidiError::unknown_error(err.to_string()));
    }
    let url = await_navigation(state, nav_id, ended).await?;
    Ok(NavigateResult {
        navigation: Nullable::Value(Navigation(nav_id.to_string())),
        url,
    })
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-traverseHistory
pub(crate) async fn traverse_history(
    state: &Arc<BidiState>,
    params: TraverseHistoryParameters,
) -> BidiResult<EmptyResult> {
    let ctx = params.context.0.as_str();
    let delta = i32::try_from(params.delta.get())
        .map_err(|_| BidiError::invalid_argument("delta out of i32 range"))?;
    let (tab, frame) = resolve_context(state, ctx).await?;
    if frame != FrameId::MAIN {
        return Err(BidiError::invalid_argument(
            "traverseHistory requires a top-level context",
        ));
    }
    let history = tab
        .history()
        .await
        .map_err(|err| BidiError::unknown_error(err.to_string()))?;
    let current = i64::try_from(history.current_index()).unwrap_or(0);
    let target = current + i64::from(delta);
    let len = i64::try_from(history.entries().len()).unwrap_or(0);
    if target < 0 || target >= len {
        return Err(BidiError::new(
            ErrorCode::NoSuchHistoryEntry,
            "history delta out of bounds",
        ));
    }
    if delta != 0 {
        tab.traverse_history(delta)
            .await
            .map_err(|err| BidiError::unknown_error(err.to_string()))?;
    }
    Ok(EmptyResult::default())
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-activate
pub(crate) async fn activate(
    state: &Arc<BidiState>,
    params: ActivateParameters,
) -> BidiResult<EmptyResult> {
    let ctx = params.context.0.as_str();
    let (tab, frame) = resolve_context(state, ctx).await?;
    if frame != FrameId::MAIN {
        return Err(BidiError::invalid_argument(
            "activate requires a top-level browsing context",
        ));
    }
    state
        .browser
        .activate_tab(tab.id())
        .await
        .map_err(|_| BidiError::no_such_frame(format!("unknown context: {ctx}")))?;
    Ok(EmptyResult::default())
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-setViewport
pub(crate) async fn set_viewport(
    state: &Arc<BidiState>,
    params: SetViewportParameters,
) -> BidiResult<EmptyResult> {
    let device_scale_factor = match params.device_pixel_ratio {
        None => None,
        Some(Nullable::Null) => Some(browser::DeviceScaleFactor::DEFAULT),
        Some(Nullable::Value(ratio)) => {
            Some(browser::DeviceScaleFactor::new(ratio.get()).ok_or_else(|| {
                BidiError::invalid_argument("devicePixelRatio must be a positive number or null")
            })?)
        }
    };
    let viewport = match params.viewport {
        None => None,
        Some(Nullable::Null) => Some((
            browser::DEFAULT_VIEWPORT.width,
            browser::DEFAULT_VIEWPORT.height,
        )),
        Some(Nullable::Value(viewport)) => {
            let width = u32::try_from(viewport.width.get())
                .ok()
                .filter(|v| *v > 0)
                .ok_or_else(|| BidiError::invalid_argument("viewport.width out of range"))?;
            let height = u32::try_from(viewport.height.get())
                .ok()
                .filter(|v| *v > 0)
                .ok_or_else(|| BidiError::invalid_argument("viewport.height out of range"))?;
            Some((width, height))
        }
    };
    let contexts = params
        .context
        .as_ref()
        .and_then(|context| NonEmpty::new(vec![context.clone()]));
    let targets =
        resolve_configuration_targets(state, contexts.as_ref(), params.user_contexts.as_ref())
            .await?;
    match targets {
        Some(Targets::Contexts(tabs)) => {
            for tab in &tabs {
                apply_viewport(tab, viewport, device_scale_factor).await?;
            }
        }
        Some(Targets::UserContexts(user_contexts)) => {
            if viewport.is_some() || device_scale_factor.is_some() {
                for user_context in &user_contexts {
                    if let Ok(tabs) = state.browser.tabs(user_context) {
                        for id in tabs {
                            if let Ok(tab) = state.browser.tab(id) {
                                let _ = apply_viewport(&tab, viewport, device_scale_factor).await;
                            }
                        }
                    }
                }
            }
        }
        None => {
            return Err(BidiError::invalid_argument(
                "either context or userContexts is required",
            ));
        }
    }
    Ok(EmptyResult::default())
}

async fn apply_viewport(
    tab: &TabHandle,
    viewport: Option<(u32, u32)>,
    device_scale_factor: Option<browser::DeviceScaleFactor>,
) -> Result<(), BidiError> {
    if viewport.is_none() && device_scale_factor.is_none() {
        return Ok(());
    }
    let current = tab
        .viewport()
        .await
        .map_err(|err| BidiError::unknown_error(err.to_string()))?;
    let (width, height) = viewport.unwrap_or((current.width, current.height));
    let device_scale_factor = device_scale_factor.unwrap_or(current.device_scale_factor);
    tab.set_viewport(browser::Viewport::new(width, height, device_scale_factor))
        .await
        .map_err(|err| BidiError::unknown_error(err.to_string()))
}

fn parse_screenshot_format(format: Option<ImageFormat>) -> Result<ScreenshotFormat, BidiError> {
    match format {
        None => Ok(ScreenshotFormat::Png),
        Some(format) => match format.r#type.as_str() {
            "image/png" => Ok(ScreenshotFormat::Png),
            "image/jpeg" => {
                let quality = match format.quality {
                    None => 80,
                    Some(q) => {
                        #[expect(
                            clippy::cast_possible_truncation,
                            clippy::cast_sign_loss,
                            reason = "quality is validated within [0.0, 1.0]"
                        )]
                        {
                            (q.get() * 100.0).round() as u8
                        }
                    }
                };
                Ok(ScreenshotFormat::Jpeg { quality })
            }
            other => Err(BidiError::invalid_argument(format!(
                "unsupported image format: {other}"
            ))),
        },
    }
}

async fn resolve_screenshot_clip(
    clip: Option<ClipRectangle>,
    tab: &TabHandle,
    frame: FrameId,
) -> Result<Option<ScreenshotClip>, BidiError> {
    match clip {
        None => Ok(None),
        Some(ClipRectangle::BoxClipRectangle(rect)) => {
            if rect.width <= 0.0 || rect.height <= 0.0 {
                return Err(BidiError::unable_to_capture_screen(
                    "clip rectangle has non-positive size",
                ));
            }
            #[expect(
                clippy::cast_possible_truncation,
                reason = "CSS pixel clip coordinates fit in f32"
            )]
            Ok(Some(ScreenshotClip {
                x: rect.x.max(0.0) as f32,
                y: rect.y.max(0.0) as f32,
                width: rect.width as f32,
                height: rect.height as f32,
            }))
        }
        Some(ClipRectangle::ElementClipRectangle(element)) => {
            resolve_element_clip(&element.element.shared_id.0, tab, frame)
                .await
                .map(Some)
        }
    }
}

async fn resolve_element_clip(
    shared_id: &str,
    tab: &TabHandle,
    frame: FrameId,
) -> Result<ScreenshotClip, BidiError> {
    let runtime = runtime_js();
    let script = format!(
        "(() => {{ {runtime}\n\
         const el = __tbBidi.nodeForSharedId({}, {});\n\
         if (!el || typeof el.getBoundingClientRect !== 'function') return null;\n\
         const r = el.getBoundingClientRect();\n\
         return JSON.stringify({{x:r.x,y:r.y,width:r.width,height:r.height}});\n\
         }})()",
        json!(shared_id),
        json!(format_context_id(tab.id(), frame))
    );
    let rect = match tab
        .execute_script(browser::ExecuteScriptOptions {
            target: browser::ExecutionTarget::Frame(frame),
            source: browser::ScriptSource::BrowserStrict(&script),
            timeout: Some(Duration::from_secs(10)),
        })
        .await
    {
        Ok(RemoteValue::String(text)) => serde_json::from_str::<Value>(&text)
            .map_err(|e| BidiError::unknown_error(e.to_string()))?,
        _ => return Err(BidiError::no_such_node("element not found")),
    };
    let w = rect.get("width").and_then(Value::as_f64).unwrap_or(0.0);
    let h = rect.get("height").and_then(Value::as_f64).unwrap_or(0.0);
    if w <= 0.0 || h <= 0.0 {
        return Err(BidiError::unable_to_capture_screen(
            "element has zero dimensions",
        ));
    }
    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS pixel clip coordinates fit in f32"
    )]
    Ok(ScreenshotClip {
        x: rect
            .get("x")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            .max(0.0) as f32,
        y: rect
            .get("y")
            .and_then(Value::as_f64)
            .unwrap_or(0.0)
            .max(0.0) as f32,
        width: w as f32,
        height: h as f32,
    })
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-captureScreenshot
pub(crate) async fn capture_screenshot(
    state: &Arc<BidiState>,
    params: CaptureScreenshotParameters,
) -> BidiResult<CaptureScreenshotResult> {
    let ctx = params.context.0.as_str();
    let (tab, frame) = resolve_context(state, ctx).await?;
    let origin = params
        .origin
        .unwrap_or(CaptureScreenshotParametersOrigin::Viewport);
    let format = parse_screenshot_format(params.format)?;
    let clip = resolve_screenshot_clip(params.clip, &tab, frame).await?;
    let viewport = tab.viewport().await.unwrap_or(browser::DEFAULT_VIEWPORT);
    let (vw, vh) = (viewport.width, viewport.height);
    let (vw, vh) = if origin == CaptureScreenshotParametersOrigin::Document {
        if let Ok((cw, ch)) = tab.content_size(FrameId::MAIN).await {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "content size is non-negative CSS pixels clamped to >= viewport"
            )]
            (
                (cw.ceil().max(0.0) as u32).max(vw),
                (ch.ceil().max(0.0) as u32).max(vh),
            )
        } else {
            (vw, vh)
        }
    } else {
        (vw, vh)
    };
    let bytes = tab
        .screenshot(
            frame,
            ScreenshotRequest {
                render: RenderRequest {
                    viewport_width: vw,
                    viewport_height: vh,
                    clip,
                    omit_background: false,
                },
                format,
            },
        )
        .await
        .map_err(|err| BidiError::unable_to_capture_screen(err.to_string()))?;
    Ok(CaptureScreenshotResult {
        data: crate::session::encode_base64(&bytes),
    })
}

fn build_locate_nodes_script(
    ctx: &str,
    locator: &Value,
    start_nodes: &Value,
    max_node_count: Option<u64>,
    ser_opts: &Value,
    container_frame: Option<FrameId>,
) -> String {
    let runtime = runtime_js();
    format!(
        "(() => {{ {runtime}\n\
         const contextId = {};\n\
         const locator = {};\n\
         const startNodes = {};\n\
         const maxCount = {};\n\
         const serOpts = {};\n\
         const containerFrame = {};\n\
         let roots = [document];\n\
         if (Array.isArray(startNodes)) {{\n\
           roots = [];\n\
           for (const s of startNodes) {{\n\
             if (!s || typeof s.sharedId !== 'string') return JSON.stringify({{error:'invalid argument',message:'startNode requires sharedId'}});\n\
             const n = __tbBidi.nodeForSharedId(s.sharedId, contextId);\n\
             if (!n) return JSON.stringify({{error:'no such node',message:'unknown start node'}});\n\
             if (n.nodeType !== 1 && n.nodeType !== 9 && n.nodeType !== 11) return JSON.stringify({{error:'invalid argument',message:'start node must be an element, document or document fragment'}});\n\
             roots.push(n);\n\
           }}\n\
         }}\n\
         const found = [];\n\
         const seen = new Set();\n\
         const pushNode = n => {{ if (n && !seen.has(n)) {{ seen.add(n); found.push(n); }} }};\n\
         if (locator.type === 'context') {{\n\
           if (Array.isArray(startNodes)) return JSON.stringify({{error:'invalid argument',message:'startNodes cannot be used with a context locator'}});\n\
           const container = containerFrame === null ? null : host.__tbFrameContainer(containerFrame);\n\
           if (!container) return JSON.stringify({{error:'unknown error',message:'frame container not found'}});\n\
           pushNode(container);\n\
           roots = [];\n\
         }}\n\
         for (const root of roots) {{\n\
           if (locator.type === 'css') {{\n\
             try {{ for (const el of root.querySelectorAll(locator.value)) pushNode(el); }}\n\
             catch (e) {{ return JSON.stringify({{error:'invalid selector',message:String(e)}}); }}\n\
           }} else if (locator.type === 'xpath') {{\n\
             try {{\n\
               const snap = document.evaluate(locator.value, root, null, 7, null);\n\
               for (let i = 0; i < snap.snapshotLength; i++) pushNode(snap.snapshotItem(i));\n\
             }} catch (e) {{ return JSON.stringify({{error:e && e.name === 'SyntaxError' ? 'invalid selector' : 'unknown error',message:String(e)}}); }}\n\
           }} else if (locator.type === 'innerText') {{\n\
             if (locator.value === '') return JSON.stringify({{error:'invalid selector',message:'innerText value must not be empty'}});\n\
             const ignoreCase = Boolean(locator.ignoreCase);\n\
             const matchType = locator.matchType || 'full';\n\
             const target = ignoreCase ? locator.value.toLowerCase() : locator.value;\n\
             const all = root.querySelectorAll ? root.querySelectorAll('*') : [];\n\
             for (const el of all) {{\n\
               const raw = (el.innerText !== undefined ? el.innerText : (el.textContent || '')).trim();\n\
               const txt = ignoreCase ? raw.toLowerCase() : raw;\n\
               const matched = matchType === 'partial' ? txt.includes(target) : txt === target;\n\
               if (matched) pushNode(el);\n\
             }}\n\
           }} else if (locator.type === 'accessibility') {{\n\
             const val = locator.value;\n\
             if (val.role === undefined && val.name === undefined) return JSON.stringify({{error:'invalid selector',message:'accessibility locator needs a name or role'}});\n\
             const all = root.querySelectorAll ? root.querySelectorAll('*') : [];\n\
             for (const el of all) {{\n\
               const role = el.getAttribute('role') || '';\n\
               const name = el.getAttribute('aria-label') || (el.textContent || '').trim();\n\
               if (val.role && role !== val.role) continue;\n\
               if (val.name && name !== val.name) continue;\n\
               pushNode(el);\n\
             }}\n\
           }}\n\
         }}\n\
         const limited = maxCount !== null ? found.slice(0, maxCount) : found;\n\
         const maxDomDepth = serOpts.maxDomDepth;\n\
         const maxObjDepth = serOpts.maxObjectDepth;\n\
         const includeShadow = serOpts.includeShadowTree;\n\
         const nodes = limited.map(n => __tbBidi.serialize(n, maxObjDepth, maxDomDepth, contextId, 'none', undefined, undefined, includeShadow));\n\
         return JSON.stringify({{nodes}});\n\
         }})()",
        json!(ctx),
        locator,
        start_nodes,
        json!(max_node_count),
        ser_opts,
        json!(container_frame.map(FrameId::get))
    )
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-locateNodes — WPT test_params_start_nodes_dom_node_not_element expects invalid argument for a start node that is not an element, document or fragment, which the spec text omits.
pub(crate) async fn locate_nodes(
    state: &Arc<BidiState>,
    params: LocateNodesParameters,
) -> BidiResult<LocateNodesResult> {
    let ctx = params.context.0.as_str();
    let SerializationDefaults {
        max_object_depth: max_obj_depth,
        max_dom_depth,
        include_shadow_tree: include_shadow,
    } = serialization_options(params.serialization_options.as_ref());
    let max_node_count = params
        .max_node_count
        .map(bidi_protocol::browsing_context::LocateNodesParametersMaxNodeCount::get);
    let (tab, frame) = resolve_context(state, ctx).await?;
    let container_frame = match &params.locator {
        Locator::ContextLocator(locator) if params.start_nodes.is_none() => {
            let child_id = locator.value.context.0.as_str();
            let (child_tab, child_frame) = resolve_context(state, child_id).await?;
            let is_child = child_tab.id() == tab.id()
                && tab
                    .frames()
                    .await
                    .map_err(|err| BidiError::unknown_error(err.to_string()))?
                    .iter()
                    .any(|known| known.id == child_frame && known.parent == Some(frame));
            if !is_child {
                return Err(BidiError::invalid_argument(format!(
                    "{child_id} is not a child of {ctx}"
                )));
            }
            Some(child_frame)
        }
        _ => None,
    };
    let ser_opts = json!({
        "maxObjectDepth": max_obj_depth,
        "maxDomDepth": max_dom_depth,
        "includeShadowTree": include_shadow,
    });
    let locator = bidi_protocol::ToValue::to_value(&params.locator);
    let start_nodes = bidi_protocol::ToValue::to_value(&params.start_nodes);
    let script = build_locate_nodes_script(
        ctx,
        &locator,
        &start_nodes,
        max_node_count,
        &ser_opts,
        container_frame,
    );
    match tab
        .execute_script(browser::ExecuteScriptOptions {
            target: browser::ExecutionTarget::Frame(frame),
            source: browser::ScriptSource::BrowserStrict(&script),
            timeout: Some(Duration::from_secs(30)),
        })
        .await
    {
        Ok(RemoteValue::String(raw)) => {
            let parsed: Value =
                serde_json::from_str(&raw).map_err(|e| BidiError::unknown_error(e.to_string()))?;
            if let Some(code) = parsed.get("error").and_then(Value::as_str) {
                let msg = parsed
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("locator failed");
                let code = match code {
                    "invalid selector" => ErrorCode::InvalidSelector,
                    "no such node" => ErrorCode::NoSuchNode,
                    "unknown error" => ErrorCode::UnknownError,
                    _ => ErrorCode::InvalidArgument,
                };
                return Err(BidiError::new(code, msg));
            }
            let nodes_value = parsed.get("nodes").cloned().unwrap_or(Value::Null);
            let nodes: Vec<NodeRemoteValue> = bidi_protocol::FromValue::from_value(&nodes_value)
                .map_err(|err| BidiError::unknown_error(err.to_string()))?;
            Ok(LocateNodesResult { nodes })
        }
        Ok(_) => Ok(LocateNodesResult { nodes: Vec::new() }),
        Err(err) => Err(BidiError::unknown_error(err.to_string())),
    }
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-handleUserPrompt
pub(crate) async fn handle_user_prompt(
    state: &Arc<BidiState>,
    params: HandleUserPromptParameters,
) -> BidiResult<EmptyResult> {
    let ctx = params.context.0.as_str();
    let accept = params.accept.unwrap_or(true);
    let (tab, _frame) = resolve_context(state, ctx).await?;
    if !state
        .browser
        .prompt_broker()
        .handle_prompt(tab.id(), accept, params.user_text)
    {
        return Err(BidiError::no_such_alert("no user prompt is open"));
    }
    Ok(EmptyResult::default())
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-setBypassCSP
pub(crate) async fn set_bypass_csp(
    state: &Arc<BidiState>,
    params: SetBypassCspParameters,
) -> BidiResult<EmptyResult> {
    // https://w3c.github.io/webdriver-bidi/#webdriver-configuration-unset
    let bypass = match params.bypass {
        Nullable::Null => None,
        Nullable::Value(SetBypassCspParametersBypass::True) => Some(true),
    };
    // https://w3c.github.io/webdriver-bidi/#store-webdriver-configuration
    let targets = resolve_configuration_targets(
        state,
        params.contexts.as_ref(),
        params.user_contexts.as_ref(),
    )
    .await?;
    store_configuration(
        state,
        targets,
        Configuration::Emulation(EmulationUpdate::BypassCsp(bypass)),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(id: u64, parent: Option<u64>, url: &str) -> FrameInfo {
        FrameInfo {
            id: FrameId::new(id),
            parent: parent.map(FrameId::new),
            url: url.to_owned(),
            document_id: String::new(),
            name: None,
            content_scripts: Vec::new(),
        }
    }

    // https://w3c.github.io/webdriver-bidi/#get-the-navigable-info
    #[test]
    fn navigable_info_reports_original_opener_and_full_tree() {
        let tab = TabId::new(7);
        let window = WindowId::parse("5").expect("a window id");
        let opener = Some((TabId::new(3), FrameId::MAIN));
        let frames = [
            frame(0, None, "https://a.test/"),
            frame(2, Some(0), "https://b.test/"),
            frame(4, Some(2), "https://c.test/"),
        ];
        let user_context = UserContextId::default_context();
        let info = navigable_info(
            (tab, window),
            &user_context,
            opener,
            &frames[0],
            &frames,
            None,
            0,
        );
        assert_eq!(info.context.0, "t7");
        assert_eq!(
            info.original_opener,
            Nullable::Value(bidi_protocol::browsing_context::BrowsingContext(
                "t3".to_owned()
            ))
        );
        assert_eq!(info.parent, Some(Nullable::Null));
        assert_eq!(info.client_window.0, "5");
        let Nullable::Value(children) = &info.children else {
            panic!("the root reports its children");
        };
        let child = &children[0];
        assert_eq!(child.context.0, "t7:f2");
        assert_eq!(child.client_window.0, "5");
        assert!(child.parent.is_none());
        assert_eq!(child.original_opener, Nullable::Null);
        let Nullable::Value(grandchildren) = &child.children else {
            panic!("the child reports its children");
        };
        assert_eq!(grandchildren[0].url, "https://c.test/");

        let shallow = navigable_info(
            (tab, window),
            &user_context,
            opener,
            &frames[1],
            &frames,
            Some(0),
            0,
        );
        assert!(matches!(shallow.children, Nullable::Null));
        assert_eq!(
            shallow.parent,
            Some(Nullable::Value(
                bidi_protocol::browsing_context::BrowsingContext("t7".to_owned())
            ))
        );
        assert_eq!(shallow.original_opener, Nullable::Null);
    }

    #[test]
    fn an_aborted_navigation_ends_with_the_aborted_url() {
        let end = navigation_end(NavigationEnd::Aborted {
            url: "https://example.test/a".to_owned(),
        })
        .expect("an aborted navigation resumes the command");
        assert_eq!(end, "https://example.test/a");
    }

    #[test]
    fn a_failed_navigation_errors() {
        assert!(navigation_end(NavigationEnd::Failed).is_err());
    }
}
