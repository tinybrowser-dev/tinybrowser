// https://html.spec.whatwg.org/multipage/browsing-the-web.html#persisted-user-state-restoration

use super::Document;
use crate::protocol::{
    BrowserEvent, DocumentRestore, PersistedState, RendererEvent, ScrollOffset, ScrollPositionData,
    ScrollRestoration,
};
use crate::scroll_position::{self, RestoreAttempt};

impl Document {
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#restore-persisted-state
    pub(crate) fn restore(&mut self, restore: &DocumentRestore) {
        let DocumentRestore {
            state,
            persisted,
            nested,
            navigation_type,
        } = restore;
        let world = self.world.borrow();
        let mut doc = world.doc_mut();
        doc.history.state.clone_from(state);
        doc.parsed_frames.nested.clone_from(nested);
        doc.history.restoration = persisted.restoration;
        doc.navigation_type = *navigation_type;
        doc.scroll_restore = match persisted.restoration {
            ScrollRestoration::Auto => persisted.scroll.clone(),
            ScrollRestoration::Manual => None,
        };
    }

    pub(super) fn forget_restored(&mut self) {
        let world = self.world.borrow();
        let mut doc = world.doc_mut();
        doc.parsed_frames = crate::js::world::ParsedFrames::default();
        doc.history.restoration = ScrollRestoration::Auto;
        doc.scroll_restore = None;
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#restore-scroll-position-data — the attempt repeats until the content reaches the position, loading ends, or something else scrolls the document.
    pub(crate) fn attempt_scroll_restore(&mut self, attempt: RestoreAttempt) {
        let world = self.world.borrow();
        let Some(data) = world.doc().scroll_restore.clone() else {
            return;
        };
        let seconds = world.runtime.animation_seconds();
        let done = {
            let Some(mut parsed) = world.main_document_mut() else {
                return;
            };
            parsed.base_mut().resolve_if_needed(seconds);
            scroll_position::viewport_offset(parsed.view()) != ScrollOffset::default()
                || scroll_position::restore(&mut parsed.view_mut(), &data, attempt)
        };
        if done {
            world.doc_mut().scroll_restore = None;
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#save-persisted-state
    pub(crate) fn report_scroll(&mut self) {
        let Some(scroll) = self.world.borrow().leaving_scroll_position() else {
            return;
        };
        self.record_event(RendererEvent::Browser(
            BrowserEvent::ScrollPositionChanged { scroll },
        ));
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#update-document-for-history-step-application
    pub(super) fn scroll_offset_before_popstate(&self) -> Option<ScrollOffset> {
        let world = self.world.borrow();
        world
            .main_document()
            .map(|parsed| scroll_position::viewport_offset(parsed.view()))
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#restore-scroll-position-data — a scroll made since the traversal began wins.
    pub(super) fn restore_traversed_scroll(
        &mut self,
        persisted: &PersistedState,
        before: Option<ScrollOffset>,
    ) {
        let (ScrollRestoration::Auto, Some(data)) = (persisted.restoration, &persisted.scroll)
        else {
            return;
        };
        if self.scroll_offset_before_popstate() != before {
            return;
        }
        let world = self.world.borrow();
        let seconds = world.runtime.animation_seconds();
        let Some(mut parsed) = world.main_document_mut() else {
            return;
        };
        parsed.base_mut().resolve_if_needed(seconds);
        let mut data: ScrollPositionData = data.clone();
        for current in scroll_position::capture(parsed.view()).elements {
            if !data.elements.iter().any(|saved| saved.path == current.path) {
                data.elements.push(crate::protocol::ElementScroll {
                    offset: ScrollOffset::default(),
                    ..current
                });
            }
        }
        scroll_position::restore(&mut parsed.view_mut(), &data, RestoreAttempt::Final);
    }
}
