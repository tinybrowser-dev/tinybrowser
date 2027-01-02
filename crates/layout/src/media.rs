use dom::NodeId;
use servo_style::stylesheets::{CssRuleType, CustomMediaEvaluator, DocumentStyleSheet, Origin};
use style::{ParsedMediaQuery, parse_media_list};

use crate::{BaseDocument, DocMut};

pub trait MediaQueryEvalExt {
    fn matches(&self, doc: &mut DocMut<'_>) -> bool;
}

impl MediaQueryEvalExt for ParsedMediaQuery {
    fn matches(&self, doc: &mut DocMut<'_>) -> bool {
        let quirks_mode = doc.stylist.quirks_mode();
        self.media_list().evaluate(
            doc.stylist_device(),
            quirks_mode,
            &mut CustomMediaEvaluator::none(),
        )
    }
}

impl BaseDocument {
    fn parse_media_attribute(&self, media: &str) -> ParsedMediaQuery {
        parse_media_list(media, &mut self.stylo_parser_context(CssRuleType::Media))
    }

    pub(crate) fn set_stylesheet_media(&self, stylesheet: &DocumentStyleSheet, media: &str) {
        let list = self.parse_media_attribute(media).into_media_list();
        *stylesheet.0.media.write_with(&mut self.guard.write()) = list;
    }

    pub(crate) fn update_stylesheet_media(&mut self, node_id: NodeId, media: &str) {
        if let Some(sheet) = self.nodes_to_stylesheet.get(&node_id) {
            self.set_stylesheet_media(sheet, media);
            self.stylist
                .force_stylesheet_origins_dirty(Origin::Author.into());
        }
    }
}

impl DocMut<'_> {
    // https://drafts.csswg.org/mediaqueries-5/#mq-syntax
    #[must_use]
    pub fn media_matches(&mut self, media: &str) -> bool {
        self.parse_media_attribute(media).matches(self)
    }
}
