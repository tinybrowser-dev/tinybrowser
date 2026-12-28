pub mod animations;
pub mod dom;
pub mod prefs;
pub mod presentational_hints;
pub mod script_animations;
pub mod svg_attrs;
pub mod user_agent;

pub use animations::AnimationDriver;
pub use dom::{StyleNode, StyleView};
pub use prefs::init_stylo_prefs;
pub use presentational_hints::{PresentationalHints, frame_margin_block};
pub use user_agent::UserAgentStylesheet;

use selectors::matching::QuirksMode;
use servo_style::parser::ParserContext;
use servo_style::stylesheets::{CssRuleType, Origin, UrlExtraData};
use style_traits::ParsingMode;

#[must_use]
pub fn author_parser_context(
    url_data: &UrlExtraData,
    rule_type: CssRuleType,
    quirks_mode: QuirksMode,
) -> ParserContext<'_> {
    ParserContext::new(
        Origin::Author,
        url_data,
        Some(rule_type),
        ParsingMode::DEFAULT,
        quirks_mode,
        std::borrow::Cow::Owned(servo_style::stylesheets::Namespaces::default()),
        None,
        None,
        servo_style::substitution::AttrTaint::default(),
    )
}
