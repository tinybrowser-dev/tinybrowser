use euclid::default::{Point2D, Rect, Size2D};
use kurbo::{Affine, Vec2};
use servo_style::{
    properties::generated::style_structs::Box as BoxStyleStruct,
    values::{
        computed::{CSSPixelLength, Rotate, TransformBox},
        generics::transform::{Scale, Translate},
    },
};

#[must_use]
pub fn css_transform_reference_box(
    layout: &taffy::Layout,
    transform_box: TransformBox,
) -> Rect<CSSPixelLength> {
    match transform_box {
        TransformBox::ContentBox | TransformBox::FillBox => {
            let left = layout.border.left + layout.padding.left;
            let top = layout.border.top + layout.padding.top;
            let width =
                (layout.size.width - left - layout.border.right - layout.padding.right).max(0.0);
            let height =
                (layout.size.height - top - layout.border.bottom - layout.padding.bottom).max(0.0);
            Rect::new(
                Point2D::new(CSSPixelLength::new(left), CSSPixelLength::new(top)),
                Size2D::new(CSSPixelLength::new(width), CSSPixelLength::new(height)),
            )
        }
        TransformBox::BorderBox | TransformBox::StrokeBox | TransformBox::ViewBox => Rect::new(
            Point2D::new(CSSPixelLength::new(0.0), CSSPixelLength::new(0.0)),
            Size2D::new(
                CSSPixelLength::new(layout.size.width),
                CSSPixelLength::new(layout.size.height),
            ),
        ),
    }
}

// <https://drafts.csswg.org/css-transforms-2/#ctm>
#[expect(
    clippy::float_cmp,
    clippy::match_same_arms,
    reason = "CSS layout/paint geometry and multi-branch spec rules"
)]
#[must_use]
pub fn resolve_2d_transform(
    box_styles: &BoxStyleStruct,
    reference_box: Rect<CSSPixelLength>,
) -> Option<Affine> {
    let translate = match &box_styles.translate {
        Translate::None => None,
        Translate::Translate(x, y, _z) => Some(Vec2 {
            x: f64::from(x.resolve(reference_box.width()).px()),
            y: f64::from(y.resolve(reference_box.height()).px()),
        }),
    };

    let rotate = match &box_styles.rotate {
        Rotate::None => None,
        Rotate::Rotate(angle) => Some(angle.radians64()),
        Rotate::Rotate3D(x, y, z, angle) if *x == 0.0 && *y == 0.0 && *z != 0.0 => {
            Some(angle.radians64() * f64::from(z.signum()))
        }
        Rotate::Rotate3D(_, _, _, _) => None,
    };

    let scale_transform = match &box_styles.scale {
        Scale::None => None,
        Scale::Scale(x, y, _z) => Some(Vec2 {
            x: f64::from(*x),
            y: f64::from(*y),
        }),
    };

    let transform = if box_styles.transform.0.is_empty() {
        None
    } else {
        box_styles
            .transform
            .to_transform_3d_matrix(Some(&reference_box))
            .ok()
            // https://drafts.csswg.org/css-transforms-2/#3d-transform-rendering
            .filter(|(t, _has_3d)| {
                t.m13 == 0.0
                    && t.m23 == 0.0
                    && t.m31 == 0.0
                    && t.m32 == 0.0
                    && t.m43 == 0.0
                    && t.m14 == 0.0
                    && t.m24 == 0.0
                    && t.m34 == 0.0
                    && t.m44 == 1.0
            })
            .map(|(t, _)| {
                // https://drafts.csswg.org/css-transforms-2/#two-dimensional-subset
                Affine::new([t.m11, t.m12, t.m21, t.m22, t.m41, t.m42].map(f64::from))
            })
    };

    // <https://developer.mozilla.org/en-US/docs/Web/CSS/Reference/Properties/offset>

    if translate.is_none() && rotate.is_none() && scale_transform.is_none() && transform.is_none() {
        return None;
    }

    let transform_origin = &box_styles.transform_origin;
    let origin_translation = Affine::translate(Vec2 {
        x: f64::from(
            (reference_box.origin.x + transform_origin.horizontal.resolve(reference_box.width()))
                .px(),
        ),
        y: f64::from(
            (reference_box.origin.y + transform_origin.vertical.resolve(reference_box.height()))
                .px(),
        ),
    });

    let mut resolved = Affine::IDENTITY;

    if let Some(translation) = translate {
        resolved *= Affine::translate(translation);
    }

    if let Some(rotation) = rotate {
        resolved *= Affine::rotate(rotation);
    }

    if let Some(scale_transform) = scale_transform {
        resolved *= Affine::scale_non_uniform(scale_transform.x, scale_transform.y);
    }

    if let Some(transform) = transform {
        resolved *= transform;
    }

    resolved = origin_translation * resolved * origin_translation.inverse();

    if resolved == Affine::IDENTITY {
        None
    } else {
        Some(resolved)
    }
}
