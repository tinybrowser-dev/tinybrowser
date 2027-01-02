// https://w3c.github.io/webdriver-bidi/#module-input

use crate::bidi::protocol::encode;
use std::sync::Arc;
use std::time::Duration;

use bidi_protocol::EventMethod as _;
use bidi_protocol::input::{
    ElementOrigin, FileDialogInfo, KeySourceAction, Origin, PauseAction, PerformActionsParameters,
    PointerDownActionAltitudeAngle, PointerDownActionAzimuthAngle, PointerDownActionPressure,
    PointerDownActionTangentialPressure, PointerMoveActionAltitudeAngle,
    PointerMoveActionAzimuthAngle, PointerMoveActionPressure, PointerMoveActionTangentialPressure,
    PointerSourceAction, ReleaseActionsParameters, SetFilesParameters, SourceActions,
    WheelSourceAction,
};
use bidi_protocol::{EmptyResult, ErrorCode};
use browser::{ActionElementRef, ActionOriginError, Modifiers, PointerActionProps, RemoteValue};
use serde_json::{Map, Value, json};
use unicode_segmentation::UnicodeSegmentation;

use crate::actions::{
    self, ActionError, InputSource, KeyAction, PointerAction, PointerOrigin, ScrollAction, Tick,
    WheelOrigin,
};
use crate::bidi::BidiState;
use crate::bidi::browsing_context::resolve_context;
use crate::bidi::protocol::{
    BidiError, BidiResult, browsing_context_id, runtime_js, user_context_id,
};
use crate::session::format_context_id;

// https://w3c.github.io/webdriver-bidi/#module-input
pub(crate) async fn dispatch(
    state: &Arc<BidiState>,
    command: bidi_protocol::input::Command,
) -> BidiResult<Value> {
    match command {
        bidi_protocol::input::Command::PerformActions(params) => {
            encode(perform_actions(state, params).await)
        }
        bidi_protocol::input::Command::ReleaseActions(params) => {
            encode(release_actions(state, &params).await)
        }
        bidi_protocol::input::Command::SetFiles(params) => encode(set_files(state, params).await),
    }
}

const SCRIPT_TIMEOUT: Duration = Duration::from_secs(30);
const RELEASE_TIMEOUT: Duration = Duration::from_secs(10);

// https://w3c.github.io/webdriver/#dfn-process-an-input-source-action-sequence
fn input_source(
    source: SourceActions,
    context: &str,
) -> Result<InputSource<ActionElementRef>, BidiError> {
    Ok(match source {
        SourceActions::NoneSourceActions(none) => InputSource::None(
            none.actions
                .into_iter()
                .map(|pause| Tick::Pause(pause.duration.map(actions::duration)))
                .collect(),
        ),
        SourceActions::KeySourceActions(key) => InputSource::Key {
            id: key.id,
            ticks: key
                .actions
                .into_iter()
                .map(key_tick)
                .collect::<Result<_, _>>()?,
        },
        SourceActions::PointerSourceActions(pointer) => InputSource::Pointer {
            id: pointer.id,
            pointer_type: pointer
                .parameters
                .and_then(|parameters| parameters.pointer_type),
            ticks: pointer
                .actions
                .into_iter()
                .map(|action| pointer_tick(action, context))
                .collect(),
        },
        SourceActions::WheelSourceActions(wheel) => InputSource::Wheel(
            wheel
                .actions
                .into_iter()
                .map(|action| wheel_tick(action, context))
                .collect::<Result<_, _>>()?,
        ),
    })
}

fn pause<Action>(pause: &PauseAction) -> Tick<Action> {
    Tick::Pause(pause.duration.map(actions::duration))
}

fn key_tick(action: KeySourceAction) -> Result<Tick<KeyAction>, BidiError> {
    let (action, value): (fn(String) -> KeyAction, String) = match action {
        KeySourceAction::PauseAction(action) => return Ok(pause(&action)),
        KeySourceAction::KeyDownAction(action) => (KeyAction::Down, action.value),
        KeySourceAction::KeyUpAction(action) => (KeyAction::Up, action.value),
    };
    if value.graphemes(true).count() != 1 {
        return Err(BidiError::invalid_argument(
            "key action value must be a single character",
        ));
    }
    Ok(Tick::Action(action(value)))
}

fn pointer_tick(
    action: PointerSourceAction,
    context: &str,
) -> Tick<PointerAction<ActionElementRef>> {
    Tick::Action(match action {
        PointerSourceAction::PauseAction(action) => return pause(&action),
        PointerSourceAction::PointerDownAction(down) => PointerAction::Down {
            button: actions::button(down.button),
            props: PointerActionProps {
                width: down.width.map(|width| actions::number(width.get())),
                height: down.height.map(|height| actions::number(height.get())),
                pressure: down.pressure.map(PointerDownActionPressure::get),
                tangential_pressure: down
                    .tangential_pressure
                    .map(PointerDownActionTangentialPressure::get),
                twist: down.twist.map(|twist| actions::number(twist.get())),
                tilt_x: None,
                tilt_y: None,
                altitude_angle: down.altitude_angle.map(PointerDownActionAltitudeAngle::get),
                azimuth_angle: down.azimuth_angle.map(PointerDownActionAzimuthAngle::get),
                modifiers: Modifiers::empty(),
            },
        },
        PointerSourceAction::PointerUpAction(up) => PointerAction::Up {
            button: actions::button(up.button),
            props: PointerActionProps::default(),
        },
        PointerSourceAction::PointerMoveAction(moved) => PointerAction::Move {
            origin: match moved.origin {
                None | Some(Origin::Viewport) => PointerOrigin::Viewport,
                Some(Origin::Pointer) => PointerOrigin::Pointer,
                Some(Origin::ElementOrigin(origin)) => {
                    PointerOrigin::Element(element_ref(origin, context))
                }
            },
            offset: [moved.x, moved.y],
            duration: moved.duration.map(actions::duration),
            props: PointerActionProps {
                width: moved.width.map(|width| actions::number(width.get())),
                height: moved.height.map(|height| actions::number(height.get())),
                pressure: moved.pressure.map(PointerMoveActionPressure::get),
                tangential_pressure: moved
                    .tangential_pressure
                    .map(PointerMoveActionTangentialPressure::get),
                twist: moved.twist.map(|twist| actions::number(twist.get())),
                tilt_x: None,
                tilt_y: None,
                altitude_angle: moved
                    .altitude_angle
                    .map(PointerMoveActionAltitudeAngle::get),
                azimuth_angle: moved.azimuth_angle.map(PointerMoveActionAzimuthAngle::get),
                modifiers: Modifiers::empty(),
            },
        },
    })
}

fn wheel_tick(
    action: WheelSourceAction,
    context: &str,
) -> Result<Tick<ScrollAction<ActionElementRef>>, BidiError> {
    let scroll = match action {
        WheelSourceAction::PauseAction(action) => return Ok(pause(&action)),
        WheelSourceAction::WheelScrollAction(scroll) => scroll,
    };
    Ok(Tick::Action(ScrollAction {
        origin: match scroll.origin {
            None | Some(Origin::Viewport) => WheelOrigin::Viewport,
            Some(Origin::Pointer) => {
                return Err(BidiError::invalid_argument("invalid origin: pointer"));
            }
            Some(Origin::ElementOrigin(origin)) => {
                WheelOrigin::Element(element_ref(origin, context))
            }
        },
        offset: [scroll.x, scroll.y].map(|value| actions::number(value.get())),
        delta: [scroll.delta_x, scroll.delta_y].map(|value| actions::number(value.get())),
        duration: scroll.duration.map(actions::duration),
    }))
}

fn element_ref(origin: ElementOrigin, context: &str) -> ActionElementRef {
    ActionElementRef::BidiShared {
        shared_id: origin.element.shared_id.0,
        context: context.to_owned(),
    }
}

// https://w3c.github.io/webdriver-bidi/#command-input-performActions
pub(crate) async fn perform_actions(
    state: &Arc<BidiState>,
    params: PerformActionsParameters,
) -> BidiResult<EmptyResult> {
    let (tab, frame) = resolve_context(state, &params.context.0).await?;
    let context = format_context_id(tab.id(), frame);
    let sources = params
        .actions
        .into_iter()
        .map(|source| input_source(source, &context))
        .collect::<Result<Vec<_>, _>>()?;
    let queues = Arc::clone(&state.sessions.lock().await.action_queues);
    let target = actions::Target {
        tab: &tab,
        frame,
        timeout: Some(SCRIPT_TIMEOUT),
    };
    match actions::perform(&target, &sources, &queues).await {
        Ok(()) => Ok(EmptyResult::default()),
        Err(err) => Err(action_error(state, &params.context.0, err).await),
    }
}

async fn action_error(state: &Arc<BidiState>, ctx: &str, err: ActionError) -> BidiError {
    match err {
        ActionError::Origin(ActionOriginError::NoSuchNode | ActionOriginError::Stale) => {
            BidiError::no_such_node("action origin element not found")
        }
        ActionError::Origin(ActionOriginError::NoSuchElement) => {
            BidiError::no_such_element("action origin is not an element")
        }
        ActionError::Origin(ActionOriginError::MoveTargetOutOfBounds) => {
            BidiError::move_target_out_of_bounds("move target is outside viewport")
        }
        ActionError::Script(err) => match resolve_context(state, ctx).await {
            Ok(_) => BidiError::invalid_argument(err.to_string()),
            Err(err) => err,
        },
    }
}

// https://w3c.github.io/webdriver-bidi/#command-input-releaseActions
pub(crate) async fn release_actions(
    state: &Arc<BidiState>,
    params: &ReleaseActionsParameters,
) -> BidiResult<EmptyResult> {
    let (tab, frame) = resolve_context(state, &params.context.0).await?;
    let queues = Arc::clone(&state.sessions.lock().await.action_queues);
    let target = actions::Target {
        tab: &tab,
        frame,
        timeout: Some(RELEASE_TIMEOUT),
    };
    match actions::release(&target, &queues).await {
        Ok(()) => Ok(EmptyResult::default()),
        Err(err) => Err(action_error(state, &params.context.0, err).await),
    }
}

// https://w3c.github.io/webdriver-bidi/#command-input-setFiles
pub(crate) async fn set_files(
    state: &Arc<BidiState>,
    params: SetFilesParameters,
) -> BidiResult<EmptyResult> {
    let shared_id = params.element.shared_id.0.clone();
    let (tab, frame) = resolve_context(state, &params.context.0).await?;
    let uploads = state.sessions.lock().await.uploads();
    let uploaded = uploads
        .read(params.files)
        .await
        .map_err(|msg| BidiError::new(ErrorCode::UnableToSetFileInput, msg))?;
    let uploaded_json =
        serde_json::to_string(&Value::Array(uploaded)).unwrap_or_else(|_| "[]".to_owned());
    let runtime = runtime_js();
    let script = format!(
        "(() => {{ {runtime}\n\
         const el = __tbBidi.nodeForSharedId({}, {});\n\
         if (!el) return 'no_such_node';\n\
         if (el.nodeType !== 1) return 'no_such_element';\n\
         if (!el.tagName || el.tagName.toUpperCase() !== 'INPUT' || el.type !== 'file') return 'unable';\n\
         if (el.disabled) return 'unable';\n\
         const files = {uploaded_json};\n\
         if (files.length > 1 && !el.multiple) return 'unable';\n\
         return host.__tbWebDriverUpload(el, files, false, false) === 'ok' ? 'ok' : 'unable';\n\
         }})()",
        json!(shared_id),
        json!(format_context_id(tab.id(), frame)),
    );
    match tab
        .execute_script(browser::ExecuteScriptOptions {
            target: browser::ExecutionTarget::Frame(frame),
            source: browser::ScriptSource::BrowserStrict(&script),
            timeout: Some(Duration::from_secs(10)),
        })
        .await
    {
        Ok(RemoteValue::String(s)) if s == "ok" => Ok(EmptyResult::default()),
        Ok(RemoteValue::String(s)) if s == "no_such_node" => {
            Err(BidiError::no_such_node("element not found"))
        }
        Ok(RemoteValue::String(s)) if s == "no_such_element" => {
            Err(BidiError::no_such_element("node is not an element"))
        }
        Ok(_) => Err(BidiError::new(
            ErrorCode::UnableToSetFileInput,
            "element is not a settable file input",
        )),
        Err(err) => Err(BidiError::unknown_error(err.to_string())),
    }
}

pub(crate) struct FileDialog {
    pub(crate) tab_id: browser::TabId,
    pub(crate) frame: browser::FrameId,
    pub(crate) picker: u64,
    pub(crate) multiple: bool,
}

// https://w3c.github.io/webdriver-bidi/#webdriver-bidi-file-dialog-opened
pub(crate) async fn emit_file_dialog_opened(
    state: &Arc<BidiState>,
    tab: &browser::TabHandle,
    dialog: FileDialog,
) {
    let user_context = tab.user_context().clone();
    if !state.subscriptions.lock().await.matches(
        bidi_protocol::input::FileDialogOpened::METHOD,
        Some(dialog.tab_id),
        Some(&user_context),
    ) {
        return;
    }
    let context = format_context_id(dialog.tab_id, dialog.frame);
    // https://w3c.github.io/webdriver-bidi/#get-shared-id-for-a-node
    let runtime = runtime_js();
    let script = format!(
        "(() => {{ {runtime}\n\
         const el = host.__tbFilePickerElement({});\n\
         return el ? __tbBidi.sharedIdFor(el, {}) : null;\n\
         }})()",
        dialog.picker,
        json!(context),
    );
    let shared_id = tab
        .execute_script(browser::ExecuteScriptOptions {
            target: browser::ExecutionTarget::Frame(dialog.frame),
            source: browser::ScriptSource::BrowserStrict(&script),
            timeout: Some(Duration::from_secs(10)),
        })
        .await
        .ok()
        .and_then(into_shared_id);
    let params = FileDialogInfo {
        context: browsing_context_id(dialog.tab_id, dialog.frame),
        user_context: Some(user_context_id(&user_context)),
        element: shared_id.map(|shared_id| bidi_protocol::script::SharedReference {
            shared_id: bidi_protocol::script::SharedId(shared_id),
            handle: None,
            extensible: Map::new(),
        }),
        multiple: dialog.multiple,
    };
    state
        .emit_with_context::<bidi_protocol::input::FileDialogOpened>(
            Some(dialog.tab_id),
            Some(&user_context),
            &params,
        )
        .await;
}

fn into_shared_id(value: RemoteValue) -> Option<String> {
    match value {
        RemoteValue::String(id) => Some(id),
        RemoteValue::Undefined
        | RemoteValue::Null
        | RemoteValue::Bool(_)
        | RemoteValue::Number(_)
        | RemoteValue::List(_)
        | RemoteValue::Map(_)
        | RemoteValue::Node(_) => None,
    }
}
