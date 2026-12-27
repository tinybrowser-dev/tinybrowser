use dom::NodeId;
use parley::ContentWidths;

use super::TextBrush;
use crate::node::Node;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InlineLayoutBoxKind {
    Inline,
    Floated,
    Absolute,
}

#[derive(Clone, Copy)]
pub struct InlineLayoutBox {
    pub node_id: NodeId,
    pub text_index: usize,
    pub kind: InlineLayoutBoxKind,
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

#[derive(Clone, Copy)]
pub struct RelativeInline {
    pub node_id: NodeId,
    // https://drafts.csswg.org/css-position-3/#relpos-insets
    pub offset: taffy::Point<f32>,
}

#[derive(Clone, Default)]
pub struct TextLayout {
    pub text: String,
    pub content_widths: Option<ContentWidths>,
    pub layout: parley::layout::Layout<TextBrush>,
    pub(crate) boxes: Vec<InlineLayoutBox>,
    pub(crate) empty_inlines: Vec<EmptyInline>,
    pub(crate) relative_inlines: Vec<RelativeInline>,
    pub block_offset: f32,
    pub span_cb_flags: crate::stylo_taffy::StyleFlags,
    pub content_box_subpixel_offset: taffy::Point<f32>,
    pub offset_map: TextOffsetMap,
    pub(crate) labels_width: Option<f32>,
}

impl TextLayout {
    #[must_use]
    pub fn new() -> Self {
        TextLayout::default()
    }

    pub fn content_widths(&mut self) -> ContentWidths {
        *self
            .content_widths
            .get_or_insert_with(|| self.layout.calculate_content_widths())
    }

    #[must_use]
    pub fn is_inline_box_char(&self, byte_index: usize) -> bool {
        self.text
            .get(byte_index..)
            .is_some_and(|rest| rest.starts_with(INLINE_BOX_CHAR))
            && self
                .boxes
                .iter()
                .any(|b| b.text_index == byte_index && b.kind == InlineLayoutBoxKind::Inline)
    }

    #[must_use]
    pub fn inline_box_char_index(&self, node_id: NodeId) -> Option<usize> {
        self.boxes
            .iter()
            .find(|b| b.node_id == node_id && b.kind == InlineLayoutBoxKind::Inline)
            .map(|b| b.text_index)
    }

    // https://drafts.csswg.org/css-inline-3/#invisible-line-boxes
    pub(crate) fn empty_inline_position(
        &self,
        matches: impl Fn(NodeId) -> bool,
    ) -> Option<(f32, f32, f32)> {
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
            return Some((0.0, 0.0, 0.0));
        };
        let wraps_after_space = before.0.text_range().start != after.0.text_range().start;
        let (line, x) = if empty.holds_collapsed_space && wraps_after_space {
            before
        } else {
            after
        };
        let metrics = line.metrics();
        let bottom = if self.text.is_empty() {
            metrics.block_min_coord
        } else {
            metrics.block_max_coord
        };
        Some((x, metrics.block_min_coord, bottom))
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
    pub fn relative_offset(&self, tree: &crate::NodeTree, node: &Node) -> taffy::Point<f32> {
        if self.relative_inlines.is_empty() {
            return taffy::Point::ZERO;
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
        .map_or(taffy::Point::ZERO, |inline| inline.offset)
    }

    pub fn boxes_in_document_order(&self) -> impl Iterator<Item = (usize, NodeId)> + '_ {
        self.boxes.iter().map(|b| (b.text_index, b.node_id))
    }
}

pub use crate::parley_web::{INLINE_BOX_CHAR, TextOffsetMap};

impl std::fmt::Debug for TextLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "TextLayout")
    }
}
