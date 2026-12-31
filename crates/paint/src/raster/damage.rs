use kurbo::{Affine, Rect};

use crate::scene::{Command, Filter, FilterEffect, GlyphStyle, Paint, PaintShape, Scene};

pub const TILE_W: u32 = 64;
pub const TILE_H: u32 = 32;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl PixelRect {
    #[must_use]
    pub const fn new(x: u32, y: u32, width: u32, height: u32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    #[must_use]
    pub const fn right(self) -> u32 {
        self.x.saturating_add(self.width)
    }

    #[must_use]
    pub const fn bottom(self) -> u32 {
        self.y.saturating_add(self.height)
    }

    #[must_use]
    pub const fn is_empty(self) -> bool {
        self.width == 0 || self.height == 0
    }

    #[must_use]
    pub fn to_rect(self) -> Rect {
        Rect::new(
            f64::from(self.x),
            f64::from(self.y),
            f64::from(self.right()),
            f64::from(self.bottom()),
        )
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct BackdropRegion {
    pub(crate) sample_bbox: Rect,
    pub(crate) draw_bbox: Rect,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct FilterRegion {
    pub(crate) bbox: Rect,
    pub(crate) pad_x: u32,
    pub(crate) pad_y: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct BinnedScene {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) cols: u32,
    pub(crate) rows: u32,
    pub(crate) cmd_bboxes: Vec<Rect>,
    pub(crate) cmd_end: Vec<u32>,
    pub(crate) cmd_has_filter: Vec<bool>,
    pub(crate) tile_hashes: Vec<u64>,
    pub(crate) tile_cmds_offs: Vec<u32>,
    pub(crate) tile_cmds: Vec<u32>,
    pub(crate) tile_complex: Vec<bool>,
    pub(crate) backdrop_regions: Vec<BackdropRegion>,
    pub(crate) filter_regions: Vec<FilterRegion>,
}

struct OpenLayer {
    cmd_idx: usize,
    clip_bbox: Rect,
    filter_pad: (f64, f64, f64, f64),
    backdrop_pad: Option<(f64, f64, f64, f64)>,
    hash: u64,
    content_bbox: Rect,
    has_content: bool,
    is_mask: bool,
    has_filter_or_backdrop: bool,
}

impl BinnedScene {
    #[expect(
        clippy::too_many_lines,
        reason = "single-pass scene bounds, layer scopes, and CSR tile binning"
    )]
    pub(crate) fn build(scene: &Scene, width: u32, height: u32, omit_background: bool) -> Self {
        let cols = width.div_ceil(TILE_W);
        let rows = height.div_ceil(TILE_H);
        let tile_count = (cols as usize).saturating_mul(rows as usize);
        let viewport = Rect::new(0.0, 0.0, f64::from(width), f64::from(height));

        let commands = scene.commands();
        let mut cmd_bboxes = vec![Rect::ZERO; commands.len()];
        let mut cmd_end = vec![0u32; commands.len()];
        let mut cmd_has_filter = vec![false; commands.len()];
        let mut cmd_hashes = vec![0u64; commands.len()];
        let mut backdrop_regions = Vec::new();
        let mut filter_regions = Vec::new();

        let mut stack: Vec<OpenLayer> = Vec::new();
        let mut mask_depth: u32 = 0;

        for (idx, cmd) in commands.iter().enumerate() {
            cmd_hashes[idx] = hash_command(cmd);
            let active_clip = stack.last().map_or(viewport, |l| l.clip_bbox);

            match cmd {
                Command::PushLayer {
                    transform,
                    clip,
                    filter,
                    backdrop_filter,
                    ..
                } => {
                    let local_clip = transform.transform_rect_bbox(clip.bounding_box());
                    let fpad = filter
                        .as_deref()
                        .map_or((0.0, 0.0, 0.0, 0.0), |f| f.pixel_padding(*transform));
                    let bpad = backdrop_filter
                        .as_deref()
                        .map(|f| f.pixel_padding(*transform));
                    let expanded_clip = Rect::new(
                        local_clip.x0 - fpad.0,
                        local_clip.y0 - fpad.1,
                        local_clip.x1 + fpad.2,
                        local_clip.y1 + fpad.3,
                    );
                    let clip_bbox = if filter.is_some() || backdrop_filter.is_some() {
                        active_clip
                    } else {
                        intersect_non_empty(active_clip, expanded_clip)
                    };
                    if let Some(pad) = bpad {
                        let draw_bbox = intersect_non_empty(active_clip, local_clip);
                        if !draw_bbox.is_zero_area() {
                            let sample_bbox = intersect_non_empty(
                                viewport,
                                Rect::new(
                                    draw_bbox.x0 - pad.0,
                                    draw_bbox.y0 - pad.1,
                                    draw_bbox.x1 + pad.2,
                                    draw_bbox.y1 + pad.3,
                                ),
                            );
                            backdrop_regions.push(BackdropRegion {
                                sample_bbox,
                                draw_bbox,
                            });
                            filter_regions.push(FilterRegion {
                                bbox: draw_bbox,
                                pad_x: ceil_u32(pad.0.max(pad.2)),
                                pad_y: ceil_u32(pad.1.max(pad.3)),
                            });
                        }
                    }
                    let has_filter_or_backdrop = filter.is_some() || backdrop_filter.is_some();
                    let initial_bbox = if backdrop_filter.is_some() {
                        intersect_non_empty(active_clip, local_clip)
                    } else {
                        Rect::ZERO
                    };
                    stack.push(OpenLayer {
                        cmd_idx: idx,
                        clip_bbox,
                        filter_pad: fpad,
                        backdrop_pad: bpad,
                        hash: cmd_hashes[idx],
                        content_bbox: initial_bbox,
                        has_content: backdrop_filter.is_some() && !initial_bbox.is_zero_area(),
                        is_mask: false,
                        has_filter_or_backdrop,
                    });
                }
                Command::PushClipLayer {
                    transform, clip, ..
                } => {
                    let local_clip = transform.transform_rect_bbox(clip.bounding_box());
                    let clip_bbox = intersect_non_empty(active_clip, local_clip);
                    stack.push(OpenLayer {
                        cmd_idx: idx,
                        clip_bbox,
                        filter_pad: (0.0, 0.0, 0.0, 0.0),
                        backdrop_pad: None,
                        hash: cmd_hashes[idx],
                        content_bbox: Rect::ZERO,
                        has_content: false,
                        is_mask: false,
                        has_filter_or_backdrop: false,
                    });
                }
                Command::PushMaskLayer {
                    transform, clip, ..
                } => {
                    mask_depth += 1;
                    let local_clip = transform.transform_rect_bbox(clip.bounding_box());
                    let clip_bbox = intersect_non_empty(active_clip, local_clip);
                    stack.push(OpenLayer {
                        cmd_idx: idx,
                        clip_bbox,
                        filter_pad: (0.0, 0.0, 0.0, 0.0),
                        backdrop_pad: None,
                        hash: cmd_hashes[idx],
                        content_bbox: clip_bbox,
                        has_content: !clip_bbox.is_zero_area(),
                        is_mask: true,
                        has_filter_or_backdrop: false,
                    });
                }
                Command::PopLayer => {
                    if let Some(layer) = stack.pop() {
                        if layer.is_mask {
                            mask_depth = mask_depth.saturating_sub(1);
                        }
                        let mut scope = if layer.has_content {
                            let (pl, pt, pr, pb) = layer.filter_pad;
                            let expanded = Rect::new(
                                layer.content_bbox.x0 - pl,
                                layer.content_bbox.y0 - pt,
                                layer.content_bbox.x1 + pr,
                                layer.content_bbox.y1 + pb,
                            );
                            let parent_clip = stack.last().map_or(viewport, |l| l.clip_bbox);
                            intersect_non_empty(parent_clip, expanded)
                        } else {
                            Rect::ZERO
                        };
                        if layer.filter_pad != (0.0, 0.0, 0.0, 0.0) && !scope.is_zero_area() {
                            filter_regions.push(FilterRegion {
                                bbox: scope,
                                pad_x: ceil_u32(layer.filter_pad.0.max(layer.filter_pad.2)),
                                pad_y: ceil_u32(layer.filter_pad.1.max(layer.filter_pad.3)),
                            });
                        }
                        if layer.backdrop_pad.is_some() && !scope.is_zero_area() {
                            let parent_clip = stack.last().map_or(viewport, |l| l.clip_bbox);
                            scope = intersect_non_empty(parent_clip, scope);
                        }
                        cmd_bboxes[layer.cmd_idx] = scope;
                        cmd_end[layer.cmd_idx] = u32::try_from(idx).unwrap_or(u32::MAX);
                        cmd_bboxes[idx] = scope;
                        cmd_has_filter[layer.cmd_idx] = layer.has_filter_or_backdrop;
                        if layer.has_filter_or_backdrop {
                            cmd_hashes[layer.cmd_idx] = layer.hash;
                        }
                        if let Some(parent) = stack.last_mut() {
                            if layer.has_filter_or_backdrop {
                                parent.has_filter_or_backdrop = true;
                            }
                            if !scope.is_zero_area() {
                                if parent.has_content {
                                    parent.content_bbox = parent.content_bbox.union(scope);
                                } else {
                                    parent.content_bbox = scope;
                                    parent.has_content = true;
                                }
                            }
                            parent.hash = mix(parent.hash, layer.hash);
                        }
                    }
                }
                _ => {
                    let raw = command_bbox(cmd);
                    let clipped = if stack.iter().any(|l| l.filter_pad != (0.0, 0.0, 0.0, 0.0)) {
                        raw
                    } else {
                        intersect_non_empty(active_clip, raw)
                    };
                    cmd_bboxes[idx] = clipped;
                    if let Some(parent) = stack.last_mut() {
                        if !clipped.is_zero_area() || mask_depth > 0 {
                            if parent.has_content {
                                parent.content_bbox = parent.content_bbox.union(clipped);
                            } else {
                                parent.content_bbox = clipped;
                                parent.has_content = true;
                            }
                        }
                        parent.hash = mix(parent.hash, cmd_hashes[idx]);
                    }
                }
            }
        }

        let base = mix(
            mix(u64::from(width), u64::from(height)),
            u64::from(omit_background),
        );
        let mut tile_hashes = vec![base; tile_count];
        let mut tile_counts = vec![0u32; tile_count];
        let mut tile_complex = vec![false; tile_count];
        let mut open_hashes: Vec<(usize, u64)> = Vec::new();

        for (idx, cmd) in commands.iter().enumerate() {
            match cmd {
                Command::PushLayer {
                    blend,
                    alpha,
                    transform,
                    clip,
                    filter,
                    backdrop_filter,
                    ..
                } => {
                    open_hashes.push((idx, cmd_hashes[idx]));
                    let bbox = cmd_bboxes[idx];
                    let is_effect = *alpha < 1.0
                        || *blend != peniko::BlendMode::default()
                        || filter.is_some()
                        || backdrop_filter.is_some();
                    if is_effect && !bbox.is_zero_area() {
                        for_each_tile(bbox, cols, rows, |t| {
                            tile_complex[t] = true;
                        });
                    } else if !bbox.is_zero_area() {
                        mark_clip_boundary_tiles(
                            *transform,
                            clip,
                            bbox,
                            cols,
                            rows,
                            &mut tile_complex,
                        );
                    }
                    if (filter.is_some() || backdrop_filter.is_some()) && !bbox.is_zero_area() {
                        for_each_tile(bbox, cols, rows, |t| {
                            tile_hashes[t] = mix(tile_hashes[t], cmd_hashes[idx]);
                            tile_counts[t] = tile_counts[t].saturating_add(1);
                        });
                    }
                }
                Command::PushClipLayer {
                    transform, clip, ..
                } => {
                    open_hashes.push((idx, cmd_hashes[idx]));
                    let bbox = cmd_bboxes[idx];
                    if !bbox.is_zero_area() {
                        mark_clip_boundary_tiles(
                            *transform,
                            clip,
                            bbox,
                            cols,
                            rows,
                            &mut tile_complex,
                        );
                    }
                }
                Command::PushMaskLayer { .. } => {
                    open_hashes.push((idx, cmd_hashes[idx]));
                    let bbox = cmd_bboxes[idx];
                    if !bbox.is_zero_area() {
                        for_each_tile(bbox, cols, rows, |t| {
                            tile_complex[t] = true;
                        });
                    }
                }
                Command::PopLayer => {
                    open_hashes.pop();
                }
                _ => {
                    let bbox = intersect_non_empty(viewport, cmd_bboxes[idx]);
                    if bbox.is_zero_area() {
                        continue;
                    }
                    let mut combined = cmd_hashes[idx];
                    for &(_, lh) in &open_hashes {
                        combined = mix(combined, lh);
                    }
                    for_each_tile(bbox, cols, rows, |t| {
                        tile_hashes[t] = mix(tile_hashes[t], combined);
                        tile_counts[t] = tile_counts[t].saturating_add(1);
                    });
                }
            }
        }

        let mut tile_cmds_offs = Vec::with_capacity(tile_count + 1);
        let mut total = 0u32;
        for &count in &tile_counts {
            tile_cmds_offs.push(total);
            total = total.saturating_add(count);
        }
        tile_cmds_offs.push(total);

        let mut tile_cmds = vec![0u32; total as usize];
        let mut cursor = tile_cmds_offs[..tile_count].to_vec();

        for (idx, cmd) in commands.iter().enumerate() {
            let include = match cmd {
                Command::PushLayer {
                    filter: Some(_), ..
                }
                | Command::PushLayer {
                    backdrop_filter: Some(_),
                    ..
                } => !cmd_bboxes[idx].is_zero_area(),
                Command::PushLayer { .. }
                | Command::PushClipLayer { .. }
                | Command::PushMaskLayer { .. }
                | Command::PopLayer => false,
                _ => !intersect_non_empty(viewport, cmd_bboxes[idx]).is_zero_area(),
            };
            if !include {
                continue;
            }
            let bbox = intersect_non_empty(viewport, cmd_bboxes[idx]);
            let cmd_u32 = u32::try_from(idx).unwrap_or(u32::MAX);
            for_each_tile(bbox, cols, rows, |t| {
                let pos = cursor[t] as usize;
                if pos < tile_cmds.len() {
                    tile_cmds[pos] = cmd_u32;
                    cursor[t] += 1;
                }
            });
        }

        Self {
            width,
            height,
            cols,
            rows,
            cmd_bboxes,
            cmd_end,
            cmd_has_filter,
            tile_hashes,
            tile_cmds_offs,
            tile_cmds,
            tile_complex,
            backdrop_regions,
            filter_regions,
        }
    }

    pub(crate) fn tile_commands(&self, tile_idx: usize) -> &[u32] {
        let start = self.tile_cmds_offs[tile_idx] as usize;
        let end = self.tile_cmds_offs[tile_idx + 1] as usize;
        &self.tile_cmds[start..end]
    }

    pub(crate) fn has_commands_in_rect(&self, rect: PixelRect) -> bool {
        let x0 = (rect.x / TILE_W).min(self.cols.saturating_sub(1));
        let y0 = (rect.y / TILE_H).min(self.rows.saturating_sub(1));
        let x1 = (rect.right().saturating_sub(1) / TILE_W).min(self.cols.saturating_sub(1));
        let y1 = (rect.bottom().saturating_sub(1) / TILE_H).min(self.rows.saturating_sub(1));
        for ty in y0..=y1 {
            let row = (ty * self.cols) as usize;
            for tx in x0..=x1 {
                let idx = row + tx as usize;
                if self.tile_complex[idx] || !self.tile_commands(idx).is_empty() {
                    return true;
                }
            }
        }
        false
    }

    // https://drafts.fxtf.org/filter-effects-2/#BackdropFilterProperty — a change behind a backdrop-filter invalidates the tiles covered by that backdrop-filter.
    pub(crate) fn propagate_backdrop_damage(&self, dirty: &mut [bool]) {
        for region in &self.backdrop_regions {
            let mut sample_dirty = false;
            for_each_tile(region.sample_bbox, self.cols, self.rows, |t| {
                if dirty[t] {
                    sample_dirty = true;
                }
            });
            if sample_dirty {
                for_each_tile(region.draw_bbox, self.cols, self.rows, |t| {
                    dirty[t] = true;
                });
            }
        }
    }

    pub(crate) fn expand_for_filters(&self, rect: PixelRect) -> PixelRect {
        let mut pad_x = 0u32;
        let mut pad_y = 0u32;
        let r = rect.to_rect();
        for region in &self.filter_regions {
            if rects_intersect(r, region.bbox) {
                pad_x = pad_x.max(region.pad_x);
                pad_y = pad_y.max(region.pad_y);
            }
        }
        if pad_x == 0 && pad_y == 0 {
            return rect;
        }
        let pad_x = pad_x.div_ceil(4) * 4;
        let pad_y = pad_y.div_ceil(4) * 4;
        let x0 = rect.x.saturating_sub(pad_x) & !3;
        let y0 = rect.y.saturating_sub(pad_y) & !3;
        let x1 = rect.right().saturating_add(pad_x).min(self.width);
        let y1 = rect.bottom().saturating_add(pad_y).min(self.height);
        PixelRect::new(x0, y0, x1.saturating_sub(x0), y1.saturating_sub(y0))
    }
}

pub(crate) fn merge_dirty_rects(
    dirty: &[bool],
    cols: u32,
    rows: u32,
    width: u32,
    height: u32,
) -> Vec<PixelRect> {
    let mut rects: Vec<PixelRect> = Vec::new();
    let cols_usize = cols as usize;
    for ty in 0..rows {
        let y0 = ty * TILE_H;
        let y1 = (y0 + TILE_H).min(height);
        let h = y1.saturating_sub(y0);
        if h == 0 {
            continue;
        }
        let row_start = (ty as usize) * cols_usize;
        let mut tx = 0u32;
        while tx < cols {
            if !dirty[row_start + tx as usize] {
                tx += 1;
                continue;
            }
            let start_tx = tx;
            while tx < cols && dirty[row_start + tx as usize] {
                tx += 1;
            }
            let x0 = start_tx * TILE_W;
            let x1 = (tx * TILE_W).min(width);
            let w = x1.saturating_sub(x0);
            if w == 0 {
                continue;
            }
            if let Some(prev) = rects
                .iter_mut()
                .rev()
                .find(|r| r.x == x0 && r.width == w && r.bottom() == y0)
            {
                prev.height += h;
            } else {
                rects.push(PixelRect::new(x0, y0, w, h));
            }
        }
    }
    rects
}

pub(crate) fn rects_intersect(a: Rect, b: Rect) -> bool {
    a.x0 < b.x1 && a.x1 > b.x0 && a.y0 < b.y1 && a.y1 > b.y0
}

fn mark_clip_boundary_tiles(
    transform: Affine,
    clip: &PaintShape,
    scope: Rect,
    cols: u32,
    rows: u32,
    tile_complex: &mut [bool],
) {
    let [a, b, c, d, _, _] = transform.as_coeffs();
    let aligned_rect = if b == 0.0 && c == 0.0 && a > 0.0 && d > 0.0 {
        clip.as_rect().map(|r| transform.transform_rect_bbox(r))
    } else {
        None
    };
    let cols_usize = cols as usize;
    for_each_tile(scope, cols, rows, |t| {
        if let Some(cr) = aligned_rect {
            let tx = u32::try_from(t % cols_usize).unwrap_or(0);
            let ty = u32::try_from(t / cols_usize).unwrap_or(0);
            let tile_rect = Rect::new(
                f64::from(tx * TILE_W),
                f64::from(ty * TILE_H),
                f64::from((tx + 1) * TILE_W),
                f64::from((ty + 1) * TILE_H),
            );
            if cr.x0 <= tile_rect.x0
                && cr.y0 <= tile_rect.y0
                && cr.x1 >= tile_rect.x1
                && cr.y1 >= tile_rect.y1
            {
                return;
            }
        }
        tile_complex[t] = true;
    });
}

fn intersect_non_empty(a: Rect, b: Rect) -> Rect {
    let x0 = a.x0.max(b.x0);
    let y0 = a.y0.max(b.y0);
    let x1 = a.x1.min(b.x1);
    let y1 = a.y1.min(b.y1);
    if x1 <= x0 || y1 <= y0 {
        Rect::ZERO
    } else {
        Rect::new(x0, y0, x1, y1)
    }
}

pub(crate) fn for_each_tile(bbox: Rect, cols: u32, rows: u32, mut f: impl FnMut(usize)) {
    if bbox.is_zero_area() || cols == 0 || rows == 0 {
        return;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to non-negative tile grid bounds"
    )]
    let tx0 = ((bbox.x0.floor().max(0.0) as u32) / TILE_W).min(cols);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to non-negative tile grid bounds"
    )]
    let ty0 = ((bbox.y0.floor().max(0.0) as u32) / TILE_H).min(rows);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to non-negative tile grid bounds"
    )]
    let tx1 = (bbox.x1.ceil().max(0.0) as u32).div_ceil(TILE_W).min(cols);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "clamped to non-negative tile grid bounds"
    )]
    let ty1 = (bbox.y1.ceil().max(0.0) as u32).div_ceil(TILE_H).min(rows);
    let cols_usize = cols as usize;
    for ty in ty0..ty1 {
        let row = (ty as usize) * cols_usize;
        for tx in tx0..tx1 {
            f(row + tx as usize);
        }
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "bounded non-negative filter padding"
)]
fn ceil_u32(value: f64) -> u32 {
    if !value.is_finite() || value <= 0.0 {
        0
    } else {
        value.ceil().min(f64::from(u32::MAX)) as u32
    }
}

fn command_bbox(cmd: &Command) -> Rect {
    match cmd {
        Command::Fill {
            transform, shape, ..
        } => transform
            .transform_rect_bbox(shape.bounding_box())
            .inflate(1.0, 1.0),
        Command::Stroke {
            style,
            transform,
            shape,
            ..
        } => {
            let expand =
                (style.width * 0.5 * style.miter_limit.max(1.0)).min(style.width * 4.0) + 1.0;
            transform
                .transform_rect_bbox(shape.bounding_box().inflate(expand, expand))
                .inflate(1.0, 1.0)
        }
        Command::GlyphRun {
            font_size,
            transform,
            glyph_transform,
            glyphs,
            style,
            ..
        } => {
            if glyphs.is_empty() {
                return Rect::ZERO;
            }
            let mut min_x = f64::INFINITY;
            let mut min_y = f64::INFINITY;
            let mut max_x = f64::NEG_INFINITY;
            let mut max_y = f64::NEG_INFINITY;
            for g in glyphs {
                let x = f64::from(g.x);
                let y = f64::from(g.y);
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
            let stroke_pad = match style {
                GlyphStyle::Fill(_) => 0.0,
                GlyphStyle::Stroke(stroke) => stroke.width,
            };
            let fs = f64::from(font_size.max(1.0));
            let pad_left = fs * 0.5 + stroke_pad;
            let pad_right = fs * 1.25 + stroke_pad;
            let pad_top = fs * 1.25 + stroke_pad;
            let pad_bottom = fs * 0.5 + stroke_pad;
            let local = Rect::new(
                min_x - pad_left,
                min_y - pad_top,
                max_x + pad_right,
                max_y + pad_bottom,
            );
            let combined = glyph_transform.map_or(*transform, |gt| *transform * gt);
            combined.transform_rect_bbox(local).inflate(2.0, 2.0)
        }
        Command::BoxShadow {
            transform,
            box_shape,
            offset,
            spread,
            std_dev,
            kind,
            ..
        } => {
            let local = match kind {
                crate::scene::BoxShadowKind::Inset => box_shape.rect,
                crate::scene::BoxShadowKind::Outset
                | crate::scene::BoxShadowKind::OutsetUnclipped => {
                    let spread_box = box_shape.spread(*spread);
                    let margin = std_dev.max(0.0) * 3.0;
                    (spread_box.rect + *offset).inflate(margin, margin)
                }
            };
            transform.transform_rect_bbox(local).inflate(1.0, 1.0)
        }
        Command::PushLayer { .. }
        | Command::PushClipLayer { .. }
        | Command::PushMaskLayer { .. }
        | Command::PopLayer => Rect::ZERO,
    }
}

#[inline]
fn mix(h: u64, w: u64) -> u64 {
    (h.rotate_left(5) ^ w).wrapping_mul(0x517c_c1b7_2722_0a95)
}

#[inline]
fn mix_f64(h: u64, v: f64) -> u64 {
    let bits = if v == 0.0 {
        0.0_f64.to_bits()
    } else {
        v.to_bits()
    };
    mix(h, bits)
}

#[inline]
fn mix_f32(h: u64, v: f32) -> u64 {
    let bits = if v == 0.0 {
        0.0_f32.to_bits()
    } else {
        v.to_bits()
    };
    mix(h, u64::from(bits))
}

fn mix_affine(mut h: u64, t: Affine) -> u64 {
    for c in t.as_coeffs() {
        h = mix_f64(h, c);
    }
    h
}

fn mix_rect(mut h: u64, r: Rect) -> u64 {
    h = mix_f64(h, r.x0);
    h = mix_f64(h, r.y0);
    h = mix_f64(h, r.x1);
    mix_f64(h, r.y1)
}

fn mix_shape(mut h: u64, shape: &PaintShape) -> u64 {
    match shape {
        PaintShape::Rect(r) => mix_rect(mix(h, 1), *r),
        PaintShape::RoundedRect(rr) => {
            h = mix_rect(mix(h, 2), rr.rect());
            let r = rr.radii();
            h = mix_f64(h, r.top_left);
            h = mix_f64(h, r.top_right);
            h = mix_f64(h, r.bottom_right);
            mix_f64(h, r.bottom_left)
        }
        PaintShape::NonUniformRoundedRect(rr) => {
            h = mix_rect(mix(h, 3), rr.rect);
            for c in rr.radii.corners() {
                h = mix_f64(mix_f64(h, c.x), c.y);
            }
            h
        }
        PaintShape::BezPath(path) => {
            h = mix(h, 4);
            h = mix(h, path.elements().len() as u64);
            for el in path.elements() {
                match *el {
                    kurbo::PathEl::MoveTo(p) => h = mix_f64(mix_f64(mix(h, 1), p.x), p.y),
                    kurbo::PathEl::LineTo(p) => h = mix_f64(mix_f64(mix(h, 2), p.x), p.y),
                    kurbo::PathEl::QuadTo(p1, p2) => {
                        h = mix_f64(mix_f64(mix(h, 3), p1.x), p1.y);
                        h = mix_f64(mix_f64(h, p2.x), p2.y);
                    }
                    kurbo::PathEl::CurveTo(p1, p2, p3) => {
                        h = mix_f64(mix_f64(mix(h, 4), p1.x), p1.y);
                        h = mix_f64(mix_f64(h, p2.x), p2.y);
                        h = mix_f64(mix_f64(h, p3.x), p3.y);
                    }
                    kurbo::PathEl::ClosePath => h = mix(h, 5),
                }
            }
            h
        }
    }
}

fn mix_paint(mut h: u64, paint: &Paint) -> u64 {
    match paint {
        Paint::Solid(c) => {
            h = mix(h, 1);
            for comp in c.components {
                h = mix_f32(h, comp);
            }
            h
        }
        Paint::Gradient(g) => {
            h = mix(h, 2);
            h = mix(h, g.extend as u64);
            h = mix(h, g.interpolation_alpha_space as u64);
            match g.kind {
                peniko::GradientKind::Linear(l) => {
                    h = mix_f64(mix_f64(mix(h, 1), l.start.x), l.start.y);
                    h = mix_f64(mix_f64(h, l.end.x), l.end.y);
                }
                peniko::GradientKind::Radial(r) => {
                    h = mix_f64(mix_f64(mix(h, 2), r.start_center.x), r.start_center.y);
                    h = mix_f32(h, r.start_radius);
                    h = mix_f64(mix_f64(h, r.end_center.x), r.end_center.y);
                    h = mix_f32(h, r.end_radius);
                }
                peniko::GradientKind::Sweep(s) => {
                    h = mix_f64(mix_f64(mix(h, 3), s.center.x), s.center.y);
                    h = mix_f32(mix_f32(h, s.start_angle), s.end_angle);
                }
            }
            for stop in g.stops.iter() {
                h = mix_f32(h, stop.offset);
                for comp in stop.color.components {
                    h = mix_f32(h, comp);
                }
            }
            h
        }
        Paint::Image(img) => {
            h = mix(h, 3);
            h = mix(h, img.image.data.id());
            h = mix(h, u64::from(img.image.width));
            h = mix(h, u64::from(img.image.height));
            h = mix(h, img.sampler.x_extend as u64);
            h = mix(h, img.sampler.y_extend as u64);
            h = mix(h, img.sampler.quality as u64);
            mix_f32(h, img.sampler.alpha)
        }
        Paint::Pattern(pat) => {
            h = mix(h, 4);
            h = mix(h, pat.id());
            mix_rect(h, pat.tile())
        }
    }
}

fn mix_filter(mut h: u64, filter: &Filter) -> u64 {
    h = mix_rect(h, filter.region);
    for effect in &filter.effects {
        match effect {
            FilterEffect::Blur {
                std_deviation_x,
                std_deviation_y,
                edge_mode,
            } => {
                h = mix(h, 1);
                h = mix_f32(mix_f32(h, *std_deviation_x), *std_deviation_y);
                h = mix(h, *edge_mode as u64);
            }
            FilterEffect::DropShadow {
                dx,
                dy,
                std_deviation,
                color,
                edge_mode,
            } => {
                h = mix(h, 2);
                h = mix_f32(mix_f32(mix_f32(h, *dx), *dy), *std_deviation);
                for c in color.components {
                    h = mix_f32(h, c);
                }
                h = mix(h, *edge_mode as u64);
            }
            FilterEffect::Offset { dx, dy } => {
                h = mix_f32(mix_f32(mix(h, 3), *dx), *dy);
            }
            FilterEffect::ColorMatrix(m) => {
                h = mix(h, 4);
                for &v in m {
                    h = mix_f32(h, v);
                }
            }
            FilterEffect::Flood(c) => {
                h = mix(h, 5);
                for comp in c.components {
                    h = mix_f32(h, comp);
                }
            }
            FilterEffect::Svg(svg) => {
                h = mix(mix(h, 6), svg.hash);
            }
        }
    }
    h
}

fn mix_stroke(mut h: u64, style: &kurbo::Stroke) -> u64 {
    h = mix_f64(h, style.width);
    h = mix(h, style.join as u64);
    h = mix_f64(h, style.miter_limit);
    h = mix(h, style.start_cap as u64);
    h = mix(h, style.end_cap as u64);
    h = mix_f64(h, style.dash_offset);
    for &d in &style.dash_pattern {
        h = mix_f64(h, d);
    }
    h
}

#[expect(
    clippy::too_many_lines,
    reason = "exhaustive per-variant command hashing"
)]
fn hash_command(cmd: &Command) -> u64 {
    match cmd {
        Command::PushLayer {
            fill,
            blend,
            alpha,
            transform,
            clip,
            filter,
            backdrop_filter,
        } => {
            let mut h = mix(1, *fill as u64);
            h = mix(h, blend.mix as u64);
            h = mix(h, blend.compose as u64);
            h = mix_f32(h, *alpha);
            h = mix_affine(h, *transform);
            h = mix_shape(h, clip);
            if let Some(f) = filter {
                h = mix_filter(mix(h, 1), f);
            }
            if let Some(bf) = backdrop_filter {
                h = mix_filter(mix(h, 2), bf);
            }
            h
        }
        Command::PushClipLayer {
            fill,
            transform,
            clip,
        } => {
            let h = mix_affine(mix(2, *fill as u64), *transform);
            mix_shape(h, clip)
        }
        Command::PushMaskLayer {
            fill,
            mode,
            transform,
            clip,
        } => {
            let h = mix_affine(mix(mix(3, *fill as u64), *mode as u64), *transform);
            mix_shape(h, clip)
        }
        Command::PopLayer => 4,
        Command::Fill {
            style,
            transform,
            brush,
            brush_transform,
            shape,
            anti_aliasing,
        } => {
            let mut h = mix(5, *style as u64);
            h = mix_affine(h, *transform);
            h = mix_paint(h, brush);
            if let Some(bt) = brush_transform {
                h = mix_affine(mix(h, 1), *bt);
            }
            h = mix_shape(h, shape);
            mix(h, *anti_aliasing as u64)
        }
        Command::Stroke {
            style,
            transform,
            brush,
            brush_transform,
            shape,
            anti_aliasing,
        } => {
            let mut h = mix_stroke(6, style);
            h = mix_affine(h, *transform);
            h = mix_paint(h, brush);
            if let Some(bt) = brush_transform {
                h = mix_affine(mix(h, 1), *bt);
            }
            h = mix_shape(h, shape);
            mix(h, *anti_aliasing as u64)
        }
        Command::GlyphRun {
            font,
            font_size,
            pixel_snap,
            normalized_coords,
            embolden,
            style,
            brush,
            brush_alpha,
            transform,
            glyph_transform,
            glyphs,
            anti_aliasing,
        } => {
            let mut h = mix(7, font.data.id());
            h = mix(h, u64::from(font.index));
            h = mix_f32(h, *font_size);
            h = mix(h, *pixel_snap as u64);
            for &coord in normalized_coords {
                h = mix(h, u64::from(coord.cast_unsigned()));
            }
            h = mix_f64(mix_f64(h, embolden.x), embolden.y);
            match style {
                GlyphStyle::Fill(f) => h = mix(mix(h, 1), *f as u64),
                GlyphStyle::Stroke(s) => h = mix_stroke(mix(h, 2), s),
            }
            h = mix_paint(h, brush);
            h = mix_f32(h, *brush_alpha);
            h = mix_affine(h, *transform);
            if let Some(gt) = glyph_transform {
                h = mix_affine(mix(h, 1), *gt);
            }
            for g in glyphs {
                h = mix(h, u64::from(g.id));
                h = mix_f32(mix_f32(h, g.x), g.y);
            }
            mix(h, *anti_aliasing as u64)
        }
        Command::BoxShadow {
            transform,
            box_shape,
            offset,
            spread,
            std_dev,
            color,
            kind,
        } => {
            let mut h = mix_affine(8, *transform);
            h = mix_rect(h, box_shape.rect);
            for c in box_shape.radii.corners() {
                h = mix_f64(mix_f64(h, c.x), c.y);
            }
            h = mix_f64(mix_f64(h, offset.x), offset.y);
            h = mix_f64(mix_f64(h, *spread), *std_dev);
            for comp in color.components {
                h = mix_f32(h, comp);
            }
            mix(h, *kind as u64)
        }
    }
}
