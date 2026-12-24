pub mod color;
pub mod font;
pub mod supports;

use style::context::QuirksMode;
use style::parser::ParserContext;
use style::stylesheets::{CssRuleType, Namespaces, Origin, UrlExtraData};
use style::substitution::AttrTaint;
use style_traits::ParsingMode;

#[must_use]
pub fn url_data() -> UrlExtraData {
    UrlExtraData(style::servo_arc::Arc::new(net::about_blank()))
}

#[must_use]
pub fn parser_context(url_data: &UrlExtraData, rule_type: CssRuleType) -> ParserContext<'_> {
    ParserContext::new(
        Origin::Author,
        url_data,
        Some(rule_type),
        ParsingMode::DEFAULT,
        QuirksMode::NoQuirks,
        std::borrow::Cow::Owned(Namespaces::default()),
        None,
        None,
        AttrTaint::default(),
    )
}
