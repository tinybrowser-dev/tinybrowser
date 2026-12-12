// https://w3c.github.io/webdriver-bidi/

pub(crate) mod browser_mod;
pub(crate) mod browsing_context;
pub(crate) mod emulation;
pub(crate) mod extension_test;
pub(crate) mod input;
pub(crate) mod log;
pub(crate) mod network;
pub(crate) mod protocol;
pub(crate) mod realm;
pub(crate) mod script;
pub(crate) mod session;
pub(crate) mod storage;
pub(crate) mod web_extension;

use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex as SyncMutex};
use std::task::{Context, Poll};

use browser::{
    AutomationSession, BrowserHandle, BrowserLifecycleEvent, FrameId, FrameInfo, NetworkEvent,
    NetworkRequestId, PromptEvent, SameDocumentKind, TabEvent, TabHandle, TabId, UserContextId,
    now_millis,
};
use serde_json::{Value, json};
use tokio::sync::{Mutex, broadcast, mpsc, oneshot};

use crate::bidi::protocol::{BidiError, BidiResult, error_response, event_message, ok_response};
use crate::core::Flow;
use crate::lock;
use crate::session::{Sessions, format_context_id};

type Task = Pin<Box<dyn Future<Output = ()> + Send>>;

pub(crate) const BIDI_CHANNEL_BINDING: &str = "__tbBidiChannelEmit";

// https://w3c.github.io/webdriver-bidi/#command-session-unsubscribe — UA-defined message; chromium-bidi's text, which wptrunner's unsubscribe_all matches.
const NO_SUBSCRIPTION: &str = "No subscription found";

enum SubscriptionScope {
    Global,
    Contexts(HashSet<TabId>),
    UserContexts(HashSet<UserContextId>),
}

struct SubscriptionEntry {
    id: String,
    events: HashSet<String>,
    scope: SubscriptionScope,
}

#[derive(Default)]
pub(crate) struct SubscriptionSet {
    entries: Vec<SubscriptionEntry>,
}

impl SubscriptionSet {
    pub(crate) fn subscribe(
        &mut self,
        id: String,
        events: &[String],
        contexts: Option<&[TabId]>,
        user_contexts: Option<&[UserContextId]>,
    ) {
        let expanded: HashSet<String> = expand_events(events).into_iter().collect();
        let scope = if let Some(contexts) = contexts {
            SubscriptionScope::Contexts(contexts.iter().copied().collect())
        } else if let Some(user_contexts) = user_contexts {
            SubscriptionScope::UserContexts(user_contexts.iter().cloned().collect())
        } else {
            SubscriptionScope::Global
        };
        self.entries.push(SubscriptionEntry {
            id,
            events: expanded,
            scope,
        });
    }

    pub(crate) fn unsubscribe_by_ids(&mut self, ids: &[String]) -> Result<(), BidiError> {
        for id in ids {
            if !self.entries.iter().any(|entry| entry.id == *id) {
                return Err(BidiError::invalid_argument(NO_SUBSCRIPTION));
            }
        }
        let id_set: HashSet<&str> = ids.iter().map(String::as_str).collect();
        self.entries
            .retain(|entry| !id_set.contains(entry.id.as_str()));
        Ok(())
    }

    pub(crate) fn unsubscribe_by_events(
        &mut self,
        events: &[String],
        contexts: Option<&[TabId]>,
    ) -> Result<(), BidiError> {
        let expanded = expand_events(events);
        if let Some(contexts) = contexts {
            for &tab in contexts {
                for event in &expanded {
                    let exists = self.entries.iter().any(|entry| {
                        entry.events.contains(event)
                            && matches!(&entry.scope, SubscriptionScope::Contexts(set) if set.contains(&tab))
                    });
                    if !exists {
                        return Err(BidiError::invalid_argument(NO_SUBSCRIPTION));
                    }
                }
            }
            for &tab in contexts {
                let mut split_entries = Vec::new();
                for entry in &mut self.entries {
                    if let SubscriptionScope::Contexts(ref mut set) = entry.scope
                        && set.contains(&tab)
                    {
                        let removed: Vec<String> = expanded
                            .iter()
                            .filter(|ev| entry.events.contains(*ev))
                            .cloned()
                            .collect();
                        if !removed.is_empty() {
                            if set.len() == 1 {
                                for ev in &removed {
                                    entry.events.remove(ev);
                                }
                            } else {
                                set.remove(&tab);
                                let remaining_events: HashSet<String> = entry
                                    .events
                                    .iter()
                                    .filter(|ev| !removed.contains(*ev))
                                    .cloned()
                                    .collect();
                                if !remaining_events.is_empty() {
                                    let mut single = HashSet::new();
                                    single.insert(tab);
                                    split_entries.push(SubscriptionEntry {
                                        id: entry.id.clone(),
                                        events: remaining_events,
                                        scope: SubscriptionScope::Contexts(single),
                                    });
                                }
                            }
                        }
                    }
                }
                self.entries.extend(split_entries);
            }
        } else {
            for event in &expanded {
                let exists = self.entries.iter().any(|entry| {
                    entry.events.contains(event) && matches!(entry.scope, SubscriptionScope::Global)
                });
                if !exists {
                    return Err(BidiError::invalid_argument(NO_SUBSCRIPTION));
                }
            }
            for entry in &mut self.entries {
                if matches!(entry.scope, SubscriptionScope::Global) {
                    for event in &expanded {
                        entry.events.remove(event);
                    }
                }
            }
        }
        self.entries.retain(|entry| !entry.events.is_empty());
        Ok(())
    }

    #[must_use]
    pub(crate) fn matches(
        &self,
        event: &str,
        tab: Option<TabId>,
        user_context: Option<&UserContextId>,
    ) -> bool {
        self.entries.iter().any(|entry| {
            if !entry.events.contains(event) {
                return false;
            }
            match &entry.scope {
                SubscriptionScope::Global => true,
                SubscriptionScope::Contexts(set) => tab.is_some_and(|t| set.contains(&t)),
                SubscriptionScope::UserContexts(set) => {
                    user_context.is_some_and(|uc| set.contains(uc))
                }
            }
        })
    }
}

pub(crate) fn expand_events(events: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for name in events {
        if name == extension_test::MODULE {
            out.extend(
                extension_test::EVENTS
                    .iter()
                    .map(|event| (*event).to_owned()),
            );
            continue;
        }
        match name.as_str() {
            "browsingContext" => {
                for ev in [
                    "browsingContext.contextCreated",
                    "browsingContext.contextDestroyed",
                    "browsingContext.navigationStarted",
                    "browsingContext.fragmentNavigated",
                    "browsingContext.domContentLoaded",
                    "browsingContext.load",
                    "browsingContext.navigationAborted",
                    "browsingContext.navigationFailed",
                    "browsingContext.navigationCommitted",
                    "browsingContext.userPromptOpened",
                    "browsingContext.userPromptClosed",
                    "browsingContext.historyUpdated",
                ] {
                    out.push(ev.to_owned());
                }
            }
            "network" => {
                for ev in [
                    "network.beforeRequestSent",
                    "network.responseStarted",
                    "network.responseCompleted",
                    "network.fetchError",
                    "network.authRequired",
                ] {
                    out.push(ev.to_owned());
                }
            }
            "log" => out.push("log.entryAdded".to_owned()),
            "script" => {
                for ev in [
                    "script.message",
                    "script.realmCreated",
                    "script.realmDestroyed",
                ] {
                    out.push(ev.to_owned());
                }
            }
            "input" => out.push("input.fileDialogOpened".to_owned()),
            other => out.push(other.to_owned()),
        }
    }
    out
}

pub(crate) fn is_known_event_or_module(name: &str) -> bool {
    name == extension_test::MODULE
        || extension_test::EVENTS.contains(&name)
        || matches!(
            name,
            "browsingContext"
                | "browsingContext.contextCreated"
                | "browsingContext.contextDestroyed"
                | "browsingContext.navigationStarted"
                | "browsingContext.fragmentNavigated"
                | "browsingContext.domContentLoaded"
                | "browsingContext.load"
                | "browsingContext.navigationAborted"
                | "browsingContext.navigationFailed"
                | "browsingContext.navigationCommitted"
                | "browsingContext.userPromptOpened"
                | "browsingContext.userPromptClosed"
                | "browsingContext.historyUpdated"
                | "browsingContext.downloadWillBegin"
                | "browsingContext.downloadEnd"
                | "network"
                | "network.beforeRequestSent"
                | "network.responseStarted"
                | "network.responseCompleted"
                | "network.fetchError"
                | "network.authRequired"
                | "log"
                | "log.entryAdded"
                | "script"
                | "script.message"
                | "script.realmCreated"
                | "script.realmDestroyed"
                | "input"
                | "input.fileDialogOpened"
        )
}

pub(crate) enum CollectorScope {
    Global,
    Contexts(HashSet<TabId>),
    UserContexts(HashSet<UserContextId>),
}

pub(crate) struct DataCollector {
    pub(crate) data_types: Vec<String>,
    pub(crate) max_encoded_data_size: u64,
    pub(crate) scope: CollectorScope,
    pub(crate) disowned: HashSet<(String, NetworkRequestId)>,
}

pub(crate) struct BufferedLogEntry {
    pub(crate) tab: TabId,
    pub(crate) user_context: UserContextId,
    pub(crate) params: Value,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigation-id
#[derive(Default)]
pub(crate) struct Navigations {
    requested: HashMap<(TabId, FrameId), VecDeque<PendingNavigation>>,
    started: HashMap<(TabId, FrameId), PendingNavigation>,
    loading: HashMap<(TabId, FrameId), PendingNavigation>,
    failed: HashMap<(TabId, FrameId), PendingNavigation>,
    waiters: HashMap<String, NavigationWaiter>,
}

pub(crate) struct NavigationWaiter {
    sender: oneshot::Sender<NavigationEnd>,
    await_commit: bool,
}

pub(crate) struct PendingNavigation {
    id: String,
    url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NavigationOutcome {
    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#abort-a-document
    Aborted,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#beginning-navigation
    Failed,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NavigationEnd {
    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#abort-a-document
    Aborted { url: String },
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#beginning-navigation
    Failed,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
    Committed { url: String },
}

pub(crate) struct EndedNavigation {
    frame: FrameId,
    id: String,
    url: String,
    outcome: NavigationOutcome,
}

impl Navigations {
    // https://w3c.github.io/webdriver-bidi/#command-browsingContext-navigate
    pub(crate) fn request(
        &mut self,
        tab: TabId,
        frame: FrameId,
        url: &str,
        await_commit: bool,
    ) -> (String, oneshot::Receiver<NavigationEnd>) {
        let id = new_navigation_id();
        self.requested
            .entry((tab, frame))
            .or_default()
            .push_back(PendingNavigation {
                id: id.clone(),
                url: url.to_owned(),
            });
        let (tx, rx) = oneshot::channel();
        self.waiters.insert(
            id.clone(),
            NavigationWaiter {
                sender: tx,
                await_commit,
            },
        );
        (id, rx)
    }

    pub(crate) fn finish_command(&mut self, id: &str) {
        self.waiters.remove(id);
    }

    // https://w3c.github.io/webdriver-bidi/#module-browsingContext
    pub(crate) fn forget_request(&mut self, id: &str) {
        self.waiters.remove(id);
        for queue in self.requested.values_mut() {
            queue.retain(|nav| nav.id != id);
        }
        self.requested.retain(|_, queue| !queue.is_empty());
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationStarted
    fn take_requested(&mut self, key: (TabId, FrameId), url: &str) -> Option<String> {
        let queue = self.requested.get_mut(&key)?;
        let index = queue.iter().position(|nav| nav.url == url)?;
        let nav = queue.remove(index)?;
        if queue.is_empty() {
            self.requested.remove(&key);
        }
        Some(nav.id)
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#set-the-ongoing-navigation
    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationStarted
    fn start(&mut self, key: (TabId, FrameId), url: &str) -> (String, Vec<EndedNavigation>) {
        self.failed.remove(&key);
        let id = self
            .take_requested(key, url)
            .unwrap_or_else(new_navigation_id);
        let mut aborted = Vec::new();
        if let Some(nav) = self.started.remove(&key) {
            aborted.push(self.end(key.1, nav, NavigationOutcome::Failed));
        }
        if let Some(nav) = self.loading.remove(&key) {
            aborted.push(self.end(key.1, nav, NavigationOutcome::Aborted));
        }
        self.started.insert(
            key,
            PendingNavigation {
                id: id.clone(),
                url: url.to_owned(),
            },
        );
        (id, aborted)
    }

    fn end(
        &mut self,
        frame: FrameId,
        nav: PendingNavigation,
        outcome: NavigationOutcome,
    ) -> EndedNavigation {
        let end = match outcome {
            NavigationOutcome::Aborted => NavigationEnd::Aborted {
                url: nav.url.clone(),
            },
            NavigationOutcome::Failed => NavigationEnd::Failed,
        };
        if let Some(waiter) = self.waiters.remove(&nav.id) {
            let _ = waiter.sender.send(end);
        }
        EndedNavigation {
            frame,
            id: nav.id,
            url: nav.url,
            outcome,
        }
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-child-navigable
    fn discard_where(
        &mut self,
        mut matches: impl FnMut((TabId, FrameId)) -> bool,
    ) -> Vec<EndedNavigation> {
        let mut pending = Vec::new();
        let failed: Vec<_> = self
            .failed
            .keys()
            .copied()
            .filter(|key| matches(*key))
            .collect();
        for key in failed {
            self.failed.remove(&key);
        }
        for (map, outcome) in [
            (&mut self.started, NavigationOutcome::Failed),
            (&mut self.loading, NavigationOutcome::Aborted),
        ] {
            let keys: Vec<_> = map.keys().copied().filter(|key| matches(*key)).collect();
            for key in keys {
                if let Some(nav) = map.remove(&key) {
                    pending.push((key.1, nav, outcome));
                }
            }
        }
        let keys: Vec<_> = self
            .requested
            .keys()
            .copied()
            .filter(|key| matches(*key))
            .collect();
        for key in keys {
            if let Some(queue) = self.requested.remove(&key) {
                pending.extend(
                    queue
                        .into_iter()
                        .map(|nav| (key.1, nav, NavigationOutcome::Failed)),
                );
            }
        }
        pending
            .into_iter()
            .map(|(frame, nav, outcome)| self.end(frame, nav, outcome))
            .collect()
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationCommitted
    fn commit(&mut self, key: (TabId, FrameId)) -> (Option<String>, Vec<EndedNavigation>) {
        let nav = self
            .started
            .remove(&key)
            .or_else(|| self.failed.remove(&key));
        let id = nav.as_ref().map(|nav| nav.id.clone());
        match nav {
            Some(nav) => {
                if let Some(waiter) = self.waiters.remove(&nav.id) {
                    if waiter.await_commit {
                        let _ = waiter.sender.send(NavigationEnd::Committed {
                            url: nav.url.clone(),
                        });
                    } else {
                        self.waiters.insert(nav.id.clone(), waiter);
                    }
                }
                self.loading.insert(key, nav);
            }
            None => {
                self.loading.remove(&key);
            }
        }
        // https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-child-navigable
        let aborted = if key.1 == FrameId::MAIN {
            self.discard_where(|(tab, frame)| tab == key.0 && frame != FrameId::MAIN)
        } else {
            Vec::new()
        };
        (id, aborted)
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-domContentLoaded
    fn loading(&self, key: (TabId, FrameId)) -> Option<String> {
        self.loading.get(&key).map(|nav| nav.id.clone())
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-load
    fn loaded(&mut self, key: (TabId, FrameId)) -> Option<String> {
        self.loading.remove(&key).map(|nav| nav.id)
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-fragmentNavigated
    fn same_document(&mut self, key: (TabId, FrameId), url: &str) -> String {
        let id = self
            .take_requested(key, url)
            .unwrap_or_else(new_navigation_id);
        if let Some(waiter) = self.waiters.remove(&id) {
            if waiter.await_commit {
                let _ = waiter.sender.send(NavigationEnd::Committed {
                    url: url.to_owned(),
                });
            } else {
                self.waiters.insert(id.clone(), waiter);
            }
        }
        id
    }

    // https://w3c.github.io/webdriver-bidi/#type-network-BaseParameters
    fn for_request(&self, key: (TabId, FrameId)) -> Option<String> {
        self.started
            .get(&key)
            .map(|nav| nav.id.clone())
            .or_else(|| {
                self.requested
                    .get(&key)
                    .and_then(|queue| queue.back())
                    .map(|nav| nav.id.clone())
            })
            .or_else(|| self.loading.get(&key).map(|nav| nav.id.clone()))
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationFailed
    fn fail(&mut self, key: (TabId, FrameId)) -> (Option<String>, Option<String>) {
        let (nav, url) = if let Some(nav) = self.started.remove(&key) {
            let url = Some(nav.url.clone());
            (Some(nav), url)
        } else {
            let (nav, empty) = if let Some(queue) = self.requested.get_mut(&key) {
                (queue.pop_front(), queue.is_empty())
            } else {
                (None, false)
            };
            if empty {
                self.requested.remove(&key);
            }
            (nav, None)
        };
        let id = nav.as_ref().map(|nav| nav.id.clone());
        if let Some(nav) = nav {
            if let Some(waiter) = self.waiters.remove(&nav.id) {
                let _ = waiter.sender.send(NavigationEnd::Failed);
            }
            self.failed.insert(key, nav);
        }
        (id, url)
    }
}

fn new_navigation_id() -> String {
    crate::session::random_id().unwrap_or_else(|_| "nav-1".to_owned())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TabAttach {
    Created,
    Existing,
}

// https://w3c.github.io/webdriver-bidi/#session — a connection is either attached to a session or waiting for session.new.
#[derive(Clone, Debug)]
pub(crate) enum SessionState {
    Unbound,
    Attached(String),
}

impl SessionState {
    pub(crate) fn id(&self) -> Option<&str> {
        match self {
            Self::Unbound => None,
            Self::Attached(id) => Some(id),
        }
    }
}

pub(crate) struct BidiState {
    pub(crate) sessions: Arc<Mutex<Sessions>>,
    pub(crate) browser: BrowserHandle,
    pub(crate) automation: AutomationSession,
    pub(crate) flow: Flow,
    pub(crate) session: Mutex<SessionState>,
    pub(crate) subscriptions: Arc<Mutex<SubscriptionSet>>,
    pub(crate) out_tx: mpsc::UnboundedSender<Value>,
    pub(crate) attached_tabs: SyncMutex<HashMap<TabId, mpsc::UnboundedSender<()>>>,
    pub(crate) attaching_tabs: SyncMutex<HashSet<TabId>>,
    pub(crate) pending_tasks: SyncMutex<Vec<Task>>,
    pub(crate) navigations: Arc<Mutex<Navigations>>,
    pub(crate) realms: Arc<Mutex<realm::RealmRegistry>>,
    pub(crate) log_buffer: Arc<Mutex<VecDeque<BufferedLogEntry>>>,
    pub(crate) data_collectors: Arc<Mutex<HashMap<String, DataCollector>>>,
    pub(crate) extension_sources: Arc<dyn crate::core::ExtensionSources>,
}

impl BidiState {
    pub(crate) async fn session_id(&self) -> Option<String> {
        self.session.lock().await.id().map(str::to_owned)
    }

    pub(crate) async fn has_session(&self) -> bool {
        matches!(*self.session.lock().await, SessionState::Attached(_))
    }

    pub(crate) async fn attach_session(&self, id: String) {
        *self.session.lock().await = SessionState::Attached(id);
    }

    pub(crate) async fn take_session_id(&self) -> Option<String> {
        match std::mem::replace(&mut *self.session.lock().await, SessionState::Unbound) {
            SessionState::Unbound => None,
            SessionState::Attached(id) => Some(id),
        }
    }

    pub(crate) async fn emit(&self, method: &str, tab: Option<TabId>, params: Value) -> bool {
        let uc = tab.and_then(|t| self.user_context_of(t));
        self.emit_with_context(method, tab, uc.as_ref(), params)
            .await
    }

    pub(crate) fn user_context_of(&self, tab: TabId) -> Option<UserContextId> {
        self.browser.tab(tab).ok().map(|h| h.user_context().clone())
    }

    // https://w3c.github.io/webdriver-bidi/#type-browsingContext-NavigationInfo
    // https://w3c.github.io/webdriver-bidi/#type-network-BaseParameters
    pub(crate) async fn emit_with_user_context(
        &self,
        method: &str,
        tab: Option<TabId>,
        mut params: Value,
    ) -> bool {
        let uc = tab.and_then(|t| self.user_context_of(t));
        if let Some(obj) = params.as_object_mut() {
            obj.insert(
                "userContext".into(),
                uc.as_ref().map_or(Value::Null, |uc| json!(uc.as_str())),
            );
        }
        self.emit_with_context(method, tab, uc.as_ref(), params)
            .await
    }

    pub(crate) async fn emit_with_context(
        &self,
        method: &str,
        tab: Option<TabId>,
        user_context: Option<&UserContextId>,
        params: Value,
    ) -> bool {
        let subscribed = self
            .subscriptions
            .lock()
            .await
            .matches(method, tab, user_context);
        if subscribed {
            let _ = self.out_tx.send(event_message(method, &params));
        }
        subscribed
    }

    pub(crate) async fn emit_or_buffer_log(
        &self,
        tab: TabId,
        user_context: UserContextId,
        params: Value,
    ) {
        if !self
            .emit_with_context(
                "log.entryAdded",
                Some(tab),
                Some(&user_context),
                params.clone(),
            )
            .await
        {
            let mut buf = self.log_buffer.lock().await;
            if buf.len() >= 128 {
                buf.pop_front();
            }
            buf.push_back(BufferedLogEntry {
                tab,
                user_context,
                params,
            });
        }
    }

    pub(crate) fn attach_tab(self: &Arc<Self>, tab_id: TabId, attach: TabAttach) {
        {
            let attached = lock(&self.attached_tabs);
            if attached.contains_key(&tab_id) {
                return;
            }
        }
        {
            let mut attaching = lock(&self.attaching_tabs);
            if !attaching.insert(tab_id) {
                return;
            }
        }
        let Ok(tab) = self.browser.tab(tab_id) else {
            lock(&self.attaching_tabs).remove(&tab_id);
            return;
        };
        let Ok(rx) = tab.subscribe() else {
            lock(&self.attaching_tabs).remove(&tab_id);
            return;
        };
        let (cancel_tx, cancel_rx) = mpsc::unbounded_channel();
        lock(&self.attached_tabs).insert(tab_id, cancel_tx);
        lock(&self.attaching_tabs).remove(&tab_id);
        let state = Arc::clone(self);
        lock(&self.pending_tasks).push(Box::pin(async move {
            if attach == TabAttach::Existing {
                realm::register_existing(&state, &tab).await;
            }
            let _ = tab.release_held_bindings().await;
            forward_tab_events(&state, tab_id, tab, rx, cancel_rx).await;
            lock(&state.attached_tabs).remove(&tab_id);
        }));
    }

    pub(crate) fn attach_all_existing_tabs(self: &Arc<Self>) {
        if let Ok(ids) = self.browser.all_tabs() {
            for id in ids {
                self.attach_tab(id, TabAttach::Existing);
            }
        }
    }
}

async fn forward_tab_events(
    state: &Arc<BidiState>,
    tab_id: TabId,
    tab: TabHandle,
    rx: mpsc::Receiver<TabEvent>,
    cancel: mpsc::UnboundedReceiver<()>,
) {
    // https://w3c.github.io/webdriver-bidi/#module-log — a dedicated worker keeps log serialization off the tab event loop.
    let (log_tx, log_rx) = mpsc::unbounded_channel();
    let worker: Pin<Box<dyn Future<Output = ()> + Send>> = Box::pin(log::forward_log_entries(
        Arc::clone(state),
        tab.clone(),
        log_rx,
    ));
    let forwarder: Pin<Box<dyn Future<Output = ()> + Send + '_>> = Box::pin(
        forward_tab_event_loop(state, tab_id, &tab, rx, cancel, log_tx),
    );
    tokio::select! {
        () = forwarder => {}
        () = worker => {}
    }
}

async fn forward_tab_event_loop(
    state: &Arc<BidiState>,
    tab_id: TabId,
    tab: &TabHandle,
    mut rx: mpsc::Receiver<TabEvent>,
    mut cancel: mpsc::UnboundedReceiver<()>,
    log_tx: mpsc::UnboundedSender<log::LogJob>,
) {
    loop {
        let event = tokio::select! {
            biased;
            _ = cancel.recv() => break,
            event = rx.recv() => match event {
                Some(event) => event,
                None => break,
            },
        };
        forward_tab_event(state, tab_id, tab, event, &log_tx).await;
    }
}

fn blank_root() -> FrameInfo {
    FrameInfo {
        id: FrameId::MAIN,
        parent: None,
        url: "about:blank".to_owned(),
        document_id: String::new(),
        name: None,
        content_scripts: Vec::new(),
    }
}

fn lifecycle_task(
    state: Arc<BidiState>,
    mut rx: broadcast::Receiver<BrowserLifecycleEvent>,
) -> Task {
    Box::pin(async move {
        loop {
            let event = match rx.recv().await {
                Ok(event) => event,
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    logging::warn!(
                        target: "webdriver::bidi",
                        "lifecycle broadcast lagged by {skipped} events; resyncing tabs"
                    );
                    state.attach_all_existing_tabs();
                    continue;
                }
                Err(broadcast::error::RecvError::Closed) => break,
            };
            match event {
                BrowserLifecycleEvent::TabCreated {
                    tab,
                    user_context,
                    original_opener,
                    ..
                } => {
                    state.attach_tab(tab, TabAttach::Created);
                    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-contextCreated
                    let root = blank_root();
                    let info = browsing_context::navigable_info(
                        tab,
                        user_context.as_str(),
                        original_opener,
                        &root,
                        &[],
                        Some(0),
                        0,
                    );
                    state
                        .emit_with_context(
                            "browsingContext.contextCreated",
                            Some(tab),
                            Some(&user_context),
                            info,
                        )
                        .await;
                    realm::on_tab_created(&state, tab).await;
                }
                BrowserLifecycleEvent::TabClosed {
                    tab,
                    user_context,
                    original_opener,
                    frames,
                } => {
                    end_navigations(
                        &state,
                        tab,
                        Some(&user_context),
                        |(closed, _)| closed == tab,
                        now_millis(),
                    )
                    .await;
                    realm::on_tab_closed(&state, tab, &user_context).await;
                    state.sessions.lock().await.input_states.clear(tab);
                    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-contextDestroyed
                    let fallback = blank_root();
                    let root = frames
                        .iter()
                        .find(|f| f.id == FrameId::MAIN)
                        .unwrap_or(&fallback);
                    let info = browsing_context::navigable_info(
                        tab,
                        user_context.as_str(),
                        original_opener,
                        root,
                        &frames,
                        None,
                        0,
                    );
                    state
                        .emit_with_context(
                            "browsingContext.contextDestroyed",
                            Some(tab),
                            Some(&user_context),
                            info,
                        )
                        .await;
                    if let Some(cancel) = lock(&state.attached_tabs).remove(&tab) {
                        let _ = cancel.send(());
                    }
                }
                BrowserLifecycleEvent::RendererCrashed { .. }
                | BrowserLifecycleEvent::RendererReloadedAfterCrash { .. } => {}
            }
        }
    })
}

fn network_task(state: Arc<BidiState>, mut rx: broadcast::Receiver<NetworkEvent>) -> Task {
    Box::pin(async move {
        loop {
            match rx.recv().await {
                Ok(event) => forward_network_event(&state, event).await,
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    logging::warn!(
                        target: "webdriver::bidi",
                        "network broadcast lagged by {skipped} events"
                    );
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    })
}

fn prompt_task(state: Arc<BidiState>, mut rx: broadcast::Receiver<PromptEvent>) -> Task {
    Box::pin(async move {
        loop {
            match rx.recv().await {
                Ok(event) => forward_prompt_event(&state, event).await,
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    logging::warn!(
                        target: "webdriver::bidi",
                        "prompt broadcast lagged by {skipped} events"
                    );
                }
                Err(broadcast::error::RecvError::Closed) => break,
            }
        }
    })
}

pub struct Connection {
    state: Arc<BidiState>,
    tasks: Vec<Task>,
    out_rx: mpsc::UnboundedReceiver<Value>,
    outbound: Vec<String>,
    standalone: bool,
}

impl Connection {
    pub(crate) async fn new(
        sessions: Arc<Mutex<Sessions>>,
        flow: Flow,
        initial_session: Option<String>,
    ) -> Self {
        let browser = {
            let guard = sessions.lock().await;
            guard.browser.clone()
        };
        let extension_sources = {
            let guard = sessions.lock().await;
            guard.extensions()
        };
        let (out_tx, out_rx) = mpsc::unbounded_channel::<Value>();
        let automation = browser.open_automation_session();
        let lifecycle_rx = automation.subscribe_lifecycle();
        let network_rx = automation.subscribe_network();
        let prompt_rx = automation.subscribe_prompts();
        let extension_test_rx = browser.subscribe_extension_test_events();
        let standalone = initial_session.is_none();
        let state = Arc::new(BidiState {
            sessions,
            browser,
            automation,
            flow,
            session: Mutex::new(
                initial_session.map_or(SessionState::Unbound, SessionState::Attached),
            ),
            subscriptions: Arc::new(Mutex::new(SubscriptionSet::default())),
            out_tx,
            attached_tabs: SyncMutex::new(HashMap::new()),
            attaching_tabs: SyncMutex::new(HashSet::new()),
            pending_tasks: SyncMutex::new(Vec::new()),
            navigations: Arc::new(Mutex::new(Navigations::default())),
            realms: Arc::new(Mutex::new(realm::RealmRegistry::default())),
            log_buffer: Arc::new(Mutex::new(VecDeque::new())),
            data_collectors: Arc::new(Mutex::new(HashMap::new())),
            extension_sources,
        });
        state.attach_all_existing_tabs();
        let mut tasks = vec![
            lifecycle_task(Arc::clone(&state), lifecycle_rx),
            network_task(Arc::clone(&state), network_rx),
            prompt_task(Arc::clone(&state), prompt_rx),
            Box::pin(extension_test::forward(
                Arc::clone(&state),
                extension_test_rx,
            )),
        ];
        tasks.append(&mut *lock(&state.pending_tasks));
        Self {
            state,
            tasks,
            out_rx,
            outbound: Vec::new(),
            standalone,
        }
    }

    pub fn handle(&mut self, text: &str) {
        let state = Arc::clone(&self.state);
        let text = text.to_owned();
        self.tasks.push(Box::pin(async move {
            let reply = handle_message(&state, &text).await;
            let _ = state.out_tx.send(reply);
        }));
    }

    #[must_use]
    pub fn take_outbound(&mut self) -> Vec<String> {
        std::mem::take(&mut self.outbound)
    }

    pub fn poll(&mut self, context: &mut Context<'_>) -> Poll<()> {
        self.tasks.append(&mut *lock(&self.state.pending_tasks));
        let mut index = 0;
        while index < self.tasks.len() {
            if self.tasks[index].as_mut().poll(context).is_ready() {
                let _completed = self.tasks.swap_remove(index);
            } else {
                index += 1;
            }
        }
        {
            let mut pending = lock(&self.state.pending_tasks);
            if !pending.is_empty() {
                context.waker().wake_by_ref();
                self.tasks.append(&mut pending);
            }
        }
        while let Poll::Ready(Some(value)) = self.out_rx.poll_recv(context) {
            self.outbound.push(value.to_string());
        }
        if self.state.flow.shutdown_requested() {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }

    pub async fn wait(&mut self) {
        std::future::poll_fn(|context| {
            let _ = self.poll(context);
            if self.outbound.is_empty() && !self.state.flow.shutdown_requested() {
                Poll::Pending
            } else {
                Poll::Ready(())
            }
        })
        .await;
    }

    pub async fn close(mut self) {
        self.tasks.clear();
        lock(&self.state.pending_tasks).clear();
        if self.standalone {
            let _ = session::end(&self.state).await;
        }
    }
}

async fn handle_message(state: &Arc<BidiState>, raw: &str) -> Value {
    let parsed: Value = match serde_json::from_str(raw) {
        Ok(value) => value,
        Err(err) => {
            return error_response(None, &BidiError::invalid_argument(err.to_string()));
        }
    };
    let Some(obj) = parsed.as_object() else {
        return error_response(
            None,
            &BidiError::invalid_argument("command must be a JSON object"),
        );
    };
    let Some(id) = obj.get("id").and_then(Value::as_u64) else {
        return error_response(
            None,
            &BidiError::invalid_argument("command id must be a non-negative integer"),
        );
    };
    let Some(method) = obj.get("method").and_then(Value::as_str) else {
        return error_response(
            Some(id),
            &BidiError::invalid_argument("command method must be a string"),
        );
    };
    let params = obj.get("params").cloned().unwrap_or_else(|| json!({}));
    if !params.is_object() {
        return error_response(
            Some(id),
            &BidiError::invalid_argument("command params must be an object"),
        );
    }
    // https://w3c.github.io/webdriver-bidi/#handle-an-incoming-message
    if !is_static_command(method) && !state.has_session().await {
        return error_response(Some(id), &BidiError::invalid_session_id());
    }
    match dispatch_command(state, method, &params).await {
        Ok(result) => ok_response(id, &result),
        Err(err) => error_response(Some(id), &err),
    }
}

// https://w3c.github.io/webdriver-bidi/#command-session-status
// https://w3c.github.io/webdriver-bidi/#command-session-new
fn is_static_command(method: &str) -> bool {
    matches!(method, "session.new" | "session.status")
}

async fn dispatch_command(state: &Arc<BidiState>, method: &str, params: &Value) -> BidiResult {
    match method {
        // https://w3c.github.io/webdriver-bidi/#module-session
        "session.status" => session::status(state).await,
        "session.new" => session::new(state, params).await,
        "session.end" => session::end(state).await,
        "session.subscribe" => session::subscribe(state, params).await,
        "session.unsubscribe" => session::unsubscribe(state, params).await,

        // https://w3c.github.io/webdriver-bidi/#module-browser
        "browser.close" => Ok(browser_mod::close(state)),
        "browser.createUserContext" => browser_mod::create_user_context(state, params).await,
        "browser.getUserContexts" => browser_mod::get_user_contexts(state),
        "browser.removeUserContext" => browser_mod::remove_user_context(state, params).await,
        "browser.getClientWindows" => browser_mod::get_client_windows(state).await,
        "browser.setClientWindowState" => browser_mod::set_client_window_state(state, params).await,
        "browser.setDownloadBehavior" => browser_mod::set_download_behavior(state, params),

        // https://w3c.github.io/webdriver-bidi/#module-browsingContext
        "browsingContext.create" => browsing_context::create(state, params).await,
        "browsingContext.close" => browsing_context::close(state, params).await,
        "browsingContext.getTree" => browsing_context::get_tree(state, params).await,
        "browsingContext.navigate" => browsing_context::navigate(state, params).await,
        "browsingContext.reload" => browsing_context::reload(state, params).await,
        "browsingContext.traverseHistory" => {
            browsing_context::traverse_history(state, params).await
        }
        "browsingContext.activate" => browsing_context::activate(state, params).await,
        "browsingContext.setViewport" => browsing_context::set_viewport(state, params).await,
        "browsingContext.captureScreenshot" => {
            browsing_context::capture_screenshot(state, params).await
        }
        "browsingContext.locateNodes" => browsing_context::locate_nodes(state, params).await,
        "browsingContext.handleUserPrompt" => {
            browsing_context::handle_user_prompt(state, params).await
        }
        "browsingContext.setBypassCSP" => browsing_context::set_bypass_csp(state, params).await,

        // https://w3c.github.io/webdriver-bidi/#module-script
        "script.evaluate" => script::evaluate(state, params).await,
        "script.callFunction" => script::call_function(state, params).await,
        "script.addPreloadScript" => script::add_preload_script(state, params).await,
        "script.removePreloadScript" => script::remove_preload_script(state, params).await,
        "script.disown" => script::disown(state, params).await,
        "script.getRealms" => script::get_realms(state, params).await,

        // https://w3c.github.io/webdriver-bidi/#module-network
        "network.addIntercept" => network::add_intercept(state, params).await,
        "network.removeIntercept" => network::remove_intercept(state, params),
        "network.continueRequest" => network::continue_request(state, params),
        "network.continueResponse" => network::continue_response(state, params),
        "network.continueWithAuth" => network::continue_with_auth(state, params),
        "network.provideResponse" => network::provide_response(state, params),
        "network.failRequest" => network::fail_request(state, params),
        "network.setCacheBehavior" => network::set_cache_behavior(state, params),
        "network.setExtraHeaders" => network::set_extra_headers(state, params).await,
        "network.addDataCollector" => network::add_data_collector(state, params).await,
        "network.removeDataCollector" => network::remove_data_collector(state, params).await,
        "network.disownData" => network::disown_data(state, params).await,
        "network.getData" => network::get_data(state, params).await,

        // https://w3c.github.io/permissions/#webdriver-bidi
        "permissions.setPermission" => emulation::set_permission(state, params).await,

        // https://w3c.github.io/webdriver-bidi/#module-storage
        "storage.getCookies" => storage::get_cookies(state, params).await,
        "storage.setCookie" => storage::set_cookie(state, params).await,
        "storage.deleteCookies" => storage::delete_cookies(state, params).await,

        // https://w3c.github.io/webdriver-bidi/#module-webExtension
        "webExtension.install" => web_extension::install(state, params).await,
        "webExtension.uninstall" => web_extension::uninstall(state, params),
        // https://w3c.github.io/webdriver-bidi/#protocol-modules — vendor-prefixed extension module commands
        "tinybrowser:webExtension.install" => web_extension::vendor_install(state, params).await,
        "tinybrowser:webExtension.getExtensions" => Ok(web_extension::vendor_extensions(state)),
        "tinybrowser:webExtension.triggerAction" => {
            web_extension::vendor_trigger_action(state, params).await
        }
        "tinybrowser:webExtension.actionState" => web_extension::vendor_action_state(state, params),

        // https://w3c.github.io/webdriver-bidi/#protocol-modules
        "tinybrowser:extensionTest.configure" => extension_test::configure(state, params),
        "tinybrowser:extensionTest.replyMessage" => extension_test::reply_message(state, params),
        "tinybrowser:extensionTest.sendMessage" => extension_test::send_message(state, params),

        // https://w3c.github.io/webdriver-bidi/#module-input
        "input.performActions" => input::perform_actions(state, params).await,
        "input.releaseActions" => input::release_actions(state, params).await,
        "input.setFiles" => input::set_files(state, params).await,

        // https://w3c.github.io/webdriver-bidi/#module-emulation
        "emulation.setUserAgentOverride" => emulation::set_user_agent_override(state, params).await,
        "emulation.setScriptingEnabled" => emulation::set_scripting_enabled(state, params).await,
        "emulation.setNetworkConditions" => emulation::set_network_conditions(state, params).await,
        "emulation.setTimezoneOverride" => emulation::set_timezone_override(state, params).await,
        "emulation.setLocaleOverride" => emulation::set_locale_override(state, params).await,
        "emulation.setGeolocationOverride" => {
            emulation::set_geolocation_override(state, params).await
        }
        "emulation.setForcedColorsModeThemeOverride" => {
            emulation::set_forced_colors_mode_theme_override(state, params).await
        }
        "emulation.setScreenOrientationOverride" => {
            emulation::set_screen_orientation_override(state, params).await
        }
        "emulation.setMediaFeaturesOverride" => {
            emulation::set_media_features_override(state, params).await
        }
        "emulation.setTouchOverride" => emulation::set_touch_override(state, params).await,

        other => Err(BidiError::unknown_command(format!(
            "unknown command: {other}"
        ))),
    }
}

#[derive(Clone, Copy)]
enum NavStage {
    Started,
    Committed,
    DomContentLoaded,
    Loaded,
    SameDocument,
    Failed,
}

struct NavEvent<'a> {
    method: &'a str,
    tab_id: TabId,
    frame: FrameId,
    url: &'a str,
    timestamp: u64,
    stage: NavStage,
}

async fn emit_nav_event(state: &Arc<BidiState>, ev: NavEvent<'_>) {
    let context = format_context_id(ev.tab_id, ev.frame);
    let key = (ev.tab_id, ev.frame);
    let mut ended = Vec::new();
    let (navigation, url) = {
        let mut navs = state.navigations.lock().await;
        match ev.stage {
            NavStage::Started => {
                let (id, replaced) = navs.start(key, ev.url);
                ended = replaced;
                (Some(id), ev.url.to_owned())
            }
            NavStage::Committed => {
                let (id, destroyed) = navs.commit(key);
                ended = destroyed;
                (id, ev.url.to_owned())
            }
            NavStage::DomContentLoaded => (navs.loading(key), ev.url.to_owned()),
            NavStage::Loaded => (navs.loaded(key), ev.url.to_owned()),
            NavStage::SameDocument => (Some(navs.same_document(key, ev.url)), ev.url.to_owned()),
            NavStage::Failed => {
                let (id, url) = navs.fail(key);
                (id, url.unwrap_or_else(|| ev.url.to_owned()))
            }
        }
    };
    let user_context = state.user_context_of(ev.tab_id);
    emit_navigation_ended(state, ev.tab_id, user_context.as_ref(), ended, ev.timestamp).await;
    state
        .emit_with_user_context(
            ev.method,
            Some(ev.tab_id),
            json!({
                "context": context,
                "navigation": navigation,
                "timestamp": ev.timestamp,
                "url": url,
            }),
        )
        .await;
}

// https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-child-navigable
async fn forward_frame_detached(
    state: &Arc<BidiState>,
    tab_id: TabId,
    tab: &browser::TabHandle,
    frame: FrameId,
    parent: FrameId,
    url: String,
    descendants: &[FrameInfo],
) {
    end_navigations(
        state,
        tab_id,
        Some(tab.user_context()),
        |key| key == (tab_id, frame),
        now_millis(),
    )
    .await;
    realm::on_frame_detached(state, tab, frame).await;
    emit_frame_lifecycle(
        state,
        FrameLifecycle {
            method: "browsingContext.contextDestroyed",
            tab_id,
            frame,
            parent,
            url: &url,
            user_context: tab.user_context().as_str(),
            descendants: Some(descendants),
        },
    )
    .await;
}

// https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-child-navigable
async fn end_navigations(
    state: &BidiState,
    tab_id: TabId,
    user_context: Option<&UserContextId>,
    matches: impl FnMut((TabId, FrameId)) -> bool,
    timestamp: u64,
) {
    let ended = state.navigations.lock().await.discard_where(matches);
    emit_navigation_ended(state, tab_id, user_context, ended, timestamp).await;
}

// https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationAborted
// https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationFailed
pub(crate) async fn emit_navigation_ended(
    state: &BidiState,
    tab_id: TabId,
    user_context: Option<&UserContextId>,
    ended: Vec<EndedNavigation>,
    timestamp: u64,
) {
    for nav in ended {
        let method = match nav.outcome {
            NavigationOutcome::Aborted => "browsingContext.navigationAborted",
            NavigationOutcome::Failed => "browsingContext.navigationFailed",
        };
        state
            .emit_with_context(
                method,
                Some(tab_id),
                user_context,
                json!({
                    "context": format_context_id(tab_id, nav.frame),
                    "navigation": nav.id,
                    "timestamp": timestamp,
                    "url": nav.url,
                    "userContext": user_context.map_or(Value::Null, |uc| json!(uc.as_str())),
                }),
            )
            .await;
    }
}

// https://w3c.github.io/webdriver-bidi/#event-script-message
async fn forward_channel_binding(
    state: &Arc<BidiState>,
    tab: &browser::TabHandle,
    frame: FrameId,
    payload: &str,
) {
    let Ok(val) = serde_json::from_str::<Value>(payload) else {
        return;
    };
    let tab_id = tab.id();
    let channel = val
        .get("channel")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let data = val
        .get("data")
        .cloned()
        .unwrap_or(json!({"type": "undefined"}));
    let realm = channel_realm(state, tab, frame, &val).await;
    state
        .emit(
            "script.message",
            Some(tab_id),
            json!({
                "channel": channel,
                "data": data,
                "source": {
                    "realm": realm,
                    "context": format_context_id(tab_id, frame),
                    "userContext": tab.user_context().as_str(),
                }
            }),
        )
        .await;
}

// https://w3c.github.io/webdriver-bidi/#event-script-message — the payload is a claim, so a realm is named only when this document owns it or a preload script registered its sandbox.
async fn channel_realm(
    state: &Arc<BidiState>,
    tab: &browser::TabHandle,
    frame: FrameId,
    payload: &Value,
) -> String {
    let claimed = payload.get("realm").and_then(Value::as_str);
    let sandbox = registered_preload_sandbox(state, tab, payload).await;
    let (realm, created) = {
        let mut realms = state.realms.lock().await;
        if let Some(realm) = claimed.filter(|realm| realms.owns(tab.id(), frame, realm)) {
            return realm.to_owned();
        }
        match sandbox.as_deref() {
            Some(name) => realms.sandbox(tab.id(), frame, name),
            None => realms.window(tab.id(), frame),
        }
    };
    if created {
        realm::emit_created(state, tab, frame, &realm, sandbox.as_deref()).await;
    }
    realm
}

// https://w3c.github.io/webdriver-bidi/#run-webdriver-bidi-preload-scripts — a preload script's channel runs before the browser side has named its realm.
async fn registered_preload_sandbox(
    state: &Arc<BidiState>,
    tab: &browser::TabHandle,
    payload: &Value,
) -> Option<String> {
    let claimed = payload.get("preloadSandbox").and_then(Value::as_str);
    let sid = state.session_id().await?;
    let guard = state.sessions.lock().await;
    let session = guard.open.get(&sid)?;
    script::registered_sandbox(
        &session.preload_scripts,
        claimed,
        tab.id(),
        tab.user_context(),
    )
}

struct FrameLifecycle<'a> {
    method: &'a str,
    tab_id: TabId,
    frame: FrameId,
    parent: FrameId,
    url: &'a str,
    user_context: &'a str,
    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-contextDestroyed — Some for a destroyed frame holds its destroyed descendants.
    descendants: Option<&'a [FrameInfo]>,
}

// https://w3c.github.io/webdriver-bidi/#get-the-navigable-info
async fn emit_frame_lifecycle(state: &Arc<BidiState>, info: FrameLifecycle<'_>) {
    let root = FrameInfo {
        id: info.frame,
        parent: Some(info.parent),
        url: info.url.to_owned(),
        document_id: String::new(),
        name: None,
        content_scripts: Vec::new(),
    };
    // https://w3c.github.io/webdriver-bidi/#get-the-navigable-info — contextCreated uses max depth 0, contextDestroyed uses no max depth.
    let (descendants, max_depth) = match info.descendants {
        Some(descendants) => (descendants, None),
        None => (&[][..], Some(0)),
    };
    let payload = browsing_context::navigable_info(
        info.tab_id,
        info.user_context,
        None,
        &root,
        descendants,
        max_depth,
        0,
    );
    state.emit(info.method, Some(info.tab_id), payload).await;
}

// https://w3c.github.io/webdriver-bidi/#event-browsingContext-historyUpdated
async fn emit_history_updated(
    state: &Arc<BidiState>,
    tab_id: TabId,
    frame: FrameId,
    url: &str,
    ts: u64,
) {
    state
        .emit_with_user_context(
            "browsingContext.historyUpdated",
            Some(tab_id),
            json!({
                "context": format_context_id(tab_id, frame),
                "timestamp": ts,
                "url": url,
            }),
        )
        .await;
}

async fn forward_nav_tab_event(
    state: &Arc<BidiState>,
    tab_id: TabId,
    tab: &browser::TabHandle,
    event: TabEvent,
    ts: u64,
) {
    let (method, frame, url, nav_stage) = match event {
        TabEvent::NavigationBegan { frame, url } => (
            "browsingContext.navigationStarted",
            frame,
            url,
            NavStage::Started,
        ),
        TabEvent::Navigated => (
            "browsingContext.navigationCommitted",
            FrameId::MAIN,
            tab.document_url(FrameId::MAIN).await.unwrap_or_default(),
            NavStage::Committed,
        ),
        TabEvent::SameDocumentNavigation {
            frame,
            url,
            kind: SameDocumentKind::Fragment,
        } => (
            "browsingContext.fragmentNavigated",
            frame,
            url,
            NavStage::SameDocument,
        ),
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#update-document-for-history-step-application — HTML does not send historyUpdated for a same-document traversal, but WPT history_updated.py::test_history_back_forward, Chrome, and Firefox do.
        TabEvent::SameDocumentNavigation {
            frame,
            url,
            kind: SameDocumentKind::HistoryUpdate | SameDocumentKind::Traversal,
        } => return emit_history_updated(state, tab_id, frame, &url, ts).await,
        TabEvent::DomContentLoaded => (
            "browsingContext.domContentLoaded",
            FrameId::MAIN,
            tab.document_url(FrameId::MAIN).await.unwrap_or_default(),
            NavStage::DomContentLoaded,
        ),
        TabEvent::Load => (
            "browsingContext.load",
            FrameId::MAIN,
            tab.document_url(FrameId::MAIN).await.unwrap_or_default(),
            NavStage::Loaded,
        ),
        TabEvent::NavigationFailed(_) => (
            "browsingContext.navigationFailed",
            FrameId::MAIN,
            tab.document_url(FrameId::MAIN).await.unwrap_or_default(),
            NavStage::Failed,
        ),
        TabEvent::FrameNavigated { frame, url, .. } => (
            "browsingContext.navigationCommitted",
            frame,
            url,
            NavStage::Committed,
        ),
        TabEvent::FrameDomContentLoaded { frame, url } => (
            "browsingContext.domContentLoaded",
            frame,
            url,
            NavStage::DomContentLoaded,
        ),
        TabEvent::FrameLoad { frame, url } => {
            ("browsingContext.load", frame, url, NavStage::Loaded)
        }
        TabEvent::FrameAttached { .. }
        | TabEvent::FrameDetached { .. }
        | TabEvent::Console { .. }
        | TabEvent::ExceptionThrown { .. }
        | TabEvent::Binding { .. }
        | TabEvent::NavigationRequested { .. }
        | TabEvent::FileDialogOpened { .. }
        | TabEvent::WorkerStarted { .. }
        | TabEvent::WorkerOwnerAdded { .. }
        | TabEvent::WorkerStopped { .. }
        | TabEvent::NavigationResponded { .. }
        | TabEvent::NavigationStarted { .. }
        | TabEvent::HistoryUpdated { .. }
        | TabEvent::HistoryTraversal { .. }
        | TabEvent::LoadStopped
        | TabEvent::Timer(_)
        | TabEvent::Fetch { .. }
        | TabEvent::FetchFailed
        | TabEvent::ScriptFailed
        | TabEvent::ContentScriptWorld { .. }
        | TabEvent::WindowOpened(_)
        | TabEvent::DocumentOpened
        | TabEvent::ScreencastFrame(_)
        | TabEvent::Crashed => return,
    };
    emit_nav_event(
        state,
        NavEvent {
            method,
            tab_id,
            frame,
            url: &url,
            timestamp: ts,
            stage: nav_stage,
        },
    )
    .await;
}

fn enqueue_log(log_tx: &mpsc::UnboundedSender<log::LogJob>, job: log::LogJob) {
    let _ = log_tx.send(job);
}

async fn forward_tab_event(
    state: &Arc<BidiState>,
    tab_id: TabId,
    tab: &browser::TabHandle,
    event: TabEvent,
    log_tx: &mpsc::UnboundedSender<log::LogJob>,
) {
    let ts = now_millis();
    match event {
        event @ (TabEvent::NavigationBegan { .. }
        | TabEvent::Navigated
        | TabEvent::SameDocumentNavigation { .. }
        | TabEvent::DomContentLoaded
        | TabEvent::Load
        | TabEvent::NavigationFailed(_)
        | TabEvent::FrameNavigated { .. }
        | TabEvent::FrameDomContentLoaded { .. }
        | TabEvent::FrameLoad { .. }) => {
            if let TabEvent::Navigated = event {
                realm::on_document_committed(state, tab, FrameId::MAIN).await;
            } else if let TabEvent::FrameNavigated { frame, .. } = event {
                realm::on_document_committed(state, tab, frame).await;
            }
            forward_nav_tab_event(state, tab_id, tab, event, ts).await;
        }
        TabEvent::FrameAttached { frame, parent, url } => {
            emit_frame_lifecycle(
                state,
                FrameLifecycle {
                    method: "browsingContext.contextCreated",
                    tab_id,
                    frame,
                    parent,
                    url: &url,
                    user_context: tab.user_context().as_str(),
                    descendants: None,
                },
            )
            .await;
            realm::on_frame_attached(state, tab, frame).await;
        }
        TabEvent::FrameDetached {
            frame,
            parent,
            url,
            descendants,
        } => {
            forward_frame_detached(state, tab_id, tab, frame, parent, url, &descendants).await;
        }
        event @ TabEvent::Console { .. } => enqueue_log(log_tx, log::LogJob::console(event, ts)),
        event @ TabEvent::ExceptionThrown { .. } => {
            enqueue_log(log_tx, log::LogJob::exception(event, ts));
        }
        TabEvent::Binding {
            frame,
            name,
            payload,
        } if name == BIDI_CHANNEL_BINDING => {
            forward_channel_binding(state, tab, frame, &payload).await;
        }
        // https://w3c.github.io/webdriver-bidi/#event-input-fileDialogOpened
        TabEvent::FileDialogOpened {
            frame,
            picker,
            multiple,
        } => queue_file_dialog_opened(
            state,
            tab,
            input::FileDialog {
                tab_id,
                frame,
                picker,
                multiple,
            },
        ),
        TabEvent::WorkerStarted { frame, start } => {
            realm::on_worker_started(state, tab, frame, start).await;
        }
        TabEvent::WorkerOwnerAdded { worker, owner, .. } => {
            realm::on_worker_owner_added(state, tab, worker, owner).await;
        }
        TabEvent::WorkerStopped { worker, .. } => {
            realm::on_worker_stopped(state, tab, worker).await;
        }
        // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds
        TabEvent::ContentScriptWorld { frame, name, .. } => {
            realm::on_content_script_world(state, tab, frame, &name).await;
        }
        TabEvent::NavigationRequested { .. }
        | TabEvent::NavigationResponded { .. }
        | TabEvent::NavigationStarted { .. }
        | TabEvent::HistoryUpdated { .. }
        | TabEvent::HistoryTraversal { .. }
        | TabEvent::LoadStopped
        | TabEvent::Timer(_)
        | TabEvent::Fetch { .. }
        | TabEvent::FetchFailed
        | TabEvent::ScriptFailed
        | TabEvent::WindowOpened(_)
        | TabEvent::DocumentOpened
        | TabEvent::ScreencastFrame(_)
        | TabEvent::Crashed
        | TabEvent::Binding { .. } => {}
    }
}

// https://w3c.github.io/webdriver-bidi/#event-input-fileDialogOpened
fn queue_file_dialog_opened(
    state: &Arc<BidiState>,
    tab: &browser::TabHandle,
    dialog: input::FileDialog,
) {
    let task_state = Arc::clone(state);
    let tab = tab.clone();
    lock(&state.pending_tasks).push(Box::pin(async move {
        input::emit_file_dialog_opened(&task_state, &tab, dialog).await;
    }));
}

// https://fetch.spec.whatwg.org/#concept-request-destination
fn request_destination(resource_type: &str, frame: FrameId) -> &'static str {
    match resource_type {
        "Document" if frame == FrameId::MAIN => "document",
        "Document" => "iframe",
        "Script" => "script",
        "Stylesheet" => "style",
        "Image" => "image",
        "Font" => "font",
        "Fetch" | "Ping" => "empty",
        _ => "other",
    }
}

#[derive(Clone, Copy)]
struct RequestData<'a> {
    request_id: NetworkRequestId,
    url: &'a str,
    method: &'a str,
    headers: &'a [(String, String)],
    resource_type: &'a str,
    initiator_type: Option<browser::RequestInitiator>,
    body_size: Option<u64>,
    frame: FrameId,
    timestamp_ms: u64,
    cookies: &'a [browser::Cookie],
}

// https://w3c.github.io/webdriver-bidi/#get-the-request-data
fn bidi_request_data(data: RequestData<'_>) -> Value {
    json!({
        "request": data.request_id.to_string(),
        "url": data.url,
        "method": data.method,
        "headers": headers_to_bidi(data.headers),
        "cookies": data.cookies.iter().map(storage::bidi_cookie_json).collect::<Vec<_>>(),
        "headersSize": headers_byte_size(data.headers),
        "bodySize": data.body_size,
        "destination": request_destination(data.resource_type, data.frame),
        "initiatorType": data.initiator_type.map(browser::RequestInitiator::as_str),
        "timings": empty_timings(data.timestamp_ms),
    })
}

fn attach_intercepts(params: &mut Value, intercepts: &[browser::InterceptId]) {
    if !intercepts.is_empty()
        && let Some(obj) = params.as_object_mut()
    {
        obj.insert(
            "intercepts".into(),
            json!(
                intercepts
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
            ),
        );
    }
}

// https://w3c.github.io/webdriver-bidi/#type-network-BaseParameters
async fn nav_value(
    state: &BidiState,
    is_navigation: bool,
    tab: Option<TabId>,
    frame: FrameId,
) -> Value {
    let Some(tab) = tab.filter(|_| is_navigation) else {
        return Value::Null;
    };
    state
        .navigations
        .lock()
        .await
        .for_request((tab, frame))
        .map_or(Value::Null, Value::String)
}

fn bidi_response_data(
    url: &str,
    status: u16,
    status_text: &str,
    from_cache: bool,
    headers: &[(String, String)],
    mime_type: &str,
    body_len: usize,
) -> Value {
    let mut data = json!({
        "url": url,
        "protocol": "http/1.1",
        "status": status,
        "statusText": status_text,
        "fromCache": from_cache,
        "headers": headers_to_bidi(headers),
        "mimeType": mime_type,
        "bytesReceived": body_len,
        "headersSize": headers_byte_size(headers),
        "bodySize": body_len,
        "content": { "size": body_len },
    });
    // https://w3c.github.io/webdriver-bidi/#get-the-response-data
    if let Some(challenges) = browser::extract_auth_challenges(status, headers)
        && let Some(obj) = data.as_object_mut()
    {
        let list: Vec<Value> = challenges
            .into_iter()
            .map(|c| json!({ "scheme": c.scheme, "realm": c.realm }))
            .collect();
        obj.insert("authChallenges".into(), Value::Array(list));
    }
    data
}

async fn forward_before_request_sent(state: &Arc<BidiState>, event: NetworkEvent) {
    let NetworkEvent::BeforeRequestSent {
        request_id,
        tab,
        frame,
        is_navigation,
        url,
        method,
        headers,
        request_cookies,
        resource_type,
        initiator_type,
        body_size,
        timestamp_ms,
        is_blocked,
        intercepts,
        ..
    } = event
    else {
        return;
    };
    let mut params = json!({
        "context": tab.map(|t| format_context_id(t, frame)),
        "isBlocked": is_blocked,
        "navigation": nav_value(state, is_navigation, tab, frame).await,
        "redirectCount": 0,
        "request": bidi_request_data(RequestData {
            request_id,
            url: &url,
            method: &method,
            headers: &headers,
            resource_type: &resource_type,
            initiator_type,
            body_size,
            frame,
            timestamp_ms,
            cookies: &request_cookies,
        }),
        "timestamp": timestamp_ms,
        "initiator": { "type": "other" },
    });
    attach_intercepts(&mut params, &intercepts);
    state
        .emit_with_user_context("network.beforeRequestSent", tab, params)
        .await;
}

// https://w3c.github.io/webdriver-bidi/#event-network-authRequired
async fn forward_auth_required(state: &Arc<BidiState>, event: NetworkEvent) {
    let NetworkEvent::AuthRequired {
        request_id,
        tab,
        frame,
        is_navigation,
        url,
        method,
        request_headers,
        request_cookies,
        resource_type,
        initiator_type,
        body_size,
        status,
        status_text,
        headers,
        mime_type,
        timestamp_ms,
        is_blocked,
        intercepts,
        ..
    } = event
    else {
        return;
    };
    let mut params = json!({
        "context": tab.map(|t| format_context_id(t, frame)),
        "isBlocked": is_blocked,
        "navigation": nav_value(state, is_navigation, tab, frame).await,
        "redirectCount": 0,
        "request": bidi_request_data(RequestData {
            request_id,
            url: &url,
            method: &method,
            headers: &request_headers,
            resource_type: &resource_type,
            initiator_type,
            body_size,
            frame,
            timestamp_ms,
            cookies: &request_cookies,
        }),
        "response": bidi_response_data(&url, status, &status_text, false, &headers, &mime_type, 0),
        "timestamp": timestamp_ms,
    });
    attach_intercepts(&mut params, &intercepts);
    state.emit("network.authRequired", tab, params).await;
}

async fn forward_network_event(state: &Arc<BidiState>, event: NetworkEvent) {
    match event {
        event @ NetworkEvent::BeforeRequestSent { .. } => {
            forward_before_request_sent(state, event).await;
        }
        event @ NetworkEvent::ResponseStarted { .. } => {
            forward_response_started(state, event).await;
        }
        event @ NetworkEvent::AuthRequired { .. } => {
            forward_auth_required(state, event).await;
        }
        event @ NetworkEvent::ResponseCompleted { .. } => {
            forward_response_completed(state, event).await;
        }
        event @ NetworkEvent::FetchError { .. } => {
            forward_fetch_error(state, event).await;
        }
    }
}

async fn forward_response_started(state: &Arc<BidiState>, event: NetworkEvent) {
    let NetworkEvent::ResponseStarted {
        request_id,
        tab,
        frame,
        is_navigation,
        url,
        method,
        request_headers,
        request_cookies,
        resource_type,
        initiator_type,
        body_size,
        status,
        status_text,
        headers,
        mime_type,
        from_cache,
        timestamp_ms,
        is_blocked,
        intercepts,
        ..
    } = event
    else {
        return;
    };
    let mut params = json!({
        "context": tab.map(|t| format_context_id(t, frame)),
        "isBlocked": is_blocked,
        "navigation": nav_value(state, is_navigation, tab, frame).await,
        "redirectCount": 0,
        "request": bidi_request_data(RequestData {
            request_id,
            url: &url,
            method: &method,
            headers: &request_headers,
            resource_type: &resource_type,
            initiator_type,
            body_size,
            frame,
            timestamp_ms,
            cookies: &request_cookies,
        }),
        "response": bidi_response_data(&url, status, &status_text, from_cache, &headers, &mime_type, 0),
        "timestamp": timestamp_ms,
    });
    attach_intercepts(&mut params, &intercepts);
    state
        .emit_with_user_context("network.responseStarted", tab, params)
        .await;
}

async fn forward_response_completed(state: &Arc<BidiState>, event: NetworkEvent) {
    let NetworkEvent::ResponseCompleted {
        request_id,
        tab,
        frame,
        is_navigation,
        url,
        method,
        request_headers,
        request_cookies,
        resource_type,
        initiator_type,
        body_size,
        status,
        status_text,
        headers,
        mime_type,
        from_cache,
        encoded_data_length,
        timestamp_ms,
        ..
    } = event
    else {
        return;
    };
    let params = json!({
        "context": tab.map(|t| format_context_id(t, frame)),
        "isBlocked": false,
        "navigation": nav_value(state, is_navigation, tab, frame).await,
        "redirectCount": 0,
        "request": bidi_request_data(RequestData {
            request_id,
            url: &url,
            method: &method,
            headers: &request_headers,
            resource_type: &resource_type,
            initiator_type,
            body_size,
            frame,
            timestamp_ms,
            cookies: &request_cookies,
        }),
        "response": bidi_response_data(&url, status, &status_text, from_cache, &headers, &mime_type, encoded_data_length),
        "timestamp": timestamp_ms,
    });
    state
        .emit_with_user_context("network.responseCompleted", tab, params)
        .await;
}

async fn forward_fetch_error(state: &Arc<BidiState>, event: NetworkEvent) {
    let NetworkEvent::FetchError {
        request_id,
        tab,
        frame,
        is_navigation,
        url,
        method,
        request_headers,
        request_cookies,
        resource_type,
        initiator_type,
        body_size,
        error_text,
        timestamp_ms,
        ..
    } = event
    else {
        return;
    };
    let params = json!({
        "context": tab.map(|t| format_context_id(t, frame)),
        "isBlocked": false,
        "navigation": nav_value(state, is_navigation, tab, frame).await,
        "redirectCount": 0,
        "request": bidi_request_data(RequestData {
            request_id,
            url: &url,
            method: &method,
            headers: &request_headers,
            resource_type: &resource_type,
            initiator_type,
            body_size,
            frame,
            timestamp_ms,
            cookies: &request_cookies,
        }),
        "timestamp": timestamp_ms,
        "errorText": error_text,
    });
    state
        .emit_with_user_context("network.fetchError", tab, params)
        .await;
}

async fn forward_prompt_event(state: &Arc<BidiState>, event: PromptEvent) {
    match event {
        PromptEvent::Opened { info, handler, .. } => {
            let mut params = json!({
                "context": format_context_id(info.tab, info.frame),
                "handler": handler.as_bidi_str(),
                "message": info.message,
                "type": info.kind.as_str(),
            });
            if let Some(default_val) = info.default_value
                && let Some(obj) = params.as_object_mut()
            {
                obj.insert("defaultValue".into(), json!(default_val));
            }
            state
                .emit_with_user_context("browsingContext.userPromptOpened", Some(info.tab), params)
                .await;
        }
        PromptEvent::Closed {
            tab,
            frame,
            kind,
            accepted,
            user_text,
        } => {
            let mut params = json!({
                "context": format_context_id(tab, frame),
                "accepted": accepted,
                "type": kind.as_str(),
            });
            if let Some(text) = user_text
                && let Some(obj) = params.as_object_mut()
            {
                obj.insert("userText".into(), json!(text));
            }
            state
                .emit_with_user_context("browsingContext.userPromptClosed", Some(tab), params)
                .await;
        }
    }
}

fn headers_to_bidi(headers: &[(String, String)]) -> Vec<Value> {
    headers
        .iter()
        .map(|(name, value)| {
            json!({
                "name": name,
                "value": {
                    "type": "string",
                    "value": value,
                }
            })
        })
        .collect()
}

fn headers_byte_size(headers: &[(String, String)]) -> usize {
    headers.iter().map(|(k, v)| k.len() + v.len() + 4).sum()
}

fn empty_timings(timestamp_ms: u64) -> Value {
    json!({
        "timeOrigin": timestamp_ms,
        "requestTime": 0,
        "redirectStart": 0,
        "redirectEnd": 0,
        "fetchStart": 0,
        "dnsStart": 0,
        "dnsEnd": 0,
        "connectStart": 0,
        "connectEnd": 0,
        "tlsStart": 0,
        "requestStart": 0,
        "responseStart": 0,
        "responseEnd": 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "https://example.test/a";
    const B: &str = "https://example.test/b";

    // https://w3c.github.io/webdriver-bidi/#command-session-unsubscribe
    #[test]
    fn removed_subscriptions_report_chromiums_invalid_argument() {
        let mut subscriptions = SubscriptionSet::default();
        let events = [String::from("log.entryAdded")];
        subscriptions.subscribe(String::from("s1"), &events, None, None);
        assert!(
            subscriptions
                .unsubscribe_by_ids(&[String::from("s1")])
                .is_ok()
        );
        for error in [
            subscriptions.unsubscribe_by_ids(&[String::from("s1")]),
            subscriptions.unsubscribe_by_events(&events, None),
            subscriptions.unsubscribe_by_events(&events, Some(&[TabId::new(1)])),
        ] {
            let error = error.expect_err("nothing is subscribed");
            assert_eq!(error.code, "invalid argument");
            assert_eq!(error.message, NO_SUBSCRIPTION);
        }
    }

    fn key(tab: u64) -> (TabId, FrameId) {
        (TabId::new(tab), FrameId::MAIN)
    }

    fn request(navs: &mut Navigations, tab: u64) -> String {
        navs.request(TabId::new(tab), FrameId::MAIN, A, false).0
    }

    #[test]
    fn start_reuses_the_request_id_for_the_same_frame() {
        let mut navs = Navigations::default();
        let requested = request(&mut navs, 1);
        assert_eq!(navs.start(key(1), A).0, requested);
    }

    #[test]
    fn start_ignores_a_request_recorded_for_another_tab() {
        let mut navs = Navigations::default();
        let requested = request(&mut navs, 1);
        let started = navs.start(key(2), B).0;
        assert_ne!(started, requested);
        assert_eq!(navs.same_document(key(1), A), requested);
    }

    #[test]
    fn start_ignores_a_request_recorded_for_another_frame() {
        let mut navs = Navigations::default();
        let other = (TabId::new(1), FrameId::new(1));
        let requested = navs.request(other.0, other.1, A, false).0;
        let started = navs.start(key(1), B).0;
        assert_ne!(started, requested);
        assert_eq!(navs.same_document(other, A), requested);
    }

    #[test]
    fn commit_moves_the_started_navigation_into_the_loading_document() {
        let mut navs = Navigations::default();
        let id = navs.start(key(1), A).0;
        assert_eq!(navs.commit(key(1)).0, Some(id.clone()));
        assert_eq!(navs.loading(key(1)), Some(id.clone()));
        assert_eq!(navs.loaded(key(1)), Some(id));
        assert_eq!(navs.loading(key(1)), None);
    }

    #[test]
    fn commit_without_a_started_navigation_clears_a_stale_loading_id() {
        let mut navs = Navigations::default();
        let id = navs.start(key(1), A).0;
        assert_eq!(navs.commit(key(1)).0, Some(id));
        assert_eq!(navs.commit(key(1)).0, None);
        assert_eq!(navs.loading(key(1)), None);
    }

    #[test]
    fn same_document_claims_the_requested_id_once() {
        let mut navs = Navigations::default();
        let requested = request(&mut navs, 1);
        assert_eq!(navs.same_document(key(1), A), requested);
        assert_ne!(navs.same_document(key(1), A), requested);
    }

    #[test]
    fn fail_reports_the_started_url_before_the_requested_id() {
        let mut navs = Navigations::default();
        let id = navs.start(key(1), A).0;
        assert_eq!(navs.fail(key(1)), (Some(id), Some(A.to_owned())));
        let requested = request(&mut navs, 1);
        assert_eq!(navs.fail(key(1)), (Some(requested), None));
        assert!(!navs.requested.contains_key(&key(1)));
        assert_eq!(navs.fail(key(1)), (None, None));
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#navigate-ua-inline
    #[test]
    fn an_error_page_commit_reuses_the_failed_navigation_id() {
        let key = (TabId::new(1), FrameId::MAIN);
        let mut navs = Navigations::default();
        let (id, mut rx) = navs.request(key.0, key.1, A, true);
        assert_eq!(navs.start(key, A).0, id);
        assert_eq!(navs.fail(key), (Some(id.clone()), Some(A.to_owned())));
        assert_eq!(rx.try_recv(), Ok(NavigationEnd::Failed));
        assert_eq!(navs.commit(key).0, Some(id.clone()));
        assert_eq!(navs.loading(key), Some(id));
        assert!(!navs.failed.contains_key(&key));
    }

    // https://w3c.github.io/webdriver-bidi/#await-a-navigation
    #[test]
    fn a_committed_navigation_ends_an_await_commit_waiter() {
        let key = (TabId::new(1), FrameId::MAIN);
        let mut navs = Navigations::default();
        let (id, mut rx) = navs.request(key.0, key.1, A, true);
        assert_eq!(navs.start(key, A).0, id);
        navs.commit(key);
        assert_eq!(
            rx.try_recv(),
            Ok(NavigationEnd::Committed { url: A.to_owned() })
        );
    }

    // https://w3c.github.io/webdriver-bidi/#await-a-navigation
    #[test]
    fn a_waiter_for_load_does_not_end_at_commit() {
        let key = (TabId::new(1), FrameId::MAIN);
        let mut navs = Navigations::default();
        let (id, mut rx) = navs.request(key.0, key.1, A, false);
        assert_eq!(navs.start(key, A).0, id);
        navs.commit(key);
        assert!(rx.try_recv().is_err());
        assert_eq!(navs.loaded(key), Some(id));
        assert!(rx.try_recv().is_err());
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-fragmentNavigated
    #[test]
    fn a_same_document_navigation_ends_an_await_commit_waiter() {
        let key = (TabId::new(1), FrameId::MAIN);
        let mut navs = Navigations::default();
        let (id, mut rx) = navs.request(key.0, key.1, B, true);
        assert_eq!(navs.same_document(key, B), id);
        assert_eq!(
            rx.try_recv(),
            Ok(NavigationEnd::Committed { url: B.to_owned() })
        );
    }

    #[test]
    fn request_does_not_replace_the_loading_document_id() {
        let mut navs = Navigations::default();
        let loading = navs.start(key(1), A).0;
        assert_eq!(navs.commit(key(1)).0, Some(loading.clone()));
        let requested = request(&mut navs, 1);
        assert_eq!(navs.loading(key(1)), Some(loading.clone()));
        assert_eq!(navs.for_request(key(1)), Some(requested));
        let next = navs.start(key(1), B).0;
        assert_eq!(navs.commit(key(1)).0, Some(next.clone()));
        assert_eq!(navs.loading(key(1)), Some(next));
        assert_ne!(navs.loading(key(1)), Some(loading));
    }

    #[test]
    fn for_request_prefers_started_then_requested_then_loading() {
        let mut navs = Navigations::default();
        let loading = navs.start(key(1), A).0;
        assert_eq!(navs.for_request(key(1)), Some(loading.clone()));
        assert_eq!(navs.commit(key(1)).0, Some(loading.clone()));
        assert_eq!(navs.for_request(key(1)), Some(loading));
        let requested = request(&mut navs, 1);
        assert_eq!(navs.for_request(key(1)), Some(requested));
        let started = navs.start(key(1), B).0;
        assert_eq!(navs.for_request(key(1)), Some(started));
    }

    #[test]
    fn navigation_replaced_before_commit_fails() {
        let key = (TabId::new(1), FrameId::MAIN);
        let mut navs = Navigations::default();
        let (first, mut first_rx) = navs.request(key.0, key.1, A, false);
        let (started, ended) = navs.start(key, A);
        assert_eq!(started, first);
        assert!(ended.is_empty());
        let (second, _second_rx) = navs.request(key.0, key.1, B, false);
        let (started, ended) = navs.start(key, B);
        assert_eq!(started, second);
        assert_eq!(ended.len(), 1);
        assert_eq!(ended[0].id, first);
        assert_eq!(ended[0].url, A);
        assert_eq!(ended[0].outcome, NavigationOutcome::Failed);
        assert_eq!(first_rx.try_recv(), Ok(NavigationEnd::Failed));
    }

    #[test]
    fn a_second_start_for_the_same_url_is_a_new_navigation() {
        let key = (TabId::new(1), FrameId::MAIN);
        let mut navs = Navigations::default();
        let (first, ended) = navs.start(key, A);
        assert!(ended.is_empty());
        let (second, ended) = navs.start(key, A);
        assert_ne!(second, first);
        assert_eq!(ended[0].id, first);
        assert_eq!(ended[0].outcome, NavigationOutcome::Failed);
    }

    #[test]
    fn a_page_navigation_does_not_take_a_queued_command() {
        let key = (TabId::new(1), FrameId::MAIN);
        let mut navs = Navigations::default();
        let (requested, _rx) = navs.request(key.0, key.1, B, false);
        let (page, ended) = navs.start(key, A);
        assert_ne!(page, requested);
        assert!(ended.is_empty());
        let (started, ended) = navs.start(key, B);
        assert_eq!(started, requested);
        assert_eq!(ended[0].id, page);
    }

    #[test]
    fn late_start_event_keeps_its_own_id() {
        let key = (TabId::new(1), FrameId::MAIN);
        let mut navs = Navigations::default();
        let (first, _) = navs.request(key.0, key.1, A, false);
        let (second, _) = navs.request(key.0, key.1, B, false);
        assert_eq!(navs.start(key, A).0, first);
        let (started, ended) = navs.start(key, B);
        assert_eq!(started, second);
        assert_eq!(ended[0].id, first);
    }

    #[test]
    fn navigation_from_a_loading_document_aborts_it() {
        let key = (TabId::new(1), FrameId::MAIN);
        let mut navs = Navigations::default();
        let (first, mut first_rx) = navs.request(key.0, key.1, A, false);
        navs.start(key, A);
        assert_eq!(navs.commit(key).0, Some(first.clone()));
        let (_, ended) = navs.start(key, B);
        assert_eq!(ended[0].id, first);
        assert_eq!(ended[0].outcome, NavigationOutcome::Aborted);
        assert_eq!(
            first_rx.try_recv(),
            Ok(NavigationEnd::Aborted { url: A.to_owned() })
        );
        assert_eq!(navs.loaded(key), None);
    }

    #[test]
    fn top_level_commit_ends_child_navigations() {
        let tab = TabId::new(1);
        let child = (tab, FrameId::new(3));
        let main = (tab, FrameId::MAIN);
        let mut navs = Navigations::default();
        let (child_nav, mut child_rx) = navs.request(tab, child.1, B, false);
        navs.start(child, B);
        navs.start(main, A);
        let (_, ended) = navs.commit(main);
        assert_eq!(ended.len(), 1);
        assert_eq!(ended[0].id, child_nav);
        assert_eq!(ended[0].frame, child.1);
        assert_eq!(child_rx.try_recv(), Ok(NavigationEnd::Failed));
    }

    #[test]
    fn closing_a_tab_ends_requested_navigations() {
        let tab = TabId::new(4);
        let mut navs = Navigations::default();
        let (id, _) = navs.request(tab, FrameId::MAIN, A, false);
        let ended = navs.discard_where(|(closed, _)| closed == tab);
        assert_eq!(ended.len(), 1);
        assert_eq!(ended[0].id, id);
        assert!(navs.discard_where(|_| true).is_empty());
    }

    // https://w3c.github.io/webdriver-bidi/#event-network-responseCompleted
    #[test]
    fn request_data_reports_the_cookies_the_request_sent() {
        let cookie = browser::Cookie {
            name: String::new(),
            value: "nameless".to_owned(),
            expiry: None,
            domain: browser::CookieDomain::from_attribute("example.test").expect("domain"),
            path: "/".to_owned(),
            created: std::time::SystemTime::UNIX_EPOCH,
            last_access: std::time::SystemTime::UNIX_EPOCH,
            secure: false,
            http_only: false,
            same_site: browser::SameSite::Default,
            partition_key: None,
        };
        let data = super::bidi_request_data(super::RequestData {
            request_id: browser::NetworkRequestId::new(1),
            url: "https://example.test/",
            method: "GET",
            headers: &[],
            resource_type: "Fetch",
            initiator_type: None,
            body_size: None,
            frame: FrameId::MAIN,
            timestamp_ms: 0,
            cookies: &[cookie],
        });
        assert_eq!(data["cookies"][0]["name"], "");
        assert_eq!(data["cookies"][0]["value"]["value"], "nameless");
        assert_eq!(
            data["bodySize"],
            serde_json::Value::Null,
            "a request without a body reports no body size"
        );
    }

    // https://w3c.github.io/webdriver-bidi/#get-the-request-data
    #[test]
    fn request_data_names_the_fetch_destination() {
        let destination = super::request_destination;
        assert_eq!(
            destination("Document", FrameId::MAIN),
            "document",
            "a top-level navigation is a document request"
        );
        assert_eq!(
            destination("Document", FrameId::new(3)),
            "iframe",
            "a child frame navigation is an iframe request"
        );
        assert_eq!(destination("Script", FrameId::MAIN), "script");
        assert_eq!(destination("Stylesheet", FrameId::MAIN), "style");
        assert_eq!(destination("Image", FrameId::MAIN), "image");
        assert_eq!(destination("Font", FrameId::MAIN), "font");
        assert_eq!(
            destination("Fetch", FrameId::MAIN),
            "empty",
            "a fetch request carries the empty fetch destination"
        );
        assert_eq!(destination("Ping", FrameId::MAIN), "empty");
        assert_eq!(destination("Other", FrameId::MAIN), "other");
    }
}
