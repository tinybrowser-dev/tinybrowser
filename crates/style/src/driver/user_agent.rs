use std::sync::LazyLock;

use crate::DEFAULT_CSS;
use crate::url_extra::DocumentUrlExt;
use dom::DocumentUrl;
use servo_style::media_queries::MediaList;
use servo_style::servo_arc::Arc as ServoArc;
use servo_style::stylesheets::{AllowImportRules, DocumentStyleSheet, Origin, Stylesheet};
use servo_style::{context::QuirksMode, shared_lock::SharedRwLock};

use super::prefs::init_stylo_prefs;

#[derive(Clone, Debug, PartialEq)]
pub struct UserAgentStylesheet(pub DocumentStyleSheet);

impl UserAgentStylesheet {
    #[must_use]
    pub fn parse(css: &str) -> Self {
        init_stylo_prefs();

        let lock = SharedRwLock::read_only();
        let data = Stylesheet::from_str(
            css,
            DocumentUrl::default().url_extra_data(),
            Origin::UserAgent,
            ServoArc::new(lock.wrap(MediaList::empty())),
            lock,
            None,
            None,
            QuirksMode::NoQuirks,
            AllowImportRules::No,
        );
        Self(DocumentStyleSheet(ServoArc::new(data)))
    }

    pub fn default_sheet() -> Self {
        static SHEET: LazyLock<UserAgentStylesheet> =
            LazyLock::new(|| UserAgentStylesheet::parse(DEFAULT_CSS));
        SHEET.clone()
    }

    #[must_use]
    pub fn sheet(&self) -> &DocumentStyleSheet {
        &self.0
    }
}
