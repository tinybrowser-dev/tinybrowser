// https://html.spec.whatwg.org/multipage/history.html#joint-session-history
// https://html.spec.whatwg.org/multipage/browsing-the-web.html#update-document-for-history-step-application

use std::collections::HashMap;

use crate::messaging::SharedHandle;
use crate::protocol::{
    ExecutionTarget, FrameId, HistoryHandling, JointHistory, JointHistorySnapshot, NestedHistory,
};

#[derive(Default)]
pub(crate) struct TabHistory {
    joint: JointHistory,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#tn-session-history-traversal-queue
    published_revision: u64,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
    pending_commits: HashMap<FrameId, HistoryHandling>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate — the navigable a "replace" navigation is loading into now.
    replacing: Option<FrameId>,
    last_commit: Option<(FrameId, HistoryHandling)>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#apply-the-history-step — the traversals this renderer asked the browser for, and the last one the browser applied.
    asked_traversals: u64,
    applied_traversals: u64,
}

impl TabHistory {
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-history-length
    pub(crate) fn length(&self) -> usize {
        self.joint.length()
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#tn-current-session-history-step
    pub(crate) fn current_step(&self) -> u64 {
        self.joint.current_step
    }

    pub(crate) fn add_frame(&mut self, frame: FrameId) {
        self.joint.add_frame(frame);
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#nested-history
    pub(crate) fn restore_frame(&mut self, retained: FrameId, frame: FrameId) {
        self.joint.restore_frame(retained, frame);
    }

    pub(crate) fn remove_frame(&mut self, frame: FrameId) {
        self.pending_commits.remove(&frame);
        self.joint.remove_frame(frame);
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#getting-all-used-history-steps
    pub(crate) fn retain_frame(&mut self, frame: FrameId, owner: FrameId) {
        self.pending_commits.remove(&frame);
        self.joint.retained.insert(frame, owner);
    }

    pub(crate) fn set_replacing(&mut self, frame: Option<FrameId>) {
        self.replacing = frame;
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation — replacing an entry drops its document state with the nested histories.
    pub(crate) fn nested_history_on_unload(&self, owner: FrameId) -> NestedHistory {
        if self.replacing == Some(owner)
            || self.last_commit == Some((owner, HistoryHandling::Replace))
        {
            NestedHistory::Destroyed
        } else {
            NestedHistory::Retained
        }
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

    pub(crate) fn is_commit_pending(&self, frame: FrameId) -> bool {
        self.pending_commits.contains_key(&frame)
    }

    pub(crate) fn cancel_commit(&mut self, frame: FrameId) {
        self.pending_commits.remove(&frame);
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
    pub(crate) fn commit(&mut self, frame: FrameId) {
        self.last_commit = self
            .pending_commits
            .remove(&frame)
            .map(|handling| (frame, handling));
        if let Some((frame, handling)) = self.last_commit {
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
        self.pending_commits.clear();
        self.last_commit = None;
        self.applied_traversals = self.asked_traversals;
        self.joint = snapshot.history.clone();
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#traverse-the-history-by-a-delta
    pub(crate) fn ask_traversal(&mut self) -> u64 {
        self.asked_traversals = self.asked_traversals.saturating_add(1);
        self.asked_traversals
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#apply-the-history-step
    pub(crate) fn finish_traversal(&mut self, traversal: u64) {
        self.applied_traversals = self
            .applied_traversals
            .max(traversal.min(self.asked_traversals));
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#apply-the-history-step — a traversal the browser has not applied yet may cancel any navigation that did not commit.
    pub(crate) fn has_ongoing_traversal(&self) -> bool {
        self.applied_traversals < self.asked_traversals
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
    shared: SharedHandle,
    frame: Option<FrameId>,
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#history-object-serialized-state
    pub(crate) state: Option<String>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#scroll-restoration-mode — of the current entry.
    pub(crate) restoration: crate::protocol::ScrollRestoration,
}

impl DocumentHistory {
    pub(crate) fn new(shared: SharedHandle, target: ExecutionTarget) -> Self {
        let frame = match target {
            ExecutionTarget::Frame(frame) => Some(frame),
            ExecutionTarget::Worker(_) => None,
        };
        Self {
            shared,
            frame,
            state: None,
            restoration: crate::protocol::ScrollRestoration::Auto,
        }
    }

    pub(crate) fn length(&self) -> usize {
        self.shared.lock().history.length()
    }

    pub(crate) fn current_step(&self) -> u64 {
        self.shared.lock().history.current_step()
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#url-and-history-update-steps
    pub(crate) fn apply(&mut self, state: Option<String>, handling: HistoryHandling) {
        self.state = state;
        let mut shared = self.shared.lock();
        if let Some(frame) = self.frame {
            shared.history.add_frame(frame);
            shared.history.navigate_same_document(frame, handling);
        }
    }
}
