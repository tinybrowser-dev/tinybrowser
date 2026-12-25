//! Versioned storage for the nodes of the DOM tree.

#[cfg(any(target_pointer_width = "32", test))]
use std::collections::HashMap;
use std::iter::FusedIterator;
use std::ops::{Index, IndexMut};
use std::sync::atomic::{AtomicU64, Ordering};

use selectors::matching::QuirksMode;
use style::dom::OpaqueNode;
use style::servo_arc::Arc as ServoArc;
use url::Url;

use blitz_traits::node_id::NodeId;
use slotmap::{Key as _, KeyData, SlotMap};

use crate::Node;

slotmap::new_key_type! {
    /// The internal [`slotmap`] key for node storage. Only used at the
    /// storage boundary: all public APIs use [`NodeId`].
    struct NodeKey;
}

#[inline(always)]
fn to_key(id: NodeId) -> NodeKey {
    NodeKey::from(KeyData::from_ffi(id.as_u64()))
}

#[inline(always)]
fn to_id(key: NodeKey) -> NodeId {
    NodeId::from_u64(key.data().as_ffi())
}

/// Maps the pointer-sized token Stylo sees back to the versioned [`NodeId`].
///
/// `OpaqueNode` is a `usize`, so on a 32-bit target it cannot carry the 32-bit
/// version half of a `NodeId`. Each node then gets a token instead. Tokens are
/// never reused: a stale `OpaqueNode` (for example the key of an animation set
/// whose node was removed) must not resolve to a later node.
#[cfg(any(target_pointer_width = "32", test))]
#[derive(Default)]
struct StyloTokens {
    next: u32,
    by_token: HashMap<u32, NodeId>,
}

#[cfg(any(target_pointer_width = "32", test))]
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

/// The versioned map in which the nodes of the DOM tree are stored, backed by
/// a [`slotmap::SlotMap`].
///
/// Nodes are addressed by [`NodeId`], which carries the slot's version in
/// addition to its index: when a node is dropped and its slot reused, ids
/// referring to the dropped node no longer resolve ([`NodeTree::get`] returns
/// `None`, and indexing panics) instead of aliasing the new occupant.
pub struct NodeTree {
    map: SlotMap<NodeKey, Node>,
    /// The reverse map for the tokens in [`Node::stylo_token`] on 32-bit
    /// targets, where a `NodeId` does not fit in Stylo's `OpaqueNode`.
    #[cfg(target_pointer_width = "32")]
    stylo_tokens: StyloTokens,
    /// Bumped whenever box geometry may have moved (layout ran or a scroll
    /// offset changed). Values derived from `final_layout()` (e.g. hoisted
    /// paint child offsets) are memoised against it. Starts at 1 so that a
    /// stamp of 0 is never current.
    geometry_generation: AtomicU64,
    /// Scroll offset of the viewport (the root element scrolls the viewport,
    /// so its offset lives here rather than on the node).
    viewport_scroll: crate::Point<f64>,
    /// The document's quirks mode. Nodes read it through their tree pointer
    /// during style matching
    /// (<https://drafts.csswg.org/css-cascade/#cascading-origins>).
    quirks_mode: QuirksMode,
    /// Set when the caller supplied a mode. The parser must not replace it.
    quirks_locked: bool,
    /// The document's base URL. Nodes read it through their tree pointer when
    /// they synthesize a presentational hint that carries a URL, such as the
    /// `background` content attribute
    /// (<https://html.spec.whatwg.org/multipage/rendering.html#the-background-attribute>).
    base_url: Option<ServoArc<Url>>,
}

impl NodeTree {
    pub(crate) fn new() -> Self {
        Self {
            map: SlotMap::with_key(),
            #[cfg(target_pointer_width = "32")]
            stylo_tokens: StyloTokens::default(),
            geometry_generation: AtomicU64::new(1),
            viewport_scroll: crate::Point::ZERO,
            quirks_mode: QuirksMode::NoQuirks,
            quirks_locked: false,
            base_url: None,
        }
    }

    pub fn quirks_mode(&self) -> QuirksMode {
        self.quirks_mode
    }

    /// Resolves `raw` against the document's base URL, returning `None` when
    /// no base URL is known yet or the reference does not resolve.
    pub fn resolve_relative(&self, raw: &str) -> Option<Url> {
        self.base_url.as_ref()?.join(raw).ok()
    }

    pub(crate) fn set_base_url(&mut self, url: ServoArc<Url>) {
        self.base_url = Some(url);
    }

    pub(crate) fn set_quirks_mode(&mut self, mode: QuirksMode) {
        self.quirks_mode = mode;
    }

    pub(crate) fn quirks_locked(&self) -> bool {
        self.quirks_locked
    }

    pub(crate) fn lock_quirks_mode(&mut self) {
        self.quirks_locked = true;
    }

    pub fn viewport_scroll(&self) -> crate::Point<f64> {
        self.viewport_scroll
    }

    /// Memoised paint geometry may depend on the viewport scroll, so this
    /// bumps the geometry generation like any other scroll write.
    pub(crate) fn set_viewport_scroll(&mut self, scroll: crate::Point<f64>) {
        self.viewport_scroll = scroll;
        self.bump_geometry_generation();
    }

    /// See the `geometry_generation` field.
    pub fn geometry_generation(&self) -> u64 {
        self.geometry_generation.load(Ordering::Relaxed)
    }

    pub(crate) fn bump_geometry_generation(&self) {
        self.geometry_generation.fetch_add(1, Ordering::Relaxed);
    }

    /// The number of live nodes in the map.
    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// Whether `id` resolves to a live node.
    pub fn contains_key(&self, id: NodeId) -> bool {
        self.map.contains_key(to_key(id))
    }

    /// Get a reference to the node with the given id, if it is still live.
    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.map.get(to_key(id))
    }

    /// Get a mutable reference to the node with the given id, if it is still live.
    pub fn get_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.map.get_mut(to_key(id))
    }

    /// Insert a node constructed with knowledge of its own id.
    pub(crate) fn insert_with_key(&mut self, f: impl FnOnce(NodeId) -> Node) -> NodeId {
        let id = to_id(self.map.insert_with_key(|key| f(to_id(key))));
        #[cfg(target_pointer_width = "32")]
        {
            let token = self.stylo_tokens.intern(id);
            self.map
                .get_mut(to_key(id))
                .expect("the node just inserted")
                .stylo_token = token;
        }
        id
    }

    /// Remove the node with the given id, returning it if it was still live.
    pub(crate) fn remove(&mut self, id: NodeId) -> Option<Node> {
        let node = self.map.remove(to_key(id))?;
        #[cfg(target_pointer_width = "32")]
        self.stylo_tokens.release(node.stylo_token);
        Some(node)
    }

    /// Resolve a Stylo `OpaqueNode` back to the versioned id it was made from.
    pub(crate) fn node_for_opaque(&self, opaque: OpaqueNode) -> Option<NodeId> {
        #[cfg(target_pointer_width = "64")]
        {
            Some(NodeId::from_u64(opaque.id() as u64))
        }
        #[cfg(target_pointer_width = "32")]
        {
            self.stylo_tokens.resolve(opaque.id() as u32)
        }
    }

    /// Iterate over all live `(NodeId, &Node)` pairs.
    pub fn iter(&self) -> impl Iterator<Item = (NodeId, &Node)> {
        self.map.iter().map(|(key, node)| (to_id(key), node))
    }

    /// Iterate over all live `(NodeId, &mut Node)` pairs.
    pub fn iter_mut(&mut self) -> impl Iterator<Item = (NodeId, &mut Node)> {
        self.map.iter_mut().map(|(key, node)| (to_id(key), node))
    }

    pub fn children(&self, parent_id: NodeId) -> ChildIter<'_> {
        self[parent_id].children_iter(self)
    }

    pub fn child_count(&self, parent_id: NodeId) -> usize {
        self[parent_id].child_count(self)
    }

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

    /// Unlink `child_id` from its parent's intrusive child list, returning
    /// `(parent_id, prev_sibling, next_sibling)` if `child_id` had a parent.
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

    /// Detach all intrusive children of `parent_id`, clearing `first_child`,
    /// `last_child`, and each child's sibling pointers while leaving each
    /// child's `parent` pointer intact for removal processing.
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

    pub fn mark_ancestors_dirty(&self, id: NodeId) {
        self[id].mark_ancestors_dirty(self);
    }

    pub fn mark_damaged(&self, id: NodeId) {
        self[id].mark_damaged(self);
    }

    pub fn set_restyle_hint(
        &mut self,
        id: NodeId,
        hint: style::invalidation::element::restyle_hints::RestyleHint,
    ) {
        if let Some(stylo_element_data) = self[id].try_stylo_element_data_mut()
            && let Some(mut element_data) = stylo_element_data.get_mut()
        {
            element_data.hint.insert(hint);
        }
        self.mark_ancestors_dirty(id);
    }

    pub fn insert_damage(&mut self, id: NodeId, damage: style::selector_parser::RestyleDamage) {
        if let Some(stylo) = self[id].try_stylo_element_data_mut()
            && let Some(mut data) = stylo.get_mut()
        {
            data.damage |= damage;
        }
        if !damage.is_empty() {
            self.mark_damaged(id);
        }
    }

    pub fn clear_image_data(&mut self, id: NodeId) {
        let had_image = self[id].element_data_mut().is_some_and(|el| {
            if matches!(el.special_data, crate::node::SpecialElementData::Image(_)) {
                el.special_data = crate::node::SpecialElementData::None;
                true
            } else {
                false
            }
        });
        if had_image {
            self[id].clear_layout_cache();
            self.insert_damage(id, crate::layout::damage::ALL_DAMAGE);
        }
    }

    pub fn hover(&mut self, id: NodeId) {
        if let Some(data) = self[id].element_data_mut() {
            data.element_state.insert(style_dom::ElementState::HOVER);
        }
        self.mark_ancestors_dirty(id);
    }

    pub fn unhover(&mut self, id: NodeId) {
        if let Some(data) = self[id].element_data_mut() {
            data.element_state.remove(style_dom::ElementState::HOVER);
        }
        self.mark_ancestors_dirty(id);
    }

    pub fn add_focus_within(&mut self, id: NodeId) {
        if let Some(data) = self[id].element_data_mut() {
            data.element_state
                .insert(style_dom::ElementState::FOCUS_WITHIN);
        }
        self.mark_ancestors_dirty(id);
    }

    pub fn remove_focus_within(&mut self, id: NodeId) {
        if let Some(data) = self[id].element_data_mut() {
            data.element_state
                .remove(style_dom::ElementState::FOCUS_WITHIN);
        }
        self.mark_ancestors_dirty(id);
    }

    pub fn focus(
        &mut self,
        id: NodeId,
        shell_provider: std::sync::Arc<dyn blitz_traits::shell::ShellProvider>,
        focus_visible: bool,
    ) {
        if let Some(data) = self[id].element_data_mut() {
            data.element_state.insert(style_dom::ElementState::FOCUS);
            data.element_state
                .set(style_dom::ElementState::FOCUSRING, focus_visible);
        }
        self.mark_ancestors_dirty(id);
        let _ = shell_provider;
    }

    pub fn blur(
        &mut self,
        id: NodeId,
        shell_provider: std::sync::Arc<dyn blitz_traits::shell::ShellProvider>,
    ) {
        if let Some(data) = self[id].element_data_mut() {
            data.element_state
                .remove(style_dom::ElementState::FOCUS | style_dom::ElementState::FOCUSRING);
        }
        self.mark_ancestors_dirty(id);
        let _ = shell_provider;
    }

    pub fn active(&mut self, id: NodeId) {
        if let Some(data) = self[id].element_data_mut() {
            data.element_state.insert(style_dom::ElementState::ACTIVE);
        }
        self.mark_ancestors_dirty(id);
    }

    pub fn unactive(&mut self, id: NodeId) {
        if let Some(data) = self[id].element_data_mut() {
            data.element_state.remove(style_dom::ElementState::ACTIVE);
        }
        self.mark_ancestors_dirty(id);
    }

    pub fn disable(&mut self, id: NodeId) {
        if let Some(data) = self[id].element_data_mut()
            && data.can_be_disabled()
        {
            data.element_state.insert(style_dom::ElementState::DISABLED);
            data.element_state.remove(style_dom::ElementState::ENABLED);
        }
        self.mark_ancestors_dirty(id);
    }

    pub fn enable(&mut self, id: NodeId) {
        if let Some(data) = self[id].element_data_mut()
            && data.can_be_disabled()
        {
            data.element_state.insert(style_dom::ElementState::ENABLED);
            data.element_state.remove(style_dom::ElementState::DISABLED);
        }
        self.mark_ancestors_dirty(id);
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
    pub fn is_empty(&self) -> bool {
        match self {
            Self::Iter(ChildIter::Intrusive { front, .. }) => front.is_none(),
            Self::Iter(ChildIter::Slice(iter)) => iter.len() == 0,
            Self::Owned(iter) => iter.len() == 0,
        }
    }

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

#[cfg(test)]
mod stylo_token_tests {
    use super::StyloTokens;
    use blitz_traits::node_id::NodeId;

    #[test]
    fn tokens_round_trip_the_versioned_node_id() {
        let mut tokens = StyloTokens::default();
        let first = NodeId::from_u64(0x1_0000_0008);
        let second = NodeId::from_u64(0x7_0000_0008);
        let first_token = tokens.intern(first);
        let second_token = tokens.intern(second);
        assert_ne!(first_token, second_token);
        assert_eq!(tokens.resolve(first_token), Some(first));
        assert_eq!(tokens.resolve(second_token), Some(second));
    }

    #[test]
    fn a_released_token_never_resolves_again() {
        let mut tokens = StyloTokens::default();
        let token = tokens.intern(NodeId::from_u64(0x1_0000_0008));
        tokens.release(token);
        assert_eq!(tokens.resolve(token), None);
    }
}
