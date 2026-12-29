use dom::NodeId;
use parley::{PositionedLayoutItem, VerticalAlign};
use servo_style::computed_values::white_space_collapse::T as WhiteSpaceCollapse;
use smallvec::SmallVec;
use std::range::Range;
use style::CopyStyleGetters;

use crate::node::{BoxEdges, ContentArea, InlineElement, InlineLayoutBoxKind, Node, TextLayout};
use crate::parley_web::{PhysicalSide, is_formatting_code};
use crate::text::parley::stylo_to_parley;
use crate::{LayoutNodeExt, LayoutTable, NodeTree, StyleTable};

/// <https://drafts.csswg.org/css-break-4/#box-fragment>
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct InlineFragment {
    pub node_id: NodeId,
    pub border_box: taffy::Rect<f32>,
    pub edges: BoxEdges,
    pub cut_sides: taffy::Rect<bool>,
}

#[derive(Clone, Copy)]
struct Extent {
    left: f32,
    right: f32,
    own_edge: Option<PhysicalSide>,
}

struct LineItem {
    owner: Option<NodeId>,
    extent: Extent,
    baseline: Option<f32>,
    content_area: Option<ContentArea>,
}

struct OpenFragment<'a> {
    index: usize,
    inline: &'a InlineElement,
    first: Extent,
    last: Extent,
    single: bool,
    own_baseline: Option<f32>,
    descendant_baseline: Option<f32>,
    content_area: Option<ContentArea>,
}

#[derive(Clone, Copy)]
struct LineFragment<'a> {
    inline: &'a InlineElement,
    line: usize,
    rect: taffy::Rect<f32>,
    has_left: bool,
    has_right: bool,
}

pub(crate) struct InlineFragments<'a> {
    pub(crate) tree: &'a NodeTree,
    pub(crate) styles: &'a StyleTable,
    pub(crate) layout: &'a LayoutTable,
    pub(crate) root: &'a Node,
    pub(crate) text: &'a TextLayout,
}

impl<'a> InlineFragments<'a> {
    // https://drafts.csswg.org/css-inline-3/#line-boxes
    pub(crate) fn of(&self, wanted: impl Fn(&InlineElement) -> bool) -> Vec<InlineFragment> {
        self.wanted_fragments(wanted)
            .into_iter()
            .map(|fragment| self.to_physical(fragment))
            .collect()
    }

    pub(crate) fn line_boxes(
        &self,
        offset: impl Fn(&Node) -> taffy::Point<f32>,
    ) -> Vec<(NodeId, taffy::Rect<f32>)> {
        let scale = self.text.layout.scale();
        self.wanted_fragments(|inline| inline.edges.is_some())
            .into_iter()
            .map(|LineFragment { inline, rect, .. }| {
                let offset = offset(&self.tree[inline.node_id]);
                let rect = taffy::Rect {
                    left: rect.left / scale + offset.x,
                    top: rect.top / scale + offset.y + self.text.block_offset,
                    right: rect.right / scale + offset.x,
                    bottom: rect.bottom / scale + offset.y + self.text.block_offset,
                };
                (inline.node_id, rect)
            })
            .collect()
    }

    fn wanted_fragments(&self, wanted: impl Fn(&InlineElement) -> bool) -> Vec<LineFragment<'a>> {
        let mut wanted: SmallVec<[&InlineElement; 4]> = self
            .text
            .inlines
            .iter()
            .filter(|inline| wanted(inline))
            .collect();
        if wanted.is_empty() {
            return Vec::new();
        }
        wanted.sort_unstable_by_key(|inline| inline.node_id);
        let mut fragments = self.line_fragments(&wanted);
        mark_ends(&mut fragments);
        for inline in wanted {
            if !fragments
                .iter()
                .any(|fragment| fragment.inline.node_id == inline.node_id)
            {
                fragments.extend(self.empty_fragment(inline));
            }
        }
        if let Some(clamped) = &self.text.clamped_lines {
            fragments.retain(|fragment| fragment.line < clamped.visible_lines);
        }
        fragments
    }

    fn line_fragments(&self, wanted: &[&'a InlineElement]) -> Vec<LineFragment<'a>> {
        let mut fragments = Vec::new();
        let last_clamped_line = self
            .text
            .clamped_lines
            .as_ref()
            .and_then(|clamped| clamped.visible_lines.checked_sub(1));
        for (line_index, line) in self.text.layout.lines().enumerate() {
            let line_baseline = line.metrics().baseline;
            let mut open: SmallVec<[OpenFragment<'a>; 4]> = SmallVec::new();
            let content = self.line_content(&line, last_clamped_line == Some(line_index));
            for item in line.items() {
                if self.is_invisible(&item) {
                    continue;
                }
                let mut item = self.line_item(&item);
                item.extent.left = item.extent.left.clamp(content.start, content.end);
                item.extent.right = item.extent.right.clamp(content.start, content.end);
                let path = self.wanted_path(&item, wanted);
                let shared = open
                    .iter()
                    .zip(&path)
                    .take_while(|(open, (inline, _))| open.inline.node_id == inline.node_id)
                    .count();
                self.close(&mut open, shared, line_baseline, &mut fragments);
                for (depth, &(inline, is_aligned)) in path.iter().enumerate() {
                    let is_own = item.owner == Some(inline.node_id);
                    let extent = Extent {
                        own_edge: item.extent.own_edge.filter(|_| is_own),
                        ..item.extent
                    };
                    if depth >= shared {
                        open.push(OpenFragment {
                            index: fragments.len(),
                            inline,
                            first: extent,
                            last: extent,
                            single: true,
                            own_baseline: None,
                            descendant_baseline: None,
                            content_area: None,
                        });
                        fragments.push(LineFragment {
                            inline,
                            line: line_index,
                            rect: taffy::Rect::ZERO,
                            has_left: false,
                            has_right: false,
                        });
                    } else {
                        open[depth].last = extent;
                        open[depth].single = false;
                    }
                    let open = &mut open[depth];
                    if is_own {
                        open.own_baseline = open.own_baseline.or(item.baseline);
                        open.content_area = open.content_area.or(item.content_area);
                    } else if is_aligned {
                        open.descendant_baseline = open.descendant_baseline.or(item.baseline);
                    }
                }
            }
            self.close(&mut open, 0, line_baseline, &mut fragments);
        }
        fragments
    }

    // https://drafts.csswg.org/css-text-3/#white-space-phase-2 — a collapsible space at the end of a line is removed, while Parley keeps it as a hanging space
    // https://drafts.csswg.org/css-overflow-4/#block-ellipsis
    fn line_content(
        &self,
        line: &parley::Line<'_, crate::node::TextBrush>,
        ends_with_ellipsis: bool,
    ) -> Range<f32> {
        let mut bounds: Option<Range<f32>> = None;
        let mut last: Option<(usize, NodeId)> = None;
        for item in line.items() {
            let Extent { left, right, .. } = self.line_item(&item).extent;
            let bounds = bounds.get_or_insert(Range::from(left..right));
            bounds.start = bounds.start.min(left);
            bounds.end = bounds.end.max(right);
            if let PositionedLayoutItem::GlyphRun(run) = &item {
                let end = run.run().text_range().end;
                if last.is_none_or(|(last_end, _)| last_end < end) {
                    last = Some((end, run.style().brush.id));
                }
            }
        }
        let mut bounds = bounds.unwrap_or(Range::from(0.0..0.0));
        let hanging = line.metrics().hanging_advance;
        let is_removed = hanging > 0.0
            && (ends_with_ellipsis
                || last
                    .filter(|&(end, _)| self.text.text[..end].ends_with(' '))
                    .and_then(|(_, id)| self.styles.primary_styles(id))
                    .is_some_and(|style| {
                        matches!(
                            style.clone_white_space_collapse(),
                            WhiteSpaceCollapse::Collapse | WhiteSpaceCollapse::PreserveBreaks
                        )
                    }));
        if is_removed {
            if self.text.layout.is_rtl() {
                bounds.start = (bounds.start + hanging).min(bounds.end);
            } else {
                bounds.end = (bounds.end - hanging).max(bounds.start);
            }
        }
        let cut = self
            .text
            .clamped_lines
            .as_ref()
            .filter(|_| ends_with_ellipsis)
            .and_then(|clamped| clamped.cut);
        if let Some(cut) = cut {
            if self.text.layout.is_rtl() {
                bounds.start = cut;
            } else {
                bounds.end = cut;
            }
        }
        bounds
    }

    // https://www.unicode.org/reports/tr9/#Directional_Formatting_Codes
    fn is_invisible(&self, item: &PositionedLayoutItem<'_, crate::node::TextBrush>) -> bool {
        let PositionedLayoutItem::GlyphRun(run) = item else {
            return false;
        };
        run.advance() <= 0.0 && self.text.text[run.run().text_range()].contains(is_formatting_code)
    }

    fn line_item(&self, item: &PositionedLayoutItem<'_, crate::node::TextBrush>) -> LineItem {
        match item {
            PositionedLayoutItem::GlyphRun(run) => {
                let metrics = run.span_metrics();
                LineItem {
                    owner: Some(run.style().brush.id),
                    extent: Extent {
                        left: run.offset(),
                        right: run.offset() + run.advance(),
                        own_edge: None,
                    },
                    baseline: Some(run.baseline()),
                    content_area: Some(ContentArea {
                        ascent: metrics.ascent,
                        descent: metrics.descent,
                    }),
                }
            }
            PositionedLayoutItem::InlineBox(inline_box) => {
                let placed = self.text.placed_box(inline_box);
                let extent = Extent {
                    left: inline_box.x,
                    right: inline_box.x + inline_box.width,
                    own_edge: None,
                };
                if let InlineLayoutBoxKind::Edge(side) = placed.kind {
                    LineItem {
                        owner: Some(placed.node_id),
                        extent: Extent {
                            own_edge: Some(side),
                            ..extent
                        },
                        baseline: Some(inline_box.y),
                        content_area: None,
                    }
                } else {
                    LineItem {
                        owner: self.tree[placed.node_id].flat_parent(self.tree),
                        extent,
                        baseline: None,
                        content_area: None,
                    }
                }
            }
        }
    }

    fn wanted_path(
        &self,
        item: &LineItem,
        wanted: &[&'a InlineElement],
    ) -> SmallVec<[(&'a InlineElement, bool); 4]> {
        let mut path = SmallVec::new();
        let mut is_aligned = true;
        let mut current = item.owner;
        while let Some(id) = current.filter(|&id| id != self.root.id) {
            if let Ok(index) = wanted.binary_search_by_key(&id, |inline| inline.node_id) {
                path.push((wanted[index], is_aligned));
            }
            is_aligned = is_aligned
                && self.styles.primary_styles(id).is_none_or(|style| {
                    stylo_to_parley::vertical_align(&style) == VerticalAlign::default()
                });
            current = self.tree[id].flat_parent(self.tree);
        }
        path.reverse();
        path
    }

    fn close(
        &self,
        open: &mut SmallVec<[OpenFragment<'a>; 4]>,
        keep: usize,
        line_baseline: f32,
        fragments: &mut [LineFragment<'a>],
    ) {
        for open in open.drain(keep..) {
            let edges = open.inline.edges.unwrap_or(BoxEdges::ZERO);
            let scale = self.text.layout.scale();
            // https://drafts.csswg.org/css-writing-modes-4/#bidi-box-model
            let (left_edge, right_edge) = if open.single {
                (
                    open.first
                        .own_edge
                        .filter(|side| *side == PhysicalSide::Left),
                    open.first
                        .own_edge
                        .filter(|side| *side == PhysicalSide::Right),
                )
            } else {
                (open.first.own_edge, open.last.own_edge)
            };
            let margin = |side: Option<PhysicalSide>| match side {
                Some(PhysicalSide::Left) => edges.margin.left * scale,
                Some(PhysicalSide::Right) => edges.margin.right * scale,
                None => 0.0,
            };
            let baseline = open
                .own_baseline
                .or(open.descendant_baseline)
                .unwrap_or(line_baseline);
            let area = open.content_area.or_else(|| self.content_area(open.inline));
            let left = open.first.left + margin(left_edge);
            fragments[open.index].rect = self.around_baseline(
                left,
                (open.last.right - margin(right_edge)).max(left),
                baseline,
                area,
                &edges,
            );
        }
    }

    // https://drafts.csswg.org/css-inline-3/#content-area
    fn around_baseline(
        &self,
        left: f32,
        right: f32,
        baseline: f32,
        area: Option<ContentArea>,
        edges: &BoxEdges,
    ) -> taffy::Rect<f32> {
        let scale = self.text.layout.scale();
        let (ascent, descent) = area.map_or((0.0, 0.0), |area| (area.ascent, area.descent));
        taffy::Rect {
            left,
            right,
            top: baseline - ascent - (edges.padding.top + edges.border.top) * scale,
            bottom: baseline + descent + (edges.padding.bottom + edges.border.bottom) * scale,
        }
    }

    fn content_area(&self, inline: &InlineElement) -> Option<ContentArea> {
        inline.content_area.or_else(|| {
            self.text
                .visible_lines()
                .flat_map(|line| line.items())
                .find_map(|item| {
                    let item = self.line_item(&item);
                    item.content_area
                        .filter(|_| item.owner == Some(inline.node_id))
                })
        })
    }

    // https://drafts.csswg.org/css-inline-3/#invisible-line-boxes
    fn empty_fragment(&self, inline: &'a InlineElement) -> Option<LineFragment<'a>> {
        let position = self.text.empty_inline_position(|id| {
            std::iter::successors(Some(id), |&id| self.tree[id].flat_parent(self.tree))
                .take_while(|&id| id != self.root.id)
                .any(|id| id == inline.node_id)
        })?;
        let area = position
            .in_line_box
            .then(|| self.content_area(inline))
            .flatten();
        Some(LineFragment {
            inline,
            line: 0,
            rect: self.around_baseline(
                position.x,
                position.x,
                position.baseline,
                area,
                &BoxEdges::ZERO,
            ),
            has_left: true,
            has_right: true,
        })
    }

    fn to_physical(&self, fragment: LineFragment<'a>) -> InlineFragment {
        let LineFragment {
            inline,
            rect,
            has_left,
            has_right,
            ..
        } = fragment;
        // https://drafts.csswg.org/css-break-4/#break-decoration
        let present = |sides: taffy::Rect<f32>| taffy::Rect {
            left: if has_left { sides.left } else { 0.0 },
            right: if has_right { sides.right } else { 0.0 },
            ..sides
        };
        let border_box = self.tree[inline.node_id].line_rect_to_inline_root(
            self.tree,
            self.layout,
            self.root,
            self.text,
        )(rect);
        InlineFragment {
            node_id: inline.node_id,
            border_box,
            edges: inline.edges.unwrap_or(BoxEdges::ZERO).map(|sides| {
                self.root
                    .line_sides_to_physical(self.layout, present(sides))
            }),
            cut_sides: self.root.line_sides_to_physical(
                self.layout,
                taffy::Rect {
                    left: !has_left,
                    right: !has_right,
                    top: false,
                    bottom: false,
                },
            ),
        }
    }
}

// https://drafts.csswg.org/css-break-4/#break-decoration
// https://drafts.csswg.org/css-writing-modes-4/#bidi-box-model
fn mark_ends(fragments: &mut [LineFragment<'_>]) {
    let mut order: Vec<(NodeId, usize, usize)> = fragments
        .iter()
        .enumerate()
        .map(|(index, fragment)| (fragment.inline.node_id, fragment.line, index))
        .collect();
    order.sort_unstable();
    for of_one in order.chunk_by(|a, b| a.0 == b.0) {
        let (first, last) = (of_one[0], of_one[of_one.len() - 1]);
        let (left, right) = if fragments[first.2].inline.rtl {
            let on_line = |line: usize| of_one.iter().filter(move |fragment| fragment.1 == line);
            (
                on_line(last.1).next().unwrap_or(&last).2,
                on_line(first.1).next_back().unwrap_or(&first).2,
            )
        } else {
            (first.2, last.2)
        };
        fragments[left].has_left = true;
        fragments[right].has_right = true;
    }
}
