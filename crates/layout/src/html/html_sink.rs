use html5ever::ParseOpts;
use html5ever::tokenizer::{Tokenizer, TokenizerOpts};
use html5ever::tree_builder::{TreeBuilder, TreeBuilderOpts};
use std::borrow::Cow;
use std::cell::{Cell, Ref, RefCell};

use crate::node::Attribute;
use crate::web_dom::insertion::MAX_TREE_DEPTH;
use crate::{
    CustomElementRegistry, DocumentMutator, HtmlParserProvider, NodeData, NodeId, ShadowRootInit,
    is_valid_custom_element_name, local_name, ns,
};
use html5ever::{
    QualName,
    tendril::{StrTendril, TendrilSink},
    tree_builder::{ElementFlags, NodeOrText, QuirksMode, TreeSink},
};
use xml5ever::tree_builder::XmlTreeSink;

fn html5ever_to_dom_attr(attr: html5ever::Attribute) -> Attribute {
    Attribute {
        name: attr.name,
        value: attr.value.as_ref().into(),
    }
}

#[derive(Copy, Clone, Default, Debug)]
pub struct HtmlProvider;

impl HtmlParserProvider for HtmlProvider {
    fn parse_inner_html(&self, mutr: &mut DocumentMutator<'_>, element_id: NodeId, html: &str) {
        DocumentHtmlParser::parse_inner_html_into_mutator(mutr, element_id, html);
    }
}

pub trait DocMutator {
    fn with_mutator<R>(&self, f: impl FnOnce(&mut DocumentMutator<'_>) -> R) -> R;

    fn with_document<R>(&self, f: impl FnOnce(crate::DocRef<'_>) -> R) -> R {
        self.with_mutator(|mutr| f(mutr.doc.as_ref()))
    }

    // https://dom.spec.whatwg.org/#concept-node-document — a script can adopt an open element, so its document is not always the document of the parser.
    fn with_mutator_of<R>(
        &self,
        _node: NodeId,
        f: impl FnOnce(&mut DocumentMutator<'_>) -> R,
    ) -> R {
        self.with_mutator(f)
    }

    // https://dom.spec.whatwg.org/#concept-node-document
    fn with_document_of<R>(&self, _node: NodeId, f: impl FnOnce(crate::DocRef<'_>) -> R) -> R {
        self.with_document(f)
    }

    // https://dom.spec.whatwg.org/#concept-node-insert
    // https://dom.spec.whatwg.org/#concept-node-adopt
    fn adopt_into_document_of(&self, _parent: NodeId, _node: NodeId) {}

    // https://github.com/servo/html5ever/blob/main/markup5ever/interface/tree_builder.rs — `TreeSink::elem_name` returns a borrow tied to `&self`, so a handle whose names live behind a `RefCell` stages the name and lends it for the call.
    fn with_elem_name(&self, id: NodeId) -> Ref<'_, QualName>;

    // https://html.spec.whatwg.org/multipage/parsing.html#creating-and-inserting-nodes
    fn on_node_inserted(&self, _node: NodeId) {}

    // https://html.spec.whatwg.org/multipage/parsing.html#create-an-element-for-the-token
    fn construct_custom_element(
        &self,
        _document: NodeId,
        _name: &QualName,
        _attrs: &[Attribute],
        _registry: CustomElementRegistry,
    ) -> Option<NodeId> {
        None
    }

    // https://dom.spec.whatwg.org/#queue-a-tree-mutation-record
    fn on_child_added(&self, _node: NodeId) {}

    fn on_child_removing(&self, _node: NodeId) {}

    fn on_children_moved(&self, _old_parent: NodeId, _new_parent: NodeId, _children: &[NodeId]) {}

    // https://html.spec.whatwg.org/multipage/form-elements.html#the-option-element
    fn on_option_parsed(&self, _option: NodeId) {}

    // https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream
    fn set_current_line(&self, _line_number: u64) {}
}

pub struct BorrowedMutator<'m, 'doc> {
    mutator: RefCell<&'m mut DocumentMutator<'doc>>,
}

impl<'m, 'doc> BorrowedMutator<'m, 'doc> {
    pub fn new(mutr: &'m mut DocumentMutator<'doc>) -> Self {
        Self {
            mutator: RefCell::new(mutr),
        }
    }
}

impl DocMutator for BorrowedMutator<'_, '_> {
    fn with_mutator<R>(&self, f: impl FnOnce(&mut DocumentMutator<'_>) -> R) -> R {
        f(&mut self.mutator.borrow_mut())
    }

    fn with_document<R>(&self, f: impl FnOnce(crate::DocRef<'_>) -> R) -> R {
        f(self.mutator.borrow().doc.as_ref())
    }

    fn with_elem_name(&self, id: NodeId) -> Ref<'_, QualName> {
        Ref::map(self.mutator.borrow(), |mutr| {
            mutr.element_name(id)
                .expect("TreeSink::elem_name called on a node which is not an element!")
        })
    }
}

pub struct DocumentHtmlParser<H: DocMutator> {
    document_mutator: H,

    pub errors: RefCell<Vec<Cow<'static, str>>>,

    pub quirks_mode: Cell<QuirksMode>,
    pub is_xml: bool,
    open_xml_elements: Cell<usize>,

    // https://html.spec.whatwg.org/multipage/parsing.html#parsing-html-fragments
    fragment_registry: Option<CustomElementRegistry>,
}

impl<'m, 'doc> DocumentHtmlParser<BorrowedMutator<'m, 'doc>> {
    #[track_caller]
    pub fn new(
        mutr: &'m mut DocumentMutator<'doc>,
    ) -> DocumentHtmlParser<BorrowedMutator<'m, 'doc>> {
        DocumentHtmlParser::from_handle(BorrowedMutator::new(mutr))
    }
}

// http://www.w3.org/1999/xhtml
fn root_element_has_xhtml_namespace(html: &str) -> bool {
    let rest = html.trim_start_matches('\u{feff}').trim_start();
    let Some(rest) = rest.strip_prefix("<html") else {
        return false;
    };
    let Some(tag_end) = rest.find('>') else {
        return false;
    };
    rest[..tag_end].contains("xmlns=\"http://www.w3.org/1999/xhtml\"")
        || rest[..tag_end].contains("xmlns='http://www.w3.org/1999/xhtml'")
}

fn parser_quirks(mode: crate::StyleQuirksMode) -> QuirksMode {
    match mode {
        crate::StyleQuirksMode::Quirks => QuirksMode::Quirks,
        crate::StyleQuirksMode::LimitedQuirks => QuirksMode::LimitedQuirks,
        crate::StyleQuirksMode::NoQuirks => QuirksMode::NoQuirks,
    }
}

fn style_quirks(mode: QuirksMode) -> crate::StyleQuirksMode {
    match mode {
        QuirksMode::Quirks => crate::StyleQuirksMode::Quirks,
        QuirksMode::LimitedQuirks => crate::StyleQuirksMode::LimitedQuirks,
        QuirksMode::NoQuirks => crate::StyleQuirksMode::NoQuirks,
    }
}

impl<H: DocMutator> DocumentHtmlParser<H> {
    pub fn from_handle(mutator: H) -> DocumentHtmlParser<H> {
        DocumentHtmlParser {
            document_mutator: mutator,
            errors: RefCell::new(Vec::new()),
            quirks_mode: Cell::new(QuirksMode::NoQuirks),
            is_xml: false,
            open_xml_elements: Cell::new(0),
            fragment_registry: None,
        }
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#appropriate-place-for-inserting-a-node
    fn intended_parent(&self, (node, fallback): (&NodeId, Option<&NodeId>)) -> NodeId {
        match fallback {
            None => *node,
            Some(fallback) => self
                .document_mutator
                .with_document_of(*node, |doc| {
                    doc.get_node(*node).and_then(|node| node.parent)
                })
                .unwrap_or(*fallback),
        }
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#create-an-element-for-the-token
    fn registry_for_token(
        &self,
        name: &QualName,
        attrs: &[html5ever::Attribute],
        intended_parent: NodeId,
    ) -> CustomElementRegistry {
        let keeps_null = name.ns == ns!(html)
            && attrs.iter().any(|attr| {
                attr.name.ns == ns!() && attr.name.local.as_str() == "customelementregistry"
            });
        if keeps_null {
            return CustomElementRegistry::KeptNull;
        }
        self.document_mutator
            .with_document_of(intended_parent, |doc| {
                if let Some(registry) = self.fragment_registry
                    && intended_parent == doc.root_node().id
                {
                    return registry.inherited();
                }
                doc.look_up_custom_element_registry(intended_parent)
                    .inherited()
            })
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:third_party/blink/renderer/core/xml/parser/xml_document_parser.cc — PushCurrentNode: a document nested past kMaxXMLTreeDepth is a fatal error.
    fn can_nest_xml(&self, child: NodeId) -> bool {
        let is_element = self.document_mutator.with_document_of(child, |doc| {
            doc.get_node(child)
                .is_some_and(|node| node.element_data().is_some())
        });
        if !self.is_xml || !is_element {
            return true;
        }
        self.open_xml_elements.update(|open| open + 1);
        if self.open_xml_elements.get() == MAX_TREE_DEPTH {
            self.parse_error(Cow::Borrowed("Excessive node nesting."));
        }
        self.open_xml_elements.get() < MAX_TREE_DEPTH
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#insert-an-element-at-the-adjusted-insertion-location
    fn can_insert(&self, parent: NodeId, child: NodeId) -> bool {
        self.document_mutator
            .with_document_of(parent, |doc| self.can_insert_in(doc, parent, child))
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#insert-an-element-at-the-adjusted-insertion-location
    fn can_insert_in(&self, doc: crate::DocRef<'_>, parent: NodeId, child: NodeId) -> bool {
        let Some(node) = doc.tree().get(child) else {
            return false;
        };
        if matches!(node.data, NodeData::Document(_)) {
            return false;
        }
        let Some(element) = node.data.downcast_element() else {
            return true;
        };
        if node.parent.is_some() {
            return false;
        }
        // https://html.spec.whatwg.org/multipage/parsing.html#parsing-html-fragments — the root of a fragment goes into a document of its own; here it is a temporary child of the live one.
        if self.fragment_registry.is_none()
            && parent == doc.root_node().id
            && doc.root_node().children_iter(doc.tree()).any(|id| {
                doc.get_node(id)
                    .is_some_and(|node| node.data.downcast_element().is_some())
            })
        {
            return false;
        }
        if !node.has_children()
            && element.shadow_root().is_none()
            && element.template_contents().is_none()
        {
            return true;
        }
        // https://dom.spec.whatwg.org/#concept-tree-host-including-inclusive-ancestor
        let mut ancestor = Some(parent);
        while let Some(id) = ancestor {
            if id == child {
                return false;
            }
            ancestor = doc.get_node(id).and_then(|node| match &node.data {
                NodeData::ShadowRoot { host, .. } => Some(*host),
                NodeData::Fragment { host } => *host,
                _ => node.parent,
            });
        }
        true
    }

    fn document_has_element(&self) -> bool {
        self.document_mutator.with_document(|doc| {
            let root = doc.root_node().id;
            doc.get_node(root).is_some_and(|node| {
                node.children_iter(doc.tree()).any(|child| {
                    doc.get_node(child)
                        .is_some_and(|node| node.data.downcast_element().is_some())
                })
            })
        })
    }

    // https://dom.spec.whatwg.org/#concept-node-ensure-pre-insert-validity
    fn document_has_doctype(&self) -> bool {
        self.document_mutator.with_document(|doc| {
            let root = doc.root_node().id;
            doc.get_node(root).is_some_and(|node| {
                node.children_iter(doc.tree()).any(|child| {
                    doc.get_node(child)
                        .is_some_and(|node| matches!(node.data, crate::NodeData::Doctype { .. }))
                })
            })
        })
    }
}

impl DocumentHtmlParser<BorrowedMutator<'_, '_>> {
    pub fn parse_into_mutator(mutr: &mut DocumentMutator<'_>, html: &str) {
        let quirks_mode = parser_quirks(mutr.doc.quirks_mode());
        let scripting_enabled = mutr.doc.scripting_enabled();
        let mut sink = DocumentHtmlParser::new(mutr);
        sink.is_xml = false;
        let opts = ParseOpts {
            tokenizer: TokenizerOpts::default(),
            tree_builder: TreeBuilderOpts {
                exact_errors: false,
                // <https://html.spec.whatwg.org/multipage/scripting.html#the-noscript-element>
                scripting_enabled,
                iframe_srcdoc: false,
                drop_doctype: false,
                quirks_mode,
            },
        };
        html5ever::parse_document(sink, opts)
            .from_utf8()
            .read_from(&mut html.as_bytes())
            .unwrap();
    }

    pub fn parse_xml_into_mutator(mutr: &mut DocumentMutator<'_>, xml: &str) {
        let mut sink = DocumentHtmlParser::new(mutr);
        sink.is_xml = true;
        xml5ever::driver::parse_document_expanding_entities(
            sink,
            xml5ever::driver::XmlParseOpts::default(),
            xml,
        );
    }

    pub fn parse_markup_into_mutator(mutr: &mut DocumentMutator<'_>, markup: &str) {
        let is_xhtml_doc = markup.starts_with("<?xml")
            || markup.starts_with("<!DOCTYPE") && {
                let first_line = markup.lines().next().unwrap();
                first_line.contains("XHTML") || first_line.contains("xhtml")
            }
            || root_element_has_xhtml_namespace(markup);

        if is_xhtml_doc {
            Self::parse_xml_into_mutator(mutr, markup);
        } else {
            Self::parse_into_mutator(mutr, markup);
        }
    }

    pub fn parse_inner_html_into_mutator(
        mutr: &mut DocumentMutator<'_>,
        element_id: NodeId,
        html: &str,
    ) {
        let quirks_mode = parser_quirks(mutr.doc.quirks_mode());
        let scripting_enabled = mutr.doc.scripting_enabled();
        let registry = mutr.doc.look_up_custom_element_registry(element_id);
        let mut sink = DocumentHtmlParser::new(mutr);
        sink.fragment_registry = Some(registry);

        let opts = ParseOpts {
            tokenizer: TokenizerOpts::default(),
            tree_builder: TreeBuilderOpts {
                exact_errors: false,
                // <https://html.spec.whatwg.org/multipage/scripting.html#the-noscript-element>
                scripting_enabled,
                iframe_srcdoc: false,
                drop_doctype: true,
                quirks_mode,
            },
        };
        html5ever::driver::parse_fragment_for_element(
            sink,
            opts,
            element_id,
            scripting_enabled,
            None,
        )
        .from_utf8()
        .read_from(&mut html.as_bytes())
        .unwrap();

        // https://html.spec.whatwg.org/multipage/parsing.html#parsing-html-fragments
        let document_id = mutr.doc.root_node().id;
        let fragment_root_id = mutr.last_child_id(document_id).unwrap();
        let child_ids = mutr.child_ids(fragment_root_id);
        let destination = {
            if mutr.is_template_element(element_id) {
                mutr.template_contents(element_id)
            } else {
                element_id
            }
        };
        mutr.append_children(destination, &child_ids);
        mutr.remove_and_drop_node(fragment_root_id);
    }
}

pub fn streaming_tokenizer<H: DocMutator + 'static>(
    handle: H,
    opts: ParseOpts,
) -> Tokenizer<TreeBuilder<NodeId, DocumentHtmlParser<H>>> {
    let sink = DocumentHtmlParser::from_handle(handle);
    let tree_builder = TreeBuilder::new(sink, opts.tree_builder);
    Tokenizer::new(tree_builder, opts.tokenizer)
}

impl<H: DocMutator> TreeSink for DocumentHtmlParser<H> {
    type Output = ();

    type Handle = NodeId;

    // https://github.com/servo/html5ever/blob/main/markup5ever/interface/tree_builder.rs — `ElemName` must deref to `QualName`; the mutator handle lends it for the length of the callback.
    type ElemName<'a>
        = Ref<'a, QualName>
    where
        Self: 'a;

    fn finish(self) -> Self::Output {}

    fn parse_error(&self, msg: Cow<'static, str>) {
        self.errors.borrow_mut().push(msg.clone());
        if self.is_xml {
            self.document_mutator
                .with_mutator(|mutr| mutr.doc.push_parse_error(msg.into_owned()));
        }
    }

    fn set_current_line(&self, line_number: u64) {
        self.document_mutator.set_current_line(line_number);
    }

    fn get_document(&self) -> Self::Handle {
        self.document_mutator
            .with_document(|doc| doc.root_node().id)
    }

    fn elem_name<'a>(&'a self, target: &'a Self::Handle) -> Self::ElemName<'a> {
        self.document_mutator.with_elem_name(*target)
    }

    fn create_element(
        &self,
        name: QualName,
        attrs: Vec<html5ever::Attribute>,
        _flags: ElementFlags,
    ) -> Self::Handle {
        let attrs = attrs.into_iter().map(html5ever_to_dom_attr).collect();
        let element = self
            .document_mutator
            .with_mutator(|mutr| mutr.create_element(name, attrs));
        // https://html.spec.whatwg.org/multipage/parsing.html#creating-and-inserting-nodes
        self.document_mutator.on_node_inserted(element);
        element
    }

    fn create_element_for_token(
        &self,
        name: QualName,
        attrs: Vec<html5ever::Attribute>,
        _flags: ElementFlags,
        intended_parent: (&Self::Handle, Option<&Self::Handle>),
    ) -> Self::Handle {
        // https://html.spec.whatwg.org/multipage/parsing.html#create-an-element-for-the-token — the element belongs to the node document of its intended parent.
        let intended_parent = self.intended_parent(intended_parent);
        let registry = self.registry_for_token(&name, &attrs, intended_parent);
        let attrs: Vec<_> = attrs.into_iter().map(html5ever_to_dom_attr).collect();
        let is_value = attrs
            .iter()
            .find(|attr| attr.name.ns == ns!() && attr.name.local.as_str() == "is")
            .map(|attr| attr.value.as_lossy_str());
        let constructed = if self.fragment_registry.is_none()
            && name.ns == ns!(html)
            && (is_valid_custom_element_name(&name.local) || is_value.is_some())
        {
            let document = self
                .document_mutator
                .with_document_of(intended_parent, |doc| doc.root_node().id);
            self.document_mutator
                .construct_custom_element(document, &name, &attrs, registry)
        } else {
            None
        };
        let element = constructed.unwrap_or_else(|| {
            self.document_mutator
                .with_mutator_of(intended_parent, |mutr| {
                    let element = mutr.create_element(name, attrs);
                    mutr.set_custom_element_registry(element, registry);
                    element
                })
        });
        // https://html.spec.whatwg.org/multipage/parsing.html#creating-and-inserting-nodes
        self.document_mutator.on_node_inserted(element);
        element
    }

    fn create_comment(&self, text: StrTendril) -> Self::Handle {
        self.document_mutator
            .with_mutator(|mutr| mutr.create_comment_node(&text))
    }

    fn create_pi(&self, target: StrTendril, data: StrTendril) -> Self::Handle {
        // https://www.w3.org/TR/xml/#sec-prolog-dtd
        // https://www.w3.org/TR/xml#sec-pi
        if target.eq_ignore_ascii_case("xml") && !self.document_has_element() {
            return self.get_document();
        }
        self.document_mutator
            .with_mutator(|mutr| mutr.create_processing_instruction_node(&target, &data))
    }

    fn append(&self, parent_id: &Self::Handle, child: NodeOrText<Self::Handle>) {
        // https://html.spec.whatwg.org/multipage/semantics.html#the-style-element — the `_parsing` mutations defer `<style>` recording to `pop`, so streaming text chunks do not reparse partial CSS.
        let inserted = match child {
            NodeOrText::AppendNode(id) => {
                if !self.can_nest_xml(id) || !self.can_insert(*parent_id, id) {
                    return;
                }
                self.document_mutator.adopt_into_document_of(*parent_id, id);
                self.document_mutator.with_mutator_of(*parent_id, |mutr| {
                    mutr.append_children_parsing(*parent_id, &[id]);
                });
                Some(id)
            }
            NodeOrText::AppendText(text) => {
                self.document_mutator.with_mutator_of(*parent_id, |mutr| {
                    let extended = mutr
                        .last_child_id(*parent_id)
                        .is_some_and(|id| mutr.append_text_to_node_parsing(id, &text).is_ok());
                    if extended {
                        return None;
                    }
                    let id = mutr.create_text_node(&text);
                    mutr.append_children_parsing(*parent_id, &[id]);
                    Some(id)
                })
            }
        };
        if let Some(id) = inserted {
            // https://html.spec.whatwg.org/multipage/parsing.html#creating-and-inserting-nodes
            self.document_mutator.on_node_inserted(id);
            self.document_mutator.on_child_added(id);
        }
    }

    // https://github.com/servo/html5ever/blob/main/rcdom/lib.rs#L338
    fn append_before_sibling(&self, sibling_id: &Self::Handle, new_node: NodeOrText<Self::Handle>) {
        // https://html.spec.whatwg.org/multipage/semantics.html#the-style-element — the `_parsing` mutations defer `<style>` recording to `pop`, so streaming text chunks do not reparse partial CSS.
        let inserted = match new_node {
            NodeOrText::AppendNode(id) => {
                let parent = self.document_mutator.with_document_of(*sibling_id, |doc| {
                    doc.get_node(*sibling_id).and_then(|node| node.parent)
                });
                if !parent.is_some_and(|parent| self.can_insert(parent, id)) {
                    return;
                }
                self.document_mutator
                    .adopt_into_document_of(*sibling_id, id);
                self.document_mutator.with_mutator_of(*sibling_id, |mutr| {
                    mutr.insert_nodes_before_parsing(*sibling_id, &[id]);
                });
                Some(id)
            }
            NodeOrText::AppendText(text) => {
                self.document_mutator.with_mutator_of(*sibling_id, |mutr| {
                    let extended = mutr
                        .previous_sibling_id(*sibling_id)
                        .is_some_and(|id| mutr.append_text_to_node_parsing(id, &text).is_ok());
                    if extended {
                        return None;
                    }
                    let id = mutr.create_text_node(&text);
                    mutr.insert_nodes_before_parsing(*sibling_id, &[id]);
                    Some(id)
                })
            }
        };
        if let Some(id) = inserted {
            // https://html.spec.whatwg.org/multipage/parsing.html#creating-and-inserting-nodes
            self.document_mutator.on_node_inserted(id);
            self.document_mutator.on_child_added(id);
        }
    }

    fn append_based_on_parent_node(
        &self,
        element: &Self::Handle,
        prev_element: &Self::Handle,
        child: NodeOrText<Self::Handle>,
    ) {
        if self.document_mutator.with_document_of(*element, |doc| {
            doc.get_node(*element)
                .is_some_and(|node| node.parent.is_some())
        }) {
            self.append_before_sibling(element, child);
        } else {
            self.append(prev_element, child);
        }
    }

    fn append_doctype_to_document(
        &self,
        name: StrTendril,
        public_id: StrTendril,
        system_id: StrTendril,
    ) {
        // https://html.spec.whatwg.org/multipage/parsing.html#the-initial-insertion-mode
        // https://dom.spec.whatwg.org/#concept-node-ensure-pre-insert-validity
        if self.document_has_doctype() {
            debug_assert!(false, "second doctype ignored");
            return;
        }
        let doctype = self.document_mutator.with_mutator(|mutr| {
            let document = mutr.doc.root_node().id;
            let doctype = mutr.create_doctype_node(&name, &public_id, &system_id);
            mutr.append_children(document, &[doctype]);
            doctype
        });
        self.document_mutator.on_child_added(doctype);
    }

    // https://html.spec.whatwg.org/multipage/semantics.html#the-style-element — "Update a style block" when the `<style>` element is popped off the stack of open elements (also at EOF, when html5ever drains that stack).
    fn pop(&self, elem: &Self::Handle) {
        if self.is_xml {
            self.open_xml_elements.update(|open| open.saturating_sub(1));
        }
        let (is_style, is_option) = self.document_mutator.with_document_of(*elem, |doc| {
            doc.get_node(*elem)
                .filter(|node| node.flags.is_in_document())
                .and_then(|node| node.data.downcast_element())
                .map_or((false, false), |element| {
                    (
                        element.name.local == local_name!("style"),
                        element.name.ns == ns!(html) && element.name.local == local_name!("option"),
                    )
                })
        });
        if is_style {
            self.document_mutator
                .with_mutator_of(*elem, |mutr| mutr.record_style_node(*elem));
        }
        if is_option {
            self.document_mutator.on_option_parsed(*elem);
        }
    }

    // https://html.spec.whatwg.org/multipage/form-elements.html#the-option-element — html5ever reports an `</option>` end tag here instead of through `pop`.
    fn maybe_clone_an_option_into_selectedcontent(&self, option: &Self::Handle) {
        self.document_mutator.on_option_parsed(*option);
    }

    fn get_template_contents(&self, target: &Self::Handle) -> Self::Handle {
        self.document_mutator
            .with_mutator_of(*target, |mutr| mutr.template_contents(*target))
    }

    // https://dom.spec.whatwg.org/#document-allow-declarative-shadow-roots
    fn allow_declarative_shadow_roots(&self, intended_parent: &Self::Handle) -> bool {
        self.document_mutator
            .with_document_of(*intended_parent, |doc| doc.allow_declarative_shadow_roots())
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#parsing-main-inhead — a "template" start tag with a shadowrootmode.
    fn attach_declarative_shadow(
        &self,
        host: &Self::Handle,
        template: &Self::Handle,
        attrs: &[html5ever::Attribute],
    ) -> bool {
        let value = |name: &str| {
            attrs
                .iter()
                .find(|attr| attr.name.local.as_str() == name)
                .map(|attr| &*attr.value)
        };
        let custom_element_registry = if value("shadowrootcustomelementregistry").is_some() {
            CustomElementRegistry::KeptNull
        } else {
            self.document_mutator.with_document_of(*host, |doc| {
                // https://html.spec.whatwg.org/multipage/scripting.html#template-contents — the contents belong to an inert document, whose registry is null.
                if doc.is_in_template_contents(*host) {
                    CustomElementRegistry::Null
                } else {
                    doc.custom_element_registry()
                }
            })
        };
        let init = ShadowRootInit {
            closed: value("shadowrootmode").is_some_and(|mode| mode.eq_ignore_ascii_case("closed")),
            delegates_focus: value("shadowrootdelegatesfocus").is_some(),
            serializable: value("shadowrootserializable").is_some(),
            clonable: value("shadowrootclonable").is_some(),
            manual_slot_assignment: value("shadowrootslotassignment")
                .is_some_and(|mode| mode.eq_ignore_ascii_case("manual")),
            declarative: true,
            user_agent: false,
            custom_element_registry,
        };
        self.document_mutator
            .adopt_into_document_of(*host, *template);
        self.document_mutator.with_mutator_of(*host, |mutr| {
            mutr.attach_declarative_shadow_root(*host, *template, init)
        })
    }

    fn same_node(&self, x: &Self::Handle, y: &Self::Handle) -> bool {
        x == y
    }

    fn set_quirks_mode(&self, mode: QuirksMode) {
        self.quirks_mode.set(mode);
        // https://html.spec.whatwg.org/multipage/parsing.html#the-initial-insertion-mode
        self.document_mutator
            .with_mutator(|mutr| mutr.doc.set_quirks_mode(style_quirks(mode)));
    }

    fn add_attrs_if_missing(&self, target: &Self::Handle, attrs: Vec<html5ever::Attribute>) {
        let attrs = attrs.into_iter().map(html5ever_to_dom_attr).collect();
        self.document_mutator
            .with_mutator_of(*target, |mutr| mutr.add_attrs_if_missing(*target, attrs));
        // https://html.spec.whatwg.org/multipage/parsing.html#creating-and-inserting-nodes — an implicitly created `<html>`/`<body>` gains its attributes after insertion.
        self.document_mutator.on_node_inserted(*target);
    }

    fn remove_from_parent(&self, target: &Self::Handle) {
        self.document_mutator.on_child_removing(*target);
        self.document_mutator
            .with_mutator_of(*target, |mutr| mutr.remove_node(*target));
    }

    fn reparent_children(&self, old_parent_id: &Self::Handle, new_parent_id: &Self::Handle) {
        let (children, same_document) =
            self.document_mutator
                .with_document_of(*old_parent_id, |doc| {
                    let children: Vec<NodeId> = doc
                        .get_node(*old_parent_id)
                        .map_or_default(|node| node.children_iter(doc.tree()).collect());
                    (children, doc.get_node(*new_parent_id).is_some())
                });
        // https://dom.spec.whatwg.org/#concept-node-insert
        if !same_document {
            for child in children {
                self.document_mutator
                    .adopt_into_document_of(*new_parent_id, child);
                self.append(new_parent_id, NodeOrText::AppendNode(child));
            }
            return;
        }
        self.document_mutator
            .with_mutator_of(*old_parent_id, |mutr| {
                mutr.reparent_children(*old_parent_id, *new_parent_id);
            });
        self.document_mutator
            .on_children_moved(*old_parent_id, *new_parent_id, &children);
    }
}

impl<H: DocMutator> XmlTreeSink for DocumentHtmlParser<H> {
    fn create_cdata_section(&self, contents: StrTendril) -> Self::Handle {
        self.document_mutator
            .with_mutator(|mutr| mutr.create_cdata_section_node(&contents))
    }
}
