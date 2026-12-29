// https://html.spec.whatwg.org/multipage/parsing.html#delay-the-load-event

use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use crate::dom::tree::NodeId;

#[derive(Default)]
pub(crate) struct LoadDelay {
    pending: Rc<Cell<usize>>,
}

impl LoadDelay {
    pub(crate) fn guard(&self) -> LoadDelayGuard {
        self.pending.set(self.pending.get() + 1);
        LoadDelayGuard {
            pending: Some(Rc::clone(&self.pending)),
        }
    }

    pub(crate) fn is_pending(&self) -> bool {
        self.pending.get() != 0
    }

    pub(crate) fn count(&self) -> usize {
        self.pending.get()
    }
}

pub(crate) struct LoadDelayGuard {
    pending: Option<Rc<Cell<usize>>>,
}

impl LoadDelayGuard {
    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element:potentially-delays-the-load-event — an iframe whose current navigation was lazy loaded delays nothing
    pub(crate) fn without_delay() -> Self {
        Self { pending: None }
    }
}

impl Drop for LoadDelayGuard {
    fn drop(&mut self) {
        if let Some(pending) = &self.pending {
            pending.set(pending.get() - 1);
        }
    }
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#iframe-load-event-steps
#[derive(Default)]
pub(crate) struct FrameLoads {
    pending: HashMap<NodeId, LoadDelayGuard>,
    // https://html.spec.whatwg.org/multipage/webappapis.html#task-queue — chosen before every other queue, because Chromium and Firefox fire the event before any message the frame posted from its own load event.
    finished: VecDeque<(NodeId, LoadDelayGuard)>,
}

impl FrameLoads {
    pub(crate) fn start(&mut self, container: NodeId, delay: LoadDelayGuard) {
        self.pending.insert(container, delay);
    }

    pub(crate) fn pending(&self) -> Vec<NodeId> {
        self.pending.keys().copied().collect()
    }

    pub(crate) fn take_pending(&mut self, container: NodeId) -> Option<LoadDelayGuard> {
        self.pending.remove(&container)
    }

    pub(crate) fn queue_event(&mut self, container: NodeId, delay: LoadDelayGuard) {
        self.finished.push_back((container, delay));
    }

    pub(crate) fn delaying(&self) -> usize {
        self.pending
            .values()
            .chain(self.finished.iter().map(|(_, delay)| delay))
            .filter(|delay| delay.pending.is_some())
            .count()
    }

    pub(crate) fn has_event(&self) -> bool {
        !self.finished.is_empty()
    }

    pub(crate) fn next_event(&mut self) -> Option<(NodeId, LoadDelayGuard)> {
        self.finished.pop_front()
    }
}
