use std::collections::HashMap;
use std::sync::Arc;

use glifo::FontEmbolden;
use kurbo::{Affine, Diagonal2, Rect, Shape};
use peniko::{BlendMode, Color, Compose, Fill, ImageAlphaType, ImageData, ImageFormat, Mix};
use vello_common::filter_effects::{
    CustomFilter, CustomFilterRef, EdgeMode as VelloEdgeMode, FilterGraph, FilterPrimitive,
};
use vello_common::paint::ImageSource;
use vello_common::pixmap::PixelMetadata;
use vello_cpu::{PaintType, Pixmap, RenderContext, Resources};

use crate::raster::damage::{BinnedScene, PixelRect, rects_intersect};
use crate::scene::{
    AntiAliasing, BoxShadowGeometry, Command, EdgeMode, FLATTEN_TOLERANCE, Filter, FilterEffect,
    GlyphPixelSnap, GlyphStyle, Paint, PaintShape, Pattern, Scene,
};

const MAX_PATTERN_CACHE_BYTES: usize = 16 * 1024 * 1024;
const MAX_PATTERN_CACHE_ENTRIES: usize = 64;
const MAX_IMAGE_CACHE_ENTRIES: usize = 256;
const MAX_FILTER_PX: f32 = 256.0;

#[derive(Clone, Copy)]
enum ClipKind {
    ClipPath,
    ClipLayer,
}

#[derive(Clone, Copy)]
enum ActiveLayer {
    Layer,
    Clip(ClipKind),
    Mask(ClipKind),
}

pub(crate) struct VelloWorker {
    render_ctx: Option<RenderContext>,
    pixmap: Option<Pixmap>,
    resources: Resources,
    image_cache: HashMap<u64, (Arc<Pixmap>, u64)>,
    pattern_cache: HashMap<(u64, u16, u16), (Arc<Pixmap>, u64)>,
    pattern_cache_bytes: usize,
    frame: u64,
    layer_stack: Vec<ActiveLayer>,
}

impl VelloWorker {
    pub(crate) fn new() -> Self {
        Self {
            render_ctx: None,
            pixmap: None,
            resources: Resources::new(),
            image_cache: HashMap::new(),
            pattern_cache: HashMap::new(),
            pattern_cache_bytes: 0,
            frame: 0,
            layer_stack: Vec::new(),
        }
    }

    pub(crate) fn prepare_scene_images(&mut self, scene: &Scene) -> HashMap<u64, Arc<Pixmap>> {
        let mut prepared = HashMap::new();
        self.collect_scene_images(scene, &mut prepared);
        prepared
    }

    fn collect_scene_images(&mut self, scene: &Scene, prepared: &mut HashMap<u64, Arc<Pixmap>>) {
        for cmd in scene.commands() {
            let (Command::Fill { brush: paint, .. }
            | Command::Stroke { brush: paint, .. }
            | Command::GlyphRun { brush: paint, .. }) = cmd
            else {
                continue;
            };
            match paint {
                Paint::Image(img) => {
                    let id = img.image.data.id();
                    prepared
                        .entry(id)
                        .or_insert_with(|| self.get_or_convert_image(&img.image, None));
                }
                Paint::Pattern(pattern) => {
                    self.collect_scene_images(pattern.scene(), prepared);
                }
                Paint::Solid(_) | Paint::Gradient(_) => {}
            }
        }
    }

    pub(crate) fn render_region(
        &mut self,
        scene: &Scene,
        binned: Option<&BinnedScene>,
        shared_images: Option<&HashMap<u64, Arc<Pixmap>>>,
        render_rect: PixelRect,
        omit_background: bool,
    ) -> &[u8] {
        let Ok(rw) = u16::try_from(render_rect.width) else {
            return &[];
        };
        let Ok(rh) = u16::try_from(render_rect.height) else {
            return &[];
        };
        if rw == 0 || rh == 0 {
            return &[];
        }

        let needs_new = self
            .render_ctx
            .as_ref()
            .is_none_or(|ctx| ctx.width() != rw || ctx.height() != rh);
        if needs_new {
            self.render_ctx = Some(RenderContext::new(rw, rh));
        } else if let Some(ctx) = self.render_ctx.as_mut() {
            ctx.reset();
        }

        self.layer_stack.clear();
        self.frame = self.frame.wrapping_add(1);

        // https://drafts.fxtf.org/compositing-1/#rootgroup — keep the root canvas transparent unless backdrop-filter needs the initial white canvas backdrop; otherwise composite over white on blit.
        let prefill_white =
            !omit_background && binned.is_some_and(|b| !b.backdrop_regions.is_empty());
        let mut ctx = self.render_ctx.take().expect("render context initialized");
        if prefill_white {
            ctx.set_transform(Affine::IDENTITY);
            ctx.set_paint(PaintType::Solid(Color::WHITE));
            ctx.reset_paint_transform();
            ctx.set_fill_rule(Fill::NonZero);
            ctx.fill_rect(&Rect::new(0.0, 0.0, f64::from(rw), f64::from(rh)));
        }

        let offset = Affine::translate((-f64::from(render_rect.x), -f64::from(render_rect.y)));
        let cull_rect = render_rect.to_rect();
        self.replay_commands(
            &mut ctx,
            scene,
            binned,
            shared_images,
            offset,
            Some(cull_rect),
        );
        ctx.flush();

        let pixmap_needs_new = self
            .pixmap
            .as_ref()
            .is_none_or(|p| p.width() != rw || p.height() != rh);
        if pixmap_needs_new {
            self.pixmap = Some(Pixmap::new(rw, rh));
        }
        let pixmap = self.pixmap.as_mut().expect("pixmap initialized");
        ctx.render(pixmap.as_mut(), &mut self.resources);
        self.render_ctx = Some(ctx);

        self.maintain_caches();
        self.pixmap
            .as_ref()
            .map_or(&[], vello_cpu::Pixmap::data_as_u8_slice)
    }

    fn maintain_caches(&mut self) {
        let frame = self.frame;
        if self.image_cache.len() > MAX_IMAGE_CACHE_ENTRIES {
            self.image_cache
                .retain(|_, (_, used)| frame.wrapping_sub(*used) <= 2);
        }
        let mut removed_bytes = 0usize;
        self.pattern_cache.retain(|_, (pixmap, used)| {
            let keep = frame.wrapping_sub(*used) <= 2;
            if !keep {
                removed_bytes += pixmap.data_as_u8_slice().len();
            }
            keep
        });
        self.pattern_cache_bytes = self.pattern_cache_bytes.saturating_sub(removed_bytes);
    }

    #[expect(
        clippy::too_many_lines,
        reason = "command replay dispatch across all paint command variants"
    )]
    fn replay_commands(
        &mut self,
        ctx: &mut RenderContext,
        scene: &Scene,
        binned: Option<&BinnedScene>,
        shared_images: Option<&HashMap<u64, Arc<Pixmap>>>,
        offset: Affine,
        cull_rect: Option<Rect>,
    ) {
        let commands = scene.commands();
        let mut idx = 0usize;
        while idx < commands.len() {
            let cmd = &commands[idx];
            if let (Some(binned), Some(cull)) = (binned, cull_rect) {
                match cmd {
                    Command::PushLayer { .. } | Command::PushClipLayer { .. } => {
                        let scope = binned.cmd_bboxes[idx];
                        if scope.is_zero_area() || !rects_intersect(scope, cull) {
                            let end = binned.cmd_end[idx] as usize;
                            if end >= idx && end < commands.len() {
                                idx = end + 1;
                                continue;
                            }
                        }
                    }
                    Command::PushMaskLayer { .. } | Command::PopLayer => {}
                    _ => {
                        let bbox = binned.cmd_bboxes[idx];
                        if !bbox.is_zero_area() && !rects_intersect(bbox, cull) {
                            idx += 1;
                            continue;
                        }
                    }
                }
            }

            match cmd {
                Command::PushLayer {
                    fill,
                    blend,
                    alpha,
                    transform,
                    clip,
                    filter,
                    backdrop_filter,
                } => {
                    let shifted = offset * *transform;
                    let clip_path = clip.to_bez_path();
                    ctx.set_transform(shifted);
                    ctx.set_fill_rule(*fill);
                    let has_backdrop = backdrop_filter.is_some();
                    if let Some(bf) = backdrop_filter.as_deref().and_then(convert_filter) {
                        ctx.push_backdrop_filter(&clip_path, Some(*alpha), bf);
                    }
                    let converted_filter = filter.as_deref().and_then(convert_filter);
                    ctx.push_layer(
                        if has_backdrop { None } else { Some(&clip_path) },
                        Some(*blend),
                        Some(*alpha),
                        None,
                        converted_filter,
                    );
                    self.layer_stack.push(ActiveLayer::Layer);
                }
                Command::PushClipLayer {
                    fill,
                    transform,
                    clip,
                } => {
                    let shifted = offset * *transform;
                    let force_layer = binned.is_some_and(|b| b.cmd_has_filter[idx]);
                    let kind = push_clip(ctx, *fill, shifted, clip, force_layer);
                    self.layer_stack.push(ActiveLayer::Clip(kind));
                }
                Command::PushMaskLayer {
                    fill,
                    mode,
                    transform,
                    clip,
                } => {
                    // https://drafts.fxtf.org/css-masking-1/#MaskElement — luminance masks convert RGB luminance to alpha before DestIn compositing.
                    let luminance_filter =
                        (*mode == crate::scene::MaskMode::Luminance).then(|| {
                            vello_common::filter_effects::Filter::from_primitive(
                                FilterPrimitive::ColorMatrix {
                                    matrix: [
                                        0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
                                        0.0, 0.0, 0.0, 0.2126, 0.7152, 0.0722, 0.0, 0.0,
                                    ],
                                },
                            )
                        });
                    ctx.push_layer(
                        None,
                        Some(BlendMode::new(Mix::Normal, Compose::DestIn)),
                        None,
                        None,
                        luminance_filter,
                    );
                    let shifted = offset * *transform;
                    let kind = push_clip(ctx, *fill, shifted, clip, false);
                    self.layer_stack.push(ActiveLayer::Mask(kind));
                }
                Command::PopLayer => {
                    if let Some(active) = self.layer_stack.pop() {
                        match active {
                            ActiveLayer::Layer | ActiveLayer::Clip(ClipKind::ClipLayer) => {
                                ctx.pop_layer();
                            }
                            ActiveLayer::Clip(ClipKind::ClipPath) => ctx.pop_clip(),
                            ActiveLayer::Mask(ClipKind::ClipPath) => {
                                ctx.pop_clip();
                                ctx.pop_layer();
                            }
                            ActiveLayer::Mask(ClipKind::ClipLayer) => {
                                ctx.pop_layer();
                                ctx.pop_layer();
                            }
                        }
                    }
                }
                Command::Fill {
                    style,
                    transform,
                    brush,
                    brush_transform,
                    shape,
                    anti_aliasing,
                } => {
                    let shifted = offset * *transform;
                    ctx.set_aliasing_threshold(aliasing_threshold(*anti_aliasing));
                    ctx.set_transform(shifted);
                    ctx.set_fill_rule(*style);
                    self.set_paint(ctx, brush, shared_images, shifted, *brush_transform);
                    if let Some(rect) = shape.as_rect() {
                        ctx.fill_rect(&rect);
                    } else {
                        ctx.fill_path(&shape.to_bez_path());
                    }
                    ctx.set_aliasing_threshold(None);
                }
                Command::Stroke {
                    style,
                    transform,
                    brush,
                    brush_transform,
                    shape,
                    anti_aliasing,
                } => {
                    let shifted = offset * *transform;
                    ctx.set_aliasing_threshold(aliasing_threshold(*anti_aliasing));
                    ctx.set_transform(shifted);
                    ctx.set_stroke(style.clone());
                    self.set_paint(ctx, brush, shared_images, shifted, *brush_transform);
                    ctx.stroke_path(&shape.to_bez_path());
                    ctx.set_aliasing_threshold(None);
                }
                Command::GlyphRun {
                    font,
                    font_size,
                    pixel_snap,
                    normalized_coords,
                    embolden,
                    style,
                    brush,
                    transform,
                    glyph_transform,
                    glyphs,
                    anti_aliasing,
                    ..
                } => {
                    let shifted = snap_near_upright(offset * *transform);
                    ctx.set_aliasing_threshold(aliasing_threshold(*anti_aliasing));
                    ctx.set_transform(shifted);
                    self.set_paint(ctx, brush, shared_images, shifted, None);

                    let snap = GlyphOriginSnap::new(shifted, *pixel_snap);
                    let hint = pixel_snap.hints();
                    let font_embolden = FontEmbolden::new(Diagonal2::new(embolden.x, embolden.y));
                    let mapped = glyphs.iter().map(|g| vello_cpu::Glyph {
                        id: g.id,
                        x: snap.map_or(g.x, |s| s.x(g.x)),
                        y: snap.map_or(g.y, |s| s.y(g.y)),
                    });

                    match style {
                        GlyphStyle::Fill(fill) => {
                            ctx.set_fill_rule(*fill);
                            let use_mask_cache = *fill == Fill::NonZero
                                && anti_aliasing.is_enabled()
                                && matches!(brush, Paint::Solid(_))
                                && supports_glyph_caching(shifted, *glyph_transform);
                            if use_mask_cache {
                                if ctx
                                    .fill_glyphs_cached(
                                        &mut self.resources,
                                        font,
                                        *font_size,
                                        hint,
                                        normalized_coords,
                                        font_embolden,
                                        *glyph_transform,
                                        mapped.clone(),
                                    )
                                    .is_err()
                                {
                                    let _ = ctx
                                        .glyph_run(&mut self.resources, font)
                                        .font_size(*font_size)
                                        .hint(hint)
                                        .normalized_coords(normalized_coords)
                                        .font_embolden(font_embolden)
                                        .glyph_transform(glyph_transform.unwrap_or_default())
                                        .fill_glyphs(mapped);
                                }
                            } else {
                                let _ = ctx
                                    .glyph_run(&mut self.resources, font)
                                    .font_size(*font_size)
                                    .hint(hint)
                                    .normalized_coords(normalized_coords)
                                    .font_embolden(font_embolden)
                                    .glyph_transform(glyph_transform.unwrap_or_default())
                                    .fill_glyphs(mapped);
                            }
                        }
                        GlyphStyle::Stroke(stroke) => {
                            ctx.set_stroke(stroke.clone());
                            let _ = ctx
                                .glyph_run(&mut self.resources, font)
                                .font_size(*font_size)
                                .hint(hint)
                                .normalized_coords(normalized_coords)
                                .glyph_transform(glyph_transform.unwrap_or_default())
                                .stroke_glyphs(mapped);
                        }
                    }
                    ctx.set_aliasing_threshold(None);
                }
                Command::BoxShadow {
                    transform,
                    box_shape,
                    offset: shadow_offset,
                    spread,
                    std_dev,
                    color,
                    kind,
                } => {
                    let shifted = offset * *transform;
                    draw_box_shadow(
                        ctx,
                        shifted,
                        box_shape,
                        *shadow_offset,
                        *spread,
                        *std_dev,
                        *color,
                        *kind,
                    );
                }
            }
            idx += 1;
        }
    }

    fn set_paint(
        &mut self,
        ctx: &mut RenderContext,
        paint: &Paint,
        shared_images: Option<&HashMap<u64, Arc<Pixmap>>>,
        transform: Affine,
        brush_transform: Option<Affine>,
    ) {
        let bt = brush_transform.unwrap_or(Affine::IDENTITY);
        let (vello_paint, paint_transform) = match paint {
            Paint::Solid(color) => (PaintType::Solid(*color), bt),
            Paint::Gradient(gradient) => (PaintType::Gradient(gradient.clone()), bt),
            Paint::Image(img) => {
                let pixmap = self.get_or_convert_image(&img.image, shared_images);
                (
                    PaintType::Image(vello_cpu::Image {
                        image: ImageSource::Pixmap(pixmap),
                        sampler: img.sampler,
                    }),
                    bt,
                )
            }
            Paint::Pattern(pattern) => {
                if let Some((pixmap, pixel_transform)) =
                    self.pattern_pixmap(pattern, shared_images, transform * bt)
                {
                    (
                        PaintType::Image(vello_cpu::Image {
                            image: ImageSource::Pixmap(pixmap),
                            sampler: peniko::ImageSampler::new()
                                .with_extend(peniko::Extend::Repeat)
                                .with_quality(peniko::ImageQuality::Medium),
                        }),
                        bt * pixel_transform,
                    )
                } else {
                    (PaintType::Solid(Color::TRANSPARENT), bt)
                }
            }
        };
        ctx.set_paint(vello_paint);
        ctx.set_paint_transform(paint_transform);
    }

    fn get_or_convert_image(
        &mut self,
        image: &ImageData,
        shared_images: Option<&HashMap<u64, Arc<Pixmap>>>,
    ) -> Arc<Pixmap> {
        let id = image.data.id();
        if let Some(pixmap) = shared_images.and_then(|map| map.get(&id)) {
            return Arc::clone(pixmap);
        }
        if let Some((pixmap, used)) = self.image_cache.get_mut(&id) {
            *used = self.frame;
            return pixmap.clone();
        }
        let pixmap = convert_image(image);
        self.image_cache.insert(id, (pixmap.clone(), self.frame));
        pixmap
    }

    fn pattern_pixmap(
        &mut self,
        pattern: &Pattern,
        shared_images: Option<&HashMap<u64, Arc<Pixmap>>>,
        transform: Affine,
    ) -> Option<(Arc<Pixmap>, Affine)> {
        let tile = pattern.tile();
        let (width, height) = pattern_raster_size(tile, transform)?;
        let scale = Affine::scale_non_uniform(
            f64::from(width) / tile.width(),
            f64::from(height) / tile.height(),
        );
        let pixel_transform = Affine::translate(tile.origin().to_vec2()) * scale.inverse();
        let key = (pattern.id(), width, height);
        if let Some((pixmap, used)) = self.pattern_cache.get_mut(&key) {
            *used = self.frame;
            return Some((pixmap.clone(), pixel_transform));
        }
        let mut sub = VelloWorker::new();
        let mut ctx = RenderContext::new(width, height);
        let offset = scale * Affine::translate(-tile.origin().to_vec2());
        sub.replay_commands(&mut ctx, pattern.scene(), None, shared_images, offset, None);
        ctx.flush();
        let mut pixmap = Pixmap::new(width, height);
        ctx.render(pixmap.as_mut(), &mut sub.resources);
        let pixmap = Arc::new(pixmap);
        self.cache_pattern(key, pixmap.clone());
        Some((pixmap, pixel_transform))
    }

    fn cache_pattern(&mut self, key: (u64, u16, u16), pixmap: Arc<Pixmap>) {
        let bytes = pixmap.data_as_u8_slice().len();
        if bytes > MAX_PATTERN_CACHE_BYTES {
            return;
        }
        while self.pattern_cache.len() >= MAX_PATTERN_CACHE_ENTRIES
            || self.pattern_cache_bytes + bytes > MAX_PATTERN_CACHE_BYTES
        {
            let oldest = self
                .pattern_cache
                .iter()
                .min_by_key(|(_, (_, used))| *used)
                .map(|(k, _)| *k);
            let Some(oldest) = oldest else {
                break;
            };
            if let Some((evicted, _)) = self.pattern_cache.remove(&oldest) {
                self.pattern_cache_bytes = self
                    .pattern_cache_bytes
                    .saturating_sub(evicted.data_as_u8_slice().len());
            }
        }
        self.pattern_cache_bytes += bytes;
        self.pattern_cache.insert(key, (pixmap, self.frame));
    }
}

fn aliasing_threshold(aa: AntiAliasing) -> Option<u8> {
    if aa.is_enabled() { None } else { Some(128) }
}

fn is_pixel_aligned_rect(transform: Affine, clip: &PaintShape) -> Option<Rect> {
    let rect = clip.as_rect()?;
    let [sx, ky, kx, sy, tx, ty] = transform.as_coeffs();
    if ky != 0.0 || kx != 0.0 || sx <= 0.0 || sy <= 0.0 {
        return None;
    }
    let x0 = sx * rect.x0 + tx;
    let y0 = sy * rect.y0 + ty;
    let x1 = sx * rect.x1 + tx;
    let y1 = sy * rect.y1 + ty;
    if x0.fract() == 0.0 && y0.fract() == 0.0 && x1.fract() == 0.0 && y1.fract() == 0.0 {
        Some(rect)
    } else {
        None
    }
}

fn push_clip(
    ctx: &mut RenderContext,
    fill: Fill,
    transform: Affine,
    clip: &PaintShape,
    force_layer: bool,
) -> ClipKind {
    ctx.set_transform(transform);
    ctx.set_fill_rule(fill);
    if !force_layer && let Some(rect) = is_pixel_aligned_rect(transform, clip) {
        ctx.push_clip_rect(&rect);
        ClipKind::ClipPath
    } else {
        ctx.push_clip_layer(&clip.to_bez_path());
        ClipKind::ClipLayer
    }
}

fn snap_near_upright(transform: Affine) -> Affine {
    const EPS: f64 = 1e-6;
    let [a, b, c, d, tx, ty] = transform.as_coeffs();
    if b.abs() <= EPS && c.abs() <= EPS {
        let d = if (a - d).abs() <= EPS { a } else { d };
        Affine::new([a, 0.0, 0.0, d, tx, ty])
    } else {
        transform
    }
}

#[expect(
    clippy::float_cmp,
    reason = "exact uniform upright transform check for glyph mask caching"
)]
fn supports_glyph_caching(transform: Affine, glyph_transform: Option<Affine>) -> bool {
    let [a, b, c, d, _, _] = (transform * glyph_transform.unwrap_or_default()).as_coeffs();
    b == 0.0 && c == 0.0 && a == d && a > 0.0
}

#[derive(Clone, Copy)]
struct GlyphOriginSnap {
    scale_x: f64,
    offset_x: f64,
    snap_y: Option<(f64, f64)>,
}

impl GlyphOriginSnap {
    fn new(transform: Affine, pixel_snap: GlyphPixelSnap) -> Option<Self> {
        let [sx, ky, kx, sy, tx, ty] = transform.as_coeffs();
        if ky != 0.0 || kx != 0.0 || sx <= 0.0 {
            return None;
        }
        let snap_y =
            (pixel_snap.snaps_baseline() && sy != 0.0 && sy.is_finite()).then_some((sy, ty));
        Some(Self {
            scale_x: sx,
            offset_x: tx,
            snap_y,
        })
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "snapped glyph x coordinate in f32 user space"
    )]
    fn x(self, x: f32) -> f32 {
        let device_x = self.scale_x * f64::from(x) + self.offset_x;
        let snapped = (device_x * 4.0 + 0.5).floor() / 4.0;
        ((snapped - self.offset_x) / self.scale_x) as f32
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "snapped glyph y coordinate in f32 user space"
    )]
    fn y(self, y: f32) -> f32 {
        let Some((scale_y, offset_y)) = self.snap_y else {
            return y;
        };
        let device_y = scale_y * f64::from(y) + offset_y;
        let snapped = device_y.round();
        ((snapped - offset_y) / scale_y) as f32
    }
}

// https://drafts.csswg.org/css-backgrounds-3/#shadow-blur — CSS Gaussian blur uses σ = blur/2; vello_cpu shades erf(d / std_dev), so multiply by √2.
#[expect(
    clippy::too_many_arguments,
    clippy::float_cmp,
    clippy::cast_possible_truncation,
    reason = "CSS box-shadow parameters and f64-to-f32 vello_cpu bridge"
)]
fn draw_box_shadow(
    ctx: &mut RenderContext,
    transform: Affine,
    box_shape: &crate::scene::NonUniformRoundedRect,
    offset: kurbo::Vec2,
    spread: f64,
    std_dev: f64,
    color: Color,
    kind: crate::scene::BoxShadowKind,
) {
    let geometry = BoxShadowGeometry::new(box_shape, offset, spread, std_dev, kind);
    ctx.set_transform(transform);
    ctx.set_paint(PaintType::Solid(color));
    ctx.reset_paint_transform();
    ctx.set_fill_rule(Fill::NonZero);
    if geometry.std_dev == 0.0 {
        let clip = geometry.needs_clip();
        if clip {
            ctx.push_clip_path(&geometry.area);
        }
        ctx.fill_path(&geometry.unblurred_path());
        if clip {
            ctx.pop_clip();
        }
        return;
    }

    let std_dev = geometry.std_dev * std::f64::consts::SQRT_2;
    let shadow = &geometry.shadow;
    let radii = &shadow.radii;
    let uniform = [radii.top_right, radii.bottom_right, radii.bottom_left]
        .iter()
        .all(|r| *r == radii.top_left)
        && radii.top_left.x == radii.top_left.y;
    if geometry.is_inset() || uniform {
        ctx.fill_blurred_rounded_rect_in(
            &geometry.area,
            &shadow.rect,
            shadow.average_radius() as f32,
            std_dev as f32,
            geometry.is_inset(),
        );
        return;
    }

    let extent = shadow
        .rect
        .inflate(3.0 * geometry.std_dev, 3.0 * geometry.std_dev);
    let [a, b, c, d, tx, ty] = transform.as_coeffs();
    let snap = |val: f64, offset_axis: f64| {
        if a == 1.0 && b == 0.0 && c == 0.0 && d == 1.0 {
            (val + offset_axis).round() - offset_axis
        } else {
            val
        }
    };
    let mid_x = snap(f64::midpoint(shadow.rect.x0, shadow.rect.x1), tx);
    let mid_y = snap(f64::midpoint(shadow.rect.y0, shadow.rect.y1), ty);
    let ex0 = snap(extent.x0, tx);
    let ey0 = snap(extent.y0, ty);
    let ex1 = snap(extent.x1, tx);
    let ey1 = snap(extent.y1, ty);
    let quadrants = [
        (Rect::new(ex0, ey0, mid_x, mid_y), radii.top_left),
        (Rect::new(mid_x, ey0, ex1, mid_y), radii.top_right),
        (Rect::new(mid_x, mid_y, ex1, ey1), radii.bottom_right),
        (Rect::new(ex0, mid_y, mid_x, ey1), radii.bottom_left),
    ];
    for (quad, r) in quadrants {
        let radius = if r.x <= 0.0 || r.y <= 0.0 {
            0.0
        } else {
            f64::midpoint(r.x, r.y) as f32
        };
        ctx.push_clip_path(&quad.to_path(FLATTEN_TOLERANCE));
        ctx.fill_blurred_rounded_rect_in(
            &geometry.area,
            &shadow.rect,
            radius,
            std_dev as f32,
            false,
        );
        ctx.pop_clip();
    }
}

fn convert_filter(filter: &Filter) -> Option<vello_common::filter_effects::Filter> {
    if filter.effects.is_empty() {
        return None;
    }
    let mut graph = FilterGraph::new();
    let mut last = None;
    for effect in &filter.effects {
        let primitive = match effect {
            FilterEffect::Blur {
                std_deviation_x,
                std_deviation_y,
                edge_mode,
            } => FilterPrimitive::GaussianBlur {
                std_deviation_x: std_deviation_x.clamp(0.0, MAX_FILTER_PX),
                std_deviation_y: std_deviation_y.clamp(0.0, MAX_FILTER_PX),
                edge_mode: convert_edge_mode(*edge_mode),
            },
            FilterEffect::DropShadow {
                dx,
                dy,
                std_deviation,
                color,
                edge_mode,
            } => FilterPrimitive::DropShadow {
                dx: dx.clamp(-MAX_FILTER_PX, MAX_FILTER_PX),
                dy: dy.clamp(-MAX_FILTER_PX, MAX_FILTER_PX),
                std_deviation: std_deviation.clamp(0.0, MAX_FILTER_PX),
                color: *color,
                edge_mode: convert_edge_mode(*edge_mode),
            },
            FilterEffect::Offset { dx, dy } => FilterPrimitive::Offset { dx: *dx, dy: *dy },
            FilterEffect::ColorMatrix(matrix) => FilterPrimitive::ColorMatrix { matrix: *matrix },
            FilterEffect::Flood(color) => FilterPrimitive::Flood { color: *color },
            FilterEffect::Svg(svg) => {
                FilterPrimitive::Custom(CustomFilterRef(Arc::new(SvgPixelFilter {
                    filter: Arc::clone(&svg.filter),
                    expansion: svg.expansion,
                    scale: svg.scale,
                })))
            }
        };
        last = Some(graph.add(primitive, None));
    }
    graph.set_output(last?);
    Some(vello_common::filter_effects::Filter {
        graph: Arc::new(graph),
    })
}

fn convert_edge_mode(mode: EdgeMode) -> VelloEdgeMode {
    match mode {
        EdgeMode::None => VelloEdgeMode::None,
        EdgeMode::Duplicate => VelloEdgeMode::Duplicate,
        EdgeMode::Wrap => VelloEdgeMode::Wrap,
    }
}

#[derive(Debug)]
struct SvgPixelFilter {
    filter: Arc<usvg::filter::Filter>,
    expansion: Rect,
    scale: f64,
}

impl CustomFilter for SvgPixelFilter {
    // https://drafts.fxtf.org/filter-effects-1/#FilterElement
    #[expect(
        clippy::cast_possible_truncation,
        reason = "filtra affine coefficients are f32"
    )]
    fn apply(
        &self,
        pixels: &mut [u8],
        width: u16,
        height: u16,
        pixmap_origin: (u16, u16),
        transform: Affine,
    ) {
        let local_offset =
            Affine::translate((-f64::from(pixmap_origin.0), -f64::from(pixmap_origin.1)))
                * transform
                * Affine::scale(self.scale);
        let [m0, m1, m2, m3, tx, ty] = local_offset.as_coeffs();
        let sx = m0.hypot(m1);
        let sy = m2.hypot(m3);
        if !sx.is_finite() || !sy.is_finite() || sx <= 0.0 || sy <= 0.0 {
            return;
        }
        let scale_x = if m0 < 0.0 { -sx } else { sx };
        let scale_y = if m3 < 0.0 { -sy } else { sy };
        let filtra_transform =
            filtra::Transform::new(scale_x as f32, scale_y as f32, tx as f32, ty as f32);
        let mut pool = filtra::cpu::BufferPool::new(0);
        filtra::apply(
            &self.filter,
            filtra::cpu::PixmapMut::from_data(pixels, u32::from(width), u32::from(height)),
            &mut pool,
            filtra_transform,
            |_img_group, _subregion, _rect, _data| {},
        );
    }

    fn filter_expansion(&self) -> Rect {
        self.expansion
    }
}

fn convert_image(image: &ImageData) -> Arc<Pixmap> {
    let width = u16::try_from(image.width).unwrap_or(u16::MAX);
    let height = u16::try_from(image.height).unwrap_or(u16::MAX);
    let mut bytes = image.data.data().to_vec();
    if image.format == ImageFormat::Bgra8 {
        for pixel in bytes.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
    }
    let may_have_transparency = !all_opaque(&bytes);
    let alpha_type = if may_have_transparency {
        image.alpha_type
    } else {
        ImageAlphaType::AlphaPremultiplied
    };
    Arc::new(Pixmap::from_parts(
        bytes,
        width,
        height,
        PixelMetadata {
            alpha_type,
            may_have_transparency,
        },
    ))
}

fn all_opaque(data: &[u8]) -> bool {
    let (body, tail) = data.as_chunks::<64>();
    body.iter().all(|block| {
        block
            .as_chunks::<4>()
            .0
            .iter()
            .fold(255, |acc, p| acc & p[3])
            == 255
    }) && tail.as_chunks::<4>().0.iter().all(|p| p[3] == 255)
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "bounded pattern raster size clamped to u16"
)]
fn pattern_raster_size(tile: Rect, transform: Affine) -> Option<(u16, u16)> {
    const MAX_PATTERN_SIDE: f64 = 2048.0;
    let [sx0, ky, kx, sy0, _, _] = transform.as_coeffs();
    let sx = sx0.hypot(ky);
    let sy = kx.hypot(sy0);
    let width = (tile.width().abs() * sx).ceil();
    let height = (tile.height().abs() * sy).ceil();
    if !width.is_finite() || !height.is_finite() || width < 1.0 || height < 1.0 {
        return None;
    }
    Some((
        width.min(MAX_PATTERN_SIDE) as u16,
        height.min(MAX_PATTERN_SIDE) as u16,
    ))
}
