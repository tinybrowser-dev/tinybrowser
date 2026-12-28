use dom::NodeId;
use std::borrow::Cow;

use servo_style::values::computed::Length;

use crate::node::TextBrush;

pub(crate) mod stylo {
    pub(crate) use servo_style::computed_values::direction::T as Direction;
    pub(crate) use servo_style::computed_values::font_variant_caps::T as FontVariantCaps;
    pub(crate) use servo_style::computed_values::font_variant_position::T as FontVariantPosition;
    pub(crate) use servo_style::computed_values::text_wrap_mode::T as TextWrapMode;
    pub(crate) use servo_style::computed_values::unicode_bidi::T as UnicodeBidi;
    pub(crate) use servo_style::computed_values::white_space_collapse::T as WhiteSpaceCollapse;
    pub(crate) use servo_style::properties::ComputedValues;
    pub(crate) use servo_style::properties::style_structs::Font;
    pub(crate) use servo_style::values::computed::AlignmentBaseline;
    pub(crate) use servo_style::values::computed::BaselineShift;
    pub(crate) use servo_style::values::computed::LineBreak;
    pub(crate) use servo_style::values::computed::OverflowWrap;
    pub(crate) use servo_style::values::computed::TextTransform;
    pub(crate) use servo_style::values::computed::WordBreak;
    pub(crate) use servo_style::values::computed::font::FontFamilyList;
    pub(crate) use servo_style::values::computed::font::FontFeatureSettings;
    pub(crate) use servo_style::values::computed::font::FontKerning;
    pub(crate) use servo_style::values::computed::font::FontOpticalSizing;
    pub(crate) use servo_style::values::computed::font::FontStyle;
    pub(crate) use servo_style::values::computed::font::FontVariantEastAsian;
    pub(crate) use servo_style::values::computed::font::FontVariantLigatures;
    pub(crate) use servo_style::values::computed::font::FontVariantNumeric;
    pub(crate) use servo_style::values::computed::font::FontWeight;
    pub(crate) use servo_style::values::computed::font::FontWidth;
    pub(crate) use servo_style::values::computed::font::GenericFontFamily;
    pub(crate) use servo_style::values::computed::font::LineHeight;
    pub(crate) use servo_style::values::computed::font::SingleFontFamily;
    pub(crate) use servo_style::values::generics::box_::BaselineShiftKeyword;
    pub(crate) use servo_style::values::specified::TextAlignKeyword;
    pub(crate) use servo_style::values::specified::TextAlignLast;
    pub(crate) use servo_style::values::specified::text::TextTransformCase;
}

pub(crate) mod parley {
    pub(crate) use parley::BaseDirection;
    pub(crate) use parley::FontFeature;
    pub(crate) use parley::FontVariation;
    pub(crate) use parley::fontique::QueryFamily;
    pub(crate) use parley::layout::Alignment;
    pub(crate) use parley::setting::Tag;
    pub(crate) use parley::style::{
        AlignmentBaseline, BaselineShift, CollapsedSpace, FontFamily, FontFamilyName, FontFeatures,
        FontStyle, FontVariations, FontWeight, FontWidth, GenericFamily, Language, LineBreak,
        LineHeight, OverflowWrap, TextStyle, TextWrapMode, VerticalAlign, WhiteSpaceCollapse,
        WordBreak,
    };
}

#[expect(
    clippy::match_same_arms,
    reason = "explicit CSS variant arms kept parallel for readability"
)]
pub(crate) fn generic_font_family(input: stylo::GenericFontFamily) -> parley::GenericFamily {
    match input {
        stylo::GenericFontFamily::None => parley::GenericFamily::SansSerif,
        stylo::GenericFontFamily::Serif => parley::GenericFamily::Serif,
        stylo::GenericFontFamily::SansSerif => parley::GenericFamily::SansSerif,
        stylo::GenericFontFamily::Monospace => parley::GenericFamily::Monospace,
        stylo::GenericFontFamily::Cursive => parley::GenericFamily::Cursive,
        stylo::GenericFontFamily::Fantasy => parley::GenericFamily::Fantasy,
        stylo::GenericFontFamily::SystemUi => parley::GenericFamily::SystemUi,
    }
}

pub(crate) fn fallback_font_family(
    families: &stylo::FontFamilyList,
) -> Option<parley::GenericFamily> {
    let names_generic = families
        .iter()
        .any(|family| matches!(family, stylo::SingleFontFamily::Generic(_)));
    (!names_generic).then_some(parley::GenericFamily::Serif)
}

// https://drafts.csswg.org/css-fonts-4/#char-handling-issues
pub(crate) fn named_font_families(
    style: &stylo::ComputedValues,
) -> Option<parley::FontFamily<'static>> {
    let families = &style.get_font().font_family.families;
    let named: Vec<_> = families
        .iter()
        .filter_map(|family| match query_font_family(family) {
            parley::QueryFamily::Named(name) => {
                Some(parley::FontFamilyName::Named(Cow::Owned(name.to_owned())))
            }
            parley::QueryFamily::Generic(_) | parley::QueryFamily::Id(_) => None,
        })
        .collect();
    (!named.is_empty() && named.len() < families.iter().count())
        .then_some(parley::FontFamily::List(Cow::Owned(named)))
}

pub(crate) fn query_font_family(input: &stylo::SingleFontFamily) -> parley::QueryFamily<'_> {
    match input {
        stylo::SingleFontFamily::FamilyName(name) => 'ret: {
            let name = name.name.as_str();

            #[cfg(target_vendor = "apple")]
            if name == "-apple-system" {
                break 'ret parley::QueryFamily::Generic(parley::GenericFamily::SystemUi);
            }
            #[cfg(target_os = "macos")]
            if name == "BlinkMacSystemFont" {
                break 'ret parley::QueryFamily::Generic(parley::GenericFamily::SystemUi);
            }

            break 'ret parley::QueryFamily::Named(name);
        }
        stylo::SingleFontFamily::Generic(generic) => {
            parley::QueryFamily::Generic(self::generic_font_family(*generic))
        }
    }
}

pub(crate) fn font_weight(input: stylo::FontWeight) -> parley::FontWeight {
    parley::FontWeight::new(input.value())
}

pub(crate) fn font_width(input: stylo::FontWidth) -> parley::FontWidth {
    parley::FontWidth::from_percentage(input.0.to_float())
}

pub(crate) fn font_style(input: stylo::FontStyle) -> parley::FontStyle {
    match input {
        stylo::FontStyle::NORMAL => parley::FontStyle::Normal,
        stylo::FontStyle::ITALIC => parley::FontStyle::Italic,
        val => parley::FontStyle::Oblique(Some(val.oblique_degrees())),
    }
}

pub(crate) fn font_variations(
    font_styles: &stylo::Font,
    font_size: f32,
) -> Vec<parley::FontVariation> {
    const OPSZ: parley::Tag = parley::Tag::new(b"opsz");
    let settings = &font_styles.font_variation_settings.0;
    let auto_opsz = font_styles.font_optical_sizing == stylo::FontOpticalSizing::Auto
        && !settings.iter().any(|v| v.tag.0.to_be_bytes() == *b"opsz");
    let mut variations = Vec::with_capacity(settings.len() + usize::from(auto_opsz));
    if auto_opsz {
        variations.push(parley::FontVariation {
            tag: OPSZ,
            value: font_size,
        });
    }
    variations.extend(settings.iter().map(|v| parley::FontVariation {
        tag: parley::Tag::from_bytes(v.tag.0.to_be_bytes()),
        value: v.value,
    }));
    variations
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "uniform reference signature across helper family"
)]
#[inline]
fn feature(tag: &[u8; 4], value: u16) -> parley::FontFeature {
    parley::FontFeature {
        tag: parley::Tag::from_bytes(*tag),
        value,
    }
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "CSS layout/paint geometry and multi-branch spec rules"
)]
pub(crate) fn font_feature_settings(
    input: &stylo::FontFeatureSettings,
    out: &mut Vec<parley::FontFeature>,
) {
    out.extend(input.0.iter().map(|v| parley::FontFeature {
        tag: parley::Tag::from_bytes(v.tag.0.to_be_bytes()),
        value: v.value as u16,
    }));
}

pub(crate) fn font_variant_ligatures(
    input: stylo::FontVariantLigatures,
    out: &mut Vec<parley::FontFeature>,
) {
    use stylo::FontVariantLigatures as L;

    if input.contains(L::NONE) {
        out.push(feature(b"liga", 0));
        out.push(feature(b"clig", 0));
        out.push(feature(b"dlig", 0));
        out.push(feature(b"hlig", 0));
        out.push(feature(b"calt", 0));
        return;
    }

    if input.contains(L::COMMON_LIGATURES) {
        out.push(feature(b"liga", 1));
        out.push(feature(b"clig", 1));
    } else if input.contains(L::NO_COMMON_LIGATURES) {
        out.push(feature(b"liga", 0));
        out.push(feature(b"clig", 0));
    }
    if input.contains(L::DISCRETIONARY_LIGATURES) {
        out.push(feature(b"dlig", 1));
    } else if input.contains(L::NO_DISCRETIONARY_LIGATURES) {
        out.push(feature(b"dlig", 0));
    }
    if input.contains(L::HISTORICAL_LIGATURES) {
        out.push(feature(b"hlig", 1));
    } else if input.contains(L::NO_HISTORICAL_LIGATURES) {
        out.push(feature(b"hlig", 0));
    }
    if input.contains(L::CONTEXTUAL) {
        out.push(feature(b"calt", 1));
    } else if input.contains(L::NO_CONTEXTUAL) {
        out.push(feature(b"calt", 0));
    }
}

pub(crate) fn font_variant_caps(input: stylo::FontVariantCaps, out: &mut Vec<parley::FontFeature>) {
    match input {
        stylo::FontVariantCaps::Normal => {}
        stylo::FontVariantCaps::SmallCaps => out.push(feature(b"smcp", 1)),
        stylo::FontVariantCaps::AllSmallCaps => {
            out.push(feature(b"smcp", 1));
            out.push(feature(b"c2sc", 1));
        }
        stylo::FontVariantCaps::PetiteCaps => out.push(feature(b"pcap", 1)),
        stylo::FontVariantCaps::AllPetiteCaps => {
            out.push(feature(b"pcap", 1));
            out.push(feature(b"c2pc", 1));
        }
        stylo::FontVariantCaps::Unicase => out.push(feature(b"unic", 1)),
        stylo::FontVariantCaps::TitlingCaps => out.push(feature(b"titl", 1)),
    }
}

pub(crate) fn font_variant_position(
    input: stylo::FontVariantPosition,
    out: &mut Vec<parley::FontFeature>,
) {
    match input {
        stylo::FontVariantPosition::Normal => {}
        stylo::FontVariantPosition::Sub => out.push(feature(b"subs", 1)),
        stylo::FontVariantPosition::Super => out.push(feature(b"sups", 1)),
    }
}

pub(crate) fn font_variant_numeric(
    input: stylo::FontVariantNumeric,
    out: &mut Vec<parley::FontFeature>,
) {
    use stylo::FontVariantNumeric as N;

    if input.contains(N::LINING_NUMS) {
        out.push(feature(b"lnum", 1));
    }
    if input.contains(N::OLDSTYLE_NUMS) {
        out.push(feature(b"onum", 1));
    }
    if input.contains(N::PROPORTIONAL_NUMS) {
        out.push(feature(b"pnum", 1));
    }
    if input.contains(N::TABULAR_NUMS) {
        out.push(feature(b"tnum", 1));
    }
    if input.contains(N::DIAGONAL_FRACTIONS) {
        out.push(feature(b"frac", 1));
    }
    if input.contains(N::STACKED_FRACTIONS) {
        out.push(feature(b"afrc", 1));
    }
    if input.contains(N::ORDINAL) {
        out.push(feature(b"ordn", 1));
    }
    if input.contains(N::SLASHED_ZERO) {
        out.push(feature(b"zero", 1));
    }
}

pub(crate) fn font_variant_east_asian(
    input: stylo::FontVariantEastAsian,
    out: &mut Vec<parley::FontFeature>,
) {
    use stylo::FontVariantEastAsian as E;

    if input.contains(E::JIS78) {
        out.push(feature(b"jp78", 1));
    }
    if input.contains(E::JIS83) {
        out.push(feature(b"jp83", 1));
    }
    if input.contains(E::JIS90) {
        out.push(feature(b"jp90", 1));
    }
    if input.contains(E::JIS04) {
        out.push(feature(b"jp04", 1));
    }
    if input.contains(E::SIMPLIFIED) {
        out.push(feature(b"smpl", 1));
    }
    if input.contains(E::TRADITIONAL) {
        out.push(feature(b"trad", 1));
    }
    if input.contains(E::FULL_WIDTH) {
        out.push(feature(b"fwid", 1));
    }
    if input.contains(E::PROPORTIONAL_WIDTH) {
        out.push(feature(b"pwid", 1));
    }
    if input.contains(E::RUBY) {
        out.push(feature(b"ruby", 1));
    }
}

// https://drafts.csswg.org/css-fonts/#feature-variation-precedence
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "CSS layout/paint geometry and multi-branch spec rules"
)]
pub(crate) fn font_features(font_styles: &stylo::Font) -> Vec<parley::FontFeature> {
    let mut features = Vec::new();

    match font_styles.font_kerning {
        stylo::FontKerning::Auto => {}
        stylo::FontKerning::Normal => features.push(feature(b"kern", 1)),
        stylo::FontKerning::None => features.push(feature(b"kern", 0)),
    }

    if font_styles.font_kerning == stylo::FontKerning::Normal
        && font_styles
            ._x_lang
            .0
            .split('-')
            .next()
            .is_some_and(|language| language.eq_ignore_ascii_case("ja"))
    {
        features.push(feature(b"palt", 1));
        let palt_enabled = font_styles
            .font_feature_settings
            .0
            .iter()
            .rev()
            .find(|setting| setting.tag.0.to_be_bytes() == *b"palt")
            .is_none_or(|setting| setting.value as u16 != 0);
        if palt_enabled {
            features.push(feature(b"apkn", 1));
        }
    }

    self::font_variant_ligatures(font_styles.font_variant_ligatures, &mut features);
    self::font_variant_caps(font_styles.font_variant_caps, &mut features);
    self::font_variant_numeric(font_styles.font_variant_numeric, &mut features);
    self::font_variant_east_asian(font_styles.font_variant_east_asian, &mut features);
    self::font_variant_position(font_styles.font_variant_position, &mut features);

    self::font_feature_settings(&font_styles.font_feature_settings, &mut features);

    features.reverse();
    features.sort_by_key(|feature| feature.tag);
    features.dedup_by_key(|feature| feature.tag);

    features
}

#[derive(Clone, Copy)]
pub(crate) struct BidiControls {
    pub(crate) start: &'static str,
    pub(crate) end: &'static str,
}

// https://drafts.csswg.org/css-writing-modes-4/#bidi-control-codes-injection-table
pub(crate) fn bidi_controls(
    direction: stylo::Direction,
    unicode_bidi: stylo::UnicodeBidi,
) -> Option<BidiControls> {
    let rtl = direction == stylo::Direction::Rtl;
    let by_direction = |left_to_right, right_to_left| {
        if rtl { right_to_left } else { left_to_right }
    };
    let (start, end) = match unicode_bidi {
        stylo::UnicodeBidi::Normal => return None,
        stylo::UnicodeBidi::Embed => (by_direction("\u{202A}", "\u{202B}"), "\u{202C}"),
        stylo::UnicodeBidi::Isolate => (by_direction("\u{2066}", "\u{2067}"), "\u{2069}"),
        stylo::UnicodeBidi::BidiOverride => (by_direction("\u{202D}", "\u{202E}"), "\u{202C}"),
        stylo::UnicodeBidi::IsolateOverride => (
            by_direction("\u{2068}\u{202D}", "\u{2068}\u{202E}"),
            "\u{202C}\u{2069}",
        ),
        stylo::UnicodeBidi::Plaintext => ("\u{2068}", "\u{2069}"),
    };
    Some(BidiControls { start, end })
}

// https://drafts.csswg.org/css-writing-modes-4/#bidi-control-codes-injection-table — a block container only overrides, since its embedding is the paragraph itself
pub(crate) fn root_bidi_controls(
    direction: stylo::Direction,
    unicode_bidi: stylo::UnicodeBidi,
) -> Option<BidiControls> {
    match unicode_bidi {
        stylo::UnicodeBidi::BidiOverride | stylo::UnicodeBidi::IsolateOverride => {
            bidi_controls(direction, stylo::UnicodeBidi::BidiOverride)
        }
        _ => None,
    }
}

pub(crate) fn base_direction(
    direction: stylo::Direction,
    unicode_bidi: stylo::UnicodeBidi,
) -> parley::BaseDirection {
    if unicode_bidi == stylo::UnicodeBidi::Plaintext {
        return parley::BaseDirection::Auto;
    }
    match direction {
        stylo::Direction::Ltr => parley::BaseDirection::Ltr,
        stylo::Direction::Rtl => parley::BaseDirection::Rtl,
    }
}

#[expect(
    clippy::match_same_arms,
    reason = "explicit CSS variant arms kept parallel for readability"
)]
pub(crate) fn text_align(input: stylo::TextAlignKeyword) -> parley::Alignment {
    match input {
        stylo::TextAlignKeyword::Start => parley::Alignment::Start,
        stylo::TextAlignKeyword::Left => parley::Alignment::Left,
        stylo::TextAlignKeyword::Right => parley::Alignment::Right,
        stylo::TextAlignKeyword::Center => parley::Alignment::Center,
        stylo::TextAlignKeyword::Justify => parley::Alignment::Justify,
        stylo::TextAlignKeyword::End => parley::Alignment::End,
        stylo::TextAlignKeyword::MozCenter => parley::Alignment::Center,
        stylo::TextAlignKeyword::MozLeft => parley::Alignment::Left,
        stylo::TextAlignKeyword::MozRight => parley::Alignment::Right,
    }
}

pub(crate) fn text_align_last(input: stylo::TextAlignLast) -> Option<parley::Alignment> {
    match input {
        stylo::TextAlignLast::Auto => None,
        stylo::TextAlignLast::Start => Some(parley::Alignment::Start),
        stylo::TextAlignLast::End => Some(parley::Alignment::End),
        stylo::TextAlignLast::Left => Some(parley::Alignment::Left),
        stylo::TextAlignLast::Right => Some(parley::Alignment::Right),
        stylo::TextAlignLast::Center => Some(parley::Alignment::Center),
        stylo::TextAlignLast::Justify => Some(parley::Alignment::Justify),
    }
}

pub(crate) fn text_wrap_mode(input: stylo::TextWrapMode) -> parley::TextWrapMode {
    match input {
        stylo::TextWrapMode::Wrap => parley::TextWrapMode::Wrap,
        stylo::TextWrapMode::Nowrap => parley::TextWrapMode::NoWrap,
    }
}

#[expect(
    clippy::match_same_arms,
    reason = "explicit CSS variant arms kept parallel for readability"
)]
pub(crate) fn white_space_collapse(input: stylo::WhiteSpaceCollapse) -> parley::WhiteSpaceCollapse {
    match input {
        stylo::WhiteSpaceCollapse::Collapse => parley::WhiteSpaceCollapse::Collapse,
        stylo::WhiteSpaceCollapse::Preserve => parley::WhiteSpaceCollapse::Preserve,

        stylo::WhiteSpaceCollapse::PreserveBreaks => parley::WhiteSpaceCollapse::PreserveBreaks,
        stylo::WhiteSpaceCollapse::BreakSpaces => parley::WhiteSpaceCollapse::BreakSpaces,
        stylo::WhiteSpaceCollapse::PreserveSpaces => parley::WhiteSpaceCollapse::Preserve,
    }
}

#[expect(
    clippy::match_same_arms,
    reason = "explicit CSS variant arms kept parallel for readability"
)]
pub(crate) fn vertical_align(style: &stylo::ComputedValues) -> parley::VerticalAlign {
    let box_styles = style.get_box();
    let alignment = match box_styles.slow_clone_alignment_baseline() {
        stylo::AlignmentBaseline::Baseline => parley::AlignmentBaseline::Baseline,
        stylo::AlignmentBaseline::TextTop => parley::AlignmentBaseline::TextTop,
        stylo::AlignmentBaseline::TextBottom => parley::AlignmentBaseline::TextBottom,
        stylo::AlignmentBaseline::Middle => parley::AlignmentBaseline::Middle,
        stylo::AlignmentBaseline::Alphabetic | stylo::AlignmentBaseline::Mathematical => {
            parley::AlignmentBaseline::Baseline
        }
        stylo::AlignmentBaseline::Ideographic => parley::AlignmentBaseline::TextBottom,
        stylo::AlignmentBaseline::Central => parley::AlignmentBaseline::Middle,
        stylo::AlignmentBaseline::Hanging => parley::AlignmentBaseline::TextTop,
    };
    let shift = match box_styles.get_baseline_shift() {
        stylo::BaselineShift::Keyword(stylo::BaselineShiftKeyword::Sub) => {
            parley::BaselineShift::Sub
        }
        stylo::BaselineShift::Keyword(stylo::BaselineShiftKeyword::Super) => {
            parley::BaselineShift::Super
        }
        stylo::BaselineShift::Keyword(stylo::BaselineShiftKeyword::Top) => {
            parley::BaselineShift::Top
        }
        stylo::BaselineShift::Keyword(stylo::BaselineShiftKeyword::Bottom) => {
            parley::BaselineShift::Bottom
        }
        stylo::BaselineShift::Keyword(stylo::BaselineShiftKeyword::Center) => {
            return parley::VerticalAlign::MIDDLE;
        }
        stylo::BaselineShift::Length(lp) => {
            let shift = if lp.has_percentage() {
                let font_styles = style.get_font();
                let font_size = font_styles.font_size.used_size.0.px();
                let line_height = match font_styles.line_height {
                    stylo::LineHeight::Normal => font_size * 1.2,
                    stylo::LineHeight::Number(num) => font_size * num.0,
                    stylo::LineHeight::Length(value) => value.0.px(),
                };
                lp.resolve(Length::new(line_height)).px()
            } else {
                lp.resolve(Length::new(0.0)).px()
            };
            parley::BaselineShift::Length(crate::stylo_taffy::convert::saturating_px(shift))
        }
    };
    parley::VerticalAlign::new(alignment, shift)
}

#[expect(
    clippy::match_same_arms,
    clippy::too_many_lines,
    reason = "CSS layout/paint geometry and multi-branch spec rules"
)]
pub(crate) fn style(
    span_id: NodeId,
    style: &stylo::ComputedValues,
) -> parley::TextStyle<'static, 'static, TextBrush> {
    let font_styles = style.get_font();
    let itext_styles = style.get_inherited_text();

    let font_size =
        crate::stylo_taffy::convert::saturating_px(font_styles.font_size.used_size.0.px());
    let line_height = match font_styles.line_height {
        stylo::LineHeight::Normal => parley::LineHeight::NORMAL,
        stylo::LineHeight::Number(num) => parley::LineHeight::FontSizeRelative(num.0),
        stylo::LineHeight::Length(value) => parley::LineHeight::Absolute(
            crate::stylo_taffy::convert::saturating_px(value.0.px()).max(0.0),
        ),
    };
    let vertical_align = self::vertical_align(style);

    let letter_spacing = crate::stylo_taffy::convert::saturating_px(
        itext_styles
            .letter_spacing
            .0
            .resolve(Length::new(font_size))
            .px(),
    );

    let word_spacing = crate::stylo_taffy::convert::saturating_px(
        itext_styles
            .word_spacing
            .resolve(Length::new(font_size))
            .px(),
    );

    let font_weight = self::font_weight(font_styles.font_weight);
    let font_style = self::font_style(font_styles.font_style);
    let font_width = self::font_width(font_styles.font_width);
    let font_variations = self::font_variations(font_styles, font_size);
    let font_features = self::font_features(font_styles);

    let mut families: Vec<_> = font_styles
        .font_family
        .families
        .list
        .iter()
        .map(|family| match family {
            stylo::SingleFontFamily::FamilyName(name) => 'ret: {
                let name = name.name.as_str();

                #[cfg(target_vendor = "apple")]
                if name == "-apple-system" {
                    break 'ret parley::FontFamilyName::Generic(parley::GenericFamily::SystemUi);
                }
                #[cfg(target_os = "macos")]
                if name == "BlinkMacSystemFont" {
                    break 'ret parley::FontFamilyName::Generic(parley::GenericFamily::SystemUi);
                }

                break 'ret parley::FontFamilyName::Named(Cow::Owned(name.to_string()));
            }
            stylo::SingleFontFamily::Generic(generic) => {
                parley::FontFamilyName::Generic(self::generic_font_family(*generic))
            }
        })
        .collect();
    families.extend(
        self::fallback_font_family(&font_styles.font_family.families)
            .map(parley::FontFamilyName::Generic),
    );

    let word_break = match itext_styles.word_break {
        stylo::WordBreak::Normal => parley::WordBreak::Normal,
        stylo::WordBreak::BreakAll => parley::WordBreak::BreakAll,
        stylo::WordBreak::KeepAll => parley::WordBreak::KeepAll,
        stylo::WordBreak::BreakWord => parley::WordBreak::Normal,
    };
    let line_break = match itext_styles.line_break {
        stylo::LineBreak::Loose => parley::LineBreak::Loose,
        stylo::LineBreak::Normal => parley::LineBreak::Normal,
        stylo::LineBreak::Auto | stylo::LineBreak::Strict => parley::LineBreak::Strict,
        stylo::LineBreak::Anywhere => parley::LineBreak::Anywhere,
    };
    let overflow_wrap = match itext_styles.overflow_wrap {
        _ if itext_styles.word_break == stylo::WordBreak::BreakWord => {
            parley::OverflowWrap::Anywhere
        }
        stylo::OverflowWrap::Normal => parley::OverflowWrap::Normal,
        stylo::OverflowWrap::BreakWord => parley::OverflowWrap::BreakWord,
        stylo::OverflowWrap::Anywhere => parley::OverflowWrap::Anywhere,
    };
    let text_wrap_mode = text_wrap_mode(itext_styles.text_wrap_mode);

    parley::TextStyle {
        font_family: parley::FontFamily::List(Cow::Owned(families)),
        font_size,
        font_width,
        font_style,
        font_weight,
        font_variations: parley::FontVariations::List(Cow::Owned(font_variations)),
        font_features: parley::FontFeatures::List(Cow::Owned(font_features)),
        locale: parley::Language::parse(&font_styles._x_lang.0).ok(),
        line_height,
        vertical_align,
        word_spacing,
        letter_spacing,
        text_wrap_mode,
        white_space_collapse: white_space_collapse(itext_styles.white_space_collapse),
        collapsed_space: collapsed_space(itext_styles.text_transform),
        overflow_wrap,
        word_break,
        line_break,

        brush: TextBrush::from_id(span_id),

        has_underline: false,
        underline_offset: None,
        underline_size: None,
        underline_brush: None,
        has_strikethrough: false,
        strikethrough_offset: None,
        strikethrough_size: None,
        strikethrough_brush: None,
    }
}

pub(crate) fn case_transform(style: &stylo::ComputedValues) -> crate::parley_web::CaseTransform {
    use crate::stylo_taffy::CopyStyleGetters;
    let input = style.clone_text_transform();
    if input.is_empty() {
        return crate::parley_web::CaseTransform::NONE;
    }
    let text_transform = crate::parley_web::TextTransform {
        case: match input.case() {
            stylo::TextTransformCase::None => crate::parley_web::TextCase::None,
            stylo::TextTransformCase::Uppercase => crate::parley_web::TextCase::Uppercase,
            stylo::TextTransformCase::Lowercase => crate::parley_web::TextCase::Lowercase,
            stylo::TextTransformCase::Capitalize => crate::parley_web::TextCase::Capitalize,
            stylo::TextTransformCase::MathAuto => crate::parley_web::TextCase::MathAuto,
        },
        full_width: input.contains(stylo::TextTransform::FULL_WIDTH),
        full_size_kana: input.contains(stylo::TextTransform::FULL_SIZE_KANA),
    };
    crate::parley_web::CaseTransform::new(
        text_transform,
        white_space_collapse(style.clone_white_space_collapse()),
        &style.get_font()._x_lang.0,
    )
}

pub(crate) fn collapsed_space(text_transform: stylo::TextTransform) -> parley::CollapsedSpace {
    if text_transform.contains(stylo::TextTransform::FULL_WIDTH) {
        parley::CollapsedSpace::IdeographicSpace
    } else {
        parley::CollapsedSpace::Space
    }
}
