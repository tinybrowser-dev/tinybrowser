use std::collections::HashMap;
use std::sync::Arc;

use dom::NodeId;
use kurbo::{Affine, Rect as KurboRect};
use servo_style::Atom;
use servo_style::values::computed::Display as StyloDisplay;
use slotmap::SecondaryMap;
use taffy::{
    AvailableSpace, Cache, DetailedLayoutInfo, Layout, LayoutInput, LayoutOutput, RequestedAxis,
    RunMode, SizingMode,
};
use thin_vec::ThinVec;

use crate::layout::paint_tree::{HoistedPaintChild, StackingContext};
use crate::layout::table::TableContext;
use crate::node::{
    DEFAULT_LAYOUT_DATA, ImageData, ImageResourceData, LayoutData, ListItemLayout, RasterImageData,
    TextInputData, TextLayout,
};
use crate::{Point, StyleTable};
use dom::tree::{NodeKey, NodeTree, to_id, to_key};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum SpaceKey {
    Definite(u32),
    MinContent,
    MaxContent,
}

impl From<AvailableSpace> for SpaceKey {
    fn from(space: AvailableSpace) -> Self {
        match space {
            AvailableSpace::Definite(v) => Self::Definite(v.to_bits()),
            AvailableSpace::MinContent => Self::MinContent,
            AvailableSpace::MaxContent => Self::MaxContent,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FcConstraintKey {
    known_width: Option<u32>,
    known_height: Option<u32>,
    known_definite_width: bool,
    known_definite_height: bool,
    parent_width: Option<u32>,
    parent_height: Option<u32>,
    available_width: SpaceKey,
    available_height: SpaceKey,
    vertical_margins_collapsible: (bool, bool),
    run_mode: u8,
    sizing_mode: u8,
    axis: u8,
}

impl FcConstraintKey {
    pub fn from_input(input: &LayoutInput) -> Self {
        Self {
            known_width: input.known_dimensions.width.map(f32::to_bits),
            known_height: input.known_dimensions.height.map(f32::to_bits),
            known_definite_width: input.known_dimensions_are_definite.width,
            known_definite_height: input.known_dimensions_are_definite.height,
            parent_width: input.parent_size.width.map(f32::to_bits),
            parent_height: input.parent_size.height.map(f32::to_bits),
            available_width: SpaceKey::from(input.available_space.width),
            available_height: SpaceKey::from(input.available_space.height),
            vertical_margins_collapsible: (
                input.vertical_margins_are_collapsible.start,
                input.vertical_margins_are_collapsible.end,
            ),
            run_mode: match input.run_mode {
                RunMode::PerformLayout => 0,
                RunMode::ComputeSize => 1,
                RunMode::PerformHiddenLayout => 2,
            },
            sizing_mode: match input.sizing_mode {
                SizingMode::ContentSize => 0,
                SizingMode::InherentSize => 1,
            },
            axis: match input.axis {
                RequestedAxis::Horizontal => 0,
                RequestedAxis::Vertical => 1,
                RequestedAxis::Both => 2,
            },
        }
    }
}

#[derive(Default)]
pub struct FcSubtreeCache {
    entries: HashMap<(NodeKey, FcConstraintKey), LayoutOutput>,
}

impl FcSubtreeCache {
    #[must_use]
    pub fn get(&self, id: NodeId, input: &LayoutInput) -> Option<LayoutOutput> {
        self.entries
            .get(&(to_key(id), FcConstraintKey::from_input(input)))
            .cloned()
    }

    pub fn insert(&mut self, id: NodeId, input: &LayoutInput, output: LayoutOutput) {
        self.entries
            .insert((to_key(id), FcConstraintKey::from_input(input)), output);
    }

    pub fn invalidate_node(&mut self, id: NodeId) {
        let target = to_key(id);
        self.entries.retain(|(key, _), _| *key != target);
    }

    pub fn clear(&mut self) {
        self.entries.clear();
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

pub struct BoxSlot {
    pub layout_parent: Option<NodeId>,
    pub layout_children: Option<ThinVec<NodeId>>,
    pub hoisted_children: ThinVec<NodeId>,
    pub oof_containing_block: Option<NodeId>,
    pub anonymous_blocks: ThinVec<NodeId>,
    pub paint_children: Option<ThinVec<NodeId>>,
    pub stacking_context: Option<Box<StackingContext>>,
    pub sc_contribution_cache: ThinVec<HoistedPaintChild>,
    pub layout_data: Option<Box<LayoutData>>,
    pub inline_layout_data: Option<Box<TextLayout>>,
    pub list_item_data: Option<Box<ListItemLayout>>,
    pub table_root: Option<Arc<TableContext>>,
    pub transform: Option<Box<Affine>>,
    pub detailed_layout_info: DetailedLayoutInfo<Atom>,
    pub display_constructed_as: StyloDisplay,
}

impl Default for BoxSlot {
    fn default() -> Self {
        Self {
            layout_parent: None,
            layout_children: None,
            hoisted_children: ThinVec::new(),
            oof_containing_block: None,
            anonymous_blocks: ThinVec::new(),
            paint_children: None,
            stacking_context: None,
            sc_contribution_cache: ThinVec::new(),
            layout_data: None,
            inline_layout_data: None,
            list_item_data: None,
            table_root: None,
            transform: None,
            detailed_layout_info: DetailedLayoutInfo::None,
            display_constructed_as: StyloDisplay::Block,
        }
    }
}

static DEFAULT_DETAILED_LAYOUT_INFO: DetailedLayoutInfo<Atom> = DetailedLayoutInfo::None;

#[derive(Default)]
pub struct StyleImageLayers {
    pub background: ThinVec<Option<ImageResourceData>>,
    pub mask: ThinVec<Option<ImageResourceData>>,
    pub content: ThinVec<Option<ImageResourceData>>,
}

#[derive(Default)]
pub struct StyleImageTable {
    layers: SecondaryMap<NodeKey, StyleImageLayers>,
}

impl StyleImageTable {
    pub fn remove(&mut self, id: NodeId) {
        self.layers.remove(to_key(id));
    }

    pub fn clear(&mut self) {
        self.layers.clear();
    }

    #[inline]
    pub fn get_mut(&mut self, id: NodeId) -> Option<&mut StyleImageLayers> {
        self.layers.get_mut(to_key(id))
    }

    fn ensure(&mut self, id: NodeId) -> &mut StyleImageLayers {
        let key = to_key(id);
        if !self.layers.contains_key(key) {
            self.layers.insert(key, StyleImageLayers::default());
        }
        &mut self.layers[key]
    }

    #[inline]
    pub fn background_images(&self, id: NodeId) -> &[Option<ImageResourceData>] {
        self.layers
            .get(to_key(id))
            .map_or(&[], |layers| layers.background.as_slice())
    }

    #[inline]
    pub fn background_images_mut(&mut self, id: NodeId) -> &mut ThinVec<Option<ImageResourceData>> {
        &mut self.ensure(id).background
    }

    #[inline]
    pub fn mask_images(&self, id: NodeId) -> &[Option<ImageResourceData>] {
        self.layers
            .get(to_key(id))
            .map_or(&[], |layers| layers.mask.as_slice())
    }

    #[inline]
    pub fn mask_images_mut(&mut self, id: NodeId) -> &mut ThinVec<Option<ImageResourceData>> {
        &mut self.ensure(id).mask
    }

    #[inline]
    pub fn content_images(&self, id: NodeId) -> &[Option<ImageResourceData>] {
        self.layers
            .get(to_key(id))
            .map_or(&[], |layers| layers.content.as_slice())
    }

    #[inline]
    pub fn content_images_mut(&mut self, id: NodeId) -> &mut ThinVec<Option<ImageResourceData>> {
        &mut self.ensure(id).content
    }
}

#[derive(Default)]
pub struct LayoutTable {
    slots: SecondaryMap<NodeKey, BoxSlot>,
    scroll_offsets: SecondaryMap<NodeKey, Point<f64>>,
    images: SecondaryMap<NodeKey, Box<ImageData>>,
    text_inputs: SecondaryMap<NodeKey, Box<TextInputData>>,
    style_images: StyleImageTable,
    fc_cache: FcSubtreeCache,
}

impl LayoutTable {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.slots.is_empty() && self.images.is_empty() && self.text_inputs.is_empty()
    }

    #[must_use]
    pub fn contains_key(&self, id: NodeId) -> bool {
        self.slots.contains_key(to_key(id))
    }

    #[inline]
    #[must_use]
    pub fn get(&self, id: NodeId) -> Option<&BoxSlot> {
        self.slots.get(to_key(id))
    }

    #[inline]
    pub fn get_mut(&mut self, id: NodeId) -> Option<&mut BoxSlot> {
        self.slots.get_mut(to_key(id))
    }

    #[inline]
    pub fn ensure(&mut self, id: NodeId) -> &mut BoxSlot {
        let key = to_key(id);
        if !self.slots.contains_key(key) {
            self.slots.insert(key, BoxSlot::default());
        }
        &mut self.slots[key]
    }

    pub fn remove(&mut self, id: NodeId) -> Option<BoxSlot> {
        let key = to_key(id);
        self.scroll_offsets.remove(key);
        self.images.remove(key);
        self.text_inputs.remove(key);
        self.style_images.remove(id);
        self.fc_cache.invalidate_node(id);
        self.slots.remove(key)
    }

    pub fn clear(&mut self) {
        self.slots.clear();
        self.scroll_offsets.clear();
        self.images.clear();
        self.text_inputs.clear();
        self.style_images.clear();
        self.fc_cache.clear();
    }

    #[inline]
    #[must_use]
    pub fn style_images(&self) -> &StyleImageTable {
        &self.style_images
    }

    #[inline]
    pub fn style_images_mut(&mut self) -> &mut StyleImageTable {
        &mut self.style_images
    }

    #[inline]
    #[must_use]
    pub fn background_images(&self, id: NodeId) -> &[Option<ImageResourceData>] {
        self.style_images.background_images(id)
    }

    #[inline]
    pub fn background_images_mut(&mut self, id: NodeId) -> &mut ThinVec<Option<ImageResourceData>> {
        self.style_images.background_images_mut(id)
    }

    #[inline]
    #[must_use]
    pub fn mask_images(&self, id: NodeId) -> &[Option<ImageResourceData>] {
        self.style_images.mask_images(id)
    }

    #[inline]
    pub fn mask_images_mut(&mut self, id: NodeId) -> &mut ThinVec<Option<ImageResourceData>> {
        self.style_images.mask_images_mut(id)
    }

    #[inline]
    #[must_use]
    pub fn content_images(&self, id: NodeId) -> &[Option<ImageResourceData>] {
        self.style_images.content_images(id)
    }

    #[inline]
    pub fn content_images_mut(&mut self, id: NodeId) -> &mut ThinVec<Option<ImageResourceData>> {
        self.style_images.content_images_mut(id)
    }

    #[inline]
    pub fn image_data(&self, id: NodeId) -> Option<&ImageData> {
        self.images.get(to_key(id)).map(Box::as_ref)
    }

    #[inline]
    pub fn image_data_mut(&mut self, id: NodeId) -> Option<&mut ImageData> {
        self.images.get_mut(to_key(id)).map(Box::as_mut)
    }

    #[inline]
    #[must_use]
    pub fn raster_image_data(&self, id: NodeId) -> Option<&RasterImageData> {
        match self.image_data(id)? {
            ImageData::Raster(data) => Some(data),
            _ => None,
        }
    }

    #[inline]
    #[must_use]
    pub fn svg_data(&self, id: NodeId) -> Option<&usvg::Tree> {
        match self.image_data(id)? {
            ImageData::Svg(data) => Some(&data.tree),
            _ => None,
        }
    }

    pub fn set_image_data(&mut self, id: NodeId, image: ImageData) {
        self.images.insert(to_key(id), Box::new(image));
    }

    pub fn clear_image_data(&mut self, id: NodeId) -> bool {
        self.images.remove(to_key(id)).is_some()
    }

    #[inline]
    pub fn text_input_data(&self, id: NodeId) -> Option<&TextInputData> {
        self.text_inputs.get(to_key(id)).map(Box::as_ref)
    }

    #[inline]
    pub fn text_input_data_mut(&mut self, id: NodeId) -> Option<&mut TextInputData> {
        self.text_inputs.get_mut(to_key(id)).map(Box::as_mut)
    }

    pub fn set_text_input_data(&mut self, id: NodeId, data: TextInputData) {
        self.text_inputs.insert(to_key(id), Box::new(data));
    }

    pub fn clear_text_input_data(&mut self, id: NodeId) -> bool {
        self.text_inputs.remove(to_key(id)).is_some()
    }

    pub fn text_inputs_mut(&mut self) -> impl Iterator<Item = (NodeId, &mut TextInputData)> {
        self.text_inputs
            .iter_mut()
            .map(|(key, data)| (to_id(key), data.as_mut()))
    }

    pub fn iter(&self) -> impl Iterator<Item = (NodeId, &BoxSlot)> {
        self.slots.iter().map(|(key, slot)| (to_id(key), slot))
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = (NodeId, &mut BoxSlot)> {
        self.slots.iter_mut().map(|(key, slot)| (to_id(key), slot))
    }

    #[must_use]
    pub fn fc_cache(&self) -> &FcSubtreeCache {
        &self.fc_cache
    }

    pub fn fc_cache_mut(&mut self) -> &mut FcSubtreeCache {
        &mut self.fc_cache
    }

    #[inline]
    #[must_use]
    pub fn layout_parent(&self, id: NodeId) -> Option<NodeId> {
        self.get(id).and_then(|slot| slot.layout_parent)
    }

    #[inline]
    pub fn set_layout_parent(&mut self, id: NodeId, parent: Option<NodeId>) {
        if parent.is_some() {
            self.ensure(id).layout_parent = parent;
        } else if let Some(slot) = self.get_mut(id) {
            slot.layout_parent = None;
        }
    }

    #[inline]
    #[must_use]
    pub fn layout_children(&self, id: NodeId) -> Option<&[NodeId]> {
        self.get(id)
            .and_then(|slot| slot.layout_children.as_deref())
    }

    #[inline]
    pub fn set_layout_children(&mut self, id: NodeId, children: Option<ThinVec<NodeId>>) {
        if children.is_some() {
            self.ensure(id).layout_children = children;
        } else if let Some(slot) = self.get_mut(id) {
            slot.layout_children = None;
        }
    }

    #[inline]
    pub fn take_layout_children(&mut self, id: NodeId) -> Option<ThinVec<NodeId>> {
        self.get_mut(id)
            .and_then(|slot| slot.layout_children.take())
    }

    #[inline]
    #[must_use]
    pub fn hoisted_children(&self, id: NodeId) -> &[NodeId] {
        self.get(id)
            .map_or(&[], |slot| slot.hoisted_children.as_slice())
    }

    #[inline]
    pub fn hoisted_children_mut(&mut self, id: NodeId) -> &mut ThinVec<NodeId> {
        &mut self.ensure(id).hoisted_children
    }

    #[inline]
    pub fn take_hoisted_children(&mut self, id: NodeId) -> ThinVec<NodeId> {
        self.get_mut(id).map_or_else(ThinVec::new, |slot| {
            std::mem::take(&mut slot.hoisted_children)
        })
    }

    #[inline]
    pub fn set_hoisted_children(&mut self, id: NodeId, children: ThinVec<NodeId>) {
        if !children.is_empty() {
            self.ensure(id).hoisted_children = children;
        } else if let Some(slot) = self.get_mut(id) {
            slot.hoisted_children = children;
        }
    }

    #[inline]
    #[must_use]
    pub fn oof_containing_block(&self, id: NodeId) -> Option<NodeId> {
        self.get(id).and_then(|slot| slot.oof_containing_block)
    }

    #[inline]
    pub fn set_oof_containing_block(&mut self, id: NodeId, cb: Option<NodeId>) {
        if cb.is_some() {
            self.ensure(id).oof_containing_block = cb;
        } else if let Some(slot) = self.get_mut(id) {
            slot.oof_containing_block = None;
        }
    }

    #[inline]
    #[must_use]
    pub fn containing_block(&self, id: NodeId) -> Option<NodeId> {
        self.get(id)
            .and_then(|slot| slot.oof_containing_block.or(slot.layout_parent))
    }

    #[inline]
    #[must_use]
    pub fn anonymous_blocks(&self, id: NodeId) -> &[NodeId] {
        self.get(id)
            .map_or(&[], |slot| slot.anonymous_blocks.as_slice())
    }

    #[inline]
    pub fn anonymous_blocks_mut(&mut self, id: NodeId) -> &mut ThinVec<NodeId> {
        &mut self.ensure(id).anonymous_blocks
    }

    #[inline]
    pub fn take_anonymous_blocks(&mut self, id: NodeId) -> ThinVec<NodeId> {
        self.get_mut(id).map_or_else(ThinVec::new, |slot| {
            std::mem::take(&mut slot.anonymous_blocks)
        })
    }

    #[inline]
    pub fn set_anonymous_blocks(&mut self, id: NodeId, blocks: ThinVec<NodeId>) {
        if !blocks.is_empty() {
            self.ensure(id).anonymous_blocks = blocks;
        } else if let Some(slot) = self.get_mut(id) {
            slot.anonymous_blocks = blocks;
        }
    }

    #[inline]
    #[must_use]
    pub fn paint_children(&self, id: NodeId) -> Option<&[NodeId]> {
        self.get(id).and_then(|slot| slot.paint_children.as_deref())
    }

    #[inline]
    pub fn set_paint_children(&mut self, id: NodeId, children: Option<ThinVec<NodeId>>) {
        if children.is_some() {
            self.ensure(id).paint_children = children;
        } else if let Some(slot) = self.get_mut(id) {
            slot.paint_children = None;
        }
    }

    #[inline]
    #[must_use]
    pub fn stacking_context(&self, id: NodeId) -> Option<&StackingContext> {
        self.get(id)
            .and_then(|slot| slot.stacking_context.as_deref())
    }

    #[inline]
    pub fn set_stacking_context(&mut self, id: NodeId, sc: Option<Box<StackingContext>>) {
        if sc.is_some() {
            self.ensure(id).stacking_context = sc;
        } else if let Some(slot) = self.get_mut(id) {
            slot.stacking_context = None;
        }
    }

    #[inline]
    #[must_use]
    pub fn sc_contribution_cache(&self, id: NodeId) -> &[HoistedPaintChild] {
        self.get(id)
            .map_or(&[], |slot| slot.sc_contribution_cache.as_slice())
    }

    #[inline]
    pub fn set_sc_contribution_cache(&mut self, id: NodeId, cache: ThinVec<HoistedPaintChild>) {
        if !cache.is_empty() {
            self.ensure(id).sc_contribution_cache = cache;
        } else if let Some(slot) = self.get_mut(id) {
            slot.sc_contribution_cache = cache;
        }
    }

    #[inline]
    #[must_use]
    pub fn try_layout_data(&self, id: NodeId) -> Option<&LayoutData> {
        self.get(id).and_then(|slot| slot.layout_data.as_deref())
    }

    #[inline]
    #[must_use]
    pub fn layout_data(&self, id: NodeId) -> &LayoutData {
        self.try_layout_data(id).unwrap_or(&DEFAULT_LAYOUT_DATA)
    }

    #[inline]
    pub fn layout_data_mut(&mut self, id: NodeId) -> &mut LayoutData {
        self.ensure(id).layout_data.get_or_insert_default()
    }

    #[inline]
    pub fn cache_mut(&mut self, id: NodeId) -> &mut Cache {
        &mut self.layout_data_mut(id).cache
    }

    #[inline]
    pub fn clear_layout_cache(&mut self, id: NodeId) {
        self.fc_cache.invalidate_node(id);
        if let Some(data) = self
            .get_mut(id)
            .and_then(|slot| slot.layout_data.as_deref_mut())
        {
            data.cache.clear();
        }
    }

    pub fn invalidate_layout_cache(&mut self, id: NodeId) {
        self.clear_layout_cache(id);
        if let Some(inline_layout) = self.inline_layout_data_mut(id) {
            inline_layout.content_widths = None;
        }
    }

    #[inline]
    #[must_use]
    pub fn unrounded_layout(&self, id: NodeId) -> &Layout {
        &self.layout_data(id).unrounded_layout
    }

    #[inline]
    pub fn unrounded_layout_mut(&mut self, id: NodeId) -> &mut Layout {
        &mut self.layout_data_mut(id).unrounded_layout
    }

    #[inline]
    #[must_use]
    pub fn final_layout(&self, id: NodeId) -> &Layout {
        &self.layout_data(id).final_layout
    }

    #[inline]
    pub fn final_layout_mut(&mut self, id: NodeId) -> &mut Layout {
        &mut self.layout_data_mut(id).final_layout
    }

    #[inline]
    #[must_use]
    pub fn scrollable_overflow(&self, id: NodeId) -> &KurboRect {
        &self.layout_data(id).scrollable_overflow
    }

    #[inline]
    pub fn scrollable_overflow_mut(&mut self, id: NodeId) -> &mut KurboRect {
        &mut self.layout_data_mut(id).scrollable_overflow
    }

    #[inline]
    #[must_use]
    pub fn scroll_offset(&self, id: NodeId) -> Point<f64> {
        self.scroll_offsets
            .get(to_key(id))
            .copied()
            .unwrap_or(Point::ZERO)
    }

    #[inline]
    pub fn set_scroll_offset(&mut self, id: NodeId, offset: Point<f64>) {
        let key = to_key(id);
        if offset == Point::ZERO {
            self.scroll_offsets.remove(key);
        } else {
            self.scroll_offsets.insert(key, offset);
        }
    }

    #[inline]
    #[must_use]
    pub fn inline_layout_data(&self, id: NodeId) -> Option<&TextLayout> {
        self.get(id)
            .and_then(|slot| slot.inline_layout_data.as_deref())
    }

    #[inline]
    pub fn inline_layout_data_mut(&mut self, id: NodeId) -> Option<&mut TextLayout> {
        self.get_mut(id)
            .and_then(|slot| slot.inline_layout_data.as_deref_mut())
    }

    #[inline]
    pub fn set_inline_layout_data(&mut self, id: NodeId, layout: Option<Box<TextLayout>>) {
        if layout.is_some() {
            self.ensure(id).inline_layout_data = layout;
        } else if let Some(slot) = self.get_mut(id) {
            slot.inline_layout_data = None;
        }
    }

    #[inline]
    pub fn take_inline_layout_data(&mut self, id: NodeId) -> Option<Box<TextLayout>> {
        self.get_mut(id)
            .and_then(|slot| slot.inline_layout_data.take())
    }

    #[inline]
    #[must_use]
    pub fn list_item_data(&self, id: NodeId) -> Option<&ListItemLayout> {
        self.get(id).and_then(|slot| slot.list_item_data.as_deref())
    }

    #[inline]
    pub fn list_item_data_mut(&mut self, id: NodeId) -> Option<&mut ListItemLayout> {
        self.get_mut(id)
            .and_then(|slot| slot.list_item_data.as_deref_mut())
    }

    #[inline]
    pub fn set_list_item_data(&mut self, id: NodeId, data: Option<Box<ListItemLayout>>) {
        if data.is_some() {
            self.ensure(id).list_item_data = data;
        } else if let Some(slot) = self.get_mut(id) {
            slot.list_item_data = None;
        }
    }

    #[inline]
    #[must_use]
    pub fn table_root(&self, id: NodeId) -> Option<&Arc<TableContext>> {
        self.get(id).and_then(|slot| slot.table_root.as_ref())
    }

    #[inline]
    pub fn set_table_root(&mut self, id: NodeId, table: Option<Arc<TableContext>>) {
        if table.is_some() {
            self.ensure(id).table_root = table;
        } else if let Some(slot) = self.get_mut(id) {
            slot.table_root = None;
        }
    }

    #[inline]
    #[must_use]
    pub fn transform(&self, id: NodeId) -> Option<&Affine> {
        self.get(id).and_then(|slot| slot.transform.as_deref())
    }

    #[inline]
    pub fn set_transform(&mut self, id: NodeId, transform: Option<Box<Affine>>) {
        if transform.is_some() {
            self.ensure(id).transform = transform;
        } else if let Some(slot) = self.get_mut(id) {
            slot.transform = None;
        }
    }

    #[inline]
    #[must_use]
    pub fn detailed_layout_info(&self, id: NodeId) -> &DetailedLayoutInfo<Atom> {
        self.get(id).map_or(&DEFAULT_DETAILED_LAYOUT_INFO, |slot| {
            &slot.detailed_layout_info
        })
    }

    #[inline]
    pub fn set_detailed_layout_info(&mut self, id: NodeId, info: DetailedLayoutInfo<Atom>) {
        if !matches!(info, DetailedLayoutInfo::None) {
            self.ensure(id).detailed_layout_info = info;
        } else if let Some(slot) = self.get_mut(id) {
            slot.detailed_layout_info = info;
        }
    }

    #[inline]
    #[must_use]
    pub fn display_constructed_as(&self, id: NodeId) -> StyloDisplay {
        self.get(id)
            .map_or(StyloDisplay::Block, |slot| slot.display_constructed_as)
    }

    #[inline]
    pub fn set_display_constructed_as(&mut self, id: NodeId, display: StyloDisplay) {
        self.ensure(id).display_constructed_as = display;
    }

    #[must_use]
    pub fn table_wrapper(&self, id: NodeId) -> Option<(taffy::Point<f32>, taffy::Size<f32>)> {
        let table = self.table_root(id)?;
        if table.captions.is_empty() {
            return None;
        }
        let grid = *table.grid_layout.borrow();
        let size = *table.wrapper_size.borrow();
        Some((grid?.location, size?))
    }

    pub fn clear_hoisted_children(&mut self, containing_block: NodeId) {
        let hoisted = self.take_hoisted_children(containing_block);
        for child_id in hoisted {
            if self.oof_containing_block(child_id) == Some(containing_block) {
                self.set_oof_containing_block(child_id, None);
            }
        }
    }

    pub fn clear_subtree_hoisted_children(
        &mut self,
        tree: &NodeTree,
        styles: &StyleTable,
        node_id: NodeId,
    ) {
        let Some(node) = tree.get(node_id) else {
            return;
        };
        self.clear_hoisted_children(node_id);
        let anonymous_blocks: ThinVec<NodeId> =
            self.anonymous_blocks(node_id).iter().copied().collect();
        for child in anonymous_blocks {
            self.clear_subtree_hoisted_children(tree, styles, child);
        }
        if !node.is_anonymous() {
            let children: ThinVec<NodeId> = node
                .children_iter(tree)
                .chain(styles.before(node_id))
                .chain(styles.after(node_id))
                .collect();
            for child in children {
                self.clear_subtree_hoisted_children(tree, styles, child);
            }
        }
    }
}
