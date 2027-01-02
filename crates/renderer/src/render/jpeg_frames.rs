use paint::RasterOutput;

use super::{RenderError, png::screenshot_jpeg_options};

pub(crate) struct PaintedFrame<'a> {
    pub(crate) rgba: &'a [u8],
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) paint_seq: u64,
    pub(crate) unscaled: Option<&'a RasterOutput>,
}

pub(crate) struct JpegFrames {
    rows: Option<(jpeg::RowCache, u64)>,
}

impl JpegFrames {
    pub(crate) const fn new() -> Self {
        Self { rows: None }
    }

    pub(crate) fn encode(
        &mut self,
        frame: &PaintedFrame<'_>,
        quality: u8,
    ) -> Result<Vec<u8>, RenderError> {
        let PaintedFrame {
            rgba,
            width,
            height,
            paint_seq,
            unscaled,
        } = *frame;
        let options = screenshot_jpeg_options(quality);
        let previous = self
            .rows
            .take()
            .filter(|(rows, _)| rows.matches(width, height, options));
        let rows = if let Some((mut rows, seq)) = previous {
            let changed = unscaled.filter(|output| {
                seq.wrapping_add(1) == paint_seq
                    && !output.full_frame
                    && output.scroll_dx == 0
                    && output.scroll_dy == 0
            });
            let encoded = if let Some(output) = changed {
                let bands: Vec<(u32, u32)> = output
                    .dirty_rects
                    .iter()
                    .map(|rect| (rect.y, rect.bottom()))
                    .collect();
                rows.encode_dirty_bands(rgba, &bands).is_some()
            } else {
                rows.encode_reusing(rgba).is_some()
            };
            encoded.then_some(rows)
        } else {
            jpeg::RowCache::encode(rgba, width, height, options)
        };
        if let Some(rows) = rows {
            let bytes = rows.bytes().to_vec();
            self.rows = Some((rows, paint_seq));
            return Ok(bytes);
        }
        jpeg::encode(rgba, width, height, options).ok_or(RenderError::Encode)
    }
}
