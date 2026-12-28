use icu_properties::props::BidiClass;
use icu_properties::{CodePointMapData, CodePointMapDataBorrowed};
use parley::BaseDirection;
use parley_engine::{Analysis, AnalysisDataSources, AnalysisOptions, Analyzer};

use crate::text::parlance::BidiLevel;

use super::is_inline_edge_char;
use super::line_breaks::{InlineEdge, InlineSide, PhysicalSide};

const BIDI_CLASS: CodePointMapDataBorrowed<'static, BidiClass> =
    CodePointMapData::<BidiClass>::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TextDirection {
    Ltr,
    Rtl,
}

impl TextDirection {
    // https://www.unicode.org/reports/tr9/#Table_Bidirectional_Character_Types
    pub(super) fn of(c: char) -> Option<Self> {
        if c.is_ascii() {
            return c.is_ascii_alphabetic().then_some(Self::Ltr);
        }
        match BIDI_CLASS.get(c) {
            BidiClass::LeftToRight
            | BidiClass::LeftToRightEmbedding
            | BidiClass::LeftToRightOverride => Some(Self::Ltr),
            BidiClass::RightToLeft
            | BidiClass::ArabicLetter
            | BidiClass::RightToLeftEmbedding
            | BidiClass::RightToLeftOverride => Some(Self::Rtl),
            _ => None,
        }
    }

    pub(super) fn of_text(text: &str) -> Option<Self> {
        text.chars().find_map(Self::of)
    }

    // https://www.unicode.org/reports/tr9/#Directional_Formatting_Codes
    pub(super) fn mark(self) -> char {
        match self {
            Self::Ltr => '\u{200E}',
            Self::Rtl => '\u{200F}',
        }
    }

    pub(super) fn is_mark(c: char) -> bool {
        c == Self::Ltr.mark() || c == Self::Rtl.mark()
    }
}

// https://drafts.csswg.org/css-writing-modes-4/#bidi-box-model — an edge is on the side where the reordered text puts it
pub(super) fn physical_sides(
    text: &str,
    edges: &[InlineEdge],
    base_direction: BaseDirection,
) -> Vec<PhysicalSide> {
    let boxes = edges.iter().filter(|edge| !edge.is_mark);
    if base_direction != BaseDirection::Rtl && text.chars().all(is_never_rtl) {
        return boxes
            .map(|edge| PhysicalSide::of(edge.side, false))
            .collect();
    }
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
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let level_at = |position: usize| {
        analysis
            .bidi_levels()
            .get(position)
            .copied()
            .unwrap_or(analysis.paragraph_level())
    };
    boxes
        .map(|edge| {
            let position = chars.partition_point(|&(index, _)| index < edge.index);
            let level = match edge.side {
                InlineSide::Start => lowest_level(position..chars.len(), &chars, level_at),
                InlineSide::End => lowest_level((0..=position).rev(), &chars, level_at),
            };
            PhysicalSide::of(edge.side, level.is_rtl())
        })
        .collect()
}

// https://www.unicode.org/reports/tr9/#L2 — an edge and its content are reversed together down to the lower of their levels
fn lowest_level(
    positions: impl Iterator<Item = usize>,
    chars: &[(usize, char)],
    level_at: impl Fn(usize) -> BidiLevel,
) -> BidiLevel {
    let mut lowest: Option<BidiLevel> = None;
    for position in positions {
        let level = level_at(position);
        lowest = Some(lowest.map_or(level, |lowest| lowest.min(level)));
        if !is_inline_edge_char(chars[position].1) {
            break;
        }
    }
    lowest.unwrap_or(BidiLevel::new(0))
}

// https://www.unicode.org/reports/tr9/#Table_Bidirectional_Character_Types — U+0590 starts the first right-to-left block, and U+2010..U+2BFF only has the formatting characters
fn is_never_rtl(c: char) -> bool {
    c < '\u{0590}' || matches!(c, '\u{2010}'..='\u{2027}' | '\u{FFFC}')
}
