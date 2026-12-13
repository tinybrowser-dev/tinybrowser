// https://drafts.csswg.org/cssom-view/#extensions-to-the-htmlelement-interface

use rquickjs::{Ctx, Result, Value};
use stylo_taffy::WritingModeExt;

use crate::dom::tree::{BlitzId, NodeId, is_html_tag};

use super::super::{active_world, child_value};

// https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsetparent — fixed-positioned element stops at the nearest fixed-position containing block per spec (unlike Chrome), and every HTML body element uses the body offset rule (matching Chrome)
pub(super) fn offset_parent<'js>(ctx: &Ctx<'js>, id: NodeId) -> Result<Value<'js>> {
    child_value(
        ctx,
        measure(ctx, id, |_, node| {
            node.offset_parent().map(|parent| NodeId {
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
        if !node.has_boxes() {
            return None;
        }
        let rect = base.get_client_bounding_rect(node.id)?;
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
        if !node.has_boxes() {
            return None;
        }
        let rect = unscaled(node, base.get_client_bounding_rect(node.id)?);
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
        if node.has_boxes() {
            base.offset_rect(node.id).map(|rect| unscaled(node, rect))
        } else {
            None
        }
    })
}

// https://drafts.csswg.org/css-viewport/#zoom-dom-cssom
fn unscaled(node: &blitz_dom::Node, rect: blitz_dom::BoundingRect) -> blitz_dom::BoundingRect {
    blitz_dom::BoundingRect {
        x: super::zoom::unscaled(node, rect.x),
        y: super::zoom::unscaled(node, rect.y),
        width: super::zoom::unscaled(node, rect.width),
        height: super::zoom::unscaled(node, rect.height),
    }
}

// https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsettop — static body offset stays relative to the initial containing block, matching Blink
fn offset_origin(ctx: &Ctx<'_>, id: NodeId) -> Option<(f64, f64)> {
    measure(ctx, id, |base, node| {
        if !node.has_boxes() || is_html_body(node) {
            return None;
        }
        base.offset_rect(node.id)
            .or_else(|| empty_inline_rect(base, node))
            .map(|rect| unscaled(node, rect))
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

// https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsettop — static body offset stays relative to the initial containing block, matching Blink
fn empty_inline_rect(
    base: &blitz_dom::BaseDocument,
    node: &blitz_dom::Node,
) -> Option<blitz_dom::BoundingRect> {
    if !node.is_non_atomic_inline() {
        return None;
    }
    if let Some(rect) = sibling_offset(base, node.id, true) {
        return Some(blitz_dom::BoundingRect {
            width: 0.0,
            height: 0.0,
            ..rect
        });
    }
    let rect = sibling_offset(base, node.id, false)?;
    // https://drafts.csswg.org/css-writing-modes-4/#logical-to-physical
    let writing_mode = node.primary_styles()?.writing_mode;
    let (x, y) = if writing_mode.swaps_axes() {
        (rect.x, rect.y + rect.height)
    } else if writing_mode.direction().is_rtl() {
        (rect.x, rect.y)
    } else {
        (rect.x + rect.width, rect.y)
    };
    Some(blitz_dom::BoundingRect {
        x,
        y,
        width: 0.0,
        height: 0.0,
    })
}

// https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsettop — static body offset stays relative to the initial containing block, matching Blink
fn sibling_offset(
    base: &blitz_dom::BaseDocument,
    id: BlitzId,
    forward: bool,
) -> Option<blitz_dom::BoundingRect> {
    let node = base.get_node(id)?;
    let parent = base.get_node(node.parent?)?;
    let mut index = parent.children.iter().position(|child| *child == id)?;
    loop {
        index = if forward {
            index + 1
        } else {
            index.checked_sub(1)?
        };
        let sibling = *parent.children.get(index)?;
        let sibling = base.get_node(sibling)?;
        if sibling.data.downcast_element().is_none() || !sibling.has_boxes() {
            continue;
        }
        if let Some(rect) = base.offset_rect(sibling.id) {
            return Some(rect);
        }
    }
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
