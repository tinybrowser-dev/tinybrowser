use crate::scene::NonUniformRoundedRect;
use kurbo::{Arc, BezPath, Insets, PathEl, Point, Rect, Shape as _, Vec2};
use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};

use super::non_uniform_radii::NonUniformRoundedRectRadii;
use super::{Corner, CssBoxKind, Direction, Edge, add_insets, get_corner_insets};

#[derive(Debug, Clone)]
pub struct CssBox {
    pub border_box: Rect,
    pub border_width: Insets,
    pub padding_width: Insets,

    pub border_radii: NonUniformRoundedRectRadii,
}

impl CssBox {
    pub fn new(
        border_box: Rect,
        border: Insets,
        padding: Insets,
        mut border_radii: NonUniformRoundedRectRadii,
    ) -> Self {
        if border_radii != NonUniformRoundedRectRadii::default() {
            let top_overlap_factor =
                border_box.width() / (border_radii.top_left.x + border_radii.top_right.x);
            let bottom_overlap_factor =
                border_box.width() / (border_radii.bottom_left.x + border_radii.bottom_right.x);
            let left_overlap_factor =
                border_box.height() / (border_radii.top_left.y + border_radii.bottom_left.y);
            let right_overlap_factor =
                border_box.height() / (border_radii.top_right.y + border_radii.bottom_right.y);

            let min_factor = top_overlap_factor
                .min(bottom_overlap_factor)
                .min(left_overlap_factor)
                .min(right_overlap_factor)
                .min(1.0);
            if min_factor < 1.0 {
                border_radii *= min_factor;
            }
        }

        Self {
            border_box,
            border_width: border,
            padding_width: padding,
            border_radii,
        }
    }

    pub(crate) fn edge_width(&self, edge: Edge) -> f64 {
        match edge {
            Edge::Top => self.border_width.y0,
            Edge::Bottom => self.border_width.y1,
            Edge::Left => self.border_width.x0,
            Edge::Right => self.border_width.x1,
        }
    }

    pub fn padding_box(&self) -> Rect {
        self.border_box - self.border_width
    }

    pub fn content_box(&self) -> Rect {
        self.padding_box() - self.padding_width
    }

    fn rect(&self, kind: CssBoxKind) -> Rect {
        match kind {
            CssBoxKind::BorderBox => self.border_box,
            CssBoxKind::PaddingBox => self.padding_box(),
            CssBoxKind::ContentBox => self.content_box(),
        }
    }

    #[expect(
        clippy::semicolon_if_nothing_returned,
        reason = "existing block formatting"
    )]
    pub fn border_edge_shape(&self, edge: Edge) -> BezPath {
        use Corner::{BottomLeft, BottomRight, TopLeft, TopRight};
        use CssBoxKind::{BorderBox, PaddingBox};
        use Direction::{Anticlockwise, Clockwise};
        use Edge::{Bottom, Left, Right, Top};

        let mut path = BezPath::new();

        let (c0, c1) = match edge {
            Top => (TopLeft, TopRight),
            Right => (TopRight, BottomRight),
            Bottom => (BottomRight, BottomLeft),
            Left => (BottomLeft, TopLeft),
        };

        if self.is_sharp(c0, BorderBox) {
            path.move_to(self.corner(c0, PaddingBox));
            path.line_to(self.corner(c0, BorderBox));
        } else {
            if self.corner_needs_infill(c0) {
                path.insert_arc(self.partial_corner_arc(c0, PaddingBox, edge, Anticlockwise))
            } else {
                path.move_to(self.corner(c0, PaddingBox))
            }
            path.insert_arc(self.partial_corner_arc(c0, BorderBox, edge, Clockwise));
        }

        if self.is_sharp(c1, BorderBox) {
            path.line_to(self.corner(c1, BorderBox));
            path.line_to(self.corner(c1, PaddingBox));
        } else {
            path.insert_arc(self.partial_corner_arc(c1, BorderBox, edge, Clockwise));
            if self.corner_needs_infill(c1) {
                path.insert_arc(self.partial_corner_arc(c1, PaddingBox, edge, Anticlockwise))
            } else {
                path.line_to(self.corner(c1, PaddingBox))
            }
        }

        path
    }

    pub fn has_border_radius(&self) -> bool {
        let r = &self.border_radii;
        [r.top_left, r.top_right, r.bottom_right, r.bottom_left]
            .iter()
            .any(|radius| radius.x > 0.0 || radius.y > 0.0)
    }

    pub fn border_slice(&self, start_frac: f64, end_frac: f64) -> CssBox {
        use Corner::{BottomLeft, BottomRight, TopLeft, TopRight};

        let scale_insets = |frac: f64| Insets {
            x0: self.border_width.x0 * frac,
            y0: self.border_width.y0 * frac,
            x1: self.border_width.x1 * frac,
            y1: self.border_width.y1 * frac,
        };

        let start_insets = scale_insets(start_frac);
        let slice_border = scale_insets(end_frac - start_frac);

        let slice_border_box = self.border_box - start_insets;

        let reduce = |radius: Vec2, corner: Corner| {
            let inset = get_corner_insets(start_insets, corner);
            Vec2 {
                x: (radius.x - inset.x).max(0.0),
                y: (radius.y - inset.y).max(0.0),
            }
        };
        let slice_radii = NonUniformRoundedRectRadii {
            top_left: reduce(self.border_radii.top_left, TopLeft),
            top_right: reduce(self.border_radii.top_right, TopRight),
            bottom_right: reduce(self.border_radii.bottom_right, BottomRight),
            bottom_left: reduce(self.border_radii.bottom_left, BottomLeft),
        };

        CssBox::new(slice_border_box, slice_border, Insets::ZERO, slice_radii)
    }

    pub(crate) fn outline_as_border(&self, width: f64, offset: f64) -> Self {
        let dx = offset.max(-self.border_box.width() / 2.0) + width;
        let dy = offset.max(-self.border_box.height() / 2.0) + width;
        let outer_radius = |r: Vec2| {
            if r.x == 0.0 || r.y == 0.0 {
                Vec2::ZERO
            } else {
                Vec2::new((r.x + dx).max(0.0), (r.y + dy).max(0.0))
            }
        };
        let radii = self.border_radii;
        Self::new(
            self.border_box.inflate(dx, dy),
            Insets::uniform(width),
            Insets::ZERO,
            NonUniformRoundedRectRadii {
                top_left: outer_radius(radii.top_left),
                top_right: outer_radius(radii.top_right),
                bottom_right: outer_radius(radii.bottom_right),
                bottom_left: outer_radius(radii.bottom_left),
            },
        )
    }

    // https://drafts.csswg.org/css-shapes-1/#valdef-shape-box-margin-box
    pub(crate) fn margin_box_path(&self, margin: Insets) -> BezPath {
        let grown = |radius: f64, margin: f64| {
            if radius == 0.0 {
                0.0
            } else if margin <= 0.0 || radius >= margin {
                (radius + margin).max(0.0)
            } else {
                radius + margin * (1.0 + (radius / margin - 1.0).powi(3))
            }
        };
        let radii = self.border_radii;
        let corner =
            |radius: Vec2, x: f64, y: f64| Vec2::new(grown(radius.x, x), grown(radius.y, y));
        Self::new(
            self.border_box + margin,
            Insets::ZERO,
            Insets::ZERO,
            NonUniformRoundedRectRadii {
                top_left: corner(radii.top_left, margin.x0, margin.y0),
                top_right: corner(radii.top_right, margin.x1, margin.y0),
                bottom_right: corner(radii.bottom_right, margin.x1, margin.y1),
                bottom_left: corner(radii.bottom_left, margin.x0, margin.y1),
            },
        )
        .border_box_path()
    }

    pub fn border_box_shape(&self) -> NonUniformRoundedRect {
        self.box_shape(CssBoxKind::BorderBox)
    }

    pub fn padding_box_shape(&self) -> NonUniformRoundedRect {
        self.box_shape(CssBoxKind::PaddingBox)
    }

    pub fn content_box_shape(&self) -> NonUniformRoundedRect {
        self.box_shape(CssBoxKind::ContentBox)
    }

    fn box_shape(&self, kind: CssBoxKind) -> NonUniformRoundedRect {
        use Corner::{BottomLeft, BottomRight, TopLeft, TopRight};
        let rect = self.rect(kind);
        if !self.has_border_radius() {
            return rect.into();
        }
        let radii = |corner| {
            if self.is_sharp(corner, kind) {
                Vec2::ZERO
            } else {
                self.ellipse(corner, kind).1
            }
        };
        NonUniformRoundedRect::new(
            rect,
            crate::scene::NonUniformRoundedRectRadii {
                top_left: radii(TopLeft),
                top_right: radii(TopRight),
                bottom_right: radii(BottomRight),
                bottom_left: radii(BottomLeft),
            },
        )
    }

    pub fn border_box_path(&self) -> BezPath {
        let mut path = BezPath::new();
        self.shape(&mut path, CssBoxKind::BorderBox, Direction::Clockwise);
        path
    }

    pub fn padding_box_path(&self) -> BezPath {
        let mut path = BezPath::new();
        self.shape(&mut path, CssBoxKind::PaddingBox, Direction::Clockwise);
        path
    }

    pub fn content_box_path(&self) -> BezPath {
        let mut path = BezPath::new();
        self.shape(&mut path, CssBoxKind::ContentBox, Direction::Clockwise);
        path
    }

    pub fn text_input_clip_shape(&self) -> NonUniformRoundedRect {
        let content_box = self.content_box();
        let padding_box = self.padding_box();
        Rect::new(
            content_box.x0,
            padding_box.y0,
            content_box.x1,
            padding_box.y1,
        )
        .into()
    }

    fn shape(&self, path: &mut BezPath, line: CssBoxKind, direction: Direction) {
        use Corner::{BottomLeft, BottomRight, TopLeft, TopRight};

        let route = match direction {
            Direction::Clockwise => [TopLeft, TopRight, BottomRight, BottomLeft],
            Direction::Anticlockwise => [TopLeft, BottomLeft, BottomRight, TopRight],
        };

        for corner in route {
            if self.is_sharp(corner, line) {
                path.insert_point(self.corner(corner, line));
            } else {
                path.insert_arc(self.corner_arc(corner, line, direction));
            }
        }
    }

    fn corner(&self, corner: Corner, css_box: CssBoxKind) -> Point {
        let Rect { x0, y0, x1, y1 } = self.rect(css_box);
        match corner {
            Corner::TopLeft => Point { x: x0, y: y0 },
            Corner::TopRight => Point { x: x1, y: y0 },
            Corner::BottomLeft => Point { x: x0, y: y1 },
            Corner::BottomRight => Point { x: x1, y: y1 },
        }
    }

    fn corner_needs_infill(&self, corner: Corner) -> bool {
        match corner {
            Corner::TopLeft => {
                self.border_radii.top_left.x > self.border_width.x0
                    && self.border_radii.top_left.y > self.border_width.y0
            }
            Corner::TopRight => {
                self.border_radii.top_right.x > self.border_width.x1
                    && self.border_radii.top_right.y > self.border_width.y0
            }
            Corner::BottomRight => {
                self.border_radii.bottom_right.x > self.border_width.x1
                    && self.border_radii.bottom_right.y > self.border_width.y1
            }
            Corner::BottomLeft => {
                self.border_radii.bottom_left.x > self.border_width.x0
                    && self.border_radii.bottom_left.y > self.border_width.y1
            }
        }
    }

    fn corner_arc(&self, corner: Corner, css_box: CssBoxKind, direction: Direction) -> Arc {
        let (center, radii) = self.ellipse(corner, css_box);

        let sweep_direction = match direction {
            Direction::Anticlockwise => -1.0,
            Direction::Clockwise => 1.0,
        };

        let offset = match corner {
            Corner::TopLeft => -FRAC_PI_2,
            Corner::TopRight => 0.0,
            Corner::BottomRight => FRAC_PI_2,
            Corner::BottomLeft => PI,
        };

        let offset = match direction {
            Direction::Clockwise => offset,
            Direction::Anticlockwise => offset + FRAC_PI_2,
        };

        Arc::new(
            center,
            radii,
            offset + PI + FRAC_PI_2,
            FRAC_PI_2 * sweep_direction,
            0.0,
        )
    }

    fn partial_corner_arc(
        &self,
        corner: Corner,
        css_box: CssBoxKind,
        edge: Edge,
        direction: Direction,
    ) -> Arc {
        use Corner::{BottomLeft, BottomRight, TopLeft, TopRight};
        use CssBoxKind::{BorderBox, PaddingBox};
        use Edge::{Bottom, Left, Right, Top};

        let (center, radii) = self.ellipse(corner, css_box);

        let theta = self.start_angle(corner, radii);

        let sweep_direction = match direction {
            Direction::Anticlockwise => -1.0,
            Direction::Clockwise => 1.0,
        };

        let offset = match edge {
            Top => 0.0,
            Right => FRAC_PI_2,
            Bottom => PI,
            Left => PI + FRAC_PI_2,
        };

        let theta = match edge {
            Top | Bottom => FRAC_PI_2 - theta,
            Right | Left => theta,
        };

        let start = match (edge, corner, css_box) {
            (Top, TopLeft, PaddingBox)
            | (Top, TopRight, BorderBox)
            | (Right, TopRight, PaddingBox)
            | (Right, BottomRight, BorderBox)
            | (Bottom, BottomRight, PaddingBox)
            | (Bottom, BottomLeft, BorderBox)
            | (Left, BottomLeft, PaddingBox)
            | (Left, TopLeft, BorderBox) => 0.0,

            (Top, TopLeft, BorderBox)
            | (Right, TopRight, BorderBox)
            | (Bottom, BottomRight, BorderBox)
            | (Left, BottomLeft, BorderBox) => -theta,

            (Top, TopRight, PaddingBox)
            | (Right, BottomRight, PaddingBox)
            | (Bottom, BottomLeft, PaddingBox)
            | (Left, TopLeft, PaddingBox) => theta,

            _ => unreachable!("Invalid edge/corner combination"),
        };

        Arc::new(
            center,
            radii,
            start + offset + PI + FRAC_PI_2,
            theta * sweep_direction,
            0.0,
        )
    }

    fn is_sharp(&self, corner: Corner, side: CssBoxKind) -> bool {
        use Corner::{BottomLeft, BottomRight, TopLeft, TopRight};
        use CssBoxKind::{BorderBox, ContentBox, PaddingBox};

        let corner_radii = match corner {
            TopLeft => self.border_radii.top_left,
            TopRight => self.border_radii.top_right,
            BottomLeft => self.border_radii.bottom_left,
            BottomRight => self.border_radii.bottom_right,
        };
        let is_sharp = (corner_radii.x == 0.0) || (corner_radii.y == 0.0);
        if is_sharp {
            return true;
        }

        let css_box: Insets = match side {
            BorderBox => return false,
            PaddingBox => self.border_width,
            ContentBox => add_insets(self.border_width, self.padding_width),
        };
        match corner {
            TopLeft => (corner_radii.x <= css_box.x0) || (corner_radii.y <= css_box.y0),
            TopRight => (corner_radii.x <= css_box.x1) || (corner_radii.y <= css_box.y0),
            BottomLeft => (corner_radii.x <= css_box.x0) || (corner_radii.y <= css_box.y1),
            BottomRight => (corner_radii.x <= css_box.x1) || (corner_radii.y <= css_box.y1),
        }
    }

    fn ellipse(&self, corner: Corner, side: CssBoxKind) -> (Point, Vec2) {
        use Corner::{BottomLeft, BottomRight, TopLeft, TopRight};
        use CssBoxKind::{BorderBox, ContentBox, PaddingBox};
        let CssBox {
            border_box,
            padding_width,
            border_width,
            border_radii,
            ..
        } = self;

        let corner_radii = match corner {
            TopLeft => border_radii.top_left,
            TopRight => border_radii.top_right,
            BottomLeft => border_radii.bottom_left,
            BottomRight => border_radii.bottom_right,
        };

        let center = match corner {
            TopLeft => corner_radii,
            TopRight => Vec2 {
                x: border_box.width() - corner_radii.x,
                y: corner_radii.y,
            },
            BottomLeft => Vec2 {
                x: corner_radii.x,
                y: border_box.height() - corner_radii.y,
            },
            BottomRight => Vec2 {
                x: border_box.width() - corner_radii.x,
                y: border_box.height() - corner_radii.y,
            },
        };

        let radii: Vec2 = match side {
            BorderBox => corner_radii,
            PaddingBox => corner_radii - get_corner_insets(*border_width, corner),
            ContentBox => {
                corner_radii - get_corner_insets(add_insets(*border_width, *padding_width), corner)
            }
        };

        (border_box.origin() + center, radii)
    }

    fn start_angle(&self, corner: Corner, radii: Vec2) -> f64 {
        let corner_insets = get_corner_insets(self.border_width, corner);
        start_angle(corner_insets.y, corner_insets.x, radii)
    }
}

trait BuildBezpath {
    const TOLERANCE: f64;
    fn insert_arc(&mut self, arc: Arc);
    fn insert_point(&mut self, point: Point);
}

impl BuildBezpath for BezPath {
    const TOLERANCE: f64 = 0.1;

    fn insert_arc(&mut self, arc: Arc) {
        let mut elements = arc.path_elements(Self::TOLERANCE);
        match elements.next().unwrap() {
            PathEl::MoveTo(a) if !self.elements().is_empty() => self.push(PathEl::LineTo(a)),
            el => self.push(el),
        }
        self.extend(elements);
    }

    fn insert_point(&mut self, point: Point) {
        if self.elements().is_empty() {
            self.push(PathEl::MoveTo(point));
        } else {
            self.push(PathEl::LineTo(point));
        }
    }
}

#[expect(
    clippy::similar_names,
    reason = "paired axis/edge CSS coordinate names"
)]
fn start_angle(bt_width: f64, br_width: f64, radii: Vec2) -> f64 {
    if bt_width == 0.0 && br_width == 0.0 {
        return FRAC_PI_4;
    }

    let two_over_k = 2.0 * bt_width * radii.x / (br_width * radii.y);
    let s = 1.0 / (1.0 + two_over_k.sqrt());
    s.atan() * 2.0
}
