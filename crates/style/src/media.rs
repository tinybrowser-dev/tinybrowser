use std::sync::LazyLock;

use cssparser::Parser;
use selectors::matching::QuirksMode;
use servo_style::media_queries::MediaList;
use servo_style::parser::ParserContext;
use servo_style::stylesheets::{CssRuleType, UrlExtraData};
use style_traits::ToCss;
use url::Url;

use crate::driver::{author_parser_context, init_stylo_prefs};

#[derive(Clone, Debug)]
pub struct ParsedMediaQuery(MediaList);

impl ParsedMediaQuery {
    #[must_use]
    pub fn css_text(&self) -> String {
        self.0.to_css_string()
    }

    #[must_use]
    pub fn media_list(&self) -> &MediaList {
        &self.0
    }

    #[must_use]
    pub fn into_media_list(self) -> MediaList {
        self.0
    }
}

#[must_use]
pub fn parse_media_query(query: &str) -> ParsedMediaQuery {
    static URL_DATA: LazyLock<UrlExtraData> = LazyLock::new(|| {
        UrlExtraData::from(Url::parse("about:blank").expect("about:blank is a valid URL"))
    });

    init_stylo_prefs();
    parse_media_list(
        query,
        &mut author_parser_context(&URL_DATA, CssRuleType::Media, QuirksMode::NoQuirks),
    )
}

#[must_use]
pub fn parse_media_list(query: &str, context: &mut ParserContext<'_>) -> ParsedMediaQuery {
    ParsedMediaQuery(MediaList::parse(context, &mut Parser::new(query)))
}
