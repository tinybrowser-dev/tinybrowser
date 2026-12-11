// https://w3c.github.io/webdriver-bidi/#module-browsingContext

use std::sync::Arc;
use std::time::Duration;

use browser::{
    EmulationUpdate, FrameId, FrameInfo, GotoOutcome, RemoteValue, ScreenshotClip,
    ScreenshotFormat, ScreenshotRequest, TabError, TabEvent, TabHandle, TabId, UserContextId,
};
use serde_json::{Map, Value, json};

use crate::bidi::emulation::{Configuration, resolve_configuration_targets, store_configuration};
use crate::bidi::protocol::{
    BidiError, BidiResult, optional_bool, optional_str, require_object, require_str, runtime_js,
};
use crate::bidi::{BidiState, NavigationEnd};
use crate::navigation::{self, ReadinessError};
use crate::session::{format_context_id, parse_context_id};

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
    if frame_id != FrameId::MAIN {
        let frames = tab
            .frames()
            .await
            .map_err(|err| BidiError::unknown_error(err.to_string()))?;
        if !frames.iter().any(|f| f.id == frame_id) {
            return Err(BidiError::no_such_frame(format!("unknown frame: {raw}")));
        }
    }
    Ok((tab, frame_id))
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-create
pub(crate) async fn create(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let kind = require_str(map, "type")?;
    if !matches!(kind, "tab" | "window") {
        return Err(BidiError::invalid_argument(format!("invalid type: {kind}")));
    }
    let _background = optional_bool(map, "background")?;
    let ref_tab = if let Some(ref_ctx) = optional_str(map, "referenceContext")? {
        let (tab, frame) = resolve_context(state, ref_ctx).await?;
        if frame != FrameId::MAIN {
            return Err(BidiError::invalid_argument(
                "referenceContext must be a top-level browsing context",
            ));
        }
        Some(tab)
    } else {
        None
    };
    let user_context = match optional_str(map, "userContext")? {
        Some(raw) => {
            let Some(uc) = UserContextId::parse(raw) else {
                return Err(BidiError::no_such_user_context(format!(
                    "unknown user context: {raw}"
                )));
            };
            let known = state.browser.user_contexts().unwrap_or_default();
            if !known.contains(&uc) {
                return Err(BidiError::no_such_user_context(format!(
                    "unknown user context: {raw}"
                )));
            }
            uc
        }
        None => ref_tab.map_or_else(UserContextId::default_context, |tab| {
            tab.user_context().clone()
        }),
    };
    let tab = state
        .browser
        .create_tab(&user_context)
        .await
        .map_err(|err| BidiError::unknown_error(err.to_string()))?;
    let _ = tab.load_html("<!doctype html><title></title>").await;
    state.attach_tab(tab.id(), crate::bidi::TabAttach::Created);
    Ok(json!({
        "context": format_context_id(tab.id(), FrameId::MAIN),
        "userContext": user_context.as_str(),
    }))
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-close
pub(crate) async fn close(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let ctx = require_str(map, "context")?;
    let prompt_unload = optional_bool(map, "promptUnload")?.unwrap_or(false);
    let (tab, frame) = resolve_context(state, ctx).await?;
    if frame != FrameId::MAIN {
        return Err(BidiError::invalid_argument(
            "cannot close a non-top-level browsing context",
        ));
    }
    // https://html.spec.whatwg.org/multipage/document-sequences.html#close-a-top-level-traversable
    if prompt_unload && !tab.prompt_to_unload(FrameId::MAIN).await.unwrap_or(true) {
        return Ok(json!({}));
    }
    state
        .browser
        .close_tab(tab.id())
        .await
        .map_err(|_| BidiError::no_such_frame(format!("unknown context: {ctx}")))?;
    Ok(json!({}))
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-getTree
pub(crate) async fn get_tree(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let max_depth = match map.get("maxDepth") {
        None => None,
        Some(v) => {
            let Some(n) = v.as_u64().filter(|&n| n <= crate::session::MAX_SAFE_INT) else {
                return Err(BidiError::invalid_argument(
                    "maxDepth must be an integer between 0 and 2^53 - 1",
                ));
            };
            Some(usize::try_from(n).unwrap_or(usize::MAX))
        }
    };
    let root = optional_str(map, "root")?;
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
    Ok(json!({ "contexts": contexts }))
}

async fn build_tree_info(
    state: &Arc<BidiState>,
    tab: &TabHandle,
    root: FrameId,
    max_depth: Option<usize>,
    depth: usize,
) -> Result<Value, BidiError> {
    let frames = tab
        .frames()
        .await
        .map_err(|err| BidiError::unknown_error(err.to_string()))?;
    let tab_id = tab.id();
    let opener = state.browser.original_opener(tab_id);
    let uc = tab.user_context().as_str();
    let Some(node) = frames.iter().find(|f| f.id == root) else {
        return Err(BidiError::no_such_frame("frame not found"));
    };
    Ok(navigable_info(
        tab_id, uc, opener, node, &frames, max_depth, depth,
    ))
}

// https://w3c.github.io/webdriver-bidi/#get-the-navigable-info — depth 0 is the root, which carries its parent id; max_depth None is no limit.
pub(crate) fn navigable_info(
    tab_id: TabId,
    user_context: &str,
    original_opener: Option<(TabId, FrameId)>,
    frame: &FrameInfo,
    all: &[FrameInfo],
    max_depth: Option<usize>,
    depth: usize,
) -> Value {
    let children = if max_depth.is_some_and(|max| depth >= max) {
        Value::Null
    } else {
        let kids: Vec<Value> = all
            .iter()
            .filter(|f| f.parent == Some(frame.id))
            .map(|child| {
                navigable_info(tab_id, user_context, None, child, all, max_depth, depth + 1)
            })
            .collect();
        Value::Array(kids)
    };
    let mut obj = Map::new();
    obj.insert("context".into(), json!(format_context_id(tab_id, frame.id)));
    obj.insert("url".into(), json!(frame.url));
    obj.insert("children".into(), children);
    if depth == 0 {
        obj.insert(
            "parent".into(),
            match frame.parent {
                Some(p) => json!(format_context_id(tab_id, p)),
                None => Value::Null,
            },
        );
    }
    obj.insert("userContext".into(), json!(user_context));
    // https://w3c.github.io/webdriver-bidi/#original-opener
    obj.insert(
        "originalOpener".into(),
        match original_opener {
            Some((tab, opener_frame)) if frame.id == FrameId::MAIN => {
                json!(format_context_id(tab, opener_frame))
            }
            _ => Value::Null,
        },
    );
    obj.insert(
        "clientWindow".into(),
        json!(format_context_id(tab_id, FrameId::MAIN)),
    );
    Value::Object(obj)
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-navigate
pub(crate) async fn navigate(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let ctx = require_str(map, "context")?;
    let url_spec = require_str(map, "url")?;
    let wait = optional_str(map, "wait")?.unwrap_or("none");
    if !matches!(wait, "none" | "interactive" | "complete") {
        return Err(BidiError::invalid_argument(format!(
            "invalid wait readiness: {wait}"
        )));
    }
    let (tab, frame) = resolve_context(state, ctx).await?;
    let base_str = tab
        .document_url(frame)
        .await
        .unwrap_or_else(|_| "about:blank".to_owned());
    let resolved = url::Url::parse(url_spec)
        .or_else(|_| url::Url::parse(&base_str).and_then(|base| base.join(url_spec)))
        .map_err(|_| BidiError::invalid_argument(format!("invalid url: {url_spec}")))?;
    let (nav_id, ended) =
        state
            .navigations
            .lock()
            .await
            .request(tab.id(), frame, resolved.as_str());
    let events = tab.subscribe().ok();

    let begun = async {
        if frame == FrameId::MAIN {
            tab.goto(resolved.as_str())
                .await
                .map(|outcome| outcome == GotoOutcome::Fragment)
                .map_err(|err| match err {
                    TabError::InvalidUrl { spec } => (BidiError::unknown_error(spec), false),
                    TabError::NavigationCanceled => {
                        (BidiError::unknown_error(err.to_string()), true)
                    }
                    other => (BidiError::unknown_error(other.to_string()), false),
                })
        } else {
            // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
            if !tab.prompt_to_unload(frame).await.unwrap_or(true) {
                return Err((
                    BidiError::unknown_error(TabError::NavigationCanceled.to_string()),
                    false,
                ));
            }
            let script = format!("window.location.href = {}", json!(resolved.as_str()));
            tab.execute_script(browser::ExecuteScriptOptions {
                frame,
                source: browser::ScriptSource::BrowserStrict(&script),
                timeout: Some(Duration::from_secs(30)),
            })
            .await
            .map(|_| false)
            .map_err(|err| (BidiError::unknown_error(err.to_string()), false))
        }
    }
    .await;
    let fragment = match begun {
        Ok(fragment) => fragment,
        Err((err, canceled)) => {
            if canceled {
                // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationFailed
                let _ = rt::timeout(Duration::from_secs(5), ended).await;
            }
            state.navigations.lock().await.forget_request(&nav_id);
            return Err(err);
        }
    };

    let final_url = if fragment {
        let url = if wait == "none" {
            Ok(resolved.to_string())
        } else {
            // https://w3c.github.io/webdriver-bidi/#event-browsingContext-fragmentNavigated
            match events {
                Some(mut events) => {
                    navigation::wait_fragment(frame, &mut events, Duration::from_secs(30))
                        .await
                        .map_err(readiness_error)
                }
                None => Err(BidiError::unknown_error(
                    "the navigation events are unavailable",
                )),
            }
        };
        state.navigations.lock().await.finish_command(&nav_id);
        url?
    } else {
        let aborted = wait_unless_aborted(&tab, frame, wait, events, ended).await;
        state.navigations.lock().await.finish_command(&nav_id);
        match aborted? {
            Some(url) => url,
            None if wait == "none" => resolved.to_string(),
            None => tab
                .document_url(frame)
                .await
                .unwrap_or_else(|_| resolved.to_string()),
        }
    };
    Ok(json!({
        "navigation": nav_id,
        "url": final_url,
    }))
}

fn readiness_error(error: ReadinessError) -> BidiError {
    match error {
        ReadinessError::TimedOut => BidiError::unknown_error("navigation timed out"),
        ReadinessError::Failed => BidiError::unknown_error("navigation failed"),
    }
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-navigate
async fn wait_unless_aborted(
    tab: &TabHandle,
    frame: FrameId,
    wait: &str,
    events: Option<tokio::sync::mpsc::Receiver<TabEvent>>,
    mut ended: tokio::sync::oneshot::Receiver<NavigationEnd>,
) -> Result<Option<String>, BidiError> {
    if wait == "none" {
        return Ok(None);
    }
    if let Ok(end) = ended.try_recv() {
        return navigation_end(end);
    }
    tokio::select! {
        biased;
        Ok(end) = &mut ended => navigation_end(end),
        result = wait_readiness(tab, frame, wait, events) => result.map(|()| None),
    }
}

fn navigation_end(end: NavigationEnd) -> Result<Option<String>, BidiError> {
    match end {
        NavigationEnd::Aborted { url } => Ok(Some(url)),
        NavigationEnd::Failed => Err(BidiError::unknown_error("navigation failed")),
    }
}

async fn wait_readiness(
    tab: &TabHandle,
    frame: FrameId,
    wait: &str,
    mut events: Option<tokio::sync::mpsc::Receiver<TabEvent>>,
) -> Result<(), BidiError> {
    match wait {
        "interactive" => {
            if let Some(rx) = events.as_mut() {
                navigation::wait_interactive(frame, rx, Duration::from_secs(30))
                    .await
                    .map_err(readiness_error)?;
            }
            Ok(())
        }
        "complete" => {
            if frame == FrameId::MAIN {
                let loaded = navigation::wait_complete(tab, Duration::from_secs(30))
                    .await
                    .map_err(|err| BidiError::unknown_error(err.to_string()))?;
                if loaded.timed_out {
                    return Err(BidiError::unknown_error("navigation timed out"));
                }
                if loaded.navigation_failed.unwrap_or(false) {
                    return Err(BidiError::unknown_error("navigation failed"));
                }
            } else if let Some(rx) = events.as_mut() {
                navigation::wait_frame_load(frame, rx, Duration::from_secs(30))
                    .await
                    .map_err(readiness_error)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-reload
pub(crate) async fn reload(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let ctx = require_str(map, "context")?;
    let _ignore_cache = optional_bool(map, "ignoreCache")?;
    let wait = optional_str(map, "wait")?.unwrap_or("none");
    if !matches!(wait, "none" | "interactive" | "complete") {
        return Err(BidiError::invalid_argument(format!(
            "invalid wait readiness: {wait}"
        )));
    }
    let (tab, frame) = resolve_context(state, ctx).await?;
    let url = tab
        .document_url(frame)
        .await
        .map_err(|err| BidiError::unknown_error(err.to_string()))?;
    let (nav_id, ended) = state
        .navigations
        .lock()
        .await
        .request(tab.id(), frame, &url);
    let events = tab.subscribe().ok();
    let begun = async {
        if frame == FrameId::MAIN {
            tab.reload()
                .await
                .map_err(|err| BidiError::unknown_error(err.to_string()))
        } else {
            // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
            if !tab.prompt_to_unload(frame).await.unwrap_or(true) {
                return Err(BidiError::unknown_error(
                    TabError::NavigationCanceled.to_string(),
                ));
            }
            tab.execute_script(browser::ExecuteScriptOptions {
                frame,
                source: browser::ScriptSource::BrowserStrict("window.location.reload()"),
                timeout: Some(Duration::from_secs(30)),
            })
            .await
            .map(|_| ())
            .map_err(|err| BidiError::unknown_error(err.to_string()))
        }
    }
    .await;
    if let Err(err) = begun {
        state.navigations.lock().await.forget_request(&nav_id);
        return Err(err);
    }
    let aborted = wait_unless_aborted(&tab, frame, wait, events, ended).await;
    state.navigations.lock().await.finish_command(&nav_id);
    let final_url = match aborted? {
        Some(url) => url,
        None => tab
            .document_url(frame)
            .await
            .map_err(|err| BidiError::unknown_error(err.to_string()))?,
    };
    Ok(json!({
        "navigation": nav_id,
        "url": final_url,
    }))
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-traverseHistory
pub(crate) async fn traverse_history(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let ctx = require_str(map, "context")?;
    let Some(delta) = map.get("delta").and_then(Value::as_i64) else {
        return Err(BidiError::invalid_argument("delta must be an integer"));
    };
    let delta =
        i32::try_from(delta).map_err(|_| BidiError::invalid_argument("delta out of i32 range"))?;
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
            "no such history entry",
            "history delta out of bounds",
        ));
    }
    if delta != 0 {
        tab.traverse_history(delta)
            .await
            .map_err(|err| BidiError::unknown_error(err.to_string()))?;
    }
    Ok(json!({}))
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-activate
pub(crate) async fn activate(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let ctx = require_str(map, "context")?;
    let (_tab, frame) = resolve_context(state, ctx).await?;
    if frame != FrameId::MAIN {
        return Err(BidiError::invalid_argument(
            "activate requires a top-level browsing context",
        ));
    }
    Ok(json!({}))
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-setViewport
fn parse_viewport_param(map: &Map<String, Value>) -> Result<Option<(u32, u32)>, BidiError> {
    match map.get("viewport") {
        None => Ok(None),
        Some(Value::Null) => Ok(Some((
            browser::DEFAULT_VIEWPORT.width,
            browser::DEFAULT_VIEWPORT.height,
        ))),
        Some(Value::Object(vp)) => {
            let Some(w) = vp.get("width").and_then(Value::as_u64) else {
                return Err(BidiError::invalid_argument(
                    "viewport.width must be a non-negative integer",
                ));
            };
            let Some(h) = vp.get("height").and_then(Value::as_u64) else {
                return Err(BidiError::invalid_argument(
                    "viewport.height must be a non-negative integer",
                ));
            };
            let w = u32::try_from(w)
                .ok()
                .filter(|v| *v > 0)
                .ok_or_else(|| BidiError::invalid_argument("viewport.width out of range"))?;
            let h = u32::try_from(h)
                .ok()
                .filter(|v| *v > 0)
                .ok_or_else(|| BidiError::invalid_argument("viewport.height out of range"))?;
            Ok(Some((w, h)))
        }
        Some(_) => Err(BidiError::invalid_argument(
            "viewport must be an object or null",
        )),
    }
}

pub(crate) async fn set_viewport(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let ctx = optional_str(map, "context")?;
    let user_contexts = map.get("userContexts");
    if ctx.is_some() && user_contexts.is_some() {
        return Err(BidiError::invalid_argument(
            "cannot specify both context and userContexts",
        ));
    }
    let device_scale_factor = match map.get("devicePixelRatio") {
        None => None,
        Some(Value::Null) => Some(browser::DeviceScaleFactor::DEFAULT),
        Some(value) => Some(
            value
                .as_f64()
                .and_then(browser::DeviceScaleFactor::new)
                .ok_or_else(|| {
                    BidiError::invalid_argument(
                        "devicePixelRatio must be a positive number or null",
                    )
                })?,
        ),
    };
    let viewport = parse_viewport_param(map)?;
    if let Some(ctx) = ctx {
        let (tab, frame) = resolve_context(state, ctx).await?;
        if frame != FrameId::MAIN {
            return Err(BidiError::invalid_argument(
                "setViewport requires a top-level context",
            ));
        }
        apply_viewport(&tab, viewport, device_scale_factor).await?;
    } else if let Some(ucs) = user_contexts {
        let Some(arr) = ucs.as_array() else {
            return Err(BidiError::invalid_argument("userContexts must be an array"));
        };
        if arr.is_empty() {
            return Err(BidiError::invalid_argument(
                "userContexts must not be empty",
            ));
        }
        let known = state.browser.user_contexts().unwrap_or_default();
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
                return Err(BidiError::no_such_user_context(raw));
            }
            if (viewport.is_some() || device_scale_factor.is_some())
                && let Ok(tabs) = state.browser.tabs(&uc)
            {
                for id in tabs {
                    if let Ok(tab) = state.browser.tab(id) {
                        let _ = apply_viewport(&tab, viewport, device_scale_factor).await;
                    }
                }
            }
        }
    } else {
        return Err(BidiError::invalid_argument(
            "either context or userContexts is required",
        ));
    }
    Ok(json!({}))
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

fn parse_screenshot_format(map: &Map<String, Value>) -> Result<ScreenshotFormat, BidiError> {
    match map.get("format") {
        None => Ok(ScreenshotFormat::Png),
        Some(Value::Object(fmt)) => {
            let mime = require_str(fmt, "type")?;
            match mime {
                "image/png" => Ok(ScreenshotFormat::Png),
                "image/jpeg" => {
                    let quality = match fmt.get("quality") {
                        None => 80,
                        Some(v) => {
                            let Some(q) = v.as_f64() else {
                                return Err(BidiError::invalid_argument(
                                    "quality must be a number",
                                ));
                            };
                            if !(0.0..=1.0).contains(&q) {
                                return Err(BidiError::invalid_argument(
                                    "quality must be in [0, 1]",
                                ));
                            }
                            #[expect(
                                clippy::cast_possible_truncation,
                                clippy::cast_sign_loss,
                                reason = "quality is validated within [0.0, 1.0]"
                            )]
                            {
                                (q * 100.0).round() as u8
                            }
                        }
                    };
                    Ok(ScreenshotFormat::Jpeg { quality })
                }
                other => Err(BidiError::invalid_argument(format!(
                    "unsupported image format: {other}"
                ))),
            }
        }
        Some(_) => Err(BidiError::invalid_argument("format must be an object")),
    }
}

async fn resolve_screenshot_clip(
    map: &Map<String, Value>,
    tab: &TabHandle,
    frame: FrameId,
) -> Result<Option<ScreenshotClip>, BidiError> {
    let Some(clip_val) = map.get("clip") else {
        return Ok(None);
    };
    let clip_obj = require_object(clip_val, "clip")?;
    let clip_type = require_str(clip_obj, "type")?;
    match clip_type {
        "box" => {
            let x = clip_obj
                .get("x")
                .and_then(Value::as_f64)
                .ok_or_else(|| BidiError::invalid_argument("clip.x must be a number"))?;
            let y = clip_obj
                .get("y")
                .and_then(Value::as_f64)
                .ok_or_else(|| BidiError::invalid_argument("clip.y must be a number"))?;
            let width = clip_obj
                .get("width")
                .and_then(Value::as_f64)
                .ok_or_else(|| BidiError::invalid_argument("clip.width must be a number"))?;
            let height = clip_obj
                .get("height")
                .and_then(Value::as_f64)
                .ok_or_else(|| BidiError::invalid_argument("clip.height must be a number"))?;
            if width <= 0.0 || height <= 0.0 {
                return Err(BidiError::unable_to_capture_screen(
                    "clip rectangle has non-positive size",
                ));
            }
            #[expect(
                clippy::cast_possible_truncation,
                reason = "CSS pixel clip coordinates fit in f32"
            )]
            Ok(Some(ScreenshotClip {
                x: x.max(0.0) as f32,
                y: y.max(0.0) as f32,
                width: width as f32,
                height: height as f32,
            }))
        }
        "element" => resolve_element_clip(clip_obj, tab, frame).await.map(Some),
        other => Err(BidiError::invalid_argument(format!(
            "invalid clip type: {other}"
        ))),
    }
}

async fn resolve_element_clip(
    clip_obj: &Map<String, Value>,
    tab: &TabHandle,
    frame: FrameId,
) -> Result<ScreenshotClip, BidiError> {
    let el = clip_obj
        .get("element")
        .ok_or_else(|| BidiError::invalid_argument("clip.element is required"))?;
    let shared_id = el
        .get("sharedId")
        .and_then(Value::as_str)
        .ok_or_else(|| BidiError::invalid_argument("sharedId is required"))?;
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
            frame,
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
pub(crate) async fn capture_screenshot(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let ctx = require_str(map, "context")?;
    let (tab, frame) = resolve_context(state, ctx).await?;
    let origin = optional_str(map, "origin")?.unwrap_or("viewport");
    if !matches!(origin, "viewport" | "document") {
        return Err(BidiError::invalid_argument(format!(
            "invalid origin: {origin}"
        )));
    }
    let format = parse_screenshot_format(map)?;
    let clip = resolve_screenshot_clip(map, &tab, frame).await?;
    if let Some(img_size) = map.get("imageSize") {
        let size_obj = require_object(img_size, "imageSize")?;
        for field in ["maxWidth", "maxHeight"] {
            if let Some(v) = size_obj.get(field) {
                let Some(n) = v.as_u64() else {
                    return Err(BidiError::invalid_argument(format!(
                        "imageSize.{field} must be a positive integer"
                    )));
                };
                if n == 0 || n > crate::session::MAX_SAFE_INT {
                    return Err(BidiError::invalid_argument(format!(
                        "imageSize.{field} out of range"
                    )));
                }
            }
        }
    }
    let viewport = tab.viewport().await.unwrap_or(browser::DEFAULT_VIEWPORT);
    let (vw, vh) = (viewport.width, viewport.height);
    let (vw, vh) = if origin == "document" {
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
                viewport_width: vw,
                viewport_height: vh,
                clip,
                format,
                omit_background: false,
            },
        )
        .await
        .map_err(|err| BidiError::unable_to_capture_screen(err.to_string()))?;
    Ok(json!({ "data": crate::session::encode_base64(&bytes) }))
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

// https://w3c.github.io/webdriver-bidi/#type-browsingContext-Locator
enum LocatorKind {
    Css,
    Xpath,
    InnerText,
    Accessibility,
    Context(String),
}

fn validate_locator(locator_obj: &Map<String, Value>) -> Result<LocatorKind, BidiError> {
    let loc_type = require_str(locator_obj, "type")?;
    let loc_value = locator_obj
        .get("value")
        .ok_or_else(|| BidiError::invalid_argument("locator value is required"))?;
    match loc_type {
        "css" => {
            if !loc_value.is_string() {
                return Err(BidiError::invalid_argument(
                    "css locator value must be a string",
                ));
            }
            Ok(LocatorKind::Css)
        }
        "xpath" => {
            if !loc_value.is_string() {
                return Err(BidiError::invalid_argument(
                    "xpath locator value must be a string",
                ));
            }
            Ok(LocatorKind::Xpath)
        }
        "innerText" => {
            if !loc_value.is_string() {
                return Err(BidiError::invalid_argument(
                    "innerText locator value must be a string",
                ));
            }
            let _ignore_case = optional_bool(locator_obj, "ignoreCase")?;
            if let Some(match_type) = optional_str(locator_obj, "matchType")?
                && !matches!(match_type, "full" | "partial")
            {
                return Err(BidiError::invalid_argument(format!(
                    "invalid matchType: {match_type}"
                )));
            }
            if let Some(depth) = locator_obj.get("maxDepth")
                && depth
                    .as_u64()
                    .is_none_or(|n| n > crate::session::MAX_SAFE_INT)
            {
                return Err(BidiError::invalid_argument(
                    "maxDepth must be a non-negative integer",
                ));
            }
            Ok(LocatorKind::InnerText)
        }
        "accessibility" => {
            let value_obj = require_object(loc_value, "accessibility locator value")?;
            let _name = optional_str(value_obj, "name")?;
            let _role = optional_str(value_obj, "role")?;
            Ok(LocatorKind::Accessibility)
        }
        "context" => {
            let value_obj = require_object(loc_value, "context locator value")?;
            let child_id = require_str(value_obj, "context")?;
            Ok(LocatorKind::Context(child_id.to_owned()))
        }
        other => Err(BidiError::invalid_argument(format!(
            "unsupported locator type: {other}"
        ))),
    }
}

struct LocateNodesParams {
    locator: Value,
    locator_kind: LocatorKind,
    max_node_count: Option<u64>,
    start_nodes: Value,
    max_obj_depth: Value,
    max_dom_depth: Value,
    include_shadow: &'static str,
}

fn parse_locate_nodes_params(map: &Map<String, Value>) -> Result<LocateNodesParams, BidiError> {
    let locator = map
        .get("locator")
        .ok_or_else(|| BidiError::invalid_argument("locator is required"))?;
    let locator_obj = require_object(locator, "locator")?;
    let locator_kind = validate_locator(locator_obj)?;
    let max_node_count = match map.get("maxNodeCount") {
        None => None,
        Some(v) => {
            let Some(n) = v.as_u64() else {
                return Err(BidiError::invalid_argument(
                    "maxNodeCount must be a positive integer",
                ));
            };
            if n == 0 || n > crate::session::MAX_SAFE_INT {
                return Err(BidiError::invalid_argument(
                    "maxNodeCount must be between 1 and 2^53 - 1",
                ));
            }
            Some(n)
        }
    };
    let start_nodes = match map.get("startNodes") {
        None => Value::Null,
        Some(Value::Array(arr)) if !arr.is_empty() => {
            for item in arr {
                require_object(item, "startNode")?;
            }
            Value::Array(arr.clone())
        }
        Some(_) => {
            return Err(BidiError::invalid_argument(
                "startNodes must be a non-empty array",
            ));
        }
    };
    let (max_obj_depth, max_dom_depth, include_shadow) =
        crate::bidi::script::validate_serialization_options(map)?;
    Ok(LocateNodesParams {
        locator: locator.clone(),
        locator_kind,
        max_node_count,
        start_nodes,
        max_obj_depth,
        max_dom_depth,
        include_shadow,
    })
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-locateNodes — WPT test_params_start_nodes_dom_node_not_element expects invalid argument for a start node that is not an element, document or fragment, which the spec text omits.
pub(crate) async fn locate_nodes(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let ctx = require_str(map, "context")?;
    let LocateNodesParams {
        locator,
        locator_kind,
        max_node_count,
        start_nodes,
        max_obj_depth,
        max_dom_depth,
        include_shadow,
    } = parse_locate_nodes_params(map)?;
    let (tab, frame) = resolve_context(state, ctx).await?;
    let container_frame = match &locator_kind {
        LocatorKind::Context(child_id) if start_nodes.is_null() => {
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
            frame,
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
                let static_code = match code {
                    "invalid selector" => "invalid selector",
                    "no such node" => "no such node",
                    "unknown error" => "unknown error",
                    _ => "invalid argument",
                };
                return Err(BidiError::new(static_code, msg));
            }
            Ok(parsed)
        }
        Ok(_) => Ok(json!({ "nodes": [] })),
        Err(err) => Err(BidiError::unknown_error(err.to_string())),
    }
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-handleUserPrompt
pub(crate) async fn handle_user_prompt(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    let ctx = require_str(map, "context")?;
    let accept = optional_bool(map, "accept")?.unwrap_or(true);
    let user_text = optional_str(map, "userText")?.map(str::to_owned);
    let (tab, _frame) = resolve_context(state, ctx).await?;
    if !state
        .browser
        .prompt_broker()
        .handle_prompt(tab.id(), accept, user_text)
    {
        return Err(BidiError::no_such_alert("no user prompt is open"));
    }
    Ok(json!({}))
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-setBypassCSP
pub(crate) async fn set_bypass_csp(state: &Arc<BidiState>, params: &Value) -> BidiResult {
    let map = require_object(params, "params")?;
    // https://w3c.github.io/webdriver-bidi/#webdriver-configuration-unset
    let bypass = match map.get("bypass") {
        Some(Value::Bool(true)) => Some(true),
        Some(Value::Null) => None,
        _ => {
            return Err(BidiError::invalid_argument("bypass must be true or null"));
        }
    };
    // https://w3c.github.io/webdriver-bidi/#store-webdriver-configuration
    let targets = resolve_configuration_targets(state, map).await?;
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
            name: None,
        }
    }

    // https://w3c.github.io/webdriver-bidi/#get-the-navigable-info
    #[test]
    fn navigable_info_reports_original_opener_and_full_tree() {
        let tab = TabId::new(7);
        let opener = Some((TabId::new(3), FrameId::MAIN));
        let frames = [
            frame(0, None, "https://a.test/"),
            frame(2, Some(0), "https://b.test/"),
            frame(4, Some(2), "https://c.test/"),
        ];
        let info = navigable_info(tab, "default", opener, &frames[0], &frames, None, 0);
        assert_eq!(info["context"], "t7");
        assert_eq!(info["originalOpener"], "t3");
        assert_eq!(info["parent"], Value::Null);
        assert_eq!(info["clientWindow"], "t7");
        let child = &info["children"][0];
        assert_eq!(child["context"], "t7:f2");
        assert!(child.get("parent").is_none());
        assert_eq!(child["originalOpener"], Value::Null);
        assert_eq!(child["children"][0]["url"], "https://c.test/");

        let shallow = navigable_info(tab, "default", opener, &frames[1], &frames, Some(0), 0);
        assert_eq!(shallow["children"], Value::Null);
        assert_eq!(shallow["parent"], "t7");
        assert_eq!(shallow["originalOpener"], Value::Null);
    }

    #[test]
    fn an_aborted_navigation_ends_with_the_aborted_url() {
        let end = navigation_end(NavigationEnd::Aborted {
            url: "https://example.test/a".to_owned(),
        })
        .expect("an aborted navigation resumes the command");
        assert_eq!(end.as_deref(), Some("https://example.test/a"));
    }

    #[test]
    fn a_failed_navigation_errors() {
        assert!(navigation_end(NavigationEnd::Failed).is_err());
    }
}
