use taffy::{Layout, Point, Size};

use crate::node::Node;

pub(crate) struct RoundedNodeLayout {
    pub layout: Layout,
    pub pos: Point<f32>,
    pub rounded_device_pos: Point<f32>,
    pub content_box_subpixel_offset: Point<f32>,
}

pub(crate) fn round_node_layout(
    unrounded: Layout,
    parent_pos: Point<f32>,
    rounded_parent_device_pos: Point<f32>,
    scale: f32,
) -> RoundedNodeLayout {
    let pos = parent_pos + unrounded.location;
    let end = pos
        + Point {
            x: unrounded.size.width,
            y: unrounded.size.height,
        };

    let rounded_device_pos = pos.map(|v| (v * scale).round());
    let rounded_device_end = end.map(|v| (v * scale).round());

    let round_border = |v: f32| {
        if v <= 0.0 {
            0.0
        } else {
            (v * scale).round().max(1.0) / scale
        }
    };
    let round_overflow_edge = |offset: f32, device_offset: f32, edge: f32| {
        let rounded = (((offset + edge) * scale).round() - device_offset) / scale;
        if rounded == 0.0 {
            rounded.copysign(edge)
        } else {
            rounded
        }
    };

    let mut layout = unrounded;
    layout.location = Point {
        x: rounded_device_pos.x - rounded_parent_device_pos.x,
        y: rounded_device_pos.y - rounded_parent_device_pos.y,
    }
    .map(|v| v / scale);
    layout.size = Size {
        width: rounded_device_end.x - rounded_device_pos.x,
        height: rounded_device_end.y - rounded_device_pos.y,
    }
    .map(|v| v / scale);
    layout.scrollbar_size = unrounded
        .scrollbar_size
        .map(|v| (v * scale).round() / scale);
    layout.border = unrounded.border.map(round_border);
    layout.padding = taffy::Rect {
        left: ((pos.x + unrounded.padding.left) * scale).round() - rounded_device_pos.x,
        right: rounded_device_end.x - ((end.x - unrounded.padding.right) * scale).round(),
        top: ((pos.y + unrounded.padding.top) * scale).round() - rounded_device_pos.y,
        bottom: rounded_device_end.y - ((end.y - unrounded.padding.bottom) * scale).round(),
    }
    .map(|v| v / scale);
    let overflow = unrounded.scrollable_overflow_rect.rect();
    layout.scrollable_overflow_rect = taffy::ScrollableOverflow::new(
        taffy::Rect {
            left: round_overflow_edge(pos.x, rounded_device_pos.x, overflow.left),
            right: round_overflow_edge(pos.x, rounded_device_pos.x, overflow.right),
            top: round_overflow_edge(pos.y, rounded_device_pos.y, overflow.top),
            bottom: round_overflow_edge(pos.y, rounded_device_pos.y, overflow.bottom),
        },
        unrounded.scrollable_overflow_rect.is_reversed(),
    );

    let rounded_pos = rounded_device_pos.map(|v| v / scale);
    let content_box_subpixel_offset = Point {
        x: (pos.x + unrounded.border.left + unrounded.padding.left)
            - (rounded_pos.x + layout.border.left + layout.padding.left),
        y: (pos.y + unrounded.border.top + unrounded.padding.top)
            - (rounded_pos.y + layout.border.top + layout.padding.top),
    };

    RoundedNodeLayout {
        layout,
        pos,
        rounded_device_pos,
        content_box_subpixel_offset,
    }
}

pub(crate) fn set_content_box_subpixel_offset(
    node: &mut Node,
    layout: &mut crate::LayoutTable,
    offset: Point<f32>,
) {
    if let Some(inline_layout) = layout.inline_layout_data_mut(node.id) {
        inline_layout.content_box_subpixel_offset = offset;
    }
    if let Some(list_item) = layout.list_item_data_mut(node.id) {
        list_item.content_box_subpixel_offset = offset;
    }
    if let Some(text_input) = layout.text_input_data_mut(node.id) {
        text_input.content_box_subpixel_offset = offset;
    }
}
