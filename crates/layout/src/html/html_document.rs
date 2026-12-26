use std::ops::{Deref, DerefMut};

use super::DocumentHtmlParser;

use crate::{BaseDocument, DocumentConfig};

pub struct HtmlDocument {
    inner: BaseDocument,
}

impl Deref for HtmlDocument {
    type Target = BaseDocument;
    fn deref(&self) -> &BaseDocument {
        &self.inner
    }
}
impl DerefMut for HtmlDocument {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.inner
    }
}
impl From<HtmlDocument> for BaseDocument {
    fn from(doc: HtmlDocument) -> BaseDocument {
        doc.inner
    }
}

impl HtmlDocument {
    pub fn from_html(html: &str, config: DocumentConfig) -> Self {
        Self::parse_with(html, config, DocumentHtmlParser::parse_into_mutator)
    }

    #[must_use]
    pub fn from_xml(xml: &str, config: DocumentConfig) -> Self {
        let mut doc = BaseDocument::new(config);
        // https://drafts.csswg.org/selectors-4/#attribute-case
        doc.set_is_html_document(false);
        let mut mutr = doc.mutate();
        DocumentHtmlParser::parse_xml_into_mutator(&mut mutr, xml);
        drop(mutr);
        HtmlDocument { inner: doc }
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
        let mut doc = BaseDocument::new(config);
        let mut mutr = doc.mutate();
        parse(&mut mutr, content);
        drop(mutr);
        HtmlDocument { inner: doc }
    }

    pub fn into_inner(self) -> BaseDocument {
        self.into()
    }
}
