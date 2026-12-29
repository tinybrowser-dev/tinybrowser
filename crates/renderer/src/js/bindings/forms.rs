// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#constructing-form-data-set
// https://html.spec.whatwg.org/multipage/input.html#concept-fe-value
// https://html.spec.whatwg.org/multipage/form-elements.html#concept-option-selectedness

use super::{events, focus, host_node_id, owning_world, world, world_for_node, wrap_node};
use crate::dom::forms::{self, PendingEntry, encode_form_bytes, urlencode_form};
use crate::dom::input::{
    InputType, NumberBufferState, format_value_as_date, format_value_as_number,
    format_value_in_units, number_buffer_state, step_mismatch, value_as_date, value_as_number,
    value_in_units,
};
use crate::dom::tree::{NodeId, is_html_element};
use crate::js::World;
use crate::js::world::EventTargetKey;
use rquickjs::prelude::Opt;
use rquickjs::{
    Array, Ctx, Exception, Function, IntoJs, Object, Persistent, Result, TypedArray, Value,
};
use std::cell::RefCell;
use std::rc::Rc;

fn optional<'js, T: IntoJs<'js>>(value: Option<T>, ctx: &Ctx<'js>) -> Result<Value<'js>> {
    match value {
        Some(value) => value.into_js(ctx),
        None => Ok(Value::new_null(ctx.clone())),
    }
}

pub(super) fn install(_ctx: &Ctx<'_>, globals: &Object<'_>) -> Result<()> {
    crate::js::host_fn::register_host_fns!(
        globals,
        globals.ctx(),
        [
            ("__tbFormEntries", 1, wrap_form_entries),
            ("__tbFormNavigate", 6, wrap_form_navigate),
            (
                "__tbCancelPlannedNavigation",
                1,
                wrap_cancel_planned_navigation
            ),
            ("__tbFormPlan", 1, wrap_form_plan),
            ("__tbSetInputFiles", 2, wrap_set_input_files),
            ("__tbInputFileList", 1, wrap_input_file_list),
            ("__tbInputFileObjects", 1, wrap_input_file_objects),
            ("__tbEncodeFormBytes", 2, wrap_encode_form_bytes_js),
            ("__tbUrlEncodeForm", 2, wrap_urlencode),
            (
                "__tbSetOptionSelectedness",
                2,
                wrap_store_option_selectedness
            ),
            ("__tbFormCanSubmit", 1, wrap_form_can_submit),
            ("__tbResetForm", 1, wrap_reset_form_js),
            ("__tbFireSubmitEvent", 2, wrap_fire_submit_event_js),
            ("__tbSameOriginWithTop", 0, wrap_same_origin_with_top),
            ("__tbParseFloat", 1, wrap_parse_float),
            (
                "__tbParseNonNegativeInteger",
                1,
                wrap_parse_non_negative_integer_js
            ),
            ("__tbValueInUnits", 2, wrap_value_in_units_js),
            ("__tbValueAsNumber", 2, wrap_value_as_number_js),
            ("__tbValueAsDate", 2, wrap_value_as_date_js),
            ("__tbFormatValueInUnits", 2, wrap_format_value_in_units_js),
            ("__tbFormatValueAsNumber", 2, wrap_format_value_as_number_js),
            ("__tbFormatValueAsDate", 2, wrap_format_value_as_date_js),
            ("__tbStepMismatch", 1, wrap_step_mismatch_js),
            ("__tbDecimalScale", 1, wrap_decimal_scale_js),
            ("__tbDefaultStep", 1, wrap_default_step_js),
            ("__tbNumberBufferState", 1, wrap_number_buffer_state_js),
        ],
    );
    install_control_state(globals)?;
    Ok(())
}

fn install_control_state(globals: &Object<'_>) -> Result<()> {
    crate::js::host_fn::register_host_fns!(
        globals,
        globals.ctx(),
        [
            ("__tbUserEdited", 1, wrap_user_edited),
            ("__tbIsActuallyDisabled", 1, wrap_is_actually_disabled),
            ("__tbMarkUserEdited", 1, wrap_mark_user_edited),
            ("__tbCommitChange", 1, wrap_commit_change),
            ("__tbGraphemeBoundary", 3, wrap_grapheme_boundary),
            ("__tbBadInput", 1, wrap_bad_input),
            ("__tbSetBadInput", 2, wrap_set_bad_input),
            ("__tbCustomValidity", 1, wrap_custom_validity),
            ("__tbSetCustomValidity", 2, wrap_set_custom_validity),
            ("__tbNumberBuffer", 1, wrap_number_buffer),
            ("__tbSetNumberBuffer", 2, wrap_set_number_buffer),
            ("__tbCaret", 1, wrap_caret),
            (
                "__tbRevealTextControlCaret",
                1,
                wrap_reveal_text_control_caret
            ),
            ("__tbRevealRangeCaret", 2, wrap_reveal_range_caret),
            ("__tbSetCaret", 2, wrap_set_caret),
            ("__tbOutputValueMode", 1, wrap_output_value_mode),
            ("__tbSetOutputValueMode", 2, wrap_set_output_value_mode),
            ("__tbOutputDefaultValue", 1, wrap_output_default_value),
            (
                "__tbSetOutputDefaultValue",
                2,
                wrap_set_output_default_value
            ),
        ],
    );
    Ok(())
}

fn control_of<'js>(ctx: &Ctx<'js>, element: &Value<'js>) -> Option<(NodeId, Rc<RefCell<World>>)> {
    let node = host_node_id(ctx, element)?;
    let world = owning_world(ctx, node)?;
    Some((node, world))
}

fn is_actually_disabled<'js>(ctx: Ctx<'js>, element: Value<'js>) -> bool {
    control_of(&ctx, &element).is_some_and(|(node, world)| {
        world
            .borrow()
            .document(node)
            .is_some_and(|parsed| parsed.base().actually_disabled(node))
    })
}

fn user_edited<'js>(ctx: Ctx<'js>, element: Value<'js>) -> bool {
    control_of(&ctx, &element).is_some_and(|(node, world)| {
        world
            .borrow()
            .with_control_state(node, |control| control.user_edited)
            .unwrap_or(false)
    })
}

fn text_value(world: &World, node: NodeId) -> Option<String> {
    let parsed = world.document(node)?;
    let base = parsed.base();
    let element = base.get_node(node)?.data.downcast_element()?;
    Some(
        if element.name.local == markup5ever::local_name!("textarea") {
            crate::dom::forms::textarea_api_value(base, node)
        } else {
            crate::dom::input::current_value(parsed.view(), node)
        },
    )
}

fn mark_user_edited<'js>(ctx: Ctx<'js>, element: Value<'js>) {
    if let Some((node, world)) = control_of(&ctx, &element) {
        let world = world.borrow();
        let Some(value) = text_value(&world, node) else {
            return;
        };
        world.with_control_mut(node, |control| {
            control.user_edited = true;
            control.value_before_user_edit.get_or_insert(value);
        });
    }
}

// https://unicode.org/reports/tr29/#Grapheme_Cluster_Boundaries
fn grapheme_boundary(text: rquickjs::String<'_>, offset: u32, forward: bool) -> Result<u32> {
    let text = text.to_utf16()?;
    let index = if forward {
        offset
    } else {
        offset.saturating_sub(1)
    };
    let cluster = crate::dom::grapheme::cluster_at_utf16(&text, index as usize);
    let boundary = if forward { cluster.end } else { cluster.start };
    Ok(u32::try_from(boundary).unwrap_or(u32::MAX))
}

// https://html.spec.whatwg.org/multipage/input.html#common-input-element-events — like Chromium and Firefox, a commit compares against the value before the first uncommitted user edit
pub(crate) fn commit_user_change(ctx: &Ctx<'_>, node: NodeId) -> Result<()> {
    let Some(world) = owning_world(ctx, node) else {
        return Ok(());
    };
    let changed = {
        let world = world.borrow();
        let before = world.with_control_mut(node, |control| control.value_before_user_edit.take());
        before.is_some_and(|before| text_value(&world, node).is_some_and(|value| value != before))
    };
    if changed {
        events::fire_trusted(ctx, EventTargetKey::Node(node), "change", true, false)?;
    }
    Ok(())
}

fn commit_change<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<()> {
    match host_node_id(&ctx, &element) {
        Some(node) => commit_user_change(&ctx, node),
        None => Ok(()),
    }
}

fn bad_input<'js>(ctx: Ctx<'js>, element: Value<'js>) -> bool {
    control_of(&ctx, &element).is_some_and(|(node, world)| {
        world
            .borrow()
            .with_control_state(node, |control| control.bad_input)
            .unwrap_or(false)
    })
}

fn set_bad_input<'js>(ctx: Ctx<'js>, element: Value<'js>, value: bool) {
    if let Some((node, world)) = control_of(&ctx, &element) {
        world.borrow().with_control_mut(node, |control| {
            control.bad_input = value;
        });
    }
}

fn custom_validity<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<Value<'js>> {
    let units = control_of(&ctx, &element)
        .and_then(|(node, world)| {
            world
                .borrow()
                .with_control_state(node, |control| control.custom_validity.clone())
        })
        .unwrap_or_default();
    Ok(rquickjs::String::from_utf16(ctx, &units)?.into_value())
}

fn set_custom_validity<'js>(ctx: Ctx<'js>, element: Value<'js>, message: rquickjs::String<'js>) {
    let Ok(units) = message.to_utf16() else {
        return;
    };
    let mut normalized = Vec::with_capacity(units.len());
    let mut index = 0;
    while index < units.len() {
        if units[index] == u16::from(b'\r') {
            normalized.push(u16::from(b'\n'));
            if units.get(index + 1) == Some(&u16::from(b'\n')) {
                index += 1;
            }
        } else {
            normalized.push(units[index]);
        }
        index += 1;
    }
    if let Some((node, world)) = control_of(&ctx, &element) {
        world.borrow().with_control_mut(node, |control| {
            control.custom_validity = normalized;
        });
    }
}

fn number_buffer<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<Value<'js>> {
    let buffer = control_of(&ctx, &element).and_then(|(node, world)| {
        world
            .borrow()
            .with_control_state(node, |control| control.number_buffer.clone())
            .flatten()
    });
    optional(buffer, &ctx)
}

fn set_number_buffer<'js>(ctx: Ctx<'js>, element: Value<'js>, value: String) {
    if let Some((node, world)) = control_of(&ctx, &element) {
        world.borrow().with_control_mut(node, |control| {
            control.number_buffer = Some(value);
        });
    }
}

fn caret<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<Value<'js>> {
    let caret = control_of(&ctx, &element).and_then(|(node, world)| {
        world
            .borrow()
            .with_control_state(node, |control| control.caret)
            .flatten()
    });
    optional(caret, &ctx)
}

fn set_caret<'js>(ctx: Ctx<'js>, element: Value<'js>, position: u32) {
    if let Some((node, world)) = control_of(&ctx, &element) {
        world.borrow().with_control_mut(node, |control| {
            control.caret = Some(position);
        });
    }
}

fn with_laid_out_document(
    ctx: &Ctx<'_>,
    node: NodeId,
    action: impl FnOnce(&mut crate::documents::ParsedMut<'_>),
) -> Result<()> {
    let Some(world) = owning_world(ctx, node) else {
        return Ok(());
    };
    {
        let world = world.borrow();
        let Some(mut parsed) = world.document_mut(node) else {
            return Ok(());
        };
        parsed
            .base_mut()
            .resolve_if_needed(world.runtime.animation_seconds());
        action(&mut parsed.view_mut());
    }
    super::node::scrolling::settle_scroll_promises(ctx)
}

fn reveal_text_control_caret<'js>(ctx: Ctx<'js>, control: Value<'js>) -> Result<()> {
    let Some(control) = host_node_id(&ctx, &control) else {
        return Ok(());
    };
    with_laid_out_document(&ctx, control, |parsed| {
        parsed.doc_mut().reveal_text_control_caret(control);
    })
}

fn reveal_range_caret<'js>(ctx: Ctx<'js>, container: Value<'js>, offset: u32) -> Result<()> {
    let Some(node) = host_node_id(&ctx, &container) else {
        return Ok(());
    };
    with_laid_out_document(&ctx, node, |parsed| {
        parsed
            .base_mut()
            .reveal_range_caret(crate::dom::range::BoundaryPoint { node, offset });
    })
}

fn output_value_mode<'js>(ctx: Ctx<'js>, element: Value<'js>) -> bool {
    control_of(&ctx, &element).is_some_and(|(node, world)| {
        world
            .borrow()
            .with_control_state(node, |control| control.output_value_mode)
            .unwrap_or(false)
    })
}

fn set_output_value_mode<'js>(ctx: Ctx<'js>, element: Value<'js>, value: bool) {
    if let Some((node, world)) = control_of(&ctx, &element) {
        world.borrow().with_control_mut(node, |control| {
            control.output_value_mode = value;
        });
    }
}

fn output_default_value<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<Value<'js>> {
    let units = control_of(&ctx, &element).and_then(|(node, world)| {
        world
            .borrow()
            .with_control_state(node, |control| control.output_default_value.clone())
            .flatten()
    });
    match units {
        Some(units) => Ok(rquickjs::String::from_utf16(ctx, &units)?.into_value()),
        None => Ok(Value::new_null(ctx)),
    }
}

fn set_output_default_value<'js>(ctx: Ctx<'js>, element: Value<'js>, value: rquickjs::String<'js>) {
    let Ok(units) = value.to_utf16() else {
        return;
    };
    if let Some((node, world)) = control_of(&ctx, &element) {
        world.borrow().with_control_mut(node, |control| {
            control.output_default_value = Some(units);
        });
    }
}

// https://encoding.spec.whatwg.org/#encode
fn encode_form_bytes_js(ctx: Ctx<'_>, text: String, label: String) -> Result<TypedArray<'_, u8>> {
    TypedArray::new(ctx, encode_form_bytes(&text, &label))
}

fn parse_float(ctx: Ctx<'_>, value: String) -> Result<Value<'_>> {
    optional(crate::dom::parse::parse_double(&value), &ctx)
}

fn parse_non_negative_integer_js(ctx: Ctx<'_>, value: String) -> Result<Value<'_>> {
    optional(crate::dom::parse::parse_non_negative_integer(&value), &ctx)
}

fn decimal_scale_js(ctx: Ctx<'_>, value: String) -> Result<Value<'_>> {
    optional(
        crate::dom::microsyntaxes::authored_decimal_scale(&value),
        &ctx,
    )
}

fn default_step_js(ctx: Ctx<'_>, type_name: String) -> Result<Value<'_>> {
    optional(
        crate::dom::input::default_step(InputType::from_attribute(Some(&type_name))),
        &ctx,
    )
}

fn input_kind(type_name: &str) -> InputType {
    InputType::from_attribute(Some(type_name))
}

fn value_in_units_js(ctx: Ctx<'_>, type_name: String, text: String) -> Result<Value<'_>> {
    optional(value_in_units(input_kind(&type_name), &text), &ctx)
}

fn value_as_number_js(ctx: Ctx<'_>, type_name: String, text: String) -> Result<Value<'_>> {
    optional(value_as_number(input_kind(&type_name), &text), &ctx)
}

fn value_as_date_js(ctx: Ctx<'_>, type_name: String, text: String) -> Result<Value<'_>> {
    optional(value_as_date(input_kind(&type_name), &text), &ctx)
}

fn format_value_in_units_js(_ctx: Ctx<'_>, type_name: String, value: f64) -> String {
    format_value_in_units(input_kind(&type_name), value)
}

fn format_value_as_number_js(_ctx: Ctx<'_>, type_name: String, number: f64) -> String {
    format_value_as_number(input_kind(&type_name), number)
}

fn format_value_as_date_js(_ctx: Ctx<'_>, type_name: String, milliseconds: f64) -> String {
    format_value_as_date(input_kind(&type_name), milliseconds)
}

fn step_mismatch_js<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<bool> {
    let Some(id) = host_node_id(&ctx, &element) else {
        return Ok(false);
    };
    let world = world(&ctx)?;
    let world = world.borrow();
    let Some(parsed) = world.document(id) else {
        return Ok(false);
    };
    Ok(step_mismatch(parsed.base(), id))
}

fn number_buffer_state_js(text: String) -> u8 {
    match number_buffer_state(&text) {
        NumberBufferState::Invalid => 0,
        NumberBufferState::Empty => 1,
        NumberBufferState::Partial => 2,
        NumberBufferState::Complete => 3,
        NumberBufferState::TrailingDot => 4,
    }
}

// https://html.spec.whatwg.org/multipage/form-elements.html#dom-select-showpicker
fn same_origin_with_top(ctx: Ctx<'_>) -> Result<bool> {
    let current = world(&ctx)?;
    let Some(frame) = current.borrow().frame() else {
        return Ok(false);
    };
    let top = current.borrow().runtime.shared.lock().tree.top_level(frame);
    if top == frame {
        return Ok(true);
    }
    let Some(top_world) = current.borrow().frame_world(top) else {
        return Ok(false);
    };
    let same = current.borrow().doc().origin == top_world.borrow().doc().origin;
    Ok(same)
}

// https://html.spec.whatwg.org/multipage/forms.html#dom-form-submit
fn form_can_submit<'js>(ctx: Ctx<'js>, form: Value<'js>) -> bool {
    let Some(node) = host_node_id(&ctx, &form) else {
        return false;
    };
    let Some(owner) = owning_world(&ctx, node) else {
        return false;
    };
    !focus::cannot_navigate(&owner.borrow(), node)
}

// https://html.spec.whatwg.org/multipage/input.html#reset-button-state-(type=reset)
fn reset_form_js<'js>(ctx: Ctx<'js>, form: Value<'js>) -> Result<()> {
    match host_node_id(&ctx, &form) {
        Some(form) => super::node::forms::reset_form(&ctx, form),
        None => Ok(()),
    }
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#form-submission-algorithm
fn fire_submit_event_js<'js>(ctx: Ctx<'js>, form: Value<'js>, event: Value<'js>) -> Result<bool> {
    let Some(form) = host_node_id(&ctx, &form) else {
        return Ok(false);
    };
    crate::js::events::dispatch_shim_event_trusted(
        &ctx,
        crate::js::world::EventTargetKey::Node(form),
        event,
    )
}

// https://encoding.spec.whatwg.org/#names-and-labels
// https://encoding.spec.whatwg.org/#concept-encoding-get
// https://html.spec.whatwg.org/multipage/form-elements.html#dom-option-option
fn store_option_selectedness<'js>(
    ctx: Ctx<'js>,
    element: Value<'js>,
    selected: bool,
) -> Result<()> {
    let Some(node) = host_node_id(&ctx, &element) else {
        return Ok(());
    };
    let world = world_for_node(&ctx, node)?;
    let world = world.borrow();
    let Some(mut parsed) = world.document_mut(node) else {
        return Ok(());
    };
    forms::set_option_selectedness(&mut parsed.view_mut(), node, selected);
    Ok(())
}

pub(super) fn form_entries<'js>(
    ctx: Ctx<'js>,
    form: Value<'js>,
    submitter: Opt<Value<'js>>,
) -> Result<Array<'js>> {
    let entries = Array::new(ctx.clone())?;
    let Some(id) = host_node_id(&ctx, &form) else {
        return Ok(entries);
    };
    let world_rc = world(&ctx)?;
    let is_form = world_rc
        .borrow()
        .document(id)
        .is_some_and(|parsed| is_html_element(parsed.base(), id, "form"));
    if !is_form {
        return Ok(entries);
    }
    let submitter = submitter.0.and_then(|value| host_node_id(&ctx, &value));
    let pending = {
        let world = world_rc.borrow();
        let Some(mut parsed) = world.document_mut(id) else {
            return Ok(entries);
        };
        crate::dom::forms::collect_pending_entries(&mut parsed.view_mut(), id, submitter)
    };
    for entry in pending {
        match entry {
            PendingEntry::Text(name, value) => {
                let index = entries.len();
                entries.set(index, name)?;
                entries.set(index + 1, value)?;
            }
            PendingEntry::Files(name, node) => {
                push_file_entries(&ctx, &entries, &world_rc, node, &name)?;
            }
            PendingEntry::Custom(name, node) => {
                push_custom_entries(&ctx, &entries, node, &name)?;
            }
        }
    }
    Ok(entries)
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#form-submission-algorithm
pub(super) fn form_plan<'js>(
    ctx: Ctx<'js>,
    form: Value<'js>,
    submitter: Opt<Value<'js>>,
) -> Result<Value<'js>> {
    let Some(id) = host_node_id(&ctx, &form) else {
        return Ok(Value::new_null(ctx));
    };
    let world = world(&ctx)?;
    let world = world.borrow();
    let Some(parsed) = world.document(id) else {
        return Ok(Value::new_null(ctx));
    };
    let submitter = submitter.0.and_then(|value| host_node_id(&ctx, &value));
    let submitter =
        submitter.filter(|submitter| world.owner_document(*submitter) == Some(parsed.id));
    let Some(plan) = parsed.base().plan_form_submission(id, submitter) else {
        return Ok(Value::new_null(ctx.clone()));
    };
    let target = crate::links::form_target(parsed.base(), id, submitter);
    let array = Array::new(ctx.clone())?;
    array.set(0, plan.action.to_string())?;
    array.set(1, plan.method.as_str())?;
    array.set(2, plan.enctype.as_str())?;
    array.set(3, target)?;
    Ok(array.into_value())
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#face-entry-construction
fn push_custom_entries<'js>(
    ctx: &Ctx<'js>,
    entries: &Array<'js>,
    node: NodeId,
    name: &str,
) -> Result<()> {
    let submission: Function = crate::js::bridge::object(ctx)?.get("__tbCustomFormEntries")?;
    let values: Array = submission.call((wrap_node(ctx, node)?, name))?;
    for value in values.iter::<Value>() {
        entries.set(entries.len(), value?)?;
    }
    Ok(())
}

// https://html.spec.whatwg.org/multipage/input.html#dom-input-files
fn push_file_entries<'js>(
    ctx: &Ctx<'js>,
    entries: &Array<'js>,
    world: &Rc<RefCell<World>>,
    node: NodeId,
    name: &str,
) -> Result<()> {
    let files: Vec<Value<'js>> = {
        let world = world.borrow();
        world.input_files(node).map_or_default(|saved| {
            saved
                .iter()
                .filter_map(|saved| saved.clone().restore(ctx).ok())
                .collect()
        })
    };
    let no_files = files.is_empty();
    for file in files {
        let at = entries.len();
        entries.set(at, name)?;
        entries.set(at + 1, file)?;
    }
    if no_files
        && let Ok(empty) = crate::js::bridge::object(ctx)?.get::<_, Value>("__tbEmptyFile")
        && let Some(function) = empty.as_function()
        && let Ok(file) = function.call::<_, Value>(())
    {
        let at = entries.len();
        entries.set(at, name)?;
        entries.set(at + 1, file)?;
    }
    Ok(())
}

// https://html.spec.whatwg.org/multipage/input.html#dom-input-files
fn input_file_list<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<Value<'js>> {
    let Some(node) = host_node_id(&ctx, &element) else {
        return Ok(Value::new_null(ctx));
    };
    let saved = world(&ctx)?
        .borrow()
        .input_file_list(node)
        .and_then(|saved| saved.restore(&ctx).ok());
    Ok(saved.unwrap_or_else(|| Value::new_null(ctx)))
}

// https://html.spec.whatwg.org/multipage/input.html#dom-input-files
fn input_file_objects<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<Array<'js>> {
    let array = Array::new(ctx.clone())?;
    let Some(node) = host_node_id(&ctx, &element) else {
        return Ok(array);
    };
    let files: Vec<Value<'js>> = {
        let world = world(&ctx)?;
        let world = world.borrow();
        world.input_files(node).map_or_default(|saved| {
            saved
                .iter()
                .filter_map(|saved| saved.clone().restore(&ctx).ok())
                .collect()
        })
    };
    for (index, file) in files.into_iter().enumerate() {
        array.set(index, file)?;
    }
    Ok(array)
}

pub(super) fn set_input_files<'js>(
    ctx: Ctx<'js>,
    element: Value<'js>,
    files: Value<'js>,
) -> Result<()> {
    let Some(node) = host_node_id(&ctx, &element) else {
        return Ok(());
    };
    let world_rc = world(&ctx)?;
    let mut stored = Vec::new();
    let mut names = Vec::new();
    if let Some(object) = files.as_object() {
        let length = object.get::<_, f64>("length").unwrap_or(0.0);
        if length.is_finite() && length > 0.0 {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "a file count is a small non-negative integer"
            )]
            let length = (length as usize).min(1024);
            for index in 0..length {
                let Ok(file) = object.get::<_, Value>(index.to_string()) else {
                    continue;
                };
                if let Some(object) = file.as_object() {
                    names.push(object.get::<_, String>("name")?);
                    stored.push(Persistent::save(&ctx, file));
                }
            }
        }
    }
    let mut world = world_rc.borrow_mut();
    world.set_input_files(node, stored);
    world.set_input_file_list(node, Persistent::save(&ctx, files.clone()));
    world.label_file_input(node, &names);
    Ok(())
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#planned-navigation — `form.submit()` keeps the earlier navigation, matching Chromium and WPT
fn cancel_planned_navigation<'js>(ctx: Ctx<'js>, form: Value<'js>) -> Result<()> {
    if let Some(form) = host_node_id(&ctx, &form) {
        world(&ctx)?.borrow_mut().cancel_planned_navigation(form);
    }
    Ok(())
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#form-submission-algorithm
// https://html.spec.whatwg.org/multipage/links.html#cannot-navigate
pub(super) fn form_navigate<'js>(
    ctx: Ctx<'js>,
    url: String,
    target: String,
    method: String,
    body: TypedArray<'js, u8>,
    content_type: Option<String>,
    form: Value<'js>,
) -> Result<()> {
    let Some(node) = host_node_id(&ctx, &form) else {
        return Ok(());
    };
    let Some(owner) = owning_world(&ctx, node) else {
        return Ok(());
    };
    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#attr-fs-method
    let method = match method.as_str() {
        "GET" => net::Method::GET,
        "POST" => net::Method::POST,
        other => {
            return Err(Exception::throw_type(
                &ctx,
                &format!("form method: {other:?} is neither GET nor POST"),
            ));
        }
    };
    if focus::cannot_navigate(&owner.borrow(), node) {
        return Ok(());
    }
    let world_rc = world(&ctx)?;
    // https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-forms-browsing-context-flag
    if world_rc
        .borrow()
        .doc()
        .sandbox
        .contains(crate::protocol::SandboxFlag::Forms)
    {
        return Ok(());
    }
    let (url, rel) = {
        let world = world_rc.borrow();
        let Some(url) = world.resolve_relative(&url) else {
            return Ok(());
        };
        let rel = world
            .document(node)
            .and_then(|parsed| {
                crate::dom::tree::attr(parsed.base(), node, "rel").map(str::to_owned)
            })
            .unwrap_or_default();
        (url, rel)
    };
    let noreferrer = rel
        .split_ascii_whitespace()
        .any(|token| token.eq_ignore_ascii_case("noreferrer"));
    let blob_severs = {
        let world = world_rc.borrow();
        crate::links::blob_severs(&world, &url)
    };
    // https://html.spec.whatwg.org/multipage/links.html#get-an-element's-noopener
    let opener = if noreferrer {
        crate::protocol::OpenerPolicy::NoReferrer
    } else if crate::links::element_noopener(&rel, &target, blob_severs) {
        crate::protocol::OpenerPolicy::NoOpener
    } else {
        crate::protocol::OpenerPolicy::Keep
    };
    let payload = crate::protocol::NavigationPayload {
        method,
        body: crate::js::bindings::buffer_source_copy(&body),
        content_type,
    };
    let referrer_policy = noreferrer.then_some(net::ReferrerPolicy::NoReferrer);
    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#form-submission-algorithm
    let replaces = {
        let owner = owner.borrow();
        (owner.doc().lifecycle == crate::js::world::DocumentLifecycle::Loading)
            .then(|| owner.frame())
            .flatten()
    };
    let _ = crate::js::world::World::open_navigable(
        &world_rc,
        crate::js::world::NavigationIntent {
            url: Some(&url),
            target: &crate::protocol::TargetName::parse(&target),
            opener,
            payload: &payload,
            referrer_policy,
            form: Some(node),
            replaces,
        },
    );
    Ok(())
}

crate::js::host_fn::host_fn!(wrap_form_entries = form_entries(ctx, form: Value<'js>, submitter: Opt<Value<'js>>) -> try Array<'js>);
crate::js::host_fn::host_fn!(wrap_cancel_planned_navigation = cancel_planned_navigation(ctx, form: Value<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_form_navigate = form_navigate(ctx, url: String, target: String, method: String, body: TypedArray<'js, u8>, content_type: Option<String>, form: Value<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_form_plan = form_plan(ctx, form: Value<'js>, submitter: Opt<Value<'js>>) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_set_input_files = set_input_files(ctx, element: Value<'js>, files: Value<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_input_file_list = input_file_list(ctx, element: Value<'js>) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_input_file_objects = input_file_objects(ctx, element: Value<'js>) -> try Array<'js>);
crate::js::host_fn::host_fn!(wrap_encode_form_bytes_js = encode_form_bytes_js(ctx, text: String, label: String) -> try TypedArray<'_, u8>);
crate::js::host_fn::host_fn!(wrap_store_option_selectedness = store_option_selectedness(ctx, element: Value<'js>, selected: bool) -> try ());
crate::js::host_fn::host_fn!(wrap_form_can_submit = form_can_submit(ctx, form: Value<'js>) -> bool);
crate::js::host_fn::host_fn!(wrap_reset_form_js = reset_form_js(ctx, form: Value<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_fire_submit_event_js = fire_submit_event_js(ctx, form: Value<'js>, event: Value<'js>) -> try bool);
crate::js::host_fn::host_fn!(wrap_same_origin_with_top = same_origin_with_top(ctx, ) -> try bool);
crate::js::host_fn::host_fn!(wrap_parse_float = parse_float(ctx, value: String) -> try Value<'_>);
crate::js::host_fn::host_fn!(wrap_parse_non_negative_integer_js = parse_non_negative_integer_js(ctx, value: String) -> try Value<'_>);
crate::js::host_fn::host_fn!(wrap_value_in_units_js = value_in_units_js(ctx, type_name: String, text: String) -> try Value<'_>);
crate::js::host_fn::host_fn!(wrap_value_as_number_js = value_as_number_js(ctx, type_name: String, text: String) -> try Value<'_>);
crate::js::host_fn::host_fn!(wrap_value_as_date_js = value_as_date_js(ctx, type_name: String, text: String) -> try Value<'_>);
crate::js::host_fn::host_fn!(wrap_format_value_in_units_js = format_value_in_units_js(ctx, type_name: String, value: f64) -> String);
crate::js::host_fn::host_fn!(wrap_format_value_as_number_js = format_value_as_number_js(ctx, type_name: String, number: f64) -> String);
crate::js::host_fn::host_fn!(wrap_format_value_as_date_js = format_value_as_date_js(ctx, type_name: String, milliseconds: f64) -> String);
crate::js::host_fn::host_fn!(wrap_step_mismatch_js = step_mismatch_js(ctx, element: Value<'js>) -> try bool);
crate::js::host_fn::host_fn!(wrap_decimal_scale_js = decimal_scale_js(ctx, value: String) -> try Value<'_>);
crate::js::host_fn::host_fn!(wrap_default_step_js = default_step_js(ctx, type_name: String) -> try Value<'_>);
crate::js::host_fn::host_fn!(wrap_number_buffer_state_js = number_buffer_state_js(text: String) -> u8);
crate::js::host_fn::host_fn!(wrap_user_edited = user_edited(ctx, element: Value<'js>) -> bool);
crate::js::host_fn::host_fn!(wrap_is_actually_disabled = is_actually_disabled(ctx, element: Value<'js>) -> bool);
crate::js::host_fn::host_fn!(wrap_reveal_text_control_caret = reveal_text_control_caret(ctx, control: Value<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_reveal_range_caret = reveal_range_caret(ctx, container: Value<'js>, offset: u32) -> try ());
crate::js::host_fn::host_fn!(wrap_mark_user_edited = mark_user_edited(ctx, element: Value<'js>) -> ());
crate::js::host_fn::host_fn!(wrap_grapheme_boundary = grapheme_boundary(text: rquickjs::String<'js>, offset: u32, forward: bool) -> try u32);
crate::js::host_fn::host_fn!(wrap_commit_change = commit_change(ctx, element: Value<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_bad_input = bad_input(ctx, element: Value<'js>) -> bool);
crate::js::host_fn::host_fn!(wrap_set_bad_input = set_bad_input(ctx, element: Value<'js>, value: bool) -> ());
crate::js::host_fn::host_fn!(wrap_custom_validity = custom_validity(ctx, element: Value<'js>) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_set_custom_validity = set_custom_validity(ctx, element: Value<'js>, message: rquickjs::String<'js>) -> ());
crate::js::host_fn::host_fn!(wrap_number_buffer = number_buffer(ctx, element: Value<'js>) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_set_number_buffer = set_number_buffer(ctx, element: Value<'js>, value: String) -> ());
crate::js::host_fn::host_fn!(wrap_caret = caret(ctx, element: Value<'js>) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_set_caret = set_caret(ctx, element: Value<'js>, position: u32) -> ());
crate::js::host_fn::host_fn!(wrap_output_value_mode = output_value_mode(ctx, element: Value<'js>) -> bool);
crate::js::host_fn::host_fn!(wrap_set_output_value_mode = set_output_value_mode(ctx, element: Value<'js>, value: bool) -> ());
crate::js::host_fn::host_fn!(wrap_output_default_value = output_default_value(ctx, element: Value<'js>) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_set_output_default_value = set_output_default_value(ctx, element: Value<'js>, value: rquickjs::String<'js>) -> ());
fn urlencode(text: String, label: String) -> String {
    urlencode_form(&text, &label)
}
crate::js::host_fn::host_fn!(wrap_urlencode = urlencode(text: String, label: String) -> String);
