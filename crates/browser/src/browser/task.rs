use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use tokio::sync::{mpsc, watch};
use url::Url;

use crate::actor::{
    NewTab, RemoteWindowMessage, RendererAdoption, TabHandle, TabId, TabRuntime, TabTask,
};
use crate::context::{BrowserContext, UserContextId};
use crate::frames::FrameInfo;
use crate::intercept::NetworkBroker;
use crate::manager::RendererProcessManager;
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

struct TabRecord {
    task: Option<TabTask>,
    user_context: UserContextId,
    opener: Option<TabId>,
    opener_frame: Option<renderer::FrameId>,
    // https://w3c.github.io/webdriver-bidi/#original-opener
    original_opener: Option<(TabId, renderer::FrameId)>,
    names: TabNames,
    frames: crate::frames::FrameTree,
    script_created: bool,
    // https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setTimezoneOverride
    time_zone: Option<renderer::TimeZone>,
}

impl TabRecord {
    fn new(user_context: UserContextId) -> Self {
        Self {
            task: None,
            user_context,
            opener: None,
            opener_frame: None,
            original_opener: None,
            names: TabNames::default(),
            frames: crate::frames::FrameTree::default(),
            script_created: false,
            time_zone: None,
        }
    }

    fn is_live(&self) -> bool {
        self.task.is_some()
    }
}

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
}

impl TabRegistry {
    pub(crate) fn new() -> Self {
        Self {
            records: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<TabId, TabRecord>> {
        self.records.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn find_by_name(
        &self,
        caller: TabId,
        name: &renderer::ContextName,
    ) -> Option<TabId> {
        let records = self.lock();
        let root = group_root(&records, caller);
        records
            .iter()
            .find(|(id, record)| {
                record
                    .names
                    .live
                    .as_ref()
                    .is_some_and(|live| live.as_str() == name.as_str())
                    && group_root(&records, **id) == root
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
        self.create(id, UserContextId::default_context());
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
        let mut records = self.lock();
        record_mut(&mut records, tab)?.frames.set_main_url(url);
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
        let mut records = self.lock();
        record_mut(&mut records, tab)?
            .frames
            .commit_main_document(url, space, host);
        Ok(())
    }

    pub(crate) fn advance_main_document(
        &self,
        tab: TabId,
        url: &url::Url,
    ) -> Result<(), RegistryError> {
        let mut records = self.lock();
        record_mut(&mut records, tab)?
            .frames
            .advance_main_document(url);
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

    fn create(&self, tab: TabId, user_context: UserContextId) {
        let previous = self.lock().insert(tab, TabRecord::new(user_context));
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

    pub(super) fn ids_in(&self, user_context: &UserContextId) -> Vec<TabId> {
        let mut ids: Vec<TabId> = self
            .lock()
            .iter()
            .filter(|(_, record)| record.is_live() && &record.user_context == user_context)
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

    pub(super) fn ids(&self) -> Vec<TabId> {
        let mut ids: Vec<TabId> = self
            .lock()
            .iter()
            .filter(|(_, record)| record.is_live())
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
        self.lock().remove(&id)?.task
    }

    fn drain(&self) -> Vec<TabTask> {
        self.lock()
            .drain()
            .filter_map(|(_, record)| record.task)
            .collect()
    }

    fn set_opener(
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

fn group_root(records: &HashMap<TabId, TabRecord>, tab: TabId) -> TabId {
    let mut root = tab;
    for _ in 0..=records.len() {
        match records.get(&root).and_then(|record| record.opener) {
            Some(opener) => root = opener,
            None => break,
        }
    }
    root
}

pub(crate) struct BrowserTask {
    commands: mpsc::Receiver<Command>,
    closed: watch::Sender<bool>,
    context: Arc<BrowserContext>,
    renderers: Arc<RendererProcessManager>,
    tabs: TabRegistry,
    lifecycle: LifecycleNotifier,
    network_broker: Arc<NetworkBroker>,
    prompt_broker: Arc<PromptBroker>,
    next_tab: Option<u64>,
}

impl BrowserTask {
    #[expect(
        clippy::too_many_arguments,
        reason = "browser actor owns its subsystems"
    )]
    pub(super) fn new(
        commands: mpsc::Receiver<Command>,
        closed: watch::Sender<bool>,
        context: Arc<BrowserContext>,
        tabs: TabRegistry,
        renderers: Arc<RendererProcessManager>,
        lifecycle: LifecycleNotifier,
        network_broker: Arc<NetworkBroker>,
        prompt_broker: Arc<PromptBroker>,
    ) -> Self {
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
        self.context.extension_api().wake_workers_for_startup();
        while let Some(command) = self.commands.recv().await {
            match command {
                Command::CreateTab {
                    user_context,
                    reply,
                } => {
                    let _ = reply.send(self.create_tab(NewTab::browser_created(user_context)));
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
                Command::Close { reply } => {
                    let result = self.shutdown().await;
                    let _ = self.closed.send(true);
                    let _ = reply.send(result);
                    return;
                }
                Command::RequestClose => break,
            }
        }
        let _result = self.shutdown().await;
        let _ = self.closed.send(true);
    }

    fn create_tab(&mut self, tab: NewTab) -> Result<TabHandle, BrowserError> {
        let user_context = tab.user_context.clone();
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
        self.context.create_tab(id);
        self.tabs.create(id, user_context.clone());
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
        self.lifecycle.notify(BrowserLifecycleEvent::TabCreated {
            tab: id,
            user_context,
            opener,
            original_opener,
        });
        Ok(handle)
    }

    fn close_tab(&mut self, id: TabId) -> Result<(), BrowserError> {
        let user_context = self.tabs.user_context(id);
        let original_opener = self.tabs.original_opener(id);
        let frames = self.tabs.frame_snapshot(id);
        let Some(mut task) = self.tabs.remove(id) else {
            return Err(BrowserError::UnknownTab);
        };
        // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/renderer_host/render_process_host_impl.cc — the tab's renderer starts leaving the process budget here, so a page that needs that slot waits for this teardown instead of failing.
        self.renderers.registry().begin_tab_teardown(id);
        self.prompt_broker.dismiss_tab(id);
        self.network_broker.clear_tab(id);
        rt::spawn(async move { task.shutdown().await });
        self.context.close_tab(id);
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
        })?;
        let id = handle.id();
        self.tabs.mark_script_created(id)?;
        if let Some(opener_tab) = opener_tab {
            self.context.copy_session(opener_tab, id);
        }
        // https://html.spec.whatwg.org/multipage/browsers.html#process-isolation
        let local = self
            .adopt_local_popup(&handle, url.as_ref(), opener_assignment)
            .await;
        // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
        if let Some(url) = url
            && url.as_str() != "about:blank"
        {
            let handle = handle.clone();
            rt::spawn(async move {
                let _result = handle.goto_from(url.as_str(), initiator).await;
            });
        }
        Ok(crate::browser::OpenedTab { handle, local })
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
        // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/storage_partition_impl.cc — a running service worker holds its renderer assignment, so shutdown stops the workers before the renderers, whatever the tab deadline spent.
        self.context.shutdown_service_workers();
        let remaining = deadline.saturating_duration_since(Instant::now());
        if !remaining.is_zero() {
            let _ = rt::timeout(remaining, self.renderers.shutdown()).await;
        }
        // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — persisting the profile keeps its own bound, so a tab that spent the shared deadline cannot silently drop what this session changed.
        match rt::timeout(crate::SHUTDOWN_TIMEOUT, self.context.persist()).await {
            Ok(result) => result,
            Err(_) => Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "profile persist timed out",
            )),
        }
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
        let tabs = TabRegistry::new();
        let tab = TabId::new(1);
        tabs.add_fixture(tab);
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
        let tabs = TabRegistry::new();
        let tab = TabId::new(1);
        tabs.add_fixture(tab);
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
        let tabs = TabRegistry::new();
        let tab = TabId::new(1);
        tabs.add_fixture(tab);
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
        let tabs = TabRegistry::new();
        let tab = TabId::new(1);
        tabs.add_fixture(tab);
        let main = renderer::FrameId::MAIN;
        let child = renderer::FrameId::new(7);
        tabs.set_sandbox(tab, renderer::SandboxFlags::empty())
            .expect("a fixture tab accepts a sandbox");

        assert!(register(
            &tabs,
            tab,
            child,
            main,
            renderer::FrameKind::Child,
            renderer::SandboxFlags::empty(),
        ));
        assert_eq!(
            tabs.frame_sandbox(tab, child),
            Some(renderer::SandboxFlags::empty())
        );

        assert!(!register(
            &tabs,
            tab,
            main,
            main,
            renderer::FrameKind::Child,
            renderer::SandboxFlags::empty(),
        ));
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
        assert!(register(
            &tabs,
            tab,
            grandchild,
            restricted,
            renderer::FrameKind::Child,
            renderer::SandboxFlags::empty(),
        ));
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
        let tabs = TabRegistry::new();
        let tab = TabId::new(1);
        tabs.add_fixture(tab);
        let main = renderer::FrameId::MAIN;
        let child = renderer::FrameId::new(7);
        tabs.set_sandbox(tab, renderer::SandboxFlags::empty())
            .expect("a fixture tab accepts a sandbox");
        assert!(register(
            &tabs,
            tab,
            child,
            main,
            renderer::FrameKind::Child,
            renderer::SandboxFlags::empty(),
        ));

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
        let tabs = TabRegistry::new();
        let tab = TabId::new(42);
        tabs.add_fixture(tab);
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

        assert!(register(
            &tabs,
            tab,
            child,
            main,
            renderer::FrameKind::Child,
            renderer::SandboxFlags::empty(),
        ));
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
        let tabs = TabRegistry::new();
        let tab = TabId::new(1);
        tabs.add_fixture(tab);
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
        let tabs = TabRegistry::new();
        let tab = TabId::new(1);
        tabs.add_fixture(tab);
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
        let tabs = TabRegistry::new();
        let tab = TabId::new(1);
        tabs.add_fixture(tab);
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
        assert!(register(
            &tabs,
            tab,
            grandchild,
            frame,
            renderer::FrameKind::Child,
            renderer::SandboxFlags::empty(),
        ));
        assert_eq!(
            tabs.address_space(tab, grandchild),
            Some(net::AddressSpace::Public),
            "a local child inherits its parent, not the tab's main document"
        );
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-contextDestroyed
    #[tokio::test]
    async fn taking_a_detached_parent_consumes_the_descendants_it_reports() {
        let tabs = TabRegistry::new();
        let tab = TabId::new(43);
        tabs.add_fixture(tab);
        let main = renderer::FrameId::MAIN;
        let child = renderer::FrameId::new(2);
        let grandchild = renderer::FrameId::new(3);
        for (frame, parent, url) in [
            (child, main, "https://child.example/"),
            (grandchild, child, "https://grandchild.example/"),
        ] {
            assert!(register(
                &tabs,
                tab,
                frame,
                parent,
                renderer::FrameKind::Child,
                renderer::SandboxFlags::empty(),
            ));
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
        let tabs = TabRegistry::new();
        let tab = TabId::new(44);
        tabs.add_fixture(tab);
        let main = renderer::FrameId::MAIN;
        let child = renderer::FrameId::new(2);
        assert!(register(
            &tabs,
            tab,
            child,
            main,
            renderer::FrameKind::Child,
            renderer::SandboxFlags::empty(),
        ));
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
        let tabs = TabRegistry::new();
        let tab = TabId::new(45);
        tabs.add_fixture(tab);
        let main = renderer::FrameId::MAIN;
        let child = renderer::FrameId::new(2);
        assert!(register(
            &tabs,
            tab,
            child,
            main,
            renderer::FrameKind::Child,
            renderer::SandboxFlags::empty(),
        ));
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
        let tabs = TabRegistry::new();
        let tab = TabId::new(1);
        tabs.add_fixture(tab);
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

    #[tokio::test]
    async fn tab_ids_are_listed_in_creation_order() {
        let tabs = TabRegistry::new();
        for raw in [9, 3, 27, 1, 14] {
            tabs.add_fixture(TabId::new(raw));
        }
        let ids: Vec<u64> = tabs.ids().into_iter().map(TabId::get).collect();
        assert_eq!(ids, vec![1, 3, 9, 14, 27]);
    }
}
