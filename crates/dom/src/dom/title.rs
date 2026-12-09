use crate::Parsed;
use crate::dom::tree::BlitzId;
use crate::dom_string::DomString;

impl Parsed {
    /// <https://html.spec.whatwg.org/multipage/dom.html#the-title-element-2>
    #[must_use]
    pub fn title_element(&self) -> Option<BlitzId> {
        let base = &self.document.base;
        let root = base.root_node();
        let document_element = root.children.iter().copied().find(|child| {
            base.get_node(*child)
                .is_some_and(|node| node.data.downcast_element().is_some())
        })?;
        let document_element_node = base.get_node(document_element)?;
        if document_element_node
            .data
            .downcast_element()
            .is_some_and(|data| {
                data.name.ns == markup5ever::ns!(svg) && data.name.local.as_str() == "svg"
            })
        {
            return document_element_node
                .children
                .iter()
                .copied()
                .find(|child| {
                    base.get_node(*child)
                        .and_then(|node| node.data.downcast_element())
                        .is_some_and(|data| {
                            data.name.ns == markup5ever::ns!(svg)
                                && data.name.local.as_str() == "title"
                        })
                });
        }
        let mut stack: Vec<BlitzId> = root.children.iter().rev().copied().collect();
        while let Some(id) = stack.pop() {
            let Some(node) = base.get_node(id) else {
                continue;
            };
            if node.data.downcast_element().is_some_and(|data| {
                data.name.ns == markup5ever::ns!(html) && data.name.local.as_str() == "title"
            }) {
                return Some(id);
            }
            stack.extend(node.children.iter().rev().copied());
        }
        None
    }

    /// <https://html.spec.whatwg.org/multipage/dom.html#dom-document-title>
    #[must_use]
    pub fn title(&self) -> DomString {
        self.title_element()
            .map_or_else(DomString::default, |title| {
                self.document
                    .descendant_dom_text(title)
                    .strip_and_collapse_ascii_whitespace()
            })
    }
}
