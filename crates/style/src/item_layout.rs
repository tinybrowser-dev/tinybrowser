use servo_style::computed_values::_moz_box_direction::T as BoxDirection;
use servo_style::computed_values::_moz_box_orient::T as BoxOrient;
use servo_style::computed_values::flex_direction::T as FlexDirection;
use servo_style::properties::ComputedValues;
use servo_style::values::computed::FlexWrap;
use servo_style::values::specified::box_::{Display, DisplayInside};

use crate::copy_getters::CopyStyleGetters;

// https://drafts.csswg.org/css-flexbox/#valdef-display-flex
// https://compat.spec.whatwg.org/#css-values-webkit-box
#[must_use]
pub fn is_flex_container(display: Display) -> bool {
    matches!(
        display.inside(),
        DisplayInside::Flex | DisplayInside::WebkitBox
    )
}

// https://drafts.csswg.org/css-display/#order-modified-document-order
#[must_use]
pub fn lays_out_items(display: Display) -> bool {
    is_flex_container(display)
        || matches!(
            display.inside(),
            DisplayInside::Grid | DisplayInside::GridLanes
        )
}

#[must_use]
pub fn is_webkit_box(style: &ComputedValues) -> bool {
    style.clone_display().inside() == DisplayInside::WebkitBox
}

// https://www.w3.org/TR/2009/WD-css3-flexbox-20090723/#orientation — physical, so a vertical writing mode swaps row and column
#[must_use]
pub fn main_axis(style: &ComputedValues) -> FlexDirection {
    if !is_webkit_box(style) {
        return style.get_position().flex_direction;
    }
    let legacy = style.get_xul();
    let vertical_box = legacy._moz_box_orient == BoxOrient::Vertical;
    let is_row = vertical_box == style.writing_mode.is_vertical();
    let is_reversed = legacy._moz_box_direction == BoxDirection::Reverse;
    match (is_row, is_reversed) {
        (true, false) => FlexDirection::Row,
        (true, true) => FlexDirection::RowReverse,
        (false, false) => FlexDirection::Column,
        (false, true) => FlexDirection::ColumnReverse,
    }
}

// https://www.w3.org/TR/2009/WD-css3-flexbox-20090723/#multiple — box-lines is not in Chromium or Firefox, so a legacy box has one line
#[must_use]
pub fn line_wrapping(style: &ComputedValues) -> FlexWrap {
    if is_webkit_box(style) {
        FlexWrap::NOWRAP
    } else {
        style.get_position().flex_wrap
    }
}

// https://drafts.csswg.org/css-display/#order-property
// https://www.w3.org/TR/2009/WD-css3-flexbox-20090723/#displayorder
#[must_use]
pub fn item_order(item: &ComputedValues, container: Display) -> i32 {
    if container.inside() == DisplayInside::WebkitBox {
        item.get_xul()._moz_box_ordinal_group.saturating_sub(1)
    } else if lays_out_items(container) {
        item.clone_order()
    } else {
        0
    }
}
