use crate::color::{Color, ToColorColor};
use color::DynamicColor;
use kurbo::{self, Affine, Point, Rect, Vec2};
use peniko::{self, ColorStop, Gradient, LinearGradientPosition, SweepGradientPosition};
use servo_style::color::AbsoluteColor;
use servo_style::{
    OwnedSlice,
    values::{
        computed::{
            Angle, AngleOrPercentage, CSSPixelLength, Gradient as StyloGradient, LengthPercentage,
            LineDirection, Percentage,
        },
        generics::{
            NonNegative,
            color::GenericColor,
            image::{
                EndingShape, GenericCircle, GenericEllipse, GenericEndingShape, GenericGradient,
                GenericGradientItem, GradientFlags, ShapeExtent,
            },
            position::GenericPosition,
        },
        specified::{
            percentage::ToPercentage,
            position::{HorizontalPositionKeyword, VerticalPositionKeyword},
        },
    },
};

type GradientItem<T> = GenericGradientItem<GenericColor<Percentage>, T>;
type LinearGradient<'a> = (
    &'a LineDirection,
    &'a [GradientItem<LengthPercentage>],
    GradientFlags,
);
type RadialGradient<'a> = (
    &'a EndingShape<NonNegative<CSSPixelLength>, NonNegative<LengthPercentage>>,
    &'a GenericPosition<LengthPercentage, LengthPercentage>,
    &'a OwnedSlice<GenericGradientItem<GenericColor<Percentage>, LengthPercentage>>,
    GradientFlags,
);
type ConicGradient<'a> = (
    &'a Angle,
    &'a GenericPosition<LengthPercentage, LengthPercentage>,
    &'a OwnedSlice<GenericGradientItem<GenericColor<Percentage>, AngleOrPercentage>>,
    GradientFlags,
);

pub(crate) fn to_peniko_gradient(
    gradient: &StyloGradient,
    origin_rect: Rect,
    bounding_box: Rect,
    scale: f64,
    current_color: &AbsoluteColor,
) -> (peniko::Gradient, Option<Affine>) {
    match gradient {
        // https://developer.mozilla.org/en-US/docs/Web/CSS/gradient/linear-gradient
        GenericGradient::Linear {
            direction,
            items,
            flags,
            ..
        } => linear_gradient(
            (direction, items, *flags),
            origin_rect,
            bounding_box,
            scale,
            current_color,
        ),
        GenericGradient::Radial {
            shape,
            position,
            items,
            flags,
            ..
        } => radial_gradient((shape, position, items, *flags), origin_rect, current_color),
        GenericGradient::Conic {
            angle,
            position,
            items,
            flags,
            ..
        } => conic_gradient((angle, position, items, *flags), origin_rect, current_color),
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
)]
fn linear_gradient(
    gradient: LinearGradient,
    rect: Rect,
    bounding_box: Rect,
    scale: f64,
    current_color: &AbsoluteColor,
) -> (peniko::Gradient, Option<Affine>) {
    let (direction, items, flags) = gradient;

    let center = bounding_box.center();
    let (start, end) = match direction {
        LineDirection::Angle(angle) => {
            let angle = -angle.radians64() + std::f64::consts::PI;
            let offset_length =
                rect.width() / 2.0 * angle.sin().abs() + rect.height() / 2.0 * angle.cos().abs();
            let offset_vec = Vec2::new(angle.sin(), angle.cos()) * offset_length;
            (center - offset_vec, center + offset_vec)
        }
        LineDirection::Horizontal(horizontal) => {
            let start = Point::new(rect.x0, rect.y0 + rect.height() / 2.0);
            let end = Point::new(rect.x1, rect.y0 + rect.height() / 2.0);
            match horizontal {
                HorizontalPositionKeyword::Right => (start, end),
                HorizontalPositionKeyword::Left => (end, start),
            }
        }
        LineDirection::Vertical(vertical) => {
            let start = Point::new(rect.x0 + rect.width() / 2.0, rect.y0);
            let end = Point::new(rect.x0 + rect.width() / 2.0, rect.y1);
            match vertical {
                VerticalPositionKeyword::Top => (end, start),
                VerticalPositionKeyword::Bottom => (start, end),
            }
        }
        LineDirection::Corner(horizontal, vertical) => {
            let (start_x, end_x) = match horizontal {
                HorizontalPositionKeyword::Right => (rect.x0, rect.x1),
                HorizontalPositionKeyword::Left => (rect.x1, rect.x0),
            };
            let (start_y, end_y) = match vertical {
                VerticalPositionKeyword::Top => (rect.y1, rect.y0),
                VerticalPositionKeyword::Bottom => (rect.y0, rect.y1),
            };
            (Point::new(start_x, start_y), Point::new(end_x, end_y))
        }
    };

    let gradient_length = CSSPixelLength::new((start.distance(end) / scale) as f32);
    let repeating = flags.contains(GradientFlags::REPEATING);

    let mut gradient = peniko::Gradient::new_linear(start, end).with_extend(if repeating {
        peniko::Extend::Repeat
    } else {
        peniko::Extend::Pad
    });

    if let Some((first_offset, last_offset)) = resolve_length_color_stops(
        current_color,
        items,
        gradient_length,
        &mut gradient,
        repeating,
        StopDomain::Unbounded,
    ) && gradient.stops.len() > 1
    {
        gradient.kind = peniko::GradientKind::Linear(LinearGradientPosition {
            start: start + (end - start) * f64::from(first_offset),
            end: end + (start - end) * f64::from(1.0 - last_offset),
        });
    }

    (gradient, None)
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
)]
fn radial_gradient(
    gradient: RadialGradient,
    rect: Rect,
    current_color: &AbsoluteColor,
) -> (peniko::Gradient, Option<Affine>) {
    let (shape, position, items, flags) = gradient;
    let repeating = flags.contains(GradientFlags::REPEATING);

    let mut gradient = peniko::Gradient::new_radial((0.0, 0.0), 1.0).with_extend(if repeating {
        peniko::Extend::Repeat
    } else {
        peniko::Extend::Pad
    });

    let (width_px, height_px) = (
        resolve_gradient_length(&position.horizontal, rect.width()),
        resolve_gradient_length(&position.vertical, rect.height()),
    );

    let gradient_scale: Option<Vec2> = match shape {
        GenericEndingShape::Circle(circle) => {
            let scale = match circle {
                GenericCircle::Extent(extent) => match extent {
                    ShapeExtent::FarthestSide => width_px
                        .max(rect.width() - width_px)
                        .max(height_px.max(rect.height() - height_px)),
                    ShapeExtent::ClosestSide => width_px
                        .min(rect.width() - width_px)
                        .min(height_px.min(rect.height() - height_px)),
                    ShapeExtent::FarthestCorner => width_px
                        .abs()
                        .max((rect.width() - width_px).abs())
                        .hypot(height_px.abs().max((rect.height() - height_px).abs())),
                    ShapeExtent::ClosestCorner => width_px
                        .abs()
                        .min((rect.width() - width_px).abs())
                        .hypot(height_px.abs().min((rect.height() - height_px).abs())),
                    _ => 0.0,
                },
                GenericCircle::Radius(radius) => f64::from(radius.0.px()),
            };
            Some(Vec2::new(scale, scale))
        }
        GenericEndingShape::Ellipse(ellipse) => match ellipse {
            GenericEllipse::Extent(extent) => match extent {
                ShapeExtent::FarthestCorner | ShapeExtent::FarthestSide => {
                    let mut scale = Vec2::new(
                        width_px.max(rect.width() - width_px),
                        height_px.max(rect.height() - height_px),
                    );
                    if *extent == ShapeExtent::FarthestCorner {
                        scale *= 2.0_f64.sqrt();
                    }
                    Some(scale)
                }
                ShapeExtent::ClosestCorner | ShapeExtent::ClosestSide => {
                    let mut scale = Vec2::new(
                        width_px.min(rect.width() - width_px),
                        height_px.min(rect.height() - height_px),
                    );
                    if *extent == ShapeExtent::ClosestCorner {
                        scale *= 2.0_f64.sqrt();
                    }
                    Some(scale)
                }
                _ => None,
            },
            GenericEllipse::Radii(x, y) => Some(Vec2::new(
                resolve_gradient_length(&x.0, rect.width()),
                resolve_gradient_length(&y.0, rect.height()),
            )),
        },
    };

    let gradient_transform = {
        if let Some(gradient_scale) = gradient_scale {
            let scale = if let Some((first_offset, last_offset)) = resolve_length_color_stops(
                current_color,
                items,
                CSSPixelLength::new(gradient_scale.x as f32),
                &mut gradient,
                repeating,
                StopDomain::NonNegative,
            ) && gradient.stops.len() >= 2
            {
                f64::from(last_offset - first_offset)
            } else {
                1.0
            };
            Some(
                Affine::scale_non_uniform(gradient_scale.x * scale, gradient_scale.y * scale)
                    .then_translate(get_translation(position, rect)),
            )
        } else {
            None
        }
    };

    (gradient, gradient_transform)
}

fn conic_gradient(
    gradient: ConicGradient,
    rect: Rect,
    current_color: &AbsoluteColor,
) -> (peniko::Gradient, Option<Affine>) {
    let (angle, position, items, flags) = gradient;

    let repeating = flags.contains(GradientFlags::REPEATING);
    let mut gradient = peniko::Gradient::new_sweep((0.0, 0.0), 0.0, std::f32::consts::PI * 2.0)
        .with_extend(if repeating {
            peniko::Extend::Repeat
        } else {
            peniko::Extend::Pad
        });

    if let Some((first_offset, last_offset)) = resolve_angle_color_stops(
        current_color,
        items,
        CSSPixelLength::new(1.0),
        &mut gradient,
        repeating,
    ) && repeating
        && gradient.stops.len() >= 2
    {
        gradient.kind = peniko::GradientKind::Sweep(SweepGradientPosition {
            center: Point::new(0.0, 0.0),
            start_angle: std::f32::consts::PI * 2.0 * first_offset,
            end_angle: std::f32::consts::PI * 2.0 * last_offset,
        });
    }

    let gradient_transform = Some(
        Affine::rotate(f64::from(angle.radians()) - std::f64::consts::PI / 2.0)
            .then_translate(get_translation(position, rect)),
    );

    (gradient, gradient_transform)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StopDomain {
    Unbounded,
    NonNegative,
    Unit,
}

#[inline]
fn resolve_length_color_stops(
    current_color: &AbsoluteColor,
    items: &[GradientItem<LengthPercentage>],
    gradient_length: CSSPixelLength,
    gradient: &mut Gradient,
    repeating: bool,
    domain: StopDomain,
) -> Option<(f32, f32)> {
    resolve_color_stops(
        current_color,
        items,
        gradient_length,
        gradient,
        repeating,
        domain,
        |gradient_length: CSSPixelLength, position: &LengthPercentage| -> Option<f32> {
            position
                .to_percentage_of(gradient_length)
                .map(|percentage| percentage.to_percentage().unwrap_or(0.0))
        },
    )
}

fn lerp_dynamic_color(a: DynamicColor, b: DynamicColor, t: f32) -> DynamicColor {
    let t = t.clamp(0.0, 1.0);
    let [ar, ag, ab, aa] = a.components;
    let [br, bg, bb, ba] = b.components;
    DynamicColor::from_alpha_color(Color::new([
        ar + t * (br - ar),
        ag + t * (bg - ag),
        ab + t * (bb - ab),
        aa + t * (ba - aa),
    ]))
}

fn clip_stops_to_range(stops: &[ColorStop], min_t: f32, max_t: f32) -> Vec<ColorStop> {
    if stops.is_empty() {
        return Vec::new();
    }
    let first = stops[0];
    let last = *stops.last().unwrap();
    if last.offset <= min_t {
        return vec![
            ColorStop {
                color: last.color,
                offset: min_t,
            },
            ColorStop {
                color: last.color,
                offset: max_t,
            },
        ];
    }
    if first.offset >= max_t {
        return vec![
            ColorStop {
                color: first.color,
                offset: min_t,
            },
            ColorStop {
                color: first.color,
                offset: max_t,
            },
        ];
    }

    let mut out: Vec<ColorStop> = Vec::with_capacity(stops.len() + 2);
    for idx in 0..stops.len() {
        let cur = stops[idx];
        if cur.offset < min_t {
            if let Some(&next) = stops.get(idx + 1)
                && next.offset > min_t
            {
                let t = (min_t - cur.offset) / (next.offset - cur.offset);
                out.push(ColorStop {
                    color: lerp_dynamic_color(cur.color, next.color, t),
                    offset: min_t,
                });
            }
            continue;
        }
        if cur.offset > max_t {
            if idx > 0 {
                let prev = stops[idx - 1];
                if prev.offset < max_t {
                    let t = (max_t - prev.offset) / (cur.offset - prev.offset);
                    out.push(ColorStop {
                        color: lerp_dynamic_color(prev.color, cur.color, t),
                        offset: max_t,
                    });
                }
            }
            break;
        }
        out.push(cur);
    }

    if let Some(&first_in) = out.first()
        && first_in.offset > min_t
    {
        out.insert(
            0,
            ColorStop {
                color: first_in.color,
                offset: min_t,
            },
        );
    }
    if let Some(&last_in) = out.last()
        && last_in.offset < max_t
        && max_t.is_finite()
    {
        out.push(ColorStop {
            color: last_in.color,
            offset: max_t,
        });
    }
    out
}

// https://drafts.csswg.org/css-images-3/#color-stop-fixup
#[expect(
    clippy::cast_precision_loss,
    clippy::float_cmp,
    clippy::too_many_lines,
    reason = "CSS layout/paint geometry and multi-branch spec rules"
)]
#[inline]
fn resolve_color_stops<T>(
    current_color: &AbsoluteColor,
    items: &[GradientItem<T>],
    gradient_length: CSSPixelLength,
    gradient: &mut Gradient,
    repeating: bool,
    domain: StopDomain,
    item_resolver: impl Fn(CSSPixelLength, &T) -> Option<f32>,
) -> Option<(f32, f32)> {
    struct RawStop {
        color: DynamicColor,
        offset: Option<f32>,
        hint_before: Option<f32>,
    }

    let mut raw: Vec<RawStop> = Vec::with_capacity(items.len());
    let mut pending_hint: Option<f32> = None;
    for item in items {
        match item {
            GenericGradientItem::SimpleColorStop(color) => {
                raw.push(RawStop {
                    color: color.resolve_to_absolute(current_color).as_dynamic_color(),
                    offset: None,
                    hint_before: pending_hint.take(),
                });
            }
            GenericGradientItem::ComplexColorStop { color, position } => {
                let Some(offset) = item_resolver(gradient_length, position) else {
                    continue;
                };
                if !offset.is_finite() {
                    continue;
                }
                raw.push(RawStop {
                    color: color.resolve_to_absolute(current_color).as_dynamic_color(),
                    offset: Some(offset),
                    hint_before: pending_hint.take(),
                });
            }
            GenericGradientItem::InterpolationHint(position) => {
                pending_hint = item_resolver(gradient_length, position).filter(|v| v.is_finite());
            }
        }
    }

    if raw.is_empty() {
        return None;
    }
    if raw.len() == 1 {
        let color = raw[0].color;
        gradient.stops.push(ColorStop { color, offset: 0.0 });
        gradient.stops.push(ColorStop { color, offset: 1.0 });
        return None;
    }

    if raw[0].offset.is_none() {
        raw[0].offset = Some(0.0);
    }
    if raw.last().unwrap().offset.is_none() {
        raw.last_mut().unwrap().offset = Some(1.0);
    }

    let mut max_pos = raw[0].offset.unwrap();
    for stop in raw.iter_mut().skip(1) {
        if let Some(pos) = stop.offset {
            if pos < max_pos {
                stop.offset = Some(max_pos);
            } else {
                max_pos = pos;
            }
        }
    }

    let mut idx = 0;
    while idx < raw.len() {
        if raw[idx].offset.is_none() {
            let start = idx - 1;
            let mut end = idx + 1;
            while end < raw.len() && raw[end].offset.is_none() {
                end += 1;
            }
            let start_pos = raw[start].offset.unwrap();
            let end_pos = raw[end].offset.unwrap();
            let count = (end - start) as f32;
            for step in 1..(end - start) {
                raw[start + step].offset =
                    Some(start_pos + (end_pos - start_pos) * (step as f32 / count));
            }
            idx = end;
        } else {
            idx += 1;
        }
    }

    let mut stops: Vec<ColorStop> = Vec::with_capacity(raw.len());
    for stop in raw {
        let offset = stop.offset.unwrap();
        let color = stop.color;
        match stop.hint_before {
            None => stops.push(ColorStop { color, offset }),
            Some(hint) => {
                let &last_stop = stops.last().unwrap();
                if hint <= last_stop.offset {
                    stops.push(ColorStop {
                        color,
                        offset: last_stop.offset,
                    });
                    stops.push(ColorStop { color, offset });
                } else if hint >= offset {
                    stops.push(ColorStop {
                        color: last_stop.color,
                        offset,
                    });
                    stops.push(ColorStop { color, offset });
                } else if hint == f32::midpoint(last_stop.offset, offset) {
                    stops.push(ColorStop { color, offset });
                } else {
                    let mid_point = (hint - last_stop.offset) / (offset - last_stop.offset);
                    let mut interpolate_stop = |cur_offset: f32| {
                        let relative_offset =
                            (cur_offset - last_stop.offset) / (offset - last_stop.offset);
                        let multiplier = relative_offset.powf(0.5f32.log(mid_point));
                        stops.push(ColorStop {
                            color: lerp_dynamic_color(last_stop.color, color, multiplier),
                            offset: cur_offset,
                        });
                    };
                    if mid_point > 0.5 {
                        for i in 0..7 {
                            interpolate_stop(
                                last_stop.offset
                                    + (hint - last_stop.offset) * (7.0 + i as f32) / 13.0,
                            );
                        }
                        interpolate_stop(hint + (offset - hint) / 3.0);
                        interpolate_stop(hint + (offset - hint) * 2.0 / 3.0);
                    } else {
                        interpolate_stop(last_stop.offset + (hint - last_stop.offset) / 3.0);
                        interpolate_stop(last_stop.offset + (hint - last_stop.offset) * 2.0 / 3.0);
                        for i in 0..7 {
                            interpolate_stop(hint + (offset - hint) * (i as f32) / 13.0);
                        }
                    }
                    stops.push(ColorStop { color, offset });
                }
            }
        }
    }

    if repeating && stops.len() > 1 {
        let first_offset = stops.first().unwrap().offset;
        let last_offset = stops.last().unwrap().offset;
        if last_offset <= first_offset {
            let color = stops.last().unwrap().color;
            gradient.extend = peniko::Extend::Pad;
            gradient.stops.push(ColorStop { color, offset: 0.0 });
            gradient.stops.push(ColorStop { color, offset: 1.0 });
            return None;
        }
        let span = last_offset - first_offset;
        for mut stop in stops {
            stop.offset = ((stop.offset - first_offset) / span).clamp(0.0, 1.0);
            gradient.stops.push(stop);
        }
        return Some((first_offset, last_offset));
    }

    match domain {
        StopDomain::Unit => {
            let clipped = clip_stops_to_range(&stops, 0.0, 1.0);
            gradient.stops.extend(clipped);
            None
        }
        StopDomain::NonNegative => {
            let max_off = stops.last().unwrap().offset;
            if max_off <= 0.0 {
                let color = stops.last().unwrap().color;
                gradient.stops.push(ColorStop { color, offset: 0.0 });
                gradient.stops.push(ColorStop { color, offset: 1.0 });
                return None;
            }
            let target_max = max_off.max(1.0);
            let mut clipped = clip_stops_to_range(&stops, 0.0, target_max);
            if target_max > 1.0 {
                for stop in &mut clipped {
                    stop.offset = (stop.offset / target_max).clamp(0.0, 1.0);
                }
                gradient.stops.extend(clipped);
                Some((0.0, target_max))
            } else {
                gradient.stops.extend(clipped);
                None
            }
        }
        StopDomain::Unbounded => {
            let first_offset = stops.first().unwrap().offset;
            let last_offset = stops.last().unwrap().offset;
            if last_offset <= first_offset {
                let first_color = stops.first().unwrap().color;
                let last_color = stops.last().unwrap().color;
                if last_offset <= 0.0 {
                    gradient.stops.push(ColorStop {
                        color: last_color,
                        offset: 0.0,
                    });
                    gradient.stops.push(ColorStop {
                        color: last_color,
                        offset: 1.0,
                    });
                } else if first_offset >= 1.0 {
                    gradient.stops.push(ColorStop {
                        color: first_color,
                        offset: 0.0,
                    });
                    gradient.stops.push(ColorStop {
                        color: first_color,
                        offset: 1.0,
                    });
                } else {
                    gradient.stops.push(ColorStop {
                        color: first_color,
                        offset: 0.0,
                    });
                    gradient.stops.push(ColorStop {
                        color: first_color,
                        offset: first_offset,
                    });
                    gradient.stops.push(ColorStop {
                        color: last_color,
                        offset: first_offset,
                    });
                    gradient.stops.push(ColorStop {
                        color: last_color,
                        offset: 1.0,
                    });
                }
                return None;
            }
            if first_offset < 0.0 || last_offset > 1.0 {
                let span = last_offset - first_offset;
                for mut stop in stops {
                    stop.offset = ((stop.offset - first_offset) / span).clamp(0.0, 1.0);
                    gradient.stops.push(stop);
                }
                Some((first_offset, last_offset))
            } else {
                let clipped = clip_stops_to_range(&stops, 0.0, 1.0);
                gradient.stops.extend(clipped);
                None
            }
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
)]
#[inline]
fn resolve_angle_color_stops(
    current_color: &AbsoluteColor,
    items: &[GradientItem<AngleOrPercentage>],
    gradient_length: CSSPixelLength,
    gradient: &mut Gradient,
    repeating: bool,
) -> Option<(f32, f32)> {
    resolve_color_stops(
        current_color,
        items,
        gradient_length,
        gradient,
        repeating,
        StopDomain::Unit,
        |_gradient_length: CSSPixelLength, position: &AngleOrPercentage| -> Option<f32> {
            match position {
                AngleOrPercentage::Angle(angle) => {
                    Some(angle.radians() / (std::f64::consts::PI * 2.0) as f32)
                }
                AngleOrPercentage::Percentage(percentage) => {
                    Some(percentage.to_percentage().unwrap_or(0.0))
                }
            }
        },
    )
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
)]
#[inline]
fn resolve_gradient_length(value: &LengthPercentage, basis: f64) -> f64 {
    f64::from(
        value
            .resolve(CSSPixelLength::new(basis as f32))
            .px()
            .clamp(f32::MIN, f32::MAX),
    )
}

#[inline]
fn get_translation(
    position: &GenericPosition<LengthPercentage, LengthPercentage>,
    rect: Rect,
) -> Vec2 {
    Vec2::new(
        rect.x0 + resolve_gradient_length(&position.horizontal, rect.width()),
        rect.y0 + resolve_gradient_length(&position.vertical, rect.height()),
    )
}
