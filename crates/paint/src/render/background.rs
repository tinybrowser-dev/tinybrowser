use super::{ALMOST_OPAQUE, ElementCx, to_image_quality, to_peniko_image};
use crate::color::{Color, ToColorColor};
use crate::gradient::to_peniko_gradient;
use crate::kurbo_css::Edge;
use crate::layers::LayerEffects;
use crate::scene::{AntiAliasing, NonUniformRoundedRect, PaintScene};
use kurbo::{self, Affine, Point, Rect, Shape, Size, Vec2};
use layout::CopyStyleGetters;
use layout::NodeId;
use layout::node::{ImageData, ImageResourceData, RasterImageData};
use peniko::{self, BlendMode, Compose, Fill, Mix};
use servo_style::{
    computed_values::border_collapse::T as BorderCollapse,
    properties::{
        generated::longhands::{
            background_attachment::single_value::computed_value::T as StyloBackgroundAttachment,
            background_clip::single_value::computed_value::T as StyloBackgroundClip,
            background_origin::single_value::computed_value::T as StyloBackgroundOrigin,
        },
        style_structs::{Background, SVG},
    },
    values::{
        computed::{
            BackgroundRepeat, BorderStyle, Color as StyloColor, Gradient as StyloGradient,
            Image as ComputedImage, LengthPercentage, background::BackgroundSize,
        },
        generics::image::GenericImage,
        specified::background::BackgroundRepeatKeyword,
    },
};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[expect(clippy::enum_variant_names, reason = "variants match CSS box keywords")]
pub(super) enum BoxModelBox {
    BorderBox,
    PaddingBox,
    ContentBox,
}

impl From<StyloBackgroundClip> for BoxModelBox {
    #[expect(
        clippy::match_same_arms,
        reason = "explicit CSS variant arms kept parallel for readability"
    )]
    fn from(value: StyloBackgroundClip) -> Self {
        match value {
            StyloBackgroundClip::BorderBox => Self::BorderBox,
            StyloBackgroundClip::PaddingBox => Self::PaddingBox,
            StyloBackgroundClip::ContentBox => Self::ContentBox,

            StyloBackgroundClip::BorderArea => Self::BorderBox,
            StyloBackgroundClip::BorderAreaText => Self::BorderBox,
            StyloBackgroundClip::Text => Self::BorderBox,
        }
    }
}

impl From<StyloBackgroundOrigin> for BoxModelBox {
    fn from(value: StyloBackgroundOrigin) -> Self {
        match value {
            StyloBackgroundOrigin::BorderBox => Self::BorderBox,
            StyloBackgroundOrigin::PaddingBox => Self::PaddingBox,
            StyloBackgroundOrigin::ContentBox => Self::ContentBox,
        }
    }
}

// https://drafts.csswg.org/css-backgrounds-4/#background-clip
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct ClipMask {
    text: bool,
    border_area: bool,
}

impl ClipMask {
    const NONE: Self = Self {
        text: false,
        border_area: false,
    };

    fn of(clip: StyloBackgroundClip) -> Self {
        Self {
            text: matches!(
                clip,
                StyloBackgroundClip::Text | StyloBackgroundClip::BorderAreaText
            ),
            border_area: matches!(
                clip,
                StyloBackgroundClip::BorderArea | StyloBackgroundClip::BorderAreaText
            ),
        }
    }
}

pub(super) struct ImageLayerStyles<'a> {
    pub stylo_image: &'a ComputedImage,
    pub image_data: Option<&'a ImageResourceData>,
    pub position_x: &'a LengthPercentage,
    pub position_y: &'a LengthPercentage,
    pub repeat: &'a BackgroundRepeat,
    pub size: &'a BackgroundSize,
    pub clip: BoxModelBox,
    pub clip_mask: ClipMask,
    pub origin: BoxModelBox,
    pub attachment: StyloBackgroundAttachment,
}

impl<'a> ImageLayerStyles<'a> {
    pub(super) fn from_background(
        bg_styles: &'a Background,
        image_data: &'a [Option<ImageResourceData>],
        idx: usize,
    ) -> Self {
        Self {
            stylo_image: &bg_styles.background_image.0[idx],
            image_data: image_data.get(idx).and_then(Option::as_ref),
            position_x: get_cyclic(&bg_styles.background_position_x.0, idx),
            position_y: get_cyclic(&bg_styles.background_position_y.0, idx),
            repeat: get_cyclic(&bg_styles.background_repeat.0, idx),
            size: get_cyclic(&bg_styles.background_size.0, idx),
            clip: (*get_cyclic(&bg_styles.background_clip.0, idx)).into(),
            clip_mask: ClipMask::of(*get_cyclic(&bg_styles.background_clip.0, idx)),
            origin: (*get_cyclic(&bg_styles.background_origin.0, idx)).into(),
            attachment: *get_cyclic(&bg_styles.background_attachment.0, idx),
        }
    }

    pub(super) fn from_svg(
        svg_styles: &'a SVG,
        image_data: &'a [Option<ImageResourceData>],
        idx: usize,
    ) -> Self {
        Self {
            stylo_image: &svg_styles.mask_image.0[idx],
            image_data: image_data.get(idx).and_then(Option::as_ref),
            position_x: get_cyclic(&svg_styles.mask_position_x.0, idx),
            position_y: get_cyclic(&svg_styles.mask_position_y.0, idx),
            repeat: get_cyclic(&svg_styles.mask_repeat.0, idx),
            size: get_cyclic(&svg_styles.mask_size.0, idx),
            clip: (*get_cyclic(&svg_styles.mask_clip.0, idx)).into(),
            clip_mask: ClipMask::NONE,
            origin: (*get_cyclic(&svg_styles.mask_origin.0, idx)).into(),
            attachment: StyloBackgroundAttachment::Scroll,
        }
    }
}

impl ElementCx<'_, '_> {
    pub(super) fn draw_background(&self, scene: &mut impl PaintScene) {
        let bg_styles = &self.style.get_background();
        let image_data = self.context.dom.layout().background_images(self.node.id);
        let layer_count = bg_styles.background_image.0.len();

        let last_clip = *get_cyclic(&bg_styles.background_clip.0, layer_count - 1);
        let background_clip: BoxModelBox = last_clip.into();
        let canvas = self.canvas_background_paint_area.is_some();
        // https://drafts.csswg.org/css-backgrounds-3/#background-painting-area — shrink solid background-clip: border-box to padding-box under a four-sided opaque solid border so subpixel transforms do not bleed background color outside the border, matching Blink/Gecko bleed avoidance.
        let solid_clip = if !canvas
            && background_clip == BoxModelBox::BorderBox
            && self.has_opaque_solid_border()
        {
            BoxModelBox::PaddingBox
        } else {
            background_clip
        };
        let background_clip_path = self.box_path(solid_clip);

        let mask_of = |mask: ClipMask| if canvas { ClipMask::NONE } else { mask };
        let mut mask = mask_of(ClipMask::of(last_clip));
        self.begin_clip_mask_group(scene, mask);
        if canvas || self.context.canvas_background_node_id != Some(self.node.id) {
            self.draw_solid_bg(scene, &background_clip_path);
        }

        for idx in (0..layer_count).rev() {
            let layer = ImageLayerStyles::from_background(bg_styles, image_data, idx);
            let layer_mask = mask_of(layer.clip_mask);
            if layer_mask != mask {
                self.end_clip_mask_group(scene, mask);
                self.begin_clip_mask_group(scene, layer_mask);
                mask = layer_mask;
            }
            if layer_paints_nothing(&layer) {
                continue;
            }
            let background_clip_path = self.box_path(layer.clip);

            self.context.layer_manager.maybe_with_layer(
                scene,
                true,
                LayerEffects::clip_only(),
                self.transform,
                &background_clip_path,
                |scene| {
                    self.draw_image_layer(scene, &layer);
                },
            );
        }
        self.end_clip_mask_group(scene, mask);
    }

    fn begin_clip_mask_group(&self, scene: &mut impl PaintScene, mask: ClipMask) {
        if mask == ClipMask::NONE {
            return;
        }
        scene.push_layer(
            Fill::NonZero,
            Mix::Normal,
            ALMOST_OPAQUE,
            self.transform,
            &self.frame.border_box_shape(),
            None,
            None,
        );
    }

    fn end_clip_mask_group(&self, scene: &mut impl PaintScene, mask: ClipMask) {
        if mask == ClipMask::NONE {
            return;
        }
        scene.push_layer(
            Fill::NonZero,
            BlendMode::new(Mix::Normal, Compose::DestIn),
            1.0,
            self.transform,
            &self.frame.border_box_shape(),
            None,
            None,
        );
        if mask.border_area {
            self.draw_border_area(scene);
        }
        if mask.text {
            match self.inline_text {
                Some(mask) => self
                    .context
                    .draw_inline_text_mask(scene, self.node.id, mask),
                None => self
                    .context
                    .draw_text_mask(scene, self.node.id, self.transform, true),
            }
        }
        scene.pop_layer();
        scene.pop_layer();
    }

    fn has_opaque_solid_border(&self) -> bool {
        if self.frame.has_border_radius() {
            return false;
        }
        let border = self.style.get_border();
        if !matches!(border.border_image_source, GenericImage::None) {
            return false;
        }
        let current_color = self.style.clone_color();
        let bg_color = self
            .style
            .get_background()
            .background_color
            .resolve_to_absolute(&current_color)
            .as_srgb_color();
        let opaque_solid = |edge: Edge, style: BorderStyle, color: &StyloColor| {
            if self.frame.edge_width(edge) <= 0.0 || style != BorderStyle::Solid {
                return None;
            }
            let resolved = color.resolve_to_absolute(&current_color);
            (resolved.alpha >= 1.0).then(|| resolved.as_srgb_color())
        };
        let (Some(top), Some(right), Some(bottom), Some(left)) = (
            opaque_solid(Edge::Top, border.border_top_style, &border.border_top_color),
            opaque_solid(
                Edge::Right,
                border.border_right_style,
                &border.border_right_color,
            ),
            opaque_solid(
                Edge::Bottom,
                border.border_bottom_style,
                &border.border_bottom_color,
            ),
            opaque_solid(
                Edge::Left,
                border.border_left_style,
                &border.border_left_color,
            ),
        ) else {
            return false;
        };
        !(top == bg_color && right == bg_color && bottom == bg_color && left == bg_color)
    }

    pub(super) fn box_path(&self, css_box: BoxModelBox) -> NonUniformRoundedRect {
        // https://drafts.csswg.org/css-backgrounds-3/#background-painting-area
        if let Some(area) = self.canvas_background_paint_area {
            return NonUniformRoundedRect::new(
                area,
                crate::scene::NonUniformRoundedRectRadii::default(),
            );
        }
        match css_box {
            BoxModelBox::BorderBox => self.frame.border_box_shape(),
            BoxModelBox::PaddingBox => self.frame.padding_box_shape(),
            BoxModelBox::ContentBox => self.frame.content_box_shape(),
        }
    }

    fn box_rect(&self, css_box: BoxModelBox) -> Rect {
        match css_box {
            BoxModelBox::BorderBox => self.frame.border_box,
            BoxModelBox::PaddingBox => self.frame.padding_box(),
            BoxModelBox::ContentBox => self.frame.content_box(),
        }
    }

    #[expect(
        clippy::match_same_arms,
        reason = "explicit CSS variant arms kept parallel for readability"
    )]
    pub(super) fn draw_image_layer(&self, scene: &mut impl PaintScene, layer: &ImageLayerStyles) {
        match layer.stylo_image {
            GenericImage::None => {}
            GenericImage::Gradient(gradient) => self.draw_gradient_layer(scene, gradient, layer),
            GenericImage::Url(_) => {
                self.draw_raster_image_layer(scene, layer);
                self.draw_svg_image_layer(scene, layer);
            }
            GenericImage::LightDark(_)
            | GenericImage::PaintWorklet(_)
            | GenericImage::CrossFade(_)
            | GenericImage::ImageSet(_) => {}
            GenericImage::Image(color) => self.draw_color_image_layer(scene, color, layer),
        }
    }

    pub(super) fn draw_table_row_backgrounds(&self, scene: &mut impl PaintScene) {
        let doc = self.context.dom;
        for (cell_id, rect, colors) in self.table_track_backgrounds(self.node.id) {
            if !doc.layout().sticky().is_carried_by_table_row(cell_id) {
                self.fill_table_tracks(scene, self.transform, rect, &colors);
            }
        }
    }

    // https://drafts.csswg.org/css-tables-3/#drawing-cell-backgrounds
    pub(super) fn draw_carried_table_row_backgrounds(&self, scene: &mut impl PaintScene) {
        let layout = self.context.dom.layout();
        if !layout.sticky().is_carried_by_table_row(self.node.id) {
            return;
        }
        let Some(table_id) = layout.containing_block(self.node.id) else {
            return;
        };
        let location = layout.final_layout(self.node.id).location;
        let table_origin = self
            .transform
            .pre_translate(-Vec2::new(f64::from(location.x), f64::from(location.y)) * self.scale);
        for (cell_id, rect, colors) in self.table_track_backgrounds(table_id) {
            if cell_id == self.node.id {
                self.fill_table_tracks(scene, table_origin, rect, &colors);
            }
        }
    }

    fn fill_table_tracks(
        &self,
        scene: &mut impl PaintScene,
        transform: Affine,
        rect: Rect,
        colors: &[Color],
    ) {
        let shape = rect.scale_from_origin(self.scale);
        for color in colors {
            scene.fill(
                Fill::NonZero,
                transform,
                *color,
                None,
                &shape,
                AntiAliasing::Enabled,
            );
        }
    }

    fn table_track_backgrounds(&self, table_id: NodeId) -> Vec<(NodeId, Rect, Vec<Color>)> {
        let Some(table) = self.context.dom.layout().table_root(table_id) else {
            return Vec::new();
        };
        let background_color = |node_id: NodeId| -> Option<Color> {
            let style = self.context.dom.primary_styles(node_id)?;
            let current_color = style.clone_color();
            let color = style
                .get_background()
                .background_color
                .resolve_to_absolute(&current_color)
                .as_srgb_color();
            (color != Color::TRANSPARENT).then_some(color)
        };

        let column_colors: Vec<[Option<Color>; 2]> = table
            .columns
            .iter()
            .map(|col| {
                [
                    col.group.and_then(background_color),
                    background_color(col.node_id),
                ]
            })
            .collect();
        let row_colors: Vec<[Option<Color>; 2]> = table
            .rows
            .iter()
            .map(|row| {
                [
                    row.group.and_then(background_color),
                    row.node_id.and_then(background_color),
                ]
            })
            .collect();
        let has_color =
            |colors: &[[Option<Color>; 2]]| colors.iter().flatten().any(Option::is_some);
        if !has_color(&column_colors) && !has_color(&row_colors) {
            return Vec::new();
        }

        let cell_rect = |cell_id: NodeId| -> Option<Rect> {
            let _ = self.context.dom.get_node(cell_id)?;
            let layout = self.context.dom.layout().final_layout(cell_id);
            Some(Rect::new(
                f64::from(layout.location.x),
                f64::from(layout.location.y),
                f64::from(layout.location.x + layout.size.width),
                f64::from(layout.location.y + layout.size.height),
            ))
        };

        let collapsed = table.border_collapse == BorderCollapse::Collapse;
        let (gutter, bounds) = if collapsed {
            let gap = table.style.gap.map(|gap| f64::from(gap.into_raw().value()));
            let bounds = table
                .cells
                .iter()
                .filter_map(|cell| cell_rect(cell.node_id))
                .reduce(|a, b| a.union(b));
            (Size::new(gap.width, gap.height), bounds)
        } else {
            (Size::ZERO, None)
        };
        let before = Size::new((gutter.width / 2.0).ceil(), (gutter.height / 2.0).ceil());
        let after = gutter - before;

        table
            .cells
            .iter()
            .filter_map(|cell| {
                let no_colors = [None, None];
                let column = column_colors
                    .get(cell.column as usize)
                    .unwrap_or(&no_colors);
                let row = row_colors.get(cell.row as usize).unwrap_or(&no_colors);
                let colors: Vec<Color> = column.iter().chain(row).flatten().copied().collect();
                if colors.is_empty() {
                    return None;
                }
                let mut rect = cell_rect(cell.node_id)?;
                if let Some(bounds) = bounds {
                    rect = Rect::new(
                        rect.x0 - before.width,
                        rect.y0 - before.height,
                        rect.x1 + after.width,
                        rect.y1 + after.height,
                    )
                    .intersect(bounds);
                }
                Some((cell.node_id, rect, colors))
            })
            .collect()
    }

    fn draw_solid_bg(&self, scene: &mut impl PaintScene, shape: &impl Shape) {
        let current_color = self.style.clone_color();
        let background_color = &self.style.get_background().background_color;
        let bg_color = background_color
            .resolve_to_absolute(&current_color)
            .as_srgb_color();

        if bg_color != Color::TRANSPARENT {
            scene.fill(
                Fill::NonZero,
                self.transform,
                bg_color,
                None,
                shape,
                AntiAliasing::Enabled,
            );
        }
    }

    fn layer_is_fixed(&self, layer: &ImageLayerStyles) -> bool {
        layer.attachment == StyloBackgroundAttachment::Fixed && !self.is_transformed()
    }

    #[expect(
        clippy::float_cmp,
        reason = "exact CSS default/identity float comparison"
    )]
    fn fixed_positioning_area(&self) -> (Rect, Affine) {
        let viewport_rect = Rect::new(
            0.0,
            0.0,
            f64::from(self.context.width) / self.context.visual_zoom,
            f64::from(self.context.height) / self.context.visual_zoom,
        );
        let transform = if self.context.visual_zoom == 1.0 {
            Affine::translate((self.context.initial_x, self.context.initial_y))
        } else {
            Affine::translate((self.context.initial_x, self.context.initial_y))
                * Affine::scale(self.context.visual_zoom)
        };
        (viewport_rect, transform)
    }

    fn is_transformed(&self) -> bool {
        let mut current = Some(self.node.id);
        while let Some(node) = current.and_then(|id| self.context.dom.get_node(id)) {
            if self.context.dom.layout().transform(node.id).is_some() {
                return true;
            }
            current = node.parent;
        }
        false
    }

    fn layer_areas(&self, layer: &ImageLayerStyles) -> (Rect, Affine, Rect) {
        if self.layer_is_fixed(layer) {
            let (viewport_rect, transform) = self.fixed_positioning_area();
            return (viewport_rect, transform, viewport_rect);
        }
        let clip_rect = self
            .canvas_background_paint_area
            .unwrap_or_else(|| self.box_rect(layer.clip));
        (self.box_rect(layer.origin), self.transform, clip_rect)
    }

    fn tile_geometry(
        &self,
        layer: &ImageLayerStyles,
        origin_rect: Rect,
        size_mode: BackgroundSizeComputeMode,
    ) -> (Point, Size) {
        let (bg_pos, bg_size) = compute_layer_position_and_size(
            layer,
            origin_rect.width() / self.scale,
            origin_rect.height() / self.scale,
            size_mode,
        );
        (
            (bg_pos.to_vec2() * self.scale).to_point(),
            bg_size * self.scale,
        )
    }

    // https://drafts.csswg.org/css-backgrounds-3/#background-repeat
    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    fn draw_svg_image_layer(&self, scene: &mut impl PaintScene, layer: &ImageLayerStyles) {
        let Some(bg_image) = layer.image_data else {
            return;
        };
        let ImageData::Svg(svg) = &bg_image.image else {
            return;
        };

        if svg.intrinsic_dimensions.degenerate_view_box {
            return;
        }

        // https://drafts.csswg.org/css-images/#default-sizing
        let intrinsic_width = svg.intrinsic_width().filter(|w| w.is_finite() && *w > 0.0);
        let intrinsic_height = svg.intrinsic_height().filter(|h| h.is_finite() && *h > 0.0);
        let aspect_ratio = match (intrinsic_width, intrinsic_height) {
            (Some(w), Some(h)) => Some(w / h),
            _ => svg.viewbox_aspect_ratio(),
        }
        .filter(|r| r.is_finite() && *r > 0.0);

        let (origin_rect, base_transform, clip_rect) = self.layer_areas(layer);
        let (bg_pos, bg_size) = self.tile_geometry(
            layer,
            origin_rect,
            BackgroundSizeComputeMode::Intrinsic {
                width: intrinsic_width,
                height: intrinsic_height,
                ratio: aspect_ratio,
            },
        );

        if !(bg_size.width > 0.0 && bg_size.height > 0.0) {
            return;
        }

        let BackgroundRepeat(repeat_x, repeat_y) = layer.repeat;
        let x = explicit_axis_tiling(
            *repeat_x,
            origin_rect.x0,
            origin_rect.width(),
            clip_rect.x0,
            clip_rect.width(),
            bg_pos.x,
            bg_size.width,
        );
        let y = explicit_axis_tiling(
            *repeat_y,
            origin_rect.y0,
            origin_rect.height(),
            clip_rect.y0,
            clip_rect.height(),
            bg_pos.y,
            bg_size.height,
        );

        if u64::from(x.count) * u64::from(y.count) > 1
            && let Some(tile) = self.rasterize_svg_tile(svg, bg_size)
        {
            let quality = to_image_quality(self.style.clone_image_rendering());
            self.fill_raster_tiles(scene, layer, &tile, quality, bg_pos, bg_size);
            return;
        }

        let viewport = super::svg_viewport_affine(svg, bg_size.width as f32, bg_size.height as f32);
        for hc in 0..y.count {
            for wc in 0..x.count {
                let transform = base_transform
                    * Affine::translate((
                        x.translate + f64::from(wc) * x.stride,
                        y.translate + f64::from(hc) * y.stride,
                    ))
                    * viewport;
                self.context.draw_svg_image(scene, &svg.tree, transform);
            }
        }
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "CSS layout/paint geometry and multi-branch spec rules"
    )]
    fn rasterize_svg_tile(
        &self,
        svg: &layout::node::SvgImageData,
        tile: Size,
    ) -> Option<RasterImageData> {
        const MAX_TILE_PIXELS: f64 = (1024 * 1024) as f64;

        let [a, b, c, d, _, _] = self.transform.as_coeffs();
        let width = (tile.width * a.hypot(b)).ceil().max(1.0);
        let height = (tile.height * c.hypot(d)).ceil().max(1.0);
        if !(width * height).is_finite() || width * height > MAX_TILE_PIXELS {
            return None;
        }

        let pixels = crate::raster::rasterize_svg(
            &svg.tree,
            width as u32,
            height as u32,
            super::svg_viewport_affine(svg, width as f32, height as f32),
        )?;
        Some(RasterImageData::new(
            width as u32,
            height as u32,
            Arc::new(pixels),
        ))
    }

    #[expect(
        clippy::cast_precision_loss,
        reason = "CSS layout/paint metrics convert bounded counts/dimensions to float pixels"
    )]
    fn draw_raster_image_layer(&self, scene: &mut impl PaintScene, layer: &ImageLayerStyles) {
        let Some(bg_image) = layer.image_data else {
            return;
        };
        let ImageData::Raster(image_data) = &bg_image.image else {
            return;
        };

        let image_rendering = self.style.clone_image_rendering();
        let quality = to_image_quality(image_rendering);

        let (origin_rect, _, _) = self.layer_areas(layer);
        let (bg_pos, bg_size) = self.tile_geometry(
            layer,
            origin_rect,
            BackgroundSizeComputeMode::Size(image_data.width as f32, image_data.height as f32),
        );

        self.fill_raster_tiles(scene, layer, image_data, quality, bg_pos, bg_size);
    }

    fn fill_raster_tiles(
        &self,
        scene: &mut impl PaintScene,
        layer: &ImageLayerStyles,
        image_data: &RasterImageData,
        quality: peniko::ImageQuality,
        bg_pos: Point,
        bg_size: Size,
    ) {
        let (origin_rect, base_transform, clip_rect) = self.layer_areas(layer);

        let image_width = f64::from(image_data.width);
        let image_height = f64::from(image_data.height);

        let x_ratio = bg_size.width / image_width;
        let y_ratio = bg_size.height / image_height;

        let BackgroundRepeat(repeat_x, repeat_y) = layer.repeat;

        let x = raster_axis_tiling(
            *repeat_x,
            &RasterAxis {
                origin_start: origin_rect.x0,
                origin_len: origin_rect.width(),
                clip_start: clip_rect.x0,
                clip_len: clip_rect.width(),
                bg_pos: bg_pos.x,
                tile_len: bg_size.width,
                image_len: image_width,
            },
        );
        let y = raster_axis_tiling(
            *repeat_y,
            &RasterAxis {
                origin_start: origin_rect.y0,
                origin_len: origin_rect.height(),
                clip_start: clip_rect.y0,
                clip_len: clip_rect.height(),
                bg_pos: bg_pos.y,
                tile_len: bg_size.height,
                image_len: image_height,
            },
        );

        let base_transform = base_transform.pre_translate(Vec2 {
            x: x.translate,
            y: y.translate,
        });
        let tile_rect = Rect::new(0.0, 0.0, x.rect_len, y.rect_len);

        for hc in 0..y.count {
            for wc in 0..x.count {
                let transform = base_transform
                    .pre_translate(Vec2 {
                        x: f64::from(wc) * x.stride,
                        y: f64::from(hc) * y.stride,
                    })
                    .pre_scale_non_uniform(x_ratio, y_ratio);

                scene.fill(
                    peniko::Fill::NonZero,
                    transform,
                    to_peniko_image(image_data, quality).as_ref(),
                    None,
                    &tile_rect,
                    AntiAliasing::Enabled,
                );
            }
        }
    }

    // https://drafts.csswg.org/css-images-4/#color-images
    fn draw_color_image_layer(
        &self,
        scene: &mut impl PaintScene,
        color: &StyloColor,
        layer: &ImageLayerStyles,
    ) {
        let color = color
            .resolve_to_absolute(&self.style.clone_color())
            .as_srgb_color();
        self.for_each_generated_tile(layer, |tile_rect, transform| {
            scene.fill(
                peniko::Fill::NonZero,
                transform,
                color,
                None,
                &tile_rect,
                AntiAliasing::Enabled,
            );
        });
    }

    fn draw_gradient_layer(
        &self,
        scene: &mut impl PaintScene,
        gradient: &StyloGradient,
        layer: &ImageLayerStyles,
    ) {
        let bounding_box = self.frame.border_box.bounding_box();
        let current_color = self.style.clone_color();
        let mut brush = None;
        self.for_each_generated_tile(layer, |tile_rect, transform| {
            let (gradient, gradient_transform) = brush.get_or_insert_with(|| {
                to_peniko_gradient(
                    gradient,
                    tile_rect,
                    bounding_box,
                    self.scale,
                    &current_color,
                )
            });
            scene.fill(
                peniko::Fill::NonZero,
                transform,
                crate::scene::PaintRef::Gradient(&*gradient),
                *gradient_transform,
                &tile_rect,
                AntiAliasing::Enabled,
            );
        });
    }

    fn for_each_generated_tile(
        &self,
        layer: &ImageLayerStyles,
        mut paint_tile: impl FnMut(Rect, Affine),
    ) {
        let (origin_rect, base_transform, clip_rect) = self.layer_areas(layer);
        let (bg_pos, bg_size) =
            self.tile_geometry(layer, origin_rect, BackgroundSizeComputeMode::Auto);

        let BackgroundRepeat(repeat_x, repeat_y) = layer.repeat;

        let x = explicit_axis_tiling(
            *repeat_x,
            origin_rect.x0,
            origin_rect.width(),
            clip_rect.x0,
            clip_rect.width(),
            bg_pos.x,
            bg_size.width,
        );
        let y = explicit_axis_tiling(
            *repeat_y,
            origin_rect.y0,
            origin_rect.height(),
            clip_rect.y0,
            clip_rect.height(),
            bg_pos.y,
            bg_size.height,
        );

        if u64::from(x.count) * u64::from(y.count) > 500 {
            return;
        }

        let tile_rect = Rect::new(0.0, 0.0, x.rect_len, y.rect_len);
        let transform = base_transform.pre_translate(Vec2 {
            x: x.translate,
            y: y.translate,
        });

        for hc in 0..y.count {
            for wc in 0..x.count {
                paint_tile(
                    tile_rect,
                    transform.pre_translate(Vec2 {
                        x: f64::from(wc) * x.stride,
                        y: f64::from(hc) * y.stride,
                    }),
                );
            }
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
)]
fn compute_layer_position_and_size(
    layer: &ImageLayerStyles,
    container_w: f64,
    container_h: f64,
    size_mode: BackgroundSizeComputeMode,
) -> (Point, Size) {
    use BackgroundRepeatKeyword::Round;

    let bg_size = compute_layer_size(layer, container_w as f32, container_h as f32, size_mode);

    let bg_pos = compute_layer_position(
        layer,
        (container_w - bg_size.width) as f32,
        (container_h - bg_size.height) as f32,
    );

    let BackgroundRepeat(repeat_x, repeat_y) = layer.repeat;

    // https://drafts.csswg.org/css-backgrounds-3/#valdef-background-repeat-round
    let round = |container: f64, tile: f64| container / (container / tile).round().max(1.0);
    let bg_size = Size::new(
        if matches!(repeat_x, Round) {
            round(container_w, bg_size.width)
        } else {
            bg_size.width
        },
        if matches!(repeat_y, Round) {
            round(container_h, bg_size.height)
        } else {
            bg_size.height
        },
    );

    (bg_pos, bg_size)
}

#[inline]
fn compute_layer_position(layer: &ImageLayerStyles, width: f32, height: f32) -> Point {
    use servo_style::values::computed::Length;

    let bg_pos_x = f64::from(layer.position_x.resolve(Length::new(width)).px());
    let bg_pos_y = f64::from(layer.position_y.resolve(Length::new(height)).px());

    Point::new(bg_pos_x, bg_pos_y)
}

#[expect(
    clippy::match_same_arms,
    clippy::needless_pass_by_value,
    reason = "CSS layout/paint geometry and multi-branch spec rules"
)]
fn compute_layer_size(
    layer: &ImageLayerStyles,
    container_w: f32,
    container_h: f32,
    mode: BackgroundSizeComputeMode,
) -> kurbo::Size {
    use servo_style::values::computed::Length;
    use servo_style::values::generics::length::GenericLengthPercentageOrAuto as Lpa;

    let (width, height): (f32, f32) = match layer.size {
        BackgroundSize::ExplicitSize { width, height } => {
            let width = width.map(|w| w.0.resolve(Length::new(container_w)));
            let height = height.map(|h| h.0.resolve(Length::new(container_h)));

            match (width, height) {
                (Lpa::LengthPercentage(width), Lpa::LengthPercentage(height)) => {
                    let width = width.px();
                    let height = height.px();
                    match mode {
                        BackgroundSizeComputeMode::Auto => (width, height),
                        BackgroundSizeComputeMode::Size(_, _) => (width, height),
                        BackgroundSizeComputeMode::Intrinsic { .. } => (width, height),
                    }
                }
                (Lpa::LengthPercentage(width), Lpa::Auto) => {
                    let width = width.px();
                    let height = match mode {
                        BackgroundSizeComputeMode::Auto => container_h,
                        BackgroundSizeComputeMode::Size(bg_w, bg_h) => bg_h / bg_w * width,
                        BackgroundSizeComputeMode::Intrinsic { height, ratio, .. } => ratio
                            .map(|ratio| width / ratio)
                            .or(height)
                            .unwrap_or(container_h),
                    };
                    (width, height)
                }
                (Lpa::Auto, Lpa::LengthPercentage(height)) => {
                    let height = height.px();
                    let width = match mode {
                        BackgroundSizeComputeMode::Auto => container_w,
                        BackgroundSizeComputeMode::Size(bg_w, bg_h) => bg_w / bg_h * height,
                        BackgroundSizeComputeMode::Intrinsic { width, ratio, .. } => ratio
                            .map(|ratio| height * ratio)
                            .or(width)
                            .unwrap_or(container_w),
                    };
                    (width, height)
                }
                (Lpa::Auto, Lpa::Auto) => match mode {
                    BackgroundSizeComputeMode::Auto => (container_w, container_h),
                    BackgroundSizeComputeMode::Size(bg_w, bg_h) => (bg_w, bg_h),
                    BackgroundSizeComputeMode::Intrinsic {
                        width,
                        height,
                        ratio,
                    } => default_sizing(width, height, ratio, container_w, container_h),
                },
            }
        }
        BackgroundSize::Cover => match mode {
            BackgroundSizeComputeMode::Auto => (container_w, container_h),
            BackgroundSizeComputeMode::Size(bg_w, bg_h) => {
                let ratio = (container_w / bg_w).max(container_h / bg_h);
                (bg_w * ratio, bg_h * ratio)
            }
            BackgroundSizeComputeMode::Intrinsic { ratio, .. } => match ratio {
                Some(ratio) => {
                    let scale = (container_w / ratio).max(container_h);
                    (scale * ratio, scale)
                }
                None => (container_w, container_h),
            },
        },
        BackgroundSize::Contain => match mode {
            BackgroundSizeComputeMode::Auto => (container_w, container_h),
            BackgroundSizeComputeMode::Size(bg_w, bg_h) => {
                let ratio = (container_w / bg_w).min(container_h / bg_h);
                (bg_w * ratio, bg_h * ratio)
            }
            BackgroundSizeComputeMode::Intrinsic { ratio, .. } => match ratio {
                Some(ratio) => {
                    let scale = (container_w / ratio).min(container_h);
                    (scale * ratio, scale)
                }
                None => (container_w, container_h),
            },
        },
    };

    kurbo::Size {
        width: f64::from(width),
        height: f64::from(height),
    }
}

enum BackgroundSizeComputeMode {
    Auto,
    Size(f32, f32),
    // https://drafts.csswg.org/css-images/#default-sizing
    Intrinsic {
        width: Option<f32>,
        height: Option<f32>,
        ratio: Option<f32>,
    },
}

fn default_sizing(
    width: Option<f32>,
    height: Option<f32>,
    ratio: Option<f32>,
    container_w: f32,
    container_h: f32,
) -> (f32, f32) {
    match (width, height) {
        (Some(w), Some(h)) => (w, h),
        (Some(w), None) => (w, ratio.map_or(container_h, |r| w / r)),
        (None, Some(h)) => (ratio.map_or(container_w, |r| h * r), h),
        (None, None) => match ratio {
            Some(ratio) => {
                let scale = (container_w / ratio).min(container_h);
                (scale * ratio, scale)
            }
            None => (container_w, container_h),
        },
    }
}

struct AxisTiling {
    translate: f64,
    rect_len: f64,
    count: u32,
    stride: f64,
}

struct RasterAxis {
    origin_start: f64,
    origin_len: f64,
    clip_start: f64,
    clip_len: f64,
    bg_pos: f64,
    tile_len: f64,
    image_len: f64,
}

fn raster_axis_tiling(repeat: BackgroundRepeatKeyword, axis: &RasterAxis) -> AxisTiling {
    use BackgroundRepeatKeyword::{NoRepeat, Repeat, Round, Space};

    let RasterAxis {
        origin_start,
        origin_len,
        clip_start,
        clip_len,
        bg_pos,
        tile_len,
        image_len,
    } = *axis;

    match repeat {
        Repeat | Round => {
            if tile_len <= 0.0 {
                return AxisTiling {
                    translate: origin_start,
                    rect_len: 0.0,
                    count: 1,
                    stride: 0.0,
                };
            }
            let start = origin_start.min(clip_start);
            let end = (origin_start + origin_len).max(clip_start + clip_len);
            let anchor = origin_start + bg_pos;
            let translate = anchor - ((anchor - start) / tile_len).ceil() * tile_len;
            AxisTiling {
                translate,
                rect_len: (end - translate) / (tile_len / image_len),
                count: 1,
                stride: 0.0,
            }
        }
        Space => {
            let (count, stride) = compute_space_count_and_stride(origin_len, tile_len);
            let base = origin_start + if count == 1 { bg_pos } else { 0.0 };
            AxisTiling {
                translate: base,
                rect_len: image_len,
                count,
                stride,
            }
            .extended_to(clip_start, clip_len, tile_len, stride)
        }
        NoRepeat => AxisTiling {
            translate: origin_start + bg_pos,
            rect_len: image_len,
            count: 1,
            stride: 0.0,
        },
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "CSS layout/paint geometry and multi-branch spec rules"
)]
fn explicit_axis_tiling(
    repeat: BackgroundRepeatKeyword,
    origin_start: f64,
    origin_len: f64,
    clip_start: f64,
    clip_len: f64,
    bg_pos: f64,
    tile_len: f64,
) -> AxisTiling {
    use BackgroundRepeatKeyword::{NoRepeat, Repeat, Round, Space};

    match repeat {
        Repeat | Round => {
            let clip_is_outer =
                clip_start < origin_start || clip_start + clip_len > origin_start + origin_len;
            let (area_start, area_len) = if clip_is_outer {
                (clip_start, clip_len)
            } else {
                (origin_start, origin_len)
            };
            let extend_len = extend((origin_start - area_start) + bg_pos, tile_len);
            let count = ((area_len + extend_len) / tile_len).ceil() as u32;
            AxisTiling {
                translate: area_start - extend_len,
                rect_len: tile_len,
                count,
                stride: tile_len,
            }
        }
        Space => {
            let (count, stride) = compute_space_count_and_stride(origin_len, tile_len);
            let base = origin_start + if count == 1 { bg_pos } else { 0.0 };
            AxisTiling {
                translate: base,
                rect_len: tile_len,
                count,
                stride,
            }
            .extended_to(clip_start, clip_len, tile_len, stride)
        }
        NoRepeat => AxisTiling {
            translate: origin_start + bg_pos,
            rect_len: tile_len,
            count: 1,
            stride: 0.0,
        },
    }
}

impl AxisTiling {
    // https://drafts.csswg.org/css-backgrounds-3/#background-repeat
    #[expect(
        clippy::cast_sign_loss,
        reason = "CSS layout/paint dimensions are clamped non-negative before unsigned conversion"
    )]
    fn extended_to(self, clip_start: f64, clip_len: f64, tile_len: f64, stride: f64) -> AxisTiling {
        // https://drafts.csswg.org/css-backgrounds-3/#background-repeat
        if self.count == 1 || stride <= 0.0 || tile_len <= 0.0 {
            return self;
        }
        let first = ((clip_start - self.translate - tile_len) / stride).floor() + 1.0;
        let last = ((clip_start + clip_len - self.translate) / stride).ceil() - 1.0;
        #[expect(
            clippy::cast_possible_truncation,
            reason = "the tile counts are small and bounded by the painting area"
        )]
        let count = (last - first + 1.0).max(1.0) as u32;
        AxisTiling {
            translate: self.translate + first * stride,
            count,
            ..self
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "CSS layout/paint geometry and multi-branch spec rules"
)]
fn compute_space_count_and_stride(bg_size: f64, size: f64) -> (u32, f64) {
    let modulo = bg_size % size;
    let count = (((bg_size - modulo) / size) as u32).max(1);
    let stride = if count > 1 {
        modulo / f64::from(count - 1)
    } else {
        0.0
    } + size;

    (count, stride)
}

fn layer_paints_nothing(layer: &ImageLayerStyles) -> bool {
    match layer.stylo_image {
        GenericImage::None => true,
        GenericImage::Url(_) => layer.image_data.is_none(),
        _ => false,
    }
}

#[inline]
pub(super) fn get_cyclic<T>(values: &[T], layer_index: usize) -> &T {
    &values[layer_index % values.len()]
}

fn extend(offset: f64, length: f64) -> f64 {
    let extend_length = offset % length;
    if extend_length > 0.0 {
        length - extend_length
    } else {
        -extend_length
    }
}
