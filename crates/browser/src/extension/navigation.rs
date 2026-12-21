use std::collections::BTreeMap;

use ::extensions::{
    WebNavigationApiEvent, WebNavigationDocumentLifecycle, WebNavigationFrameDetails,
    WebNavigationFrameInfo, WebNavigationFrameType, WebNavigationTransitionQualifier,
    WebNavigationTransitionType,
};
use renderer::FrameId;

use crate::actor::{NavigationFailure, SameDocumentKind, TabEvent, TabId};

use super::wire_id;

// https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/web_navigation/frame_navigation_state.cc — the browser keeps one frame tree per tab and gives every committed document an id the event and the query APIs share.
#[derive(Default)]
pub(crate) struct NavigationState {
    tabs: BTreeMap<TabId, TabFrames>,
    next_document: u64,
}

#[derive(Default)]
struct TabFrames {
    frames: BTreeMap<FrameId, FrameDocument>,
}

struct FrameDocument {
    parent: FrameId,
    url: String,
    document_id: String,
    parent_document_id: Option<String>,
    pending: bool,
    error_occurred: bool,
}

impl NavigationState {
    pub(crate) fn forget(&mut self, tab: TabId) {
        self.tabs.remove(&tab);
    }

    // https://developer.chrome.com/docs/extensions/reference/api/webNavigation#type-Details — the process id is a renderer process; the browser's own id is the only one this engine exposes to pages.
    #[expect(
        clippy::too_many_lines,
        reason = "each navigation step maps to the event Chrome emits for it, in one ordered match"
    )]
    pub(crate) fn observe(
        &mut self,
        tab: TabId,
        event: &TabEvent,
        timestamp: f64,
        main_url: Option<&str>,
    ) -> Vec<WebNavigationApiEvent> {
        let process_id = super::renderer_process_id();
        match event {
            TabEvent::NavigationBegan { frame, url, .. } => {
                let (parent, parent_document_id) = if *frame == FrameId::MAIN {
                    (FrameId::MAIN, None)
                } else {
                    let parent = self
                        .tabs
                        .get(&tab)
                        .and_then(|frames| frames.frames.get(frame))
                        .map_or(FrameId::MAIN, |document| document.parent);
                    (parent, self.parent_document(tab, parent))
                };
                let document_id = self.mint();
                let frames = self.tabs.entry(tab).or_default();
                frames.frames.insert(
                    *frame,
                    FrameDocument {
                        parent,
                        url: url.clone(),
                        document_id,
                        parent_document_id,
                        pending: true,
                        error_occurred: false,
                    },
                );
                vec![WebNavigationApiEvent::BeforeNavigate {
                    frame: self.details(tab, *frame, timestamp, process_id),
                }]
            }
            TabEvent::FrameAttached { frame, parent, url } => {
                let parent_document_id = self.parent_document(tab, *parent);
                let document_id = self.mint();
                self.tabs.entry(tab).or_default().frames.insert(
                    *frame,
                    FrameDocument {
                        parent: *parent,
                        url: url.clone(),
                        document_id,
                        parent_document_id,
                        pending: false,
                        error_occurred: false,
                    },
                );
                Vec::new()
            }
            TabEvent::FrameNavigated { frame, parent, url } => {
                let parent_document_id = self.parent_document(tab, *parent);
                let existing = self.tabs.get(&tab).and_then(|frames| {
                    frames.frames.get(frame).map(|document| {
                        (
                            document.pending,
                            document.document_id.clone(),
                            document.parent_document_id.clone(),
                        )
                    })
                });
                let (document_id, parent_document_id) = match existing {
                    Some((true, id, parent_id)) => (id, parent_id),
                    Some((false, _, _)) | None => (self.mint(), parent_document_id),
                };
                let frames = self.tabs.entry(tab).or_default();
                frames.frames.insert(
                    *frame,
                    FrameDocument {
                        parent: *parent,
                        url: url.clone(),
                        document_id,
                        parent_document_id,
                        pending: false,
                        error_occurred: false,
                    },
                );
                vec![WebNavigationApiEvent::Committed {
                    frame: self.details(tab, *frame, timestamp, process_id),
                    transition_type: WebNavigationTransitionType::Other,
                    transition_qualifiers: Vec::new(),
                }]
            }
            TabEvent::DomContentLoaded => {
                self.ensure_main(tab, "about:blank");
                vec![WebNavigationApiEvent::DomContentLoaded {
                    frame: self.details(tab, FrameId::MAIN, timestamp, process_id),
                }]
            }
            TabEvent::FrameDomContentLoaded { frame, url } => {
                self.ensure(tab, *frame, url);
                vec![WebNavigationApiEvent::DomContentLoaded {
                    frame: self.details(tab, *frame, timestamp, process_id),
                }]
            }
            TabEvent::Load => {
                self.ensure_main(tab, "about:blank");
                vec![WebNavigationApiEvent::Completed {
                    frame: self.details(tab, FrameId::MAIN, timestamp, process_id),
                }]
            }
            TabEvent::FrameLoad { frame, url } => {
                self.ensure(tab, *frame, url);
                vec![WebNavigationApiEvent::Completed {
                    frame: self.details(tab, *frame, timestamp, process_id),
                }]
            }
            TabEvent::NavigationFailed(failure) => {
                self.ensure_main(tab, "about:blank");
                if let Some(document) = self
                    .tabs
                    .get_mut(&tab)
                    .and_then(|frames| frames.frames.get_mut(&FrameId::MAIN))
                {
                    document.error_occurred = true;
                }
                vec![WebNavigationApiEvent::ErrorOccurred {
                    frame: self.details(tab, FrameId::MAIN, timestamp, process_id),
                    error: failure_name(*failure).to_owned(),
                }]
            }
            TabEvent::SameDocumentNavigation {
                frame, url, kind, ..
            } => {
                self.ensure_url(tab, *frame, url);
                let transition_qualifiers = match kind {
                    SameDocumentKind::Traversal => {
                        vec![WebNavigationTransitionQualifier::ForwardBack]
                    }
                    SameDocumentKind::HistoryUpdate | SameDocumentKind::Fragment => Vec::new(),
                };
                let frame = self.details(tab, *frame, timestamp, process_id);
                let transition_type = transition_type(*kind);
                match kind {
                    SameDocumentKind::Fragment => {
                        vec![WebNavigationApiEvent::ReferenceFragmentUpdated {
                            frame,
                            transition_type,
                            transition_qualifiers,
                        }]
                    }
                    SameDocumentKind::HistoryUpdate | SameDocumentKind::Traversal => {
                        vec![WebNavigationApiEvent::HistoryStateUpdated {
                            frame,
                            transition_type,
                            transition_qualifiers,
                        }]
                    }
                }
            }
            TabEvent::FrameDetached {
                frame, descendants, ..
            } => {
                if let Some(frames) = self.tabs.get_mut(&tab) {
                    frames.frames.remove(frame);
                    for descendant in descendants {
                        frames.frames.remove(&descendant.id);
                    }
                }
                Vec::new()
            }
            TabEvent::Navigated => {
                let url = main_url.unwrap_or("about:blank").to_owned();
                let document_id = match self
                    .tabs
                    .get(&tab)
                    .and_then(|frames| frames.frames.get(&FrameId::MAIN))
                {
                    Some(document) if document.pending => document.document_id.clone(),
                    _ => self.mint(),
                };
                self.tabs.entry(tab).or_default().frames.insert(
                    FrameId::MAIN,
                    FrameDocument {
                        parent: FrameId::MAIN,
                        url,
                        document_id,
                        parent_document_id: None,
                        pending: false,
                        error_occurred: false,
                    },
                );
                vec![WebNavigationApiEvent::Committed {
                    frame: self.details(tab, FrameId::MAIN, timestamp, process_id),
                    transition_type: WebNavigationTransitionType::Other,
                    transition_qualifiers: Vec::new(),
                }]
            }
            TabEvent::NavigationStarted { .. }
            | TabEvent::HistoryUpdated { .. }
            | TabEvent::HistoryTraversal { .. }
            | TabEvent::LoadStopped
            | TabEvent::NavigationRequested { .. }
            | TabEvent::NavigationResponded { .. }
            | TabEvent::DocumentCommitted { .. }
            | TabEvent::DocumentOpened
            | TabEvent::Binding { .. }
            | TabEvent::Console { .. }
            | TabEvent::ContentScriptWorld { .. }
            | TabEvent::ScreencastFrame(..)
            | TabEvent::ExceptionThrown { .. }
            | TabEvent::Timer(_)
            | TabEvent::Fetch { .. }
            | TabEvent::FetchFailed
            | TabEvent::ScriptFailed
            | TabEvent::FileDialogOpened { .. }
            | TabEvent::DownloadWillBegin(_)
            | TabEvent::DownloadEnd(_)
            | TabEvent::WorkerStarted { .. }
            | TabEvent::WorkerOwnerAdded { .. }
            | TabEvent::WorkerStopped { .. }
            | TabEvent::WindowOpened(_)
            | TabEvent::Crashed => Vec::new(),
        }
    }

    pub(crate) fn frame(&self, tab: TabId, frame: FrameId) -> Option<WebNavigationFrameInfo> {
        self.tabs
            .get(&tab)
            .and_then(|frames| frames.frames.get(&frame))
            .map(|document| info(tab, frame, document))
    }

    pub(crate) fn frames(&self, tab: TabId) -> Vec<WebNavigationFrameInfo> {
        self.tabs.get(&tab).map_or_else(Vec::new, |frames| {
            frames
                .frames
                .iter()
                .map(|(frame, document)| info(tab, *frame, document))
                .collect()
        })
    }

    pub(crate) fn find_document(&self, document_id: &str) -> Option<WebNavigationFrameInfo> {
        for (tab, frames) in &self.tabs {
            for (frame, document) in &frames.frames {
                if document.document_id == document_id {
                    return Some(info(*tab, *frame, document));
                }
            }
        }
        None
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/extensions/api/web_navigation/web_navigation_apitest.cc — the top frame exists before any navigation, at about:blank.
    pub(crate) fn ensure_main(&mut self, tab: TabId, url: &str) {
        self.ensure(tab, FrameId::MAIN, url);
    }

    fn ensure(&mut self, tab: TabId, frame: FrameId, url: &str) {
        if self
            .tabs
            .get(&tab)
            .is_some_and(|frames| frames.frames.contains_key(&frame))
        {
            return;
        }
        let parent = FrameId::MAIN;
        let parent_document_id = self.parent_document(tab, parent);
        let document_id = self.mint();
        self.tabs.entry(tab).or_default().frames.insert(
            frame,
            FrameDocument {
                parent,
                url: url.to_owned(),
                document_id,
                parent_document_id,
                pending: false,
                error_occurred: false,
            },
        );
    }

    fn ensure_url(&mut self, tab: TabId, frame: FrameId, url: &str) {
        self.ensure(tab, frame, url);
        if let Some(document) = self
            .tabs
            .get_mut(&tab)
            .and_then(|frames| frames.frames.get_mut(&frame))
        {
            url.clone_into(&mut document.url);
        }
    }

    fn parent_document(&self, tab: TabId, parent: FrameId) -> Option<String> {
        self.tabs
            .get(&tab)
            .and_then(|frames| frames.frames.get(&parent))
            .map(|document| document.document_id.clone())
    }

    fn details(
        &self,
        tab: TabId,
        frame: FrameId,
        timestamp: f64,
        process_id: i64,
    ) -> WebNavigationFrameDetails {
        let document = self
            .tabs
            .get(&tab)
            .and_then(|frames| frames.frames.get(&frame));
        let (url, document_id, parent_document_id, parent) = document.map_or_else(
            || ("about:blank".to_owned(), String::new(), None, FrameId::MAIN),
            |document| {
                (
                    document.url.clone(),
                    document.document_id.clone(),
                    document.parent_document_id.clone(),
                    document.parent,
                )
            },
        );
        WebNavigationFrameDetails {
            tab_id: tab_id(tab),
            frame_id: frame_id(frame),
            parent_frame_id: if frame == FrameId::MAIN {
                -1
            } else {
                frame_id(parent)
            },
            url,
            time_stamp: timestamp,
            process_id,
            document_id: Some(document_id),
            parent_document_id,
            frame_type: frame_type(frame),
            document_lifecycle: WebNavigationDocumentLifecycle::Active,
        }
    }

    fn mint(&mut self) -> String {
        let id = self.next_document;
        self.next_document += 1;
        format!("tinybrowser-document-{id}")
    }
}

fn info(tab: TabId, frame: FrameId, document: &FrameDocument) -> WebNavigationFrameInfo {
    WebNavigationFrameInfo {
        tab_id: tab_id(tab),
        frame_id: frame_id(frame),
        parent_frame_id: if frame == FrameId::MAIN {
            -1
        } else {
            frame_id(document.parent)
        },
        url: document.url.clone(),
        process_id: super::renderer_process_id(),
        document_id: document.document_id.clone(),
        parent_document_id: document.parent_document_id.clone(),
        frame_type: frame_type(frame),
        document_lifecycle: WebNavigationDocumentLifecycle::Active,
        error_occurred: document.error_occurred,
    }
}

fn frame_type(frame: FrameId) -> WebNavigationFrameType {
    if frame == FrameId::MAIN {
        WebNavigationFrameType::OutermostFrame
    } else {
        WebNavigationFrameType::SubFrame
    }
}

fn frame_id(frame: FrameId) -> i64 {
    wire_id(frame.get())
}

fn tab_id(tab: TabId) -> i64 {
    wire_id(tab.get())
}

fn transition_type(kind: SameDocumentKind) -> WebNavigationTransitionType {
    match kind {
        SameDocumentKind::Fragment | SameDocumentKind::HistoryUpdate => {
            WebNavigationTransitionType::Link
        }
        SameDocumentKind::Traversal => WebNavigationTransitionType::Other,
    }
}

fn failure_name(failure: NavigationFailure) -> &'static str {
    match failure {
        NavigationFailure::Aborted => "net::ERR_ABORTED",
        NavigationFailure::ConnectionRefused => "net::ERR_CONNECTION_REFUSED",
        NavigationFailure::CertAuthorityInvalid => "net::ERR_CERT_AUTHORITY_INVALID",
        NavigationFailure::Failed => "net::ERR_FAILED",
    }
}
