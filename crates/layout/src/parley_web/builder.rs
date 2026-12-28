use parley::{
    BaseDirection, Brush, FloatedBox, InlineBox, Layout, StyleProperty, StyleRunBuilder, TextStyle,
    WhiteSpaceCollapse,
};
use parley_engine::LineBreakConfig;

use super::bidi::{TextDirection, physical_sides};
use super::collapse::{
    CollapsedText, Collapser, SpanStyle, TransformedText, WhiteSpace, push_nested_style,
};
use super::line_breaks::{BreakRules, InlineSide, PhysicalSide, place_breaks_around_edges};
use super::{CaseTransform, TextOffsetMap, TextTransformer};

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
    boxes: Vec<usize>,
}

#[derive(Debug)]
struct Span {
    style: u16,
    line_break: LineBreakConfig,
    white_space: WhiteSpace,
    transform: CaseTransform,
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
        let style = runs.push_style(root_style, None);
        scratch.spans.clear();
        scratch.spans.push(Span {
            style,
            line_break,
            white_space,
            transform: root_transform,
        });
        Self {
            runs,
            scratch,
            collapser: Collapser::with_text(text),
            boxes: Vec::new(),
        }
    }

    pub fn push_span(&mut self, style: TextStyle<'_, '_, B>, transform: CaseTransform) {
        let parent = self.scratch.spans.last().unwrap();
        let white_space = WhiteSpace::from_style(&style);
        let line_break = line_break_config(&style);
        let style = self.runs.push_style(style, Some(parent.style));
        self.scratch.spans.push(Span {
            style,
            line_break,
            white_space,
            transform,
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
        let style = push_nested_style(
            &mut self.runs,
            parent.style,
            properties
                .into_iter()
                .inspect(|property| white_space.apply(property)),
        );
        self.scratch.spans.push(Span {
            style,
            line_break,
            white_space,
            transform,
        });
    }

    pub fn pop_span(&mut self) {
        assert!(
            self.scratch.spans.len() > 1,
            "InlineBuilder::pop_span called without an open span"
        );
        self.scratch.spans.pop();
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
        self.collapser.push_line_break(&mut self.runs, style, node);
        self.push_word_boundary();
    }

    pub fn push_inline_box(&mut self, node: u64, inline_box: InlineBox) -> TextAnchor {
        let style = self.current_style();
        let index = self
            .collapser
            .push_inline_box(&mut self.runs, style, node, inline_box);
        self.boxes.push(index);
        let anchor = self.collapser.push_anchor();
        self.push_word_boundary();
        anchor
    }

    // https://drafts.csswg.org/css-inline-3/#inline-boxes
    pub fn push_inline_edge(&mut self, side: InlineSide, rtl: bool, inline_box: InlineBox) {
        let direction = if rtl {
            TextDirection::Rtl
        } else {
            TextDirection::Ltr
        };
        let mut spans = self.scratch.spans.iter().rev().map(Span::style);
        let (inner, outer) = (spans.next().unwrap(), spans.next().unwrap());
        self.collapser
            .push_inline_edge(inner, outer, side, direction, inline_box);
    }

    pub fn push_floated_box(&mut self, node: u64, floated_box: FloatedBox) {
        self.collapser
            .push_floated_box(&mut self.runs, node, floated_box);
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

    pub fn push_shaping_split(&mut self) {
        self.runs.push_shaping_split(self.collapser.text().len());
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
        self.collapser.set_base_direction(base_direction);
        self.runs.set_base_direction(base_direction);
    }

    pub fn build_into(mut self, layout: &mut Layout<B>) -> BuiltText {
        let base_direction = self.collapser.base_direction();
        let CollapsedText {
            text,
            map,
            mut runs,
            edges,
            anchors,
        } = self.collapser.finish(&mut self.runs);
        place_breaks_around_edges(&text, &mut runs, &edges, &self.boxes, &mut self.runs);
        for run in &runs {
            self.runs.push_style_run(run.style.style, run.range);
        }
        self.runs.build_into(layout, &text);
        let edge_sides = physical_sides(&text, &edges, base_direction);
        BuiltText {
            text,
            offset_map: map,
            anchors,
            edge_sides,
        }
    }
}
