// https://html.spec.whatwg.org/multipage/history.html#joint-session-history
// https://html.spec.whatwg.org/multipage/browsing-the-web.html#update-document-for-history-step-application

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::protocol::{
    ExecutionTarget, FrameId, HistoryHandling, JointHistory, JointHistorySnapshot,
};

pub(crate) type SharedTabHistory = Rc<RefCell<TabHistory>>;

#[derive(Default)]
pub(crate) struct TabHistory {
    joint: JointHistory,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#tn-session-history-traversal-queue
    published_revision: u64,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
    pending_commits: HashMap<FrameId, HistoryHandling>,
}

impl TabHistory {
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-history-length
    pub(crate) fn length(&self) -> usize {
        self.joint.length()
    }

    pub(crate) fn add_frame(&mut self, frame: FrameId) {
        self.joint.add_frame(frame);
    }

    pub(crate) fn remove_frame(&mut self, frame: FrameId) {
        self.pending_commits.remove(&frame);
        self.joint.remove_frame(frame);
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
    pub(crate) fn navigate(&mut self, frame: FrameId, handling: HistoryHandling) {
        self.pending_commits.remove(&frame);
        self.joint.navigate(frame, handling);
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#url-and-history-update-steps
    pub(crate) fn navigate_same_document(&mut self, frame: FrameId, handling: HistoryHandling) {
        self.joint.navigate(frame, handling);
    }

    pub(crate) fn expect_commit(&mut self, frame: FrameId, handling: HistoryHandling) {
        self.pending_commits.insert(frame, handling);
    }

    pub(crate) fn cancel_commit(&mut self, frame: FrameId) {
        self.pending_commits.remove(&frame);
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
    pub(crate) fn commit(&mut self, frame: FrameId) {
        if let Some(handling) = self.pending_commits.remove(&frame) {
            self.joint.navigate(frame, handling);
        }
    }

    pub(crate) fn publish(&mut self) -> u64 {
        self.published_revision = self.published_revision.saturating_add(1);
        self.published_revision
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#initialise-the-document-object — the browser drops the events of the documents a new top-level document replaces, so their revisions are over.
    pub(crate) fn mount(&mut self, snapshot: &JointHistorySnapshot) {
        self.published_revision = snapshot.revision;
        self.joint = snapshot.history.clone();
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#tn-session-history-traversal-queue — a snapshot built before the browser saw a published change is older than this mirror.
    pub(crate) fn adopt(&mut self, snapshot: &JointHistorySnapshot) -> bool {
        let current = snapshot.revision >= self.published_revision;
        if current {
            self.joint = snapshot.history.clone();
        }
        current
    }
}

pub(crate) struct DocumentHistory {
    tab: SharedTabHistory,
    frame: Option<FrameId>,
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#history-object-serialized-state
    pub(crate) state: Option<String>,
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#history-object-length
    pub(crate) length: usize,
}

impl DocumentHistory {
    pub(crate) fn new(tab: SharedTabHistory, target: ExecutionTarget) -> Self {
        let frame = match target {
            ExecutionTarget::Frame(frame) => Some(frame),
            ExecutionTarget::Worker(_) => None,
        };
        let length = tab.borrow().length();
        Self {
            tab,
            frame,
            state: None,
            length,
        }
    }

    pub(crate) fn current_length(&self) -> usize {
        self.tab.borrow().length()
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#url-and-history-update-steps
    pub(crate) fn apply(&mut self, state: Option<String>, handling: HistoryHandling) {
        self.state = state;
        let mut tab = self.tab.borrow_mut();
        if let Some(frame) = self.frame {
            tab.add_frame(frame);
            tab.navigate_same_document(frame, handling);
        }
        self.length = tab.length();
    }
}
