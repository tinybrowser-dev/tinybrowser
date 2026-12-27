use rquickjs::{Class, Ctx, FromJs, Persistent, Result, Value};

use super::range::{JsRange, wrap_range};
use super::{host_node_id, world, wrap_node};
use crate::documents::SelectionDirection;
use crate::dom::caret::{
    Alteration, FocusMove, Granularity, MoveDirection, PointRequest, SelectionUnit,
};
use crate::dom::range::{BoundaryPoint, RangeState};

pub(crate) fn install(ctx: &Ctx<'_>) -> Result<()> {
    let host = crate::js::bridge::object(ctx)?;
    crate::js::host_fn::register_host_fns!(
        host,
        host.ctx(),
        [
            ("__tbSelectionRange", 1, wrap_selection_range),
            ("__tbSelectionDirection", 1, wrap_selection_direction),
            ("__tbSelectionAddRange", 2, wrap_add_range),
            ("__tbSelectionSetRange", 6, wrap_set_range),
            ("__tbSelectionRemoveRange", 2, wrap_remove_range),
            ("__tbSelectionClear", 1, wrap_clear),
            ("__tbSelectionModify", 4, wrap_modify),
            ("__tbSelectionUnitAt", 6, wrap_unit_at),
            ("__tbFieldSelectionAt", 4, wrap_field_at),
            ("__tbSelectable", 1, wrap_selectable),
        ],
    );
    Ok(())
}

// https://w3c.github.io/selection-api/#selection-interface
fn selection_range<'js>(ctx: Ctx<'js>, document: Value<'js>) -> Result<Value<'js>> {
    let Some(document) = host_node_id(&ctx, &document) else {
        return Ok(Value::new_null(ctx));
    };
    let caller = world(&ctx)?;
    let Some(document_id) = caller.borrow().owner_document(document) else {
        return Ok(Value::new_null(ctx));
    };
    let slot = {
        let borrowed = caller.borrow();
        let Some(parsed) = borrowed.document(document) else {
            return Ok(Value::new_null(ctx.clone()));
        };
        parsed
            .document
            .document_selection()
            .map(|selection| selection.range_slot)
    };
    let Some(slot) = slot else {
        caller
            .borrow_mut()
            .handles
            .caches
            .selection_range
            .remove(&document_id);
        return Ok(Value::new_null(ctx));
    };
    let cached = caller
        .borrow()
        .handles
        .caches
        .selection_range
        .get(&document_id)
        .filter(|(cached_slot, _)| *cached_slot == slot)
        .map(|(_, value)| value.clone());
    if let Some(saved) = cached {
        return saved.restore(&ctx);
    }
    let retained = {
        let borrowed = caller.borrow();
        let Some(parsed) = borrowed.document_mut(document) else {
            return Ok(Value::new_null(ctx.clone()));
        };
        parsed.document.ranges.borrow_mut().retain(slot)
    };
    if !retained {
        return Ok(Value::new_null(ctx));
    }
    let range = wrap_range(&ctx, slot)?;
    caller
        .borrow_mut()
        .handles
        .caches
        .selection_range
        .insert(document_id, (slot, Persistent::save(&ctx, range.clone())));
    Ok(range)
}

// https://w3c.github.io/selection-api/#dom-selection-direction
fn selection_direction<'js>(ctx: Ctx<'js>, document: Value<'js>) -> Result<&'static str> {
    let Some(document) = host_node_id(&ctx, &document) else {
        return Ok("none");
    };
    let caller = world(&ctx)?;
    let borrowed = caller.borrow();
    let Some(parsed) = borrowed.document(document) else {
        return Ok("none");
    };
    Ok(parsed
        .document
        .document_selection()
        .map_or("none", |selection| selection.direction.as_str()))
}

// https://w3c.github.io/selection-api/#dom-selection-addrange
fn add_range<'js>(ctx: Ctx<'js>, document: Value<'js>, candidate: Value<'js>) -> Result<()> {
    let Some(document) = host_node_id(&ctx, &document) else {
        return Ok(());
    };
    let Ok(range) = Class::<JsRange>::from_js(&ctx, candidate.clone()) else {
        return Ok(());
    };
    let (scope, slot) = {
        let range = range.borrow();
        (range.scope(&ctx)?, range.slot())
    };
    let caller = world(&ctx)?;
    let Some(document_id) = caller.borrow().owner_document(document) else {
        return Ok(());
    };
    if caller.borrow().owner_document(scope) != Some(document_id) {
        return Ok(());
    }
    let attached = {
        let borrowed = caller.borrow();
        let Some(mut parsed) = borrowed.document_mut(document) else {
            return Ok(());
        };
        parsed
            .document
            .set_document_selection_slot(slot, SelectionDirection::Directionless)
    };
    if attached {
        caller
            .borrow_mut()
            .handles
            .caches
            .selection_range
            .insert(document_id, (slot, Persistent::save(&ctx, candidate)));
    }
    Ok(())
}

// https://w3c.github.io/selection-api/#selection-interface
fn set_range<'js>(
    ctx: Ctx<'js>,
    document: Value<'js>,
    start: Value<'js>,
    start_offset: u32,
    end: Value<'js>,
    end_offset: u32,
    direction: String,
) -> Result<()> {
    let Some(document) = host_node_id(&ctx, &document) else {
        return Ok(());
    };
    let (Some(start), Some(end)) = (host_node_id(&ctx, &start), host_node_id(&ctx, &end)) else {
        return Ok(());
    };
    let caller = world(&ctx)?;
    let Some(document_id) = caller.borrow().owner_document(document) else {
        return Ok(());
    };
    {
        let borrowed = caller.borrow();
        let Some(mut parsed) = borrowed.document_mut(document) else {
            return Ok(());
        };
        // https://dom.spec.whatwg.org/#concept-range-bp-set
        let end_point = BoundaryPoint {
            node: end,
            offset: end_offset.min(crate::dom::range::node_length(parsed.base(), end)),
        };
        let start_point = if crate::dom::range::same_root(parsed.base(), start, end) {
            let candidate = BoundaryPoint {
                node: start,
                offset: start_offset.min(crate::dom::range::node_length(parsed.base(), start)),
            };
            if crate::dom::range::position(parsed.base(), candidate, end_point)
                == std::cmp::Ordering::Greater
            {
                end_point
            } else {
                candidate
            }
        } else {
            end_point
        };
        let state = RangeState {
            start: start_point,
            end: end_point,
            attr: None,
        };
        parsed
            .document
            .set_document_selection_range(state, SelectionDirection::parse(&direction));
    }
    caller
        .borrow_mut()
        .handles
        .caches
        .selection_range
        .remove(&document_id);
    Ok(())
}

// https://w3c.github.io/selection-api/#dom-selection-modify
fn modify<'js>(
    ctx: Ctx<'js>,
    document: Value<'js>,
    alteration: String,
    direction: String,
    granularity: String,
) -> Result<()> {
    let (Some(alteration), Some(direction), Some(granularity)) = (
        Alteration::parse(&alteration),
        MoveDirection::parse(&direction),
        Granularity::parse(&granularity),
    ) else {
        return Ok(());
    };
    let Some(document) = host_node_id(&ctx, &document) else {
        return Ok(());
    };
    let breaks_sentences = matches!(
        granularity,
        Granularity::Sentence | Granularity::SentenceBoundary
    );
    let sentences = if breaks_sentences {
        Some(crate::js::intl::sentence_segmenter(&ctx)?)
    } else {
        None
    };
    let sentence_breaks = |text: &str| -> Vec<usize> {
        sentences
            .as_ref()
            .map_or_default(|segmenter| segmenter.as_borrowed().segment_str(text).collect())
    };
    let caller = world(&ctx)?;
    let Some(document_id) = caller.borrow().owner_document(document) else {
        return Ok(());
    };
    {
        let borrowed = caller.borrow();
        let Some(mut parsed) = borrowed.document_mut(document) else {
            return Ok(());
        };
        parsed
            .base_mut()
            .resolve_if_needed(borrowed.runtime.animation_seconds());
        modify_selection(
            &mut parsed.doc_mut(),
            alteration,
            direction,
            granularity,
            &sentence_breaks,
        );
    }
    caller
        .borrow_mut()
        .handles
        .caches
        .selection_range
        .remove(&document_id);
    Ok(())
}

// https://w3c.github.io/selection-api/#dom-selection-modify
fn modify_selection(
    document: &mut crate::documents::BlitzDocMut<'_>,
    alteration: Alteration,
    direction: MoveDirection,
    granularity: Granularity,
    sentence_breaks: &dyn Fn(&str) -> Vec<usize>,
) {
    let Some(selection) = document.document_selection() else {
        return;
    };
    let range = document.ranges.borrow().get(selection.range_slot);
    let Some(range) = range else {
        return;
    };
    let (anchor, focus) = if selection.direction == SelectionDirection::Backward {
        (range.end, range.start)
    } else {
        (range.start, range.end)
    };
    let base = document.base();
    let collapses = alteration == Alteration::Move
        && granularity == Granularity::Character
        && range.start != range.end;
    let (focus, caret) = if collapses {
        let edge = if crate::dom::caret::moves_forward(base, focus, direction, granularity) {
            range.end
        } else {
            range.start
        };
        (edge, None)
    } else {
        let moved = crate::dom::caret::move_focus(
            base,
            &FocusMove {
                focus,
                memory: selection.caret,
                direction,
                granularity,
                sentence_breaks,
            },
        );
        (moved.map_or(focus, |caret| caret.point), moved)
    };
    let anchor = if alteration == Alteration::Move {
        focus
    } else {
        anchor
    };
    let backward = crate::dom::range::position(base, focus, anchor) == std::cmp::Ordering::Less;
    let (start, end, direction) = if backward {
        (focus, anchor, SelectionDirection::Backward)
    } else {
        (anchor, focus, SelectionDirection::Forward)
    };
    let state = RangeState {
        start,
        end,
        attr: None,
    };
    document.set_document_selection_range(state, direction);
    if let Some(caret) = caret {
        document.remember_caret(caret);
    }
}

// https://w3c.github.io/selection-api/#user-interactions
fn unit_at<'js>(
    ctx: Ctx<'js>,
    target: Value<'js>,
    x: f64,
    y: f64,
    unit: String,
    within: Value<'js>,
) -> Result<Value<'js>> {
    let (Some(target), Some(unit)) = (host_node_id(&ctx, &target), SelectionUnit::parse(&unit))
    else {
        return Ok(Value::new_null(ctx));
    };
    let within = host_node_id(&ctx, &within);
    let caller = world(&ctx)?;
    let found = {
        let borrowed = caller.borrow();
        let Some(mut parsed) = borrowed.document_mut(target) else {
            return Ok(Value::new_null(ctx.clone()));
        };
        let base = &mut parsed.base_mut();
        base.resolve_if_needed(borrowed.runtime.animation_seconds());
        #[expect(
            clippy::cast_possible_truncation,
            reason = "Blitz layout is f32; a point inside the viewport is exactly representable"
        )]
        let request = PointRequest {
            target,
            within,
            x: x as f32,
            y: y as f32,
            unit,
        };
        crate::dom::caret::unit_at_point(base.as_ref(), &request)
    };
    let Some((start, end)) = found else {
        return Ok(Value::new_null(ctx));
    };
    let points = rquickjs::Array::new(ctx.clone())?;
    points.set(0, wrap_node(&ctx, start.node)?)?;
    points.set(1, start.offset)?;
    points.set(2, wrap_node(&ctx, end.node)?)?;
    points.set(3, end.offset)?;
    Ok(points.into_value())
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#textFieldSelection
fn field_at<'js>(
    ctx: Ctx<'js>,
    element: Value<'js>,
    x: f64,
    y: f64,
    clicks: u16,
) -> Result<Value<'js>> {
    let Some(element) = host_node_id(&ctx, &element) else {
        return Ok(Value::new_null(ctx));
    };
    let caller = world(&ctx)?;
    let selection = {
        let borrowed = caller.borrow();
        let Some(mut parsed) = borrowed.document_mut(element) else {
            return Ok(Value::new_null(ctx.clone()));
        };
        let base = &mut parsed.base_mut();
        base.resolve_if_needed(borrowed.runtime.animation_seconds());
        #[expect(
            clippy::cast_possible_truncation,
            reason = "Blitz layout is f32; a point inside the viewport is exactly representable"
        )]
        base.select_text_control_at(element, x as f32, y as f32, clicks)
    };
    let Some(selection) = selection else {
        return Ok(Value::new_null(ctx));
    };
    let range = rquickjs::Array::new(ctx.clone())?;
    range.set(0, selection.utf16_range.start)?;
    range.set(1, selection.utf16_range.end)?;
    Ok(range.into_value())
}

// https://drafts.csswg.org/css-ui-4/#content-selection
fn selectable<'js>(ctx: Ctx<'js>, node: Value<'js>) -> Result<bool> {
    let Some(node) = host_node_id(&ctx, &node) else {
        return Ok(true);
    };
    let caller = world(&ctx)?;
    let borrowed = caller.borrow();
    let Some(mut parsed) = borrowed.document_mut(node) else {
        return Ok(true);
    };
    let base = &mut parsed.base_mut();
    base.resolve_if_needed(borrowed.runtime.animation_seconds());
    Ok(crate::dom::caret::is_selectable(base.as_ref(), node))
}

// https://w3c.github.io/selection-api/#dom-selection-removerange
fn remove_range<'js>(ctx: Ctx<'js>, document: Value<'js>, candidate: Value<'js>) -> Result<bool> {
    let Some(document) = host_node_id(&ctx, &document) else {
        return Ok(false);
    };
    let Ok(range) = Class::<JsRange>::from_js(&ctx, candidate) else {
        return Ok(false);
    };
    let (scope, slot) = {
        let range = range.borrow();
        (range.scope(&ctx)?, range.slot())
    };
    let caller = world(&ctx)?;
    let Some(document_id) = caller.borrow().owner_document(document) else {
        return Ok(false);
    };
    if caller.borrow().owner_document(scope) != Some(document_id) {
        return Ok(false);
    }
    let matched = {
        let borrowed = caller.borrow();
        let Some(mut parsed) = borrowed.document_mut(document) else {
            return Ok(false);
        };
        if parsed
            .document
            .document_selection()
            .is_some_and(|selection| selection.range_slot == slot)
        {
            parsed.document.clear_document_selection();
            true
        } else {
            false
        }
    };
    if matched {
        caller
            .borrow_mut()
            .handles
            .caches
            .selection_range
            .remove(&document_id);
    }
    Ok(matched)
}

// https://w3c.github.io/selection-api/#dom-selection-removeallranges
fn clear<'js>(ctx: Ctx<'js>, document: Value<'js>) -> Result<()> {
    let Some(document) = host_node_id(&ctx, &document) else {
        return Ok(());
    };
    let caller = world(&ctx)?;
    let Some(document_id) = caller.borrow().owner_document(document) else {
        return Ok(());
    };
    {
        let borrowed = caller.borrow();
        if let Some(mut parsed) = borrowed.document_mut(document) {
            parsed.document.clear_document_selection();
        }
    }
    caller
        .borrow_mut()
        .handles
        .caches
        .selection_range
        .remove(&document_id);
    Ok(())
}

crate::js::host_fn::host_fn!(wrap_selection_range = selection_range(ctx, document: Value<'js>) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_selection_direction = selection_direction(ctx, document: Value<'js>) -> try &'static str);
crate::js::host_fn::host_fn!(wrap_add_range = add_range(ctx, document: Value<'js>, candidate: Value<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_set_range = set_range(ctx, document: Value<'js>, start: Value<'js>, start_offset: u32, end: Value<'js>, end_offset: u32, direction: String) -> try ());
crate::js::host_fn::host_fn!(wrap_remove_range = remove_range(ctx, document: Value<'js>, candidate: Value<'js>) -> try bool);
crate::js::host_fn::host_fn!(wrap_clear = clear(ctx, document: Value<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_modify = modify(ctx, document: Value<'js>, alteration: String, direction: String, granularity: String) -> try ());
crate::js::host_fn::host_fn!(wrap_unit_at = unit_at(ctx, target: Value<'js>, x: f64, y: f64, unit: String, within: Value<'js>) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_field_at = field_at(ctx, element: Value<'js>, x: f64, y: f64, clicks: u16) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_selectable = selectable(ctx, node: Value<'js>) -> try bool);
