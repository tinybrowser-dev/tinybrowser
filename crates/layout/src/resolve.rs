use crate::LayoutNodeExt;
use dom::NodeId;
use dom::time::Timestamp;
use style::StyledNodeExt;

use kurbo::{Affine, Rect, Vec2};

use taffy::AvailableSpace;

use crate::layout::sticky::sweep;

use crate::{
    DocMut,
    document::DocumentFlags,
    layout::{
        LayoutPassState,
        construct::{
            ConstructionTask, ConstructionTaskData, ConstructionTaskResult,
            ConstructionTaskResultData, LayoutChildren, collect_layout_children,
        },
        damage::{ALL_DAMAGE, CONSTRUCT_BOX, CONSTRUCT_DESCENDENT, CONSTRUCT_FC},
        inline::{InlineBuildInputs, build_inline_layout_into},
    },
};

impl DocMut<'_> {
    pub fn resolve_frame(&mut self, now: Timestamp) {
        self.set_frame_time(now);
        self.resolve_at_frame_time();
        self.refresh_hover();
    }

    pub fn resolve_at_time_origin(&mut self) {
        debug_assert!(
            self.frame_time == self.time_origin,
            "resolve_at_time_origin called after a later frame was resolved"
        );
        self.resolve_frame(self.time_origin);
    }

    pub fn resolve_at_frame_time(&mut self) {
        let current_time_for_animations = self.animation_time();
        if self.root_node().first_element_child(self.nodes).is_none() {
            self.has_changes = false;
            self.drop_fragment_tree();
            self.scroll_animations.clear();
            self.animations.sets.write().clear();
            self.has_active_animations = false;
            return;
        }

        self.flush_pending_image_failures();
        if std::mem::take(&mut self.font_invalidation_pending) {
            self.invalidate_inline_contexts();
        }

        // https://drafts.csswg.org/cssom-view/#scroll-an-element
        self.animation_time_ms = current_time_for_animations * 1000.0;
        self.resolve_scroll_animation();

        let root_node_id = self.root_element().id;

        self.flush_pending_device_changes();

        let had_changes = self.has_changes;
        self.has_changes = false;

        self.resolve_boxes(root_node_id, current_time_for_animations);
        if had_changes {
            self.load_used_font_faces();
            // https://drafts.csswg.org/css-fonts-4/#local-font-fallback — an installed face is ready in the pass that asks for it
            if std::mem::take(&mut self.font_invalidation_pending) {
                self.invalidate_inline_contexts();
                self.has_changes = false;
                self.resolve_boxes(root_node_id, current_time_for_animations);
            }
        }
        self.flush_pending_style_images();

        self.resolve_layout();
        self.clamp_viewport_scroll();
        self.clamp_scroll_animation();
        self.queue_scrollend_events();
        self.update_sticky_offsets();
        self.doc.bump_geometry_generation();

        let resolve_all = self.flags.contains(DocumentFlags::RESOLVE_ALL_TRANSFORMS);
        self.flags.remove(DocumentFlags::RESOLVE_ALL_TRANSFORMS);
        self.resolve_transforms(root_node_id, resolve_all);

        self.load_deferred_images();

        self.build_paint_tree(root_node_id);
        self.rebuild_fragment_tree_on_next_read();

        let doc_node_id = self.root_node().id;
        self.clear_damage_and_dirty_flags(doc_node_id);

        self.hover_refresh_pending = true;
    }

    fn resolve_boxes(&mut self, root_node_id: NodeId, now: f64) {
        self.resolve_stylist(now);

        self.determine_objects();

        if !self.incremental_layout {
            self.mark_all_damaged();
        }

        self.propagate_damage_flags(root_node_id);

        self.resolve_layout_children();
        #[cfg(debug_assertions)]
        self.assert_layout_parents_consistent();

        self.resolve_deferred_tasks();
    }

    pub fn resolve_if_needed(&mut self, _current_time_for_animations: f64) {
        self.flush_pending_image_failures();
        if self.has_changes {
            self.resolve_at_frame_time();
        }
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    fn resolve_transforms(&mut self, node_id: NodeId, resolve_all: bool) -> Rect {
        if !self.nodes.contains_key(node_id) {
            return Rect::ZERO;
        }

        let scale = self.viewport.scale_f64();

        if !resolve_all
            && !self.nodes[node_id].is_anonymous()
            && !self.styles.damage(node_id).is_some_and(|d| {
                d.contains(servo_style::selector_parser::RestyleDamage::RECALCULATE_OVERFLOW)
            })
        {
            let location = self
                .layout
                .final_layout(node_id)
                .location
                .map(|v| f64::from(v) * scale);

            let mut transform = Affine::translate((location.x, location.y));
            if let Some(t) = self.layout.transform(node_id) {
                transform *= *t;
            }

            let overflow = *self.layout.scrollable_overflow(node_id);
            return self.sticky_reach(node_id, transform.transform_rect_bbox(overflow));
        }

        let transform =
            self.nodes[node_id].compute_transform(&self.styles, &self.layout, scale as f32);
        self.layout.set_transform(node_id, transform.map(Box::new));

        let final_size = self.layout.final_layout(node_id).size;
        let w = f64::from(final_size.width) * scale;
        let h = f64::from(final_size.height) * scale;
        let mut overflow = Rect::new(0.0, 0.0, w, h);

        let layout_children = self.layout.take_layout_children(node_id);

        if let Some(ref children) = layout_children {
            for &child_id in children {
                if self.nodes[child_id].is_out_of_flow(&self.styles) {
                    continue;
                }
                let child_rect_in_self = self.resolve_transforms(child_id, resolve_all);
                overflow = overflow.union(child_rect_in_self);
            }
        }
        let hoisted_children = self.layout.take_hoisted_children(node_id);
        for &child_id in &hoisted_children {
            if !self.nodes.contains_key(child_id) {
                continue;
            }
            let child_rect_in_self = self.resolve_transforms(child_id, resolve_all);
            overflow = overflow.union(child_rect_in_self);
        }
        self.layout.set_hoisted_children(node_id, hoisted_children);
        for pseudo in [self.styles.before(node_id), self.styles.after(node_id)] {
            let Some(pseudo) = pseudo else { continue };
            if self.nodes[pseudo].is_out_of_flow(&self.styles) {
                continue;
            }
            let child_rect_in_self = self.resolve_transforms(pseudo, resolve_all);
            overflow = overflow.union(child_rect_in_self);
        }

        if self.nodes[node_id].flags.is_inline_root()
            && let Some(inline_layout) = self.layout.inline_layout_data(node_id)
        {
            let own_box = overflow;
            let vertical = self.nodes[node_id].vertical_lines(&self.layout);
            for inline in &inline_layout.relative_inlines {
                let offset = inline
                    .physical_offset(vertical)
                    .map(|v| f64::from(v) * scale);
                let moved = own_box + Vec2::new(offset.x, offset.y);
                overflow = overflow.union(self.sticky_reach(inline.node_id, moved));
            }
        }

        *self.layout.scrollable_overflow_mut(node_id) = overflow;
        self.layout.set_layout_children(node_id, layout_children);

        let loc = self.layout.final_layout(node_id).location;
        let scaled_x = f64::from(loc.x) * scale;
        let scaled_y = f64::from(loc.y) * scale;

        let full = if let Some(t) = transform {
            Affine::translate((scaled_x, scaled_y)) * t
        } else {
            Affine::translate((scaled_x, scaled_y))
        };

        self.sticky_reach(node_id, full.transform_rect_bbox(overflow))
    }

    fn sticky_reach(&self, node_id: NodeId, rect: Rect) -> Rect {
        let Some(range) = self.layout.sticky().range(node_id) else {
            return rect;
        };
        sweep(rect, range.scale_from_origin(self.viewport.scale_f64()))
    }

    pub fn resolve_layout_children(&mut self) {
        resolve_layout_children_recursive(self, self.root_node().id);

        #[expect(
            clippy::items_after_statements,
            reason = "local helper item scoped near its CSS calculation"
        )]
        fn resolve_layout_children_recursive(doc: &mut DocMut<'_>, node_id: NodeId) {
            if doc.nodes.get(node_id).is_none() {
                return;
            }

            let mut damage = doc.styles.damage(node_id).unwrap_or(ALL_DAMAGE);

            if damage.intersects(CONSTRUCT_FC | CONSTRUCT_BOX) {
                let old_anonymous_blocks = doc.layout.take_anonymous_blocks(node_id);
                for anon_id in old_anonymous_blocks {
                    doc.deallocate_anonymous_block(anon_id);
                }

                let mut collected = LayoutChildren::default();
                collect_layout_children(doc, node_id, &mut collected);
                let layout_children = collected.children;
                doc.layout
                    .set_anonymous_blocks(node_id, collected.anonymous_blocks);

                for child_id in layout_children.iter().copied() {
                    resolve_layout_children_recursive(doc, child_id);
                    doc.layout.set_layout_parent(child_id, Some(node_id));
                    doc.styles.remove_damage(
                        child_id,
                        CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX,
                    );
                }

                doc.layout
                    .set_layout_children(node_id, Some(layout_children));

                damage.remove(CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX);
            } else {
                let layout_children = doc.layout.take_layout_children(node_id);
                if let Some(layout_children) = layout_children {
                    for child_id in layout_children.iter().copied() {
                        if !doc.nodes.contains_key(child_id) {
                            continue;
                        }
                        resolve_layout_children_recursive(doc, child_id);
                        doc.layout.set_layout_parent(child_id, Some(node_id));
                    }

                    doc.layout
                        .set_layout_children(node_id, Some(layout_children));
                }
            }

            doc.styles.set_damage(node_id, damage);
        }
    }

    #[cfg(debug_assertions)]
    fn assert_layout_parents_consistent(&self) {
        use crate::node::NodeFlags;

        for (parent_id, node) in self.nodes.iter_document(self.doc.doc_id) {
            if !node.flags.contains(NodeFlags::IS_IN_DOCUMENT) {
                continue;
            }
            let Some(children) = self.layout.layout_children(parent_id) else {
                continue;
            };
            for &child_id in children {
                assert!(
                    self.nodes.contains_key(child_id),
                    "layout child {child_id:?} of {parent_id:?} is not in the slab"
                );
                debug_assert_eq!(
                    self.layout.layout_parent(child_id),
                    Some(parent_id),
                    "layout_parent of {child_id:?} does not point at its layout container {parent_id:?}"
                );
            }
        }
    }

    pub fn resolve_deferred_tasks(&mut self) {
        let mut deferred_construction_nodes = std::mem::take(&mut self.deferred_construction_nodes);

        deferred_construction_nodes.sort_unstable_by_key(|task| task.node_id);
        deferred_construction_nodes.dedup_by_key(|task| task.node_id);

        let results: Vec<ConstructionTaskResult> = deferred_construction_nodes
            .into_iter()
            .map(|task: ConstructionTask| match task.data {
                ConstructionTaskData::InlineLayout(mut layout) => {
                    let doc = &mut *self.doc;
                    let layout_ctx_mut = &mut doc.layout_ctx;
                    let inline_scratch_mut = &mut doc.inline_scratch;
                    let font_ctx_mut = &mut *doc.font_ctx.lock().unwrap();

                    layout.content_widths = None;
                    build_inline_layout_into(
                        InlineBuildInputs {
                            nodes: self.nodes,
                            styles: &doc.styles,
                            layout: &doc.layout,
                            scale: doc.viewport.scale(),
                        },
                        layout_ctx_mut,
                        font_ctx_mut,
                        inline_scratch_mut,
                        &mut layout,
                        task.node_id,
                    );

                    ConstructionTaskResult {
                        node_id: task.node_id,
                        data: ConstructionTaskResultData::InlineLayout(layout),
                    }
                }
            })
            .collect();

        for result in results {
            match result.data {
                ConstructionTaskResultData::InlineLayout(layout) => {
                    self.layout.clear_layout_cache(result.node_id);
                    self.layout
                        .set_inline_layout_data(result.node_id, Some(layout));
                }
            }
        }

        self.deferred_construction_nodes.clear();
    }

    pub fn resolve_layout(&mut self) {
        self.forget_unwanted_remembered_sizes();
        let size = self.stylist.device().au_viewport_size();

        let available_space = taffy::Size {
            width: AvailableSpace::Definite(size.width.to_f32_px()),
            height: AvailableSpace::Definite(size.height.to_f32_px()),
        };

        let root_element_id = crate::taffy_node_id(self.root_element().id);

        let mut state = LayoutPassState::new(self.reborrow());
        let available_space = {
            state.layout_wm = state.layout_wm_of(crate::dom_node_id(root_element_id));
            if state.layout_wm.is_vertical() {
                available_space.transpose()
            } else {
                available_space
            }
        };
        taffy::compute_root_layout(&mut state, root_element_id, available_space);
        state.physicalise_and_round_layout(root_element_id);
    }
}
