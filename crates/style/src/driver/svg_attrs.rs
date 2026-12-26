use super::author_parser_context;
use cssparser::Parser;
use selectors::matching::QuirksMode;
use servo_style::properties::{PropertyDeclaration, PropertyId, SourcePropertyDeclaration};
use servo_style::stylesheets::{CssRuleType, UrlExtraData};
use servo_style::values::specified::svg::DProperty;
use servo_style::values::specified::svg_path::SVGPathData;
use style_traits::ParsingMode;

pub fn svg_presentation_hint(
    tag: &str,
    name: &str,
    value: &str,
    url_extra_data: &UrlExtraData,
    out: &mut SourcePropertyDeclaration,
) {
    if !is_presentation_attribute(tag, name) {
        return;
    }
    let translated;
    let value = match name {
        "transform" => {
            let Some(css) = svg_transform_to_css(value) else {
                return;
            };
            translated = css;
            translated.as_str()
        }
        "d" => {
            let (path, _ok) = SVGPathData::parse_bytes(value.as_bytes());
            out.push(PropertyDeclaration::D(DProperty::Path(path)));
            return;
        }
        _ => value,
    };

    let mut context =
        author_parser_context(url_extra_data, CssRuleType::Style, QuirksMode::NoQuirks);
    context.parsing_mode = ParsingMode::ALLOW_UNITLESS_LENGTH;

    let Ok(property_id) = PropertyId::parse(name, &context) else {
        return;
    };
    let mut parser = Parser::new(value);
    if PropertyDeclaration::parse_into(out, property_id, &mut context, &mut parser).is_err() {
        out.declarations.clear();
    }
}

fn is_presentation_attribute(tag: &str, name: &str) -> bool {
    match name {
        // https://svgwg.org/svg2-draft/styling.html#PresentationAttributes
        "alignment-baseline"
        | "baseline-shift"
        | "clip-path"
        | "color"
        | "cursor"
        | "direction"
        | "display"
        | "dominant-baseline"
        | "fill-opacity"
        | "fill-rule"
        | "filter"
        | "font-family"
        | "font-size"
        | "font-size-adjust"
        | "font-stretch"
        | "font-style"
        | "font-variant"
        | "font-weight"
        | "image-rendering"
        | "letter-spacing"
        | "mask"
        | "mask-type"
        | "opacity"
        | "overflow"
        | "pointer-events"
        | "stroke"
        | "stroke-dasharray"
        | "stroke-dashoffset"
        | "stroke-linecap"
        | "stroke-linejoin"
        | "stroke-miterlimit"
        | "stroke-opacity"
        | "stroke-width"
        | "text-decoration"
        | "text-overflow"
        | "text-rendering"
        | "transform-origin"
        | "unicode-bidi"
        | "visibility"
        | "white-space"
        | "word-spacing"
        | "writing-mode"
        | "clip-rule"
        | "color-interpolation"
        | "color-interpolation-filters"
        | "flood-color"
        | "flood-opacity"
        | "lighting-color"
        | "marker-end"
        | "marker-mid"
        | "marker-start"
        | "paint-order"
        | "shape-rendering"
        | "stop-color"
        | "stop-opacity"
        | "text-anchor"
        | "vector-effect" => true,
        "fill" => !matches!(
            tag,
            "animate" | "animateMotion" | "animateTransform" | "set"
        ),
        "transform" => !matches!(tag, "pattern" | "linearGradient" | "radialGradient"),
        "cx" | "cy" => matches!(tag, "circle" | "ellipse"),
        "r" => tag == "circle",
        "rx" | "ry" => matches!(tag, "ellipse" | "rect"),
        "x" | "y" | "width" | "height" => {
            matches!(tag, "rect" | "image" | "foreignObject" | "svg")
        }
        "d" => tag == "path",
        _ => false,
    }
}

#[must_use]
pub fn svg_transform_to_css(value: &str) -> Option<String> {
    let ts: svgtypes::Transform = value.parse().ok()?;
    Some(format!(
        "matrix({}, {}, {}, {}, {}, {})",
        ts.a, ts.b, ts.c, ts.d, ts.e, ts.f
    ))
}
