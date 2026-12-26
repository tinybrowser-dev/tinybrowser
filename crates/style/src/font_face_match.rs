// https://drafts.csswg.org/css-fonts-4/#font-matching-algorithm

use servo_style::font_face::{
    ComputedFontStyleRange, ComputedFontWeightRange, ComputedFontWidthRange,
};
use servo_style::values::computed::font::{FontStyle, FontWeight, FontWidth};

#[derive(Clone, Debug, PartialEq)]
pub struct FaceDescriptors {
    pub style: ComputedFontStyleRange,
    pub weight: ComputedFontWeightRange,
    pub width: ComputedFontWidthRange,
}

impl FaceDescriptors {
    // https://drafts.csswg.org/css-fonts-4/#font-property-descriptors
    #[must_use]
    pub fn from_descriptors(descriptors: &servo_style::font_face::Descriptors) -> Self {
        Self {
            style: descriptors
                .font_style
                .as_ref()
                .and_then(servo_style::font_face::FontStyleRange::compute)
                .unwrap_or(ComputedFontStyleRange(FontStyle::NORMAL, FontStyle::NORMAL)),
            weight: descriptors
                .font_weight
                .as_ref()
                .and_then(servo_style::font_face::FontWeightRange::compute)
                .unwrap_or(ComputedFontWeightRange(
                    FontWeight::NORMAL,
                    FontWeight::NORMAL,
                )),
            width: descriptors
                .font_width
                .as_ref()
                .and_then(servo_style::font_face::FontWidthRange::compute)
                .unwrap_or(ComputedFontWidthRange(FontWidth::NORMAL, FontWidth::NORMAL)),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct UsedFace {
    pub style: FontStyle,
    pub weight: FontWeight,
    pub width: FontWidth,
}

#[must_use]
pub fn matching_faces(faces: &[FaceDescriptors], used: UsedFace) -> Vec<usize> {
    let all: Vec<usize> = (0..faces.len()).collect();
    let by_width = narrow_width(faces, &all, width_percent(used.width));
    let by_style = narrow_style(faces, &by_width, style_shape(used.style));
    narrow_weight(faces, &by_style, used.weight.value())
}

fn width_percent(width: FontWidth) -> f32 {
    width.to_percentage().0 * 100.0
}

// https://drafts.csswg.org/css-fonts-4/#font-style-descriptor
#[derive(Clone, Copy, Debug)]
struct StyleShape {
    italic: bool,
    min: f32,
    max: f32,
}

fn style_shape(style: FontStyle) -> StyleShape {
    if style == FontStyle::ITALIC {
        return StyleShape {
            italic: true,
            min: 0.0,
            max: 0.0,
        };
    }
    let degrees = style.oblique_degrees();
    StyleShape {
        italic: false,
        min: degrees,
        max: degrees,
    }
}

fn descriptor_style(range: &ComputedFontStyleRange) -> StyleShape {
    if range.0 == FontStyle::ITALIC {
        return StyleShape {
            italic: true,
            min: 0.0,
            max: 0.0,
        };
    }
    StyleShape {
        italic: false,
        min: range.0.oblique_degrees(),
        max: range.1.oblique_degrees(),
    }
}

// https://drafts.csswg.org/css-fonts-4/#font-width-matching
fn narrow_width(faces: &[FaceDescriptors], candidates: &[usize], target: f32) -> Vec<usize> {
    let bounds = |index: usize| {
        (
            width_percent(faces[index].width.0),
            width_percent(faces[index].width.1),
        )
    };
    let containing: Vec<usize> = candidates
        .iter()
        .copied()
        .filter(|&index| {
            let (min, max) = bounds(index);
            min <= target && target <= max
        })
        .collect();
    if !containing.is_empty() {
        return containing;
    }
    // https://drafts.csswg.org/css-fonts-4/#font-width-matching
    let point = |index: usize| {
        let (min, max) = bounds(index);
        target.clamp(min, max)
    };
    let chosen = if target <= 100.0 {
        candidates
            .iter()
            .map(|&index| point(index))
            .filter(|value| *value < target)
            .max_by(f32::total_cmp)
            .or_else(|| {
                candidates
                    .iter()
                    .map(|&index| point(index))
                    .filter(|value| *value > target)
                    .min_by(f32::total_cmp)
            })
    } else {
        candidates
            .iter()
            .map(|&index| point(index))
            .filter(|value| *value > target)
            .min_by(f32::total_cmp)
            .or_else(|| {
                candidates
                    .iter()
                    .map(|&index| point(index))
                    .filter(|value| *value < target)
                    .max_by(f32::total_cmp)
            })
    };
    let Some(chosen) = chosen else {
        return candidates.to_vec();
    };
    candidates
        .iter()
        .copied()
        .filter(|&index| {
            let (min, max) = bounds(index);
            min <= chosen && chosen <= max
        })
        .collect()
}

// https://drafts.csswg.org/css-fonts-4/#font-style-matching
fn narrow_style(faces: &[FaceDescriptors], candidates: &[usize], target: StyleShape) -> Vec<usize> {
    let keys: Vec<(u8, f32)> = candidates
        .iter()
        .map(|&index| style_key(descriptor_style(&faces[index].style), target))
        .collect();
    let Some(best) = keys
        .iter()
        .copied()
        .min_by(|left, right| left.0.cmp(&right.0).then(left.1.total_cmp(&right.1)))
    else {
        return Vec::new();
    };
    candidates
        .iter()
        .zip(keys)
        .filter(|(_, key)| *key == best)
        .map(|(index, _)| *index)
        .collect()
}

// https://drafts.csswg.org/css-fonts-4/#font-style-matching
fn style_key(face: StyleShape, target: StyleShape) -> (u8, f32) {
    if target.italic {
        if face.italic {
            return (0, 0.0);
        }
        if face.max >= 11.0 {
            (1, face.min.max(11.0))
        } else if face.max >= 0.0 {
            (2, -face.max)
        } else {
            (3, -face.max)
        }
    } else if face.italic {
        if target.min == 0.0 {
            (2, 0.0)
        } else {
            (3, 0.0)
        }
    } else if face.min <= target.min && target.min <= face.max {
        (0, 0.0)
    } else if face.min == 0.0 && face.max == 0.0 {
        // https://drafts.csswg.org/css-fonts-4/#font-style-matching
        (4, 0.0)
    } else if target.min > 0.0 {
        if target.min >= 11.0 {
            if face.min > target.min {
                (1, face.min - target.min)
            } else if face.max >= 0.0 {
                (2, target.min - face.max)
            } else {
                (4, -face.max)
            }
        } else if face.max >= 0.0 && face.max < target.min {
            (1, target.min - face.max)
        } else if face.min > target.min {
            (2, face.min - target.min)
        } else {
            (4, -face.max)
        }
    } else if target.min < 0.0 {
        if face.max < target.min {
            (1, target.min - face.max)
        } else if face.min <= 0.0 {
            (2, face.min - target.min)
        } else {
            (4, face.min)
        }
    } else if face.min > 0.0 {
        (1, face.min)
    } else {
        (3, -face.max)
    }
}

// https://drafts.csswg.org/css-fonts-4/#font-weight-matching
fn narrow_weight(faces: &[FaceDescriptors], candidates: &[usize], target: f32) -> Vec<usize> {
    let bounds = |index: usize| (faces[index].weight.0.value(), faces[index].weight.1.value());
    let containing: Vec<usize> = candidates
        .iter()
        .copied()
        .filter(|&index| {
            let (min, max) = bounds(index);
            min <= target && target <= max
        })
        .collect();
    if !containing.is_empty() {
        return containing;
    }
    let point = |index: usize| {
        let (min, max) = bounds(index);
        target.clamp(min, max)
    };
    let points = || candidates.iter().map(|&index| point(index));
    let chosen = if (400.0..=500.0).contains(&target) {
        points()
            .filter(|value| *value >= target && *value <= 500.0)
            .min_by(f32::total_cmp)
            .or_else(|| {
                points()
                    .filter(|value| *value < target)
                    .max_by(f32::total_cmp)
            })
            .or_else(|| {
                points()
                    .filter(|value| *value > 500.0)
                    .min_by(f32::total_cmp)
            })
    } else if target < 400.0 {
        points()
            .filter(|value| *value <= target)
            .max_by(f32::total_cmp)
            .or_else(|| {
                points()
                    .filter(|value| *value > target)
                    .min_by(f32::total_cmp)
            })
    } else {
        points()
            .filter(|value| *value >= target)
            .min_by(f32::total_cmp)
            .or_else(|| {
                points()
                    .filter(|value| *value < target)
                    .max_by(f32::total_cmp)
            })
    };
    let Some(chosen) = chosen else {
        return candidates.to_vec();
    };
    candidates
        .iter()
        .copied()
        .filter(|&index| {
            let (min, max) = bounds(index);
            min <= chosen && chosen <= max
        })
        .collect()
}
