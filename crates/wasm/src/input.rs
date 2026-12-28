// https://w3c.github.io/webdriver/#perform-actions
// https://w3c.github.io/webdriver/#element-send-keys

use base64::Engine as _;
use renderer::Modifiers;
use serde_json::{Value, json};

use crate::bindings::exports::tinybrowser::browser::engine::{
    InputEvent, PointerEvent, UploadFile,
};

// https://w3c.github.io/webdriver/#element-send-keys — UA-defined cap on one upload batch.
pub(crate) const MAX_UPLOAD_BYTES: usize = 64 * 1024 * 1024;

// https://w3c.github.io/webdriver/#dfn-dispatch-tick-actions
pub(crate) fn input_events(event: &InputEvent) -> Result<Vec<renderer::InputEvent>, String> {
    Ok(match event {
        InputEvent::PointerMove(pointer) => vec![pointer_move(MOUSE, pointer)?],
        InputEvent::PointerDown(pointer) => vec![
            pointer_move(MOUSE, pointer)?,
            pointer_down(MOUSE, pointer, None),
        ],
        InputEvent::PointerUp(pointer) => vec![
            pointer_move(MOUSE, pointer)?,
            pointer_up(MOUSE, pointer, None),
        ],
        InputEvent::DoubleClick(pointer) => vec![
            pointer_move(MOUSE, pointer)?,
            pointer_down(MOUSE, pointer, None),
            pointer_up(MOUSE, pointer, None),
            pointer_down(MOUSE, pointer, Some(2)),
            pointer_up(MOUSE, pointer, Some(2)),
        ],
        InputEvent::TouchStart(pointer) => vec![
            pointer_move(TOUCH, pointer)?,
            pointer_down(TOUCH, pointer, None),
        ],
        InputEvent::TouchMove(pointer) => vec![pointer_move(TOUCH, pointer)?],
        InputEvent::TouchEnd(pointer) => vec![
            pointer_move(TOUCH, pointer)?,
            pointer_up(TOUCH, pointer, None),
        ],
        InputEvent::TouchCancel(pointer) => vec![
            pointer_move(TOUCH, pointer)?,
            renderer::InputEvent::PointerCancel {
                id: TOUCH.to_owned(),
                pointer_type: Some(TOUCH.to_owned()),
            },
        ],
        InputEvent::Wheel(wheel) => vec![renderer::InputEvent::WheelScroll {
            x: finite(wheel.x, "x")?,
            y: finite(wheel.y, "y")?,
            delta_x: finite(wheel.delta_x, "delta-x")?,
            delta_y: finite(wheel.delta_y, "delta-y")?,
        }],
        InputEvent::KeyDown(key) => vec![renderer::InputEvent::KeyDown {
            id: KEYBOARD.to_owned(),
            value: key.key.clone(),
            modifiers: Modifiers::from_bits_truncate(key.modifiers),
        }],
        InputEvent::KeyUp(key) => vec![renderer::InputEvent::KeyUp {
            id: KEYBOARD.to_owned(),
            value: key.key.clone(),
            modifiers: Modifiers::from_bits_truncate(key.modifiers),
        }],
        InputEvent::InsertText(text) => vec![renderer::InputEvent::InsertText {
            id: KEYBOARD.to_owned(),
            value: text.clone(),
        }],
    })
}

const MOUSE: &str = "mouse";
const TOUCH: &str = "touch";
const KEYBOARD: &str = "keyboard";

fn props(pointer: &PointerEvent) -> renderer::PointerActionProps {
    renderer::PointerActionProps {
        modifiers: Modifiers::from_bits_truncate(pointer.modifiers),
        ..renderer::PointerActionProps::default()
    }
}

fn pointer_move(kind: &str, pointer: &PointerEvent) -> Result<renderer::InputEvent, String> {
    Ok(renderer::InputEvent::PointerMove {
        id: kind.to_owned(),
        pointer_type: Some(kind.to_owned()),
        x: finite(pointer.x, "x")?,
        y: finite(pointer.y, "y")?,
        props: props(pointer),
    })
}

fn pointer_down(
    kind: &str,
    pointer: &PointerEvent,
    click_count: Option<u32>,
) -> renderer::InputEvent {
    renderer::InputEvent::PointerDown {
        id: kind.to_owned(),
        pointer_type: Some(kind.to_owned()),
        button: u32::from(pointer.button),
        at: None,
        click_count,
        props: props(pointer),
    }
}

fn pointer_up(
    kind: &str,
    pointer: &PointerEvent,
    click_count: Option<u32>,
) -> renderer::InputEvent {
    renderer::InputEvent::PointerUp {
        id: kind.to_owned(),
        pointer_type: Some(kind.to_owned()),
        button: u32::from(pointer.button),
        at: None,
        click_count,
        props: props(pointer),
    }
}

pub(crate) fn upload_script(
    selector: &str,
    files: &[UploadFile],
    append: bool,
) -> Result<String, String> {
    let mut total = 0usize;
    for file in files {
        total = total
            .checked_add(file.data.len())
            .ok_or_else(|| "upload exceeds the byte limit".to_owned())?;
    }
    if total > MAX_UPLOAD_BYTES {
        return Err(format!(
            "upload of {total} bytes exceeds the {MAX_UPLOAD_BYTES} byte limit"
        ));
    }
    let encoded: Vec<Value> = files
        .iter()
        .map(|file| {
            json!({
                "name": file.name,
                "data": base64::engine::general_purpose::STANDARD.encode(&file.data),
                "type": file.mime_type,
                "lastModified": file.last_modified,
            })
        })
        .collect();
    let files = Value::Array(encoded).to_string();
    let selector = Value::String(selector.to_owned()).to_string();
    Ok(format!(
        "(function(){{const element = document.querySelector({selector});if (element === null) return 'missing';return host.__tbWebDriverUpload(element, {files}, {append}, true);}})()"
    ))
}

fn finite(value: f64, name: &str) -> Result<f64, String> {
    value
        .is_finite()
        .then_some(value)
        .ok_or_else(|| format!("non-finite {name}"))
}
