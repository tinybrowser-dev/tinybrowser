mod blitz;
mod png;
mod providers;

pub(crate) use blitz::{
    INVALID_BASE_URL, MAX_VIEWPORT_SIDE, ScenePainter, blitz_base_url, resolve_until_settled,
};
pub(crate) use png::encode_screenshot;
pub(crate) use providers::{BlitzFetch, BlitzHandler, TinyNetProvider, TinyShell};

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-startScreencast — maxWidth/maxHeight bound the frame, so the snapshot scales to fit both bounds and keeps the surface aspect ratio.
pub(crate) fn scale_to_fit(
    image: RgbaImage,
    max_width: Option<u32>,
    max_height: Option<u32>,
) -> Result<RgbaImage, RenderError> {
    let mut scale = 1.0_f64;
    if let Some(max_width) = max_width.filter(|max| *max > 0) {
        scale = scale.min(f64::from(max_width) / f64::from(image.width));
    }
    if let Some(max_height) = max_height.filter(|max| *max > 0) {
        scale = scale.min(f64::from(max_height) / f64::from(image.height));
    }
    if scale >= 1.0 {
        return Ok(image);
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the scaled side is a positive value bounded by the original u32 side"
    )]
    let width = ((f64::from(image.width) * scale).round() as u32).max(1);
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the scaled side is a positive value bounded by the original u32 side"
    )]
    let height = ((f64::from(image.height) * scale).round() as u32).max(1);
    if width == image.width && height == image.height {
        return Ok(image);
    }
    let source = image::RgbaImage::from_raw(image.width, image.height, image.data)
        .ok_or(RenderError::InvalidViewport)?;
    let scaled = image::imageops::resize(
        &source,
        width,
        height,
        image::imageops::FilterType::Triangle,
    );
    Ok(RgbaImage {
        width,
        height,
        data: scaled.into_raw(),
    })
}

// https://html.spec.whatwg.org/multipage/rendering.html#images
const DEFAULT_OBJECT_WIDTH: u32 = 300;
const DEFAULT_OBJECT_HEIGHT: u32 = 150;

// https://svgwg.org/svg2-draft/coords.html#SizingSVGInCSS — viewBox-only SVG without width/height reports the 300x150 default natural size, matching Chromium
pub(crate) fn svg_natural_size(svg: &blitz_dom::node::SvgImageData) -> (u32, u32) {
    let dims = &svg.intrinsic_dimensions;
    if let (Some(width), Some(height)) = (dims.width, dims.height)
        && let (Some(width), Some(height)) = (absolute_px(width), absolute_px(height))
    {
        return (width, height);
    }
    (DEFAULT_OBJECT_WIDTH, DEFAULT_OBJECT_HEIGHT)
}

fn absolute_px(length: svgtypes::Length) -> Option<u32> {
    use svgtypes::LengthUnit;
    let px = match length.unit {
        LengthUnit::None | LengthUnit::Px => length.number,
        LengthUnit::In => length.number * 96.0,
        LengthUnit::Cm => length.number * 96.0 / 2.54,
        LengthUnit::Mm => length.number * 96.0 / 25.4,
        LengthUnit::Pt => length.number * 96.0 / 72.0,
        LengthUnit::Pc => length.number * 16.0,
        LengthUnit::Em | LengthUnit::Ex | LengthUnit::Percent => return None,
    };
    if !px.is_finite() || px <= 0.0 {
        return None;
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "finite and positive; `as` saturates at u32::MAX instead of wrapping"
    )]
    Some(px.floor() as u32)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub data: Vec<u8>,
}

impl RgbaImage {
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_precision_loss,
        reason = "coordinates are clamped to the capped image bounds, well below u32"
    )]
    pub(crate) fn crop(
        &self,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    ) -> Result<Self, RenderError> {
        let image_width = self.width as f32;
        let image_height = self.height as f32;
        let left = x.max(0.0).min(image_width).floor();
        let top = y.max(0.0).min(image_height).floor();
        let right = (x + width).max(left).min(image_width).ceil();
        let bottom = (y + height).max(top).min(image_height).ceil();
        let crop_width = (right - left) as u32;
        let crop_height = (bottom - top) as u32;
        if crop_width == 0 || crop_height == 0 {
            return Err(RenderError::InvalidCrop);
        }
        let left = left as u32;
        let top = top as u32;
        let mut data = Vec::with_capacity((crop_width * crop_height * 4) as usize);
        for row in 0..crop_height {
            let start = (((top + row) * self.width + left) * 4) as usize;
            let end = start + (crop_width * 4) as usize;
            data.extend_from_slice(&self.data[start..end]);
        }
        Ok(Self {
            width: crop_width,
            height: crop_height,
            data,
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RenderError {
    InvalidViewport,
    TooLarge,
    Encode,
    InvalidCrop,
}

impl std::fmt::Display for RenderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidViewport => f.write_str("invalid viewport"),
            Self::TooLarge => f.write_str("render output exceeds the size cap"),
            Self::Encode => f.write_str("png encoding failed"),
            Self::InvalidCrop => f.write_str("crop rectangle is empty"),
        }
    }
}

impl std::error::Error for RenderError {}

#[cfg(test)]
mod tests {
    use super::{RgbaImage, encode_screenshot};
    use crate::protocol::ScreenshotFormat;

    #[test]
    fn fast_png_matches_the_frame_pixels() {
        let width = 37;
        let height = 23;
        let mut state = 0x1234_5678_u32;
        let mut data = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..width * height {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            data.extend_from_slice(&state.to_le_bytes());
        }
        let image = RgbaImage {
            width,
            height,
            data: data.clone(),
        };
        let encoded = encode_screenshot(&image, ScreenshotFormat::Png).expect("encode");
        assert_eq!(&encoded[..8], b"\x89PNG\r\n\x1a\n");

        let decoder = png::Decoder::new(std::io::Cursor::new(&encoded));
        let mut reader = decoder.read_info().expect("header");
        let mut pixels = vec![0; reader.output_buffer_size().expect("buffer size")];
        let info = reader.next_frame(&mut pixels).expect("frame");
        pixels.truncate(info.buffer_size());
        assert_eq!((info.width, info.height), (width, height));
        assert_eq!(pixels, data);
    }
}
