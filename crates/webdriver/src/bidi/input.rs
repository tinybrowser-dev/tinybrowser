// https://w3c.github.io/webdriver-bidi/#module-input

use crate::bidi::protocol::encode;
use std::sync::Arc;
use std::time::Duration;

use bidi_protocol::EventMethod as _;
use bidi_protocol::input::{
    FileDialogInfo, KeySourceAction, Origin, PerformActionsParameters, ReleaseActionsParameters,
    SetFilesParameters, SourceActions, WheelSourceAction,
};
use bidi_protocol::{EmptyResult, ErrorCode};
use browser::{ActionElementRef, ActionOriginError, RemoteValue};
use serde_json::{Map, Value, json};
use unicode_segmentation::UnicodeSegmentation;

use crate::actions::{self, ActionError};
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

// https://w3c.github.io/webdriver/#processing-actions
fn normalize_action_sources(
    actions: &[SourceActions],
    context: &str,
) -> Result<Vec<Value>, BidiError> {
    for source in actions {
        match source {
            SourceActions::KeySourceActions(key) => {
                for action in &key.actions {
                    let value = match action {
                        KeySourceAction::PauseAction(_) => continue,
                        KeySourceAction::KeyDownAction(action) => &action.value,
                        KeySourceAction::KeyUpAction(action) => &action.value,
                    };
                    if value.graphemes(true).count() != 1 {
                        return Err(BidiError::invalid_argument(
                            "key action value must be a single character",
                        ));
                    }
                }
            }
            SourceActions::WheelSourceActions(wheel) => {
                for action in &wheel.actions {
                    if let WheelSourceAction::WheelScrollAction(scroll) = action
                        && matches!(scroll.origin, Some(Origin::Pointer))
                    {
                        return Err(BidiError::invalid_argument("invalid origin: pointer"));
                    }
                }
            }
            SourceActions::NoneSourceActions(_) | SourceActions::PointerSourceActions(_) => {}
        }
    }
    let mut normalized = Vec::with_capacity(actions.len());
    for source in actions {
        let mut value = bidi_protocol::ToValue::to_value(source);
        if let Some(items) = value.get_mut("actions").and_then(Value::as_array_mut) {
            for item in items {
                rewrite_element_origin(item, context);
            }
        }
        normalized.push(value);
    }
    Ok(normalized)
}

fn rewrite_element_origin(item: &mut Value, context: &str) {
    let Some(shared_id) = item
        .get("origin")
        .and_then(|origin| origin.get("element"))
        .and_then(|element| element.get("sharedId"))
        .and_then(Value::as_str)
    else {
        return;
    };
    let element = ActionElementRef::BidiShared {
        shared_id: shared_id.to_owned(),
        context: context.to_owned(),
    };
    if let Ok(value) = serde_json::to_value(element) {
        item["origin"] = value;
    }
}

// https://w3c.github.io/webdriver-bidi/#command-input-performActions
pub(crate) async fn perform_actions(
    state: &Arc<BidiState>,
    params: PerformActionsParameters,
) -> BidiResult<EmptyResult> {
    let (tab, frame) = resolve_context(state, &params.context.0).await?;
    let context = format_context_id(tab.id(), frame);
    let normalized = normalize_action_sources(&params.actions, &context)?;
    let queues = Arc::clone(&state.sessions.lock().await.action_queues);
    let target = actions::Target {
        tab: &tab,
        frame,
        timeout: Some(SCRIPT_TIMEOUT),
    };
    match actions::perform(&target, &normalized, &queues).await {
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
