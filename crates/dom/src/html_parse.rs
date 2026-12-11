use std::cell::{Cell, Ref, RefCell};
use std::rc::Rc;

use blitz_dom::DocumentMutator;
use blitz_dom::NodeId;
use blitz_html::{DocMutator, DocumentHtmlParser};
use html5ever::buffer_queue::BufferQueue;
use html5ever::tendril::StrTendril;
use html5ever::tokenizer::{Tokenizer, TokenizerOpts};
use html5ever::tree_builder::{QuirksMode, TreeBuilder, TreeBuilderOpts};
use html5ever::{ParseOpts, QualName};
use markup5ever::TokenizerResult;

use crate::documents::DocumentStore;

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
}

impl DocumentHandle {
    pub fn new(store: Rc<RefCell<DocumentStore>>, id: u32) -> Self {
        Self {
            store,
            id,
            elem_name: RefCell::new(None),
            inserted: Rc::new(RefCell::new(Vec::new())),
            document_element: Rc::new(Cell::new(false)),
            current_line: Cell::new(1),
        }
    }
}

impl DocMutator for DocumentHandle {
    fn with_mutator<R>(&self, f: impl FnOnce(&mut DocumentMutator<'_>) -> R) -> R {
        let mut store = self.store.borrow_mut();
        let parsed = store
            .get_mut(self.id)
            .expect("streaming parser outlived its document");
        let mut mutator = parsed.document.base.mutate();
        f(&mut mutator)
    }

    fn with_elem_name(&self, id: NodeId) -> Ref<'_, QualName> {
        let name = self
            .with_mutator(|mutator| mutator.element_name(id).cloned())
            .expect("TreeSink::elem_name called on a node which is not an element!");
        *self.elem_name.borrow_mut() = Some(name);
        Ref::map(self.elem_name.borrow(), |name| {
            name.as_ref().expect("TreeSink::elem_name staged its name")
        })
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#creating-and-inserting-nodes
    fn on_node_inserted(&self, node: NodeId) {
        self.inserted.borrow_mut().push(node);
        let (document_element, script) = self.with_mutator(|mutator| {
            let Some(data) = mutator.doc.get_node(node) else {
                return (false, false);
            };
            let Some(element) = data.data.downcast_element() else {
                return (false, false);
            };
            let name = element.name.local.as_str();
            (
                name.eq_ignore_ascii_case("html")
                    && data.parent == Some(mutator.doc.root_node().id),
                name.eq_ignore_ascii_case("script"),
            )
        });
        if document_element {
            self.document_element.set(true);
        }
        if !script {
            return;
        }
        // https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream
        let line = u32::try_from(self.current_line.get()).unwrap_or(u32::MAX);
        let mut store = self.store.borrow_mut();
        let parsed = store
            .get_mut(self.id)
            .expect("streaming parser outlived its document");
        parsed.script_lines.insert(node, line);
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
    // https://html.spec.whatwg.org/multipage/parsing.html#the-end
    network_closed: bool,
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-write-steps
    script_bytes: Cell<usize>,
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#script-created-parser — only a script-created parser is closed by `document.close()`, and a network stream cannot feed it.
    script_created: bool,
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
            tokenizer: blitz_html::streaming_tokenizer(handle, opts),
            inserted,
            document_element,
            network_input: BufferQueue::default(),
            script_input: BufferQueue::default(),
            network_closed: false,
            script_bytes: Cell::new(0),
            script_created,
        }
    }

    #[must_use]
    pub fn is_script_created(&self) -> bool {
        self.script_created
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream
    pub fn push_network(&self, text: &str) {
        self.network_input.push_back(StrTendril::from(text));
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-write-steps
    pub fn push_script(&self, text: &str) -> bool {
        let pending = self.script_bytes.get().saturating_add(text.len());
        if pending > MAX_PENDING_SCRIPT_BYTES {
            return false;
        }
        self.script_bytes.set(pending);
        self.script_input.push_back(StrTendril::from(text));
        true
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-write-steps — only the written text runs; the network queue is what lies past the insertion point.
    pub fn feed_script(&self) -> ParseChunk {
        self.feed_queue(&self.script_input)
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream
    pub fn feed_network(&self) -> ParseChunk {
        self.feed_queue(&self.network_input)
    }

    fn feed_queue(&self, queue: &BufferQueue) -> ParseChunk {
        loop {
            if queue.is_empty() {
                if self.script_input.is_empty() {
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
        !self.script_input.is_empty()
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

    // https://html.spec.whatwg.org/multipage/parsing.html#parsing-main-afterbody — `eof` reaches the tree builder exactly once.
    pub fn finish(&self) {
        self.tokenizer.end();
    }
}
