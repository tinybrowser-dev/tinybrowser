use crate::LayoutNodeExt;
use crate::stylo_taffy::CopyStyleGetters;
use dom::NodeId;
use std::cell::Cell;
use std::collections::HashMap;
use std::range::Range;
use style::StyledNodeExt;
use style::item_layout::{item_order, lays_out_items};
use thin_vec::ThinVec;

use crate::layout::damage::ALL_DAMAGE;
use crate::layout::overflow_clip::OverflowClip;
use crate::node::TextLayout;
use crate::{DocMut, LayoutTable, Node, StyleTable};
use dom::tree::NodeTree;
use servo_style::properties::generated::longhands::position::computed_value::T as Position;
use servo_style::selector_parser::RestyleDamage;
use servo_style::values::computed::Float;
use servo_style::values::specified::box_::Display;
use taffy::{Point, Rect};

#[expect(
    clippy::cast_possible_truncation,
    reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
)]
#[must_use]
pub fn hoisted_child_position(
    tree: &NodeTree,
    styles: &StyleTable,
    layout: &LayoutTable,
    sc_root_id: NodeId,
    child_id: NodeId,
    viewport_scroll: crate::Point<f64>,
) -> Point<f32> {
    let child = &tree[child_id];
    let mut position = Point::ZERO;
    let mut current = layout.containing_block(child_id);

    if child.position(styles) == Position::Fixed
        && let Some(cb_id) = current
        && let Some(cb) = tree.get(cb_id)
        && cb.is_root_element(tree)
    {
        let scroll_offset = layout.scroll_offset(cb_id);
        position.x += scroll_offset.x as f32 + viewport_scroll.x as f32;
        position.y += scroll_offset.y as f32 + viewport_scroll.y as f32;
    }

    while let Some(id) = current {
        if id == sc_root_id {
            break;
        }
        if !tree.contains_key(id) {
            break;
        }
        let location = layout.painted_location(id);
        let scroll_offset = layout.scroll_offset(id);
        position.x += location.x - scroll_offset.x as f32;
        position.y += location.y - scroll_offset.y as f32;
        current = layout.containing_block(id);
    }
    position
}

// https://drafts.csswg.org/css-overflow-3/#overflow-properties — an overflow clip applies to every descendant whose containing block chain includes the box
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HoistedClip {
    pub node_id: NodeId,
    pub position: Point<f32>,
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
)]
pub(crate) fn hoisted_child_clips(
    tree: &NodeTree,
    styles: &StyleTable,
    layout: &LayoutTable,
    root_element_id: Option<NodeId>,
    sc_root_id: NodeId,
    child_id: NodeId,
) -> Vec<HoistedClip> {
    let mut containing_blocks = Vec::new();
    let mut current = layout.containing_block(child_id);
    while let Some(id) = current
        && id != sc_root_id
        && tree.contains_key(id)
    {
        containing_blocks.push(id);
        current = layout.containing_block(id);
    }
    let mut origin = Point::ZERO;
    let mut clips = Vec::new();
    for node_id in containing_blocks.into_iter().rev() {
        let position = origin + layout.painted_location(node_id);
        if OverflowClip::of(tree, styles, layout, root_element_id, node_id).clips() {
            clips.push(HoistedClip { node_id, position });
        }
        let scroll = layout.scroll_offset(node_id);
        origin = Point {
            x: position.x - scroll.x as f32,
            y: position.y - scroll.y as f32,
        };
    }
    clips
}

#[derive(Debug, Clone, Copy)]
pub struct HoistFrame {
    pub stacking_context: NodeId,
    pub viewport_scroll: crate::Point<f64>,
    pub generation: u64,
}

#[derive(Debug, Clone)]
pub struct HoistedPaintChild {
    pub node_id: NodeId,
    pub z_index: i32,
    position: Cell<(u64, Point<f32>)>,
}

impl HoistedPaintChild {
    fn new(node_id: NodeId, z_index: i32) -> Self {
        Self {
            node_id,
            z_index,
            position: Cell::new((0, Point::ZERO)),
        }
    }

    pub fn position(
        &self,
        tree: &NodeTree,
        styles: &StyleTable,
        layout: &LayoutTable,
        frame: HoistFrame,
    ) -> Point<f32> {
        let (stamp, cached) = self.position.get();
        if stamp == frame.generation {
            return cached;
        }
        let position = hoisted_child_position(
            tree,
            styles,
            layout,
            frame.stacking_context,
            self.node_id,
            frame.viewport_scroll,
        );
        self.position.set((frame.generation, position));
        position
    }

    pub fn position_is_cached(&self, generation: u64) -> bool {
        self.position.get().0 == generation
    }
}

#[derive(Debug)]
pub struct StackingContext {
    pub children: ThinVec<HoistedPaintChild>,
    pub negative_z_count: u32,
    hoisted_content_bbox: Cell<(u64, Rect<f32>)>,
}

pub(crate) fn union(a: Rect<f32>, b: Rect<f32>) -> Rect<f32> {
    Rect {
        left: a.left.min(b.left),
        top: a.top.min(b.top),
        right: a.right.max(b.right),
        bottom: a.bottom.max(b.bottom),
    }
}

impl StackingContext {
    fn from_children(children: ThinVec<HoistedPaintChild>) -> Self {
        let mut sc = Self {
            children,
            negative_z_count: 0,
            hoisted_content_bbox: Cell::new((0, Rect::ZERO)),
        };
        sc.sort();
        sc
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    pub fn hoisted_content_bbox(
        &self,
        tree: &NodeTree,
        styles: &StyleTable,
        layout: &LayoutTable,
        frame: HoistFrame,
        scale: f64,
    ) -> Rect<f32> {
        let (stamp, cached) = self.hoisted_content_bbox.get();
        if stamp == frame.generation {
            return cached;
        }

        let child_rect = |child: &HoistedPaintChild| -> Option<Rect<f32>> {
            if !tree.contains_key(child.node_id) {
                return None;
            }
            let position = child.position(tree, styles, layout, frame);
            let location = layout.painted_location(child.node_id);
            let mut overflow = *layout.scrollable_overflow(child.node_id);
            if let Some(transform) = layout.transform(child.node_id) {
                overflow = transform.transform_rect_bbox(overflow);
            }
            let left = position.x + location.x;
            let top = position.y + location.y;
            Some(Rect {
                left: left + (overflow.x0 / scale) as f32,
                top: top + (overflow.y0 / scale) as f32,
                right: left + (overflow.x1 / scale) as f32,
                bottom: top + (overflow.y1 / scale) as f32,
            })
        };

        let area = self
            .children
            .iter()
            .filter_map(child_rect)
            .reduce(union)
            .unwrap_or(Rect::ZERO);
        self.hoisted_content_bbox.set((frame.generation, area));
        area
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    pub fn sort(&mut self) {
        self.children.sort_by_key(|c| c.z_index);
        self.negative_z_count = self.children.iter().take_while(|c| c.z_index < 0).count() as u32;
    }

    pub fn neg_z_range(&self) -> Range<usize> {
        Range::from(0..self.negative_z_count as usize)
    }

    pub fn pos_z_range(&self) -> Range<usize> {
        Range::from(self.negative_z_count as usize..self.children.len())
    }

    pub fn neg_z_hoisted_children(
        &self,
    ) -> impl ExactSizeIterator<Item = &HoistedPaintChild> + DoubleEndedIterator {
        self.children[self.neg_z_range()].iter()
    }

    pub fn pos_z_hoisted_children(
        &self,
    ) -> impl ExactSizeIterator<Item = &HoistedPaintChild> + DoubleEndedIterator {
        self.children[self.pos_z_range()].iter()
    }
}

impl DocMut<'_> {
    pub(crate) fn build_paint_tree(&mut self, root_id: NodeId) {
        self.build_paint_tree_impl(root_id, None);
    }

    #[expect(
        clippy::too_many_lines,
        reason = "multi-branch CSS layout/paint algorithm"
    )]
    fn build_paint_tree_impl(
        &mut self,
        node_id: NodeId,
        stacking_context: Option<&mut ThinVec<HoistedPaintChild>>,
    ) {
        {
            let node = &self.nodes[node_id];
            let role_unchanged =
                self.layout.stacking_context(node_id).is_some() == stacking_context.is_none();
            let clean = role_unchanged
                && !self
                    .styles
                    .damage(node_id)
                    .unwrap_or(ALL_DAMAGE)
                    .contains(RestyleDamage::REBUILD_STACKING_CONTEXT)
                && !node.is_anonymous();
            if clean {
                if let Some(stacking_context) = stacking_context {
                    stacking_context
                        .extend(self.layout.sc_contribution_cache(node_id).iter().cloned());
                }
                return;
            }
        }

        let Some(display) = self.nodes[node_id].display_style(&self.styles) else {
            return;
        };

        let mut entries = {
            let slot = self.layout.ensure(node_id);
            let mut entries = match stacking_context {
                None => slot
                    .stacking_context
                    .take()
                    .map_or_default(|sc| sc.children),
                Some(_) => std::mem::take(&mut slot.sc_contribution_cache),
            };
            entries.clear();
            entries
        };

        let children = self.layout.take_layout_children(node_id);
        if let Some(children) = children {
            let is_flex_or_grid = lays_out_items(display);

            let owned_here = |doc: &Self, child_id: NodeId| -> bool {
                doc.layout
                    .oof_containing_block(child_id)
                    .is_none_or(|cb| cb == node_id)
            };
            let mut positions: HashMap<NodeId, usize> = HashMap::new();
            if !self.layout.hoisted_children(node_id).is_empty() {
                positions.extend(children.iter().enumerate().map(|(index, &id)| (id, index)));
            }
            let mut hoisted_past_parent: Vec<(usize, NodeId)> = self
                .layout
                .hoisted_children(node_id)
                .iter()
                .copied()
                .filter(|&id| {
                    self.nodes.contains_key(id) && self.layout.layout_parent(id) != Some(node_id)
                })
                .map(|id| {
                    let anchor = self
                        .layout_child_containing(node_id, id)
                        .and_then(|anchor| positions.get(&anchor).copied())
                        .unwrap_or(children.len());
                    (anchor, id)
                })
                .collect();
            hoisted_past_parent.sort_by_key(|&(anchor, _)| anchor);
            let mut next_hoisted = 0;

            let is_layer_root = stacking_context.is_none()
                || self.nodes[node_id].is_paint_layer_root(&self.styles, &self.layout);
            let keyed_base = self.scratch.keyed_children.len();

            for (index, &child_id) in children.iter().enumerate() {
                let first_keyed = self.scratch.keyed_children.len();
                let first_entry = entries.len();
                let mut item_order = 0;
                if owned_here(self, child_id) && !self.layout.clamped_boxes().is_invisible(child_id)
                {
                    let is_sc_root = self.nodes[child_id]
                        .is_stacking_context_root(&self.styles, is_flex_or_grid);
                    self.build_paint_tree_impl(
                        child_id,
                        if is_sc_root { None } else { Some(&mut entries) },
                    );

                    let child = &self.nodes[child_id];
                    let z_index = child.z_index(&self.styles);
                    let is_carried = self.layout.sticky().is_carried_by_table_row(child_id);
                    let paint_order = if is_carried {
                        (position_to_order(Position::Sticky), 0)
                    } else {
                        node_to_paint_order(&self.styles, child, display)
                    };
                    item_order = paint_order.1;
                    if is_sc_root && z_index != 0 {
                        entries.push(HoistedPaintChild::new(child_id, z_index));
                    } else if !is_layer_root
                        && (is_carried || child.is_in_flow_positioned(&self.styles))
                    {
                        entries.push(HoistedPaintChild::new(child_id, 0));
                    } else {
                        self.scratch.keyed_children.push((paint_order, child_id));
                    }

                    if is_layer_root && entries.len() > first_entry {
                        let subtree_entries: ThinVec<_> = entries.drain(first_entry..).collect();
                        for entry in subtree_entries {
                            if entry.z_index == 0 {
                                self.scratch
                                    .keyed_children
                                    .push(((2, paint_order.1), entry.node_id));
                            } else {
                                entries.push(entry);
                            }
                        }
                    }
                }

                let mut has_hoisted = false;
                while let Some(&(anchor, hoisted_id)) = hoisted_past_parent.get(next_hoisted)
                    && anchor == index
                {
                    self.attach_hoisted_past_parent(hoisted_id, item_order, &mut entries);
                    next_hoisted += 1;
                    has_hoisted = true;
                }

                if has_hoisted {
                    let mut keyed = std::mem::take(&mut self.scratch.keyed_children);
                    keyed[first_keyed..].sort_by_cached_key(|&(_, id)| {
                        self.box_tree_path(child_id, id, &mut positions)
                    });
                    self.scratch.keyed_children = keyed;
                    entries[first_entry..].sort_by_cached_key(|entry| {
                        self.box_tree_path(child_id, entry.node_id, &mut positions)
                    });
                }
            }
            for &(_, hoisted_id) in &hoisted_past_parent[next_hoisted..] {
                self.attach_hoisted_past_parent(hoisted_id, 0, &mut entries);
            }

            self.scratch.keyed_children[keyed_base..].sort_by_key(|&(paint_order, _)| paint_order);

            let mut paint_children = self
                .layout
                .get_mut(node_id)
                .and_then(|slot| slot.paint_children.take())
                .unwrap_or_default();
            paint_children.clear();
            paint_children.extend(
                self.scratch
                    .keyed_children
                    .drain(keyed_base..)
                    .map(|(_, id)| id),
            );

            let slot = self.layout.ensure(node_id);
            slot.paint_children = Some(paint_children);
            slot.layout_children = Some(children);
        }

        let inline_groups = if stacking_context.is_some() {
            self.take_inline_group_entries(node_id, &mut entries)
        } else {
            ThinVec::new()
        };
        let slot = self.layout.ensure(node_id);
        slot.inline_groups = (!inline_groups.is_empty())
            .then(|| Box::new(StackingContext::from_children(inline_groups)));
        if let Some(stacking_context) = stacking_context {
            slot.stacking_context = None;
            stacking_context.extend(entries.iter().cloned());
            slot.sc_contribution_cache = entries;
        } else {
            slot.sc_contribution_cache.clear();
            slot.stacking_context = Some(Box::new(StackingContext::from_children(entries)));
        }
    }

    // https://drafts.csswg.org/css2/#painting-order — an inline element that forms a stacking context paints its positioned descendants
    fn take_inline_group_entries(
        &self,
        node_id: NodeId,
        entries: &mut ThinVec<HoistedPaintChild>,
    ) -> ThinVec<HoistedPaintChild> {
        if entries.is_empty() {
            return ThinVec::new();
        }
        let groups: Vec<NodeId> = self
            .layout
            .inline_layout_data(node_id)
            .into_iter()
            .flat_map(TextLayout::inline_elements)
            .filter(|&id| self.nodes[id].applies_atomic_paint_effect(&self.styles))
            .collect();
        if groups.is_empty() {
            return ThinVec::new();
        }
        let (in_groups, outside) = std::mem::take(entries).into_iter().partition(|entry| {
            std::iter::successors(self.nodes[entry.node_id].parent, |&id| {
                self.nodes[id].parent
            })
            .any(|id| groups.contains(&id))
        });
        *entries = outside;
        in_groups
    }

    fn layout_child_containing(&self, node_id: NodeId, id: NodeId) -> Option<NodeId> {
        let mut current = id;
        loop {
            if !self.nodes.contains_key(current) {
                return None;
            }
            let parent = self.layout.layout_parent(current)?;
            if parent == node_id {
                return Some(current);
            }
            current = parent;
        }
    }

    fn box_tree_path(
        &self,
        ancestor_id: NodeId,
        id: NodeId,
        positions: &mut HashMap<NodeId, usize>,
    ) -> Vec<usize> {
        let mut path = Vec::new();
        let mut current = id;
        while current != ancestor_id {
            let Some(parent) = self.layout.layout_parent(current) else {
                break;
            };
            if !positions.contains_key(&current)
                && let Some(siblings) = self.layout.layout_children(parent)
            {
                positions.extend(siblings.iter().enumerate().map(|(index, &id)| (id, index)));
            }
            path.extend(positions.get(&current).copied());
            current = parent;
        }
        path.reverse();
        path
    }

    // https://drafts.csswg.org/css-flexbox-1/#painting
    fn attach_hoisted_past_parent(
        &mut self,
        child_id: NodeId,
        item_order: i32,
        entries: &mut ThinVec<HoistedPaintChild>,
    ) {
        self.build_paint_tree_impl(
            child_id,
            if self.nodes[child_id].is_stacking_context_root(&self.styles, false) {
                None
            } else {
                Some(entries)
            },
        );

        let z_index = self.nodes[child_id].z_index(&self.styles);
        if z_index != 0 {
            entries.push(HoistedPaintChild::new(child_id, z_index));
        } else {
            let (level, _) =
                node_to_paint_order(&self.styles, &self.nodes[child_id], Display::Block);
            self.scratch
                .keyed_children
                .push(((level, item_order), child_id));
        }
    }
}

pub trait PaintNodeExt {
    fn is_paint_layer_root(&self, styles: &StyleTable, layout: &LayoutTable) -> bool;
    fn is_in_flow_positioned(&self, styles: &StyleTable) -> bool;
}

impl PaintNodeExt for Node {
    fn is_paint_layer_root(&self, styles: &StyleTable, layout: &LayoutTable) -> bool {
        use servo_style::values::computed::{Contain, Overflow};

        let Some(style) = styles.primary_styles(self.id) else {
            return true;
        };
        let box_style = style.get_box();
        style.clone_position() != Position::Static
            || !matches!(box_style.overflow_x, Overflow::Visible)
            || !matches!(box_style.overflow_y, Overflow::Visible)
            || self.containment(styles).contains(Contain::PAINT)
            || layout.raster_image_data(self.id).is_some()
            || layout.text_input_data(self.id).is_some()
    }

    fn is_in_flow_positioned(&self, styles: &StyleTable) -> bool {
        styles.primary_styles(self.id).is_some_and(|style| {
            matches!(
                style.clone_position(),
                Position::Relative | Position::Sticky
            )
        })
    }
}

#[inline]
fn position_to_order(pos: Position) -> i32 {
    match pos {
        Position::Static => 0,
        Position::Relative | Position::Sticky | Position::Absolute | Position::Fixed => 2,
    }
}
#[inline]
fn float_to_order(pos: Float) -> i32 {
    match pos {
        Float::None => 0,
        _ => 1,
    }
}

#[inline]
fn node_to_paint_order(styles: &StyleTable, node: &Node, container: Display) -> (i32, i32) {
    let Some(style) = styles.primary_styles(node.id) else {
        return (0, 0);
    };
    let position = style.clone_position();
    if lays_out_items(container) {
        match position {
            Position::Static => (0, item_order(&style, container)),
            Position::Relative | Position::Sticky => (2, item_order(&style, container)),
            Position::Absolute | Position::Fixed => (2, 0),
        }
    } else {
        (
            position_to_order(position) + float_to_order(style.clone_float()),
            0,
        )
    }
}
