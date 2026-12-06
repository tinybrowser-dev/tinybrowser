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
    pub(crate) fn update_rendering_if_due(&mut self) {
        if self.rendering_due(self.runtime.now()) {
            self.update_rendering();
        }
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
                document.update_animations_and_send_events();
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
        for frame in &documents {
            if let Some(document) = self.frames.get_mut(frame) {
                document.run_update_intersection_observations(now);
            }
        }
        // https://w3c.github.io/paint-timing/#mark-paint-timing — no paint timing entry type is exposed by this engine.
        for frame in &documents {
            if let Some(document) = self.frames.get_mut(frame) {
                document.adopt_js_work();
            }
        }
        self.reconcile_frames();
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
            self.frames
                .get_mut(frame)
                .is_none_or(|document| !document.is_render_blocked(now))
        });
        ordered
    }
}
#[cfg(test)]
mod tests {
    use super::{Engine, FRAME_INTERVAL};
    use crate::protocol::{FrameId, Mount, ResponseHead, TabState};
    use crate::test_services::{ManualClock, NullServices, TickingClock};
    use std::sync::Arc;
    use std::time::Duration;
    use url::Url;

    fn engine() -> Engine {
        Engine::new(
            Arc::new(NullServices::default()),
            Arc::new(crate::js::Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
        )
    }

    fn clocked_engine() -> (Engine, Arc<ManualClock>) {
        let clock = Arc::new(ManualClock::new());
        let services: Arc<dyn crate::BrowserServices> = Arc::new(NullServices::with_clock(
            net::Clock::new(Arc::clone(&clock)),
        ));
        let engine = Engine::new(
            services,
            Arc::new(crate::js::Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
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

    // https://html.spec.whatwg.org/multipage/imagebitmap-and-animations.html#run-the-animation-frame-callbacks — the map is snapshotted, so a callback requested during a run is not called until the next rendering opportunity.
    #[test]
    fn a_callback_requested_inside_a_callback_runs_next_frame() {
        let (mut engine, clock) = clocked_engine();
        mount(&mut engine, "<!doctype html><p>nested</p>");
        let _ = engine.drain_ready();
        eval(
            &mut engine,
            "window.stamps = [];\
             requestAnimationFrame(function first(time) {\
               stamps.push(time);\
               requestAnimationFrame(function second(later) { stamps.push(later); });\
             })",
        );
        clock.advance_ms(20);
        let _ = engine.drain_ready();
        assert_eq!(
            eval(&mut engine, "String(stamps.length)"),
            "1",
            "a callback added during the run must wait for the next frame"
        );
        clock.advance_ms(20);
        let _ = engine.drain_ready();
        assert_eq!(
            eval(&mut engine, "String(stamps.length)"),
            "2",
            "the nested callback runs on the next frame"
        );
        assert_eq!(
            eval(&mut engine, "String(stamps[1] > stamps[0])"),
            "true",
            "the next frame runs later than the frame that requested it"
        );
    }

    // https://html.spec.whatwg.org/multipage/imagebitmap-and-animations.html#dom-animationframeprovider-cancelanimationframe — a handle stays live until its callback runs, so cancelling a later callback from an earlier one in the same frame skips it.
    #[test]
    fn cancelling_a_later_callback_during_a_frame_skips_it() {
        let (mut engine, clock) = clocked_engine();
        mount(&mut engine, "<!doctype html><p>cancel</p>");
        let _ = engine.drain_ready();
        eval(
            &mut engine,
            "window.order = [];\
             window.later = 0;\
             requestAnimationFrame(() => { order.push('first'); cancelAnimationFrame(later); });\
             later = requestAnimationFrame(() => { order.push('second'); })",
        );
        clock.advance_ms(20);
        let _ = engine.drain_ready();
        assert_eq!(eval(&mut engine, "order.join()"), "first");
    }

    // https://html.spec.whatwg.org/multipage/imagebitmap-and-animations.html#run-the-animation-frame-callbacks — every callback in one frame receives the same timestamp, sampled once when the frame starts.
    #[test]
    fn every_callback_in_a_frame_receives_one_timestamp() {
        let mut engine = engine();
        mount(&mut engine, "<!doctype html><p>timestamp</p>");
        let _ = engine.drain_ready();
        eval(
            &mut engine,
            "window.stamps = [];\
             requestAnimationFrame(time => {\
               stamps.push(time);\
               const until = Date.now() + 25;\
               while (Date.now() < until) {}\
             });\
             requestAnimationFrame(time => stamps.push(time))",
        );
        std::thread::sleep(Duration::from_millis(20));
        let _ = engine.drain_ready();
        assert_eq!(
            eval(&mut engine, "String(stamps.length)"),
            "2",
            "both callbacks run in one frame"
        );
        assert_eq!(
            eval(&mut engine, "String(stamps[0] === stamps[1])"),
            "true",
            "the timestamp is sampled once per frame, so a slow first callback cannot desynchronize the second (per-callback performance.now() would)"
        );
    }

    // https://html.spec.whatwg.org/multipage/dom.html#render-blocked — a pending render-blocking style sheet removes the document from the update, and the UA-defined timeout ends that suppression.
    #[test]
    fn a_render_blocking_stylesheet_suppresses_the_frame_until_the_timeout() {
        let clock = Arc::new(ManualClock::new());
        let services: Arc<dyn crate::BrowserServices> =
            Arc::new(NullServices::hanging_dial_on_clock(
                Arc::new(std::sync::atomic::AtomicBool::new(false)),
                Arc::new(std::sync::atomic::AtomicBool::new(false)),
                net::Clock::new(Arc::clone(&clock)),
            ));
        let mut engine = Engine::new(
            services,
            Arc::new(crate::js::Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
        );
        mount(
            &mut engine,
            "<!doctype html><link rel=stylesheet blocking=render href=https://example.test/a.css>\
             <script>window.frames = 0; requestAnimationFrame(() => { frames += 1; })</script>",
        );
        let _ = engine.drain_ready();
        clock.advance_ms(20);
        engine.update_rendering();
        assert_eq!(
            eval(&mut engine, "String(frames)"),
            "0",
            "a pending render-blocking style sheet suppresses the update"
        );
        clock.advance_ms(5_000);
        engine.update_rendering();
        assert_eq!(
            eval(&mut engine, "String(frames)"),
            "1",
            "the UA-defined timeout stops a stuck render-blocking resource from suppressing rendering forever"
        );
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — "gather/broadcast active resize observations" and "run the update intersection observations steps" come after "run the animation frame callbacks".
    #[test]
    fn intersection_observations_run_after_animation_frame_callbacks() {
        let (mut engine, clock) = clocked_engine();
        mount(
            &mut engine,
            "<!doctype html><div id=target style='width:10px;height:10px'></div>",
        );
        let _ = engine.drain_ready();
        eval(
            &mut engine,
            "window.order = [];\
             const observer = new IntersectionObserver(() => order.push('intersection'));\
             observer.observe(document.getElementById('target'));\
             requestAnimationFrame(() => order.push('frame'))",
        );
        clock.advance_ms(20);
        let _ = engine.drain_ready();
        assert_eq!(eval(&mut engine, "order.join()"), "frame,intersection");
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
        assert_eq!(
            FRAME_INTERVAL,
            Duration::from_micros(16_667),
            "the rendering opportunity is the UA-defined 60 Hz cadence"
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

    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — removing the document element leaves no tree, so the rendering step must consume its pending layout and let the frame loop idle.
    #[test]
    fn removing_the_document_element_ends_the_rendering_work() {
        let (mut engine, clock) = clocked_engine();
        mount(&mut engine, "<!doctype html><p>gone</p>");
        let _ = engine.drain_ready();
        eval(&mut engine, "document.documentElement.remove()");
        clock.advance_ms(20);
        let _ = engine.drain_ready();
        assert!(
            !engine.rendering_needed(),
            "a document with no root element has no layout work left, so a demand-driven frame loop must not keep scheduling frames"
        );
        assert_eq!(engine.frame_deadline(), None, "the page must idle");
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — "run the animation frame callbacks" and "run the update intersection observations steps" are passed the same "relative high resolution time", so one rendering update measures its clock once.
    #[test]
    fn one_frame_time_reaches_every_substep() {
        let clock = Arc::new(TickingClock::new());
        let services: Arc<dyn crate::BrowserServices> = Arc::new(NullServices::with_clock(
            net::Clock::new(Arc::clone(&clock)),
        ));
        let mut engine = Engine::new(
            services,
            Arc::new(crate::js::Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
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
}
