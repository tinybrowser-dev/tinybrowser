// https://drafts.csswg.org/css-color-4/#parse-a-css-color-value
// https://html.spec.whatwg.org/multipage/canvas.html#dom-context-2d-fillstyle

use servo_style::color::{AbsoluteColor, ColorSpace};
use servo_style::device::Device;
use servo_style::stylesheets::CssRuleType;
use servo_style::values::Parser;
use servo_style::values::specified::Color as SpecifiedColor;
use style_traits::ToCss;

pub struct ParsedColor {
    pub absolute: AbsoluteColor,
    pub bytes: [u8; 4],
    pub value: [f32; 4],
    pub serialized: Option<String>,
}

// https://drafts.csswg.org/css-color-4/#currentcolor-color
fn parse_absolute(
    input: &str,
    device: Option<&Device>,
    current: &AbsoluteColor,
) -> Option<AbsoluteColor> {
    let url_data = crate::css::url_data();
    let context = crate::css::parser_context(&url_data, CssRuleType::Style);
    let mut parser = Parser::new(input);
    let computed = SpecifiedColor::parse_and_compute(&context, &mut parser, device).ok()?;
    Some(computed.resolve_to_absolute(current))
}

#[must_use]
pub fn parse_exact(
    input: &str,
    device: Option<&Device>,
    current: &AbsoluteColor,
) -> Option<ParsedColor> {
    let absolute = parse_absolute(input, device, current)?;
    let srgb = absolute.to_color_space(ColorSpace::Srgb);
    let value = [
        srgb.components.0,
        srgb.components.1,
        srgb.components.2,
        srgb.alpha,
    ];
    // https://drafts.csswg.org/css-color-4/#serializing-color-values
    let serialized = if absolute.is_legacy_syntax() {
        None
    } else {
        Some(absolute.to_css_string())
    };
    Some(ParsedColor {
        absolute,
        bytes: to_bytes(value),
        value,
        serialized,
    })
}

#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "channels are clamped to 0..1 before scaling to 0..255"
)]
#[must_use]
pub fn to_bytes([r, g, b, a]: [f32; 4]) -> [u8; 4] {
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    [channel(r), channel(g), channel(b), channel(a)]
}

// https://drafts.csswg.org/css-color-4/#parse-a-css-color-value — parses to sRGB bytes and rejects `currentcolor`.
#[must_use]
pub fn parse_rgba(input: &str) -> Option<[u8; 4]> {
    let url_data = crate::css::url_data();
    let context = crate::css::parser_context(&url_data, CssRuleType::Style);
    let mut parser = Parser::new(input);
    let computed = SpecifiedColor::parse_and_compute(&context, &mut parser, None).ok()?;
    if parser.expect_exhausted().is_err() || computed.is_currentcolor() {
        return None;
    }
    let srgb = computed
        .resolve_to_absolute(&AbsoluteColor::BLACK)
        .to_color_space(ColorSpace::Srgb);
    Some(to_bytes([
        srgb.components.0,
        srgb.components.1,
        srgb.components.2,
        srgb.alpha,
    ]))
}
