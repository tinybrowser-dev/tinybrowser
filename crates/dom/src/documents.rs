use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::Parsed;
use crate::dom::tree::NodeId;
use crate::dom_string::DomString;

use blitz_dom::NodeData;

static NEXT_JOURNAL_POSITION: AtomicU64 = AtomicU64::new(0);

pub struct BlitzDocument {
    pub base: blitz_dom::BaseDocument,
    pub side: SideTables,
    // https://html.spec.whatwg.org/multipage/document-sequences.html#concept-document-bc
    without_browsing_context: bool,
    // https://html.spec.whatwg.org/multipage/form-elements.html#queue-an-update-of-a-select's-descendant-selectedcontent-elements
    selectedcontent_queued: Rc<Cell<bool>>,
    // https://dom.spec.whatwg.org/#signal-slot-list
    pub(crate) slots_signaled: Rc<Cell<bool>>,
}

#[derive(Default)]
pub struct SideTables {
    pub journal: Vec<(u64, JournalEntry)>,
    recording: bool,
    // https://dom.spec.whatwg.org/#dom-xpathresult-invaliditeratorstate
    pub mutation_generation: u64,
    // https://dom.spec.whatwg.org/#concept-tree
    pub tree_generation: u64,
    pub added_roots: Vec<blitz_traits::node_id::NodeId>,
    pub removed_roots: Vec<blitz_traits::node_id::NodeId>,
    // https://html.spec.whatwg.org/multipage/images.html#update-the-image-data
    pub tracked_images: HashSet<blitz_traits::node_id::NodeId>,
    pub tree_roots_initialized: bool,
    // https://html.spec.whatwg.org/multipage/scripting.html#already-started
    started_scripts: HashSet<blitz_traits::node_id::NodeId>,
    // https://html.spec.whatwg.org/multipage/form-elements.html#selectedness-setting-algorithm
    settled_selects: HashMap<blitz_traits::node_id::NodeId, Selectedness>,
    // https://html.spec.whatwg.org/multipage/form-elements.html#pending-selectedcontent-update
    pending_selectedcontent: Vec<blitz_traits::node_id::NodeId>,
    pub ranges: crate::dom::range::RangeTable,
    // https://html.spec.whatwg.org/multipage/scripting.html#template-contents
    template_owners: HashMap<blitz_traits::node_id::NodeId, (u32, blitz_traits::node_id::NodeId)>,
    // https://w3c.github.io/aria/#enumerated-attribute-values-html
    enumerated_nulls: HashSet<(blitz_traits::node_id::NodeId, String)>,
    // https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#reflecting-content-attributes-in-idl-attributes:element
    element_references: HashMap<ReferenceKey, ElementReference>,
    // https://html.spec.whatwg.org/multipage/scripting.html#template-contents
    template_host: Option<(u32, blitz_traits::node_id::NodeId)>,
    // https://html.spec.whatwg.org/multipage/interaction.html#activation
    key_press: Option<blitz_traits::node_id::NodeId>,
    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#textFieldSelection
    text_selections: HashMap<blitz_traits::node_id::NodeId, TextSelection>,
    // https://w3c.github.io/selection-api/#selection-interface
    selection: Option<DocumentSelection>,
    // https://w3c.github.io/selection-api/#dfn-has-scheduled-selectionchange-event
    scheduled_selectionchange: HashSet<blitz_traits::node_id::NodeId>,
    selectionchange_targets: Vec<blitz_traits::node_id::NodeId>,
    // https://dom.spec.whatwg.org/#shadow-tree-slots
    pub(crate) slots: crate::dom::slots::SlotTable,
    // https://w3c.github.io/pointerevents/#dfn-active-pointer
    pub pointers: HashMap<i32, ActivePointer>,
}

// https://w3c.github.io/pointerevents/#dfn-pending-pointer-capture-target-override
#[derive(Clone, Copy, Debug)]
pub struct ActivePointer {
    pub buttons_down: bool,
    pub pending_capture: Option<blitz_traits::node_id::NodeId>,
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
    pub caret: Option<crate::dom::caret::CaretMemory>,
}

// https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#reflecting-content-attributes-in-idl-attributes:element
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReferenceSource {
    Element,
    Internals,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ReferenceKey {
    pub element: blitz_traits::node_id::NodeId,
    pub source: ReferenceSource,
    pub attribute: String,
}

pub enum ElementReference {
    Element(NodeId),
    Elements(Vec<NodeId>),
}

impl ElementReference {
    fn retargeted(self, adopted: &[(NodeId, NodeId)]) -> Self {
        match self {
            Self::Element(node) => Self::Element(retarget_node(node, adopted)),
            Self::Elements(nodes) => Self::Elements(
                nodes
                    .into_iter()
                    .map(|node| retarget_node(node, adopted))
                    .collect(),
            ),
        }
    }
}

fn retarget_node(node: NodeId, adopted: &[(NodeId, NodeId)]) -> NodeId {
    adopted
        .iter()
        .find(|(from, _)| *from == node)
        .map_or(node, |(_, to)| *to)
}

impl BlitzDocument {
    #[must_use]
    pub fn new(config: blitz_dom::DocumentConfig) -> Self {
        Self::from_base(blitz_dom::BaseDocument::new(config))
    }

    pub fn from_base(base: blitz_dom::BaseDocument) -> Self {
        Self {
            base,
            side: SideTables::default(),
            without_browsing_context: false,
            selectedcontent_queued: Rc::default(),
            slots_signaled: Rc::default(),
        }
    }

    #[must_use]
    pub fn settled_selectedness(
        &self,
        select: blitz_traits::node_id::NodeId,
    ) -> Option<Selectedness> {
        self.side.settled_selects.get(&select).copied()
    }

    pub fn settle_selectedness(
        &mut self,
        select: blitz_traits::node_id::NodeId,
        selectedness: Selectedness,
    ) {
        self.side.settled_selects.insert(select, selectedness);
    }

    pub fn invalidate_selectedness(&mut self, select: blitz_traits::node_id::NodeId) {
        self.side.settled_selects.remove(&select);
    }

    // https://html.spec.whatwg.org/multipage/form-elements.html#pending-selectedcontent-update
    #[must_use]
    pub fn selectedcontent_update_pending(&self, select: blitz_traits::node_id::NodeId) -> bool {
        self.side.pending_selectedcontent.contains(&select)
    }

    // https://html.spec.whatwg.org/multipage/form-elements.html#pending-selectedcontent-update
    pub fn set_selectedcontent_update_pending(
        &mut self,
        select: blitz_traits::node_id::NodeId,
        pending: bool,
    ) {
        self.side
            .pending_selectedcontent
            .retain(|other| *other != select);
        if pending {
            self.side.pending_selectedcontent.push(select);
            self.selectedcontent_queued.set(true);
        }
    }

    #[must_use]
    pub fn pending_selectedcontent_updates(&self) -> Vec<blitz_traits::node_id::NodeId> {
        self.side.pending_selectedcontent.clone()
    }

    pub fn record(&mut self, entry: JournalEntry) {
        // https://dom.spec.whatwg.org/#dom-xpathresult-invaliditeratorstate
        self.side.mutation_generation = self.side.mutation_generation.wrapping_add(1);
        if let JournalEntry::ChildList { added, removed, .. } = &entry {
            self.side.tree_generation = self.side.tree_generation.wrapping_add(1);
            if self.side.tree_roots_initialized {
                self.side
                    .added_roots
                    .extend(added.iter().map(|node| node.node));
                self.side
                    .removed_roots
                    .extend(removed.iter().map(|node| node.node));
            }
        }
        self.run_slot_steps(&entry);
        self.journal(entry);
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
        self.journal(JournalEntry::Adopted { node, old_document });
    }

    // https://dom.spec.whatwg.org/#concept-node-insert
    pub fn journal_parser_insertion(&mut self, node: NodeId) {
        self.slot_insertion_steps(node.node);
        if let Some((target, previous, next)) = self.recorded_position(node) {
            self.journal(JournalEntry::ChildList {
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
        if let Some((target, previous, next)) = self.recorded_position(node) {
            self.journal(JournalEntry::ChildList {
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
        for child in children {
            self.slot_insertion_steps(child.node);
        }
        let Some(&first) = children.first() else {
            return;
        };
        let Some((_, mut last, _)) = self.recorded_position(first) else {
            return;
        };
        for (index, &child) in children.iter().enumerate() {
            self.journal(JournalEntry::ChildList {
                target: old_parent,
                added: Vec::new(),
                removed: vec![child],
                previous: None,
                next: children.get(index + 1).copied(),
            });
            self.journal(JournalEntry::ChildList {
                target: new_parent,
                added: vec![child],
                removed: Vec::new(),
                previous: last,
                next: None,
            });
            last = Some(child);
        }
    }

    fn recorded_position(&self, node: NodeId) -> Option<(NodeId, Option<NodeId>, Option<NodeId>)> {
        if !self.side.recording {
            return None;
        }
        let tree = self.base.get_node(node.node)?;
        let parent = tree.parent?;
        let id = |id: blitz_traits::node_id::NodeId| NodeId {
            document: node.document,
            node: id,
        };
        Some((
            id(parent),
            tree.prev_sibling.map(id),
            tree.next_sibling.map(id),
        ))
    }

    pub fn set_recording(&mut self, recording: bool) {
        self.side.recording = recording;
    }

    // https://dom.spec.whatwg.org/#concept-tree
    pub fn take_tree_changes(&mut self, document: u32) -> (Vec<NodeId>, Vec<NodeId>) {
        let mut added: Vec<NodeId> = std::mem::take(&mut self.side.added_roots)
            .into_iter()
            .map(|node| NodeId { document, node })
            .collect();
        let removed: Vec<NodeId> = std::mem::take(&mut self.side.removed_roots)
            .into_iter()
            .map(|node| NodeId { document, node })
            .collect();
        if !self.side.tree_roots_initialized {
            self.side.tree_roots_initialized = true;
            added.push(NodeId {
                document,
                node: self.base.root_node().id,
            });
        }
        (added, removed)
    }

    pub fn tree_generation(&self) -> u64 {
        self.side.tree_generation
    }

    pub fn invalidate_tree_tracking(&mut self) {
        self.side.tree_roots_initialized = false;
        self.side.added_roots.clear();
        self.side.removed_roots.clear();
        self.side.tracked_images.clear();
    }

    pub fn mark_enumerated_null(&mut self, id: blitz_traits::node_id::NodeId, name: &str) {
        self.side.enumerated_nulls.insert((id, name.to_owned()));
    }

    pub fn clear_enumerated_null(&mut self, id: blitz_traits::node_id::NodeId, name: &str) {
        self.side.enumerated_nulls.remove(&(id, name.to_owned()));
    }

    pub fn is_enumerated_null(&self, id: blitz_traits::node_id::NodeId, name: &str) -> bool {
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

    // https://dom.spec.whatwg.org/#interface-documentfragment
    // https://dom.spec.whatwg.org/#interface-shadowroot
    pub fn is_fragment(&self, id: blitz_traits::node_id::NodeId) -> bool {
        self.base.get_node(id).is_some_and(|node| {
            matches!(
                node.data,
                NodeData::Fragment { .. } | NodeData::ShadowRoot { .. }
            )
        })
    }

    // https://dom.spec.whatwg.org/#dom-document-createdocumentfragment
    pub fn create_fragment(&mut self) -> blitz_traits::node_id::NodeId {
        self.base.mutate().create_fragment_node()
    }

    // https://dom.spec.whatwg.org/#dom-domimplementation-createdocumenttype
    pub fn create_doctype(
        &mut self,
        name: &str,
        public_id: &str,
        system_id: &str,
    ) -> blitz_traits::node_id::NodeId {
        self.base
            .mutate()
            .create_doctype_node(name, public_id, system_id)
    }

    // https://dom.spec.whatwg.org/#create-a-processing-instruction-node
    pub fn create_processing_instruction(
        &mut self,
        target: &str,
        data: &str,
    ) -> blitz_traits::node_id::NodeId {
        self.base
            .mutate()
            .create_processing_instruction_node(target, data)
    }

    // https://dom.spec.whatwg.org/#update-data-from-attributes
    pub fn create_processing_instruction_with_attributes(
        &mut self,
        target: &str,
        data: &str,
        attributes: Vec<(String, String)>,
    ) -> blitz_traits::node_id::NodeId {
        self.base
            .mutate()
            .create_processing_instruction_node_with_attributes(target, data, attributes)
    }

    // https://dom.spec.whatwg.org/#dom-document-createcdatasection
    pub fn create_cdata_section(&mut self, data: &str) -> blitz_traits::node_id::NodeId {
        self.base.mutate().create_cdata_section_node(data)
    }

    // https://dom.spec.whatwg.org/#create-a-text-node
    pub fn create_text(&mut self, data: &DomString) -> blitz_traits::node_id::NodeId {
        self.base.mutate().create_text_node_dom(data.clone())
    }

    // https://dom.spec.whatwg.org/#create-a-comment-node
    pub fn create_comment(&mut self, data: &DomString) -> blitz_traits::node_id::NodeId {
        self.base.mutate().create_comment_node_dom(data.clone())
    }

    pub fn set_template_owner(
        &mut self,
        template: blitz_traits::node_id::NodeId,
        document: u32,
        fragment: blitz_traits::node_id::NodeId,
    ) {
        self.side
            .template_owners
            .insert(template, (document, fragment));
    }

    pub fn template_owner(
        &self,
        template: blitz_traits::node_id::NodeId,
    ) -> Option<(u32, blitz_traits::node_id::NodeId)> {
        self.side.template_owners.get(&template).copied()
    }

    pub fn set_template_host(&mut self, document: u32, template: blitz_traits::node_id::NodeId) {
        self.side.template_host = Some((document, template));
    }

    pub fn template_host(&self) -> Option<(u32, blitz_traits::node_id::NodeId)> {
        self.side.template_host
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#concept-document-bc
    pub fn mark_without_browsing_context(&mut self) {
        self.without_browsing_context = true;
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#concept-document-bc
    pub fn drop_rendering_state(&mut self) {
        self.base.drop_rendering_state();
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#concept-document-bc
    #[must_use]
    pub fn is_without_browsing_context(&self) -> bool {
        self.without_browsing_context
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub(crate) fn collect_internal_roots(&self, document: u32, out: &mut Vec<NodeId>) {
        let local = |node| NodeId { document, node };
        if !self.without_browsing_context {
            out.push(local(self.base.root_node().id));
        }
        self.side.ranges.live_nodes(out);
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
                JournalEntry::Adopted { node, old_document } => {
                    out.push(*node);
                    out.push(*old_document);
                }
            }
        }
        out.extend(self.side.added_roots.iter().copied().map(local));
        out.extend(self.side.removed_roots.iter().copied().map(local));
        out.extend(self.side.pending_selectedcontent.iter().copied().map(local));
        if let Some(key_press) = self.side.key_press {
            out.push(local(key_press));
        }
        for pointer in self.side.pointers.values() {
            if let Some(capture) = pointer.pending_capture {
                out.push(local(capture));
            }
        }
        out.extend(self.side.selectionchange_targets.iter().copied().map(local));
        out.extend(self.side.slots.signal_nodes().iter().copied().map(local));
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub(crate) fn prune_dead_nodes(&mut self) {
        let base = &self.base;
        self.side
            .tracked_images
            .retain(|id| base.get_node(*id).is_some());
        self.side
            .started_scripts
            .retain(|id| base.get_node(*id).is_some());
        self.side
            .settled_selects
            .retain(|id, _| base.get_node(*id).is_some());
        self.side
            .enumerated_nulls
            .retain(|(id, _)| base.get_node(*id).is_some());
        self.side
            .text_selections
            .retain(|id, _| base.get_node(*id).is_some());
        self.side
            .scheduled_selectionchange
            .retain(|id| base.get_node(*id).is_some());
        self.side
            .element_references
            .retain(|key, _| base.get_node(key.element).is_some());
        self.side
            .template_owners
            .retain(|template, _| base.get_node(*template).is_some());
        self.side.slots.prune(|id| base.get_node(id).is_some());
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#focused-area-of-the-document
    #[must_use]
    pub fn active_element(&self) -> Option<blitz_traits::node_id::NodeId> {
        self.base.get_focussed_node_id()
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#activation
    pub fn arm_key_press(&mut self, node: blitz_traits::node_id::NodeId) {
        self.side.key_press = Some(node);
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#activation
    pub fn take_key_press(&mut self) -> Option<blitz_traits::node_id::NodeId> {
        self.side.key_press.take()
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#focused-area-of-the-document
    // https://drafts.csswg.org/selectors-4/#the-focus-pseudo
    pub fn set_active_element(&mut self, node: Option<blitz_traits::node_id::NodeId>) {
        if self.side.key_press.is_some() && self.side.key_press != node {
            self.side.key_press = None;
            self.base.unactive_node();
        }
        match node {
            Some(focused) => {
                self.base.set_focus_to(focused);
            }
            None => self.base.clear_focus(),
        }
    }

    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#textFieldSelection
    #[must_use]
    pub fn text_selection(&self, id: blitz_traits::node_id::NodeId) -> TextSelection {
        self.side
            .text_selections
            .get(&id)
            .copied()
            .unwrap_or_default()
    }

    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#textFieldSelection
    #[must_use]
    pub fn recorded_text_selection(
        &self,
        id: blitz_traits::node_id::NodeId,
    ) -> Option<TextSelection> {
        self.side.text_selections.get(&id).copied()
    }

    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#textFieldSelection
    pub fn set_text_selection(
        &mut self,
        id: blitz_traits::node_id::NodeId,
        selection: TextSelection,
    ) {
        let previous = self.side.text_selections.insert(id, selection);
        if previous.unwrap_or_default() != selection {
            self.schedule_selectionchange(id);
        }
    }

    // https://w3c.github.io/selection-api/#dfn-schedule-a-selectionchange-event
    fn schedule_selectionchange(&mut self, target: blitz_traits::node_id::NodeId) {
        if self.side.scheduled_selectionchange.insert(target) {
            self.side.selectionchange_targets.push(target);
        }
    }

    // https://w3c.github.io/selection-api/#selectionchange-event
    fn replace_selection(&mut self, selection: Option<DocumentSelection>) {
        let boundaries = |document: &Self| {
            document
                .side
                .selection
                .and_then(|selection| document.side.ranges.get(selection.range_slot))
        };
        let before = boundaries(self);
        let moved = self.side.ranges.take_watched_move();
        let previous = std::mem::replace(&mut self.side.selection, selection);
        let after = boundaries(self);
        self.side
            .ranges
            .watch(selection.map(|selection| selection.range_slot));
        let unchanged = match (before, after) {
            (Some(before), Some(after)) => before.same_boundaries(&after),
            (before, after) => before.is_none() && after.is_none(),
        };
        if moved || !unchanged {
            self.schedule_selectionchange(self.base.root_node().id);
        }
        if let Some(previous) = previous {
            self.side.ranges.free(previous.range_slot);
        }
    }

    // https://w3c.github.io/selection-api/#dfn-schedule-a-selectionchange-event
    #[must_use]
    pub fn take_selectionchange_targets(&mut self) -> Vec<blitz_traits::node_id::NodeId> {
        if self.side.ranges.take_watched_move() {
            self.schedule_selectionchange(self.base.root_node().id);
        }
        std::mem::take(&mut self.side.selectionchange_targets)
    }

    // https://w3c.github.io/selection-api/#dfn-fire-a-selectionchange-event
    pub fn unschedule_selectionchange(&mut self, target: blitz_traits::node_id::NodeId) {
        self.side.scheduled_selectionchange.remove(&target);
    }

    // https://w3c.github.io/selection-api/#selection-interface
    #[must_use]
    pub fn document_selection(&self) -> Option<DocumentSelection> {
        self.side.selection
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
            return true;
        }
        if !self.side.ranges.retain(range_slot) {
            return false;
        }
        self.replace_selection(Some(DocumentSelection {
            range_slot,
            direction,
            caret: None,
        }));
        true
    }

    // https://w3c.github.io/selection-api/#selection-interface
    pub fn set_document_selection_range(
        &mut self,
        state: crate::dom::range::RangeState,
        direction: SelectionDirection,
    ) -> usize {
        let range_slot = self.side.ranges.alloc(state);
        self.replace_selection(Some(DocumentSelection {
            range_slot,
            direction,
            caret: None,
        }));
        range_slot
    }

    // https://w3c.github.io/selection-api/#dom-selection-modify
    pub const fn remember_caret(&mut self, caret: crate::dom::caret::CaretMemory) {
        if let Some(selection) = &mut self.side.selection {
            selection.caret = Some(caret);
        }
    }

    // https://w3c.github.io/selection-api/#selection-interface
    pub fn clear_document_selection(&mut self) {
        self.replace_selection(None);
    }

    // https://dom.spec.whatwg.org/#characterdata
    pub fn character_data(&self, id: blitz_traits::node_id::NodeId) -> DomString {
        match self.base.get_node(id).map(|node| &node.data) {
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
    pub fn descendant_dom_text(&self, id: blitz_traits::node_id::NodeId) -> DomString {
        let mut text = DomString::default();
        let mut stack = self.base.get_node(id).map_or_default(|node| {
            node.children_iter(self.base.tree())
                .rev()
                .collect::<Vec<_>>()
        });
        while let Some(current) = stack.pop() {
            let Some(node) = self.base.get_node(current) else {
                continue;
            };
            match &node.data {
                NodeData::Text(_) | NodeData::CDataSection { .. } => {
                    text.push_dom(&self.character_data(current));
                }
                NodeData::Element(_) => {
                    stack.extend(node.children_iter(self.base.tree()).rev());
                }
                _ => {}
            }
        }
        text
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#already-started
    pub fn script_already_started(&self, id: blitz_traits::node_id::NodeId) -> bool {
        self.side.started_scripts.contains(&id)
    }

    pub fn mark_script_started(&mut self, id: blitz_traits::node_id::NodeId) -> bool {
        self.side.started_scripts.insert(id)
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-document-parsehtmlunsafe
    pub fn mark_all_scripts_started(&mut self) {
        let mut stack = vec![self.base.root_node().id];
        let mut scripts = Vec::new();
        while let Some(id) = stack.pop() {
            let Some(node) = self.base.get_node(id) else {
                continue;
            };
            if node
                .element_data()
                .is_some_and(|el| el.name.local == markup5ever::local_name!("script"))
            {
                scripts.push(id);
            }
            stack.extend(node.children_iter(self.base.tree()));
        }
        self.side.started_scripts.extend(scripts);
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#script-processing-model:cloning-steps
    pub fn copy_script_started(
        &mut self,
        from: blitz_traits::node_id::NodeId,
        to: blitz_traits::node_id::NodeId,
    ) {
        if self.side.started_scripts.is_empty() {
            return;
        }
        let mut stack = vec![(from, to)];
        while let Some((from, to)) = stack.pop() {
            if self.side.started_scripts.contains(&from) {
                self.side.started_scripts.insert(to);
            }
            stack.extend(crate::dom::adoption::lockstep_children(
                &self.base, from, &self.base, to,
            ));
        }
    }
}

#[derive(Default)]
pub struct DocumentStore {
    documents: Vec<Option<Parsed>>,
    next_id: u32,
    // https://html.spec.whatwg.org/multipage/form-elements.html#queue-an-update-of-a-select's-descendant-selectedcontent-elements
    selectedcontent_queued: Rc<Cell<bool>>,
    selectedcontent_microtask: bool,
    // https://html.spec.whatwg.org/multipage/custom-elements.html#custom-element-reactions — the mutations of every document can queue a reaction once an element is defined.
    recording_all: bool,
    // https://dom.spec.whatwg.org/#signal-slot-list
    pub(crate) slots_signaled: Rc<Cell<bool>>,
    // https://html.spec.whatwg.org/multipage/scripting.html#manually-assigned-nodes
    pub(crate) manual_slots: crate::dom::slots::ManualSlots,
}

impl DocumentStore {
    // https://w3c.github.io/pointerevents/#dfn-active-pointer
    #[must_use]
    pub fn has_active_pointer(&self, pointer_id: i32) -> bool {
        self.documents
            .iter()
            .flatten()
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
        for parsed in self.values_mut() {
            for select in parsed.document.pending_selectedcontent_updates() {
                crate::dom::forms::perform_selectedcontent_update(parsed, select);
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/custom-elements.html#custom-element-reactions
    pub fn set_recording_all(&mut self, recording: bool) {
        self.recording_all = recording;
    }

    fn index(id: u32) -> Option<usize> {
        usize::try_from(id).ok().filter(|index| *index != 0)
    }

    fn slot_mut(&mut self, id: u32) -> Option<&mut Option<Parsed>> {
        let index = Self::index(id)?;
        if self.documents.len() <= index {
            self.documents.resize_with(index + 1, || None);
        }
        self.documents.get_mut(index)
    }

    pub fn values_mut(&mut self) -> impl Iterator<Item = &mut Parsed> {
        self.documents.iter_mut().flatten()
    }

    #[must_use]
    pub fn mutation_epoch(&self) -> u64 {
        self.documents
            .iter()
            .flatten()
            .map(|parsed| parsed.document.side.mutation_generation)
            .fold(0, u64::wrapping_add)
    }

    // https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#reflecting-content-attributes-in-idl-attributes:element
    pub fn retarget_element_references(&mut self, adopted: &[(NodeId, NodeId)]) {
        let mut entries = Vec::new();
        for parsed in self.documents.iter_mut().flatten() {
            let document = parsed.id;
            for (key, reference) in parsed.document.take_element_references() {
                entries.push((document, key, reference));
            }
        }
        for (document, key, reference) in entries {
            let element = retarget_node(
                NodeId {
                    document,
                    node: key.element,
                },
                adopted,
            );
            let reference = reference.retargeted(adopted);
            if let Some(parsed) = self.get_mut(element.document) {
                parsed.document.set_element_reference(
                    ReferenceKey {
                        element: element.node,
                        ..key
                    },
                    reference,
                );
            }
        }
    }

    pub fn insert(&mut self, mut parsed: Parsed) -> u32 {
        if parsed.id == 0 {
            loop {
                self.next_id = self.next_id.wrapping_add(1);
                if self.next_id != 0 {
                    break;
                }
            }
            parsed.id = self.next_id;
        }
        let id = parsed.id;
        if !parsed.document.side.pending_selectedcontent.is_empty() {
            self.selectedcontent_queued.set(true);
        }
        parsed.document.selectedcontent_queued = Rc::clone(&self.selectedcontent_queued);
        if parsed.document.side.slots.has_signals() {
            self.slots_signaled.set(true);
        }
        parsed.document.slots_signaled = Rc::clone(&self.slots_signaled);
        parsed.document.side.recording |= self.recording_all;
        if let Some(slot) = self.slot_mut(id) {
            *slot = Some(parsed);
        }
        id
    }

    #[must_use]
    pub fn get(&self, id: u32) -> Option<&Parsed> {
        let index = Self::index(id)?;
        self.documents.get(index)?.as_ref()
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut Parsed> {
        let index = Self::index(id)?;
        self.documents.get_mut(index)?.as_mut()
    }

    pub fn remove(&mut self, id: u32) -> Option<Parsed> {
        let index = Self::index(id)?;
        let removed = self.documents.get_mut(index)?.take();
        while self.documents.last().is_some_and(Option::is_none) {
            self.documents.pop();
        }
        removed
    }

    #[must_use]
    pub fn contains_node(&self, id: NodeId) -> bool {
        self.get(id.document)
            .is_some_and(|parsed| parsed.document.base.get_node(id.node).is_some())
    }

    #[must_use]
    pub fn total_nodes(&self) -> usize {
        self.documents
            .iter()
            .flatten()
            .map(|parsed| parsed.document.base.node_count())
            .sum()
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub fn sweep_unreachable(
        &mut self,
        external_roots: &[NodeId],
        directed_edges: &[(NodeId, NodeId)],
    ) -> usize {
        let mut live_by_doc: HashMap<u32, HashSet<blitz_traits::node_id::NodeId>> = HashMap::new();
        let mut pending = Vec::with_capacity(external_roots.len());
        pending.extend_from_slice(external_roots);
        for parsed in self.documents.iter().flatten() {
            parsed
                .document
                .collect_internal_roots(parsed.id, &mut pending);
        }
        self.propagate_live_nodes(&mut live_by_doc, &mut pending, directed_edges);
        let empty = HashSet::new();
        let mut swept = 0usize;
        for parsed in self.documents.iter_mut().flatten() {
            let live = live_by_doc.get(&parsed.id).unwrap_or(&empty);
            let removed = parsed.document.base.sweep_unreachable(live);
            if removed > 0 {
                parsed.document.prune_dead_nodes();
                swept += removed;
            }
        }
        if swept > 0 {
            let live_ref = &live_by_doc;
            let docs = &self.documents;
            self.manual_slots.prune(|id| {
                live_ref
                    .get(&id.document)
                    .is_some_and(|set| set.contains(&id.node))
                    && Self::index(id.document)
                        .and_then(|idx| docs.get(idx))
                        .and_then(Option::as_ref)
                        .is_some_and(|parsed| parsed.document.base.get_node(id.node).is_some())
            });
        }
        swept
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    fn propagate_live_nodes(
        &self,
        live_by_doc: &mut HashMap<u32, HashSet<blitz_traits::node_id::NodeId>>,
        pending: &mut Vec<NodeId>,
        directed_edges: &[(NodeId, NodeId)],
    ) {
        let mut by_doc: HashMap<u32, Vec<blitz_traits::node_id::NodeId>> = HashMap::new();
        while !pending.is_empty() {
            by_doc.clear();
            for id in pending.drain(..) {
                by_doc.entry(id.document).or_default().push(id.node);
            }
            for (doc_id, roots) in &by_doc {
                let Some(parsed) = self.get(*doc_id) else {
                    continue;
                };
                let live = live_by_doc.entry(*doc_id).or_default();
                parsed.document.base.mark_live_nodes(roots, live);
            }
            self.enqueue_cross_document_edges(live_by_doc, pending, directed_edges);
        }
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    // https://dom.spec.whatwg.org/#concept-node-document
    fn enqueue_cross_document_edges(
        &self,
        live_by_doc: &HashMap<u32, HashSet<blitz_traits::node_id::NodeId>>,
        pending: &mut Vec<NodeId>,
        directed_edges: &[(NodeId, NodeId)],
    ) {
        let is_live = |id: NodeId| {
            live_by_doc
                .get(&id.document)
                .is_some_and(|set| set.contains(&id.node))
        };
        for &(src, dst) in directed_edges {
            if is_live(src) && !is_live(dst) {
                pending.push(dst);
            }
        }
        for (slot, nodes) in self.manual_slots.entries() {
            if is_live(slot) {
                for &node in nodes {
                    if !is_live(node) {
                        pending.push(node);
                    }
                }
            }
        }
        for parsed in self.documents.iter().flatten() {
            let doc_id = parsed.id;
            let live = live_by_doc.get(&doc_id);
            let doc_has_live = live.is_some_and(|set| !set.is_empty());
            let root = parsed.document.base.root_node().id;
            if doc_has_live && !live.is_some_and(|set| set.contains(&root)) {
                pending.push(NodeId {
                    document: doc_id,
                    node: root,
                });
            }
            if doc_has_live && let Some((host_doc, host_node)) = parsed.document.side.template_host
            {
                let host = NodeId {
                    document: host_doc,
                    node: host_node,
                };
                if !is_live(host) {
                    pending.push(host);
                }
            }
            for (&template, &(target_doc, fragment)) in &parsed.document.side.template_owners {
                let template_id = NodeId {
                    document: doc_id,
                    node: template,
                };
                let fragment_id = NodeId {
                    document: target_doc,
                    node: fragment,
                };
                match (is_live(template_id), is_live(fragment_id)) {
                    (true, false) => pending.push(fragment_id),
                    (false, true) => pending.push(template_id),
                    _ => {}
                }
            }
            for (key, reference) in &parsed.document.side.element_references {
                let owner = NodeId {
                    document: doc_id,
                    node: key.element,
                };
                if !is_live(owner) {
                    continue;
                }
                match reference {
                    ElementReference::Element(target) => {
                        if !is_live(*target) {
                            pending.push(*target);
                        }
                    }
                    ElementReference::Elements(targets) => {
                        for &target in targets {
                            if !is_live(target) {
                                pending.push(target);
                            }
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
    },
}
