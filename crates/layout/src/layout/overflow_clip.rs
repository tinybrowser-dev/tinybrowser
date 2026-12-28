use dom::{NodeId, NodeTree};
use servo_style::computed_values::overflow_x::T as Overflow;
use servo_style::values::computed::Contain;
use servo_style::values::generics::box_::OverflowClipMarginBox;
use style::StyledNodeExt;
use taffy::Layout;

use crate::scrolling::overflow_propagates_to_viewport;
use crate::{LayoutTable, Point, StyleTable};

// https://drafts.csswg.org/css-overflow-4/#overflow-clip-edge
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OverflowClip {
    pub axes: Point<bool>,
    pub reference_box: OverflowClipMarginBox,
    pub margin: f32,
}

impl OverflowClip {
    const NONE: Self = Self {
        axes: Point { x: false, y: false },
        reference_box: OverflowClipMarginBox::PaddingBox,
        margin: 0.0,
    };

    #[must_use]
    pub fn of(
        tree: &NodeTree,
        styles: &StyleTable,
        layout: &LayoutTable,
        root_element_id: Option<NodeId>,
        node_id: NodeId,
    ) -> Self {
        let (Some(node), Some(style)) = (tree.get(node_id), styles.primary_styles(node_id)) else {
            return Self::NONE;
        };
        if root_element_id == Some(node_id) {
            return Self::NONE;
        }
        let is_replaced = layout.raster_image_data(node_id).is_some()
            || layout.text_input_data(node_id).is_some();
        let contains_paint = node.containment(styles).contains(Contain::PAINT);
        let (overflow_x, overflow_y) = {
            let style = style.get_box();
            (style.overflow_x, style.overflow_y)
        };
        let axes = if is_replaced || contains_paint {
            Point { x: true, y: true }
        } else if overflow_propagates_to_viewport(tree, styles, root_element_id, node_id) {
            return Self::NONE;
        } else {
            Point {
                x: overflow_x != Overflow::Visible,
                y: overflow_y != Overflow::Visible,
            }
        };
        // https://drafts.csswg.org/css-overflow-4/#overflow-clip-margin — has no effect on a scroll container
        if is_replaced || overflow_x.is_scrollable() || overflow_y.is_scrollable() {
            return Self { axes, ..Self::NONE };
        }
        let margin = &style.get_margin().overflow_clip_margin;
        Self {
            axes,
            reference_box: margin.visual_box,
            margin: margin.offset.0.px(),
        }
    }

    #[must_use]
    pub const fn clips(&self) -> bool {
        self.axes.x || self.axes.y
    }

    // https://drafts.csswg.org/css-overflow-4/#overflow-clip-edge — as distances outside the border edges
    #[must_use]
    pub fn outsets(&self, layout: &Layout) -> taffy::Rect<f32> {
        let inset = match self.reference_box {
            OverflowClipMarginBox::BorderBox => taffy::Rect::ZERO,
            OverflowClipMarginBox::PaddingBox => layout.border,
            OverflowClipMarginBox::ContentBox => layout.border + layout.padding,
        };
        inset.map(|inset| self.margin - inset)
    }

    // https://drafts.csswg.org/css-overflow-4/#overflow-clip-edge
    #[must_use]
    pub fn contains(&self, layout: &Layout, x: f32, y: f32) -> bool {
        let outsets = self.outsets(layout);
        let is_inside = |position: f32, start: f32, size: f32, end: f32| {
            position >= -start && position < size + end
        };
        (!self.axes.x || is_inside(x, outsets.left, layout.size.width, outsets.right))
            && (!self.axes.y || is_inside(y, outsets.top, layout.size.height, outsets.bottom))
    }
}
