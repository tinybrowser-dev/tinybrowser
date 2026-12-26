use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

use blitz_traits::node_id::NodeId;
use slotmap::SecondaryMap;
use style::invalidation::element::restyle_hints::RestyleHint;
use style::properties::ComputedValues;
use style::selector_parser::RestyleDamage;
use style::servo_arc::Arc as ServoArc;
use thin_vec::ThinVec;

use crate::node::{
    AtomicSelectorFlags, ComputedStyleRef, ImageResourceData, NodeData, StyleDataRef, StyloData,
};
use crate::stylo::PresentationalHints;
use crate::tree::{NodeKey, NodeTree, to_key};

pub struct StyleSlot {
    pub stylo_element_data: StyloData,
    pub selector_flags: AtomicSelectorFlags,
    pub has_snapshot: bool,
    pub snapshot_handled: AtomicBool,
    pub dirty_descendants: AtomicBool,
    pub damaged_descendants: AtomicBool,
    pub may_have_animations: AtomicBool,
    pub out_of_flow: AtomicBool,
    pub before: Option<NodeId>,
    pub after: Option<NodeId>,
    pub background_images: ThinVec<Option<ImageResourceData>>,
    pub mask_images: ThinVec<Option<ImageResourceData>>,
    pub content_images: ThinVec<Option<ImageResourceData>>,
    pub(crate) presentational_hints: OnceLock<PresentationalHints>,
}

// SAFETY: Stylo's parallel traversal borrows `&StyleTable` across worker
// threads and only mutates per-node atomic flags, `OnceLock`, and `StyloData`
// (per-element exclusive), never `has_snapshot` or `before`/`after`/image lists.
unsafe impl Sync for StyleSlot {}

impl Default for StyleSlot {
    fn default() -> Self {
        Self {
            stylo_element_data: StyloData::default(),
            selector_flags: AtomicSelectorFlags::default(),
            has_snapshot: false,
            snapshot_handled: AtomicBool::new(false),
            dirty_descendants: AtomicBool::new(true),
            damaged_descendants: AtomicBool::new(true),
            may_have_animations: AtomicBool::new(false),
            out_of_flow: AtomicBool::new(false),
            before: None,
            after: None,
            background_images: ThinVec::new(),
            mask_images: ThinVec::new(),
            content_images: ThinVec::new(),
            presentational_hints: OnceLock::new(),
        }
    }
}

impl StyleSlot {
    pub fn primary_styles(&self) -> Option<StyleDataRef<'_>> {
        self.stylo_element_data.primary_styles()
    }

    pub fn computed_styles(&self) -> Option<ComputedStyleRef<'_>> {
        self.stylo_element_data.computed_styles()
    }

    pub fn damage(&self) -> Option<RestyleDamage> {
        self.stylo_element_data.get().map(|data| data.damage)
    }

    pub fn set_damage(&mut self, damage: RestyleDamage) {
        if let Some(mut data) = self.stylo_element_data.get_mut() {
            data.damage = damage;
        }
    }

    pub fn clear_presentational_hints(&mut self) {
        self.presentational_hints = OnceLock::new();
    }
}

#[derive(Default)]
pub struct StyleTable {
    slots: SecondaryMap<NodeKey, StyleSlot>,
}

impl StyleTable {
    pub fn new() -> Self {
        Self {
            slots: SecondaryMap::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    pub fn contains_key(&self, id: NodeId) -> bool {
        self.slots.contains_key(to_key(id))
    }

    #[inline]
    pub fn get(&self, id: NodeId) -> Option<&StyleSlot> {
        self.slots.get(to_key(id))
    }

    #[inline]
    pub fn get_mut(&mut self, id: NodeId) -> Option<&mut StyleSlot> {
        self.slots.get_mut(to_key(id))
    }

    #[inline]
    pub fn ensure(&mut self, id: NodeId) -> &mut StyleSlot {
        let key = to_key(id);
        if !self.slots.contains_key(key) {
            self.slots.insert(key, StyleSlot::default());
        }
        &mut self.slots[key]
    }

    pub fn remove(&mut self, id: NodeId) -> Option<StyleSlot> {
        self.slots.remove(to_key(id))
    }

    pub fn clear(&mut self) {
        self.slots.clear();
    }

    #[inline]
    pub fn primary_styles(&self, id: NodeId) -> Option<StyleDataRef<'_>> {
        self.get(id).and_then(StyleSlot::primary_styles)
    }

    #[inline]
    pub fn computed_styles(&self, id: NodeId) -> Option<ComputedStyleRef<'_>> {
        self.get(id).and_then(StyleSlot::computed_styles)
    }

    #[inline]
    pub fn has_primary_styles(&self, id: NodeId) -> bool {
        self.primary_styles(id).is_some()
    }

    #[inline]
    pub fn stylo_data(&self, id: NodeId) -> Option<&StyloData> {
        self.get(id).map(|slot| &slot.stylo_element_data)
    }

    #[inline]
    pub fn stylo_data_mut(&mut self, id: NodeId) -> Option<&mut StyloData> {
        self.get_mut(id).map(|slot| &mut slot.stylo_element_data)
    }

    #[inline]
    pub fn damage(&self, id: NodeId) -> Option<RestyleDamage> {
        self.get(id).and_then(StyleSlot::damage)
    }

    #[inline]
    pub fn set_damage(&mut self, id: NodeId, damage: RestyleDamage) {
        if let Some(slot) = self.get_mut(id) {
            slot.set_damage(damage);
        }
    }

    #[inline]
    pub fn remove_damage(&mut self, id: NodeId, damage: RestyleDamage) {
        if let Some(slot) = self.get_mut(id)
            && let Some(mut data) = slot.stylo_element_data.get_mut()
        {
            data.damage.remove(damage);
        }
    }

    #[inline]
    pub fn clear_damage(&mut self, id: NodeId) {
        if let Some(slot) = self.get_mut(id)
            && let Some(mut data) = slot.stylo_element_data.get_mut()
        {
            data.damage = RestyleDamage::empty();
        }
    }

    #[inline]
    pub fn has_snapshot(&self, id: NodeId) -> bool {
        self.get(id).is_some_and(|slot| slot.has_snapshot)
    }

    #[inline]
    pub fn set_has_snapshot(&mut self, id: NodeId, value: bool) {
        if let Some(slot) = self.get_mut(id) {
            slot.has_snapshot = value;
        }
    }

    #[inline]
    pub fn selector_flags(&self, id: NodeId) -> Option<&AtomicSelectorFlags> {
        self.get(id).map(|slot| &slot.selector_flags)
    }

    #[inline]
    pub fn before(&self, id: NodeId) -> Option<NodeId> {
        self.get(id).and_then(|slot| slot.before)
    }

    #[inline]
    pub fn after(&self, id: NodeId) -> Option<NodeId> {
        self.get(id).and_then(|slot| slot.after)
    }

    #[inline]
    pub fn pe_by_index(&self, id: NodeId, index: usize) -> Option<NodeId> {
        match index {
            0 => self.after(id),
            1 => self.before(id),
            _ => panic!("Invalid pseudo element index"),
        }
    }

    #[inline]
    pub fn set_pe_by_index(&mut self, id: NodeId, index: usize, value: Option<NodeId>) {
        let slot = if value.is_some() {
            Some(self.ensure(id))
        } else {
            self.get_mut(id)
        };
        let Some(slot) = slot else {
            return;
        };
        match index {
            0 => slot.after = value,
            1 => slot.before = value,
            _ => panic!("Invalid pseudo element index"),
        }
    }

    #[inline]
    pub fn background_images(&self, id: NodeId) -> &[Option<ImageResourceData>] {
        self.get(id)
            .map_or(&[], |slot| slot.background_images.as_slice())
    }

    #[inline]
    pub fn background_images_mut(&mut self, id: NodeId) -> &mut ThinVec<Option<ImageResourceData>> {
        &mut self.ensure(id).background_images
    }

    #[inline]
    pub fn mask_images(&self, id: NodeId) -> &[Option<ImageResourceData>] {
        self.get(id).map_or(&[], |slot| slot.mask_images.as_slice())
    }

    #[inline]
    pub fn mask_images_mut(&mut self, id: NodeId) -> &mut ThinVec<Option<ImageResourceData>> {
        &mut self.ensure(id).mask_images
    }

    #[inline]
    pub fn content_images(&self, id: NodeId) -> &[Option<ImageResourceData>] {
        self.get(id)
            .map_or(&[], |slot| slot.content_images.as_slice())
    }

    #[inline]
    pub fn content_images_mut(&mut self, id: NodeId) -> &mut ThinVec<Option<ImageResourceData>> {
        &mut self.ensure(id).content_images
    }

    #[inline]
    pub fn is_out_of_flow(&self, id: NodeId) -> bool {
        self.get(id)
            .is_some_and(|slot| slot.out_of_flow.load(Ordering::Relaxed))
    }

    #[inline]
    pub fn set_out_of_flow(&self, id: NodeId, value: bool) {
        if let Some(slot) = self.get(id) {
            slot.out_of_flow.store(value, Ordering::Relaxed);
        }
    }

    pub fn clear_presentational_hints(&mut self, id: NodeId) {
        if let Some(slot) = self.get_mut(id) {
            slot.clear_presentational_hints();
        }
    }

    pub fn has_dirty_descendants(&self, id: NodeId) -> bool {
        self.get(id)
            .is_some_and(|slot| slot.dirty_descendants.load(Ordering::Relaxed))
    }

    pub fn set_dirty_descendants(&self, id: NodeId) {
        if let Some(slot) = self.get(id) {
            slot.dirty_descendants.store(true, Ordering::Relaxed);
        }
    }

    pub fn unset_dirty_descendants(&self, id: NodeId) {
        if let Some(slot) = self.get(id) {
            slot.dirty_descendants.store(false, Ordering::Relaxed);
        }
    }

    pub fn has_damaged_descendants(&self, id: NodeId) -> bool {
        self.get(id)
            .is_some_and(|slot| slot.damaged_descendants.load(Ordering::Relaxed))
    }

    pub fn set_damaged_descendants(&self, id: NodeId) {
        if let Some(slot) = self.get(id) {
            slot.damaged_descendants.store(true, Ordering::Relaxed);
        }
    }

    pub fn unset_damaged_descendants(&self, id: NodeId) {
        if let Some(slot) = self.get(id) {
            slot.damaged_descendants.store(false, Ordering::Relaxed);
        }
    }

    pub fn mark_ancestors_dirty(&self, tree: &NodeTree, id: NodeId) {
        let mut current = tree.get(id).and_then(|node| node.flat_parent(tree));
        while let Some(ancestor_id) = current {
            if let Some(slot) = self.get(ancestor_id)
                && slot.dirty_descendants.swap(true, Ordering::Relaxed)
            {
                break;
            }
            current = tree
                .get(ancestor_id)
                .and_then(|node| node.flat_parent(tree));
        }
    }

    pub fn mark_damaged(&self, tree: &NodeTree, id: NodeId) {
        let mut current = Some(id);
        while let Some(node_id) = current {
            if let Some(slot) = self.get(node_id)
                && slot.damaged_descendants.swap(true, Ordering::Relaxed)
            {
                break;
            }
            current = tree.get(node_id).and_then(|node| node.flat_parent(tree));
        }
    }

    pub fn set_restyle_hint(&mut self, tree: &NodeTree, id: NodeId, hint: RestyleHint) {
        if let Some(slot) = self.get_mut(id)
            && let Some(mut element_data) = slot.stylo_element_data.get_mut()
        {
            element_data.hint.insert(hint);
        }
        self.mark_ancestors_dirty(tree, id);
    }

    pub fn insert_damage(&mut self, tree: &NodeTree, id: NodeId, damage: RestyleDamage) {
        if let Some(slot) = self.get_mut(id)
            && let Some(mut data) = slot.stylo_element_data.get_mut()
        {
            data.damage |= damage;
        }
        if !damage.is_empty() {
            self.mark_damaged(tree, id);
        }
    }

    pub fn ensure_slots_for_tree(
        &mut self,
        tree: &NodeTree,
        layout: &crate::LayoutTable,
        root_id: NodeId,
    ) {
        let mut stack = vec![root_id];
        while let Some(id) = stack.pop() {
            let Some(node) = tree.get(id) else {
                continue;
            };
            match &node.data {
                NodeData::Document(_) | NodeData::Element(_) | NodeData::AnonymousBlock(_) => {
                    let key = to_key(id);
                    if !self.slots.contains_key(key) {
                        self.slots.insert(key, StyleSlot::default());
                    }
                    if let Some(slot) = self.slots.get(key) {
                        if let Some(before) = slot.before {
                            stack.push(before);
                        }
                        if let Some(after) = slot.after {
                            stack.push(after);
                        }
                    }
                    if let NodeData::Element(el) = &node.data
                        && let Some(shadow_root) = el.shadow_root()
                    {
                        stack.push(shadow_root);
                    }
                }
                NodeData::ShadowRoot { .. } => {}
                _ => continue,
            }
            stack.extend(layout.anonymous_blocks(id).iter().copied());
            if !node.is_anonymous() {
                stack.extend(node.children_iter(tree));
            }
        }
    }

    pub fn ensure_root_initial_style(
        &mut self,
        root_id: NodeId,
        initial: ServoArc<ComputedValues>,
    ) {
        let slot = self.ensure(root_id);
        let stylo_element_data = style::data::ElementData {
            styles: style::data::ElementStyles {
                primary: Some(initial),
                ..Default::default()
            },
            damage: crate::layout::damage::ALL_DAMAGE,
            ..Default::default()
        };
        *slot.stylo_element_data.ensure_init_mut() = stylo_element_data;
    }

    pub fn iter(&self) -> impl Iterator<Item = (NodeId, &StyleSlot)> {
        self.slots
            .iter()
            .map(|(key, slot)| (crate::tree::to_id(key), slot))
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (NodeId, &mut StyleSlot)> {
        self.slots
            .iter_mut()
            .map(|(key, slot)| (crate::tree::to_id(key), slot))
    }
}
