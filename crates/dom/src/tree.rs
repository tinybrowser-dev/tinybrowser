use std::collections::HashMap;
use std::iter::FusedIterator;
use std::ops::{Index, IndexMut};

use crate::node_id::NodeId;
use slotmap::{Key as _, KeyData, SlotMap};

use crate::Node;

slotmap::new_key_type! {
    pub struct NodeKey;
}

#[inline]
#[must_use]
pub fn to_key(id: NodeId) -> NodeKey {
    NodeKey::from(KeyData::from_ffi(id.as_u64()))
}

#[inline]
#[must_use]
pub fn to_id(key: NodeKey) -> NodeId {
    NodeId::from_u64(key.data().as_ffi())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct OpaqueNodeId(pub usize);

#[cfg(target_pointer_width = "32")]
#[derive(Default)]
struct StyloTokens {
    next: u32,
    by_token: HashMap<u32, NodeId>,
}

#[cfg(target_pointer_width = "32")]
impl StyloTokens {
    fn intern(&mut self, id: NodeId) -> u32 {
        self.next = self
            .next
            .checked_add(1)
            .expect("Stylo opaque node token space exhausted");
        self.by_token.insert(self.next, id);
        self.next
    }

    fn resolve(&self, token: u32) -> Option<NodeId> {
        self.by_token.get(&token).copied()
    }

    fn release(&mut self, token: u32) {
        self.by_token.remove(&token);
    }
}

pub struct NodeStore {
    map: SlotMap<NodeKey, Node>,
    // https://dom.spec.whatwg.org/#concept-node-document
    by_document: HashMap<u32, Vec<NodeId>>,
    #[cfg(target_pointer_width = "32")]
    stylo_tokens: StyloTokens,
}

pub type NodeTree = NodeStore;

impl NodeStore {
    #[must_use]
    pub fn new() -> Self {
        Self {
            map: SlotMap::with_key(),
            by_document: HashMap::new(),
            #[cfg(target_pointer_width = "32")]
            stylo_tokens: StyloTokens::default(),
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.map.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    #[must_use]
    pub fn contains_key(&self, id: NodeId) -> bool {
        self.map.contains_key(to_key(id))
    }

    #[must_use]
    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.map.get(to_key(id))
    }

    pub fn get_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.map.get_mut(to_key(id))
    }

    #[must_use]
    pub fn owner_document(&self, id: NodeId) -> Option<u32> {
        self.get(id).map(|node| node.owner_document)
    }

    pub fn insert_with_key(&mut self, f: impl FnOnce(NodeId) -> Node) -> NodeId {
        let id = to_id(self.map.insert_with_key(|key| f(to_id(key))));
        #[cfg(target_pointer_width = "32")]
        {
            let token = self.stylo_tokens.intern(id);
            self[id].stylo_token = token;
        }
        self.enter_document(id);
        id
    }

    pub fn remove(&mut self, id: NodeId) -> Option<Node> {
        if !self.contains_key(id) {
            return None;
        }
        self.leave_document(id);
        let node = self.map.remove(to_key(id))?;
        #[cfg(target_pointer_width = "32")]
        self.stylo_tokens.release(node.stylo_token);
        Some(node)
    }

    // https://dom.spec.whatwg.org/#concept-node-document
    pub fn set_owner_document(&mut self, id: NodeId, owner_document: u32) {
        self.leave_document(id);
        self[id].owner_document = owner_document;
        self.enter_document(id);
    }

    // https://dom.spec.whatwg.org/#concept-node-document
    fn enter_document(&mut self, id: NodeId) {
        let node = self
            .map
            .get_mut(to_key(id))
            .expect("a node enters a document while it exists");
        let members = self.by_document.entry(node.owner_document).or_default();
        node.document_index =
            u32::try_from(members.len()).expect("SlotMap holds fewer than 2^32 nodes");
        members.push(id);
    }

    // https://dom.spec.whatwg.org/#concept-node-document
    fn leave_document(&mut self, id: NodeId) {
        let node = &self[id];
        let owner_document = node.owner_document;
        let index = node.document_index;
        let members = self
            .by_document
            .get_mut(&owner_document)
            .expect("a node is listed under its document");
        members.swap_remove(index as usize);
        let moved = members.get(index as usize).copied();
        if members.is_empty() {
            self.by_document.remove(&owner_document);
        }
        if let Some(moved) = moved {
            self[moved].document_index = index;
        }
    }

    pub fn remove_document_nodes(&mut self, owner_document: u32) -> usize {
        let members = self.by_document.remove(&owner_document).unwrap_or_default();
        let count = members.len();
        for id in members {
            let node = self.map.remove(to_key(id));
            #[cfg(target_pointer_width = "32")]
            if let Some(node) = node {
                self.stylo_tokens.release(node.stylo_token);
            }
            #[cfg(not(target_pointer_width = "32"))]
            drop(node);
        }
        count
    }

    #[must_use]
    pub fn node_for_opaque_id(&self, opaque: OpaqueNodeId) -> Option<NodeId> {
        #[cfg(target_pointer_width = "64")]
        {
            Some(NodeId::from_u64(opaque.0 as u64))
        }
        #[cfg(target_pointer_width = "32")]
        {
            self.stylo_tokens.resolve(opaque.0 as u32)
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (NodeId, &Node)> {
        self.map.iter().map(|(key, node)| (to_id(key), node))
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (NodeId, &mut Node)> {
        self.map.iter_mut().map(|(key, node)| (to_id(key), node))
    }

    #[must_use]
    pub fn document_nodes(&self, owner_document: u32) -> &[NodeId] {
        self.by_document
            .get(&owner_document)
            .map_or(&[], Vec::as_slice)
    }

    pub fn iter_document(&self, owner_document: u32) -> impl Iterator<Item = (NodeId, &Node)> {
        self.document_nodes(owner_document)
            .iter()
            .map(|&id| (id, &self[id]))
    }

    #[must_use]
    pub fn document_node_count(&self, owner_document: u32) -> usize {
        self.document_nodes(owner_document).len()
    }

    #[must_use]
    pub fn children(&self, parent_id: NodeId) -> ChildIter<'_> {
        self[parent_id].children_iter(self)
    }

    #[must_use]
    pub fn child_count(&self, parent_id: NodeId) -> usize {
        self[parent_id].child_count(self)
    }

    #[must_use]
    pub fn child_at(&self, parent_id: NodeId, index: usize) -> Option<NodeId> {
        self[parent_id].child_at(self, index)
    }

    pub fn append_child(&mut self, parent_id: NodeId, child_id: NodeId) {
        debug_assert!(
            !self[parent_id].is_anonymous(),
            "anonymous blocks use anon_children_mut()"
        );
        let prev = self[parent_id].last_child;
        {
            let child = &mut self[child_id];
            child.parent = Some(parent_id);
            child.prev_sibling = prev;
            child.next_sibling = None;
        }
        if let Some(prev_id) = prev {
            self[prev_id].next_sibling = Some(child_id);
        } else {
            self[parent_id].first_child = Some(child_id);
        }
        self[parent_id].last_child = Some(child_id);
    }

    pub fn insert_child_before(&mut self, parent_id: NodeId, anchor_id: NodeId, child_id: NodeId) {
        debug_assert!(
            !self[parent_id].is_anonymous(),
            "anonymous blocks use anon_children_mut()"
        );
        debug_assert_eq!(self[anchor_id].parent, Some(parent_id));
        let prev = self[anchor_id].prev_sibling;
        {
            let child = &mut self[child_id];
            child.parent = Some(parent_id);
            child.prev_sibling = prev;
            child.next_sibling = Some(anchor_id);
        }
        self[anchor_id].prev_sibling = Some(child_id);
        if let Some(prev_id) = prev {
            self[prev_id].next_sibling = Some(child_id);
        } else {
            self[parent_id].first_child = Some(child_id);
        }
    }

    pub fn unlink_child(
        &mut self,
        child_id: NodeId,
    ) -> Option<(NodeId, Option<NodeId>, Option<NodeId>)> {
        let (parent_id, prev, next) = {
            let child = &mut self[child_id];
            let parent_id = child.parent.take()?;
            let prev = child.prev_sibling.take();
            let next = child.next_sibling.take();
            (parent_id, prev, next)
        };
        if let Some(prev_id) = prev {
            self[prev_id].next_sibling = next;
        } else if self[parent_id].first_child == Some(child_id) {
            self[parent_id].first_child = next;
        }
        if let Some(next_id) = next {
            self[next_id].prev_sibling = prev;
        } else if self[parent_id].last_child == Some(child_id) {
            self[parent_id].last_child = prev;
        }
        Some((parent_id, prev, next))
    }

    pub fn detach_all_children(&mut self, parent_id: NodeId) -> Vec<NodeId> {
        let mut children = Vec::new();
        let mut current = self[parent_id].first_child.take();
        self[parent_id].last_child = None;
        while let Some(child_id) = current {
            let child = &mut self[child_id];
            child.prev_sibling = None;
            current = child.next_sibling.take();
            children.push(child_id);
        }
        children
    }

    pub fn hover(&mut self, id: NodeId) {
        if let Some(data) = self[id].element_data_mut() {
            data.element_state.insert(stylo_dom::ElementState::HOVER);
        }
    }

    pub fn unhover(&mut self, id: NodeId) {
        if let Some(data) = self[id].element_data_mut() {
            data.element_state.remove(stylo_dom::ElementState::HOVER);
        }
    }

    pub fn add_focus_within(&mut self, id: NodeId) {
        if let Some(data) = self[id].element_data_mut() {
            data.element_state
                .insert(stylo_dom::ElementState::FOCUS_WITHIN);
        }
    }

    pub fn remove_focus_within(&mut self, id: NodeId) {
        if let Some(data) = self[id].element_data_mut() {
            data.element_state
                .remove(stylo_dom::ElementState::FOCUS_WITHIN);
        }
    }

    pub fn focus(&mut self, id: NodeId, focus_visible: bool) {
        if let Some(data) = self[id].element_data_mut() {
            data.element_state.insert(stylo_dom::ElementState::FOCUS);
            data.element_state
                .set(stylo_dom::ElementState::FOCUSRING, focus_visible);
        }
    }

    pub fn blur(&mut self, id: NodeId) {
        if let Some(data) = self[id].element_data_mut() {
            data.element_state
                .remove(stylo_dom::ElementState::FOCUS | stylo_dom::ElementState::FOCUSRING);
        }
    }

    pub fn active(&mut self, id: NodeId) {
        if let Some(data) = self[id].element_data_mut() {
            data.element_state.insert(stylo_dom::ElementState::ACTIVE);
        }
    }

    pub fn unactive(&mut self, id: NodeId) {
        if let Some(data) = self[id].element_data_mut() {
            data.element_state.remove(stylo_dom::ElementState::ACTIVE);
        }
    }

    pub fn disable(&mut self, id: NodeId) {
        if let Some(data) = self[id].element_data_mut()
            && data.can_be_disabled()
        {
            data.element_state.insert(stylo_dom::ElementState::DISABLED);
            data.element_state.remove(stylo_dom::ElementState::ENABLED);
        }
    }

    pub fn enable(&mut self, id: NodeId) {
        if let Some(data) = self[id].element_data_mut()
            && data.can_be_disabled()
        {
            data.element_state.insert(stylo_dom::ElementState::ENABLED);
            data.element_state.remove(stylo_dom::ElementState::DISABLED);
        }
    }
}

impl Index<NodeId> for NodeTree {
    type Output = Node;

    #[track_caller]
    #[inline]
    fn index(&self, id: NodeId) -> &Node {
        &self.map[to_key(id)]
    }
}

impl IndexMut<NodeId> for NodeTree {
    #[track_caller]
    #[inline]
    fn index_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.map[to_key(id)]
    }
}

#[derive(Clone)]
pub enum ChildIter<'a> {
    Intrusive {
        tree: &'a NodeTree,
        front: Option<NodeId>,
        back: Option<NodeId>,
    },
    Slice(std::slice::Iter<'a, NodeId>),
}

impl Iterator for ChildIter<'_> {
    type Item = NodeId;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Intrusive { tree, front, back } => {
                let id = (*front)?;
                if *front == *back {
                    *front = None;
                    *back = None;
                } else {
                    *front = tree[id].next_sibling;
                    if front.is_none() {
                        *back = None;
                    }
                }
                Some(id)
            }
            Self::Slice(iter) => iter.next().copied(),
        }
    }
}

impl DoubleEndedIterator for ChildIter<'_> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        match self {
            Self::Intrusive { tree, front, back } => {
                let id = (*back)?;
                if *front == *back {
                    *front = None;
                    *back = None;
                } else {
                    *back = tree[id].prev_sibling;
                    if back.is_none() {
                        *front = None;
                    }
                }
                Some(id)
            }
            Self::Slice(iter) => iter.next_back().copied(),
        }
    }
}

impl FusedIterator for ChildIter<'_> {}

pub enum FlatChildren<'a> {
    Iter(ChildIter<'a>),
    Owned(std::vec::IntoIter<NodeId>),
}

impl FlatChildren<'_> {
    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Iter(ChildIter::Intrusive { front, .. }) => front.is_none(),
            Self::Iter(ChildIter::Slice(iter)) => iter.len() == 0,
            Self::Owned(iter) => iter.len() == 0,
        }
    }

    #[must_use]
    pub fn into_vec(self) -> Vec<NodeId> {
        match self {
            Self::Iter(iter) => iter.collect(),
            Self::Owned(iter) => iter.collect(),
        }
    }
}

impl Iterator for FlatChildren<'_> {
    type Item = NodeId;

    #[inline]
    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Iter(iter) => iter.next(),
            Self::Owned(iter) => iter.next(),
        }
    }
}

impl DoubleEndedIterator for FlatChildren<'_> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        match self {
            Self::Iter(iter) => iter.next_back(),
            Self::Owned(iter) => iter.next_back(),
        }
    }
}

impl FusedIterator for FlatChildren<'_> {}

impl Default for NodeTree {
    fn default() -> Self {
        Self::new()
    }
}
