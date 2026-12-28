use servo_style::computed_values::_moz_box_orient::T as BoxOrient;
use servo_style::properties::ComputedValues;
use servo_style::values::computed::ColumnCount;
use servo_style::values::generics::box_::{BlockEllipsis, MaxLinesKeyword};
use servo_style::values::generics::length::GenericLengthPercentageOrAuto;
use servo_style::values::specified::box_::DisplayInside;

use crate::copy_getters::CopyStyleGetters;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineClamp {
    pub lines: Option<usize>,
    pub by_block_size: bool,
}

// https://drafts.csswg.org/css-overflow-4/#line-clamp
// https://drafts.csswg.org/css-overflow-4/#continue — multi-column containers treat `collapse` as `auto`
#[must_use]
pub fn line_clamp(style: &ComputedValues) -> Option<LineClamp> {
    let clamp = style.get_box().get_line_clamp();
    if clamp.is_none() {
        return None;
    }
    let display = style.clone_display();
    let is_block_container = matches!(
        display.inside(),
        DisplayInside::Flow | DisplayInside::FlowRoot | DisplayInside::TableCell
    ) && !display.is_inline_flow();
    let columns = style.get_column();
    let is_multicol = !matches!(columns.column_count, ColumnCount::Auto)
        || !matches!(columns.column_width, GenericLengthPercentageOrAuto::Auto);
    // https://drafts.csswg.org/css-overflow-4/#valdef-continue--webkit-legacy
    let is_unused_legacy = clamp.webkit_legacy
        && (style.get_box().original_display.inside() != DisplayInside::WebkitBox
            || style.get_xul()._moz_box_orient != BoxOrient::Vertical);
    if !is_block_container || is_multicol || is_unused_legacy {
        return None;
    }
    Some(LineClamp {
        lines: clamp
            .max_lines
            .lines_value()
            .map(|lines| usize::try_from(lines.0).unwrap_or(usize::MAX)),
        by_block_size: clamp.max_lines.kw == MaxLinesKeyword::Auto,
    })
}

// https://drafts.csswg.org/css-overflow-4/#block-ellipsis
#[must_use]
pub fn block_ellipsis(style: &ComputedValues) -> Option<&str> {
    match &style.get_box().get_line_clamp().block_ellipsis {
        BlockEllipsis::Ellipsis => Some("\u{2026}"),
        BlockEllipsis::NoEllipsis => None,
        BlockEllipsis::String(text) => Some(text),
    }
}
