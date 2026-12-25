use crate::{HtmlParserProvider, UserAgentStylesheet};
use blitz_traits::net::{AbortSignal, NetProvider};
use blitz_traits::shell::{ShellProvider, Viewport};
use blitz_traits::time::Timestamp;
use parley::FontContext;
use selectors::matching::QuirksMode;
use std::sync::Arc;
use style::media_queries::MediaType;

#[derive(Default, Clone, Copy, PartialEq, Eq, Debug)]
pub enum StyleThreading {
    Parallel,
    #[default]
    Sequential,
}

pub struct DocumentConfig {
    pub viewport: Option<Viewport>,
    pub base_url: Option<String>,
    pub ua_stylesheets: Vec<UserAgentStylesheet>,
    pub net_provider: Option<Arc<dyn NetProvider>>,
    pub shell_provider: Option<Arc<dyn ShellProvider>>,
    pub html_parser_provider: Option<Arc<dyn HtmlParserProvider>>,
    pub font_ctx: Option<FontContext>,
    pub media_type: Option<MediaType>,
    pub scripting_enabled: bool,
    pub allow_declarative_shadow_roots: bool,
    pub style_threading: StyleThreading,
    pub incremental: Option<bool>,
    pub abort_signal: Option<AbortSignal>,
    pub image_settle: Option<Arc<dyn crate::document::ImageSettleObserver>>,
    pub quirks_mode: Option<QuirksMode>,
    pub time_origin: Timestamp,
}

impl Default for DocumentConfig {
    fn default() -> Self {
        Self {
            viewport: None,
            base_url: None,
            ua_stylesheets: vec![UserAgentStylesheet::default_sheet()],
            net_provider: None,
            shell_provider: None,
            html_parser_provider: None,
            image_settle: None,
            font_ctx: None,
            media_type: None,
            scripting_enabled: true,
            allow_declarative_shadow_roots: false,
            style_threading: StyleThreading::default(),
            incremental: None,
            abort_signal: None,
            quirks_mode: None,
            time_origin: Timestamp::ZERO,
        }
    }
}
