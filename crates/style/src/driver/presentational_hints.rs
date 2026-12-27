// https://html.spec.whatwg.org/multipage/rendering.html#presentational-hints

use std::collections::HashMap;

use dom::NodeId;
use markup5ever::{local_name, ns};
use selectors::sink::Push;
use servo_style::Atom;
use servo_style::applicable_declarations::ApplicableDeclarationBlock;
use servo_style::color::AbsoluteColor;
use servo_style::properties::{Importance, PropertyDeclaration, PropertyDeclarationBlock};
use servo_style::rule_tree::{CascadeLevel, CascadeOrigin, StyleSourceBorrow};
use servo_style::servo_arc::Arc as ServoArc;
use servo_style::shared_lock::{Locked, SharedRwLock};
use servo_style::stylesheets::layer_rule::LayerOrder;
use servo_style::values::computed::text::TextAlign as StyloTextAlign;
use servo_style::values::generics::{NonNegative, length::Size};
use servo_style::values::specified::{
    BorderSideWidth, Color, ColorPropertyValue, LengthPercentage, Margin, NoCalcLength,
    NoCalcPercentage, XLang,
};

use crate::StyleTable;
use crate::url_extra::DocumentUrlExt;
use dom::{DocumentUrl, ElementData, Node, NodeTree, matches_tag, nsname};

macro_rules! apply_to_all {
    ($value:expr => $($property:ident),+ $(,)?) => {{
        let value = $value;
        [$(PropertyDeclaration::$property(value.clone())),+]
    }};
}

fn px(px: f32) -> LengthPercentage {
    LengthPercentage::Length(NoCalcLength::from_px(px))
}

fn size(length: LengthPercentage) -> Size<NonNegative<LengthPercentage>> {
    Size::LengthPercentage(NonNegative(length))
}

fn parse_pixels(value: &str) -> Option<u32> {
    servo_style::servo::attr::parse_unsigned_integer(value.chars()).ok()
}

struct Hints(PropertyDeclarationBlock);

impl Hints {
    fn push(&mut self, declaration: PropertyDeclaration) {
        self.0.push(declaration, Importance::Normal);
    }

    fn extend(&mut self, declarations: impl IntoIterator<Item = PropertyDeclaration>) {
        for declaration in declarations {
            self.push(declaration);
        }
    }
}

#[derive(Default)]
pub struct PresentationalHints {
    pub own: Option<ServoArc<Locked<PropertyDeclarationBlock>>>,
    pub cell_padding: Option<ServoArc<Locked<PropertyDeclarationBlock>>>,
}

pub fn synthesize<'a, V, S: std::hash::BuildHasher>(
    node: &'a Node,
    tree: &'a NodeTree,
    styles: Option<&'a StyleTable>,
    fallback_hints: Option<&'a HashMap<NodeId, PresentationalHints, S>>,
    guard: &SharedRwLock,
    hints: &mut V,
) where
    V: Push<ApplicableDeclarationBlock<'a>>,
{
    let Some(elem) = node.data.downcast_element() else {
        return;
    };
    if elem.name.expanded() == nsname!(html:"body")
        && let Some(styles) = styles
    {
        let has_width = elem.attr(local_name!("marginwidth")).is_some()
            || elem
                .attr(markup5ever::LocalName::from("leftmargin"))
                .is_some();
        let has_height = elem.attr(local_name!("marginheight")).is_some()
            || elem
                .attr(markup5ever::LocalName::from("topmargin"))
                .is_some();
        let frame_margins = styles.frame_margins();
        let horizontal = (!has_width)
            .then_some(frame_margins.horizontal.as_ref())
            .flatten();
        let vertical = (!has_height)
            .then_some(frame_margins.vertical.as_ref())
            .flatten();
        for block in [horizontal, vertical].into_iter().flatten() {
            hints.push(ApplicableDeclarationBlock::from_declarations(
                StyleSourceBorrow::from_declarations(block.borrow_arc()),
                CascadeLevel::new(CascadeOrigin::PresHints),
                LayerOrder::root(),
            ));
        }
    }
    let element_hints = presentational_hints(node, elem, tree, styles, fallback_hints, guard);
    let cell_padding = if matches_tag!(&elem.name.local, "td" | "th") {
        table_of_cell(node, tree)
            .and_then(|table| {
                presentational_hints(
                    table,
                    table.data.downcast_element()?,
                    tree,
                    styles,
                    fallback_hints,
                    guard,
                )
            })
            .and_then(|table| table.cell_padding.as_ref())
    } else {
        None
    };
    for block in [element_hints.and_then(|h| h.own.as_ref()), cell_padding]
        .into_iter()
        .flatten()
    {
        hints.push(ApplicableDeclarationBlock::from_declarations(
            StyleSourceBorrow::from_declarations(block.borrow_arc()),
            CascadeLevel::new(CascadeOrigin::PresHints),
            LayerOrder::root(),
        ));
    }
}

fn presentational_hints<'a, S: std::hash::BuildHasher>(
    node: &'a Node,
    elem: &'a ElementData,
    tree: &NodeTree,
    styles: Option<&'a StyleTable>,
    fallback_hints: Option<&'a HashMap<NodeId, PresentationalHints, S>>,
    guard: &SharedRwLock,
) -> Option<&'a PresentationalHints> {
    if let Some(slot) = styles.and_then(|styles| styles.get(node.id)) {
        return Some(
            slot.presentational_hints
                .get_or_init(|| compute_presentational_hints(node, elem, tree, guard)),
        );
    }
    fallback_hints.and_then(|map| map.get(&node.id))
}

#[must_use]
pub fn compute_for_missing_ancestors(
    node_id: NodeId,
    tree: &NodeTree,
    styles: &StyleTable,
    guard: &SharedRwLock,
) -> HashMap<NodeId, PresentationalHints> {
    let mut map = HashMap::new();
    let mut current = Some(node_id);
    while let Some(id) = current {
        let Some(node) = tree.get(id) else {
            break;
        };
        if !styles.contains_key(id)
            && let Some(elem) = node.data.downcast_element()
        {
            map.insert(id, compute_presentational_hints(node, elem, tree, guard));
        }
        current = node.flat_parent(tree);
    }
    map
}

/// <https://html.spec.whatwg.org/multipage/rendering.html#tables-2>
fn table_of_cell<'a>(cell: &Node, tree: &'a NodeTree) -> Option<&'a Node> {
    let mut ancestor = cell.parent_node(tree);
    while let Some(node) = ancestor {
        let name = &node.data.downcast_element()?.name.local;
        if !matches_tag!(name, "tr" | "tbody" | "thead" | "tfoot") {
            return (*name == local_name!("table")).then_some(node);
        }
        ancestor = node.parent_node(tree);
    }
    None
}

#[expect(
    clippy::too_many_lines,
    clippy::items_after_statements,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    reason = "WHATWG HTML presentational hints mapping"
)]
fn compute_presentational_hints(
    node: &Node,
    elem: &ElementData,
    tree: &NodeTree,
    guard: &SharedRwLock,
) -> PresentationalHints {
    let tag = &elem.name.local;
    let expanded_name = elem.name.expanded();

    let mut hints = Hints(PropertyDeclarationBlock::new());

    /// <https://html.spec.whatwg.org/multipage/common-microsyntaxes.html#rules-for-parsing-a-legacy-colour-value>
    fn parse_color_attr(value: &str) -> Option<Color> {
        if value.is_empty() {
            return None;
        }
        let color = if value
            .trim_matches(servo_style::str::HTML_SPACE_CHARACTERS)
            .is_empty()
        {
            AbsoluteColor::BLACK
        } else {
            servo_style::servo::attr::parse_legacy_color(value).ok()?
        };
        Some(Color::from_absolute_color(color))
    }

    /// <https://html.spec.whatwg.org/multipage/common-microsyntaxes.html#rules-for-parsing-dimension-values>
    fn parse_size_attr(value: &str, ignoring_zero: bool) -> Option<LengthPercentage> {
        use servo_style::servo::attr::{
            LengthOrPercentageOrAuto, parse_length, parse_nonzero_length,
        };
        let parsed = if ignoring_zero {
            parse_nonzero_length(value)
        } else {
            parse_length(value)
        };
        match parsed {
            LengthOrPercentageOrAuto::Length(length) => Some(px(length.to_f32_px())),
            LengthOrPercentageOrAuto::Percentage(fraction) => Some(LengthPercentage::Percentage(
                NoCalcPercentage::new(fraction),
            )),
            LengthOrPercentageOrAuto::Auto => None,
        }
    }

    fn parse_svg_size_attr(value: &str) -> Option<LengthPercentage> {
        use style_traits::ParsingMode;

        let value = value.trim();
        if let Some(number) = value.strip_suffix('%') {
            let val: f32 = number.trim().parse().ok()?;
            return (val >= 0.0)
                .then(|| LengthPercentage::Percentage(NoCalcPercentage::new(val / 100.0)));
        }

        let number_len = value
            .trim_end_matches(|c: char| c.is_ascii_alphabetic())
            .len();
        let (number, unit) = value.split_at(number_len);
        let val: f32 = number.trim().parse().ok().filter(|v| *v >= 0.0)?;
        let length = if unit.is_empty() {
            NoCalcLength::from_px(val)
        } else {
            NoCalcLength::parse_dimension_with_flags(ParsingMode::DEFAULT, false, val, unit).ok()?
        };
        Some(LengthPercentage::Length(length))
    }

    /// <https://html.spec.whatwg.org/multipage/rendering.html#rules-for-parsing-a-legacy-font-size>
    fn parse_legacy_font_size(value: &str) -> Option<u8> {
        use servo_style::str::{HTML_SPACE_CHARACTERS, read_numbers};

        let mut chars = value
            .trim_start_matches(HTML_SPACE_CHARACTERS)
            .chars()
            .peekable();
        let sign = chars.next_if(|&c| matches!(c, '+' | '-'));
        let number = match read_numbers(chars) {
            (Some(number), _) => number,
            (None, 0) => return None,
            (None, _) => i64::MAX,
        };
        let size = match sign {
            Some('+') => number.saturating_add(3),
            Some('-') => 3 - number,
            _ => number,
        };
        Some(size.clamp(1, 7) as u8)
    }

    fn parse_declaration(property: &str, value: &str) -> Option<PropertyDeclaration> {
        use servo_style::properties::{
            PropertyId, SourcePropertyDeclaration, parse_one_declaration_into,
        };
        use servo_style::stylesheets::{CssRuleType, Origin};
        use style_traits::ParsingMode;

        let property = PropertyId::parse_enabled_for_all_content(property).ok()?;
        let mut declarations = SourcePropertyDeclaration::default();
        parse_one_declaration_into(
            &mut declarations,
            property,
            value,
            Origin::Author,
            &DocumentUrl::default().url_extra_data(),
            None,
            ParsingMode::DEFAULT,
            servo_style::context::QuirksMode::NoQuirks,
            CssRuleType::Style,
        )
        .ok()?;
        declarations.drain().declarations.next()
    }

    fn parse_font_face_attr(value: &str) -> Option<PropertyDeclaration> {
        parse_declaration("font-family", value)
            .filter(|declaration| matches!(declaration, PropertyDeclaration::FontFamily(_)))
    }

    fn parse_svg_transform_attr(value: &str) -> Option<PropertyDeclaration> {
        use std::fmt::Write;
        use svgtypes::{TransformListParser, TransformListToken as Token};

        let mut css = String::new();
        for token in TransformListParser::from(value) {
            match token.ok()? {
                Token::Matrix { a, b, c, d, e, f } => {
                    write!(
                        css,
                        "translate({e}px, {f}px) matrix({a}, {b}, {c}, {d}, 0, 0) "
                    )
                }
                Token::Translate { tx, ty } => write!(css, "translate({tx}px, {ty}px) "),
                Token::Scale { sx, sy } => write!(css, "scale({sx}, {sy}) "),
                Token::Rotate { angle } => write!(css, "rotate({angle}deg) "),
                Token::SkewX { angle } => write!(css, "skewX({angle}deg) "),
                Token::SkewY { angle } => write!(css, "skewY({angle}deg) "),
            }
            .ok()?;
        }
        if css.is_empty() {
            return None;
        }
        parse_declaration("transform", &css)
    }

    // https://svgwg.org/svg2-draft/coords.html#TransformProperty
    let is_outermost_svg = expanded_name == nsname!(svg:"svg")
        && node
            .parent_node(tree)
            .and_then(|parent| parent.data.downcast_element())
            .is_none_or(|parent| parent.name.ns != ns!(svg));

    let is_image_input = *tag == local_name!("input")
        && elem.attrs().iter().any(|attr| {
            attr.name.local == local_name!("type")
                && attr.value.as_lossy_str().eq_ignore_ascii_case("image")
        });

    let is_solid_hr = *tag == local_name!("hr")
        && (elem.has_attr(local_name!("color")) || elem.has_attr(local_name!("noshade")));

    // https://html.spec.whatwg.org/multipage/#the-lang-and-xml:lang-attributes
    let accepts_lang = elem.name.ns == ns!(html) || elem.name.ns == ns!(svg);
    let mut lang = None;

    let svg_url_data = (elem.name.ns == ns!(svg)).then(|| DocumentUrl::default().url_extra_data());
    let mut svg_hint = servo_style::properties::SourcePropertyDeclaration::default();

    for attr in elem.attrs() {
        let name = &attr.name.local;
        let value = attr.value.as_lossy_str();

        match attr.name.expanded() {
            nsname!(xml:"lang") => lang = Some(value),
            nsname!("lang") if accepts_lang => lang = lang.or(Some(value)),
            _ => {}
        }

        if attr.name.ns != ns!() {
            continue;
        }

        // https://html.spec.whatwg.org/multipage/rendering.html#phrasing-content-3
        if expanded_name == nsname!(html:"font") {
            if *name == local_name!("color")
                && let Some(color) = parse_color_attr(value)
            {
                hints.push(PropertyDeclaration::Color(ColorPropertyValue(color)));
            } else if *name == local_name!("face")
                && let Some(family) = parse_font_face_attr(value)
            {
                hints.push(family);
            } else if *name == local_name!("size")
                && let Some(size) = parse_legacy_font_size(value)
            {
                hints.push(PropertyDeclaration::FontSize(
                    servo_style::values::specified::FontSize::from_html_size(size),
                ));
            }
        }

        if *name == local_name!("align") {
            use servo_style::values::specified::TextAlign;
            let keyword = match value {
                "left" => Some(StyloTextAlign::MozLeft),
                "right" => Some(StyloTextAlign::MozRight),
                "center" => Some(StyloTextAlign::MozCenter),
                _ => None,
            };

            if let Some(keyword) = keyword {
                hints.push(PropertyDeclaration::TextAlign(TextAlign::Keyword(keyword)));
            }
        }

        // https://html.spec.whatwg.org/multipage/rendering.html#tables-2
        if *name == local_name!("valign")
            && elem.name.ns == ns!(html)
            && matches_tag!(tag, "thead" | "tbody" | "tfoot" | "tr" | "td" | "th")
        {
            use servo_style::values::generics::box_::BaselineShiftKeyword;
            use servo_style::values::specified::{
                AlignmentBaseline, BaselineShift, BaselineSource,
            };
            let longhands = if value.eq_ignore_ascii_case("top") {
                Some((
                    AlignmentBaseline::Baseline,
                    BaselineShift::Keyword(BaselineShiftKeyword::Top),
                ))
            } else if value.eq_ignore_ascii_case("middle") {
                Some((AlignmentBaseline::Middle, BaselineShift::zero()))
            } else if value.eq_ignore_ascii_case("bottom") {
                Some((
                    AlignmentBaseline::Baseline,
                    BaselineShift::Keyword(BaselineShiftKeyword::Bottom),
                ))
            } else if value.eq_ignore_ascii_case("baseline") {
                Some((AlignmentBaseline::Baseline, BaselineShift::zero()))
            } else {
                None
            };

            if let Some((alignment_baseline, baseline_shift)) = longhands {
                hints.push(PropertyDeclaration::BaselineSource(BaselineSource::Auto));
                hints.push(PropertyDeclaration::AlignmentBaseline(alignment_baseline));
                hints.push(PropertyDeclaration::BaselineShift(baseline_shift));
            }
        }

        // https://html.spec.whatwg.org/multipage/rendering.html#dimRendering
        // https://html.spec.whatwg.org/multipage/rendering.html#attributes-for-embedded-content-and-images
        let is_width = *name == local_name!("width");
        let is_height = *name == local_name!("height");
        let is_embedded = is_image_input
            || matches_tag!(
                tag,
                "iframe" | "embed" | "video" | "object" | "img" | "marquee"
            );
        let maps_to_dimension = if is_width {
            is_embedded
                || matches_tag!(
                    tag,
                    "table" | "col" | "colgroup" | "tr" | "td" | "th" | "hr"
                )
        } else {
            is_height
                && (is_embedded
                    || matches_tag!(
                        tag,
                        "table" | "thead" | "tbody" | "tfoot" | "tr" | "td" | "th"
                    ))
        };
        if maps_to_dimension {
            let is_cell = matches_tag!(tag, "td" | "th");
            let ignoring_zero = is_cell || (is_width && *tag == local_name!("table"));
            if let Some(length) = parse_size_attr(value, ignoring_zero) {
                hints.push(if is_width {
                    PropertyDeclaration::Width(size(length))
                } else {
                    PropertyDeclaration::Height(size(length))
                });
            }
        }

        let takes_spacing =
            is_image_input || matches_tag!(tag, "embed" | "img" | "object" | "marquee");
        if takes_spacing
            && matches_tag!(name, "hspace" | "vspace")
            && let Some(length) = parse_size_attr(value, false)
        {
            let margin = Margin::LengthPercentage(length);
            if *name == local_name!("hspace") {
                hints.extend(apply_to_all!(margin => MarginLeft, MarginRight));
            } else {
                hints.extend(apply_to_all!(margin => MarginTop, MarginBottom));
            }
        }

        // https://html.spec.whatwg.org/multipage/rendering.html#the-hr-element-2
        if *tag == local_name!("hr") {
            if *name == local_name!("color")
                && let Some(color) = parse_color_attr(value)
            {
                hints.push(PropertyDeclaration::Color(ColorPropertyValue(color)));
            }
            if *name == local_name!("size")
                && let Some(hr_size) = parse_pixels(value)
            {
                if is_solid_hr {
                    let width = BorderSideWidth::from_px(hr_size as f32 / 2.0);
                    hints.extend(apply_to_all!(width =>
                        BorderTopWidth, BorderRightWidth, BorderBottomWidth, BorderLeftWidth,
                    ));
                } else if hr_size == 1 {
                    hints.push(PropertyDeclaration::BorderBottomWidth(
                        BorderSideWidth::from_px(0.0),
                    ));
                } else if hr_size > 1 {
                    hints.push(PropertyDeclaration::Height(size(px((hr_size - 2) as f32))));
                }
            }
        }

        // https://svgwg.org/svg2-draft/geometry.html#Sizing
        let is_svg_root_size = *tag == local_name!("svg")
            && (*name == local_name!("width") || *name == local_name!("height"));
        if is_svg_root_size && let Some(length) = parse_svg_size_attr(value) {
            hints.push(if *name == local_name!("width") {
                PropertyDeclaration::Width(size(length))
            } else {
                PropertyDeclaration::Height(size(length))
            });
        }

        if let Some(url_data) = &svg_url_data
            && !is_svg_root_size
            && !(is_outermost_svg
                && matches!(
                    name.as_ref(),
                    "transform" | "opacity" | "filter" | "clip-path" | "mask"
                ))
        {
            super::svg_attrs::svg_presentation_hint(tag, name, value, url_data, &mut svg_hint);
            hints.extend(svg_hint.drain().declarations);
        }

        if is_outermost_svg
            && *name == local_name!("transform")
            && let Some(transform) = parse_svg_transform_attr(value)
        {
            hints.push(transform);
        }

        if *name == local_name!("border")
            && (is_image_input || matches_tag!(tag, "img" | "object"))
            && let Some(width) = parse_pixels(value)
        {
            use servo_style::values::specified::BorderStyle;
            hints.extend(apply_to_all!(BorderSideWidth::from_px(width as f32) =>
                BorderTopWidth, BorderRightWidth, BorderBottomWidth, BorderLeftWidth,
            ));
            hints.extend(apply_to_all!(BorderStyle::Solid =>
                BorderTopStyle, BorderRightStyle, BorderBottomStyle, BorderLeftStyle,
            ));
        }

        if expanded_name == nsname!(html:"body") {
            let margin =
                || parse_pixels(value).map(|margin| Margin::LengthPercentage(px(margin as f32)));
            match &**name {
                "text" => {
                    if let Some(color) = parse_color_attr(value) {
                        hints.push(PropertyDeclaration::Color(ColorPropertyValue(color)));
                    }
                }
                "marginwidth" => {
                    if let Some(margin) = margin() {
                        hints.extend(apply_to_all!(margin => MarginLeft, MarginRight));
                    }
                }
                "marginheight" => {
                    if let Some(margin) = margin() {
                        hints.extend(apply_to_all!(margin => MarginTop, MarginBottom));
                    }
                }
                "leftmargin" => {
                    if let Some(margin) = margin() {
                        hints.push(PropertyDeclaration::MarginLeft(margin));
                    }
                }
                "topmargin" => {
                    if let Some(margin) = margin() {
                        hints.push(PropertyDeclaration::MarginTop(margin));
                    }
                }
                _ => {}
            }
        }

        // https://html.spec.whatwg.org/multipage/rendering.html#tables-2
        if *name == local_name!("cellspacing")
            && *tag == local_name!("table")
            && let Some(spacing) = parse_pixels(value)
        {
            use servo_style::values::specified::{BorderSpacing, NonNegativeLength};
            let spacing = NonNegativeLength::from_px(spacing as f32);
            hints.push(PropertyDeclaration::BorderSpacing(BorderSpacing::new(
                spacing.clone(),
                spacing,
            )));
        }

        // https://html.spec.whatwg.org/multipage/rendering.html#the-page
        // https://html.spec.whatwg.org/multipage/rendering.html#tables-2
        if *name == local_name!("bgcolor")
            && elem.name.ns == ns!(html)
            && matches_tag!(
                tag,
                "body" | "marquee" | "table" | "thead" | "tbody" | "tfoot" | "tr" | "td" | "th"
            )
            && let Some(color) = parse_color_attr(value)
        {
            hints.push(PropertyDeclaration::BackgroundColor(color));
        }

        if *name == local_name!("hidden") {
            use servo_style::values::specified::Display;
            hints.push(PropertyDeclaration::Display(Display::None));
        }
    }

    if let Some(lang) = lang {
        hints.push(PropertyDeclaration::XLang(XLang(Atom::from(lang))));
    }

    let wrap = |block: PropertyDeclarationBlock| {
        (!block.is_empty()).then(|| ServoArc::new(guard.wrap(block)))
    };

    // https://html.spec.whatwg.org/multipage/rendering.html#tables-2
    let cell_padding = (*tag == local_name!("table"))
        .then(|| elem.attr(local_name!("cellpadding")))
        .flatten()
        .and_then(parse_pixels)
        .and_then(|padding| {
            let mut block = Hints(PropertyDeclarationBlock::new());
            block.extend(apply_to_all!(NonNegative(px(padding as f32)) =>
                PaddingTop, PaddingRight, PaddingBottom, PaddingLeft,
            ));
            wrap(block.0)
        });

    PresentationalHints {
        own: wrap(hints.0),
        cell_padding,
    }
}

#[must_use]
#[expect(
    clippy::cast_precision_loss,
    reason = "HTML marginwidth/marginheight attributes are small CSS pixel counts"
)]
pub fn frame_margin_block(
    guard: &SharedRwLock,
    horizontal: bool,
    pixels: u32,
) -> ServoArc<Locked<PropertyDeclarationBlock>> {
    let margin = Margin::LengthPercentage(px(pixels as f32));
    let mut block = Hints(PropertyDeclarationBlock::new());
    if horizontal {
        block.extend(apply_to_all!(margin => MarginLeft, MarginRight));
    } else {
        block.extend(apply_to_all!(margin => MarginTop, MarginBottom));
    }
    ServoArc::new(guard.wrap(block.0))
}
