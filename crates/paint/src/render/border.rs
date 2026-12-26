use anyrender::{AntiAliasing, PaintScene};
use kurbo::{BezPath, Cap, Circle, Insets, Join, PathEl, Point, Rect, Shape as _, Stroke, Vec2};
use layout::CopyStyleGetters;
use peniko::{Color, Fill};
use servo_style::{
    computed_values::border_collapse::T as BorderCollapse,
    values::computed::{BorderStyle, Color as StyloColor, OutlineStyle},
};
use smallvec::SmallVec;

use crate::{
    color::{ToColorColor as _, contrast_ratio},
    kurbo_css::{CssBox, Edge},
    render::{ElementCx, PhysicalTracks},
};

#[expect(
    clippy::many_single_char_names,
    reason = "standard 2D geometry / affine matrix coefficients"
)]
fn darken(color: Color) -> Color {
    let [r, g, b, a] = color.components;
    let v = r.max(g).max(b);
    if v == 0.0 {
        return color;
    }
    let multiplier = ((v - 0.33) / v).max(0.0);
    Color::new([r * multiplier, g * multiplier, b * multiplier, a])
}

#[expect(
    clippy::many_single_char_names,
    reason = "standard 2D geometry / affine matrix coefficients"
)]
fn lighten(color: Color) -> Color {
    let [r, g, b, a] = color.components;
    let v = r.max(g).max(b);
    if v == 0.0 {
        return Color::new([0.33, 0.33, 0.33, a]);
    }
    let multiplier = (v + 0.33).min(1.0) / v;
    Color::new([r * multiplier, g * multiplier, b * multiplier, a])
}

#[expect(
    clippy::items_after_statements,
    reason = "local helper item scoped near its CSS calculation"
)]
fn beveled_edge_color(color: Color, edge: Edge, inset: bool) -> Color {
    let top_or_left = matches!(edge, Edge::Top | Edge::Left);
    let should_darken = top_or_left == inset;

    let dark_color = darken(color);
    if should_darken {
        return dark_color;
    }

    let [r, g, _, _] = color.components;
    if r >= 150.0 / 255.0 || g >= 92.0 / 255.0 {
        return color;
    }

    const MIN_CONTRAST_RATIO: f32 = 1.75;
    if contrast_ratio(color, dark_color) < MIN_CONTRAST_RATIO {
        lighten(color)
    } else {
        color
    }
}

fn grooved_edge_colors(color: Color, edge: Edge, ridge: bool) -> (Color, Color) {
    let outer = beveled_edge_color(color, edge, !ridge);
    let inner = beveled_edge_color(color, edge, ridge);
    (outer, inner)
}

fn dashed_ratios(thickness: f64, scale: f64) -> (f64, f64) {
    if thickness >= 3.0 * scale {
        (2.0, 1.0)
    } else {
        (3.0, 2.0)
    }
}

#[expect(
    clippy::cast_precision_loss,
    reason = "CSS layout/paint metrics convert bounded counts/dimensions to float pixels"
)]
fn sample_points_along_path(path: &BezPath, spacing: f64, count: usize) -> Vec<Point> {
    let mut poly: Vec<Point> = Vec::new();
    kurbo::flatten(path.iter(), 0.1, |el| match el {
        PathEl::MoveTo(p) | PathEl::LineTo(p) => poly.push(p),
        PathEl::ClosePath => {
            if let Some(&first) = poly.first() {
                poly.push(first);
            }
        }
        _ => {}
    });

    let mut points = Vec::with_capacity(count);
    if poly.len() < 2 {
        return points;
    }

    let mut seg = 0;
    let mut seg_start = 0.0;
    let mut seg_len = (poly[1] - poly[0]).hypot();
    for i in 0..count {
        let target = i as f64 * spacing;
        while seg + 2 < poly.len() && target > seg_start + seg_len {
            seg_start += seg_len;
            seg += 1;
            seg_len = (poly[seg + 1] - poly[seg]).hypot();
        }
        let t = if seg_len > 0.0 {
            ((target - seg_start) / seg_len).clamp(0.0, 1.0)
        } else {
            0.0
        };
        points.push(poly[seg].lerp(poly[seg + 1], t));
    }
    points
}

#[derive(Clone, Copy)]
struct BorderSide {
    style: BorderStyle,
    color: Color,
}

impl ElementCx<'_, '_> {
    pub(crate) fn draw_border(&self, scene: &mut impl PaintScene) {
        let border = self.style.get_border();
        let current_color = self.style.clone_color();
        let side = |style: BorderStyle, color: &StyloColor| BorderSide {
            style,
            color: color.resolve_to_absolute(&current_color).as_srgb_color(),
        };
        let sides = [
            side(border.border_top_style, &border.border_top_color),
            side(border.border_right_style, &border.border_right_color),
            side(border.border_bottom_style, &border.border_bottom_color),
            side(border.border_left_style, &border.border_left_color),
        ];
        self.draw_border_frame(scene, &self.frame, sides);
    }

    #[expect(
        clippy::float_cmp,
        clippy::too_many_lines,
        reason = "CSS layout/paint geometry and multi-branch spec rules"
    )]
    fn draw_border_frame(
        &self,
        scene: &mut impl PaintScene,
        frame: &CssBox,
        sides: [BorderSide; 4],
    ) {
        let color = sides[0].color;
        let uniform_solid = sides
            .iter()
            .all(|side| side.style == BorderStyle::Solid && side.color == color);
        if uniform_solid {
            let bw = frame.border_width;
            let uniform_width = bw.x0 == bw.y0 && bw.x0 == bw.x1 && bw.x0 == bw.y1 && bw.x0 > 0.0;
            if uniform_width && color.components[3] > 0.0 {
                let bb = frame.border_box;
                let pb = frame.padding_box();
                let width = (bb.width() - pb.width()) / 2.0;
                let stroke = Stroke::new(width).with_join(Join::Miter);

                if frame.is_uniform_corner_border() {
                    let radii = frame.border_radii;
                    let is_exact = |r: Vec2| r.x == 0.0 || r.x >= width;
                    let stroke_is_exact = is_exact(radii.top_left)
                        && is_exact(radii.top_right)
                        && is_exact(radii.bottom_right)
                        && is_exact(radii.bottom_left);
                    if stroke_is_exact {
                        let half_width = width / 2.0;
                        let centerline_box = bb - Insets::uniform(half_width);
                        let centerline_radius = |r: Vec2| (r.x - half_width).max(0.0);
                        let radii = kurbo::RoundedRectRadii::new(
                            centerline_radius(radii.top_left),
                            centerline_radius(radii.top_right),
                            centerline_radius(radii.bottom_right),
                            centerline_radius(radii.bottom_left),
                        );
                        let rr = kurbo::RoundedRect::from_rect(centerline_box, radii);
                        scene.stroke(
                            &stroke,
                            self.transform,
                            color,
                            None,
                            &rr,
                            AntiAliasing::Enabled,
                        );
                        return;
                    }
                } else if frame.is_elliptical_border() {
                    let rx = (bb.width() + pb.width()) / 4.0;
                    let ry = (bb.height() + pb.height()) / 4.0;
                    let e = kurbo::Ellipse::new(bb.center(), (rx, ry), 0.0);
                    scene.stroke(
                        &stroke,
                        self.transform,
                        color,
                        None,
                        &e,
                        AntiAliasing::Enabled,
                    );
                    return;
                }
            }
        }

        let mut borders: SmallVec<[(Color, BezPath); 8]> = SmallVec::new();

        let edges = [Edge::Top, Edge::Right, Edge::Bottom, Edge::Left];
        for (edge, side) in edges.into_iter().zip(sides) {
            let color = side.color;
            if color.components[3] <= 0.0 {
                continue;
            }

            match side.style {
                BorderStyle::None | BorderStyle::Hidden => {}

                BorderStyle::Dotted => self.draw_dotted_border_edge(scene, frame, edge, color),
                BorderStyle::Dashed => self.draw_dashed_border_edge(scene, frame, edge, color),

                BorderStyle::Double => {
                    let path = if frame.edge_width(edge) < 3.0 * self.scale {
                        frame.border_edge_shape(edge)
                    } else {
                        let mut path = frame.border_slice(0.0, 1.0 / 3.0).border_edge_shape(edge);
                        path.extend(&frame.border_slice(2.0 / 3.0, 1.0).border_edge_shape(edge));
                        path
                    };
                    borders.push((color, path));
                }

                BorderStyle::Inset | BorderStyle::Outset => {
                    let inset = side.style == BorderStyle::Inset;
                    let shade = beveled_edge_color(color, edge, inset);
                    borders.push((shade, frame.border_edge_shape(edge)));
                }

                BorderStyle::Groove | BorderStyle::Ridge => {
                    let ridge = side.style == BorderStyle::Ridge;
                    let (outer, inner) = grooved_edge_colors(color, edge, ridge);
                    borders.push((outer, frame.border_slice(0.0, 0.5).border_edge_shape(edge)));
                    borders.push((inner, frame.border_slice(0.5, 1.0).border_edge_shape(edge)));
                }

                BorderStyle::Solid => {
                    borders.push((color, frame.border_edge_shape(edge)));
                }
            }
        }

        if borders.is_empty() {
            return;
        }

        let mut groups: SmallVec<[(Color, BezPath); 8]> = SmallVec::new();
        for (color, path) in borders {
            match groups.iter_mut().find(|(group, _)| *group == color) {
                Some((_, group_path)) => group_path.extend(&path),
                None => groups.push((color, path)),
            }
        }

        for (color, path) in groups {
            scene.fill(
                Fill::NonZero,
                self.transform,
                color,
                None,
                &path,
                AntiAliasing::Enabled,
            );
        }
    }

    fn draw_dashed_border_edge(
        &self,
        scene: &mut impl PaintScene,
        frame: &CssBox,
        edge: Edge,
        color: Color,
    ) {
        let thickness = frame.edge_width(edge);
        if thickness <= 0.0 {
            return;
        }

        let (dash_ratio, gap_ratio) = dashed_ratios(thickness, self.scale);

        let (centerline, dash, gap) = if frame.has_border_radius() {
            let mut centerline = frame.border_slice(0.0, 0.5).padding_box_path();
            centerline.close_path();
            let perimeter = centerline.perimeter(0.1);
            if perimeter <= 0.0 {
                return;
            }
            let period0 = (dash_ratio + gap_ratio) * thickness;
            let count = (perimeter / period0).round().max(1.0);
            let period = perimeter / count;
            let dash = period * dash_ratio / (dash_ratio + gap_ratio);
            (centerline, dash, period - dash)
        } else {
            let bb = frame.border_box;
            let half = thickness / 2.0;
            let (start, end, length) = match edge {
                Edge::Top => (
                    Point::new(bb.x0, bb.y0 + half),
                    Point::new(bb.x1, bb.y0 + half),
                    bb.width(),
                ),
                Edge::Bottom => (
                    Point::new(bb.x0, bb.y1 - half),
                    Point::new(bb.x1, bb.y1 - half),
                    bb.width(),
                ),
                Edge::Left => (
                    Point::new(bb.x0 + half, bb.y0),
                    Point::new(bb.x0 + half, bb.y1),
                    bb.height(),
                ),
                Edge::Right => (
                    Point::new(bb.x1 - half, bb.y0),
                    Point::new(bb.x1 - half, bb.y1),
                    bb.height(),
                ),
            };
            if length <= 0.0 {
                return;
            }
            let dash0 = dash_ratio * thickness;
            let gap0 = gap_ratio * thickness;
            let count = ((length + gap0) / (dash0 + gap0)).round().max(1.0);
            let r = dash_ratio / gap_ratio;
            let gap = length / (count * r + count - 1.0);

            let mut line = BezPath::new();
            line.move_to(start);
            line.line_to(end);
            (line, r * gap, gap)
        };

        let stroke = Stroke::new(thickness)
            .with_caps(Cap::Butt)
            .with_dashes(0.0, [dash, gap]);
        let clip = frame.border_edge_shape(edge);
        scene.push_clip_layer(Fill::NonZero, self.transform, &clip);
        scene.stroke(
            &stroke,
            self.transform,
            color,
            None,
            &centerline,
            AntiAliasing::Enabled,
        );
        scene.pop_layer();
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_precision_loss,
        clippy::cast_sign_loss,
        reason = "CSS layout/paint geometry and multi-branch spec rules"
    )]
    fn draw_dotted_border_edge(
        &self,
        scene: &mut impl PaintScene,
        frame: &CssBox,
        edge: Edge,
        color: Color,
    ) {
        let thickness = frame.edge_width(edge);
        if thickness <= 0.0 {
            return;
        }
        let radius = thickness / 2.0;

        let mut path = BezPath::new();
        if frame.has_border_radius() {
            let mut centerline = frame.border_slice(0.0, 0.5).padding_box_path();
            centerline.close_path();
            let perimeter = centerline.perimeter(0.1);
            if perimeter <= 0.0 {
                return;
            }
            let count = (perimeter / (2.0 * thickness)).round().max(1.0);
            let spacing = perimeter / count;
            for center in sample_points_along_path(&centerline, spacing, count as usize) {
                path.extend(Circle::new(center, radius).path_elements(0.1));
            }
        } else {
            let bb = frame.border_box;
            let length = match edge {
                Edge::Top | Edge::Bottom => bb.width(),
                Edge::Left | Edge::Right => bb.height(),
            };
            if length <= 0.0 {
                return;
            }
            let dot_center = |along: f64| -> Point {
                match edge {
                    Edge::Top => Point::new(bb.x0 + along, bb.y0 + radius),
                    Edge::Bottom => Point::new(bb.x0 + along, bb.y1 - radius),
                    Edge::Left => Point::new(bb.x0 + radius, bb.y0 + along),
                    Edge::Right => Point::new(bb.x1 - radius, bb.y0 + along),
                }
            };

            let span = length - thickness;
            if span <= 0.0 {
                let center = dot_center(length / 2.0);
                path.extend(Circle::new(center, radius).path_elements(0.1));
            } else {
                let gaps = (span / (2.0 * thickness)).round().max(1.0) as usize;
                let spacing = span / gaps as f64;
                for i in 0..=gaps {
                    let center = dot_center(radius + i as f64 * spacing);
                    path.extend(Circle::new(center, radius).path_elements(0.1));
                }
            }
        }

        let clip = frame.border_edge_shape(edge);
        scene.push_clip_layer(Fill::NonZero, self.transform, &clip);
        scene.fill(
            Fill::NonZero,
            self.transform,
            color,
            None,
            &path,
            AntiAliasing::Enabled,
        );
        scene.pop_layer();
    }

    pub(crate) fn draw_table_borders(&self, scene: &mut impl PaintScene) {
        let Some(table) = self.context.dom.layout().table_root(self.node.id) else {
            return;
        };
        if table.border_collapse != BorderCollapse::Collapse {
            return;
        }

        let Some(grid_info) = &mut *table.computed_grid_info.borrow_mut() else {
            return;
        };
        let Some(border_style) = table.border_style.as_deref() else {
            return;
        };

        let outer_border_style = self.style.get_border();

        let cols = PhysicalTracks::from_tracks(&grid_info.columns);
        let rows = PhysicalTracks::from_tracks(&grid_info.rows);

        let current_color = self.style.clone_color();
        let border_color = border_style
            .border_top_color
            .resolve_to_absolute(&current_color)
            .as_srgb_color();

        if border_color == Color::TRANSPARENT {
            return;
        }

        if border_style.border_top_style.none_or_hidden() {
            return;
        }

        let border_width = table.style.gap.map(|gap| f64::from(gap.into_raw().value()));
        let left = f64::from(cols.origin()) - border_width.width;
        let right = f64::from(cols.origin() + cols.span()) + border_width.width;
        let top = f64::from(rows.origin()) - border_width.height;
        let bottom = f64::from(rows.origin() + rows.span()) + border_width.height;

        let mut fill = |x0: f64, y0: f64, x1: f64, y1: f64| {
            let shape = Rect::new(x0, y0, x1, y1).scale_from_origin(self.scale);
            scene.fill(
                Fill::NonZero,
                self.transform,
                border_color,
                None,
                &shape,
                AntiAliasing::Enabled,
            );
        };

        if outer_border_style.border_top_style != BorderStyle::Hidden {
            fill(left, top, right, top + border_width.height);
        }
        if outer_border_style.border_bottom_style != BorderStyle::Hidden {
            fill(left, bottom - border_width.height, right, bottom);
        }
        for (prev, next) in rows.iter().zip(rows.iter().skip(1)) {
            fill(left, f64::from(prev.end), right, f64::from(next.start));
        }

        for row in rows.iter() {
            let (y0, y1) = (f64::from(row.start), f64::from(row.end));
            if outer_border_style.border_left_style != BorderStyle::Hidden {
                fill(left, y0, left + border_width.width, y1);
            }
            if outer_border_style.border_right_style != BorderStyle::Hidden {
                fill(right - border_width.width, y0, right, y1);
            }
            for (prev, next) in cols.iter().zip(cols.iter().skip(1)) {
                fill(f64::from(prev.end), y0, f64::from(next.start), y1);
            }
        }
    }

    pub(crate) fn draw_outline(&self, scene: &mut impl PaintScene) {
        let outline = self.style.get_outline();
        let OutlineStyle::BorderStyle(style) = outline.outline_style else {
            return;
        };
        if style.none_or_hidden() {
            return;
        }
        let width = outline.outline_width.0.to_f64_px() * self.scale;
        if width <= 0.0 {
            return;
        }

        let current_color = self.style.clone_color();
        let color = outline
            .outline_color
            .resolve_to_absolute(&current_color)
            .as_srgb_color();
        let offset = outline.outline_offset.to_f64_px() * self.scale;
        let frame = self.frame.outline_as_border(width, offset);
        self.draw_border_frame(scene, &frame, [BorderSide { style, color }; 4]);
    }
}
