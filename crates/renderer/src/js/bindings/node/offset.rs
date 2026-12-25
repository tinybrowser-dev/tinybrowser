// https://drafts.csswg.org/cssom-view/#extensions-to-the-htmlelement-interface

use rquickjs::{Ctx, Result, Value};

use crate::dom::tree::{NodeId, is_html_tag};

use super::super::{active_world, child_value};

// https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsetparent — fixed-positioned element stops at the nearest fixed-position containing block per spec (unlike Chrome), and every HTML body element uses the body offset rule (matching Chrome)
pub(super) fn offset_parent<'js>(ctx: &Ctx<'js>, id: NodeId) -> Result<Value<'js>> {
    child_value(
        ctx,
        measure(ctx, id, |base, node| {
            node.offset_parent(base.tree(), base.styles())
                .map(|parent| NodeId {
                    document: id.document,
                    node: parent.id,
                })
        }),
    )
}

// https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsetleft
pub(super) fn offset_left(ctx: &Ctx<'_>, id: NodeId) -> i32 {
    offset_origin(ctx, id).map_or(0, |(x, _)| cssom_round(x))
}

// https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsettop — static body offset stays relative to the initial containing block, matching Blink
pub(super) fn offset_top(ctx: &Ctx<'_>, id: NodeId) -> i32 {
    offset_origin(ctx, id).map_or(0, |(_, y)| cssom_round(y))
}

// https://drafts.csswg.org/cssom-view/#dom-htmlimageelement-x
// https://drafts.csswg.org/cssom-view/#dom-htmlimageelement-y
pub(super) fn image_edge(ctx: &Ctx<'_>, id: NodeId, vertical: bool) -> i32 {
    measure(ctx, id, |base, node| {
        if !node.has_boxes(base.tree(), base.styles()) {
            return None;
        }
        let rect = base.get_layout_bounding_rect(node.id)?;
        let scroll = base.viewport_scroll();
        Some(if vertical {
            rect.y + scroll.y
        } else {
            rect.x + scroll.x
        })
    })
    .map_or(0, cssom_round)
}

// https://html.spec.whatwg.org/multipage/embedded-content.html#dom-img-width — the IDL width and height report the rendered size, and an image with no layout box reports its intrinsic size instead.
pub(super) fn rendered_image_size(ctx: &Ctx<'_>, id: NodeId) -> Option<(u32, u32)> {
    measure(ctx, id, |base, node| {
        if !node.has_boxes(base.tree(), base.styles()) {
            return None;
        }
        let rect = unscaled(base.styles(), node, base.get_layout_bounding_rect(node.id)?);
        Some((
            u32::try_from(cssom_round(rect.width)).unwrap_or(u32::MAX),
            u32::try_from(cssom_round(rect.height)).unwrap_or(u32::MAX),
        ))
    })
}

// https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsetwidth
pub(super) fn offset_width(ctx: &Ctx<'_>, id: NodeId) -> i32 {
    offset_rect(ctx, id).map_or(0, |rect| cssom_round(rect.width))
}

// https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsetheight
pub(super) fn offset_height(ctx: &Ctx<'_>, id: NodeId) -> i32 {
    offset_rect(ctx, id).map_or(0, |rect| cssom_round(rect.height))
}

// https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsettop — static body offset stays relative to the initial containing block, matching Blink
fn offset_rect(ctx: &Ctx<'_>, id: NodeId) -> Option<blitz_dom::BoundingRect> {
    measure(ctx, id, |base, node| {
        if node.has_boxes(base.tree(), base.styles()) {
            base.offset_rect(node.id)
                .map(|rect| unscaled(base.styles(), node, rect))
        } else {
            None
        }
    })
}

// https://drafts.csswg.org/css-viewport/#zoom-dom-cssom — `node` has boxes.
fn unscaled(
    styles: &blitz_dom::StyleTable,
    node: &blitz_dom::Node,
    rect: blitz_dom::BoundingRect,
) -> blitz_dom::BoundingRect {
    let zoom = super::zoom::rendered_zoom(styles, node);
    blitz_dom::BoundingRect {
        x: rect.x / zoom,
        y: rect.y / zoom,
        width: rect.width / zoom,
        height: rect.height / zoom,
    }
}

// https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsettop — static body offset stays relative to the initial containing block, matching Blink
fn offset_origin(ctx: &Ctx<'_>, id: NodeId) -> Option<(f64, f64)> {
    measure(ctx, id, |base, node| {
        if !node.has_boxes(base.tree(), base.styles()) || is_html_body(node) {
            return None;
        }
        base.offset_rect(node.id)
            .map(|rect| unscaled(base.styles(), node, rect))
            .map(|rect| (rect.x, rect.y))
    })
}

fn measure<T>(
    ctx: &Ctx<'_>,
    id: NodeId,
    read: impl FnOnce(&blitz_dom::BaseDocument, &blitz_dom::Node) -> Option<T>,
) -> Option<T> {
    let world = active_world(ctx, id)?;
    let world = world.borrow();
    let mut parsed = world.document_mut(id)?;
    let base = &mut parsed.document.base;
    base.resolve_if_needed(world.runtime.animation_seconds());
    let node = base.get_node(id.node)?;
    read(base, node)
}

// https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsettop
fn is_html_body(node: &blitz_dom::Node) -> bool {
    is_html_tag(Some(&node.data), "body")
}

// https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsettop — static body offset stays relative to the initial containing block, matching Blink
pub(super) fn cssom_round(value: f64) -> i32 {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "float-to-int casts saturate and map NaN to zero"
    )]
    return value.round() as i32;
}
