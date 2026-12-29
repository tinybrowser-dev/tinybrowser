use image::ImageEncoder;
use png::{BitDepth, ColorType, Compression, Encoder, Filter};

use crate::protocol::ScreenshotFormat;
use crate::render::{RenderError, RgbaImage};

pub fn encode_screenshot(
    image: &RgbaImage,
    format: ScreenshotFormat,
) -> Result<Vec<u8>, RenderError> {
    match format {
        ScreenshotFormat::Png => encode_png(image),
        ScreenshotFormat::Jpeg { quality } => encode_jpeg(image, quality),
        ScreenshotFormat::Webp => encode_webp(image),
    }
}

pub fn encode_png(image: &RgbaImage) -> Result<Vec<u8>, RenderError> {
    let mut out = Vec::new();
    {
        let mut encoder = Encoder::new(&mut out, image.width, image.height);
        encoder.set_color(ColorType::Rgba);
        encoder.set_depth(BitDepth::Eight);
        encoder.set_compression(Compression::Fast);
        // https://www.w3.org/TR/png-3/#9Filter-types — Paeth predicts from the left, above, and above-left byte and shrinks UI rows without the per-row trial encodes of Adaptive
        encoder.set_filter(Filter::Paeth);
        let mut writer = encoder.write_header().map_err(|_| RenderError::Encode)?;
        writer
            .write_image_data(&image.data)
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

fn encode_jpeg(image: &RgbaImage, quality: u8) -> Result<Vec<u8>, RenderError> {
    jpeg::encode(
        &image.data,
        image.width,
        image.height,
        screenshot_jpeg_options(quality),
    )
    .ok_or(RenderError::Encode)
}

fn encode_webp(image: &RgbaImage) -> Result<Vec<u8>, RenderError> {
    let mut out = Vec::new();
    let encoder = image::codecs::webp::WebPEncoder::new_lossless(&mut out);
    encoder
        .write_image(
            &image.data,
            image.width,
            image.height,
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|_| RenderError::Encode)?;
    Ok(out)
}
