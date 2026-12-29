use std::range::Range;

use parley::{
    BaseDirection, Brush, FloatedBox, InlineBox, Layout, StyleProperty, StyleRunBuilder, TextStyle,
    WhiteSpaceCollapse,
};
use parley_engine::LineBreakConfig;

use super::bidi::{arrange_edges, is_formatting_code};
use super::collapse::{
    CollapsedText, Collapser, SpanStyle, TransformedText, WhiteSpace, push_nested_style,
};
use super::line_breaks::{
    BreakRules, InlineEdge, InlineSide, PhysicalSide, StyledRun, WrapBoundary,
    place_breaks_around_edges,
};
use super::{CaseTransform, INLINE_BOX_CHAR, TextOffsetMap, TextTransformer};

#[derive(Debug, Default)]
pub struct InlineBuilderScratch {
    transformer: TextTransformer,
    spans: Vec<Span>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextAnchor(pub(crate) usize);

pub struct BuiltText {
    pub text: String,
    pub offset_map: TextOffsetMap,
    pub(crate) anchors: Vec<usize>,
    pub(crate) edge_sides: Vec<PhysicalSide>,
}

impl BuiltText {
    #[must_use]
    pub fn index_of(&self, anchor: TextAnchor) -> usize {
        self.anchors[anchor.0]
    }
}

pub struct InlineBuilder<'a, B: Brush> {
    runs: StyleRunBuilder<'a, B>,
    scratch: &'a mut InlineBuilderScratch,
    collapser: Collapser,
    base_direction: BaseDirection,
}

#[derive(Debug)]
struct Span {
    style: u16,
    line_break: LineBreakConfig,
    white_space: WhiteSpace,
    transform: CaseTransform,
    letter_spaced: bool,
}

impl Span {
    fn style(&self) -> SpanStyle {
        SpanStyle {
            style: self.style,
            breaks: BreakRules {
                config: self.line_break,
                after_every_space: self.white_space.collapse == WhiteSpaceCollapse::BreakSpaces,
                wrap: self.white_space.wrap,
            },
            letter_spaced: self.letter_spaced,
        }
    }
}

fn line_break_config<B: Brush>(style: &TextStyle<'_, '_, B>) -> LineBreakConfig {
    LineBreakConfig {
        word_break: style.word_break,
        line_break: style.line_break,
        language: style.locale,
    }
}

// https://drafts.csswg.org/css-text-4/#letter-spacing-property — inline box boundaries and zero-width formatting characters get no spacing
fn remove_zero_width_spacing(
    text: &str,
    runs: &mut Vec<StyledRun>,
    edges: &[InlineEdge],
    builder: &mut StyleRunBuilder<'_, impl Brush>,
) {
    if !runs.iter().any(|run| run.style.letter_spaced)
        || (edges.is_empty() && !text.contains(is_formatting_code))
    {
        return;
    }
    let is_zero_width = |index: usize, c: char| {
        is_formatting_code(c)
            || (c == INLINE_BOX_CHAR
                && edges
                    .binary_search_by_key(&index, |edge| edge.index)
                    .is_ok())
    };
    let mut split = Vec::with_capacity(runs.len());
    for run in runs.drain(..) {
        let mut zero_width = text[run.range]
            .char_indices()
            .map(|(index, c)| (run.range.start + index, c))
            .filter(|&(index, c)| is_zero_width(index, c))
            .peekable();
        if !run.style.letter_spaced || zero_width.peek().is_none() {
            split.push(run);
            continue;
        }
        let unspaced = SpanStyle {
            style: push_nested_style(
                builder,
                run.style.style,
                [StyleProperty::LetterSpacing(0.0)],
            ),
            letter_spaced: false,
            ..run.style
        };
        let mut start = run.range.start;
        for (index, c) in zero_width {
            if start < index {
                split.push(StyledRun {
                    style: run.style,
                    range: Range::from(start..index),
                });
            }
            start = index + c.len_utf8();
            split.push(StyledRun {
                style: unspaced,
                range: Range::from(index..start),
            });
        }
        if start < run.range.end {
            split.push(StyledRun {
                style: run.style,
                range: Range::from(start..run.range.end),
            });
        }
    }
    *runs = split;
}

impl<'a, B: Brush> InlineBuilder<'a, B> {
    pub fn new(
        mut runs: StyleRunBuilder<'a, B>,
        scratch: &'a mut InlineBuilderScratch,
        root_style: TextStyle<'_, '_, B>,
        root_transform: CaseTransform,
        text: String,
    ) -> Self {
        scratch.transformer.word_break(0);
        let white_space = WhiteSpace::from_style(&root_style);
        let line_break = line_break_config(&root_style);
        let letter_spaced = root_style.letter_spacing != 0.0;
        let style = runs.push_style(root_style, None);
        scratch.spans.clear();
        scratch.spans.push(Span {
            style,
            line_break,
            white_space,
            transform: root_transform,
            letter_spaced,
        });
        Self {
            runs,
            scratch,
            collapser: Collapser::with_text(text),
            base_direction: BaseDirection::Auto,
        }
    }

    pub fn push_span(&mut self, style: TextStyle<'_, '_, B>, transform: CaseTransform) {
        let parent = self.scratch.spans.last().unwrap();
        let white_space = WhiteSpace::from_style(&style);
        let line_break = line_break_config(&style);
        let letter_spaced = style.letter_spacing != 0.0;
        let style = self.runs.push_style(style, Some(parent.style));
        self.open_span(Span {
            style,
            line_break,
            white_space,
            transform,
            letter_spaced,
        });
    }

    pub fn push_modified_span<'p>(
        &mut self,
        properties: impl IntoIterator<Item = StyleProperty<'p, B>>,
        transform: CaseTransform,
    ) {
        let parent = self.scratch.spans.last().unwrap();
        let mut white_space = parent.white_space;
        let line_break = parent.line_break;
        let letter_spaced = parent.letter_spaced;
        let style = push_nested_style(
            &mut self.runs,
            parent.style,
            properties
                .into_iter()
                .inspect(|property| white_space.apply(property)),
        );
        self.open_span(Span {
            style,
            line_break,
            white_space,
            transform,
            letter_spaced,
        });
    }

    fn open_span(&mut self, span: Span) {
        let outer_wrap = self.scratch.spans.last().unwrap().white_space.wrap;
        if span.white_space.wrap != outer_wrap {
            self.collapser
                .push_wrap_boundary(InlineSide::Start, outer_wrap);
        }
        self.scratch.spans.push(span);
    }

    pub fn pop_span(&mut self) {
        assert!(
            self.scratch.spans.len() > 1,
            "InlineBuilder::pop_span called without an open span"
        );
        let span = self.scratch.spans.pop().unwrap();
        let outer_wrap = self.scratch.spans.last().unwrap().white_space.wrap;
        if span.white_space.wrap != outer_wrap {
            self.collapser
                .push_wrap_boundary(InlineSide::End, outer_wrap);
        }
    }

    #[inline]
    fn current_style(&self) -> SpanStyle {
        self.scratch.spans.last().unwrap().style()
    }

    #[inline]
    pub fn push_text(&mut self, node: u64, source: &str) {
        let style = self.current_style();
        let span = self.scratch.spans.last().unwrap();
        let white_space = span.white_space;
        let (text, changes) = self.scratch.transformer.transform(
            source,
            &span.transform,
            self.collapser.text(),
            self.collapser.has_pending_whitespace(),
        );
        self.collapser.push_text(
            &mut self.runs,
            style,
            node,
            source,
            TransformedText { text, changes },
            white_space,
        );
    }

    pub fn push_generated_text(&mut self, node: u64, text: &str) {
        let white_space = self.scratch.spans.last().unwrap().white_space;
        let style = self.current_style();
        self.collapser
            .push_generated(&mut self.runs, style, node, text, white_space);
    }

    pub fn push_line_break(&mut self, node: u64) {
        let style = self.current_style();
        self.collapser.push_line_break(style, node);
        self.push_word_boundary();
    }

    pub fn push_inline_box(&mut self, node: u64, inline_box: InlineBox) -> TextAnchor {
        let style = self.current_style();
        self.collapser
            .push_inline_box(&mut self.runs, style, node, inline_box);
        let anchor = self.collapser.push_anchor();
        self.push_word_boundary();
        anchor
    }

    // https://drafts.csswg.org/css-inline-3/#inline-boxes
    pub fn push_inline_edge(&mut self, side: InlineSide, rtl: bool, inline_box: InlineBox) {
        let mut spans = self.scratch.spans.iter().rev().map(Span::style);
        let (inner, outer) = (spans.next().unwrap(), spans.next().unwrap());
        self.collapser
            .push_inline_edge(inner, outer, side, rtl, inline_box);
    }

    // https://drafts.csswg.org/css-writing-modes-4/#bidi-control-codes-injection-table
    pub fn push_bidi_controls(&mut self, side: InlineSide, controls: &str) {
        let mut spans = self.scratch.spans.iter().rev().map(Span::style);
        let inner = spans.next().unwrap();
        let style = spans.next().unwrap_or(inner);
        for c in controls.chars() {
            self.collapser.push_bidi_control(style, side, c);
        }
    }

    pub fn push_floated_box(&mut self, node: u64, floated_box: FloatedBox) {
        self.collapser.push_floated_box(node, floated_box);
    }

    pub fn push_out_of_flow_box(&mut self, node: u64) -> TextAnchor {
        self.collapser.push_out_of_flow_box(node)
    }

    pub fn push_anchor(&mut self) -> TextAnchor {
        self.collapser.push_anchor()
    }

    pub fn push_word_boundary(&mut self) {
        self.scratch
            .transformer
            .word_break(self.collapser.text().len());
    }

    #[must_use]
    pub fn text(&self) -> &str {
        self.collapser.text()
    }

    #[must_use]
    pub fn has_pending_whitespace(&self) -> bool {
        self.collapser.has_pending_whitespace()
    }

    pub fn set_base_direction(&mut self, base_direction: BaseDirection) {
        self.base_direction = base_direction;
        self.runs.set_base_direction(base_direction);
    }

    pub fn build_into(mut self, layout: &mut Layout<B>) -> BuiltText {
        let mut collapsed = self.collapser.finish();
        let edge_sides = arrange_edges(&mut collapsed, self.base_direction);
        let CollapsedText {
            text,
            map,
            mut runs,
            edges,
            edge_boxes,
            boxes,
            floats,
            anchors,
            wrap_boundaries,
        } = collapsed;
        let wrap_boundaries: Vec<WrapBoundary> = wrap_boundaries
            .into_iter()
            .map(|(anchor, boundary)| WrapBoundary {
                index: anchors[anchor.0],
                ..boundary
            })
            .collect();
        let box_indices: Vec<usize> = boxes.iter().map(|inline_box| inline_box.index).collect();
        remove_zero_width_spacing(&text, &mut runs, &edges, &mut self.runs);
        place_breaks_around_edges(
            &text,
            &mut runs,
            &edges,
            &wrap_boundaries,
            &box_indices,
            &mut self.runs,
        );
        for run in &runs {
            self.runs.push_style_run(run.style.style, run.range);
        }
        for inline_box in boxes.into_iter().chain(edge_boxes) {
            self.runs.push_inline_box(inline_box);
        }
        for floated_box in floats {
            self.runs.push_floated_box(floated_box);
        }
        self.runs.build_into(layout, &text);
        BuiltText {
            text,
            offset_map: map.finish(),
            anchors,
            edge_sides,
        }
    }
}
