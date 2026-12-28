use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::{Deref, DerefMut};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::dom_string::DomString;
use crate::parsed::Parsed;
use crate::web_dom::range::RangeTable;
use crate::web_dom::tree::NodeId;
use crate::{DocMut, DocRef, NodeData, NodeStore};

static NEXT_JOURNAL_POSITION: AtomicU64 = AtomicU64::new(0);

pub struct WebDocument {
    pub base: crate::BaseDocument,
    pub side: SideTables,
    // https://html.spec.whatwg.org/multipage/document-sequences.html#concept-document-bc
    without_browsing_context: bool,
    // https://html.spec.whatwg.org/multipage/form-elements.html#queue-an-update-of-a-select's-descendant-selectedcontent-elements
    selectedcontent_queued: Rc<Cell<bool>>,
    // https://dom.spec.whatwg.org/#signal-slot-list
    pub(crate) slots_signaled: Rc<Cell<bool>>,
    // https://dom.spec.whatwg.org/#live-range
    pub ranges: Rc<RefCell<RangeTable>>,
}

#[derive(Clone, Copy)]
pub struct WebDocRef<'a> {
    pub nodes: &'a NodeStore,
    pub doc: &'a WebDocument,
}

pub struct WebDocMut<'a> {
    pub nodes: &'a mut NodeStore,
    pub doc: &'a mut WebDocument,
}

#[derive(Clone, Copy)]
pub struct ParsedRef<'a> {
    pub nodes: &'a NodeStore,
    pub parsed: &'a Parsed,
}

pub struct ParsedMut<'a> {
    pub nodes: &'a mut NodeStore,
    pub parsed: &'a mut Parsed,
}

impl Deref for WebDocRef<'_> {
    type Target = WebDocument;

    #[inline]
    fn deref(&self) -> &WebDocument {
        self.doc
    }
}

impl Deref for WebDocMut<'_> {
    type Target = WebDocument;

    #[inline]
    fn deref(&self) -> &WebDocument {
        self.doc
    }
}

impl DerefMut for WebDocMut<'_> {
    #[inline]
    fn deref_mut(&mut self) -> &mut WebDocument {
        self.doc
    }
}

impl<'a> WebDocRef<'a> {
    #[inline]
    #[must_use]
    pub fn base(self) -> DocRef<'a> {
        DocRef::new(self.nodes, &self.doc.base)
    }
}

impl WebDocMut<'_> {
    #[inline]
    #[must_use]
    pub fn as_ref(&self) -> WebDocRef<'_> {
        WebDocRef {
            nodes: self.nodes,
            doc: self.doc,
        }
    }

    #[inline]
    pub fn reborrow(&mut self) -> WebDocMut<'_> {
        WebDocMut {
            nodes: self.nodes,
            doc: self.doc,
        }
    }

    #[inline]
    #[must_use]
    pub fn base(&self) -> DocRef<'_> {
        DocRef::new(self.nodes, &self.doc.base)
    }

    #[inline]
    pub fn base_mut(&mut self) -> DocMut<'_> {
        DocMut::new(self.nodes, &mut self.doc.base)
    }

    #[inline]
    pub fn mutate(&mut self) -> crate::DocumentMutator<'_> {
        crate::DocumentMutator::new(self.base_mut())
    }

    #[inline]
    #[must_use]
    pub fn is_fragment(&self, id: NodeId) -> bool {
        self.as_ref().is_fragment(id)
    }

    #[inline]
    #[must_use]
    pub fn character_data(&self, id: NodeId) -> DomString {
        self.as_ref().character_data(id)
    }

    #[inline]
    #[must_use]
    pub fn descendant_dom_text(&self, id: NodeId) -> DomString {
        self.as_ref().descendant_dom_text(id)
    }
}

impl Deref for ParsedRef<'_> {
    type Target = Parsed;

    #[inline]
    fn deref(&self) -> &Parsed {
        self.parsed
    }
}

impl Deref for ParsedMut<'_> {
    type Target = Parsed;

    #[inline]
    fn deref(&self) -> &Parsed {
        self.parsed
    }
}

impl DerefMut for ParsedMut<'_> {
    #[inline]
    fn deref_mut(&mut self) -> &mut Parsed {
        self.parsed
    }
}

impl<'a> ParsedRef<'a> {
    #[inline]
    #[must_use]
    pub fn base(self) -> DocRef<'a> {
        DocRef::new(self.nodes, &self.parsed.document.base)
    }

    #[inline]
    #[must_use]
    pub fn doc(self) -> WebDocRef<'a> {
        WebDocRef {
            nodes: self.nodes,
            doc: &self.parsed.document,
        }
    }
}

impl ParsedMut<'_> {
    #[inline]
    #[must_use]
    pub fn as_ref(&self) -> ParsedRef<'_> {
        ParsedRef {
            nodes: self.nodes,
            parsed: self.parsed,
        }
    }

    #[inline]
    pub fn reborrow(&mut self) -> ParsedMut<'_> {
        ParsedMut {
            nodes: self.nodes,
            parsed: self.parsed,
        }
    }

    #[inline]
    #[must_use]
    pub fn base(&self) -> DocRef<'_> {
        DocRef::new(self.nodes, &self.parsed.document.base)
    }

    #[inline]
    pub fn base_mut(&mut self) -> DocMut<'_> {
        DocMut::new(self.nodes, &mut self.parsed.document.base)
    }

    #[inline]
    pub fn mutate(&mut self) -> crate::DocumentMutator<'_> {
        crate::DocumentMutator::new(self.base_mut())
    }

    #[inline]
    #[must_use]
    pub fn doc(&self) -> WebDocRef<'_> {
        WebDocRef {
            nodes: self.nodes,
            doc: &self.parsed.document,
        }
    }

    #[inline]
    pub fn doc_mut(&mut self) -> WebDocMut<'_> {
        WebDocMut {
            nodes: self.nodes,
            doc: &mut self.parsed.document,
        }
    }
}

#[derive(Default)]
pub struct SideTables {
    pub journal: Vec<(u64, JournalEntry)>,
    pub(crate) recording: bool,
    // https://dom.spec.whatwg.org/#dom-xpathresult-invaliditeratorstate
    pub mutation_generation: u64,
    // https://dom.spec.whatwg.org/#concept-tree
    pub tree_generation: u64,
    pub added_roots: Vec<NodeId>,
    pub removed_roots: Vec<NodeId>,
    // https://html.spec.whatwg.org/multipage/images.html#update-the-image-data
    pub tracked_images: HashSet<NodeId>,
    pub tree_roots_initialized: bool,
    // https://html.spec.whatwg.org/multipage/scripting.html#already-started
    pub(crate) started_scripts: HashSet<NodeId>,
    // https://html.spec.whatwg.org/multipage/form-elements.html#selectedness-setting-algorithm
    pub(crate) settled_selects: HashMap<NodeId, Selectedness>,
    // https://html.spec.whatwg.org/multipage/form-elements.html#pending-selectedcontent-update
    pending_selectedcontent: Vec<NodeId>,
    // https://html.spec.whatwg.org/multipage/scripting.html#template-contents
    pub(crate) template_owners: HashMap<NodeId, NodeId>,
    // https://w3c.github.io/aria/#enumerated-attribute-values-html
    pub(crate) enumerated_nulls: HashSet<(NodeId, String)>,
    // https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#reflecting-content-attributes-in-idl-attributes:element
    element_references: HashMap<ReferenceKey, ElementReference>,
    // https://html.spec.whatwg.org/multipage/scripting.html#template-contents
    template_host: Option<NodeId>,
    // https://html.spec.whatwg.org/multipage/interaction.html#activation
    key_press: Option<NodeId>,
    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#textFieldSelection
    pub(crate) text_selections: HashMap<NodeId, TextSelection>,
    // https://w3c.github.io/selection-api/#selection-interface
    selection: Option<DocumentSelection>,
    // https://w3c.github.io/selection-api/#dfn-has-scheduled-selectionchange-event
    scheduled_selectionchange: HashSet<NodeId>,
    selectionchange_targets: Vec<NodeId>,
    // https://dom.spec.whatwg.org/#shadow-tree-slots
    pub(crate) slots: crate::web_dom::slots::SlotTable,
    // https://w3c.github.io/pointerevents/#dfn-active-pointer
    pub pointers: HashMap<i32, ActivePointer>,
}

impl SideTables {
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps — the removed nodes keep their own state, because scripts can still hold them.
    pub(crate) fn reopen(&mut self) {
        let previous = std::mem::take(self);
        *self = Self {
            journal: previous.journal,
            recording: previous.recording,
            mutation_generation: previous.mutation_generation.wrapping_add(1),
            tree_generation: previous.tree_generation.wrapping_add(1),
            started_scripts: previous.started_scripts,
            settled_selects: previous.settled_selects,
            template_owners: previous.template_owners,
            template_host: previous.template_host,
            enumerated_nulls: previous.enumerated_nulls,
            element_references: previous.element_references,
            text_selections: previous.text_selections,
            slots: previous.slots,
            ..Self::default()
        };
    }
}

// https://w3c.github.io/pointerevents/#dfn-pending-pointer-capture-target-override
#[derive(Clone, Copy, Debug)]
pub struct ActivePointer {
    pub buttons_down: bool,
    pub pending_capture: Option<NodeId>,
}

// https://html.spec.whatwg.org/multipage/form-elements.html#selectedness-setting-algorithm
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selectedness {
    NoneSelected,
    SomeSelected,
}

// https://w3c.github.io/selection-api/#dfn-directionless
// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#selection-direction
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SelectionDirection {
    #[default]
    Directionless,
    Forward,
    Backward,
}

impl SelectionDirection {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Directionless => "none",
            Self::Forward => "forward",
            Self::Backward => "backward",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Self {
        match value {
            "forward" => Self::Forward,
            "backward" => Self::Backward,
            _ => Self::Directionless,
        }
    }
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#textFieldSelection
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TextSelection {
    pub start: u32,
    pub end: u32,
    pub direction: SelectionDirection,
}

// https://w3c.github.io/selection-api/#selection-interface
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DocumentSelection {
    pub range_slot: usize,
    pub direction: SelectionDirection,
    pub caret: Option<crate::web_dom::caret::CaretMemory>,
}

// https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#reflecting-content-attributes-in-idl-attributes:element
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReferenceSource {
    Element,
    Internals,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ReferenceKey {
    pub element: NodeId,
    pub source: ReferenceSource,
    pub attribute: String,
}

pub enum ElementReference {
    Element(NodeId),
    Elements(Vec<NodeId>),
}

impl WebDocument {
    #[must_use]
    pub fn new_in(nodes: &mut NodeStore, doc_id: u32, config: crate::DocumentConfig) -> Self {
        Self::from_base(crate::BaseDocument::new_in(nodes, doc_id, config))
    }

    pub fn from_base(base: crate::BaseDocument) -> Self {
        Self {
            base,
            side: SideTables::default(),
            without_browsing_context: false,
            selectedcontent_queued: Rc::default(),
            slots_signaled: Rc::default(),
            ranges: Rc::default(),
        }
    }

    #[must_use]
    pub fn settled_selectedness(&self, select: NodeId) -> Option<Selectedness> {
        self.side.settled_selects.get(&select).copied()
    }

    pub fn settle_selectedness(&mut self, select: NodeId, selectedness: Selectedness) {
        self.side.settled_selects.insert(select, selectedness);
    }

    pub fn invalidate_selectedness(&mut self, select: NodeId) {
        self.side.settled_selects.remove(&select);
    }

    // https://html.spec.whatwg.org/multipage/form-elements.html#pending-selectedcontent-update
    #[must_use]
    pub fn selectedcontent_update_pending(&self, select: NodeId) -> bool {
        self.side.pending_selectedcontent.contains(&select)
    }

    // https://html.spec.whatwg.org/multipage/form-elements.html#pending-selectedcontent-update
    pub fn set_selectedcontent_update_pending(&mut self, select: NodeId, pending: bool) {
        self.side
            .pending_selectedcontent
            .retain(|other| *other != select);
        if pending {
            self.side.pending_selectedcontent.push(select);
            self.selectedcontent_queued.set(true);
        }
    }

    #[must_use]
    pub fn pending_selectedcontent_updates(&self) -> Vec<NodeId> {
        self.side.pending_selectedcontent.clone()
    }

    fn journal(&mut self, entry: JournalEntry) {
        if self.side.recording {
            // https://dom.spec.whatwg.org/#concept-node-adopt — an adoption changes two documents, so their journals share one order.
            let position = NEXT_JOURNAL_POSITION.fetch_add(1, Ordering::Relaxed);
            self.side.journal.push((position, entry));
        }
    }

    // https://dom.spec.whatwg.org/#concept-node-adopt
    pub(crate) fn journal_adoption(&mut self, node: NodeId, old_document: NodeId) {
        self.journal(JournalEntry::Adopted {
            node,
            old_document,
            new_document: self.base.root_node_id(),
        });
    }

    pub fn set_recording(&mut self, recording: bool) {
        self.side.recording = recording;
    }

    // https://dom.spec.whatwg.org/#concept-tree
    pub fn take_tree_changes(&mut self) -> (Vec<NodeId>, Vec<NodeId>) {
        let mut added = std::mem::take(&mut self.side.added_roots);
        let removed = std::mem::take(&mut self.side.removed_roots);
        if !self.side.tree_roots_initialized {
            self.side.tree_roots_initialized = true;
            added.push(self.base.root_node_id());
        }
        (added, removed)
    }
}

impl WebDocRef<'_> {
    fn recorded_position(self, node: NodeId) -> Option<(NodeId, Option<NodeId>, Option<NodeId>)> {
        if !self.doc.side.recording {
            return None;
        }
        let tree = self.base().get_node(node)?;
        let parent = tree.parent?;
        Some((parent, tree.prev_sibling, tree.next_sibling))
    }

    // https://dom.spec.whatwg.org/#interface-documentfragment
    // https://dom.spec.whatwg.org/#interface-shadowroot
    #[must_use]
    pub fn is_fragment(self, id: NodeId) -> bool {
        self.base().get_node(id).is_some_and(|node| {
            matches!(
                node.data,
                NodeData::Fragment { .. } | NodeData::ShadowRoot { .. }
            )
        })
    }

    // https://dom.spec.whatwg.org/#characterdata
    #[must_use]
    pub fn character_data(self, id: NodeId) -> DomString {
        match self.base().get_node(id).map(|node| &node.data) {
            Some(NodeData::Text(text)) => text.content.clone(),
            Some(
                NodeData::Comment { contents }
                | NodeData::ProcessingInstruction { contents, .. }
                | NodeData::CDataSection { contents },
            ) => contents.clone(),
            _ => DomString::default(),
        }
    }

    // https://dom.spec.whatwg.org/#concept-descendant-text-content
    #[must_use]
    pub fn descendant_dom_text(self, id: NodeId) -> DomString {
        let mut text = DomString::default();
        let mut stack = self
            .base()
            .get_node(id)
            .map_or_default(|node| node.children_iter(self.nodes).rev().collect::<Vec<_>>());
        while let Some(current) = stack.pop() {
            let Some(node) = self.base().get_node(current) else {
                continue;
            };
            match &node.data {
                NodeData::Text(_) | NodeData::CDataSection { .. } => {
                    text.push_dom(&self.character_data(current));
                }
                NodeData::Element(_) => {
                    stack.extend(node.children_iter(self.nodes).rev());
                }
                _ => {}
            }
        }
        text
    }
}

impl WebDocMut<'_> {
    pub fn record(&mut self, entry: JournalEntry) {
        // https://dom.spec.whatwg.org/#dom-xpathresult-invaliditeratorstate
        self.doc.side.mutation_generation = self.doc.side.mutation_generation.wrapping_add(1);
        if let JournalEntry::ChildList { added, removed, .. } = &entry {
            self.doc.side.tree_generation = self.doc.side.tree_generation.wrapping_add(1);
            if self.doc.side.tree_roots_initialized {
                self.doc.side.added_roots.extend(added.iter());
                self.doc.side.removed_roots.extend(removed.iter());
            }
        }
        self.run_slot_steps(&entry);
        self.doc.journal(entry);
    }

    // https://dom.spec.whatwg.org/#concept-node-insert
    pub fn journal_parser_insertion(&mut self, node: NodeId) {
        self.slot_insertion_steps(node);
        if let Some((target, previous, next)) = self.as_ref().recorded_position(node) {
            self.doc.journal(JournalEntry::ChildList {
                target,
                added: vec![node],
                removed: Vec::new(),
                previous,
                next,
            });
        }
    }

    // https://dom.spec.whatwg.org/#concept-node-remove
    pub fn journal_parser_removal(&mut self, node: NodeId) {
        if let Some((target, previous, next)) = self.as_ref().recorded_position(node) {
            self.doc.journal(JournalEntry::ChildList {
                target,
                added: Vec::new(),
                removed: vec![node],
                previous,
                next,
            });
        }
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#adoption-agency-algorithm
    pub fn journal_parser_move(
        &mut self,
        old_parent: NodeId,
        new_parent: NodeId,
        children: &[NodeId],
    ) {
        for &child in children {
            self.slot_insertion_steps(child);
        }
        let Some(&first) = children.first() else {
            return;
        };
        let Some((_, mut last, _)) = self.as_ref().recorded_position(first) else {
            return;
        };
        for (index, &child) in children.iter().enumerate() {
            self.doc.journal(JournalEntry::ChildList {
                target: old_parent,
                added: Vec::new(),
                removed: vec![child],
                previous: None,
                next: children.get(index + 1).copied(),
            });
            self.doc.journal(JournalEntry::ChildList {
                target: new_parent,
                added: vec![child],
                removed: Vec::new(),
                previous: last,
                next: None,
            });
            last = Some(child);
        }
    }

    // https://dom.spec.whatwg.org/#dom-document-createdocumentfragment
    pub fn create_fragment(&mut self) -> NodeId {
        self.base_mut().mutate().create_fragment_node()
    }

    // https://dom.spec.whatwg.org/#dom-domimplementation-createdocumenttype
    pub fn create_doctype(&mut self, name: &str, public_id: &str, system_id: &str) -> NodeId {
        self.base_mut()
            .mutate()
            .create_doctype_node(name, public_id, system_id)
    }

    // https://dom.spec.whatwg.org/#create-a-processing-instruction-node
    pub fn create_processing_instruction(&mut self, target: &str, data: &str) -> NodeId {
        self.base_mut()
            .mutate()
            .create_processing_instruction_node(target, data)
    }

    // https://dom.spec.whatwg.org/#update-data-from-attributes
    pub fn create_processing_instruction_with_attributes(
        &mut self,
        target: &str,
        data: &str,
        attributes: Vec<(String, String)>,
    ) -> NodeId {
        self.base_mut()
            .mutate()
            .create_processing_instruction_node_with_attributes(target, data, attributes)
    }

    // https://dom.spec.whatwg.org/#dom-document-createcdatasection
    pub fn create_cdata_section(&mut self, data: &str) -> NodeId {
        self.base_mut().mutate().create_cdata_section_node(data)
    }

    // https://dom.spec.whatwg.org/#create-a-text-node
    pub fn create_text(&mut self, data: &DomString) -> NodeId {
        self.base_mut().mutate().create_text_node_dom(data.clone())
    }

    // https://dom.spec.whatwg.org/#create-a-comment-node
    pub fn create_comment(&mut self, data: &DomString) -> NodeId {
        self.base_mut()
            .mutate()
            .create_comment_node_dom(data.clone())
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#concept-document-bc
    pub fn drop_rendering_state(&mut self) {
        self.base_mut().drop_rendering_state();
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub(crate) fn prune_dead_nodes(&mut self) {
        let base = DocRef::new(self.nodes, &self.doc.base);
        self.doc
            .side
            .tracked_images
            .retain(|id| base.get_node(*id).is_some());
        self.doc
            .side
            .started_scripts
            .retain(|id| base.get_node(*id).is_some());
        self.doc
            .side
            .settled_selects
            .retain(|id, _| base.get_node(*id).is_some());
        self.doc
            .side
            .enumerated_nulls
            .retain(|(id, _)| base.get_node(*id).is_some());
        self.doc
            .side
            .text_selections
            .retain(|id, _| base.get_node(*id).is_some());
        self.doc
            .side
            .scheduled_selectionchange
            .retain(|id| base.get_node(*id).is_some());
        self.doc
            .side
            .element_references
            .retain(|key, _| base.get_node(key.element).is_some());
        self.doc
            .side
            .template_owners
            .retain(|template, _| base.get_node(*template).is_some());
        self.doc.side.slots.prune(|id| base.get_node(id).is_some());
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#focused-area-of-the-document
    // https://drafts.csswg.org/selectors-4/#the-focus-pseudo
    pub fn set_active_element(&mut self, node: Option<NodeId>) {
        if self.doc.side.key_press.is_some() && self.doc.side.key_press != node {
            self.doc.side.key_press = None;
            self.base_mut().unactive_node();
        }
        match node {
            Some(focused) => {
                self.base_mut().set_focus_to(focused);
            }
            None => self.base_mut().clear_focus(),
        }
        self.update_relevance_to_user_actions();
    }

    // https://w3c.github.io/selection-api/#selection-interface
    pub fn set_document_selection_slot(
        &mut self,
        range_slot: usize,
        direction: SelectionDirection,
    ) -> bool {
        if let Some(current) = self.side.selection
            && current.range_slot == range_slot
        {
            self.side.selection = Some(DocumentSelection {
                range_slot,
                direction,
                caret: None,
            });
            self.update_relevance_to_user_actions();
            return true;
        }
        if !self.ranges.borrow_mut().retain(range_slot) {
            return false;
        }
        self.replace_selection(Some(DocumentSelection {
            range_slot,
            direction,
            caret: None,
        }));
        self.update_relevance_to_user_actions();
        true
    }

    // https://w3c.github.io/selection-api/#selection-interface
    pub fn set_document_selection_range(
        &mut self,
        state: crate::web_dom::range::RangeState,
        direction: SelectionDirection,
    ) -> usize {
        let range_slot = self.ranges.borrow_mut().alloc(state);
        self.replace_selection(Some(DocumentSelection {
            range_slot,
            direction,
            caret: None,
        }));
        self.update_relevance_to_user_actions();
        range_slot
    }

    // https://w3c.github.io/selection-api/#selection-interface
    pub fn clear_document_selection(&mut self) {
        self.replace_selection(None);
        self.update_relevance_to_user_actions();
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-document-parsehtmlunsafe
    pub fn mark_all_scripts_started(&mut self) {
        let mut stack = vec![self.doc.base.root_node_id()];
        let mut scripts = Vec::new();
        while let Some(id) = stack.pop() {
            let Some(node) = self.base().get_node(id) else {
                continue;
            };
            if node
                .element_data()
                .is_some_and(|el| el.name.local == markup5ever::local_name!("script"))
            {
                scripts.push(id);
            }
            stack.extend(node.children_iter(self.nodes));
        }
        self.doc.side.started_scripts.extend(scripts);
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#script-processing-model:cloning-steps
    pub fn copy_script_started(&mut self, from: NodeId, to: NodeId) {
        if self.doc.side.started_scripts.is_empty() {
            return;
        }
        let mut stack = vec![(from, to)];
        while let Some((from, to)) = stack.pop() {
            if self.doc.side.started_scripts.contains(&from) {
                self.doc.side.started_scripts.insert(to);
            }
            let base = DocRef::new(self.nodes, &self.doc.base);
            stack.extend(crate::web_dom::adoption::lockstep_children(
                base, from, base, to,
            ));
        }
    }
}

impl WebDocument {
    pub fn tree_generation(&self) -> u64 {
        self.side.tree_generation
    }

    // https://dom.spec.whatwg.org/#concept-node-adopt
    pub(crate) fn move_queued_node_work(&mut self, target: &mut Self, adopted: &HashSet<NodeId>) {
        target.side.enumerated_nulls.extend(
            self.side
                .enumerated_nulls
                .extract_if(|(id, _)| adopted.contains(id)),
        );
        target.side.element_references.extend(
            self.side
                .element_references
                .extract_if(|key, _| adopted.contains(&key.element)),
        );
        for select in self
            .side
            .pending_selectedcontent
            .extract_if(.., |id| adopted.contains(id))
        {
            target.set_selectedcontent_update_pending(select, true);
        }
        self.side
            .selectionchange_targets
            .retain(|id| !adopted.contains(id));
        for id in self
            .side
            .scheduled_selectionchange
            .extract_if(|id| adopted.contains(id))
        {
            target.schedule_selectionchange(id);
        }
        if self.side.key_press.is_some_and(|id| adopted.contains(&id)) {
            self.side.key_press = None;
        }
        // https://w3c.github.io/pointerevents/#implicit-release-of-pointer-capture
        for pointer in self.side.pointers.values_mut() {
            if pointer
                .pending_capture
                .is_some_and(|id| adopted.contains(&id))
            {
                pointer.pending_capture = None;
            }
        }
    }

    pub fn invalidate_tree_tracking(&mut self) {
        self.side.tree_roots_initialized = false;
        self.side.added_roots.clear();
        self.side.removed_roots.clear();
        self.side.tracked_images.clear();
    }

    pub fn mark_enumerated_null(&mut self, id: NodeId, name: &str) {
        self.side.enumerated_nulls.insert((id, name.to_owned()));
    }

    pub fn clear_enumerated_null(&mut self, id: NodeId, name: &str) {
        self.side.enumerated_nulls.remove(&(id, name.to_owned()));
    }

    pub fn is_enumerated_null(&self, id: NodeId, name: &str) -> bool {
        self.side.enumerated_nulls.contains(&(id, name.to_owned()))
    }

    pub fn set_element_reference(&mut self, key: ReferenceKey, reference: ElementReference) {
        self.side.element_references.insert(key, reference);
    }

    pub fn element_reference(&self, key: &ReferenceKey) -> Option<&ElementReference> {
        self.side.element_references.get(key)
    }

    // https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#reflecting-content-attributes-in-idl-attributes:element
    pub fn clear_element_reference(&mut self, key: &ReferenceKey) {
        self.side.element_references.remove(key);
    }

    pub fn take_element_references(&mut self) -> Vec<(ReferenceKey, ElementReference)> {
        std::mem::take(&mut self.side.element_references)
            .into_iter()
            .collect()
    }

    pub fn set_template_owner(&mut self, template: NodeId, fragment: NodeId) {
        self.side.template_owners.insert(template, fragment);
    }

    pub fn template_owner(&self, template: NodeId) -> Option<NodeId> {
        self.side.template_owners.get(&template).copied()
    }

    pub fn set_template_host(&mut self, template: NodeId) {
        self.side.template_host = Some(template);
    }

    pub fn template_host(&self) -> Option<NodeId> {
        self.side.template_host
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#concept-document-bc
    pub fn mark_without_browsing_context(&mut self) {
        self.without_browsing_context = true;
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#concept-document-bc
    #[must_use]
    pub fn is_without_browsing_context(&self) -> bool {
        self.without_browsing_context
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub(crate) fn collect_internal_roots(&self, out: &mut Vec<NodeId>) {
        if !self.without_browsing_context {
            out.push(self.base.root_node_id());
        }
        for (_, entry) in &self.side.journal {
            match entry {
                JournalEntry::ChildList {
                    target,
                    added,
                    removed,
                    previous,
                    next,
                } => {
                    out.push(*target);
                    out.extend(added.iter().copied());
                    out.extend(removed.iter().copied());
                    if let Some(previous) = previous {
                        out.push(*previous);
                    }
                    if let Some(next) = next {
                        out.push(*next);
                    }
                }
                JournalEntry::Attributes { target, .. }
                | JournalEntry::CharacterData { target, .. } => out.push(*target),
                JournalEntry::Adopted {
                    node,
                    old_document,
                    new_document,
                } => out.extend([*node, *old_document, *new_document]),
            }
        }
        out.extend(self.side.added_roots.iter().copied());
        out.extend(self.side.removed_roots.iter().copied());
        out.extend(self.side.pending_selectedcontent.iter().copied());
        if let Some(key_press) = self.side.key_press {
            out.push(key_press);
        }
        for pointer in self.side.pointers.values() {
            if let Some(capture) = pointer.pending_capture {
                out.push(capture);
            }
        }
        out.extend(self.side.selectionchange_targets.iter().copied());
        out.extend(self.side.slots.signal_nodes().iter().copied());
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#focused-area-of-the-document
    #[must_use]
    pub fn active_element(&self) -> Option<NodeId> {
        self.base.get_focussed_node_id()
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#activation
    pub fn arm_key_press(&mut self, node: NodeId) {
        self.side.key_press = Some(node);
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#activation
    pub fn take_key_press(&mut self) -> Option<NodeId> {
        self.side.key_press.take()
    }

    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#textFieldSelection
    #[must_use]
    pub fn text_selection(&self, id: NodeId) -> TextSelection {
        self.side
            .text_selections
            .get(&id)
            .copied()
            .unwrap_or_default()
    }

    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#textFieldSelection
    #[must_use]
    pub fn recorded_text_selection(&self, id: NodeId) -> Option<TextSelection> {
        self.side.text_selections.get(&id).copied()
    }

    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#textFieldSelection
    pub fn set_text_selection(&mut self, id: NodeId, selection: TextSelection) {
        let previous = self.side.text_selections.insert(id, selection);
        if previous.unwrap_or_default() != selection {
            self.schedule_selectionchange(id);
        }
    }

    // https://w3c.github.io/selection-api/#dfn-schedule-a-selectionchange-event
    fn schedule_selectionchange(&mut self, target: NodeId) {
        if self.side.scheduled_selectionchange.insert(target) {
            self.side.selectionchange_targets.push(target);
        }
    }

    // https://w3c.github.io/selection-api/#selectionchange-event
    fn replace_selection(&mut self, selection: Option<DocumentSelection>) {
        let mut ranges = self.ranges.borrow_mut();
        let previous = std::mem::replace(&mut self.side.selection, selection);
        let before = previous.and_then(|previous| ranges.get(previous.range_slot));
        let after = selection.and_then(|selection| ranges.get(selection.range_slot));
        let moved = previous.is_some_and(|previous| ranges.take_watched_move(previous.range_slot));
        if let Some(previous) = previous {
            ranges.unwatch(previous.range_slot);
            ranges.free(previous.range_slot);
        }
        if let Some(selection) = selection {
            ranges.watch(selection.range_slot);
        }
        drop(ranges);
        let unchanged = match (before, after) {
            (Some(before), Some(after)) => before.same_boundaries(&after),
            (before, after) => before.is_none() && after.is_none(),
        };
        if moved || !unchanged {
            self.schedule_selectionchange(self.base.root_node_id());
        }
    }

    // https://w3c.github.io/selection-api/#dfn-schedule-a-selectionchange-event
    #[must_use]
    pub fn take_selectionchange_targets(&mut self) -> Vec<NodeId> {
        let moved = self.side.selection.is_some_and(|selection| {
            self.ranges
                .borrow_mut()
                .take_watched_move(selection.range_slot)
        });
        if moved {
            self.schedule_selectionchange(self.base.root_node_id());
        }
        std::mem::take(&mut self.side.selectionchange_targets)
    }

    // https://w3c.github.io/selection-api/#dfn-fire-a-selectionchange-event
    pub fn unschedule_selectionchange(&mut self, target: NodeId) {
        self.side.scheduled_selectionchange.remove(&target);
    }

    // https://w3c.github.io/selection-api/#selection-interface
    #[must_use]
    pub fn document_selection(&self) -> Option<DocumentSelection> {
        self.side.selection
    }

    // https://w3c.github.io/selection-api/#dom-selection-modify
    pub const fn remember_caret(&mut self, caret: crate::web_dom::caret::CaretMemory) {
        if let Some(selection) = &mut self.side.selection {
            selection.caret = Some(caret);
        }
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#already-started
    pub fn script_already_started(&self, id: NodeId) -> bool {
        self.side.started_scripts.contains(&id)
    }

    pub fn mark_script_started(&mut self, id: NodeId) -> bool {
        self.side.started_scripts.insert(id)
    }
}

#[derive(Default)]
pub struct DocumentTable {
    slots: Vec<Option<Box<Parsed>>>,
}

impl DocumentTable {
    fn index(id: u32) -> Option<usize> {
        usize::try_from(id).ok().filter(|index| *index != 0)
    }

    #[must_use]
    pub fn get(&self, id: u32) -> Option<&Parsed> {
        self.slots.get(Self::index(id)?)?.as_deref()
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut Parsed> {
        self.slots.get_mut(Self::index(id)?)?.as_deref_mut()
    }

    fn get_two_mut(&mut self, first: u32, second: u32) -> Option<(&mut Parsed, &mut Parsed)> {
        let [first, second] = self
            .slots
            .get_disjoint_mut([Self::index(first)?, Self::index(second)?])
            .ok()?;
        Some((first.as_mut()?, second.as_mut()?))
    }

    fn iter(&self) -> impl Iterator<Item = &Parsed> {
        self.slots.iter().flatten().map(Box::as_ref)
    }

    fn iter_mut(&mut self) -> impl Iterator<Item = &mut Parsed> {
        self.slots.iter_mut().flatten().map(Box::as_mut)
    }

    fn insert(&mut self, id: u32, parsed: Parsed) {
        let Some(index) = Self::index(id) else {
            return;
        };
        if self.slots.len() <= index {
            self.slots.resize_with(index + 1, || None);
        }
        self.slots[index] = Some(Box::new(parsed));
    }

    fn remove(&mut self, id: u32) -> Option<Parsed> {
        let removed = self.slots.get_mut(Self::index(id)?)?.take();
        while self.slots.last().is_some_and(Option::is_none) {
            self.slots.pop();
        }
        removed.map(|parsed| *parsed)
    }
}

#[derive(Default)]
pub struct DocumentStore {
    pub(crate) nodes: NodeStore,
    documents: DocumentTable,
    next_id: u32,
    // https://html.spec.whatwg.org/multipage/form-elements.html#queue-an-update-of-a-select's-descendant-selectedcontent-elements
    selectedcontent_queued: Rc<Cell<bool>>,
    selectedcontent_microtask: bool,
    // https://html.spec.whatwg.org/multipage/custom-elements.html#custom-element-reactions — the mutations of every document can queue a reaction once an element is defined.
    recording_all: bool,
    // https://dom.spec.whatwg.org/#signal-slot-list
    pub(crate) slots_signaled: Rc<Cell<bool>>,
    // https://dom.spec.whatwg.org/#live-range
    ranges: Rc<RefCell<RangeTable>>,
    // https://html.spec.whatwg.org/multipage/scripting.html#manually-assigned-nodes
    pub(crate) manual_slots: crate::web_dom::slots::ManualSlots,
}

impl DocumentStore {
    #[inline]
    #[must_use]
    pub fn nodes(&self) -> &NodeStore {
        &self.nodes
    }

    #[inline]
    pub fn nodes_mut(&mut self) -> &mut NodeStore {
        &mut self.nodes
    }

    #[inline]
    pub fn view_mut<'a>(&'a mut self, parsed: &'a mut Parsed) -> ParsedMut<'a> {
        ParsedMut {
            nodes: &mut self.nodes,
            parsed,
        }
    }

    // https://dom.spec.whatwg.org/#live-range
    #[must_use]
    pub fn ranges(&self) -> &Rc<RefCell<RangeTable>> {
        &self.ranges
    }

    #[inline]
    #[must_use]
    pub fn split(&self) -> (&NodeStore, &DocumentTable) {
        (&self.nodes, &self.documents)
    }

    #[inline]
    pub fn split_mut(&mut self) -> (&mut NodeStore, &mut DocumentTable) {
        (&mut self.nodes, &mut self.documents)
    }

    fn alloc_id(&mut self) -> u32 {
        loop {
            self.next_id = self.next_id.wrapping_add(1);
            if self.next_id != 0 {
                return self.next_id;
            }
        }
    }

    pub fn create_script(
        &mut self,
        content_type: &'static str,
        font_ctx: parley::FontContext,
    ) -> Parsed {
        let id = self.alloc_id();
        Parsed::script_in(&mut self.nodes, id, content_type, font_ctx)
    }

    pub fn create_empty_html(&mut self, config: crate::DocumentConfig) -> Parsed {
        let id = self.alloc_id();
        Parsed::empty_html_in(&mut self.nodes, id, config)
    }

    pub fn parse_html(&mut self, input: &str, config: crate::DocumentConfig) -> Parsed {
        let id = self.alloc_id();
        crate::parsed::parse_html_in(&mut self.nodes, id, input, config)
    }

    pub fn parse_xml_document(
        &mut self,
        input: &str,
        content_type: &'static str,
        base_url: String,
        font_ctx: parley::FontContext,
    ) -> Parsed {
        let id = self.alloc_id();
        crate::xml::parse_document_in(&mut self.nodes, id, input, content_type, base_url, font_ctx)
    }

    pub fn parse_xml_navigated(
        &mut self,
        input: &str,
        content_type: &'static str,
        config: crate::DocumentConfig,
    ) -> Parsed {
        let id = self.alloc_id();
        crate::xml::parse_navigated_in(&mut self.nodes, id, input, content_type, config)
    }

    #[must_use]
    pub fn parsed_ref(&self, id: u32) -> Option<ParsedRef<'_>> {
        let parsed = self.get(id)?;
        Some(ParsedRef {
            nodes: &self.nodes,
            parsed,
        })
    }

    pub fn parsed_mut(&mut self, id: u32) -> Option<ParsedMut<'_>> {
        let parsed = self.documents.get_mut(id)?;
        Some(ParsedMut {
            nodes: &mut self.nodes,
            parsed,
        })
    }

    #[must_use]
    pub fn doc_ref(&self, id: u32) -> Option<DocRef<'_>> {
        let parsed = self.get(id)?;
        Some(DocRef::new(&self.nodes, &parsed.document.base))
    }

    pub fn doc_mut(&mut self, id: u32) -> Option<DocMut<'_>> {
        let parsed = self.documents.get_mut(id)?;
        Some(DocMut::new(&mut self.nodes, &mut parsed.document.base))
    }

    #[must_use]
    pub fn web_doc_ref(&self, id: u32) -> Option<WebDocRef<'_>> {
        let parsed = self.get(id)?;
        Some(WebDocRef {
            nodes: &self.nodes,
            doc: &parsed.document,
        })
    }

    pub fn web_doc_mut(&mut self, id: u32) -> Option<WebDocMut<'_>> {
        let parsed = self.documents.get_mut(id)?;
        Some(WebDocMut {
            nodes: &mut self.nodes,
            doc: &mut parsed.document,
        })
    }

    pub(crate) fn split_two_mut(
        &mut self,
        first: u32,
        second: u32,
    ) -> Option<(&mut NodeStore, &mut Parsed, &mut Parsed)> {
        let (a, b) = self.documents.get_two_mut(first, second)?;
        Some((&mut self.nodes, a, b))
    }

    // https://w3c.github.io/pointerevents/#dfn-active-pointer
    #[must_use]
    pub fn has_active_pointer(&self, pointer_id: i32) -> bool {
        self.documents
            .iter()
            .any(|parsed| parsed.document.side.pointers.contains_key(&pointer_id))
    }

    // https://html.spec.whatwg.org/multipage/form-elements.html#queue-an-update-of-a-select's-descendant-selectedcontent-elements
    pub fn claim_selectedcontent_microtask(&mut self) -> bool {
        let needed = !self.selectedcontent_microtask && self.selectedcontent_queued.get();
        self.selectedcontent_microtask |= needed;
        needed
    }

    // https://html.spec.whatwg.org/multipage/form-elements.html#perform-a-select's-pending-selectedcontent-update
    pub fn finish_selectedcontent_microtask(&mut self) {
        self.selectedcontent_microtask = false;
        self.selectedcontent_queued.set(false);
        let ids: Vec<u32> = self.documents.iter().map(|parsed| parsed.id).collect();
        for id in ids {
            let pending = self
                .get(id)
                .map_or_default(|parsed| parsed.document.pending_selectedcontent_updates());
            if let Some(mut parsed) = self.parsed_mut(id) {
                for select in pending {
                    crate::web_dom::forms::perform_selectedcontent_update(&mut parsed, select);
                }
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/custom-elements.html#custom-element-reactions
    pub fn set_recording_all(&mut self, recording: bool) {
        self.recording_all = recording;
    }

    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut Parsed> {
        self.documents.iter_mut()
    }

    #[must_use]
    pub fn mutation_epoch(&self) -> u64 {
        self.documents
            .iter()
            .map(|parsed| parsed.document.side.mutation_generation)
            .fold(0, u64::wrapping_add)
    }

    pub fn insert(&mut self, mut parsed: Parsed) -> u32 {
        let id = parsed.id;
        if !parsed.document.side.pending_selectedcontent.is_empty() {
            self.selectedcontent_queued.set(true);
        }
        parsed.document.selectedcontent_queued = Rc::clone(&self.selectedcontent_queued);
        if parsed.document.side.slots.has_signals() {
            self.slots_signaled.set(true);
        }
        parsed.document.slots_signaled = Rc::clone(&self.slots_signaled);
        parsed.document.ranges = Rc::clone(&self.ranges);
        parsed.document.side.recording |= self.recording_all;
        self.documents.insert(id, parsed);
        id
    }

    #[must_use]
    pub fn get(&self, id: u32) -> Option<&Parsed> {
        self.documents.get(id)
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut Parsed> {
        self.documents.get_mut(id)
    }

    pub fn remove(&mut self, id: u32) -> Option<Parsed> {
        let mut removed = self.documents.remove(id)?;
        removed.document.replace_selection(None);
        self.nodes.remove_document_nodes(id);
        Some(removed)
    }

    // https://dom.spec.whatwg.org/#concept-node-document
    #[must_use]
    pub fn owner_document(&self, id: NodeId) -> Option<u32> {
        self.nodes.owner_document(id)
    }

    // https://dom.spec.whatwg.org/#concept-node-document
    #[must_use]
    pub fn parsed_of(&self, id: NodeId) -> Option<ParsedRef<'_>> {
        self.parsed_ref(self.owner_document(id)?)
    }

    // https://dom.spec.whatwg.org/#concept-node-document
    pub fn parsed_of_mut(&mut self, id: NodeId) -> Option<ParsedMut<'_>> {
        self.parsed_mut(self.owner_document(id)?)
    }

    // https://dom.spec.whatwg.org/#concept-node-document
    pub(crate) fn web_doc_of_mut(&mut self, id: NodeId) -> Option<WebDocMut<'_>> {
        self.web_doc_mut(self.owner_document(id)?)
    }

    #[must_use]
    pub fn contains_node(&self, id: NodeId) -> bool {
        self.nodes.get(id).is_some()
    }

    #[must_use]
    pub fn document_nodes(&self, id: u32) -> Vec<NodeId> {
        self.nodes.document_nodes(id).to_vec()
    }

    #[must_use]
    pub fn total_nodes(&self) -> usize {
        self.nodes.len()
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub fn sweep_unreachable(
        &mut self,
        external_roots: &[NodeId],
        directed_edges: &[(NodeId, NodeId)],
    ) -> usize {
        let mut pending = external_roots.to_vec();
        self.ranges.borrow().live_nodes(&mut pending);
        for parsed in self.documents.iter() {
            parsed.document.collect_internal_roots(&mut pending);
        }
        let live = self.propagate_live_nodes(pending, directed_edges);
        let mut swept = 0usize;
        let nodes = &mut self.nodes;
        for parsed in self.documents.iter_mut() {
            let removed = DocMut::new(nodes, &mut parsed.document.base).sweep_unreachable(&live);
            if removed > 0 {
                WebDocMut {
                    nodes,
                    doc: &mut parsed.document,
                }
                .prune_dead_nodes();
                swept += removed;
            }
        }
        if swept > 0 {
            self.manual_slots.prune(|id| live.contains(&id));
        }
        swept
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    fn propagate_live_nodes(
        &self,
        mut pending: Vec<NodeId>,
        directed_edges: &[(NodeId, NodeId)],
    ) -> HashSet<NodeId> {
        let mut live = HashSet::new();
        let mut live_documents = HashSet::new();
        let mut by_document: HashMap<u32, Vec<NodeId>> = HashMap::new();
        while !pending.is_empty() {
            by_document.clear();
            for id in pending.drain(..) {
                if let Some(document) = self.owner_document(id) {
                    by_document.entry(document).or_default().push(id);
                }
            }
            for (&document, roots) in &by_document {
                if let Some(base) = self.doc_ref(document) {
                    base.mark_live_nodes(roots, &mut live);
                    live_documents.insert(document);
                }
            }
            self.enqueue_cross_document_edges(&live, &live_documents, &mut pending, directed_edges);
        }
        live
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    // https://dom.spec.whatwg.org/#concept-node-document
    fn enqueue_cross_document_edges(
        &self,
        live: &HashSet<NodeId>,
        live_documents: &HashSet<u32>,
        pending: &mut Vec<NodeId>,
        directed_edges: &[(NodeId, NodeId)],
    ) {
        let is_live = |id: NodeId| live.contains(&id);
        let mut mark = |id: NodeId| {
            if self.contains_node(id) && !is_live(id) {
                pending.push(id);
            }
        };
        for &(src, dst) in directed_edges {
            if is_live(src) {
                mark(dst);
            }
        }
        for (slot, nodes) in self.manual_slots.entries() {
            if is_live(slot) {
                for &node in nodes {
                    mark(node);
                }
            }
        }
        for parsed in self.documents.iter() {
            if live_documents.contains(&parsed.id) {
                mark(parsed.document.base.root_node_id());
                if let Some(host) = parsed.document.side.template_host {
                    mark(host);
                }
            }
            for (&template, &fragment) in &parsed.document.side.template_owners {
                if is_live(template) {
                    mark(fragment);
                }
                if is_live(fragment) {
                    mark(template);
                }
            }
            for (key, reference) in &parsed.document.side.element_references {
                if !is_live(key.element) {
                    continue;
                }
                match reference {
                    ElementReference::Element(target) => mark(*target),
                    ElementReference::Elements(targets) => {
                        for &target in targets {
                            mark(target);
                        }
                    }
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
pub enum JournalEntry {
    ChildList {
        target: NodeId,
        added: Vec<NodeId>,
        removed: Vec<NodeId>,
        previous: Option<NodeId>,
        next: Option<NodeId>,
    },
    Attributes {
        target: NodeId,
        name: String,
        namespace: String,
        old_value: Option<String>,
    },
    CharacterData {
        target: NodeId,
        old_value: DomString,
    },
    // https://dom.spec.whatwg.org/#concept-node-adopt
    Adopted {
        node: NodeId,
        old_document: NodeId,
        new_document: NodeId,
    },
}
