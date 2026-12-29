// https://source.chromium.org/chromium/chromium/src/+/main:third_party/blink/renderer/core/editing/frame_selection.cc — no spec covers it; like Chromium and Firefox, a user edit scrolls the caret into view

use kurbo::{Point, Rect};

use crate::web_dom::range::BoundaryPoint;
use crate::web_dom::range_geometry::range_client_rects;
use crate::web_dom::tree::NodeId;
use crate::{
    BoundingRect, DocMut, DocRef, LayoutNodeExt, ScrollBehavior, ScrollIntoViewContainer,
    ScrollLogicalPosition, ScrollTargetArea, WebDocMut,
};

const CARET_WIDTH: f32 = 1.5;

impl WebDocMut<'_> {
    pub fn reveal_text_control_caret(&mut self, control: NodeId) {
        self.sync_text_control_selection(control);
        let area = self
            .base()
            .text_control_caret_rect(control)
            .map_or(ScrollTargetArea::BorderBox, ScrollTargetArea::Within);
        self.base_mut().reveal(control, area);
    }
}

impl DocMut<'_> {
    pub fn reveal_range_caret(&mut self, caret: BoundaryPoint) {
        let base = self.as_ref();
        let Some(block) = base.caret_block(caret.node) else {
            return;
        };
        let area = base
            .caret_client_rect(caret)
            .and_then(|rect| base.client_rect_to_local(block, rect))
            .map_or(ScrollTargetArea::BorderBox, ScrollTargetArea::Within);
        self.reveal(block, area);
    }

    fn reveal(&mut self, target: NodeId, area: ScrollTargetArea) {
        self.scroll_area_into_view(
            target,
            area,
            ScrollBehavior::Instant,
            ScrollLogicalPosition::Nearest,
            ScrollLogicalPosition::Nearest,
            ScrollIntoViewContainer::All,
        );
    }
}

impl DocRef<'_> {
    fn text_control_caret_rect(self, control: NodeId) -> Option<Rect> {
        let input = self.layout().text_input_data(control)?;
        let caret = input.editor.cursor_geometry(CARET_WIDTH)?;
        let scale = f64::from(input.editor.scale());
        let layout = self.layout().final_layout(control);
        let scroll = f64::from(input.scroll_offset);
        let (scroll_x, scroll_y) = if input.is_multiline {
            (0.0, scroll)
        } else {
            (scroll, 0.0)
        };
        let centering = self
            .get_node(control)?
            .text_input_v_centering_offset(self.layout());
        let subpixel = input.content_box_subpixel_offset;
        let left = f64::from(layout.border.left + layout.padding.left + subpixel.x) - scroll_x;
        let top =
            f64::from(layout.border.top + layout.padding.top + subpixel.y) + centering - scroll_y;
        Some(Rect::new(
            left + caret.x0 / scale,
            top + caret.y0 / scale,
            left + caret.x1 / scale,
            top + caret.y1 / scale,
        ))
    }

    fn caret_client_rect(self, caret: BoundaryPoint) -> Option<BoundingRect> {
        if let Some(rect) = range_client_rects(self, caret, caret).pop() {
            return Some(rect);
        }
        let before = usize::try_from(caret.offset).ok()?.checked_sub(1)?;
        let child = self.tree().children(caret.node).nth(before)?;
        let end = BoundaryPoint {
            node: child,
            offset: u32::MAX,
        };
        if self.get_node(child)?.is_element() {
            return self.node_client_rects(child).pop();
        }
        range_client_rects(self, end, end).pop()
    }

    fn caret_block(self, container: NodeId) -> Option<NodeId> {
        std::iter::successors(Some(container), |&id| self.get_node(id)?.parent).find(|&id| {
            self.get_node(id).is_some_and(|node| {
                node.is_element()
                    && node.has_boxes(self.tree(), self.styles())
                    && node
                        .inline_fragments(self.tree(), self.styles(), self.layout())
                        .is_none()
            })
        })
    }

    fn client_rect_to_local(self, node: NodeId, rect: BoundingRect) -> Option<Rect> {
        let corner = |x, y| self.client_to_local(node, Point::new(x, y));
        let (left, top) = (rect.x, rect.y);
        let (right, bottom) = (left + rect.width, top + rect.height);
        Some(
            Rect::from_points(corner(left, top)?, corner(right, bottom)?)
                .union_pt(corner(right, top)?)
                .union_pt(corner(left, bottom)?),
        )
    }
}
