use std::cell::{Cell, Ref, RefCell};
use std::rc::Rc;

use crate::html::{DocMutator, DocumentHtmlParser};
use crate::node::Attribute;
use crate::{CustomElementRegistry, DocumentMutator, NodeId};
use html5ever::buffer_queue::BufferQueue;
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::states::RawKind;
use html5ever::tokenizer::{TagKind, Token, TokenSink, TokenSinkResult, Tokenizer, TokenizerOpts};
use html5ever::tree_builder::{QuirksMode, TreeBuilder, TreeBuilderOpts};
use html5ever::{ParseOpts, QualName};
use markup5ever::TokenizerResult;
use markup5ever::interface::Tracer;

use crate::documents::DocumentStore;

pub trait ParserClient {
    // https://html.spec.whatwg.org/multipage/parsing.html#create-an-element-for-the-token
    fn construct_custom_element(
        &self,
        document: NodeId,
        name: &QualName,
        attributes: &[Attribute],
        registry: CustomElementRegistry,
    ) -> Option<NodeId>;

    // https://dom.spec.whatwg.org/#concept-node-adopt
    fn finish_adoption(&self, old_document: u32, adopted: &[NodeId]);
}

#[derive(Clone)]
pub struct DocumentHandle {
    store: Rc<RefCell<DocumentStore>>,
    id: u32,
    // https://github.com/servo/html5ever/blob/main/markup5ever/interface/tree_builder.rs — `TreeSink::elem_name` returns a borrow tied to `&self`; the name lives in the store, so stage it here for the length of that borrow.
    elem_name: RefCell<Option<QualName>>,
    // https://html.spec.whatwg.org/multipage/parsing.html#creating-and-inserting-nodes
    inserted: Rc<RefCell<Vec<NodeId>>>,
    // https://html.spec.whatwg.org/multipage/parsing.html#the-initial-insertion-mode
    document_element: Rc<Cell<bool>>,
    // https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream
    current_line: Cell<u64>,
    client: Rc<dyn ParserClient>,
}

impl DocumentHandle {
    pub fn new(store: Rc<RefCell<DocumentStore>>, id: u32, client: Rc<dyn ParserClient>) -> Self {
        Self {
            store,
            id,
            elem_name: RefCell::new(None),
            inserted: Rc::new(RefCell::new(Vec::new())),
            document_element: Rc::new(Cell::new(false)),
            current_line: Cell::new(1),
            client,
        }
    }

    // https://dom.spec.whatwg.org/#concept-node-document
    fn owner_of(&self, node: NodeId) -> u32 {
        self.store.borrow().owner_document(node).unwrap_or(self.id)
    }

    fn with_parsed<R>(
        &self,
        document: u32,
        f: impl FnOnce(&mut crate::documents::ParsedMut<'_>) -> R,
    ) -> R {
        let mut store = self.store.borrow_mut();
        let mut parsed = store
            .parsed_mut(document)
            .expect("streaming parser outlived its document");
        f(&mut parsed)
    }

    fn with_parsed_of(&self, node: NodeId, f: impl FnOnce(&mut crate::documents::ParsedMut<'_>)) {
        self.with_parsed(self.owner_of(node), f);
    }

    fn mutate_document<R>(
        &self,
        document: u32,
        f: impl FnOnce(&mut DocumentMutator<'_>) -> R,
    ) -> R {
        self.with_parsed(document, |parsed| {
            let mut base = parsed.base_mut();
            let mut mutator = base.mutate();
            f(&mut mutator)
        })
    }

    fn read_document<R>(&self, document: u32, f: impl FnOnce(crate::DocRef<'_>) -> R) -> R {
        let store = self.store.borrow();
        let parsed = store
            .parsed_ref(document)
            .expect("streaming parser outlived its document");
        f(parsed.base())
    }
}

impl DocMutator for DocumentHandle {
    fn with_mutator<R>(&self, f: impl FnOnce(&mut DocumentMutator<'_>) -> R) -> R {
        self.mutate_document(self.id, f)
    }

    fn with_document<R>(&self, f: impl FnOnce(crate::DocRef<'_>) -> R) -> R {
        self.read_document(self.id, f)
    }

    fn with_mutator_of<R>(&self, node: NodeId, f: impl FnOnce(&mut DocumentMutator<'_>) -> R) -> R {
        self.mutate_document(self.owner_of(node), f)
    }

    fn with_document_of<R>(&self, node: NodeId, f: impl FnOnce(crate::DocRef<'_>) -> R) -> R {
        self.read_document(self.owner_of(node), f)
    }

    // https://dom.spec.whatwg.org/#concept-node-adopt
    fn adopt_into_document_of(&self, parent: NodeId, node: NodeId) {
        let old_document = self.owner_of(node);
        if old_document == self.owner_of(parent) {
            return;
        }
        let adopted = crate::web_dom::adoption::adopt_across_store(
            &mut self.store.borrow_mut(),
            parent,
            node,
        )
        .expect("the parser only inserts elements, comments and processing instructions");
        self.client.finish_adoption(old_document, &adopted);
    }

    fn with_elem_name(&self, id: NodeId) -> Ref<'_, QualName> {
        let name = self
            .with_document_of(id, |doc| {
                doc.get_node(id)
                    .and_then(|node| node.element_data())
                    .map(|element| element.name.clone())
            })
            .expect("TreeSink::elem_name called on a node which is not an element!");
        *self.elem_name.borrow_mut() = Some(name);
        Ref::map(self.elem_name.borrow(), |name| {
            name.as_ref().expect("TreeSink::elem_name staged its name")
        })
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#creating-and-inserting-nodes
    fn on_node_inserted(&self, node: NodeId) {
        self.inserted.borrow_mut().push(node);
        let (document_element, script) = self.with_document_of(node, |doc| {
            let Some(data) = doc.get_node(node) else {
                return (false, false);
            };
            let Some(element) = data.data.downcast_element() else {
                return (false, false);
            };
            let name = element.name.local.as_str();
            (
                name.eq_ignore_ascii_case("html")
                    && doc.doc_id() == self.id
                    && data.parent == Some(doc.root_node().id),
                name.eq_ignore_ascii_case("script"),
            )
        });
        if document_element {
            self.document_element.set(true);
        }
        if script {
            // https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream
            let line = u32::try_from(self.current_line.get()).unwrap_or(u32::MAX);
            self.with_parsed_of(node, |parsed| {
                parsed.script_lines.insert(node, line);
            });
        }
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#create-an-element-for-the-token
    fn construct_custom_element(
        &self,
        document: NodeId,
        name: &QualName,
        attrs: &[Attribute],
        registry: CustomElementRegistry,
    ) -> Option<NodeId> {
        self.client
            .construct_custom_element(document, name, attrs, registry)
    }

    // https://dom.spec.whatwg.org/#queue-a-tree-mutation-record
    fn on_child_added(&self, node: NodeId) {
        self.with_parsed_of(node, |parsed| {
            parsed.doc_mut().journal_parser_insertion(node);
            // https://dom.spec.whatwg.org/#concept-node-insert
            crate::web_dom::forms::select_descendants_inserted(parsed, &[node]);
            crate::web_dom::forms::select_descendant_connected(parsed, node);
        });
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#stack-of-open-elements
    fn on_option_parsed(&self, option: NodeId) {
        self.with_parsed_of(option, |parsed| {
            crate::web_dom::forms::option_children_parsed(parsed, option);
        });
    }

    // https://dom.spec.whatwg.org/#queue-a-tree-mutation-record
    fn on_child_removing(&self, node: NodeId) {
        self.with_parsed_of(node, |parsed| parsed.doc_mut().journal_parser_removal(node));
    }

    // https://dom.spec.whatwg.org/#queue-a-tree-mutation-record
    fn on_children_moved(&self, old_parent: NodeId, new_parent: NodeId, children: &[NodeId]) {
        self.with_parsed_of(old_parent, |parsed| {
            parsed
                .doc_mut()
                .journal_parser_move(old_parent, new_parent, children);
        });
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream
    fn set_current_line(&self, line_number: u64) {
        self.current_line.set(line_number);
    }
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-document-write — bound the text a blocked parser can accumulate.
const MAX_PENDING_SCRIPT_BYTES: usize = 8 * 1024 * 1024;

pub enum ParseChunk {
    Script(NodeId),
    // https://html.spec.whatwg.org/multipage/parsing.html#the-initial-insertion-mode — the tree builder inserted the document element; the input stream waits here.
    DocumentElement,
    Idle,
}

struct NodeCollector(RefCell<Vec<NodeId>>);

impl Tracer for NodeCollector {
    type Handle = NodeId;

    fn trace_handle(&self, node: &NodeId) {
        self.0.borrow_mut().push(*node);
    }
}

pub struct HtmlParser {
    tokenizer: Tokenizer<TreeBuilder<NodeId, DocumentHtmlParser<DocumentHandle>>>,
    // https://html.spec.whatwg.org/multipage/parsing.html#creating-and-inserting-nodes
    inserted: Rc<RefCell<Vec<NodeId>>>,
    // https://html.spec.whatwg.org/multipage/parsing.html#the-initial-insertion-mode
    document_element: Rc<Cell<bool>>,
    // https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream
    network_input: BufferQueue,
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-write-steps
    script_input: BufferQueue,
    // https://html.spec.whatwg.org/multipage/parsing.html#insertion-point — one queue for each parser-run script that is running now, innermost last; it holds what that script wrote and the parser has not read.
    nested_script_input: RefCell<Vec<BufferQueue>>,
    // https://html.spec.whatwg.org/multipage/parsing.html#the-end
    network_closed: bool,
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-write-steps
    script_bytes: Cell<usize>,
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#script-created-parser — only a script-created parser is closed by `document.close()`, and a network stream cannot feed it.
    script_created: bool,
    // https://html.spec.whatwg.org/multipage/scripting.html#the-noscript-element
    scripting_enabled: bool,
    // https://html.spec.whatwg.org/multipage/parsing.html#speculative-html-parsing
    preload_scanner: RefCell<Option<PreloadScanner>>,
}

// https://html.spec.whatwg.org/multipage/parsing.html#speculative-html-parsing
#[derive(Clone, Debug)]
pub struct PreloadStylesheet {
    pub href: String,
    pub media: Option<String>,
    pub crossorigin: Option<String>,
    pub referrer_policy: Option<String>,
    pub base_href: Option<String>,
}

struct PreloadSink {
    scripting_enabled: bool,
    template_depth: Cell<usize>,
    foreign_depth: Cell<usize>,
    stopped: Cell<bool>,
    base_href: RefCell<Option<String>>,
    links: RefCell<Vec<PreloadStylesheet>>,
}

impl PreloadSink {
    fn new(scripting_enabled: bool, foreign_depth: usize) -> Self {
        Self {
            scripting_enabled,
            template_depth: Cell::new(0),
            foreign_depth: Cell::new(foreign_depth),
            stopped: Cell::new(false),
            base_href: RefCell::new(None),
            links: RefCell::new(Vec::new()),
        }
    }

    fn attr_value(tag: &html5ever::tokenizer::Tag, name: &str) -> Option<String> {
        tag.attrs
            .iter()
            .find(|attr| str::eq_ignore_ascii_case(&attr.name.local, name))
            .map(|attr| attr.value.to_string())
    }

    fn has_attr(tag: &html5ever::tokenizer::Tag, name: &str) -> bool {
        tag.attrs
            .iter()
            .any(|attr| str::eq_ignore_ascii_case(&attr.name.local, name))
    }

    // https://html.spec.whatwg.org/multipage/links.html#link-type-stylesheet
    fn collect_link(&self, tag: &html5ever::tokenizer::Tag) {
        if Self::has_attr(tag, "disabled") || Self::has_attr(tag, "integrity") {
            return;
        }
        let Some(rel) = Self::attr_value(tag, "rel") else {
            return;
        };
        let mut is_stylesheet = false;
        let mut is_alternate = false;
        for token in rel.split_ascii_whitespace() {
            if token.eq_ignore_ascii_case("stylesheet") {
                is_stylesheet = true;
            } else if token.eq_ignore_ascii_case("alternate") {
                is_alternate = true;
            }
        }
        if !is_stylesheet || is_alternate {
            return;
        }
        let Some(href) = Self::attr_value(tag, "href").filter(|href| !href.is_empty()) else {
            return;
        };
        self.links.borrow_mut().push(PreloadStylesheet {
            href,
            media: Self::attr_value(tag, "media"),
            crossorigin: Self::attr_value(tag, "crossorigin"),
            referrer_policy: Self::attr_value(tag, "referrerpolicy"),
            base_href: self.base_href.borrow().clone(),
        });
    }
}

impl TokenSink for PreloadSink {
    type Handle = ();

    // https://html.spec.whatwg.org/multipage/parsing.html#speculative-html-parsing
    fn process_token(&self, token: Token, _line_number: u64) -> TokenSinkResult<Self::Handle> {
        let Token::TagToken(tag) = token else {
            return TokenSinkResult::Continue;
        };
        let name = tag.name.as_ref();
        match tag.kind {
            TagKind::StartTag => {
                if name == "template" {
                    self.template_depth.set(self.template_depth.get() + 1);
                    return TokenSinkResult::Continue;
                }
                if self.template_depth.get() > 0 {
                    return TokenSinkResult::Continue;
                }
                if matches!(name, "svg" | "math") {
                    if !tag.self_closing {
                        self.foreign_depth.set(self.foreign_depth.get() + 1);
                    }
                    return TokenSinkResult::Continue;
                }
                if self.foreign_depth.get() > 0 {
                    return TokenSinkResult::Continue;
                }
                match name {
                    "script" => return TokenSinkResult::RawData(RawKind::ScriptData),
                    "style" | "xmp" | "iframe" | "noembed" | "noframes" => {
                        return TokenSinkResult::RawData(RawKind::Rawtext);
                    }
                    "noscript" if self.scripting_enabled => {
                        return TokenSinkResult::RawData(RawKind::Rawtext);
                    }
                    "textarea" | "title" => return TokenSinkResult::RawData(RawKind::Rcdata),
                    "plaintext" => return TokenSinkResult::Plaintext,
                    "base" if !self.stopped.get() => {
                        let mut base = self.base_href.borrow_mut();
                        if base.is_none()
                            && let Some(href) = Self::attr_value(&tag, "href")
                        {
                            *base = Some(href);
                        }
                    }
                    "meta" if !self.stopped.get() => {
                        if Self::attr_value(&tag, "http-equiv").is_some_and(|value| {
                            value.trim().eq_ignore_ascii_case("content-security-policy")
                        }) {
                            self.stopped.set(true);
                        }
                    }
                    "link" if !self.stopped.get() => self.collect_link(&tag),
                    _ => {}
                }
            }
            TagKind::EndTag => {
                if name == "template" {
                    self.template_depth
                        .set(self.template_depth.get().saturating_sub(1));
                } else if self.template_depth.get() == 0 && matches!(name, "svg" | "math") {
                    self.foreign_depth
                        .set(self.foreign_depth.get().saturating_sub(1));
                }
            }
        }
        TokenSinkResult::Continue
    }
}

struct PreloadScanner {
    tokenizer: Tokenizer<PreloadSink>,
    input: BufferQueue,
}

impl PreloadScanner {
    fn new(scripting_enabled: bool, foreign_depth: usize) -> Self {
        Self {
            tokenizer: Tokenizer::new(
                PreloadSink::new(scripting_enabled, foreign_depth),
                TokenizerOpts::default(),
            ),
            input: BufferQueue::default(),
        }
    }

    fn push(&self, chunk: StrTendril) {
        self.input.push_back(chunk);
    }

    fn drain(&self) -> Vec<PreloadStylesheet> {
        while !self.input.is_empty() {
            let _ = self.tokenizer.feed(&self.input);
        }
        std::mem::take(&mut self.tokenizer.sink.links.borrow_mut())
    }
}

// https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream
impl HtmlParser {
    #[must_use]
    pub fn new(handle: DocumentHandle, scripting_enabled: bool) -> Self {
        Self::with_kind(handle, false, scripting_enabled)
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#script-created-parser
    #[must_use]
    pub fn script_created(handle: DocumentHandle, scripting_enabled: bool) -> Self {
        Self::with_kind(handle, true, scripting_enabled)
    }

    #[must_use]
    fn with_kind(handle: DocumentHandle, script_created: bool, scripting_enabled: bool) -> Self {
        let document_element = Rc::clone(&handle.document_element);
        let opts = ParseOpts {
            tokenizer: TokenizerOpts::default(),
            tree_builder: TreeBuilderOpts {
                exact_errors: false,
                // https://html.spec.whatwg.org/multipage/scripting.html#the-noscript-element
                scripting_enabled,
                iframe_srcdoc: false,
                drop_doctype: false,
                quirks_mode: QuirksMode::NoQuirks,
            },
        };
        let inserted = Rc::clone(&handle.inserted);
        Self {
            tokenizer: crate::html::streaming_tokenizer(handle, opts),
            inserted,
            document_element,
            network_input: BufferQueue::default(),
            script_input: BufferQueue::default(),
            nested_script_input: RefCell::new(Vec::new()),
            network_closed: false,
            script_bytes: Cell::new(0),
            script_created,
            scripting_enabled,
            preload_scanner: RefCell::new(None),
        }
    }

    #[must_use]
    pub fn is_script_created(&self) -> bool {
        self.script_created
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream
    pub fn push_network(&self, text: &str) {
        let chunk = StrTendril::from(text);
        self.network_input.push_back(chunk.clone());
        if let Some(scanner) = self.preload_scanner.borrow().as_ref() {
            scanner.push(chunk);
        }
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#speculative-html-parsing
    pub fn scan_preloads(&self, foreign_depth: usize) -> Vec<PreloadStylesheet> {
        let mut slot = self.preload_scanner.borrow_mut();
        let scanner = slot.get_or_insert_with(|| {
            let scanner = PreloadScanner::new(self.scripting_enabled, foreign_depth);
            let mut saved = Vec::new();
            while let Some(chunk) = self.network_input.pop_front() {
                scanner.push(chunk.clone());
                saved.push(chunk);
            }
            for chunk in saved.into_iter().rev() {
                self.network_input.push_front(chunk);
            }
            scanner
        });
        scanner.drain()
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-write-steps
    pub fn push_script(&self, text: &str) -> bool {
        let pending = self.script_bytes.get().saturating_add(text.len());
        if pending > MAX_PENDING_SCRIPT_BYTES {
            return false;
        }
        self.script_bytes.set(pending);
        self.with_script_input(|input| input.push_back(StrTendril::from(text)));
        true
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#scriptEndTag — "Let the old insertion point have the same value as the current insertion point."
    pub fn begin_insertion_point(&self) {
        self.nested_script_input
            .borrow_mut()
            .push(BufferQueue::default());
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#scriptEndTag — "Let the insertion point have the value of the old insertion point." What the script wrote stays ahead of it.
    pub fn end_insertion_point(&self) {
        let Some(written) = self.nested_script_input.borrow_mut().pop() else {
            return;
        };
        let mut chunks = Vec::new();
        while let Some(chunk) = written.pop_front() {
            chunks.push(chunk);
        }
        self.with_script_input(|input| {
            for chunk in chunks.into_iter().rev() {
                input.push_front(chunk);
            }
        });
    }

    fn with_script_input<T>(&self, operation: impl FnOnce(&BufferQueue) -> T) -> T {
        let nested = self.nested_script_input.borrow();
        operation(nested.last().unwrap_or(&self.script_input))
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-write-steps — only the written text runs; the network queue is what lies past the insertion point.
    pub fn feed_script(&self) -> ParseChunk {
        self.with_script_input(|input| self.feed_queue(input))
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream
    pub fn feed_network(&self) -> ParseChunk {
        *self.preload_scanner.borrow_mut() = None;
        self.feed_queue(&self.network_input)
    }

    fn feed_queue(&self, queue: &BufferQueue) -> ParseChunk {
        loop {
            if queue.is_empty() {
                if self.script_input.is_empty()
                    && self
                        .nested_script_input
                        .borrow()
                        .iter()
                        .all(BufferQueue::is_empty)
                {
                    self.script_bytes.set(0);
                }
                return ParseChunk::Idle;
            }
            match self.tokenizer.feed(queue) {
                TokenizerResult::Script(node) => return ParseChunk::Script(node),
                TokenizerResult::Done | TokenizerResult::EncodingIndicator(_) => {
                    if self.take_document_element() {
                        return ParseChunk::DocumentElement;
                    }
                }
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-write-steps
    #[must_use]
    pub fn script_pending(&self) -> bool {
        self.with_script_input(|input| !input.is_empty())
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-end
    pub fn close_network(&mut self) {
        self.network_closed = true;
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-initial-insertion-mode
    #[must_use]
    pub fn take_document_element(&self) -> bool {
        self.document_element.replace(false)
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#creating-and-inserting-nodes
    #[must_use]
    pub fn take_inserted_nodes(&self) -> Vec<NodeId> {
        std::mem::take(&mut self.inserted.borrow_mut())
    }

    #[must_use]
    pub fn network_closed(&self) -> bool {
        self.network_closed
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-stack-of-open-elements
    // https://html.spec.whatwg.org/multipage/parsing.html#the-list-of-active-formatting-elements
    pub fn collect_nodes(&self, out: &mut Vec<NodeId>) {
        let nodes = NodeCollector(RefCell::new(std::mem::take(out)));
        self.tokenizer.sink.trace_handles(&nodes);
        *out = nodes.0.into_inner();
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#parsing-main-afterbody — `eof` reaches the tree builder exactly once.
    pub fn finish(&self) {
        self.tokenizer.end();
    }
}
