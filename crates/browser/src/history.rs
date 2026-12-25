// https://html.spec.whatwg.org/multipage/history.html#joint-session-history
// https://html.spec.whatwg.org/multipage/browsing-the-web.html#session-history-entry

use std::collections::{BTreeMap, HashMap};
use std::fmt;

pub use renderer::EntryId;
use renderer::HistorySnapshot as RendererHistorySnapshot;
use renderer::{
    FrameId, HistoryHandling, JointHistory, JointHistorySnapshot, MAX_HISTORY_STATE_BYTES,
    MAX_HISTORY_URL_BYTES, MAX_SCROLL_REGIONS,
};
use url::Url;

use crate::navigable::NavigableUrl;

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#shared-history-push/replace-state-steps — UA-defined session history limits (128 entries, 4 KiB title, 8 MiB total).
const MAX_HISTORY_ENTRIES: usize = 128;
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
    },
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigation-must-be-a-replace
    Replace {
        url: NavigableUrl,
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
        name: Option<renderer::ContextName>,
    },
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
    Traverse {
        entry: EntryId,
        url: NavigableUrl,
    },
}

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
    frames: HashMap<FrameId, Vec<EntryId>>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#getting-all-used-history-steps — the navigables nested in an unloaded document, each with the navigable that showed that document.
    retained: BTreeMap<FrameId, FrameId>,
    pending: HashMap<FrameId, PendingChange>,
    evicted: Vec<EntryId>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#tn-current-session-history-step
    current_step: u64,
    next_document: u64,
    next_entry: u64,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#document-state
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-name
    names: HashMap<u64, renderer::ContextName>,
    // https://html.spec.whatwg.org/multipage/dom.html#is-initial-about:blank
    initial_document: Option<u64>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#tn-session-history-traversal-queue
    renderer_revision: u64,
}

impl SessionHistory {
    pub(crate) fn new(blank: NavigableUrl, name: Option<renderer::ContextName>) -> Self {
        let mut history = Self {
            entries: Vec::new(),
            frames: HashMap::new(),
            retained: BTreeMap::new(),
            pending: HashMap::new(),
            evicted: Vec::new(),
            current_step: 0,
            next_document: 1,
            next_entry: 1,
            names: name.map_or_default(|name| HashMap::from([(0, name)])),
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
        history.frames.insert(FrameId::MAIN, vec![EntryId::new(0)]);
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
        self.joint_snapshot_at(self.current_step, self.frames.keys().copied())
    }

    fn joint_snapshot_at(
        &self,
        current_step: u64,
        frames: impl Iterator<Item = FrameId>,
    ) -> JointHistorySnapshot {
        let frames: BTreeMap<FrameId, Vec<u64>> = frames
            .map(|frame| {
                let steps = self
                    .frames
                    .get(&frame)
                    .into_iter()
                    .flatten()
                    .filter_map(|id| self.locate(*id).map(|entry| entry.step))
                    .collect();
                (frame, steps)
            })
            .collect();
        let retained = self
            .retained
            .iter()
            .filter(|(frame, _)| frames.contains_key(frame))
            .map(|(frame, owner)| (*frame, *owner))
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
        self.frames
            .keys()
            .map(|frame| (*frame, self.state_of(self.active_entry(*frame))))
            .collect()
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#apply-the-traverse-history-step
    pub(crate) fn renderer_snapshot_for_entry(
        &self,
        entry: EntryId,
        target_step: u64,
    ) -> Option<RendererHistorySnapshot> {
        self.locate(entry)?;
        Some(RendererHistorySnapshot {
            joint: self.joint_snapshot_at(target_step, self.frames.keys().copied()),
            state: self.state_of(Some(entry)),
            persisted: self.persisted_of(Some(entry)),
        })
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#initialise-the-document-object — a new top-level document has no child navigables yet.
    pub(crate) fn mount_snapshot(&self) -> RendererHistorySnapshot {
        RendererHistorySnapshot {
            joint: self.joint_snapshot_at(self.current_step, std::iter::once(FrameId::MAIN)),
            state: self.state_of(self.active_entry(FrameId::MAIN)),
            persisted: self.persisted_of(self.active_entry(FrameId::MAIN)),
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

    pub(crate) fn frames(&self) -> Vec<FrameId> {
        self.frames.keys().copied().collect()
    }

    pub(crate) fn snapshot(&self) -> HistorySnapshot {
        let ids = self.frames.get(&FrameId::MAIN).cloned().unwrap_or_default();
        let entries: Vec<HistoryEntry> = ids
            .iter()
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

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
    pub(crate) fn add_frame(
        &mut self,
        frame: FrameId,
        url: NavigableUrl,
        requested: EntryId,
        name: Option<renderer::ContextName>,
    ) {
        if frame == FrameId::MAIN
            || self.frames.contains_key(&frame)
            || url.as_str().len() > MAX_HISTORY_URL_BYTES
        {
            return;
        }
        let document = self.take_document();
        if let Some(name) = name {
            self.names.insert(document, name);
        }
        let id = self.allocate_id(Some(requested));
        self.entries.push(Entry {
            id,
            step: self.current_step,
            url,
            title: String::new(),
            state: None,
            local_html: None,
            document,
            persisted: renderer::PersistedState::default(),
        });
        self.frames.insert(frame, vec![id]);
        self.evict_excess_entries(id);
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
            self.add_frame(frame, url, requested, None);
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
            let id = self.replace_entry(frame, current, Some(requested), url, name);
            return Some(id);
        }
        self.truncate_forward();
        let step = self.current_step.saturating_add(1);
        let id = self.insert_entry(frame, step, Some(requested), url, name, None);
        self.current_step = step;
        Some(id)
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
    pub(crate) fn commit_url(&mut self, frame: FrameId, url: NavigableUrl) {
        if let Some(change) = self.pending.remove(&frame) {
            match change {
                PendingChange::Push { id, name } => {
                    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
                    self.truncate_forward();
                    let step = self.current_step.saturating_add(1);
                    self.insert_entry(frame, step, Some(id), url, name, None);
                    self.current_step = step;
                }
                PendingChange::Replace {
                    entry,
                    replacement,
                    name,
                } => {
                    self.replace_entry(frame, entry, Some(replacement), url, name);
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
        }
        self.evict_excess_entries(id);
    }

    pub(crate) fn discard_pending(&mut self, frame: FrameId) {
        self.pending.remove(&frame);
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-name
    pub(crate) fn sync_current_name(&mut self, name: Option<&renderer::ContextName>) {
        let Some(id) = self.active_entry(FrameId::MAIN) else {
            return;
        };
        let Some(document) = self.locate(id).map(|entry| entry.document) else {
            return;
        };
        match name {
            Some(name) => {
                self.names.insert(document, name.clone());
            }
            None => {
                self.names.remove(&document);
            }
        }
    }

    pub(crate) fn name(&self, entry: EntryId) -> Option<renderer::ContextName> {
        self.locate(entry)
            .and_then(|entry| self.names.get(&entry.document).cloned())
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
                self.evict_excess_entries(active);
            }
            HistoryHandling::Push => {
                let Some(document) = self.locate(active).map(|entry| entry.document) else {
                    return;
                };
                let Some(title) = self.locate(active).map(|entry| entry.title.clone()) else {
                    return;
                };
                let local_html = self
                    .locate(active)
                    .and_then(|entry| entry.local_html.clone());
                // https://html.spec.whatwg.org/multipage/browsing-the-web.html#url-and-history-update-steps
                let persisted = self.persisted_of(Some(active));
                self.truncate_forward();
                let step = self.current_step.saturating_add(1);
                let id = self.insert_entry(frame, step, None, url, None, state);
                if let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) {
                    entry.document = document;
                    entry.title = title;
                    entry.local_html = local_html;
                    entry.persisted = persisted;
                }
                self.current_step = step;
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
        if replace {
            let index = self.locate_index(active)?;
            let old_document = self.entries[index].document;
            let document = self.take_document();
            self.entries[index].url = url;
            self.entries[index].local_html = Some(html);
            self.entries[index].title = String::new();
            self.entries[index].state = None;
            self.entries[index].persisted = renderer::PersistedState::default();
            self.entries[index].document = document;
            if let Some(name) = name {
                self.names.insert(document, name);
            }
            if !self
                .entries
                .iter()
                .any(|entry| entry.document == old_document)
            {
                self.names.remove(&old_document);
            }
            self.evict_excess_entries(active);
            return Some(active);
        }
        self.truncate_forward();
        let step = self.current_step.saturating_add(1);
        let id = self.insert_entry(FrameId::MAIN, step, None, url, name, None);
        if let Some(entry) = self.entries.iter_mut().find(|entry| entry.id == id) {
            entry.local_html = Some(html);
        }
        self.current_step = step;
        Some(id)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#is-initial-about:blank
    pub(crate) fn main_document_is_initial_about_blank(&self) -> bool {
        self.active_entry(FrameId::MAIN)
            .and_then(|active| self.locate(active))
            .is_some_and(|entry| Some(entry.document) == self.initial_document)
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps
    pub(crate) fn main_document_opened(&mut self) {
        let Some(document) = self
            .active_entry(FrameId::MAIN)
            .and_then(|active| self.locate(active))
            .map(|entry| entry.document)
        else {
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
        self.frames = HashMap::from([(FrameId::MAIN, ids.clone())]);
        self.pending.clear();
        self.names.clear();
        self.current_step = current_step;
        self.next_entry = base.saturating_add(len64);
        self.next_document = self.next_document.saturating_add(len64);
        let current = ids[current_index];
        self.evict_excess_entries(current);
        Ok(current)
    }

    pub(crate) fn commit(&mut self, commit: Commit) -> bool {
        match commit {
            Commit::Traverse { entry, url } => {
                let Some(index) = self.locate_index(entry) else {
                    return false;
                };
                // https://html.spec.whatwg.org/multipage/browsing-the-web.html#populating-a-session-history-entry
                let document = self.entries[index].document;
                let step = self.entries[index].step;
                let next = self.take_document();
                let name = self.names.get(&document).cloned();
                // https://html.spec.whatwg.org/multipage/browsing-the-web.html#document-state — the entries that share the repopulated document state get the new document with it, unless a redirect moved it elsewhere.
                if self.entries[index].url.as_url()[..url::Position::AfterQuery]
                    == url.as_url()[..url::Position::AfterQuery]
                {
                    for entry in &mut self.entries {
                        if entry.document == document {
                            entry.document = next;
                        }
                    }
                }
                self.entries[index].url = url;
                self.entries[index].document = next;
                if let Some(name) = name {
                    self.names.insert(next, name);
                }
                if !self
                    .entries
                    .iter()
                    .any(|candidate| candidate.document == document)
                {
                    self.names.remove(&document);
                }
                self.current_step = step;
                true
            }
            Commit::Replace { url, name } => {
                let Some(active) = self.active_entry(FrameId::MAIN) else {
                    return false;
                };
                self.replace_entry(FrameId::MAIN, active, None, url, name);
                true
            }
            Commit::Push { url, name } => {
                self.truncate_forward();
                let step = self.current_step.saturating_add(1);
                self.insert_entry(FrameId::MAIN, step, None, url, name, None);
                self.current_step = step;
                true
            }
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
        for frame in self.frames() {
            if self.retained.contains_key(&frame) {
                continue;
            }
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
        let ids = self.frames.get(&frame)?;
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
    pub(crate) fn retain_frame(&mut self, frame: FrameId, owner: FrameId) {
        if self.frames.contains_key(&frame) {
            self.pending.remove(&frame);
            self.retained.insert(frame, owner);
        }
    }

    // https://html.spec.whatwg.org/multipage/history.html#joint-session-history
    pub(crate) fn remove_frame(&mut self, frame: FrameId) {
        if frame == FrameId::MAIN {
            return;
        }
        self.retained.remove(&frame);
        let nested: Vec<FrameId> = self
            .retained
            .iter()
            .filter(|(_, owner)| **owner == frame)
            .map(|(nested, _)| *nested)
            .collect();
        for nested in nested {
            self.remove_frame(nested);
        }
        let Some(ids) = self.frames.remove(&frame) else {
            return;
        };
        self.pending.remove(&frame);
        let documents: Vec<u64> = ids
            .iter()
            .filter_map(|id| self.locate(*id).map(|entry| entry.document))
            .collect();
        self.entries.retain(|entry| !ids.contains(&entry.id));
        self.evicted.extend(ids);
        for document in documents {
            if !self.entries.iter().any(|entry| entry.document == document) {
                self.names.remove(&document);
            }
        }
        self.clamp_current_step();
    }

    pub(crate) fn clear_children(&mut self) {
        let children: Vec<FrameId> = self
            .frames
            .keys()
            .copied()
            .filter(|frame| *frame != FrameId::MAIN)
            .collect();
        for frame in children {
            self.remove_frame(frame);
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#clear-the-forward-session-history
    fn truncate_forward(&mut self) {
        let mut removed_docs = Vec::new();
        let mut removed_ids = Vec::new();
        for entry in &self.entries {
            if entry.step > self.current_step {
                removed_docs.push(entry.document);
                removed_ids.push(entry.id);
            }
        }
        self.entries.retain(|entry| entry.step <= self.current_step);
        self.evicted.extend(removed_ids);
        let live: Vec<EntryId> = self.entries.iter().map(|entry| entry.id).collect();
        for ids in self.frames.values_mut() {
            ids.retain(|id| live.contains(id));
        }
        for document in removed_docs {
            if !self.entries.iter().any(|entry| entry.document == document) {
                self.names.remove(&document);
            }
        }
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

    fn frame_of(&self, entry: EntryId) -> Option<FrameId> {
        self.frames
            .iter()
            .find(|(_, ids)| ids.contains(&entry))
            .map(|(frame, _)| *frame)
    }

    fn take_document(&mut self) -> u64 {
        let document = self.next_document;
        self.next_document = self.next_document.saturating_add(1);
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

    fn insert_entry(
        &mut self,
        frame: FrameId,
        step: u64,
        requested: Option<EntryId>,
        url: NavigableUrl,
        name: Option<renderer::ContextName>,
        state: Option<String>,
    ) -> EntryId {
        let document = self.take_document();
        if let Some(name) = name {
            self.names.insert(document, name);
        }
        let id = self.allocate_id(requested);
        self.entries.push(Entry {
            id,
            step,
            url,
            title: String::new(),
            state,
            local_html: None,
            document,
            persisted: renderer::PersistedState::default(),
        });
        self.frames.entry(frame).or_default().push(id);
        self.evict_excess_entries(id);
        id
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
            .sum()
    }

    fn evict_excess_entries(&mut self, keep: EntryId) {
        while self.entries.len() > MAX_HISTORY_ENTRIES
            || (self.entries.len() > 1 && self.total_bytes() > MAX_HISTORY_TOTAL_BYTES)
        {
            let Some(evict_index) = self.entries.iter().position(|entry| entry.id != keep) else {
                break;
            };
            let evicted = self.entries.remove(evict_index);
            self.evicted.push(evicted.id);
            if let Some(evicted_frame) = self.frame_of(evicted.id)
                && let Some(ids) = self.frames.get_mut(&evicted_frame)
            {
                ids.retain(|candidate| *candidate != evicted.id);
            }
            if !self
                .entries
                .iter()
                .any(|entry| entry.document == evicted.document)
            {
                self.names.remove(&evicted.document);
            }
        }
    }

    fn replace_entry(
        &mut self,
        frame: FrameId,
        id: EntryId,
        requested: Option<EntryId>,
        url: NavigableUrl,
        name: Option<renderer::ContextName>,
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
            if let Some(ids) = self.frames.get_mut(&frame) {
                for slot in ids.iter_mut() {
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
        let old_document = self.entries[index].document;
        let document = self.take_document();
        self.entries[index].url = url;
        self.entries[index].title = String::new();
        self.entries[index].state = None;
        self.entries[index].local_html = None;
        self.entries[index].document = document;
        if let Some(name) = name {
            self.names.insert(document, name);
        }
        if !self
            .entries
            .iter()
            .any(|entry| entry.document == old_document)
        {
            self.names.remove(&old_document);
        }
        self.evict_excess_entries(new_id);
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
