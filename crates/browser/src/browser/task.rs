use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use ::extensions::{TabChangeInfo, TabStatus};
use tokio::sync::{broadcast, mpsc, watch};
use url::Url;

use crate::actor::{
    NewTab, RemoteWindowMessage, RendererAdoption, TabHandle, TabId, TabRuntime, TabTask,
};
use crate::context::{BrowserContext, UserContextId};
use crate::frames::FrameInfo;
use crate::intercept::NetworkBroker;
use crate::manager::{BrowsingContextGroupId, RendererProcessManager};
use crate::prompt::PromptBroker;

use super::{BrowserError, BrowserLifecycleEvent, Command, LifecycleNotifier, OpenWindowOptions};

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TabNames {
    pub(crate) live: Option<renderer::ContextName>,
    pub(crate) document: Option<renderer::ContextName>,
}

impl TabNames {
    pub(crate) fn from_name(name: Option<&renderer::ContextName>) -> Self {
        Self {
            live: name.cloned(),
            document: name.cloned(),
        }
    }
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "the browser record mirrors independent tab state flags"
)]
struct TabRecord {
    task: Option<TabTask>,
    user_context: UserContextId,
    // https://html.spec.whatwg.org/multipage/document-sequences.html#browsing-context-group
    group: BrowsingContextGroupId,
    hidden: bool,
    opener: Option<TabId>,
    opener_frame: Option<renderer::FrameId>,
    // https://w3c.github.io/webdriver-bidi/#original-opener
    original_opener: Option<(TabId, renderer::FrameId)>,
    names: TabNames,
    frames: crate::frames::FrameTree,
    script_created: bool,
    // https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setTimezoneOverride
    time_zone: Option<renderer::TimeZone>,
    created: u64,
    // https://developer.chrome.com/docs/extensions/reference/api/tabs#type-Tab — the position of the tab in its window.
    index: i64,
    title: String,
    status: TabStatus,
    pending_url: Option<String>,
    pinned: bool,
    muted: bool,
    auto_discardable: bool,
    group_id: i64,
}

impl TabRecord {
    fn new(
        user_context: UserContextId,
        group: BrowsingContextGroupId,
        hidden: bool,
        created: u64,
        index: i64,
    ) -> Self {
        Self {
            task: None,
            user_context,
            group,
            hidden,
            opener: None,
            opener_frame: None,
            original_opener: None,
            names: TabNames::default(),
            frames: crate::frames::FrameTree::default(),
            script_created: false,
            time_zone: None,
            created,
            index,
            title: String::new(),
            status: TabStatus::Complete,
            pending_url: None,
            pinned: false,
            muted: false,
            auto_discardable: true,
            group_id: -1,
        }
    }

    fn is_live(&self) -> bool {
        self.task.is_some()
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs#type-Tab — the browser holds the unredacted tab; each extension sees only what it may read.
#[expect(
    clippy::struct_excessive_bools,
    reason = "the snapshot mirrors the Chrome Tab shape, whose state flags are independent booleans"
)]
#[derive(Clone, Debug)]
pub(crate) struct TabSnapshot {
    pub(crate) id: TabId,
    pub(crate) index: i64,
    pub(crate) window_id: i64,
    pub(crate) opener_tab_id: Option<i64>,
    pub(crate) active: bool,
    pub(crate) highlighted: bool,
    pub(crate) pinned: bool,
    pub(crate) audible: bool,
    pub(crate) muted: bool,
    pub(crate) frozen: bool,
    pub(crate) discarded: bool,
    pub(crate) auto_discardable: bool,
    pub(crate) group_id: i64,
    pub(crate) status: TabStatus,
    pub(crate) incognito: bool,
    pub(crate) url: String,
    pub(crate) pending_url: Option<String>,
    pub(crate) title: String,
    pub(crate) favicon_url: Option<String>,
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs#events — the registry publishes what changed, and the extension layer redacts it per extension.
#[derive(Clone, Debug)]
pub(crate) enum TabChange {
    Created {
        tab: TabSnapshot,
    },
    Updated {
        tab: TabSnapshot,
        change: TabChangeInfo,
    },
    Removed {
        tab_id: TabId,
        window_id: i64,
        is_window_closing: bool,
    },
    Activated {
        tab: TabSnapshot,
    },
}

#[derive(Default)]
struct WindowMap {
    ids: HashMap<UserContextId, i64>,
    next: i64,
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs#method-query — one window per user context, and the newest tab of a window is its active tab.
const TAB_CHANGE_CAPACITY: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RegistryError {
    UnknownTab(TabId),
    TabClosed(TabId),
}

impl fmt::Display for RegistryError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownTab(id) => write!(formatter, "tab {id} is not registered"),
            Self::TabClosed(id) => write!(formatter, "tab {id} has no live task"),
        }
    }
}

impl std::error::Error for RegistryError {}

impl From<RegistryError> for renderer::TabError {
    fn from(error: RegistryError) -> Self {
        logging::debug!(target: "browser::tab", "tab registry write failed: {error}");
        Self::ActorStopped
    }
}

impl From<RegistryError> for BrowserError {
    fn from(error: RegistryError) -> Self {
        logging::debug!(target: "browser::tabs", "tab registry write failed: {error}");
        Self::UnknownTab
    }
}

fn record_mut(
    records: &mut HashMap<TabId, TabRecord>,
    id: TabId,
) -> Result<&mut TabRecord, RegistryError> {
    records.get_mut(&id).ok_or(RegistryError::UnknownTab(id))
}

fn index_locked(records: &HashMap<TabId, TabRecord>, id: TabId) -> i64 {
    records.get(&id).map_or(0, |record| record.index)
}

#[derive(Clone)]
struct TabRecordView {
    window_context: UserContextId,
    opener: Option<TabId>,
    title: String,
    status: TabStatus,
    pending_url: Option<String>,
    pinned: bool,
    muted: bool,
    auto_discardable: bool,
    group_id: i64,
    url: String,
}

fn record_view(record: &TabRecord) -> TabRecordView {
    TabRecordView {
        window_context: record.user_context.clone(),
        opener: record.opener,
        title: record.title.clone(),
        status: record.status,
        pending_url: record.pending_url.clone(),
        pinned: record.pinned,
        muted: record.muted,
        auto_discardable: record.auto_discardable,
        group_id: record.group_id,
        url: record.frames.main_url(),
    }
}

fn record_snapshot(
    id: TabId,
    view: TabRecordView,
    index: i64,
    window_id: i64,
    active: bool,
) -> TabSnapshot {
    TabSnapshot {
        id,
        index,
        window_id,
        opener_tab_id: view.opener.map(TabId::to_wire),
        active,
        highlighted: active,
        pinned: view.pinned,
        audible: false,
        muted: view.muted,
        frozen: false,
        discarded: false,
        auto_discardable: view.auto_discardable,
        group_id: view.group_id,
        status: view.status,
        incognito: !view.window_context.is_default(),
        url: view.url,
        pending_url: view.pending_url,
        title: view.title,
        favicon_url: None,
    }
}

fn live_record_mut(
    records: &mut HashMap<TabId, TabRecord>,
    id: TabId,
) -> Result<&mut TabRecord, RegistryError> {
    match records.get_mut(&id) {
        Some(record) if record.is_live() => Ok(record),
        Some(_) => Err(RegistryError::TabClosed(id)),
        None => Err(RegistryError::UnknownTab(id)),
    }
}

pub(crate) struct NameCommit {
    tabs: TabRegistry,
    id: TabId,
    previous: TabNames,
    installed: TabNames,
    accepted: bool,
}

impl NameCommit {
    pub(crate) fn accept(mut self) {
        self.accepted = true;
    }
}

impl Drop for NameCommit {
    fn drop(&mut self) {
        if self.accepted {
            return;
        }
        let mut records = self.tabs.lock();
        let Some(record) = records.get_mut(&self.id).filter(|record| record.is_live()) else {
            return;
        };
        if record.names == self.installed {
            record.names = self.previous.clone();
        }
    }
}

// https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks — the frame state a renderer may read, captured while its ownership of the frame is verified.
pub(crate) struct HostedFrame {
    pub(crate) url: Option<String>,
    pub(crate) content_scripts: Vec<crate::frames::ContentScriptWorld>,
}

#[derive(Clone)]
pub(crate) struct TabRegistry {
    records: Arc<Mutex<HashMap<TabId, TabRecord>>>,
    windows: Arc<Mutex<WindowMap>>,
    active: Arc<Mutex<HashMap<UserContextId, TabId>>>,
    // https://developer.chrome.com/docs/extensions/reference/api/windows#the-current-window — a caller without a window of its own, such as a service worker, acts on the last focused window.
    last_focused: Arc<Mutex<Option<UserContextId>>>,
    changes: broadcast::Sender<TabChange>,
    next_created: Arc<std::sync::atomic::AtomicU64>,
    // https://html.spec.whatwg.org/multipage/document-sequences.html#browsing-context-group — group 0 is never assigned, so a missing record can never collide with a live group.
    next_group: Arc<std::sync::atomic::AtomicU64>,
    // https://developer.chrome.com/docs/extensions/reference/api/offscreen — an extension owns at most one offscreen document, and it is a hidden tab.
    offscreen: Arc<Mutex<std::collections::BTreeMap<::extensions::ExtensionId, TabId>>>,
}

impl TabRegistry {
    pub(crate) fn new() -> Self {
        let mut windows = WindowMap {
            ids: HashMap::new(),
            next: 2,
        };
        windows.ids.insert(UserContextId::default_context(), 1);
        let (changes, _) = broadcast::channel(TAB_CHANGE_CAPACITY);
        Self {
            records: Arc::new(Mutex::new(HashMap::new())),
            windows: Arc::new(Mutex::new(windows)),
            active: Arc::new(Mutex::new(HashMap::new())),
            last_focused: Arc::new(Mutex::new(None)),
            changes,
            next_created: Arc::new(std::sync::atomic::AtomicU64::new(1)),
            next_group: Arc::new(std::sync::atomic::AtomicU64::new(1)),
            // https://developer.chrome.com/docs/extensions/reference/api/offscreen — an extension owns at most one offscreen document, and it is a hidden tab.
            offscreen: Arc::new(Mutex::new(std::collections::BTreeMap::new())),
        }
    }

    pub(crate) fn changes(&self) -> broadcast::Receiver<TabChange> {
        self.changes.subscribe()
    }

    fn publish(&self, change: TabChange) {
        let _ = self.changes.send(change);
    }

    pub(crate) fn window_id(&self, context: &UserContextId) -> i64 {
        let mut windows = self.windows.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(id) = windows.ids.get(context) {
            return *id;
        }
        let id = windows.next;
        windows.next += 1;
        windows.ids.insert(context.clone(), id);
        id
    }

    pub(crate) fn window_context(&self, window_id: i64) -> Option<UserContextId> {
        self.windows
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .ids
            .iter()
            .find(|(_, id)| **id == window_id)
            .map(|(context, _)| context.clone())
    }

    // https://developer.chrome.com/docs/extensions/reference/api/windows#method-remove — a removed window is forgotten, and asking for its context again allocates a fresh id.
    pub(crate) fn remove_window(&self, window_id: i64) -> Option<UserContextId> {
        let mut windows = self.windows.lock().unwrap_or_else(PoisonError::into_inner);
        let context = windows
            .ids
            .iter()
            .find(|(_, id)| **id == window_id)
            .map(|(context, _)| context.clone())?;
        windows.ids.remove(&context);
        Some(context)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/windows#method-getAll — the window map is the single source of window ids, and a context keeps its id for its lifetime.
    pub(crate) fn window_ids(&self) -> Vec<i64> {
        let windows = self.windows.lock().unwrap_or_else(PoisonError::into_inner);
        let mut ids: Vec<i64> = windows.ids.values().copied().collect();
        ids.sort_unstable();
        ids
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-group — group membership is a tab property, so the registry records it with the tab.
    pub(crate) fn set_group(
        &self,
        ids: &[TabId],
        group_id: i64,
    ) -> Result<Vec<TabSnapshot>, RegistryError> {
        let mut snapshots = Vec::with_capacity(ids.len());
        for id in ids {
            let (index, context, view) = {
                let mut records = self.lock();
                let record = live_record_mut(&mut records, *id)?;
                record.group_id = group_id;
                let view = record_view(record);
                let context = record.user_context.clone();
                (index_locked(&records, *id), context, view)
            };
            let window_id = self.window_id(&context);
            let active = self.active_tab(&context) == Some(*id);
            let snapshot = record_snapshot(*id, view, index, window_id, active);
            self.publish(TabChange::Updated {
                tab: snapshot.clone(),
                change: TabChangeInfo {
                    group_id: Some(group_id),
                    ..TabChangeInfo::default()
                },
            });
            snapshots.push(snapshot);
        }
        Ok(snapshots)
    }

    pub(crate) fn tabs_in_group(&self, group_id: i64) -> Vec<TabId> {
        let records = self.lock();
        records
            .iter()
            .filter(|(_, record)| record.is_live() && record.group_id == group_id)
            .map(|(id, _)| *id)
            .collect()
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-move — this browser has one window per user context, so a move only ever reorders the tab strip.
    pub(crate) fn move_tabs(
        &self,
        ids: &[TabId],
        window_id: i64,
        index: i64,
    ) -> Result<Vec<TabSnapshot>, RegistryError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let context = self
            .window_context(window_id)
            .ok_or(RegistryError::UnknownTab(ids[0]))?;
        let mut records = self.lock();
        for id in ids {
            let record = records.get(id).ok_or(RegistryError::UnknownTab(*id))?;
            if record.user_context != context {
                return Err(RegistryError::UnknownTab(*id));
            }
        }
        let mut ordered: Vec<TabId> = records
            .iter()
            .filter(|(_, record)| record.is_live() && record.user_context == context)
            .map(|(id, _)| *id)
            .collect();
        ordered.sort_by_key(|id| records.get(id).map_or(i64::MAX, |record| record.index));
        ordered.retain(|id| !ids.contains(id));
        // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-move — a negative index means the end of the strip.
        let position = if index < 0 {
            ordered.len()
        } else {
            usize::try_from(index)
                .unwrap_or(usize::MAX)
                .min(ordered.len())
        };
        ordered.splice(position..position, ids.iter().copied());
        for (position, id) in (0_i64..).zip(&ordered) {
            if let Some(record) = records.get_mut(id) {
                record.index = position;
            }
        }
        drop(records);
        Ok(ids
            .iter()
            .filter_map(|id| self.snapshot(*id))
            .collect::<Vec<_>>())
    }

    pub(crate) fn active_tab(&self, context: &UserContextId) -> Option<TabId> {
        self.active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(context)
            .copied()
    }

    pub(crate) fn set_active(&self, id: TabId) -> Result<(), RegistryError> {
        let context = {
            let mut records = self.lock();
            live_record_mut(&mut records, id)?.user_context.clone()
        };
        self.activate(context, id);
        Ok(())
    }

    fn activate(&self, context: UserContextId, id: TabId) {
        if self.mark_active(context, id) != Some(id) {
            self.announce_active(id);
        }
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#event-onCreated — a tab created active is reported active before its onActivated event follows.
    fn mark_active(&self, context: UserContextId, id: TabId) -> Option<TabId> {
        self.last_focused
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .replace(context.clone());
        self.active
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(context, id)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/windows#the-current-window — the window of the most recently activated tab, or the default window once that one is gone.
    pub(crate) fn last_focused_context(&self) -> UserContextId {
        let last = self
            .last_focused
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let windows = self.windows.lock().unwrap_or_else(PoisonError::into_inner);
        last.filter(|context| windows.ids.contains_key(context))
            .unwrap_or_else(UserContextId::default_context)
    }

    pub(crate) fn announce_active(&self, id: TabId) {
        if let Some(tab) = self.snapshot(id) {
            self.publish(TabChange::Activated { tab });
        }
    }

    pub(crate) fn snapshot(&self, id: TabId) -> Option<TabSnapshot> {
        let (view, index, context) = {
            let records = self.lock();
            let record = records
                .get(&id)
                .filter(|record| record.is_live() && !record.hidden)?;
            let view = record_view(record);
            let context = record.user_context.clone();
            (view, index_locked(&records, id), context)
        };
        let window_id = self.window_id(&context);
        let active = self.active_tab(&context) == Some(id);
        Some(record_snapshot(id, view, index, window_id, active))
    }

    pub(crate) fn snapshots(&self) -> Vec<TabSnapshot> {
        let ids: Vec<TabId> = {
            let records = self.lock();
            records
                .iter()
                .filter(|(_, record)| record.is_live() && !record.hidden)
                .map(|(id, _)| *id)
                .collect()
        };
        let mut snapshots: Vec<TabSnapshot> =
            ids.into_iter().filter_map(|id| self.snapshot(id)).collect();
        snapshots.sort_by_key(|snapshot| (snapshot.window_id, snapshot.index));
        snapshots
    }

    pub(crate) fn tab_created(&self, id: TabId) -> Option<TabSnapshot> {
        let snapshot = self.snapshot(id)?;
        self.publish(TabChange::Created {
            tab: snapshot.clone(),
        });
        Some(snapshot)
    }

    pub(crate) fn tab_removed(&self, id: TabId, window_id: i64) {
        self.publish(TabChange::Removed {
            tab_id: id,
            window_id,
            is_window_closing: false,
        });
    }

    pub(crate) fn activate_after_removal(&self, context: &UserContextId) {
        if self.active_tab(context).is_some() {
            return;
        }
        let next = {
            let records = self.lock();
            records
                .iter()
                .filter(|(_, record)| record.is_live() && record.user_context == *context)
                .max_by_key(|(_, record)| record.created)
                .map(|(id, _)| *id)
        };
        if let Some(id) = next {
            self.activate(context.clone(), id);
        }
    }

    fn mutate_tab(
        &self,
        id: TabId,
        mutate: impl FnOnce(&mut TabRecord) -> Result<Option<TabChangeInfo>, RegistryError>,
    ) -> Result<(), RegistryError> {
        let (index, context, view, change) = {
            let mut records = self.lock();
            let record = live_record_mut(&mut records, id)?;
            let Some(change) = mutate(record)? else {
                return Ok(());
            };
            let view = record_view(record);
            let context = record.user_context.clone();
            let index = index_locked(&records, id);
            (index, context, view, change)
        };
        let tab = self.snapshot_with(id, index, &context, view);
        self.publish(TabChange::Updated { tab, change });
        Ok(())
    }

    pub(crate) fn set_title(&self, id: TabId, title: String) -> Result<(), RegistryError> {
        self.mutate_tab(id, |record| {
            if record.title == title {
                return Ok(None);
            }
            record.title.clone_from(&title);
            Ok(Some(TabChangeInfo {
                title: Some(title),
                ..TabChangeInfo::default()
            }))
        })
    }

    pub(crate) fn begin_navigation(&self, id: TabId, url: &str) -> Result<(), RegistryError> {
        self.mutate_tab(id, |record| {
            record.status = TabStatus::Loading;
            record.pending_url = Some(url.to_owned());
            Ok(Some(TabChangeInfo {
                status: Some(TabStatus::Loading),
                ..TabChangeInfo::default()
            }))
        })
    }

    pub(crate) fn finish_navigation(&self, id: TabId) -> Result<(), RegistryError> {
        self.mutate_tab(id, |record| {
            let status_changed = record.status != TabStatus::Complete;
            record.status = TabStatus::Complete;
            record.pending_url = None;
            if !status_changed {
                return Ok(None);
            }
            let url = record.frames.main_url();
            Ok(Some(TabChangeInfo {
                status: Some(TabStatus::Complete),
                url: (!url.is_empty()).then_some(url),
                ..TabChangeInfo::default()
            }))
        })
    }

    pub(crate) fn set_pinned(&self, id: TabId, pinned: bool) -> Result<(), RegistryError> {
        self.mutate_tab(id, |record| {
            if record.pinned == pinned {
                return Ok(None);
            }
            record.pinned = pinned;
            Ok(Some(TabChangeInfo {
                pinned: Some(pinned),
                ..TabChangeInfo::default()
            }))
        })
    }

    pub(crate) fn set_muted(&self, id: TabId, muted: bool) -> Result<(), RegistryError> {
        self.mutate_tab(id, |record| {
            if record.muted == muted {
                return Ok(None);
            }
            record.muted = muted;
            Ok(Some(TabChangeInfo {
                muted: Some(muted),
                ..TabChangeInfo::default()
            }))
        })
    }

    pub(crate) fn set_auto_discardable(
        &self,
        id: TabId,
        auto_discardable: bool,
    ) -> Result<(), RegistryError> {
        self.mutate_tab(id, |record| {
            if record.auto_discardable == auto_discardable {
                return Ok(None);
            }
            record.auto_discardable = auto_discardable;
            Ok(Some(TabChangeInfo {
                auto_discardable: Some(auto_discardable),
                ..TabChangeInfo::default()
            }))
        })
    }

    fn snapshot_with(
        &self,
        id: TabId,
        index: i64,
        context: &UserContextId,
        view: TabRecordView,
    ) -> TabSnapshot {
        let window_id = self.window_id(context);
        let active = self.active_tab(context) == Some(id);
        record_snapshot(id, view, index, window_id, active)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#event-onUpdated — a tab that is not live yet has no observers; onCreated carries its URL.
    fn publish_url_change(&self, id: TabId) {
        let (index, context, view) = {
            let records = self.lock();
            let Some(record) = records.get(&id).filter(|record| record.is_live()) else {
                return;
            };
            let view = record_view(record);
            let context = record.user_context.clone();
            (index_locked(&records, id), context, view)
        };
        let change = TabChangeInfo {
            url: Some(view.url.clone()),
            ..TabChangeInfo::default()
        };
        let tab = self.snapshot_with(id, index, &context, view);
        self.publish(TabChange::Updated { tab, change });
    }

    pub(crate) fn offscreen_tab(&self, extension: ::extensions::ExtensionId) -> Option<TabId> {
        self.offscreen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&extension)
            .copied()
    }

    pub(crate) fn set_offscreen_tab(&self, extension: ::extensions::ExtensionId, tab: TabId) {
        self.offscreen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(extension, tab);
    }

    pub(crate) fn remove_offscreen_tab(
        &self,
        extension: ::extensions::ExtensionId,
    ) -> Option<TabId> {
        self.offscreen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&extension)
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<TabId, TabRecord>> {
        self.records.lock().unwrap_or_else(PoisonError::into_inner)
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#find-a-navigable-by-target-name — only navigables in the caller's browsing context group are searched.
    pub(crate) fn find_by_name(
        &self,
        caller: TabId,
        name: &renderer::ContextName,
    ) -> Option<TabId> {
        let records = self.lock();
        let group = records.get(&caller).map(|record| record.group);
        let group = group?;
        records
            .iter()
            .find(|(_id, record)| {
                record
                    .names
                    .live
                    .as_ref()
                    .is_some_and(|live| live.as_str() == name.as_str())
                    && record.group == group
            })
            .map(|(id, _)| *id)
    }

    pub(crate) fn insert_name(
        &self,
        id: TabId,
        name: Option<&renderer::ContextName>,
    ) -> Result<(), RegistryError> {
        let mut records = self.lock();
        record_mut(&mut records, id)?.names = TabNames::from_name(name);
        Ok(())
    }

    pub(crate) fn rename(
        &self,
        id: TabId,
        change: renderer::NameChange,
    ) -> Result<(), RegistryError> {
        let mut records = self.lock();
        let record = live_record_mut(&mut records, id)?;
        match change {
            renderer::NameChange::Assigned(name) => {
                record.names = TabNames::from_name(name.as_ref());
            }
            // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
            renderer::NameChange::Reset => {
                record.names.live = None;
            }
        }
        Ok(())
    }

    pub(crate) fn settle_document_name(
        &self,
        id: TabId,
        outgoing: Option<&renderer::ContextName>,
        name: Option<renderer::ContextName>,
    ) -> Result<(), RegistryError> {
        let mut records = self.lock();
        let record = live_record_mut(&mut records, id)?;
        if record.names.document.as_ref() != outgoing {
            return Ok(());
        }
        record.names.document = name;
        Ok(())
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
    pub(crate) fn commit_name(
        &self,
        id: TabId,
        name: Option<&renderer::ContextName>,
    ) -> Result<NameCommit, RegistryError> {
        let installed = TabNames::from_name(name);
        let previous = {
            let mut records = self.lock();
            let record = live_record_mut(&mut records, id)?;
            std::mem::replace(&mut record.names, installed.clone())
        };
        Ok(NameCommit {
            tabs: self.clone(),
            id,
            previous,
            installed,
            accepted: false,
        })
    }

    pub(crate) fn name(&self, id: TabId) -> Option<renderer::ContextName> {
        self.lock()
            .get(&id)
            .and_then(|record| record.names.live.clone())
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-name
    pub(crate) fn document_name(&self, id: TabId) -> Option<renderer::ContextName> {
        self.lock()
            .get(&id)
            .and_then(|record| record.names.document.clone())
    }

    #[cfg(test)]
    pub(crate) fn add_fixture(&self, id: TabId) {
        self.create(id, UserContextId::default_context(), None, false);
        self.attach(id, TabTask::fixture(id))
            .expect("a fixture tab is registered");
    }

    pub(crate) fn tab(&self, id: TabId) -> Option<TabHandle> {
        self.lock()
            .get(&id)
            .and_then(|record| record.task.as_ref())
            .map(|task| task.handle.clone())
    }

    pub(crate) fn emit(&self, id: TabId, event: crate::actor::TabEvent) {
        if let Some(task) = self.lock().get(&id).and_then(|record| record.task.as_ref()) {
            task.emit(event);
        }
    }

    pub(crate) fn opener(&self, id: TabId) -> Option<TabId> {
        self.lock().get(&id).and_then(|record| record.opener)
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#popup-sandboxing-flag-set
    pub(crate) fn set_sandbox(
        &self,
        id: TabId,
        sandbox: renderer::SandboxFlags,
    ) -> Result<(), RegistryError> {
        let mut records = self.lock();
        record_mut(&mut records, id)?
            .frames
            .set_popup_sandbox(sandbox);
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn sandbox(&self, id: TabId) -> renderer::SandboxFlags {
        self.lock()
            .get(&id)
            .map_or_default(|record| record.frames.popup_sandbox())
    }

    pub(crate) fn main_csp(&self, id: TabId) -> renderer::SandboxFlags {
        self.lock()
            .get(&id)
            .map_or_default(|record| record.frames.main_csp())
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-creation-sandboxing-flags
    // https://html.spec.whatwg.org/multipage/browsers.html#popup-sandboxing-flag-set
    pub(crate) fn register_frame(
        &self,
        tab: TabId,
        frame: renderer::FrameId,
        parent: renderer::FrameId,
        kind: renderer::FrameKind,
        reported: renderer::SandboxFlags,
        host: crate::wire::RendererAssignmentId,
    ) -> Result<bool, RegistryError> {
        Ok(record_mut(&mut self.lock(), tab)?
            .frames
            .register(frame, parent, kind, reported, host))
    }

    // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks — an adopted renderer inherits the host of the blank document it already runs.
    pub(crate) fn set_main_host(
        &self,
        tab: TabId,
        host: crate::wire::RendererAssignmentId,
    ) -> Result<(), RegistryError> {
        let mut records = self.lock();
        record_mut(&mut records, tab)?.frames.set_main_host(host);
        Ok(())
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-origin
    pub(crate) fn frame_origin(
        &self,
        tab: TabId,
        frame: renderer::FrameId,
    ) -> Option<renderer::SerializedOrigin> {
        let records = self.lock();
        let record = records.get(&tab)?;
        record
            .frames
            .origin(frame)
            .map(|origin| renderer::SerializedOrigin::from(&origin))
    }

    pub(crate) fn frame_sandbox(
        &self,
        tab: TabId,
        frame: renderer::FrameId,
    ) -> Option<renderer::SandboxFlags> {
        let records = self.lock();
        match records.get(&tab) {
            Some(record) => record.frames.sandbox(frame),
            None if frame == renderer::FrameId::MAIN => Some(renderer::SandboxFlags::empty()),
            None => None,
        }
    }

    pub(crate) fn set_main_url(&self, tab: TabId, url: String) -> Result<(), RegistryError> {
        let changed = {
            let mut records = self.lock();
            let record = record_mut(&mut records, tab)?;
            let changed = record.frames.main_url() != url;
            record.frames.set_main_url(url);
            changed
        };
        if changed {
            self.publish_url_change(tab);
        }
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn address_space(
        &self,
        tab: TabId,
        frame: renderer::FrameId,
    ) -> Option<net::AddressSpace> {
        self.lock()
            .get(&tab)
            .and_then(|record| record.frames.address_space(frame))
    }

    pub(crate) fn commit_main_document(
        &self,
        tab: TabId,
        url: &url::Url,
        space: crate::frames::MainSpace,
        host: Option<crate::wire::RendererAssignmentId>,
    ) -> Result<(), RegistryError> {
        let changed = {
            let mut records = self.lock();
            let record = record_mut(&mut records, tab)?;
            let changed = record.frames.main_url() != url.as_str();
            record.frames.commit_main_document(url, space, host);
            changed
        };
        if changed {
            self.publish_url_change(tab);
        }
        Ok(())
    }

    pub(crate) fn advance_main_document(
        &self,
        tab: TabId,
        url: &url::Url,
    ) -> Result<(), RegistryError> {
        let changed = {
            let mut records = self.lock();
            let record = record_mut(&mut records, tab)?;
            let changed = record.frames.main_url() != url.as_str();
            record.frames.advance_main_document(url);
            changed
        };
        if changed {
            self.publish_url_change(tab);
        }
        Ok(())
    }

    pub(crate) fn main_document(&self, tab: TabId) -> crate::frames::MainDocument {
        self.lock()
            .get(&tab)
            .map_or_default(|record| record.frames.main_document())
    }

    pub(crate) fn restore_main_document(
        &self,
        tab: TabId,
        main: crate::frames::MainDocument,
    ) -> Result<(), RegistryError> {
        let mut records = self.lock();
        record_mut(&mut records, tab)?
            .frames
            .restore_main_document(main);
        Ok(())
    }

    // https://wicg.github.io/private-network-access/#integration-with-fetch
    pub(crate) fn address_space_for(
        &self,
        tab: TabId,
        initiator: &url::Origin,
    ) -> net::AddressSpace {
        self.lock()
            .get(&tab)
            .map_or(net::AddressSpace::Public, |record| {
                record.frames.address_space_for(initiator)
            })
    }

    pub(crate) fn set_child_frame_url(
        &self,
        tab: TabId,
        frame: renderer::FrameId,
        url: String,
    ) -> Result<(), RegistryError> {
        let mut records = self.lock();
        record_mut(&mut records, tab)?
            .frames
            .set_child_url(frame, url);
        Ok(())
    }

    pub(crate) fn frame_parent(
        &self,
        tab: TabId,
        frame: renderer::FrameId,
    ) -> Option<renderer::FrameId> {
        self.lock()
            .get(&tab)
            .and_then(|record| record.frames.parent_of(frame))
    }

    pub(crate) fn frame_url(&self, tab: TabId, frame: renderer::FrameId) -> Option<String> {
        self.lock()
            .get(&tab)
            .and_then(|record| record.frames.frame_url(frame))
    }

    #[must_use]
    pub(crate) fn frame_host(
        &self,
        tab: TabId,
        frame: renderer::FrameId,
    ) -> Option<crate::wire::RendererAssignmentId> {
        self.lock()
            .get(&tab)
            .and_then(|record| record.frames.frame_host(frame))
    }

    // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks — a frame's URL and worlds are trusted only while the asking renderer still owns it, read under one lock so a commit cannot slip between the check and the read.
    pub(crate) fn hosted_frame(
        &self,
        tab: TabId,
        host: crate::wire::RendererAssignmentId,
        frame: renderer::FrameId,
    ) -> Option<HostedFrame> {
        let records = self.lock();
        let record = records.get(&tab)?;
        if !record.frames.hosts_frame(host, frame) {
            return None;
        }
        Some(HostedFrame {
            url: record.frames.frame_url(frame),
            content_scripts: record.frames.content_scripts(frame),
        })
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds
    pub(crate) fn set_content_scripts(
        &self,
        tab: TabId,
        frame: renderer::FrameId,
        worlds: Vec<crate::frames::ContentScriptWorld>,
    ) -> Result<(), RegistryError> {
        let mut records = self.lock();
        record_mut(&mut records, tab)?
            .frames
            .set_content_scripts(frame, worlds);
        Ok(())
    }

    #[must_use]
    pub(crate) fn content_scripts(
        &self,
        tab: TabId,
        frame: renderer::FrameId,
    ) -> Vec<crate::frames::ContentScriptWorld> {
        self.lock()
            .get(&tab)
            .map_or_else(Vec::new, |record| record.frames.content_scripts(frame))
    }

    pub(crate) fn parent_of(
        &self,
        tab: TabId,
        frame: renderer::FrameId,
    ) -> Option<renderer::FrameId> {
        self.lock()
            .get(&tab)
            .and_then(|record| record.frames.parent_of(frame))
    }

    pub(crate) fn frame_snapshot(&self, tab: TabId) -> Vec<FrameInfo> {
        self.lock().get(&tab).map_or_else(Vec::new, |record| {
            record.frames.snapshot(record.names.live.clone())
        })
    }

    pub(crate) fn user_context(&self, tab: TabId) -> UserContextId {
        self.lock()
            .get(&tab)
            .map_or_else(UserContextId::default_context, |record| {
                record.user_context.clone()
            })
    }

    fn create(&self, tab: TabId, user_context: UserContextId, index: Option<i64>, hidden: bool) {
        let created = self
            .next_created
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut records = self.lock();
        let mut order: Vec<(TabId, i64)> = records
            .iter()
            .filter(|(_, record)| {
                record.is_live() && !record.hidden && record.user_context == user_context
            })
            .map(|(id, record)| (*id, record.index))
            .collect();
        order.sort_by_key(|(_, index)| *index);
        let requested = index.filter(|index| *index >= 0);
        let mut position = 0;
        for (slot, (id, current)) in (0_i64..).zip(&order) {
            if requested.is_some_and(|requested| slot >= requested) {
                if let Some(record) = records.get_mut(id) {
                    record.index = current.saturating_add(1);
                }
            } else {
                position = slot + 1;
            }
        }
        // https://html.spec.whatwg.org/multipage/document-sequences.html#creating-a-new-top-level-traversable — a traversable created without an opener starts a new browsing context group; an auxiliary popup joins its opener's group in `join_browsing_context_group`.
        let group = BrowsingContextGroupId::new(
            self.next_group
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        );
        let previous = records.insert(
            tab,
            TabRecord::new(user_context, group, hidden, created, position),
        );
        debug_assert!(previous.is_none(), "tab {tab} is registered twice");
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setTimezoneOverride
    pub(crate) fn time_zone(&self, tab: TabId) -> Option<renderer::TimeZone> {
        self.lock()
            .get(&tab)
            .and_then(|record| record.time_zone.clone())
    }

    pub(crate) fn set_time_zone(
        &self,
        tab: TabId,
        time_zone: Option<renderer::TimeZone>,
    ) -> Result<(), RegistryError> {
        let mut records = self.lock();
        record_mut(&mut records, tab)?.time_zone = time_zone;
        Ok(())
    }

    pub(crate) fn ids_in(&self, user_context: &UserContextId) -> Vec<TabId> {
        let mut ids: Vec<TabId> = self
            .lock()
            .iter()
            .filter(|(_, record)| {
                record.is_live() && !record.hidden && &record.user_context == user_context
            })
            .map(|(id, _)| *id)
            .collect();
        ids.sort_unstable();
        ids
    }

    pub(crate) fn ancestor_origins(
        &self,
        tab: TabId,
        frame: renderer::FrameId,
    ) -> Vec<url::Origin> {
        self.lock()
            .get(&tab)
            .map_or_default(|record| record.frames.ancestor_origins(frame))
    }

    pub(crate) fn reset_main_sandbox(
        &self,
        tab: TabId,
        csp: renderer::SandboxFlags,
    ) -> Result<(), RegistryError> {
        let mut records = self.lock();
        record_mut(&mut records, tab)?.frames.reset_main_csp(csp);
        Ok(())
    }

    // https://w3c.github.io/webappsec-csp/#sandbox
    pub(crate) fn commit_child_frame(
        &self,
        tab: TabId,
        frame: renderer::FrameId,
        url: &url::Url,
        csp: renderer::SandboxFlags,
        space: net::AddressSpace,
    ) -> Result<(), RegistryError> {
        let mut records = self.lock();
        record_mut(&mut records, tab)?
            .frames
            .commit_child(frame, url, csp, space);
        Ok(())
    }

    // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks
    pub(crate) fn authorize_origin(
        &self,
        tab: TabId,
        main: &crate::site::Site,
        claim: &renderer::SerializedOrigin,
    ) -> Option<url::Origin> {
        match self.lock().get(&tab) {
            Some(record) => record.frames.authorize_origin(main, claim),
            None => main.authorize_origin(claim),
        }
    }

    pub(crate) fn allows_url(&self, tab: TabId, main: &crate::site::Site, url: &url::Url) -> bool {
        match self.lock().get(&tab) {
            Some(record) => record.frames.allows_url(main, url),
            None => main.allows_url(url),
        }
    }

    // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks
    pub(crate) fn granted_sites(
        &self,
        tab: TabId,
        main: &crate::site::Site,
    ) -> HashSet<crate::site::Site> {
        let mut sites = HashSet::new();
        if !matches!(main, crate::site::Site::Opaque(_)) {
            sites.insert(main.clone());
        }
        if let Some(record) = self.lock().get(&tab) {
            sites.extend(record.frames.hosted_sites().cloned());
        }
        sites
    }

    pub(crate) fn allows_message_origin(
        &self,
        tab: TabId,
        main: &crate::site::Site,
        claim: &renderer::SerializedOrigin,
    ) -> bool {
        match self.lock().get(&tab) {
            Some(record) => record.frames.allows_message_origin(main, claim),
            None => main.allows_message_origin(claim),
        }
    }

    pub(crate) fn remove_frame(
        &self,
        tab: TabId,
        frame: renderer::FrameId,
    ) -> Result<bool, RegistryError> {
        let mut records = self.lock();
        let record = record_mut(&mut records, tab)?;
        if frame == renderer::FrameId::MAIN {
            return Ok(false);
        }
        Ok(record.frames.remove(frame))
    }

    pub(crate) fn take_detached_frame(
        &self,
        tab: TabId,
        frame: renderer::FrameId,
    ) -> Result<Option<Vec<FrameInfo>>, RegistryError> {
        let mut records = self.lock();
        Ok(record_mut(&mut records, tab)?.frames.take_detached(frame))
    }

    pub(crate) fn detach_frames(&self, tab: TabId) -> Result<(), RegistryError> {
        let mut records = self.lock();
        record_mut(&mut records, tab)?.frames.detach_children();
        Ok(())
    }

    pub(crate) fn clear_frames(&self, tab: TabId) -> Result<(), RegistryError> {
        let mut records = self.lock();
        record_mut(&mut records, tab)?.frames.clear();
        Ok(())
    }

    pub(crate) fn deliver(&self, id: TabId, message: RemoteWindowMessage) -> bool {
        let sender = self
            .lock()
            .get(&id)
            .and_then(|record| record.task.as_ref())
            .map(TabTask::deliveries);
        match sender {
            Some(sender) => match sender.try_send(message) {
                Ok(()) => {
                    logging::debug!(
                        target: "browser::tabs",
                        "window message queued for tab {id}"
                    );
                    true
                }
                Err(mpsc::error::TrySendError::Full(_)) => {
                    logging::debug!(
                        target: "browser::tabs",
                        "window message dropped: mailbox full for tab {id}"
                    );
                    false
                }
                Err(mpsc::error::TrySendError::Closed(_)) => false,
            },
            None => false,
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Target/#method-getTargets — target discovery reads the tab model, so a tab that is busy with a navigation or a hung renderer cannot stall it.
    pub(crate) fn target_info(&self, id: TabId) -> Option<crate::actor::TabTargetInfo> {
        let records = self.lock();
        let record = records.get(&id).filter(|record| record.is_live())?;
        Some(crate::actor::TabTargetInfo {
            url: record
                .frames
                .frame_url(renderer::FrameId::MAIN)
                .unwrap_or_else(|| "about:blank".to_owned()),
            title: record.title.clone(),
            opener: record.opener,
        })
    }

    pub(crate) fn ids(&self) -> Vec<TabId> {
        let mut ids: Vec<TabId> = self
            .lock()
            .iter()
            .filter(|(_, record)| record.is_live() && !record.hidden)
            .map(|(id, _)| *id)
            .collect();
        ids.sort_unstable();
        ids
    }

    fn attach(&self, id: TabId, task: TabTask) -> Result<(), RegistryError> {
        let mut records = self.lock();
        record_mut(&mut records, id)?.task = Some(task);
        Ok(())
    }

    fn remove(&self, id: TabId) -> Option<TabTask> {
        let mut records = self.lock();
        let record = records.remove(&id)?;
        for other in records.values_mut() {
            if other.is_live()
                && other.user_context == record.user_context
                && other.index > record.index
            {
                other.index -= 1;
            }
        }
        drop(records);
        let mut active = self.active.lock().unwrap_or_else(PoisonError::into_inner);
        if active.get(&record.user_context) == Some(&id) {
            active.remove(&record.user_context);
        }
        record.task
    }

    fn drain(&self) -> Vec<TabTask> {
        self.lock()
            .drain()
            .filter_map(|(_, record)| record.task)
            .collect()
    }

    pub(crate) fn set_opener(
        &self,
        id: TabId,
        opener: TabId,
        frame: renderer::FrameId,
    ) -> Result<(), RegistryError> {
        let mut records = self.lock();
        let record = record_mut(&mut records, id)?;
        record.opener = Some(opener);
        record.opener_frame = Some(frame);
        Ok(())
    }

    // https://w3c.github.io/webdriver-bidi/#original-opener
    fn set_original_opener(
        &self,
        id: TabId,
        opener: TabId,
        frame: renderer::FrameId,
    ) -> Result<(), RegistryError> {
        let mut records = self.lock();
        record_mut(&mut records, id)?.original_opener = Some((opener, frame));
        Ok(())
    }

    pub(crate) fn original_opener(&self, id: TabId) -> Option<(TabId, renderer::FrameId)> {
        self.lock()
            .get(&id)
            .and_then(|record| record.original_opener)
    }

    pub(crate) fn opener_frame(&self, id: TabId) -> Option<renderer::FrameId> {
        self.lock().get(&id).and_then(|record| record.opener_frame)
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#browsing-context-group
    pub(crate) fn browsing_context_group(&self, tab: TabId) -> BrowsingContextGroupId {
        self.lock()
            .get(&tab)
            .map_or_else(|| BrowsingContextGroupId::new(0), |record| record.group)
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#creating-a-new-auxiliary-browsing-context — an auxiliary popup is appended to its opener's browsing context group, so the two share an agent cluster.
    pub(crate) fn join_browsing_context_group(
        &self,
        tab: TabId,
        opener: TabId,
    ) -> Result<(), RegistryError> {
        let group = {
            let records = self.lock();
            records.get(&opener).map(|record| record.group)
        };
        let Some(group) = group else {
            return Ok(());
        };
        let mut records = self.lock();
        record_mut(&mut records, tab)?.group = group;
        Ok(())
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#script-closable
    fn mark_script_created(&self, id: TabId) -> Result<(), RegistryError> {
        let mut records = self.lock();
        record_mut(&mut records, id)?.script_created = true;
        Ok(())
    }

    pub(crate) fn is_script_created(&self, id: TabId) -> bool {
        self.lock()
            .get(&id)
            .is_some_and(|record| record.script_created)
    }

    fn script_created_count(&self) -> usize {
        self.lock()
            .values()
            .filter(|record| record.is_live() && record.script_created)
            .count()
    }
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps — UA-defined cap on concurrent script-created tabs.
const MAX_SCRIPT_CREATED_TABS: usize = 64;

pub(crate) struct BrowserTask {
    commands: mpsc::Receiver<Command>,
    closed: watch::Sender<bool>,
    context: Arc<BrowserContext>,
    renderers: Arc<RendererProcessManager>,
    tabs: TabRegistry,
    lifecycle: LifecycleNotifier,
    network_broker: Arc<NetworkBroker>,
    prompt_broker: Arc<PromptBroker>,
    next_tab: Option<u32>,
}

pub(super) struct Subsystems {
    pub(super) context: Arc<BrowserContext>,
    pub(super) tabs: TabRegistry,
    pub(super) renderers: Arc<RendererProcessManager>,
    pub(super) lifecycle: LifecycleNotifier,
    pub(super) network_broker: Arc<NetworkBroker>,
    pub(super) prompt_broker: Arc<PromptBroker>,
}

impl BrowserTask {
    pub(super) fn new(
        commands: mpsc::Receiver<Command>,
        closed: watch::Sender<bool>,
        subsystems: Subsystems,
    ) -> Self {
        let Subsystems {
            context,
            tabs,
            renderers,
            lifecycle,
            network_broker,
            prompt_broker,
        } = subsystems;
        let task = Self {
            commands,
            closed,
            context,
            renderers,
            tabs,
            lifecycle,
            network_broker,
            prompt_broker,
            next_tab: Some(1),
        };
        task.install_service_worker_hosts(&UserContextId::default_context());
        task
    }

    // https://w3c.github.io/ServiceWorker/#run-service-worker-algorithm
    fn install_service_worker_hosts(&self, context: &UserContextId) {
        self.context
            .install_service_worker_hosts(context, Arc::downgrade(&self.renderers));
    }

    pub(super) async fn run(mut self) {
        // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — the profile load restores each extension worker before it considers an event
        self.context.restore_extension_workers();
        // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/extension_registrar.cc — an install recorded while the browser was closed delivers onInstalled on the next load
        self.context.extension_api().wake_pending_installs();
        self.context.extension_api().wake_workers_for_startup();
        while let Some(command) = self.commands.recv().await {
            match command {
                Command::CreateTab {
                    user_context,
                    active,
                    index,
                    reply,
                } => {
                    let mut new_tab = NewTab::browser_created(user_context);
                    new_tab.active = active;
                    new_tab.index = index;
                    let _ = reply.send(self.create_tab(new_tab));
                }
                Command::CloseTab { id, reply } => {
                    let _ = reply.send(self.close_tab(id));
                }
                Command::CreateUserContext { options, reply } => {
                    let prompt_behavior = options.prompt_behavior;
                    let id = self.context.create_user_context(*options);
                    self.install_service_worker_hosts(&id);
                    // https://w3c.github.io/webdriver-bidi/#unhandled-prompt-behavior-overrides-map
                    if prompt_behavior.is_some() {
                        self.prompt_broker
                            .set_user_context_behavior(&id, prompt_behavior);
                    }
                    let _ = reply.send(id);
                }
                Command::RemoveUserContext { id, reply } => {
                    let _ = reply.send(self.remove_user_context(&id));
                }
                Command::OpenWindow { options, reply } => {
                    let _ = reply.send(self.open_window(*options).await);
                }
                Command::CreateOffscreen {
                    extension,
                    url,
                    reply,
                } => {
                    let _ = reply.send(self.create_offscreen(extension, url));
                }
                Command::CloseOffscreen { extension, reply } => {
                    let _ = reply.send(self.close_offscreen(extension));
                }
                Command::Close { accepted, reply } => {
                    let _ = accepted.send(());
                    let result = self.shutdown().await;
                    let closed = self.release();
                    let _ = closed.send(true);
                    let _ = reply.send(result);
                    return;
                }
                Command::RequestClose => break,
            }
        }
        let _result = self.shutdown().await;
        let _ = self.release().send(true);
    }

    fn release(self) -> watch::Sender<bool> {
        let Self { closed, .. } = self;
        closed
    }

    fn create_tab(&mut self, tab: NewTab) -> Result<TabHandle, BrowserError> {
        let user_context = tab.user_context.clone();
        let active = tab.active;
        let network = self
            .context
            .tab_network(&user_context)
            .ok_or(BrowserError::UnknownUserContext)?;
        let partition = self
            .context
            .partition_services(&user_context)
            .ok_or(BrowserError::UnknownUserContext)?;
        let raw = self.next_tab.ok_or(BrowserError::TabIdExhausted)?;
        self.next_tab = raw.checked_add(1);
        let id = TabId::new(raw);
        let opener = tab.opener;
        let original_opener = tab.original_opener;
        let hidden = tab.hidden;
        self.context.create_tab(id);
        self.tabs
            .create(id, user_context.clone(), tab.index, tab.hidden);
        self.tabs.insert_name(id, tab.name.as_ref())?;
        self.tabs.set_sandbox(id, tab.popup_sandbox)?;
        self.tabs.set_time_zone(id, tab.time_zone.clone())?;
        // https://wicg.github.io/private-network-access/#integration-with-html
        self.tabs.commit_main_document(
            id,
            &net::about_blank(),
            crate::frames::MainSpace::Set(tab.initial_space),
            None,
        )?;
        if let (Some(opener), Some(frame)) = (tab.opener, tab.opener_frame) {
            self.tabs.set_opener(id, opener, frame)?;
            // https://html.spec.whatwg.org/multipage/document-sequences.html#creating-a-new-auxiliary-browsing-context
            self.tabs.join_browsing_context_group(id, opener)?;
        }
        if let Some((opener, frame)) = original_opener {
            self.tabs.set_original_opener(id, opener, frame)?;
        }
        let task = TabTask::spawn(
            id,
            network,
            partition,
            TabRuntime {
                renderers: Arc::clone(&self.renderers),
                tabs: self.tabs.clone(),
                lifecycle: self.lifecycle.clone(),
            },
            Arc::clone(&self.prompt_broker),
            tab,
        );
        let handle = task.handle.clone();
        self.tabs
            .attach(id, task)
            .expect("the tab was registered before its task spawned");
        if !hidden {
            if active {
                self.tabs.mark_active(user_context.clone(), id);
            }
            self.tabs.tab_created(id);
            if active {
                self.tabs.announce_active(id);
            }
            self.lifecycle.notify(BrowserLifecycleEvent::TabCreated {
                tab: id,
                user_context,
                opener,
                original_opener,
            });
        }
        Ok(handle)
    }

    fn close_tab(&mut self, id: TabId) -> Result<(), BrowserError> {
        let user_context = self.tabs.user_context(id);
        let original_opener = self.tabs.original_opener(id);
        let frames = self.tabs.frame_snapshot(id);
        let window_id = self.tabs.window_id(&user_context);
        let Some(mut task) = self.tabs.remove(id) else {
            return Err(BrowserError::UnknownTab);
        };
        // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/renderer_host/render_process_host_impl.cc — the tab's renderer starts leaving the process budget here, so a page that needs that slot waits for this teardown instead of failing.
        self.renderers.registry().begin_tab_teardown(id);
        self.prompt_broker.dismiss_tab(id);
        self.network_broker.clear_tab(id);
        self.context.extension_api().forget_navigation(id);
        rt::spawn(async move { task.shutdown().await });
        self.context.close_tab(id);
        self.tabs.tab_removed(id, window_id);
        self.tabs.activate_after_removal(&user_context);
        self.lifecycle.notify(BrowserLifecycleEvent::TabClosed {
            tab: id,
            user_context,
            original_opener,
            frames,
        });
        Ok(())
    }

    fn remove_user_context(&mut self, id: &UserContextId) -> Result<(), BrowserError> {
        if id.is_default() || !self.context.has_user_context(id) {
            return Err(BrowserError::UnknownUserContext);
        }
        for tab_id in self.tabs.ids_in(id) {
            let _ = self.close_tab(tab_id);
        }
        self.prompt_broker.set_user_context_behavior(id, None);
        if self.context.remove_user_context(id) {
            Ok(())
        } else {
            Err(BrowserError::UnknownUserContext)
        }
    }

    async fn open_window(
        &mut self,
        request: OpenWindowOptions,
    ) -> Result<crate::browser::OpenedTab, BrowserError> {
        if self.tabs.script_created_count() >= MAX_SCRIPT_CREATED_TABS {
            return Err(BrowserError::TooManyTabs);
        }
        let OpenWindowOptions {
            url,
            payload,
            target,
            source,
            source_frame,
            opener,
            initiator,
            popup_sandbox,
            opener_assignment,
        } = request;
        let user_context = source.map_or_else(UserContextId::default_context, |tab| {
            self.tabs.user_context(tab)
        });
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
        let opener_tab = source.filter(|_| opener == renderer::OpenerPolicy::Keep);
        // https://wicg.github.io/private-network-access/#integration-with-html
        let initial_space = source.map_or(net::AddressSpace::Public, |tab| {
            self.tabs.address_space_for(tab, &initiator.origin)
        });
        let handle = self.create_tab(NewTab {
            active: true,
            index: None,
            user_context: user_context.clone(),
            name: target.new_context_name().cloned(),
            opener: opener_tab,
            opener_frame: opener_tab.map(|_| source_frame),
            // https://html.spec.whatwg.org/multipage/document-sequences.html#creating-a-new-top-level-traversable — openerNavigableForWebDriver is the source navigable even with noopener.
            original_opener: source.map(|tab| (tab, source_frame)),
            popup_sandbox,
            // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-origin
            document_origin: initiator.origin.clone(),
            // https://html.spec.whatwg.org/multipage/webappapis.html#secure-contexts
            creator_secure_context: Some(initiator.secure_context),
            time_zone: source.and_then(|tab| self.tabs.time_zone(tab)),
            initial_space,
            hidden: false,
        })?;
        let id = handle.id();
        self.tabs.mark_script_created(id)?;
        if let Some(opener_tab) = opener_tab {
            self.context.copy_session(opener_tab, id);
        }
        if let (Some(source_tab), Some(target_url)) = (source, url.as_ref()) {
            self.context.extension_api().created_navigation_target(
                source_tab,
                source_frame,
                id,
                target_url,
            );
        }
        // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps — mark the popup navigation pending before any await point so paused-clock hosts cannot fast-forward past it while adopting the popup renderer.
        let pending_navigation = url
            .as_ref()
            .filter(|target| target.as_str() != "about:blank")
            .map(|_| handle.begin_pending_navigation());
        // https://html.spec.whatwg.org/multipage/browsers.html#process-isolation
        // https://html.spec.whatwg.org/multipage/document-sequences.html#creating-a-new-auxiliary-browsing-context — only a popup that keeps its opener shares the opener's browsing context group, so only it may adopt the opener's renderer; a noopener popup starts a new group and its own renderer.
        let local = if opener_tab.is_some() {
            self.adopt_local_popup(&handle, url.as_ref(), opener_assignment)
                .await
        } else {
            None
        };
        // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
        if let (Some(url), Some(guard)) = (url, pending_navigation) {
            let handle = handle.clone();
            rt::spawn(async move {
                let _guard = guard;
                let _result = handle.goto_from(url.as_str(), initiator, payload).await;
            });
        }
        Ok(crate::browser::OpenedTab { handle, local })
    }

    // https://developer.chrome.com/docs/extensions/reference/api/offscreen — the document is a hidden tab that never takes a tab id a user or automation can see, and it owns no opener.
    fn create_offscreen(
        &mut self,
        extension: ::extensions::ExtensionId,
        url: Url,
    ) -> Result<TabId, BrowserError> {
        if self.tabs.offscreen_tab(extension).is_some() {
            return Err(BrowserError::OffscreenExists);
        }
        let mut new_tab = NewTab::browser_created(UserContextId::default_context());
        new_tab.hidden = true;
        // https://developer.chrome.com/docs/extensions/reference/api/offscreen — the hidden page is an extension document, so its origin is the extension's, not an opaque one.
        new_tab.document_origin = url.origin();
        let handle = self.create_tab(new_tab)?;
        let id = handle.id();
        self.tabs.set_offscreen_tab(extension, id);
        rt::spawn(async move {
            let _result = handle.goto(url.as_str()).await;
        });
        Ok(id)
    }

    fn close_offscreen(
        &mut self,
        extension: ::extensions::ExtensionId,
    ) -> Result<bool, BrowserError> {
        let Some(id) = self.tabs.remove_offscreen_tab(extension) else {
            return Ok(false);
        };
        self.close_tab(id)?;
        Ok(true)
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#process-isolation
    async fn adopt_local_popup(
        &self,
        handle: &TabHandle,
        url: Option<&Url>,
        opener: Option<Arc<crate::assignment::Assignment>>,
    ) -> Option<renderer::LocalWindowInit> {
        let opener = opener?;
        if !opener
            .process()
            .alive
            .load(std::sync::atomic::Ordering::Relaxed)
        {
            return None;
        }
        let local = match url {
            None => true,
            Some(url) if url.as_str() == "about:blank" => true,
            Some(url) => opener.site.allows_url(url),
        };
        if !local {
            return None;
        }
        let id = handle.id();
        let network = self
            .context
            .tab_network(handle.user_context())?
            .with_tab(id);
        let partition = self.context.partition_services(handle.user_context())?;
        let assignment = self.renderers.registry().reserve(
            Arc::clone(opener.process()),
            crate::assignment::AssignmentClient::Tab(id),
            opener.site.clone(),
            network,
            partition,
        );
        let navigates = url.is_some_and(|url| url.as_str() != "about:blank");
        let adoption = if navigates {
            RendererAdoption::Navigating
        } else {
            RendererAdoption::InitialBlank
        };
        let adopted = handle
            .adopt_renderer(Arc::clone(&assignment), adoption)
            .await
            .ok()
            .flatten()?;
        Some(renderer::LocalWindowInit {
            assignment: assignment.id().get(),
            tab: adopted.tab,
            navigates,
            scripts: Box::new(renderer::LocalWindowScripts {
                init_scripts: adopted.init_scripts,
                bindings: adopted.bindings,
            }),
        })
    }

    async fn shutdown(&mut self) -> std::io::Result<()> {
        // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — one deadline covers the whole browser, so a tab whose turn stopped returning cannot spend a bound per tab and hold the host.
        let deadline = Instant::now() + crate::SHUTDOWN_TIMEOUT * 3;
        for mut task in self.tabs.drain() {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            let _ = rt::timeout(remaining, task.shutdown()).await;
        }
        self.context.extension_api().detach_debugger_transport();
        // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/storage_partition_impl.cc — a running service worker holds its renderer assignment, so shutdown stops the workers before the renderers, whatever the tab deadline spent.
        self.context.shutdown_service_workers();
        let remaining = deadline.saturating_duration_since(Instant::now());
        if !remaining.is_zero() {
            let _ = rt::timeout(remaining, self.renderers.shutdown()).await;
        }
        // https://source.chromium.org/chromium/chromium/src/+/main:services/network/network_context.cc — MakeSessionCleanupCookieStore runs the cookie store on a BLOCK_SHUTDOWN sequence, so a slow disk delays shutdown instead of dropping what this session changed
        self.context.persist().await
    }
}

#[cfg(test)]
mod tests {
    use super::TabRegistry;
    use crate::actor::TabId;
    use crate::wire::RendererAssignmentId;

    fn host() -> RendererAssignmentId {
        RendererAssignmentId::new(1)
    }

    fn name(raw: &str) -> renderer::ContextName {
        renderer::ContextName::parse(raw).expect("a test name is non-empty")
    }

    fn new_task(id: u32) -> (TabRegistry, TabId) {
        let tabs = TabRegistry::new();
        let tab = TabId::new(id);
        tabs.add_fixture(tab);
        (tabs, tab)
    }

    fn register(
        tabs: &TabRegistry,
        tab: TabId,
        frame: renderer::FrameId,
        parent: renderer::FrameId,
        kind: renderer::FrameKind,
        sandbox: renderer::SandboxFlags,
    ) -> bool {
        tabs.register_frame(tab, frame, parent, kind, sandbox, host())
            .expect("a fixture tab registers frames")
    }

    fn register_with(
        tabs: &TabRegistry,
        tab: TabId,
        frame: renderer::FrameId,
        parent: renderer::FrameId,
    ) -> bool {
        register(
            tabs,
            tab,
            frame,
            parent,
            renderer::FrameKind::Child,
            renderer::SandboxFlags::empty(),
        )
    }

    // https://developer.chrome.com/docs/extensions/reference/api/windows#the-current-window
    #[tokio::test]
    async fn the_last_activated_tab_names_the_current_window() {
        let tabs = TabRegistry::new();
        let default = crate::UserContextId::default_context();
        let other = crate::UserContextId::parse("user-context-b").expect("user context id");
        assert_eq!(tabs.last_focused_context(), default);
        let first = TabId::new(1);
        let second = TabId::new(2);
        tabs.add_fixture(first);
        tabs.create(second, other.clone(), None, false);
        tabs.attach(second, super::TabTask::fixture(second))
            .expect("a fixture tab is registered");
        tabs.set_active(first).expect("a live tab activates");
        assert_eq!(tabs.last_focused_context(), default);
        tabs.set_active(second).expect("a live tab activates");
        assert_eq!(tabs.last_focused_context(), other);
        let window = tabs.window_id(&other);
        assert_eq!(tabs.remove_window(window), Some(other));
        assert_eq!(
            tabs.last_focused_context(),
            default,
            "a removed window is no longer current"
        );
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
    #[tokio::test]
    async fn a_cleared_name_is_no_name() {
        let tabs = TabRegistry::new();
        let opener = TabId::new(1);
        let popup = TabId::new(2);
        tabs.add_fixture(opener);
        tabs.add_fixture(popup);
        tabs.set_opener(popup, opener, renderer::FrameId::MAIN)
            .expect("a registered tab accepts an opener");
        tabs.join_browsing_context_group(popup, opener)
            .expect("a popup joins its opener's browsing context group");
        tabs.insert_name(popup, Some(&name("peer")))
            .expect("a registered tab accepts a name");
        assert_eq!(tabs.name(popup), Some(name("peer")));
        assert_eq!(tabs.find_by_name(opener, &name("peer")), Some(popup));
        tabs.insert_name(popup, None)
            .expect("a registered tab accepts a cleared name");
        assert_eq!(tabs.name(popup), None);
        assert_eq!(tabs.find_by_name(opener, &name("peer")), None);
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
    #[tokio::test]
    async fn a_reset_clears_only_the_live_name() {
        let (tabs, tab) = new_task(1);
        tabs.rename(tab, renderer::NameChange::Assigned(Some(name("peer"))))
            .expect("a live tab accepts a rename");
        assert_eq!(tabs.name(tab), Some(name("peer")));
        assert_eq!(tabs.document_name(tab), Some(name("peer")));

        tabs.rename(tab, renderer::NameChange::Reset)
            .expect("a live tab accepts a reset");
        assert_eq!(tabs.name(tab), None);
        assert_eq!(
            tabs.document_name(tab),
            Some(name("peer")),
            "the document being left keeps its own name"
        );

        tabs.rename(tab, renderer::NameChange::Assigned(None))
            .expect("a live tab accepts a cleared rename");
        assert_eq!(tabs.name(tab), None);
        assert_eq!(tabs.document_name(tab), None);
    }

    #[tokio::test]
    async fn a_commit_settles_the_name_unless_a_script_renamed_it() {
        let (tabs, tab) = new_task(1);
        tabs.rename(tab, renderer::NameChange::Assigned(Some(name("old"))))
            .expect("a live tab accepts a rename");

        let names = tabs.commit_name(tab, None).expect("live tab");
        assert_eq!(tabs.name(tab), None);
        tabs.settle_document_name(tab, Some(&name("old")), None)
            .expect("a live tab settles its document name");
        assert_eq!(tabs.document_name(tab), None);
        names.accept();

        tabs.rename(tab, renderer::NameChange::Assigned(Some(name("new"))))
            .expect("a live tab accepts a rename");
        tabs.settle_document_name(tab, Some(&name("old")), None)
            .expect("a live tab settles its document name");
        assert_eq!(tabs.document_name(tab), Some(name("new")));
    }

    #[tokio::test]
    async fn an_unaccepted_name_commit_restores_the_names_it_replaced() {
        let (tabs, tab) = new_task(1);
        let names = tabs
            .commit_name(tab, Some(&name("kept")))
            .expect("live tab");
        assert_eq!(tabs.name(tab), Some(name("kept")));
        drop(names);
        assert_eq!(tabs.name(tab), None);

        let names = tabs
            .commit_name(tab, Some(&name("kept")))
            .expect("live tab");
        tabs.rename(tab, renderer::NameChange::Assigned(Some(name("newer"))))
            .expect("a live tab accepts a rename");
        drop(names);
        assert_eq!(
            tabs.name(tab),
            Some(name("newer")),
            "a script rename after the commit is not rolled back"
        );

        let names = tabs
            .commit_name(tab, Some(&name("kept")))
            .expect("live tab");
        names.accept();
        assert_eq!(tabs.name(tab), Some(name("kept")));
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
    #[tokio::test]
    async fn a_closed_tab_takes_its_names_with_it() {
        let tabs = TabRegistry::new();
        let opener = TabId::new(1);
        let popup = TabId::new(2);
        tabs.add_fixture(opener);
        tabs.add_fixture(popup);
        tabs.set_opener(popup, opener, renderer::FrameId::MAIN)
            .expect("a registered tab accepts an opener");
        tabs.join_browsing_context_group(popup, opener)
            .expect("a popup joins its opener's browsing context group");
        tabs.insert_name(popup, Some(&name("peer")))
            .expect("a registered tab accepts a name");
        assert_eq!(tabs.find_by_name(opener, &name("peer")), Some(popup));

        let _task = tabs.remove(popup).expect("live tab");
        assert_eq!(tabs.name(popup), None);
        assert_eq!(
            tabs.rename(popup, renderer::NameChange::Assigned(Some(name("peer")))),
            Err(super::RegistryError::UnknownTab(popup))
        );
        assert_eq!(
            tabs.settle_document_name(popup, None, Some(name("peer"))),
            Err(super::RegistryError::UnknownTab(popup))
        );
        assert_eq!(
            tabs.commit_name(popup, Some(&name("peer"))).err(),
            Some(super::RegistryError::UnknownTab(popup))
        );
        assert_eq!(tabs.name(popup), None);
        assert_eq!(tabs.find_by_name(opener, &name("peer")), None);
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#the-rules-for-choosing-a-navigable
    #[tokio::test]
    async fn a_name_is_found_through_the_opener_chain_only() {
        let tabs = TabRegistry::new();
        let opener = TabId::new(1);
        let stranger = TabId::new(2);
        let popup = TabId::new(3);
        tabs.add_fixture(opener);
        tabs.add_fixture(stranger);
        tabs.add_fixture(popup);
        tabs.set_opener(popup, opener, renderer::FrameId::MAIN)
            .expect("a registered tab accepts an opener");
        tabs.join_browsing_context_group(popup, opener)
            .expect("a popup joins its opener's browsing context group");
        tabs.insert_name(popup, Some(&name("peer")))
            .expect("a registered tab accepts a name");
        assert_eq!(tabs.find_by_name(opener, &name("peer")), Some(popup));
        assert_eq!(tabs.find_by_name(popup, &name("peer")), Some(popup));
        assert_eq!(tabs.find_by_name(stranger, &name("peer")), None);
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#popup-sandboxing-flag-set
    #[tokio::test]
    async fn a_tab_keeps_its_popup_sandbox_until_it_closes() {
        let tabs = TabRegistry::new();
        let plain = TabId::new(1);
        let sandboxed = TabId::new(2);
        tabs.add_fixture(plain);
        tabs.add_fixture(sandboxed);
        assert!(!tabs.sandbox(sandboxed).blocks_navigation());
        tabs.set_sandbox(
            sandboxed,
            renderer::SandboxFlags::parse(Some("allow-scripts allow-popups")),
        )
        .expect("a fixture tab accepts a sandbox");
        assert!(tabs.sandbox(sandboxed).blocks_navigation());
        assert!(tabs.sandbox(sandboxed).origin_is_opaque());
        assert!(!tabs.sandbox(plain).blocks_navigation());
        tabs.remove(sandboxed);
        assert!(!tabs.sandbox(sandboxed).blocks_navigation());
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-creation-sandboxing-flags
    // https://w3c.github.io/webappsec-csp/#sandbox
    #[tokio::test]
    async fn a_browser_owns_each_frames_sandbox_set() {
        let (tabs, tab) = new_task(1);
        let main = renderer::FrameId::MAIN;
        let child = renderer::FrameId::new(7);
        tabs.set_sandbox(tab, renderer::SandboxFlags::empty())
            .expect("a fixture tab accepts a sandbox");

        assert!(register_with(&tabs, tab, child, main));
        assert_eq!(
            tabs.frame_sandbox(tab, child),
            Some(renderer::SandboxFlags::empty())
        );

        assert!(!register_with(&tabs, tab, main, main));
        assert!(!register(
            &tabs,
            tab,
            child,
            main,
            renderer::FrameKind::Child,
            renderer::SandboxFlags::parse(Some("")),
        ));
        assert!(
            !tabs
                .remove_frame(tab, main)
                .expect("a live tab reports frame removal")
        );

        let sandboxed =
            renderer::SandboxFlags::parse(Some("allow-scripts allow-popups allow-same-origin"));
        let restricted = renderer::FrameId::new(11);
        assert!(register(
            &tabs,
            tab,
            restricted,
            main,
            renderer::FrameKind::Child,
            sandboxed,
        ));
        let active = tabs.frame_sandbox(tab, restricted).expect("restricted");
        assert!(active.blocks_navigation());
        assert!(
            !active.origin_is_opaque(),
            "the attribute allows same-origin"
        );

        let grandchild = renderer::FrameId::new(8);
        assert!(register_with(&tabs, tab, grandchild, restricted));
        tabs.commit_child_frame(
            tab,
            grandchild,
            &url::Url::parse("https://child.example/").expect("url"),
            renderer::SandboxFlags::parse(Some("allow-scripts allow-popups")),
            net::AddressSpace::Public,
        )
        .expect("a fixture tab commits child frames");
        let active = tabs.frame_sandbox(tab, grandchild).expect("grandchild");
        assert!(active.blocks_navigation(), "the parent flag survives");
        assert!(active.origin_is_opaque(), "the CSP removed same-origin");
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-creation-sandboxing-flags
    #[tokio::test]
    async fn an_escaping_popup_starts_unsandboxed_and_clear_frames_keeps_main() {
        let (tabs, tab) = new_task(1);
        let main = renderer::FrameId::MAIN;
        let child = renderer::FrameId::new(7);
        tabs.set_sandbox(tab, renderer::SandboxFlags::empty())
            .expect("a fixture tab accepts a sandbox");
        assert!(register_with(&tabs, tab, child, main));

        let escaping = renderer::SandboxFlags::parse(Some(
            "allow-scripts allow-popups allow-popups-to-escape-sandbox",
        ));
        let opener = renderer::FrameId::new(9);
        assert!(register(
            &tabs,
            tab,
            opener,
            main,
            renderer::FrameKind::Child,
            escaping,
        ));
        let auxiliary = renderer::FrameId::new(10);
        assert!(register(
            &tabs,
            tab,
            auxiliary,
            opener,
            renderer::FrameKind::Auxiliary,
            renderer::SandboxFlags::empty(),
        ));
        assert!(
            tabs.frame_sandbox(tab, auxiliary)
                .expect("auxiliary")
                .is_empty(),
            "the escaping popup starts unsandboxed"
        );

        tabs.reset_main_sandbox(tab, renderer::SandboxFlags::parse(Some("allow-scripts")))
            .expect("a fixture tab resets its main sandbox");
        tabs.clear_frames(tab)
            .expect("a fixture tab clears its frames");
        assert_eq!(tabs.frame_sandbox(tab, child), None);
        assert_eq!(
            tabs.frame_sandbox(tab, main),
            Some(renderer::SandboxFlags::parse(Some("allow-scripts")))
        );
    }

    #[tokio::test]
    async fn child_frame_origin_is_committed_and_revoked_with_descendants() {
        let (tabs, tab) = new_task(42);
        let main = renderer::FrameId::MAIN;
        let child = renderer::FrameId::new(2);
        let grandchild = renderer::FrameId::new(3);
        let main_site =
            crate::site::Site::for_url(&url::Url::parse("https://main.example/").expect("url"))
                .expect("site");
        let child_site =
            crate::site::Site::for_url(&url::Url::parse("https://child.example/").expect("url"))
                .expect("site");
        let child_claim =
            renderer::SerializedOrigin::parse("https://child.example").expect("origin");

        assert!(register_with(&tabs, tab, child, main));
        assert!(register(
            &tabs,
            tab,
            grandchild,
            child,
            renderer::FrameKind::Child,
            renderer::SandboxFlags::parse(Some("allow-scripts")),
        ));
        tabs.commit_child_frame(
            tab,
            grandchild,
            &url::Url::parse("https://child.example/").expect("url"),
            renderer::SandboxFlags::empty(),
            net::AddressSpace::Public,
        )
        .expect("a fixture tab commits a child frame");
        assert!(
            tabs.authorize_origin(tab, &main_site, &child_claim)
                .is_none()
        );
        tabs.commit_child_frame(
            tab,
            child,
            &url::Url::parse("https://child.example/").expect("url"),
            renderer::SandboxFlags::empty(),
            net::AddressSpace::Public,
        )
        .expect("a fixture tab commits a child frame");
        assert!(
            tabs.authorize_origin(tab, &main_site, &child_claim)
                .is_some()
        );
        assert_eq!(
            tabs.granted_sites(tab, &main_site),
            std::collections::HashSet::from([main_site.clone(), child_site]),
            "the event filter sees the committed child site"
        );
        assert!(
            tabs.remove_frame(tab, child)
                .expect("a live tab reports frame removal")
        );
        assert!(tabs.frame_sandbox(tab, grandchild).is_none());
        assert!(
            tabs.authorize_origin(tab, &main_site, &child_claim)
                .is_none()
        );
        assert_eq!(
            tabs.granted_sites(tab, &main_site),
            std::collections::HashSet::from([main_site.clone()]),
            "removing the subtree revokes the child site"
        );
    }

    // https://wicg.github.io/private-network-access/#integration-with-fetch
    #[tokio::test]
    async fn a_public_document_dials_as_public_whatever_the_renderer_sends() {
        let (tabs, tab) = new_task(1);
        let page = url::Url::parse("https://public.example/").expect("url");
        tabs.commit_main_document(
            tab,
            &page,
            crate::frames::MainSpace::Set(net::AddressSpace::Public),
            None,
        )
        .expect("a fixture tab commits a main document");

        assert_eq!(
            tabs.address_space_for(tab, &page.origin()),
            net::AddressSpace::Public,
            "a public document cannot be dialed as local, whatever the request claims"
        );

        tabs.commit_main_document(
            tab,
            &page,
            crate::frames::MainSpace::Set(net::AddressSpace::Local),
            None,
        )
        .expect("a fixture tab commits a main document");
        assert_eq!(
            tabs.address_space_for(tab, &page.origin()),
            net::AddressSpace::Local,
            "the space the browser committed is the one the dial is stamped with"
        );
    }

    // https://wicg.github.io/private-network-access/#integration-with-html
    #[tokio::test]
    async fn an_aborted_commit_restores_the_previous_main_document() {
        let (tabs, tab) = new_task(1);
        let previous = url::Url::parse("http://intranet.test/").expect("url");
        tabs.commit_main_document(
            tab,
            &previous,
            crate::frames::MainSpace::Set(net::AddressSpace::Local),
            None,
        )
        .expect("a fixture tab commits a main document");
        let committed = tabs.main_document(tab);

        let rejected = url::Url::parse("https://public.example/").expect("url");
        tabs.commit_main_document(
            tab,
            &rejected,
            crate::frames::MainSpace::Set(net::AddressSpace::Public),
            None,
        )
        .expect("a fixture tab commits a main document");
        assert_eq!(
            tabs.address_space_for(tab, &rejected.origin()),
            net::AddressSpace::Public
        );

        tabs.restore_main_document(tab, committed.clone())
            .expect("a fixture tab restores a main document");
        assert_eq!(
            tabs.main_document(tab),
            committed,
            "an aborted commit restores the origin and the space together"
        );
        assert_eq!(
            tabs.address_space_for(tab, &previous.origin()),
            net::AddressSpace::Local,
            "the document that was never replaced keeps dialing as local"
        );
    }

    // https://wicg.github.io/private-network-access/#integration-with-html
    #[tokio::test]
    async fn a_local_documents_space_is_inherited_and_a_commit_replaces_it() {
        let (tabs, tab) = new_task(1);
        let local = url::Url::parse("http://intranet.test/").expect("url");
        tabs.commit_main_document(
            tab,
            &local,
            crate::frames::MainSpace::Set(net::AddressSpace::Local),
            None,
        )
        .expect("a fixture tab commits a main document");

        let frame = renderer::FrameId::new(2);
        assert!(register(
            &tabs,
            tab,
            frame,
            renderer::FrameId::MAIN,
            renderer::FrameKind::Child,
            renderer::SandboxFlags::empty(),
        ));
        assert_eq!(
            tabs.address_space(tab, frame),
            Some(net::AddressSpace::Local),
            "an about:blank or srcdoc child inherits the space of the document that created it"
        );

        let public = url::Url::parse("https://public.example/").expect("url");
        tabs.commit_child_frame(
            tab,
            frame,
            &public,
            renderer::SandboxFlags::empty(),
            net::AddressSpace::Public,
        )
        .expect("a fixture tab commits a child frame");
        assert_eq!(
            tabs.address_space(tab, frame),
            Some(net::AddressSpace::Public),
            "a committed response replaces the inherited space"
        );
        assert_eq!(
            tabs.address_space_for(tab, &public.origin()),
            net::AddressSpace::Public,
            "the public child dials as public"
        );
        assert_eq!(
            tabs.address_space_for(tab, &local.origin()),
            net::AddressSpace::Local,
            "the document that loaded the child keeps its own space"
        );

        let grandchild = renderer::FrameId::new(3);
        assert!(register_with(&tabs, tab, grandchild, frame));
        assert_eq!(
            tabs.address_space(tab, grandchild),
            Some(net::AddressSpace::Public),
            "a local child inherits its parent, not the tab's main document"
        );
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-contextDestroyed
    #[tokio::test]
    async fn taking_a_detached_parent_consumes_the_descendants_it_reports() {
        let (tabs, tab) = new_task(43);
        let main = renderer::FrameId::MAIN;
        let child = renderer::FrameId::new(2);
        let grandchild = renderer::FrameId::new(3);
        for (frame, parent, url) in [
            (child, main, "https://child.example/"),
            (grandchild, child, "https://grandchild.example/"),
        ] {
            assert!(register_with(&tabs, tab, frame, parent));
            tabs.commit_child_frame(
                tab,
                frame,
                &url::Url::parse(url).expect("url"),
                renderer::SandboxFlags::empty(),
                net::AddressSpace::Public,
            )
            .expect("a fixture tab commits a child frame");
        }
        assert!(
            tabs.remove_frame(tab, child)
                .expect("a live tab reports frame removal")
        );
        let detached = tabs
            .take_detached_frame(tab, child)
            .expect("a live tab yields its detached frame")
            .expect("the destroyed child was detached");
        let summary: Vec<_> = detached
            .iter()
            .map(|info| (info.id, info.parent, info.url.as_str()))
            .collect();
        assert_eq!(
            summary,
            vec![
                (child, Some(main), "https://child.example/"),
                (grandchild, Some(child), "https://grandchild.example/"),
            ]
        );
        assert_eq!(
            tabs.take_detached_frame(tab, child),
            Ok(None),
            "taking the same frame twice must not report it twice"
        );
        assert_eq!(
            tabs.take_detached_frame(tab, grandchild),
            Ok(None),
            "a descendant reported under its parent must not be reported alone"
        );
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-contextDestroyed
    #[tokio::test]
    async fn clearing_the_frame_tree_forgets_detached_frames() {
        let (tabs, tab) = new_task(44);
        let main = renderer::FrameId::MAIN;
        let child = renderer::FrameId::new(2);
        assert!(register_with(&tabs, tab, child, main));
        assert!(
            tabs.remove_frame(tab, child)
                .expect("a live tab reports frame removal")
        );
        tabs.clear_frames(tab)
            .expect("a fixture tab clears its frames");
        assert_eq!(
            tabs.take_detached_frame(tab, child),
            Ok(None),
            "a cleared frame tree must not retain detached frames"
        );
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-contextDestroyed
    #[tokio::test]
    async fn detaching_children_keeps_their_info_for_the_destroyed_event() {
        let (tabs, tab) = new_task(45);
        let main = renderer::FrameId::MAIN;
        let child = renderer::FrameId::new(2);
        assert!(register_with(&tabs, tab, child, main));
        tabs.commit_child_frame(
            tab,
            child,
            &url::Url::parse("https://child.example/").expect("url"),
            renderer::SandboxFlags::empty(),
            net::AddressSpace::Public,
        )
        .expect("a fixture tab commits a child frame");
        tabs.detach_frames(tab)
            .expect("a fixture tab detaches its frames");
        let detached = tabs
            .take_detached_frame(tab, child)
            .expect("a live tab yields its detached frame")
            .expect("a main-frame mount keeps the old children until their event");
        assert_eq!(detached.len(), 1);
        assert_eq!(detached[0].parent, Some(main));
        assert_eq!(detached[0].url, "https://child.example/");
    }

    // https://chromium.googlesource.com/chromium/src/+/main/docs/process_model_and_site_isolation.md#process-locks — both the content-script and extension service calls read a frame only while the asking renderer owns it.
    #[tokio::test]
    async fn a_frame_belongs_only_to_the_renderer_that_committed_it() {
        let (tabs, tab) = new_task(1);
        let owner = RendererAssignmentId::new(1);
        let intruder = RendererAssignmentId::new(2);
        let page = url::Url::parse("https://site.example/page").expect("url");
        tabs.commit_main_document(tab, &page, crate::frames::MainSpace::Inherit, Some(owner))
            .expect("a fixture tab commits a main document");

        let hosted = tabs
            .hosted_frame(tab, owner, renderer::FrameId::MAIN)
            .expect("the committing renderer owns the document");
        assert_eq!(hosted.url.as_deref(), Some(page.as_str()));
        assert!(
            tabs.hosted_frame(tab, intruder, renderer::FrameId::MAIN)
                .is_none(),
            "another renderer cannot read the URL or worlds of this document"
        );
        assert!(
            tabs.hosted_frame(tab, owner, renderer::FrameId::new(9))
                .is_none(),
            "a frame this tab never registered is not hosted"
        );
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#creating-a-new-top-level-traversable
    #[tokio::test]
    async fn independently_created_tabs_have_distinct_browsing_context_groups() {
        let tabs = TabRegistry::new();
        let first = TabId::new(1);
        let second = TabId::new(2);
        tabs.add_fixture(first);
        tabs.add_fixture(second);
        assert_ne!(
            tabs.browsing_context_group(first),
            tabs.browsing_context_group(second),
            "two independently created same-site tabs belong to distinct browsing context groups"
        );
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#creating-a-new-auxiliary-browsing-context
    #[tokio::test]
    async fn a_popup_shares_its_openers_browsing_context_group() {
        let tabs = TabRegistry::new();
        let opener = TabId::new(1);
        let popup = TabId::new(2);
        let stranger = TabId::new(3);
        tabs.add_fixture(opener);
        tabs.add_fixture(popup);
        tabs.add_fixture(stranger);
        tabs.set_opener(popup, opener, renderer::FrameId::MAIN)
            .expect("a registered tab accepts an opener");
        tabs.join_browsing_context_group(popup, opener)
            .expect("a popup joins its opener's browsing context group");
        assert_eq!(
            tabs.browsing_context_group(popup),
            tabs.browsing_context_group(opener),
            "a popup opened with its opener shares the opener's browsing context group"
        );
        assert_ne!(
            tabs.browsing_context_group(popup),
            tabs.browsing_context_group(stranger),
            "an unrelated tab stays in its own browsing context group"
        );
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#browsing-context-group
    #[tokio::test]
    async fn a_browsing_context_group_survives_its_opener_closing() {
        let tabs = TabRegistry::new();
        let opener = TabId::new(1);
        let popup = TabId::new(2);
        tabs.add_fixture(opener);
        tabs.add_fixture(popup);
        tabs.join_browsing_context_group(popup, opener)
            .expect("a popup joins its opener's browsing context group");
        let group = tabs.browsing_context_group(popup);
        let _task = tabs.remove(opener).expect("live tab");
        assert_eq!(
            tabs.browsing_context_group(popup),
            group,
            "closing the opener does not rehome the popup's browsing context group"
        );
    }

    #[tokio::test]
    async fn tab_ids_are_listed_in_creation_order() {
        let tabs = TabRegistry::new();
        for raw in [9, 3, 27, 1, 14] {
            tabs.add_fixture(TabId::new(raw));
        }
        let ids: Vec<u32> = tabs.ids().into_iter().map(TabId::get).collect();
        assert_eq!(ids, vec![1, 3, 9, 14, 27]);
    }
}
