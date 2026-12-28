// https://html.spec.whatwg.org/multipage/urls-and-fetching.html#lazy-loading-attributes

use std::collections::HashMap;

use enumerated::Enumerated;

use crate::dom::tree::{NodeId, attr, is_html_element};
use crate::protocol::FrameId;

use super::world::{FrameNavigation, NavigationTarget, World};

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#current-navigation-was-lazy-loaded
#[derive(Default)]
pub(crate) struct LazyFrames {
    lazy_loaded: HashMap<NodeId, LazyNavigation>,
}

// https://html.spec.whatwg.org/multipage/urls-and-fetching.html#lazy-load-resumption-steps
enum LazyNavigation {
    Waiting(Box<FrameNavigation>),
    Resumed,
}

impl LazyFrames {
    pub(crate) fn clear(&mut self) {
        self.lazy_loaded.clear();
    }

    pub(crate) fn retain(&mut self, keep: impl Fn(NodeId) -> bool) {
        self.lazy_loaded.retain(|container, _| keep(*container));
    }

    pub(crate) fn forget(&mut self, container: NodeId) {
        self.lazy_loaded.remove(&container);
    }

    fn wait(&mut self, container: NodeId, navigation: FrameNavigation) {
        self.lazy_loaded
            .insert(container, LazyNavigation::Waiting(Box::new(navigation)));
    }

    fn resume(&mut self, container: NodeId) -> Option<FrameNavigation> {
        let navigation = self.lazy_loaded.get_mut(&container)?;
        match std::mem::replace(navigation, LazyNavigation::Resumed) {
            LazyNavigation::Waiting(navigation) => Some(*navigation),
            LazyNavigation::Resumed => None,
        }
    }

    fn waiting(&self) -> impl Iterator<Item = NodeId> {
        self.lazy_loaded
            .iter()
            .filter(|(_, navigation)| matches!(navigation, LazyNavigation::Waiting(_)))
            .map(|(container, _)| *container)
    }
}

impl World {
    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#will-lazy-load-element-steps
    pub(crate) fn will_lazy_load_frame(&self, container: NodeId) -> bool {
        self.scripting_enabled_for(container)
            && self.document(container).is_some_and(|parsed| {
                let base = parsed.base();
                is_html_element(base, container, "iframe")
                    && attr(base, container, "loading")
                        .is_some_and(|value| value.eq_ignore_ascii_case("lazy"))
            })
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#process-the-iframe-attributes — initialInsertion is true
    pub(crate) fn process_inserted_frame(&self, container: NodeId) {
        self.doc_mut().state.lazy_frames.forget(container);
        if !self.will_lazy_load_frame(container) {
            return;
        }
        if let Some(navigation) = self.inserted_frame_navigation(container) {
            self.wait_to_navigate_frame(container, navigation);
        }
    }

    fn inserted_frame_navigation(&self, container: NodeId) -> Option<FrameNavigation> {
        let (srcdoc, src, referrer_policy) = {
            let parsed = self.document(container)?;
            let base = parsed.base();
            (
                attr(base, container, "srcdoc").map(ToOwned::to_owned),
                attr(base, container, "src").map(ToOwned::to_owned),
                attr(base, container, "referrerpolicy").and_then(net::ReferrerPolicy::parse),
            )
        };
        let target = NavigationTarget::Container(container);
        if let Some(markup) = srcdoc {
            return Some(FrameNavigation::srcdoc(target, markup));
        }
        // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#shared-attribute-processing-steps-for-iframe-and-frame-elements
        let src = src.filter(|src| !src.is_empty())?;
        let url = self.encoding_parse_url(&src)?;
        // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#matches-about:blank
        if url.scheme() == "about" && url.path() == "blank" {
            return None;
        }
        Some(FrameNavigation::get(target, src).with_referrer_policy(referrer_policy))
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#process-the-iframe-attributes — initialInsertion is false
    pub(crate) fn process_changed_frame(&mut self, container: NodeId, navigation: FrameNavigation) {
        self.doc_mut().state.lazy_frames.forget(container);
        if self.will_lazy_load_frame(container) {
            self.wait_to_navigate_frame(container, navigation);
        } else {
            self.queue_frame_navigation(navigation);
        }
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#start-intersection-observing-a-lazy-loading-element
    fn wait_to_navigate_frame(&self, container: NodeId, mut navigation: FrameNavigation) {
        // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#shared-attribute-processing-steps-for-iframe-and-frame-elements — the URL and its blob are the ones of the time the attributes are processed
        navigation.blob = self.blob_url_entry(&navigation.spec);
        if !navigation.spec.is_empty()
            && let Some(url) = self.encoding_parse_url(&navigation.spec)
        {
            navigation.spec = url.into();
        }
        self.doc_mut().state.lazy_frames.wait(container, navigation);
        self.observations_pending.set(true);
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#lazy-load-resumption-steps
    pub(crate) fn resume_lazy_frame(&mut self, container: NodeId) {
        let navigation = self.doc_mut().state.lazy_frames.resume(container);
        if let Some(navigation) = navigation {
            self.queue_frame_navigation(navigation);
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate — a navigation of the frame takes the place of the one that waits
    pub(crate) fn cancel_lazy_navigation(&self, frame: FrameId) {
        let (embedder, container) = {
            let shared = self.runtime.shared.lock();
            (shared.tree.parent(frame), shared.tree.container(frame))
        };
        let (Some(embedder), Some(container)) = (embedder, container) else {
            return;
        };
        if Some(embedder) == self.frame() {
            self.doc_mut().state.lazy_frames.resume(container);
        } else if let Some(embedder) = self.frame_world(embedder) {
            embedder
                .borrow()
                .doc_mut()
                .state
                .lazy_frames
                .resume(container);
        }
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element:potentially-delays-the-load-event
    pub(crate) fn frame_was_lazy_loaded(&self, container: NodeId) -> bool {
        self.doc()
            .state
            .lazy_frames
            .lazy_loaded
            .contains_key(&container)
    }

    pub(crate) fn waiting_frames(&self) -> Vec<NodeId> {
        self.doc().state.lazy_frames.waiting().collect()
    }
}
