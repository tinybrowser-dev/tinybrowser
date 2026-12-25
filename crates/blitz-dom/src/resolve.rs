//! Resolve style and layout

use blitz_traits::node_id::NodeId;
use blitz_traits::time::Timestamp;

use kurbo::{Affine, Rect};

use taffy::AvailableSpace;

use crate::{
    BaseDocument,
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

impl BaseDocument {
    /// Start a new frame at `now` (on the same clock as the document's
    /// [`time_origin`](Self::time_origin)), then restyle and relayout the tree with
    /// animations (including smooth scrolls and flings) sampled at `now`.
    ///
    /// Embedders should call this once per frame, before painting it. The hover state is
    /// then resolved again from the resting pointer; a change it causes is laid out by
    /// the next resolve.
    pub fn resolve_frame(&mut self, now: Timestamp) {
        self.set_frame_time(now);
        self.resolve_at_frame_time();
        self.refresh_hover();
    }

    /// Resolve the document's first frame, at its [`time_origin`](Self::time_origin).
    ///
    /// For embedders without a running clock (e.g. rendering a single screenshot). Must not
    /// be called after a later frame has been resolved, as that would rewind animations.
    pub fn resolve_at_time_origin(&mut self) {
        debug_assert!(
            self.frame_time == self.time_origin,
            "resolve_at_time_origin called after a later frame was resolved"
        );
        self.resolve_frame(self.time_origin);
    }

    /// Restyle and relayout the tree without advancing time: animations are sampled at the
    /// time of the current frame (as set by [`set_frame_time`](Self::set_frame_time)), so that
    /// style and layout queries made between frames see the same animation state as the
    /// frame's paint.
    ///
    /// This never changes the hover state, so a query cannot see it flip. Embedders that
    /// resolve frames with it call [`refresh_hover`](Self::refresh_hover) once per frame.
    pub fn resolve_at_frame_time(&mut self) {
        let current_time_for_animations = self.animation_time();
        if self.root_node().first_element_child(&self.nodes).is_none() {
            // A resolve consumes the invalidation it was scheduled for. There
            // is no tree to resolve here, so keeping the flag set would promise
            // work this resolve can never do, and a demand-driven frame loop
            // that keys a rendering opportunity off it would never idle.
            self.has_changes = false;
            self.scroll_animations.clear();
            self.animations.sets.write().clear();
            self.has_active_animations = false;
            return;
        }

        self.flush_pending_image_failures();
        if std::mem::take(&mut self.font_invalidation_pending) {
            self.invalidate_inline_contexts();
        }

        // While render-blocking resources (e.g. stylesheets linked from the `<head>`) are
        // still loading, don't resolve styles or layout (matching how browsers block
        // rendering). Resolving styles before the document's stylesheets have loaded would
        // give elements computed styles based on an incomplete cascade, and a later restyle
        // (once the stylesheet loads) would treat those as genuine "before-change styles",
        // spuriously starting CSS transitions from unstyled values. See issue #689.
        //
        // `handle_messages` above must still run so that loaded resources are ingested and
        // this state can clear.
        if self.has_pending_critical_resources() {
            // https://html.spec.whatwg.org/multipage/dom.html#render-blocked — the embedder stops treating a document as render-blocked after its UA-defined timeout, so consume the invalidation here; a resource arrival sets it again.
            self.has_changes = false;
            return;
        }

        // A smooth scroll is timed on the document's animation timeline: the
        // embedder samples it once per resolve, so the animation advances with
        // the frames and timers the page observes
        // (<https://drafts.csswg.org/cssom-view/#scroll-an-element>).
        self.animation_time_ms = current_time_for_animations * 1000.0;
        self.resolve_scroll_animation();

        let root_node_id = self.root_element().id;

        self.flush_pending_device_changes();

        let had_changes = self.has_changes;
        self.has_changes = false;

        self.resolve_stylist(current_time_for_animations);

        self.determine_objects();

        if !self.incremental_layout {
            self.mark_all_damaged();
        }

        self.propagate_damage_flags(root_node_id);

        self.resolve_layout_children();
        #[cfg(debug_assertions)]
        self.assert_layout_parents_consistent();

        self.resolve_deferred_tasks();
        if had_changes {
            self.load_used_font_faces();
        }
        self.flush_pending_style_images();

        self.resolve_layout();
        self.clamp_viewport_scroll();
        self.clamp_scroll_animation();
        self.queue_scrollend_events();
        self.nodes.bump_geometry_generation();

        let resolve_all = self.flags.contains(DocumentFlags::RESOLVE_ALL_TRANSFORMS);
        self.flags.remove(DocumentFlags::RESOLVE_ALL_TRANSFORMS);
        self.resolve_transforms(root_node_id, resolve_all);

        self.load_deferred_images();

        self.build_paint_tree(root_node_id);

        let doc_node_id = self.root_node().id;
        self.clear_damage_and_dirty_flags(doc_node_id);

        self.hover_refresh_pending = true;
    }

    /// Resolve pending style and layout work without sampling animations.
    ///
    /// Layout reads use this to flush earlier DOM mutations and resource
    /// arrivals synchronously. The animation clock belongs to the frame loop:
    /// a page with a running animation does not re-run the pipeline for every
    /// `getBoundingClientRect` or `getComputedStyle` read.
    pub fn resolve_if_needed(&mut self, _current_time_for_animations: f64) {
        self.flush_pending_image_failures();
        if self.has_changes {
            self.resolve_at_frame_time();
        }
    }

    fn resolve_transforms(&mut self, node_id: NodeId, resolve_all: bool) -> Rect {
        if !self.nodes.contains_key(node_id) {
            return Rect::ZERO;
        }

        let scale = self.viewport.scale_f64();

        // Anonymous boxes are never skipped: damage marking walks the DOM
        // parent chain, which bypasses them, so a damaged descendant may be
        // reachable only through an undamaged anonymous box.
        if !resolve_all
            && !self.nodes[node_id].is_anonymous()
            && !self
                .styles
                .damage(node_id)
                .map(|d| d.contains(style::selector_parser::RestyleDamage::RECALCULATE_OVERFLOW))
                .unwrap_or(false)
        {
            let node = &self.nodes[node_id];
            let location = node.final_layout().location.map(|v| v as f64 * scale);

            let mut transform = Affine::translate((location.x, location.y));
            if let Some(t) = node.transform().as_deref() {
                transform *= *t
            }

            let overflow = *node.scrollable_overflow();
            return transform.transform_rect_bbox(overflow);
        }

        let transform = self.nodes[node_id].set_transform(&self.styles, scale as f32);

        let w = self.nodes[node_id].final_layout().size.width as f64 * scale;
        let h = self.nodes[node_id].final_layout().size.height as f64 * scale;
        let mut overflow = Rect::new(0.0, 0.0, w, h);

        let layout_children = std::mem::take(self.nodes[node_id].layout_children.get_mut());

        if let Some(ref children) = layout_children {
            for &child_id in children {
                // Out-of-flow children are laid out relative to their containing
                // block, not their DOM parent: they are visited (and their overflow
                // accounted for) via the containing block's hoisted list below.
                if self.nodes[child_id].is_out_of_flow(&self.styles) {
                    continue;
                }
                let child_rect_in_self = self.resolve_transforms(child_id, resolve_all);
                overflow = overflow.union(child_rect_in_self);
            }
        }
        let hoisted_children =
            std::mem::take(&mut *self.nodes[node_id].hoisted_children.borrow_mut());
        for &child_id in &hoisted_children {
            if !self.nodes.contains_key(child_id) {
                continue;
            }
            let child_rect_in_self = self.resolve_transforms(child_id, resolve_all);
            overflow = overflow.union(child_rect_in_self);
        }
        *self.nodes[node_id].hoisted_children.borrow_mut() = hoisted_children;
        for pseudo in [self.styles.before(node_id), self.styles.after(node_id)] {
            let Some(pseudo) = pseudo else { continue };
            if self.nodes[pseudo].is_out_of_flow(&self.styles) {
                continue;
            }
            let child_rect_in_self = self.resolve_transforms(pseudo, resolve_all);
            overflow = overflow.union(child_rect_in_self);
        }

        *self.nodes[node_id].scrollable_overflow_mut() = overflow;
        *self.nodes[node_id].layout_children.get_mut() = layout_children;

        let scaled_x = self.nodes[node_id].final_layout().location.x as f64 * scale;
        let scaled_y = self.nodes[node_id].final_layout().location.y as f64 * scale;

        let full = if let Some(t) = transform {
            Affine::translate((scaled_x, scaled_y)) * t
        } else {
            Affine::translate((scaled_x, scaled_y))
        };

        full.transform_rect_bbox(overflow)
    }

    /// Ensure that the layout_children field is populated for all nodes
    pub fn resolve_layout_children(&mut self) {
        resolve_layout_children_recursive(self, self.root_node().id);

        fn resolve_layout_children_recursive(doc: &mut BaseDocument, node_id: NodeId) {
            // Anonymous blocks and pseudo-elements can be removed from the slab
            // between render passes. Bail out rather than panicking on a stale key.
            if doc.nodes.get(node_id).is_none() {
                return;
            }

            let mut damage = doc.styles.damage(node_id).unwrap_or(ALL_DAMAGE);
            let _flags = doc.nodes[node_id].flags;

            if damage.intersects(CONSTRUCT_FC | CONSTRUCT_BOX) {
                //} || flags.contains(NodeFlags::IS_INLINE_ROOT) {

                // Deallocate the anonymous blocks created for this node in the
                // previous construction round. They live only in the slab, so
                // reconstructing without freeing them would leak a slab entry per
                // anonymous block per reconstruction.
                let old_anonymous_blocks = std::mem::take(&mut doc.nodes[node_id].anonymous_blocks);
                for anon_id in old_anonymous_blocks {
                    doc.deallocate_anonymous_block(anon_id);
                }

                let mut collected = LayoutChildren::default();
                collect_layout_children(doc, node_id, &mut collected);
                let layout_children = collected.children;
                doc.nodes[node_id].anonymous_blocks = collected.anonymous_blocks;

                // Recurse into newly collected layout children
                for child_id in layout_children.iter().copied() {
                    resolve_layout_children_recursive(doc, child_id);
                    doc.nodes[child_id].layout_parent.set(Some(node_id));
                    doc.styles.remove_damage(
                        child_id,
                        CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX,
                    );
                }

                *doc.nodes[node_id].layout_children.borrow_mut() = Some(layout_children.clone());
                // *doc.nodes[node_id].paint_children.borrow_mut() = Some(layout_children);

                damage.remove(CONSTRUCT_DESCENDENT | CONSTRUCT_FC | CONSTRUCT_BOX);
                // damage.insert(RestyleDamage::RELAYOUT | RestyleDamage::REPAINT);
            } else {
                //if damage.contains(CONSTRUCT_DESCENDENT) {
                let layout_children = doc.nodes[node_id].layout_children.borrow_mut().take();
                if let Some(layout_children) = layout_children {
                    for child_id in layout_children.iter().copied() {
                        // Anonymous blocks and pseudo-elements can be removed from the
                        // slab between render passes; skip stale IDs.
                        if !doc.nodes.contains_key(child_id) {
                            continue;
                        }
                        resolve_layout_children_recursive(doc, child_id);
                        doc.nodes[child_id].layout_parent.set(Some(node_id));
                    }

                    *doc.nodes[node_id].layout_children.borrow_mut() = Some(layout_children);
                }

                // damage.remove(CONSTRUCT_DESCENDENT);
                // damage.insert(RestyleDamage::RELAYOUT | RestyleDamage::REPAINT);
            }

            doc.styles.set_damage(node_id, damage);
        }
    }

    /// Every layout child must point back at its container via
    /// `layout_parent`, which `propagate_damage_flags` relies on to reach
    /// anonymous boxes.
    #[cfg(debug_assertions)]
    fn assert_layout_parents_consistent(&self) {
        use crate::node::NodeFlags;

        for (parent_id, node) in self.nodes.iter() {
            if !node.flags.contains(NodeFlags::IS_IN_DOCUMENT) {
                continue;
            }
            let Some(children) = node.layout_children.borrow().clone() else {
                continue;
            };
            for child_id in children {
                let Some(child) = self.nodes.get(child_id) else {
                    panic!("layout child {child_id:?} of {parent_id:?} is not in the slab");
                };
                debug_assert_eq!(
                    child.layout_parent.get(),
                    Some(parent_id),
                    "layout_parent of {child_id:?} does not point at its layout container {parent_id:?}"
                );
            }
        }
    }

    pub fn resolve_deferred_tasks(&mut self) {
        let mut deferred_construction_nodes = std::mem::take(&mut self.deferred_construction_nodes);

        // Deduplicate deferred tasks by node_id to avoid redundant work
        deferred_construction_nodes.sort_unstable_by_key(|task| task.node_id);
        deferred_construction_nodes.dedup_by_key(|task| task.node_id);

        let results: Vec<ConstructionTaskResult> = deferred_construction_nodes
            .into_iter()
            .map(|task: ConstructionTask| match task.data {
                ConstructionTaskData::InlineLayout(mut layout) => {
                    let layout_ctx_mut = &mut self.layout_ctx;
                    let inline_scratch_mut = &mut self.inline_scratch;
                    let font_ctx_mut = &mut *self.font_ctx.lock().unwrap();

                    layout.content_widths = None;
                    build_inline_layout_into(
                        InlineBuildInputs {
                            nodes: &self.nodes,
                            styles: &self.styles,
                            scale: self.viewport.scale(),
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
                    self.nodes[result.node_id].clear_layout_cache();
                    self.nodes[result.node_id]
                        .element_data_mut()
                        .unwrap()
                        .inline_layout_data = Some(layout);
                }
            }
        }

        self.deferred_construction_nodes.clear();
    }

    /// Walk the nodes now that they're properly styled and transfer their styles to the taffy style system
    ///
    /// TODO: update taffy to use an associated type instead of slab key
    /// TODO: update taffy to support traited styles so we don't even need to rely on taffy for storage
    pub fn resolve_layout(&mut self) {
        let size = self.stylist.device().au_viewport_size();

        let available_space = taffy::Size {
            width: AvailableSpace::Definite(size.width.to_f32_px()),
            height: AvailableSpace::Definite(size.height.to_f32_px()),
        };

        let root_element_id = crate::taffy_node_id(self.root_element().id);

        // println!("\n\nRESOLVE LAYOUT\n===========\n");

        let mut state = LayoutPassState::new(self);
        #[cfg(feature = "writing-mode")]
        let available_space = {
            state.layout_wm = state.layout_wm_of(crate::dom_node_id(root_element_id));
            if state.layout_wm.is_vertical() {
                available_space.transpose()
            } else {
                available_space
            }
        };
        taffy::compute_root_layout(&mut state, root_element_id, available_space);
        #[cfg(feature = "writing-mode")]
        state.physicalise_and_round_layout(root_element_id);
        #[cfg(not(feature = "writing-mode"))]
        state.round_layout(root_element_id);

        // println!("\n\n");
        // taffy::print_tree(self, root_node_id)
    }
}
