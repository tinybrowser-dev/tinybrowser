// https://drafts.csswg.org/css-font-loading/#fontface-interface
// https://drafts.csswg.org/css-fonts-4/#font-face-rule

use blitz_dom::text::{FaceDescriptors, FontFaceOverrides};
use blitz_traits::node_id::NodeId;
use style::Atom;
use style::font_face::Source;
use style::properties::font_face::{DescriptorId, Descriptors};
use style::properties::style_structs::Font;
use style::properties::{
    ComputedValues, Importance, PropertyDeclaration, PropertyDeclarationBlock, PropertyId,
    SourcePropertyDeclaration, parse_one_declaration_into,
};
use style::servo_arc::Arc;
use style::stylesheets::{CssRuleType, Origin, UrlExtraData};
use style::values::Parser;
use style::values::computed::font::{
    FamilyName, FontFamilyNameSyntax, GenericFontFamily, SingleFontFamily,
};
use style::values::computed::{FontFamily, FontSize, NonNegativeLength};
use style::values::specified::font::{FontFamily as SpecifiedFontFamily, KeywordInfo};
use style_traits::{CssStringWriter, ToCss};

use super::{parser_context, url_data};

pub enum FaceSource {
    Local(String),
    Url(String),
}

pub struct FaceFamily {
    pub name: String,
    pub css: String,
}

pub struct RequestedFamily {
    pub name: String,
    pub generic: bool,
}

pub struct FaceRegistration<'a> {
    pub family: &'a str,
    pub weight: &'a str,
    pub style: &'a str,
    pub width: &'a str,
    pub unicode_range: &'a str,
}

fn set(descriptors: &mut Descriptors, name: &str, value: &str, url_data: &UrlExtraData) -> bool {
    let Ok(id) = DescriptorId::from_ident(name) else {
        return false;
    };
    let context = parser_context(url_data, CssRuleType::FontFace);
    descriptors
        .set(id, &context, &mut Parser::new(value))
        .is_ok()
}

// https://drafts.csswg.org/css-font-loading/#font-face-constructor
#[must_use]
pub fn descriptor(name: &str, value: &str) -> Option<String> {
    let mut descriptors = Descriptors::default();
    if !set(&mut descriptors, name, value, &url_data()) {
        return None;
    }
    let id = DescriptorId::from_ident(name).ok()?;
    let mut css = CssStringWriter::default();
    descriptors.get(id, &mut css).ok()?;
    Some(css)
}

// https://drafts.csswg.org/css-fonts-4/#src-desc
#[must_use]
pub fn sources(value: &str, base_url: &url::Url) -> Option<Vec<FaceSource>> {
    let base = UrlExtraData(Arc::new(base_url.clone()));
    let mut descriptors = Descriptors::default();
    if !set(&mut descriptors, "src", value, &base) {
        return None;
    }
    Some(
        descriptors
            .src?
            .0
            .iter()
            .filter_map(|source| match source {
                Source::Local(family) => Some(FaceSource::Local(family.name.to_string())),
                Source::Url(source) => source
                    .url
                    .url()
                    .map(|url| FaceSource::Url(url.as_str().to_owned())),
            })
            .collect(),
    )
}

fn family_name(value: &str) -> Option<FamilyName> {
    let mut descriptors = Descriptors::default();
    set(&mut descriptors, "font-family", value, &url_data());
    descriptors.font_family
}

// https://drafts.csswg.org/css-font-loading/#dom-fontface-family
fn face_family(name: &str) -> FaceFamily {
    let unquoted = family_name(name).is_some_and(|parsed| {
        parsed.syntax == FontFamilyNameSyntax::Identifiers && *parsed.name == *name
    });
    let family = FamilyName {
        name: Atom::from(name),
        syntax: if unquoted {
            FontFamilyNameSyntax::Identifiers
        } else {
            FontFamilyNameSyntax::Quoted
        },
    };
    FaceFamily {
        name: name.to_owned(),
        css: family.to_css_string(),
    }
}

// https://drafts.csswg.org/css-font-loading/#font-face-css-connection
#[must_use]
pub fn rule_family(value: &str) -> Option<FaceFamily> {
    family_name(value).map(|family| face_family(&family.name))
}

// https://github.com/w3c/csswg-drafts/issues/4887 — Blink, WebKit, and Gecko take a family that does not parse as the literal name.
#[must_use]
pub fn script_family(value: &str) -> FaceFamily {
    match family_name(value) {
        Some(family) if family.syntax == FontFamilyNameSyntax::Quoted => face_family(&family.name),
        _ => face_family(value),
    }
}

// https://drafts.csswg.org/css-fonts-4/#font-face-rule
#[must_use]
pub fn registration(face: &FaceRegistration<'_>) -> FontFaceOverrides {
    let url_data = url_data();
    let mut descriptors = Descriptors::default();
    for (name, value) in [
        ("font-weight", face.weight),
        ("font-style", face.style),
        ("font-width", face.width),
        ("unicode-range", face.unicode_range),
    ] {
        set(&mut descriptors, name, value, &url_data);
    }
    FontFaceOverrides {
        family_name: Some(face.family.to_owned()),
        descriptors: FaceDescriptors::from_rule(&descriptors),
    }
}

// https://drafts.csswg.org/css-font-loading/#find-the-matching-font-faces
// https://html.spec.whatwg.org/multipage/canvas.html#dom-context-2d-font
fn font_declarations(value: &str) -> Option<PropertyDeclarationBlock> {
    let mut source = SourcePropertyDeclaration::default();
    parse_one_declaration_into(
        &mut source,
        PropertyId::parse_enabled_for_all_content("font").ok()?,
        value,
        Origin::Author,
        &url_data(),
        None,
        style_traits::ParsingMode::DEFAULT,
        style::context::QuirksMode::NoQuirks,
        CssRuleType::Style,
    )
    .ok()?;
    let mut block = PropertyDeclarationBlock::new();
    block.extend(source.drain(), Importance::Normal);
    let independent = block.declarations().iter().all(|declaration| {
        !matches!(
            declaration,
            PropertyDeclaration::CSSWideKeyword(_) | PropertyDeclaration::WithVariables(_)
        )
    });
    independent.then_some(block)
}

// https://drafts.csswg.org/css-fonts-4/#valdef-font-caption
fn is_system_font(value: &str) -> bool {
    [
        "caption",
        "icon",
        "menu",
        "message-box",
        "small-caption",
        "status-bar",
    ]
    .iter()
    .any(|keyword| value.trim_ascii().eq_ignore_ascii_case(keyword))
}

// https://drafts.csswg.org/css-font-loading/#find-the-matching-font-faces
#[must_use]
pub fn requested_families(font: &str) -> Option<Vec<RequestedFamily>> {
    if is_system_font(font) {
        return Some(Vec::new());
    }
    let block = font_declarations(font)?;
    let families = block
        .declarations()
        .iter()
        .find_map(|declaration| match declaration {
            PropertyDeclaration::FontFamily(SpecifiedFontFamily::Values(list)) => Some(list),
            _ => None,
        })?;
    Some(
        families
            .iter()
            .map(|family| match family {
                SingleFontFamily::FamilyName(family) => RequestedFamily {
                    name: family.name.to_string(),
                    generic: false,
                },
                SingleFontFamily::Generic(generic) => RequestedFamily {
                    name: generic.to_css_string(),
                    generic: true,
                },
            })
            .collect(),
    )
}

// https://html.spec.whatwg.org/multipage/canvas.html#text-styles
#[must_use]
pub fn default_style() -> Arc<ComputedValues> {
    let mut font = Font::initial_values();
    font.font_size = FontSize {
        computed_size: NonNegativeLength::new(10.0),
        used_size: NonNegativeLength::new(10.0),
        keyword_info: KeywordInfo::none(),
    };
    font.font_family = FontFamily::generic(GenericFontFamily::SansSerif).clone();
    ComputedValues::initial_values_with_font_override(font)
}

// https://html.spec.whatwg.org/multipage/canvas.html#dom-context-2d-font
#[must_use]
pub fn computed_font(
    base: &blitz_dom::BaseDocument,
    source: Option<NodeId>,
    value: &str,
) -> Option<Arc<ComputedValues>> {
    if is_system_font(value) {
        return Some(default_style());
    }
    let declarations = font_declarations(value)?;
    // https://html.spec.whatwg.org/multipage/canvas.html#dom-context-2d-font — relative units use the 10px default when the canvas is disconnected
    let parent = source
        .filter(|&node| crate::dom::tree::is_connected(base, node))
        .and_then(|node| {
            base.get_node(node)?
                .primary_styles()
                .map(|styles| styles.clone())
                .or_else(|| base.resolve_undisplayed_style(node))
        })
        .unwrap_or_else(default_style);
    Some(base.compute_declarations(&parent, declarations))
}
