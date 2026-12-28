use crate::{HtmlParserProvider, UserAgentStylesheet};
use dom::request::AbortSignal;
use dom::shell::Viewport;
use dom::time::Timestamp;
use parley::FontContext;
use selectors::matching::QuirksMode;
use servo_style::media_queries::MediaType;
use std::sync::Arc;

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum StyleThreading {
    Parallel,
    #[default]
    Sequential,
}

pub struct DocumentConfig {
    pub viewport: Option<Viewport>,
    pub base_url: Option<String>,
    // https://dom.spec.whatwg.org/#concept-document-encoding
    pub character_set: &'static encoding_rs::Encoding,
    pub ua_stylesheets: Vec<UserAgentStylesheet>,
    pub html_parser_provider: Option<Arc<dyn HtmlParserProvider>>,
    pub font_ctx: Option<FontContext>,
    pub media_type: Option<MediaType>,
    pub scripting_enabled: bool,
    pub allow_declarative_shadow_roots: bool,
    pub style_threading: StyleThreading,
    pub incremental: Option<bool>,
    pub abort_signal: Option<AbortSignal>,
    pub resource_loading_enabled: bool,
    pub quirks_mode: Option<QuirksMode>,
    pub time_origin: Timestamp,
}

impl Default for DocumentConfig {
    fn default() -> Self {
        Self {
            viewport: None,
            base_url: None,
            character_set: encoding_rs::UTF_8,
            ua_stylesheets: vec![UserAgentStylesheet::default_sheet()],
            html_parser_provider: None,
            font_ctx: None,
            media_type: None,
            scripting_enabled: true,
            allow_declarative_shadow_roots: false,
            style_threading: StyleThreading::default(),
            incremental: None,
            abort_signal: None,
            resource_loading_enabled: false,
            quirks_mode: None,
            time_origin: Timestamp::ZERO,
        }
    }
}
