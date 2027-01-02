use std::time::{Duration, Instant};

use layout::web_dom::content_visibility::ContentVisibilityChange;

use super::Document;
use crate::js::world::has_render_blocking_token;
use crate::task_queue::TaskSource;

// https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — UA-defined: the rounds the resize observer loop runs before it reports the observations it skipped.
const RESIZE_OBSERVER_DEPTH_LIMIT: u32 = 5;

// https://html.spec.whatwg.org/multipage/dom.html#render-blocked — UA-defined: how long a stuck render-blocking resource may keep a document from rendering before the UA gives up on it.
const RENDER_BLOCKING_TIMEOUT: Duration = Duration::from_secs(4);

impl Document {
    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — the page has no visible work, so the event loop must not wake it for a rendering opportunity.
    pub(crate) fn rendering_needed(&self) -> bool {
        self.viewport_changes.resize_pending
            || self.observations_pending.get()
            || self.animation_frames_pending()
            || self.scroll_animation_active()
            || self.css_animation_active()
            || self.animation_events_pending()
            || self.scroll_events_pending()
            || self.scroll_promises_pending()
            || self.layout_changes_pending()
            || self.hover_refresh_pending()
            || self.content_visibility_update_pending()
    }

    // https://drafts.csswg.org/css-contain-2/#proximity-to-the-viewport
    fn content_visibility_update_pending(&self) -> bool {
        self.world.borrow().main_document().is_some_and(|parsed| {
            parsed
                .document
                .base
                .layout()
                .content_visibility()
                .awaits_rendering_update()
        })
    }

    // https://drafts.csswg.org/selectors-4/#the-hover-pseudo
    fn hover_refresh_pending(&self) -> bool {
        let world = self.world.borrow();
        world
            .main_document()
            .is_some_and(|parsed| parsed.document.base.hover_refresh_pending())
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — the layout may have moved something else under a resting pointer; the next update lays out what the new hover state changes.
    pub(crate) fn refresh_hover(&mut self) {
        if !self.hover_refresh_pending() {
            return;
        }
        let _passes = self.settle_layout();
        let world = self.world.borrow();
        if let Some(mut parsed) = world.main_document_mut() {
            parsed.base_mut().refresh_hover();
        }
    }

    // https://html.spec.whatwg.org/multipage/imagebitmap-and-animations.html#run-the-animation-frame-callbacks
    // https://drafts.csswg.org/web-animations-1/#update-animations-and-send-events
    fn animation_frames_pending(&self) -> bool {
        let pending = |js: &crate::js::JsRealm| {
            js.has_pending_animation_frames() || js.animation_update_requested()
        };
        self.js.get().is_some_and(pending) || self.isolated_js.values().any(|(_, js)| pending(js))
    }

    // https://drafts.csswg.org/cssom-view/#run-the-scroll-steps
    fn viewport_scroll_changed(&self, doc_id: u32, current: layout::Point<f64>) -> bool {
        let previous = match self.viewport_changes.last_scroll {
            Some((id, point)) if id == doc_id => point,
            _ => layout::Point::ZERO,
        };
        current != previous
    }

    // https://drafts.csswg.org/cssom-view/#run-the-scroll-steps
    pub(super) fn scroll_events_pending(&self) -> bool {
        let world = self.world.borrow();
        let Some(doc_id) = world.main_document_id() else {
            return false;
        };
        world.main_document().is_some_and(|parsed| {
            parsed.document.base.has_pending_scroll_events()
                || self.viewport_scroll_changed(doc_id, parsed.document.base.viewport_scroll())
        })
    }

    // https://drafts.csswg.org/web-animations-1/#update-animations-and-send-events — a lifecycle change queued by a style resolve outside the rendering step still needs the next step to dispatch it.
    fn animation_events_pending(&self) -> bool {
        let world = self.world.borrow();
        world
            .main_document()
            .is_some_and(|parsed| parsed.document.base.has_pending_animation_events())
    }

    #[must_use]
    pub(crate) fn has_pending_images(&self) -> bool {
        let world = self.world.borrow();
        world
            .main_document()
            .is_some_and(|parsed| parsed.document.base.has_pending_images())
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering
    fn layout_changes_pending(&self) -> bool {
        let world = self.world.borrow();
        world
            .main_document()
            .is_some_and(|parsed| parsed.document.base.has_changes())
    }

    // https://drafts.csswg.org/cssom-view/#run-the-resize-steps
    pub(crate) fn run_resize_steps(&mut self) {
        if self.viewport_changes.resize_pending {
            self.viewport_changes.resize_pending = false;
            self.fire_js(crate::js::JsRealm::fire_resize);
        }
        self.fire_js(crate::js::JsRealm::report_visual_viewport_changes);
    }

    // https://drafts.csswg.org/cssom-view/#run-the-scroll-steps
    pub(crate) fn run_scroll_steps(&mut self) {
        self.attempt_scroll_restore(crate::scroll_position::RestoreAttempt::WhenReachable);
        if self.scroll_events_pending() {
            self.report_scroll();
        }
        let (events, observed) = {
            let world = self.world.borrow();
            match (world.main_document_id(), world.main_document_mut()) {
                (Some(doc_id), Some(mut parsed)) => {
                    let mut events = parsed.document.base.take_pending_scroll_events();
                    let current = parsed.document.base.viewport_scroll();
                    if self.viewport_scroll_changed(doc_id, current) {
                        let has_viewport_scroll = events.iter().any(|event| {
                            event.target == layout::ScrollEventTarget::Viewport
                                && event.kind == layout::ScrollEventKind::Scroll
                        });
                        if !has_viewport_scroll {
                            events.insert(
                                0,
                                layout::PendingScrollEvent {
                                    target: layout::ScrollEventTarget::Viewport,
                                    kind: layout::ScrollEventKind::Scroll,
                                },
                            );
                        }
                    }
                    (events, Some((doc_id, current)))
                }
                _ => (Vec::new(), None),
            }
        };
        if let Some(observed) = observed {
            self.viewport_changes.last_scroll = Some(observed);
        }
        if !events.is_empty() {
            self.fire_js(|js| js.fire_scroll_events(&events));
        }
        self.settle_scroll_promises();
    }

    // https://drafts.csswg.org/cssom-view/#scrolling
    fn scroll_promises_pending(&self) -> bool {
        self.js
            .get()
            .is_some_and(crate::js::JsRealm::has_settled_scrolls)
            || self
                .isolated_js
                .values()
                .any(|(_, js)| js.has_settled_scrolls())
    }

    // https://drafts.csswg.org/cssom-view/#scrolling — a scroll promise resolves after its scrollend event
    fn settle_scroll_promises(&mut self) {
        if !self.scroll_promises_pending() {
            return;
        }
        self.fire_js(crate::js::JsRealm::settle_scroll_promises);
        self.for_each_isolated_realm(crate::js::JsRealm::settle_scroll_promises);
    }

    // https://html.spec.whatwg.org/multipage/dom.html#render-blocked
    pub(crate) fn is_render_blocked(&mut self, now: Instant) -> bool {
        if !self.has_render_blocking_work() {
            self.render_blocking_started = None;
            return false;
        }
        let started = *self.render_blocking_started.get_or_insert(now);
        now.saturating_duration_since(started) < RENDER_BLOCKING_TIMEOUT
    }

    // https://html.spec.whatwg.org/multipage/dom.html#render-blocked — the render-blocking element set is non-empty, or the document still allows adding elements to it.
    fn has_render_blocking_work(&self) -> bool {
        let world = self.world.borrow();
        let Some(parsed) = world.main_document() else {
            return false;
        };
        let base = parsed.base();
        // https://html.spec.whatwg.org/multipage/dom.html#allows-adding-render-blocking-elements — the spec's body-null test exists to let the parser add elements, so an active parser is the real condition; a script that removes the body after parsing must not re-enter the pre-body phase.
        if parsed.content_type == "text/html"
            && world.doc().parser_active
            && base.find_body_node().is_none()
        {
            return true;
        }
        let is_stylesheet_link = |id: layout::NodeId| {
            base.get_node(id)
                .and_then(|node| node.data.downcast_element())
                .is_some_and(|element| {
                    element.name.local == markup5ever::local_name!("link")
                        && crate::dom::tree::attr(base, id, "rel").is_some_and(|rels| {
                            rels.split_ascii_whitespace()
                                .any(|rel| rel.eq_ignore_ascii_case("stylesheet"))
                        })
                })
        };
        let rendered = |id: layout::NodeId| {
            // https://html.spec.whatwg.org/multipage/semantics.html#the-link-element — a parser-created style sheet link is implicitly potentially render-blocking.
            has_render_blocking_token(base, id)
                || (is_stylesheet_link(id) && world.is_parser_inserted(id))
        };
        // https://html.spec.whatwg.org/multipage/semantics.html#the-link-element — a style sheet that is still loading blocks rendering while its link is marked render-blocking.
        if base.pending_critical_resource_nodes().any(rendered) {
            return true;
        }
        // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element — a script marked render-blocking blocks until the document executes it.
        let rendered_node =
            |id: crate::dom::tree::NodeId| base.get_node(id).is_some() && rendered(id);
        let state = &world.doc().state;
        // https://html.spec.whatwg.org/multipage/dom.html#unblock-rendering — a script leaves the set when it executes, is disconnected, or loses its "render" blocking token.
        let blocking_script = |id: crate::dom::tree::NodeId| {
            state.render_blocking_scripts.contains(&id)
                && has_render_blocking_token(base, id)
                && base
                    .get_node(id)
                    .is_some_and(|node| node.flags.is_in_document())
        };
        if state
            .pending_blocking_script
            .iter()
            .chain(&state.deferred_parser_scripts)
            .any(|script| blocking_script(*script) || rendered_node(*script))
            || state
                .in_order_scripts
                .iter()
                .copied()
                .chain(self.dials.pending_classic_scripts())
                .any(blocking_script)
        {
            return true;
        }
        if self
            .module_fetches
            .pending_script_elements()
            .any(rendered_node)
            || self
                .pending_module_evals
                .iter()
                .any(|eval| rendered_node(eval.element))
        {
            return true;
        }
        self.deferred_modules.iter().any(|module| match module {
            super::DeferredModule::Waiting { element }
            | super::DeferredModule::Ready { element, .. }
            | super::DeferredModule::ErrorToRethrow { element, .. } => rendered_node(*element),
            super::DeferredModule::Blocked(_) | super::DeferredModule::Failed(_) => false,
        })
    }

    // https://drafts.csswg.org/cssom-view/#evaluate-media-queries-and-report-changes
    pub(crate) fn evaluate_media_queries(&mut self) {
        if !std::mem::take(&mut self.viewport_changes.media_environment_changed) {
            return;
        }
        self.fire_js(crate::js::JsRealm::report_media_changes);
        self.for_each_isolated_realm(crate::js::JsRealm::report_media_changes);
    }

    // https://drafts.csswg.org/web-animations-1/#update-animations-and-send-events
    pub(crate) fn update_animations_and_send_events(&mut self, now: Instant) {
        let timestamp = self.performance_now_at(now);
        self.fire_js(|js| js.update_animations(timestamp));
        self.for_each_isolated_realm(|js| js.update_animations(timestamp));
        let _passes = self.settle_layout();
        self.send_animation_events();
        self.fire_js(crate::js::JsRealm::send_playback_events);
        self.for_each_isolated_realm(crate::js::JsRealm::send_playback_events);
    }

    // https://drafts.csswg.org/web-animations-1/#update-animations-and-send-events — the resolve that produced the events dispatches them in the same step, instead of a later task.
    pub(crate) fn send_animation_events(&mut self) {
        let events = {
            let world = self.world.borrow();
            match world.main_document_mut() {
                Some(mut parsed) => parsed.document.base.take_pending_animation_events(),
                None => Vec::new(),
            }
        };
        if events.is_empty() {
            return;
        }
        self.fire_js(|js| js.fire_animation_events(&events));
        self.adopt_js_work();
    }

    // https://html.spec.whatwg.org/multipage/imagebitmap-and-animations.html#run-the-animation-frame-callbacks
    pub(crate) fn run_animation_frame_callbacks(&mut self, now: Instant) {
        let timestamp = self.performance_now_at(now);
        self.fire_js(|js| js.run_animation_frame_callbacks(timestamp));
        self.for_each_isolated_realm(|js| js.run_animation_frame_callbacks(timestamp));
        self.fire_js(crate::js::JsRealm::start_pending_animations);
        self.for_each_isolated_realm(crate::js::JsRealm::start_pending_animations);
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — contents that become relevant are laid out before the update paints; each box has one first determination, so the rounds end.
    fn determine_content_visibility(&mut self) {
        let mut changes: Vec<ContentVisibilityChange> = Vec::new();
        loop {
            let round = {
                let world = self.world.borrow();
                match world.main_document_mut() {
                    Some(mut parsed) => parsed.doc_mut().determine_content_relevance(),
                    None => Vec::new(),
                }
            };
            if round.is_empty() {
                break;
            }
            changes.retain(|change| !round.iter().any(|new| new.node_id == change.node_id));
            changes.extend(round);
            let _passes = self.settle_layout();
        }
        for change in changes {
            self.tasks.push(
                TaskSource::DomManipulation,
                super::Task::ContentVisibilityChange(change),
            );
        }
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering
    fn start_content_relevance_update(&mut self) {
        let world = self.world.borrow();
        if let Some(mut parsed) = world.main_document_mut() {
            parsed.doc_mut().start_content_relevance_update();
        }
    }

    // https://drafts.csswg.org/css-contain-2/#proximity-to-the-viewport
    pub(crate) fn shows_more_contents_next_update(&self) -> bool {
        self.world.borrow().main_document().is_some_and(|parsed| {
            parsed
                .document
                .base
                .layout()
                .content_visibility()
                .shows_more_contents_next_update()
        })
    }

    // https://drafts.csswg.org/css-sizing-4/#last-remembered
    fn update_last_remembered_sizes(&mut self) {
        let world = self.world.borrow();
        if let Some(mut parsed) = world.main_document_mut() {
            parsed.base_mut().update_last_remembered_sizes();
        }
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — "Recalculate styles and update layout for doc" runs before each gather, so a callback's style change is laid out and gathered again before the update paints.
    pub(crate) fn gather_and_broadcast_active_resize_observations(&mut self) {
        self.observations_pending.set(false);
        self.start_content_relevance_update();
        for _ in 0..RESIZE_OBSERVER_DEPTH_LIMIT {
            let _passes = self.settle_layout();
            self.determine_content_visibility();
            self.update_last_remembered_sizes();
            let mut delivered =
                self.fire_js_bool(crate::js::JsRealm::broadcast_resize_observations);
            delivered |= self
                .for_each_isolated_realm_bool(crate::js::JsRealm::broadcast_resize_observations);
            if !delivered {
                return;
            }
        }
        let _passes = self.settle_layout();
        let mut skipped = self.fire_js_bool(crate::js::JsRealm::has_pending_resize_observations);
        skipped |=
            self.for_each_isolated_realm_bool(crate::js::JsRealm::has_pending_resize_observations);
        if !skipped {
            return;
        }
        // https://drafts.csswg.org/resize-observer-1/#deliver-resize-error
        self.fire_js(crate::js::JsRealm::fire_resize_loop_error);
        self.for_each_isolated_realm(crate::js::JsRealm::fire_resize_loop_error);
    }

    // https://w3c.github.io/IntersectionObserver/#run-the-update-intersection-observations-steps
    pub(crate) fn run_update_intersection_observations(
        &mut self,
        now: Instant,
        implicit_clip: crate::js::ImplicitRootClip,
    ) {
        self.load_lazy_frames();
        let timestamp = self.performance_now_at(now);
        self.fire_js(|js| js.update_intersection_observations(timestamp, implicit_clip));
        self.for_each_isolated_realm(|js| {
            js.update_intersection_observations(timestamp, implicit_clip)
        });
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#lazy-load-intersection-observer
    fn load_lazy_frames(&mut self) {
        let mut world = self.world.borrow_mut();
        for container in world.waiting_frames() {
            let intersects = world
                .main_document()
                .is_some_and(|parsed| parsed.base().lazy_element_in_viewport(container));
            if intersects {
                world.resume_lazy_frame(container);
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — a rendering update runs the same steps for every realm of the document.
    fn for_each_isolated_realm(
        &mut self,
        operation: impl Fn(&crate::js::JsRealm) -> Result<(), crate::js::JsError>,
    ) {
        let realms: Vec<crate::task_queue::RealmId> = self.isolated_js.keys().copied().collect();
        for realm in realms {
            self.fire_realm(realm, &operation);
        }
    }

    // https://drafts.csswg.org/resize-observer-1/#broadcast-resize-notifications-h — the isolated realms report their own deliveries, which keep the document's loop running.
    fn for_each_isolated_realm_bool(
        &mut self,
        operation: impl Fn(&crate::js::JsRealm) -> Result<bool, crate::js::JsError>,
    ) -> bool {
        let realms: Vec<crate::task_queue::RealmId> = self.isolated_js.keys().copied().collect();
        let mut delivered = false;
        for realm in realms {
            let result = self.isolated_js.get(&realm).map(|(_, js)| operation(js));
            match result {
                Some(Ok(any)) => delivered |= any,
                Some(Err(_)) => self.record_event(crate::protocol::RendererEvent::ScriptFailed),
                None => {}
            }
        }
        delivered
    }
}
