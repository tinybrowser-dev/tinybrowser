use parley::{
    BaseDirection, Brush, DictionaryProvider, FloatedBox, InlineBox, Layout, LineBreakOverrideFn,
    StyleProperty, StyleRunBuilder, TextStyle,
};

use super::collapse::{Collapser, SpanStyle, TransformedText, WhiteSpace};
use super::{CaseTransform, TextOffsetMap, TextTransformer};

#[derive(Debug, Default)]
pub struct InlineBuilderScratch {
    transformer: TextTransformer,
    spans: Vec<Span>,
}

pub struct InlineBuilder<'a, B: Brush> {
    runs: StyleRunBuilder<'a, B>,
    scratch: &'a mut InlineBuilderScratch,
    collapser: Collapser,
}

#[derive(Debug)]
struct Span {
    style: u16,
    parent_style: Option<u16>,
    white_space: WhiteSpace,
    transform: CaseTransform,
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
        let style = runs.push_style(root_style, None);
        scratch.spans.clear();
        scratch.spans.push(Span {
            style,
            parent_style: None,
            white_space,
            transform: root_transform,
        });
        Self {
            runs,
            scratch,
            collapser: Collapser::with_text(text),
        }
    }

    pub fn push_span(&mut self, style: TextStyle<'_, '_, B>, transform: CaseTransform) {
        let parent = self.scratch.spans.last().unwrap();
        let white_space = WhiteSpace::from_style(&style);
        let parent_style = Some(parent.style);
        let style = self.runs.push_style(style, parent_style);
        self.open(style, parent_style, white_space, transform);
    }

    pub fn push_modified_span<'p>(
        &mut self,
        properties: impl IntoIterator<Item = StyleProperty<'p, B>>,
        transform: CaseTransform,
    ) {
        let parent = self.scratch.spans.last().unwrap();
        let mut white_space = parent.white_space;
        let parent_style = parent.parent_style;
        let style = self.runs.push_modified_style(
            parent.style,
            parent_style,
            properties
                .into_iter()
                .inspect(|property| white_space.apply(property)),
        );
        self.open(style, parent_style, white_space, transform);
    }

    fn open(
        &mut self,
        style: u16,
        parent_style: Option<u16>,
        white_space: WhiteSpace,
        transform: CaseTransform,
    ) {
        self.scratch.spans.push(Span {
            style,
            parent_style,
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
        let span = self.scratch.spans.last().unwrap();
        SpanStyle {
            style: span.style,
            parent: span.parent_style,
        }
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

    pub fn push_inline_box(&mut self, node: u64, inline_box: InlineBox) -> usize {
        let style = self.current_style();
        let index = self
            .collapser
            .push_inline_box(&mut self.runs, style, node, inline_box);
        self.push_word_boundary();
        index
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "preserves layout/paint helper signature across callers"
    )]
    pub fn push_floated_box(&mut self, node: u64, floated_box: FloatedBox) -> usize {
        let index = self.collapser.push_out_of_flow_box(node);
        self.runs.push_floated_box(FloatedBox {
            index,
            ..floated_box
        });
        index
    }

    pub fn push_out_of_flow_box(&mut self, node: u64) -> usize {
        self.collapser.push_out_of_flow_box(node)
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
        self.runs.set_base_direction(base_direction);
    }

    pub fn set_line_break_override(&mut self, overrides: Option<&'a LineBreakOverrideFn>) {
        self.runs.set_line_break_override(overrides);
    }

    pub fn set_dictionary_provider(&mut self, provider: Option<&'a dyn DictionaryProvider>) {
        self.runs.set_dictionary_provider(provider);
    }

    pub fn build_into(self, layout: &mut Layout<B>) -> (String, TextOffsetMap) {
        let (text, map) = self.collapser.finish();
        self.runs.build_into(layout, &text);
        (text, map)
    }
}
