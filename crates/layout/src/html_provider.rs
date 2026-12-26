use crate::DocumentMutator;
use dom::NodeId;

pub trait HtmlParserProvider {
    fn parse_inner_html(&self, mutr: &mut DocumentMutator<'_>, element_id: NodeId, html: &str);
}

pub struct DummyHtmlParserProvider;
impl HtmlParserProvider for DummyHtmlParserProvider {
    fn parse_inner_html(&self, mutr: &mut DocumentMutator<'_>, element_id: NodeId, html: &str) {
        let _ = mutr;
        let _ = element_id;
        let _ = html;
    }
}
