use browser::{FrameId, InputEvent, Modifiers, PointerActionProps, TabHandle};
use cdp_protocol::input as cdp;

use crate::core::dispatch::{DispatchError, Outcome, reply};

pub(super) async fn execute(command: cdp::Command, tab: &TabHandle) -> Outcome {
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
    let pointer = match params.pointer_type {
        None | Some(cdp::DispatchMouseEventPointerType::Mouse) => MOUSE,
        Some(cdp::DispatchMouseEventPointerType::Pen) => PEN,
    };
    let props = PointerActionProps {
        pressure: params.force,
        tangential_pressure: params.tangential_pressure,
        twist: params
            .twist
            .map(|twist| unsigned(twist, "twist").map(f64::from))
            .transpose()?,
        tilt_x: params.tilt_x,
        tilt_y: params.tilt_y,
        modifiers: modifiers(params.modifiers)?,
        ..PointerActionProps::default()
    };
    let click_count = Some(unsigned(params.click_count.unwrap_or(1), "clickCount")?);
    let event = match params.r#type {
        cdp::DispatchMouseEventType::MouseWheel => InputEvent::WheelScroll {
            x: params.x,
            y: params.y,
            delta_x: params.delta_x.unwrap_or(0.0),
            delta_y: params.delta_y.unwrap_or(0.0),
        },
        cdp::DispatchMouseEventType::MousePressed => InputEvent::PointerDown {
            id: pointer.to_owned(),
            pointer_type: Some(pointer.to_owned()),
            button,
            at: Some([params.x, params.y]),
            click_count,
            props,
        },
        cdp::DispatchMouseEventType::MouseReleased => InputEvent::PointerUp {
            id: pointer.to_owned(),
            pointer_type: Some(pointer.to_owned()),
            button,
            at: Some([params.x, params.y]),
            click_count,
            props,
        },
        cdp::DispatchMouseEventType::MouseMoved => InputEvent::PointerMove {
            id: pointer.to_owned(),
            pointer_type: Some(pointer.to_owned()),
            x: params.x,
            y: params.y,
            props,
        },
    };
    dispatch(tab, vec![event]).await
}

fn modifiers(value: Option<i64>) -> Result<Modifiers, DispatchError> {
    let [bits, ..] = unsigned(value.unwrap_or(0), "modifiers")?.to_le_bytes();
    Ok(Modifiers::from_bits_truncate(bits))
}

fn unsigned(value: i64, name: &str) -> Result<u32, DispatchError> {
    u32::try_from(value).map_err(|_| DispatchError::InvalidParams(name.to_owned()))
}

// https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-emulateTouchFromMouseEvent — x and y are integers in CSS pixels.
fn integer_coordinate(value: i64, name: &str) -> Result<f64, DispatchError> {
    i32::try_from(value)
        .map(f64::from)
        .map_err(|_| DispatchError::InvalidParams(name.to_owned()))
}

const MOUSE: &str = "mouse";
const PEN: &str = "pen";
const TOUCH: &str = "touch";
const KEYBOARD: &str = "keyboard";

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
    let modifiers = modifiers(params.modifiers)?;
    let event = match params.r#type {
        cdp::DispatchKeyEventType::KeyUp => InputEvent::KeyUp {
            id: KEYBOARD.to_owned(),
            value: value.to_owned(),
            modifiers,
        },
        cdp::DispatchKeyEventType::KeyDown
        | cdp::DispatchKeyEventType::RawKeyDown
        | cdp::DispatchKeyEventType::Char => InputEvent::KeyDown {
            id: KEYBOARD.to_owned(),
            value: value.to_owned(),
            modifiers,
        },
    };
    dispatch(tab, vec![event]).await
}

// https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-insertText
async fn insert_text(tab: &TabHandle, params: &cdp::InsertTextParams) -> Result<(), DispatchError> {
    if params.text.is_empty() {
        return Ok(());
    }
    dispatch(
        tab,
        vec![InputEvent::InsertText {
            id: KEYBOARD.to_owned(),
            value: params.text.clone(),
        }],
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
    let mut events = vec![touch_move(point.x, point.y)];
    match params.r#type {
        cdp::DispatchTouchEventType::TouchStart => events.push(touch_down()),
        cdp::DispatchTouchEventType::TouchEnd => events.push(touch_up()),
        cdp::DispatchTouchEventType::TouchCancel => events.push(InputEvent::PointerCancel {
            id: TOUCH.to_owned(),
            pointer_type: Some(TOUCH.to_owned()),
        }),
        cdp::DispatchTouchEventType::TouchMove => {}
    }
    dispatch(tab, events).await
}

// https://chromedevtools.github.io/devtools-protocol/tot/Input/#method-emulateTouchFromMouseEvent
async fn emulate_touch_from_mouse(
    tab: &TabHandle,
    params: &cdp::EmulateTouchFromMouseEventParams,
) -> Result<(), DispatchError> {
    let mut events = vec![touch_move(
        integer_coordinate(params.x, "x")?,
        integer_coordinate(params.y, "y")?,
    )];
    match params.r#type {
        cdp::EmulateTouchFromMouseEventType::MousePressed => events.push(touch_down()),
        cdp::EmulateTouchFromMouseEventType::MouseReleased => events.push(touch_up()),
        cdp::EmulateTouchFromMouseEventType::MouseMoved
        | cdp::EmulateTouchFromMouseEventType::MouseWheel => {}
    }
    dispatch(tab, events).await
}

fn touch_move(x: f64, y: f64) -> InputEvent {
    InputEvent::PointerMove {
        id: TOUCH.to_owned(),
        pointer_type: Some(TOUCH.to_owned()),
        x,
        y,
        props: PointerActionProps::default(),
    }
}

fn touch_down() -> InputEvent {
    InputEvent::PointerDown {
        id: TOUCH.to_owned(),
        pointer_type: Some(TOUCH.to_owned()),
        button: 0,
        at: None,
        click_count: None,
        props: PointerActionProps::default(),
    }
}

fn touch_up() -> InputEvent {
    InputEvent::PointerUp {
        id: TOUCH.to_owned(),
        pointer_type: Some(TOUCH.to_owned()),
        button: 0,
        at: None,
        click_count: None,
        props: PointerActionProps::default(),
    }
}

// https://w3c.github.io/webdriver/#dfn-dispatch-tick-actions
async fn dispatch(tab: &TabHandle, events: Vec<InputEvent>) -> Result<(), DispatchError> {
    tab.dispatch_input(FrameId::MAIN, events, None)
        .await
        .map_err(|error| DispatchError::Failed(error.to_string()))
}
