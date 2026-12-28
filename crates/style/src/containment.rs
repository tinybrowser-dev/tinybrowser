use servo_style::computed_values::content_visibility::T as ContentVisibility;
use servo_style::properties::ComputedValues;
use servo_style::values::computed::{Contain, ContainIntrinsicSize};
use servo_style::values::specified::box_::{DisplayInside, DisplayOutside};

use crate::copy_getters::CopyStyleGetters;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BoxKind {
    Atomic,
    NonAtomic,
}

// https://drafts.csswg.org/css-contain-2/#containment-types — each type skips the boxes it has no effect on
fn applicable_containment(style: &ComputedValues, kind: BoxKind) -> Contain {
    let display = style.clone_display();
    let is_cell = display.inside() == DisplayInside::TableCell;
    let has_no_box = matches!(
        display.inside(),
        DisplayInside::None | DisplayInside::Contents
    );
    let is_non_atomic_inline = kind == BoxKind::NonAtomic && display.is_inline_flow();
    if has_no_box
        || is_non_atomic_inline
        || display.outside() == DisplayOutside::InternalRuby
        || (display.outside() == DisplayOutside::InternalTable && !is_cell)
    {
        return Contain::STYLE;
    }
    if is_cell || display.inside() == DisplayInside::Table {
        return Contain::STYLE | Contain::LAYOUT | Contain::PAINT;
    }
    Contain::STYLE | Contain::LAYOUT | Contain::PAINT | Contain::SIZE
}

// https://drafts.csswg.org/css-contain-2/#content-visibility — applies to elements for which size containment can apply
#[must_use]
pub fn used_content_visibility(style: &ComputedValues, kind: BoxKind) -> ContentVisibility {
    if applicable_containment(style, kind).contains(Contain::SIZE) {
        style.get_box().content_visibility
    } else {
        ContentVisibility::Visible
    }
}

// https://drafts.csswg.org/css-sizing-4/#intrinsic-size-override
// https://github.com/w3c/csswg-drafts/issues/8407 — `content-visibility: auto` implies the `auto` keyword on both axes
#[must_use]
pub fn used_contain_intrinsic_sizes(
    style: &ComputedValues,
    kind: BoxKind,
) -> [ContainIntrinsicSize; 2] {
    let is_auto = used_content_visibility(style, kind) == ContentVisibility::Auto;
    let position = style.get_position();
    [
        &position.contain_intrinsic_width,
        &position.contain_intrinsic_height,
    ]
    .map(|size| match size {
        ContainIntrinsicSize::None if is_auto => ContainIntrinsicSize::AutoNone,
        ContainIntrinsicSize::Length(length) if is_auto => {
            ContainIntrinsicSize::AutoLength(*length)
        }
        size => size.clone(),
    })
}

// https://drafts.csswg.org/css-sizing-4/#last-remembered
#[must_use]
pub const fn remembers_size(size: &ContainIntrinsicSize) -> bool {
    matches!(
        size,
        ContainIntrinsicSize::AutoNone | ContainIntrinsicSize::AutoLength(_)
    )
}

// https://drafts.csswg.org/css-contain-2/#contain-property
// https://drafts.csswg.org/css-contain-2/#content-visibility — a skipped `auto` box also gains size containment, which depends on the viewport
#[must_use]
pub fn used_containment(style: &ComputedValues, kind: BoxKind) -> Contain {
    let mut containment = style.clone_contain();
    match used_content_visibility(style, kind) {
        ContentVisibility::Visible => {}
        ContentVisibility::Auto => {
            containment |= Contain::STYLE | Contain::LAYOUT | Contain::PAINT;
        }
        ContentVisibility::Hidden => {
            containment |= Contain::STYLE | Contain::LAYOUT | Contain::PAINT | Contain::SIZE;
        }
    }
    containment & applicable_containment(style, kind)
}
