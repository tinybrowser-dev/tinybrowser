use std::range::Range;

use parley::{
    Brush, CollapsedSpace, InlineBox, StyleProperty, StyleRunBuilder, TextStyle, TextWrapMode,
    WhiteSpaceCollapse,
};

use super::INLINE_BOX_CHAR;
use super::offset_map::{TextOffsetMap, TextOffsetMapBuilder, UnitKind};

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
    pub(crate) parent: Option<u16>,
}

struct PendingWhiteSpace {
    kept_unit: usize,
    style: SpanStyle,
    space: &'static str,
    start_wrap: bool,
    wrap: bool,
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

#[derive(Default)]
pub(crate) struct Collapser {
    map: TextOffsetMapBuilder,
    text: String,
    ends_with_break: bool,
    pending: Option<PendingWhiteSpace>,
    next_change: usize,
    wrappable_style: Option<(u16, u16)>,
}

impl Collapser {
    pub(crate) fn with_text(mut text: String) -> Self {
        text.clear();
        Self {
            text,
            ..Self::default()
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
        self.pending = None;
        let start = self.text.len();
        self.map.push(UnitKind::Identity, 0, start);
        self.text.push('\n');
        runs.push_style_run(style.style, start..self.text.len());
        self.ends_with_break = true;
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
        self.flush(runs);
        let index = self.text.len();
        self.map.push(UnitKind::Variable, 0, index);
        self.text.push(INLINE_BOX_CHAR);
        runs.push_style_run(style.style, index..self.text.len());
        runs.push_inline_box(InlineBox {
            index,
            ..inline_box
        });
        self.ends_with_break = false;
        self.map.end_node(1, self.text.len());
        index
    }

    pub(crate) fn push_out_of_flow_box(&mut self, node: u64) -> usize {
        self.map.begin_node(node);
        let index = self.text.len();
        self.map.push(UnitKind::Variable, 0, index);
        self.map.end_node(1, index);
        index
    }

    pub(crate) fn finish(self) -> (String, TextOffsetMap) {
        (self.text, self.map.finish())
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
                self.pending = None;
            }
            self.flush(runs);
            self.commit(
                runs,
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
                self.collapse_run(changes, pos, c.len_utf8(), run_len, style, white_space);
                pos += run_len;
            } else if is_segment_break(c) {
                self.pending = None;
                self.commit(
                    runs,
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
                self.flush(runs);
                self.commit(
                    runs,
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
        let wrappable = runs.push_modified_style(
            style.style,
            style.parent,
            [StyleProperty::TextWrapMode(TextWrapMode::Wrap)],
        );
        self.wrappable_style = Some((style.style, wrappable));
        wrappable
    }

    fn flush(&mut self, runs: &mut StyleRunBuilder<'_, impl Brush>) {
        let Some(pending) = self.pending.take() else {
            return;
        };
        if self.text.is_empty() || self.ends_with_break {
            return;
        }
        let start = self.text.len();
        self.text.push_str(pending.space);
        let range = start..self.text.len();
        let style = if pending.wrap && !pending.start_wrap {
            self.wrappable_style(runs, pending.style)
        } else {
            pending.style.style
        };
        runs.push_style_run(style, range);
        self.map.shift(pending.kept_unit + 1, pending.space.len());
        self.ends_with_break = false;
    }

    fn commit(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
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
        self.push_out(runs, style, &text[range]);
    }

    fn push_out(
        &mut self,
        runs: &mut StyleRunBuilder<'_, impl Brush>,
        style: SpanStyle,
        text: &str,
    ) {
        let start = self.text.len();
        self.text.push_str(text);
        runs.push_style_run(style.style, start..self.text.len());
        self.ends_with_break = text.ends_with(is_segment_break);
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
