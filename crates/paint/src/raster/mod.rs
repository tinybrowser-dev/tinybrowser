mod damage;
mod pool;
mod scroll;
mod vello;

use std::sync::Arc;

use kurbo::Affine;

use crate::raster::damage::{BinnedScene, TILE_H, merge_dirty_rects};
use crate::raster::pool::{BandTask, SharedFrame};
use crate::raster::vello::VelloWorker;
use crate::scene::Scene;

pub use damage::PixelRect;

const PARALLEL_MIN_DIRTY_PIXELS: u64 = 128 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RasterOutput {
    pub width: u32,
    pub height: u32,
    pub full_frame: bool,
    pub scroll_dx: i32,
    pub scroll_dy: i32,
    pub dirty_rects: Vec<PixelRect>,
}

pub struct Rasterizer {
    width: u32,
    height: u32,
    omit_background: bool,
    pixels: Vec<u8>,
    prev_scene: Option<Arc<Scene>>,
    prev_binned: Option<Arc<BinnedScene>>,
    prev_scroll_px: (f64, f64),
    worker: VelloWorker,
}

impl Default for Rasterizer {
    fn default() -> Self {
        Self::new()
    }
}

impl Rasterizer {
    #[must_use]
    pub fn new() -> Self {
        Self {
            width: 0,
            height: 0,
            omit_background: false,
            pixels: Vec::new(),
            prev_scene: None,
            prev_binned: None,
            prev_scroll_px: (0.0, 0.0),
            worker: VelloWorker::new(),
        }
    }

    #[must_use]
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }

    #[must_use]
    pub fn width(&self) -> u32 {
        self.width
    }

    #[must_use]
    pub fn height(&self) -> u32 {
        self.height
    }

    #[must_use]
    pub fn copy_rect(&self, rect: PixelRect) -> Vec<u8> {
        let stride = (self.width as usize) * 4;
        let row_bytes = (rect.width as usize) * 4;
        let mut out = Vec::with_capacity(row_bytes * (rect.height as usize));
        for row in 0..rect.height {
            let y = (rect.y + row) as usize;
            let start = y * stride + (rect.x as usize) * 4;
            out.extend_from_slice(&self.pixels[start..start + row_bytes]);
        }
        out
    }

    pub fn invalidate(&mut self) {
        self.prev_scene = None;
        self.prev_binned = None;
    }

    #[expect(
        clippy::too_many_lines,
        reason = "sequential dirty-tile diff, scroll blit, and raster dispatch"
    )]
    pub fn rasterize(
        &mut self,
        scene: Scene,
        width: u32,
        height: u32,
        omit_background: bool,
        scroll_offset_px: (f64, f64),
    ) -> RasterOutput {
        let same_surface = self.width == width
            && self.height == height
            && self.omit_background == omit_background
            && self.prev_binned.is_some();

        let new_scene = Arc::new(scene);
        let new_binned = Arc::new(BinnedScene::build(
            &new_scene,
            width,
            height,
            omit_background,
        ));
        let tile_count = new_binned.tile_hashes.len();

        let mut dirty = vec![true; tile_count];
        let mut applied_scroll = (0i32, 0i32);

        if same_surface {
            let prev_binned = self.prev_binned.as_ref().expect("checked above");
            let prev_scene = self.prev_scene.as_ref().expect("checked above");
            for (slot, (&old_h, &new_h)) in dirty
                .iter_mut()
                .zip(prev_binned.tile_hashes.iter().zip(&new_binned.tile_hashes))
            {
                *slot = old_h != new_h;
            }

            let shift_x = integer_scroll_delta(self.prev_scroll_px.0 - scroll_offset_px.0);
            let shift_y = integer_scroll_delta(self.prev_scroll_px.1 - scroll_offset_px.1);
            if let (Some(dx), Some(dy)) = (shift_x, shift_y)
                && (dx != 0 || dy != 0)
            {
                let scroll_clean = scroll::plan_scroll(
                    prev_scene,
                    prev_binned,
                    &new_scene,
                    &new_binned,
                    &mut dirty,
                    dx,
                    dy,
                );
                if scroll_clean.iter().any(|&c| c) {
                    scroll::move_tiles(
                        &mut self.pixels,
                        width,
                        height,
                        new_binned.cols,
                        &scroll_clean,
                        dx,
                        dy,
                    );
                    applied_scroll = (dx, dy);
                }
            }
            new_binned.propagate_backdrop_damage(&mut dirty);
        } else {
            self.width = width;
            self.height = height;
            self.omit_background = omit_background;
            let byte_len = (width as usize) * (height as usize) * 4;
            self.pixels.resize(byte_len, 0);
        }

        let dirty_rects =
            merge_dirty_rects(&dirty, new_binned.cols, new_binned.rows, width, height);

        let dirty_pixels: u64 = dirty_rects
            .iter()
            .map(|r| u64::from(r.width) * u64::from(r.height))
            .sum();

        if !dirty_rects.is_empty() {
            let prefill_white = !omit_background && !new_binned.backdrop_regions.is_empty();
            let threads = pool::thread_count();
            if threads > 1 && dirty_pixels >= PARALLEL_MIN_DIRTY_PIXELS {
                let tasks = split_tasks_for_threads(&dirty_rects, &new_binned, threads);
                let images = self.worker.prepare_scene_images(&new_scene);
                let frame = Arc::new(SharedFrame {
                    scene: new_scene.clone(),
                    binned: new_binned.clone(),
                    images,
                    omit_background,
                });
                let results = pool::run_bands(&mut self.worker, frame, tasks);
                for result in results {
                    blit_region(
                        &mut self.pixels,
                        width,
                        result.dirty_rect,
                        result.render_rect,
                        &result.pixels,
                        omit_background,
                        prefill_white,
                    );
                }
            } else {
                for &dirty_rect in &dirty_rects {
                    if !new_binned.has_commands_in_rect(dirty_rect) {
                        fill_rect_solid(
                            &mut self.pixels,
                            width,
                            dirty_rect,
                            if omit_background { 0 } else { u8::MAX },
                        );
                        continue;
                    }
                    let render_rect = new_binned.expand_for_filters(dirty_rect);
                    let src = self.worker.render_region(
                        &new_scene,
                        Some(&new_binned),
                        None,
                        render_rect,
                        omit_background,
                    );
                    blit_region(
                        &mut self.pixels,
                        width,
                        dirty_rect,
                        render_rect,
                        src,
                        omit_background,
                        prefill_white,
                    );
                }
            }
        }

        self.prev_scene = Some(new_scene);
        self.prev_binned = Some(new_binned);
        self.prev_scroll_px = scroll_offset_px;

        RasterOutput {
            width,
            height,
            full_frame: !same_surface,
            scroll_dx: applied_scroll.0,
            scroll_dy: applied_scroll.1,
            dirty_rects,
        }
    }
}

pub(crate) fn render_scene_premul(
    scene: &Scene,
    width: u32,
    height: u32,
    offset: Affine,
) -> Option<Vec<u8>> {
    if width == 0 || height == 0 {
        return None;
    }
    let _ = u16::try_from(width).ok()?;
    let _ = u16::try_from(height).ok()?;
    let mut shifted = Scene::new();
    shifted.append(scene, offset);
    let mut worker = VelloWorker::new();
    let premul = worker.render_region(
        &shifted,
        None,
        None,
        PixelRect::new(0, 0, width, height),
        true,
    );
    Some(premul.to_vec())
}

pub fn rasterize_svg(
    svg: &usvg::Tree,
    width: u32,
    height: u32,
    transform: Affine,
) -> Option<Vec<u8>> {
    if width == 0 || height == 0 {
        return None;
    }
    let _ = u16::try_from(width).ok()?;
    let _ = u16::try_from(height).ok()?;
    let mut scene = Scene::new();
    crate::svg::render_svg_tree(&mut scene, svg, transform);
    let mut worker = VelloWorker::new();
    let premul = worker.render_region(
        &scene,
        None,
        None,
        PixelRect::new(0, 0, width, height),
        true,
    );
    let mut out = vec![0u8; premul.len()];
    for (dst, src) in out
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(premul.as_chunks::<4>().0)
    {
        *dst = unpremultiply(*src);
    }
    Some(out)
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "scroll delta bounded to finite i32 range"
)]
fn integer_scroll_delta(delta: f64) -> Option<i32> {
    if !delta.is_finite() {
        return None;
    }
    let rounded = delta.round();
    if (delta - rounded).abs() > 1e-3 {
        return None;
    }
    if rounded < f64::from(i32::MIN) || rounded > f64::from(i32::MAX) {
        return None;
    }
    Some(rounded as i32)
}

fn split_tasks_for_threads(
    dirty_rects: &[PixelRect],
    binned: &BinnedScene,
    threads: usize,
) -> Vec<BandTask> {
    let mut tasks = Vec::new();
    for &rect in dirty_rects {
        let tile_rows = rect.height.div_ceil(TILE_H);
        let slices = u32::try_from(threads).unwrap_or(1).min(tile_rows).max(1);
        if slices <= 1 {
            tasks.push(BandTask {
                dirty_rect: rect,
                render_rect: binned.expand_for_filters(rect),
            });
            continue;
        }
        let rows_per_slice = tile_rows.div_ceil(slices);
        let mut y = rect.y;
        let end_y = rect.bottom();
        while y < end_y {
            let next_y = y.saturating_add(rows_per_slice * TILE_H).min(end_y);
            let sub = PixelRect::new(rect.x, y, rect.width, next_y - y);
            tasks.push(BandTask {
                dirty_rect: sub,
                render_rect: binned.expand_for_filters(sub),
            });
            y = next_y;
        }
    }
    tasks
}

fn fill_rect_solid(dst_pixels: &mut [u8], dst_width: u32, rect: PixelRect, byte: u8) {
    let dst_stride = (dst_width as usize) * 4;
    let row_bytes = (rect.width as usize) * 4;
    for row in 0..rect.height as usize {
        let start = (rect.y as usize + row) * dst_stride + (rect.x as usize) * 4;
        dst_pixels[start..start + row_bytes].fill(byte);
    }
}

fn blit_region(
    dst_pixels: &mut [u8],
    dst_width: u32,
    dirty_rect: PixelRect,
    render_rect: PixelRect,
    src_pixels: &[u8],
    omit_background: bool,
    prefill_white: bool,
) {
    let dst_stride = (dst_width as usize) * 4;
    let src_stride = (render_rect.width as usize) * 4;
    let dx = (dirty_rect.x.saturating_sub(render_rect.x) as usize) * 4;
    let dy = dirty_rect.y.saturating_sub(render_rect.y) as usize;
    let row_bytes = (dirty_rect.width as usize) * 4;

    for row in 0..dirty_rect.height as usize {
        let src_start = (dy + row) * src_stride + dx;
        let dst_start = (dirty_rect.y as usize + row) * dst_stride + (dirty_rect.x as usize) * 4;
        let src_row = &src_pixels[src_start..src_start + row_bytes];
        let dst_row = &mut dst_pixels[dst_start..dst_start + row_bytes];
        if omit_background {
            for (dst, src) in dst_row
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(src_row.as_chunks::<4>().0)
            {
                *dst = unpremultiply(*src);
            }
        } else if prefill_white {
            dst_row.copy_from_slice(src_row);
        } else {
            for (dst, src) in dst_row
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(src_row.as_chunks::<4>().0)
            {
                *dst = match src[3] {
                    u8::MAX => *src,
                    0 => [u8::MAX; 4],
                    _ => over_white(*src),
                };
            }
        }
    }
}

fn over_white(pixel: [u8; 4]) -> [u8; 4] {
    let [red, green, blue, alpha] = pixel;
    let inv = u8::MAX - alpha;
    [
        red.saturating_add(inv),
        green.saturating_add(inv),
        blue.saturating_add(inv),
        u8::MAX,
    ]
}

fn unpremultiply(pixel: [u8; 4]) -> [u8; 4] {
    let [red, green, blue, alpha] = pixel;
    if alpha == 0 || alpha == u8::MAX {
        return pixel;
    }
    let scale = |channel: u8| -> u8 {
        let value = (u16::from(channel) * 255 + u16::from(alpha) / 2) / u16::from(alpha);
        u8::try_from(value).unwrap_or(u8::MAX)
    };
    [scale(red), scale(green), scale(blue), alpha]
}
