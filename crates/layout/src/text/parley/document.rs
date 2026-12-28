use std::sync::{Arc, Mutex};

use super::inline::ContentArea;
use super::stylo_to_parley;
use app_units::Au;
use parley::fontique::{Query, QueryFont, QueryStatus};
use parley::{FontContext, FontVariation};
use servo_style::properties::style_structs::Font as FontStyles;
use servo_style::{
    device::servo::FontMetricsProvider,
    font_metrics::FontMetrics,
    values::computed::{CSSPixelLength, font::QueryFontMetricsFlags},
};
use skrifa::MetadataProvider as _;
use skrifa::charmap::Charmap;
use skrifa::instance::{LocationRef, Size};
use skrifa::metrics::{GlyphMetrics, Metrics};

fn query_for_font_styles<'a>(
    font_ctx: &'a mut FontContext,
    font_styles: &'a FontStyles,
) -> parley::fontique::Query<'a> {
    use parley::fontique::Attributes;

    let mut query = font_ctx.collection.query(&mut font_ctx.source_cache);
    let families = &font_styles.font_family.families;
    let fallback = stylo_to_parley::fallback_font_family(families);
    query.set_families(
        families
            .iter()
            .map(stylo_to_parley::query_font_family)
            .chain(fallback.map(parley::fontique::QueryFamily::Generic)),
    );
    query.set_attributes(Attributes {
        width: stylo_to_parley::font_width(font_styles.font_width),
        weight: stylo_to_parley::font_weight(font_styles.font_weight),
        style: stylo_to_parley::font_style(font_styles.font_style),
    });
    query
}

/// <https://drafts.csswg.org/css-inline-3/#content-area>
pub(crate) fn content_area(
    font_ctx: &mut FontContext,
    font_styles: &FontStyles,
    scale: f32,
) -> ContentArea {
    let font_size = font_styles.font_size.used_size.0.px();
    let variations = stylo_to_parley::font_variations(font_styles, font_size);
    query_for_font_styles(font_ctx, font_styles)
        .first_available_font()
        .and_then(|font| {
            let font_ref = skrifa::FontRef::from_index(font.blob.as_ref(), font.index).ok()?;
            let location = location_of(&font_ref, &variations);
            let size = Size::new(font_size * scale);
            let metrics = Metrics::new(&font_ref, size, LocationRef::from(&location));
            Some(ContentArea {
                ascent: metrics.ascent.round(),
                descent: (-metrics.descent).round(),
            })
        })
        .unwrap_or(ContentArea {
            ascent: 0.0,
            descent: 0.0,
        })
}

/// <https://html.spec.whatwg.org/multipage/rendering.html#converting-a-character-width-to-pixels>
pub(crate) fn character_widths(
    font_ctx: &mut FontContext,
    font_styles: &FontStyles,
    font_size: f32,
) -> (f32, f32) {
    let variations = stylo_to_parley::font_variations(font_styles, font_size);
    let mut query = query_for_font_styles(font_ctx, font_styles);
    let zero = advance_of(&mut query, '0', font_size, &variations).unwrap_or(font_size / 2.0);
    let metrics = find_font_for(&mut query, ' ').and_then(|font| {
        let font_ref = skrifa::FontRef::from_index(font.blob.as_ref(), font.index).ok()?;
        let location = location_of(&font_ref, &variations);
        Some(Metrics::new(
            &font_ref,
            Size::new(font_size),
            LocationRef::from(&location),
        ))
    });
    let average = metrics
        .as_ref()
        .and_then(|metrics| metrics.average_width)
        .filter(|width| *width > 0.0)
        .unwrap_or(zero);
    let maximum = metrics
        .and_then(|metrics| metrics.max_width)
        .filter(|width| *width > 0.0)
        .unwrap_or(average);
    (average, maximum)
}

fn location_of(
    font_ref: &skrifa::FontRef<'_>,
    variations: &[FontVariation],
) -> skrifa::instance::Location {
    font_ref.axes().location(
        variations
            .iter()
            .map(|v| (skrifa::Tag::from_be_bytes(v.tag.to_bytes()), v.value)),
    )
}

fn find_font_for(query: &mut Query, ch: char) -> Option<QueryFont> {
    let mut font = None;
    query.matches_with(|q_font: &QueryFont| {
        let Ok(font_ref) = skrifa::FontRef::from_index(q_font.blob.as_ref(), q_font.index) else {
            return QueryStatus::Continue;
        };

        let charmap = font_ref.charmap();
        if charmap.map(ch).is_some() {
            font = Some(q_font.clone());
            QueryStatus::Stop
        } else {
            QueryStatus::Continue
        }
    });
    font
}

fn advance_of(
    query: &mut Query,
    ch: char,
    font_size: f32,
    variations: &[FontVariation],
) -> Option<f32> {
    let font = find_font_for(query, ch)?;
    let font_ref = skrifa::FontRef::from_index(font.blob.as_ref(), font.index).ok()?;
    let location = location_of(&font_ref, variations);
    let location_ref = LocationRef::from(&location);
    let upem = Metrics::new(&font_ref, Size::unscaled(), location_ref).units_per_em;
    if upem == 0 {
        return None;
    }
    let glyph_metrics = GlyphMetrics::new(&font_ref, Size::unscaled(), location_ref);
    let char_map = Charmap::new(&font_ref);
    let glyph_id = char_map.map(ch)?;
    let advance = glyph_metrics.advance_width(glyph_id)?;
    Some(advance * (font_size / f32::from(upem)))
}

#[derive(Clone)]
pub(crate) struct LayoutFontMetricsProvider {
    pub(crate) font_ctx: Arc<Mutex<FontContext>>,
}

impl core::fmt::Debug for LayoutFontMetricsProvider {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "LayoutFontMetricsProvider")
    }
}

impl FontMetricsProvider for LayoutFontMetricsProvider {
    fn query_font_metrics(
        &self,
        _vertical: bool,
        font_styles: &FontStyles,
        font_size: CSSPixelLength,
        _flags: QueryFontMetricsFlags,
    ) -> FontMetrics {
        let mut font_ctx = self.font_ctx.lock().unwrap();
        let font_ctx = &mut *font_ctx;

        let mut query = query_for_font_styles(font_ctx, font_styles);

        let variations = stylo_to_parley::font_variations(font_styles, font_size.px());

        #[expect(
            clippy::items_after_statements,
            reason = "local helper item scoped near its CSS calculation"
        )]
        fn metrics_of(
            query: &mut Query,
            ch: char,
            font_size: Size,
            variations: &[FontVariation],
        ) -> Option<(f32, Option<f32>, Option<f32>)> {
            let font = find_font_for(query, ch)?;
            let font_ref = skrifa::FontRef::from_index(font.blob.as_ref(), font.index).ok()?;
            let location = location_of(&font_ref, variations);
            let location_ref = LocationRef::from(&location);
            let metrics = Metrics::new(&font_ref, font_size, location_ref);
            Some((metrics.ascent, metrics.x_height, metrics.cap_height))
        }

        let zero_advance = advance_of(&mut query, '0', font_size.px(), &variations);
        let ic_advance = advance_of(&mut query, '\u{6C34}', font_size.px(), &variations);
        let (ascent, x_height, cap_height) =
            metrics_of(&mut query, ' ', Size::new(font_size.px()), &variations)
                .unwrap_or((0.0, None, None));

        FontMetrics {
            ascent: CSSPixelLength::new(ascent),
            x_height: x_height.filter(|xh| *xh != 0.0).map(CSSPixelLength::new),
            cap_height: cap_height.map(CSSPixelLength::new),
            zero_advance_measure: zero_advance.map(CSSPixelLength::new),
            ic_width: ic_advance.map(CSSPixelLength::new),
            script_percent_scale_down: None,
            script_script_percent_scale_down: None,
        }
    }

    // https://drafts.csswg.org/css-inline-3/#valdef-line-height-normal
    fn normal_line_height(&self, font_styles: &FontStyles) -> CSSPixelLength {
        let mut font_ctx = self.font_ctx.lock().unwrap();
        let font_size = font_styles.font_size.used_size.0.px();
        let variations = stylo_to_parley::font_variations(font_styles, font_size);
        let height = query_for_font_styles(&mut font_ctx, font_styles)
            .first_available_font()
            .and_then(|font| {
                let font_ref = skrifa::FontRef::from_index(font.blob.as_ref(), font.index).ok()?;
                let location = location_of(&font_ref, &variations);
                let metrics = Metrics::new(
                    &font_ref,
                    Size::new(font_size),
                    LocationRef::from(&location),
                );
                Some(metrics.ascent.round() + (-metrics.descent).round() + metrics.leading.round())
            })
            .unwrap_or(0.0);
        CSSPixelLength::new(height)
    }

    fn base_size_for_generic(
        &self,
        generic: servo_style::values::computed::font::GenericFontFamily,
    ) -> servo_style::values::computed::Length {
        let size = match generic {
            servo_style::values::computed::font::GenericFontFamily::Monospace => 13.0,
            _ => 16.0,
        };
        servo_style::values::computed::Length::from(Au::from_f32_px(size))
    }
}
