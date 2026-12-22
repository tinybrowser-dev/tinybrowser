use browser::TabHandle;
use cdp_protocol::input as cdp;
use serde_json::{Value, json};

use crate::core::dispatch::{DispatchError, DispatchResult, Target, reply};

pub(super) async fn execute(
    command: cdp::Command,
    target: &Target,
) -> Result<DispatchResult, DispatchError> {
    let tab = target.page()?;
    match command {
        cdp::Command::DispatchMouseEvent(params) => {
            mouse_event(tab, &params).await?;
            reply::<cdp::DispatchMouseEventParams>(cdp::DispatchMouseEventResult {})
        }
        cdp::Command::DispatchKeyEvent(params) => {
            key_event(tab, &params).await?;
            reply::<cdp::DispatchKeyEventParams>(cdp::DispatchKeyEventResult {})
        }
        cdp::Command::InsertText(params) => {
            insert_text(tab, &params).await?;
            reply::<cdp::InsertTextParams>(cdp::InsertTextResult {})
        }
        cdp::Command::DispatchTouchEvent(params) => {
            touch_event(tab, &params).await?;
            reply::<cdp::DispatchTouchEventParams>(cdp::DispatchTouchEventResult {})
        }
        cdp::Command::EmulateTouchFromMouseEvent(params) => {
            emulate_touch_from_mouse(tab, &params).await?;
            reply::<cdp::EmulateTouchFromMouseEventParams>(cdp::EmulateTouchFromMouseEventResult {})
        }
        // https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-setInterceptDrags — drags are never intercepted, so Input.dragIntercepted never fires
        cdp::Command::SetInterceptDrags(_) => {
            reply::<cdp::SetInterceptDragsParams>(cdp::SetInterceptDragsResult {})
        }
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-dispatchMouseEvent
async fn mouse_event(
    tab: &TabHandle,
    params: &cdp::DispatchMouseEventParams,
) -> Result<(), DispatchError> {
    let button = match params.button.unwrap_or(cdp::MouseButton::Left) {
        cdp::MouseButton::None | cdp::MouseButton::Left => 0,
        cdp::MouseButton::Middle => 1,
        cdp::MouseButton::Right => 2,
        cdp::MouseButton::Back => 3,
        cdp::MouseButton::Forward => 4,
    };
    let modifiers = params.modifiers.unwrap_or(0);
    let click_count = params.click_count.unwrap_or(1);
    let item = match params.r#type {
        cdp::DispatchMouseEventType::MouseWheel => {
            return run_actions(
                tab,
                &[json!({"type": "wheel", "id": "wheel", "actions": [{
                    "type": "scroll", "x": params.x, "y": params.y,
                    "deltaX": params.delta_x.unwrap_or(0.0),
                    "deltaY": params.delta_y.unwrap_or(0.0),
                    "modifiers": modifiers,
                }]})],
            )
            .await;
        }
        cdp::DispatchMouseEventType::MousePressed => json!({
            "type": "pointerDown",
            "x": params.x,
            "y": params.y,
            "button": button,
            "clickCount": click_count,
            "modifiers": modifiers,
        }),
        cdp::DispatchMouseEventType::MouseReleased => json!({
            "type": "pointerUp",
            "x": params.x,
            "y": params.y,
            "button": button,
            "clickCount": click_count,
            "modifiers": modifiers,
        }),
        cdp::DispatchMouseEventType::MouseMoved => json!({
            "type": "pointerMove",
            "origin": "viewport",
            "x": params.x,
            "y": params.y,
            "modifiers": modifiers,
        }),
    };
    run_actions(
        tab,
        &[json!({
            "type": "pointer", "id": "mouse", "parameters": {"pointerType": "mouse"},
            "actions": [item],
        })],
    )
    .await
}

// https://w3c.github.io/webdriver/#keyboard-actions
fn key_value<'a>(key: &'a str, text: &'a str, kind: cdp::DispatchKeyEventType) -> &'a str {
    if kind == cdp::DispatchKeyEventType::Char {
        return text;
    }
    match key {
        "Backspace" => "\u{E003}",
        "Tab" => "\u{E004}",
        "Enter" => "\u{E006}",
        "Shift" => "\u{E008}",
        "Control" => "\u{E009}",
        "Alt" => "\u{E00A}",
        "Escape" => "\u{E00C}",
        " " => "\u{E00D}",
        "PageUp" => "\u{E00E}",
        "PageDown" => "\u{E00F}",
        "End" => "\u{E010}",
        "Home" => "\u{E011}",
        "ArrowLeft" => "\u{E012}",
        "ArrowUp" => "\u{E013}",
        "ArrowRight" => "\u{E014}",
        "ArrowDown" => "\u{E015}",
        "Delete" => "\u{E017}",
        "Meta" => "\u{E03D}",
        "" => text,
        other => other,
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-dispatchKeyEvent
async fn key_event(
    tab: &TabHandle,
    params: &cdp::DispatchKeyEventParams,
) -> Result<(), DispatchError> {
    let value = key_value(
        params.key.as_deref().unwrap_or(""),
        params.text.as_deref().unwrap_or(""),
        params.r#type,
    );
    if value.is_empty() {
        return Ok(());
    }
    let kind = match params.r#type {
        cdp::DispatchKeyEventType::KeyUp => "keyUp",
        cdp::DispatchKeyEventType::KeyDown
        | cdp::DispatchKeyEventType::RawKeyDown
        | cdp::DispatchKeyEventType::Char => "keyDown",
    };
    run_actions(
        tab,
        &[json!({"type": "key", "id": "keyboard", "actions": [{
            "type": kind,
            "value": value,
            "modifiers": params.modifiers.unwrap_or(0),
        }]})],
    )
    .await
}

// https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-insertText
async fn insert_text(tab: &TabHandle, params: &cdp::InsertTextParams) -> Result<(), DispatchError> {
    if params.text.is_empty() {
        return Ok(());
    }
    run_actions(
        tab,
        &[json!({"type": "key", "id": "keyboard", "actions": [
            {"type": "insertText", "value": params.text},
        ]})],
    )
    .await
}

// https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-dispatchTouchEvent
async fn touch_event(
    tab: &TabHandle,
    params: &cdp::DispatchTouchEventParams,
) -> Result<(), DispatchError> {
    let Some(point) = params.touch_points.first() else {
        return Ok(());
    };
    let mut items =
        vec![json!({"type": "pointerMove", "origin": "viewport", "x": point.x, "y": point.y})];
    match params.r#type {
        cdp::DispatchTouchEventType::TouchStart => {
            items.push(json!({"type": "pointerDown", "button": 0}));
        }
        cdp::DispatchTouchEventType::TouchEnd => {
            items.push(json!({"type": "pointerUp", "button": 0}));
        }
        cdp::DispatchTouchEventType::TouchCancel => items.push(json!({"type": "pointerCancel"})),
        cdp::DispatchTouchEventType::TouchMove => {}
    }
    run_actions(
        tab,
        &[json!({
            "type": "pointer", "id": "touch", "parameters": {"pointerType": "touch"},
            "actions": items,
        })],
    )
    .await
}

// https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-emulateTouchFromMouseEvent
async fn emulate_touch_from_mouse(
    tab: &TabHandle,
    params: &cdp::EmulateTouchFromMouseEventParams,
) -> Result<(), DispatchError> {
    let mut items =
        vec![json!({"type": "pointerMove", "origin": "viewport", "x": params.x, "y": params.y})];
    match params.r#type {
        cdp::EmulateTouchFromMouseEventType::MousePressed => {
            items.push(json!({"type": "pointerDown", "button": 0}));
        }
        cdp::EmulateTouchFromMouseEventType::MouseReleased => {
            items.push(json!({"type": "pointerUp", "button": 0}));
        }
        cdp::EmulateTouchFromMouseEventType::MouseMoved
        | cdp::EmulateTouchFromMouseEventType::MouseWheel => {}
    }
    run_actions(
        tab,
        &[json!({
            "type": "pointer", "id": "touch", "parameters": {"pointerType": "touch"},
            "actions": items,
        })],
    )
    .await
}

// https://w3c.github.io/webdriver/#dfn-dispatch-tick-actions
async fn run_actions(tab: &TabHandle, sources: &[Value]) -> Result<(), DispatchError> {
    let mut entries = Vec::new();
    for source in sources {
        let meta = json!({
            "type": source.get("type").cloned().unwrap_or(Value::Null),
            "id": source.get("id").cloned().unwrap_or(Value::Null),
            "parameters": source.get("parameters").cloned().unwrap_or(Value::Null),
        });
        for item in source
            .get("actions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            entries.push(json!({ "source": &meta, "item": item }));
        }
    }
    let script = format!(
        "(function(){{return host.__tbWebDriverActionTick({}, null);}})()",
        Value::Array(entries)
    );
    tab.execute_script(browser::ExecuteScriptOptions {
        target: browser::ExecutionTarget::MAIN,
        source: browser::ScriptSource::BrowserStrict(&script),
        timeout: None,
    })
    .await
    .map_err(|error| DispatchError::Failed(error.to_string()))?;
    Ok(())
}
