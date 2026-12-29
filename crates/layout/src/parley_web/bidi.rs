use std::range::Range;

use icu_properties::props::BidiClass;
use icu_properties::{CodePointMapData, CodePointMapDataBorrowed};
use parley::BaseDirection;
use parley_engine::{Analysis, AnalysisDataSources, AnalysisOptions, Analyzer};

use super::INLINE_BOX_CHAR;
use super::collapse::{CollapsedText, SpanStyle, is_segment_break};
use super::line_breaks::{EdgeKind, InlineEdge, InlineSide, PhysicalSide, StyledRun};

const BIDI_CLASS: CodePointMapDataBorrowed<'static, BidiClass> =
    CodePointMapData::<BidiClass>::new();

const LEFT_TO_RIGHT_MARK: char = '\u{200E}';
const RIGHT_TO_LEFT_MARK: char = '\u{200F}';

// https://www.unicode.org/reports/tr9/#Directional_Formatting_Codes
pub(crate) fn is_formatting_code(c: char) -> bool {
    matches!(
        c,
        LEFT_TO_RIGHT_MARK
            | RIGHT_TO_LEFT_MARK
            | '\u{202A}'..='\u{202E}'
            | '\u{2066}'..='\u{2069}'
    )
}

// https://www.unicode.org/reports/tr14/#CM
pub(crate) fn attaches_to_previous(c: char) -> bool {
    !c.is_ascii() && (is_formatting_code(c) || BIDI_CLASS.get(c) == BidiClass::NonspacingMark)
}

// https://www.unicode.org/reports/tr9/#Table_Bidirectional_Character_Types — U+0590 starts the first right-to-left block, and U+2010..U+2BFF only has the formatting characters
fn is_never_rtl(c: char) -> bool {
    c < '\u{0590}' || matches!(c, '\u{2010}'..='\u{2027}' | '\u{FFFC}')
}

fn has_no_width(c: char) -> bool {
    c == '\u{061C}' || is_formatting_code(c) || BIDI_CLASS.get(c) == BidiClass::BoundaryNeutral
}

// https://www.unicode.org/reports/tr9/#I1
// https://www.unicode.org/reports/tr9/#I2
fn is_number(c: char) -> bool {
    matches!(
        BIDI_CLASS.get(c),
        BidiClass::EuropeanNumber | BidiClass::ArabicNumber
    )
}

#[derive(Clone, Copy)]
struct Control {
    c: char,
    style: SpanStyle,
    side: InlineSide,
}

struct TextChar {
    c: char,
    source: Option<usize>,
    control: Option<Control>,
}

struct BoxEdge {
    at: usize,
    edge: InlineEdge,
    rtl: bool,
}

#[derive(Clone, Copy)]
struct Placement {
    at: usize,
    hugs: InlineSide,
    level: Option<u8>,
    is_natural: bool,
    side: PhysicalSide,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct EdgeOrder {
    at: usize,
    slot: usize,
    hugs_next: bool,
    nesting: isize,
}

struct PlacedEdge {
    order: EdgeOrder,
    edge: usize,
    placement: Placement,
}

struct BoxText {
    chars: Vec<TextChar>,
    edges: Vec<BoxEdge>,
}

impl BoxText {
    // https://drafts.csswg.org/css-writing-modes-4/#bidi-control-codes-injection-table — a forced break ends every embedding, so the open ones start again after it
    fn new(text: &str, edges: &[InlineEdge]) -> Self {
        let mut chars = Vec::with_capacity(text.len());
        let mut boxes = Vec::new();
        let mut open: Vec<Control> = Vec::new();
        let mut edges = edges.iter().peekable();
        for (index, c) in text.char_indices() {
            let Some(edge) = edges.next_if(|edge| edge.index == index) else {
                chars.push(TextChar {
                    c,
                    source: Some(index),
                    control: None,
                });
                if is_segment_break(c) {
                    chars.extend(open.iter().map(|&control| TextChar {
                        c: control.c,
                        source: None,
                        control: Some(control),
                    }));
                }
                continue;
            };
            match edge.kind {
                EdgeKind::Box { rtl } => boxes.push(BoxEdge {
                    at: chars.len(),
                    edge: *edge,
                    rtl,
                }),
                EdgeKind::Control => {
                    let control = Control {
                        c,
                        style: edge.style,
                        side: edge.side,
                    };
                    match edge.side {
                        InlineSide::Start => open.push(control),
                        InlineSide::End => drop(open.pop()),
                    }
                    chars.push(TextChar {
                        c,
                        source: Some(index),
                        control: Some(control),
                    });
                }
            }
        }
        Self {
            chars,
            edges: boxes,
        }
    }

    fn pairs(&self) -> Vec<BoxPair> {
        let mut open = Vec::new();
        let mut pairs = Vec::new();
        for (index, edge) in self.edges.iter().enumerate() {
            match edge.edge.side {
                InlineSide::Start => open.push(index),
                InlineSide::End => pairs.extend(open.pop().map(|start| BoxPair {
                    start,
                    end: index,
                    depth: open.len(),
                })),
            }
        }
        pairs
    }
}

#[derive(Clone, Copy)]
struct BoxPair {
    start: usize,
    end: usize,
    depth: usize,
}

struct Order {
    paragraph_level: u8,
    levels: Vec<u8>,
    ranks: Vec<usize>,
    breaks: Vec<usize>,
}

fn levels_of(text: &str, base_direction: BaseDirection) -> (u8, Vec<u8>) {
    let mut analysis = Analysis::new();
    Analyzer::new().analyze(
        text,
        &AnalysisOptions {
            base_direction,
            ..AnalysisOptions::default()
        },
        &mut analysis,
        &AnalysisDataSources::new(None),
    );
    let paragraph_level = analysis.paragraph_level().to_u8();
    let levels = analysis.bidi_levels();
    let levels = if levels.is_empty() {
        vec![paragraph_level; text.chars().count()]
    } else {
        levels.iter().map(|level| level.to_u8()).collect()
    };
    (paragraph_level, levels)
}

impl Order {
    fn of(chars: &[TextChar], base_direction: BaseDirection) -> Self {
        let text: String = chars.iter().map(|item| item.c).collect();
        let (paragraph_level, levels) = levels_of(&text, base_direction);
        let breaks: Vec<usize> = (0..chars.len())
            .filter(|&index| is_segment_break(chars[index].c))
            .collect();
        let mut ranks = vec![0; chars.len()];
        let mut start = 0;
        for end in breaks.iter().copied().chain([chars.len()]) {
            for (rank, index) in visual_order(&levels[start..end]).into_iter().enumerate() {
                ranks[start + index] = start + rank;
            }
            start = end + 1;
        }
        Self {
            paragraph_level,
            levels,
            ranks,
            breaks,
        }
    }

    fn paragraph(&self, at: usize) -> Range<usize> {
        let next = self.breaks.partition_point(|&index| index < at);
        let start = next
            .checked_sub(1)
            .map_or(0, |previous| self.breaks[previous] + 1);
        let end = self.breaks.get(next).copied().unwrap_or(self.ranks.len());
        Range::from(start..end)
    }

    fn outermost(
        &self,
        chars: &[TextChar],
        range: impl Iterator<Item = usize>,
        side: PhysicalSide,
    ) -> Option<usize> {
        let visible = range.filter(|&index| !has_no_width(chars[index].c));
        match side {
            PhysicalSide::Left => visible.min_by_key(|&index| self.ranks[index]),
            PhysicalSide::Right => visible.max_by_key(|&index| self.ranks[index]),
        }
    }

    // https://www.unicode.org/reports/tr9/#L2
    fn unit(
        &self,
        chars: &[TextChar],
        indices: impl Iterator<Item = usize>,
        level: u8,
    ) -> Vec<usize> {
        let mut unit = Vec::new();
        for index in indices.filter(|&index| !has_no_width(chars[index].c)) {
            if self.levels[index] > level {
                unit.push(index);
                continue;
            }
            if self.levels[index] == level && unit.is_empty() {
                unit.push(index);
            }
            break;
        }
        unit
    }

    // https://drafts.csswg.org/css-writing-modes-4/#bidi-box-model
    fn place(
        &self,
        chars: &[TextChar],
        natural: usize,
        range: Range<usize>,
        side: InlineSide,
        wanted: PhysicalSide,
    ) -> Placement {
        let paragraph = self.paragraph(natural);
        let level_of = |index: Option<usize>| {
            index
                .filter(|index| paragraph.contains(index))
                .map_or((self.paragraph_level, false), |index| {
                    (self.levels[index], is_number(chars[index].c))
                })
        };
        let before = level_of(natural.checked_sub(1));
        let after = level_of(Some(natural));
        let (low, high) = (before.0.min(after.0), before.0.max(after.0));
        let Some(edge_char) = self.outermost(chars, range.into_iter(), wanted) else {
            return Placement {
                at: natural,
                hugs: side,
                level: None,
                is_natural: true,
                side: PhysicalSide::of(side, low % 2 == 1),
            };
        };
        // https://www.unicode.org/reports/tr9/#Resolving_Neutral_Types — next to a number, a neutral character does not get the level of the number
        let of_number = |level: u8| level == 2 && (before == (2, true) || after == (2, true));
        let is_rtl = (side == InlineSide::Start) == (wanted == PhysicalSide::Right);
        let natural_level = (low..=high)
            .filter(|&level| (level % 2 == 1) == is_rtl && !of_number(level))
            .find(|&level| {
                let unit = match side {
                    InlineSide::Start => self.unit(chars, natural..paragraph.end, level),
                    InlineSide::End => self.unit(chars, (paragraph.start..natural).rev(), level),
                };
                self.outermost(chars, unit.into_iter(), wanted) == Some(edge_char)
            });
        if let Some(level) = natural_level {
            return Placement {
                at: natural,
                hugs: side,
                level: Some(level),
                is_natural: true,
                side: wanted,
            };
        }
        let own_level = self.levels[edge_char];
        let mut level = own_level;
        let (mut first, mut last) = (edge_char, edge_char);
        if own_level == 2 && is_number(chars[edge_char].c) {
            let is_inside = |index: &usize| self.levels[*index] >= own_level;
            let backwards = (paragraph.start..edge_char).rev().take_while(is_inside);
            let forwards = (edge_char + 1..paragraph.end).take_while(is_inside);
            let (start, end) = (
                backwards.last().unwrap_or(edge_char),
                forwards.last().unwrap_or(edge_char),
            );
            if self.outermost(chars, start..=end, wanted) == Some(edge_char) {
                (level, first, last) = (1, start, end);
            }
        }
        let is_before = (wanted == PhysicalSide::Left) == (level % 2 == 0);
        let (at, hugs) = if is_before {
            (first, InlineSide::Start)
        } else {
            (last + 1, InlineSide::End)
        };
        Placement {
            at,
            hugs,
            level: Some(level),
            is_natural: false,
            side: wanted,
        }
    }
}

// https://www.unicode.org/reports/tr9/#L2
fn visual_order(levels: &[u8]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..levels.len()).collect();
    let highest = levels.iter().copied().max().unwrap_or(0);
    let lowest_odd = levels.iter().copied().filter(|level| level % 2 == 1).min();
    for level in (lowest_odd.unwrap_or(highest + 1)..=highest).rev() {
        let mut start = 0;
        for run in levels.chunk_by(|&a, &b| (a >= level) == (b >= level)) {
            let end = start + run.len();
            if run[0] >= level {
                order[start..end].reverse();
            }
            start = end;
        }
    }
    order
}

impl BoxText {
    fn placed_edges(&self, order: &Order) -> Vec<PlacedEdge> {
        let mut starts = vec![0; self.edges.len()];
        let mut ends = vec![0; self.edges.len()];
        let pairs = self.pairs();
        for pair in &pairs {
            (starts[pair.start], ends[pair.start]) = (pair.start, pair.end);
            (starts[pair.end], ends[pair.end]) = (pair.start, pair.end);
        }
        let at = |edge: usize| self.edges[edge].at;
        let mut placed = Vec::with_capacity(self.edges.len());
        for pair in pairs {
            let (start, end) = (at(pair.start), at(pair.end));
            let start_side = PhysicalSide::of(InlineSide::Start, self.edges[pair.start].rtl);
            let end_side = PhysicalSide::of(InlineSide::End, self.edges[pair.start].rtl);
            let first = Range::from(start..end.min(order.paragraph(start).end));
            let last = Range::from(start.max(order.paragraph(end).start)..end);
            for (edge, natural, range, side, wanted) in [
                (pair.start, start, first, InlineSide::Start, start_side),
                (pair.end, end, last, InlineSide::End, end_side),
            ] {
                let placement = order.place(&self.chars, natural, range, side, wanted);
                let here = self.edges.partition_point(|edge| edge.at < placement.at)
                    ..self.edges.partition_point(|edge| edge.at <= placement.at);
                let mut inside = here
                    .clone()
                    .filter(|edge| (pair.start + 1..pair.end).contains(edge));
                let nesting = pair.depth.cast_signed();
                let (slot, nesting) = match placement.hugs {
                    _ if placement.is_natural => (2 * edge + 1, 0),
                    InlineSide::End => {
                        let closed = inside
                            .rfind(|&edge| ends[edge] == edge && at(starts[edge]) < placement.at);
                        (
                            closed.map_or(2 * here.start, |edge| 2 * (edge + 1)),
                            -nesting,
                        )
                    }
                    InlineSide::Start => {
                        let opened = inside
                            .find(|&edge| starts[edge] == edge && at(ends[edge]) > placement.at);
                        (opened.map_or(2 * here.end, |edge| 2 * edge), nesting)
                    }
                };
                placed.push(PlacedEdge {
                    order: EdgeOrder {
                        at: placement.at,
                        slot,
                        hugs_next: placement.hugs == InlineSide::Start,
                        nesting,
                    },
                    edge,
                    placement,
                });
            }
        }
        placed.sort_unstable_by_key(|placed| placed.order);
        placed
    }
}

#[derive(Default)]
struct Assembly {
    text: String,
    runs: Vec<StyledRun>,
    edges: Vec<InlineEdge>,
    box_edges: Vec<(usize, usize)>,
    sources: Vec<(usize, usize)>,
}

impl Assembly {
    fn push(&mut self, c: char, style: SpanStyle) -> usize {
        let start = self.text.len();
        self.text.push(c);
        let end = self.text.len();
        match self.runs.last_mut() {
            Some(run) if run.style == style => run.range.end = end,
            _ => self.runs.push(StyledRun {
                style,
                range: Range::from(start..end),
            }),
        }
        start
    }

    fn push_control(&mut self, control: Control) -> usize {
        let index = self.push(control.c, control.style);
        self.edges.push(InlineEdge {
            index,
            side: control.side,
            style: control.style,
            outer: control.style,
            kind: EdgeKind::Control,
        });
        index
    }

    fn push_mark(&mut self, edge: &InlineEdge, side: InlineSide, level: u8) {
        self.push_control(Control {
            c: if level.is_multiple_of(2) {
                LEFT_TO_RIGHT_MARK
            } else {
                RIGHT_TO_LEFT_MARK
            },
            style: edge.outer,
            side,
        });
    }

    // https://drafts.csswg.org/css-writing-modes-4/#bidi-algo — an edge is reordered with the content next to it, while Parley treats its box as a neutral character
    // https://www.unicode.org/reports/tr9/#N1
    fn push_edges(&mut self, boxes: &BoxText, placed: &[PlacedEdge], resolved: Option<&[u8]>) {
        let differs = |index: usize| {
            let wanted = placed[index].placement.level;
            resolved
                .and_then(|resolved| Some((resolved.get(placed[index].edge)?, wanted?)))
                .is_some_and(|(resolved, wanted)| *resolved != wanted)
        };
        let hugs = |side: InlineSide| move |index: &usize| placed[*index].placement.hugs == side;
        let after = (0..placed.len())
            .filter(hugs(InlineSide::End))
            .rfind(|&index| differs(index));
        let before = (0..placed.len())
            .filter(hugs(InlineSide::Start))
            .find(|&index| differs(index));
        for (index, item) in placed.iter().enumerate() {
            let BoxEdge { edge, rtl, .. } = boxes.edges[item.edge];
            let hugs = item.placement.hugs;
            if before == Some(index)
                && let Some(level) = item.placement.level
            {
                self.push_mark(&edge, hugs, level);
            }
            let start = self.push(INLINE_BOX_CHAR, edge.style);
            self.edges.push(InlineEdge {
                index: start,
                side: hugs,
                kind: EdgeKind::Box { rtl },
                ..edge
            });
            self.box_edges.push((item.edge, start));
            if item.placement.is_natural {
                self.sources.push((edge.index, start));
            }
            if after == Some(index)
                && let Some(level) = item.placement.level
            {
                self.push_mark(&edge, hugs, level);
            }
        }
    }

    fn of(
        boxes: &BoxText,
        placed: &[PlacedEdge],
        runs: &[StyledRun],
        resolved: Option<&[u8]>,
    ) -> Self {
        let mut assembly = Self::default();
        let mut placed = placed;
        let mut runs = runs.iter().peekable();
        for position in 0..=boxes.chars.len() {
            let count = placed.partition_point(|item| item.order.at <= position);
            let (here, rest) = placed.split_at(count);
            assembly.push_edges(boxes, here, resolved);
            placed = rest;
            let Some(item) = boxes.chars.get(position) else {
                break;
            };
            let start = if let Some(control) = item.control {
                assembly.push_control(control)
            } else {
                let source = item.source.unwrap_or(0);
                while runs.next_if(|run| run.range.end <= source).is_some() {}
                let Some(run) = runs.peek() else {
                    break;
                };
                assembly.push(item.c, run.style)
            };
            assembly
                .sources
                .extend(item.source.map(|source| (source, start)));
        }
        assembly
    }

    fn box_edge_levels(&self, base_direction: BaseDirection) -> Vec<u8> {
        let (_, levels) = levels_of(&self.text, base_direction);
        let mut resolved = vec![0; self.box_edges.len()];
        let mut edges = self.box_edges.iter().peekable();
        for ((index, _), level) in self.text.char_indices().zip(levels) {
            if let Some(&(edge, _)) = edges.next_if(|&&(_, start)| start == index) {
                resolved[edge] = level;
            }
        }
        resolved
    }
}

// https://drafts.csswg.org/css-writing-modes-4/#bidi-box-model
pub(super) fn arrange_edges(
    collapsed: &mut CollapsedText,
    base_direction: BaseDirection,
) -> Vec<PhysicalSide> {
    let is_plain = base_direction != BaseDirection::Rtl
        && collapsed
            .edges
            .iter()
            .all(|edge| edge.kind == EdgeKind::Box { rtl: false })
        && collapsed.text.chars().all(is_never_rtl);
    if collapsed.edges.is_empty() || is_plain {
        return collapsed
            .edges
            .iter()
            .map(|edge| PhysicalSide::of(edge.side, false))
            .collect();
    }

    let boxes = BoxText::new(&collapsed.text, &collapsed.edges);
    let order = Order::of(&boxes.chars, base_direction);
    let placed = boxes.placed_edges(&order);
    let mut assembly = Assembly::of(&boxes, &placed, &collapsed.runs, None);
    let resolved = assembly.box_edge_levels(base_direction);
    if placed.iter().any(|item| {
        item.placement
            .level
            .is_some_and(|level| resolved[item.edge] != level)
    }) {
        assembly = Assembly::of(&boxes, &placed, &collapsed.runs, Some(&resolved));
    }

    let new_index = |old: usize| {
        let next = assembly
            .sources
            .partition_point(|&(source, _)| source < old);
        match assembly.sources.get(next) {
            Some(&(source, start)) if source == old => start,
            _ => match next.checked_sub(1).map(|index| assembly.sources[index]) {
                Some((source, start))
                    if old
                        < source
                            + assembly.text[start..]
                                .chars()
                                .next()
                                .map_or(0, char::len_utf8) =>
                {
                    start + (old - source)
                }
                _ => assembly
                    .sources
                    .get(next)
                    .map_or(assembly.text.len(), |&(_, start)| start),
            },
        }
    };
    collapsed.map.move_layout_offsets(new_index);
    for anchor in &mut collapsed.anchors {
        *anchor = new_index(*anchor);
    }
    for inline_box in &mut collapsed.boxes {
        inline_box.index = new_index(inline_box.index);
    }
    for floated_box in &mut collapsed.floats {
        floated_box.index = new_index(floated_box.index);
    }
    for &(edge, start) in &assembly.box_edges {
        collapsed.edge_boxes[edge].index = start;
    }
    let mut sides = vec![PhysicalSide::Left; boxes.edges.len()];
    for item in &placed {
        sides[item.edge] = item.placement.side;
    }
    collapsed.text = assembly.text;
    collapsed.runs = assembly.runs;
    collapsed.edges = assembly.edges;
    sides
}
