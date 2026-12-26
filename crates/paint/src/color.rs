use color::{AlphaColor, DynamicColor, Srgb};
use servo_style::color::AbsoluteColor;

pub type Color = AlphaColor<Srgb>;

pub trait ToColorColor {
    fn as_srgb_color(&self) -> Color;

    fn as_dynamic_color(&self) -> DynamicColor;
}
impl ToColorColor for AbsoluteColor {
    fn as_srgb_color(&self) -> Color {
        Color::new(
            *self
                .to_color_space(servo_style::color::ColorSpace::Srgb)
                .raw_components(),
        )
    }

    fn as_dynamic_color(&self) -> DynamicColor {
        DynamicColor::from_alpha_color(self.as_srgb_color())
    }
}

pub(crate) fn contrast_ratio(a: Color, b: Color) -> f32 {
    let la = a.split().0.relative_luminance() + 0.05;
    let lb = b.split().0.relative_luminance() + 0.05;
    if la > lb { la / lb } else { lb / la }
}
