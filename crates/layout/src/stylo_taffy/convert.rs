pub(crate) mod stylo {
    pub(crate) use servo_style::Atom;
    pub(crate) use servo_style::logical_geometry::WritingMode;
    pub(crate) use servo_style::properties::ComputedValues;
    pub(crate) use servo_style::properties::generated::longhands::box_sizing::computed_value::T as BoxSizing;
    pub(crate) use servo_style::properties::generated::longhands::direction::computed_value::T as Direction;
    pub(crate) use servo_style::properties::longhands::aspect_ratio::computed_value::T as AspectRatio;
    pub(crate) use servo_style::properties::longhands::position::computed_value::T as Position;
    pub(crate) use servo_style::values::computed::CSSPixelLength;
    pub(crate) use servo_style::values::computed::length_percentage::CalcLengthPercentage;
    pub(crate) use servo_style::values::computed::length_percentage::Unpacked as UnpackedLengthPercentage;
    pub(crate) use servo_style::values::computed::{
        BorderSideWidth, Contain, LengthPercentage, Percentage,
    };
    pub(crate) use servo_style::values::generics::NonNegative;
    pub(crate) use servo_style::values::generics::length::{
        GenericLengthPercentageOrNormal, GenericMargin, GenericMaxSize, GenericSize,
    };
    pub(crate) use servo_style::values::generics::position::{
        Inset as GenericInset, PreferredRatio,
    };
    pub(crate) use servo_style::values::specified::align::{AlignFlags, ContentDistribution};
    pub(crate) use servo_style::values::specified::border::BorderStyle;
    pub(crate) use servo_style::values::specified::box_::{
        Display, DisplayInside, DisplayOutside, Overflow,
    };
    pub(crate) use servo_style::values::specified::position::GridTemplateAreas;
    pub(crate) use servo_style::values::specified::position::NamedArea;
    pub(crate) use style_atoms::atom;
    pub(crate) type MarginVal = GenericMargin<LengthPercentage>;
    pub(crate) type InsetVal = GenericInset<Percentage, LengthPercentage>;
    pub(crate) type Size = GenericSize<NonNegative<LengthPercentage>>;
    pub(crate) type MaxSize = GenericMaxSize<NonNegative<LengthPercentage>>;

    pub(crate) type Gap = GenericLengthPercentageOrNormal<NonNegative<LengthPercentage>>;

    pub(crate) use servo_style::values::computed::{Clear, Float};

    pub(crate) use servo_style::{
        computed_values::{
            _moz_box_align::T as BoxAlign, _moz_box_pack::T as BoxPack,
            flex_direction::T as FlexDirection, flex_wrap::T as FlexWrap,
        },
        values::generics::flex::GenericFlexBasis,
    };
    pub(crate) type FlexBasis = GenericFlexBasis<Size>;

    pub(crate) use servo_style::values::computed::length::FitTolerance;
    pub(crate) use servo_style::values::computed::text::TextAlign;
    pub(crate) use servo_style::values::computed::{AlignmentBaseline, BaselineShift};
    pub(crate) use servo_style::values::generics::box_::BaselineShiftKeyword;
    pub(crate) use servo_style::{
        computed_values::grid_auto_flow::T as GridAutoFlow,
        values::{
            computed::{GridLine, GridTemplateComponent, ImplicitGridTracks},
            generics::grid::{RepeatCount, TrackBreadth, TrackListValue, TrackSize},
            specified::GenericGridTemplateComponent,
        },
    };
}

use style::CopyStyleGetters;
use style::containment::{BoxKind, used_containment};
use stylo::Atom;
use taffy::style_helpers::{
    FromFr, TaffyAuto, TaffyFitContent, TaffyMaxContent, TaffyMinContent, TaffyZero, length,
    percent,
};
use taffy::{CalcHandle, CompactLength};

pub const MAX_USED_LENGTH_PX: f32 = 33_554_432.0;

#[inline]
#[must_use]
pub fn saturating_px(px: f32) -> f32 {
    px.clamp(-MAX_USED_LENGTH_PX, MAX_USED_LENGTH_PX)
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
)]
#[inline]
pub(crate) fn saturating_i16(input: i32) -> i16 {
    input.clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16
}

#[expect(
    clippy::cast_sign_loss,
    reason = "CSS layout/paint dimensions are clamped non-negative before unsigned conversion"
)]
#[inline]
pub(crate) fn saturating_u16<T: Ord + From<u16> + TryInto<i32>>(input: T) -> u16 {
    let input = input.max(u16::MIN.into()).try_into().unwrap_or(i32::MAX);
    saturating_i16(input) as u16
}

#[inline]
#[must_use]
pub fn length_percentage(val: &stylo::LengthPercentage) -> taffy::LengthPercentage {
    match val.unpack() {
        stylo::UnpackedLengthPercentage::Calc(calc_ptr) => {
            let val = CompactLength::calc(CalcHandle::from_ptr(
                std::ptr::from_ref::<stylo::CalcLengthPercentage>(calc_ptr).cast::<()>(),
            ));
            #[expect(
                unsafe_code,
                reason = "Taffy CompactLength::calc requires raw pointer construction"
            )]
            // SAFETY: calc is a valid CompactLength::calc value for LengthPercentage.
            unsafe {
                taffy::LengthPercentage::from_raw(val)
            }
        }
        stylo::UnpackedLengthPercentage::Length(len) => length(saturating_px(len.px())),
        stylo::UnpackedLengthPercentage::Percentage(percentage) => percent(percentage.0),
    }
}

#[expect(
    clippy::match_same_arms,
    reason = "explicit CSS variant arms kept parallel for readability"
)]
#[inline]
#[must_use]
pub fn dimension(val: &stylo::Size) -> taffy::Dimension {
    match val {
        stylo::Size::LengthPercentage(val) => length_percentage(&val.0).into(),
        stylo::Size::Auto => taffy::Dimension::AUTO,

        stylo::Size::MaxContent => taffy::Dimension::max_content(),
        stylo::Size::MinContent => taffy::Dimension::min_content(),
        stylo::Size::FitContent => taffy::Dimension::fit_content(),
        stylo::Size::FitContentFunction(val) => match val.0.unpack() {
            stylo::UnpackedLengthPercentage::Length(len) => {
                taffy::Dimension::fit_content_px(saturating_px(len.px()))
            }
            stylo::UnpackedLengthPercentage::Percentage(percentage) => {
                taffy::Dimension::fit_content_percent(percentage.0)
            }
            stylo::UnpackedLengthPercentage::Calc(calc_ptr) => {
                taffy::Dimension::fit_content_calc(CalcHandle::from_ptr(
                    std::ptr::from_ref::<stylo::CalcLengthPercentage>(calc_ptr).cast::<()>(),
                ))
            }
        },

        stylo::Size::Stretch => taffy::Dimension::stretch(),
        stylo::Size::WebkitFillAvailable => taffy::Dimension::stretch(),

        stylo::Size::AnchorSizeFunction(_) => unreachable!(),
        stylo::Size::AnchorContainingCalcFunction(_) => unreachable!(),
    }
}

#[expect(
    clippy::match_same_arms,
    reason = "explicit CSS variant arms kept parallel for readability"
)]
#[inline]
#[must_use]
pub fn min_size(val: &stylo::Size) -> taffy::LengthPercentageAuto {
    match val {
        stylo::Size::LengthPercentage(val) => length_percentage(&val.0).into(),
        stylo::Size::Auto => taffy::LengthPercentageAuto::AUTO,

        stylo::Size::MaxContent => taffy::LengthPercentageAuto::AUTO,
        stylo::Size::MinContent => taffy::LengthPercentageAuto::AUTO,
        stylo::Size::FitContent => taffy::LengthPercentageAuto::AUTO,
        stylo::Size::FitContentFunction(_) => taffy::LengthPercentageAuto::AUTO,
        stylo::Size::Stretch => taffy::LengthPercentageAuto::AUTO,
        stylo::Size::WebkitFillAvailable => taffy::LengthPercentageAuto::AUTO,

        stylo::Size::AnchorSizeFunction(_) => unreachable!(),
        stylo::Size::AnchorContainingCalcFunction(_) => unreachable!(),
    }
}

#[expect(
    clippy::match_same_arms,
    reason = "explicit CSS variant arms kept parallel for readability"
)]
#[inline]
#[must_use]
pub fn max_size(val: &stylo::MaxSize) -> taffy::LengthPercentageAuto {
    match val {
        stylo::MaxSize::LengthPercentage(val) => length_percentage(&val.0).into(),
        stylo::MaxSize::None => taffy::LengthPercentageAuto::AUTO,

        stylo::MaxSize::MaxContent => taffy::LengthPercentageAuto::AUTO,
        stylo::MaxSize::MinContent => taffy::LengthPercentageAuto::AUTO,
        stylo::MaxSize::FitContent => taffy::LengthPercentageAuto::AUTO,
        stylo::MaxSize::FitContentFunction(_) => taffy::LengthPercentageAuto::AUTO,
        stylo::MaxSize::Stretch => taffy::LengthPercentageAuto::AUTO,
        stylo::MaxSize::WebkitFillAvailable => taffy::LengthPercentageAuto::AUTO,

        stylo::MaxSize::AnchorSizeFunction(_) => unreachable!(),
        stylo::MaxSize::AnchorContainingCalcFunction(_) => unreachable!(),
    }
}

#[expect(
    clippy::match_same_arms,
    reason = "explicit CSS variant arms kept parallel for readability"
)]
#[inline]
#[must_use]
pub fn margin(val: &stylo::MarginVal) -> taffy::LengthPercentageAuto {
    match val {
        stylo::MarginVal::Auto => taffy::LengthPercentageAuto::AUTO,
        stylo::MarginVal::LengthPercentage(val) => length_percentage(val).into(),

        stylo::MarginVal::AnchorSizeFunction(_) => unreachable!(),
        stylo::MarginVal::AnchorContainingCalcFunction(_) => unreachable!(),
    }
}

#[inline]
#[must_use]
pub fn border(
    width: &stylo::BorderSideWidth,
    style: stylo::BorderStyle,
) -> taffy::LengthPercentage {
    if style.none_or_hidden() {
        return taffy::style_helpers::zero();
    }
    taffy::style_helpers::length(saturating_px(width.0.to_f32_px()))
}

#[expect(
    clippy::match_same_arms,
    reason = "explicit CSS variant arms kept parallel for readability"
)]
#[inline]
#[must_use]
pub fn inset(val: &stylo::InsetVal) -> taffy::LengthPercentageAuto {
    match val {
        stylo::InsetVal::Auto => taffy::LengthPercentageAuto::AUTO,
        stylo::InsetVal::LengthPercentage(val) => length_percentage(val).into(),

        stylo::InsetVal::AnchorSizeFunction(_) => unreachable!(),
        stylo::InsetVal::AnchorFunction(_) => unreachable!(),
        stylo::InsetVal::AnchorContainingCalcFunction(_) => unreachable!(),
    }
}

#[inline]
#[must_use]
pub fn button_input_display(input: stylo::Display) -> stylo::Display {
    match input.outside() {
        stylo::DisplayOutside::None => input,
        stylo::DisplayOutside::Inline => stylo::Display::InlineBlock,
        _ => stylo::Display::Block,
    }
}

// https://html.spec.whatwg.org/multipage/rendering.html#the-fieldset-and-legend-elements — a fieldset establishes a block formatting context, and only grid and flex reach the anonymous content box
#[must_use]
pub fn fieldset_display(input: stylo::Display) -> stylo::Display {
    match (input.inside(), input.outside()) {
        (
            stylo::DisplayInside::None
            | stylo::DisplayInside::Contents
            | stylo::DisplayInside::Grid
            | stylo::DisplayInside::Flex,
            _,
        ) => input,
        (_, stylo::DisplayOutside::Inline) => stylo::Display::InlineBlock,
        _ => stylo::Display::FlowRoot,
    }
}

#[inline]
#[must_use]
pub fn is_block(input: stylo::Display) -> bool {
    self::display(input) == taffy::Display::Block
}

#[inline]
#[must_use]
pub fn is_table(input: stylo::Display) -> bool {
    matches!(input.inside(), stylo::DisplayInside::Table)
}

#[expect(
    clippy::match_same_arms,
    reason = "explicit CSS variant arms kept parallel for readability"
)]
#[inline]
#[must_use]
pub fn display(input: stylo::Display) -> taffy::Display {
    let mut display = match input.inside() {
        stylo::DisplayInside::None => taffy::Display::None,
        stylo::DisplayInside::Flex | stylo::DisplayInside::WebkitBox => taffy::Display::Flex,
        stylo::DisplayInside::Grid => taffy::Display::Grid,
        stylo::DisplayInside::GridLanes => taffy::Display::GridLanes,
        stylo::DisplayInside::Flow => taffy::Display::Block,
        stylo::DisplayInside::FlowRoot => taffy::Display::FlowRoot,
        stylo::DisplayInside::TableCell => taffy::Display::Block,
        stylo::DisplayInside::Table => taffy::Display::Grid,
        _ => taffy::Display::DEFAULT,
    };

    match input.outside() {
        stylo::DisplayOutside::None => display = taffy::Display::None,

        stylo::DisplayOutside::Inline => {}
        stylo::DisplayOutside::Block => {}
        stylo::DisplayOutside::TableCaption => {}
        stylo::DisplayOutside::InternalTable => {}
        stylo::DisplayOutside::InternalRuby => {}
    }

    display
}

#[inline]
#[must_use]
pub fn box_generation_mode(input: stylo::Display) -> taffy::BoxGenerationMode {
    match input.inside() {
        stylo::DisplayInside::None => taffy::BoxGenerationMode::None,
        _ => taffy::BoxGenerationMode::Normal,
    }
}

#[inline]
#[must_use]
pub fn box_sizing(input: stylo::BoxSizing) -> taffy::BoxSizing {
    match input {
        stylo::BoxSizing::BorderBox => taffy::BoxSizing::BorderBox,
        stylo::BoxSizing::ContentBox => taffy::BoxSizing::ContentBox,
    }
}

#[inline]
#[must_use]
pub fn resolve_calc_value(calc: CalcHandle, parent_size: f32) -> f32 {
    #[expect(
        unsafe_code,
        reason = "Taffy calc handle carries a valid CalcLengthPercentage pointer from style conversion"
    )]
    // SAFETY: Taffy calc handle stores a pointer created from a live CalcLengthPercentage during style conversion.
    let calc = unsafe { &*(calc.ptr().cast::<stylo::CalcLengthPercentage>()) };
    saturating_px(calc.resolve(stylo::CSSPixelLength::new(parent_size)).px())
}

#[must_use]
pub fn inset_rect(style: &stylo::ComputedValues) -> taffy::Rect<taffy::LengthPercentageAuto> {
    if style.get_box().position == stylo::Position::Static {
        return taffy::Rect::auto();
    }
    let pos = style.get_position();
    taffy::Rect {
        left: self::inset(&pos.left),
        right: self::inset(&pos.right),
        top: self::inset(&pos.top),
        bottom: self::inset(&pos.bottom),
    }
}

#[must_use]
pub fn position(input: stylo::Position) -> taffy::Position {
    match input {
        stylo::Position::Static => taffy::Position::Static,
        stylo::Position::Relative => taffy::Position::Relative,
        stylo::Position::Absolute => taffy::Position::Absolute,
        stylo::Position::Fixed => taffy::Position::Fixed,
        stylo::Position::Sticky => taffy::Position::Sticky,
    }
}

/// <https://developer.mozilla.org/en-US/docs/Web/CSS/CSS_positioned_layout/Containing_block#identifying_the_containing_block>
#[must_use]
pub fn establishes_fixed_containing_block(style: &stylo::ComputedValues, kind: BoxKind) -> bool {
    use servo_style::values::computed::{Perspective, Rotate, Scale, TransformStyle, Translate};
    use servo_style::values::specified::box_::{Contain, WillChangeBits};

    let box_style = style.get_box();
    if !box_style.transform.0.is_empty()
        || box_style.transform_style == TransformStyle::Preserve3d
        || !matches!(box_style.translate, Translate::None)
        || !matches!(box_style.rotate, Rotate::None)
        || !matches!(box_style.scale, Scale::None)
        || !matches!(box_style.perspective, Perspective::None)
    {
        return true;
    }
    if box_style.will_change.bits.intersects(
        WillChangeBits::TRANSFORM
            | WillChangeBits::PERSPECTIVE
            | WillChangeBits::FIXPOS_CB_NON_SVG
            | WillChangeBits::CONTAIN,
    ) {
        return true;
    }
    // https://drafts.csswg.org/css-contain-2/#containment-layout
    // https://drafts.csswg.org/css-contain-2/#containment-paint
    if used_containment(style, kind).intersects(Contain::LAYOUT | Contain::PAINT) {
        return true;
    }

    let effects = style.get_effects();
    !effects.filter.0.is_empty() || !effects.backdrop_filter.0.is_empty()
}

/// <https://drafts.csswg.org/css-will-change/#will-change>
#[must_use]
pub fn establishes_absolute_containing_block(style: &stylo::ComputedValues) -> bool {
    use servo_style::values::specified::box_::WillChangeBits;

    style
        .get_box()
        .will_change
        .bits
        .intersects(WillChangeBits::POSITION)
}

#[must_use]
pub fn containing_block_claims(
    style: &stylo::ComputedValues,
    kind: BoxKind,
) -> taffy::ContainingBlockClaims {
    let is_positioned = style.get_box().position != stylo::Position::Static;
    let fixed = establishes_fixed_containing_block(style, kind);
    taffy::ContainingBlockClaims {
        absolute: is_positioned || fixed || establishes_absolute_containing_block(style),
        fixed,
    }
}

#[must_use]
pub fn inline_containing_block_claims(
    style: &stylo::ComputedValues,
) -> taffy::ContainingBlockClaims {
    use servo_style::values::specified::box_::WillChangeBits;

    let box_style = style.get_box();
    let effects = style.get_effects();
    let fixed = !effects.filter.0.is_empty()
        || !effects.backdrop_filter.0.is_empty()
        || box_style
            .will_change
            .bits
            .intersects(WillChangeBits::FIXPOS_CB_NON_SVG);
    taffy::ContainingBlockClaims {
        absolute: box_style.position != stylo::Position::Static
            || fixed
            || establishes_absolute_containing_block(style),
        fixed,
    }
}

#[expect(
    clippy::match_same_arms,
    reason = "explicit CSS variant arms kept parallel for readability"
)]
#[inline]
#[must_use]
pub fn overflow(input: stylo::Overflow) -> taffy::Overflow {
    match input {
        stylo::Overflow::Visible => taffy::Overflow::Visible,
        stylo::Overflow::Clip => taffy::Overflow::Clip,
        stylo::Overflow::Hidden => taffy::Overflow::Hidden,
        stylo::Overflow::Scroll => taffy::Overflow::Scroll,
        stylo::Overflow::Auto => taffy::Overflow::Scroll,
    }
}

#[inline]
#[must_use]
pub fn contain(input: stylo::Contain) -> taffy::Contain {
    let mut result = taffy::Contain::NONE;
    if input.contains(stylo::Contain::LAYOUT) {
        result |= taffy::Contain::LAYOUT;
    }
    if input.contains(stylo::Contain::PAINT) {
        result |= taffy::Contain::PAINT;
    }
    result
}

#[inline]
#[must_use]
pub fn direction(input: stylo::Direction) -> taffy::Direction {
    match input {
        stylo::Direction::Ltr => taffy::Direction::Ltr,
        stylo::Direction::Rtl => taffy::Direction::Rtl,
    }
}

#[inline]
#[must_use]
pub fn aspect_ratio(input: stylo::AspectRatio) -> Option<f32> {
    match input.ratio {
        // <https://drafts.csswg.org/css-sizing-4/#aspect-ratio>
        stylo::PreferredRatio::Ratio(val) if !val.is_degenerate() => Some(val.0.0 / val.1.0),
        _ => None,
    }
}

#[expect(
    clippy::match_same_arms,
    reason = "explicit CSS variant arms kept parallel for readability"
)]
#[inline]
#[must_use]
pub fn content_alignment(
    input: stylo::ContentDistribution,
    display: stylo::Display,
) -> taffy::AlignContent {
    let primary = input.primary();
    let mut align = match primary.value() {
        stylo::AlignFlags::NORMAL => return taffy::AlignContent::NORMAL,
        stylo::AlignFlags::AUTO => return taffy::AlignContent::NORMAL,
        stylo::AlignFlags::START => taffy::AlignContent::START,
        stylo::AlignFlags::END => taffy::AlignContent::END,
        stylo::AlignFlags::LEFT => taffy::AlignContent::START,
        stylo::AlignFlags::RIGHT => taffy::AlignContent::END,
        stylo::AlignFlags::FLEX_START => taffy::AlignContent::FLEX_START,
        stylo::AlignFlags::STRETCH => taffy::AlignContent::STRETCH,
        stylo::AlignFlags::FLEX_END => taffy::AlignContent::FLEX_END,
        stylo::AlignFlags::CENTER => taffy::AlignContent::CENTER,
        stylo::AlignFlags::SPACE_BETWEEN => taffy::AlignContent::SPACE_BETWEEN,
        stylo::AlignFlags::SPACE_AROUND => taffy::AlignContent::SPACE_AROUND,
        stylo::AlignFlags::SPACE_EVENLY => taffy::AlignContent::SPACE_EVENLY,
        // https://www.w3.org/TR/css-align-3/#baseline-align-self
        stylo::AlignFlags::BASELINE => taffy::AlignContent::START,
        stylo::AlignFlags::LAST_BASELINE => taffy::AlignContent::END,
        _ => return taffy::AlignContent::NORMAL,
    };
    let is_block_container = matches!(
        display.inside(),
        stylo::DisplayInside::Flow
            | stylo::DisplayInside::FlowRoot
            | stylo::DisplayInside::TableCell
    );
    let safe = primary.flags().contains(stylo::AlignFlags::SAFE)
        || (is_block_container && !primary.flags().contains(stylo::AlignFlags::UNSAFE));
    if safe {
        align.safety = taffy::AlignmentSafety::Safe;
    }
    align
}

// https://drafts.csswg.org/css-align-3/#distribution-block
#[inline]
#[must_use]
pub fn table_cell_vertical_align(style: &stylo::ComputedValues) -> Option<taffy::AlignContent> {
    let box_styles = style.get_box();
    let mut align = match (
        box_styles.slow_clone_alignment_baseline(),
        box_styles.get_baseline_shift(),
    ) {
        (_, stylo::BaselineShift::Keyword(stylo::BaselineShiftKeyword::Top)) => {
            taffy::AlignContent::START
        }
        (_, stylo::BaselineShift::Keyword(stylo::BaselineShiftKeyword::Bottom)) => {
            taffy::AlignContent::END
        }
        (stylo::AlignmentBaseline::Middle, _) => taffy::AlignContent::CENTER,
        _ => return None,
    };
    align.safety = taffy::AlignmentSafety::Safe;
    Some(align)
}

// https://www.w3.org/TR/2009/WD-css3-flexbox-20090723/#packing
#[must_use]
pub fn box_pack(input: stylo::BoxPack) -> taffy::JustifyContent {
    match input {
        stylo::BoxPack::Start => taffy::JustifyContent::FLEX_START,
        stylo::BoxPack::Center => taffy::JustifyContent::CENTER,
        stylo::BoxPack::End => taffy::JustifyContent::FLEX_END,
        stylo::BoxPack::Justify => taffy::JustifyContent::SPACE_BETWEEN,
    }
}

// https://www.w3.org/TR/2009/WD-css3-flexbox-20090723/#alignment
#[must_use]
pub fn box_align(input: stylo::BoxAlign) -> taffy::AlignItems {
    match input {
        stylo::BoxAlign::Stretch => taffy::AlignItems::STRETCH,
        stylo::BoxAlign::Start => taffy::AlignItems::FLEX_START,
        stylo::BoxAlign::Center => taffy::AlignItems::CENTER,
        stylo::BoxAlign::Baseline => taffy::AlignItems::BASELINE,
        stylo::BoxAlign::End => taffy::AlignItems::FLEX_END,
    }
}

// https://www.w3.org/TR/css-align-3/#positional-values
#[inline]
#[must_use]
pub fn justify_content(
    input: stylo::ContentDistribution,
    flex_direction: stylo::FlexDirection,
    direction: stylo::Direction,
    display: stylo::Display,
) -> taffy::AlignContent {
    let is_row = matches!(
        flex_direction,
        stylo::FlexDirection::Row | stylo::FlexDirection::RowReverse
    );
    let is_rtl = matches!(direction, stylo::Direction::Rtl);
    justify_content_in(input, is_row.then_some(is_rtl), display)
}

#[inline]
#[must_use]
pub fn justify_content_in(
    input: stylo::ContentDistribution,
    left_is_end: Option<bool>,
    display: stylo::Display,
) -> taffy::AlignContent {
    let primary = input.primary();
    let is_right = match primary.value() {
        stylo::AlignFlags::LEFT => false,
        stylo::AlignFlags::RIGHT => true,
        _ => return self::content_alignment(input, display),
    };
    let mut align = match left_is_end {
        Some(left_is_end) if is_right != left_is_end => taffy::AlignContent::END,
        _ => taffy::AlignContent::START,
    };
    if primary.flags().contains(stylo::AlignFlags::SAFE) {
        align.safety = taffy::AlignmentSafety::Safe;
    }
    align
}

// https://www.w3.org/TR/css-align-3/#positional-values
#[expect(
    clippy::match_same_arms,
    reason = "explicit CSS variant arms kept parallel for readability"
)]
#[inline]
#[must_use]
pub fn item_alignment(input: stylo::AlignFlags, is_horiz_rtl: bool) -> Option<taffy::AlignItems> {
    let mut align = match input.value() {
        stylo::AlignFlags::AUTO => return None,
        stylo::AlignFlags::NORMAL => return Some(taffy::AlignItems::NORMAL),
        stylo::AlignFlags::STRETCH => taffy::AlignItems::STRETCH,
        stylo::AlignFlags::FLEX_START => taffy::AlignItems::FLEX_START,
        stylo::AlignFlags::FLEX_END => taffy::AlignItems::FLEX_END,
        stylo::AlignFlags::SELF_START => taffy::AlignItems::SELF_START,
        stylo::AlignFlags::SELF_END => taffy::AlignItems::SELF_END,
        stylo::AlignFlags::START => taffy::AlignItems::START,
        stylo::AlignFlags::END => taffy::AlignItems::END,
        stylo::AlignFlags::LEFT if is_horiz_rtl => taffy::AlignItems::END,
        stylo::AlignFlags::LEFT => taffy::AlignItems::START,
        stylo::AlignFlags::RIGHT if is_horiz_rtl => taffy::AlignItems::START,
        stylo::AlignFlags::RIGHT => taffy::AlignItems::END,
        stylo::AlignFlags::CENTER => taffy::AlignItems::CENTER,
        stylo::AlignFlags::BASELINE => taffy::AlignItems::BASELINE,
        // https://www.w3.org/TR/css-align-3/#baseline-values
        stylo::AlignFlags::LAST_BASELINE => taffy::AlignItems::END,
        _ => return None,
    };
    if input.flags().contains(stylo::AlignFlags::SAFE) {
        align.safety = taffy::AlignmentSafety::Safe;
    } else if input.flags().contains(stylo::AlignFlags::UNSAFE) {
        align.safety = taffy::AlignmentSafety::Unsafe;
    }
    Some(align)
}

#[inline]
#[must_use]
pub fn oof_item_alignment(
    input: stylo::AlignFlags,
    is_inline_axis: bool,
    is_item_rtl: bool,
) -> Option<taffy::AlignItems> {
    let mut align = match input.value() {
        stylo::AlignFlags::LEFT | stylo::AlignFlags::RIGHT if !is_inline_axis => {
            taffy::AlignItems::START
        }
        stylo::AlignFlags::LEFT if is_item_rtl => taffy::AlignItems::SELF_END,
        stylo::AlignFlags::LEFT => taffy::AlignItems::SELF_START,
        stylo::AlignFlags::RIGHT if is_item_rtl => taffy::AlignItems::SELF_START,
        stylo::AlignFlags::RIGHT => taffy::AlignItems::SELF_END,
        _ => return item_alignment(input, is_item_rtl),
    };
    if input.flags().contains(stylo::AlignFlags::SAFE) {
        align.safety = taffy::AlignmentSafety::Safe;
    } else if input.flags().contains(stylo::AlignFlags::UNSAFE) {
        align.safety = taffy::AlignmentSafety::Unsafe;
    }
    Some(align)
}

#[inline]
#[must_use]
pub fn default_item_alignment(input: stylo::AlignFlags, is_horiz_rtl: bool) -> taffy::AlignItems {
    item_alignment(input, is_horiz_rtl).unwrap_or(taffy::AlignItems::NORMAL)
}

#[inline]
#[must_use]
pub fn gap(input: &stylo::Gap) -> taffy::LengthPercentage {
    match input {
        stylo::Gap::Normal => taffy::LengthPercentage::ZERO,
        stylo::Gap::LengthPercentage(val) => length_percentage(&val.0),
    }
}

#[inline]
pub(crate) fn text_align(input: stylo::TextAlign) -> taffy::TextAlign {
    match input {
        stylo::TextAlign::MozLeft => taffy::TextAlign::LegacyLeft,
        stylo::TextAlign::MozRight => taffy::TextAlign::LegacyRight,
        stylo::TextAlign::MozCenter => taffy::TextAlign::LegacyCenter,
        _ => taffy::TextAlign::Auto,
    }
}

#[inline]
#[must_use]
pub fn flex_basis(input: &stylo::FlexBasis) -> taffy::Dimension {
    match input {
        stylo::FlexBasis::Content => taffy::Dimension::content(),
        stylo::FlexBasis::Size(size) => dimension(size),
    }
}

#[inline]
#[must_use]
pub fn flex_direction(input: stylo::FlexDirection) -> taffy::FlexDirection {
    match input {
        stylo::FlexDirection::Row => taffy::FlexDirection::Row,
        stylo::FlexDirection::RowReverse => taffy::FlexDirection::RowReverse,
        stylo::FlexDirection::Column => taffy::FlexDirection::Column,
        stylo::FlexDirection::ColumnReverse => taffy::FlexDirection::ColumnReverse,
    }
}

#[inline]
#[must_use]
pub fn flex_wrap(input: stylo::FlexWrap) -> taffy::FlexWrap {
    if input.contains(stylo::FlexWrap::BALANCE) {
        if input.contains(stylo::FlexWrap::WRAP_REVERSE) {
            taffy::FlexWrap::BalanceReverse
        } else {
            taffy::FlexWrap::Balance
        }
    } else if input.contains(stylo::FlexWrap::WRAP_REVERSE) {
        taffy::FlexWrap::WrapReverse
    } else if input.contains(stylo::FlexWrap::WRAP) {
        taffy::FlexWrap::Wrap
    } else {
        taffy::FlexWrap::NoWrap
    }
}

#[inline]
#[must_use]
pub fn flex_line_count(input: i32) -> u16 {
    saturating_u16(input).max(1)
}

#[expect(
    clippy::match_same_arms,
    reason = "explicit CSS variant arms kept parallel for readability"
)]
#[inline]
#[must_use]
pub fn float(input: stylo::Float, ltr: bool) -> taffy::Float {
    match input {
        stylo::Float::Left => taffy::Float::Left,
        stylo::Float::Right => taffy::Float::Right,
        stylo::Float::None => taffy::Float::None,

        stylo::Float::InlineStart if ltr => taffy::Float::Left,
        stylo::Float::InlineStart => taffy::Float::Right,
        stylo::Float::InlineEnd if ltr => taffy::Float::Right,
        stylo::Float::InlineEnd => taffy::Float::Left,
    }
}

#[expect(
    clippy::match_same_arms,
    reason = "explicit CSS variant arms kept parallel for readability"
)]
#[inline]
#[must_use]
pub fn clear(input: stylo::Clear, ltr: bool) -> taffy::Clear {
    match input {
        stylo::Clear::Left => taffy::Clear::Left,
        stylo::Clear::Right => taffy::Clear::Right,
        stylo::Clear::Both => taffy::Clear::Both,
        stylo::Clear::None => taffy::Clear::None,

        stylo::Clear::InlineStart if ltr => taffy::Clear::Left,
        stylo::Clear::InlineStart => taffy::Clear::Right,
        stylo::Clear::InlineEnd if ltr => taffy::Clear::Right,
        stylo::Clear::InlineEnd => taffy::Clear::Left,
    }
}

#[inline]
#[must_use]
pub fn grid_lanes_direction(
    position: &servo_style::properties::style_structs::Position,
) -> taffy::GridLanesDirection {
    if position
        .grid_auto_flow
        .contains(stylo::GridAutoFlow::COLUMN)
    {
        return taffy::GridLanesDirection::Row;
    }
    let columns_none = matches!(
        position.grid_template_columns,
        stylo::GenericGridTemplateComponent::None
    );
    let rows_none = matches!(
        position.grid_template_rows,
        stylo::GenericGridTemplateComponent::None
    );
    if columns_none && !rows_none {
        taffy::GridLanesDirection::Row
    } else {
        taffy::GridLanesDirection::Column
    }
}

#[inline]
#[must_use]
pub fn fit_tolerance(input: &stylo::FitTolerance, font_size: f32) -> taffy::FitTolerance {
    match input {
        stylo::FitTolerance::Normal => taffy::FitTolerance::length(font_size),
        stylo::FitTolerance::LengthPercentage(lp) => taffy::FitTolerance(length_percentage(&lp.0)),
        stylo::FitTolerance::Infinite => taffy::FitTolerance::INFINITE,
    }
}

#[inline]
#[must_use]
pub fn grid_auto_flow(input: stylo::GridAutoFlow) -> taffy::GridAutoFlow {
    let is_row = input.contains(stylo::GridAutoFlow::ROW);
    let is_dense = input.contains(stylo::GridAutoFlow::DENSE);

    match (is_row, is_dense) {
        (true, false) => taffy::GridAutoFlow::Row,
        (true, true) => taffy::GridAutoFlow::RowDense,
        (false, false) => taffy::GridAutoFlow::Column,
        (false, true) => taffy::GridAutoFlow::ColumnDense,
    }
}

#[inline]
#[must_use]
pub fn grid_line(input: &stylo::GridLine) -> taffy::GridPlacement<Atom> {
    if input.is_auto() {
        taffy::GridPlacement::Auto
    } else if input.is_span {
        if input.ident.0 == stylo::atom!("") {
            taffy::GridPlacement::Span(saturating_u16(input.line_num))
        } else {
            taffy::GridPlacement::NamedSpan(input.ident.0.clone(), saturating_u16(input.line_num))
        }
    } else if input.ident.0 != stylo::atom!("") {
        taffy::GridPlacement::NamedLine(input.ident.0.clone(), saturating_i16(input.line_num))
    } else if input.line_num != 0 {
        taffy::style_helpers::line(saturating_i16(input.line_num))
    } else {
        taffy::GridPlacement::Auto
    }
}

#[expect(
    clippy::match_same_arms,
    reason = "explicit CSS variant arms kept parallel for readability"
)]
#[inline]
#[must_use]
pub fn grid_template_tracks(
    input: &stylo::GridTemplateComponent,
) -> Vec<taffy::GridTemplateComponent<Atom>> {
    match input {
        stylo::GenericGridTemplateComponent::None => Vec::new(),
        stylo::GenericGridTemplateComponent::TrackList(list) => list
            .values
            .iter()
            .map(|track| match track {
                stylo::TrackListValue::TrackSize(size) => {
                    taffy::GridTemplateComponent::Single(track_size(size))
                }
                stylo::TrackListValue::TrackRepeat(repeat) => {
                    taffy::GridTemplateComponent::Repeat(taffy::GridTemplateRepetition {
                        count: track_repeat(repeat.count),
                        tracks: repeat.track_sizes.iter().map(track_size).collect(),
                        line_names: repeat
                            .line_names
                            .iter()
                            .map(|line_name_set| {
                                line_name_set
                                    .iter()
                                    .map(|ident| ident.0.clone())
                                    .collect::<Vec<_>>()
                            })
                            .collect::<Vec<_>>(),
                    })
                }
            })
            .collect(),

        stylo::GenericGridTemplateComponent::Subgrid(_) => Vec::new(),
    }
}

#[expect(
    clippy::match_same_arms,
    reason = "explicit CSS variant arms kept parallel for readability"
)]
#[inline]
#[must_use]
pub fn grid_template_line_names(
    input: &stylo::GridTemplateComponent,
) -> Option<super::wrapper::StyloLineNameIter<'_>> {
    match input {
        stylo::GenericGridTemplateComponent::None => None,
        stylo::GenericGridTemplateComponent::TrackList(list) => {
            Some(super::wrapper::StyloLineNameIter::new(&list.line_names))
        }

        stylo::GenericGridTemplateComponent::Subgrid(_) => None,
    }
}

#[inline]
#[must_use]
pub fn grid_template_area(input: &stylo::NamedArea) -> taffy::GridTemplateArea<Atom> {
    taffy::GridTemplateArea {
        name: input.name.clone(),
        row_start: saturating_u16(input.rows.start),
        row_end: saturating_u16(input.rows.end),
        column_start: saturating_u16(input.columns.start),
        column_end: saturating_u16(input.columns.end),
    }
}

#[inline]
fn grid_template_areas(input: &stylo::GridTemplateAreas) -> Option<taffy::GridTemplateAreas<Atom>> {
    match input {
        stylo::GridTemplateAreas::None => None,
        stylo::GridTemplateAreas::Areas(template_areas_arc) => {
            let template = &template_areas_arc.0;
            Some(taffy::GridTemplateAreas {
                areas: super::wrapper::GridAreaWrapper(&template.areas)
                    .into_iter()
                    .collect(),
                row_count: saturating_u16(template.strings.len()),
                column_count: saturating_u16(template.width),
            })
        }
    }
}

#[inline]
pub fn grid_auto_tracks(input: &stylo::ImplicitGridTracks) -> Vec<taffy::TrackSizingFunction> {
    input.0.iter().map(track_size).collect()
}

#[inline]
#[must_use]
pub fn track_repeat(input: stylo::RepeatCount<i32>) -> taffy::RepetitionCount {
    match input {
        stylo::RepeatCount::Number(val) => taffy::RepetitionCount::Count(saturating_u16(val)),
        stylo::RepeatCount::AutoFill => taffy::RepetitionCount::AutoFill,
        stylo::RepeatCount::AutoFit => taffy::RepetitionCount::AutoFit,
    }
}

#[expect(
    clippy::match_same_arms,
    reason = "explicit CSS variant arms kept parallel for readability"
)]
#[inline]
#[must_use]
pub fn track_size(input: &stylo::TrackSize<stylo::LengthPercentage>) -> taffy::TrackSizingFunction {
    use taffy::MaxTrackSizingFunction;

    match input {
        stylo::TrackSize::Breadth(breadth) => taffy::MinMax {
            min: min_track(breadth),
            max: max_track(breadth),
        },
        stylo::TrackSize::Minmax(min, max) => taffy::MinMax {
            min: min_track(min),
            max: max_track(max),
        },
        stylo::TrackSize::FitContent(limit) => taffy::MinMax {
            min: taffy::MinTrackSizingFunction::AUTO,
            max: match limit {
                stylo::TrackBreadth::Breadth(lp) => {
                    MaxTrackSizingFunction::fit_content(length_percentage(lp))
                }

                stylo::TrackBreadth::Flex(_) => unreachable!(),
                stylo::TrackBreadth::Auto => unreachable!(),
                stylo::TrackBreadth::MinContent => unreachable!(),
                stylo::TrackBreadth::MaxContent => unreachable!(),
            },
        },
    }
}

#[expect(
    clippy::match_same_arms,
    reason = "explicit CSS variant arms kept parallel for readability"
)]
#[inline]
#[must_use]
pub fn min_track(
    input: &stylo::TrackBreadth<stylo::LengthPercentage>,
) -> taffy::MinTrackSizingFunction {
    match input {
        stylo::TrackBreadth::Breadth(lp) => {
            taffy::MinTrackSizingFunction::from(length_percentage(lp))
        }
        stylo::TrackBreadth::Flex(_) => taffy::MinTrackSizingFunction::AUTO,
        stylo::TrackBreadth::Auto => taffy::MinTrackSizingFunction::AUTO,
        stylo::TrackBreadth::MinContent => taffy::MinTrackSizingFunction::MIN_CONTENT,
        stylo::TrackBreadth::MaxContent => taffy::MinTrackSizingFunction::MAX_CONTENT,
    }
}

#[inline]
#[must_use]
pub fn max_track(
    input: &stylo::TrackBreadth<stylo::LengthPercentage>,
) -> taffy::MaxTrackSizingFunction {
    match input {
        stylo::TrackBreadth::Breadth(lp) => {
            taffy::MaxTrackSizingFunction::from(length_percentage(lp))
        }
        stylo::TrackBreadth::Flex(val) => taffy::MaxTrackSizingFunction::from_fr(val.0),
        stylo::TrackBreadth::Auto => taffy::MaxTrackSizingFunction::AUTO,
        stylo::TrackBreadth::MinContent => taffy::MaxTrackSizingFunction::MIN_CONTENT,
        stylo::TrackBreadth::MaxContent => taffy::MaxTrackSizingFunction::MAX_CONTENT,
    }
}

#[must_use]
pub fn to_taffy_style_in(
    style: &stylo::ComputedValues,
    layout_wm: stylo::WritingMode,
) -> taffy::Style<Atom> {
    use super::writing_mode::WritingModeExt;
    let mut taffy_style = to_taffy_style(style);
    layout_wm.transpose_style(&mut taffy_style);
    taffy_style
}

#[expect(
    clippy::too_many_lines,
    reason = "multi-branch CSS layout/paint algorithm"
)]
#[must_use]
pub fn to_taffy_style(style: &stylo::ComputedValues) -> taffy::Style<Atom> {
    let display = style.clone_display();
    let pos = style.get_position();
    let margin = style.get_margin();
    let padding = style.get_padding();
    let border = style.get_border();

    taffy::Style {
        dummy: core::marker::PhantomData,
        display: self::display(display),
        box_sizing: self::box_sizing(style.clone_box_sizing()),
        item_is_table: display.inside() == stylo::DisplayInside::Table,
        item_is_replaced: false,
        item_is_compressible_replaced: false,
        position: self::position(style.clone_position()),
        overflow: taffy::Point {
            x: self::overflow(style.clone_overflow_x()),
            y: self::overflow(style.clone_overflow_y()),
        },
        direction: self::direction(style.clone_direction()),
        scrollbar_width: 0.0,
        contain: self::contain(used_containment(style, BoxKind::NonAtomic)),

        float: self::float(style.clone_float(), style.writing_mode.is_bidi_ltr()),
        clear: self::clear(style.clone_clear(), style.writing_mode.is_bidi_ltr()),

        size: taffy::Size {
            width: self::dimension(&pos.width),
            height: self::dimension(&pos.height),
        },
        min_size: taffy::Size {
            width: self::min_size(&pos.min_width),
            height: self::min_size(&pos.min_height),
        },
        max_size: taffy::Size {
            width: self::max_size(&pos.max_width),
            height: self::max_size(&pos.max_height),
        },
        aspect_ratio: self::aspect_ratio(pos.aspect_ratio),

        inset: self::inset_rect(style),
        margin: taffy::Rect {
            left: self::margin(&margin.margin_left),
            right: self::margin(&margin.margin_right),
            top: self::margin(&margin.margin_top),
            bottom: self::margin(&margin.margin_bottom),
        },
        padding: taffy::Rect {
            left: self::length_percentage(&padding.padding_left.0),
            right: self::length_percentage(&padding.padding_right.0),
            top: self::length_percentage(&padding.padding_top.0),
            bottom: self::length_percentage(&padding.padding_bottom.0),
        },
        border: taffy::Rect {
            left: self::border(&border.border_left_width, border.border_left_style),
            right: self::border(&border.border_right_width, border.border_right_style),
            top: self::border(&border.border_top_width, border.border_top_style),
            bottom: self::border(&border.border_bottom_width, border.border_bottom_style),
        },

        gap: taffy::Size {
            width: self::gap(&pos.column_gap),
            height: self::gap(&pos.row_gap),
        },

        align_content: self::content_alignment(pos.align_content, display),
        justify_content: self::justify_content(
            pos.justify_content,
            pos.flex_direction,
            style.clone_direction(),
            display,
        ),
        align_items: self::default_item_alignment(pos.align_items.0, false),
        align_self: self::item_alignment(pos.align_self.0, false),
        justify_items: self::default_item_alignment(
            (pos.justify_items.computed.0).0,
            style.clone_direction() == stylo::Direction::Rtl,
        ),
        justify_self: self::item_alignment(
            pos.justify_self.0,
            style.clone_direction() == stylo::Direction::Rtl,
        ),
        text_align: self::text_align(style.clone_text_align()),

        flex_direction: self::flex_direction(pos.flex_direction),
        flex_wrap: self::flex_wrap(pos.flex_wrap),
        flex_line_count: self::flex_line_count(pos.flex_line_count),
        flex_grow: pos.flex_grow.0,
        flex_shrink: pos.flex_shrink.0,
        flex_basis: self::flex_basis(&pos.flex_basis),

        grid_auto_flow: self::grid_auto_flow(pos.grid_auto_flow),
        grid_lanes_direction: grid_lanes_direction(pos),
        fit_tolerance: fit_tolerance(
            &style.get_box().fit_tolerance,
            style.get_font().font_size.used_size().px(),
        ),
        grid_template_rows: self::grid_template_tracks(&pos.grid_template_rows),
        grid_template_columns: self::grid_template_tracks(&pos.grid_template_columns),
        grid_template_row_names: match self::grid_template_line_names(&pos.grid_template_rows) {
            Some(iter) => iter
                .map(|line_name_set| line_name_set.cloned().collect::<Vec<_>>())
                .collect::<Vec<_>>(),
            None => Vec::new(),
        },
        grid_template_column_names: match self::grid_template_line_names(&pos.grid_template_columns)
        {
            Some(iter) => iter
                .map(|line_name_set| line_name_set.cloned().collect::<Vec<_>>())
                .collect::<Vec<_>>(),
            None => Vec::new(),
        },
        grid_template_areas: self::grid_template_areas(&pos.grid_template_areas),
        grid_auto_rows: self::grid_auto_tracks(&pos.grid_auto_rows),
        grid_auto_columns: self::grid_auto_tracks(&pos.grid_auto_columns),
        grid_row: taffy::Line {
            start: self::grid_line(&pos.grid_row_start),
            end: self::grid_line(&pos.grid_row_end),
        },
        grid_column: taffy::Line {
            start: self::grid_line(&pos.grid_column_start),
            end: self::grid_line(&pos.grid_column_end),
        },
    }
}
