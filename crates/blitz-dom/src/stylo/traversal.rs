//! Running Stylo's style traversal over a document.

use blitz_traits::node_id::NodeId;
use std::sync::Mutex;

use crate::StyleSlot;
use crate::StyleThreading;
use style::computed_value_flags::ComputedValueFlags;
use style::context::CascadeInputs;
use style::global_style_data::STYLE_THREAD_POOL;
use style::properties::{ComputedValues, PropertyDeclarationBlock};
use style::rule_tree::RuleCascadeFlags;
use style::selector_parser::PseudoElement;
use style::selector_parser::RestyleDamage;
use style::style_resolver::{
    PrimaryStyle, PseudoElementResolution, ResolvedStyle, StyleResolverForElement,
};
use style::{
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
    traversal::{DomTraversal, recalc_style_at, resolve_style},
    traversal_flags::TraversalFlags,
};

use super::animations::AnimationDriver;
use super::dom::{StyleNode, StyleView};

/// Serialises `Parallel` style traversals across documents. Stylo's per-worker
/// caches (`StyleSharingCache`, `StyleBloom`) live in native thread-locals that
/// a traversal borrows mutably for its whole duration, so two traversals in
/// flight on the shared pool at once panic with `already mutably borrowed`
/// (<https://github.com/DioxusLabs/blitz/issues/430>).
static PARALLEL_TRAVERSAL_LOCK: Mutex<()> = Mutex::new(());

impl crate::document::BaseDocument {
    pub fn resolve_stylist(&mut self, now: f64) {
        style::thread_state::enter(ThreadState::LAYOUT);

        self.shadow_roots.retain(|id| self.nodes.contains_key(*id));
        let shadow_ids = self.shadow_roots.clone();
        let mut flushed_shadows = Vec::new();
        {
            let author_guard = self.guard.read();
            for shadow_id in shadow_ids {
                if let Some(crate::node::NodeData::ShadowRoot { author_styles, .. }) =
                    self.nodes.get_mut(shadow_id).map(|node| &mut node.data)
                    && author_styles.0.stylesheets.dirty()
                {
                    author_styles.0.flush(&mut self.stylist, &author_guard);
                    flushed_shadows.push(shadow_id);
                }
            }
        }
        for shadow_id in flushed_shadows {
            self.mark_shadow_tree_dirty(shadow_id);
        }

        self.styles
            .ensure_slots_for_tree(&self.nodes, &self.layout, self.root_node_id);

        let guard = &self.guard;
        let author = guard.read();
        let ua_or_user = guard.read();
        let guards = StylesheetGuards {
            author: &author,
            ua_or_user: &ua_or_user,
        };

        let root_el_id = self.nodes[self.root_node_id]
            .first_element_child(&self.nodes)
            .unwrap()
            .id;
        StyleView::enter(&self.nodes, Some(&self.styles), guard, |view| {
            let root = view.node(root_el_id);
            self.stylist
                .flush(&guards)
                .process_style(root, Some(&self.snapshots));
        });

        let mut animation_driver = AnimationDriver::new(now);
        animation_driver.advance(&self.animations, &mut self.nodes, &mut self.styles);

        // Build the style context used by the style traversal
        let context = SharedStyleContext {
            traversal_flags: TraversalFlags::empty(),
            stylist: &self.stylist,
            options: GLOBAL_STYLE_DATA.options.clone(),
            guards,
            visited_styles_enabled: false,
            animations: self.animations.clone(),
            current_time_for_animations: now,
            snapshot_map: &self.snapshots,
            registered_speculative_painters: &RegisteredPaintersImpl,
        };

        let parallel = matches!(self.style_threading, StyleThreading::Parallel);
        let root_id = self.root_element().id;
        let run_traverse = |view: &StyleView<'_>| {
            let root = view.node(root_id);
            let token = RecalcStyle::pre_traverse(root, &context);
            if !token.should_traverse() {
                return (Vec::new(), Vec::new());
            }
            let mut traverser = RecalcStyle::new(context);
            let pool_guard = parallel.then(|| STYLE_THREAD_POOL.pool());
            let rayon_pool = pool_guard.as_ref().and_then(|g| g.as_ref());
            style::driver::traverse_dom(&traverser, token, rayon_pool);
            let image_flush =
                std::mem::take(traverser.nodes_needing_style_image_flush.get_mut().unwrap());
            let hidden = traverser.newly_hidden_nodes.into_inner().unwrap();
            (image_flush, hidden)
        };
        let (nodes_needing_style_image_flush, newly_hidden_nodes) = if parallel {
            let _traversal_lock = PARALLEL_TRAVERSAL_LOCK
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            StyleView::enter_parallel(&self.nodes, &self.styles, &self.guard, run_traverse)
        } else {
            StyleView::enter(&self.nodes, Some(&self.styles), &self.guard, run_traverse)
        };
        // A subtree that becomes `display: none` skips the out-of-flow pass.
        // Clear its hoisted lists so rounding won't visit boxes from the
        // last visible layout that have lost their styles or been removed.
        for node_id in newly_hidden_nodes {
            self.layout
                .clear_subtree_hoisted_children(&self.nodes, &self.styles, node_id);
        }
        self.pending_style_image_nodes
            .extend(nodes_needing_style_image_flush);

        for opaque in self.snapshots.keys() {
            let Some(id) = self.nodes.node_for_opaque(*opaque) else {
                continue;
            };
            self.styles.set_has_snapshot(id, false);
        }
        self.snapshots.clear();
        drop(ua_or_user);
        drop(author);

        self.pending_animation_events
            .extend(animation_driver.finish(self));
        let sets = self.animations.sets.read();
        self.has_active_animations = sets.values().any(|state| state.needs_animation_ticks());
        drop(sets);

        // Garbage collect the rule tree if Stylo's free-count heuristic says it is worthwhile.
        //
        // SAFETY: `maybe_gc` must be called on the rule tree's root and only while no other
        // thread is accessing the tree. `root()` returns the root node, the rule tree is owned
        // by this document's `Stylist` (we hold `&mut self`), and `traverse_dom` has returned,
        // so no style traversal threads still hold references into it.
        unsafe { self.stylist.rule_tree().root().maybe_gc() };

        style::thread_state::exit(ThreadState::LAYOUT);
    }

    /// Compute the style of an element which the regular style traversal
    /// skipped because it lives inside a `display: none` subtree.
    ///
    /// The style traversal culls `display: none` subtrees, so such elements
    /// never have styles stored on them, but `getComputedStyle()` must still
    /// return their computed values. This resolves the style on demand
    /// (styling any unstyled ancestors along the way) without storing it on the
    /// node. Returns `None` for non-elements and elements outside the document.
    pub fn resolve_undisplayed_style(&self, node_id: NodeId) -> Option<Arc<ComputedValues>> {
        self.resolve_undisplayed_styles(node_id)?
            .get_primary()
            .cloned()
    }

    /// [`Self::resolve_undisplayed_style`] for one of an element's eager
    /// pseudo-elements, for `getComputedStyle()`. The regular style traversal
    /// drops an eager pseudo-element that is definitely not generated (no
    /// `content`, or `display: none`), but CSSOM resolves the declarations of
    /// every pseudo-element that is assumed to exist
    /// (<https://drafts.csswg.org/cssom/#dom-window-getcomputedstyle>), so the
    /// pseudo style is resolved on demand with forced pseudo resolution.
    ///
    /// A pseudo-element with no matching rule has no cascade input at all, so
    /// it is cascaded from an empty rule set to produce its inherited and
    /// initial values.
    pub fn resolve_undisplayed_pseudo_style(
        &self,
        node_id: NodeId,
        pseudo: PseudoElement,
    ) -> Option<Arc<ComputedValues>> {
        let node = self.nodes.get(node_id)?;
        if !node.is_element() || !node.flags.is_in_document() {
            return None;
        }
        self.with_style_context(node_id, |context, view| {
            let style_node = view.node(node_id);
            let styles =
                resolve_style(context, style_node, RuleInclusion::All, Some(&pseudo), None);
            if let Some(style) = styles.pseudos.get(&pseudo).cloned() {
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
                    &pseudo,
                    &primary,
                )
                .0,
            )
        })
    }

    /// The style of a lazily cascaded pseudo-element such as `::placeholder`, which the style
    /// traversal never computes.
    pub fn lazy_pseudo_style(
        &self,
        node_id: NodeId,
        pseudo: PseudoElement,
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
                &pseudo,
                RuleInclusion::All,
                &primary,
                false,
                None,
            )
        })
    }

    /// The primary and eager pseudo-element styles of an element the regular
    /// style traversal skipped because it lives inside a `display: none`
    /// subtree.
    fn resolve_undisplayed_styles(&self, node_id: NodeId) -> Option<style::data::ElementStyles> {
        self.resolve_styles(node_id, None)
    }

    /// Resolve an element's primary and eager pseudo-element styles, forcing
    /// eager pseudo-element resolution when `pseudo` names one. Stylo's
    /// `resolve_style` always forces the pseudo styles of `element`; the
    /// `pseudo` argument only relaxes its precondition that the element is
    /// unstyled, for the `getComputedStyle(elt, pseudoElt)` case.
    fn resolve_styles(
        &self,
        node_id: NodeId,
        pseudo: Option<&PseudoElement>,
    ) -> Option<style::data::ElementStyles> {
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

    /// The computed values of `declarations` on a child of an element whose
    /// computed values are `parent`, for script APIs that resolve a CSS value
    /// against an element without styling a node
    /// (<https://html.spec.whatwg.org/multipage/canvas.html#dom-context-2d-font>).
    pub fn compute_declarations(
        &self,
        parent: &ComputedValues,
        declarations: PropertyDeclarationBlock,
    ) -> Arc<ComputedValues> {
        style::thread_state::enter(ThreadState::LAYOUT);
        let guards = StylesheetGuards {
            author: &self.guard.read(),
            ua_or_user: &self.guard.read(),
        };
        let computed = self.stylist.compute_for_declarations::<StyleNode>(
            &guards,
            parent,
            Arc::new(self.guard.wrap(declarations)),
        );
        style::thread_state::exit(ThreadState::LAYOUT);
        computed
    }

    /// Run `f` with a style context for resolving an element outside the
    /// regular traversal.
    fn with_style_context<T>(
        &self,
        node_id: NodeId,
        f: impl for<'view, 'ctx> FnOnce(
            &mut StyleContext<'ctx, StyleNode<'view>>,
            &'view StyleView<'view>,
        ) -> T,
    ) -> T {
        style::thread_state::enter(ThreadState::LAYOUT);

        let guard = &self.guard;
        let fallback_hints = super::presentational_hints::compute_for_missing_ancestors(
            node_id,
            &self.nodes,
            &self.styles,
            guard,
        );
        let fallback = (!fallback_hints.is_empty()).then_some(&fallback_hints);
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
        // The thread-local context's sequential task list asserts the LAYOUT state when dropped
        let result =
            StyleView::enter_with_hints(&self.nodes, Some(&self.styles), fallback, guard, |view| {
                let mut thread_local = ThreadLocalStyleContext::new();
                let mut context = StyleContext {
                    shared: &shared,
                    thread_local: &mut thread_local,
                };
                f(&mut context, view)
            });

        style::thread_state::exit(ThreadState::LAYOUT);

        result
    }
}

/// Handle custom painters like images for layouting
///
/// todo: actually implement this
pub struct RegisteredPaintersImpl;
impl RegisteredSpeculativePainters for RegisteredPaintersImpl {
    fn get(&self, _name: &Atom) -> Option<&dyn RegisteredSpeculativePainter> {
        None
    }
}

pub struct RecalcStyle<'a> {
    context: SharedStyleContext<'a>,
    /// Nodes whose `background-image`/`mask-image` layers need flushing to
    /// dedicated storage on the node (see `flush_image_layers_from_style`)
    /// because their style changed during this traversal.
    nodes_needing_style_image_flush: Mutex<Vec<NodeId>>,
    newly_hidden_nodes: Mutex<Vec<NodeId>>,
}

impl<'a> RecalcStyle<'a> {
    pub fn new(context: SharedStyleContext<'a>) -> Self {
        RecalcStyle {
            context,
            nodes_needing_style_image_flush: Mutex::new(Vec::new()),
            newly_hidden_nodes: Mutex::new(Vec::new()),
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
            let mut data = unsafe { el.ensure_data() };
            let was_displayed =
                data.styles.get_primary().is_some() && !data.styles.is_display_none();
            recalc_style_at(self, context, el, &mut data, note_child);

            if was_displayed && data.styles.is_display_none() {
                self.newly_hidden_nodes.lock().unwrap().push(el.id);
            }
            sync_pseudo_element_styles(
                el,
                &data,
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
                    // Mark the ancestor chain so that the damage propagation pass
                    // visits this element.
                    styles.mark_damaged(el.tree(), el.id);
                }

                if let Some(slot) = el.style_slot()
                    && data
                        .styles
                        .get_primary()
                        .is_some_and(|style| needs_style_image_flush(slot, style))
                {
                    self.nodes_needing_style_image_flush
                        .lock()
                        .unwrap()
                        .push(el.id);
                }
            }

            // Gets set later on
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

fn sync_pseudo_element_styles(
    el: StyleNode<'_>,
    data: &style::data::ElementData,
    nodes_needing_style_image_flush: &Mutex<Vec<NodeId>>,
    newly_hidden_nodes: &Mutex<Vec<NodeId>>,
) {
    let Some(styles) = el.styles() else {
        return;
    };
    let before_node_id = styles.before(el.id);
    let after_node_id = styles.after(el.id);
    if before_node_id.is_none() && after_node_id.is_none() {
        return;
    }

    // Note: yes these are kinda backwards (see `flush_pseudo_elements`)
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
        if std::ptr::eq(&*old_style, &*pe_style) {
            continue;
        }

        let diff = RestyleDamage::compute_style_difference::<StyleNode>(&old_style, &pe_style);
        if !old_style.get_box().get_display().is_none()
            && pe_style.get_box().get_display().is_none()
        {
            newly_hidden_nodes.lock().unwrap().push(pe_node_id);
        }
        if !diff.damage.is_empty() {
            pe_data.damage.insert(diff.damage);
            styles.mark_damaged(tree, pe_node_id);

            if needs_style_image_flush(pe_slot, &pe_style) {
                nodes_needing_style_image_flush
                    .lock()
                    .unwrap()
                    .push(pe_node_id);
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

/// Whether a node's `background-image`/`mask-image` layers need flushing to
/// dedicated storage on the node: the URLs referenced by the new style differ
/// from the image data currently stored on the node.
fn needs_style_image_flush(slot: &StyleSlot, style: &ComputedValues) -> bool {
    use crate::node::ImageResourceData;
    use style::url::ComputedUrl;
    use style::values::computed::image::Image;

    fn out_of_sync(style_images: &[Image], stored: &[Option<ImageResourceData>]) -> bool {
        if style_images.len() != stored.len() {
            // Differing lengths only matter if either side references an image
            // (a style list of `none` layers and empty storage are in sync).
            return style_images
                .iter()
                .any(|image| matches!(image, Image::Url(_)))
                || stored.iter().any(Option::is_some);
        }
        std::iter::zip(style_images, stored).any(|(style_image, stored)| {
            match (style_image, stored) {
                (Image::Url(ComputedUrl::Valid(url)), Some(data)) => **url != *data.url,
                (Image::Url(ComputedUrl::Valid(_)), None) => true,
                (_, Some(_)) => true,
                (_, None) => false,
            }
        })
    }

    out_of_sync(
        &style.get_background().background_image.0,
        &slot.background_images,
    ) || out_of_sync(&style.get_svg().mask_image.0, &slot.mask_images)
        || content_out_of_sync(style, &slot.content_images)
}

/// Whether the URLs a `content` value names differ from the images currently
/// stored on the node, in the same shape as the layer-list comparison above.
fn content_out_of_sync(
    style: &ComputedValues,
    stored: &[Option<crate::node::ImageResourceData>],
) -> bool {
    let urls = crate::layout::damage::content_urls(style);
    if urls.len() != stored.len() {
        return urls.iter().any(Option::is_some) || stored.iter().any(Option::is_some);
    }
    std::iter::zip(urls, stored).any(|(url, stored)| match (url, stored) {
        (Some(url), Some(data)) => *url != *data.url,
        (Some(_), None) => true,
        (None, stored) => stored.is_some(),
    })
}
