pub mod device;
pub mod traversal;

pub(crate) use device::{DeviceChanges, make_device, make_media_data};
pub use style::{
    PresentationalHints, StyleNode, StyleView, UserAgentStylesheet, author_parser_context,
    frame_margin_block, init_stylo_prefs,
};

use servo_style::parser::ParserContext;
use servo_style::stylesheets::CssRuleType;

use crate::BaseDocument;

impl BaseDocument {
    pub(crate) fn stylo_parser_context(&self, rule_type: CssRuleType) -> ParserContext<'_> {
        author_parser_context(&self.url_extra_data, rule_type, self.stylist.quirks_mode())
    }
}
