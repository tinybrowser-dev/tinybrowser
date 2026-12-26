// https://drafts.csswg.org/css-fonts-4/#src-desc
// https://drafts.csswg.org/css-font-loading/#dom-fontface-status

use servo_style::font_face::FontFaceRule;
use servo_style::servo_arc::Arc as ServoArc;
use servo_style::shared_lock::Locked;

// https://drafts.csswg.org/css-font-loading/#font-face-css-connection
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FontFaceId(pub u64);

pub struct FontFaceRuleRecord {
    pub rule: ServoArc<Locked<FontFaceRule>>,
    pub sheet: u64,
}

#[derive(Debug, Clone)]
pub struct PendingFontFaceEvent {
    pub id: FontFaceId,
    pub status: FontFaceLoadStatus,
    pub url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontFaceLoadStatus {
    Loaded,
    // https://drafts.csswg.org/css-fonts-4/#src-desc
    Error,
}

// https://drafts.csswg.org/css-font-loading/#enumdef-fontfaceloadstatus
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontFaceRuleStatus {
    Unloaded,
    Loading,
    Loaded,
    Error,
}
