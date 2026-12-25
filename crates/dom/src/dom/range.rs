// https://dom.spec.whatwg.org/#ranges

use std::cmp::Ordering;

use blitz_dom::NodeData;

use crate::dom::tree::{BlitzId, NodeId, child_ids};

// https://dom.spec.whatwg.org/#concept-range-bp
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoundaryPoint {
    pub node: NodeId,
    pub offset: u32,
}

// https://dom.spec.whatwg.org/#concept-range-bp
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AttrPoint {
    pub scope: NodeId,
    pub id: u64,
}

// https://dom.spec.whatwg.org/#concept-range
#[derive(Clone, Copy, Debug)]
pub struct RangeState {
    pub start: BoundaryPoint,
    pub end: BoundaryPoint,
    pub attr: Option<AttrPoint>,
}

impl RangeState {
    #[must_use]
    pub fn collapsed(point: BoundaryPoint) -> Self {
        Self {
            start: point,
            end: point,
            attr: None,
        }
    }

    #[must_use]
    pub fn attribute(attr: AttrPoint) -> Self {
        let placeholder = BoundaryPoint {
            node: attr.scope,
            offset: 0,
        };
        Self {
            start: placeholder,
            end: placeholder,
            attr: Some(attr),
        }
    }

    #[must_use]
    pub fn same_boundaries(&self, other: &Self) -> bool {
        self.start == other.start && self.end == other.end
    }

    #[must_use]
    pub fn document(&self) -> u32 {
        match self.attr {
            Some(attr) => attr.scope.document,
            None => self.start.node.document,
        }
    }
}

// https://dom.spec.whatwg.org/#concept-range
#[derive(Clone, Copy, Debug)]
struct RangeSlot {
    state: RangeState,
    refs: u32,
}

// https://dom.spec.whatwg.org/#concept-range
#[derive(Default)]
pub struct RangeTable {
    slots: Vec<Option<RangeSlot>>,
    free: Vec<usize>,
    live: usize,
    // https://w3c.github.io/selection-api/#selectionchange-event
    watched: Option<usize>,
    watched_moved: bool,
}

impl RangeTable {
    pub fn alloc(&mut self, state: RangeState) -> usize {
        self.live += 1;
        let entry = Some(RangeSlot { state, refs: 1 });
        if let Some(slot) = self.free.pop() {
            self.slots[slot] = entry;
            slot
        } else {
            self.slots.push(entry);
            self.slots.len() - 1
        }
    }

    pub fn retain(&mut self, slot: usize) -> bool {
        let Some(Some(entry)) = self.slots.get_mut(slot) else {
            return false;
        };
        entry.refs = entry.refs.saturating_add(1);
        true
    }

    #[must_use]
    pub fn get(&self, slot: usize) -> Option<RangeState> {
        self.slots
            .get(slot)
            .copied()
            .flatten()
            .map(|entry| entry.state)
    }

    pub fn set(&mut self, slot: usize, state: RangeState) -> bool {
        let watched = self.watched == Some(slot);
        match self.slots.get_mut(slot) {
            Some(Some(entry)) => {
                self.watched_moved |= watched && !entry.state.same_boundaries(&state);
                entry.state = state;
                true
            }
            _ => false,
        }
    }

    // https://w3c.github.io/selection-api/#selectionchange-event
    pub const fn watch(&mut self, slot: Option<usize>) {
        self.watched = slot;
        self.watched_moved = false;
    }

    // https://w3c.github.io/selection-api/#selectionchange-event
    #[must_use]
    pub const fn take_watched_move(&mut self) -> bool {
        std::mem::replace(&mut self.watched_moved, false)
    }

    pub fn free(&mut self, slot: usize) {
        if let Some(entry) = self.slots.get_mut(slot)
            && let Some(slot_entry) = entry.as_mut()
        {
            slot_entry.refs = slot_entry.refs.saturating_sub(1);
            if slot_entry.refs == 0 {
                *entry = None;
                self.free.push(slot);
                self.live -= 1;
            }
        }
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.live == 0
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub fn live_nodes(&self, out: &mut Vec<NodeId>) {
        for entry in self.slots.iter().flatten() {
            out.push(entry.state.start.node);
            out.push(entry.state.end.node);
            if let Some(attr) = entry.state.attr {
                out.push(attr.scope);
            }
        }
    }

    pub fn adjust(&mut self, mut change: impl FnMut(&mut RangeState)) {
        let before = self.watched.and_then(|slot| self.get(slot));
        for entry in self.slots.iter_mut().flatten() {
            change(&mut entry.state);
        }
        let after = self.watched.and_then(|slot| self.get(slot));
        if let (Some(before), Some(after)) = (before, after) {
            self.watched_moved |= !before.same_boundaries(&after);
        }
    }
}

// https://dom.spec.whatwg.org/#concept-node-length
pub fn node_length(base: &blitz_dom::BaseDocument, id: NodeId) -> u32 {
    let Some(node) = base.get_node(id.node) else {
        return 0;
    };
    match &node.data {
        NodeData::Document(_)
        | NodeData::Element(_)
        | NodeData::AnonymousBlock(_)
        | NodeData::Fragment { .. }
        | NodeData::ShadowRoot { .. } => {
            u32::try_from(node.child_count(base.tree())).unwrap_or(u32::MAX)
        }
        NodeData::Text(text) => u32::try_from(text.content.len()).unwrap_or(u32::MAX),
        NodeData::Comment { contents }
        | NodeData::ProcessingInstruction { contents, .. }
        | NodeData::CDataSection { contents } => u32::try_from(contents.len()).unwrap_or(u32::MAX),
        NodeData::Doctype { .. } => 0,
    }
}

pub fn is_text(base: &blitz_dom::BaseDocument, id: NodeId) -> bool {
    matches!(
        base.get_node(id.node).map(|node| &node.data),
        Some(NodeData::Text(_) | NodeData::CDataSection { .. })
    )
}

// https://dom.spec.whatwg.org/#interface-characterdata
pub fn is_character_data(base: &blitz_dom::BaseDocument, id: NodeId) -> bool {
    matches!(
        base.get_node(id.node).map(|node| &node.data),
        Some(
            NodeData::Text(_)
                | NodeData::CDataSection { .. }
                | NodeData::Comment { .. }
                | NodeData::ProcessingInstruction { .. }
        )
    )
}

// https://dom.spec.whatwg.org/#dom-range-stringifier
pub fn range_text(
    document: &crate::documents::BlitzDocument,
    _document_id: u32,
    state: &RangeState,
) -> Vec<u16> {
    let base = &document.base;
    let mut units = Vec::new();
    let data_of = |node: NodeId| document.character_data(node.node).units().into_owned();
    if state.start.node == state.end.node && is_text(base, state.start.node) {
        let data = data_of(state.start.node);
        let start = (state.start.offset as usize).min(data.len());
        let end = (state.end.offset as usize).min(data.len()).max(start);
        units.extend_from_slice(&data[start..end]);
        return units;
    }
    if is_text(base, state.start.node) {
        let data = data_of(state.start.node);
        units.extend_from_slice(&data[(state.start.offset as usize).min(data.len())..]);
    }
    let ancestor = common_ancestor(base, state.start.node, state.end.node);
    append_contained_text(document, state, ancestor, &mut units);
    if is_text(base, state.end.node) {
        let data = data_of(state.end.node);
        units.extend_from_slice(&data[..(state.end.offset as usize).min(data.len())]);
    }
    units
}

fn append_contained_text(
    document: &crate::documents::BlitzDocument,
    state: &RangeState,
    ancestor: NodeId,
    units: &mut Vec<u16>,
) {
    let base = &document.base;
    for descendant in child_ids(base, ancestor.document, ancestor.node) {
        if is_text(base, descendant) {
            if is_contained(base, ancestor.document, state, descendant) {
                units.extend_from_slice(&document.character_data(descendant.node).units());
            }
        } else {
            append_contained_text(document, state, descendant, units);
        }
    }
}

// https://dom.spec.whatwg.org/#concept-tree-order — from the first node the range reaches into to the last
#[must_use]
pub fn nodes_in_range(
    base: &blitz_dom::BaseDocument,
    start: BoundaryPoint,
    end: BoundaryPoint,
) -> Vec<BlitzId> {
    let child = |id: BlitzId, offset: u32| {
        base.get_node(id)?
            .child_at(base.tree(), usize::try_from(offset).ok()?)
    };
    // https://dom.spec.whatwg.org/#concept-tree-following
    let following = |mut id: BlitzId| loop {
        let node = base.get_node(id)?;
        if let Some(next) = node.next_sibling {
            return Some(next);
        }
        id = node.parent?;
    };
    let (start_node, end_node) = (start.node.node, end.node.node);
    let first = if is_character_data(base, start.node) {
        Some(start_node)
    } else {
        child(start_node, start.offset).or_else(|| following(start_node))
    };
    let past_end = if is_character_data(base, end.node) {
        following(end_node)
    } else {
        child(end_node, end.offset).or_else(|| following(end_node))
    };
    std::iter::successors(first, |&id| child(id, 0).or_else(|| following(id)))
        .take_while(|&id| Some(id) != past_end)
        .collect()
}

// https://dom.spec.whatwg.org/#concept-range-bp
pub fn is_doctype(base: &blitz_dom::BaseDocument, id: NodeId) -> bool {
    matches!(
        base.get_node(id.node).map(|node| &node.data),
        Some(NodeData::Doctype { .. })
    )
}

fn parent_of(base: &blitz_dom::BaseDocument, id: NodeId) -> Option<NodeId> {
    base.get_node(id.node)
        .and_then(|node| node.parent)
        .map(|parent| NodeId {
            document: id.document,
            node: parent,
        })
}

pub fn is_inclusive_ancestor(
    base: &blitz_dom::BaseDocument,
    possible: NodeId,
    node: NodeId,
) -> bool {
    if possible.document != node.document {
        return false;
    }
    let mut cursor = node.node;
    loop {
        if cursor == possible.node {
            return true;
        }
        let Some(parent) = base.get_node(cursor).and_then(|node| node.parent) else {
            return false;
        };
        cursor = parent;
    }
}

fn is_inclusive_descendant(base: &blitz_dom::BaseDocument, possible: NodeId, node: NodeId) -> bool {
    is_inclusive_ancestor(base, node, possible)
}

// https://dom.spec.whatwg.org/#concept-range-bp-after
pub fn position(
    base: &blitz_dom::BaseDocument,
    document: u32,
    a: BoundaryPoint,
    b: BoundaryPoint,
) -> Ordering {
    if a.node == b.node {
        return a.offset.cmp(&b.offset);
    }
    if !same_root(base, a.node, b.node) {
        return a.node.node.cmp(&b.node.node);
    }
    if crate::dom::tree::tree_order(base, document, b.node.node, a.node.node) == Ordering::Less {
        return position(base, document, b, a).reverse();
    }
    if is_inclusive_ancestor(base, a.node, b.node) {
        let mut child = b.node.node;
        while base.get_node(child).and_then(|node| node.parent) != Some(a.node.node) {
            let Some(parent) = base.get_node(child).and_then(|node| node.parent) else {
                return Ordering::Less;
            };
            child = parent;
        }
        let index = child_ids(base, document, a.node.node)
            .iter()
            .position(|sibling| sibling.node == child)
            .and_then(|index| u32::try_from(index).ok())
            .unwrap_or(u32::MAX);
        if index < a.offset {
            return Ordering::Greater;
        }
        return Ordering::Less;
    }
    Ordering::Less
}

pub fn same_root(base: &blitz_dom::BaseDocument, a: NodeId, b: NodeId) -> bool {
    if a.document != b.document {
        return false;
    }
    if base.get_node(a.node).is_none() || base.get_node(b.node).is_none() {
        return false;
    }
    crate::dom::tree::root_of(base, a.node) == crate::dom::tree::root_of(base, b.node)
}

// https://dom.spec.whatwg.org/#concept-range-common-ancestor
pub fn common_ancestor(base: &blitz_dom::BaseDocument, a: NodeId, b: NodeId) -> NodeId {
    let mut container = a;
    while !is_inclusive_ancestor(base, container, b) {
        let Some(parent) = parent_of(base, container) else {
            break;
        };
        container = parent;
    }
    container
}

// https://dom.spec.whatwg.org/#concept-range-contained
pub fn is_contained(
    base: &blitz_dom::BaseDocument,
    document: u32,
    state: &RangeState,
    node: NodeId,
) -> bool {
    if !same_root(base, node, state.start.node) {
        return false;
    }
    let length = node_length(base, node);
    position(
        base,
        document,
        BoundaryPoint { node, offset: 0 },
        state.start,
    ) == Ordering::Greater
        && position(
            base,
            document,
            BoundaryPoint {
                node,
                offset: length,
            },
            state.end,
        ) == Ordering::Less
}

// https://dom.spec.whatwg.org/#concept-range-partially-contained
pub fn is_partially_contained(
    base: &blitz_dom::BaseDocument,
    state: &RangeState,
    node: NodeId,
) -> bool {
    is_inclusive_ancestor(base, node, state.start.node)
        != is_inclusive_ancestor(base, node, state.end.node)
}

pub fn ancestor_span(
    base: &blitz_dom::BaseDocument,
    document: u32,
    state: &RangeState,
    ancestor: NodeId,
    want_first: bool,
    want_last: bool,
) -> Option<(Option<NodeId>, Vec<NodeId>, Option<NodeId>)> {
    if !is_inclusive_ancestor(base, ancestor, state.start.node)
        || !is_inclusive_ancestor(base, ancestor, state.end.node)
    {
        return None;
    }
    let mut first = None;
    let mut last = None;
    let mut contained = Vec::new();
    for child in child_ids(base, ancestor.document, ancestor.node) {
        if is_partially_contained(base, state, child) {
            if want_first && first.is_none() {
                first = Some(child);
            }
            if want_last {
                last = Some(child);
            }
        } else if is_contained(base, document, state, child) {
            contained.push(child);
        }
    }
    Some((first, contained, last))
}

// https://dom.spec.whatwg.org/#concept-node-insert
pub fn adjust_for_insert(ranges: &mut RangeTable, parent: NodeId, index: u32, count: u32) {
    ranges.adjust(|range| {
        for point in [&mut range.start, &mut range.end] {
            if point.node == parent && point.offset > index {
                point.offset = point.offset.saturating_add(count);
            }
        }
    });
}

// https://dom.spec.whatwg.org/#concept-node-remove
pub fn adjust_for_remove(
    base: &blitz_dom::BaseDocument,
    ranges: &mut RangeTable,
    parent: NodeId,
    index: u32,
    removed: NodeId,
) {
    ranges.adjust(|range| {
        for point in [&mut range.start, &mut range.end] {
            if is_inclusive_descendant(base, point.node, removed) {
                *point = BoundaryPoint {
                    node: parent,
                    offset: index,
                };
            } else if point.node == parent && point.offset > index {
                point.offset = point.offset.saturating_sub(1);
            }
        }
    });
}

// https://dom.spec.whatwg.org/#concept-cd-replace
pub fn adjust_for_replace_data(
    ranges: &mut RangeTable,
    node: NodeId,
    offset: u32,
    count: u32,
    length: u32,
) {
    ranges.adjust(|range| {
        for point in [&mut range.start, &mut range.end] {
            if point.node != node {
                continue;
            }
            if point.offset > offset && point.offset <= offset.saturating_add(count) {
                point.offset = offset;
            } else if point.offset > offset.saturating_add(count) {
                point.offset = point
                    .offset
                    .saturating_add(length)
                    .saturating_sub(count.min(point.offset.saturating_sub(offset)));
            }
        }
    });
}

// https://dom.spec.whatwg.org/#dom-node-normalize
pub fn adjust_for_normalize(
    ranges: &mut RangeTable,
    node: NodeId,
    sibling: NodeId,
    parent: NodeId,
    index: u32,
    length: u32,
) {
    ranges.adjust(|range| {
        for point in [&mut range.start, &mut range.end] {
            if point.node == sibling {
                point.node = node;
                point.offset = point.offset.saturating_add(length);
            } else if point.node == parent && point.offset == index {
                point.node = node;
                point.offset = length;
            }
        }
    });
}

// https://dom.spec.whatwg.org/#concept-text-split
pub fn adjust_for_split(
    ranges: &mut RangeTable,
    node: NodeId,
    new_node: NodeId,
    parent: NodeId,
    index: u32,
    offset: u32,
) {
    ranges.adjust(|range| {
        for point in [&mut range.start, &mut range.end] {
            if point.node == node && point.offset > offset {
                point.node = new_node;
                point.offset -= offset;
            }
            if point.node == parent && point.offset == index.saturating_add(1) {
                point.offset += 1;
            }
        }
    });
}

// https://dom.spec.whatwg.org/#concept-node-replace-all
pub fn adjust_for_replace_all(
    base: &blitz_dom::BaseDocument,
    ranges: &mut RangeTable,
    parent: NodeId,
) {
    ranges.adjust(|range| {
        for point in [&mut range.start, &mut range.end] {
            if point.node == parent {
                if point.offset > 0 {
                    point.offset = 0;
                }
            } else if point.node != parent && is_inclusive_descendant(base, point.node, parent) {
                *point = BoundaryPoint {
                    node: parent,
                    offset: 0,
                };
            }
        }
    });
}
