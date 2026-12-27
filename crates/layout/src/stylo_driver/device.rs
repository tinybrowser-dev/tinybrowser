use std::hash::BuildHasher;
use std::sync::{Arc, Mutex};

use bitflags::bitflags;
use dom::shell::{
    ColorScheme, ContrastPreference, PointerAccuracy, PointerOverrides, ReducedMotionPreference,
    ReducedTransparencyPreference, Viewport,
};
use parley::FontContext;
use selectors::matching::QuirksMode;
use servo_style::device::Device;
use servo_style::device::servo::MediaData;
use servo_style::media_queries::MediaType;
use servo_style::properties::ComputedValues;
use servo_style::properties::style_structs::Font;
use servo_style::queries::values::{
    PrefersColorScheme, PrefersContrast, PrefersReducedMotion, PrefersReducedTransparency,
};
use servo_style::servo::media_features::PointerCapabilities;

use crate::text::parley::document::LayoutFontMetricsProvider;

bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub(crate) struct DeviceChanges: u8 {
        const VIEWPORT_SIZE = 0b0000_0001;
        const SCALE = 0b0000_0010;
        const COLOR_SCHEME = 0b0000_0100;
        const MEDIA_TYPE = 0b0000_1000;
        const MEDIA_FEATURES = 0b0001_0000;
    }
}

impl DeviceChanges {
    #[expect(
        clippy::float_cmp,
        reason = "exact CSS default/identity float comparison"
    )]
    pub(crate) fn from_viewports(old: &Viewport, new: &Viewport) -> Self {
        let mut changes = Self::empty();
        if old.logical_size() != new.logical_size() {
            changes |= Self::VIEWPORT_SIZE;
        }
        if old.scale_f64() != new.scale_f64() {
            changes |= Self::SCALE;
        }
        if old.color_scheme != new.color_scheme {
            changes |= Self::COLOR_SCHEME;
        }
        if old.media_overrides != new.media_overrides {
            changes |= Self::MEDIA_FEATURES;
        }
        changes
    }
}

pub(crate) fn make_device(
    viewport: &Viewport,
    media_type: MediaType,
    font_ctx: Arc<Mutex<FontContext>>,
) -> Device {
    Device::new(
        ComputedValues::initial_values_with_font_override(Font::initial_values()),
        Box::new(LayoutFontMetricsProvider { font_ctx }),
        "Submit Query".into(),
        document_random_hasher_key(),
        make_media_data(viewport, media_type),
    )
}

fn document_random_hasher_key() -> (u64, u64) {
    let state = std::collections::hash_map::RandomState::new();
    (state.hash_one(0u8), state.hash_one(1u8))
}

/// <https://drafts.csswg.org/mediaqueries-5/#pointer>
fn pointer_capabilities(overrides: PointerOverrides) -> PointerCapabilities {
    let mut capabilities = PointerCapabilities::default();
    if let Some(accuracy) = overrides.accuracy {
        capabilities.remove(PointerCapabilities::COARSE | PointerCapabilities::FINE);
        capabilities.insert(match accuracy {
            PointerAccuracy::None => PointerCapabilities::empty(),
            PointerAccuracy::Coarse => PointerCapabilities::COARSE,
            PointerAccuracy::Fine => PointerCapabilities::FINE,
        });
    }
    if let Some(can_hover) = overrides.can_hover {
        capabilities.set(PointerCapabilities::HOVER, can_hover);
    }
    capabilities
}

pub(crate) fn make_media_data(viewport: &Viewport, media_type: MediaType) -> MediaData {
    let (width, height) = viewport.logical_size();
    let viewport_size = euclid::Size2D::new(width, height);
    let device_pixel_ratio = euclid::Scale::new(viewport.scale());
    MediaData {
        media_type,
        viewport_size,
        device_size: viewport_size * device_pixel_ratio,
        device_pixel_ratio,
        quirks_mode: QuirksMode::NoQuirks,
        prefers_color_scheme: match viewport.color_scheme {
            ColorScheme::Light => PrefersColorScheme::Light,
            ColorScheme::Dark => PrefersColorScheme::Dark,
        },
        prefers_contrast: match viewport.media_overrides.prefers_contrast {
            ContrastPreference::NoPreference => PrefersContrast::NoPreference,
            ContrastPreference::More => PrefersContrast::More,
            ContrastPreference::Less => PrefersContrast::Less,
            ContrastPreference::Custom => PrefersContrast::Custom,
        },
        prefers_reduced_motion: match viewport.media_overrides.prefers_reduced_motion {
            ReducedMotionPreference::NoPreference => PrefersReducedMotion::NoPreference,
            ReducedMotionPreference::Reduce => PrefersReducedMotion::Reduce,
        },
        prefers_reduced_transparency: match viewport.media_overrides.prefers_reduced_transparency {
            ReducedTransparencyPreference::NoPreference => PrefersReducedTransparency::NoPreference,
            ReducedTransparencyPreference::Reduce => PrefersReducedTransparency::Reduce,
        },
        primary_pointer_capabilities: pointer_capabilities(
            viewport.media_overrides.primary_pointer,
        ),
        all_pointer_capabilities: pointer_capabilities(viewport.media_overrides.all_pointers),
    }
}
