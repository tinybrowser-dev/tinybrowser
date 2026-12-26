use std::ops::RangeInclusive;

use parlance::{FontStyle, FontWeight, FontWidth};

#[derive(Clone, Debug, Default)]
pub struct FontFaceOverrides {
    pub family_name: Option<String>,
    pub descriptors: FaceDescriptors,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FaceDescriptors {
    pub weight: Option<(FontWeight, FontWeight)>,
    pub style: Option<(FontStyle, FontStyle)>,
    pub width: Option<(FontWidth, FontWidth)>,
    pub unicode_range: Option<Vec<RangeInclusive<u32>>>,
}

impl FaceDescriptors {
    #[must_use]
    pub fn from_rule(descriptors: &servo_style::font_face::Descriptors) -> Self {
        use servo_style::font_face::FontStyleRange;
        Self {
            weight: descriptors
                .font_weight
                .as_ref()
                .and_then(servo_style::font_face::FontWeightRange::compute)
                .map(|range| {
                    (
                        FontWeight::new(range.0.value()),
                        FontWeight::new(range.1.value()),
                    )
                }),
            style: descriptors.font_style.as_ref().map(|style| match style {
                FontStyleRange::Italic => (FontStyle::Italic, FontStyle::Italic),
                FontStyleRange::Oblique(min, max) => {
                    let (min, max) = (min.degrees(), max.degrees());
                    if min.is_none_or(|angle| angle == 0.0) && max.is_none_or(|angle| angle == 0.0)
                    {
                        (FontStyle::Normal, FontStyle::Normal)
                    } else {
                        (FontStyle::Oblique(min), FontStyle::Oblique(max.or(min)))
                    }
                }
            }),
            width: descriptors
                .font_width
                .as_ref()
                .and_then(servo_style::font_face::FontWidthRange::compute)
                .map(|range| {
                    (
                        FontWidth::from_percentage(range.0.0.to_float()),
                        FontWidth::from_percentage(range.1.0.to_float()),
                    )
                }),
            unicode_range: descriptors
                .unicode_range
                .as_ref()
                .map(|ranges| ranges.iter().map(|range| range.start..=range.end).collect()),
        }
    }
}
