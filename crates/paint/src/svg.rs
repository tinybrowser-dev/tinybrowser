use std::collections::HashMap;
use std::sync::Arc;

use crate::scene::{AntiAliasing, MaskMode, Paint, PaintScene, Pattern, Scene};
use kurbo::{Affine, BezPath, Cap, Join, Point, Rect, Stroke};
use peniko::color::{self, DynamicColor};
use peniko::{
    BlendMode, Blob, Color, Compose, Extend, Fill, ImageAlphaType, ImageBrush, ImageData,
    ImageFormat, ImageQuality, InterpolationAlphaSpace, Mix,
};

// https://www.w3.org/TR/SVG2/render.html
pub fn render_svg_tree(scene: &mut impl PaintScene, svg: &usvg::Tree, transform: Affine) {
    render_group(scene, svg.root(), transform, &mut PatternCache::default());
}

type PatternCache = HashMap<(usize, u32), Pattern>;

fn render_group<S: PaintScene>(
    scene: &mut S,
    group: &usvg::Group,
    transform: Affine,
    patterns: &mut PatternCache,
) {
    for node in group.children() {
        match node {
            usvg::Node::Group(g) => render_svg_group_node(scene, g, transform, patterns),
            usvg::Node::Path(path) => {
                if !path.is_visible() {
                    continue;
                }
                let local_path = to_bez_path(path);
                match path.paint_order() {
                    usvg::PaintOrder::FillAndStroke => {
                        fill_path(scene, patterns, path, transform, &local_path);
                        stroke_path(scene, patterns, path, transform, &local_path);
                    }
                    usvg::PaintOrder::StrokeAndFill => {
                        stroke_path(scene, patterns, path, transform, &local_path);
                        fill_path(scene, patterns, path, transform, &local_path);
                    }
                }
            }
            usvg::Node::Image(img) => {
                if !img.is_visible() {
                    continue;
                }
                match img.kind() {
                    usvg::ImageKind::JPEG(_)
                    | usvg::ImageKind::PNG(_)
                    | usvg::ImageKind::GIF(_)
                    | usvg::ImageKind::WEBP(_) => {
                        if let Ok(decoded) = decode_raw_raster_image(img.kind()) {
                            let image = into_image(decoded, img.rendering_mode());
                            scene.draw_image(image.as_ref(), transform);
                        } else {
                            draw_error_placeholder(scene, node, transform);
                        }
                    }
                    usvg::ImageKind::SVG(svg) => {
                        render_group(scene, svg.root(), transform, patterns);
                    }
                }
            }
            usvg::Node::Text(text) => {
                let flattened = text.flattened();
                let transform = transform * to_affine(&flattened.transform());
                render_group(scene, flattened, transform, patterns);
            }
        }
    }
}

fn render_svg_group_node<S: PaintScene>(
    scene: &mut S,
    g: &usvg::Group,
    transform: Affine,
    patterns: &mut PatternCache,
) {
    let alpha = g.opacity().get();
    let is_fully_opaque = alpha >= 1.0;
    let blend_mode = to_blend_mode(g.blend_mode());
    let group_transform = transform * to_affine(&g.transform());

    let clip = g.clip_path();
    let clip_shape = clip.and_then(single_clip_shape);

    let needs_layer = clip.is_some()
        || g.should_isolate()
        || blend_mode != BlendMode::default()
        || !is_fully_opaque
        || g.mask().is_some();

    let mut layer_bounds = None;
    let did_push_layer = if let Some((path, fill, path_transform)) = clip_shape {
        scene.push_layer(
            fill,
            blend_mode,
            alpha,
            group_transform * path_transform,
            &to_bez_path(path),
            None,
            None,
        );
        true
    } else if needs_layer {
        let Some(bounding_box) = g.layer_bounding_box() else {
            return;
        };
        let rect = group_transform
            .transform_rect_bbox(to_rect(bounding_box))
            .inflate(2.0, 2.0)
            .expand();
        scene.push_layer(
            Fill::NonZero,
            blend_mode,
            alpha,
            Affine::IDENTITY,
            &rect,
            None,
            None,
        );
        layer_bounds = Some(rect);
        true
    } else {
        false
    };

    if g.filters().is_empty() {
        render_group(scene, g, group_transform, patterns);
    } else {
        render_filtered_group(scene, g, group_transform, patterns);
    }

    for mask in std::iter::successors(g.mask(), |mask| mask.mask()) {
        apply_mask(scene, mask, group_transform, patterns);
    }

    if let (Some(clip), Some(bounds)) = (clip, layer_bounds) {
        apply_clip_mask(scene, clip, group_transform, bounds);
    }

    if did_push_layer {
        scene.pop_layer();
    }
}

fn single_clip_shape(clip: &usvg::ClipPath) -> Option<(&usvg::Path, Fill, Affine)> {
    if clip.clip_path().is_some() {
        return None;
    }
    let (path, transform) = find_clip_shape(clip.root(), to_affine(&clip.transform()))
        .ok()
        .flatten()?;
    if !anti_aliasing(path).is_enabled() {
        return None;
    }
    Some((path, clip_fill_rule(path), transform))
}

struct NotSingleShape;

fn find_clip_shape(
    group: &usvg::Group,
    transform: Affine,
) -> Result<Option<(&usvg::Path, Affine)>, NotSingleShape> {
    let mut shape = None;
    for node in group.children() {
        let found = match node {
            usvg::Node::Path(path) => path.is_visible().then_some((path.as_ref(), transform)),
            usvg::Node::Group(g) if g.clip_path().is_some() => return Err(NotSingleShape),
            usvg::Node::Group(g) => find_clip_shape(g, transform * to_affine(&g.transform()))?,
            usvg::Node::Text(text) => {
                let flattened = text.flattened();
                find_clip_shape(flattened, transform * to_affine(&flattened.transform()))?
            }
            usvg::Node::Image(_) => None,
        };
        if let Some(found) = found
            && shape.replace(found).is_some()
        {
            return Err(NotSingleShape);
        }
    }
    Ok(shape)
}

fn clip_fill_rule(path: &usvg::Path) -> Fill {
    match path.fill().map(usvg::Fill::rule) {
        Some(usvg::FillRule::EvenOdd) => Fill::EvenOdd,
        _ => Fill::NonZero,
    }
}

fn apply_clip_mask<S: PaintScene>(
    scene: &mut S,
    clip: &usvg::ClipPath,
    transform: Affine,
    bounds: Rect,
) {
    scene.push_mask_layer(Fill::NonZero, MaskMode::Alpha, Affine::IDENTITY, &bounds);
    fill_clip_group(
        scene,
        clip.root(),
        transform * to_affine(&clip.transform()),
        bounds,
    );
    scene.pop_layer();

    if let Some(nested) = clip.clip_path() {
        apply_clip_mask(scene, nested, transform, bounds);
    }
}

fn fill_clip_group<S: PaintScene>(
    scene: &mut S,
    group: &usvg::Group,
    transform: Affine,
    bounds: Rect,
) {
    for node in group.children() {
        match node {
            usvg::Node::Path(path) => {
                if !path.is_visible() {
                    continue;
                }
                scene.fill(
                    clip_fill_rule(path),
                    transform,
                    Color::BLACK,
                    None,
                    &to_bez_path(path),
                    anti_aliasing(path),
                );
            }
            usvg::Node::Group(g) => {
                let transform = transform * to_affine(&g.transform());
                if let Some(clip) = g.clip_path() {
                    scene.push_layer(
                        Fill::NonZero,
                        BlendMode::default(),
                        1.0,
                        Affine::IDENTITY,
                        &bounds,
                        None,
                        None,
                    );
                    fill_clip_group(scene, g, transform, bounds);
                    apply_clip_mask(scene, clip, transform, bounds);
                    scene.pop_layer();
                } else {
                    fill_clip_group(scene, g, transform, bounds);
                }
            }
            usvg::Node::Text(text) => {
                let flattened = text.flattened();
                let transform = transform * to_affine(&flattened.transform());
                fill_clip_group(scene, flattened, transform, bounds);
            }
            usvg::Node::Image(_) => {}
        }
    }
}

fn apply_mask<S: PaintScene>(
    scene: &mut S,
    mask: &usvg::Mask,
    transform: Affine,
    patterns: &mut PatternCache,
) {
    let mode = match mask.kind() {
        usvg::MaskType::Alpha => MaskMode::Alpha,
        usvg::MaskType::Luminance => MaskMode::Luminance,
    };
    let rect = to_rect(mask.rect());
    scene.push_mask_layer(Fill::NonZero, mode, transform, &rect);
    render_group(scene, mask.root(), transform, patterns);
    scene.pop_layer();
}

fn fill_path<S: PaintScene>(
    scene: &mut S,
    patterns: &mut PatternCache,
    path: &usvg::Path,
    transform: Affine,
    local_path: &BezPath,
) {
    if let Some(fill) = path.fill() {
        let (paint, brush_transform) = to_brush(fill.paint(), fill.opacity(), patterns);
        scene.fill(
            match fill.rule() {
                usvg::FillRule::NonZero => Fill::NonZero,
                usvg::FillRule::EvenOdd => Fill::EvenOdd,
            },
            transform,
            paint.as_ref(),
            Some(brush_transform),
            local_path,
            anti_aliasing(path),
        );
    }
}

fn stroke_path<S: PaintScene>(
    scene: &mut S,
    patterns: &mut PatternCache,
    path: &usvg::Path,
    transform: Affine,
    local_path: &BezPath,
) {
    if let Some(stroke) = path.stroke() {
        let (paint, brush_transform) = to_brush(stroke.paint(), stroke.opacity(), patterns);
        let conv_stroke = to_stroke(stroke);
        scene.stroke(
            &conv_stroke,
            transform,
            paint.as_ref(),
            Some(brush_transform),
            local_path,
            anti_aliasing(path),
        );
    }
}

fn anti_aliasing(path: &usvg::Path) -> AntiAliasing {
    if path.rendering_mode().use_shape_antialiasing() {
        AntiAliasing::Enabled
    } else {
        AntiAliasing::Disabled
    }
}

fn to_affine(ts: &usvg::Transform) -> Affine {
    let usvg::Transform {
        sx,
        kx,
        ky,
        sy,
        tx,
        ty,
    } = *ts;
    Affine::new([sx, ky, kx, sy, tx, ty].map(f64::from))
}

fn to_rect(rect: usvg::NonZeroRect) -> Rect {
    Rect::new(
        f64::from(rect.left()),
        f64::from(rect.top()),
        f64::from(rect.right()),
        f64::from(rect.bottom()),
    )
}

fn to_stroke(stroke: &usvg::Stroke) -> Stroke {
    let mut conv_stroke = Stroke::new(f64::from(stroke.width().get()))
        .with_caps(match stroke.linecap() {
            usvg::LineCap::Butt => Cap::Butt,
            usvg::LineCap::Round => Cap::Round,
            usvg::LineCap::Square => Cap::Square,
        })
        .with_join(match stroke.linejoin() {
            usvg::LineJoin::Miter | usvg::LineJoin::MiterClip => Join::Miter,
            usvg::LineJoin::Round => Join::Round,
            usvg::LineJoin::Bevel => Join::Bevel,
        })
        .with_miter_limit(f64::from(stroke.miterlimit().get()));
    if let Some(dash_array) = stroke.dasharray() {
        conv_stroke = conv_stroke.with_dashes(
            f64::from(stroke.dashoffset()),
            dash_array.iter().map(|&x| f64::from(x)),
        );
    }
    conv_stroke
}

fn to_blend_mode(blend_mode: usvg::BlendMode) -> BlendMode {
    let mix = match blend_mode {
        usvg::BlendMode::PlusLighter => return BlendMode::new(Mix::Normal, Compose::PlusLighter),
        usvg::BlendMode::Normal => Mix::Normal,
        usvg::BlendMode::Multiply => Mix::Multiply,
        usvg::BlendMode::Screen => Mix::Screen,
        usvg::BlendMode::Overlay => Mix::Overlay,
        usvg::BlendMode::Darken => Mix::Darken,
        usvg::BlendMode::Lighten => Mix::Lighten,
        usvg::BlendMode::ColorDodge => Mix::ColorDodge,
        usvg::BlendMode::ColorBurn => Mix::ColorBurn,
        usvg::BlendMode::HardLight => Mix::HardLight,
        usvg::BlendMode::SoftLight => Mix::SoftLight,
        usvg::BlendMode::Difference => Mix::Difference,
        usvg::BlendMode::Exclusion => Mix::Exclusion,
        usvg::BlendMode::Hue => Mix::Hue,
        usvg::BlendMode::Saturation => Mix::Saturation,
        usvg::BlendMode::Color => Mix::Color,
        usvg::BlendMode::Luminosity => Mix::Luminosity,
    };
    BlendMode::new(mix, Compose::SrcOver)
}

fn to_bez_path(path: &usvg::Path) -> BezPath {
    let mut local_path = BezPath::new();
    let mut just_closed = false;
    let mut most_recent_initial = (0.0, 0.0);
    for elt in path.data().segments() {
        match elt {
            usvg::tiny_skia_path::PathSegment::MoveTo(p) => {
                if std::mem::take(&mut just_closed) {
                    local_path.move_to(most_recent_initial);
                }
                most_recent_initial = (f64::from(p.x), f64::from(p.y));
                local_path.move_to(most_recent_initial);
            }
            usvg::tiny_skia_path::PathSegment::LineTo(p) => {
                if std::mem::take(&mut just_closed) {
                    local_path.move_to(most_recent_initial);
                }
                local_path.line_to(Point::new(f64::from(p.x), f64::from(p.y)));
            }
            usvg::tiny_skia_path::PathSegment::QuadTo(p1, p2) => {
                if std::mem::take(&mut just_closed) {
                    local_path.move_to(most_recent_initial);
                }
                local_path.quad_to(
                    Point::new(f64::from(p1.x), f64::from(p1.y)),
                    Point::new(f64::from(p2.x), f64::from(p2.y)),
                );
            }
            usvg::tiny_skia_path::PathSegment::CubicTo(p1, p2, p3) => {
                if std::mem::take(&mut just_closed) {
                    local_path.move_to(most_recent_initial);
                }
                local_path.curve_to(
                    Point::new(f64::from(p1.x), f64::from(p1.y)),
                    Point::new(f64::from(p2.x), f64::from(p2.y)),
                    Point::new(f64::from(p3.x), f64::from(p3.y)),
                );
            }
            usvg::tiny_skia_path::PathSegment::Close => {
                just_closed = true;
                local_path.close_path();
            }
        }
    }
    local_path
}

fn into_image(
    image: image::ImageBuffer<image::Rgba<u8>, Vec<u8>>,
    rendering_mode: usvg::ImageRendering,
) -> ImageBrush {
    let quality = match rendering_mode {
        usvg::ImageRendering::HighQuality => ImageQuality::High,
        usvg::ImageRendering::OptimizeQuality | usvg::ImageRendering::Smooth => {
            ImageQuality::Medium
        }
        usvg::ImageRendering::OptimizeSpeed
        | usvg::ImageRendering::CrispEdges
        | usvg::ImageRendering::Pixelated => ImageQuality::Low,
    };
    let (width, height) = (image.width(), image.height());
    let data = image.into_vec();
    ImageBrush::new(ImageData {
        data: Blob::new(Arc::new(data)),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::Alpha,
        width,
        height,
    })
    .with_quality(quality)
}

fn to_brush(
    paint: &usvg::Paint,
    opacity: usvg::Opacity,
    patterns: &mut PatternCache,
) -> (Paint, Affine) {
    match paint {
        usvg::Paint::Color(color) => (
            Paint::Solid(Color::from_rgba8(
                color.red,
                color.green,
                color.blue,
                opacity.to_u8(),
            )),
            Affine::IDENTITY,
        ),
        usvg::Paint::LinearGradient(gr) => {
            let stops: Vec<peniko::ColorStop> = gr
                .stops()
                .iter()
                .map(|stop| peniko::ColorStop {
                    offset: stop.offset().get(),
                    color: DynamicColor::from_alpha_color(Color::from_rgba8(
                        stop.color().red,
                        stop.color().green,
                        stop.color().blue,
                        (stop.opacity() * opacity).to_u8(),
                    )),
                })
                .collect();
            let start = Point::new(f64::from(gr.x1()), f64::from(gr.y1()));
            let end = Point::new(f64::from(gr.x2()), f64::from(gr.y2()));
            let transform = to_affine(&gr.transform());
            let gradient = peniko::Gradient::new_linear(start, end)
                .with_stops(stops.as_slice())
                .with_extend(to_extend(gr.spread_method()))
                .with_interpolation_alpha_space(InterpolationAlphaSpace::Unpremultiplied);
            (Paint::Gradient(gradient), transform)
        }
        usvg::Paint::RadialGradient(gr) => {
            let stops: Vec<peniko::ColorStop> = gr
                .stops()
                .iter()
                .map(|stop| peniko::ColorStop {
                    offset: stop.offset().get(),
                    color: DynamicColor::from_alpha_color(Color::from_rgba8(
                        stop.color().red,
                        stop.color().green,
                        stop.color().blue,
                        (stop.opacity() * opacity).to_u8(),
                    )),
                })
                .collect();
            let start_center = Point::new(f64::from(gr.fx()), f64::from(gr.fy()));
            let end_center = Point::new(f64::from(gr.cx()), f64::from(gr.cy()));
            let transform = to_affine(&gr.transform());
            let gradient = peniko::Gradient::new_two_point_radial(
                start_center,
                gr.fr().get(),
                end_center,
                gr.r().get(),
            )
            .with_stops(stops.as_slice())
            .with_extend(to_extend(gr.spread_method()))
            .with_interpolation_alpha_space(InterpolationAlphaSpace::Unpremultiplied);
            (Paint::Gradient(gradient), transform)
        }
        usvg::Paint::Pattern(pattern) => {
            let rect = pattern.rect();
            let transform = to_affine(&pattern.transform())
                * Affine::translate((f64::from(rect.x()), f64::from(rect.y())));
            let alpha = opacity.get();
            let key = (Arc::as_ptr(pattern) as usize, alpha.to_bits());
            let pattern = if let Some(converted) = patterns.get(&key) {
                converted.clone()
            } else {
                let tile = Rect::new(0.0, 0.0, f64::from(rect.width()), f64::from(rect.height()));
                let converted = to_pattern(pattern, tile, alpha, patterns);
                patterns.insert(key, converted.clone());
                converted
            };
            (Paint::Pattern(pattern), transform)
        }
    }
}

fn to_pattern(
    pattern: &usvg::Pattern,
    tile: Rect,
    alpha: f32,
    patterns: &mut PatternCache,
) -> Pattern {
    let mut scene = Scene::new();
    if alpha < 1.0 {
        scene.push_layer(
            Fill::NonZero,
            BlendMode::default(),
            alpha,
            Affine::IDENTITY,
            &tile,
            None,
            None,
        );
    }
    render_group(&mut scene, pattern.root(), Affine::IDENTITY, patterns);
    if alpha < 1.0 {
        scene.pop_layer();
    }
    Pattern::new(scene, tile)
}

fn to_extend(spread_method: usvg::SpreadMethod) -> Extend {
    match spread_method {
        usvg::SpreadMethod::Pad => Extend::Pad,
        usvg::SpreadMethod::Reflect => Extend::Reflect,
        usvg::SpreadMethod::Repeat => Extend::Repeat,
    }
}

fn draw_error_placeholder<S: PaintScene>(scene: &mut S, node: &usvg::Node, transform: Affine) {
    let Some(bb) = node.bounding_box() else {
        return;
    };
    let rect = Rect::new(
        f64::from(bb.left()),
        f64::from(bb.top()),
        f64::from(bb.right()),
        f64::from(bb.bottom()),
    );
    scene.fill(
        Fill::NonZero,
        transform,
        color::palette::css::RED.multiply_alpha(0.5),
        None,
        &rect,
        AntiAliasing::Enabled,
    );
}

fn decode_raw_raster_image(img: &usvg::ImageKind) -> Result<image::RgbaImage, image::ImageError> {
    let (data, format) = match img {
        usvg::ImageKind::JPEG(data) => (data, image::ImageFormat::Jpeg),
        usvg::ImageKind::PNG(data) => (data, image::ImageFormat::Png),
        usvg::ImageKind::GIF(data) => (data, image::ImageFormat::Gif),
        usvg::ImageKind::WEBP(data) => (data, image::ImageFormat::WebP),
        usvg::ImageKind::SVG(_) => unreachable!(),
    };
    let dyn_image = image::load_from_memory_with_format(data, format)?;
    Ok(dynamic_image_to_rgba8(dyn_image))
}

fn dynamic_image_to_rgba8(dyn_image: image::DynamicImage) -> image::RgbaImage {
    match dyn_image {
        image::DynamicImage::ImageRgba8(img) => img,
        image::DynamicImage::ImageRgb8(img) => {
            let (width, height) = img.dimensions();
            let src = img.into_raw();
            let mut dst = vec![0u8; (width as usize) * (height as usize) * 4];
            for (pixel, rgb) in dst
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(src.as_chunks::<3>().0)
            {
                *pixel = [rgb[0], rgb[1], rgb[2], 255];
            }
            image::RgbaImage::from_raw(width, height, dst).expect("rgb8 to rgba8 length")
        }
        image::DynamicImage::ImageLuma8(img) => {
            let (width, height) = img.dimensions();
            let src = img.into_raw();
            let mut dst = vec![0u8; (width as usize) * (height as usize) * 4];
            for (pixel, &y) in dst.as_chunks_mut::<4>().0.iter_mut().zip(&src) {
                *pixel = [y, y, y, 255];
            }
            image::RgbaImage::from_raw(width, height, dst).expect("luma8 to rgba8 length")
        }
        image::DynamicImage::ImageLumaA8(img) => {
            let (width, height) = img.dimensions();
            let src = img.into_raw();
            let mut dst = vec![0u8; (width as usize) * (height as usize) * 4];
            for (pixel, la) in dst
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(src.as_chunks::<2>().0)
            {
                *pixel = [la[0], la[0], la[0], la[1]];
            }
            image::RgbaImage::from_raw(width, height, dst).expect("luma_a8 to rgba8 length")
        }
        other => other.into_rgba8(),
    }
}

// https://drafts.fxtf.org/filter-effects-1/#FilterElement
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "bounded SVG filter pixel dimensions"
)]
fn render_filtered_group<S: PaintScene>(
    scene: &mut S,
    g: &usvg::Group,
    group_transform: Affine,
    patterns: &mut PatternCache,
) {
    const MAX_FILTER_SIDE: u32 = 4096;
    let Some(region) = g.filters_bounding_box() else {
        return;
    };
    let user_region = to_rect(region);
    let [m0, m1, m2, m3, tx, ty] = group_transform.as_coeffs();
    let sx = m0.hypot(m1);
    let sy = m2.hypot(m3);
    if !sx.is_finite() || !sy.is_finite() || sx <= 0.0 || sy <= 0.0 {
        return;
    }
    let scale_x = if m0 < 0.0 { -sx } else { sx };
    let scale_y = if m3 < 0.0 { -sy } else { sy };
    let scale_only = Affine::new([scale_x, 0.0, 0.0, scale_y, tx, ty]);
    let residual = group_transform * scale_only.inverse();
    let dev_rect = scale_only.transform_rect_bbox(user_region).expand();
    let width = (dev_rect.width() as u32).min(MAX_FILTER_SIDE);
    let height = (dev_rect.height() as u32).min(MAX_FILTER_SIDE);
    if width == 0 || height == 0 {
        return;
    }

    let local_offset = Affine::translate((-dev_rect.x0, -dev_rect.y0)) * scale_only;
    let mut content = Scene::new();
    render_group(&mut content, g, Affine::IDENTITY, patterns);
    let Some(mut pixels) =
        crate::raster::render_scene_premul(&content, width, height, local_offset)
    else {
        return;
    };

    let [fsx, _, _, fsy, ftx, fty] = local_offset.as_coeffs();
    let filtra_transform = filtra::Transform::new(fsx as f32, fsy as f32, ftx as f32, fty as f32);
    let mut pool = filtra::cpu::BufferPool::new(0);
    for filter in g.filters() {
        filtra::apply(
            filter,
            filtra::cpu::PixmapMut::from_data(&mut pixels, width, height),
            &mut pool,
            filtra_transform,
            |img_group, subregion, rect, data| {
                let mut img_scene = Scene::new();
                render_group(
                    &mut img_scene,
                    img_group,
                    Affine::translate((f64::from(subregion.x), f64::from(subregion.y))),
                    patterns,
                );
                let img_offset =
                    Affine::translate((-f64::from(rect.x0), -f64::from(rect.y0))) * local_offset;
                if let Some(rendered) = crate::raster::render_scene_premul(
                    &img_scene,
                    rect.width(),
                    rect.height(),
                    img_offset,
                ) && rendered.len() == data.len()
                {
                    data.copy_from_slice(&rendered);
                }
            },
        );
    }

    let brush = ImageBrush::new(ImageData {
        data: Blob::new(Arc::new(pixels)),
        format: ImageFormat::Rgba8,
        alpha_type: ImageAlphaType::AlphaPremultiplied,
        width,
        height,
    })
    .with_quality(ImageQuality::Medium);
    let draw_transform = residual * Affine::translate((dev_rect.x0, dev_rect.y0));
    scene.draw_image(brush.as_ref(), draw_transform);
}
