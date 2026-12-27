use anyrender::{
    AntiAliasing, BoxShadowKind, Filter, Glyph, MaskMode, NonUniformRoundedRect, NormalizedCoord,
    PaintRef, PaintScene, RegisterResourceError, RenderContext, ResourceId,
};
use kurbo::{Affine, BezPath, Rect, Shape, Stroke, Vec2};
use peniko::{BlendMode, Color, Fill, FontData, StyleRef};
use std::any::Any;
use std::sync::Arc;

use crate::render::{RenderError, RgbaImage};

pub(crate) const MAX_VIEWPORT_SIDE: u32 = 4096;

pub(crate) use crate::INVALID_BASE_URL;

pub(crate) fn layout_base_url(url: &url::Url) -> String {
    if url.cannot_be_a_base() {
        INVALID_BASE_URL.to_owned()
    } else {
        url.as_str().to_owned()
    }
}

pub(crate) fn resolve_until_settled(base: &mut layout::DocMut<'_>, animation_seconds: f64) -> u32 {
    let mut passes = 0;
    for _ in 0..8 {
        base.flush_pending_image_failures();
        let first_animation_sample = passes == 0 && base.is_animating();
        if !base.has_changes() && !first_animation_sample {
            break;
        }
        let frame_time =
            base.time_origin() + std::time::Duration::from_secs_f64(animation_seconds.max(0.0));
        base.set_frame_time(frame_time);
        // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — only a rendering update re-resolves hover, so this never does.
        base.resolve_at_frame_time();
        passes += 1;
        if !base.has_changes() {
            break;
        }
    }
    passes
}

pub(crate) struct ScenePainter {
    painter: CullingScene<anyrender_tiny_skia::TinySkiaScenePainter>,
}

impl ScenePainter {
    pub(crate) fn new() -> Self {
        Self {
            painter: CullingScene::new(anyrender_tiny_skia::TinySkiaScenePainter::new(1, 1)),
        }
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element
    pub(crate) fn paint_with_sub_documents(
        &mut self,
        base: &mut layout::DocMut<'_>,
        width: u32,
        height: u32,
        scale: f64,
        omit_background: bool,
        sub_documents: Option<&dyn paint::ExternalSubDocumentProvider>,
    ) -> Result<RgbaImage, RenderError> {
        check_dims(width, height)?;
        self.painter.resize(width, height);
        let visual_zoom = scale / base.viewport().scale_f64();
        paint::paint_scene_with_sub_documents(
            &mut self.painter,
            base.as_ref(),
            paint::PaintViewport {
                visual_zoom,
                width,
                height,
                x_offset: 0,
                y_offset: 0,
            },
            sub_documents,
        );
        Ok(convert(
            self.painter.pixmap(),
            width,
            height,
            omit_background,
        ))
    }
}

// https://docs.rs/anyrender_tiny_skia/0.1.0/src/anyrender_tiny_skia/scene.rs.html — must flatten at its TOLERANCE so a deferred clip rasterizes identically.
const DEFERRED_SHAPE_TOLERANCE: f64 = 0.1;

enum DeferredShape {
    Rect(Rect),
    Path(BezPath),
}

impl DeferredShape {
    fn new(shape: &impl Shape) -> Self {
        match shape.as_rect() {
            Some(rect) => Self::Rect(rect),
            None => Self::Path(shape.to_path(DEFERRED_SHAPE_TOLERANCE)),
        }
    }
}

enum DeferredLayer {
    Group {
        fill: Fill,
        blend: BlendMode,
        alpha: f32,
        transform: Affine,
        clip: DeferredShape,
        filter: Option<Arc<Filter>>,
        backdrop_filter: Option<Arc<Filter>>,
    },
    Clip {
        fill: Fill,
        transform: Affine,
        clip: DeferredShape,
    },
}

impl DeferredLayer {
    fn push_onto<P: PaintScene>(&self, scene: &mut P) {
        match self {
            Self::Group {
                fill,
                blend,
                alpha,
                transform,
                clip,
                filter,
                backdrop_filter,
            } => match clip {
                DeferredShape::Rect(rect) => scene.push_layer(
                    *fill,
                    *blend,
                    *alpha,
                    *transform,
                    rect,
                    filter.clone(),
                    backdrop_filter.clone(),
                ),
                DeferredShape::Path(path) => scene.push_layer(
                    *fill,
                    *blend,
                    *alpha,
                    *transform,
                    path,
                    filter.clone(),
                    backdrop_filter.clone(),
                ),
            },
            Self::Clip {
                fill,
                transform,
                clip,
            } => match clip {
                DeferredShape::Rect(rect) => scene.push_clip_layer(*fill, *transform, rect),
                DeferredShape::Path(path) => scene.push_clip_layer(*fill, *transform, path),
            },
        }
    }
}

enum Layer {
    Flushed,
    Pending(DeferredLayer),
}

pub(crate) struct CullingScene<P: PaintScene> {
    inner: P,
    layers: Vec<Layer>,
    skipped: u32,
}

impl<P: PaintScene> CullingScene<P> {
    pub(crate) fn new(inner: P) -> Self {
        Self {
            inner,
            layers: Vec::new(),
            skipped: 0,
        }
    }

    fn flush_pending(&mut self) {
        for layer in &mut self.layers {
            if let Layer::Pending(deferred) = layer {
                deferred.push_onto(&mut self.inner);
                *layer = Layer::Flushed;
            }
        }
    }

    fn ignore_layer(&mut self) -> bool {
        if self.skipped == 0 {
            return false;
        }
        self.skipped += 1;
        true
    }

    fn begin_draw(&mut self) -> bool {
        if self.skipped > 0 {
            return false;
        }
        self.flush_pending();
        true
    }
}

impl CullingScene<anyrender_tiny_skia::TinySkiaScenePainter> {
    pub(crate) fn resize(&mut self, width: u32, height: u32) {
        self.layers.clear();
        self.skipped = 0;
        self.inner.resize(width, height);
    }

    pub(crate) fn pixmap(&self) -> &tiny_skia::Pixmap {
        self.inner.pixmap()
    }
}

impl<P: PaintScene> RenderContext for CullingScene<P> {
    fn try_register_custom_resource(
        &mut self,
        resource: Box<dyn Any>,
    ) -> Result<ResourceId, RegisterResourceError> {
        self.inner.try_register_custom_resource(resource)
    }

    fn unregister_resource(&mut self, resource_id: ResourceId) {
        self.inner.unregister_resource(resource_id);
    }

    fn renderer_specific_context(&self) -> Option<Box<dyn Any>> {
        self.inner.renderer_specific_context()
    }
}

impl<P: PaintScene> PaintScene for CullingScene<P> {
    fn reset(&mut self) {
        self.layers.clear();
        self.skipped = 0;
        self.inner.reset();
    }

    fn push_layer(
        &mut self,
        fill: Fill,
        blend: impl Into<BlendMode>,
        alpha: f32,
        transform: Affine,
        clip: &impl Shape,
        filter: Option<Arc<Filter>>,
        backdrop_filter: Option<Arc<Filter>>,
    ) {
        if self.ignore_layer() {
            return;
        }
        if filter.is_some() {
            self.flush_pending();
            self.inner
                .push_layer(fill, blend, alpha, transform, clip, filter, backdrop_filter);
            self.layers.push(Layer::Flushed);
            return;
        }
        self.layers.push(Layer::Pending(DeferredLayer::Group {
            fill,
            blend: blend.into(),
            alpha,
            transform,
            clip: DeferredShape::new(clip),
            filter,
            backdrop_filter,
        }));
    }

    fn push_clip_layer(&mut self, fill: Fill, transform: Affine, clip: &impl Shape) {
        if self.ignore_layer() {
            return;
        }
        self.layers.push(Layer::Pending(DeferredLayer::Clip {
            fill,
            transform,
            clip: DeferredShape::new(clip),
        }));
    }

    fn push_mask_layer(
        &mut self,
        fill: Fill,
        mode: MaskMode,
        transform: Affine,
        clip: &impl Shape,
    ) {
        if self.ignore_layer() {
            return;
        }
        if matches!(self.layers.last(), Some(Layer::Pending(_))) {
            self.skipped = 1;
            return;
        }
        self.inner.push_mask_layer(fill, mode, transform, clip);
        self.layers.push(Layer::Flushed);
    }

    fn pop_layer(&mut self) {
        if self.skipped > 0 {
            self.skipped -= 1;
            return;
        }
        match self.layers.pop() {
            Some(Layer::Flushed) => self.inner.pop_layer(),
            Some(Layer::Pending(_)) | None => {}
        }
    }

    fn stroke<'a>(
        &mut self,
        style: &Stroke,
        transform: Affine,
        brush: impl Into<PaintRef<'a>>,
        brush_transform: Option<Affine>,
        shape: &impl Shape,
        anti_aliasing: AntiAliasing,
    ) {
        if !self.begin_draw() {
            return;
        }
        self.inner.stroke(
            style,
            transform,
            brush,
            brush_transform,
            shape,
            anti_aliasing,
        );
    }

    fn fill<'a>(
        &mut self,
        style: Fill,
        transform: Affine,
        brush: impl Into<PaintRef<'a>>,
        brush_transform: Option<Affine>,
        shape: &impl Shape,
        anti_aliasing: AntiAliasing,
    ) {
        if !self.begin_draw() {
            return;
        }
        self.inner.fill(
            style,
            transform,
            brush,
            brush_transform,
            shape,
            anti_aliasing,
        );
    }

    fn draw_glyphs<'a, 's: 'a>(
        &'s mut self,
        font: &'a FontData,
        font_size: f32,
        hint: anyrender::GlyphPixelSnap,
        normalized_coords: &'a [NormalizedCoord],
        embolden: Vec2,
        style: impl Into<StyleRef<'a>>,
        brush: impl Into<PaintRef<'a>>,
        brush_alpha: f32,
        transform: Affine,
        glyph_transform: Option<Affine>,
        glyphs: impl Iterator<Item = Glyph> + Clone,
        anti_aliasing: AntiAliasing,
    ) {
        if !self.begin_draw() {
            return;
        }
        self.inner.draw_glyphs(
            font,
            font_size,
            hint,
            normalized_coords,
            embolden,
            style,
            brush,
            brush_alpha,
            transform,
            glyph_transform,
            glyphs,
            anti_aliasing,
        );
    }

    fn draw_box_shadow(
        &mut self,
        transform: Affine,
        box_shape: &NonUniformRoundedRect,
        offset: Vec2,
        spread: f64,
        std_dev: f64,
        color: Color,
        kind: BoxShadowKind,
    ) {
        if !self.begin_draw() {
            return;
        }
        self.inner
            .draw_box_shadow(transform, box_shape, offset, spread, std_dev, color, kind);
    }
}

fn convert(
    pixmap: &tiny_skia::Pixmap,
    width: u32,
    height: u32,
    omit_background: bool,
) -> RgbaImage {
    let pixels = pixmap.data();
    let mut data = vec![0u8; pixels.len()];
    for (destination, pixel) in data
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(pixels.as_chunks::<4>().0)
    {
        let [red, green, blue, alpha] = *pixel;
        let rgba = if omit_background {
            unpremultiply(red, green, blue, alpha)
        } else {
            over_white(red, green, blue, alpha)
        };
        destination.copy_from_slice(&rgba);
    }
    RgbaImage {
        width,
        height,
        data,
    }
}

fn check_dims(width: u32, height: u32) -> Result<(), RenderError> {
    if width == 0 || height == 0 {
        return Err(RenderError::InvalidViewport);
    }
    if width > MAX_VIEWPORT_SIDE || height > MAX_VIEWPORT_SIDE {
        return Err(RenderError::TooLarge);
    }
    Ok(())
}

fn over_white(red: u8, green: u8, blue: u8, alpha: u8) -> [u8; 4] {
    let blend = |component: u8| component.saturating_add(u8::MAX - alpha);
    [blend(red), blend(green), blend(blue), u8::MAX]
}

fn unpremultiply(red: u8, green: u8, blue: u8, alpha: u8) -> [u8; 4] {
    if alpha == 0 || alpha == u8::MAX {
        return [red, green, blue, alpha];
    }
    let scale = |component: u8| -> u8 {
        let v = (u16::from(component) * 255 + u16::from(alpha) / 2) / u16::from(alpha);
        u8::try_from(v).unwrap_or(255)
    };
    [scale(red), scale(green), scale(blue), alpha]
}
