use anyrender::{
    AntiAliasing, BoxShadowKind, Filter, Glyph, MaskMode, NonUniformRoundedRect, NormalizedCoord,
    PaintRef, PaintScene, RegisterResourceError, RenderContext, ResourceId,
};
use kurbo::{Affine, BezPath, Rect, Shape, Stroke, Vec2};
use peniko::{BlendMode, Color, Fill, FontData, StyleRef};
use std::any::Any;
use std::sync::Arc;

#[cfg(test)]
use crate::render::providers::{BlitzFetch, BlitzHandler};
use crate::render::{RenderError, RgbaImage};

pub(crate) const MAX_VIEWPORT_SIDE: u32 = 4096;

pub(crate) use crate::INVALID_BASE_URL;

pub(crate) fn blitz_base_url(url: &url::Url) -> String {
    if url.cannot_be_a_base() {
        INVALID_BASE_URL.to_owned()
    } else {
        url.as_str().to_owned()
    }
}

pub(crate) fn resolve_until_settled(
    base: &mut blitz_dom::BaseDocument,
    animation_seconds: f64,
) -> u32 {
    let mut passes = 0;
    for _ in 0..8 {
        base.handle_messages();
        let first_animation_sample = passes == 0 && base.is_animating();
        if !base.has_changes() && !first_animation_sample {
            break;
        }
        base.resolve(animation_seconds);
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

    #[cfg(test)]
    pub(crate) fn paint(
        &mut self,
        base: &mut blitz_dom::BaseDocument,
        width: u32,
        height: u32,
        scale: f64,
        omit_background: bool,
    ) -> Result<RgbaImage, RenderError> {
        self.paint_with_sub_documents(base, width, height, scale, omit_background, None)
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element
    pub(crate) fn paint_with_sub_documents(
        &mut self,
        base: &mut blitz_dom::BaseDocument,
        width: u32,
        height: u32,
        scale: f64,
        omit_background: bool,
        sub_documents: Option<&dyn blitz_paint::ExternalSubDocumentProvider>,
    ) -> Result<RgbaImage, RenderError> {
        check_dims(width, height)?;
        self.painter.resize(width, height);
        blitz_paint::paint_scene_with_sub_documents(
            &mut self.painter,
            base,
            scale,
            width,
            height,
            0,
            0,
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
        hint: bool,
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

#[cfg(test)]
pub(crate) fn render_html(html: &str, width: u32, height: u32) -> Result<RgbaImage, RenderError> {
    let viewport = blitz_traits::shell::Viewport::new(
        width,
        height,
        1.0,
        blitz_traits::shell::ColorScheme::Light,
    );
    let config = blitz_dom::DocumentConfig {
        viewport: Some(viewport),
        ..blitz_dom::DocumentConfig::default()
    };
    let document = blitz_html::HtmlDocument::from_html(html, config);
    let mut base: blitz_dom::BaseDocument = document.into();
    base.resolve(0.0);
    paint(&mut base, width, height, 1.0, false)
}

#[cfg(test)]
pub(crate) fn resolve_frame(
    base: &mut blitz_dom::BaseDocument,
    fetches: &tokio::sync::mpsc::UnboundedReceiver<(BlitzFetch, BlitzHandler)>,
) -> bool {
    resolve_until_settled(base, 0.0);
    !base.has_pending_critical_resources() && fetches.is_empty()
}

#[cfg(test)]
pub(crate) fn paint(
    base: &mut blitz_dom::BaseDocument,
    width: u32,
    height: u32,
    scale: f64,
    omit_background: bool,
) -> Result<RgbaImage, RenderError> {
    ScenePainter::new().paint(base, width, height, scale, omit_background)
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

#[cfg(test)]
mod tests {
    use super::{
        Affine, AntiAliasing, BlendMode, BoxShadowKind, Color, CullingScene, Fill, Filter,
        FontData, Glyph, MaskMode, NonUniformRoundedRect, NormalizedCoord, PaintRef, PaintScene,
        Rect, RenderContext, Shape, Stroke, StyleRef, Vec2, paint, render_html, resolve_frame,
    };
    use crate::render::providers::{TinyNetProvider, TinyShell};
    use anyrender_tiny_skia::TinySkiaScenePainter;
    use kurbo::RoundedRect;
    use std::io::{Read, Write};
    use std::sync::Arc;
    use std::time::Duration;
    use test_support::wait_until;

    #[test]
    fn linear_gradient_paints_endpoints() {
        let image = render_html(
            "<!doctype html><html><body style=\"margin:0\"><div style=\"width:200px;height:120px;background:linear-gradient(red,blue)\"></div></body></html>",
            200,
            120,
        )
        .expect("blitz render");
        assert_eq!((image.width, image.height), (200, 120));
        let top = &image.data[0..4];
        let bottom_start = (119 * 200 * 4) as usize;
        let bottom = &image.data[bottom_start..bottom_start + 4];
        assert!(
            top[0] > 200 && top[3] == 255,
            "gradient starts red, got {top:?}"
        );
        assert!(
            bottom[2] > 200 && bottom[3] == 255,
            "gradient ends blue, got {bottom:?}"
        );
    }

    #[test]
    fn external_stylesheet_applies_before_paint() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let body = "div{background:rgb(0,0,255)}";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/css\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
        });
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (settle_tx, _settle_rx) = std::sync::mpsc::channel();
        let net = Arc::new(TinyNetProvider::new(tx, settle_tx));
        let viewport = blitz_traits::shell::Viewport::new(
            200,
            120,
            1.0,
            blitz_traits::shell::ColorScheme::Light,
        );
        let config = blitz_dom::DocumentConfig {
            viewport: Some(viewport),
            net_provider: Some(net),
            shell_provider: Some(Arc::new(TinyShell::new())),
            ..blitz_dom::DocumentConfig::default()
        };
        let html = format!(
            "<!doctype html><html><head><link rel=stylesheet href=\"http://127.0.0.1:{port}/a.css\"></head><body style=\"margin:0\"><div style=\"width:200px;height:120px\"></div></body></html>"
        );
        let document = blitz_html::HtmlDocument::from_html(&html, config);
        let mut base: blitz_dom::BaseDocument = document.into();
        wait_until(
            "the linked stylesheet frame",
            Duration::from_secs(10),
            || {
                base.resolve(0.0);
                base.handle_messages();
                while let Ok((fetch, handler)) = rx.try_recv() {
                    let mut stream =
                        std::net::TcpStream::connect(("127.0.0.1", port)).expect("css server");
                    let request = format!(
                        "GET {} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
                        fetch.request.url.path()
                    );
                    stream.write_all(request.as_bytes()).expect("css request");
                    let mut response = Vec::new();
                    stream.read_to_end(&mut response).expect("css body");
                    let body = response
                        .windows(4)
                        .position(|window| window == b"\r\n\r\n")
                        .map_or_default(|index| response[index + 4..].to_vec());
                    handler.bytes(
                        fetch.request.url.as_str().to_owned(),
                        blitz_traits::net::Bytes::from(body),
                    );
                }
                base.handle_messages();
                resolve_frame(&mut base, &rx).then_some(())
            },
        );
        let image = paint(&mut base, 200, 120, 1.0, false).expect("blitz render");
        let middle = &image.data[((60 * 200 + 100) * 4) as usize..][..4];
        assert!(
            middle[2] > 200 && middle[3] == 255,
            "linked stylesheet paints blue, got {middle:?}"
        );
    }

    #[test]
    fn reused_painter_paints_the_same_frame_as_a_fresh_one() {
        let html = "<!doctype html><html><body style=\"margin:0\"><div style=\"width:120px;height:80px;background:rgb(10,120,30)\"></div></body></html>";
        let viewport = blitz_traits::shell::Viewport::new(
            120,
            80,
            1.0,
            blitz_traits::shell::ColorScheme::Light,
        );
        let config = blitz_dom::DocumentConfig {
            viewport: Some(viewport),
            ..blitz_dom::DocumentConfig::default()
        };
        let document = blitz_html::HtmlDocument::from_html(html, config);
        let mut base: blitz_dom::BaseDocument = document.into();
        base.resolve(0.0);
        let fresh = paint(&mut base, 120, 80, 1.0, false).expect("fresh render");
        let mut reused = super::ScenePainter::new();
        let first = reused.paint(&mut base, 120, 80, 1.0, false).expect("first");
        let second = reused
            .paint(&mut base, 120, 80, 1.0, false)
            .expect("second");
        assert_eq!(fresh.data, first.data);
        assert_eq!(first.data, second.data);
    }

    const VIEW: Rect = Rect::new(0.0, 0.0, 100.0, 100.0);

    #[derive(Debug, PartialEq, Eq)]
    enum Call {
        PushLayer,
        PushClipLayer,
        PushMaskLayer,
        PopLayer,
        Fill,
        Stroke,
        Glyphs,
        BoxShadow,
    }

    #[derive(Default)]
    struct RecordingScene {
        calls: Vec<Call>,
    }

    impl RenderContext for RecordingScene {}

    impl PaintScene for RecordingScene {
        fn reset(&mut self) {
            self.calls.clear();
        }

        fn push_layer(
            &mut self,
            _fill: Fill,
            _blend: impl Into<BlendMode>,
            _alpha: f32,
            _transform: Affine,
            _clip: &impl Shape,
            _filter: Option<Arc<Filter>>,
            _backdrop_filter: Option<Arc<Filter>>,
        ) {
            self.calls.push(Call::PushLayer);
        }

        fn push_clip_layer(&mut self, _fill: Fill, _transform: Affine, _clip: &impl Shape) {
            self.calls.push(Call::PushClipLayer);
        }

        fn push_mask_layer(
            &mut self,
            _fill: Fill,
            _mode: MaskMode,
            _transform: Affine,
            _clip: &impl Shape,
        ) {
            self.calls.push(Call::PushMaskLayer);
        }

        fn pop_layer(&mut self) {
            self.calls.push(Call::PopLayer);
        }

        fn stroke<'a>(
            &mut self,
            _style: &Stroke,
            _transform: Affine,
            _brush: impl Into<PaintRef<'a>>,
            _brush_transform: Option<Affine>,
            _shape: &impl Shape,
            _anti_aliasing: AntiAliasing,
        ) {
            self.calls.push(Call::Stroke);
        }

        fn fill<'a>(
            &mut self,
            _style: Fill,
            _transform: Affine,
            _brush: impl Into<PaintRef<'a>>,
            _brush_transform: Option<Affine>,
            _shape: &impl Shape,
            _anti_aliasing: AntiAliasing,
        ) {
            self.calls.push(Call::Fill);
        }

        fn draw_glyphs<'a, 's: 'a>(
            &'s mut self,
            _font: &'a FontData,
            _font_size: f32,
            _hint: bool,
            _normalized_coords: &'a [NormalizedCoord],
            _embolden: Vec2,
            _style: impl Into<StyleRef<'a>>,
            _brush: impl Into<PaintRef<'a>>,
            _brush_alpha: f32,
            _transform: Affine,
            _glyph_transform: Option<Affine>,
            _glyphs: impl Iterator<Item = Glyph> + Clone,
            _anti_aliasing: AntiAliasing,
        ) {
            self.calls.push(Call::Glyphs);
        }

        fn draw_box_shadow(
            &mut self,
            _transform: Affine,
            _box_shape: &NonUniformRoundedRect,
            _offset: Vec2,
            _spread: f64,
            _std_dev: f64,
            _color: Color,
            _kind: BoxShadowKind,
        ) {
            self.calls.push(Call::BoxShadow);
        }
    }

    fn culling_scene() -> CullingScene<RecordingScene> {
        CullingScene::new(RecordingScene::default())
    }

    fn push_isolation(scene: &mut CullingScene<RecordingScene>) {
        scene.push_layer(
            Fill::NonZero,
            BlendMode::default(),
            1.0,
            Affine::IDENTITY,
            &VIEW,
            None,
            None,
        );
    }

    fn fill_view<P: PaintScene>(scene: &mut P) {
        scene.fill(
            Fill::NonZero,
            Affine::IDENTITY,
            Color::BLACK,
            None,
            &VIEW,
            AntiAliasing::Enabled,
        );
    }

    #[test]
    fn empty_isolation_mask_emits_nothing() {
        let mut scene = culling_scene();
        push_isolation(&mut scene);
        scene.push_mask_layer(Fill::NonZero, MaskMode::Alpha, Affine::IDENTITY, &VIEW);
        fill_view(&mut scene);
        scene.pop_layer();
        scene.pop_layer();
        assert!(scene.inner.calls.is_empty(), "got {:?}", scene.inner.calls);
        assert!(scene.layers.is_empty());
        assert_eq!(scene.skipped, 0);
    }

    #[test]
    fn drawn_isolation_mask_forwards_every_call() {
        let mut scene = culling_scene();
        push_isolation(&mut scene);
        fill_view(&mut scene);
        scene.push_mask_layer(Fill::NonZero, MaskMode::Alpha, Affine::IDENTITY, &VIEW);
        fill_view(&mut scene);
        scene.pop_layer();
        scene.pop_layer();
        assert_eq!(
            scene.inner.calls,
            [
                Call::PushLayer,
                Call::Fill,
                Call::PushMaskLayer,
                Call::Fill,
                Call::PopLayer,
                Call::PopLayer,
            ]
        );
    }

    #[test]
    fn nested_empty_clip_and_backdrop_layers_emit_nothing() {
        let mut scene = culling_scene();
        scene.push_clip_layer(Fill::NonZero, Affine::IDENTITY, &VIEW);
        scene.push_layer(
            Fill::NonZero,
            BlendMode::default(),
            1.0,
            Affine::IDENTITY,
            &VIEW,
            None,
            Some(Arc::new(Filter::new(Rect::ZERO))),
        );
        scene.pop_layer();
        scene.pop_layer();
        assert!(scene.inner.calls.is_empty(), "got {:?}", scene.inner.calls);

        let mut scene = culling_scene();
        scene.push_clip_layer(Fill::NonZero, Affine::IDENTITY, &VIEW);
        scene.push_layer(
            Fill::NonZero,
            BlendMode::default(),
            1.0,
            Affine::IDENTITY,
            &VIEW,
            None,
            Some(Arc::new(Filter::new(Rect::ZERO))),
        );
        fill_view(&mut scene);
        scene.pop_layer();
        scene.pop_layer();
        assert_eq!(
            scene.inner.calls,
            [
                Call::PushClipLayer,
                Call::PushLayer,
                Call::Fill,
                Call::PopLayer,
                Call::PopLayer,
            ]
        );
    }

    #[test]
    fn filter_layer_is_never_deferred() {
        let mut scene = culling_scene();
        push_isolation(&mut scene);
        scene.push_layer(
            Fill::NonZero,
            BlendMode::default(),
            1.0,
            Affine::IDENTITY,
            &VIEW,
            Some(Arc::new(Filter::new(Rect::ZERO))),
            None,
        );
        scene.pop_layer();
        scene.pop_layer();
        assert_eq!(
            scene.inner.calls,
            [
                Call::PushLayer,
                Call::PushLayer,
                Call::PopLayer,
                Call::PopLayer,
            ]
        );
    }

    fn paint_deferred_layers<P: PaintScene>(scene: &mut P) {
        let rounded = RoundedRect::new(10.0, 10.0, 90.0, 90.0, 7.0);
        scene.push_clip_layer(Fill::NonZero, Affine::IDENTITY, &rounded);
        fill_view(scene);
        scene.pop_layer();
        scene.push_layer(
            Fill::NonZero,
            BlendMode::default(),
            0.5,
            Affine::translate((3.0, 4.0)),
            &rounded,
            None,
            None,
        );
        fill_view(scene);
        scene.pop_layer();
    }

    #[test]
    fn deferred_layers_rasterize_identically() {
        let mut direct = TinySkiaScenePainter::new(100, 100);
        paint_deferred_layers(&mut direct);
        let mut culled = CullingScene::new(TinySkiaScenePainter::new(100, 100));
        paint_deferred_layers(&mut culled);
        assert_eq!(direct.pixmap().data(), culled.pixmap().data());
    }
}
