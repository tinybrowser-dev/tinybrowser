// https://w3c.github.io/webdriver/#dfn-dispatch-actions
// https://w3c.github.io/webdriver-bidi/#module-input

use rt::SyncMutex;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use browser::{
    ActionElementRef, ActionOrigin, ActionOriginError, FrameId, InputEvent, PointerActionProps,
    TabError, TabHandle, TabId,
};
use serde_json::{Value, json};
use tokio::sync::Mutex;

// https://w3c.github.io/webdriver/#dfn-perform-a-pointer-move
const MOVE_STEP_MS: f64 = 16.0;
const MAX_MOVE_STEPS: f64 = 20.0;

// https://w3c.github.io/webdriver/#dfn-actions-queue
#[derive(Default)]
pub(crate) struct ActionQueues(SyncMutex<HashMap<TabId, Arc<Mutex<()>>>>);

impl ActionQueues {
    fn queue(&self, tab: TabId) -> Arc<Mutex<()>> {
        Arc::clone(self.0.lock().entry(tab).or_default())
    }

    pub(crate) fn clear(&self, tab: TabId) {
        self.0.lock().remove(&tab);
    }
}

/// <https://w3c.github.io/webdriver/#dfn-actions-options>
pub(crate) struct Target<'a> {
    pub(crate) tab: &'a TabHandle,
    pub(crate) frame: FrameId,
    pub(crate) timeout: Option<Duration>,
}

#[derive(Debug)]
pub(crate) enum ActionError {
    // https://w3c.github.io/webdriver/#dfn-get-coordinates-relative-to-an-origin
    Origin(ActionOriginError),
    Script(TabError),
}

enum PendingKind {
    PointerMove {
        id: String,
        pointer_type: Option<String>,
        to: [f64; 2],
        props: PointerActionProps,
    },
    WheelScroll {
        x: f64,
        y: f64,
        delta_x: f64,
        delta_y: f64,
    },
}

struct PendingMove {
    kind: PendingKind,
    from: [f64; 2],
    duration: f64,
    sent_x: f64,
    sent_y: f64,
    done: bool,
}

// https://w3c.github.io/webdriver/#dfn-computing-the-tick-duration
fn tick_duration(sources: &[Value], tick: usize) -> f64 {
    let mut max = 0.0_f64;
    for source in sources {
        let Some(item) = source.get("actions").and_then(|items| items.get(tick)) else {
            continue;
        };
        let source_type = source.get("type").and_then(Value::as_str);
        let item_type = item.get("type").and_then(Value::as_str);
        let timed = matches!(item_type, Some("pause"))
            || matches!(
                (source_type, item_type),
                (Some("pointer"), Some("pointerMove")) | (Some("wheel"), Some("scroll"))
            );
        if timed && let Some(ms) = item.get("duration").and_then(Value::as_f64) {
            max = max.max(ms);
        }
    }
    max
}

// https://w3c.github.io/webdriver/#dfn-dispatch-tick-actions
fn tick_entries(sources: &[Value], tick: usize) -> (Vec<Value>, f64) {
    let duration = tick_duration(sources, tick);
    let mut entries = Vec::new();
    for source in sources {
        let Some(item) = source.get("actions").and_then(|items| items.get(tick)) else {
            continue;
        };
        let mut item = item.clone();
        if matches!(
            item.get("type").and_then(Value::as_str),
            Some("pointerMove" | "scroll")
        ) && item.get("duration").is_none()
        {
            // https://w3c.github.io/webdriver/#dfn-dispatch-a-pointer-move — an action without a duration runs for the tick duration
            item["duration"] = json!(duration);
        }
        let meta = json!({
            "type": source.get("type").cloned().unwrap_or(Value::Null),
            "id": source.get("id").cloned().unwrap_or(Value::Null),
            "parameters": source.get("parameters").cloned().unwrap_or(Value::Null),
        });
        entries.push(json!({ "source": meta, "item": item }));
    }
    (entries, duration)
}

fn pointer_props(item: &Value) -> PointerActionProps {
    let modifiers = item_u32(item, "modifiers");
    PointerActionProps {
        width: item.get("width").and_then(Value::as_f64),
        height: item.get("height").and_then(Value::as_f64),
        pressure: item.get("pressure").and_then(Value::as_f64),
        tangential_pressure: item.get("tangentialPressure").and_then(Value::as_f64),
        twist: item.get("twist").and_then(Value::as_f64),
        altitude_angle: item.get("altitudeAngle").and_then(Value::as_f64),
        azimuth_angle: item.get("azimuthAngle").and_then(Value::as_f64),
        modifiers,
    }
}

fn parse_origin(item: &Value, source_type: &str, source_id: &str) -> ActionOrigin {
    match item.get("origin") {
        Some(Value::Object(_)) => {
            if let Ok(element) = serde_json::from_value::<ActionElementRef>(item["origin"].clone())
            {
                ActionOrigin::Element(element)
            } else {
                ActionOrigin::Viewport
            }
        }
        Some(Value::String(s)) if s == "pointer" && source_type == "pointer" => {
            ActionOrigin::Pointer {
                id: source_id.to_owned(),
            }
        }
        _ => ActionOrigin::Viewport,
    }
}

// https://w3c.github.io/webdriver/#dfn-perform-a-pointer-move
// https://w3c.github.io/webdriver/#dfn-perform-a-scroll
fn move_step(pending: &PendingMove, ratio: f64) -> (InputEvent, f64, f64) {
    match &pending.kind {
        PendingKind::WheelScroll {
            x,
            y,
            delta_x,
            delta_y,
        } => {
            let step_x = scroll_step(*delta_x, pending.sent_x, ratio);
            let step_y = scroll_step(*delta_y, pending.sent_y, ratio);
            (
                InputEvent::WheelScroll {
                    x: *x,
                    y: *y,
                    delta_x: step_x,
                    delta_y: step_y,
                },
                step_x,
                step_y,
            )
        }
        PendingKind::PointerMove {
            id,
            pointer_type,
            to,
            props,
        } => {
            let [from_x, from_y] = pending.from;
            let [to_x, to_y] = *to;
            (
                InputEvent::PointerMove {
                    id: id.clone(),
                    pointer_type: pointer_type.clone(),
                    x: (from_x + (to_x - from_x) * ratio).round(),
                    y: (from_y + (to_y - from_y) * ratio).round(),
                    props: props.clone(),
                },
                0.0,
                0.0,
            )
        }
    }
}

fn scroll_step(total: f64, sent: f64, ratio: f64) -> f64 {
    if ratio >= 1.0 {
        total - sent
    } else {
        (total * ratio).round() - sent
    }
}

fn millis_since(started: Instant) -> f64 {
    started.elapsed().as_secs_f64() * 1000.0
}

async fn sleep_until(started: Instant, millis: f64) {
    let deadline = started + Duration::from_secs_f64(millis.max(0.0) / 1000.0);
    if deadline > Instant::now() {
        rt::sleep_until(deadline).await;
    }
}

// https://w3c.github.io/webdriver/#dfn-integer — a JSON number with an integral value is an Integer, so `2.0` names button 2.
fn item_u32(item: &Value, key: &str) -> Option<u32> {
    crate::session::parse_integer_in(item.get(key)?)
}

async fn plan_positioned_action(
    target: &Target<'_>,
    entry: &Value,
    immediate: &mut Vec<InputEvent>,
    moves: &mut Vec<PendingMove>,
) -> Result<(), ActionError> {
    let source = &entry["source"];
    let item = &entry["item"];
    let source_type = source.get("type").and_then(Value::as_str).unwrap_or("");
    let source_id = source.get("id").and_then(Value::as_str).unwrap_or("");
    let pointer_type = source
        .get("parameters")
        .and_then(|p| p.get("pointerType"))
        .and_then(Value::as_str)
        .map(str::to_owned);
    let item_type = item.get("type").and_then(Value::as_str).unwrap_or("");
    let origin = parse_origin(item, source_type, source_id);
    let offset = [
        item.get("x").and_then(Value::as_f64).unwrap_or(0.0),
        item.get("y").and_then(Value::as_f64).unwrap_or(0.0),
    ];
    let pointer_id = (source_type == "pointer").then(|| source_id.to_owned());
    let resolved = target
        .tab
        .resolve_action_origin(target.frame, origin, offset, pointer_id)
        .await
        .map_err(ActionError::Script)?
        .map_err(ActionError::Origin)?;
    let duration = item.get("duration").and_then(Value::as_f64).unwrap_or(0.0);
    if item_type == "pointerMove" {
        let props = pointer_props(item);
        if duration > 0.0 {
            moves.push(PendingMove {
                kind: PendingKind::PointerMove {
                    id: source_id.to_owned(),
                    pointer_type,
                    to: resolved.target,
                    props,
                },
                from: resolved.from,
                duration,
                sent_x: 0.0,
                sent_y: 0.0,
                done: false,
            });
        } else {
            immediate.push(InputEvent::PointerMove {
                id: source_id.to_owned(),
                pointer_type,
                x: resolved.target[0],
                y: resolved.target[1],
                props,
            });
        }
    } else {
        let delta_x = item.get("deltaX").and_then(Value::as_f64).unwrap_or(0.0);
        let delta_y = item.get("deltaY").and_then(Value::as_f64).unwrap_or(0.0);
        if duration > 0.0 {
            moves.push(PendingMove {
                kind: PendingKind::WheelScroll {
                    x: resolved.target[0],
                    y: resolved.target[1],
                    delta_x,
                    delta_y,
                },
                from: resolved.target,
                duration,
                sent_x: 0.0,
                sent_y: 0.0,
                done: false,
            });
        } else {
            immediate.push(InputEvent::WheelScroll {
                x: resolved.target[0],
                y: resolved.target[1],
                delta_x,
                delta_y,
            });
        }
    }
    Ok(())
}

// https://w3c.github.io/webdriver/#dfn-dispatch-actions-inner
async fn dispatch_tick(
    target: &Target<'_>,
    entries: &[Value],
    tick_ms: f64,
) -> Result<(), ActionError> {
    let started = Instant::now();
    let mut immediate = Vec::new();
    let mut moves = Vec::new();

    for entry in entries {
        let source = &entry["source"];
        let item = &entry["item"];
        let source_id = source.get("id").and_then(Value::as_str).unwrap_or("");
        let pointer_type = source
            .get("parameters")
            .and_then(|p| p.get("pointerType"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let item_type = item.get("type").and_then(Value::as_str).unwrap_or("");

        match item_type {
            "pointerMove" | "scroll" => {
                plan_positioned_action(target, entry, &mut immediate, &mut moves).await?;
            }
            "pointerDown" => immediate.push(InputEvent::PointerDown {
                id: source_id.to_owned(),
                pointer_type,
                button: item_u32(item, "button").unwrap_or(0),
                at: None,
                click_count: None,
                props: pointer_props(item),
            }),
            "pointerUp" => immediate.push(InputEvent::PointerUp {
                id: source_id.to_owned(),
                pointer_type,
                button: item_u32(item, "button").unwrap_or(0),
                at: None,
                click_count: None,
                props: pointer_props(item),
            }),
            "pointerCancel" => immediate.push(InputEvent::PointerCancel {
                id: source_id.to_owned(),
                pointer_type,
            }),
            "keyDown" => immediate.push(InputEvent::KeyDown {
                id: source_id.to_owned(),
                value: item
                    .get("value")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                modifiers: item_u32(item, "modifiers"),
            }),
            "keyUp" => immediate.push(InputEvent::KeyUp {
                id: source_id.to_owned(),
                value: item
                    .get("value")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                modifiers: item_u32(item, "modifiers"),
            }),
            _ => {}
        }
    }

    if !immediate.is_empty() {
        target
            .tab
            .dispatch_input(target.frame, immediate, target.timeout)
            .await
            .map_err(ActionError::Script)?;
    }
    step_moves(target, moves, started).await?;
    sleep_until(started, tick_ms).await;
    Ok(())
}

// https://w3c.github.io/webdriver/#dfn-perform-a-pointer-move
async fn step_moves(
    target: &Target<'_>,
    mut moves: Vec<PendingMove>,
    started: Instant,
) -> Result<(), ActionError> {
    let longest = moves
        .iter()
        .map(|pending| pending.duration)
        .fold(0.0, f64::max);
    if longest <= 0.0 {
        return Ok(());
    }
    let steps = (longest / MOVE_STEP_MS).ceil().clamp(1.0, MAX_MOVE_STEPS);
    let steps = dom::number::saturating_u32(steps);
    for index in 1..=steps {
        sleep_until(started, longest * f64::from(index) / f64::from(steps)).await;
        let elapsed = millis_since(started);
        let mut finished = true;
        let mut batch = Vec::with_capacity(moves.len());
        for pending in &mut moves {
            if pending.done {
                continue;
            }
            let ratio = if pending.duration <= 0.0 {
                1.0
            } else {
                (elapsed / pending.duration).min(1.0)
            };
            if ratio < 1.0 {
                finished = false;
            } else {
                pending.done = true;
            }
            let (event, dx, dy) = move_step(pending, ratio);
            pending.sent_x += dx;
            pending.sent_y += dy;
            batch.push(event);
        }
        if !batch.is_empty() {
            target
                .tab
                .dispatch_input(target.frame, batch, target.timeout)
                .await
                .map_err(ActionError::Script)?;
        }
        if finished {
            break;
        }
    }
    Ok(())
}

// https://w3c.github.io/webdriver/#perform-actions
pub(crate) async fn perform(
    target: &Target<'_>,
    sources: &[Value],
    queues: &ActionQueues,
) -> Result<(), ActionError> {
    // https://w3c.github.io/webdriver/#dfn-wait-for-an-action-queue-token
    let queue = queues.queue(target.tab.id());
    let _token = queue.lock().await;
    // https://w3c.github.io/uievents/#dom-uievent-detail — UA-defined: each performActions command starts a new click chain
    target
        .tab
        .dispatch_input(
            target.frame,
            vec![InputEvent::ClearClickChain],
            target.timeout,
        )
        .await
        .map_err(ActionError::Script)?;
    let ticks = sources
        .iter()
        .filter_map(|source| source.get("actions").and_then(Value::as_array))
        .map(Vec::len)
        .max()
        .unwrap_or(0);
    for tick in 0..ticks {
        let (entries, tick_ms) = tick_entries(sources, tick);
        dispatch_tick(target, &entries, tick_ms).await?;
    }
    Ok(())
}

// https://w3c.github.io/webdriver/#release-actions
pub(crate) async fn release(target: &Target<'_>, queues: &ActionQueues) -> Result<(), ActionError> {
    // https://w3c.github.io/webdriver/#dfn-wait-for-an-action-queue-token
    let queue = queues.queue(target.tab.id());
    let _token = queue.lock().await;
    target
        .tab
        .dispatch_input(target.frame, vec![InputEvent::ReleaseAll], target.timeout)
        .await
        .map_err(ActionError::Script)
}

#[cfg(test)]
mod tests {
    use browser::{InputEvent, PointerActionProps};
    use serde_json::json;

    use super::{PendingKind, PendingMove, item_u32, move_step, tick_entries};

    // https://w3c.github.io/webdriver/#dfn-integer
    #[test]
    fn an_integral_float_is_an_integer_field() {
        let item = json!({"button": 2.0, "modifiers": 3, "half": 2.5, "negative": -1});
        assert_eq!(item_u32(&item, "button"), Some(2));
        assert_eq!(item_u32(&item, "modifiers"), Some(3));
        assert_eq!(item_u32(&item, "half"), None);
        assert_eq!(item_u32(&item, "negative"), None);
        assert_eq!(item_u32(&item, "missing"), None);
    }

    fn sources() -> Vec<serde_json::Value> {
        vec![
            json!({"type": "pointer", "id": "p", "actions": [
                {"type": "pointerMove", "x": 5, "y": 5, "duration": 900},
                {"type": "pointerDown", "button": 0},
            ]}),
            json!({"type": "none", "id": "n", "actions": [
                {"type": "pause", "duration": 120},
                {"type": "pause", "duration": 30},
            ]}),
            json!({"type": "wheel", "id": "w", "actions": [
                {"type": "scroll", "x": 0, "y": 0, "deltaX": 0, "deltaY": 4, "duration": 400},
                {"type": "pause"},
                {"type": "scroll", "x": 0, "y": 0, "deltaX": 0, "deltaY": 4, "duration": 1000},
            ]}),
        ]
    }

    #[test]
    fn tick_duration_is_the_longest_pause_move_or_scroll() {
        let sources = sources();
        let (entries, duration) = tick_entries(&sources, 0);
        assert_eq!(duration, 900.0);
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0]["source"]["id"], "p");
        assert_eq!(entries[2]["item"]["duration"], 400.0);
        let (_, duration) = tick_entries(&sources, 1);
        assert_eq!(duration, 30.0);
        let (entries, duration) = tick_entries(&sources, 2);
        assert_eq!(duration, 1000.0);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0]["source"]["id"], "w");
    }

    #[test]
    fn a_move_without_a_duration_runs_for_the_tick_duration() {
        let sources = vec![
            json!({"type": "pointer", "id": "p", "actions": [
                {"type": "pointerMove", "x": 1, "y": 1},
            ]}),
            json!({"type": "none", "id": "n", "actions": [
                {"type": "pause", "duration": 250},
            ]}),
        ];
        let (entries, duration) = tick_entries(&sources, 0);
        assert_eq!(duration, 250.0);
        assert_eq!(entries[0]["item"]["duration"], 250.0);
    }

    #[test]
    fn move_steps_interpolate_and_round_each_axis() {
        let pending = PendingMove {
            kind: PendingKind::PointerMove {
                id: "p".to_owned(),
                pointer_type: None,
                to: [7.0, 11.0],
                props: PointerActionProps::default(),
            },
            from: [0.0, 0.0],
            duration: 200.0,
            sent_x: 0.0,
            sent_y: 0.0,
            done: false,
        };
        let (InputEvent::PointerMove { x, y, .. }, _, _) = move_step(&pending, 0.25) else {
            panic!("expected PointerMove");
        };
        assert_eq!((x, y), (2.0, 3.0));
        let (InputEvent::PointerMove { x, y, .. }, _, _) = move_step(&pending, 0.5) else {
            panic!("expected PointerMove");
        };
        assert_eq!((x, y), (4.0, 6.0));
        let (InputEvent::PointerMove { x, y, .. }, _, _) = move_step(&pending, 1.0) else {
            panic!("expected PointerMove");
        };
        assert_eq!((x, y), (7.0, 11.0));
    }

    #[test]
    fn scroll_steps_emit_each_step_delta() {
        let mut pending = PendingMove {
            kind: PendingKind::WheelScroll {
                x: 1.0,
                y: 1.0,
                delta_x: 0.0,
                delta_y: 7.0,
            },
            from: [1.0, 1.0],
            duration: 50.0,
            sent_x: 0.0,
            sent_y: 0.0,
            done: false,
        };
        let mut deltas = Vec::new();
        for ratio in [0.25, 0.5, 1.0] {
            let (InputEvent::WheelScroll { delta_y, .. }, _, dy) = move_step(&pending, ratio)
            else {
                panic!("expected WheelScroll");
            };
            deltas.push(delta_y);
            pending.sent_y += dy;
        }
        assert_eq!(deltas, vec![2.0, 2.0, 3.0]);

        let mut negative = PendingMove {
            kind: PendingKind::WheelScroll {
                x: 1.0,
                y: 1.0,
                delta_x: 0.0,
                delta_y: -5.0,
            },
            from: [1.0, 1.0],
            duration: 50.0,
            sent_x: 0.0,
            sent_y: 0.0,
            done: false,
        };
        let mut deltas = Vec::new();
        for ratio in [0.25, 0.5, 1.0] {
            let (InputEvent::WheelScroll { delta_y, .. }, _, dy) = move_step(&negative, ratio)
            else {
                panic!("expected WheelScroll");
            };
            deltas.push(delta_y);
            negative.sent_y += dy;
        }
        assert_eq!(deltas, vec![-1.0, -2.0, -2.0]);
    }
}
