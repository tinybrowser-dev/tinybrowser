// https://dom.spec.whatwg.org/#shadow-tree-slots
// https://dom.spec.whatwg.org/#assigning-slotables-and-slots

use std::collections::{HashMap, HashSet};

use crate::{DocRef, NodeData};

use crate::documents::{BlitzDocMut, BlitzDocument, DocumentStore, JournalEntry};
use crate::web_dom::tree::{NodeId, attr, shadow_root};

#[derive(Default)]
pub struct SlotTable {
    // https://dom.spec.whatwg.org/#slot-assigned-nodes
    assigned: HashMap<NodeId, Vec<NodeId>>,
    // https://dom.spec.whatwg.org/#slotable-assigned-slot
    slot_of: HashMap<NodeId, NodeId>,
    // https://dom.spec.whatwg.org/#signal-slot-list
    signals: Vec<NodeId>,
}

impl SlotTable {
    fn assigned(&self, slot: NodeId) -> &[NodeId] {
        self.assigned.get(&slot).map_or(&[], Vec::as_slice)
    }

    fn assign(&mut self, slot: NodeId, nodes: Vec<NodeId>) {
        for node in self.assigned.remove(&slot).unwrap_or_default() {
            if self.slot_of.get(&node) == Some(&slot) {
                self.slot_of.remove(&node);
            }
        }
        for &node in &nodes {
            self.slot_of.insert(node, slot);
        }
        if !nodes.is_empty() {
            self.assigned.insert(slot, nodes);
        }
    }

    fn signal(&mut self, slot: NodeId) {
        if !self.signals.contains(&slot) {
            self.signals.push(slot);
        }
    }

    #[must_use]
    pub fn has_signals(&self) -> bool {
        !self.signals.is_empty()
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub(crate) fn signal_nodes(&self) -> &[NodeId] {
        &self.signals
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub(crate) fn prune(&mut self, mut keep: impl FnMut(NodeId) -> bool) {
        self.assigned.retain(|slot, nodes| {
            if !keep(*slot) {
                return false;
            }
            nodes.retain(|node| keep(*node));
            !nodes.is_empty()
        });
        self.slot_of.retain(|node, slot| keep(*node) && keep(*slot));
        self.signals.retain(|slot| keep(*slot));
    }
}

// https://html.spec.whatwg.org/multipage/scripting.html#manually-assigned-nodes
// https://dom.spec.whatwg.org/#slottable-manual-slot-assignment
#[derive(Default)]
pub struct ManualSlots {
    nodes: HashMap<NodeId, Vec<NodeId>>,
    slot_of: HashMap<NodeId, NodeId>,
}

impl ManualSlots {
    // https://dom.spec.whatwg.org/#garbage-collection
    pub(crate) fn entries(&self) -> impl Iterator<Item = (NodeId, &[NodeId])> {
        self.nodes
            .iter()
            .map(|(&slot, nodes)| (slot, nodes.as_slice()))
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub(crate) fn prune(&mut self, mut keep: impl FnMut(NodeId) -> bool) {
        self.nodes.retain(|slot, nodes| {
            if !keep(*slot) {
                return false;
            }
            nodes.retain(|node| keep(*node));
            !nodes.is_empty()
        });
        self.slot_of.retain(|node, slot| keep(*node) && keep(*slot));
    }
}

fn is_slot(base: DocRef<'_>, id: NodeId) -> bool {
    base.get_node(id).is_some_and(crate::Node::is_html_slot)
}

// https://dom.spec.whatwg.org/#concept-slotable
#[must_use]
pub fn is_slottable(base: DocRef<'_>, id: NodeId) -> bool {
    base.get_node(id)
        .is_some_and(|node| matches!(node.data, NodeData::Element(_) | NodeData::Text(_)))
}

// https://dom.spec.whatwg.org/#concept-tree-order
fn slots_in_tree(base: DocRef<'_>, root: NodeId) -> Vec<NodeId> {
    let mut slots = Vec::new();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        let Some(node) = base.get_node(id) else {
            continue;
        };
        if node.is_html_slot() {
            slots.push(id);
        }
        stack.extend(node.children_iter(base.tree()).rev());
    }
    slots
}

// https://dom.spec.whatwg.org/#concept-tree-root
fn shadow_tree_root(base: DocRef<'_>, id: NodeId) -> Option<NodeId> {
    let mut node = base.get_node(id)?;
    while let Some(parent) = node.parent {
        node = base.get_node(parent)?;
    }
    matches!(node.data, NodeData::ShadowRoot { .. }).then_some(node.id)
}

// https://dom.spec.whatwg.org/#dom-slotable-assignedslot
// https://dom.spec.whatwg.org/#find-a-slot
#[must_use]
pub fn open_assigned_slot(base: DocRef<'_>, id: NodeId) -> Option<NodeId> {
    let slot = base.get_node(id)?.assigned_slot_id(base.tree())?;
    let root = shadow_tree_root(base, slot)?;
    match &base.get_node(root)?.data {
        NodeData::ShadowRoot { init, .. } if !init.closed => Some(slot),
        _ => None,
    }
}

// https://dom.spec.whatwg.org/#find-flattened-slotables
#[must_use]
pub fn flattened_slottables(base: DocRef<'_>, slot: NodeId) -> Vec<NodeId> {
    let mut result = Vec::new();
    if shadow_tree_root(base, slot).is_none() {
        return result;
    }
    let slottables = |slot: NodeId| -> Vec<NodeId> {
        let Some(node) = base.get_node(slot) else {
            return Vec::new();
        };
        let mut slottables = node.assigned_slottables(base.tree());
        if slottables.is_empty() {
            slottables = node
                .children_iter(base.tree())
                .filter(|&child| is_slottable(base, child))
                .collect();
        }
        slottables.reverse();
        slottables
    };
    let mut stack = slottables(slot);
    while let Some(id) = stack.pop() {
        if is_slot(base, id) && shadow_tree_root(base, id).is_some() {
            stack.extend(slottables(id));
        } else {
            result.push(id);
        }
    }
    result
}

impl BlitzDocument {
    // https://dom.spec.whatwg.org/#concept-node-adopt
    #[must_use]
    pub(crate) fn move_slot_state(&mut self, target: &mut Self, slot: NodeId) -> bool {
        let slots = &mut self.side.slots;
        if let Some(nodes) = slots.assigned.get(&slot).cloned() {
            slots.assign(slot, Vec::new());
            target.side.slots.assign(slot, nodes);
        }
        let signaled = slots.signals.contains(&slot);
        slots.signals.retain(|signal| *signal != slot);
        signaled
    }

    // https://dom.spec.whatwg.org/#signal-a-slot-change
    pub(crate) fn signal_slot_change(&mut self, slot: NodeId) {
        self.side.slots.signal(slot);
        self.slots_signaled.set(true);
    }
}

impl BlitzDocMut<'_> {
    // https://dom.spec.whatwg.org/#assign-slotables
    fn assign_slottables(&mut self, slot: NodeId) {
        let slottables = self
            .base()
            .get_node(slot)
            .map_or_default(|node| node.assigned_slottables(self.nodes));
        let previous = self.doc.side.slots.assigned(slot);
        if previous == slottables {
            return;
        }
        let before: HashSet<_> = previous.iter().copied().collect();
        let after: HashSet<_> = slottables.iter().copied().collect();
        let moved: Vec<_> = before.symmetric_difference(&after).copied().collect();
        self.doc.signal_slot_change(slot);
        self.doc.side.slots.assign(slot, slottables);
        self.base_mut()
            .mutate()
            .slot_assignment_changed(slot, &moved);
    }

    // https://dom.spec.whatwg.org/#assign-slotables-for-a-tree
    pub(crate) fn assign_slottables_for_tree(&mut self, root: NodeId) {
        for slot in slots_in_tree(self.base(), root) {
            self.assign_slottables(slot);
        }
    }

    // https://dom.spec.whatwg.org/#assign-a-slot
    fn assign_slot(&mut self, slottable: NodeId) {
        let slot = self
            .base()
            .get_node(slottable)
            .and_then(|node| node.assigned_slot_id(self.nodes));
        if let Some(slot) = slot {
            self.assign_slottables(slot);
        }
    }

    // https://dom.spec.whatwg.org/#concept-node-insert
    pub(crate) fn slot_insertion_steps(&mut self, node: NodeId) {
        if !self.doc.base.has_shadow_roots() {
            return;
        }
        // https://dom.spec.whatwg.org/#concept-node-remove
        if let Some(&slot) = self.doc.side.slots.slot_of.get(&node) {
            self.assign_slottables(slot);
        }
        let Some(parent) = self.base().get_node(node).and_then(|node| node.parent) else {
            return;
        };
        let named = shadow_root(self.base(), parent)
            .and_then(|shadow| self.base().get_node(shadow))
            .is_some_and(|shadow| {
                matches!(&shadow.data, NodeData::ShadowRoot { init, .. } if !init.manual_slot_assignment)
            });
        if named && is_slottable(self.base(), node) {
            self.assign_slot(node);
        }
        let Some(root) = shadow_tree_root(self.base(), parent) else {
            return;
        };
        self.signal_fallback_change(parent);
        if !slots_in_tree(self.base(), node).is_empty() {
            self.assign_slottables_for_tree(root);
        }
    }

    // https://dom.spec.whatwg.org/#concept-node-remove
    fn slot_removing_steps(&mut self, node: NodeId, parent: NodeId) {
        if !self.doc.base.has_shadow_roots() {
            return;
        }
        if let Some(&slot) = self.doc.side.slots.slot_of.get(&node) {
            self.assign_slottables(slot);
        }
        let Some(root) = shadow_tree_root(self.base(), parent) else {
            return;
        };
        self.signal_fallback_change(parent);
        if !slots_in_tree(self.base(), node).is_empty() {
            self.assign_slottables_for_tree(root);
            self.assign_slottables_for_tree(node);
        }
    }

    // https://dom.spec.whatwg.org/#concept-node-insert
    // https://dom.spec.whatwg.org/#concept-node-remove
    fn signal_fallback_change(&mut self, parent: NodeId) {
        if is_slot(self.base(), parent) && self.doc.side.slots.assigned(parent).is_empty() {
            self.doc.signal_slot_change(parent);
        }
    }

    // https://dom.spec.whatwg.org/#shadow-tree-slots
    // https://dom.spec.whatwg.org/#light-tree-slotables
    fn slot_attribute_steps(&mut self, element: NodeId, name: &str, old: Option<&str>) {
        if !self.doc.base.has_shadow_roots()
            || attr(self.base(), element, name).unwrap_or("") == old.unwrap_or("")
        {
            return;
        }
        if name == "slot" {
            if let Some(&slot) = self.doc.side.slots.slot_of.get(&element) {
                self.assign_slottables(slot);
            }
            self.assign_slot(element);
        } else if name == "name"
            && is_slot(self.base(), element)
            && let Some(root) = shadow_tree_root(self.base(), element)
        {
            self.assign_slottables_for_tree(root);
        }
    }

    pub(crate) fn run_slot_steps(&mut self, entry: &JournalEntry) {
        match entry {
            JournalEntry::ChildList {
                target,
                added,
                removed,
                ..
            } => {
                for &node in removed {
                    self.slot_removing_steps(node, *target);
                }
                for &node in added {
                    self.slot_insertion_steps(node);
                }
            }
            JournalEntry::Attributes {
                target,
                name,
                namespace,
                old_value,
            } if namespace.is_empty() => {
                self.slot_attribute_steps(*target, name, old_value.as_deref());
            }
            JournalEntry::Attributes { .. }
            | JournalEntry::CharacterData { .. }
            | JournalEntry::Adopted { .. } => {}
        }
    }
}

impl BlitzDocument {
    // https://dom.spec.whatwg.org/#notify-mutation-observers
    pub(crate) fn take_slot_signals(&mut self) -> Vec<NodeId> {
        std::mem::take(&mut self.side.slots.signals)
    }
}

impl DocumentStore {
    // https://dom.spec.whatwg.org/#notify-mutation-observers
    #[must_use]
    pub fn take_slot_signals(&mut self) -> Vec<NodeId> {
        if !self.slots_signaled.replace(false) {
            return Vec::new();
        }
        self.values_mut()
            .flat_map(|parsed| parsed.document.take_slot_signals())
            .collect()
    }

    // https://dom.spec.whatwg.org/#signal-a-slot-change
    #[must_use]
    pub fn has_slot_signals(&self) -> bool {
        self.slots_signaled.get()
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#dom-slot-assign
    pub fn assign_slot_nodes(&mut self, slot: NodeId, nodes: &[NodeId]) {
        for node in self.manual_slots.nodes.remove(&slot).unwrap_or_default() {
            self.manual_slots.slot_of.remove(&node);
        }
        let mut assigned = Vec::new();
        let mut robbed = Vec::new();
        for &node in nodes {
            match self.manual_slots.slot_of.insert(node, slot) {
                Some(previous) if previous == slot => continue,
                Some(previous) => {
                    if let Some(others) = self.manual_slots.nodes.get_mut(&previous) {
                        others.retain(|other| *other != node);
                    }
                    self.sync_manual_slot(previous);
                    robbed.push(previous);
                }
                None => {}
            }
            assigned.push(node);
        }
        self.manual_slots.nodes.insert(slot, assigned);
        self.sync_manual_slot(slot);
        if let Some(mut doc) = self.blitz_of_mut(slot)
            && let Some(root) = shadow_tree_root(doc.base(), slot)
        {
            doc.assign_slottables_for_tree(root);
        }
        // https://html.spec.whatwg.org/multipage/scripting.html#dom-slot-assign — the losing slot fires too in WPT imperative-slot-api-cross-shadow-root.html
        for slot in robbed {
            if let Some(mut doc) = self.blitz_of_mut(slot) {
                doc.assign_slottables(slot);
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#manually-assigned-nodes
    fn sync_manual_slot(&mut self, slot: NodeId) {
        let owner = self.owner_document(slot);
        let nodes = self.manual_slots.nodes.get(&slot).map_or_default(|nodes| {
            nodes
                .iter()
                .copied()
                .filter(|&node| self.owner_document(node) == owner)
                .collect()
        });
        if let Some(mut doc) = self.blitz_of_mut(slot)
            && doc.base().get_node(slot).is_some()
        {
            doc.base_mut()
                .mutate()
                .set_manually_assigned_nodes(slot, nodes);
        }
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#manually-assigned-nodes
    // https://dom.spec.whatwg.org/#concept-node-adopt
    pub(crate) fn sync_adopted_manual_slots(&mut self, adopted: &[NodeId]) {
        let slots: HashSet<NodeId> = adopted
            .iter()
            .filter_map(|id| {
                if self.manual_slots.nodes.contains_key(id) {
                    Some(*id)
                } else {
                    self.manual_slots.slot_of.get(id).copied()
                }
            })
            .collect();
        for slot in slots {
            self.sync_manual_slot(slot);
        }
    }
}
