use crate::color::ToColorColor as _;
use crate::filters::convert_filters;
use crate::render::background::get_cyclic;

use super::background::ImageLayerStyles;
use super::{ALMOST_OPAQUE, ElementCx};
use crate::scene::{AntiAliasing, MaskMode, PaintScene};
use layout::CopyStyleGetters as _;
use layout::node::ImageData;
use peniko::{BlendMode, Color, Compose, Fill, Mix};
use servo_style::properties::generated::longhands::mask_composite::single_value::computed_value::T as StyloMaskComposite;
use servo_style::properties::generated::longhands::mask_mode::single_value::computed_value::T as StyloMaskMode;
use servo_style::values::computed::OutlineStyle;
use servo_style::values::generics::image::GenericImage;

impl ElementCx<'_, '_> {
    pub(super) fn has_css_mask(&self) -> bool {
        self.style
            .get_svg()
            .mask_image
            .0
            .iter()
            .any(|image| !matches!(image, GenericImage::None))
    }

    fn may_paint_content(&self) -> bool {
        let current_color = self.style.clone_color();

        let background = self.style.get_background();
        let paints_background = background
            .background_color
            .resolve_to_absolute(&current_color)
            .as_srgb_color()
            .components[3]
            > 0.0
            || background
                .background_image
                .0
                .iter()
                .any(|image| !matches!(image, GenericImage::None));

        let border = self.style.get_border();
        let paints_border = [
            (
                border.border_top_style,
                border.border_top_width.0.to_f32_px(),
                &border.border_top_color,
            ),
            (
                border.border_right_style,
                border.border_right_width.0.to_f32_px(),
                &border.border_right_color,
            ),
            (
                border.border_bottom_style,
                border.border_bottom_width.0.to_f32_px(),
                &border.border_bottom_color,
            ),
            (
                border.border_left_style,
                border.border_left_width.0.to_f32_px(),
                &border.border_left_color,
            ),
        ]
        .into_iter()
        .any(|(style, width, color)| {
            width > 0.0
                && !style.none_or_hidden()
                && color
                    .resolve_to_absolute(&current_color)
                    .as_srgb_color()
                    .components[3]
                    > 0.0
        });

        let outline = self.style.get_outline();
        let paints_outline = outline.outline_width.0.to_f32_px() > 0.0
            && match outline.outline_style {
                OutlineStyle::BorderStyle(style) => !style.none_or_hidden(),
                OutlineStyle::Auto => true,
            }
            && outline
                .outline_color
                .resolve_to_absolute(&current_color)
                .as_srgb_color()
                .components[3]
                > 0.0;

        let paints_shadow = self.style.get_effects().box_shadow.0.iter().any(|shadow| {
            shadow
                .base
                .color
                .resolve_to_absolute(&current_color)
                .as_srgb_color()
                .components[3]
                > 0.0
        });

        let paints_replaced = matches!(
            self.context.dom.layout().image_data(self.node.id),
            Some(ImageData::Raster(_) | ImageData::Svg(_))
        ) || self.element.checkbox_input_checked().is_some()
            || self.text_input.is_some();

        let paints_text = self
            .context
            .dom
            .layout()
            .inline_layout_data(self.node.id)
            .is_some()
            || self.list_item.is_some()
            || !self
                .context
                .dom
                .layout()
                .content_images(self.node.id)
                .is_empty();

        let paints_descendant = self.node.has_children()
            || self.context.dom.before(self.node.id).is_some()
            || self.context.dom.after(self.node.id).is_some();

        paints_background
            || paints_border
            || paints_outline
            || paints_shadow
            || paints_replaced
            || paints_text
            || paints_descendant
            || self.has_active_filter()
    }

    fn has_active_filter(&self) -> bool {
        let effects = self.style.get_effects();
        convert_filters(
            self.context.dom,
            &effects.filter.0,
            self.frame.border_box,
            self.context.scale,
            false,
        )
        .is_some()
            || convert_filters(
                self.context.dom,
                &effects.backdrop_filter.0,
                self.frame.border_box,
                self.context.scale,
                true,
            )
            .is_some()
    }

    pub(super) fn maybe_push_css_mask_layer(&self, scene: &mut impl PaintScene) -> bool {
        if !self.has_css_mask() || !self.may_paint_content() {
            return false;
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
        true
    }

    pub(super) fn maybe_pop_css_mask_layer(&self, scene: &mut impl PaintScene, layer_pushed: bool) {
        if !layer_pushed {
            return;
        }

        let svg_styles = self.style.get_svg();
        let single_layer = svg_styles.mask_image.0.len() == 1;
        let mode = if single_layer {
            self.css_mask_mode(0)
        } else {
            MaskMode::Alpha
        };

        scene.push_mask_layer(
            Fill::NonZero,
            mode,
            self.transform,
            &self.frame.border_box_shape(),
        );
        self.draw_css_mask(scene, !single_layer);
        scene.pop_layer(); // Mask layer
        scene.pop_layer(); // Isolation layer
    }

    fn css_mask_mode(&self, idx: usize) -> MaskMode {
        match get_cyclic(&self.style.get_svg().mask_mode.0, idx) {
            StyloMaskMode::Luminance => MaskMode::Luminance,
            StyloMaskMode::Alpha | StyloMaskMode::MatchSource => MaskMode::Alpha,
        }
    }

    fn draw_css_mask(&self, scene: &mut impl PaintScene, convert_luminance_layers: bool) {
        let svg_styles = self.style.get_svg();
        let image_data = self.context.dom.layout().mask_images(self.node.id);
        let layer_count = svg_styles.mask_image.0.len();

        for idx in (0..layer_count).rev() {
            let layer = ImageLayerStyles::from_svg(svg_styles, image_data, idx);
            let mask_clip_path = self.box_path(layer.clip);

            let compose = if idx == layer_count - 1 {
                Compose::SrcOver
            } else {
                let composite_list = &svg_styles.mask_composite.0;
                match get_cyclic(composite_list, idx) {
                    StyloMaskComposite::Add => Compose::SrcOver,
                    StyloMaskComposite::Subtract => Compose::SrcOut,
                    StyloMaskComposite::Intersect => Compose::SrcIn,
                    StyloMaskComposite::Exclude => Compose::Xor,
                }
            };

            scene.push_layer(
                Fill::NonZero,
                BlendMode::new(Mix::Normal, compose),
                1.0,
                self.transform,
                &mask_clip_path,
                None,
                None,
            );
            if convert_luminance_layers && self.css_mask_mode(idx) == MaskMode::Luminance {
                scene.fill(
                    Fill::NonZero,
                    self.transform,
                    Color::WHITE,
                    None,
                    &mask_clip_path,
                    AntiAliasing::Enabled,
                );
                scene.push_mask_layer(
                    Fill::NonZero,
                    MaskMode::Luminance,
                    self.transform,
                    &mask_clip_path,
                );
                self.draw_image_layer(scene, &layer);
                scene.pop_layer();
            } else {
                self.draw_image_layer(scene, &layer);
            }
            scene.pop_layer();
        }
    }
}
