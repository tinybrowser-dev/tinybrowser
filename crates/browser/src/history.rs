// https://html.spec.whatwg.org/multipage/history.html#joint-session-history
// https://html.spec.whatwg.org/multipage/browsing-the-web.html#session-history-entry

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;

pub use renderer::EntryId;
use renderer::HistorySnapshot as RendererHistorySnapshot;
use renderer::{
    DocumentRequest, DocumentRestore, FrameId, HistoryHandling, JointHistory, JointHistorySnapshot,
    MAX_HISTORY_STATE_BYTES, MAX_HISTORY_STEPS, MAX_HISTORY_URL_BYTES, MAX_SCROLL_REGIONS,
    NavigationType, NestedNavigable,
};
use url::Url;

use crate::navigable::NavigableUrl;

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#shared-history-push/replace-state-steps — UA-defined session history limits (4 KiB title, 8 MiB total).
const MAX_HISTORY_TITLE_BYTES: usize = 4 * 1024;
const MAX_HISTORY_TOTAL_BYTES: usize = 8 * 1024 * 1024;

fn truncate_utf8(mut text: String, max_bytes: usize) -> String {
    if text.len() > max_bytes {
        let mut end = max_bytes;
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
    }
    text
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#traverse-the-history
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum HistoryStep {
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-history-go
    Delta(i32),
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-navigateToHistoryEntry
    Entry(EntryId),
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct TraversalMove {
    pub(crate) entry: EntryId,
    pub(crate) same_document: bool,
}

#[derive(Debug, Default)]
pub(crate) struct TraversalMoves {
    pub(crate) main: Option<TraversalMove>,
    pub(crate) children: Vec<(FrameId, TraversalMove)>,
}

impl TraversalMoves {
    pub(crate) fn loads_documents(&self) -> bool {
        self.main
            .iter()
            .chain(self.children.iter().map(|(_, change)| change))
            .any(|change| !change.same_document)
    }
}

pub(crate) enum Commit {
    Push {
        url: NavigableUrl,
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
        name: Option<renderer::ContextName>,
        request: DocumentRequest,
    },
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigation-must-be-a-replace
    Replace {
        url: NavigableUrl,
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
        name: Option<renderer::ContextName>,
        request: DocumentRequest,
    },
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
    Traverse {
        target: TraversalTarget,
        url: NavigableUrl,
    },
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#apply-the-history-step
#[derive(Clone, Copy, Debug)]
pub(crate) struct TraversalTarget {
    pub(crate) entry: EntryId,
    pub(crate) step: u64,
    pub(crate) navigation_type: NavigationType,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#document-state
#[derive(Clone, Default)]
struct DocumentState {
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-name
    name: Option<renderer::ContextName>,
    request: DocumentRequest,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#nested-history
#[derive(Clone, Copy)]
struct NestedIn {
    frame: FrameId,
    document: u64,
    position: Option<u32>,
}

#[derive(Clone)]
struct Navigable {
    entries: Vec<EntryId>,
    container: Option<NestedIn>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#getting-all-used-history-steps — the document that holds it is unloaded.
    retained: bool,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#nested-history — a retained navigable outlives the renderer that numbered it, so it moves to an id no renderer hands out.
const RETAINED_FRAMES: u64 = 1 << 63;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    id: EntryId,
    url: Url,
    title: String,
    local_html: Option<String>,
}

impl HistoryEntry {
    #[must_use]
    pub fn id(&self) -> EntryId {
        self.id
    }

    #[must_use]
    pub fn url(&self) -> &Url {
        &self.url
    }

    #[must_use]
    pub fn title(&self) -> &str {
        &self.title
    }

    #[must_use]
    pub fn local_html(&self) -> Option<&str> {
        self.local_html.as_deref()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportedHistoryEntry {
    Remote { url: NavigableUrl },
    Local { url: NavigableUrl, html: String },
}

impl ImportedHistoryEntry {
    #[must_use]
    pub fn url(&self) -> &Url {
        match self {
            Self::Remote { url } | Self::Local { url, .. } => url.as_url(),
        }
    }

    #[must_use]
    pub fn local_html(&self) -> Option<&str> {
        match self {
            Self::Remote { .. } => None,
            Self::Local { html, .. } => Some(html),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum HistoryImportError {
    Empty,
    IndexOutOfRange { index: usize, entries: usize },
    UrlTooLong,
    TooManyEntries,
}

impl fmt::Display for HistoryImportError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => formatter.write_str("history has no entries"),
            Self::IndexOutOfRange { index, entries } => {
                write!(
                    formatter,
                    "history index {index} is out of range for {entries} entries"
                )
            }
            Self::UrlTooLong => formatter.write_str("history url exceeds the url limit"),
            Self::TooManyEntries => formatter.write_str("history exceeds the entry limit"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HistorySnapshot {
    entries: Vec<HistoryEntry>,
    current_index: usize,
}

impl HistorySnapshot {
    #[must_use]
    pub fn entries(&self) -> &[HistoryEntry] {
        &self.entries
    }

    #[must_use]
    pub fn current_index(&self) -> usize {
        self.current_index
    }
}

#[derive(Clone)]
struct Entry {
    id: EntryId,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#getting-all-used-history-steps
    step: u64,
    url: NavigableUrl,
    title: String,
    state: Option<String>,
    local_html: Option<String>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#document-state
    document: u64,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#scroll-position-data
    persisted: renderer::PersistedState,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
#[derive(Clone)]
enum PendingChange {
    Push {
        id: EntryId,
        name: Option<renderer::ContextName>,
    },
    Replace {
        entry: EntryId,
        replacement: EntryId,
        name: Option<renderer::ContextName>,
    },
}

#[derive(Clone)]
pub(crate) struct SessionHistory {
    entries: Vec<Entry>,
    frames: BTreeMap<FrameId, Navigable>,
    pending: HashMap<FrameId, PendingChange>,
    evicted: Vec<EntryId>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#tn-current-session-history-step
    current_step: u64,
    next_document: u64,
    next_entry: u64,
    next_retained: u64,
    documents: HashMap<u64, DocumentState>,
    // https://html.spec.whatwg.org/multipage/dom.html#is-initial-about:blank
    initial_document: Option<u64>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#tn-session-history-traversal-queue
    renderer_revision: u64,
}

impl SessionHistory {
    pub(crate) fn new(blank: NavigableUrl, name: Option<renderer::ContextName>) -> Self {
        let mut history = Self {
            entries: Vec::new(),
            frames: BTreeMap::new(),
            pending: HashMap::new(),
            evicted: Vec::new(),
            current_step: 0,
            next_document: 1,
            next_entry: 1,
            next_retained: RETAINED_FRAMES,
            documents: HashMap::from([(
                0,
                DocumentState {
                    name,
                    request: DocumentRequest::default(),
                },
            )]),
            initial_document: Some(0),
            renderer_revision: 0,
        };
        history.entries.push(Entry {
            id: EntryId::new(0),
            step: 0,
            url: blank,
            title: String::new(),
            state: None,
            local_html: None,
            document: 0,
            persisted: renderer::PersistedState::default(),
        });
        history.frames.insert(
            FrameId::MAIN,
            Navigable {
                entries: vec![EntryId::new(0)],
                container: None,
                retained: false,
            },
        );
        history
    }

    pub(crate) fn take_evicted(&mut self) -> Vec<EntryId> {
        std::mem::take(&mut self.evicted)
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#tn-session-history-traversal-queue
    pub(crate) fn acknowledge(&mut self, renderer_revision: u64) {
        self.renderer_revision = renderer_revision;
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#update-document-for-history-step-application
    pub(crate) fn joint_snapshot(&self) -> JointHistorySnapshot {
        self.joint_snapshot_at(self.current_step)
    }

    fn joint_snapshot_at(&self, current_step: u64) -> JointHistorySnapshot {
        let frames: BTreeMap<FrameId, Vec<u64>> = self
            .frames
            .iter()
            .map(|(frame, navigable)| {
                let steps = navigable
                    .entries
                    .iter()
                    .filter_map(|id| self.locate(*id).map(|entry| entry.step))
                    .collect();
                (*frame, steps)
            })
            .collect();
        let retained = self
            .frames
            .iter()
            .filter(|(_, navigable)| navigable.retained)
            .filter_map(|(frame, navigable)| {
                navigable
                    .container
                    .map(|container| (*frame, container.frame))
            })
            .collect();
        JointHistorySnapshot {
            revision: self.renderer_revision,
            history: JointHistory {
                current_step,
                frames,
                retained,
            },
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#update-document-for-history-step-application
    pub(crate) fn frame_states(&self) -> Vec<(FrameId, Option<String>)> {
        self.live_frames()
            .map(|frame| (frame, self.state_of(self.active_entry(frame))))
            .collect()
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#apply-the-traverse-history-step
    pub(crate) fn renderer_snapshot_for_entry(
        &self,
        frame: FrameId,
        entry: EntryId,
        target_step: u64,
        navigation_type: NavigationType,
    ) -> Option<RendererHistorySnapshot> {
        self.locate(entry)?;
        Some(RendererHistorySnapshot {
            joint: self.joint_snapshot_at(target_step),
            restore: self.restore_of(frame, Some(entry), target_step, navigation_type),
        })
    }

    pub(crate) fn mount_snapshot(
        &self,
        navigation_type: NavigationType,
    ) -> RendererHistorySnapshot {
        let entry = self.active_entry(FrameId::MAIN);
        RendererHistorySnapshot {
            joint: self.joint_snapshot(),
            restore: self.restore_of(FrameId::MAIN, entry, self.current_step, navigation_type),
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#nested-history
    fn restore_of(
        &self,
        frame: FrameId,
        entry: Option<EntryId>,
        step: u64,
        navigation_type: NavigationType,
    ) -> DocumentRestore {
        let (load, nested_type) = navigation_type.nested();
        let document = entry
            .and_then(|id| self.locate(id))
            .map(|entry| entry.document);
        let nested = self
            .frames
            .iter()
            .filter_map(|(navigable, held)| {
                let container = held.container?;
                if container.frame != frame || Some(container.document) != document {
                    return None;
                }
                let entry = self.active_entry_at(*navigable, step)?;
                Some(NestedNavigable {
                    navigable: *navigable,
                    position: container.position?,
                    entry,
                    url: self.entry_url(entry)?.to_string(),
                    load,
                    restore: self.restore_of(*navigable, Some(entry), step, nested_type),
                })
            })
            .collect();
        DocumentRestore {
            state: self.state_of(entry),
            persisted: self.persisted_of(entry),
            nested,
            navigation_type,
        }
    }

    fn state_of(&self, entry: Option<EntryId>) -> Option<String> {
        entry
            .and_then(|id| self.locate(id))
            .and_then(|found| found.state.clone())
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#getting-all-used-history-steps
    fn used_steps(&self) -> Vec<u64> {
        let mut steps: Vec<u64> = self.entries.iter().map(|entry| entry.step).collect();
        steps.sort_unstable();
        steps.dedup();
        steps
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#getting-the-used-step
    fn used_step_index(steps: &[u64], at_step: u64) -> usize {
        steps.iter().rposition(|step| *step <= at_step).unwrap_or(0)
    }

    fn live_frames(&self) -> impl Iterator<Item = FrameId> + '_ {
        self.frames
            .iter()
            .filter(|(_, navigable)| !navigable.retained)
            .map(|(frame, _)| *frame)
    }

    pub(crate) fn snapshot(&self) -> HistorySnapshot {
        let entries: Vec<HistoryEntry> = self
            .frames
            .get(&FrameId::MAIN)
            .into_iter()
            .flat_map(|navigable| &navigable.entries)
            .filter_map(|id| self.locate(*id))
            .map(|entry| HistoryEntry {
                id: entry.id,
                url: entry.url.as_url().clone(),
                title: entry.title.clone(),
                local_html: entry.local_html.clone(),
            })
            .collect();
        let current_index = self
            .active_entry(FrameId::MAIN)
            .and_then(|id| entries.iter().position(|entry| entry.id == id))
            .unwrap_or(0);
        HistorySnapshot {
            entries,
            current_index,
        }
    }

    pub(crate) fn set_current_title(&mut self, title: String) {
        self.set_title(FrameId::MAIN, title);
    }

    pub(crate) fn set_title(&mut self, frame: FrameId, title: String) {
        let Some(id) = self.active_entry(frame) else {
            return;
        };
        let title = truncate_utf8(title, MAX_HISTORY_TITLE_BYTES);
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) {
            entry.title = title;
        }
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#create-a-new-child-navigable
    pub(crate) fn add_frame(
        &mut self,
        frame: FrameId,
        parent: FrameId,
        position: Option<u32>,
        url: NavigableUrl,
        requested: EntryId,
    ) {
        if frame == FrameId::MAIN
            || self.frames.contains_key(&frame)
            || url.as_str().len() > MAX_HISTORY_URL_BYTES
        {
            return;
        }
        let Some(document) = self.active_document(parent) else {
            return;
        };
        let nested = self.take_document(DocumentState::default());
        let id = self.allocate_id(Some(requested));
        self.entries.push(Entry {
            id,
            step: self.current_step,
            url,
            title: String::new(),
            state: None,
            local_html: None,
            document: nested,
            persisted: renderer::PersistedState::default(),
        });
        self.frames.insert(
            frame,
            Navigable {
                entries: vec![id],
                container: Some(NestedIn {
                    frame: parent,
                    document,
                    position,
                }),
                retained: false,
            },
        );
        self.enforce_limits();
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#nested-history
    pub(crate) fn restore_frame(
        &mut self,
        retained: FrameId,
        frame: FrameId,
        parent: FrameId,
    ) -> bool {
        let restorable = !self.frames.contains_key(&frame)
            && self.frames.get(&retained).is_some_and(|navigable| {
                navigable.retained
                    && navigable
                        .container
                        .is_some_and(|container| container.frame == parent)
            });
        if restorable {
            self.rename_frame(retained, frame);
            if let Some(navigable) = self.frames.get_mut(&frame) {
                navigable.retained = false;
            }
        }
        restorable
    }

    fn rename_frame(&mut self, from: FrameId, to: FrameId) {
        let Some(navigable) = self.frames.remove(&from) else {
            return;
        };
        self.frames.insert(to, navigable);
        for navigable in self.frames.values_mut() {
            if let Some(container) = &mut navigable.container
                && container.frame == from
            {
                container.frame = to;
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
    pub(crate) fn begin(
        &mut self,
        frame: FrameId,
        url: NavigableUrl,
        replace: bool,
        requested: EntryId,
        name: Option<renderer::ContextName>,
        pending: bool,
    ) -> Option<EntryId> {
        if frame == FrameId::MAIN {
            return None;
        }
        if !self.frames.contains_key(&frame) {
            self.add_frame(frame, FrameId::MAIN, None, url, requested);
            return self.active_entry(frame);
        }
        let current = self.active_entry(frame);
        if pending {
            let change = if replace {
                let entry = current?;
                PendingChange::Replace {
                    entry,
                    replacement: requested,
                    name,
                }
            } else {
                PendingChange::Push {
                    id: requested,
                    name,
                }
            };
            self.pending.insert(frame, change);
            return current;
        }
        self.pending.remove(&frame);
        if replace && let Some(current) = current {
            let state = DocumentState {
                name,
                request: DocumentRequest::default(),
            };
            let id = self.replace_entry(frame, current, Some(requested), url, state);
            return Some(id);
        }
        let state = DocumentState {
            name,
            request: DocumentRequest::default(),
        };
        Some(self.push_entry(frame, Some(requested), url, state))
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
    pub(crate) fn commit_url(
        &mut self,
        frame: FrameId,
        url: NavigableUrl,
        request: DocumentRequest,
    ) {
        if let Some(change) = self.pending.remove(&frame) {
            match change {
                PendingChange::Push { id, name } => {
                    let state = DocumentState { name, request };
                    self.push_entry(frame, Some(id), url, state);
                }
                PendingChange::Replace {
                    entry,
                    replacement,
                    name,
                } => {
                    let state = DocumentState { name, request };
                    self.replace_entry(frame, entry, Some(replacement), url, state);
                }
            }
            return;
        }
        let Some(id) = self.active_entry(frame) else {
            return;
        };
        if url.as_str().len() > MAX_HISTORY_URL_BYTES {
            return;
        }
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) {
            entry.url = url;
            entry.local_html = None;
            if let Some(state) = self.documents.get_mut(&entry.document) {
                state.request = request;
            }
        }
        self.enforce_limits();
    }

    pub(crate) fn discard_pending(&mut self, frame: FrameId) {
        self.pending.remove(&frame);
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-name
    pub(crate) fn sync_current_name(&mut self, name: Option<&renderer::ContextName>) {
        if let Some(document) = self.active_document(FrameId::MAIN)
            && let Some(state) = self.documents.get_mut(&document)
        {
            state.name = name.cloned();
        }
    }

    fn active_document(&self, frame: FrameId) -> Option<u64> {
        self.active_entry(frame)
            .and_then(|id| self.locate(id))
            .map(|entry| entry.document)
    }

    fn document_state(&self, entry: EntryId) -> Option<&DocumentState> {
        self.locate(entry)
            .and_then(|entry| self.documents.get(&entry.document))
    }

    pub(crate) fn name(&self, entry: EntryId) -> Option<renderer::ContextName> {
        self.document_state(entry)
            .and_then(|state| state.name.clone())
    }

    pub(crate) fn request(&self, entry: EntryId) -> DocumentRequest {
        self.document_state(entry)
            .map_or_default(|state| state.request.clone())
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#save-persisted-state
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-history-scroll-restoration
    pub(crate) fn persist(&mut self, frame: FrameId, event: &renderer::BrowserEvent) {
        let Some(entry) = self.active_entry_mut(frame) else {
            return;
        };
        match event {
            renderer::BrowserEvent::ScrollPositionChanged { scroll } => {
                let mut scroll = scroll.clone();
                scroll.elements.truncate(MAX_SCROLL_REGIONS);
                entry.persisted.scroll = Some(scroll);
            }
            renderer::BrowserEvent::ScrollRestorationChanged { restoration } => {
                entry.persisted.restoration = *restoration;
            }
            _ => {}
        }
    }

    fn active_entry_mut(&mut self, frame: FrameId) -> Option<&mut Entry> {
        let active = self.active_entry(frame)?;
        self.entries.iter_mut().find(|entry| entry.id == active)
    }

    fn persisted_of(&self, id: Option<EntryId>) -> renderer::PersistedState {
        id.and_then(|id| self.locate(id))
            .map_or_default(|entry| entry.persisted.clone())
    }

    pub(crate) fn update(
        &mut self,
        frame: FrameId,
        url: NavigableUrl,
        state: Option<String>,
        handling: HistoryHandling,
    ) {
        if state
            .as_ref()
            .is_some_and(|state| state.len() > MAX_HISTORY_STATE_BYTES)
            || url.as_str().len() > MAX_HISTORY_URL_BYTES
        {
            return;
        }
        let Some(active) = self.active_entry(frame) else {
            return;
        };
        match handling {
            HistoryHandling::Replace => {
                if let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == active) {
                    entry.url = url;
                    entry.state = state;
                }
                self.enforce_limits();
            }
            HistoryHandling::Push => {
                // https://html.spec.whatwg.org/multipage/browsing-the-web.html#url-and-history-update-steps
                let Some(current) = self.locate(active).cloned() else {
                    return;
                };
                self.truncate_forward();
                let id = self.allocate_id(None);
                let step = self.current_step.saturating_add(1);
                self.insert_entry(
                    frame,
                    Entry {
                        id,
                        step,
                        url,
                        state,
                        ..current
                    },
                );
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
    pub(crate) fn mount_local(
        &mut self,
        url: NavigableUrl,
        html: String,
        name: Option<renderer::ContextName>,
    ) -> Option<EntryId> {
        if url.as_str().len() > MAX_HISTORY_URL_BYTES {
            return None;
        }
        let active = self.active_entry(FrameId::MAIN)?;
        let entry = self.locate(active)?;
        let replace = entry.url == url || Some(entry.document) == self.initial_document;
        let state = DocumentState {
            name,
            request: DocumentRequest::default(),
        };
        let id = if replace {
            let id = self.replace_entry(FrameId::MAIN, active, None, url, state);
            if let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) {
                entry.persisted = renderer::PersistedState::default();
            }
            id
        } else {
            self.push_entry(FrameId::MAIN, None, url, state)
        };
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) {
            entry.local_html = Some(html);
        }
        self.unload_main_document();
        self.enforce_limits();
        Some(id)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#is-initial-about:blank
    pub(crate) fn main_document_is_initial_about_blank(&self) -> bool {
        self.active_document(FrameId::MAIN)
            .is_some_and(|document| Some(document) == self.initial_document)
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps
    pub(crate) fn main_document_opened(&mut self) {
        let Some(document) = self.active_document(FrameId::MAIN) else {
            return;
        };
        if self.initial_document == Some(document) {
            self.initial_document = None;
        }
    }

    pub(crate) fn entry_local_html(&self, entry: EntryId) -> Option<&str> {
        self.locate(entry)
            .and_then(|entry| entry.local_html.as_deref())
    }

    pub(crate) fn import(
        &mut self,
        entries: Vec<ImportedHistoryEntry>,
        current_index: usize,
    ) -> Result<EntryId, HistoryImportError> {
        if entries.is_empty() {
            return Err(HistoryImportError::Empty);
        }
        if current_index >= entries.len() {
            return Err(HistoryImportError::IndexOutOfRange {
                index: current_index,
                entries: entries.len(),
            });
        }
        for entry in &entries {
            if entry.url().as_str().len() > MAX_HISTORY_URL_BYTES {
                return Err(HistoryImportError::UrlTooLong);
            }
        }
        let len = entries.len();
        let len64 = u64::try_from(len).map_err(|_| HistoryImportError::TooManyEntries)?;
        let current_step =
            u64::try_from(current_index).map_err(|_| HistoryImportError::IndexOutOfRange {
                index: current_index,
                entries: len,
            })?;
        let base = self.next_entry.max(
            self.entries
                .iter()
                .map(|entry| entry.id.get().saturating_add(1))
                .max()
                .unwrap_or(0),
        );
        let mut ids = Vec::with_capacity(len);
        let mut replaced = Vec::with_capacity(len);
        for (index, imported) in entries.into_iter().enumerate() {
            let offset = u64::try_from(index).map_err(|_| HistoryImportError::TooManyEntries)?;
            let id = EntryId::new(base.saturating_add(offset));
            ids.push(id);
            let document = self.next_document.saturating_add(offset);
            let (url, local_html) = match imported {
                ImportedHistoryEntry::Remote { url } => (url, None),
                ImportedHistoryEntry::Local { url, html } => (url, Some(html)),
            };
            replaced.push(Entry {
                id,
                step: offset,
                url,
                title: String::new(),
                state: None,
                local_html,
                document,
                persisted: renderer::PersistedState::default(),
            });
        }
        let previous: Vec<EntryId> = self.entries.iter().map(|entry| entry.id).collect();
        self.evicted.extend(previous);
        self.entries = replaced;
        self.frames = BTreeMap::from([(
            FrameId::MAIN,
            Navigable {
                entries: ids.clone(),
                container: None,
                retained: false,
            },
        )]);
        self.pending.clear();
        self.documents = self
            .entries
            .iter()
            .map(|entry| (entry.document, DocumentState::default()))
            .collect();
        self.current_step = current_step;
        self.next_entry = base.saturating_add(len64);
        self.next_document = self.next_document.saturating_add(len64);
        let current = ids[current_index];
        self.enforce_limits();
        Ok(current)
    }

    pub(crate) fn commit(&mut self, commit: Commit) -> bool {
        match commit {
            Commit::Traverse { target, url } => {
                let Some(index) = self.locate_index(target.entry) else {
                    return false;
                };
                // https://html.spec.whatwg.org/multipage/browsing-the-web.html#populating-a-session-history-entry
                let document = self.entries[index].document;
                let state = self.documents.get(&document).cloned().unwrap_or_default();
                let next = self.take_document(state);
                // https://html.spec.whatwg.org/multipage/browsing-the-web.html#document-state — the entries that share the repopulated document state get the new document with it, unless a redirect moved it elsewhere.
                if self.entries[index].url.as_url()[..url::Position::AfterQuery]
                    == url.as_url()[..url::Position::AfterQuery]
                {
                    for entry in &mut self.entries {
                        if entry.document == document {
                            entry.document = next;
                        }
                    }
                    for navigable in self.frames.values_mut() {
                        if let Some(container) = &mut navigable.container
                            && container.document == document
                        {
                            container.document = next;
                        }
                    }
                }
                self.entries[index].url = url;
                self.entries[index].document = next;
                // https://html.spec.whatwg.org/multipage/browsing-the-web.html#apply-the-history-step
                self.current_step = target.step.max(self.entries[index].step);
            }
            Commit::Replace { url, name, request } => {
                let Some(active) = self.active_entry(FrameId::MAIN) else {
                    return false;
                };
                let state = DocumentState { name, request };
                self.replace_entry(FrameId::MAIN, active, None, url, state);
            }
            Commit::Push { url, name, request } => {
                let state = DocumentState { name, request };
                self.push_entry(FrameId::MAIN, None, url, state);
            }
        }
        self.unload_main_document();
        true
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#unload-a-document — every document below the main one goes with it, and its nested histories stay with its document state.
    pub(crate) fn unload_main_document(&mut self) {
        self.pending.clear();
        let nested: Vec<FrameId> = self
            .frames
            .keys()
            .copied()
            .filter(|frame| *frame != FrameId::MAIN && frame.get() < RETAINED_FRAMES)
            .collect();
        for frame in nested {
            let retained = FrameId::new(self.next_retained);
            self.next_retained = self.next_retained.saturating_add(1);
            self.rename_frame(frame, retained);
            self.renumber_entries(retained);
        }
        for navigable in self.frames.values_mut() {
            navigable.retained = navigable.container.is_some();
        }
        self.drop_unused_documents();
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#nested-history — the ids a renderer gave its entries mean nothing to the next one.
    fn renumber_entries(&mut self, frame: FrameId) {
        let entries = self
            .frames
            .get(&frame)
            .map_or_default(|navigable| navigable.entries.clone());
        let mut renumbered = Vec::with_capacity(entries.len());
        for id in entries {
            let next = self.allocate_id(None);
            if let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) {
                entry.id = next;
                renumbered.push(next);
                self.evicted.push(id);
            }
        }
        if let Some(navigable) = self.frames.get_mut(&frame) {
            navigable.entries = renumbered;
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#traverse-the-history-by-a-delta
    pub(crate) fn target_step(&self, step: HistoryStep) -> Option<u64> {
        match step {
            HistoryStep::Entry(entry) => self.locate(entry).map(|entry| entry.step),
            HistoryStep::Delta(delta) => self.step_from(self.current_step, delta),
        }
    }

    pub(crate) fn step_from(&self, from: u64, delta: i32) -> Option<u64> {
        let steps = self.used_steps();
        let target = Self::used_step_index(&steps, from).checked_add_signed(delta as isize)?;
        steps.get(target).copied()
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#get-all-navigables-whose-current-session-history-entry-will-change-or-reload
    pub(crate) fn moves_to(&self, target_step: u64) -> TraversalMoves {
        let mut moves = TraversalMoves::default();
        for frame in self.live_frames() {
            let Some(entry) = self.active_entry_at(frame, target_step) else {
                continue;
            };
            let current = self.active_entry(frame);
            if current == Some(entry) {
                continue;
            }
            let change = TraversalMove {
                entry,
                same_document: current.is_some_and(|current| self.same_document(current, entry)),
            };
            if frame == FrameId::MAIN {
                moves.main = Some(change);
            } else {
                moves.children.push((frame, change));
            }
        }
        moves
    }

    pub(crate) fn active_entry_at(&self, frame: FrameId, at_step: u64) -> Option<EntryId> {
        let ids = &self.frames.get(&frame)?.entries;
        ids.iter()
            .rev()
            .find(|id| self.locate(**id).is_some_and(|entry| entry.step <= at_step))
            .or_else(|| ids.first())
            .copied()
    }

    pub(crate) fn active_entry(&self, frame: FrameId) -> Option<EntryId> {
        self.active_entry_at(frame, self.current_step)
    }

    pub(crate) fn current_step(&self) -> u64 {
        self.current_step
    }

    pub(crate) fn set_current_step(&mut self, step: u64) {
        self.current_step = step;
    }

    pub(crate) fn current_entry(&self) -> EntryId {
        self.active_entry(FrameId::MAIN).unwrap_or(EntryId::new(0))
    }

    pub(crate) fn entry_url(&self, entry: EntryId) -> Option<&Url> {
        self.locate(entry).map(|entry| entry.url.as_url())
    }

    pub(crate) fn entry_navigable(&self, entry: EntryId) -> Option<&NavigableUrl> {
        self.locate(entry).map(|entry| &entry.url)
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#document-state
    pub(crate) fn same_document(&self, left: EntryId, right: EntryId) -> bool {
        match (self.locate(left), self.locate(right)) {
            (Some(left), Some(right)) => left.document == right.document,
            _ => false,
        }
    }

    pub(crate) fn traverse_same_document(&mut self, entry: EntryId) -> bool {
        let Some(target) = self.locate(entry) else {
            return false;
        };
        self.current_step = target.step;
        true
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#getting-all-used-history-steps
    pub(crate) fn retain_frame(&mut self, frame: FrameId) {
        self.pending.remove(&frame);
        if let Some(navigable) = self.frames.get_mut(&frame) {
            navigable.retained = navigable.container.is_some();
        }
        self.drop_unused_documents();
    }

    // https://html.spec.whatwg.org/multipage/history.html#joint-session-history
    pub(crate) fn remove_frame(&mut self, frame: FrameId) {
        if frame == FrameId::MAIN {
            return;
        }
        self.pending.remove(&frame);
        if let Some(navigable) = self.frames.remove(&frame) {
            self.entries
                .retain(|entry| !navigable.entries.contains(&entry.id));
            self.evicted.extend(navigable.entries);
            self.drop_unused_documents();
            self.clamp_current_step();
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#document-state — a document state lives as long as an entry holds it, and its nested histories go with it.
    fn drop_unused_documents(&mut self) {
        loop {
            let used: HashSet<u64> = self.entries.iter().map(|entry| entry.document).collect();
            self.documents.retain(|document, _| used.contains(document));
            let mut dropped = Vec::new();
            self.frames.retain(|_, navigable| {
                let keep = !navigable.retained
                    || navigable
                        .container
                        .is_some_and(|container| used.contains(&container.document));
                if !keep {
                    dropped.append(&mut navigable.entries);
                }
                keep
            });
            if dropped.is_empty() {
                return;
            }
            self.entries.retain(|entry| !dropped.contains(&entry.id));
            self.evicted.append(&mut dropped);
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#clear-the-forward-session-history
    fn truncate_forward(&mut self) {
        let step = self.current_step;
        self.drop_entries(|entry| entry.step > step);
    }

    fn drop_entries(&mut self, dropped: impl Fn(&Entry) -> bool) {
        let evicted: Vec<EntryId> = self
            .entries
            .extract_if(.., |entry| dropped(entry))
            .map(|entry| entry.id)
            .collect();
        for navigable in self.frames.values_mut() {
            navigable.entries.retain(|id| !evicted.contains(id));
        }
        self.evicted.extend(evicted);
        self.drop_unused_documents();
    }

    fn clamp_current_step(&mut self) {
        if let Some(step) = self
            .entries
            .iter()
            .filter(|entry| entry.step <= self.current_step)
            .map(|entry| entry.step)
            .max()
        {
            self.current_step = step;
        } else {
            self.current_step = 0;
        }
    }

    fn take_document(&mut self, state: DocumentState) -> u64 {
        let document = self.next_document;
        self.next_document = self.next_document.saturating_add(1);
        self.documents.insert(document, state);
        document
    }

    fn allocate_id(&mut self, requested: Option<EntryId>) -> EntryId {
        if let Some(id) = requested
            && !self.entries.iter().any(|entry| entry.id == id)
        {
            return id;
        }
        loop {
            let id = EntryId::new(self.next_entry);
            self.next_entry = self.next_entry.saturating_add(1);
            if !self.entries.iter().any(|entry| entry.id == id) {
                return id;
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
    fn push_entry(
        &mut self,
        frame: FrameId,
        requested: Option<EntryId>,
        url: NavigableUrl,
        state: DocumentState,
    ) -> EntryId {
        self.truncate_forward();
        let id = self.allocate_id(requested);
        let document = self.take_document(state);
        self.insert_entry(
            frame,
            Entry {
                id,
                step: self.current_step.saturating_add(1),
                url,
                title: String::new(),
                state: None,
                local_html: None,
                document,
                persisted: renderer::PersistedState::default(),
            },
        );
        id
    }

    fn insert_entry(&mut self, frame: FrameId, entry: Entry) {
        self.current_step = entry.step;
        if let Some(navigable) = self.frames.get_mut(&frame) {
            navigable.entries.push(entry.id);
        }
        self.entries.push(entry);
        self.enforce_limits();
    }

    fn total_bytes(&self) -> usize {
        self.entries
            .iter()
            .map(|entry| {
                entry.url.as_str().len()
                    + entry.title.len()
                    + entry.state.as_ref().map_or(0, String::len)
                    + entry.local_html.as_ref().map_or(0, String::len)
            })
            .chain(self.documents.values().map(|state| {
                state
                    .request
                    .resource
                    .as_ref()
                    .map_or(0, |resource| resource.body.len())
            }))
            .sum()
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/renderer_host/navigation_controller_impl.cc — a full history drops its oldest step, and every navigable keeps the entry it shows in the next one.
    fn enforce_limits(&mut self) {
        loop {
            let steps = self.used_steps();
            let full =
                steps.len() > MAX_HISTORY_STEPS || self.total_bytes() > MAX_HISTORY_TOTAL_BYTES;
            let (true, [first, second, ..]) = (full, steps.as_slice()) else {
                return;
            };
            if *first == self.current_step {
                return;
            }
            let shown: HashSet<EntryId> = self
                .frames
                .keys()
                .filter_map(|frame| self.active_entry_at(*frame, *second))
                .collect();
            for entry in &mut self.entries {
                if shown.contains(&entry.id) {
                    entry.step = entry.step.max(*second);
                }
            }
            self.drop_entries(|entry| entry.step < *second);
        }
    }

    fn replace_entry(
        &mut self,
        frame: FrameId,
        id: EntryId,
        requested: Option<EntryId>,
        url: NavigableUrl,
        state: DocumentState,
    ) -> EntryId {
        if url.as_str().len() > MAX_HISTORY_URL_BYTES {
            return id;
        }
        let Some(index) = self.locate_index(id) else {
            return id;
        };
        let new_id = if let Some(requested) = requested
            && requested != id
            && !self.entries.iter().any(|entry| entry.id == requested)
        {
            self.evicted.push(id);
            if let Some(navigable) = self.frames.get_mut(&frame) {
                for slot in &mut navigable.entries {
                    if *slot == id {
                        *slot = requested;
                    }
                }
            }
            self.entries[index].id = requested;
            requested
        } else {
            id
        };
        let document = self.take_document(state);
        self.entries[index].url = url;
        self.entries[index].title = String::new();
        self.entries[index].state = None;
        self.entries[index].local_html = None;
        self.entries[index].document = document;
        self.drop_unused_documents();
        self.enforce_limits();
        new_id
    }

    fn locate(&self, entry: EntryId) -> Option<&Entry> {
        self.entries.iter().find(|candidate| candidate.id == entry)
    }

    fn locate_index(&self, entry: EntryId) -> Option<usize> {
        self.entries
            .iter()
            .position(|candidate| candidate.id == entry)
    }
}
