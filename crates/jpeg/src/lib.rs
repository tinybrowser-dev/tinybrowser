mod rows;

use std::borrow::Cow;

use jpeg_encoder::{ChromaSubsamplingMethod, ColorType, Encoder, SamplingFactor};

pub use rows::RowCache;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Quality(u8);

impl Quality {
    #[must_use]
    pub fn new(quality: u8) -> Self {
        Self(quality.clamp(1, 100))
    }

    #[must_use]
    pub fn is_maximum(self) -> bool {
        self.0 == 100
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChromaSampling {
    Full,
    HalfWidthHalfHeight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backdrop {
    Black,
    White,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EncodeOptions {
    pub quality: Quality,
    pub chroma_sampling: ChromaSampling,
    pub backdrop: Backdrop,
}

// https://www.w3.org/Graphics/JPEG/itu-t81.pdf — `rgba` holds straight alpha. JPEG has no alpha channel, so translucent pixels are composited over the backdrop. A side longer than 65535 does not fit the frame header (B.2.2) and gives `None`.
#[must_use]
pub fn encode(rgba: &[u8], width: u32, height: u32, options: EncodeOptions) -> Option<Vec<u8>> {
    let width = u16::try_from(width).ok()?;
    let height = u16::try_from(height).ok()?;
    let pixels = composite(rgba, options.backdrop);
    let mut out = Vec::new();
    let mut encoder = Encoder::new(&mut out, options.quality.0);
    encoder.set_sampling_factor(match options.chroma_sampling {
        ChromaSampling::Full => SamplingFactor::R_4_4_4,
        ChromaSampling::HalfWidthHalfHeight => SamplingFactor::R_4_2_0,
    });
    encoder.set_chroma_subsampling_method(ChromaSubsamplingMethod::Average);
    encoder
        .encode(&pixels, width, height, ColorType::Rgba)
        .ok()?;
    Some(out)
}

pub(crate) fn composite(rgba: &[u8], backdrop: Backdrop) -> Cow<'_, [u8]> {
    let mut pixels = Cow::Borrowed(rgba);
    if rgba
        .as_chunks::<4>()
        .0
        .iter()
        .all(|pixel| pixel[3] == u8::MAX)
    {
        return pixels;
    }
    let backdrop = match backdrop {
        Backdrop::Black => 0,
        Backdrop::White => u16::from(u8::MAX),
    };
    for [red, green, blue, alpha] in pixels.to_mut().as_chunks_mut::<4>().0 {
        let coverage = u16::from(*alpha);
        for channel in [red, green, blue] {
            let value =
                (u16::from(*channel) * coverage + backdrop * (u16::from(u8::MAX) - coverage) + 127)
                    / 255;
            *channel = u8::try_from(value).unwrap_or(u8::MAX);
        }
        *alpha = u8::MAX;
    }
    pixels
}
