use std::io::Cursor;

use image::error::{LimitError, LimitErrorKind};
use image::{DynamicImage, ImageDecoder as _, ImageError, ImageReader, ImageResult, RgbaImage};

const MAX_RGBA_BYTES: u64 = 192 * 1024 * 1024;

// https://html.spec.whatwg.org/multipage/images.html#img-decoding-process
pub fn decode_rgba(bytes: &[u8]) -> ImageResult<RgbaImage> {
    let mut reader = ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .map_err(ImageError::IoError)?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_RGBA_BYTES);
    reader.limits(limits);
    let decoder = reader.into_decoder()?;
    let (width, height) = decoder.dimensions();
    let rgba_bytes = u64::from(width) * u64::from(height) * 4;
    if rgba_bytes.max(decoder.total_bytes()) > MAX_RGBA_BYTES {
        return Err(ImageError::Limits(LimitError::from_kind(
            LimitErrorKind::InsufficientMemory,
        )));
    }
    Ok(into_rgba(DynamicImage::from_decoder(decoder)?))
}

fn into_rgba(image: DynamicImage) -> RgbaImage {
    match image {
        DynamicImage::ImageRgba8(image) => image,
        DynamicImage::ImageRgb8(image) => {
            let (width, height) = image.dimensions();
            expand(width, height, &image, |&[r, g, b]| [r, g, b, 255])
        }
        DynamicImage::ImageLuma8(image) => {
            let (width, height) = image.dimensions();
            expand(width, height, &image, |&[y]| [y, y, y, 255])
        }
        DynamicImage::ImageLumaA8(image) => {
            let (width, height) = image.dimensions();
            expand(width, height, &image, |&[y, a]| [y, y, y, a])
        }
        other => other.into_rgba8(),
    }
}

fn expand<const CHANNELS: usize>(
    width: u32,
    height: u32,
    samples: &[u8],
    to_rgba: impl Fn(&[u8; CHANNELS]) -> [u8; 4],
) -> RgbaImage {
    let mut expanded = RgbaImage::new(width, height);
    for (pixel, sample) in expanded
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(samples.as_chunks::<CHANNELS>().0)
    {
        *pixel = to_rgba(sample);
    }
    expanded
}
