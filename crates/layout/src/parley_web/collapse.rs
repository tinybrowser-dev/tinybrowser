use std::range::Range;

use parley::{
    BaseDirection, Brush, CollapsedSpace, FloatedBox, InlineBox, StyleProperty, StyleRunBuilder,
    TextStyle, TextWrapMode, VerticalAlign, WhiteSpaceCollapse,
};

use super::INLINE_BOX_CHAR;
use super::bidi::TextDirection;
use super::builder::TextAnchor;
use super::line_breaks::{BreakRules, InlineEdge, InlineSide, StyledRun};
use super::offset_map::{TextOffsetMap, TextOffsetMapBuilder, UnitKind};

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

#[derive(Clone, Copy)]
pub(crate) struct SpanStyle {
    pub(crate) style: u16,
    pub(crate) breaks: BreakRules,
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
        direction: TextDirection,
        inline_box: InlineBox,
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
    pub(crate) map: TextOffsetMap,
    pub(crate) runs: Vec<StyledRun>,
    pub(crate) edges: Vec<InlineEdge>,
    pub(crate) anchors: Vec<usize>,
}

pub(crate) struct Collapser {
    map: TextOffsetMapBuilder,
    text: String,
    runs: Vec<StyledRun>,
    edges: Vec<InlineEdge>,
    after_forced_break: bool,
    after_collapsible_space: bool,
    pending: Option<PendingWhiteSpace>,
    held: Vec<Held>,
    anchors: Vec<usize>,
    base_direction: BaseDirection,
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
            after_forced_break: true,
            after_collapsible_space: false,
            pending: None,
            held: Vec::new(),
            anchors: Vec::new(),
            base_direction: BaseDirection::Auto,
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

    pub(crate) fn push_line_break(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
        node: u64,
    ) {
        self.map.begin_node(node);
        self.discard_pending(runs);
        let start = self.text.len();
        self.map.push(UnitKind::Identity, 0, start);
        self.text.push('\n');
        self.push_run(style, start);
        self.after_forced_break = true;
        self.after_collapsible_space = false;
        self.map.end_node(1, self.text.len());
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "preserves layout/paint helper signature across callers"
    )]
    pub(crate) fn push_inline_box(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
        node: u64,
        inline_box: InlineBox,
    ) -> usize {
        self.map.begin_node(node);
        self.flush(runs, None);
        let index = self.text.len();
        self.map.push(UnitKind::Variable, 0, index);
        self.push_box_char(runs, style, &inline_box);
        self.after_forced_break = false;
        self.after_collapsible_space = false;
        self.map.end_node(1, self.text.len());
        index
    }

    pub(crate) fn base_direction(&self) -> BaseDirection {
        self.base_direction
    }

    pub(crate) fn set_base_direction(&mut self, base_direction: BaseDirection) {
        self.base_direction = base_direction;
    }

    // https://drafts.csswg.org/css-text-3/#white-space-phase-2 — an edge waits for the next content, because a collapsible space before it is dropped at the end of a line
    pub(crate) fn push_inline_edge(
        &mut self,
        inner: SpanStyle,
        outer: SpanStyle,
        side: InlineSide,
        direction: TextDirection,
        inline_box: InlineBox,
    ) {
        self.held.push(Held::Edge {
            inner,
            outer,
            side,
            direction,
            inline_box,
        });
    }

    pub(crate) fn push_anchor(&mut self) -> TextAnchor {
        let anchor = TextAnchor(self.anchors.len());
        self.anchors.push(self.text.len());
        if !self.held.is_empty() {
            self.held.push(Held::Anchor(anchor));
        }
        anchor
    }

    fn place_held(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        next: Option<TextDirection>,
    ) {
        if self.held.is_empty() {
            return;
        }
        let held = std::mem::take(&mut self.held);
        let previous = self
            .text
            .chars()
            .rev()
            .take_while(|&c| !is_segment_break(c))
            .find_map(TextDirection::of);
        let base = match self.base_direction {
            BaseDirection::Ltr => TextDirection::Ltr,
            BaseDirection::Rtl => TextDirection::Rtl,
            BaseDirection::Auto => previous.or(next).unwrap_or(TextDirection::Ltr),
        };
        // https://drafts.csswg.org/css-writing-modes-4/#bidi-algo — an inline box edge is reordered with the content next to it, while Parley treats its box as a neutral character
        // https://www.unicode.org/reports/tr9/#N1
        let needs_mark = previous.unwrap_or(base) != next.unwrap_or(base);
        // https://drafts.csswg.org/css-writing-modes-4/#bidi-box-model — an edge of a box with the base direction is already on its side
        let mark_of = |content: Option<TextDirection>, own: TextDirection| {
            content.filter(|&content| needs_mark && content != base && own == content)
        };
        let is_side = |held: &Held, wanted: InlineSide| matches!(held, Held::Edge { side, .. } if *side == wanted);
        let first_start = held
            .iter()
            .position(|held| is_side(held, InlineSide::Start));
        let last_end = held
            .iter()
            .take(first_start.unwrap_or(held.len()))
            .rposition(|held| is_side(held, InlineSide::End));
        for (position, held) in held.into_iter().enumerate() {
            match held {
                Held::Edge {
                    inner,
                    outer,
                    side,
                    direction: own,
                    inline_box,
                } => {
                    if Some(position) == first_start
                        && let Some(direction) = mark_of(next, own)
                    {
                        self.push_mark(outer, side, direction);
                    }
                    self.edges.push(InlineEdge {
                        index: self.text.len(),
                        side,
                        outer_wrap: outer.breaks.wrap,
                        is_mark: false,
                    });
                    self.push_box_char(runs, inner, &inline_box);
                    if Some(position) == last_end
                        && let Some(direction) = mark_of(previous, own)
                    {
                        self.push_mark(outer, side, direction);
                    }
                }
                Held::Float(floated_box) => runs.push_floated_box(FloatedBox {
                    index: self.text.len(),
                    ..floated_box
                }),
                Held::Anchor(TextAnchor(anchor)) => self.anchors[anchor] = self.text.len(),
            }
        }
    }

    fn push_mark(&mut self, outer: SpanStyle, side: InlineSide, direction: TextDirection) {
        let index = self.text.len();
        self.edges.push(InlineEdge {
            index,
            side,
            outer_wrap: outer.breaks.wrap,
            is_mark: true,
        });
        self.text.push(direction.mark());
        self.push_run(outer, index);
    }

    fn discard_pending(&mut self, runs: &mut StyleRunBuilder<'_, impl Brush>) {
        self.pending = None;
        self.place_held(runs, None);
    }

    fn push_box_char(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
        inline_box: &InlineBox,
    ) {
        let index = self.text.len();
        self.text.push(INLINE_BOX_CHAR);
        self.push_run(style, index);
        runs.push_inline_box(InlineBox {
            index,
            ..inline_box.clone()
        });
    }

    fn push_run(&mut self, style: SpanStyle, start: usize) {
        self.runs.push(StyledRun {
            style,
            range: Range::from(start..self.text.len()),
        });
    }

    pub(crate) fn push_floated_box(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        node: u64,
        floated_box: FloatedBox,
    ) {
        self.map_out_of_flow_box(node);
        if self.held.is_empty() {
            runs.push_floated_box(FloatedBox {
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

    pub(crate) fn finish(mut self, runs: &mut StyleRunBuilder<'_, impl Brush>) -> CollapsedText {
        self.discard_pending(runs);
        CollapsedText {
            text: self.text,
            map: self.map.finish(),
            runs: self.runs,
            edges: self.edges,
            anchors: self.anchors,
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
                self.discard_pending(runs);
            }
            self.flush(runs, TextDirection::of_text(text));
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
                    self.place_held(runs, TextDirection::of_text(rest));
                }
                self.collapse_run(changes, pos, c.len_utf8(), run_len, style, white_space);
                pos += run_len;
            } else if is_segment_break(c) {
                self.discard_pending(runs);
                self.commit(
                    style,
                    text,
                    changes,
                    Range::from(pos..pos + c.len_utf8()),
                    UnitKind::Identity,
                );
                pos += c.len_utf8();
            } else {
                let mut len = content_len(rest, mode);
                if white_space.collapsed_space == " " {
                    while rest.as_bytes().get(len) == Some(&b' ') {
                        match content_len(&rest[len + 1..], mode) {
                            0 => break,
                            after => len += 1 + after,
                        }
                    }
                }
                self.flush(runs, TextDirection::of_text(rest));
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

    fn flush(&mut self, runs: &mut StyleRunBuilder<'_, impl Brush>, next: Option<TextDirection>) {
        if let Some(pending) = self.pending.take()
            && !self.after_forced_break
        {
            self.push_pending_space(runs, &pending);
        }
        self.place_held(runs, next);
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
