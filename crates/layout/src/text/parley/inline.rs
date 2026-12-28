use dom::NodeId;
use parley::ContentWidths;

use super::TextBrush;
use crate::LayoutNodeExt;
use crate::node::{Node, VerticalLines};
use crate::parley_web::PhysicalSide;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InlineLayoutBoxKind {
    Inline,
    Floated,
    Absolute,
    Edge(PhysicalSide),
}

#[derive(Clone, Copy)]
pub struct InlineLayoutBox {
    pub node_id: NodeId,
    pub text_index: usize,
    pub kind: InlineLayoutBoxKind,
}

/// <https://drafts.csswg.org/css-inline-3/#content-area>
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ContentArea {
    pub(crate) ascent: f32,
    pub(crate) descent: f32,
}

/// <https://drafts.csswg.org/css-box-4/#box-model>
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoxEdges {
    pub margin: taffy::Rect<f32>,
    pub border: taffy::Rect<f32>,
    pub padding: taffy::Rect<f32>,
}

impl BoxEdges {
    pub(crate) const ZERO: Self = Self {
        margin: taffy::Rect::ZERO,
        border: taffy::Rect::ZERO,
        padding: taffy::Rect::ZERO,
    };

    pub(crate) fn map(self, f: impl Fn(taffy::Rect<f32>) -> taffy::Rect<f32>) -> Self {
        Self {
            margin: f(self.margin),
            border: f(self.border),
            padding: f(self.padding),
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct InlineElement {
    pub(crate) node_id: NodeId,
    pub(crate) rtl: bool,
    pub(crate) content_area: Option<ContentArea>,
    pub(crate) edges: Option<BoxEdges>,
}

// https://drafts.csswg.org/css-inline-3/#invisible-line-boxes
#[derive(Clone, Copy)]
pub struct EmptyInline {
    pub node_id: NodeId,
    pub text_index: usize,
    pub follows_pending_space: bool,
    // https://drafts.csswg.org/css-text-3/#white-space-phase-1
    pub holds_collapsed_space: bool,
}

pub(crate) struct EmptyInlinePosition {
    pub(crate) x: f32,
    pub(crate) baseline: f32,
    pub(crate) in_line_box: bool,
}

#[derive(Clone, Copy)]
pub struct RelativeInline {
    pub node_id: NodeId,
    // https://drafts.csswg.org/css-position-3/#relpos-insets
    pub offset: taffy::Point<f32>,
}

impl RelativeInline {
    pub(crate) fn physical_offset(&self, vertical: Option<VerticalLines>) -> taffy::Point<f32> {
        match vertical {
            None => self.offset,
            Some(VerticalLines::FromLeft) => self.offset.transpose(),
            Some(VerticalLines::FromRight) => taffy::Point {
                x: -self.offset.y,
                y: self.offset.x,
            },
        }
    }

    pub(crate) fn offset_with_sticky(
        &self,
        tree: &crate::NodeTree,
        layout: &crate::LayoutTable,
    ) -> taffy::Point<f32> {
        let sticky = layout.sticky().offset(self.node_id);
        if sticky == taffy::Point::ZERO {
            return self.offset;
        }
        let vertical = tree[self.node_id]
            .inline_root_ancestor(tree, layout)
            .and_then(|root| root.vertical_lines(layout));
        self.offset
            + match vertical {
                None => sticky,
                Some(VerticalLines::FromLeft) => sticky.transpose(),
                Some(VerticalLines::FromRight) => taffy::Point {
                    x: sticky.y,
                    y: -sticky.x,
                },
            }
    }
}

#[derive(Clone, Default)]
pub struct TextLayout {
    pub text: String,
    pub content_widths: Option<ContentWidths>,
    pub layout: parley::layout::Layout<TextBrush>,
    pub(crate) boxes: Vec<InlineLayoutBox>,
    pub(crate) inlines: Vec<InlineElement>,
    pub(crate) empty_inlines: Vec<EmptyInline>,
    pub(crate) relative_inlines: Vec<RelativeInline>,
    pub block_offset: f32,
    pub span_cb_flags: crate::stylo_taffy::StyleFlags,
    pub content_box_subpixel_offset: taffy::Point<f32>,
    pub offset_map: TextOffsetMap,
    pub(crate) labels_width: Option<f32>,
    pub clamped_lines: Option<ClampedLines>,
}

/// <https://drafts.csswg.org/css-overflow-4/#clamp-point>
#[derive(Clone)]
pub struct ClampedLines {
    pub visible_lines: usize,
    pub cut: Option<f32>,
    pub ellipsis: Option<parley::layout::Layout<TextBrush>>,
}

impl TextLayout {
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the id is an index into `boxes`"
    )]
    pub(crate) fn placed_box(&self, inline_box: &parley::PositionedInlineBox) -> &InlineLayoutBox {
        &self.boxes[inline_box.id as usize]
    }

    pub fn inline_elements(&self) -> impl Iterator<Item = NodeId> {
        self.inlines.iter().map(|inline| inline.node_id)
    }

    pub fn visible_lines(&self) -> impl Iterator<Item = parley::Line<'_, TextBrush>> + Clone {
        let count = self
            .clamped_lines
            .as_ref()
            .map_or(usize::MAX, |clamped| clamped.visible_lines);
        self.layout.lines().take(count)
    }

    #[must_use]
    pub fn new() -> Self {
        TextLayout::default()
    }

    pub fn content_widths(&mut self) -> ContentWidths {
        *self
            .content_widths
            .get_or_insert_with(|| self.layout.calculate_content_widths())
    }

    // https://drafts.csswg.org/css-inline-3/#invisible-line-boxes
    pub(crate) fn empty_inline_position(
        &self,
        matches: impl Fn(NodeId) -> bool,
    ) -> Option<EmptyInlinePosition> {
        let empty = self
            .empty_inlines
            .iter()
            .find(|empty| matches(empty.node_id))?;
        let kept_space = self
            .text
            .get(empty.text_index..)
            .filter(|_| empty.follows_pending_space)
            .and_then(|rest| rest.chars().next())
            .filter(|c| matches!(c, ' ' | '\u{3000}'))
            .map_or(0, char::len_utf8);
        let before = self.layout.primary_caret(empty.text_index);
        let after = self.layout.primary_caret(empty.text_index + kept_space);
        let (Some(before), Some(after)) = (before, after) else {
            return Some(EmptyInlinePosition {
                x: 0.0,
                baseline: 0.0,
                in_line_box: false,
            });
        };
        let wraps_after_space = before.0.text_range().start != after.0.text_range().start;
        let (line, x) = if empty.holds_collapsed_space && wraps_after_space {
            before
        } else {
            after
        };
        let metrics = line.metrics();
        let in_line_box = !self.text.is_empty();
        Some(EmptyInlinePosition {
            x,
            baseline: if in_line_box {
                metrics.baseline
            } else {
                metrics.block_min_coord
            },
            in_line_box,
        })
    }

    /// <https://drafts.csswg.org/css-text-3/#white-space-phase-2>
    #[must_use]
    pub fn end_without_hanging_spaces(&self, line: std::ops::Range<usize>) -> usize {
        let mut end = line.end;
        while end > line.start
            && self.text.as_bytes()[end - 1] == b' '
            && self.offset_map.is_collapsible_space(end - 1, ' ')
        {
            end -= 1;
        }
        end
    }

    #[must_use]
    pub fn relative_offset(
        &self,
        tree: &crate::NodeTree,
        layout: &crate::LayoutTable,
        node: &Node,
    ) -> taffy::Point<f32> {
        self.nearest_relative_inline(tree, node)
            .map_or(taffy::Point::ZERO, |inline| {
                inline.offset_with_sticky(tree, layout)
            })
    }

    pub(crate) fn flow_relative_offset(
        &self,
        tree: &crate::NodeTree,
        node: &Node,
    ) -> taffy::Point<f32> {
        self.nearest_relative_inline(tree, node)
            .map_or(taffy::Point::ZERO, |inline| inline.offset)
    }

    fn nearest_relative_inline(
        &self,
        tree: &crate::NodeTree,
        node: &Node,
    ) -> Option<&RelativeInline> {
        if self.relative_inlines.is_empty() {
            return None;
        }
        std::iter::successors(Some(node), |node| {
            node.flat_parent(tree).map(|id| &tree[id])
        })
        .take_while(|node| !node.flags.is_inline_root())
        .find_map(|node| {
            self.relative_inlines
                .iter()
                .find(|inline| inline.node_id == node.id)
        })
    }
}

pub use crate::parley_web::{INLINE_BOX_CHAR, TextOffsetMap};

impl std::fmt::Debug for TextLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TextLayout")
    }
}
