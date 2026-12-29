use anyrender::{AntiAliasing, GlyphPixelSnap, PaintScene};
use kurbo::{Affine, Rect, Vec2};
use layout::LayoutNodeExt;
use layout::{
    DocRef, NodeId,
    node::{Node, TextBrush, TextLayout, VerticalLines},
};
use parley::{
    Affinity, Cursor, GlyphRun, Layout, Line, LineMetrics, PositionedLayoutItem, Selection,
};
use peniko::Fill;
use servo_style::properties::generated::longhands::visibility::computed_value::T as StyloVisibility;
use std::sync::Arc;

use crate::FONT_EMBOLDEN_ENABLED;
use crate::color::Color;
use crate::render::UNCLIPPED_REACH;
use crate::text_decorations::{
    DecorationRunGeometry, DecorationStackEntry, LineDecoration, LineDecorations,
    ResolvedDecoration, ResolvedTextShadow, WinAscentCache, draw_line_text_shadows,
    flush_line_decorations, resolve_decoration_entry,
};

#[derive(Clone, Copy)]
pub(crate) struct LineTransforms<'a> {
    content_box: Affine,
    vertical: Option<VerticalLines>,
    content_box_width: f64,
    block_offset: f64,
    scale: f64,
    text_layout: Option<&'a TextLayout>,
}

impl<'a> LineTransforms<'a> {
    pub(crate) fn horizontal(transform: Affine) -> Self {
        Self {
            content_box: transform,
            vertical: None,
            content_box_width: 0.0,
            block_offset: 0.0,
            scale: 1.0,
            text_layout: None,
        }
    }

    pub(crate) fn of_inline_root(
        inline_root: &Node,
        layout: &layout::LayoutTable,
        text_layout: &'a TextLayout,
        content_box: Affine,
        scale: f64,
    ) -> Self {
        Self {
            content_box,
            vertical: inline_root.vertical_lines(layout),
            content_box_width: f64::from(layout.final_layout(inline_root.id).content_box_width())
                * scale,
            block_offset: f64::from(text_layout.block_offset) * scale,
            scale,
            text_layout: Some(text_layout),
        }
    }

    fn relative_offset(&self, doc: DocRef<'_>, node_id: NodeId) -> Vec2 {
        let (Some(text_layout), Some(node)) = (self.text_layout, doc.get_node(node_id)) else {
            return Vec2::ZERO;
        };
        let offset = text_layout.relative_offset(doc.tree(), doc.layout(), node);
        let across = match self.vertical {
            None | Some(VerticalLines::FromRight) => offset.y,
            Some(VerticalLines::FromLeft) => -offset.y,
        };
        Vec2::new(f64::from(offset.x), f64::from(across)) * self.scale
    }

    pub(crate) fn physical_to_line(&self, offset: Vec2) -> Vec2 {
        match self.vertical {
            None => offset,
            Some(VerticalLines::FromLeft | VerticalLines::FromRight) => {
                Vec2::new(offset.y, -offset.x)
            }
        }
    }

    // https://drafts.csswg.org/css-writing-modes-4/#text-orientation
    pub(crate) fn of(&self, line: &LineMetrics) -> Affine {
        let line_over = match self.vertical {
            None => return self.content_box * Affine::translate((0.0, self.block_offset)),
            Some(VerticalLines::FromRight) => self.content_box_width - self.block_offset,
            Some(VerticalLines::FromLeft) => {
                self.block_offset + f64::from(line.block_min_coord + line.block_max_coord)
            }
        };
        self.content_box * Affine::new([0.0, 1.0, -1.0, 0.0, line_over, 0.0])
    }
}

pub(crate) struct RunRecord {
    pub(crate) fill_color: Color,
    pub(crate) shadows: Option<Arc<[ResolvedTextShadow]>>,
    pub(crate) offset: Vec2,
}

#[derive(Default)]
pub(crate) struct DrawTextContext {
    stack: Vec<DecorationStackEntry>,
    path_scratch: Vec<NodeId>,
    deco_boxes: Vec<LineDecoration>,
    run_records: Vec<RunRecord>,
    win_ascent_ratios: WinAscentCache,
}

#[derive(Clone, Copy)]
pub(crate) struct TextPaintOptions<'a> {
    pub scale: f64,
    pub brush_override: Option<Color>,
    pub hint: bool,
    pub within: Option<NodeId>,
    pub scope: Option<InlineScope<'a>>,
}

#[derive(Clone, Copy)]
pub(crate) struct InlineScope<'a> {
    pub root: NodeId,
    pub groups: &'a [NodeId],
    pub group: Option<NodeId>,
}

impl InlineScope<'_> {
    fn group_of(&self, path_from_node: impl IntoIterator<Item = NodeId>) -> Option<NodeId> {
        if self.groups.is_empty() {
            return None;
        }
        path_from_node
            .into_iter()
            .take_while(|&id| id != self.root)
            .find(|id| self.groups.contains(id))
    }

    pub(crate) fn contains(&self, doc: DocRef<'_>, node_id: NodeId) -> bool {
        self.group_of(ancestors(doc, Some(node_id))) == self.group
    }

    pub(crate) fn group_around(&self, doc: DocRef<'_>, group_id: NodeId) -> Option<NodeId> {
        self.group_of(ancestors(doc, doc.tree()[group_id].parent))
    }

    pub(crate) fn of_group(self, group_id: NodeId) -> Self {
        Self {
            group: Some(group_id),
            ..self
        }
    }
}

fn ancestors(doc: DocRef<'_>, first: Option<NodeId>) -> impl Iterator<Item = NodeId> {
    std::iter::successors(first, move |&id| doc.tree()[id].parent)
}

pub(crate) fn stroke_inline_layout(
    scene: &mut impl PaintScene,
    text: &TextLayout,
    doc: DocRef<'_>,
    transforms: LineTransforms<'_>,
    options: TextPaintOptions<'_>,
    inline_root_id: NodeId,
    context: &mut DrawTextContext,
) {
    let cut_line = text.clamped_lines.as_ref().and_then(|clamped| {
        let last = clamped.visible_lines.checked_sub(1)?;
        Some((last, text.layout.get(last)?, clamped.cut?))
    });
    stroke_text(
        scene,
        text.visible_lines()
            .take(cut_line.as_ref().map_or(usize::MAX, |&(last, ..)| last)),
        doc,
        transforms,
        options,
        inline_root_id,
        context,
    );
    if let Some((_, line, cut)) = cut_line {
        let cut = f64::from(cut);
        let (left, right) = if text.layout.is_rtl() {
            (cut, UNCLIPPED_REACH)
        } else {
            (-UNCLIPPED_REACH, cut)
        };
        scene.push_clip_layer(
            Fill::NonZero,
            transforms.of(line.metrics()),
            &Rect::new(left, -UNCLIPPED_REACH, right, UNCLIPPED_REACH),
        );
        stroke_text(
            scene,
            std::iter::once(line),
            doc,
            transforms,
            options,
            inline_root_id,
            context,
        );
        scene.pop_layer();
    }
    let ellipsis = text
        .clamped_lines
        .as_ref()
        .and_then(|clamped| clamped.ellipsis.as_ref());
    if let Some(ellipsis) = ellipsis
        && options.within.is_none()
        && options.scope.is_none_or(|scope| scope.group.is_none())
    {
        stroke_text(
            scene,
            ellipsis.lines(),
            doc,
            transforms,
            options,
            inline_root_id,
            context,
        );
    }
}

#[expect(
    clippy::too_many_lines,
    clippy::single_match_else,
    reason = "Parley text run and decoration painting"
)]
pub(crate) fn stroke_text<'a>(
    scene: &mut impl PaintScene,
    lines: impl Iterator<Item = Line<'a, TextBrush>>,
    doc: DocRef<'_>,
    transforms: LineTransforms<'_>,
    options: TextPaintOptions<'_>,
    inline_root_id: NodeId,
    context: &mut DrawTextContext,
) {
    let TextPaintOptions {
        scale,
        brush_override,
        hint,
        within,
        scope,
    } = options;
    let hint = hint && transforms.vertical.is_none();
    let DrawTextContext {
        stack,
        path_scratch,
        deco_boxes,
        run_records,
        win_ascent_ratios,
    } = context;
    stack.clear();
    path_scratch.clear();
    deco_boxes.clear();
    run_records.clear();

    for line in lines {
        let transform = transforms.of(line.metrics());
        deco_boxes.clear();
        run_records.clear();
        let mut line_has_shadows = false;
        let mut composing: Option<LineDecoration> = None;

        for item in line.items() {
            let PositionedLayoutItem::GlyphRun(glyph_run) = item else {
                continue;
            };
            let run = glyph_run.run();
            let font = run.font();
            let font_size = run.font_size();
            let metrics = run.font_metrics();
            let style = glyph_run.style();

            let css_font_size = f64::from(font_size) / scale;

            path_scratch.clear();
            let mut walk_id = Some(style.brush.id);
            while let Some(node_id) = walk_id {
                path_scratch.push(node_id);
                if node_id == inline_root_id {
                    break;
                }
                walk_id = doc.get_node(node_id).and_then(|node| node.parent);
            }
            path_scratch.reverse();
            let is_hidden = doc.primary_styles(style.brush.id).is_some_and(|styles| {
                styles.get_inherited_box().visibility != StyloVisibility::Visible
            });
            let is_elsewhere = within.is_some_and(|node_id| !path_scratch.contains(&node_id))
                || scope.is_some_and(|scope| {
                    scope.group_of(path_scratch.iter().rev().copied()) != scope.group
                });
            if is_hidden || is_elsewhere {
                run_records.push(RunRecord {
                    fill_color: Color::TRANSPARENT,
                    shadows: None,
                    offset: Vec2::ZERO,
                });
                continue;
            }

            let shared = stack
                .iter()
                .zip(path_scratch.iter())
                .take_while(|(entry, node_id)| entry.node_id == **node_id)
                .count();
            stack.truncate(shared);
            for &node_id in &path_scratch[shared..] {
                let entry = resolve_decoration_entry(doc, node_id, stack.last(), scale, transforms);
                stack.push(entry);
            }

            let (fill_color, shadows) = stack.last().map_or((Color::BLACK, None), |e| {
                (e.fill_color, e.text_shadows.clone())
            });
            let fill_color = brush_override.unwrap_or(fill_color);
            let shadows = shadows.filter(|_| brush_override.is_none());
            line_has_shadows |= shadows.is_some();
            let offset = transforms.relative_offset(doc, style.brush.id);
            run_records.push(RunRecord {
                fill_color,
                shadows,
                offset,
            });

            let geometry = DecorationRunGeometry {
                baseline: glyph_run.baseline(),
                ascent: metrics.ascent,
                descent: metrics.descent,
                underline_offset: metrics.underline_offset,
                underline_size: metrics.underline_size,
                strikethrough_size: metrics.strikethrough_size,
                font: font.clone(),
                font_size,
                css_font_size,
            };
            let run_node_id = style.brush.id;
            let run_x0 = f64::from(glyph_run.offset());
            let run_x1 = run_x0 + f64::from(glyph_run.advance());

            for entry in stack.iter() {
                if entry.decoration.is_none() {
                    continue;
                }
                // https://drafts.csswg.org/css-text-decor-4/#line-decoration
                let existing = deco_boxes
                    .iter()
                    .position(|d| d.node_id == entry.node_id && d.offset == offset);
                let idx = match existing {
                    Some(idx) => idx,
                    None => {
                        deco_boxes.push(LineDecoration {
                            node_id: entry.node_id,
                            deco: entry.decoration.clone().unwrap(),
                            offset,
                            min_x: f64::INFINITY,
                            max_x: f64::NEG_INFINITY,
                            own: None,
                            first: None,
                        });
                        deco_boxes.len() - 1
                    }
                };
                let acc = &mut deco_boxes[idx];
                acc.min_x = acc.min_x.min(run_x0);
                acc.max_x = acc.max_x.max(run_x1);
                if acc.first.is_none() {
                    acc.first = Some(geometry.clone());
                }
                if entry.node_id == run_node_id {
                    acc.own = Some(geometry.clone());
                }
            }

            if style.underline.is_some() {
                let acc = composing.get_or_insert_with(|| LineDecoration {
                    node_id: run_node_id,
                    deco: ResolvedDecoration::composition_underline(fill_color),
                    offset,
                    min_x: f64::INFINITY,
                    max_x: f64::NEG_INFINITY,
                    own: None,
                    first: None,
                });
                acc.min_x = acc.min_x.min(run_x0);
                acc.max_x = acc.max_x.max(run_x1);
                acc.first.get_or_insert(geometry);
            }
        }

        let decorations = LineDecorations {
            boxes: deco_boxes,
            inline_root_id,
            line_baseline: line.metrics().baseline,
        };
        if line_has_shadows {
            draw_line_text_shadows(
                scene,
                &line,
                run_records,
                decorations,
                win_ascent_ratios,
                transform,
                options,
            );
        }

        for (glyph_run, record) in glyph_runs(&line).zip(run_records.iter()) {
            let transform = transform * Affine::translate(record.offset);
            draw_glyph_run(scene, &glyph_run, record.fill_color, transform, hint);
        }

        flush_line_decorations(
            scene,
            transform,
            options,
            decorations,
            win_ascent_ratios,
            None,
        );
        if let Some(composing) = composing {
            flush_line_decorations(
                scene,
                transform,
                options,
                LineDecorations {
                    boxes: std::slice::from_ref(&composing),
                    ..decorations
                },
                win_ascent_ratios,
                None,
            );
        }
    }
}

pub(crate) fn glyph_runs<'a, 'b>(
    line: &'b Line<'a, TextBrush>,
) -> impl Iterator<Item = GlyphRun<'a, TextBrush>> + 'b {
    line.items().filter_map(|item| match item {
        PositionedLayoutItem::GlyphRun(glyph_run) => Some(glyph_run),
        PositionedLayoutItem::InlineBox(_) => None,
    })
}

pub(crate) fn draw_glyph_run(
    scene: &mut impl PaintScene,
    glyph_run: &GlyphRun<'_, TextBrush>,
    color: Color,
    transform: Affine,
    hint: bool,
) {
    let run = glyph_run.run();
    let font_size = run.font_size();
    if font_size <= 0.0 || color.components[3] <= 0.0 {
        return;
    }
    let glyph_xform = run
        .synthesis()
        .skew()
        .map(|angle| Affine::skew(f64::from(-angle.to_radians().tan()), 0.0));

    let embolden = if FONT_EMBOLDEN_ENABLED {
        font_embolden(f64::from(font_size), color, transform)
    } else {
        kurbo::Vec2::default()
    };

    let pixel_snap = if !hint {
        GlyphPixelSnap::None
    } else if FONT_EMBOLDEN_ENABLED {
        GlyphPixelSnap::Baseline
    } else {
        GlyphPixelSnap::Hinted
    };

    let normalized_coords: &[i16] = bytemuck::cast_slice(run.normalized_coords());
    scene.draw_glyphs(
        run.font(),
        font_size,
        pixel_snap,
        normalized_coords,
        embolden,
        Fill::NonZero,
        &anyrender::Paint::from(color),
        1.0,
        transform,
        glyph_xform,
        glyph_run.positioned_glyphs().map(|glyph| anyrender::Glyph {
            id: glyph.id as _,
            x: glyph.x,
            y: glyph.y,
        }),
        AntiAliasing::Enabled,
    );
}

pub(crate) fn glyph_run_rect(glyph_run: &GlyphRun<'_, TextBrush>) -> Rect {
    let metrics = glyph_run.run().font_metrics();
    let x0 = f64::from(glyph_run.offset());
    let x1 = x0 + f64::from(glyph_run.advance());
    let baseline = f64::from(glyph_run.baseline());
    let y0 = baseline - f64::from(metrics.ascent);
    let y1 = baseline + f64::from(metrics.descent);
    Rect::new(x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1))
}

pub(crate) fn text_selection_rects(
    layout: &Layout<TextBrush>,
    doc: DocRef<'_>,
    transforms: LineTransforms<'_>,
    selection_start: usize,
    selection_end: usize,
    mut push: impl FnMut(Affine, Rect),
) {
    let anchor = Cursor::from_byte_index(layout, selection_start, Affinity::Downstream);
    let focus = Cursor::from_byte_index(layout, selection_end, Affinity::Downstream);
    let selection = Selection::new(anchor, focus);

    selection.geometry_with(layout, |rect, line_idx| {
        let Some(line) = layout.get(line_idx) else {
            return;
        };
        let transform = transforms.of(line.metrics());
        let mut fill = |x0: f64, x1: f64, offset: Vec2| {
            if x0 < x1 {
                push(transform, Rect::new(x0, rect.y0, x1, rect.y1) + offset);
            }
        };
        let mut start = rect.x0;
        for glyph_run in glyph_runs(&line) {
            let offset = transforms.relative_offset(doc, glyph_run.style().brush.id);
            let run_x0 = f64::from(glyph_run.offset());
            let run_x1 = run_x0 + f64::from(glyph_run.advance());
            if offset == Vec2::ZERO || run_x1 <= start || run_x0 >= rect.x1 {
                continue;
            }
            fill(start, run_x0, Vec2::ZERO);
            let end = run_x1.min(rect.x1);
            fill(run_x0.max(start), end, offset);
            start = end;
        }
        fill(start, rect.x1, Vec2::ZERO);
    });
}

fn font_embolden(font_size: f64, color: Color, transform: Affine) -> kurbo::Vec2 {
    const MAX_DEVICE_EMBOLDEN: f64 = 0.3;
    let [a, b, c, d, _, _] = transform.as_coeffs();
    let (scale_x, scale_y) = (a.hypot(b), c.hypot(d));
    let device_ppem = font_size * (a * d - b * c).abs().sqrt();
    if scale_x == 0.0 || scale_y == 0.0 || !device_ppem.is_finite() {
        return kurbo::Vec2::default();
    }
    let fs = device_ppem * embolden_scale(color);
    kurbo::Vec2::new(
        (0.0121 * fs).min(MAX_DEVICE_EMBOLDEN) / scale_x,
        (0.015_125 * fs).min(MAX_DEVICE_EMBOLDEN) / scale_y,
    )
}

fn embolden_scale(color: Color) -> f64 {
    const POINTS: [(f64, f64); 4] = [(0.1, 0.5), (0.125, 0.72), (0.35, 0.72), (1.0, 1.3)];
    let lum = f64::from(color.discard_alpha().relative_luminance());
    let mut prev = POINTS[0];
    if lum <= prev.0 {
        return prev.1;
    }
    for point in &POINTS[1..] {
        if lum <= point.0 {
            return prev.1 + (point.1 - prev.1) * (lum - prev.0) / (point.0 - prev.0);
        }
        prev = *point;
    }
    prev.1
}
