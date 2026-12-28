use std::sync::Arc;

use kurbo::Rect as KurboRect;
use linebender_resource_handle::Blob;
use servo_style::servo_arc::Arc as ServoArc;
use servo_style::url::{ComputedUrl, UrlModifiers};
use style::request_modifiers;
use taffy::{Cache, prelude::Layout};
use url::Url;

use crate::document::ImageKey;
use crate::svg::SvgImageData;
use crate::text::parley::TextBrush;

#[derive(Debug, Clone)]
pub struct LayoutData {
    pub cache: Cache,
    pub unrounded_layout: Layout,
    pub final_layout: Layout,
    pub scrollable_overflow: KurboRect,
    pub writing_mode: crate::stylo_taffy::WritingMode,
}

impl LayoutData {
    #[must_use]
    pub const fn new() -> Self {
        Self {
            cache: Cache::new(),
            unrounded_layout: Layout::new(),
            final_layout: Layout::new(),
            scrollable_overflow: KurboRect::ZERO,
            writing_mode: crate::stylo_taffy::WritingMode::empty(),
        }
    }
}

impl Default for LayoutData {
    fn default() -> Self {
        Self::new()
    }
}

pub static DEFAULT_LAYOUT_DATA: LayoutData = LayoutData::new();

#[derive(Debug, Clone, PartialEq)]
pub struct RasterImageData {
    pub width: u32,
    pub height: u32,
    pub data: Blob<u8>,
}
impl RasterImageData {
    #[must_use]
    pub fn new(width: u32, height: u32, data: Arc<Vec<u8>>) -> Self {
        Self {
            width,
            height,
            data: Blob::new(data),
        }
    }
}

#[derive(Debug, Clone)]
pub enum ImageData {
    Raster(RasterImageData),
    Svg(SvgImageData),
    None,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Status {
    Ok,
    Error,
    Loading,
}

// https://drafts.csswg.org/css-values-5/#request-url-modifiers
#[derive(Debug, Clone, PartialEq)]
pub struct StyleImageUrl {
    url: ServoArc<Url>,
    modifiers: Option<ServoArc<UrlModifiers>>,
}

impl StyleImageUrl {
    pub(crate) fn of(url: &ComputedUrl) -> Option<Self> {
        match url {
            ComputedUrl::Valid(url, modifiers) => Some(Self {
                url: url.clone(),
                modifiers: modifiers.clone(),
            }),
            ComputedUrl::Invalid(..) => None,
        }
    }

    pub(crate) fn key(&self) -> ImageKey {
        let modifiers = self.modifiers.as_deref();
        ImageKey {
            url: (*self.url).clone(),
            crossorigin: modifiers.and_then(request_modifiers::cors_setting),
            integrity: modifiers.and_then(|modifiers| modifiers.integrity.clone()),
            referrer_policy: modifiers.and_then(request_modifiers::referrer_policy),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ImageResourceData {
    pub url: StyleImageUrl,
    pub status: Status,
    pub image: ImageData,
}

impl ImageResourceData {
    #[must_use]
    pub fn new(url: StyleImageUrl) -> Self {
        Self {
            url,
            status: Status::Loading,
            image: ImageData::None,
        }
    }
}

#[derive(Clone)]
pub struct ListItemLayout {
    pub marker: Marker,
    pub position: ListItemLayoutPosition,
    pub content_box_subpixel_offset: taffy::Point<f32>,
}

#[derive(Debug, PartialEq, Clone)]
pub enum Marker {
    Char(char),
    String(String),
}

#[derive(Clone)]
pub enum ListItemLayoutPosition {
    Inside,
    Outside(Box<parley::Layout<TextBrush>>),
}

impl std::fmt::Debug for ListItemLayout {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "ListItemLayout - marker {:?}", self.marker)
    }
}
