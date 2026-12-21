// https://w3c.github.io/webdriver/#dfn-dispatch-actions
// https://w3c.github.io/webdriver-bidi/#module-input

use std::collections::HashMap;
use std::sync::{Arc, Mutex as SyncMutex};
use std::time::{Duration, Instant};

use browser::{FrameId, RemoteValue, TabError, TabHandle, TabId};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::lock;

// https://w3c.github.io/webdriver/#dfn-perform-a-pointer-move
const MOVE_STEP_MS: f64 = 16.0;
const MAX_MOVE_STEPS: f64 = 20.0;

/// <https://w3c.github.io/webdriver/#dfn-input-state>
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
#[expect(
    clippy::struct_excessive_bools,
    reason = "the input state's four modifier flags are independent booleans in the spec"
)]
pub(crate) struct InputState {
    pub(crate) pointers: Vec<PointerState>,
    pub(crate) keys: Vec<KeyState>,
    pub(crate) next: u32,
    pub(crate) shift: bool,
    pub(crate) ctrl: bool,
    pub(crate) alt: bool,
    pub(crate) meta: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PointerState {
    pub(crate) id: String,
    pub(crate) pointer_type: String,
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) pressed: Vec<u32>,
    pub(crate) pointer_id: u32,
    pub(crate) is_primary: bool,
    pub(crate) clicks: u32,
    pub(crate) last_down: Option<ClickRecord>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ClickRecord {
    pub(crate) button: u32,
    pub(crate) time: f64,
    pub(crate) x: f64,
    pub(crate) y: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct KeyState {
    pub(crate) value: String,
    pub(crate) source: String,
}

impl InputState {
    // https://w3c.github.io/uievents/#dom-uievent-detail — UA-defined: each performActions command starts a new click chain, which release_actions also has to reset
    fn clear_click_chain(&mut self) {
        for pointer in &mut self.pointers {
            pointer.clicks = 0;
            pointer.last_down = None;
        }
    }
}

#[derive(Default)]
struct TabInput {
    state: InputState,
    // https://w3c.github.io/webdriver/#dfn-actions-queue
    queue: Arc<Mutex<()>>,
}

/// <https://w3c.github.io/webdriver/#dfn-input-state>
#[derive(Default)]
pub(crate) struct InputStates(SyncMutex<HashMap<TabId, TabInput>>);

impl InputStates {
    fn queue(&self, tab: TabId) -> Arc<Mutex<()>> {
        Arc::clone(&lock(&self.0).entry(tab).or_default().queue)
    }

    fn load(&self, tab: TabId) -> InputState {
        lock(&self.0)
            .get(&tab)
            .map_or_default(|entry| entry.state.clone())
    }

    fn store(&self, tab: TabId, state: InputState) {
        lock(&self.0).entry(tab).or_default().state = state;
    }

    fn update(&self, tab: TabId, update: impl FnOnce(&mut InputState)) {
        update(&mut lock(&self.0).entry(tab).or_default().state);
    }

    pub(crate) fn clear(&self, tab: TabId) {
        lock(&self.0).remove(&tab);
    }
}

/// <https://w3c.github.io/webdriver/#dfn-actions-options>
pub(crate) struct Target<'a> {
    pub(crate) tab: &'a TabHandle,
    pub(crate) frame: FrameId,
    /// <https://w3c.github.io/webdriver-bidi/#get-a-node> — the browsing context a sharedId is scoped to; classic element handles have none.
    pub(crate) context: Option<String>,
    pub(crate) runtime: &'a str,
    pub(crate) timeout: Option<Duration>,
}

#[derive(Debug)]
pub(crate) enum ActionError {
    // https://w3c.github.io/webdriver/#dfn-get-coordinates-relative-to-an-origin
    NoSuchNode,
    NoSuchElement,
    Stale,
    // https://w3c.github.io/webdriver/#dfn-dispatch-a-pointer-move
    MoveTargetOutOfBounds,
    MalformedReply,
    Script(TabError),
}

#[derive(Deserialize)]
struct TickReply {
    state: InputState,
    #[serde(default)]
    moves: Vec<PendingMove>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PendingMove {
    source: Value,
    item: Value,
    from: [f64; 2],
    duration: f64,
    #[serde(default)]
    sent_x: f64,
    #[serde(default)]
    sent_y: f64,
    #[serde(skip)]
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

// https://w3c.github.io/webdriver/#dfn-perform-a-pointer-move
// https://w3c.github.io/webdriver/#dfn-perform-a-scroll
fn move_step(pending: &PendingMove, ratio: f64) -> Value {
    let mut item = pending.item.clone();
    if pending.item["type"] == "scroll" {
        let total_x = pending.item["deltaX"].as_f64().unwrap_or(0.0);
        let total_y = pending.item["deltaY"].as_f64().unwrap_or(0.0);
        item["deltaX"] = json!(scroll_step(total_x, pending.sent_x, ratio));
        item["deltaY"] = json!(scroll_step(total_y, pending.sent_y, ratio));
    } else {
        let [from_x, from_y] = pending.from;
        let to_x = pending.item["x"].as_f64().unwrap_or(from_x);
        let to_y = pending.item["y"].as_f64().unwrap_or(from_y);
        item["x"] = json!((from_x + (to_x - from_x) * ratio).round());
        item["y"] = json!((from_y + (to_y - from_y) * ratio).round());
    }
    json!({ "source": pending.source, "item": item })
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

fn state_json(state: &InputState) -> String {
    serde_json::to_string(state).expect("InputState is always JSON-serializable")
}

// https://w3c.github.io/webdriver/#dfn-get-coordinates-relative-to-an-origin
fn first_tick_script(target: &Target<'_>, entries: &[Value], state: &InputState) -> String {
    let engine = target.runtime;
    let entries = Value::Array(entries.to_vec());
    let saved = state_json(state);
    let context = target
        .context
        .as_ref()
        .map_or(Value::Null, |context| json!(context));
    format!(
        "(() => {{ {engine}\n\
         const entries = {entries};\n\
         const saved = {saved};\n\
         const contextId = {context};\n\
         const vw = globalThis.innerWidth || 800;\n\
         const vh = globalThis.innerHeight || 600;\n\
         const posOf = id => {{\n\
           for (const pointer of (saved && saved.pointers) || []) {{\n\
             if (pointer.id === id) return [pointer.x, pointer.y];\n\
           }}\n\
           return [0, 0];\n\
         }};\n\
         const originNode = origin => {{\n\
           if (typeof origin.__tbBidiSharedId === 'string' && typeof __tbBidi === 'object') {{\n\
             return __tbBidi.nodeForSharedId(origin.__tbBidiSharedId, contextId);\n\
           }}\n\
           if (typeof origin.__tbRemote === 'number') {{\n\
             return host.__tb_webdriver_element(origin.__tbRemote);\n\
           }}\n\
           return null;\n\
         }};\n\
         const inViewCenter = node => {{\n\
           const rects = node.getClientRects ? node.getClientRects() : [];\n\
           let rect = null;\n\
           for (const candidate of rects) {{\n\
             if (candidate.width !== 0 && candidate.height !== 0) {{ rect = candidate; break; }}\n\
           }}\n\
           if (rect === null) rect = rects.length ? rects[0] : node.getBoundingClientRect();\n\
           const left = Math.max(0, Math.min(rect.left, rect.left + rect.width));\n\
           const right = Math.min(vw, Math.max(rect.left, rect.left + rect.width));\n\
           const top = Math.max(0, Math.min(rect.top, rect.top + rect.height));\n\
           const bottom = Math.min(vh, Math.max(rect.top, rect.top + rect.height));\n\
           return [Math.floor((left + right) / 2), Math.floor((top + bottom) / 2)];\n\
         }};\n\
         const tick = [];\n\
         const moves = [];\n\
         for (const entry of entries) {{\n\
           let item = entry.item;\n\
           if (item.type === 'pointerMove' || item.type === 'scroll') {{\n\
             let x, y;\n\
             if (item.origin !== undefined && typeof item.origin === 'object') {{\n\
               const node = originNode(item.origin);\n\
               if (!node) {{\n\
                 return typeof item.origin.__tbRemote === 'number' ? '__tb_stale' : '__tb_no_such_node';\n\
               }}\n\
               if (node.nodeType !== 1) return '__tb_no_such_element';\n\
               const center = inViewCenter(node);\n\
               x = center[0] + (item.x || 0);\n\
               y = center[1] + (item.y || 0);\n\
             }} else if (item.origin === 'pointer' && entry.source.type === 'pointer') {{\n\
               const start = posOf(entry.source.id);\n\
               x = start[0] + (item.x || 0);\n\
               y = start[1] + (item.y || 0);\n\
             }} else {{\n\
               x = item.x || 0;\n\
               y = item.y || 0;\n\
             }}\n\
             if (x < 0 || y < 0 || x > vw || y > vh) return '__tb_oob';\n\
             item = {{ ...item, origin: 'viewport', x: x, y: y }};\n\
             if ((item.duration || 0) > 0) {{\n\
               const from = entry.source.type === 'pointer' ? posOf(entry.source.id) : [x, y];\n\
               moves.push({{ source: entry.source, item: item, from: from, duration: item.duration }});\n\
               continue;\n\
             }}\n\
           }}\n\
           tick.push({{ source: entry.source, item: item }});\n\
         }}\n\
         const state = host.__tbWebDriverActionTick(tick, saved);\n\
         return host.stringify({{ state: state, moves: moves }});\n\
         }})()"
    )
}

fn step_script(entries: &[Value], state: &InputState) -> String {
    let entries = Value::Array(entries.to_vec());
    let saved = state_json(state);
    format!("host.stringify({{ state: host.__tbWebDriverActionTick({entries}, {saved}) }})")
}

fn parse_reply(reply: &str) -> Result<TickReply, ActionError> {
    match reply {
        "__tb_no_such_node" => Err(ActionError::NoSuchNode),
        "__tb_no_such_element" => Err(ActionError::NoSuchElement),
        "__tb_stale" => Err(ActionError::Stale),
        "__tb_oob" => Err(ActionError::MoveTargetOutOfBounds),
        reply => serde_json::from_str(reply).map_err(|_| ActionError::MalformedReply),
    }
}

async fn run(target: &Target<'_>, script: &str) -> Result<TickReply, ActionError> {
    let reply = target
        .tab
        .execute_script(browser::ExecuteScriptOptions {
            frame: target.frame,
            source: browser::ScriptSource::BrowserStrict(script),
            timeout: target.timeout,
        })
        .await
        .map_err(ActionError::Script)?;
    match reply {
        RemoteValue::String(reply) => parse_reply(&reply),
        _ => Err(ActionError::MalformedReply),
    }
}

// https://w3c.github.io/webdriver/#dfn-dispatch-actions-inner
async fn dispatch_tick(
    target: &Target<'_>,
    states: &InputStates,
    entries: &[Value],
    tick_ms: f64,
) -> Result<(), ActionError> {
    let tab = target.tab.id();
    let started = Instant::now();
    let saved = states.load(tab);
    let reply = run(target, &first_tick_script(target, entries, &saved)).await?;
    states.store(tab, reply.state);
    step_moves(target, states, reply.moves, started).await?;
    sleep_until(started, tick_ms).await;
    Ok(())
}

// https://w3c.github.io/webdriver/#dfn-perform-a-pointer-move
async fn step_moves(
    target: &Target<'_>,
    states: &InputStates,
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
    let tab = target.tab.id();
    let steps = (longest / MOVE_STEP_MS).ceil().clamp(1.0, MAX_MOVE_STEPS);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "steps is clamped to 1..=MAX_MOVE_STEPS, so the cast is exact"
    )]
    let steps = steps as u32;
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
            let entry = move_step(pending, ratio);
            pending.sent_x += entry["item"]["deltaX"].as_f64().unwrap_or(0.0);
            pending.sent_y += entry["item"]["deltaY"].as_f64().unwrap_or(0.0);
            batch.push(entry);
        }
        if !batch.is_empty() {
            let saved = states.load(tab);
            let reply = run(target, &step_script(&batch, &saved)).await?;
            states.store(tab, reply.state);
        }
        if finished {
            break;
        }
    }
    Ok(())
}

// https://w3c.github.io/webdriver/#dfn-release-actions
fn cancel_entries(state: &InputState) -> Vec<Value> {
    let mut entries = Vec::new();
    for key in state.keys.iter().rev() {
        entries.push(json!({
            "source": { "type": "key", "id": key.source, "parameters": Value::Null },
            "item": { "type": "keyUp", "value": key.value },
        }));
    }
    for pointer in &state.pointers {
        for button in pointer.pressed.iter().rev() {
            entries.push(json!({
                "source": {
                    "type": "pointer",
                    "id": pointer.id,
                    "parameters": { "pointerType": pointer.pointer_type },
                },
                "item": { "type": "pointerUp", "button": button },
            }));
        }
    }
    entries
}

// https://w3c.github.io/webdriver/#perform-actions
pub(crate) async fn perform(
    target: &Target<'_>,
    sources: &[Value],
    states: &InputStates,
) -> Result<(), ActionError> {
    let tab = target.tab.id();
    // https://w3c.github.io/webdriver/#dfn-wait-for-an-action-queue-token
    let queue = states.queue(tab);
    let _token = queue.lock().await;
    states.update(tab, InputState::clear_click_chain);
    let ticks = sources
        .iter()
        .filter_map(|source| source.get("actions").and_then(Value::as_array))
        .map(Vec::len)
        .max()
        .unwrap_or(0);
    for tick in 0..ticks {
        let (entries, tick_ms) = tick_entries(sources, tick);
        dispatch_tick(target, states, &entries, tick_ms).await?;
    }
    Ok(())
}

// https://w3c.github.io/webdriver/#release-actions
pub(crate) async fn release(target: &Target<'_>, states: &InputStates) -> Result<(), ActionError> {
    let tab = target.tab.id();
    // https://w3c.github.io/webdriver/#dfn-wait-for-an-action-queue-token
    let queue = states.queue(tab);
    let _token = queue.lock().await;
    let saved = states.load(tab);
    let entries = Value::Array(cancel_entries(&saved));
    let script = format!(
        "host.stringify({{ state: host.__tbWebDriverReleaseActions({entries}, {}) }})",
        state_json(&saved)
    );
    let outcome = run(target, &script).await;
    states.clear(tab);
    outcome.map(|_| ())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{move_step, parse_reply, tick_entries};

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
        let pending = serde_json::from_value::<super::PendingMove>(json!({
            "source": {"type": "pointer", "id": "p"},
            "from": [0, 0],
            "item": {"type": "pointerMove", "x": 7, "y": 11},
            "duration": 200,
        }))
        .expect("pending move");
        let quarter = move_step(&pending, 0.25);
        assert_eq!(quarter["item"]["x"], 2.0);
        assert_eq!(quarter["item"]["y"], 3.0);
        let half = move_step(&pending, 0.5);
        assert_eq!(half["item"]["x"], 4.0);
        assert_eq!(half["item"]["y"], 6.0);
        let end = move_step(&pending, 1.0);
        assert_eq!(end["item"]["x"], 7.0);
        assert_eq!(end["item"]["y"], 11.0);
    }

    #[test]
    fn scroll_steps_emit_each_step_delta() {
        let mut pending = serde_json::from_value::<super::PendingMove>(json!({
            "source": {"type": "wheel", "id": "w"},
            "from": [1, 1],
            "item": {"type": "scroll", "deltaX": 0, "deltaY": 7, "duration": 50},
            "duration": 50,
        }))
        .expect("pending scroll");
        let mut deltas = Vec::new();
        for ratio in [0.25, 0.5, 1.0] {
            let step = move_step(&pending, ratio);
            let delta = step["item"]["deltaY"].as_f64().expect("deltaY");
            deltas.push(delta);
            pending.sent_y += delta;
        }
        assert_eq!(deltas, vec![2.0, 2.0, 3.0]);

        let mut negative = serde_json::from_value::<super::PendingMove>(json!({
            "source": {"type": "wheel", "id": "w"},
            "from": [1, 1],
            "item": {"type": "scroll", "deltaX": 0, "deltaY": -5, "duration": 50},
            "duration": 50,
        }))
        .expect("pending negative scroll");
        let mut deltas = Vec::new();
        for ratio in [0.25, 0.5, 1.0] {
            let step = move_step(&negative, ratio);
            let delta = step["item"]["deltaY"].as_f64().expect("deltaY");
            deltas.push(delta);
            negative.sent_y += delta;
        }
        assert_eq!(deltas, vec![-1.0, -2.0, -2.0]);
    }

    #[test]
    fn action_reply_wire_fixture_parses_every_state_field() {
        let reply = parse_reply(
            r#"{"state":{"pointers":[{"id":"p","pointerType":"mouse","x":12.5,"y":20.25,"pressed":[0,2],"pointerId":3,"isPrimary":true,"clicks":2,"lastDown":{"button":0,"time":1000.5,"x":12.5,"y":20.25}}],"keys":[{"value":"a","source":"keyboard"}],"next":4,"shift":true,"ctrl":false,"alt":true,"meta":true},"moves":[]}"#,
        )
        .expect("fixture");
        assert!(reply.moves.is_empty());
        assert_eq!(reply.state.pointers.len(), 1);
        let pointer = &reply.state.pointers[0];
        assert_eq!(pointer.id, "p");
        assert_eq!(pointer.pointer_type, "mouse");
        assert_eq!(pointer.x, 12.5);
        assert_eq!(pointer.y, 20.25);
        assert_eq!(pointer.pressed, vec![0, 2]);
        assert_eq!(pointer.pointer_id, 3);
        assert!(pointer.is_primary);
        assert_eq!(pointer.clicks, 2);
        let down = pointer.last_down.as_ref().expect("lastDown");
        assert_eq!(down.button, 0);
        assert_eq!(down.time, 1000.5);
        assert_eq!(down.x, 12.5);
        assert_eq!(down.y, 20.25);
        assert_eq!(reply.state.keys.len(), 1);
        assert_eq!(reply.state.keys[0].value, "a");
        assert_eq!(reply.state.keys[0].source, "keyboard");
        assert_eq!(reply.state.next, 4);
        assert!(reply.state.shift);
        assert!(!reply.state.ctrl);
        assert!(reply.state.alt);
        assert!(reply.state.meta);
    }

    #[test]
    fn replies_are_parsed_into_the_typed_tick_result() {
        let reply = parse_reply(r#"{"state":{"pointers":[],"keys":[],"next":2}}"#).expect("reply");
        assert_eq!(reply.state.next, 2);
        assert!(reply.moves.is_empty());
        assert!(matches!(
            parse_reply("__tb_oob"),
            Err(super::ActionError::MoveTargetOutOfBounds)
        ));
        assert!(matches!(
            parse_reply("not json"),
            Err(super::ActionError::MalformedReply)
        ));
    }
}
