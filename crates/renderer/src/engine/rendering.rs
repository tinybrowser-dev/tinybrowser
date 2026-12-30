use layout::BoxArea;
use std::time::{Duration, Instant};

use crate::protocol::FrameId;

use super::Engine;

// https://html.spec.whatwg.org/multipage/webappapis.html#rendering-opportunity — UA-defined: the 60 Hz cadence the spec names as its example.
pub(crate) const FRAME_INTERVAL: Duration = Duration::from_micros(16_667);

impl Engine {
    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering
    #[must_use]
    pub(crate) fn rendering_needed(&self) -> bool {
        self.frames
            .values()
            .any(crate::document::Document::rendering_needed)
            || self.screencast_needs_paint()
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#rendering-opportunity
    #[must_use]
    pub(crate) fn frame_deadline(&self) -> Option<Instant> {
        self.rendering_needed()
            .then(|| self.last_rendering + FRAME_INTERVAL)
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#rendering-opportunity
    #[must_use]
    pub(crate) fn rendering_due(&self, now: Instant) -> bool {
        self.rendering_needed() && now >= self.last_rendering + FRAME_INTERVAL
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering
    pub(crate) fn update_rendering_if_due(&mut self) -> bool {
        if self.rendering_due(self.runtime.now()) {
            self.update_rendering();
            return true;
        }
        false
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — "Let frameTimestamp be eventLoop's last render opportunity time"; every substep measures that one instant.
    pub(crate) fn update_rendering(&mut self) {
        let now = self.runtime.now();
        self.last_rendering = now;
        // https://drafts.csswg.org/web-animations-1/#update-animations-and-send-events
        self.runtime.advance_rendering_time(now);
        // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — "Filter non-renderable documents: Remove from docs any Document object doc for which ... doc is render-blocked."
        let documents = self.rendering_documents(now);
        for frame in &documents {
            if let Some(document) = self.frames.get_mut(frame) {
                document.run_resize_steps();
            }
        }
        for frame in &documents {
            if let Some(document) = self.frames.get_mut(frame) {
                document.run_scroll_steps();
            }
        }
        for frame in &documents {
            if let Some(document) = self.frames.get_mut(frame) {
                document.evaluate_media_queries();
            }
        }
        for frame in &documents {
            if let Some(document) = self.frames.get_mut(frame) {
                document.update_animations_and_send_events(now);
            }
        }
        // https://html.spec.whatwg.org/multipage/fullscreen.html#run-the-fullscreen-steps — no fullscreen element is exposed by this engine.
        for frame in &documents {
            if let Some(document) = self.frames.get_mut(frame) {
                document.run_animation_frame_callbacks(now);
            }
        }
        for frame in &documents {
            if let Some(document) = self.frames.get_mut(frame) {
                document.gather_and_broadcast_active_resize_observations();
            }
        }
        let implicit_clips = self.implicit_root_clips(&documents);
        for frame in &documents {
            let clip = implicit_clips
                .get(frame)
                .copied()
                .unwrap_or(crate::js::ImplicitRootClip::TopLevel);
            if let Some(document) = self.frames.get_mut(frame) {
                document.run_update_intersection_observations(now, clip);
            }
        }
        // https://w3c.github.io/paint-timing/#mark-paint-timing — no paint timing entry type is exposed by this engine.
        for frame in &documents {
            if let Some(document) = self.frames.get_mut(frame) {
                document.finish_rendering_update();
            }
        }
        self.reconcile_frames();
        self.screencast_after_rendering_update();
        for frame in &documents {
            if let Some(document) = self.frames.get_mut(frame) {
                document.refresh_hover();
            }
        }
    }

    // https://w3c.github.io/IntersectionObserver/#compute-the-intersection
    fn container_content_box(
        &self,
        parent_id: FrameId,
        container: crate::dom::tree::NodeId,
    ) -> Option<[f64; 4]> {
        let parent_doc = self.frames.get(&parent_id)?;
        let parent_world = parent_doc.world();
        let parent_world = parent_world.borrow();
        let quads = crate::js::element_client_quads(&parent_world, container, BoxArea::Content);
        crate::js::quads_bounds(&quads)
    }

    fn intersect_in_child(outer: [f64; 4], child: [f64; 4]) -> Option<[f64; 4]> {
        let v_left = child[0].max(outer[0]);
        let v_top = child[1].max(outer[1]);
        let v_right = child[2].min(outer[2]);
        let v_bottom = child[3].min(outer[3]);
        if v_left >= v_right || v_top >= v_bottom {
            return None;
        }
        Some([
            v_left - child[0],
            v_top - child[1],
            v_right - child[0],
            v_bottom - child[1],
        ])
    }

    fn frame_parent_relations(
        &self,
        documents: &[FrameId],
    ) -> Vec<(FrameId, Option<(FrameId, crate::dom::tree::NodeId)>)> {
        let shared = self.runtime.shared.lock();
        documents
            .iter()
            .map(|&frame| {
                let parent = shared
                    .tree
                    .parent(frame)
                    .and_then(|parent| shared.tree.container(frame).map(|c| (parent, c)));
                (frame, parent)
            })
            .collect()
    }

    // https://w3c.github.io/IntersectionObserver/#compute-the-intersection
    fn implicit_root_clips(
        &self,
        documents: &[FrameId],
    ) -> std::collections::HashMap<FrameId, crate::js::ImplicitRootClip> {
        type RectMap = std::collections::HashMap<FrameId, Option<[f64; 4]>>;
        let mut clips = std::collections::HashMap::with_capacity(documents.len());
        let (mut visible, mut top_viewports, mut iframe_clips): (RectMap, RectMap, RectMap) = (
            RectMap::with_capacity(documents.len()),
            RectMap::with_capacity(documents.len()),
            RectMap::with_capacity(documents.len()),
        );
        let mut top_origins = std::collections::HashMap::with_capacity(documents.len());
        for (frame, parent) in self.frame_parent_relations(documents) {
            let Some(document) = self.frames.get(&frame) else {
                continue;
            };
            let Some((parent_id, container)) = parent else {
                let rect = [
                    0.0,
                    0.0,
                    f64::from(document.viewport.width),
                    f64::from(document.viewport.height),
                ];
                visible.insert(frame, Some(rect));
                top_viewports.insert(frame, Some(rect));
                iframe_clips.insert(frame, None);
                top_origins.insert(frame, document.dial_initiator());
                clips.insert(frame, crate::js::ImplicitRootClip::TopLevel);
                continue;
            };
            let top_origin = top_origins
                .get(&parent_id)
                .cloned()
                .unwrap_or_else(|| document.dial_initiator());
            let cross_origin = top_origin != document.dial_initiator();
            top_origins.insert(frame, top_origin);
            let container_box = self.container_content_box(parent_id, container);
            let child_visible = visible
                .get(&parent_id)
                .copied()
                .flatten()
                .zip(container_box)
                .and_then(|(outer, child)| Self::intersect_in_child(outer, child));
            let child_top = top_viewports
                .get(&parent_id)
                .copied()
                .flatten()
                .zip(container_box)
                .map(|(top, child)| {
                    [
                        top[0] - child[0],
                        top[1] - child[1],
                        top[2] - child[0],
                        top[3] - child[1],
                    ]
                });
            let child_iframe_clip = container_box.and_then(|child| {
                let outer = iframe_clips
                    .get(&parent_id)
                    .copied()
                    .flatten()
                    .unwrap_or(child);
                Self::intersect_in_child(outer, child)
            });
            visible.insert(frame, child_visible);
            top_viewports.insert(frame, child_top);
            iframe_clips.insert(frame, child_iframe_clip);
            let clip = match (cross_origin, child_visible, child_top, child_iframe_clip) {
                (true, Some(rect), _, _) => crate::js::ImplicitRootClip::CrossOrigin { rect },
                (false, _, Some(top_viewport), Some(ancestor_clip)) => {
                    crate::js::ImplicitRootClip::SameOrigin {
                        top_viewport,
                        ancestor_clip,
                    }
                }
                _ => crate::js::ImplicitRootClip::ClippedOut { cross_origin },
            };
            clips.insert(frame, clip);
        }
        clips
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — a container document sorts before its children, and siblings sort in the shadow-including tree order of their containers. A document with no container (an auxiliary browsing context) may sort anywhere, so it starts its own tree.
    fn rendering_documents(&mut self, now: Instant) -> Vec<FrameId> {
        let tree = self.runtime.shared.lock();
        let mut ordered = Vec::with_capacity(self.frames.len());
        let mut pending: Vec<FrameId> = self
            .frames
            .keys()
            .copied()
            .filter(|frame| tree.tree.parent(*frame).is_none())
            .rev()
            .collect();
        while let Some(frame) = pending.pop() {
            ordered.push(frame);
            pending.extend(
                tree.tree
                    .children(frame)
                    .iter()
                    .rev()
                    .copied()
                    .filter(|child| self.frames.contains_key(child)),
            );
        }
        debug_assert_eq!(
            ordered.len(),
            self.frames.len(),
            "every document is reachable from a document with no container"
        );
        ordered.retain(|frame| {
            !self
                .frames
                .get_mut(frame)
                .expect("every ordered frame comes from self.frames")
                .is_render_blocked(now)
        });
        ordered
    }
}
#[cfg(test)]
mod tests {
    use super::Engine;
    use crate::protocol::{FrameId, Mount, ResponseHead, TabState};
    use crate::test_services::{ManualClock, NullServices, TickingClock};
    use std::sync::Arc;
    use url::Url;

    fn clocked_engine() -> (Engine, Arc<ManualClock>) {
        let clock = Arc::new(ManualClock::new());
        let services: Arc<dyn crate::BrowserServices> =
            Arc::new(NullServices::with_clock(rt::Clock::new(Arc::clone(&clock))));
        let engine = Engine::new(
            services,
            Arc::new(crate::js::Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
            &crate::Fonts::system(),
        );
        (engine, clock)
    }

    fn mount(engine: &mut Engine, body: &str) {
        engine
            .mount_frame(
                FrameId::MAIN,
                &Mount {
                    head: ResponseHead::local(
                        Url::parse("https://example.test/").expect("URL"),
                        Some("text/html".to_owned()),
                        None,
                    ),
                    tab: TabState::default(),
                    body: body.as_bytes().to_vec(),
                },
            )
            .expect("mount");
    }

    fn eval(engine: &mut Engine, source: &str) -> String {
        engine.eval_in(FrameId::MAIN, source).expect("evaluate")
    }

    fn document_changes(engine: &Engine) -> bool {
        let document = engine.frames.get(&FrameId::MAIN).expect("main frame");
        let world = document.world();
        let world = world.borrow();
        world
            .main_document()
            .expect("main document")
            .document
            .base
            .has_changes()
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — "update animations and send events" comes before "run the animation frame callbacks", so a transition a callback starts is created by the update's later resize observer layout and reported by the next update.
    #[test]
    fn a_transition_started_in_an_animation_frame_callback_waits_for_the_next_frame() {
        let (mut engine, clock) = clocked_engine();
        mount(
            &mut engine,
            "<!doctype html><div id=box style='width:10px;transition:width 1s linear'></div>",
        );
        let _ = engine.drain_ready();
        eval(
            &mut engine,
            "window.events = 0;\
             const box = document.getElementById('box');\
             box.addEventListener('transitionrun', () => { events += 1; });\
             requestAnimationFrame(() => { box.style.width = '50px'; })",
        );
        clock.advance_ms(20);
        engine.update_rendering();
        assert_eq!(
            eval(&mut engine, "String(events)"),
            "0",
            "the update's animation step runs before the callbacks, so it cannot report a transition the callback has not created yet"
        );
        assert!(
            !document_changes(&engine),
            "the resize observer loop's style and layout pass consumes the callback's change in the same update"
        );
        clock.advance_ms(20);
        engine.update_rendering();
        assert_eq!(
            eval(&mut engine, "String(events)"),
            "1",
            "the next update's animation step creates the transition and dispatches its event"
        );
    }

    // https://html.spec.whatwg.org/multipage/dom.html#render-blocked
    // https://html.spec.whatwg.org/multipage/semantics.html#the-link-element
    #[test]
    fn a_render_blocking_stylesheet_suppresses_the_frame_until_the_timeout() {
        for (link, blocking_message) in [
            (
                "<link rel=stylesheet blocking=render href=https://example.test/a.css>",
                "a pending render-blocking style sheet suppresses the update",
            ),
            (
                "<link rel=stylesheet href=https://example.test/a.css>",
                "the parser created the style sheet link, so it blocks rendering until its UA-defined timeout",
            ),
        ] {
            let clock = Arc::new(ManualClock::new());
            let services: Arc<dyn crate::BrowserServices> =
                Arc::new(NullServices::hanging_dial_on_clock(
                    Arc::new(std::sync::atomic::AtomicBool::new(false)),
                    Arc::new(std::sync::atomic::AtomicBool::new(false)),
                    rt::Clock::new(Arc::clone(&clock)),
                ));
            let mut engine = Engine::new(
                services,
                Arc::new(crate::js::Stop::new()),
                Arc::new(tokio::sync::Notify::new()),
                net::ValidIdentity::default(),
                &crate::Fonts::system(),
            );
            mount(
                &mut engine,
                &format!(
                    "<!doctype html>\
                     <script>window.frames = 0; requestAnimationFrame(() => {{ frames += 1; }})</script>{link}"
                ),
            );
            let _ = engine.drain_ready();
            clock.advance_ms(20);
            engine.update_rendering();
            assert_eq!(
                eval(&mut engine, "String(frames)"),
                "0",
                "{blocking_message}"
            );
            clock.advance_ms(5_000);
            engine.update_rendering();
            assert_eq!(
                eval(&mut engine, "String(frames)"),
                "1",
                "the UA-defined timeout stops a stuck render-blocking resource from suppressing rendering forever"
            );
        }
    }

    // https://html.spec.whatwg.org/multipage/dom.html#allows-adding-render-blocking-elements — only an active parser can still add a body, so removing the body after load must not re-enter the pre-body render-blocked phase.
    #[test]
    fn removing_the_body_after_load_does_not_render_block_the_page() {
        let (mut engine, clock) = clocked_engine();
        mount(&mut engine, "<!doctype html><body><p>body</p></body>");
        let _ = engine.drain_ready();
        eval(
            &mut engine,
            "window.frames = 0;\
             requestAnimationFrame(() => { frames += 1; });\
             document.body.remove()",
        );
        clock.advance_ms(20);
        engine.update_rendering();
        assert_eq!(
            eval(&mut engine, "String(frames)"),
            "1",
            "the parser has finished, so the missing body is not a render-blocking element set"
        );
    }

    // https://html.spec.whatwg.org/multipage/dom.html#render-blocked — a document whose render-blocking resource outlived the UA-defined timeout is no longer render-blocked, so its consumed invalidation must let the frame loop idle.
    #[test]
    fn a_timed_out_render_blocking_stylesheet_lets_the_frame_loop_idle() {
        let clock = Arc::new(ManualClock::new());
        let services: Arc<dyn crate::BrowserServices> =
            Arc::new(NullServices::hanging_dial_on_clock(
                Arc::new(std::sync::atomic::AtomicBool::new(false)),
                Arc::new(std::sync::atomic::AtomicBool::new(false)),
                rt::Clock::new(Arc::clone(&clock)),
            ));
        let mut engine = Engine::new(
            services,
            Arc::new(crate::js::Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
            &crate::Fonts::system(),
        );
        mount(
            &mut engine,
            "<!doctype html><link rel=stylesheet blocking=render href=https://example.test/a.css>\
             <p>blocked</p>",
        );
        let _ = engine.drain_ready();
        clock.advance_ms(5_000);
        engine.update_rendering();
        assert!(
            !engine.rendering_needed(),
            "a timed-out render-blocking resource must not keep the frame loop alive"
        );
        assert_eq!(engine.frame_deadline(), None, "the page must idle");
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#rendering-opportunity — a page with no callbacks, no animations, no observers, and a clean layout gets no frame deadline.
    #[test]
    fn an_idle_document_asks_for_no_rendering_step() {
        let (mut engine, clock) = clocked_engine();
        mount(&mut engine, "<!doctype html><p>idle</p>");
        let _ = engine.drain_ready();
        clock.advance_ms(20);
        let _ = engine.drain_ready();
        assert!(
            !engine.rendering_needed(),
            "an idle page must not report rendering work"
        );
        assert_eq!(
            engine.frame_deadline(),
            None,
            "an idle page must not schedule a frame"
        );
        assert!(
            !engine.has_ready_work(),
            "an idle page must let the event loop sleep"
        );
    }

    // https://html.spec.whatwg.org/multipage/imagebitmap-and-animations.html#run-the-animation-frame-callbacks — child frames share the event loop, so the engine's frame runs their callbacks too.
    #[test]
    fn a_child_frames_animation_frame_callback_runs_in_the_same_event_loop() {
        let (mut engine, clock) = clocked_engine();
        mount(&mut engine, "<!doctype html><iframe id=f></iframe>");
        let _ = engine.drain_ready();
        eval(
            &mut engine,
            "window.got = 'none';\
             window.addEventListener('message', event => { window.got = String(event.data); });",
        );
        let _ = engine.drain_ready();
        eval(
            &mut engine,
            "const doc = document.getElementById('f').contentDocument;\
             doc.open();\
             doc.write('<!doctype html><script>requestAnimationFrame(t => parent.postMessage(\"raf\", \"*\"))<\\/script>');\
             doc.close();",
        );
        let _ = engine.drain_ready();
        clock.advance_ms(20);
        let _ = engine.drain_ready();
        clock.advance_ms(20);
        let _ = engine.drain_ready();
        assert_eq!(eval(&mut engine, "window.got"), "raf");
    }

    // https://drafts.csswg.org/web-animations-1/#update-animations-and-send-events — an idle drain step resolves layout after load, but only the rendering update's "update animations and send events" step dispatches the transition it creates.
    #[test]
    fn a_transition_started_after_load_waits_for_the_rendering_update() {
        let (mut engine, clock) = clocked_engine();
        mount(
            &mut engine,
            "<!doctype html><div id=box style='width:10px;transition:width 1s linear'></div>",
        );
        let _ = engine.drain_ready();
        eval(
            &mut engine,
            "window.events = 0;\
             box.addEventListener('transitionrun', () => { events += 1; });\
             box.style.width = '100px'",
        );
        let _ = engine.drain_ready();
        assert_eq!(
            eval(&mut engine, "String(events)"),
            "0",
            "the idle drain step resolves layout, but dispatching the event there skips the frame interval and the rendering step's ordering"
        );
        clock.advance_ms(20);
        let _ = engine.drain_ready();
        assert_eq!(
            eval(&mut engine, "String(events)"),
            "1",
            "the rendering update dispatches the queued event"
        );
    }

    // https://drafts.csswg.org/web-animations-1/#update-animations-and-send-events — a transition created by the style change is reported by the next rendering update's "update animations and send events", before that update's animation frame callbacks.
    #[test]
    fn a_transition_event_dispatches_inside_the_rendering_update() {
        let (mut engine, clock) = clocked_engine();
        mount(
            &mut engine,
            "<!doctype html><div id=box style='width:10px;transition:width 1s linear'></div>",
        );
        let _ = engine.drain_ready();
        eval(
            &mut engine,
            "window.order = [];\
             const box = document.getElementById('box');\
             box.addEventListener('transitionrun', () => order.push('transitionrun'));\
             box.style.width = '100px';\
             requestAnimationFrame(() => order.push('frame'))",
        );
        clock.advance_ms(20);
        let _ = engine.drain_ready();
        assert_eq!(
            eval(&mut engine, "order.join()"),
            "transitionrun,frame",
            "the queued transition event is dispatched by the rendering update that creates it, before the same update's animation frame callbacks; queueing it as a later task would order the frame first"
        );
    }

    // https://drafts.csswg.org/web-animations-1/#update-animations-and-send-events — a style resolve outside the rendering update can cancel the last transition and queue its event, so the event queue itself is pending rendering work.
    #[test]
    fn a_cancelled_transition_keeps_the_document_due_for_a_frame() {
        let (mut engine, clock) = clocked_engine();
        mount(
            &mut engine,
            "<!doctype html><div id=box style='width:10px;transition:width 1s linear'></div>",
        );
        let _ = engine.drain_ready();
        eval(
            &mut engine,
            "window.cancels = 0; document.getElementById('box').style.width = '100px'",
        );
        clock.advance_ms(20);
        let _ = engine.drain_ready();
        eval(
            &mut engine,
            "const box = document.getElementById('box');\
             box.addEventListener('transitioncancel', () => { cancels += 1; });\
             box.style.display = 'none';\
             getComputedStyle(box).width",
        );
        assert!(
            engine.rendering_needed(),
            "the forced resolve cancelled the transition and emptied its set, so only the queued transitioncancel can still report rendering work"
        );
        clock.advance_ms(20);
        let _ = engine.drain_ready();
        assert_eq!(
            eval(&mut engine, "String(cancels)"),
            "1",
            "the frame the pending event scheduled dispatches it"
        );
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — the loop recalculates styles and layout before each gather, so a callback that resizes its own target is observed again in the same rendering update.
    #[test]
    fn a_resize_observer_callback_is_observed_again_after_its_style_change() {
        let (mut engine, clock) = clocked_engine();
        mount(
            &mut engine,
            "<!doctype html><div id=box style='width:10px;height:10px'></div>",
        );
        let _ = engine.drain_ready();
        eval(
            &mut engine,
            "window.sizes = [];\
             new ResizeObserver(entries => {\
               const entry = entries[0];\
               sizes.push(entry.contentRect.width);\
               if (entry.contentRect.width < 20) { entry.target.style.width = '30px'; }\
             }).observe(document.getElementById('box'))",
        );
        clock.advance_ms(20);
        let _ = engine.drain_ready();
        assert_eq!(
            eval(&mut engine, "sizes.join()"),
            "10,30",
            "the loop gathers again after the callback's style change, so the new size is delivered by the same rendering update; stopping after one round reports only the first size"
        );
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — the loop reports only observations the final gather skipped, so a loop that converges on its last round must not deliver the error.
    #[test]
    fn a_resize_observer_loop_that_converges_on_the_last_round_reports_no_error() {
        let (mut engine, clock) = clocked_engine();
        mount(
            &mut engine,
            "<!doctype html><div id=box style='width:10px;height:10px'></div>",
        );
        let _ = engine.drain_ready();
        eval(
            &mut engine,
            "window.errors = 0;\
             addEventListener('error', event => {\
               if (String(event.message).includes('ResizeObserver')) { errors += 1; }\
             });\
             new ResizeObserver(entries => {\
               const entry = entries[0];\
               const width = entry.contentRect.width;\
               if (width < 50) { entry.target.style.width = (width + 10) + 'px'; }\
             }).observe(document.getElementById('box'))",
        );
        clock.advance_ms(20);
        let _ = engine.drain_ready();
        assert_eq!(
            eval(&mut engine, "String(errors)"),
            "0",
            "the fifth round delivers the final size and the callback leaves it, so no observation was skipped"
        );
    }

    // https://drafts.csswg.org/css-animations-1/#events — a finished finite animation held by `forwards` is not finishing, even while an infinite animation keeps the document's animation flag set.
    #[test]
    fn a_finished_forwards_animation_does_not_keep_the_frame_loop_alive() {
        let (mut engine, clock) = clocked_engine();
        mount(
            &mut engine,
            "<!doctype html><style>\
             @keyframes fade { from { opacity: 1 } to { opacity: 0 } }\
             @keyframes grow { from { width: 10px } to { width: 20px } }\
             #box { animation: fade 10s linear infinite, grow 100ms linear forwards }\
             </style><div id=box></div>",
        );
        let _ = engine.drain_ready();
        clock.advance_ms(200);
        let _ = engine.drain_ready();
        assert!(
            !engine.rendering_needed(),
            "the finite animation finished and the infinite one is excluded, so no style resolve is owed"
        );
        assert_eq!(engine.frame_deadline(), None, "the page must idle");
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering
    // https://drafts.csswg.org/css-animations-1/#events
    #[test]
    fn removing_the_document_element_ends_the_rendering_work() {
        for (body, active_before, message) in [
            (
                "<!doctype html><p>gone</p>",
                false,
                "a document with no root element has no layout work left, so a demand-driven frame loop must not keep scheduling frames",
            ),
            (
                "<!doctype html><style>@keyframes grow { from { width: 10px } to { width: 100px } }\
                 #box { animation: grow 10s linear }</style><div id=box></div>",
                true,
                "no node remains in the document, so the animation set must be dropped with the tree",
            ),
        ] {
            let (mut engine, clock) = clocked_engine();
            mount(&mut engine, body);
            let _ = engine.drain_ready();
            clock.advance_ms(20);
            let _ = engine.drain_ready();
            if active_before {
                assert!(
                    engine.rendering_needed(),
                    "the finite animation asks for frames"
                );
            }
            eval(&mut engine, "document.documentElement.remove()");
            clock.advance_ms(20);
            let _ = engine.drain_ready();
            assert!(!engine.rendering_needed(), "{message}");
            assert_eq!(engine.frame_deadline(), None, "the page must idle");
        }
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — "run the animation frame callbacks" and "run the update intersection observations steps" are passed the same "relative high resolution time", so one rendering update measures its clock once.
    #[test]
    fn one_frame_time_reaches_every_substep() {
        let clock = Arc::new(TickingClock::new());
        let services: Arc<dyn crate::BrowserServices> =
            Arc::new(NullServices::with_clock(rt::Clock::new(Arc::clone(&clock))));
        let mut engine = Engine::new(
            services,
            Arc::new(crate::js::Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
            &crate::Fonts::system(),
        );
        mount(
            &mut engine,
            "<!doctype html><div id=target style='width:10px;height:10px'></div>",
        );
        let _ = engine.drain_ready();
        eval(
            &mut engine,
            "window.times = {};\
             new IntersectionObserver(entries => { times.intersection = entries[0].time; })\
               .observe(document.getElementById('target'));\
             requestAnimationFrame(time => { times.frame = time; })",
        );
        engine.update_rendering();
        let frame = eval(&mut engine, "String(times.frame)");
        let intersection = eval(&mut engine, "String(times.intersection)");
        assert_eq!(
            frame, intersection,
            "a clock that advances on every read makes a per-substep performance.now() impossible to miss: the animation frame callback and the intersection observation must both measure the update's one frame time"
        );
    }

    #[test]
    fn inert_document_selector_queries_allocate_no_element_style_slots() {
        let mut standalone = layout::StandaloneDocument::new(layout::DocumentConfig::default());
        let mut doc = standalone.as_mut();
        let root = doc.root_node().id;
        let (div, span) = {
            let mut mutator = doc.mutate();
            let html = mutator.create_element(dom::qual_name!("html"), vec![]);
            let body = mutator.create_element(dom::qual_name!("body"), vec![]);
            let div = mutator.create_element(
                dom::qual_name!("div"),
                vec![dom::Attribute {
                    name: dom::qual_name!("class"),
                    value: "box".into(),
                }],
            );
            let span = mutator.create_element(
                dom::qual_name!("span"),
                vec![dom::Attribute {
                    name: dom::qual_name!("id"),
                    value: "leaf".into(),
                }],
            );
            mutator.append_children(div, &[span]);
            mutator.append_children(body, &[div]);
            mutator.append_children(html, &[body]);
            mutator.append_children(root, &[html]);
            (div, span)
        };
        assert_eq!(doc.styles().len(), 1);
        assert_eq!(
            doc.query_selector(".box > #leaf").expect("valid selector"),
            Some(span)
        );
        assert_eq!(
            doc.query_selector_all("div, span")
                .expect("valid selector")
                .as_slice(),
            &[div, span]
        );
        assert!(
            doc.as_ref()
                .matches_selector(span, "#leaf")
                .expect("valid selector")
        );
        assert_eq!(doc.styles().len(), 1);
        assert!(doc.layout().is_empty());
        assert!(doc.as_ref().fragment_tree().is_empty());
        assert!(
            std::mem::size_of::<dom::ElementData>() <= 128,
            "ElementData size regressed to {} bytes",
            std::mem::size_of::<dom::ElementData>()
        );
        assert!(
            std::mem::size_of::<dom::Node>() <= 192,
            "Node size regressed to {} bytes",
            std::mem::size_of::<dom::Node>()
        );
    }

    #[test]
    fn layout_table_and_fragment_tree_lifecycle() {
        let mut standalone = layout::StandaloneDocument::new(layout::DocumentConfig::default());
        let mut doc = standalone.as_mut();
        doc.set_viewport(dom::shell::Viewport::new(
            800,
            600,
            1.0,
            dom::shell::ColorScheme::Light,
        ));
        let root = doc.root_node().id;
        let fc_box = {
            let mut mutator = doc.mutate();
            let html = mutator.create_element(
                dom::qual_name!("html"),
                vec![dom::Attribute {
                    name: dom::qual_name!("style"),
                    value: "display: block;".into(),
                }],
            );
            let body = mutator.create_element(
                dom::qual_name!("body"),
                vec![dom::Attribute {
                    name: dom::qual_name!("style"),
                    value: "display: flex; margin: 0;".into(),
                }],
            );
            let fc_box = mutator.create_element(
                dom::qual_name!("div"),
                vec![dom::Attribute {
                    name: dom::qual_name!("style"),
                    value: "display: flow-root; width: 120px; height: 80px;".into(),
                }],
            );
            mutator.append_children(body, &[fc_box]);
            mutator.append_children(html, &[body]);
            mutator.append_children(root, &[html]);
            fc_box
        };
        assert!(doc.layout().is_empty());
        assert!(doc.as_ref().fragment_tree().is_empty());

        doc.resolve_at_time_origin();
        assert!(!doc.layout().is_empty());
        assert!(!doc.as_ref().fragment_tree().is_empty());
        assert_eq!(doc.layout().final_layout(fc_box).size.width, 120.0);
        let frag = doc
            .as_ref()
            .fragment_tree()
            .fragment_for_node(fc_box)
            .expect("fc_box fragment");
        assert_eq!(frag.final_layout.size.width, 120.0);
        assert_eq!(frag.final_layout.size.height, 80.0);
        assert_eq!(doc.element_from_point(50.0, 40.0), Some(fc_box));

        {
            let mut mutator = doc.mutate();
            mutator.set_style_property(fc_box, "width", "240px");
        }
        doc.resolve_at_time_origin();
        assert_eq!(doc.layout().final_layout(fc_box).size.width, 240.0);
        assert_eq!(
            doc.as_ref()
                .fragment_tree()
                .fragment_for_node(fc_box)
                .expect("fc_box fragment")
                .final_layout
                .size
                .width,
            240.0
        );

        doc.drop_rendering_state();
        assert!(doc.layout().is_empty());
        assert!(doc.as_ref().fragment_tree().is_empty());

        doc.resolve_at_time_origin();
        assert!(!doc.layout().is_empty());
        assert!(!doc.as_ref().fragment_tree().is_empty());
        assert_eq!(
            doc.as_ref()
                .fragment_tree()
                .fragment_for_node(fc_box)
                .expect("fc_box fragment")
                .final_layout
                .size
                .width,
            240.0
        );
    }
}
