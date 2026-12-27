use super::DocumentHtmlParser;

use crate::{BaseDocument, DocMut, DocumentConfig, NodeStore, StandaloneDocument};

pub struct HtmlDocument {
    inner: StandaloneDocument,
}

impl HtmlDocument {
    pub fn from_html(html: &str, config: DocumentConfig) -> Self {
        Self::parse_with(html, config, DocumentHtmlParser::parse_into_mutator)
    }

    pub fn from_html_in(
        nodes: &mut NodeStore,
        doc_id: u32,
        html: &str,
        config: DocumentConfig,
    ) -> BaseDocument {
        let mut base = BaseDocument::new_in(nodes, doc_id, config);
        let mut doc = DocMut::new(nodes, &mut base);
        let mut mutr = doc.mutate();
        DocumentHtmlParser::parse_into_mutator(&mut mutr, html);
        drop(mutr);
        base
    }

    #[must_use]
    pub fn from_xml_in(
        nodes: &mut NodeStore,
        doc_id: u32,
        xml: &str,
        config: DocumentConfig,
    ) -> BaseDocument {
        let mut base = BaseDocument::new_in(nodes, doc_id, config);
        let mut doc = DocMut::new(nodes, &mut base);
        // https://drafts.csswg.org/selectors-4/#attribute-case
        doc.set_is_html_document(false);
        let mut mutr = doc.mutate();
        DocumentHtmlParser::parse_xml_into_mutator(&mut mutr, xml);
        drop(mutr);
        base
    }

    pub fn from_markup(markup: &str, config: DocumentConfig) -> Self {
        Self::parse_with(
            markup,
            config,
            DocumentHtmlParser::parse_markup_into_mutator,
        )
    }

    fn parse_with(
        content: &str,
        config: DocumentConfig,
        parse: impl for<'a, 'd> Fn(&'a mut crate::DocumentMutator<'d>, &str),
    ) -> Self {
        let mut inner = StandaloneDocument::new(config);
        let mut doc = inner.as_mut();
        let mut mutr = doc.mutate();
        parse(&mut mutr, content);
        drop(mutr);
        HtmlDocument { inner }
    }

    pub fn into_inner(self) -> StandaloneDocument {
        self.inner
    }
}
