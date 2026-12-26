pub mod color;
pub mod font;
pub mod supports;

use std::sync::LazyLock;

use servo_style::context::QuirksMode;
use servo_style::parser::ParserContext;
use servo_style::stylesheets::{CssRuleType, Namespaces, Origin, UrlExtraData};
use servo_style::substitution::AttrTaint;
use style_traits::ParsingMode;
use url::Url;

#[must_use]
pub fn url_data() -> UrlExtraData {
    static ABOUT_BLANK: LazyLock<UrlExtraData> = LazyLock::new(|| {
        UrlExtraData::from(Url::parse("about:blank").expect("about:blank is a valid URL"))
    });
    ABOUT_BLANK.clone()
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
