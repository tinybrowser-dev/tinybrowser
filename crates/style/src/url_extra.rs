use dom::DocumentUrl;
use servo_style::servo_arc::Arc as ServoArc;
use servo_style::stylesheets::UrlExtraData;

pub trait DocumentUrlExt {
    fn url_extra_data(&self) -> UrlExtraData;
}

impl DocumentUrlExt for DocumentUrl {
    fn url_extra_data(&self) -> UrlExtraData {
        UrlExtraData(ServoArc::new((**self).clone()))
    }
}
