use anyrender::filters::{Filter, FilterEffect};
use anyrender::{AntiAliasing, PaintScene};
use kurbo::{Affine, BezPath, Cap, Circle, Rect, Stroke, Vec2};
use layout::CopyStyleGetters;
use layout::{BaseDocument, NodeId, node::TextBrush, util::ToColorColor};
use parley::Line;
use peniko::{Fill, Mix};
use servo_style::properties::generated::longhands::text_decoration_style::computed_value::T as TextDecorationStyle;
use servo_style::values::computed::{
    Length, LengthPercentage, TextDecorationLength, TextDecorationLine, TextUnderlinePosition,
};
use servo_style::values::generics::text::{
    GenericTextDecorationInset, GenericTextDecorationLength,
};
use std::collections::HashMap;
use std::sync::Arc;

use crate::color::{Color, ToColorColor as _};
use crate::text::{
    LineTransforms, RunRecord, TextPaintOptions, draw_glyph_run, glyph_run_rect, glyph_runs,
};

pub(crate) type WinAscentCache = HashMap<(u64, u32), Option<f32>>;

fn win_ascent(cache: &mut WinAscentCache, font: &parley::FontData, font_size: f32) -> Option<f32> {
    let ratio = *cache
        .entry((font.data.id(), font.index))
        .or_insert_with(|| win_ascent_ratio(font));
    Some(ratio? * font_size)
}

fn win_ascent_ratio(font: &parley::FontData) -> Option<f32> {
    use skrifa::raw::{FontRef, TableProvider as _};
    let font_ref = FontRef::from_index(font.data.as_ref(), font.index).ok()?;
    let units_per_em = font_ref.head().ok()?.units_per_em();
    let win_ascent = font_ref.os2().ok()?.us_win_ascent();
    Some(f32::from(win_ascent) / f32::from(units_per_em))
}

fn select_best_dash_gap(stroke_length: f64, dash_length: f64, gap_length: f64) -> f64 {
    let available_length = stroke_length + gap_length;
    let min_num_dashes = (available_length / (dash_length + gap_length)).floor();
    let max_num_dashes = min_num_dashes + 1.0;
    let min_num_gaps = min_num_dashes - 1.0;
    let max_num_gaps = max_num_dashes - 1.0;
    if min_num_gaps < 1.0 {
        return gap_length;
    }
    let min_gap = (stroke_length - min_num_dashes * dash_length) / min_num_gaps;
    let max_gap = (stroke_length - max_num_dashes * dash_length) / max_num_gaps;
    if max_gap <= 0.0 || (min_gap - gap_length).abs() < (max_gap - gap_length).abs() {
        min_gap
    } else {
        max_gap
    }
}

#[derive(Clone)]
pub(crate) struct ResolvedDecoration {
    line: TextDecorationLine,
    style: TextDecorationStyle,
    color: Color,
    thickness: TextDecorationLength,
    underline_offset: Option<LengthPercentage>,
    underline_under: bool,
    underline_from_font: bool,
    inset: GenericTextDecorationInset<LengthPercentage>,
}

impl ResolvedDecoration {
    pub(crate) fn composition_underline(color: Color) -> Self {
        Self {
            line: TextDecorationLine::UNDERLINE,
            style: TextDecorationStyle::Solid,
            color,
            thickness: GenericTextDecorationLength::Auto,
            underline_offset: None,
            underline_under: false,
            underline_from_font: false,
            inset: GenericTextDecorationInset::Auto,
        }
    }
}

pub(crate) struct DecorationStackEntry {
    pub(crate) node_id: NodeId,
    pub(crate) fill_color: Color,
    pub(crate) decoration: Option<ResolvedDecoration>,
    pub(crate) text_shadows: Option<Arc<[ResolvedTextShadow]>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ResolvedTextShadow {
    offset: Vec2,
    std_dev: f64,
    color: Color,
}

impl ResolvedTextShadow {
    fn is_blurred(&self) -> bool {
        self.std_dev > 0.0
    }
}

pub(crate) fn resolve_decoration_entry(
    doc: &BaseDocument,
    node_id: NodeId,
    parent: Option<&DecorationStackEntry>,
    scale: f64,
    transforms: LineTransforms<'_>,
) -> DecorationStackEntry {
    let Some(styles) = doc.primary_styles(node_id) else {
        return DecorationStackEntry {
            node_id,
            fill_color: Color::BLACK,
            decoration: None,
            text_shadows: None,
        };
    };

    let itext = styles.get_inherited_text();
    let text = styles.get_text();
    let text_color = itext.color.as_color_color();
    let fill_color = itext
        ._webkit_text_fill_color
        .resolve_to_absolute(&itext.color)
        .as_srgb_color();

    let text_shadows = (!itext.text_shadow.0.is_empty()).then(|| {
        itext
            .text_shadow
            .0
            .iter()
            .map(|shadow| ResolvedTextShadow {
                // https://drafts.csswg.org/css-writing-modes-4/#physical-only
                offset: transforms.physical_to_line(Vec2::new(
                    f64::from(shadow.horizontal.px()) * scale,
                    f64::from(shadow.vertical.px()) * scale,
                )),
                std_dev: f64::from(shadow.blur.px()) * scale / 2.0,
                color: shadow
                    .color
                    .resolve_to_absolute(&itext.color)
                    .as_srgb_color(),
            })
            .collect::<Arc<[_]>>()
    });
    let text_shadows = match (text_shadows, parent.and_then(|p| p.text_shadows.as_ref())) {
        (Some(own), Some(inherited)) if *own == **inherited => Some(inherited.clone()),
        (own, _) => own,
    };

    let drawn_lines = TextDecorationLine::UNDERLINE
        | TextDecorationLine::OVERLINE
        | TextDecorationLine::LINE_THROUGH;
    let line = text.text_decoration_line;
    let is_contents = styles.clone_display().is_contents();
    let decoration = (!is_contents && line.intersects(drawn_lines)).then(|| {
        let color = text
            .text_decoration_color
            .as_absolute()
            .map_or(text_color, ToColorColor::as_color_color);

        ResolvedDecoration {
            line,
            style: text.text_decoration_style,
            color,
            thickness: text.text_decoration_thickness.clone(),
            underline_offset: itext.text_underline_offset.non_auto(),
            underline_under: itext
                .text_underline_position
                .contains(TextUnderlinePosition::UNDER),
            underline_from_font: itext
                .text_underline_position
                .contains(TextUnderlinePosition::FROM_FONT),
            inset: text.text_decoration_inset.clone(),
        }
    });

    DecorationStackEntry {
        node_id,
        fill_color,
        decoration,
        text_shadows,
    }
}

#[derive(Clone)]
pub(crate) struct DecorationRunGeometry {
    pub(crate) baseline: f32,
    pub(crate) ascent: f32,
    pub(crate) descent: f32,
    pub(crate) underline_offset: f32,
    pub(crate) underline_size: f32,
    pub(crate) strikethrough_size: f32,
    pub(crate) font: parley::FontData,
    pub(crate) font_size: f32,
    pub(crate) css_font_size: f64,
}

#[derive(Clone, Copy)]
pub(crate) struct RunShadow<'a> {
    shadow: &'a ResolvedTextShadow,
    clip: Rect,
    offset: Vec2,
}

pub(crate) struct LineDecoration {
    pub(crate) node_id: NodeId,
    pub(crate) deco: ResolvedDecoration,
    pub(crate) offset: Vec2,
    pub(crate) min_x: f64,
    pub(crate) max_x: f64,
    pub(crate) own: Option<DecorationRunGeometry>,
    pub(crate) first: Option<DecorationRunGeometry>,
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
)]
fn decoration_size(
    thickness: &TextDecorationLength,
    metric_size: f32,
    css_font_size: f64,
    scale: f64,
) -> f32 {
    (match thickness {
        GenericTextDecorationLength::LengthPercentage(lp) => {
            f64::from(lp.resolve(Length::new(css_font_size as f32)).px()) * scale
        }
        GenericTextDecorationLength::FromFont => f64::from(metric_size),
        GenericTextDecorationLength::Auto => (css_font_size / 10.0).max(1.0) * scale,
    })
    .floor()
    .max(1.0) as f32
}

#[expect(
    clippy::too_many_arguments,
    reason = "transitional blitz-paint decoration helper (#859)"
)]
#[expect(
    clippy::many_single_char_names,
    clippy::too_many_lines,
    reason = "CSS layout/paint geometry and multi-branch spec rules"
)]
fn draw_decoration_line<S: PaintScene>(
    scene: &mut S,
    transform: Affine,
    scale: f64,
    x0: f64,
    width: f64,
    baseline: f32,
    offset: f32,
    size: f32,
    brush: &anyrender::Paint,
    double_dir: f64,
    deco_style: TextDecorationStyle,
    inset_start: f64,
    inset_end: f64,
) {
    let x = x0 + inset_start;
    let w = width - inset_start - inset_end;
    if w <= 0.0 {
        return;
    }
    let y_top = f64::from(baseline - offset);
    let size = f64::from(size);
    let y = y_top + size / 2.0;

    let [_, b, c, d, _, f] = transform.as_coeffs();
    let axis_aligned = b == 0.0 && c == 0.0 && d != 0.0;
    let draw_solid_line = |scene: &mut S, line_y_top: f64| {
        if axis_aligned {
            let snapped_device_y = (d * line_y_top + f).round();
            let snapped_y = (snapped_device_y - f) / d;
            let rect = Rect::new(x, snapped_y, x + w, snapped_y + size);
            scene.fill(
                Fill::NonZero,
                transform,
                brush,
                None,
                &rect,
                AntiAliasing::Enabled,
            );
        } else {
            let butt_stroke = Stroke::new(size).with_caps(Cap::Butt);
            let cy = line_y_top + size / 2.0;
            let line = kurbo::Line::new((x, cy), (x + w, cy));
            scene.stroke(
                &butt_stroke,
                transform,
                brush,
                None,
                &line,
                AntiAliasing::Enabled,
            );
        }
    };

    match deco_style {
        TextDecorationStyle::None => {}
        TextDecorationStyle::Solid => {
            draw_solid_line(scene, y_top);
        }
        TextDecorationStyle::Double => {
            let gap = if axis_aligned {
                scale.round().max(1.0)
            } else {
                scale
            };
            draw_solid_line(scene, y_top);
            draw_solid_line(scene, y_top + double_dir * (size + gap));
        }
        TextDecorationStyle::Dotted => {
            let radius = size / 2.0;
            let step = 2.0 * size;
            let mut cx = x + radius;
            while cx <= x + w - radius {
                let dot = Circle::new((cx, y), radius);
                scene.fill(
                    Fill::NonZero,
                    transform,
                    brush,
                    None,
                    &dot,
                    AntiAliasing::Enabled,
                );
                cx += step;
            }
        }
        TextDecorationStyle::Dashed => {
            let (dash_ratio, gap_ratio) = if size >= 3.0 { (2.0, 1.0) } else { (3.0, 2.0) };
            let dash = size * dash_ratio;
            let nominal_gap = size * gap_ratio;
            let gap = if w > 2.0 * dash {
                select_best_dash_gap(w, dash, nominal_gap)
            } else {
                nominal_gap
            };
            let mut dx = x;
            while dx < x + w {
                let end = (dx + dash).min(x + w);
                let rect = Rect::new(dx, y - size / 2.0, end, y + size / 2.0);
                scene.fill(
                    Fill::NonZero,
                    transform,
                    brush,
                    None,
                    &rect,
                    AntiAliasing::Enabled,
                );
                dx += dash + gap;
            }
        }
        TextDecorationStyle::Wavy => {
            let amplitude = size;
            let half_wave = (2.0 * size).max(1.0);
            let mut path = BezPath::new();
            path.move_to((x, y));
            let mut px = x;
            let mut up = true;
            while px < x + w {
                let nx = (px + half_wave).min(x + w);
                let ctrl_y = if up {
                    y - 2.0 * amplitude
                } else {
                    y + 2.0 * amplitude
                };
                path.quad_to((f64::midpoint(px, nx), ctrl_y), (nx, y));
                px = nx;
                up = !up;
            }
            let stroke = Stroke::new(size).with_caps(Cap::Round);
            scene.stroke(
                &stroke,
                transform,
                brush,
                None,
                &path,
                AntiAliasing::Enabled,
            );
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "transitional blitz-paint decoration helper (#859)"
)]
#[expect(
    clippy::cast_possible_truncation,
    clippy::too_many_lines,
    reason = "CSS layout/paint geometry and multi-branch spec rules"
)]
pub(crate) fn flush_line_decorations(
    scene: &mut impl PaintScene,
    transform: Affine,
    options: TextPaintOptions,
    deco_boxes: &[LineDecoration],
    win_ascent_ratios: &mut WinAscentCache,
    inline_root_id: NodeId,
    line_baseline: f32,
    shadow: Option<RunShadow<'_>>,
) {
    let TextPaintOptions {
        scale,
        brush_override,
        ..
    } = options;
    let (transform, brush_override) = match shadow {
        Some(RunShadow { shadow, .. }) => (
            transform * Affine::translate(shadow.offset),
            Some(shadow.color),
        ),
        None => (transform, brush_override),
    };
    for acc in deco_boxes.iter().rev() {
        let shadow_clip = shadow.map(|shadow| shadow.clip);
        if let Some(RunShadow { clip, offset, .. }) = shadow
            && (acc.offset != offset || acc.max_x <= clip.x0 || acc.min_x >= clip.x1)
        {
            continue;
        }
        let transform = transform * Affine::translate(acc.offset);

        let deco = &acc.deco;
        let geom = match (&acc.own, &acc.first) {
            (Some(own), _) => own.clone(),
            (None, Some(first)) => {
                let mut geom = first.clone();
                if acc.node_id == inline_root_id {
                    geom.baseline = line_baseline;
                }
                geom
            }
            (None, None) => continue,
        };
        let geom = &geom;
        let width = acc.max_x - acc.min_x;
        if width <= 0.0 {
            continue;
        }
        let clip = shadow_clip.filter(|clip| acc.min_x < clip.x0 || acc.max_x > clip.x1);
        if let Some(clip) = &clip {
            scene.push_clip_layer(Fill::NonZero, transform, clip);
        }
        let brush = anyrender::Paint::from(brush_override.unwrap_or(deco.color));

        let (inset_start, inset_end) = match &deco.inset {
            GenericTextDecorationInset::LengthPercentage { start, end } => {
                let line_length = Length::new((width / scale) as f32);
                (
                    f64::from(start.resolve(line_length).px()) * scale,
                    f64::from(end.resolve(line_length).px()) * scale,
                )
            }
            GenericTextDecorationInset::Auto => (0.0, 0.0),
        };

        if deco.line.contains(TextDecorationLine::UNDERLINE) {
            let size = decoration_size(
                &deco.thickness,
                geom.underline_size,
                geom.css_font_size,
                scale,
            );

            let extra_underline_offset = deco.underline_offset.as_ref().map_or(0.0, |lp| {
                f64::from(lp.resolve(Length::new(geom.css_font_size as f32)).px()) * scale
            });

            let base_offset = if deco.underline_under {
                -geom.descent
            } else if deco.underline_offset.is_some() && !deco.underline_from_font {
                0.0
            } else {
                geom.underline_offset
            };
            let offset = base_offset - extra_underline_offset as f32;

            draw_decoration_line(
                scene,
                transform,
                scale,
                acc.min_x,
                width,
                geom.baseline,
                offset,
                size,
                &brush,
                1.0,
                deco.style,
                inset_start,
                inset_end,
            );
        }
        if deco.line.contains(TextDecorationLine::OVERLINE) {
            let size = decoration_size(
                &deco.thickness,
                geom.underline_size,
                geom.css_font_size,
                scale,
            );
            let ascent =
                win_ascent(win_ascent_ratios, &geom.font, geom.font_size).unwrap_or(geom.ascent);
            let offset = ascent + size;

            draw_decoration_line(
                scene,
                transform,
                scale,
                acc.min_x,
                width,
                geom.baseline,
                offset,
                size,
                &brush,
                -1.0,
                deco.style,
                inset_start,
                inset_end,
            );
        }
        if deco.line.contains(TextDecorationLine::LINE_THROUGH) {
            let size = decoration_size(
                &deco.thickness,
                geom.strikethrough_size,
                geom.css_font_size,
                scale,
            );

            let ascent =
                win_ascent(win_ascent_ratios, &geom.font, geom.font_size).unwrap_or(geom.ascent);
            let offset = ascent / 3.0 + size / 2.0;

            draw_decoration_line(
                scene,
                transform,
                scale,
                acc.min_x,
                width,
                geom.baseline,
                offset,
                size,
                &brush,
                1.0,
                deco.style,
                inset_start,
                inset_end,
            );
        }
        if clip.is_some() {
            scene.pop_layer();
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "transitional blitz-paint text-shadow helper (#859)"
)]
#[expect(
    clippy::cast_possible_truncation,
    reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
)]
pub(crate) fn draw_line_text_shadows(
    scene: &mut impl PaintScene,
    line: &Line<'_, TextBrush>,
    run_records: &[RunRecord],
    deco_boxes: &[LineDecoration],
    win_ascent_ratios: &mut WinAscentCache,
    transform: Affine,
    options: TextPaintOptions,
    inline_root_id: NodeId,
) {
    let line_metrics = line.metrics();
    let line_baseline = line_metrics.baseline;
    let line_height = f64::from(line_metrics.block_max_coord - line_metrics.block_min_coord);

    let mut start = 0;
    while start < run_records.len() {
        let offset = run_records[start].offset;
        let Some(shadow_list) = &run_records[start].shadows else {
            start += 1;
            continue;
        };

        let end = start
            + run_records[start..]
                .iter()
                .take_while(|record| {
                    record.offset == offset
                        && record
                            .shadows
                            .as_ref()
                            .is_some_and(|list| Arc::ptr_eq(list, shadow_list))
                })
                .count();
        let batch = || glyph_runs(line).skip(start).take(end - start);

        let glyph_bounds = batch()
            .map(|run| glyph_run_rect(&run))
            .reduce(|a, b| a.union(b))
            .unwrap_or(Rect::ZERO);
        let has_decorations = deco_boxes.iter().any(|acc| {
            acc.offset == offset && acc.max_x > glyph_bounds.x0 && acc.min_x < glyph_bounds.x1
        });
        let deco_clip = Rect::new(
            glyph_bounds.x0,
            f64::from(line_metrics.block_min_coord) - line_height,
            glyph_bounds.x1,
            f64::from(line_metrics.block_max_coord) + line_height,
        );
        let batch_bounds = if has_decorations {
            glyph_bounds.union(deco_clip)
        } else {
            glyph_bounds
        };

        let run_transform = transform * Affine::translate(offset);
        for shadow in shadow_list.iter().rev() {
            if shadow.color.components[3] <= 0.0 {
                continue;
            }
            if shadow.is_blurred() {
                let filter = Arc::new(Filter::single(
                    FilterEffect::blur(shadow.std_dev as f32),
                    batch_bounds + shadow.offset,
                ));
                let margin = 3.0 * shadow.std_dev;
                let clip = (batch_bounds + shadow.offset).inflate(margin, margin);
                scene.push_layer(
                    Fill::NonZero,
                    Mix::Normal,
                    1.0,
                    run_transform,
                    &clip,
                    Some(filter),
                    None,
                );
            }

            let shadow_transform = run_transform * Affine::translate(shadow.offset);
            for run in batch() {
                draw_glyph_run(scene, &run, shadow.color, shadow_transform, options.hint);
            }
            if has_decorations {
                flush_line_decorations(
                    scene,
                    transform,
                    options,
                    deco_boxes,
                    win_ascent_ratios,
                    inline_root_id,
                    line_baseline,
                    Some(RunShadow {
                        shadow,
                        clip: deco_clip,
                        offset,
                    }),
                );
            }

            if shadow.is_blurred() {
                scene.pop_layer();
            }
        }

        start = end;
    }
}
