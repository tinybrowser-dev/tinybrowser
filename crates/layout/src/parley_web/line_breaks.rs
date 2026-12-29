use std::ops::ControlFlow;
use std::range::Range;

use parley::{Brush, StyleProperty, StyleRunBuilder, TextWrapMode};
use parley_engine::{
    Analysis, AnalysisDataSources, AnalysisOptions, Analyzer, InlineObject, LineBreakConfig,
};

use super::INLINE_BOX_CHAR;
use super::bidi::attaches_to_previous;
use super::collapse::{SpanStyle, is_segment_break, push_nested_style};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InlineSide {
    Start,
    End,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PhysicalSide {
    Left,
    Right,
}

impl PhysicalSide {
    #[must_use]
    pub fn of(side: InlineSide, rtl: bool) -> Self {
        if (side == InlineSide::Start) == rtl {
            Self::Right
        } else {
            Self::Left
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct BreakRules {
    pub(crate) config: LineBreakConfig,
    pub(crate) after_every_space: bool,
    pub(crate) wrap: bool,
}

#[derive(Clone, Copy)]
pub(crate) struct StyledRun {
    pub(crate) style: SpanStyle,
    pub(crate) range: Range<usize>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum EdgeKind {
    Box { rtl: bool },
    Control,
}

#[derive(Clone, Copy)]
pub(crate) struct InlineEdge {
    pub(crate) index: usize,
    pub(crate) side: InlineSide,
    pub(crate) style: SpanStyle,
    pub(crate) outer: SpanStyle,
    pub(crate) kind: EdgeKind,
}

impl InlineEdge {
    fn is_box(&self) -> bool {
        matches!(self.kind, EdgeKind::Box { .. })
    }
}

#[derive(Clone, Copy)]
pub(crate) struct WrapBoundary {
    pub(crate) index: usize,
    pub(crate) side: InlineSide,
    pub(crate) outer_wrap: bool,
}

struct EdgeGroup<'a> {
    edges: &'a [InlineEdge],
    before: Option<char>,
    after: Option<char>,
}

impl EdgeGroup<'_> {
    fn start(&self) -> usize {
        self.edges[0].index
    }

    fn end(&self) -> usize {
        self.edges[self.edges.len() - 1].index + INLINE_BOX_CHAR.len_utf8()
    }

    // https://drafts.csswg.org/css-text-3/#line-break-details — the break is at the margin edge of the box, not between its content and its edge
    fn break_position(&self) -> usize {
        let wanted = self
            .edges
            .iter()
            .position(|edge| edge.side == InlineSide::Start)
            .unwrap_or(self.edges.len());
        (wanted..=self.edges.len())
            .chain((0..wanted).rev())
            .find(|&gap| self.can_break_at(gap))
            .unwrap_or(wanted)
    }

    // https://www.unicode.org/reports/tr14/#LB9
    // https://www.unicode.org/reports/tr14/#LB10
    fn can_break_at(&self, gap: usize) -> bool {
        self.edges.get(gap).is_none_or(|next| {
            next.is_box() || (gap == 0 && self.before.is_some_and(char::is_whitespace))
        })
    }

    fn has_box(&self) -> bool {
        self.edges.iter().any(InlineEdge::is_box)
    }

    fn known_opportunity(&self, rules: BreakRules) -> Option<bool> {
        known_opportunity(self.before, self.after, rules)
    }
}

// https://www.unicode.org/reports/tr14/#LB7
// https://www.unicode.org/reports/tr14/#LB18
// https://www.unicode.org/reports/tr14/#LB28
fn known_opportunity(before: Option<char>, after: Option<char>, rules: BreakRules) -> Option<bool> {
    let (Some(before), Some(after)) = (before, after) else {
        return Some(false);
    };
    if is_segment_break(before) || is_segment_break(after) {
        return Some(false);
    }
    if rules.config != LineBreakConfig::default() || rules.after_every_space {
        return None;
    }
    match (before, after) {
        (_, ' ') => Some(false),
        (' ', after) if after.is_ascii_alphanumeric() => Some(true),
        (before, after) if before.is_ascii_alphabetic() && after.is_ascii_alphabetic() => {
            Some(false)
        }
        _ => None,
    }
}

fn edge_groups<'a>(
    text: &'a str,
    edges: &'a [InlineEdge],
) -> impl Iterator<Item = EdgeGroup<'a>> + 'a {
    edges
        .chunk_by(|a, b| a.index + INLINE_BOX_CHAR.len_utf8() == b.index)
        .map(move |edges| {
            let mut group = EdgeGroup {
                edges,
                before: None,
                after: None,
            };
            group.before = text[..group.start()].chars().next_back();
            group.after = text[group.end()..].chars().next();
            group
        })
}

struct TextWithoutEdges {
    breaks: Vec<usize>,
}

impl TextWithoutEdges {
    fn analyze(text: &str, runs: &[StyledRun], edges: &[InlineEdge], boxes: &[usize]) -> Self {
        let mut plain = String::with_capacity(text.len());
        let mut start = 0;
        for edge in edges {
            plain.push_str(&text[start..edge.index]);
            start = edge.index + INLINE_BOX_CHAR.len_utf8();
        }
        plain.push_str(&text[start..]);
        let to_plain = |index: usize| {
            index - edges.partition_point(|edge| edge.index < index) * INLINE_BOX_CHAR.len_utf8()
        };

        let mut line_break: Vec<(std::ops::Range<usize>, LineBreakConfig)> = Vec::new();
        let mut break_spaces: Vec<std::ops::Range<usize>> = Vec::new();
        for run in runs {
            let range = to_plain(run.range.start)..to_plain(run.range.end);
            if range.is_empty() {
                continue;
            }
            let rules = run.style.breaks;
            if rules.config != LineBreakConfig::default() {
                match line_break.last_mut() {
                    Some((last, config)) if last.end == range.start && *config == rules.config => {
                        last.end = range.end;
                    }
                    _ => line_break.push((range.clone(), rules.config)),
                }
            }
            if rules.after_every_space {
                match break_spaces.last_mut() {
                    Some(last) if last.end == range.start => last.end = range.end,
                    _ => break_spaces.push(range),
                }
            }
        }
        // https://drafts.csswg.org/css-text-3/#line-break-details
        let inline_objects: Vec<InlineObject> = boxes
            .iter()
            .map(|&index| InlineObject {
                text_byte_start: to_plain(index),
                break_before: Some(true),
                break_after: Some(true),
            })
            .collect();
        let mut analysis = Analysis::new();
        Analyzer::new().analyze(
            &plain,
            &AnalysisOptions {
                line_break: &line_break,
                break_spaces: &break_spaces,
                inline_objects: &inline_objects,
                ..AnalysisOptions::default()
            },
            &mut analysis,
            &AnalysisDataSources::new(None),
        );
        let breaks = plain
            .char_indices()
            .zip(analysis.char_info())
            .filter(|(_, info)| info.is_soft_wrap_opportunity())
            .map(|((index, _), _)| index)
            .collect();
        Self { breaks }
    }

    fn has_break_at(&self, index: usize) -> bool {
        self.breaks.binary_search(&index).is_ok()
    }
}

struct WrapOverride {
    range: Range<usize>,
    wrap: bool,
}

// https://drafts.csswg.org/css-text-3/#line-break-details
pub(crate) fn place_breaks_around_edges(
    text: &str,
    runs: &mut Vec<StyledRun>,
    edges: &[InlineEdge],
    boundaries: &[WrapBoundary],
    boxes: &[usize],
    builder: &mut StyleRunBuilder<'_, impl Brush>,
) {
    if edges.is_empty() && boundaries.is_empty() {
        return;
    }
    let mut analyzed = None;
    let mut overrides: Vec<WrapOverride> = Vec::new();
    // https://drafts.csswg.org/css-text-3/#line-break-details — the nearest common ancestor of the two characters decides
    for boundary in boundaries.chunk_by(|a, b| a.index == b.index) {
        let index = boundary[0].index;
        let ancestor = boundary
            .iter()
            .rfind(|end| end.side == InlineSide::End)
            .unwrap_or(&boundary[0]);
        let edges_before = edges.partition_point(|edge| edge.index < index);
        let touches_edge = edges
            .get(edges_before)
            .is_some_and(|edge| edge.index == index)
            || edges[..edges_before]
                .last()
                .is_some_and(|edge| edge.index + INLINE_BOX_CHAR.len_utf8() == index);
        let Some(before) = text[..index].chars().next_back() else {
            continue;
        };
        let start = index - before.len_utf8();
        let rules = rules_at(runs, start);
        if touches_edge || before.is_whitespace() || rules.wrap == ancestor.outer_wrap {
            continue;
        }
        let after = text[index..].chars().next();
        let has_opportunity = known_opportunity(Some(before), after, rules).unwrap_or_else(|| {
            analyzed
                .get_or_insert_with(|| TextWithoutEdges::analyze(text, runs, edges, boxes))
                .has_break_at(index - edges_before * INLINE_BOX_CHAR.len_utf8())
        });
        overrides.push(WrapOverride {
            range: Range::from(grapheme_start(text, start)..index),
            wrap: has_opportunity && ancestor.outer_wrap,
        });
    }
    for (preceding, group) in edge_groups(text, edges).scan(0, |count, group| {
        let preceding = *count;
        *count += group.edges.len();
        Some((preceding, group))
    }) {
        if !group.has_box() {
            continue;
        }
        let before = group.before.map(|c| {
            let start = group.start() - c.len_utf8();
            (c, start, rules_at(runs, start))
        });
        let known = before.map_or(Some(false), |(_, _, rules)| group.known_opportunity(rules));
        let has_opportunity = known.unwrap_or_else(|| {
            analyzed
                .get_or_insert_with(|| TextWithoutEdges::analyze(text, runs, edges, boxes))
                .has_break_at(group.start() - preceding * INLINE_BOX_CHAR.len_utf8())
        });
        let position = group.break_position();
        // https://drafts.csswg.org/css-text-3/#line-break-details — a space decides about the break after it, else the common ancestor does
        let wrap = match before {
            Some((c, _, rules)) if c.is_whitespace() => rules.wrap,
            _ => {
                group.edges[position.min(group.edges.len() - 1)]
                    .outer
                    .breaks
                    .wrap
            }
        };
        let allowed = |gap: usize| has_opportunity && wrap && gap == position;
        if let Some((c, start, _)) = before
            && !is_segment_break(c)
        {
            overrides.push(WrapOverride {
                range: Range::from(grapheme_start(text, start)..group.start()),
                wrap: allowed(0),
            });
        }
        for (index, edge) in group.edges.iter().enumerate() {
            overrides.push(WrapOverride {
                range: Range::from(edge.index..edge.index + INLINE_BOX_CHAR.len_utf8()),
                wrap: allowed(index + 1),
            });
        }
        // https://www.unicode.org/reports/tr14/#LB9
        let attached = attached_len(&text[group.end()..]);
        if attached > 0 {
            let edge_count = preceding + group.edges.len();
            let end = group.end() + attached;
            let has_opportunity = analyzed
                .get_or_insert_with(|| TextWithoutEdges::analyze(text, runs, edges, boxes))
                .has_break_at(end - edge_count * INLINE_BOX_CHAR.len_utf8());
            overrides.push(WrapOverride {
                range: Range::from(group.end()..end),
                wrap: has_opportunity && wrap,
            });
        }
    }
    overrides.sort_by_key(|change| change.range.start);
    apply_overrides(runs, &overrides, builder);
}

fn attached_len(text: &str) -> usize {
    text.find(|c| !attaches_to_previous(c))
        .unwrap_or(text.len())
}

fn rules_at(runs: &[StyledRun], index: usize) -> BreakRules {
    runs[runs.partition_point(|run| run.range.end <= index)]
        .style
        .breaks
}

fn grapheme_start(text: &str, last_char: usize) -> usize {
    let segmenter = const { icu_segmenter::GraphemeClusterSegmenter::new() };
    if text[last_char..].starts_with(|c: char| c.is_ascii()) {
        return last_char;
    }
    let end = last_char + text[last_char..].chars().next().map_or(0, char::len_utf8);
    let context = text[..end]
        .char_indices()
        .rev()
        .try_fold(end, |start, (index, c)| {
            if c.is_ascii() && start != end {
                ControlFlow::Break(start)
            } else {
                ControlFlow::Continue(index)
            }
        });
    let (ControlFlow::Break(context) | ControlFlow::Continue(context)) = context;
    segmenter
        .segment_str(&text[context..end])
        .filter(|&boundary| context + boundary < end)
        .last()
        .map_or(last_char, |boundary| context + boundary)
}

fn apply_overrides(
    runs: &mut Vec<StyledRun>,
    overrides: &[WrapOverride],
    builder: &mut StyleRunBuilder<'_, impl Brush>,
) {
    let mut placed = Vec::with_capacity(runs.len() + overrides.len());
    let mut restyled: Option<(u16, bool, u16)> = None;
    let mut next = 0;
    for run in runs.iter() {
        let mut start = run.range.start;
        while start < run.range.end {
            while overrides
                .get(next)
                .is_some_and(|change| change.range.end <= start)
            {
                next += 1;
            }
            let (end, wrap) = match overrides.get(next) {
                Some(change) if change.range.start <= start => {
                    (change.range.end.min(run.range.end), Some(change.wrap))
                }
                Some(change) => (change.range.start.min(run.range.end), None),
                None => (run.range.end, None),
            };
            let mut style = run.style;
            if let Some(wrap) = wrap.filter(|&wrap| wrap != style.breaks.wrap) {
                style.breaks.wrap = wrap;
                style.style = match restyled {
                    Some((base, mode, index)) if base == style.style && mode == wrap => index,
                    _ => {
                        let mode = if wrap {
                            TextWrapMode::Wrap
                        } else {
                            TextWrapMode::NoWrap
                        };
                        let index = push_nested_style(
                            builder,
                            style.style,
                            [StyleProperty::TextWrapMode(mode)],
                        );
                        restyled = Some((style.style, wrap, index));
                        index
                    }
                };
            }
            placed.push(StyledRun {
                style,
                range: Range::from(start..end),
            });
            start = end;
        }
    }
    *runs = placed;
}
