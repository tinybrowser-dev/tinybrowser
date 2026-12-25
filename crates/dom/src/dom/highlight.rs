// https://drafts.csswg.org/css-pseudo-4/#highlight-pseudos

use std::collections::HashMap;
use std::ops::Range;

use blitz_dom::{BaseDocument, CopyStyleGetters, HighlightColors, Highlights};
use style::color::AbsoluteColor;
use style::computed_values::visibility::T as Visibility;
use style::selector_parser::PseudoElement;

use crate::documents::{BlitzDocument, SelectionDirection, TextSelection};
use crate::dom::caret::{byte_offset, character_data, containing_root, is_selectable};
use crate::dom::range::BoundaryPoint;
use crate::dom::tree::BlitzId;

// https://drafts.csswg.org/css-pseudo-4/#highlight-styling — Chromium's active selection, #1967D2 blended with white to 80% opacity under white text
fn default_colors() -> HighlightColors {
    HighlightColors {
        background: AbsoluteColor::srgb_legacy(0, 65, 198, 0.8),
        color: Some(AbsoluteColor::WHITE),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HighlightKey {
    range: Option<(BoundaryPoint, BoundaryPoint)>,
    focused: Option<(BlitzId, TextSelection)>,
}

impl BlitzDocument {
    #[must_use]
    pub fn highlight_key(&self) -> HighlightKey {
        HighlightKey {
            range: self.selected_range(),
            focused: self
                .base
                .get_focussed_node_id()
                .map(|id| (id, self.text_selection(id))),
        }
    }

    pub fn sync_highlights(&mut self) {
        let mut highlights = Highlights::default();
        self.sync_text_control(&mut highlights);
        if let Some((start, end)) = self.selected_range() {
            Collector {
                base: &self.base,
                colors: HashMap::new(),
                highlights: &mut highlights,
            }
            .collect(start, end);
        }
        self.base.set_highlights(Some(highlights));
    }

    fn selected_range(&self) -> Option<(BoundaryPoint, BoundaryPoint)> {
        let selection = self.document_selection()?;
        let range = self.side.ranges.get(selection.range_slot)?;
        (range.start != range.end).then_some((range.start, range.end))
    }

    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#textFieldSelection
    fn sync_text_control(&mut self, highlights: &mut Highlights) {
        let Some(id) = self.base.get_focussed_node_id() else {
            return;
        };
        let Some(selection) = self.recorded_text_selection(id) else {
            return;
        };
        let Some(editor) = self
            .base
            .get_node(id)
            .and_then(|node| node.element_data())
            .and_then(|element| element.text_input_data())
            .map(|input| &input.editor)
        else {
            return;
        };
        if editor.is_composing() {
            return;
        }
        let start = byte_offset(editor.raw_text(), selection.start);
        let end = byte_offset(editor.raw_text(), selection.end);
        let (anchor, focus) = if selection.direction == SelectionDirection::Backward {
            (end, start)
        } else {
            (start, end)
        };
        self.base.sync_text_input_selection(id, anchor, focus);
        if start != end {
            let colors = Collector {
                base: &self.base,
                colors: HashMap::new(),
                highlights,
            }
            .colors(id);
            highlights.text_input = Some((id, colors));
        }
    }
}

struct Collector<'a> {
    base: &'a BaseDocument,
    colors: HashMap<BlitzId, HighlightColors>,
    highlights: &'a mut Highlights,
}

impl Collector<'_> {
    // https://dom.spec.whatwg.org/#contained
    fn collect(&mut self, start: BoundaryPoint, end: BoundaryPoint) {
        let (start_node, end_node) = (start.node.node, end.node.node);
        let start_is_text = self.text(start_node).is_some();
        let end_is_text = self.text(end_node).is_some();
        let mut current = if start_is_text {
            Some(start_node)
        } else {
            self.child(start_node, start.offset)
                .or_else(|| self.following(start_node))
        };
        let past_end = if end_is_text {
            self.following(end_node)
        } else {
            self.child(end_node, end.offset)
                .or_else(|| self.following(end_node))
        };
        while let Some(id) = current {
            if Some(id) == past_end {
                break;
            }
            if let Some(text) = self.text(id) {
                let from = if id == start_node {
                    byte_offset(text, start.offset)
                } else {
                    0
                };
                let to = if id == end_node {
                    byte_offset(text, end.offset)
                } else {
                    text.len()
                };
                self.add_text(id, from..to);
                current = self.following(id);
            } else if self.is_replaced(id) {
                self.add_replaced(id);
                current = self.following(id);
            } else {
                current = self.child(id, 0).or_else(|| self.following(id));
            }
        }
    }

    fn text(&self, id: BlitzId) -> Option<&str> {
        self.base.get_node(id).and_then(character_data)
    }

    fn child(&self, id: BlitzId, index: u32) -> Option<BlitzId> {
        self.base
            .get_node(id)?
            .children
            .get(index as usize)
            .copied()
    }

    // https://dom.spec.whatwg.org/#concept-tree-following
    fn following(&self, id: BlitzId) -> Option<BlitzId> {
        let mut current = id;
        loop {
            let parent = self.base.get_node(current)?.parent?;
            let siblings = &self.base.get_node(parent)?.children;
            let index = siblings.iter().position(|&child| child == current)?;
            if let Some(&next) = siblings.get(index + 1) {
                return Some(next);
            }
            current = parent;
        }
    }

    // https://html.spec.whatwg.org/multipage/rendering.html#replaced-elements
    fn is_replaced(&self, id: BlitzId) -> bool {
        self.base
            .get_node(id)
            .and_then(|node| node.element_data())
            .is_some_and(|element| {
                matches!(&*element.name.local, "img" | "svg" | "canvas" | "video")
            })
    }

    fn is_visible(&self, id: BlitzId) -> bool {
        self.base
            .get_node(id)
            .and_then(|node| node.primary_styles())
            .is_some_and(|style| style.clone_visibility() == Visibility::Visible)
    }

    fn add_text(&mut self, id: BlitzId, source: Range<usize>) {
        let Some(node) = self.base.get_node(id) else {
            return;
        };
        let Some(parent) = node.parent else {
            return;
        };
        if source.is_empty() || !self.is_visible(parent) || !is_selectable(self.base, id) {
            return;
        }
        let Some(root) = containing_root(self.base, id) else {
            return;
        };
        let Some(layout) = self
            .base
            .get_node(root)
            .and_then(|node| node.element_data())
            .and_then(|element| element.inline_layout_data.as_deref())
        else {
            return;
        };
        let (Some(start), Some(end)) = (
            layout.offset_map.layout_offset(id.as_u64(), source.start),
            layout.offset_map.layout_offset(id.as_u64(), source.end),
        ) else {
            return;
        };
        if start >= end {
            return;
        }
        let colors = self.colors(parent);
        let ranges = self.highlights.text.entry(root).or_default();
        match ranges.last_mut() {
            Some((previous, previous_colors))
                if previous.end == start && *previous_colors == colors =>
            {
                previous.end = end;
            }
            _ => ranges.push((start..end, colors)),
        }
    }

    fn add_replaced(&mut self, id: BlitzId) {
        if !self.is_visible(id) || !is_selectable(self.base, id) {
            return;
        }
        let colors = self.colors(id);
        self.highlights.replaced.insert(id, colors.background);
    }

    // https://drafts.csswg.org/css-pseudo-4/#highlight-cascade
    fn colors(&mut self, element: BlitzId) -> HighlightColors {
        if let Some(&colors) = self.colors.get(&element) {
            return colors;
        }
        let colors = self.authored_colors(element).unwrap_or_else(|| {
            self.base
                .get_node(element)
                .and_then(blitz_dom::Node::flat_parent)
                .map_or_else(default_colors, |parent| self.colors(parent))
        });
        self.colors.insert(element, colors);
        colors
    }

    fn authored_colors(&self, element: BlitzId) -> Option<HighlightColors> {
        let data = self
            .base
            .get_node(element)?
            .try_stylo_element_data()?
            .get()?;
        let originating = data.styles.get_primary()?.clone_color();
        let selection = data.styles.pseudos.get(&PseudoElement::Selection)?;
        let color = selection.clone_color();
        Some(HighlightColors {
            background: selection.resolve_color(&selection.get_background().background_color),
            color: (color != originating).then_some(color),
        })
    }
}
