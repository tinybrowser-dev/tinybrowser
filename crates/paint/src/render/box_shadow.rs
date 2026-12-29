use super::ElementCx;
use super::background::get_cyclic;
use crate::color::{Color, ToColorColor as _};
use crate::scene::{BoxShadowKind, NonUniformRoundedRect, PaintScene};
use kurbo::Vec2;
use layout::CopyStyleGetters;
use servo_style::properties::generated::longhands::background_clip::single_value::computed_value::T as StyloBackgroundClip;
use servo_style::values::computed::BoxShadow;

impl ElementCx<'_, '_> {
    pub(super) fn draw_outset_box_shadow(&self, scene: &mut impl PaintScene) {
        let box_shadow = &self.style.get_effects().box_shadow.0;
        if !box_shadow.iter().any(|s| !s.inset) {
            return;
        }

        let current_color = self.style.clone_color();
        let opacity = self.style.get_effects().opacity;
        let bg_styles = self.style.get_background();
        let bg_color = bg_styles
            .background_color
            .resolve_to_absolute(&current_color)
            .as_srgb_color();
        let layer_count = bg_styles.background_image.0.len();
        let bg_clip = *get_cyclic(&bg_styles.background_clip.0, layer_count - 1);
        let bg_covers_border_box = bg_clip == StyloBackgroundClip::BorderBox;
        let bg_is_opaque = bg_color.components[3] >= 1.0;
        // https://drafts.csswg.org/css-backgrounds-3/#shadow-shape
        let clip_to_box = opacity < 1.0
            || !bg_is_opaque
            || !bg_covers_border_box
            || self.context.canvas_background_node_id == Some(self.node.id);

        let border_box = self.frame.border_box_shape();
        for shadow in box_shadow.iter().filter(|s| !s.inset).rev() {
            self.draw_box_shadow(
                scene,
                shadow,
                &border_box,
                if clip_to_box {
                    BoxShadowKind::Outset
                } else {
                    BoxShadowKind::OutsetUnclipped
                },
            );
        }
    }

    pub(super) fn draw_inset_box_shadow(&self, scene: &mut impl PaintScene) {
        let box_shadow = &self.style.get_effects().box_shadow.0;
        if !box_shadow.iter().any(|s| s.inset) {
            return;
        }

        let padding_box = self.frame.padding_box_shape();
        for shadow in box_shadow.iter().filter(|s| s.inset).rev() {
            self.draw_box_shadow(scene, shadow, &padding_box, BoxShadowKind::Inset);
        }
    }

    fn draw_box_shadow(
        &self,
        scene: &mut impl PaintScene,
        shadow: &BoxShadow,
        box_shape: &NonUniformRoundedRect,
        kind: BoxShadowKind,
    ) {
        let shadow_color = shadow
            .base
            .color
            .resolve_to_absolute(&self.style.clone_color())
            .as_srgb_color();
        if shadow_color.components[3] == 0.0 {
            return;
        }
        let shadow_color: Color = shadow_color;

        let offset = Vec2::new(
            f64::from(shadow.base.horizontal.px()),
            f64::from(shadow.base.vertical.px()),
        ) * self.scale;
        let spread = f64::from(shadow.spread.px()) * self.scale;
        let std_dev = f64::from(shadow.base.blur.px()) * self.scale / 2.0;

        scene.draw_box_shadow(
            self.transform,
            box_shape,
            offset,
            spread,
            std_dev,
            shadow_color,
            kind,
        );
    }
}
