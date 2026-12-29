use crate::LayoutNodeExt;
use std::ops::Range;

use crate::stylo_taffy::CopyStyleGetters;
use crate::stylo_taffy::WritingModeExt;
use dom::HitResult;
use dom::NodeId;
use kurbo::{Affine, Rect as KurboRect};
use servo_style::computed_values::pointer_events::T as PointerEvents;
use servo_style::computed_values::visibility::T as Visibility;
use servo_style::properties::ComputedValues;
use servo_style::properties::generated::longhands::position::computed_value::T as Position;
use servo_style::servo_arc::Arc as ServoArc;
use taffy::prelude::Layout;

use crate::layout::overflow_clip::OverflowClip;
use crate::layout::paint_tree::{
    HoistFrame, HoistedClip, hoisted_child_clips, hoisted_child_position, union,
};
use crate::node::HitCollector;
use crate::{LayoutTable, Point, StyleTable};
use dom::{NodeMap, NodeTree};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct FragmentId(pub u32);

#[derive(Clone, Copy, Debug)]
pub struct FragmentHoistedChild {
    pub fragment_id: FragmentId,
    pub node_id: NodeId,
    pub z_index: i32,
    pub position: taffy::Point<f32>,
    clips: std::range::Range<u32>,
}

#[derive(Clone, Copy, Debug)]
pub struct FragmentPaintChild {
    pub fragment_id: FragmentId,
    pub node_id: NodeId,
    pub lifted_offset: Option<taffy::Point<f32>>,
    pub is_root_fixed: bool,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "CSS layout/paint state flags"
)]
pub struct Fragment {
    pub id: FragmentId,
    pub node_id: NodeId,
    pub parent: Option<FragmentId>,
    pub final_layout: Layout,
    pub scrollable_overflow: KurboRect,
    pub scroll_offset: Point<f64>,
    pub transform: Option<Affine>,
    pub style: Option<ServoArc<ComputedValues>>,
    pub position: Position,
    pub overflow_clip: OverflowClip,
    pub float_clip: Option<taffy::Rect<f32>>,
    // https://drafts.csswg.org/css-contain-2/#skips-its-contents
    pub skips_contents: bool,
    pub is_out_of_flow: bool,
    pub is_inline_root: bool,
    pub is_table_root: bool,
    pub writing_mode: crate::stylo_taffy::WritingMode,
    pub paint_children: Range<u32>,
    pub neg_z_hoisted: Range<u32>,
    pub pos_z_hoisted: Range<u32>,
    pub hoisted_content_bbox: Option<taffy::Rect<f32>>,
}

// https://drafts.csswg.org/css-ui-4/#pointer-events-control
fn is_hit_testable(style: &ComputedValues) -> bool {
    style.clone_pointer_events() != PointerEvents::None
        && style.clone_visibility() == Visibility::Visible
}

#[derive(Default)]
pub struct FragmentTree {
    root: Option<FragmentId>,
    root_element_id: Option<NodeId>,
    scale: f64,
    viewport_scroll: Point<f64>,
    fragments: Vec<Fragment>,
    by_node: NodeMap<FragmentId>,
    paint_children: Vec<FragmentPaintChild>,
    hoisted_children: Vec<FragmentHoistedChild>,
    hoisted_clips: Vec<HoistedClip>,
}

impl FragmentTree {
    #[must_use]
    pub fn empty() -> Self {
        Self::default()
    }

    #[must_use]
    pub fn build(
        tree: &NodeTree,
        styles: &StyleTable,
        layout: &LayoutTable,
        root_element_id: Option<NodeId>,
        scale: f64,
        viewport_scroll: Point<f64>,
        geometry_generation: u64,
    ) -> Self {
        let mut out = Self {
            root: None,
            root_element_id,
            scale,
            viewport_scroll,
            fragments: Vec::new(),
            by_node: NodeMap::new(),
            paint_children: Vec::new(),
            hoisted_children: Vec::new(),
            hoisted_clips: Vec::new(),
        };
        if let Some(root_id) = root_element_id
            && tree.contains_key(root_id)
        {
            out.root =
                Some(out.build_node(tree, styles, layout, root_id, None, geometry_generation));
        }
        out
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::too_many_lines,
        reason = "CSS layout/paint geometry and multi-branch spec rules"
    )]
    fn build_node(
        &mut self,
        tree: &NodeTree,
        styles: &StyleTable,
        layout: &LayoutTable,
        node_id: NodeId,
        parent: Option<FragmentId>,
        geometry_generation: u64,
    ) -> FragmentId {
        let id = FragmentId(self.fragments.len() as u32);
        let node = &tree[node_id];
        let layout_data = layout.layout_data(node_id);
        let style = styles.primary_styles(node_id).map(|s| ServoArc::clone(&s));
        let position = style
            .as_ref()
            .map_or(Position::Static, |s| s.clone_position());
        let hoist_frame = HoistFrame {
            stacking_context: node_id,
            viewport_scroll: self.viewport_scroll,
            generation: geometry_generation,
        };
        let overflow_clip = OverflowClip::of(tree, styles, layout, self.root_element_id, node_id);
        let skips_contents = node.skips_contents(styles, layout);
        let hoisted_content_bbox = layout
            .painted_contexts(node_id)
            .filter(|_| !skips_contents)
            .map(|sc| sc.hoisted_content_bbox(tree, styles, layout, hoist_frame, self.scale))
            .reduce(union);

        self.fragments.push(Fragment {
            id,
            node_id,
            parent,
            final_layout: Layout {
                location: layout.painted_location(node_id),
                ..layout_data.final_layout
            },
            scrollable_overflow: layout_data.scrollable_overflow,
            scroll_offset: layout.scroll_offset(node_id),
            transform: layout.transform(node_id).copied(),
            style,
            position,
            overflow_clip,
            float_clip: layout.line_clamp_float_clip(node_id),
            skips_contents,
            is_out_of_flow: styles.is_out_of_flow(node_id),
            is_inline_root: node.flags.is_inline_root(),
            is_table_root: node.flags.is_table_root(),
            writing_mode: layout_data.writing_mode,
            paint_children: 0..0,
            neg_z_hoisted: 0..0,
            pos_z_hoisted: 0..0,
            hoisted_content_bbox,
        });
        self.by_node.insert(node_id, id);
        if skips_contents {
            return id;
        }

        let mut neg_z = Vec::new();
        let mut pos_z = Vec::new();
        for sc in layout.painted_contexts(node_id) {
            for hoisted in sc.neg_z_hoisted_children() {
                if !tree.contains_key(hoisted.node_id) {
                    continue;
                }
                let child_frag = self.build_node(
                    tree,
                    styles,
                    layout,
                    hoisted.node_id,
                    Some(id),
                    geometry_generation,
                );
                let pos = hoisted.position(tree, styles, layout, hoist_frame);
                neg_z.push(FragmentHoistedChild {
                    fragment_id: child_frag,
                    node_id: hoisted.node_id,
                    z_index: hoisted.z_index,
                    position: pos,
                    clips: self.add_hoisted_clips(tree, styles, layout, node_id, hoisted.node_id),
                });
            }
        }

        let mut paint_entries = Vec::new();
        let is_root = Some(node_id) == self.root_element_id;
        if let Some(children) = layout.paint_children(node_id) {
            for &child_id in children {
                if !tree.contains_key(child_id) {
                    continue;
                }
                let child_frag = self.build_node(
                    tree,
                    styles,
                    layout,
                    child_id,
                    Some(id),
                    geometry_generation,
                );
                let child_pos = self.fragments[child_frag.0 as usize].position;
                let is_root_fixed = is_root && child_pos == Position::Fixed;
                let lifted_offset = if child_pos.is_absolutely_positioned() {
                    None
                } else {
                    match layout.containing_block(child_id) {
                        Some(cb) if cb == node_id => None,
                        None => None,
                        Some(_) => Some(hoisted_child_position(
                            tree,
                            styles,
                            layout,
                            node_id,
                            child_id,
                            self.viewport_scroll,
                        )),
                    }
                };
                paint_entries.push(FragmentPaintChild {
                    fragment_id: child_frag,
                    node_id: child_id,
                    lifted_offset,
                    is_root_fixed,
                });
            }
        }

        for sc in layout.painted_contexts(node_id) {
            for hoisted in sc.pos_z_hoisted_children() {
                if !tree.contains_key(hoisted.node_id) {
                    continue;
                }
                let child_frag = self.build_node(
                    tree,
                    styles,
                    layout,
                    hoisted.node_id,
                    Some(id),
                    geometry_generation,
                );
                let pos = hoisted.position(tree, styles, layout, hoist_frame);
                pos_z.push(FragmentHoistedChild {
                    fragment_id: child_frag,
                    node_id: hoisted.node_id,
                    z_index: hoisted.z_index,
                    position: pos,
                    clips: self.add_hoisted_clips(tree, styles, layout, node_id, hoisted.node_id),
                });
            }
        }

        let neg_start = self.hoisted_children.len() as u32;
        self.hoisted_children.extend(neg_z);
        let neg_end = self.hoisted_children.len() as u32;

        let pos_start = self.hoisted_children.len() as u32;
        self.hoisted_children.extend(pos_z);
        let pos_end = self.hoisted_children.len() as u32;

        let paint_start = self.paint_children.len() as u32;
        self.paint_children.extend(paint_entries);
        let paint_end = self.paint_children.len() as u32;

        let frag = &mut self.fragments[id.0 as usize];
        frag.neg_z_hoisted = neg_start..neg_end;
        frag.pos_z_hoisted = pos_start..pos_end;
        frag.paint_children = paint_start..paint_end;
        id
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    fn add_hoisted_clips(
        &mut self,
        tree: &NodeTree,
        styles: &StyleTable,
        layout: &LayoutTable,
        stacking_context: NodeId,
        child: NodeId,
    ) -> std::range::Range<u32> {
        let start = self.hoisted_clips.len() as u32;
        self.hoisted_clips.extend(hoisted_child_clips(
            tree,
            styles,
            layout,
            self.root_element_id,
            stacking_context,
            child,
        ));
        (start..self.hoisted_clips.len() as u32).into()
    }

    #[must_use]
    pub fn hoisted_clips(&self, child: &FragmentHoistedChild) -> &[HoistedClip] {
        &self.hoisted_clips[child.clips.start as usize..child.clips.end as usize]
    }

    fn is_clipped_from_hoisted(&self, child: &FragmentHoistedChild, x: f32, y: f32) -> bool {
        self.hoisted_clips(child).iter().any(|clip| {
            self.fragment_id_for_node(clip.node_id).is_some_and(|id| {
                let fragment = self.get(id);
                !fragment.overflow_clip.contains(
                    &fragment.final_layout,
                    x - clip.position.x,
                    y - clip.position.y,
                )
            })
        })
    }

    #[inline]
    #[must_use]
    pub fn root(&self) -> Option<FragmentId> {
        self.root
    }

    #[inline]
    #[must_use]
    pub fn root_element_id(&self) -> Option<NodeId> {
        self.root_element_id
    }

    #[inline]
    #[must_use]
    pub fn scale(&self) -> f64 {
        self.scale
    }

    #[inline]
    #[must_use]
    pub fn viewport_scroll(&self) -> Point<f64> {
        self.viewport_scroll
    }

    #[inline]
    #[must_use]
    pub fn len(&self) -> usize {
        self.fragments.len()
    }

    #[inline]
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.fragments.is_empty()
    }

    #[inline]
    #[must_use]
    pub fn get(&self, id: FragmentId) -> &Fragment {
        &self.fragments[id.0 as usize]
    }

    #[inline]
    #[must_use]
    pub fn fragment_id_for_node(&self, id: NodeId) -> Option<FragmentId> {
        self.by_node.get(id).copied()
    }

    #[inline]
    #[must_use]
    pub fn fragment_for_node(&self, id: NodeId) -> Option<&Fragment> {
        self.fragment_id_for_node(id).map(|fid| self.get(fid))
    }

    #[inline]
    #[must_use]
    pub fn paint_children(&self, frag: &Fragment) -> &[FragmentPaintChild] {
        &self.paint_children[frag.paint_children.start as usize..frag.paint_children.end as usize]
    }

    #[inline]
    #[must_use]
    pub fn neg_z_hoisted(&self, frag: &Fragment) -> &[FragmentHoistedChild] {
        &self.hoisted_children[frag.neg_z_hoisted.start as usize..frag.neg_z_hoisted.end as usize]
    }

    #[inline]
    #[must_use]
    pub fn pos_z_hoisted(&self, frag: &Fragment) -> &[FragmentHoistedChild] {
        &self.hoisted_children[frag.pos_z_hoisted.start as usize..frag.pos_z_hoisted.end as usize]
    }

    #[must_use]
    pub fn hit(
        &self,
        tree: &NodeTree,
        styles: &StyleTable,
        layout: &LayoutTable,
        x: f32,
        y: f32,
    ) -> Option<HitResult> {
        let root = self.root?;
        let mut collector = HitCollector::first();
        self.hit_inner(
            tree,
            styles,
            layout,
            root,
            taffy::Point { x, y },
            &mut collector,
        );
        collector.into_hits().pop()
    }

    #[expect(
        clippy::cast_possible_truncation,
        clippy::too_many_lines,
        reason = "CSS layout/paint geometry and multi-branch spec rules"
    )]
    pub(crate) fn hit_inner(
        &self,
        tree: &NodeTree,
        styles: &StyleTable,
        layout: &LayoutTable,
        frag_id: FragmentId,
        point: taffy::Point<f32>,
        collector: &mut HitCollector,
    ) {
        let (x, y) = (point.x, point.y);
        let frag = self.get(frag_id);
        let Some(node) = tree.get(frag.node_id) else {
            return;
        };

        if frag
            .float_clip
            .is_some_and(|clip| x < clip.left || x > clip.right || y < clip.top || y > clip.bottom)
        {
            return;
        }

        let receives_pointer_events = frag.style.as_deref().is_none_or(is_hit_testable);

        let scale = self.scale;
        let mut x = x - frag.final_layout.location.x;
        let mut y = y - frag.final_layout.location.y;

        if let Some(t) = frag.transform.as_ref() {
            let p = t.inverse() * kurbo::Point::new(f64::from(x) * scale, f64::from(y) * scale);
            if !p.is_finite() {
                return;
            }
            x = (p.x / scale) as f32;
            y = (p.y / scale) as f32;
        }
        x += frag.scroll_offset.x as f32;
        y += frag.scroll_offset.y as f32;

        let size = frag.final_layout.size;
        let matches_self = !(x < frag.scroll_offset.x as f32
            || x >= size.width + frag.scroll_offset.x as f32
            || y < frag.scroll_offset.y as f32
            || y >= size.height + frag.scroll_offset.y as f32);

        let layout_box = &frag.final_layout;
        let overflow_rect = layout_box.scrollable_overflow_rect;
        let is_rtl = frag.style.as_deref().is_some_and(|style| {
            style.clone_direction() == servo_style::computed_values::direction::T::Rtl
        });
        let (gutter_left, gutter_top) = (is_rtl, false);
        let (gutter_left, gutter_top) = {
            let wm = frag.writing_mode;
            if wm.swaps_axes() {
                (wm.block_left_is_end(), wm.direction().is_rtl())
            } else {
                (gutter_left, gutter_top)
            }
        };
        let client_x = layout_box.border.left
            + if gutter_left {
                layout_box.scrollbar_size.width
            } else {
                0.0
            };
        let client_y = layout_box.border.top
            + if gutter_top {
                layout_box.scrollbar_size.height
            } else {
                0.0
            };
        let matches_content = !(x < overflow_rect.left() + client_x
            || x > overflow_rect.right() + client_x
            || y < overflow_rect.top() + client_y
            || y > overflow_rect.bottom() + client_y);

        let matches_hoisted_content = frag.hoisted_content_bbox.is_some_and(|bbox| {
            x >= bbox.left && x <= bbox.right && y >= bbox.top && y <= bbox.bottom
        });

        let overflow = frag.scrollable_overflow;
        let matches_overflow = x >= (overflow.x0 / scale) as f32
            && x <= (overflow.x1 / scale) as f32
            && y >= (overflow.y0 / scale) as f32
            && y <= (overflow.y1 / scale) as f32;

        let is_root_element = Some(frag.node_id) == self.root_element_id;

        if !is_root_element
            && !matches_self
            && !matches_content
            && !matches_hoisted_content
            && !matches_overflow
        {
            return;
        }

        let has_area = size.width > 0.0 && size.height > 0.0;
        let content_box_offset = if frag.is_inline_root {
            taffy::Point {
                x: layout_box.padding.left + layout_box.border.left,
                y: layout_box.padding.top + layout_box.border.top,
            }
        } else {
            taffy::Point { x: 0.0, y: 0.0 }
        };

        let is_clipped = !frag.overflow_clip.contains(
            layout_box,
            x - frag.scroll_offset.x as f32,
            y - frag.scroll_offset.y as f32,
        );

        if matches_hoisted_content && !is_clipped {
            for hoisted_child in self.pos_z_hoisted(frag).iter().rev() {
                if self.is_clipped_from_hoisted(hoisted_child, x, y) {
                    continue;
                }
                let child_x = x - hoisted_child.position.x;
                let child_y = y - hoisted_child.position.y;
                self.hit_inner(
                    tree,
                    styles,
                    layout,
                    hoisted_child.fragment_id,
                    taffy::Point {
                        x: child_x,
                        y: child_y,
                    },
                    collector,
                );
                if collector.done() {
                    return;
                }
            }
        }

        let paint_children = if is_clipped {
            &[]
        } else {
            self.paint_children(frag)
        };
        for child in paint_children.iter().rev() {
            let mut child_x = x;
            let mut child_y = y;
            if child.is_root_fixed {
                child_x -= frag.scroll_offset.x as f32;
                child_y -= frag.scroll_offset.y as f32;
                child_x -= self.viewport_scroll.x as f32;
                child_y -= self.viewport_scroll.y as f32;
            } else if let Some(offset) = child.lifted_offset {
                child_x -= offset.x;
                child_y -= offset.y;
            }
            self.hit_inner(
                tree,
                styles,
                layout,
                child.fragment_id,
                taffy::Point {
                    x: child_x,
                    y: child_y,
                },
                collector,
            );
            if collector.done() {
                return;
            }
        }

        if matches_hoisted_content && !is_clipped {
            for hoisted_child in self.neg_z_hoisted(frag).iter().rev() {
                if self.is_clipped_from_hoisted(hoisted_child, x, y) {
                    continue;
                }
                let child_x = x - hoisted_child.position.x;
                let child_y = y - hoisted_child.position.y;
                self.hit_inner(
                    tree,
                    styles,
                    layout,
                    hoisted_child.fragment_id,
                    taffy::Point {
                        x: child_x,
                        y: child_y,
                    },
                    collector,
                );
                if collector.done() {
                    return;
                }
            }
        }

        if frag.is_inline_root && !frag.skips_contents {
            let ix = x - content_box_offset.x;
            let iy = y - content_box_offset.y;
            if let Some(ild) = layout.inline_layout_data(frag.node_id)
                && !is_clipped
                && let point = node.content_box_point_to_line(layout, ix, iy)
                && let Some(node_id) = node
                    .inline_box_at(tree, layout, ild, point)
                    .map(|(node_id, _)| node_id)
                    .or_else(|| node.inline_box_edge_at(tree, styles, layout, ild, point))
                && tree.contains_key(node_id)
                && styles
                    .primary_styles(node_id)
                    .is_none_or(|style| is_hit_testable(&style))
            {
                collector.push(HitResult {
                    node_id,
                    x: ix,
                    y: iy,
                    is_text: true,
                });
                if collector.done() {
                    return;
                }
            }
        }

        if matches_self && has_area && receives_pointer_events {
            collector.push(HitResult {
                node_id: frag.node_id,
                x: x - content_box_offset.x,
                y: y - content_box_offset.y,
                is_text: false,
            });
        }
    }
}
