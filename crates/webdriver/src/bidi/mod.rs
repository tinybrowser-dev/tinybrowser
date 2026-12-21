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

use rt::SyncMutex;
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};

use browser::{
    AutomationSession, BrowserHandle, BrowserLifecycleEvent, FrameId, FrameInfo, NetworkEvent,
    NetworkRequestId, PromptEvent, SameDocumentKind, TabEvent, TabHandle, TabId, UserContextId,
    now_millis,
};
use serde_json::Value;
use tokio::sync::{Mutex, broadcast, mpsc, oneshot};

use bidi_protocol::browsing_context::{self as bc, NavigationInfo};
use bidi_protocol::network as net;
use bidi_protocol::{Command, CommandError, EventMethod, JsUint, NonEmpty, Nullable};

use crate::bidi::protocol::{
    BidiError, BidiResult, browsing_context_id, error_response, event_message, ok_response,
    user_context_id, user_prompt_handler_type, user_prompt_type,
};
use crate::core::Flow;
use crate::session::Sessions;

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

// https://w3c.github.io/webdriver-bidi/#supported-events
const EVENT_MODULES: &[(&str, &[&str])] = &[
    (
        "browsingContext",
        &[
            bc::ContextCreated::METHOD,
            bc::ContextDestroyed::METHOD,
            bc::NavigationStarted::METHOD,
            bc::FragmentNavigated::METHOD,
            bc::DomContentLoaded::METHOD,
            bc::Load::METHOD,
            bc::NavigationAborted::METHOD,
            bc::NavigationFailed::METHOD,
            bc::NavigationCommitted::METHOD,
            bc::UserPromptOpened::METHOD,
            bc::UserPromptClosed::METHOD,
            bc::HistoryUpdated::METHOD,
            bc::DownloadWillBegin::METHOD,
            bc::DownloadEnd::METHOD,
        ],
    ),
    (
        "network",
        &[
            net::BeforeRequestSent::METHOD,
            net::ResponseStarted::METHOD,
            net::ResponseCompleted::METHOD,
            net::FetchError::METHOD,
            net::AuthRequired::METHOD,
        ],
    ),
    ("log", &[bidi_protocol::log::EntryAdded::METHOD]),
    (
        "script",
        &[
            bidi_protocol::script::Message::METHOD,
            bidi_protocol::script::RealmCreated::METHOD,
            bidi_protocol::script::RealmDestroyed::METHOD,
        ],
    ),
    ("input", &[bidi_protocol::input::FileDialogOpened::METHOD]),
];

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
        match EVENT_MODULES
            .iter()
            .find(|(module, _)| *module == name.as_str())
        {
            Some((_, module_events)) => {
                out.extend(module_events.iter().map(|event| (*event).to_owned()));
            }
            None => out.push(name.clone()),
        }
    }
    out
}

pub(crate) fn is_known_event_or_module(name: &str) -> bool {
    name == extension_test::MODULE
        || extension_test::EVENTS.contains(&name)
        || EVENT_MODULES
            .iter()
            .any(|(module, events)| *module == name || events.contains(&name))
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
    pub(crate) entry: bidi_protocol::log::Entry,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigation-id
#[derive(Default)]
pub(crate) struct Navigations {
    requested: HashMap<(TabId, FrameId), VecDeque<PendingNavigation>>,
    started: HashMap<(TabId, FrameId), PendingNavigation>,
    loading: HashMap<(TabId, FrameId), PendingNavigation>,
    failed: HashMap<(TabId, FrameId), PendingNavigation>,
    waiters: HashMap<String, NavigationWaiter>,
    // https://w3c.github.io/webdriver-bidi/#download-id-map
    downloads: HashMap<browser::DownloadId, DownloadIds>,
}

pub(crate) struct NavigationWaiter {
    sender: oneshot::Sender<NavigationEnd>,
    condition: WaitCondition,
}

// https://w3c.github.io/webdriver-bidi/#await-a-navigation
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum WaitCondition {
    Committed,
    Interactive,
    Complete,
}

impl WaitCondition {
    // https://w3c.github.io/webdriver-bidi/#command-browsingContext-navigate
    pub(crate) fn from_readiness(wait: Option<bc::ReadinessState>) -> Self {
        match wait {
            None | Some(bc::ReadinessState::None) => Self::Committed,
            Some(bc::ReadinessState::Interactive) => Self::Interactive,
            Some(bc::ReadinessState::Complete) => Self::Complete,
        }
    }
}

// https://w3c.github.io/webdriver-bidi/#resume
#[must_use]
pub(crate) struct Resume {
    sender: oneshot::Sender<NavigationEnd>,
    end: NavigationEnd,
}

impl Resume {
    pub(crate) fn send(self) {
        let _ = self.sender.send(self.end);
    }
}

// https://w3c.github.io/webdriver-bidi/#download-id-map
#[derive(Clone)]
pub(crate) struct DownloadIds {
    download: String,
    navigation: Option<String>,
    key: (TabId, FrameId),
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
    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-domContentLoaded
    DomContentLoaded { url: String },
    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-load
    Loaded { url: String },
    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-fragmentNavigated
    FragmentNavigated { url: String },
    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-download-will-begin
    DownloadStarted { url: String },
}

pub(crate) struct EndedNavigation {
    frame: FrameId,
    id: String,
    url: String,
    outcome: NavigationOutcome,
    resume: Option<Resume>,
}

impl Navigations {
    // https://w3c.github.io/webdriver-bidi/#command-browsingContext-navigate
    pub(crate) fn request(
        &mut self,
        tab: TabId,
        frame: FrameId,
        url: &str,
        condition: WaitCondition,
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
                condition,
            },
        );
        (id, rx)
    }

    pub(crate) fn finish_command(&mut self, id: &str) {
        self.waiters.remove(id);
    }

    // https://w3c.github.io/webdriver-bidi/#await-a-navigation
    fn resume(&mut self, id: &str, reached: WaitCondition, end: NavigationEnd) -> Option<Resume> {
        if self.waiters.get(id)?.condition > reached {
            return None;
        }
        let waiter = self.waiters.remove(id)?;
        Some(Resume {
            sender: waiter.sender,
            end,
        })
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
        let resume = self.resume(&nav.id, WaitCondition::Complete, end);
        EndedNavigation {
            frame,
            id: nav.id,
            url: nav.url,
            outcome,
            resume,
        }
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-child-navigable
    fn discard_where(
        &mut self,
        mut matches: impl FnMut((TabId, FrameId)) -> bool,
    ) -> Vec<EndedNavigation> {
        let mut pending = Vec::new();
        // https://w3c.github.io/webdriver-bidi/#download-id-map — a download whose browsing context is gone has no end event to wait for.
        self.downloads.retain(|_, ids| !matches(ids.key));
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
    fn commit(
        &mut self,
        key: (TabId, FrameId),
    ) -> (Option<String>, Option<Resume>, Vec<EndedNavigation>) {
        let nav = self
            .started
            .remove(&key)
            .or_else(|| self.failed.remove(&key));
        let id = nav.as_ref().map(|nav| nav.id.clone());
        let resume = if let Some(nav) = nav {
            let resume = self.resume(
                &nav.id,
                WaitCondition::Committed,
                NavigationEnd::Committed {
                    url: nav.url.clone(),
                },
            );
            self.loading.insert(key, nav);
            resume
        } else {
            self.loading.remove(&key);
            None
        };
        // https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-child-navigable
        let aborted = if key.1 == FrameId::MAIN {
            self.discard_where(|(tab, frame)| tab == key.0 && frame != FrameId::MAIN)
        } else {
            Vec::new()
        };
        (id, resume, aborted)
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-domContentLoaded
    fn loading(&mut self, key: (TabId, FrameId), url: &str) -> (Option<String>, Option<Resume>) {
        let Some(id) = self.loading.get(&key).map(|nav| nav.id.clone()) else {
            return (None, None);
        };
        let resume = self.resume(
            &id,
            WaitCondition::Interactive,
            NavigationEnd::DomContentLoaded {
                url: url.to_owned(),
            },
        );
        (Some(id), resume)
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-load
    fn loaded(&mut self, key: (TabId, FrameId), url: &str) -> (Option<String>, Option<Resume>) {
        let Some(nav) = self.loading.remove(&key) else {
            return (None, None);
        };
        let resume = self.resume(
            &nav.id,
            WaitCondition::Complete,
            NavigationEnd::Loaded {
                url: url.to_owned(),
            },
        );
        (Some(nav.id), resume)
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-fragmentNavigated
    fn same_document(&mut self, key: (TabId, FrameId), url: &str) -> (String, Option<Resume>) {
        let id = self
            .take_requested(key, url)
            .unwrap_or_else(new_navigation_id);
        let resume = self.resume(
            &id,
            WaitCondition::Complete,
            NavigationEnd::FragmentNavigated {
                url: url.to_owned(),
            },
        );
        (id, resume)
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

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-download-will-begin
    fn download_will_begin(
        &mut self,
        key: (TabId, FrameId),
        download: browser::DownloadId,
        url: &str,
        navigation: bool,
    ) -> (DownloadIds, Option<Resume>) {
        let nav = if navigation {
            self.started.remove(&key)
        } else {
            None
        };
        let resume = nav.as_ref().and_then(|nav| {
            self.resume(
                &nav.id,
                WaitCondition::Complete,
                NavigationEnd::DownloadStarted {
                    url: url.to_owned(),
                },
            )
        });
        let ids = DownloadIds {
            download: new_navigation_id(),
            navigation: nav.map(|nav| nav.id),
            key,
        };
        self.downloads.insert(download, ids.clone());
        (ids, resume)
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-download-end
    fn download_end(&mut self, download: browser::DownloadId) -> Option<DownloadIds> {
        self.downloads.remove(&download)
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationFailed
    fn fail(&mut self, key: (TabId, FrameId)) -> (Option<String>, Option<String>, Option<Resume>) {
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
        let Some(nav) = nav else {
            return (None, url, None);
        };
        let id = nav.id.clone();
        let resume = self.resume(&id, WaitCondition::Complete, NavigationEnd::Failed);
        self.failed.insert(key, nav);
        (Some(id), url, resume)
    }
}

fn new_navigation_id() -> String {
    browser::NavigationId::mint().to_string()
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
    pub(crate) client_windows: SyncMutex<browser_mod::ClientWindows>,
    pub(crate) client_window_transition: Mutex<()>,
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

    pub(crate) async fn emit<E: EventMethod>(
        &self,
        tab: Option<TabId>,
        params: &E::Params,
    ) -> bool {
        let uc = tab.and_then(|t| self.user_context_of(t));
        self.emit_with_context::<E>(tab, uc.as_ref(), params).await
    }

    pub(crate) fn user_context_of(&self, tab: TabId) -> Option<UserContextId> {
        self.browser.tab(tab).ok().map(|h| h.user_context().clone())
    }

    // https://w3c.github.io/webdriver-bidi/#type-browsingContext-NavigationInfo
    // https://w3c.github.io/webdriver-bidi/#type-network-BaseParameters
    pub(crate) fn user_context_field(
        &self,
        tab: Option<TabId>,
    ) -> Nullable<bidi_protocol::browser::UserContext> {
        match tab.and_then(|tab| self.user_context_of(tab)) {
            Some(user_context) => Nullable::Value(user_context_id(&user_context)),
            None => Nullable::Null,
        }
    }

    // https://w3c.github.io/webdriver-bidi/#type-browsingContext-BaseNavigationInfo
    pub(crate) fn user_context_param(
        &self,
        tab: TabId,
    ) -> Option<bidi_protocol::browser::UserContext> {
        self.user_context_of(tab)
            .map(|user_context| user_context_id(&user_context))
    }

    pub(crate) async fn emit_with_context<E: EventMethod>(
        &self,
        tab: Option<TabId>,
        user_context: Option<&UserContextId>,
        params: &E::Params,
    ) -> bool {
        let subscribed = self
            .subscriptions
            .lock()
            .await
            .matches(E::METHOD, tab, user_context);
        if subscribed {
            self.send_event::<E>(params);
        }
        subscribed
    }

    pub(crate) fn send_event<E: EventMethod>(&self, params: &E::Params) {
        let _ = self.out_tx.send(event_message::<E>(params));
    }

    pub(crate) async fn emit_or_buffer_log(
        &self,
        tab: TabId,
        user_context: UserContextId,
        entry: bidi_protocol::log::Entry,
    ) {
        if !self
            .emit_with_context::<bidi_protocol::log::EntryAdded>(
                Some(tab),
                Some(&user_context),
                &entry,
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
                entry,
            });
        }
    }

    pub(crate) fn attach_tab(self: &Arc<Self>, tab_id: TabId, attach: TabAttach) {
        {
            let attached = self.attached_tabs.lock();
            if attached.contains_key(&tab_id) {
                return;
            }
        }
        {
            let mut attaching = self.attaching_tabs.lock();
            if !attaching.insert(tab_id) {
                return;
            }
        }
        let Ok(tab) = self.browser.tab(tab_id) else {
            self.attaching_tabs.lock().remove(&tab_id);
            return;
        };
        let Ok(subscription) = tab.subscribe_with_backlog() else {
            self.attaching_tabs.lock().remove(&tab_id);
            return;
        };
        let (cancel_tx, cancel_rx) = mpsc::unbounded_channel();
        self.attached_tabs.lock().insert(tab_id, cancel_tx);
        self.attaching_tabs.lock().remove(&tab_id);
        let state = Arc::clone(self);
        self.pending_tasks.lock().push(Box::pin(async move {
            let Ok(rx) = subscription.await else {
                state.attached_tabs.lock().remove(&tab_id);
                return;
            };
            if attach == TabAttach::Existing {
                realm::register_existing(&state, &tab).await;
            }
            forward_tab_events(&state, tab_id, tab, rx, cancel_rx).await;
            state.attached_tabs.lock().remove(&tab_id);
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
                        &user_context,
                        original_opener,
                        &root,
                        &[],
                        Some(0),
                        0,
                    );
                    state
                        .emit_with_context::<bidi_protocol::browsing_context::ContextCreated>(
                            Some(tab),
                            Some(&user_context),
                            &context_created(info, false),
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
                    state.client_windows.lock().remove(tab);
                    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-contextDestroyed
                    let fallback = blank_root();
                    let root = frames
                        .iter()
                        .find(|f| f.id == FrameId::MAIN)
                        .unwrap_or(&fallback);
                    let info = browsing_context::navigable_info(
                        tab,
                        &user_context,
                        original_opener,
                        root,
                        &frames,
                        None,
                        0,
                    );
                    state
                        .emit_with_context::<bidi_protocol::browsing_context::ContextDestroyed>(
                            Some(tab),
                            Some(&user_context),
                            &info,
                        )
                        .await;
                    if let Some(cancel) = state.attached_tabs.lock().remove(&tab) {
                        let _ = cancel.send(());
                    }
                    browser_mod::sync_page_focus(&state).await;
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
            client_windows: SyncMutex::new(browser_mod::ClientWindows::default()),
            client_window_transition: Mutex::new(()),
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
        tasks.append(&mut *state.pending_tasks.lock());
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
        self.tasks.append(&mut *self.state.pending_tasks.lock());
        let mut index = 0;
        while index < self.tasks.len() {
            if self.tasks[index].as_mut().poll(context).is_ready() {
                let _completed = self.tasks.swap_remove(index);
            } else {
                index += 1;
            }
        }
        {
            let mut pending = self.state.pending_tasks.lock();
            if !pending.is_empty() {
                context.waker().wake_by_ref();
                self.tasks.append(&mut pending);
            }
        }
        while let Poll::Ready(Some(value)) = self.out_rx.poll_recv(context) {
            match bidi_protocol::to_json(&value) {
                Ok(text) => self.outbound.push(text),
                Err(error) => logging::error!(
                    target: "webdriver::bidi",
                    "outgoing message not serialized: {error}"
                ),
            }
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
        self.state.pending_tasks.lock().clear();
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
    let params = obj
        .get("params")
        .cloned()
        .unwrap_or_else(|| Value::Object(serde_json::Map::new()));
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
    let result = match Command::parse(method, &params) {
        Ok(command) => dispatch_command(state, command).await,
        Err(CommandError::UnknownCommand) => Err(BidiError::unknown_command(format!(
            "unknown command: {method}"
        ))),
        Err(error) => Err(error.into()),
    };
    match result {
        Ok(result) => ok_response(id, &result),
        Err(err) => error_response(Some(id), &err),
    }
}

// https://w3c.github.io/webdriver-bidi/#command-session-status
// https://w3c.github.io/webdriver-bidi/#command-session-new
fn is_static_command(method: &str) -> bool {
    matches!(method, "session.new" | "session.status")
}

async fn dispatch_command(state: &Arc<BidiState>, command: Command) -> BidiResult<Value> {
    match command {
        // https://w3c.github.io/webdriver-bidi/#module-session
        Command::Session(command) => session::dispatch(state, command).await,
        // https://w3c.github.io/webdriver-bidi/#module-browser
        Command::Browser(command) => browser_mod::dispatch(state, command).await,
        // https://w3c.github.io/webdriver-bidi/#module-browsingContext
        Command::BrowsingContext(command) => browsing_context::dispatch(state, command).await,
        // https://w3c.github.io/webdriver-bidi/#module-script
        Command::Script(command) => script::dispatch(state, command).await,
        // https://w3c.github.io/webdriver-bidi/#module-network
        Command::Network(command) => network::dispatch(state, command).await,
        // https://w3c.github.io/permissions/#webdriver-bidi
        Command::Permissions(command) => emulation::dispatch_permissions(state, command).await,
        // https://w3c.github.io/webdriver-bidi/#module-storage
        Command::Storage(command) => storage::dispatch(state, command).await,
        // https://w3c.github.io/webdriver-bidi/#module-webExtension
        Command::WebExtension(command) => web_extension::dispatch(state, command).await,
        // https://w3c.github.io/webdriver-bidi/#protocol-modules — vendor-prefixed extension module commands
        Command::TinybrowserWebExtension(command) => {
            web_extension::dispatch_vendor(state, command).await
        }
        // https://w3c.github.io/webdriver-bidi/#protocol-modules
        Command::TinybrowserExtensionTest(command) => extension_test::dispatch(state, command),
        // https://w3c.github.io/webdriver-bidi/#module-input
        Command::Input(command) => input::dispatch(state, command).await,
        // https://w3c.github.io/webdriver-bidi/#module-emulation
        Command::Emulation(command) => emulation::dispatch(state, command).await,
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
    tab_id: TabId,
    frame: FrameId,
    url: &'a str,
    timestamp: u64,
    stage: NavStage,
}

async fn emit_nav_event(state: &Arc<BidiState>, ev: NavEvent<'_>) {
    let key = (ev.tab_id, ev.frame);
    let mut ended = Vec::new();
    let (navigation, url, resume) = {
        let mut navs = state.navigations.lock().await;
        match ev.stage {
            NavStage::Started => {
                let (id, replaced) = navs.start(key, ev.url);
                ended = replaced;
                (Some(id), ev.url.to_owned(), None)
            }
            NavStage::Committed => {
                let (id, resume, destroyed) = navs.commit(key);
                ended = destroyed;
                (id, ev.url.to_owned(), resume)
            }
            NavStage::DomContentLoaded => {
                let (id, resume) = navs.loading(key, ev.url);
                (id, ev.url.to_owned(), resume)
            }
            NavStage::Loaded => {
                let (id, resume) = navs.loaded(key, ev.url);
                (id, ev.url.to_owned(), resume)
            }
            NavStage::SameDocument => {
                let (id, resume) = navs.same_document(key, ev.url);
                (Some(id), ev.url.to_owned(), resume)
            }
            NavStage::Failed => {
                let (id, url, resume) = navs.fail(key);
                (id, url.unwrap_or_else(|| ev.url.to_owned()), resume)
            }
        }
    };
    let user_context = state.user_context_of(ev.tab_id);
    emit_navigation_ended(state, ev.tab_id, user_context.as_ref(), ended, ev.timestamp).await;
    let info = NavigationInfo {
        context: browsing_context_id(ev.tab_id, ev.frame),
        navigation: navigation_field(navigation),
        timestamp: JsUint::saturating(ev.timestamp),
        url,
        user_context: user_context.as_ref().map(user_context_id),
    };
    let tab = Some(ev.tab_id);
    let user_context = user_context.as_ref();
    match ev.stage {
        // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationStarted
        NavStage::Started => {
            state
                .emit_with_context::<bc::NavigationStarted>(tab, user_context, &info)
                .await
        }
        // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationCommitted
        NavStage::Committed => {
            state
                .emit_with_context::<bc::NavigationCommitted>(tab, user_context, &info)
                .await
        }
        // https://w3c.github.io/webdriver-bidi/#event-browsingContext-domContentLoaded
        NavStage::DomContentLoaded => {
            state
                .emit_with_context::<bc::DomContentLoaded>(tab, user_context, &info)
                .await
        }
        // https://w3c.github.io/webdriver-bidi/#event-browsingContext-load
        NavStage::Loaded => {
            state
                .emit_with_context::<bc::Load>(tab, user_context, &info)
                .await
        }
        // https://w3c.github.io/webdriver-bidi/#event-browsingContext-fragmentNavigated
        NavStage::SameDocument => {
            state
                .emit_with_context::<bc::FragmentNavigated>(tab, user_context, &info)
                .await
        }
        // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationFailed
        NavStage::Failed => {
            state
                .emit_with_context::<bc::NavigationFailed>(tab, user_context, &info)
                .await
        }
    };
    if let Some(resume) = resume {
        resume.send();
    }
}

// https://w3c.github.io/webdriver-bidi/#type-browsingContext-Navigation
fn navigation_field(navigation: Option<String>) -> Nullable<bc::Navigation> {
    navigation.map_or(Nullable::Null, |id| Nullable::Value(bc::Navigation(id)))
}

// https://w3c.github.io/webdriver-bidi/#emit-a-context-created-event
pub(crate) fn context_created(
    info: bc::Info,
    has_planned_navigation: bool,
) -> bc::ContextCreatedParameters {
    bc::ContextCreatedParameters {
        children: info.children,
        client_window: info.client_window,
        context: info.context,
        original_opener: info.original_opener,
        url: info.url,
        user_context: info.user_context,
        parent: info.parent,
        title: info.title,
        has_planned_navigation,
    }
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
            tab_id,
            frame,
            parent,
            url: &url,
            user_context: tab.user_context(),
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
        let info = NavigationInfo {
            context: browsing_context_id(tab_id, nav.frame),
            navigation: Nullable::Value(bc::Navigation(nav.id)),
            timestamp: JsUint::saturating(timestamp),
            url: nav.url,
            user_context: user_context.map(user_context_id),
        };
        match nav.outcome {
            NavigationOutcome::Aborted => {
                state
                    .emit_with_context::<bc::NavigationAborted>(Some(tab_id), user_context, &info)
                    .await
            }
            NavigationOutcome::Failed => {
                state
                    .emit_with_context::<bc::NavigationFailed>(Some(tab_id), user_context, &info)
                    .await
            }
        };
        if let Some(resume) = nav.resume {
            resume.send();
        }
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
        .unwrap_or_default()
        .to_owned();
    let data = match val.get("data") {
        Some(data) => {
            match <bidi_protocol::script::RemoteValue as bidi_protocol::FromValue>::from_value(data)
            {
                Ok(data) => data,
                Err(error) => {
                    logging::error!(
                        target: "webdriver::bidi",
                        "channel message data is not a script.RemoteValue: {error}"
                    );
                    return;
                }
            }
        }
        None => log::remote_undefined(),
    };
    let realm = channel_realm(state, tab, frame, &val).await;
    let params = bidi_protocol::script::MessageParameters {
        channel: bidi_protocol::script::Channel(channel),
        data,
        source: bidi_protocol::script::Source {
            realm: bidi_protocol::script::Realm(realm),
            context: Some(browsing_context_id(tab_id, frame)),
            user_context: Some(user_context_id(tab.user_context())),
        },
    };
    state
        .emit::<bidi_protocol::script::Message>(Some(tab_id), &params)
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
    tab_id: TabId,
    frame: FrameId,
    parent: FrameId,
    url: &'a str,
    user_context: &'a UserContextId,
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
    let navigable = browsing_context::navigable_info(
        info.tab_id,
        info.user_context,
        None,
        &root,
        descendants,
        max_depth,
        0,
    );
    let tab = Some(info.tab_id);
    let user_context = Some(info.user_context);
    if info.descendants.is_some() {
        state
            .emit_with_context::<bc::ContextDestroyed>(tab, user_context, &navigable)
            .await;
    } else {
        // https://html.spec.whatwg.org/multipage/document-sequences.html#create-a-new-child-navigable — a child navigable plans a navigation unless it stays on about:blank.
        let has_planned_navigation = info.url != "about:blank";
        state
            .emit_with_context::<bc::ContextCreated>(
                tab,
                user_context,
                &context_created(navigable, has_planned_navigation),
            )
            .await;
    }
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
        .emit::<bc::HistoryUpdated>(
            Some(tab_id),
            &bc::HistoryUpdatedParameters {
                context: browsing_context_id(tab_id, frame),
                timestamp: JsUint::saturating(ts),
                url: url.to_owned(),
                user_context: state.user_context_param(tab_id),
            },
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
    let (frame, url, nav_stage) = match event {
        TabEvent::NavigationBegan { frame, url, .. } => (frame, url, NavStage::Started),
        // https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationCommitted — sent from the event's own URL, because the tab is busy running the new document's scripts until the mount ends.
        TabEvent::DocumentCommitted { url, .. } => (FrameId::MAIN, url, NavStage::Committed),
        TabEvent::SameDocumentNavigation {
            frame,
            url,
            kind: SameDocumentKind::Fragment,
            ..
        } => (frame, url, NavStage::SameDocument),
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#update-document-for-history-step-application — HTML does not send historyUpdated for a same-document traversal, but WPT history_updated.py::test_history_back_forward, Chrome, and Firefox do.
        TabEvent::SameDocumentNavigation {
            frame,
            url,
            kind: SameDocumentKind::HistoryUpdate | SameDocumentKind::Traversal,
            ..
        } => return emit_history_updated(state, tab_id, frame, &url, ts).await,
        TabEvent::DomContentLoaded => (
            FrameId::MAIN,
            tab.document_url(FrameId::MAIN).await.unwrap_or_default(),
            NavStage::DomContentLoaded,
        ),
        TabEvent::Load => (
            FrameId::MAIN,
            tab.document_url(FrameId::MAIN).await.unwrap_or_default(),
            NavStage::Loaded,
        ),
        TabEvent::NavigationFailed(_) => (
            FrameId::MAIN,
            tab.document_url(FrameId::MAIN).await.unwrap_or_default(),
            NavStage::Failed,
        ),
        TabEvent::FrameNavigated { frame, url, .. } => (frame, url, NavStage::Committed),
        TabEvent::FrameDomContentLoaded { frame, url } => (frame, url, NavStage::DomContentLoaded),
        TabEvent::FrameLoad { frame, url } => (frame, url, NavStage::Loaded),
        TabEvent::Navigated
        | TabEvent::FrameAttached { .. }
        | TabEvent::FrameDetached { .. }
        | TabEvent::Console { .. }
        | TabEvent::ExceptionThrown { .. }
        | TabEvent::Binding { .. }
        | TabEvent::NavigationRequested { .. }
        | TabEvent::FileDialogOpened { .. }
        | TabEvent::DownloadWillBegin(_)
        | TabEvent::DownloadEnd(_)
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

// https://w3c.github.io/webdriver-bidi/#event-browsingContext-navigationCommitted — the realm events wait on the new document, which may be blocked in a user prompt, so the commit goes first.
fn committed_frame(event: &TabEvent) -> Option<FrameId> {
    match event {
        TabEvent::Navigated => Some(FrameId::MAIN),
        TabEvent::FrameNavigated { frame, .. } => Some(*frame),
        _ => None,
    }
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
        | TabEvent::DocumentCommitted { .. }
        | TabEvent::Navigated
        | TabEvent::SameDocumentNavigation { .. }
        | TabEvent::DomContentLoaded
        | TabEvent::Load
        | TabEvent::NavigationFailed(_)
        | TabEvent::FrameNavigated { .. }
        | TabEvent::FrameDomContentLoaded { .. }
        | TabEvent::FrameLoad { .. }) => {
            let committed = committed_frame(&event);
            forward_nav_tab_event(state, tab_id, tab, event, ts).await;
            if let Some(frame) = committed {
                realm::on_document_committed(state, tab, frame).await;
            }
        }
        TabEvent::FrameAttached { frame, parent, url } => {
            emit_frame_lifecycle(
                state,
                FrameLifecycle {
                    tab_id,
                    frame,
                    parent,
                    url: &url,
                    user_context: tab.user_context(),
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
        TabEvent::DownloadWillBegin(started) => {
            forward_download_will_begin(state, tab_id, started, ts).await;
        }
        TabEvent::DownloadEnd(finished) => forward_download_end(state, tab_id, finished, ts).await,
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

// https://w3c.github.io/webdriver-bidi/#event-browsingContext-downloadWillBegin
async fn forward_download_will_begin(
    state: &Arc<BidiState>,
    tab_id: TabId,
    started: browser::DownloadStarted,
    timestamp: u64,
) {
    let (ids, resume) = state.navigations.lock().await.download_will_begin(
        (tab_id, started.frame),
        started.download,
        &started.url,
        started.navigation,
    );
    state
        .emit::<bc::DownloadWillBegin>(
            Some(tab_id),
            &bc::DownloadWillBeginParams {
                download: bc::Download(ids.download),
                suggested_filename: started.suggested_filename,
                context: browsing_context_id(tab_id, started.frame),
                navigation: navigation_field(ids.navigation),
                timestamp: JsUint::saturating(timestamp),
                url: started.url,
                user_context: state.user_context_param(tab_id),
            },
        )
        .await;
    if let Some(resume) = resume {
        resume.send();
    }
}

// https://w3c.github.io/webdriver-bidi/#event-browsingContext-downloadEnd
async fn forward_download_end(
    state: &Arc<BidiState>,
    tab_id: TabId,
    finished: browser::DownloadFinished,
    timestamp: u64,
) {
    let ids = state
        .navigations
        .lock()
        .await
        .download_end(finished.download);
    let Some(ids) = ids else {
        return;
    };
    let download = bc::Download(ids.download);
    let context = browsing_context_id(tab_id, finished.frame);
    let navigation = navigation_field(ids.navigation);
    let timestamp = JsUint::saturating(timestamp);
    let user_context = state.user_context_param(tab_id);
    let params = match finished.outcome {
        browser::DownloadOutcome::Complete { filepath } => {
            bc::DownloadEndParams::DownloadCompleteParams(bc::DownloadCompleteParams {
                status: bc::DownloadCompleteParamsStatus::Complete,
                download,
                filepath: filepath.map_or(Nullable::Null, Nullable::Value),
                context,
                navigation,
                timestamp,
                url: finished.url,
                user_context,
            })
        }
        browser::DownloadOutcome::Canceled => {
            bc::DownloadEndParams::DownloadCanceledParams(bc::DownloadCanceledParams {
                status: bc::DownloadCanceledParamsStatus::Canceled,
                download,
                context,
                navigation,
                timestamp,
                url: finished.url,
                user_context,
            })
        }
    };
    state.emit::<bc::DownloadEnd>(Some(tab_id), &params).await;
}

// https://w3c.github.io/webdriver-bidi/#event-input-fileDialogOpened
fn queue_file_dialog_opened(
    state: &Arc<BidiState>,
    tab: &browser::TabHandle,
    dialog: input::FileDialog,
) {
    let task_state = Arc::clone(state);
    let tab = tab.clone();
    state.pending_tasks.lock().push(Box::pin(async move {
        input::emit_file_dialog_opened(&task_state, &tab, dialog).await;
    }));
}

// https://fetch.spec.whatwg.org/#concept-request-destination
fn request_destination(resource_type: browser::ResourceType, frame: FrameId) -> &'static str {
    match resource_type {
        browser::ResourceType::Document if frame == FrameId::MAIN => "document",
        browser::ResourceType::Document => "iframe",
        browser::ResourceType::Script => "script",
        browser::ResourceType::Stylesheet => "style",
        browser::ResourceType::Image => "image",
        browser::ResourceType::Font => "font",
        browser::ResourceType::Fetch | browser::ResourceType::Ping => "empty",
        browser::ResourceType::Other => "other",
    }
}

#[derive(Clone, Copy)]
struct RequestData<'a> {
    request_id: NetworkRequestId,
    url: &'a str,
    method: &'a str,
    headers: &'a [(String, String)],
    resource_type: browser::ResourceType,
    initiator_type: Option<browser::RequestInitiator>,
    body_size: Option<u64>,
    frame: FrameId,
    timestamp_ms: u64,
    cookies: &'a [browser::Cookie],
}

// https://w3c.github.io/webdriver-bidi/#get-the-request-data
fn bidi_request_data(data: RequestData<'_>) -> net::RequestData {
    net::RequestData {
        request: net::Request(data.request_id.to_string()),
        url: data.url.to_owned(),
        method: data.method.to_owned(),
        headers: headers_to_bidi(data.headers),
        cookies: data.cookies.iter().map(storage::bidi_cookie).collect(),
        headers_size: js_uint(headers_byte_size(data.headers)),
        body_size: data.body_size.map_or(Nullable::Null, |size| {
            Nullable::Value(JsUint::saturating(size))
        }),
        destination: request_destination(data.resource_type, data.frame).to_owned(),
        initiator_type: data.initiator_type.map_or(Nullable::Null, |initiator| {
            Nullable::Value(initiator.as_str().to_owned())
        }),
        timings: empty_timings(data.timestamp_ms),
    }
}

// https://w3c.github.io/webdriver-bidi/#type-network-BaseParameters
fn intercept_list(intercepts: &[browser::InterceptId]) -> Option<NonEmpty<net::Intercept>> {
    NonEmpty::new(
        intercepts
            .iter()
            .map(|intercept| net::Intercept(intercept.to_string()))
            .collect(),
    )
}

// https://w3c.github.io/webdriver-bidi/#type-network-BaseParameters
async fn navigation_of_request(
    state: &BidiState,
    is_navigation: bool,
    tab: Option<TabId>,
    frame: FrameId,
) -> Nullable<bc::Navigation> {
    let Some(tab) = tab.filter(|_| is_navigation) else {
        return Nullable::Null;
    };
    navigation_field(state.navigations.lock().await.for_request((tab, frame)))
}

// https://w3c.github.io/webdriver-bidi/#get-the-response-data
fn bidi_response_data(
    url: &str,
    status: u16,
    status_text: &str,
    from_cache: bool,
    headers: &[(String, String)],
    mime_type: &str,
    body_len: usize,
) -> net::ResponseData {
    let auth_challenges = browser::extract_auth_challenges(status, headers).map(|challenges| {
        challenges
            .into_iter()
            .map(|challenge| net::AuthChallenge {
                scheme: challenge.scheme,
                realm: challenge.realm,
            })
            .collect()
    });
    net::ResponseData {
        url: url.to_owned(),
        protocol: "http/1.1".to_owned(),
        status: JsUint::from(u32::from(status)),
        status_text: status_text.to_owned(),
        from_cache,
        headers: headers_to_bidi(headers),
        mime_type: mime_type.to_owned(),
        bytes_received: js_uint(body_len),
        headers_size: Nullable::Value(js_uint(headers_byte_size(headers))),
        body_size: Nullable::Value(js_uint(body_len)),
        content: net::ResponseContent {
            size: js_uint(body_len),
        },
        auth_challenges,
    }
}

fn js_uint(value: usize) -> JsUint {
    JsUint::saturating(u64::try_from(value).unwrap_or(u64::MAX))
}

// https://w3c.github.io/webdriver-bidi/#type-network-BaseParameters
struct NetworkBase {
    context: Nullable<bc::BrowsingContext>,
    is_blocked: bool,
    navigation: Nullable<bc::Navigation>,
    redirect_count: JsUint,
    request: net::RequestData,
    timestamp: JsUint,
    user_context: Option<Nullable<bidi_protocol::browser::UserContext>>,
}

async fn network_base(
    state: &Arc<BidiState>,
    tab: Option<TabId>,
    frame: FrameId,
    is_navigation: bool,
    is_blocked: bool,
    request: RequestData<'_>,
) -> NetworkBase {
    NetworkBase {
        context: tab.map_or(Nullable::Null, |tab| {
            Nullable::Value(browsing_context_id(tab, frame))
        }),
        is_blocked,
        navigation: navigation_of_request(state, is_navigation, tab, frame).await,
        redirect_count: JsUint::from(0_u32),
        request: bidi_request_data(request),
        timestamp: JsUint::saturating(request.timestamp_ms),
        user_context: Some(state.user_context_field(tab)),
    }
}

// https://w3c.github.io/webdriver-bidi/#event-network-beforeRequestSent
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
    let base = network_base(
        state,
        tab,
        frame,
        is_navigation,
        is_blocked,
        RequestData {
            request_id,
            url: &url,
            method: &method,
            headers: &headers,
            resource_type,
            initiator_type,
            body_size,
            frame,
            timestamp_ms,
            cookies: &request_cookies,
        },
    )
    .await;
    let params = net::BeforeRequestSentParameters {
        context: base.context,
        is_blocked: base.is_blocked,
        navigation: base.navigation,
        redirect_count: base.redirect_count,
        request: base.request,
        timestamp: base.timestamp,
        user_context: base.user_context,
        intercepts: intercept_list(&intercepts),
        initiator: Some(net::Initiator {
            column_number: None,
            line_number: None,
            request: None,
            stack_trace: None,
            r#type: Some(net::InitiatorType::Other),
        }),
    };
    state.emit::<net::BeforeRequestSent>(tab, &params).await;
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
    let base = network_base(
        state,
        tab,
        frame,
        is_navigation,
        is_blocked,
        RequestData {
            request_id,
            url: &url,
            method: &method,
            headers: &request_headers,
            resource_type,
            initiator_type,
            body_size,
            frame,
            timestamp_ms,
            cookies: &request_cookies,
        },
    )
    .await;
    let params = net::AuthRequiredParameters {
        context: base.context,
        is_blocked: base.is_blocked,
        navigation: base.navigation,
        redirect_count: base.redirect_count,
        request: base.request,
        timestamp: base.timestamp,
        user_context: None,
        intercepts: intercept_list(&intercepts),
        response: bidi_response_data(&url, status, &status_text, false, &headers, &mime_type, 0),
    };
    state.emit::<net::AuthRequired>(tab, &params).await;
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

// https://w3c.github.io/webdriver-bidi/#event-network-responseStarted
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
    let base = network_base(
        state,
        tab,
        frame,
        is_navigation,
        is_blocked,
        RequestData {
            request_id,
            url: &url,
            method: &method,
            headers: &request_headers,
            resource_type,
            initiator_type,
            body_size,
            frame,
            timestamp_ms,
            cookies: &request_cookies,
        },
    )
    .await;
    let params = net::ResponseStartedParameters {
        context: base.context,
        is_blocked: base.is_blocked,
        navigation: base.navigation,
        redirect_count: base.redirect_count,
        request: base.request,
        timestamp: base.timestamp,
        user_context: base.user_context,
        intercepts: intercept_list(&intercepts),
        response: bidi_response_data(
            &url,
            status,
            &status_text,
            from_cache,
            &headers,
            &mime_type,
            0,
        ),
    };
    state.emit::<net::ResponseStarted>(tab, &params).await;
}

// https://w3c.github.io/webdriver-bidi/#event-network-responseCompleted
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
    let base = network_base(
        state,
        tab,
        frame,
        is_navigation,
        false,
        RequestData {
            request_id,
            url: &url,
            method: &method,
            headers: &request_headers,
            resource_type,
            initiator_type,
            body_size,
            frame,
            timestamp_ms,
            cookies: &request_cookies,
        },
    )
    .await;
    let params = net::ResponseCompletedParameters {
        context: base.context,
        is_blocked: base.is_blocked,
        navigation: base.navigation,
        redirect_count: base.redirect_count,
        request: base.request,
        timestamp: base.timestamp,
        user_context: base.user_context,
        intercepts: None,
        response: bidi_response_data(
            &url,
            status,
            &status_text,
            from_cache,
            &headers,
            &mime_type,
            encoded_data_length,
        ),
    };
    state.emit::<net::ResponseCompleted>(tab, &params).await;
}

// https://w3c.github.io/webdriver-bidi/#event-network-fetchError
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
    let base = network_base(
        state,
        tab,
        frame,
        is_navigation,
        false,
        RequestData {
            request_id,
            url: &url,
            method: &method,
            headers: &request_headers,
            resource_type,
            initiator_type,
            body_size,
            frame,
            timestamp_ms,
            cookies: &request_cookies,
        },
    )
    .await;
    let params = net::FetchErrorParameters {
        context: base.context,
        is_blocked: base.is_blocked,
        navigation: base.navigation,
        redirect_count: base.redirect_count,
        request: base.request,
        timestamp: base.timestamp,
        user_context: base.user_context,
        intercepts: None,
        error_text,
    };
    state.emit::<net::FetchError>(tab, &params).await;
}

async fn forward_prompt_event(state: &Arc<BidiState>, event: PromptEvent) {
    match event {
        // https://w3c.github.io/webdriver-bidi/#event-browsingContext-userPromptOpened
        PromptEvent::Opened { info, handler, .. } => {
            let params = bc::UserPromptOpenedParameters {
                context: browsing_context_id(info.tab, info.frame),
                handler: user_prompt_handler_type(handler),
                message: info.message,
                r#type: user_prompt_type(info.kind),
                user_context: state.user_context_param(info.tab),
                default_value: info.default_value,
            };
            state
                .emit::<bc::UserPromptOpened>(Some(info.tab), &params)
                .await;
        }
        // https://w3c.github.io/webdriver-bidi/#event-browsingContext-userPromptClosed
        PromptEvent::Closed {
            tab,
            frame,
            kind,
            accepted,
            user_text,
        } => {
            let params = bc::UserPromptClosedParameters {
                context: browsing_context_id(tab, frame),
                accepted,
                r#type: user_prompt_type(kind),
                user_context: state.user_context_param(tab),
                user_text,
            };
            state.emit::<bc::UserPromptClosed>(Some(tab), &params).await;
        }
    }
}

fn headers_to_bidi(headers: &[(String, String)]) -> Vec<net::Header> {
    headers
        .iter()
        .map(|(name, value)| net::Header {
            name: name.clone(),
            value: net::BytesValue::StringValue(net::StringValue {
                r#type: net::StringValueType::String,
                value: value.clone(),
            }),
        })
        .collect()
}

fn headers_byte_size(headers: &[(String, String)]) -> usize {
    headers.iter().map(|(k, v)| k.len() + v.len() + 4).sum()
}

// https://w3c.github.io/webdriver-bidi/#type-network-FetchTimingInfo
#[expect(
    clippy::cast_precision_loss,
    reason = "FetchTimingInfo is a CDDL float; a millisecond timestamp stays exact below 2^53"
)]
fn empty_timings(timestamp_ms: u64) -> net::FetchTimingInfo {
    net::FetchTimingInfo {
        time_origin: timestamp_ms as f64,
        request_time: 0.0,
        redirect_start: 0.0,
        redirect_end: 0.0,
        fetch_start: 0.0,
        dns_start: 0.0,
        dns_end: 0.0,
        connect_start: 0.0,
        connect_end: 0.0,
        tls_start: 0.0,
        request_start: 0.0,
        response_start: 0.0,
        response_end: 0.0,
    }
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
            assert_eq!(error.code, bidi_protocol::ErrorCode::InvalidArgument);
            assert_eq!(error.message, NO_SUBSCRIPTION);
        }
    }

    fn key(tab: u32) -> (TabId, FrameId) {
        (TabId::new(tab), FrameId::MAIN)
    }

    fn request(navs: &mut Navigations, tab: u32) -> String {
        navs.request(TabId::new(tab), FrameId::MAIN, A, WaitCondition::Complete)
            .0
    }

    fn resumed(resume: Option<Resume>) -> Option<NavigationEnd> {
        resume.map(|resume| resume.end)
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
        assert_eq!(navs.same_document(key(1), A).0, requested);
    }

    #[test]
    fn start_ignores_a_request_recorded_for_another_frame() {
        let mut navs = Navigations::default();
        let other = (TabId::new(1), FrameId::new(1));
        let requested = navs.request(other.0, other.1, A, WaitCondition::Complete).0;
        let started = navs.start(key(1), B).0;
        assert_ne!(started, requested);
        assert_eq!(navs.same_document(other, A).0, requested);
    }

    #[test]
    fn commit_moves_the_started_navigation_into_the_loading_document() {
        let mut navs = Navigations::default();
        let id = navs.start(key(1), A).0;
        assert_eq!(navs.commit(key(1)).0, Some(id.clone()));
        assert_eq!(navs.loading(key(1), A).0, Some(id.clone()));
        assert_eq!(navs.loaded(key(1), A).0, Some(id));
        assert_eq!(navs.loading(key(1), A).0, None);
    }

    #[test]
    fn commit_without_a_started_navigation_clears_a_stale_loading_id() {
        let mut navs = Navigations::default();
        let id = navs.start(key(1), A).0;
        assert_eq!(navs.commit(key(1)).0, Some(id));
        assert_eq!(navs.commit(key(1)).0, None);
        assert_eq!(navs.loading(key(1), A).0, None);
    }

    #[test]
    fn same_document_claims_the_requested_id_once() {
        let mut navs = Navigations::default();
        let requested = request(&mut navs, 1);
        assert_eq!(navs.same_document(key(1), A).0, requested);
        assert_ne!(navs.same_document(key(1), A).0, requested);
    }

    #[test]
    fn fail_reports_the_started_url_before_the_requested_id() {
        let mut navs = Navigations::default();
        let id = navs.start(key(1), A).0;
        let (failed, url, _) = navs.fail(key(1));
        assert_eq!((failed, url), (Some(id), Some(A.to_owned())));
        let requested = request(&mut navs, 1);
        let (failed, url, resume) = navs.fail(key(1));
        assert_eq!((failed, url), (Some(requested), None));
        assert_eq!(resumed(resume), Some(NavigationEnd::Failed));
        assert!(!navs.requested.contains_key(&key(1)));
        let (failed, url, resume) = navs.fail(key(1));
        assert_eq!((failed, url), (None, None));
        assert!(resume.is_none());
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#navigate-ua-inline
    #[test]
    fn an_error_page_commit_reuses_the_failed_navigation_id() {
        let key = key(1);
        let mut navs = Navigations::default();
        let (id, _rx) = navs.request(key.0, key.1, A, WaitCondition::Committed);
        assert_eq!(navs.start(key, A).0, id);
        let (failed, url, resume) = navs.fail(key);
        assert_eq!((failed, url), (Some(id.clone()), Some(A.to_owned())));
        assert_eq!(resumed(resume), Some(NavigationEnd::Failed));
        let (committed, resume, _) = navs.commit(key);
        assert_eq!(committed, Some(id.clone()));
        assert!(resume.is_none());
        assert_eq!(navs.loading(key, A).0, Some(id));
        assert!(!navs.failed.contains_key(&key));
    }

    // https://w3c.github.io/webdriver-bidi/#await-a-navigation
    #[test]
    fn a_committed_navigation_resumes_a_committed_waiter() {
        let key = key(1);
        let mut navs = Navigations::default();
        let (id, _rx) = navs.request(key.0, key.1, A, WaitCondition::Committed);
        assert_eq!(navs.start(key, A).0, id);
        assert_eq!(
            resumed(navs.commit(key).1),
            Some(NavigationEnd::Committed { url: A.to_owned() })
        );
    }

    // https://w3c.github.io/webdriver-bidi/#await-a-navigation
    #[test]
    fn an_interactive_waiter_resumes_at_dom_content_loaded() {
        let key = key(1);
        let mut navs = Navigations::default();
        let (id, _rx) = navs.request(key.0, key.1, A, WaitCondition::Interactive);
        assert_eq!(navs.start(key, A).0, id);
        assert!(navs.commit(key).1.is_none());
        let (loading, resume) = navs.loading(key, B);
        assert_eq!(loading, Some(id));
        assert_eq!(
            resumed(resume),
            Some(NavigationEnd::DomContentLoaded { url: B.to_owned() })
        );
    }

    // https://w3c.github.io/webdriver-bidi/#await-a-navigation
    #[test]
    fn a_complete_waiter_resumes_at_load() {
        let key = key(1);
        let mut navs = Navigations::default();
        let (id, _rx) = navs.request(key.0, key.1, A, WaitCondition::Complete);
        assert_eq!(navs.start(key, A).0, id);
        assert!(navs.commit(key).1.is_none());
        assert!(navs.loading(key, A).1.is_none());
        let (loaded, resume) = navs.loaded(key, B);
        assert_eq!(loaded, Some(id));
        assert_eq!(
            resumed(resume),
            Some(NavigationEnd::Loaded { url: B.to_owned() })
        );
    }

    // https://w3c.github.io/webdriver-bidi/#await-a-navigation
    #[test]
    fn a_finished_command_is_not_resumed() {
        let key = key(1);
        let mut navs = Navigations::default();
        let (id, _rx) = navs.request(key.0, key.1, A, WaitCondition::Complete);
        navs.start(key, A);
        navs.finish_command(&id);
        navs.commit(key);
        assert!(navs.loaded(key, A).1.is_none());
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-fragmentNavigated
    #[test]
    fn a_same_document_navigation_resumes_every_wait_condition() {
        let key = key(1);
        for condition in [
            WaitCondition::Committed,
            WaitCondition::Interactive,
            WaitCondition::Complete,
        ] {
            let mut navs = Navigations::default();
            let (id, _rx) = navs.request(key.0, key.1, B, condition);
            let (navigation, resume) = navs.same_document(key, B);
            assert_eq!(navigation, id);
            assert_eq!(
                resumed(resume),
                Some(NavigationEnd::FragmentNavigated { url: B.to_owned() })
            );
        }
    }

    #[test]
    fn request_does_not_replace_the_loading_document_id() {
        let mut navs = Navigations::default();
        let loading = navs.start(key(1), A).0;
        assert_eq!(navs.commit(key(1)).0, Some(loading.clone()));
        let requested = request(&mut navs, 1);
        assert_eq!(navs.loading(key(1), A).0, Some(loading.clone()));
        assert_eq!(navs.for_request(key(1)), Some(requested));
        let next = navs.start(key(1), B).0;
        assert_eq!(navs.commit(key(1)).0, Some(next.clone()));
        assert_eq!(navs.loading(key(1), B).0, Some(next));
        assert_ne!(navs.loading(key(1), B).0, Some(loading));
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

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-download-will-begin
    #[test]
    fn a_navigation_that_becomes_a_download_resumes_the_navigate_command() {
        let key = key(1);
        let mut navs = Navigations::default();
        let (requested, _rx) = navs.request(key.0, key.1, A, WaitCondition::Complete);
        navs.start(key, A);
        let download = browser::DownloadId::next();
        let (ids, resume) = navs.download_will_begin(key, download, B, true);
        assert_eq!(ids.navigation, Some(requested.clone()));
        assert_eq!(
            resumed(resume),
            Some(NavigationEnd::DownloadStarted { url: B.to_owned() })
        );
        assert_eq!(navs.for_request(key), None);
        let end = navs
            .download_end(download)
            .expect("the download is still tracked");
        assert_eq!(end.download, ids.download);
        assert_eq!(end.navigation, Some(requested));
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-download-will-begin
    #[test]
    fn a_hyperlink_download_leaves_the_ongoing_navigation_alone() {
        let key = key(1);
        let mut navs = Navigations::default();
        let started = navs.start(key, A).0;
        let (ids, resume) = navs.download_will_begin(key, browser::DownloadId::next(), B, false);
        assert_eq!(ids.navigation, None);
        assert!(resume.is_none());
        assert_eq!(navs.for_request(key), Some(started));
    }

    // https://w3c.github.io/webdriver-bidi/#download-id-map
    #[test]
    fn closing_a_tab_drops_its_pending_downloads() {
        let key = key(1);
        let mut navs = Navigations::default();
        let download = browser::DownloadId::next();
        let (_, resume) = navs.download_will_begin(key, download, A, false);
        assert!(resume.is_none());
        let ended = navs.discard_where(|closed| closed.0 == key.0);
        assert!(ended.is_empty());
        assert!(navs.download_end(download).is_none());
    }

    #[test]
    fn navigation_replaced_before_commit_fails() {
        let key = key(1);
        let mut navs = Navigations::default();
        let (first, _first_rx) = navs.request(key.0, key.1, A, WaitCondition::Complete);
        let (started, ended) = navs.start(key, A);
        assert_eq!(started, first);
        assert!(ended.is_empty());
        let (second, _second_rx) = navs.request(key.0, key.1, B, WaitCondition::Complete);
        let (started, mut ended) = navs.start(key, B);
        assert_eq!(started, second);
        assert_eq!(ended.len(), 1);
        let ended = ended.remove(0);
        assert_eq!(ended.id, first);
        assert_eq!(ended.url, A);
        assert_eq!(ended.outcome, NavigationOutcome::Failed);
        assert_eq!(resumed(ended.resume), Some(NavigationEnd::Failed));
    }

    #[test]
    fn a_second_start_for_the_same_url_is_a_new_navigation() {
        let key = key(1);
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
        let key = key(1);
        let mut navs = Navigations::default();
        let (requested, _rx) = navs.request(key.0, key.1, B, WaitCondition::Complete);
        let (page, ended) = navs.start(key, A);
        assert_ne!(page, requested);
        assert!(ended.is_empty());
        let (started, ended) = navs.start(key, B);
        assert_eq!(started, requested);
        assert_eq!(ended[0].id, page);
    }

    #[test]
    fn late_start_event_keeps_its_own_id() {
        let key = key(1);
        let mut navs = Navigations::default();
        let (first, _) = navs.request(key.0, key.1, A, WaitCondition::Complete);
        let (second, _) = navs.request(key.0, key.1, B, WaitCondition::Complete);
        assert_eq!(navs.start(key, A).0, first);
        let (started, ended) = navs.start(key, B);
        assert_eq!(started, second);
        assert_eq!(ended[0].id, first);
    }

    #[test]
    fn navigation_from_a_loading_document_aborts_it() {
        let key = key(1);
        let mut navs = Navigations::default();
        let (first, _first_rx) = navs.request(key.0, key.1, A, WaitCondition::Complete);
        navs.start(key, A);
        assert_eq!(navs.commit(key).0, Some(first.clone()));
        let (_, mut ended) = navs.start(key, B);
        let ended = ended.remove(0);
        assert_eq!(ended.id, first);
        assert_eq!(ended.outcome, NavigationOutcome::Aborted);
        assert_eq!(
            resumed(ended.resume),
            Some(NavigationEnd::Aborted { url: A.to_owned() })
        );
        assert_eq!(navs.loaded(key, A).0, None);
    }

    #[test]
    fn top_level_commit_ends_child_navigations() {
        let tab = TabId::new(1);
        let child = (tab, FrameId::new(3));
        let main = (tab, FrameId::MAIN);
        let mut navs = Navigations::default();
        let (child_nav, _child_rx) = navs.request(tab, child.1, B, WaitCondition::Complete);
        navs.start(child, B);
        navs.start(main, A);
        let (_, _, mut ended) = navs.commit(main);
        assert_eq!(ended.len(), 1);
        let ended = ended.remove(0);
        assert_eq!(ended.id, child_nav);
        assert_eq!(ended.frame, child.1);
        assert_eq!(resumed(ended.resume), Some(NavigationEnd::Failed));
    }

    #[test]
    fn closing_a_tab_ends_requested_navigations() {
        let tab = TabId::new(4);
        let mut navs = Navigations::default();
        let (id, _) = navs.request(tab, FrameId::MAIN, A, WaitCondition::Complete);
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
        let data =
            bidi_protocol::ToValue::to_value(&super::bidi_request_data(super::RequestData {
                request_id: browser::NetworkRequestId::new(1),
                url: "https://example.test/",
                method: "GET",
                headers: &[],
                resource_type: browser::ResourceType::Fetch,
                initiator_type: None,
                body_size: None,
                frame: FrameId::MAIN,
                timestamp_ms: 0,
                cookies: &[cookie],
            }));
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
            destination(browser::ResourceType::Document, FrameId::MAIN),
            "document",
            "a top-level navigation is a document request"
        );
        assert_eq!(
            destination(browser::ResourceType::Document, FrameId::new(3)),
            "iframe",
            "a child frame navigation is an iframe request"
        );
        assert_eq!(
            destination(browser::ResourceType::Script, FrameId::MAIN),
            "script"
        );
        assert_eq!(
            destination(browser::ResourceType::Stylesheet, FrameId::MAIN),
            "style"
        );
        assert_eq!(
            destination(browser::ResourceType::Image, FrameId::MAIN),
            "image"
        );
        assert_eq!(
            destination(browser::ResourceType::Font, FrameId::MAIN),
            "font"
        );
        assert_eq!(
            destination(browser::ResourceType::Fetch, FrameId::MAIN),
            "empty",
            "a fetch request carries the empty fetch destination"
        );
        assert_eq!(
            destination(browser::ResourceType::Ping, FrameId::MAIN),
            "empty"
        );
        assert_eq!(
            destination(browser::ResourceType::Other, FrameId::MAIN),
            "other"
        );
    }
}
