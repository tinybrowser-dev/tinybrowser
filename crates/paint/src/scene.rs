use std::f64::consts::{FRAC_PI_2, PI};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use kurbo::{
    Affine, Arc as KurboArc, ArcAppendIter, BezPath, PathEl, Point, Rect, RoundedRect, Shape,
    Stroke, Vec2,
};
use peniko::{BlendMode, Color, Fill, FontData, Gradient, ImageBrush, ImageBrushRef, StyleRef};
use smallvec::SmallVec;

pub(crate) const FLATTEN_TOLERANCE: f64 = 0.1;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AntiAliasing {
    #[default]
    Enabled,
    Disabled,
}

impl AntiAliasing {
    #[must_use]
    pub const fn is_enabled(self) -> bool {
        matches!(self, Self::Enabled)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MaskMode {
    Alpha,
    Luminance,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GlyphPixelSnap {
    None,
    Baseline,
    #[default]
    Hinted,
}

impl GlyphPixelSnap {
    #[must_use]
    pub const fn snaps_baseline(self) -> bool {
        !matches!(self, Self::None)
    }

    #[must_use]
    pub const fn hints(self) -> bool {
        matches!(self, Self::Hinted)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BoxShadowKind {
    Outset,
    OutsetUnclipped,
    Inset,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    pub id: u32,
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct NonUniformRoundedRectRadii {
    pub top_left: Vec2,
    pub top_right: Vec2,
    pub bottom_right: Vec2,
    pub bottom_left: Vec2,
}

impl NonUniformRoundedRectRadii {
    pub(crate) fn corners(&self) -> [Vec2; 4] {
        [
            self.top_left,
            self.top_right,
            self.bottom_right,
            self.bottom_left,
        ]
    }
}

fn is_sharp(radii: Vec2) -> bool {
    radii.x <= 0.0 || radii.y <= 0.0
}

// https://drafts.csswg.org/css-backgrounds-3/#corners
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct NonUniformRoundedRect {
    pub rect: Rect,
    pub radii: NonUniformRoundedRectRadii,
}

impl NonUniformRoundedRect {
    #[must_use]
    pub fn new(rect: Rect, radii: NonUniformRoundedRectRadii) -> Self {
        Self {
            rect: rect.abs(),
            radii,
        }
    }

    // https://drafts.csswg.org/css-backgrounds-3/#shadow-shape
    #[must_use]
    pub fn spread(&self, spread: f64) -> Self {
        let Rect { x0, y0, x1, y1 } = self.rect;
        let grow = |min: f64, max: f64| {
            if max - min + 2.0 * spread >= 0.0 {
                (min - spread, max + spread)
            } else {
                let mid = f64::midpoint(min, max);
                (mid, mid)
            }
        };
        let (x0, x1) = grow(x0, x1);
        let (y0, y1) = grow(y0, y1);
        let adjust = |r: f64| {
            if spread < 0.0 {
                (r + spread).max(0.0)
            } else if r < spread {
                r + spread * (1.0 + (r / spread - 1.0).powi(3))
            } else {
                r + spread
            }
        };
        let [top_left, top_right, bottom_right, bottom_left] = self.radii.corners().map(|r| {
            if is_sharp(r) {
                Vec2::ZERO
            } else {
                Vec2::new(adjust(r.x), adjust(r.y))
            }
        });
        Self {
            rect: Rect::new(x0, y0, x1, y1),
            radii: NonUniformRoundedRectRadii {
                top_left,
                top_right,
                bottom_right,
                bottom_left,
            },
        }
        .scale_overlapping_radii()
    }

    // https://drafts.csswg.org/css-backgrounds-3/#corner-overlap
    #[must_use]
    pub fn scale_overlapping_radii(&self) -> Self {
        let [tl, tr, br, bl] = self
            .radii
            .corners()
            .map(|r| if is_sharp(r) { Vec2::ZERO } else { r });
        let (width, height) = (self.rect.width().abs(), self.rect.height().abs());
        let factor = [
            (width, tl.x + tr.x),
            (width, bl.x + br.x),
            (height, tl.y + bl.y),
            (height, tr.y + br.y),
        ]
        .into_iter()
        .filter(|&(_, sum)| sum > 0.0)
        .map(|(len, sum)| len / sum)
        .fold(1.0, f64::min);
        Self {
            rect: self.rect,
            radii: NonUniformRoundedRectRadii {
                top_left: tl * factor,
                top_right: tr * factor,
                bottom_right: br * factor,
                bottom_left: bl * factor,
            },
        }
    }

    #[must_use]
    pub fn average_radius(&self) -> f64 {
        self.radii
            .corners()
            .into_iter()
            .filter(|r| !is_sharp(*r))
            .map(|r| r.x + r.y)
            .sum::<f64>()
            / 8.0
    }

    fn corner_geometry(&self) -> [(Point, Vec2, Point, f64); 4] {
        let Rect { x0, y0, x1, y1 } = self.rect;
        let r = &self.radii;
        [
            (
                Point::new(x0, y0),
                r.top_left,
                Point::new(x0 + r.top_left.x, y0 + r.top_left.y),
                PI,
            ),
            (
                Point::new(x1, y0),
                r.top_right,
                Point::new(x1 - r.top_right.x, y0 + r.top_right.y),
                -FRAC_PI_2,
            ),
            (
                Point::new(x1, y1),
                r.bottom_right,
                Point::new(x1 - r.bottom_right.x, y1 - r.bottom_right.y),
                0.0,
            ),
            (
                Point::new(x0, y1),
                r.bottom_left,
                Point::new(x0 + r.bottom_left.x, y1 - r.bottom_left.y),
                FRAC_PI_2,
            ),
        ]
    }
}

impl From<Rect> for NonUniformRoundedRect {
    fn from(rect: Rect) -> Self {
        Self::new(rect, NonUniformRoundedRectRadii::default())
    }
}

impl Shape for NonUniformRoundedRect {
    type PathElementsIter<'iter> = NonUniformRoundedRectPathIter;

    fn path_elements(&self, tolerance: f64) -> Self::PathElementsIter<'_> {
        NonUniformRoundedRectPathIter {
            corners: self.corner_geometry(),
            tolerance,
            idx: 0,
            arc_iter: None,
            started: false,
            done: false,
        }
    }

    fn area(&self) -> f64 {
        let ellipse_loss: f64 = self
            .radii
            .corners()
            .into_iter()
            .filter(|r| !is_sharp(*r))
            .map(|r| (1.0 - PI / 4.0) * r.x * r.y)
            .sum();
        self.rect.area() - ellipse_loss
    }

    fn perimeter(&self, accuracy: f64) -> f64 {
        self.to_path(accuracy).perimeter(accuracy)
    }

    fn winding(&self, pt: Point) -> i32 {
        if !self.rect.contains(pt) {
            return 0;
        }
        for (_, r, center, _) in self.corner_geometry() {
            if is_sharp(r) {
                continue;
            }
            let dx = pt.x - center.x;
            let dy = pt.y - center.y;
            let in_quadrant = ((center.x - self.rect.x0 - r.x).abs() < 1e-9 && dx < 0.0
                || (self.rect.x1 - r.x - center.x).abs() < 1e-9 && dx > 0.0)
                && ((center.y - self.rect.y0 - r.y).abs() < 1e-9 && dy < 0.0
                    || (self.rect.y1 - r.y - center.y).abs() < 1e-9 && dy > 0.0);
            if in_quadrant {
                let nx = dx / r.x;
                let ny = dy / r.y;
                if nx * nx + ny * ny > 1.0 {
                    return 0;
                }
            }
        }
        1
    }

    fn bounding_box(&self) -> Rect {
        self.rect
    }

    fn as_rect(&self) -> Option<Rect> {
        self.radii
            .corners()
            .into_iter()
            .all(is_sharp)
            .then_some(self.rect)
    }
}

pub struct NonUniformRoundedRectPathIter {
    corners: [(Point, Vec2, Point, f64); 4],
    tolerance: f64,
    idx: usize,
    arc_iter: Option<ArcAppendIter>,
    started: bool,
    done: bool,
}

impl Iterator for NonUniformRoundedRectPathIter {
    type Item = PathEl;

    fn next(&mut self) -> Option<Self::Item> {
        if let Some(arc) = &mut self.arc_iter {
            if let Some(el) = arc.next() {
                return Some(el);
            }
            self.arc_iter = None;
        }
        if self.done {
            return None;
        }
        if self.idx >= 4 {
            self.done = true;
            return Some(PathEl::ClosePath);
        }
        let (corner, radii, center, start_angle) = self.corners[self.idx];
        self.idx += 1;
        if is_sharp(radii) {
            let el = if self.started {
                PathEl::LineTo(corner)
            } else {
                self.started = true;
                PathEl::MoveTo(corner)
            };
            return Some(el);
        }
        let arc = KurboArc::new(center, radii, start_angle, FRAC_PI_2, 0.0);
        let start = Point::new(
            center.x + radii.x * start_angle.cos(),
            center.y + radii.y * start_angle.sin(),
        );
        self.arc_iter = Some(arc.append_iter(self.tolerance));
        let el = if self.started {
            PathEl::LineTo(start)
        } else {
            self.started = true;
            PathEl::MoveTo(start)
        };
        Some(el)
    }
}

#[derive(Clone, Debug)]
pub(crate) struct BoxShadowGeometry {
    pub(crate) shadow: NonUniformRoundedRect,
    pub(crate) area: BezPath,
    pub(crate) box_shape: NonUniformRoundedRect,
    pub(crate) std_dev: f64,
    pub(crate) kind: BoxShadowKind,
}

impl BoxShadowGeometry {
    pub(crate) fn new(
        box_shape: &NonUniformRoundedRect,
        offset: Vec2,
        spread: f64,
        std_dev: f64,
        kind: BoxShadowKind,
    ) -> Self {
        let std_dev = std_dev.max(0.0);
        let mut shadow = match kind {
            BoxShadowKind::Outset | BoxShadowKind::OutsetUnclipped => box_shape.spread(spread),
            BoxShadowKind::Inset => box_shape.spread(-spread),
        };
        shadow.rect = shadow.rect + offset;
        let area = match kind {
            BoxShadowKind::Outset | BoxShadowKind::OutsetUnclipped => {
                let extent = shadow.rect.inflate(3.0 * std_dev, 3.0 * std_dev);
                if kind == BoxShadowKind::Outset && extent.overlaps(box_shape.rect) {
                    let mut area = extent.union(box_shape.rect).to_path(FLATTEN_TOLERANCE);
                    area.extend(box_shape.to_path(FLATTEN_TOLERANCE).reverse_subpaths());
                    area
                } else {
                    extent.to_path(FLATTEN_TOLERANCE)
                }
            }
            BoxShadowKind::Inset => box_shape.to_path(FLATTEN_TOLERANCE),
        };
        Self {
            shadow,
            area,
            box_shape: *box_shape,
            std_dev,
            kind,
        }
    }

    pub(crate) fn is_inset(&self) -> bool {
        self.kind == BoxShadowKind::Inset
    }

    pub(crate) fn needs_clip(&self) -> bool {
        self.kind != BoxShadowKind::OutsetUnclipped
    }

    pub(crate) fn unblurred_path(&self) -> BezPath {
        if self.is_inset() {
            let mut path = self
                .box_shape
                .rect
                .union(self.shadow.rect)
                .to_path(FLATTEN_TOLERANCE);
            path.extend(self.shadow.to_path(FLATTEN_TOLERANCE).reverse_subpaths());
            path
        } else {
            self.shadow.to_path(FLATTEN_TOLERANCE)
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum EdgeMode {
    #[default]
    None,
    Duplicate,
    Wrap,
}

#[derive(Clone, Debug)]
pub struct SvgFilterRef {
    pub hash: u64,
    pub filter: Arc<usvg::filter::Filter>,
    pub expansion: Rect,
    pub scale: f64,
}

impl PartialEq for SvgFilterRef {
    fn eq(&self, other: &Self) -> bool {
        self.hash == other.hash
            && self.expansion == other.expansion
            && self.scale.to_bits() == other.scale.to_bits()
    }
}

// https://drafts.fxtf.org/filter-effects-1/#FilterProperty
#[derive(Clone, Debug, PartialEq)]
pub enum FilterEffect {
    Blur {
        std_deviation_x: f32,
        std_deviation_y: f32,
        edge_mode: EdgeMode,
    },
    DropShadow {
        dx: f32,
        dy: f32,
        std_deviation: f32,
        color: Color,
        edge_mode: EdgeMode,
    },
    Offset {
        dx: f32,
        dy: f32,
    },
    ColorMatrix([f32; 20]),
    Flood(Color),
    Svg(SvgFilterRef),
}

impl FilterEffect {
    #[must_use]
    pub const fn blur(std_deviation: f32) -> Self {
        Self::blur_with_edge_mode(std_deviation, EdgeMode::None)
    }

    #[must_use]
    pub const fn blur_with_edge_mode(std_deviation: f32, edge_mode: EdgeMode) -> Self {
        Self::Blur {
            std_deviation_x: std_deviation,
            std_deviation_y: std_deviation,
            edge_mode,
        }
    }

    #[must_use]
    pub const fn drop_shadow(dx: f32, dy: f32, std_deviation: f32, color: Color) -> Self {
        Self::DropShadow {
            dx,
            dy,
            std_deviation,
            color,
            edge_mode: EdgeMode::None,
        }
    }

    // https://drafts.fxtf.org/filter-effects-1/#brightnessEquivalent
    #[must_use]
    pub fn brightness(amount: f32) -> Self {
        let a = amount.max(0.0);
        Self::ColorMatrix([
            a, 0.0, 0.0, 0.0, 0.0, 0.0, a, 0.0, 0.0, 0.0, 0.0, 0.0, a, 0.0, 0.0, 0.0, 0.0, 0.0,
            1.0, 0.0,
        ])
    }

    // https://drafts.fxtf.org/filter-effects-1/#contrastEquivalent
    #[must_use]
    pub fn contrast(amount: f32) -> Self {
        let a = amount.max(0.0);
        let intercept = 0.5 - 0.5 * a;
        Self::ColorMatrix([
            a, 0.0, 0.0, 0.0, intercept, 0.0, a, 0.0, 0.0, intercept, 0.0, 0.0, a, 0.0, intercept,
            0.0, 0.0, 0.0, 1.0, 0.0,
        ])
    }

    // https://drafts.fxtf.org/filter-effects-1/#grayscaleEquivalent
    #[must_use]
    pub fn grayscale(amount: f32) -> Self {
        let a = amount.clamp(0.0, 1.0);
        let inv = 1.0 - a;
        Self::ColorMatrix([
            0.2126 + 0.7874 * inv,
            0.7152 - 0.7152 * inv,
            0.0722 - 0.0722 * inv,
            0.0,
            0.0,
            0.2126 - 0.2126 * inv,
            0.7152 + 0.2848 * inv,
            0.0722 - 0.0722 * inv,
            0.0,
            0.0,
            0.2126 - 0.2126 * inv,
            0.7152 - 0.7152 * inv,
            0.0722 + 0.9278 * inv,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
            0.0,
        ])
    }

    // https://drafts.fxtf.org/filter-effects-1/#huerotateEquivalent
    #[must_use]
    pub fn hue_rotate(radians: f32) -> Self {
        let (sin, cos) = radians.sin_cos();
        Self::ColorMatrix([
            0.213 + cos * 0.787 - sin * 0.213,
            0.715 - cos * 0.715 - sin * 0.715,
            0.072 - cos * 0.072 + sin * 0.928,
            0.0,
            0.0,
            0.213 - cos * 0.213 + sin * 0.143,
            0.715 + cos * 0.285 + sin * 0.140,
            0.072 - cos * 0.072 - sin * 0.283,
            0.0,
            0.0,
            0.213 - cos * 0.213 - sin * 0.787,
            0.715 - cos * 0.715 + sin * 0.715,
            0.072 + cos * 0.928 + sin * 0.072,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
            0.0,
        ])
    }

    // https://drafts.fxtf.org/filter-effects-1/#invertEquivalent
    #[must_use]
    pub fn invert(amount: f32) -> Self {
        let a = amount.clamp(0.0, 1.0);
        let slope = 1.0 - 2.0 * a;
        Self::ColorMatrix([
            slope, 0.0, 0.0, 0.0, a, 0.0, slope, 0.0, 0.0, a, 0.0, 0.0, slope, 0.0, a, 0.0, 0.0,
            0.0, 1.0, 0.0,
        ])
    }

    // https://drafts.fxtf.org/filter-effects-1/#opacityEquivalent
    #[must_use]
    pub fn opacity(amount: f32) -> Self {
        let a = amount.clamp(0.0, 1.0);
        Self::ColorMatrix([
            1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0,
            0.0, a, 0.0,
        ])
    }

    // https://drafts.fxtf.org/filter-effects-1/#saturateEquivalent
    #[must_use]
    pub fn saturate(amount: f32) -> Self {
        let s = amount.max(0.0);
        Self::ColorMatrix([
            0.213 + 0.787 * s,
            0.715 - 0.715 * s,
            0.072 - 0.072 * s,
            0.0,
            0.0,
            0.213 - 0.213 * s,
            0.715 + 0.285 * s,
            0.072 - 0.072 * s,
            0.0,
            0.0,
            0.213 - 0.213 * s,
            0.715 - 0.715 * s,
            0.072 + 0.928 * s,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
            0.0,
        ])
    }

    // https://drafts.fxtf.org/filter-effects-1/#sepiaEquivalent
    #[must_use]
    pub fn sepia(amount: f32) -> Self {
        let a = amount.clamp(0.0, 1.0);
        let inv = 1.0 - a;
        Self::ColorMatrix([
            0.393 + 0.607 * inv,
            0.769 - 0.769 * inv,
            0.189 - 0.189 * inv,
            0.0,
            0.0,
            0.349 - 0.349 * inv,
            0.686 + 0.314 * inv,
            0.168 - 0.168 * inv,
            0.0,
            0.0,
            0.272 - 0.272 * inv,
            0.534 - 0.534 * inv,
            0.131 + 0.869 * inv,
            0.0,
            0.0,
            0.0,
            0.0,
            0.0,
            1.0,
            0.0,
        ])
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Filter {
    pub effects: SmallVec<[FilterEffect; 2]>,
    pub region: Rect,
}

impl Filter {
    #[must_use]
    pub fn single(effect: FilterEffect, region: Rect) -> Self {
        let mut effects = SmallVec::new();
        effects.push(effect);
        Self { effects, region }
    }

    #[must_use]
    pub fn linear_list(effects: impl IntoIterator<Item = FilterEffect>, region: Rect) -> Self {
        Self {
            effects: effects.into_iter().collect(),
            region,
        }
    }

    #[must_use]
    pub fn expansion_rect(&self) -> Rect {
        let mut x0 = 0.0_f64;
        let mut y0 = 0.0_f64;
        let mut x1 = 0.0_f64;
        let mut y1 = 0.0_f64;
        for effect in &self.effects {
            match effect {
                FilterEffect::Blur {
                    std_deviation_x,
                    std_deviation_y,
                    ..
                } => {
                    let rx = f64::from(std_deviation_x.max(0.0)) * 3.0;
                    let ry = f64::from(std_deviation_y.max(0.0)) * 3.0;
                    x0 -= rx;
                    y0 -= ry;
                    x1 += rx;
                    y1 += ry;
                }
                FilterEffect::DropShadow {
                    dx,
                    dy,
                    std_deviation,
                    ..
                } => {
                    let r = f64::from(std_deviation.max(0.0)) * 3.0;
                    let dx = f64::from(*dx);
                    let dy = f64::from(*dy);
                    x0 = x0.min(x0 + dx - r);
                    y0 = y0.min(y0 + dy - r);
                    x1 = x1.max(x1 + dx + r);
                    y1 = y1.max(y1 + dy + r);
                }
                FilterEffect::Offset { dx, dy } => {
                    let dx = f64::from(*dx);
                    let dy = f64::from(*dy);
                    x0 = x0.min(x0 + dx);
                    y0 = y0.min(y0 + dy);
                    x1 = x1.max(x1 + dx);
                    y1 = y1.max(y1 + dy);
                }
                FilterEffect::ColorMatrix(_) | FilterEffect::Flood(_) => {}
                FilterEffect::Svg(svg) => {
                    x0 = x0.min(x0 + svg.expansion.x0);
                    y0 = y0.min(y0 + svg.expansion.y0);
                    x1 = x1.max(x1 + svg.expansion.x1);
                    y1 = y1.max(y1 + svg.expansion.y1);
                }
            }
        }
        Rect::new(x0, y0, x1, y1)
    }

    #[must_use]
    pub(crate) fn pixel_padding(&self, transform: Affine) -> (f64, f64, f64, f64) {
        let [a, b, c, d, _, _] = transform.as_coeffs();
        let sx = a.hypot(b).max(1.0);
        let sy = c.hypot(d).max(1.0);
        let exp = self.expansion_rect();
        (
            (-exp.x0).max(0.0) * sx,
            (-exp.y0).max(0.0) * sy,
            exp.x1.max(0.0) * sx,
            exp.y1.max(0.0) * sy,
        )
    }
}

static NEXT_PATTERN_ID: AtomicU64 = AtomicU64::new(1);

#[derive(Clone, Debug)]
pub struct Pattern {
    id: u64,
    scene: Arc<Scene>,
    tile: Rect,
}

impl Pattern {
    #[must_use]
    pub fn new(scene: Scene, tile: Rect) -> Self {
        Self {
            id: NEXT_PATTERN_ID.fetch_add(1, Ordering::Relaxed),
            scene: Arc::new(scene),
            tile,
        }
    }

    #[must_use]
    pub const fn id(&self) -> u64 {
        self.id
    }

    #[must_use]
    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    #[must_use]
    pub const fn tile(&self) -> Rect {
        self.tile
    }
}

#[derive(Clone, Debug)]
pub enum Paint {
    Solid(Color),
    Gradient(Gradient),
    Image(ImageBrush),
    Pattern(Pattern),
}

impl Paint {
    #[must_use]
    pub fn as_ref(&self) -> PaintRef<'_> {
        match self {
            Self::Solid(color) => PaintRef::Solid(*color),
            Self::Gradient(gradient) => PaintRef::Gradient(gradient),
            Self::Image(image) => PaintRef::Image(image.as_ref()),
            Self::Pattern(pattern) => PaintRef::Pattern(pattern),
        }
    }
}

impl From<Color> for Paint {
    fn from(color: Color) -> Self {
        Self::Solid(color)
    }
}

#[derive(Clone, Copy, Debug)]
pub enum PaintRef<'a> {
    Solid(Color),
    Gradient(&'a Gradient),
    Image(ImageBrushRef<'a>),
    Pattern(&'a Pattern),
}

impl PaintRef<'_> {
    #[must_use]
    pub fn to_owned(self) -> Paint {
        match self {
            Self::Solid(color) => Paint::Solid(color),
            Self::Gradient(gradient) => Paint::Gradient(gradient.clone()),
            Self::Image(image) => Paint::Image(image.to_owned()),
            Self::Pattern(pattern) => Paint::Pattern(pattern.clone()),
        }
    }
}

impl From<Color> for PaintRef<'_> {
    fn from(color: Color) -> Self {
        Self::Solid(color)
    }
}

impl<'a> From<&'a Gradient> for PaintRef<'a> {
    fn from(gradient: &'a Gradient) -> Self {
        Self::Gradient(gradient)
    }
}

impl<'a> From<ImageBrushRef<'a>> for PaintRef<'a> {
    fn from(image: ImageBrushRef<'a>) -> Self {
        Self::Image(image)
    }
}

impl<'a> From<&'a Paint> for PaintRef<'a> {
    fn from(paint: &'a Paint) -> Self {
        paint.as_ref()
    }
}

#[derive(Clone, Debug)]
pub enum PaintShape {
    Rect(Rect),
    RoundedRect(RoundedRect),
    NonUniformRoundedRect(NonUniformRoundedRect),
    BezPath(BezPath),
}

impl PaintShape {
    #[must_use]
    pub fn from_shape(shape: &impl Shape) -> Self {
        if let Some(rect) = shape.as_rect() {
            Self::Rect(rect)
        } else if let Some(rounded) = shape.as_rounded_rect() {
            Self::RoundedRect(rounded)
        } else {
            Self::BezPath(shape.to_path(FLATTEN_TOLERANCE))
        }
    }

    #[must_use]
    pub fn bounding_box(&self) -> Rect {
        match self {
            Self::Rect(rect) => *rect,
            Self::RoundedRect(rounded) => rounded.rect(),
            Self::NonUniformRoundedRect(rounded) => rounded.rect,
            Self::BezPath(path) => path.bounding_box(),
        }
    }

    #[must_use]
    pub fn as_rect(&self) -> Option<Rect> {
        match self {
            Self::Rect(rect) => Some(*rect),
            Self::RoundedRect(rounded) => rounded.as_rect(),
            Self::NonUniformRoundedRect(rounded) => rounded.as_rect(),
            Self::BezPath(_) => None,
        }
    }

    #[must_use]
    pub fn to_bez_path(&self) -> BezPath {
        match self {
            Self::Rect(rect) => rect.to_path(FLATTEN_TOLERANCE),
            Self::RoundedRect(rounded) => rounded.to_path(FLATTEN_TOLERANCE),
            Self::NonUniformRoundedRect(rounded) => rounded.to_path(FLATTEN_TOLERANCE),
            Self::BezPath(path) => path.clone(),
        }
    }
}

#[derive(Clone, Debug)]
pub enum GlyphStyle {
    Fill(Fill),
    Stroke(Stroke),
}

#[derive(Clone, Debug)]
pub enum Command {
    PushLayer {
        fill: Fill,
        blend: BlendMode,
        alpha: f32,
        transform: Affine,
        clip: PaintShape,
        filter: Option<Arc<Filter>>,
        backdrop_filter: Option<Arc<Filter>>,
    },
    PushClipLayer {
        fill: Fill,
        transform: Affine,
        clip: PaintShape,
    },
    PushMaskLayer {
        fill: Fill,
        mode: MaskMode,
        transform: Affine,
        clip: PaintShape,
    },
    PopLayer,
    Fill {
        style: Fill,
        transform: Affine,
        brush: Paint,
        brush_transform: Option<Affine>,
        shape: PaintShape,
        anti_aliasing: AntiAliasing,
    },
    Stroke {
        style: Stroke,
        transform: Affine,
        brush: Paint,
        brush_transform: Option<Affine>,
        shape: PaintShape,
        anti_aliasing: AntiAliasing,
    },
    GlyphRun {
        font: FontData,
        font_size: f32,
        pixel_snap: GlyphPixelSnap,
        normalized_coords: SmallVec<[i16; 8]>,
        embolden: Vec2,
        style: GlyphStyle,
        brush: Paint,
        brush_alpha: f32,
        transform: Affine,
        glyph_transform: Option<Affine>,
        glyphs: Vec<Glyph>,
        anti_aliasing: AntiAliasing,
    },
    BoxShadow {
        transform: Affine,
        box_shape: NonUniformRoundedRect,
        offset: Vec2,
        spread: f64,
        std_dev: f64,
        color: Color,
        kind: BoxShadowKind,
    },
}

#[derive(Clone, Debug)]
enum DeferredLayer {
    Flushed,
    Pending(Box<Command>),
}

#[derive(Clone, Debug, Default)]
pub struct Scene {
    commands: Vec<Command>,
    layers: Vec<DeferredLayer>,
    skipped: u32,
}

impl Scene {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.commands.clear();
        self.layers.clear();
        self.skipped = 0;
    }

    #[must_use]
    pub fn commands(&self) -> &[Command] {
        &self.commands
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    fn flush_pending(&mut self) {
        for layer in &mut self.layers {
            if let DeferredLayer::Pending(command) =
                std::mem::replace(layer, DeferredLayer::Flushed)
            {
                self.commands.push(*command);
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

    pub fn append(&mut self, other: &Self, transform: Affine) {
        if other.commands.is_empty() || !self.begin_draw() {
            return;
        }
        self.commands.reserve(other.commands.len());
        for command in &other.commands {
            self.commands.push(shift_command(command, transform));
        }
    }
}

#[expect(
    clippy::too_many_lines,
    reason = "exhaustive per-variant command transform composition"
)]
fn shift_command(command: &Command, transform: Affine) -> Command {
    match command {
        Command::PushLayer {
            fill,
            blend,
            alpha,
            transform: t,
            clip,
            filter,
            backdrop_filter,
        } => Command::PushLayer {
            fill: *fill,
            blend: *blend,
            alpha: *alpha,
            transform: transform * *t,
            clip: clip.clone(),
            filter: filter.clone(),
            backdrop_filter: backdrop_filter.clone(),
        },
        Command::PushClipLayer {
            fill,
            transform: t,
            clip,
        } => Command::PushClipLayer {
            fill: *fill,
            transform: transform * *t,
            clip: clip.clone(),
        },
        Command::PushMaskLayer {
            fill,
            mode,
            transform: t,
            clip,
        } => Command::PushMaskLayer {
            fill: *fill,
            mode: *mode,
            transform: transform * *t,
            clip: clip.clone(),
        },
        Command::PopLayer => Command::PopLayer,
        Command::Fill {
            style,
            transform: t,
            brush,
            brush_transform,
            shape,
            anti_aliasing,
        } => Command::Fill {
            style: *style,
            transform: transform * *t,
            brush: brush.clone(),
            brush_transform: *brush_transform,
            shape: shape.clone(),
            anti_aliasing: *anti_aliasing,
        },
        Command::Stroke {
            style,
            transform: t,
            brush,
            brush_transform,
            shape,
            anti_aliasing,
        } => Command::Stroke {
            style: style.clone(),
            transform: transform * *t,
            brush: brush.clone(),
            brush_transform: *brush_transform,
            shape: shape.clone(),
            anti_aliasing: *anti_aliasing,
        },
        Command::GlyphRun {
            font,
            font_size,
            pixel_snap,
            normalized_coords,
            embolden,
            style,
            brush,
            brush_alpha,
            transform: t,
            glyph_transform,
            glyphs,
            anti_aliasing,
        } => Command::GlyphRun {
            font: font.clone(),
            font_size: *font_size,
            pixel_snap: *pixel_snap,
            normalized_coords: normalized_coords.clone(),
            embolden: *embolden,
            style: style.clone(),
            brush: brush.clone(),
            brush_alpha: *brush_alpha,
            transform: transform * *t,
            glyph_transform: *glyph_transform,
            glyphs: glyphs.clone(),
            anti_aliasing: *anti_aliasing,
        },
        Command::BoxShadow {
            transform: t,
            box_shape,
            offset,
            spread,
            std_dev,
            color,
            kind,
        } => Command::BoxShadow {
            transform: transform * *t,
            box_shape: *box_shape,
            offset: *offset,
            spread: *spread,
            std_dev: *std_dev,
            color: *color,
            kind: *kind,
        },
    }
}

pub trait PaintScene {
    #[expect(clippy::too_many_arguments, reason = "CSS compositing layer state")]
    fn push_layer(
        &mut self,
        fill: Fill,
        blend: impl Into<BlendMode>,
        alpha: f32,
        transform: Affine,
        clip: &impl Shape,
        filter: Option<Arc<Filter>>,
        backdrop_filter: Option<Arc<Filter>>,
    );

    fn push_clip_layer(&mut self, fill: Fill, transform: Affine, clip: &impl Shape);

    fn push_mask_layer(&mut self, fill: Fill, mode: MaskMode, transform: Affine, clip: &impl Shape);

    fn pop_layer(&mut self);

    fn stroke<'a>(
        &mut self,
        style: &Stroke,
        transform: Affine,
        brush: impl Into<PaintRef<'a>>,
        brush_transform: Option<Affine>,
        shape: &impl Shape,
        anti_aliasing: AntiAliasing,
    );

    fn fill<'a>(
        &mut self,
        style: Fill,
        transform: Affine,
        brush: impl Into<PaintRef<'a>>,
        brush_transform: Option<Affine>,
        shape: &impl Shape,
        anti_aliasing: AntiAliasing,
    );

    #[expect(clippy::too_many_arguments, reason = "glyph run paint parameters")]
    fn draw_glyphs<'a>(
        &mut self,
        font: &'a FontData,
        font_size: f32,
        pixel_snap: GlyphPixelSnap,
        normalized_coords: &'a [i16],
        embolden: Vec2,
        style: impl Into<StyleRef<'a>>,
        brush: impl Into<PaintRef<'a>>,
        brush_alpha: f32,
        transform: Affine,
        glyph_transform: Option<Affine>,
        glyphs: impl Iterator<Item = Glyph> + Clone,
        anti_aliasing: AntiAliasing,
    );

    #[expect(clippy::too_many_arguments, reason = "CSS box-shadow parameters")]
    fn draw_box_shadow(
        &mut self,
        transform: Affine,
        box_shape: &NonUniformRoundedRect,
        offset: Vec2,
        spread: f64,
        std_dev: f64,
        color: Color,
        kind: BoxShadowKind,
    );

    fn draw_image(&mut self, image: ImageBrushRef<'_>, transform: Affine) {
        let rect = Rect::new(
            0.0,
            0.0,
            f64::from(image.image.width),
            f64::from(image.image.height),
        );
        self.fill(
            Fill::NonZero,
            transform,
            image,
            None,
            &rect,
            AntiAliasing::Enabled,
        );
    }

    fn append_scene(&mut self, scene: &Scene, transform: Affine);
}

impl PaintScene for Scene {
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
        let command = Command::PushLayer {
            fill,
            blend: blend.into(),
            alpha,
            transform,
            clip: PaintShape::from_shape(clip),
            filter: filter.clone(),
            backdrop_filter: backdrop_filter.clone(),
        };
        if filter.is_some() || backdrop_filter.is_some() {
            self.flush_pending();
            self.commands.push(command);
            self.layers.push(DeferredLayer::Flushed);
            return;
        }
        self.layers.push(DeferredLayer::Pending(Box::new(command)));
    }

    fn push_clip_layer(&mut self, fill: Fill, transform: Affine, clip: &impl Shape) {
        if self.ignore_layer() {
            return;
        }
        self.layers
            .push(DeferredLayer::Pending(Box::new(Command::PushClipLayer {
                fill,
                transform,
                clip: PaintShape::from_shape(clip),
            })));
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
        if matches!(self.layers.last(), Some(DeferredLayer::Pending(_))) {
            self.skipped = 1;
            return;
        }
        self.commands.push(Command::PushMaskLayer {
            fill,
            mode,
            transform,
            clip: PaintShape::from_shape(clip),
        });
        self.layers.push(DeferredLayer::Flushed);
    }

    fn pop_layer(&mut self) {
        if self.skipped > 0 {
            self.skipped -= 1;
            return;
        }
        match self.layers.pop() {
            Some(DeferredLayer::Flushed) => self.commands.push(Command::PopLayer),
            Some(DeferredLayer::Pending(_)) | None => {}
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
        self.commands.push(Command::Stroke {
            style: style.clone(),
            transform,
            brush: brush.into().to_owned(),
            brush_transform,
            shape: PaintShape::from_shape(shape),
            anti_aliasing,
        });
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
        self.commands.push(Command::Fill {
            style,
            transform,
            brush: brush.into().to_owned(),
            brush_transform,
            shape: PaintShape::from_shape(shape),
            anti_aliasing,
        });
    }

    fn draw_glyphs<'a>(
        &mut self,
        font: &'a FontData,
        font_size: f32,
        pixel_snap: GlyphPixelSnap,
        normalized_coords: &'a [i16],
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
        let glyphs: Vec<Glyph> = glyphs.collect();
        if glyphs.is_empty() {
            return;
        }
        let style = match style.into() {
            StyleRef::Fill(fill) => GlyphStyle::Fill(fill),
            StyleRef::Stroke(stroke) => GlyphStyle::Stroke(stroke.clone()),
        };
        self.commands.push(Command::GlyphRun {
            font: font.clone(),
            font_size,
            pixel_snap,
            normalized_coords: normalized_coords.into(),
            embolden,
            style,
            brush: brush.into().to_owned(),
            brush_alpha,
            transform,
            glyph_transform,
            glyphs,
            anti_aliasing,
        });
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
        self.commands.push(Command::BoxShadow {
            transform,
            box_shape: *box_shape,
            offset,
            spread,
            std_dev,
            color,
            kind,
        });
    }

    fn append_scene(&mut self, scene: &Scene, transform: Affine) {
        self.append(scene, transform);
    }
}
