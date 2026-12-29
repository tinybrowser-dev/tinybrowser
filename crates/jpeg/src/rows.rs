use std::collections::HashMap;
use std::ops::Range;

use jpeg_encoder::{ChromaSubsamplingMethod, ColorType, Encoder, SamplingFactor};

use crate::{ChromaSampling, EncodeOptions, composite};

struct EncodedBand {
    row_start: usize,
    row_end: usize,
    jpeg: Vec<u8>,
    rows: Vec<Range<usize>>,
}

// https://www.w3.org/Graphics/JPEG/itu-t81.pdf — B.2.4.4 restart interval and E.1.4 restart markers (RST0..RST7) make each MCU row independently decodable and spliceable.
#[derive(Clone, Debug)]
pub struct RowCache {
    width: u32,
    height: u32,
    options: EncodeOptions,
    jpeg: Vec<u8>,
    header_len: usize,
    rows: Vec<Range<usize>>,
    hashes: Vec<(u64, u64)>,
}

impl RowCache {
    #[must_use]
    pub fn encode(rgba: &[u8], width: u32, height: u32, options: EncodeOptions) -> Option<Self> {
        let mcu_side = mcu_side(options.chroma_sampling);
        let row_count = usize::try_from(height.div_ceil(mcu_side)).ok()?;
        let jpeg = encode_with_restarts(rgba, width, height, options)?;
        let (header_len, rows) = split_jpeg_rows(&jpeg)?;
        if rows.len() != row_count {
            return None;
        }
        let hashes = hash_mcu_rows(rgba, width, height, mcu_side);
        Some(Self {
            width,
            height,
            options,
            jpeg,
            header_len,
            rows,
            hashes,
        })
    }

    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.jpeg
    }

    #[must_use]
    pub fn matches(&self, width: u32, height: u32, options: EncodeOptions) -> bool {
        self.width == width && self.height == height && self.options == options
    }

    #[must_use]
    pub fn encode_dirty_bands(
        &mut self,
        rgba: &[u8],
        dirty_y_ranges: &[(u32, u32)],
    ) -> Option<&[u8]> {
        let mcu = mcu_side(self.options.chroma_sampling);
        let total_rows = self.rows.len();
        let mut ranges: Vec<(usize, usize)> = dirty_y_ranges
            .iter()
            .filter_map(|&(y0, y1)| {
                let y0 = y0.min(self.height);
                let y1 = y1.min(self.height);
                if y0 >= y1 {
                    return None;
                }
                let r0 = usize::try_from(y0 / mcu).ok()?;
                let r1 = usize::try_from(y1.div_ceil(mcu)).ok()?.min(total_rows);
                (r0 < r1).then_some((r0, r1))
            })
            .collect();
        if ranges.is_empty() {
            return Some(&self.jpeg);
        }
        ranges.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::with_capacity(ranges.len());
        for (r0, r1) in ranges {
            if let Some(last) = merged.last_mut()
                && r0 <= last.1
            {
                last.1 = last.1.max(r1);
            } else {
                merged.push((r0, r1));
            }
        }

        let stride = usize::try_from(self.width).ok()?.checked_mul(4)?;
        let mcu_usize = usize::try_from(mcu).ok()?;
        let height_usize = usize::try_from(self.height).ok()?;
        let mut bands: Vec<EncodedBand> = Vec::with_capacity(merged.len());
        for &(r0, r1) in &merged {
            let py0 = r0.checked_mul(mcu_usize)?;
            let py1 = r1.checked_mul(mcu_usize)?.min(height_usize);
            let slice_start = py0.checked_mul(stride)?;
            let slice_end = py1.checked_mul(stride)?;
            let band_pixels = rgba.get(slice_start..slice_end)?;
            let band_height = u32::try_from(py1 - py0).ok()?;
            let band = encode_with_restarts(band_pixels, self.width, band_height, self.options)?;
            let (_, band_rows) = split_jpeg_rows(&band)?;
            if band_rows.len() != r1 - r0 {
                return None;
            }
            bands.push(EncodedBand {
                row_start: r0,
                row_end: r1,
                jpeg: band,
                rows: band_rows,
            });
        }

        let (jpeg, rows) = assemble_rows(&self.jpeg[..self.header_len], total_rows, |index| {
            for band in &bands {
                if (band.row_start..band.row_end).contains(&index) {
                    return &band.jpeg[band.rows[index - band.row_start].clone()];
                }
            }
            &self.jpeg[self.rows[index].clone()]
        });
        for &(r0, r1) in &merged {
            for (offset, hash) in self.hashes[r0..r1].iter_mut().enumerate() {
                let row = r0 + offset;
                let py0 = row * mcu_usize;
                let py1 = (py0 + mcu_usize).min(height_usize);
                *hash = hash_band(&rgba[py0 * stride..py1 * stride], py1 - py0);
            }
        }
        self.jpeg = jpeg;
        self.rows = rows;
        Some(&self.jpeg)
    }

    #[must_use]
    pub fn encode_reusing(&mut self, rgba: &[u8]) -> Option<&[u8]> {
        let mcu = mcu_side(self.options.chroma_sampling);
        let total_rows = self.rows.len();
        let new_hashes = hash_mcu_rows(rgba, self.width, self.height, mcu);
        if new_hashes.len() != total_rows {
            return None;
        }
        if new_hashes == self.hashes {
            return Some(&self.jpeg);
        }

        let mut prev_by_hash: HashMap<(u64, u64), usize> = HashMap::with_capacity(total_rows);
        for (index, &hash) in self.hashes.iter().enumerate() {
            prev_by_hash.entry(hash).or_insert(index);
        }

        let mut reused: Vec<Option<usize>> = Vec::with_capacity(total_rows);
        let mut dirty_runs: Vec<(usize, usize)> = Vec::new();
        for (index, &hash) in new_hashes.iter().enumerate() {
            if let Some(&prev_index) = prev_by_hash.get(&hash) {
                reused.push(Some(prev_index));
            } else {
                reused.push(None);
                if let Some(last) = dirty_runs.last_mut()
                    && last.1 == index
                {
                    last.1 = index + 1;
                } else {
                    dirty_runs.push((index, index + 1));
                }
            }
        }

        let stride = usize::try_from(self.width).ok()?.checked_mul(4)?;
        let mcu_usize = usize::try_from(mcu).ok()?;
        let height_usize = usize::try_from(self.height).ok()?;
        let mut bands: Vec<EncodedBand> = Vec::with_capacity(dirty_runs.len());
        for &(r0, r1) in &dirty_runs {
            let py0 = r0.checked_mul(mcu_usize)?;
            let py1 = r1.checked_mul(mcu_usize)?.min(height_usize);
            let slice_start = py0.checked_mul(stride)?;
            let slice_end = py1.checked_mul(stride)?;
            let band_pixels = rgba.get(slice_start..slice_end)?;
            let band_height = u32::try_from(py1 - py0).ok()?;
            let band = encode_with_restarts(band_pixels, self.width, band_height, self.options)?;
            let (_, band_rows) = split_jpeg_rows(&band)?;
            if band_rows.len() != r1 - r0 {
                return None;
            }
            bands.push(EncodedBand {
                row_start: r0,
                row_end: r1,
                jpeg: band,
                rows: band_rows,
            });
        }

        let (jpeg, rows) = assemble_rows(&self.jpeg[..self.header_len], total_rows, |index| {
            if let Some(prev_index) = reused[index] {
                return &self.jpeg[self.rows[prev_index].clone()];
            }
            for band in &bands {
                if (band.row_start..band.row_end).contains(&index) {
                    return &band.jpeg[band.rows[index - band.row_start].clone()];
                }
            }
            &[]
        });
        self.jpeg = jpeg;
        self.rows = rows;
        self.hashes = new_hashes;
        Some(&self.jpeg)
    }
}

fn mcu_side(sampling: ChromaSampling) -> u32 {
    match sampling {
        ChromaSampling::Full => 8,
        ChromaSampling::HalfWidthHalfHeight => 16,
    }
}

// https://www.w3.org/Graphics/JPEG/itu-t81.pdf — B.2.4.4 DRI restart interval set to one MCU row.
fn encode_with_restarts(
    rgba: &[u8],
    width: u32,
    height: u32,
    options: EncodeOptions,
) -> Option<Vec<u8>> {
    if width == 0 || height == 0 {
        return None;
    }
    let width_u16 = u16::try_from(width).ok()?;
    let height_u16 = u16::try_from(height).ok()?;
    let mcu = mcu_side(options.chroma_sampling);
    let restart_interval = u16::try_from(width.div_ceil(mcu)).ok()?;
    let pixels = composite(rgba, options.backdrop);
    let mut out = Vec::new();
    let mut encoder = Encoder::new(&mut out, options.quality.0);
    encoder.set_sampling_factor(match options.chroma_sampling {
        ChromaSampling::Full => SamplingFactor::R_4_4_4,
        ChromaSampling::HalfWidthHalfHeight => SamplingFactor::R_4_2_0,
    });
    encoder.set_chroma_subsampling_method(ChromaSubsamplingMethod::Average);
    encoder.set_restart_interval(restart_interval);
    encoder
        .encode(&pixels, width_u16, height_u16, ColorType::Rgba)
        .ok()?;
    Some(out)
}

// https://www.w3.org/Graphics/JPEG/itu-t81.pdf — B.1.1.2 marker syntax: SOI (D8), SOS (DA), RST0..RST7 (D0..D7), EOI (D9), stuffed 0xFF 0x00.
fn split_jpeg_rows(bytes: &[u8]) -> Option<(usize, Vec<Range<usize>>)> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut i = 2;
    let header_len = loop {
        while i < bytes.len() && bytes[i] != 0xFF {
            i += 1;
        }
        while i < bytes.len() && bytes[i] == 0xFF {
            i += 1;
        }
        let marker = *bytes.get(i)?;
        i += 1;
        if marker == 0xD8 || marker == 0xD9 || marker == 0x01 || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        let len_hi = *bytes.get(i)?;
        let len_lo = *bytes.get(i + 1)?;
        let length = usize::from(u16::from_be_bytes([len_hi, len_lo]));
        if length < 2 {
            return None;
        }
        i = i.checked_add(length)?;
        if i > bytes.len() {
            return None;
        }
        if marker == 0xDA {
            break i;
        }
    };

    let mut rows = Vec::new();
    let mut start = header_len;
    let mut pos = header_len;
    while pos < bytes.len() {
        let offset = bytes[pos..].iter().position(|&b| b == 0xFF)?;
        let ff_pos = pos + offset;
        let mut after_ff = ff_pos + 1;
        while after_ff < bytes.len() && bytes[after_ff] == 0xFF {
            after_ff += 1;
        }
        let marker = *bytes.get(after_ff)?;
        if marker == 0x00 {
            pos = after_ff + 1;
            continue;
        }
        if (0xD0..=0xD7).contains(&marker) {
            rows.push(start..ff_pos);
            start = after_ff + 1;
            pos = start;
            continue;
        }
        if marker == 0xD9 {
            rows.push(start..ff_pos);
            return Some((header_len, rows));
        }
        return None;
    }
    None
}

// https://www.w3.org/Graphics/JPEG/itu-t81.pdf — E.1.4 restart markers cycle modulo 8 (RST0..RST7).
fn assemble_rows<'a>(
    header: &[u8],
    row_count: usize,
    segment: impl Fn(usize) -> &'a [u8],
) -> (Vec<u8>, Vec<Range<usize>>) {
    let mut total = header.len() + 2;
    for index in 0..row_count {
        total += segment(index).len();
        if index > 0 {
            total += 2;
        }
    }
    let mut out = Vec::with_capacity(total);
    let mut rows = Vec::with_capacity(row_count);
    out.extend_from_slice(header);
    for index in 0..row_count {
        if index > 0 {
            let rst = u8::try_from((index - 1) % 8).unwrap_or(0);
            out.extend_from_slice(&[0xFF, 0xD0 + rst]);
        }
        let start = out.len();
        out.extend_from_slice(segment(index));
        rows.push(start..out.len());
    }
    out.extend_from_slice(&[0xFF, 0xD9]);
    (out, rows)
}

fn hash_mcu_rows(rgba: &[u8], width: u32, height: u32, mcu: u32) -> Vec<(u64, u64)> {
    let stride = width as usize * 4;
    let mcu_usize = mcu as usize;
    let height_usize = height as usize;
    let row_count = height.div_ceil(mcu) as usize;
    let mut hashes = Vec::with_capacity(row_count);
    for row in 0..row_count {
        let py0 = row * mcu_usize;
        let py1 = (py0 + mcu_usize).min(height_usize);
        let slice = rgba.get(py0 * stride..py1 * stride).unwrap_or(&[]);
        hashes.push(hash_band(slice, py1 - py0));
    }
    hashes
}

fn hash_band(bytes: &[u8], row_height: usize) -> (u64, u64) {
    let mut h1 = 0xcbf2_9ce4_8422_2325_u64 ^ (row_height as u64);
    let mut h2 = 0x9e37_79b9_7f4a_7c15_u64 ^ ((bytes.len() as u64).rotate_left(17));
    let (chunks, tail) = bytes.as_chunks::<8>();
    for chunk in chunks {
        let word = u64::from_le_bytes(*chunk);
        h1 = (h1.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
        h2 = (h2 ^ word).wrapping_mul(0x0100_0000_01b3);
    }
    if !tail.is_empty() {
        let mut last = [0u8; 8];
        last[..tail.len()].copy_from_slice(tail);
        let word = u64::from_le_bytes(last);
        h1 = (h1.rotate_left(5) ^ word).wrapping_mul(0x517c_c1b7_2722_0a95);
        h2 = (h2 ^ word).wrapping_mul(0x0100_0000_01b3);
    }
    (h1, h2)
}
