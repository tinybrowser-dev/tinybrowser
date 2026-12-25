// https://drafts.csswg.org/cssom-view/

use rquickjs::{Array, Ctx, Object, Result, Value};

use super::super::{active_world, host_node_id};
use super::element::{element_client_quads, with_boxes};

fn area(name: &str) -> blitz_dom::BoxArea {
    match name {
        "margin" => blitz_dom::BoxArea::Margin,
        "padding" => blitz_dom::BoxArea::Padding,
        "content" => blitz_dom::BoxArea::Content,
        _ => blitz_dom::BoxArea::Border,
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
        with_boxes(&world, id, |base| base.node_client_matrix(id.node)).flatten()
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
            base.client_to_local(id.node, kurbo::Point::new(x, y))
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
        with_boxes(&world, id, |base| base.get_layout_bounding_rect(id.node)).flatten()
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

crate::js::host_fn::host_fn!(wrap_box_quads = box_quads(ctx, element: Value<'js>, name: String) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_client_matrix = client_matrix(ctx, element: Value<'js>) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_local_point = local_point(ctx, element: Value<'js>, x: f64, y: f64) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_layout_rect = layout_rect(ctx, element: Value<'js>) -> try Value<'js>);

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
        ],
    );
    Ok(())
}
