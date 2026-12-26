use crate::node::ElementData;
use markup5ever::local_name;
use servo_style::values::computed::Display;
use servo_style::values::specified::box_::DisplayOutside;
use taffy::{
    AvailableSpace, BoxSizing, CalcHandle, CoreStyle, LayoutInput, LayoutOutput, MaybeMath,
    MaybeResolve, RequestedAxis, ResolveOrZero as _, RunMode, Size, SizingMode,
};

pub(crate) fn is_replaced_element(element: &ElementData) -> bool {
    let tag_name = &element.name.local;
    element.represents_object_image()
        || *tag_name == local_name!("img")
        || *tag_name == local_name!("svg")
        || *tag_name == local_name!("canvas")
        || *tag_name == local_name!("video")
        || *tag_name == local_name!("embed")
        || *tag_name == local_name!("iframe")
}

// https://drafts.csswg.org/css-images/#intrinsic-dimensions
#[derive(Debug, Clone, Copy, Default)]
pub struct IntrinsicSizes {
    pub width: Option<f32>,
    pub height: Option<f32>,
    pub ratio: Option<f32>,
}

#[derive(Debug, Clone, Copy)]
pub struct ReplacedContext {
    pub intrinsic_sizes: IntrinsicSizes,
    // https://drafts.csswg.org/css-images/#default-object-size
    pub default_object_size: taffy::Size<f32>,
}

enum Violation {
    None,
    Min,
    Max,
}

#[expect(
    clippy::too_many_lines,
    reason = "multi-branch CSS layout/paint algorithm"
)]
pub fn compute_replaced_layout(
    inputs: LayoutInput,
    style: &impl CoreStyle,
    resolve_calc_value: impl Fn(CalcHandle, f32) -> f32,
    context: &ReplacedContext,
) -> LayoutOutput {
    let LayoutInput {
        known_dimensions,
        parent_size,
        available_space,
        sizing_mode,
        run_mode,
        axis: requested_axis,
        ..
    } = inputs;

    let padding = style
        .padding()
        .resolve_or_zero(parent_size.width, &resolve_calc_value);
    let border = style
        .border()
        .resolve_or_zero(parent_size.width, &resolve_calc_value);
    let padding_border = padding + border;
    let pb_sum = Size {
        width: padding_border.left + padding_border.right,
        height: padding_border.top + padding_border.bottom,
    };
    let box_sizing_adjustment = if style.box_sizing() == BoxSizing::BorderBox {
        pb_sum
    } else {
        Size::ZERO
    };

    let is_scroll_container = {
        let overflow = style.overflow();
        overflow.x.is_scroll_container() || overflow.y.is_scroll_container()
    };
    let is_rtl = style.direction() == taffy::Direction::Rtl;
    let overflow_rect_for = |content_box_size: Size<f32>| {
        let start_padding = if is_rtl { padding.right } else { padding.left };
        let end_padding = if is_rtl { padding.left } else { padding.right };
        let client_width = content_box_size.width + padding.left + padding.right;
        taffy::ScrollableOverflow::new(
            taffy::Rect {
                left: 0.0,
                right: if is_rtl {
                    client_width
                } else {
                    start_padding
                        + content_box_size.width
                        + if is_scroll_container {
                            end_padding
                        } else {
                            0.0
                        }
                },
                top: 0.0,
                bottom: padding.top
                    + content_box_size.height
                    + if is_scroll_container {
                        padding.bottom
                    } else {
                        0.0
                    },
            },
            taffy::Point {
                x: is_scroll_container && is_rtl,
                y: false,
            },
        )
    };

    if run_mode == RunMode::ComputeSize
        && let Size {
            width: Some(width),
            height: Some(height),
        } = known_dimensions
    {
        return LayoutOutput::from_outer_size(Size {
            width: width.max(pb_sum.width),
            height: height.max(pb_sum.height),
        });
    }

    let is_usable_ratio = |ratio: &f32| ratio.is_finite() && *ratio > 0.0;
    let intrinsic = context.intrinsic_sizes;
    let style_aspect_ratio = style.aspect_ratio().filter(is_usable_ratio);
    let aspect_ratio: Option<f32> = style_aspect_ratio.or(intrinsic.ratio.filter(is_usable_ratio));

    // https://drafts.csswg.org/css-images/#default-sizing
    let intrinsic_ratio = intrinsic.ratio.filter(is_usable_ratio);
    let default_size = context.default_object_size;
    let inherent_size = match (intrinsic.width, intrinsic.height) {
        (Some(w), Some(h)) => Size {
            width: w,
            height: h,
        },
        (Some(w), None) => Size {
            width: w,
            height: intrinsic_ratio.map_or(default_size.height, |r| w / r),
        },
        (None, Some(h)) => Size {
            width: intrinsic_ratio.map_or(default_size.width, |r| h * r),
            height: h,
        },
        (None, None) => match intrinsic_ratio {
            Some(ratio) => {
                let stretch_fit_width = match available_space.width {
                    AvailableSpace::Definite(width) => Some(width),
                    AvailableSpace::MaxContent => parent_size.width,
                    AvailableSpace::MinContent => None,
                };
                if let Some(width) = stretch_fit_width {
                    Size {
                        width,
                        height: width / ratio,
                    }
                } else {
                    let scale = (default_size.width / ratio).min(default_size.height);
                    Size {
                        width: scale * ratio,
                        height: scale,
                    }
                }
            }
            None => default_size,
        },
    };
    let inherent_size = match style_aspect_ratio {
        Some(ratio) => Size {
            width: inherent_size.width,
            height: ((inherent_size.width + box_sizing_adjustment.width) / ratio
                - box_sizing_adjustment.height)
                .max(0.0),
        },
        None => inherent_size,
    };

    // https://www.w3.org/TR/css-sizing-3/#replaced-percentage-min-contribution
    let basis_for_max_and_preferred = Size {
        width: if available_space.width == AvailableSpace::MinContent {
            Some(0.0)
        } else {
            parent_size.width
        },
        height: parent_size.height,
    };

    // https://drafts.csswg.org/css-sizing-4/#stretch-fit-sizing
    let margin = style
        .margin()
        .resolve_or_zero(parent_size.width, &resolve_calc_value);
    let stretch_size = Size {
        width: parent_size
            .width
            .filter(|_| available_space.width.is_definite())
            .map(|width| (width - margin.horizontal_axis_sum() - pb_sum.width).max(0.0)),
        height: parent_size
            .height
            .filter(|_| available_space.height.is_definite())
            .map(|height| (height - margin.vertical_axis_sum() - pb_sum.height).max(0.0)),
    };

    let size_style = style.size();
    let style_size = size_style
        .maybe_resolve(basis_for_max_and_preferred, &resolve_calc_value)
        .maybe_sub(box_sizing_adjustment);
    let style_size = Size {
        width: if size_style.width.is_stretch() {
            stretch_size.width
        } else {
            style_size.width
        },
        height: if size_style.height.is_stretch() {
            stretch_size.height
        } else {
            style_size.height
        },
    };
    // https://drafts.csswg.org/css-sizing-3/#box-sizing
    let mut min_size = style
        .min_size()
        .maybe_resolve(parent_size, &resolve_calc_value)
        .maybe_sub(box_sizing_adjustment)
        .maybe_max(Size::ZERO);
    let max_size = style
        .max_size()
        .maybe_resolve(basis_for_max_and_preferred, &resolve_calc_value)
        .maybe_sub(box_sizing_adjustment)
        .maybe_max(Size::ZERO)
        .maybe_max(min_size);

    let mut style_size = style_size;
    if sizing_mode == SizingMode::ContentSize {
        match requested_axis {
            RequestedAxis::Horizontal => {
                style_size.width = None;
                min_size.width = None;
            }
            RequestedAxis::Vertical => {
                style_size.height = None;
                min_size.height = None;
            }
            RequestedAxis::Both => {}
        }
    }

    if known_dimensions.width.is_some() | known_dimensions.height.is_some() {
        let style_max_size = style
            .max_size()
            .maybe_resolve(basis_for_max_and_preferred, &resolve_calc_value)
            .maybe_sub(box_sizing_adjustment)
            .maybe_max(Size::ZERO)
            .maybe_max(min_size);

        let content_box_known_dimensions = known_dimensions.maybe_sub(pb_sum);
        let transferred = content_box_known_dimensions
            .maybe_clamp(min_size, style_max_size)
            .maybe_apply_aspect_ratio(aspect_ratio)
            .unwrap_or(inherent_size);

        let size = content_box_known_dimensions
            .unwrap_or(transferred.maybe_clamp(min_size, style_max_size));

        let size = size.map(|s| s.max(0.0));
        return LayoutOutput::from_sizes(size + pb_sum, overflow_rect_for(size));
    }

    let unclamped_size = if style_size.width.is_some() | style_size.height.is_some() {
        style_size
            .maybe_apply_aspect_ratio(aspect_ratio)
            .unwrap_or(inherent_size)
    } else {
        inherent_size
    };

    let size = unclamped_size.map(|s| s.max(0.0));

    let width_violation = if size.width < min_size.width.unwrap_or(0.0) {
        Violation::Min
    } else if size.width > max_size.width.unwrap_or(f32::INFINITY) {
        Violation::Max
    } else {
        Violation::None
    };

    let height_violation = if size.height < min_size.height.unwrap_or(0.0) {
        Violation::Min
    } else if size.height > max_size.height.unwrap_or(f32::INFINITY) {
        Violation::Max
    } else {
        Violation::None
    };

    let Some(aspect_ratio) = aspect_ratio else {
        let size = size.maybe_clamp(min_size, max_size);
        return LayoutOutput::from_sizes(size + pb_sum, overflow_rect_for(size));
    };
    let inv_aspect_ratio = 1.0 / aspect_ratio;

    // https://www.w3.org/TR/CSS22/visudet.html#min-max-widths
    let size = match (width_violation, height_violation) {
        (Violation::None, Violation::None) => size,
        (Violation::Max, Violation::None) => {
            let max_width = max_size.width.unwrap();
            Size {
                width: max_width,
                height: (max_width * inv_aspect_ratio).maybe_max(min_size.height),
            }
        }
        (Violation::Min, Violation::None) => {
            let min_width = min_size.width.unwrap();
            Size {
                width: min_width,
                height: (min_width * inv_aspect_ratio).maybe_min(max_size.height),
            }
        }
        (Violation::None, Violation::Max) => {
            let max_height = max_size.height.unwrap();
            Size {
                width: (max_height * aspect_ratio).maybe_max(min_size.width),
                height: max_height,
            }
        }
        (Violation::None, Violation::Min) => {
            let min_height = min_size.height.unwrap();
            Size {
                width: (min_height * aspect_ratio).maybe_min(max_size.width),
                height: min_height,
            }
        }
        (Violation::Max, Violation::Max) => {
            let max_width = max_size.width.unwrap();
            let max_height = max_size.height.unwrap();
            if max_width / size.width <= max_height / size.height {
                Size {
                    width: max_width,
                    height: (max_width * inv_aspect_ratio).maybe_max(min_size.height),
                }
            } else {
                Size {
                    width: (max_height * aspect_ratio).maybe_max(min_size.width),
                    height: max_height,
                }
            }
        }
        (Violation::Min, Violation::Min) => {
            let min_width = min_size.width.unwrap();
            let min_height = min_size.height.unwrap();
            if min_width / size.width <= min_height / size.height {
                Size {
                    width: (min_height * aspect_ratio).maybe_min(max_size.width),
                    height: min_height,
                }
            } else {
                Size {
                    width: min_width,
                    height: (min_width * inv_aspect_ratio).maybe_min(max_size.height),
                }
            }
        }
        (Violation::Min, Violation::Max) => {
            let min_width = min_size.width.unwrap();
            let max_height = max_size.height.unwrap();
            Size {
                width: min_width,
                height: max_height,
            }
        }
        (Violation::Max, Violation::Min) => {
            let max_width = max_size.width.unwrap();
            let min_height = min_size.height.unwrap();
            Size {
                width: max_width,
                height: min_height,
            }
        }
    };

    LayoutOutput::from_sizes(size + pb_sum, overflow_rect_for(size))
}

pub(crate) fn is_replaced_box(element: &ElementData) -> bool {
    let tag_name = &element.name.local;
    is_replaced_element(element)
        || *tag_name == local_name!("input")
        || *tag_name == local_name!("textarea")
        || *tag_name == local_name!("button")
        // https://html.spec.whatwg.org/multipage/rendering.html#the-select-element-2
        || *tag_name == local_name!("select")
}

// https://drafts.csswg.org/css-display/#layout-specific-display
pub(crate) fn replaced_used_display(display: Display) -> Display {
    match display.outside() {
        DisplayOutside::InternalTable
        | DisplayOutside::InternalRuby
        | DisplayOutside::TableCaption => Display::inline(),
        _ => display,
    }
}
