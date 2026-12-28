use std::range::Range;

use parley::{
    Brush, CollapsedSpace, FloatedBox, InlineBox, StyleProperty, StyleRunBuilder, TextStyle,
    TextWrapMode, VerticalAlign, WhiteSpaceCollapse,
};

use super::INLINE_BOX_CHAR;
use super::bidi::is_formatting_code;
use super::builder::TextAnchor;
use super::line_breaks::{BreakRules, EdgeKind, InlineEdge, InlineSide, StyledRun, WrapBoundary};
use super::offset_map::{TextOffsetMapBuilder, UnitKind};

#[must_use]
pub fn is_segment_break(c: char) -> bool {
    matches!(c, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

pub(crate) fn is_collapsible(mode: WhiteSpaceCollapse, c: char) -> bool {
    match mode {
        WhiteSpaceCollapse::Collapse => c.is_ascii_whitespace(),
        WhiteSpaceCollapse::PreserveBreaks => matches!(c, ' ' | '\t'),
        WhiteSpaceCollapse::Preserve | WhiteSpaceCollapse::BreakSpaces => false,
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct WhiteSpace {
    pub(crate) collapse: WhiteSpaceCollapse,
    pub(crate) collapsed_space: &'static str,
    pub(crate) wrap: bool,
}

impl WhiteSpace {
    pub(crate) fn from_style<B: Brush>(style: &TextStyle<'_, '_, B>) -> Self {
        Self {
            collapse: style.white_space_collapse,
            collapsed_space: collapsed_space(style.collapsed_space),
            wrap: style.text_wrap_mode == TextWrapMode::Wrap,
        }
    }

    pub(crate) fn apply<B: Brush>(&mut self, property: &StyleProperty<'_, B>) {
        match property {
            StyleProperty::WhiteSpaceCollapse(collapse) => self.collapse = *collapse,
            StyleProperty::CollapsedSpace(space) => self.collapsed_space = collapsed_space(*space),
            StyleProperty::TextWrapMode(wrap) => self.wrap = *wrap == TextWrapMode::Wrap,
            _ => {}
        }
    }
}

fn collapsed_space(space: CollapsedSpace) -> &'static str {
    match space {
        CollapsedSpace::Space => " ",
        CollapsedSpace::IdeographicSpace => "\u{3000}",
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct SpanStyle {
    pub(crate) style: u16,
    pub(crate) breaks: BreakRules,
    pub(crate) letter_spaced: bool,
}

// https://drafts.csswg.org/css-inline-3/#transverse-alignment — the text stays in the same inline box, so its alignment isn't applied again
pub(crate) fn push_nested_style<'p, B: Brush>(
    runs: &mut StyleRunBuilder<'_, B>,
    base: u16,
    properties: impl IntoIterator<Item = StyleProperty<'p, B>>,
) -> u16 {
    runs.push_modified_style(
        base,
        Some(base),
        [StyleProperty::VerticalAlign(VerticalAlign::BASELINE)]
            .into_iter()
            .chain(properties),
    )
}

struct PendingWhiteSpace {
    kept_unit: usize,
    style: SpanStyle,
    space: &'static str,
    start_wrap: bool,
    wrap: bool,
}

enum Held {
    Edge {
        inner: SpanStyle,
        outer: SpanStyle,
        side: InlineSide,
        rtl: bool,
        inline_box: InlineBox,
    },
    Control {
        c: char,
        style: SpanStyle,
        side: InlineSide,
    },
    Float(FloatedBox),
    Anchor(TextAnchor),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct TextChange {
    pub source: Range<usize>,
    pub text: Range<usize>,
}

#[derive(Clone, Copy)]
pub(crate) struct TransformedText<'a> {
    pub(crate) text: &'a str,
    pub(crate) changes: &'a [TextChange],
}

pub(crate) struct CollapsedText {
    pub(crate) text: String,
    pub(crate) map: TextOffsetMapBuilder,
    pub(crate) runs: Vec<StyledRun>,
    pub(crate) edges: Vec<InlineEdge>,
    pub(crate) edge_boxes: Vec<InlineBox>,
    pub(crate) boxes: Vec<InlineBox>,
    pub(crate) floats: Vec<FloatedBox>,
    pub(crate) anchors: Vec<usize>,
    pub(crate) wrap_boundaries: Vec<(TextAnchor, WrapBoundary)>,
}

pub(crate) struct Collapser {
    map: TextOffsetMapBuilder,
    text: String,
    runs: Vec<StyledRun>,
    edges: Vec<InlineEdge>,
    edge_boxes: Vec<InlineBox>,
    boxes: Vec<InlineBox>,
    floats: Vec<FloatedBox>,
    after_forced_break: bool,
    after_collapsible_space: bool,
    pending: Option<PendingWhiteSpace>,
    held: Vec<Held>,
    anchors: Vec<usize>,
    wrap_boundaries: Vec<(TextAnchor, WrapBoundary)>,
    next_change: usize,
    wrappable_style: Option<(u16, u16)>,
}

impl Collapser {
    pub(crate) fn with_text(mut text: String) -> Self {
        text.clear();
        Self {
            map: TextOffsetMapBuilder::default(),
            text,
            runs: Vec::new(),
            edges: Vec::new(),
            edge_boxes: Vec::new(),
            boxes: Vec::new(),
            floats: Vec::new(),
            after_forced_break: true,
            after_collapsible_space: false,
            pending: None,
            held: Vec::new(),
            anchors: Vec::new(),
            wrap_boundaries: Vec::new(),
            next_change: 0,
            wrappable_style: None,
        }
    }

    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn has_pending_whitespace(&self) -> bool {
        self.pending.is_some()
    }

    pub(crate) fn push_text(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
        node: u64,
        source: &str,
        transformed: TransformedText<'_>,
        white_space: WhiteSpace,
    ) {
        let TransformedText { text, changes } = transformed;
        self.map.begin_node(node);
        if !text.is_empty() {
            self.next_change = 0;
            self.collapse(runs, style, text, changes, white_space);
        }
        self.map.end_node(source.len(), self.text.len());
    }

    pub(crate) fn push_generated(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
        node: u64,
        text: &str,
        white_space: WhiteSpace,
    ) {
        let generated = TextChange {
            source: Range::from(0..0),
            text: Range::from(0..text.len()),
        };
        self.push_text(
            runs,
            style,
            node,
            "",
            TransformedText {
                text,
                changes: &[generated],
            },
            white_space,
        );
    }

    pub(crate) fn push_line_break(&mut self, style: SpanStyle, node: u64) {
        self.map.begin_node(node);
        self.discard_pending();
        let start = self.text.len();
        self.map.push(UnitKind::Identity, 0, start);
        self.text.push('\n');
        self.push_run(style, start);
        self.after_forced_break = true;
        self.after_collapsible_space = false;
        self.map.end_node(1, self.text.len());
    }

    pub(crate) fn push_inline_box(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
        node: u64,
        mut inline_box: InlineBox,
    ) {
        self.map.begin_node(node);
        self.flush(runs);
        inline_box.index = self.text.len();
        self.map.push(UnitKind::Variable, 0, inline_box.index);
        self.push_box_char(style);
        self.boxes.push(inline_box);
        self.after_forced_break = false;
        self.after_collapsible_space = false;
        self.map.end_node(1, self.text.len());
    }

    // https://drafts.csswg.org/css-text-3/#white-space-phase-2 — an edge waits for the next content, because a collapsible space before it is dropped at the end of a line
    pub(crate) fn push_inline_edge(
        &mut self,
        inner: SpanStyle,
        outer: SpanStyle,
        side: InlineSide,
        rtl: bool,
        inline_box: InlineBox,
    ) {
        self.held.push(Held::Edge {
            inner,
            outer,
            side,
            rtl,
            inline_box,
        });
    }

    // https://drafts.csswg.org/css-writing-modes-4/#bidi-control-codes-injection-table
    pub(crate) fn push_bidi_control(&mut self, style: SpanStyle, side: InlineSide, c: char) {
        self.held.push(Held::Control { c, style, side });
    }

    pub(crate) fn push_anchor(&mut self) -> TextAnchor {
        let anchor = TextAnchor(self.anchors.len());
        self.anchors.push(self.text.len());
        if !self.held.is_empty() {
            self.held.push(Held::Anchor(anchor));
        }
        anchor
    }

    pub(crate) fn push_wrap_boundary(&mut self, side: InlineSide, outer_wrap: bool) {
        let anchor = self.push_anchor();
        self.wrap_boundaries.push((
            anchor,
            WrapBoundary {
                index: 0,
                side,
                outer_wrap,
            },
        ));
    }

    fn place_held(&mut self) {
        for held in std::mem::take(&mut self.held) {
            match held {
                Held::Edge {
                    inner,
                    outer,
                    side,
                    rtl,
                    inline_box,
                } => {
                    let index = self.text.len();
                    self.edges.push(InlineEdge {
                        index,
                        side,
                        style: inner,
                        outer,
                        kind: EdgeKind::Box { rtl },
                    });
                    self.edge_boxes.push(InlineBox {
                        index,
                        ..inline_box
                    });
                    self.push_box_char(inner);
                }
                Held::Control { c, style, side } => {
                    let index = self.text.len();
                    self.edges.push(InlineEdge {
                        index,
                        side,
                        style,
                        outer: style,
                        kind: EdgeKind::Control,
                    });
                    self.text.push(c);
                    self.push_run(style, index);
                }
                Held::Float(floated_box) => self.floats.push(FloatedBox {
                    index: self.text.len(),
                    ..floated_box
                }),
                Held::Anchor(TextAnchor(anchor)) => self.anchors[anchor] = self.text.len(),
            }
        }
    }

    fn discard_pending(&mut self) {
        self.pending = None;
        self.place_held();
    }

    fn push_box_char(&mut self, style: SpanStyle) {
        let index = self.text.len();
        self.text.push(INLINE_BOX_CHAR);
        self.push_run(style, index);
    }

    fn push_run(&mut self, style: SpanStyle, start: usize) {
        self.runs.push(StyledRun {
            style,
            range: Range::from(start..self.text.len()),
        });
    }

    pub(crate) fn push_floated_box(&mut self, node: u64, floated_box: FloatedBox) {
        self.map_out_of_flow_box(node);
        if self.held.is_empty() {
            self.floats.push(FloatedBox {
                index: self.text.len(),
                ..floated_box
            });
        } else {
            self.held.push(Held::Float(floated_box));
        }
    }

    pub(crate) fn push_out_of_flow_box(&mut self, node: u64) -> TextAnchor {
        self.map_out_of_flow_box(node);
        self.push_anchor()
    }

    fn map_out_of_flow_box(&mut self, node: u64) {
        self.map.begin_node(node);
        let index = self.text.len();
        self.map.push(UnitKind::Variable, 0, index);
        self.map.end_node(1, index);
    }

    pub(crate) fn finish(mut self) -> CollapsedText {
        let holds_edge = self
            .held
            .iter()
            .any(|held| matches!(held, Held::Edge { .. }));
        if self.text.is_empty() && !holds_edge {
            self.held
                .retain(|held| !matches!(held, Held::Control { .. }));
        }
        self.discard_pending();
        CollapsedText {
            text: self.text,
            map: self.map,
            runs: self.runs,
            edges: self.edges,
            edge_boxes: self.edge_boxes,
            boxes: self.boxes,
            floats: self.floats,
            anchors: self.anchors,
            wrap_boundaries: self.wrap_boundaries,
        }
    }

    fn collapse(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
        text: &str,
        changes: &[TextChange],
        white_space: WhiteSpace,
    ) {
        let mode = white_space.collapse;
        if !is_collapsible(mode, ' ') && !is_collapsible(mode, '\n') {
            if text.starts_with(is_segment_break) {
                self.discard_pending();
            }
            self.flush(runs);
            self.commit(
                style,
                text,
                changes,
                Range::from(0..text.len()),
                UnitKind::Identity,
            );
            return;
        }

        let mut pos = 0;
        while let Some(c) = text[pos..].chars().next() {
            let rest = &text[pos..];
            let run_len = rest
                .find(|c| !is_collapsible(mode, c))
                .unwrap_or(rest.len());
            if run_len > 0 {
                if self.pending.is_none() && !self.held.is_empty() {
                    self.place_held();
                }
                self.collapse_run(changes, pos, c.len_utf8(), run_len, style, white_space);
                pos += run_len;
            } else if is_segment_break(c) {
                self.discard_pending();
                self.commit(
                    style,
                    text,
                    changes,
                    Range::from(pos..pos + c.len_utf8()),
                    UnitKind::Identity,
                );
                pos += c.len_utf8();
            } else if is_formatting_code(c) {
                // https://drafts.csswg.org/css-text-3/#white-space-phase-1 — white space collapses as if the bidi formatting characters were not there
                let len = rest.find(|c| !is_formatting_code(c)).unwrap_or(rest.len());
                self.flush(runs);
                let state = (self.after_forced_break, self.after_collapsible_space);
                self.commit(
                    style,
                    text,
                    changes,
                    Range::from(pos..pos + len),
                    UnitKind::Identity,
                );
                (self.after_forced_break, self.after_collapsible_space) = state;
                pos += len;
            } else {
                let mut len = content_len(rest, mode);
                if white_space.collapsed_space == " " {
                    while rest.as_bytes().get(len) == Some(&b' ') {
                        let after_space = &rest[len + 1..];
                        if after_space.starts_with(is_formatting_code) {
                            break;
                        }
                        match content_len(after_space, mode) {
                            0 => break,
                            after => len += 1 + after,
                        }
                    }
                }
                self.flush(runs);
                self.commit(
                    style,
                    text,
                    changes,
                    Range::from(pos..pos + len),
                    UnitKind::CollapsibleText,
                );
                pos += len;
            }
        }
    }

    fn collapse_run(
        &mut self,
        changes: &[TextChange],
        pos: usize,
        first_len: usize,
        run_len: usize,
        style: SpanStyle,
        white_space: WhiteSpace,
    ) {
        let source = source_at(changes, pos);
        if let Some(pending) = &mut self.pending {
            pending.wrap |= white_space.wrap;
            self.map.push(UnitKind::Variable, source, self.text.len());
            return;
        }
        if self.after_collapsible_space {
            self.map.push(UnitKind::Variable, source, self.text.len());
            return;
        }
        let kept_unit = self.map.push(UnitKind::KeptSpace, source, self.text.len());
        self.pending = Some(PendingWhiteSpace {
            kept_unit,
            style,
            space: white_space.collapsed_space,
            start_wrap: white_space.wrap,
            wrap: white_space.wrap,
        });
        if first_len < run_len {
            let source = source_at(changes, pos + first_len);
            self.map.push(UnitKind::Variable, source, self.text.len());
        }
    }

    fn wrappable_style(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
    ) -> u16 {
        if let Some((base, wrappable)) = self.wrappable_style
            && base == style.style
        {
            return wrappable;
        }
        let wrappable = push_nested_style(
            runs,
            style.style,
            [StyleProperty::TextWrapMode(TextWrapMode::Wrap)],
        );
        self.wrappable_style = Some((style.style, wrappable));
        wrappable
    }

    fn flush(&mut self, runs: &mut StyleRunBuilder<'_, impl Brush>) {
        if let Some(pending) = self.pending.take()
            && !self.after_forced_break
        {
            self.push_pending_space(runs, &pending);
        }
        self.place_held();
    }

    fn push_pending_space(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        pending: &PendingWhiteSpace,
    ) {
        let start = self.text.len();
        self.text.push_str(pending.space);
        let style = if pending.wrap && !pending.start_wrap {
            SpanStyle {
                style: self.wrappable_style(runs, pending.style),
                breaks: BreakRules {
                    wrap: true,
                    ..pending.style.breaks
                },
                letter_spaced: pending.style.letter_spaced,
            }
        } else {
            pending.style
        };
        self.push_run(style, start);
        self.map.shift(pending.kept_unit + 1, pending.space.len());
        self.after_collapsible_space = true;
    }

    fn commit(
        &mut self,
        style: SpanStyle,
        text: &str,
        changes: &[TextChange],
        range: Range<usize>,
        exact: UnitKind,
    ) {
        let (base, start) = (self.text.len(), range.start);
        let layout = |at: usize| base + at - start;
        let mut next = self.next_change;
        while changes
            .get(next)
            .is_some_and(|change| change.text.start < start)
        {
            next += 1;
        }
        let starts_change = |next: usize, at: usize| {
            changes
                .get(next)
                .is_some_and(|change| change.text.start == at)
        };
        if !starts_change(next, start) {
            match changes.get(change_around(changes, start)) {
                Some(change) if change.text.start < start && start < change.text.end => {
                    self.map
                        .push(UnitKind::Variable, change.source.end, layout(start));
                    if change.text.end < range.end && !starts_change(next, change.text.end) {
                        self.map
                            .push(exact, change.source.end, layout(change.text.end));
                    }
                }
                _ => {
                    self.map
                        .push(exact, source_at(changes, start), layout(start));
                }
            }
        }
        while let Some(change) = changes.get(next).filter(|change| {
            change.text.start < range.end
                || (change.text.is_empty() && change.text.start == range.end)
        }) {
            next += 1;
            self.map.push(
                UnitKind::Variable,
                change.source.start,
                layout(change.text.start),
            );
            if change.text.end < range.end && !starts_change(next, change.text.end) {
                self.map
                    .push(exact, change.source.end, layout(change.text.end));
            }
        }
        self.next_change = next;
        self.push_out(style, &text[range]);
    }

    fn push_out(&mut self, style: SpanStyle, text: &str) {
        let start = self.text.len();
        self.text.push_str(text);
        self.push_run(style, start);
        self.after_forced_break = text.ends_with(is_segment_break);
        self.after_collapsible_space = false;
    }
}

#[inline]
fn change_around(changes: &[TextChange], pos: usize) -> usize {
    changes
        .partition_point(|change| change.text.start <= pos)
        .checked_sub(1)
        .unwrap_or(changes.len())
}

#[inline]
fn source_at(changes: &[TextChange], pos: usize) -> usize {
    match changes.get(change_around(changes, pos)) {
        None => pos,
        Some(change) if pos < change.text.end => {
            if pos == change.text.start {
                change.source.start
            } else {
                change.source.end
            }
        }
        Some(change) => change.source.end + (pos - change.text.end),
    }
}

fn content_len(text: &str, mode: WhiteSpaceCollapse) -> usize {
    text.find(|c| is_collapsible(mode, c) || is_segment_break(c))
        .unwrap_or(text.len())
}
