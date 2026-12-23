// https://drafts.csswg.org/css-font-loading/#fontface-interface
// https://drafts.csswg.org/css-fonts-4/#font-face-rule

use blitz_dom::text::{FaceDescriptors, FontFaceOverrides};
use blitz_traits::node_id::NodeId;
use style::Atom;
use style::computed_value_flags::ComputedValueFlags;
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
    FamilyName, FontFamilyList, FontFamilyNameSyntax, GenericFontFamily, SingleFontFamily,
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

// https://drafts.csswg.org/css-fonts-4/#generic-font-families — the generic families Stylo's servo build parses as names
#[must_use]
pub fn is_generic_keyword(family: &FamilyName) -> bool {
    family.syntax == FontFamilyNameSyntax::Identifiers
        && [
            "math",
            "ui-serif",
            "ui-sans-serif",
            "ui-monospace",
            "ui-rounded",
        ]
        .iter()
        .any(|keyword| str::eq_ignore_ascii_case(&family.name, keyword))
}

// https://drafts.csswg.org/css-fonts-4/#family-name-syntax
fn quoted_families(font: &str) -> Vec<bool> {
    Parser::new(font)
        .parse_comma_separated(|entry| {
            let mut quoted = false;
            loop {
                if entry
                    .try_parse(|entry| entry.expect_string_cloned())
                    .is_ok()
                {
                    quoted = true;
                } else if entry.next().is_err() {
                    return Ok::<_, style_traits::ParseError>(quoted);
                }
            }
        })
        .unwrap_or_default()
}

// https://drafts.csswg.org/css-fonts-4/#family-name-syntax — a quoted generic keyword names a family, so it keeps its quotes
fn keep_generic_quotes(font: &str, block: &mut PropertyDeclarationBlock) {
    let families = block
        .declarations()
        .iter()
        .find_map(|declaration| match declaration {
            PropertyDeclaration::FontFamily(SpecifiedFontFamily::Values(families)) => {
                Some(families)
            }
            _ => None,
        });
    let Some(families) = families else {
        return;
    };
    let families: Vec<_> = families
        .iter()
        .zip(quoted_families(font))
        .map(|(family, quoted)| match family {
            SingleFontFamily::FamilyName(name) if quoted && is_generic_keyword(name) => {
                SingleFontFamily::FamilyName(FamilyName {
                    name: name.name.clone(),
                    syntax: FontFamilyNameSyntax::Quoted,
                })
            }
            family => family.clone(),
        })
        .collect();
    block.push(
        PropertyDeclaration::FontFamily(SpecifiedFontFamily::Values(FontFamilyList {
            list: style::ArcSlice::from_iter(families.into_iter()),
        })),
        Importance::Normal,
    );
}

// https://drafts.csswg.org/css-fonts-4/#valdef-font-size-math — Stylo's servo build has no `math` size
fn replace_math_size(font: &str, size: &str) -> Option<String> {
    let mut input = Parser::new(font);
    let start = input.position();
    loop {
        input.skip_whitespace();
        let before = input.slice_from(start);
        if input
            .try_parse(|input| input.expect_ident_matching("math"))
            .is_ok()
        {
            let rest = &font[input.slice_from(start).len()..];
            return Some(format!("{before}{size}{rest}"));
        }
        input.next().ok()?;
    }
}

// https://drafts.csswg.org/css-font-loading/#find-the-matching-font-faces
// https://html.spec.whatwg.org/multipage/canvas.html#dom-context-2d-font
fn font_declarations(font: &str, math_size: &str) -> Option<PropertyDeclarationBlock> {
    let mut block =
        parse_font(font).or_else(|| parse_font(&replace_math_size(font, math_size)?))?;
    keep_generic_quotes(font, &mut block);
    Some(block)
}

fn parse_font(value: &str) -> Option<PropertyDeclarationBlock> {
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
    let block = font_declarations(font, "medium")?;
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
                    generic: is_generic_keyword(family),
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
    // https://html.spec.whatwg.org/multipage/canvas.html#dom-context-2d-font — relative units use the 10px default when the canvas is disconnected
    let parent = source
        .filter(|&node| crate::dom::tree::is_connected(base, node))
        .and_then(|node| {
            base.get_node(node)?
                .primary_styles()
                .map(|styles| styles.clone())
                .or_else(|| base.resolve_undisplayed_style(node))
        });
    // https://html.spec.whatwg.org/multipage/canvas.html#dom-context-2d-font — `math` is `medium` when the canvas is disconnected
    let math_size = if parent.is_some() { "1em" } else { "medium" };
    let declarations = font_declarations(value, math_size)?;
    let parent = parent.unwrap_or_else(default_style);
    let style = base.compute_declarations(&parent, declarations);
    // https://drafts.csswg.org/css-values-5/#tree-counting — an OffscreenCanvas has no element to count from
    let needs_element = style
        .flags
        .intersects(ComputedValueFlags::tree_counting_function_flags());
    (source.is_some() || !needs_element).then_some(style)
}
