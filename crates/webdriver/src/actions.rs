// https://w3c.github.io/webdriver/#dfn-dispatch-actions
// https://w3c.github.io/webdriver-bidi/#module-input

use rt::SyncMutex;
use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::Arc;
use std::time::{Duration, Instant};

use bidi_protocol::JsUint;
use bidi_protocol::input::PointerType;
use browser::{
    ActionElementRef, ActionOrigin, ActionOriginError, FrameId, InputEvent, Modifiers,
    PointerActionProps, TabError, TabHandle, TabId,
};
use tokio::sync::Mutex;

// https://w3c.github.io/webdriver/#dfn-perform-a-pointer-move
const MOVE_STEP: Duration = Duration::from_millis(16);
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

// https://w3c.github.io/webdriver/#dfn-input-source
pub(crate) enum InputSource<Element> {
    None(Vec<Tick<Infallible>>),
    Key {
        id: String,
        ticks: Vec<Tick<KeyAction>>,
    },
    Pointer {
        id: String,
        pointer_type: Option<PointerType>,
        ticks: Vec<Tick<PointerAction<Element>>>,
    },
    Wheel(Vec<Tick<ScrollAction<Element>>>),
}

pub(crate) enum Tick<Action> {
    // https://w3c.github.io/webdriver/#dfn-dispatch-a-pause-action
    Pause(Option<Duration>),
    Action(Action),
}

pub(crate) enum KeyAction {
    Down(String),
    Up(String),
}

pub(crate) enum PointerAction<Element> {
    Down {
        button: u32,
        props: PointerActionProps,
    },
    Up {
        button: u32,
        props: PointerActionProps,
    },
    Move {
        origin: PointerOrigin<Element>,
        offset: [f64; 2],
        duration: Option<Duration>,
        props: PointerActionProps,
    },
    Cancel,
}

pub(crate) enum PointerOrigin<Element> {
    Viewport,
    Pointer,
    Element(Element),
}

pub(crate) struct ScrollAction<Element> {
    pub(crate) origin: WheelOrigin<Element>,
    pub(crate) offset: [f64; 2],
    pub(crate) delta: [f64; 2],
    pub(crate) duration: Option<Duration>,
}

pub(crate) enum WheelOrigin<Element> {
    Viewport,
    Element(Element),
}

#[expect(
    clippy::cast_precision_loss,
    reason = "js-int and js-uint only hold integers an f64 represents exactly"
)]
pub(crate) fn number(integer: impl Into<i128>) -> f64 {
    integer.into() as f64
}

pub(crate) fn duration(millis: JsUint) -> Duration {
    Duration::from_millis(millis.get())
}

// https://w3c.github.io/uievents/#dom-mouseevent-button — WebDriver sets no upper limit; real buttons are small, so a huge number saturates.
pub(crate) fn button(button: JsUint) -> u32 {
    u32::try_from(button.get()).unwrap_or(u32::MAX)
}

impl<Action> Tick<Action> {
    fn try_map<Mapped, Error>(
        self,
        map: impl FnOnce(Action) -> Result<Mapped, Error>,
    ) -> Result<Tick<Mapped>, Error> {
        match self {
            Self::Pause(duration) => Ok(Tick::Pause(duration)),
            Self::Action(action) => map(action).map(Tick::Action),
        }
    }
}

impl<Element> PointerAction<Element> {
    fn try_map_element<Mapped, Error>(
        self,
        map: &impl Fn(Element) -> Result<Mapped, Error>,
    ) -> Result<PointerAction<Mapped>, Error> {
        Ok(match self {
            Self::Down { button, props } => PointerAction::Down { button, props },
            Self::Up { button, props } => PointerAction::Up { button, props },
            Self::Cancel => PointerAction::Cancel,
            Self::Move {
                origin,
                offset,
                duration,
                props,
            } => PointerAction::Move {
                origin: match origin {
                    PointerOrigin::Viewport => PointerOrigin::Viewport,
                    PointerOrigin::Pointer => PointerOrigin::Pointer,
                    PointerOrigin::Element(element) => PointerOrigin::Element(map(element)?),
                },
                offset,
                duration,
                props,
            },
        })
    }
}

impl<Element> ScrollAction<Element> {
    fn try_map_element<Mapped, Error>(
        self,
        map: &impl Fn(Element) -> Result<Mapped, Error>,
    ) -> Result<ScrollAction<Mapped>, Error> {
        Ok(ScrollAction {
            origin: match self.origin {
                WheelOrigin::Viewport => WheelOrigin::Viewport,
                WheelOrigin::Element(element) => WheelOrigin::Element(map(element)?),
            },
            offset: self.offset,
            delta: self.delta,
            duration: self.duration,
        })
    }
}

impl<Element> InputSource<Element> {
    pub(crate) fn try_map_element<Mapped, Error>(
        self,
        map: impl Fn(Element) -> Result<Mapped, Error>,
    ) -> Result<InputSource<Mapped>, Error> {
        Ok(match self {
            Self::None(ticks) => InputSource::None(ticks),
            Self::Key { id, ticks } => InputSource::Key { id, ticks },
            Self::Pointer {
                id,
                pointer_type,
                ticks,
            } => InputSource::Pointer {
                id,
                pointer_type,
                ticks: ticks
                    .into_iter()
                    .map(|tick| tick.try_map(|action| action.try_map_element(&map)))
                    .collect::<Result<_, _>>()?,
            },
            Self::Wheel(ticks) => InputSource::Wheel(
                ticks
                    .into_iter()
                    .map(|tick| tick.try_map(|action| action.try_map_element(&map)))
                    .collect::<Result<_, _>>()?,
            ),
        })
    }

    fn tick_count(&self) -> usize {
        match self {
            Self::None(ticks) => ticks.len(),
            Self::Key { ticks, .. } => ticks.len(),
            Self::Pointer { ticks, .. } => ticks.len(),
            Self::Wheel(ticks) => ticks.len(),
        }
    }

    // https://w3c.github.io/webdriver/#dfn-computing-the-tick-duration
    fn tick_duration(&self, tick: usize) -> Option<Duration> {
        match self {
            Self::None(ticks) => match ticks.get(tick)? {
                Tick::Pause(duration) => *duration,
                Tick::Action(never) => match *never {},
            },
            Self::Key { ticks, .. } => match ticks.get(tick)? {
                Tick::Pause(duration) => *duration,
                Tick::Action(_) => None,
            },
            Self::Pointer { ticks, .. } => match ticks.get(tick)? {
                Tick::Pause(duration) | Tick::Action(PointerAction::Move { duration, .. }) => {
                    *duration
                }
                Tick::Action(_) => None,
            },
            Self::Wheel(ticks) => match ticks.get(tick)? {
                Tick::Pause(duration) | Tick::Action(ScrollAction { duration, .. }) => *duration,
            },
        }
    }
}

enum PendingKind {
    PointerMove {
        id: String,
        pointer_type: Option<PointerType>,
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
    duration: Duration,
    sent_x: f64,
    sent_y: f64,
    done: bool,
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
            let [x, y] = if ratio >= 1.0 {
                *to
            } else {
                [
                    (from_x + (to_x - from_x) * ratio).round(),
                    (from_y + (to_y - from_y) * ratio).round(),
                ]
            };
            (
                InputEvent::PointerMove {
                    id: id.clone(),
                    pointer_type: pointer_type_name(*pointer_type),
                    x,
                    y,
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

fn pointer_type_name(pointer_type: Option<PointerType>) -> Option<String> {
    pointer_type.map(|pointer_type| pointer_type.as_str().to_owned())
}

async fn sleep_until(deadline: Instant) {
    if deadline > Instant::now() {
        rt::sleep_until(deadline).await;
    }
}

#[derive(Default)]
struct TickEvents {
    immediate: Vec<InputEvent>,
    moves: Vec<PendingMove>,
}

impl TickEvents {
    fn push_move(&mut self, kind: PendingKind, from: [f64; 2], duration: Duration) {
        let pending = PendingMove {
            kind,
            from,
            duration,
            sent_x: 0.0,
            sent_y: 0.0,
            done: false,
        };
        if duration.is_zero() {
            let (event, _, _) = move_step(&pending, 1.0);
            self.immediate.push(event);
        } else {
            self.moves.push(pending);
        }
    }
}

// https://w3c.github.io/webdriver/#dfn-get-coordinates-relative-to-an-origin
async fn resolve_origin(
    target: &Target<'_>,
    origin: ActionOrigin,
    offset: [f64; 2],
    pointer_id: Option<String>,
) -> Result<browser::ResolvedActionOrigin, ActionError> {
    target
        .tab
        .resolve_action_origin(target.frame, origin, offset, pointer_id)
        .await
        .map_err(ActionError::Script)?
        .map_err(ActionError::Origin)
}

async fn plan_pointer_action(
    target: &Target<'_>,
    id: &str,
    pointer_type: Option<PointerType>,
    action: &PointerAction<ActionElementRef>,
    tick_duration: Duration,
    events: &mut TickEvents,
) -> Result<(), ActionError> {
    match action {
        PointerAction::Down { button, props } => events.immediate.push(InputEvent::PointerDown {
            id: id.to_owned(),
            pointer_type: pointer_type_name(pointer_type),
            button: *button,
            at: None,
            click_count: None,
            props: props.clone(),
        }),
        PointerAction::Up { button, props } => events.immediate.push(InputEvent::PointerUp {
            id: id.to_owned(),
            pointer_type: pointer_type_name(pointer_type),
            button: *button,
            at: None,
            click_count: None,
            props: props.clone(),
        }),
        PointerAction::Cancel => events.immediate.push(InputEvent::PointerCancel {
            id: id.to_owned(),
            pointer_type: pointer_type_name(pointer_type),
        }),
        PointerAction::Move {
            origin,
            offset,
            duration,
            props,
        } => {
            let origin = match origin {
                PointerOrigin::Viewport => ActionOrigin::Viewport,
                PointerOrigin::Pointer => ActionOrigin::Pointer { id: id.to_owned() },
                PointerOrigin::Element(element) => ActionOrigin::Element(element.clone()),
            };
            let resolved = resolve_origin(target, origin, *offset, Some(id.to_owned())).await?;
            events.push_move(
                PendingKind::PointerMove {
                    id: id.to_owned(),
                    pointer_type,
                    to: resolved.target,
                    props: props.clone(),
                },
                resolved.from,
                duration.unwrap_or(tick_duration),
            );
        }
    }
    Ok(())
}

// https://w3c.github.io/webdriver/#dfn-dispatch-a-scroll-action
async fn plan_scroll_action(
    target: &Target<'_>,
    action: &ScrollAction<ActionElementRef>,
    tick_duration: Duration,
    events: &mut TickEvents,
) -> Result<(), ActionError> {
    let origin = match &action.origin {
        WheelOrigin::Viewport => ActionOrigin::Viewport,
        WheelOrigin::Element(element) => ActionOrigin::Element(element.clone()),
    };
    let resolved = resolve_origin(target, origin, action.offset, None).await?;
    let [x, y] = resolved.target;
    let [delta_x, delta_y] = action.delta;
    events.push_move(
        PendingKind::WheelScroll {
            x,
            y,
            delta_x,
            delta_y,
        },
        resolved.target,
        action.duration.unwrap_or(tick_duration),
    );
    Ok(())
}

// https://w3c.github.io/webdriver/#dfn-dispatch-tick-actions
async fn dispatch_tick(
    target: &Target<'_>,
    sources: &[InputSource<ActionElementRef>],
    tick: usize,
) -> Result<(), ActionError> {
    let duration = sources
        .iter()
        .filter_map(|source| source.tick_duration(tick))
        .max()
        .unwrap_or_default();
    let started = Instant::now();
    let mut events = TickEvents::default();
    for source in sources {
        match source {
            InputSource::None(_) => {}
            InputSource::Key { id, ticks } => {
                if let Some(Tick::Action(action)) = ticks.get(tick) {
                    events.immediate.push(key_event(id, action));
                }
            }
            InputSource::Pointer {
                id,
                pointer_type,
                ticks,
            } => {
                if let Some(Tick::Action(action)) = ticks.get(tick) {
                    plan_pointer_action(target, id, *pointer_type, action, duration, &mut events)
                        .await?;
                }
            }
            InputSource::Wheel(ticks) => {
                if let Some(Tick::Action(action)) = ticks.get(tick) {
                    plan_scroll_action(target, action, duration, &mut events).await?;
                }
            }
        }
    }
    if !events.immediate.is_empty() {
        target
            .tab
            .dispatch_input(target.frame, events.immediate, target.timeout)
            .await
            .map_err(ActionError::Script)?;
    }
    step_moves(target, events.moves, started).await?;
    sleep_until(started + duration).await;
    Ok(())
}

fn key_event(id: &str, action: &KeyAction) -> InputEvent {
    match action {
        KeyAction::Down(value) => InputEvent::KeyDown {
            id: id.to_owned(),
            value: value.clone(),
            modifiers: Modifiers::empty(),
        },
        KeyAction::Up(value) => InputEvent::KeyUp {
            id: id.to_owned(),
            value: value.clone(),
            modifiers: Modifiers::empty(),
        },
    }
}

// https://w3c.github.io/webdriver/#dfn-perform-a-pointer-move
async fn step_moves(
    target: &Target<'_>,
    mut moves: Vec<PendingMove>,
    started: Instant,
) -> Result<(), ActionError> {
    let Some(longest) = moves.iter().map(|pending| pending.duration).max() else {
        return Ok(());
    };
    let steps = longest
        .div_duration_f64(MOVE_STEP)
        .ceil()
        .clamp(1.0, MAX_MOVE_STEPS);
    let steps = dom::number::saturating_u32(steps);
    for index in 1..=steps {
        sleep_until(started + longest * index / steps).await;
        let elapsed = started.elapsed();
        let mut finished = true;
        let mut batch = Vec::with_capacity(moves.len());
        for pending in &mut moves {
            if pending.done {
                continue;
            }
            let ratio = elapsed.div_duration_f64(pending.duration).min(1.0);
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
    sources: &[InputSource<ActionElementRef>],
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
        .map(InputSource::tick_count)
        .max()
        .unwrap_or_default();
    for tick in 0..ticks {
        dispatch_tick(target, sources, tick).await?;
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
