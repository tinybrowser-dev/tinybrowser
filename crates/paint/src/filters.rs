use layout::util::ToColorColor as _;
use servo_style::color::AbsoluteColor;
pub(crate) use servo_style::computed_values::filter::single_value::T as StyloFilter;

use anyrender::filters::{Filter, FilterEffect};
use kurbo::Rect;

pub(crate) fn convert_filters(filters: &[StyloFilter], bounds: Rect) -> Option<Filter> {
    // https://drafts.fxtf.org/filter-effects-1/#filter-function-list
    if filters.iter().all(filter_is_noop) {
        return None;
    }

    Some(Filter::linear_list(
        filters
            .iter()
            .filter(|filter| !filter_is_noop(filter))
            .filter_map(convert_single_filter),
        bounds,
    ))
}

#[expect(
    clippy::float_cmp,
    reason = "CSS filter identity defaults are exact 0.0 / 1.0 constants"
)]
fn filter_is_noop(filter: &StyloFilter) -> bool {
    match filter {
        StyloFilter::Blur(radius) => radius.px() == 0.0,
        StyloFilter::Brightness(amount)
        | StyloFilter::Contrast(amount)
        | StyloFilter::Saturate(amount) => amount.0 == 1.0,
        StyloFilter::Opacity(amount) => amount.0 == 1.0,
        StyloFilter::Grayscale(amount)
        | StyloFilter::Invert(amount)
        | StyloFilter::Sepia(amount) => amount.0 == 0.0,
        StyloFilter::HueRotate(angle) => angle.radians() == 0.0,
        StyloFilter::DropShadow(_) => false,
        StyloFilter::Url(_) => true,
    }
}

pub(crate) fn convert_single_filter(filter: &StyloFilter) -> Option<FilterEffect> {
    Some(match filter {
        StyloFilter::Blur(radius) => FilterEffect::blur(radius.px()),
        StyloFilter::Brightness(amount) => FilterEffect::brightness(amount.0),
        StyloFilter::Contrast(amount) => FilterEffect::contrast(amount.0),
        StyloFilter::Grayscale(amount) => FilterEffect::grayscale(amount.0),
        StyloFilter::HueRotate(angle) => FilterEffect::hue_rotate(angle.radians()),
        StyloFilter::Invert(amount) => FilterEffect::invert(amount.0),
        StyloFilter::Opacity(amount) => FilterEffect::opacity(amount.0),
        StyloFilter::Saturate(amount) => FilterEffect::saturate(amount.0),
        StyloFilter::Sepia(amount) => FilterEffect::sepia(amount.0),
        StyloFilter::DropShadow(shadow) => FilterEffect::drop_shadow(
            shadow.horizontal.px(),
            shadow.vertical.px(),
            shadow.blur.px(),
            shadow
                .color
                .resolve_to_absolute(&AbsoluteColor::BLACK)
                .as_color_color(),
        ),
        StyloFilter::Url(_) => return None,
    })
}
