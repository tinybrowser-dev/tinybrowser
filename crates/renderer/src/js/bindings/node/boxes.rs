// https://drafts.csswg.org/cssom-view/

use rquickjs::{Array, Ctx, Object, Result, Value};

use super::super::{active_world, host_node_id};
use super::element::{element_client_quads, with_boxes};

fn area(name: &str) -> layout::BoxArea {
    match name {
        "margin" => layout::BoxArea::Margin,
        "padding" => layout::BoxArea::Padding,
        "content" => layout::BoxArea::Content,
        _ => layout::BoxArea::Border,
    }
}

fn numbers<'js>(ctx: &Ctx<'js>, values: &[f64]) -> Result<Value<'js>> {
    let array = Array::new(ctx.clone())?;
    for (index, value) in values.iter().enumerate() {
        array.set(index, *value)?;
    }
    Ok(array.into_value())
}

// https://drafts.csswg.org/cssom-view/#dom-geometryutils-getboxquads
fn box_quads<'js>(ctx: Ctx<'js>, element: Value<'js>, name: String) -> Result<Value<'js>> {
    let quads = host_node_id(&ctx, &element)
        .and_then(|id| {
            let world = active_world(&ctx, id)?;
            let world = world.borrow();
            Some(element_client_quads(&world, id, area(&name)))
        })
        .unwrap_or_default();
    let array = Array::new(ctx.clone())?;
    for (index, quad) in quads.iter().enumerate() {
        array.set(index, numbers(&ctx, quad)?)?;
    }
    Ok(array.into_value())
}

// https://drafts.csswg.org/cssom-view/#dom-geometryutils-convertpointfromnode — the matrix from the first border box to the viewport
fn client_matrix<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<Value<'js>> {
    let matrix = host_node_id(&ctx, &element).and_then(|id| {
        let world = active_world(&ctx, id)?;
        let world = world.borrow();
        with_boxes(&world, id, |base| base.node_client_matrix(id)).flatten()
    });
    match matrix {
        Some(matrix) => numbers(&ctx, &matrix.as_coeffs()),
        None => Ok(Value::new_null(ctx)),
    }
}

// https://drafts.csswg.org/cssom-view/#dom-mouseevent-offsetx — the point in the element's own box, whatever transforms draw it
fn local_point<'js>(ctx: Ctx<'js>, element: Value<'js>, x: f64, y: f64) -> Result<Value<'js>> {
    let point = host_node_id(&ctx, &element).and_then(|id| {
        let world = active_world(&ctx, id)?;
        let world = world.borrow();
        with_boxes(&world, id, |base| {
            base.client_to_local(id, kurbo::Point::new(x, y))
        })
        .flatten()
    });
    match point {
        Some(point) => numbers(&ctx, &[point.x, point.y]),
        None => Ok(Value::new_null(ctx)),
    }
}

// https://drafts.csswg.org/resize-observer/#content-rect-h — sizes come from layout, without transforms
fn layout_rect<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<Value<'js>> {
    let rect = host_node_id(&ctx, &element).and_then(|id| {
        let world = active_world(&ctx, id)?;
        let world = world.borrow();
        with_boxes(&world, id, |base| base.get_layout_bounding_rect(id)).flatten()
    });
    let (left, top, width, height) = rect.map_or((0.0, 0.0, 0.0, 0.0), |rect| {
        (rect.x, rect.y, rect.width, rect.height)
    });
    let object = Object::new(ctx)?;
    object.set("left", left)?;
    object.set("top", top)?;
    object.set("right", left + width)?;
    object.set("bottom", top + height)?;
    Ok(object.into_value())
}

// https://drafts.csswg.org/css-contain-2/#skipped-contents
fn is_in_skipped_contents<'js>(ctx: Ctx<'js>, element: Value<'js>) -> bool {
    host_node_id(&ctx, &element).is_some_and(|id| {
        active_world(&ctx, id).is_some_and(|world| {
            with_boxes(&world.borrow(), id, |base| {
                base.skipping_ancestor(id).is_some()
            })
            .unwrap_or(false)
        })
    })
}

crate::js::host_fn::host_fn!(wrap_box_quads = box_quads(ctx, element: Value<'js>, name: String) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_client_matrix = client_matrix(ctx, element: Value<'js>) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_local_point = local_point(ctx, element: Value<'js>, x: f64, y: f64) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_layout_rect = layout_rect(ctx, element: Value<'js>) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_is_in_skipped_contents = is_in_skipped_contents(ctx, element: Value<'js>) -> bool);

pub(crate) fn install(ctx: &Ctx<'_>) -> Result<()> {
    let globals = crate::js::bridge::object(ctx)?;
    crate::js::host_fn::register_host_fns!(
        globals,
        globals.ctx(),
        [
            ("__tbBoxQuads", 2, wrap_box_quads),
            ("__tbClientMatrix", 1, wrap_client_matrix),
            ("__tbLocalPoint", 3, wrap_local_point),
            ("__tbLayoutRect", 1, wrap_layout_rect),
            ("__tbIsInSkippedContents", 1, wrap_is_in_skipped_contents),
        ],
    );
    Ok(())
}
