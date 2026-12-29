use kurbo::{Affine, Rect};
use smallvec::SmallVec;

use crate::raster::damage::{BinnedScene, TILE_H, TILE_W, for_each_tile, rects_intersect};
use crate::scene::{Command, GlyphStyle, Paint, PaintShape, Scene};

pub(crate) fn plan_scroll(
    prev_scene: &Scene,
    prev_binned: &BinnedScene,
    new_scene: &Scene,
    new_binned: &BinnedScene,
    dirty: &mut [bool],
    dx: i32,
    dy: i32,
) -> Vec<bool> {
    let cols = new_binned.cols;
    let rows = new_binned.rows;
    let tile_count = (cols as usize) * (rows as usize);
    let mut scroll_clean = vec![false; tile_count];
    if dx == 0 && dy == 0 {
        return scroll_clean;
    }
    let width = new_binned.width;
    let height = new_binned.height;
    if dx.unsigned_abs() >= width || dy.unsigned_abs() >= height {
        return scroll_clean;
    }
    if !new_binned.backdrop_regions.is_empty() || !prev_binned.backdrop_regions.is_empty() {
        return scroll_clean;
    }

    let prev_cmds = prev_scene.commands();
    let new_cmds = new_scene.commands();
    let shift = Affine::translate((f64::from(dx), f64::from(dy)));
    let mut src_list: Vec<u32> = Vec::new();

    for ty in 0..rows {
        let dst_top = ty * TILE_H;
        let dst_bottom = (dst_top + TILE_H).min(height);
        let src_top = i64::from(dst_top) - i64::from(dy);
        let src_bottom = i64::from(dst_bottom) - i64::from(dy);
        if src_top < 0 || src_bottom > i64::from(height) {
            continue;
        }
        for tx in 0..cols {
            let t = (ty as usize) * (cols as usize) + (tx as usize);
            if !dirty[t] || new_binned.tile_complex[t] {
                continue;
            }
            let dst_left = tx * TILE_W;
            let dst_right = (dst_left + TILE_W).min(width);
            let src_left = i64::from(dst_left) - i64::from(dx);
            let src_right = i64::from(dst_right) - i64::from(dx);
            if src_left < 0 || src_right > i64::from(width) {
                continue;
            }
            #[expect(
                clippy::cast_precision_loss,
                reason = "bounded viewport pixel coordinates"
            )]
            let src_rect = Rect::new(
                src_left as f64,
                src_top as f64,
                src_right as f64,
                src_bottom as f64,
            );
            let dst_rect = Rect::new(
                f64::from(dst_left),
                f64::from(dst_top),
                f64::from(dst_right),
                f64::from(dst_bottom),
            );

            src_list.clear();
            let mut src_complex = false;
            for_each_tile(src_rect, prev_binned.cols, prev_binned.rows, |st| {
                if prev_binned.tile_complex[st] {
                    src_complex = true;
                }
                src_list.extend_from_slice(prev_binned.tile_commands(st));
            });
            if src_complex {
                continue;
            }
            src_list.sort_unstable();
            src_list.dedup();
            src_list.retain(|&idx| rects_intersect(prev_binned.cmd_bboxes[idx as usize], src_rect));

            let dst_list = new_binned.tile_commands(t);
            if src_list.len() != dst_list.len() {
                continue;
            }
            let all_match = src_list
                .iter()
                .zip(dst_list.iter())
                .all(|(&old_i, &new_i)| {
                    let old_cmd = &prev_cmds[old_i as usize];
                    let new_cmd = &new_cmds[new_i as usize];
                    commands_match_shifted(old_cmd, new_cmd, shift, src_rect, dst_rect)
                });
            if all_match {
                scroll_clean[t] = true;
                dirty[t] = false;
            }
        }
    }
    scroll_clean
}

#[derive(Clone, Copy)]
struct CleanSpan {
    dst_b0: usize,
    src_b0: usize,
    len: usize,
}

pub(crate) fn move_tiles(
    pixels: &mut [u8],
    width: u32,
    height: u32,
    cols: u32,
    scroll_clean: &[bool],
    dx: i32,
    dy: i32,
) {
    let tile_rows = height.div_ceil(TILE_H) as usize;
    let row_stride = cols as usize;
    let scan_cols = row_stride.min(width.div_ceil(TILE_W) as usize);
    let mut offs: SmallVec<[u32; 129]> = SmallVec::with_capacity(tile_rows + 1);
    let mut spans: SmallVec<[CleanSpan; 128]> = SmallVec::new();
    offs.push(0);

    for ty in 0..tile_rows {
        let row_start = ty * row_stride;
        let row_clean = &scroll_clean[row_start..row_start + row_stride];
        let mut tx = 0usize;
        while tx < scan_cols {
            if !row_clean[tx] {
                tx += 1;
                continue;
            }
            let start = tx;
            while tx < scan_cols && row_clean[tx] {
                tx += 1;
            }
            let dst_x0 = u32::try_from(start).unwrap_or(0) * TILE_W;
            let dst_x1 = (u32::try_from(tx).unwrap_or(0).saturating_mul(TILE_W)).min(width);
            let Ok(src_x0) = usize::try_from(i64::from(dst_x0) - i64::from(dx)) else {
                continue;
            };
            spans.push(CleanSpan {
                dst_b0: (dst_x0 as usize) * 4,
                src_b0: src_x0 * 4,
                len: ((dst_x1 - dst_x0) as usize) * 4,
            });
        }
        offs.push(u32::try_from(spans.len()).unwrap_or(u32::MAX));
    }

    if spans.is_empty() {
        return;
    }

    let stride = (width as usize) * 4;
    let copy_row = |pixels: &mut [u8], dst_y: u32| {
        let Ok(src_y) = usize::try_from(i64::from(dst_y) - i64::from(dy)) else {
            return;
        };
        let ty = (dst_y / TILE_H) as usize;
        let a = offs[ty] as usize;
        let b = offs[ty + 1] as usize;
        let row_spans = &spans[a..b];
        if row_spans.is_empty() {
            return;
        }
        let dst_row = (dst_y as usize) * stride;
        let src_row = src_y * stride;
        if dy == 0 && dx > 0 {
            for span in row_spans.iter().rev() {
                pixels.copy_within(
                    src_row + span.src_b0..src_row + span.src_b0 + span.len,
                    dst_row + span.dst_b0,
                );
            }
        } else {
            for span in row_spans {
                pixels.copy_within(
                    src_row + span.src_b0..src_row + span.src_b0 + span.len,
                    dst_row + span.dst_b0,
                );
            }
        }
    };

    if dy > 0 {
        for dst_y in (0..height).rev() {
            copy_row(pixels, dst_y);
        }
    } else {
        for dst_y in 0..height {
            copy_row(pixels, dst_y);
        }
    }
}

fn affine_matches_shifted(old: Affine, new: Affine, shift: Affine) -> bool {
    let expected = (shift * old).as_coeffs();
    let actual = new.as_coeffs();
    expected
        .iter()
        .zip(actual.iter())
        .all(|(a, b)| (a - b).abs() <= 1e-4)
}

fn shapes_equal(a: &PaintShape, b: &PaintShape) -> bool {
    match (a, b) {
        (PaintShape::Rect(x), PaintShape::Rect(y)) => x == y,
        (PaintShape::RoundedRect(x), PaintShape::RoundedRect(y)) => x == y,
        (PaintShape::NonUniformRoundedRect(x), PaintShape::NonUniformRoundedRect(y)) => x == y,
        (PaintShape::BezPath(x), PaintShape::BezPath(y)) => x.elements() == y.elements(),
        _ => false,
    }
}

fn paints_equal(a: &Paint, b: &Paint) -> bool {
    match (a, b) {
        (Paint::Solid(x), Paint::Solid(y)) => x == y,
        (Paint::Gradient(x), Paint::Gradient(y)) => x == y,
        (Paint::Image(x), Paint::Image(y)) => {
            x.image.data.id() == y.image.data.id()
                && x.image.width == y.image.width
                && x.image.height == y.image.height
                && x.sampler == y.sampler
        }
        (Paint::Pattern(x), Paint::Pattern(y)) => x.id() == y.id() && x.tile() == y.tile(),
        _ => false,
    }
}

fn solid_fill_covers(transform: Affine, shape: &PaintShape, rect: Rect) -> bool {
    let [a, b, c, d, _, _] = transform.as_coeffs();
    if b != 0.0 || c != 0.0 || a <= 0.0 || d <= 0.0 {
        return false;
    }
    let Some(local) = shape.as_rect() else {
        return false;
    };
    let covered = transform.transform_rect_bbox(local);
    covered.x0 <= rect.x0 && covered.y0 <= rect.y0 && covered.x1 >= rect.x1 && covered.y1 >= rect.y1
}

#[expect(
    clippy::float_cmp,
    clippy::too_many_lines,
    reason = "exact per-variant command equivalence check for scroll reuse"
)]
fn commands_match_shifted(
    old: &Command,
    new: &Command,
    shift: Affine,
    src_rect: Rect,
    dst_rect: Rect,
) -> bool {
    match (old, new) {
        (
            Command::Fill {
                style: s1,
                transform: t1,
                brush: b1,
                brush_transform: bt1,
                shape: sh1,
                anti_aliasing: aa1,
            },
            Command::Fill {
                style: s2,
                transform: t2,
                brush: b2,
                brush_transform: bt2,
                shape: sh2,
                anti_aliasing: aa2,
            },
        ) => {
            if let (Paint::Solid(c1), Paint::Solid(c2)) = (b1, b2)
                && c1 == c2
                && solid_fill_covers(*t1, sh1, src_rect)
                && solid_fill_covers(*t2, sh2, dst_rect)
            {
                return true;
            }
            s1 == s2
                && bt1 == bt2
                && aa1 == aa2
                && affine_matches_shifted(*t1, *t2, shift)
                && paints_equal(b1, b2)
                && shapes_equal(sh1, sh2)
        }
        (
            Command::Stroke {
                style: s1,
                transform: t1,
                brush: b1,
                brush_transform: bt1,
                shape: sh1,
                anti_aliasing: aa1,
            },
            Command::Stroke {
                style: s2,
                transform: t2,
                brush: b2,
                brush_transform: bt2,
                shape: sh2,
                anti_aliasing: aa2,
            },
        ) => {
            s1.width == s2.width
                && s1.join == s2.join
                && s1.miter_limit == s2.miter_limit
                && s1.start_cap == s2.start_cap
                && s1.end_cap == s2.end_cap
                && s1.dash_offset == s2.dash_offset
                && s1.dash_pattern == s2.dash_pattern
                && bt1 == bt2
                && aa1 == aa2
                && affine_matches_shifted(*t1, *t2, shift)
                && paints_equal(b1, b2)
                && shapes_equal(sh1, sh2)
        }
        (
            Command::GlyphRun {
                font: f1,
                font_size: fs1,
                pixel_snap: ps1,
                normalized_coords: nc1,
                embolden: e1,
                style: st1,
                brush: b1,
                brush_alpha: ba1,
                transform: t1,
                glyph_transform: gt1,
                glyphs: g1,
                anti_aliasing: aa1,
            },
            Command::GlyphRun {
                font: f2,
                font_size: fs2,
                pixel_snap: ps2,
                normalized_coords: nc2,
                embolden: e2,
                style: st2,
                brush: b2,
                brush_alpha: ba2,
                transform: t2,
                glyph_transform: gt2,
                glyphs: g2,
                anti_aliasing: aa2,
            },
        ) => {
            f1.data.id() == f2.data.id()
                && f1.index == f2.index
                && fs1 == fs2
                && ps1 == ps2
                && nc1 == nc2
                && e1 == e2
                && ba1 == ba2
                && gt1 == gt2
                && aa1 == aa2
                && g1 == g2
                && match (st1, st2) {
                    (GlyphStyle::Fill(a), GlyphStyle::Fill(b)) => a == b,
                    (GlyphStyle::Stroke(a), GlyphStyle::Stroke(b)) => a.width == b.width,
                    _ => false,
                }
                && affine_matches_shifted(*t1, *t2, shift)
                && paints_equal(b1, b2)
        }
        (
            Command::BoxShadow {
                transform: t1,
                box_shape: bs1,
                offset: o1,
                spread: sp1,
                std_dev: sd1,
                color: c1,
                kind: k1,
            },
            Command::BoxShadow {
                transform: t2,
                box_shape: bs2,
                offset: o2,
                spread: sp2,
                std_dev: sd2,
                color: c2,
                kind: k2,
            },
        ) => {
            bs1 == bs2
                && o1 == o2
                && sp1 == sp2
                && sd1 == sd2
                && c1 == c2
                && k1 == k2
                && affine_matches_shifted(*t1, *t2, shift)
        }
        _ => false,
    }
}
