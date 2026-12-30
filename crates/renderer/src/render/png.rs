use image::ImageEncoder;
use png::{BitDepth, ColorType, Compression, Encoder, Filter};

use crate::protocol::ScreenshotFormat;
use crate::render::{RenderError, RgbaImage};

pub fn encode_screenshot(
    image: &RgbaImage,
    format: ScreenshotFormat,
) -> Result<Vec<u8>, RenderError> {
    encode_rgba(&image.data, image.width, image.height, format)
}

pub fn encode_rgba(
    rgba: &[u8],
    width: u32,
    height: u32,
    format: ScreenshotFormat,
) -> Result<Vec<u8>, RenderError> {
    match format {
        ScreenshotFormat::Png => encode_png_slice(rgba, width, height),
        ScreenshotFormat::Jpeg { quality } => encode_jpeg_slice(rgba, width, height, quality),
        ScreenshotFormat::Webp => encode_webp_slice(rgba, width, height),
    }
}

fn encode_png_slice(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, RenderError> {
    let mut out = Vec::new();
    {
        let mut encoder = Encoder::new(&mut out, width, height);
        encoder.set_color(ColorType::Rgba);
        encoder.set_depth(BitDepth::Eight);
        encoder.set_compression(Compression::Fast);
        // https://www.w3.org/TR/png-3/#9Filter-types — Paeth predicts from the left, above, and above-left byte and shrinks UI rows without the per-row trial encodes of Adaptive
        encoder.set_filter(Filter::Paeth);
        let mut writer = encoder.write_header().map_err(|_| RenderError::Encode)?;
        writer
            .write_image_data(rgba)
            .map_err(|_| RenderError::Encode)?;
    }
    Ok(out)
}

// https://source.chromium.org/chromium/chromium/src/+/main:ui/gfx/codec/jpeg_codec.cc — Chromium encodes every screenshot and screencast frame as 4:2:0, at any quality.
pub(crate) fn screenshot_jpeg_options(quality: u8) -> jpeg::EncodeOptions {
    jpeg::EncodeOptions {
        quality: jpeg::Quality::new(quality),
        chroma_sampling: jpeg::ChromaSampling::HalfWidthHalfHeight,
        backdrop: jpeg::Backdrop::White,
    }
}

fn encode_jpeg_slice(
    rgba: &[u8],
    width: u32,
    height: u32,
    quality: u8,
) -> Result<Vec<u8>, RenderError> {
    jpeg::encode(rgba, width, height, screenshot_jpeg_options(quality)).ok_or(RenderError::Encode)
}

fn encode_webp_slice(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, RenderError> {
    let mut out = Vec::new();
    let encoder = image::codecs::webp::WebPEncoder::new_lossless(&mut out);
    encoder
        .write_image(rgba, width, height, image::ExtendedColorType::Rgba8)
        .map_err(|_| RenderError::Encode)?;
    Ok(out)
}
