use std::collections::HashMap;

use dom::NodeId;
use rt::RendererMutex;

use crate::StyleThreading;
use servo_style::animation::AnimationSetKey;
use servo_style::computed_value_flags::ComputedValueFlags;
use servo_style::context::CascadeInputs;
use servo_style::global_style_data::STYLE_THREAD_POOL;
use servo_style::properties::animated_properties::AnimationValue;
use servo_style::properties::{ComputedValues, PropertyDeclarationBlock};
use servo_style::rule_tree::RuleCascadeFlags;
use servo_style::selector_parser::PseudoElement;
use servo_style::selector_parser::RestyleDamage;
use servo_style::style_resolver::{
    PrimaryStyle, PseudoElementResolution, ResolvedStyle, StyleResolverForElement,
};
use servo_style::{
    Atom,
    context::{
        RegisteredSpeculativePainter, RegisteredSpeculativePainters, SharedStyleContext,
        StyleContext, ThreadLocalStyleContext,
    },
    dom::{TElement, TNode},
    global_style_data::GLOBAL_STYLE_DATA,
    servo_arc::Arc,
    shared_lock::StylesheetGuards,
    stylist::RuleInclusion,
    thread_state::ThreadState,
    traversal::{DomTraversal, clear_descendant_data, recalc_style_at, resolve_style},
    traversal_flags::TraversalFlags,
};

use style::StyledNodeExt as _;
use style::driver::script_animations::CompositeOrder;
use style::{AnimationDriver, node_for_opaque};
use style::{PresentationalHints, StyleNode, StyleView};

static PARALLEL_TRAVERSAL_LOCK: RendererMutex<()> = RendererMutex::new(());

// https://docs.rs/rayon/latest/rayon/struct.ThreadPool.html#method.install — rayon resumes a style thread's panic on the renderer thread that started the traversal.
static STYLE_THREADS: std::sync::Once = std::sync::Once::new();

impl crate::document::DocMut<'_> {
    pub fn resolve_stylist(&mut self, now: f64) {
        servo_style::thread_state::enter(ThreadState::LAYOUT);

        let nodes = &*self.nodes;
        let doc_id = self.doc.doc_id;
        self.doc
            .shadow_roots
            .retain(|id| nodes.owner_document(*id) == Some(doc_id));
        let shadow_ids = self.doc.shadow_roots.clone();
        let mut flushed_shadows = Vec::new();
        {
            let doc = &mut *self.doc;
            let author_guard = doc.guard.read();
            for shadow_id in shadow_ids {
                if let Some(slot) = doc.styles.shadow_styles_mut(shadow_id)
                    && slot.author_styles.0.stylesheets.dirty()
                {
                    slot.author_styles.0.flush(&mut doc.stylist, &author_guard);
                    flushed_shadows.push(shadow_id);
                }
            }
        }
        for shadow_id in flushed_shadows {
            self.mark_shadow_tree_dirty(shadow_id);
        }

        {
            let doc = &mut *self.doc;
            let layout = &doc.layout;
            doc.styles
                .ensure_slots_for_tree(self.nodes, doc.root_node_id, |id| {
                    layout.anonymous_blocks(id)
                });
        }

        let root_el_id = self.nodes[self.doc.root_node_id]
            .first_element_child(self.nodes)
            .unwrap()
            .id;
        let quirks_mode = self.doc.quirks_mode();
        {
            let doc = &mut *self.doc;
            let author = doc.guard.read();
            let ua_or_user = doc.guard.read();
            let guards = StylesheetGuards {
                author: &author,
                ua_or_user: &ua_or_user,
            };
            StyleView::enter(
                self.nodes,
                Some(&doc.styles),
                &doc.guard,
                quirks_mode,
                |view| {
                    let root = view.node(root_el_id);
                    doc.stylist
                        .flush(&guards)
                        .process_style(root, Some(&doc.snapshots));
                },
            );
        }

        let mut animation_driver = AnimationDriver::new(now);
        animation_driver.advance(&self.doc.animations, self.nodes, &mut self.doc.styles);

        self.compose_script_animations();
        let mut restyled = self.traverse_styles(root_el_id, now);
        self.clear_snapshots();
        // https://drafts.csswg.org/web-animations-1/#calculating-computed-keyframes — the values of a keyframe follow the style this traversal computed, and an animated ancestor changes the style of the targets under it.
        for _ in 0..=self.doc.script_animations.target_count() {
            if !self.compose_script_animations() {
                break;
            }
            restyled.extend(self.traverse_styles(root_el_id, now));
        }

        let doc = &mut *self.doc;
        for node_id in restyled.newly_hidden_nodes {
            doc.layout
                .clear_subtree_hoisted_children(self.nodes, &doc.styles, node_id);
        }
        doc.pending_style_image_nodes
            .extend(restyled.nodes_needing_style_image_flush);

        let view = crate::DocRef::new(self.nodes, doc);
        let events = animation_driver.finish(&doc.animations, self.nodes, &doc.styles, |id| {
            view.tree_path(id)
        });
        doc.pending_animation_events.extend(events);
        let sets = doc.animations.sets.read();
        doc.has_active_animations = sets
            .values()
            .any(servo_style::animation::ElementAnimationSet::needs_animation_ticks);
        drop(sets);

        #[expect(
            unsafe_code,
            reason = "exclusive &mut BaseDocument after traverse_dom guarantees no concurrent rule_tree access"
        )]
        // SAFETY: maybe_gc runs on the rule tree root with exclusive &mut BaseDocument after traverse_dom returns.
        unsafe {
            doc.stylist.rule_tree().root().maybe_gc();
        };

        servo_style::thread_state::exit(ThreadState::LAYOUT);
    }

    fn traverse_styles(&self, root_el_id: NodeId, now: f64) -> RestyledNodes {
        let doc = &*self.doc;
        let author = doc.guard.read();
        let ua_or_user = doc.guard.read();
        let guards = StylesheetGuards {
            author: &author,
            ua_or_user: &ua_or_user,
        };
        let context = SharedStyleContext {
            traversal_flags: TraversalFlags::empty(),
            stylist: &doc.stylist,
            options: GLOBAL_STYLE_DATA.options.clone(),
            guards,
            visited_styles_enabled: false,
            animations: doc.animations.clone(),
            current_time_for_animations: now,
            snapshot_map: &doc.snapshots,
            registered_speculative_painters: &RegisteredPaintersImpl,
        };

        let parallel = matches!(doc.style_threading, StyleThreading::Parallel);
        let style_images = doc.layout.style_images();
        let run_traverse = |view: &StyleView<'_>| {
            let root = view.node(root_el_id);
            let token = RecalcStyle::pre_traverse(root, &context);
            if !token.should_traverse() {
                return RestyledNodes::default();
            }
            let mut traverser = RecalcStyle::new(context, style_images);
            let pool_guard = parallel.then(|| STYLE_THREAD_POOL.pool());
            let rayon_pool = pool_guard.as_ref().and_then(|g| g.as_ref());
            if let Some(pool) = rayon_pool {
                STYLE_THREADS.call_once(|| {
                    pool.broadcast(|_| rt::contain_panics_on_this_thread());
                });
            }
            servo_style::driver::traverse_dom(&traverser, token, rayon_pool);
            RestyledNodes {
                nodes_needing_style_image_flush: std::mem::take(
                    traverser.nodes_needing_style_image_flush.get_mut(),
                ),
                newly_hidden_nodes: traverser.newly_hidden_nodes.into_inner(),
            }
        };
        if parallel {
            let _traversal_lock = PARALLEL_TRAVERSAL_LOCK.lock();
            StyleView::enter_parallel(
                self.nodes,
                &doc.styles,
                &doc.guard,
                doc.quirks_mode(),
                run_traverse,
            )
        } else {
            StyleView::enter(
                self.nodes,
                Some(&doc.styles),
                &doc.guard,
                doc.quirks_mode(),
                run_traverse,
            )
        }
    }

    fn clear_snapshots(&mut self) {
        let doc = &mut *self.doc;
        for opaque in doc.snapshots.keys() {
            let Some(id) = node_for_opaque(self.nodes, *opaque) else {
                continue;
            };
            doc.styles.set_has_snapshot(id, false);
        }
        doc.snapshots.clear();
    }

    // https://drafts.csswg.org/web-animations-1/#dom-animation-commitstyles
    pub(crate) fn committed_script_values(&mut self, order: CompositeOrder) -> Vec<AnimationValue> {
        servo_style::thread_state::enter(ThreadState::LAYOUT);
        let mut script = std::mem::take(&mut self.doc.script_animations);
        let values = crate::DocRef::new(self.nodes, self.doc)
            .enter_style_context(None, |context, view| {
                script.committed_values(order, context, view)
            });
        self.doc.script_animations = script;
        servo_style::thread_state::exit(ThreadState::LAYOUT);
        values
    }

    // https://drafts.csswg.org/web-animations-1/#applying-the-composited-result
    fn compose_script_animations(&mut self) -> bool {
        if self.doc.script_animations.is_empty() {
            return false;
        }
        let mut script = std::mem::take(&mut self.doc.script_animations);
        let updates = crate::DocRef::new(self.nodes, self.doc)
            .enter_style_context(None, |context, view| script.compose(context, view));
        self.doc.script_animations = script;
        let doc = &mut *self.doc;
        let mut sets = doc.animations.sets.write();
        for (target, rule) in &updates {
            if let Some(rule) = rule {
                let node = self.nodes[target.node].opaque();
                let key = AnimationSetKey::new(node, target.pseudo.clone());
                if let Some(set) = sets.get_mut(&key) {
                    set.transitions.retain(|transition| {
                        let property = transition.property_animation.property_id();
                        !transition.is_new || !rule.properties.contains(property)
                    });
                }
            }
            doc.styles.set_script_rule(self.nodes, target, rule.clone());
        }
        !updates.is_empty()
    }
}

#[derive(Default)]
struct RestyledNodes {
    nodes_needing_style_image_flush: Vec<NodeId>,
    newly_hidden_nodes: Vec<NodeId>,
}

impl RestyledNodes {
    fn extend(&mut self, other: Self) {
        self.nodes_needing_style_image_flush
            .extend(other.nodes_needing_style_image_flush);
        self.newly_hidden_nodes.extend(other.newly_hidden_nodes);
    }
}

impl crate::document::DocRef<'_> {
    #[must_use]
    pub fn resolve_undisplayed_style(self, node_id: NodeId) -> Option<Arc<ComputedValues>> {
        self.resolve_undisplayed_styles(node_id)?
            .get_primary()
            .cloned()
    }

    // https://drafts.csswg.org/cssom/#dom-window-getcomputedstyle
    #[must_use]
    pub fn resolve_undisplayed_pseudo_style(
        &self,
        node_id: NodeId,
        pseudo: &PseudoElement,
    ) -> Option<Arc<ComputedValues>> {
        let node = self.nodes.get(node_id)?;
        if !node.is_element() || !node.flags.is_in_document() {
            return None;
        }
        self.with_style_context(node_id, |context, view| {
            let style_node = view.node(node_id);
            let styles = resolve_style(context, style_node, RuleInclusion::All, Some(pseudo), None);
            if let Some(style) = styles.pseudos.get(pseudo).cloned() {
                return Some(style);
            }
            let primary = PrimaryStyle {
                style: ResolvedStyle(styles.get_primary()?.clone()),
                reused_via_rule_node: false,
            };
            Some(
                StyleResolverForElement::new(
                    style_node,
                    context,
                    RuleInclusion::All,
                    PseudoElementResolution::Force,
                )
                .cascade_style_and_visited_for_pseudo_with_default_parents(
                    CascadeInputs {
                        rules: None,
                        visited_rules: None,
                        flags: ComputedValueFlags::empty(),
                        included_cascade_flags: RuleCascadeFlags::empty(),
                    },
                    pseudo,
                    &primary,
                )
                .0,
            )
        })
    }

    #[must_use]
    pub fn lazy_pseudo_style(
        &self,
        node_id: NodeId,
        pseudo: &PseudoElement,
    ) -> Option<Arc<ComputedValues>> {
        let node = self.nodes.get(node_id)?;
        if !node.is_element() || !node.flags.is_in_document() {
            return None;
        }
        let primary = match self.styles.primary_styles(node_id) {
            Some(styles) => Arc::clone(&styles),
            None => self.resolve_undisplayed_style(node_id)?,
        };
        self.with_style_context(node_id, |context, view| {
            context.shared.stylist.lazily_compute_pseudo_element_style(
                &context.shared.guards,
                view.node(node_id),
                pseudo,
                RuleInclusion::All,
                &primary,
                false,
                None,
            )
        })
    }

    fn resolve_undisplayed_styles(
        &self,
        node_id: NodeId,
    ) -> Option<servo_style::data::ElementStyles> {
        self.resolve_styles(node_id, None)
    }

    fn resolve_styles(
        &self,
        node_id: NodeId,
        pseudo: Option<&PseudoElement>,
    ) -> Option<servo_style::data::ElementStyles> {
        let node = self.nodes.get(node_id)?;
        if !node.is_element() || !node.flags.is_in_document() {
            return None;
        }

        Some(self.with_style_context(node_id, |context, view| {
            resolve_style(
                context,
                view.node(node_id),
                RuleInclusion::All,
                pseudo,
                None,
            )
        }))
    }

    // https://html.spec.whatwg.org/multipage/canvas.html#dom-context-2d-font
    pub fn compute_declarations(
        &self,
        parent: &ComputedValues,
        declarations: PropertyDeclarationBlock,
    ) -> Arc<ComputedValues> {
        servo_style::thread_state::enter(ThreadState::LAYOUT);
        let guards = StylesheetGuards {
            author: &self.guard.read(),
            ua_or_user: &self.guard.read(),
        };
        let computed = self.stylist.compute_for_declarations::<StyleNode>(
            &guards,
            parent,
            Arc::new(self.guard.wrap(declarations)),
        );
        servo_style::thread_state::exit(ThreadState::LAYOUT);
        computed
    }

    fn with_style_context<T>(
        &self,
        node_id: NodeId,
        f: impl for<'view, 'ctx> FnOnce(
            &mut StyleContext<'ctx, StyleNode<'view>>,
            &'view StyleView<'view>,
        ) -> T,
    ) -> T {
        servo_style::thread_state::enter(ThreadState::LAYOUT);

        let fallback_hints = style::driver::presentational_hints::compute_for_missing_ancestors(
            node_id,
            self.nodes,
            &self.styles,
            &self.guard,
        );
        let fallback = (!fallback_hints.is_empty()).then_some(&fallback_hints);
        let result = self.enter_style_context(fallback, f);

        servo_style::thread_state::exit(ThreadState::LAYOUT);

        result
    }

    fn enter_style_context<T>(
        &self,
        fallback: Option<&HashMap<NodeId, PresentationalHints>>,
        f: impl for<'view, 'ctx> FnOnce(
            &mut StyleContext<'ctx, StyleNode<'view>>,
            &'view StyleView<'view>,
        ) -> T,
    ) -> T {
        let guard = &self.guard;
        let guards = StylesheetGuards {
            author: &guard.read(),
            ua_or_user: &guard.read(),
        };
        let shared = SharedStyleContext {
            traversal_flags: TraversalFlags::empty(),
            stylist: &self.stylist,
            options: GLOBAL_STYLE_DATA.options.clone(),
            guards,
            visited_styles_enabled: false,
            animations: self.animations.clone(),
            current_time_for_animations: self.animation_time(),
            snapshot_map: &self.snapshots,
            registered_speculative_painters: &RegisteredPaintersImpl,
        };
        StyleView::enter_with_hints(
            self.nodes,
            Some(&self.doc.styles),
            fallback,
            guard,
            self.doc.quirks_mode(),
            |view| {
                let mut thread_local = ThreadLocalStyleContext::new();
                let mut context = StyleContext {
                    shared: &shared,
                    thread_local: &mut thread_local,
                };
                f(&mut context, view)
            },
        )
    }
}

pub struct RegisteredPaintersImpl;
impl RegisteredSpeculativePainters for RegisteredPaintersImpl {
    fn get(&self, _name: &Atom) -> Option<&dyn RegisteredSpeculativePainter> {
        None
    }
}

// https://github.com/WebKit/WebKit/blob/main/Source/WebCore/page/SettingsBase.h — defaultMaximumRenderTreeDepth: an element below this flat-tree depth gets no style and no box.
const MAX_RENDERED_DEPTH: usize = 512;

pub struct RecalcStyle<'a> {
    context: SharedStyleContext<'a>,
    style_images: &'a crate::layout::box_tree::StyleImageTable,
    nodes_needing_style_image_flush: RendererMutex<Vec<NodeId>>,
    newly_hidden_nodes: RendererMutex<Vec<NodeId>>,
}

impl<'a> RecalcStyle<'a> {
    #[must_use]
    pub fn new(
        context: SharedStyleContext<'a>,
        style_images: &'a crate::layout::box_tree::StyleImageTable,
    ) -> Self {
        RecalcStyle {
            context,
            style_images,
            nodes_needing_style_image_flush: RendererMutex::new(Vec::new()),
            newly_hidden_nodes: RendererMutex::new(Vec::new()),
        }
    }
}

impl<'dom> DomTraversal<StyleNode<'dom>> for RecalcStyle<'_> {
    fn process_preorder<F: FnMut(StyleNode<'dom>)>(
        &self,
        context: &mut StyleContext<StyleNode<'dom>>,
        node: StyleNode<'dom>,
        note_child: F,
    ) {
        if let Some(el) = node.as_element() {
            #[expect(
                unsafe_code,
                reason = "Stylo TElement::ensure_data requires unsafe inside style traversal"
            )]
            // SAFETY: Stylo style traversal visits each element exclusively on one worker thread.
            let mut data = unsafe { el.ensure_data() };
            let was_displayed =
                data.styles.get_primary().is_some() && !data.styles.is_display_none();
            if context.thread_local.current_dom_depth < MAX_RENDERED_DEPTH {
                recalc_style_at(self, context, el, &mut data, note_child);
            } else {
                recalc_style_at(self, context, el, &mut data, |_| {});
                #[expect(
                    unsafe_code,
                    reason = "Stylo clear_descendant_data requires unsafe inside style traversal"
                )]
                // SAFETY: no child was noted, so no other worker thread visits this subtree.
                unsafe {
                    clear_descendant_data(el);
                }
            }
            style::driver::script_animations::apply_to_pseudo_elements(el, &mut data, context);

            if was_displayed && data.styles.is_display_none() {
                self.newly_hidden_nodes.lock().push(el.id);
            }
            sync_pseudo_element_styles(
                el,
                &data,
                self.style_images,
                &self.nodes_needing_style_image_flush,
                &self.newly_hidden_nodes,
            );
            if let Some(style) = data.styles.get_primary()
                && let Some(styles) = el.styles()
            {
                styles.set_out_of_flow(el.id, crate::node::style_is_out_of_flow(style));
            }

            if !data.damage.is_empty() {
                if let Some(styles) = el.styles() {
                    styles.mark_damaged(el.tree(), el.id);
                }

                if data
                    .styles
                    .get_primary()
                    .is_some_and(|style| needs_style_image_flush(self.style_images, el.id, style))
                {
                    self.nodes_needing_style_image_flush.lock().push(el.id);
                }
            }

            if let Some(styles) = el.styles() {
                styles.unset_dirty_descendants(el.id);
            }
        }
    }

    #[inline]
    fn needs_postorder_traversal() -> bool {
        false
    }

    fn process_postorder(
        &self,
        _style_context: &mut StyleContext<StyleNode<'dom>>,
        _node: StyleNode<'dom>,
    ) {
        panic!("this should never be called")
    }

    #[inline]
    fn shared_context(&self) -> &SharedStyleContext<'_> {
        &self.context
    }
}

#[expect(clippy::manual_let_else, reason = "explicit match control flow")]
fn sync_pseudo_element_styles(
    el: StyleNode<'_>,
    data: &servo_style::data::ElementData,
    style_images: &crate::layout::box_tree::StyleImageTable,
    nodes_needing_style_image_flush: &RendererMutex<Vec<NodeId>>,
    newly_hidden_nodes: &RendererMutex<Vec<NodeId>>,
) {
    let Some(styles) = el.styles() else {
        return;
    };
    let before_node_id = styles.before(el.id);
    let after_node_id = styles.after(el.id);
    if before_node_id.is_none() && after_node_id.is_none() {
        return;
    }

    let pseudos = data.styles.pseudos.as_array();
    let before_style = pseudos[1].clone();
    let after_style = pseudos[0].clone();

    let tree = el.tree();
    for (pe_node_id, pe_style) in [(before_node_id, before_style), (after_node_id, after_style)] {
        let (Some(pe_node_id), Some(pe_style)) = (pe_node_id, pe_style) else {
            continue;
        };
        let Some(pe_slot) = styles.get(pe_node_id) else {
            continue;
        };
        let mut pe_data = match pe_slot.stylo_element_data.borrow_mut() {
            Some(data) => data,
            None => continue,
        };
        let Some(old_style) = pe_data.styles.primary.clone() else {
            continue;
        };
        if std::ptr::eq(&raw const *old_style, &raw const *pe_style) {
            continue;
        }

        let diff = RestyleDamage::compute_style_difference::<StyleNode>(&old_style, &pe_style);
        if !old_style.get_box().get_display().is_none()
            && pe_style.get_box().get_display().is_none()
        {
            newly_hidden_nodes.lock().push(pe_node_id);
        }
        if !diff.damage.is_empty() {
            pe_data.damage.insert(diff.damage);
            styles.mark_damaged(tree, pe_node_id);

            if needs_style_image_flush(style_images, pe_node_id, &pe_style) {
                nodes_needing_style_image_flush.lock().push(pe_node_id);
            }
        }
        pe_slot.out_of_flow.store(
            crate::node::style_is_out_of_flow(&pe_style),
            std::sync::atomic::Ordering::Relaxed,
        );
        pe_data.styles.primary = Some(pe_style);
        pe_data.set_restyled();
    }
}

fn needs_style_image_flush(
    style_images: &crate::layout::box_tree::StyleImageTable,
    node_id: NodeId,
    style: &ComputedValues,
) -> bool {
    use crate::node::{ImageResourceData, StyleImageUrl};
    use servo_style::values::computed::image::Image;

    fn out_of_sync(style_images: &[Image], stored: &[Option<ImageResourceData>]) -> bool {
        if style_images.len() != stored.len() {
            return style_images
                .iter()
                .any(|image| matches!(image, Image::Url(_)))
                || stored.iter().any(Option::is_some);
        }
        std::iter::zip(style_images, stored).any(|(style_image, stored)| {
            match (style_image, stored) {
                (Image::Url(url), Some(data)) => {
                    StyleImageUrl::of(url).is_none_or(|url| url != data.url)
                }
                (Image::Url(url), None) => StyleImageUrl::of(url).is_some(),
                (_, Some(_)) => true,
                (_, None) => false,
            }
        })
    }

    out_of_sync(
        &style.get_background().background_image.0,
        style_images.background_images(node_id),
    ) || out_of_sync(
        &style.get_svg().mask_image.0,
        style_images.mask_images(node_id),
    ) || content_out_of_sync(style, style_images.content_images(node_id))
}

fn content_out_of_sync(
    style: &ComputedValues,
    stored: &[Option<crate::node::ImageResourceData>],
) -> bool {
    let urls = crate::layout::damage::content_urls(style);
    if urls.len() != stored.len() {
        return urls.iter().any(Option::is_some) || stored.iter().any(Option::is_some);
    }
    std::iter::zip(urls, stored).any(|(url, stored)| match (url, stored) {
        (Some(url), Some(data)) => url != data.url,
        (Some(_), None) => true,
        (None, stored) => stored.is_some(),
    })
}
