// https://w3c.github.io/webdriver-bidi/#realm-id
// https://w3c.github.io/webdriver-bidi/#event-script-realmCreated
// https://w3c.github.io/webdriver-bidi/#event-script-realmDestroyed

use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

use bidi_protocol::script::{
    DedicatedWorkerRealmInfo, DedicatedWorkerRealmInfoType, Realm, RealmCreated, RealmDestroyed,
    RealmDestroyedParameters, RealmInfo, RealmType, ServiceWorkerRealmInfo,
    ServiceWorkerRealmInfoType, SharedWorkerRealmInfo, SharedWorkerRealmInfoType, WindowRealmInfo,
    WindowRealmInfoType,
};
use browser::{
    FrameId, SerializedOrigin, TabHandle, TabId, UserContextId, WorkerId, WorkerOwner, WorkerStart,
};
use tokio::sync::oneshot;

use crate::bidi::BidiState;
use crate::bidi::protocol::{browsing_context_id, user_context_id};

struct DocumentRealms {
    window: String,
    sandboxes: Vec<(String, String)>,
}

impl DocumentRealms {
    fn ids(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.window).chain(self.sandboxes.iter().map(|(_, id)| id))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum RealmTarget {
    Document {
        tab: TabId,
        frame: FrameId,
        sandbox: Option<String>,
    },
    // https://w3c.github.io/webdriver-bidi/#type-script-RealmInfo — a dedicated or shared worker realm has owners, not a browsing context
    Worker {
        tab: TabId,
        worker: WorkerId,
    },
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — an extension worker has no browsing context, so its realm names only the worker
    ServiceWorker {
        worker: u64,
    },
}

// https://w3c.github.io/webdriver-bidi/#type-script-RealmType
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WorkerKind {
    Dedicated,
    Shared,
}

struct WorkerRealm {
    id: String,
    kind: WorkerKind,
    url: String,
    owner: Option<String>,
    // https://html.spec.whatwg.org/multipage/workers.html#concept-workerglobalscope-owner-set
    documents: BTreeSet<FrameId>,
}

struct ServiceWorkerRealm {
    id: String,
    url: String,
}

impl WorkerRealm {
    // https://w3c.github.io/webdriver-bidi/#get-the-realm-info — Chrome and Firefox report the worker script URL as the origin; WPT expects that.
    fn info(&self) -> Option<RealmInfo> {
        match (self.kind, &self.owner) {
            (WorkerKind::Shared, _) => {
                Some(RealmInfo::SharedWorkerRealmInfo(SharedWorkerRealmInfo {
                    realm: Realm(self.id.clone()),
                    origin: self.url.clone(),
                    r#type: SharedWorkerRealmInfoType::SharedWorker,
                }))
            }
            (WorkerKind::Dedicated, Some(owner)) => Some(RealmInfo::DedicatedWorkerRealmInfo(
                DedicatedWorkerRealmInfo {
                    realm: Realm(self.id.clone()),
                    origin: self.url.clone(),
                    r#type: DedicatedWorkerRealmInfoType::DedicatedWorker,
                    owners: (Realm(owner.clone()),),
                },
            )),
            (WorkerKind::Dedicated, None) => {
                logging::warn!(
                    target: "bidi",
                    "dedicated worker realm {} has no known owner realm, so it has no realm info",
                    self.id
                );
                None
            }
        }
    }
}

pub(crate) struct WorkerAdded {
    // https://w3c.github.io/webdriver-bidi/#event-script-realmCreated
    pub(crate) owner_realm: Option<(FrameId, String)>,
    pub(crate) info: Option<RealmInfo>,
}

#[derive(Default)]
pub(crate) struct RealmRegistry {
    next: u64,
    documents: HashMap<(TabId, FrameId), DocumentRealms>,
    workers: HashMap<(TabId, WorkerId), WorkerRealm>,
    service_workers: HashMap<u64, ServiceWorkerRealm>,
    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate
    // https://w3c.github.io/webdriver-bidi/#event-script-realmDestroyed
    awaiting: HashMap<String, Vec<(u64, oneshot::Sender<()>)>>,
}

impl RealmRegistry {
    fn fresh_id(&mut self) -> String {
        self.next += 1;
        format!("realm-{}", self.next)
    }

    pub(crate) fn window(&mut self, tab: TabId, frame: FrameId) -> (String, bool) {
        if let Some(doc) = self.documents.get(&(tab, frame)) {
            return (doc.window.clone(), false);
        }
        let id = self.fresh_id();
        self.documents.insert(
            (tab, frame),
            DocumentRealms {
                window: id.clone(),
                sandboxes: Vec::new(),
            },
        );
        (id, true)
    }

    pub(crate) fn register_documents(&mut self, tab: TabId, frames: &[FrameId]) {
        for &frame in frames {
            let _ = self.window(tab, frame);
        }
    }

    // https://w3c.github.io/webdriver-bidi/#get-or-create-a-sandbox-realm
    pub(crate) fn sandbox(&mut self, tab: TabId, frame: FrameId, name: &str) -> (String, bool) {
        let _ = self.window(tab, frame);
        if let Some(doc) = self.documents.get(&(tab, frame))
            && let Some((_, id)) = doc.sandboxes.iter().find(|(n, _)| n == name)
        {
            return (id.clone(), false);
        }
        let id = self.fresh_id();
        if let Some(doc) = self.documents.get_mut(&(tab, frame)) {
            doc.sandboxes.push((name.to_owned(), id.clone()));
        }
        (id, true)
    }

    pub(crate) fn sandboxes(&self, tab: TabId, frame: FrameId) -> Vec<(String, String)> {
        self.documents
            .get(&(tab, frame))
            .map_or_else(Vec::new, |doc| doc.sandboxes.clone())
    }

    // https://w3c.github.io/webdriver-bidi/#event-script-message
    pub(crate) fn owns(&self, tab: TabId, frame: FrameId, realm: &str) -> bool {
        self.documents
            .get(&(tab, frame))
            .is_some_and(|doc| doc.ids().any(|id| id == realm))
    }

    pub(crate) fn resolve(&self, realm: &str) -> Option<RealmTarget> {
        if let Some((worker, _)) = self
            .service_workers
            .iter()
            .find(|(_, service)| service.id == realm)
        {
            // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/service_worker/service_worker_task_queue.cc — a service worker realm resolves to the worker, not a browsing context
            return Some(RealmTarget::ServiceWorker { worker: *worker });
        }
        let worker = self
            .workers
            .iter()
            .find(|(_, w)| w.id == realm)
            .map(|(&(tab, worker), _)| RealmTarget::Worker { tab, worker });
        if worker.is_some() {
            return worker;
        }
        self.documents.iter().find_map(|(&(tab, frame), doc)| {
            if doc.window == realm {
                return Some(RealmTarget::Document {
                    tab,
                    frame,
                    sandbox: None,
                });
            }
            doc.sandboxes
                .iter()
                .find(|(_, id)| id == realm)
                .map(|(name, _)| RealmTarget::Document {
                    tab,
                    frame,
                    sandbox: Some(name.clone()),
                })
        })
    }

    // https://w3c.github.io/webdriver-bidi/#event-script-realmDestroyed
    pub(crate) fn watch(&mut self, realm: &str, call: u64) -> Option<oneshot::Receiver<()>> {
        self.resolve(realm)?;
        let (sender, receiver) = oneshot::channel();
        self.awaiting
            .entry(realm.to_owned())
            .or_default()
            .push((call, sender));
        Some(receiver)
    }

    pub(crate) fn unwatch(&mut self, realm: &str, call: u64) {
        if let Some(calls) = self.awaiting.get_mut(realm) {
            calls.retain(|(id, _)| *id != call);
            if calls.is_empty() {
                self.awaiting.remove(realm);
            }
        }
    }

    fn forget(&mut self, id: &str) {
        self.awaiting.remove(id);
    }

    fn forget_document(&mut self, doc: &DocumentRealms) -> Vec<String> {
        let ids: Vec<String> = doc.ids().cloned().collect();
        for id in &ids {
            self.forget(id);
        }
        ids
    }

    fn forget_worker(&mut self, realm: WorkerRealm) -> String {
        self.forget(&realm.id);
        realm.id
    }

    // https://html.spec.whatwg.org/multipage/workers.html#run-a-worker
    fn add_worker(&mut self, tab: TabId, frame: FrameId, started: WorkerStart) -> WorkerAdded {
        if started.shared {
            if let Some(existing) = self.workers.get_mut(&(tab, started.worker)) {
                existing.documents.insert(frame);
                return WorkerAdded {
                    owner_realm: None,
                    info: None,
                };
            }
            let realm = WorkerRealm {
                id: self.fresh_id(),
                kind: WorkerKind::Shared,
                url: started.url,
                owner: None,
                documents: BTreeSet::from([frame]),
            };
            let info = realm.info();
            self.workers.insert((tab, started.worker), realm);
            return WorkerAdded {
                owner_realm: None,
                info,
            };
        }
        // https://html.spec.whatwg.org/multipage/workers.html#concept-workerglobalscope-owner-set — a nested worker's document is the one that created its parent worker, which the engine reports as this event's document.
        let (owner_realm, owner) = match started.owner {
            WorkerOwner::Worker(parent) => (
                None,
                self.workers
                    .get(&(tab, parent))
                    .map(|parent| parent.id.clone()),
            ),
            WorkerOwner::Document(doc) => {
                let (id, created) = self.window(tab, doc);
                (created.then_some((doc, id.clone())), Some(id))
            }
        };
        let realm = WorkerRealm {
            id: self.fresh_id(),
            kind: WorkerKind::Dedicated,
            url: started.url,
            owner,
            documents: BTreeSet::from([frame]),
        };
        let info = realm.info();
        self.workers.insert((tab, started.worker), realm);
        WorkerAdded { owner_realm, info }
    }

    fn add_shared_owner(&mut self, tab: TabId, worker: WorkerId, owner: FrameId) {
        if let Some(realm) = self.workers.get_mut(&(tab, worker)) {
            realm.documents.insert(owner);
        }
    }

    fn remove_worker(&mut self, tab: TabId, worker: WorkerId) -> Option<String> {
        self.workers
            .remove(&(tab, worker))
            .map(|realm| self.forget_worker(realm))
    }

    fn remove_dedicated_workers(&mut self, tab: TabId, frame: FrameId) -> Vec<String> {
        let mut gone: Vec<(WorkerId, String)> = Vec::new();
        self.workers.retain(|&(worker_tab, worker), realm| {
            if worker_tab == tab
                && realm.kind == WorkerKind::Dedicated
                && realm.documents.contains(&frame)
            {
                gone.push((worker, realm.id.clone()));
                false
            } else {
                true
            }
        });
        gone.sort_by_key(|(worker, _)| std::cmp::Reverse(*worker));
        for (_, realm) in &gone {
            self.forget(realm);
        }
        gone.into_iter().map(|(_, id)| id).collect()
    }

    fn release_shared_owners(&mut self, tab: TabId, frame: FrameId) {
        for ((worker_tab, _), realm) in &mut self.workers {
            if *worker_tab == tab && realm.kind == WorkerKind::Shared {
                realm.documents.remove(&frame);
            }
        }
    }

    fn worker_infos(&self, tab: TabId, only_frame: Option<FrameId>) -> Vec<RealmInfo> {
        let mut found: Vec<(&WorkerId, &WorkerRealm)> = self
            .workers
            .iter()
            .filter(|((t, _), realm)| {
                *t == tab && only_frame.is_none_or(|frame| realm.documents.contains(&frame))
            })
            .map(|((_, worker), realm)| (worker, realm))
            .collect();
        found.sort_by_key(|(worker, _)| **worker);
        found
            .into_iter()
            .filter_map(|(_, realm)| realm.info())
            .collect()
    }

    // https://w3c.github.io/webdriver-bidi/#type-script-RealmType — an extension service worker is a realm of type service-worker with no browsing context
    pub(crate) fn service_worker_infos(&mut self, workers: &[(u64, String)]) -> Vec<RealmInfo> {
        let mut out = Vec::with_capacity(workers.len());
        for (worker, url) in workers {
            if !self.service_workers.contains_key(worker) {
                let id = self.fresh_id();
                self.service_workers.insert(
                    *worker,
                    ServiceWorkerRealm {
                        id,
                        url: url.clone(),
                    },
                );
            }
            let Some(realm) = self.service_workers.get(worker) else {
                continue;
            };
            out.push(RealmInfo::ServiceWorkerRealmInfo(ServiceWorkerRealmInfo {
                realm: Realm(realm.id.clone()),
                origin: realm.url.clone(),
                r#type: ServiceWorkerRealmInfoType::ServiceWorker,
            }));
        }
        out
    }

    pub(crate) fn remove_frame(&mut self, tab: TabId, frame: FrameId) -> Vec<String> {
        let mut out = self.remove_dedicated_workers(tab, frame);
        self.release_shared_owners(tab, frame);
        if let Some(doc) = self.documents.remove(&(tab, frame)) {
            out.extend(self.forget_document(&doc));
        }
        out
    }

    pub(crate) fn remove_tab(&mut self, tab: TabId) -> Vec<String> {
        let mut keys: Vec<(TabId, FrameId)> = self
            .documents
            .keys()
            .filter(|(t, _)| *t == tab)
            .copied()
            .collect();
        keys.sort_by_key(|(_, frame)| *frame == FrameId::MAIN);
        let mut workers: Vec<(WorkerId, String)> = self
            .workers
            .iter()
            .filter(|((t, _), _)| *t == tab)
            .map(|(&(_, worker), realm)| (worker, realm.id.clone()))
            .collect();
        workers.sort_by_key(|(worker, _)| std::cmp::Reverse(*worker));
        let mut out: Vec<String> = Vec::with_capacity(workers.len());
        for (worker, realm) in workers {
            self.workers.remove(&(tab, worker));
            self.forget(&realm);
            out.push(realm);
        }
        for key in keys {
            if let Some(doc) = self.documents.remove(&key) {
                out.extend(self.forget_document(&doc));
            }
        }
        out
    }
}

// https://w3c.github.io/webdriver-bidi/#get-the-realm-info
pub(crate) fn window_realm_info(
    tab: TabId,
    frame: FrameId,
    user_context: &UserContextId,
    origin: &SerializedOrigin,
    realm: &str,
    sandbox: Option<&str>,
) -> RealmInfo {
    RealmInfo::WindowRealmInfo(WindowRealmInfo {
        realm: Realm(realm.to_owned()),
        origin: origin.to_string(),
        r#type: WindowRealmInfoType::Window,
        context: browsing_context_id(tab, frame),
        user_context: Some(user_context_id(user_context)),
        sandbox: sandbox.map(str::to_owned),
    })
}

// https://w3c.github.io/webdriver-bidi/#type-script-RealmType
pub(crate) const fn realm_type(info: &RealmInfo) -> RealmType {
    match info {
        RealmInfo::WindowRealmInfo(_) => RealmType::Window,
        RealmInfo::DedicatedWorkerRealmInfo(_) => RealmType::DedicatedWorker,
        RealmInfo::SharedWorkerRealmInfo(_) => RealmType::SharedWorker,
        RealmInfo::ServiceWorkerRealmInfo(_) => RealmType::ServiceWorker,
        RealmInfo::WorkerRealmInfo(_) => RealmType::Worker,
        RealmInfo::PaintWorkletRealmInfo(_) => RealmType::PaintWorklet,
        RealmInfo::AudioWorkletRealmInfo(_) => RealmType::AudioWorklet,
        RealmInfo::WorkletRealmInfo(_) => RealmType::Worklet,
    }
}

// https://w3c.github.io/webdriver-bidi/#get-the-realm-info
async fn frame_origin(tab: &TabHandle, frame: FrameId) -> SerializedOrigin {
    tab.document_origin(frame)
        .await
        .unwrap_or(SerializedOrigin::Opaque)
}

pub(crate) async fn emit_created(
    state: &Arc<BidiState>,
    tab: &TabHandle,
    frame: FrameId,
    realm: &str,
    sandbox: Option<&str>,
) {
    let origin = frame_origin(tab, frame).await;
    let info = window_realm_info(tab.id(), frame, tab.user_context(), &origin, realm, sandbox);
    state
        .emit_with_context::<RealmCreated>(Some(tab.id()), Some(tab.user_context()), &info)
        .await;
}

pub(crate) async fn emit_destroyed(
    state: &Arc<BidiState>,
    tab: TabId,
    user_context: &UserContextId,
    realms: Vec<String>,
) {
    for realm in realms {
        state
            .emit_with_context::<RealmDestroyed>(
                Some(tab),
                Some(user_context),
                &RealmDestroyedParameters {
                    realm: Realm(realm),
                },
            )
            .await;
    }
}

pub(crate) async fn on_tab_created(state: &Arc<BidiState>, tab_id: TabId) {
    let Ok(tab) = state.browser.tab(tab_id) else {
        return;
    };
    let (realm, created) = state.realms.lock().await.window(tab_id, FrameId::MAIN);
    if created {
        emit_created(state, &tab, FrameId::MAIN, &realm, None).await;
    }
}

// https://w3c.github.io/webdriver-bidi/#event-script-realmDestroyed
pub(crate) async fn register_existing(state: &Arc<BidiState>, tab: &TabHandle) {
    let infos = tab.frames().await.unwrap_or_default();
    let mut frames = infos.iter().map(|f| f.id).collect::<Vec<_>>();
    if !frames.contains(&FrameId::MAIN) {
        frames.insert(0, FrameId::MAIN);
    }
    let mut realms = state.realms.lock().await;
    realms.register_documents(tab.id(), &frames);
    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds
    for info in infos {
        for world in info.content_scripts {
            let _ = realms.sandbox(tab.id(), info.id, &world.name);
        }
    }
}

pub(crate) async fn on_tab_closed(
    state: &Arc<BidiState>,
    tab_id: TabId,
    user_context: &UserContextId,
) {
    let destroyed = state.realms.lock().await.remove_tab(tab_id);
    emit_destroyed(state, tab_id, user_context, destroyed).await;
}

// https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds — the browser records which extension worlds a frame hosts at document commit, so a realm exists for each one.
async fn document_worlds(tab: &TabHandle, frame: FrameId) -> Vec<String> {
    tab.frames().await.map_or_else(
        |_| Vec::new(),
        |frames| {
            frames
                .into_iter()
                .find(|info| info.id == frame)
                .map_or_else(Vec::new, |info| {
                    info.content_scripts
                        .into_iter()
                        .map(|world| world.name)
                        .collect()
                })
        },
    )
}

// https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds — a content-script world is a named window realm, as Chrome reports it.
pub(crate) async fn on_content_script_world(
    state: &Arc<BidiState>,
    tab: &TabHandle,
    frame: FrameId,
    name: &str,
) {
    let (realm, created) = state.realms.lock().await.sandbox(tab.id(), frame, name);
    if created {
        emit_created(state, tab, frame, &realm, Some(name)).await;
    }
}

// https://html.spec.whatwg.org/multipage/document-lifecycle.html#unload-a-document
pub(crate) async fn on_document_committed(state: &Arc<BidiState>, tab: &TabHandle, frame: FrameId) {
    let tab_id = tab.id();
    let (destroyed, realm) = {
        let mut realms = state.realms.lock().await;
        let destroyed = if frame == FrameId::MAIN {
            realms.remove_tab(tab_id)
        } else {
            realms.remove_frame(tab_id, frame)
        };
        let (realm, _) = realms.window(tab_id, frame);
        (destroyed, realm)
    };
    emit_destroyed(state, tab_id, tab.user_context(), destroyed).await;
    emit_created(state, tab, frame, &realm, None).await;
    for name in document_worlds(tab, frame).await {
        on_content_script_world(state, tab, frame, &name).await;
    }
}

pub(crate) async fn on_frame_attached(state: &Arc<BidiState>, tab: &TabHandle, frame: FrameId) {
    let (realm, created) = state.realms.lock().await.window(tab.id(), frame);
    if created {
        emit_created(state, tab, frame, &realm, None).await;
    }
}

pub(crate) async fn on_frame_detached(state: &Arc<BidiState>, tab: &TabHandle, frame: FrameId) {
    let destroyed = state.realms.lock().await.remove_frame(tab.id(), frame);
    emit_destroyed(state, tab.id(), tab.user_context(), destroyed).await;
}

pub(crate) async fn tab_realms(
    state: &Arc<BidiState>,
    tab: &TabHandle,
    only_frame: Option<FrameId>,
) -> Vec<RealmInfo> {
    let ids = match only_frame {
        Some(frame) => vec![frame],
        None => tab.frames().await.map_or_else(
            |_| Vec::new(),
            |frames| frames.into_iter().map(|f| f.id).collect(),
        ),
    };
    let mut frames = Vec::with_capacity(ids.len());
    for frame in ids {
        frames.push((frame, frame_origin(tab, frame).await));
    }
    let mut out = Vec::new();
    let mut realms = state.realms.lock().await;
    for (frame, origin) in frames {
        let (window, _) = realms.window(tab.id(), frame);
        out.push(window_realm_info(
            tab.id(),
            frame,
            tab.user_context(),
            &origin,
            &window,
            None,
        ));
        for (name, id) in realms.sandboxes(tab.id(), frame) {
            out.push(window_realm_info(
                tab.id(),
                frame,
                tab.user_context(),
                &origin,
                &id,
                Some(&name),
            ));
        }
    }
    out.extend(realms.worker_infos(tab.id(), only_frame));
    out
}

// https://w3c.github.io/webdriver-bidi/#event-script-realmCreated
pub(crate) async fn on_worker_started(
    state: &Arc<BidiState>,
    tab: &TabHandle,
    frame: FrameId,
    started: WorkerStart,
) {
    let added = state
        .realms
        .lock()
        .await
        .add_worker(tab.id(), frame, started);
    if let Some((owner_frame, realm)) = added.owner_realm {
        emit_created(state, tab, owner_frame, &realm, None).await;
    }
    if let Some(info) = added.info {
        state
            .emit_with_context::<RealmCreated>(Some(tab.id()), Some(tab.user_context()), &info)
            .await;
    }
}

// https://html.spec.whatwg.org/multipage/workers.html#concept-workerglobalscope-owner-set
pub(crate) async fn on_worker_owner_added(
    state: &Arc<BidiState>,
    tab: &TabHandle,
    worker: WorkerId,
    document: FrameId,
) {
    state
        .realms
        .lock()
        .await
        .add_shared_owner(tab.id(), worker, document);
}

// https://w3c.github.io/webdriver-bidi/#event-script-realmDestroyed
pub(crate) async fn on_worker_stopped(state: &Arc<BidiState>, tab: &TabHandle, worker: WorkerId) {
    let removed = state.realms.lock().await.remove_worker(tab.id(), worker);
    if let Some(realm) = removed {
        emit_destroyed(state, tab.id(), tab.user_context(), vec![realm]).await;
    }
}

// https://w3c.github.io/webdriver-bidi/#event-script-realmCreated
pub(crate) async fn emit_existing(state: &Arc<BidiState>, tabs: &[TabId]) {
    for &tab_id in tabs {
        let Ok(tab) = state.browser.tab(tab_id) else {
            continue;
        };
        for info in tab_realms(state, &tab, None).await {
            state.send_event::<RealmCreated>(&info);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn realm_id(info: &RealmInfo) -> &str {
        match info {
            RealmInfo::WindowRealmInfo(info) => &info.realm.0,
            RealmInfo::DedicatedWorkerRealmInfo(info) => &info.realm.0,
            RealmInfo::SharedWorkerRealmInfo(info) => &info.realm.0,
            RealmInfo::ServiceWorkerRealmInfo(info) => &info.realm.0,
            RealmInfo::WorkerRealmInfo(info) => &info.realm.0,
            RealmInfo::PaintWorkletRealmInfo(info) => &info.realm.0,
            RealmInfo::AudioWorkletRealmInfo(info) => &info.realm.0,
            RealmInfo::WorkletRealmInfo(info) => &info.realm.0,
        }
    }

    fn owner(info: &RealmInfo) -> Option<&str> {
        match info {
            RealmInfo::DedicatedWorkerRealmInfo(info) => Some(&info.owners.0.0),
            _ => None,
        }
    }

    #[test]
    fn new_document_gets_fresh_realm_ids() {
        let tab = TabId::new(1);
        let mut reg = RealmRegistry::default();
        let (first, created) = reg.window(tab, FrameId::MAIN);
        assert!(created);
        let (sandbox, created) = reg.sandbox(tab, FrameId::MAIN, "s");
        assert!(created);
        assert_eq!(
            reg.sandbox(tab, FrameId::MAIN, "s"),
            (sandbox.clone(), false)
        );
        let destroyed = reg.remove_tab(tab);
        assert_eq!(destroyed, vec![first.clone(), sandbox]);
        assert!(reg.resolve(&first).is_none());
        let (second, created) = reg.window(tab, FrameId::MAIN);
        assert!(created);
        assert_ne!(first, second);
    }

    #[test]
    fn resolve_finds_window_and_sandbox() {
        let tab = TabId::new(2);
        let frame = FrameId::new(5);
        let mut reg = RealmRegistry::default();
        let (window, _) = reg.window(tab, frame);
        let (sandbox, _) = reg.sandbox(tab, frame, "box");
        assert_eq!(
            reg.resolve(&window),
            Some(RealmTarget::Document {
                tab,
                frame,
                sandbox: None
            })
        );
        assert_eq!(
            reg.resolve(&sandbox),
            Some(RealmTarget::Document {
                tab,
                frame,
                sandbox: Some("box".to_owned())
            })
        );
        assert!(reg.resolve("realm-unknown").is_none());
    }

    // https://w3c.github.io/webdriver-bidi/#get-the-realm-info
    #[test]
    fn realm_info_serializes_the_document_origin() {
        let user_context = UserContextId::default();
        let tuple = SerializedOrigin::parse("http://example.com").expect("origin");
        let info = window_realm_info(
            TabId::new(1),
            FrameId::new(2),
            &user_context,
            &tuple,
            "realm-1",
            None,
        );
        let info = bidi_protocol::ToValue::to_value(&info);
        assert_eq!(info["origin"], "http://example.com");
        let info = window_realm_info(
            TabId::new(1),
            FrameId::new(2),
            &user_context,
            &SerializedOrigin::Opaque,
            "realm-2",
            Some("box"),
        );
        let info = bidi_protocol::ToValue::to_value(&info);
        assert_eq!(info["origin"], "null");
        assert_eq!(info["sandbox"], "box");
    }

    // https://w3c.github.io/webdriver-bidi/#event-script-message
    #[test]
    fn only_a_realm_of_the_same_document_is_owned() {
        let tab = TabId::new(2);
        let frame = FrameId::new(5);
        let other = FrameId::new(6);
        let mut reg = RealmRegistry::default();
        let (window, _) = reg.window(tab, frame);
        let (sandbox, _) = reg.sandbox(tab, frame, "box");
        let (sibling, _) = reg.window(tab, other);
        assert!(reg.owns(tab, frame, &window));
        assert!(reg.owns(tab, frame, &sandbox));
        assert!(
            !reg.owns(tab, frame, &sibling),
            "a realm of another frame is not this document's"
        );
        assert!(!reg.owns(tab, frame, "realm-unknown"));
    }

    #[test]
    fn registered_documents_are_destroyed_with_their_tab() {
        let tab = TabId::new(6);
        let child = FrameId::new(2);
        let mut reg = RealmRegistry::default();
        reg.register_documents(tab, &[FrameId::MAIN, child]);
        let (top, created) = reg.window(tab, FrameId::MAIN);
        assert!(!created);
        let (inner, created) = reg.window(tab, child);
        assert!(!created);
        reg.register_documents(tab, &[FrameId::MAIN, child]);
        assert_eq!(reg.remove_tab(tab), vec![inner, top]);
    }

    #[test]
    fn remove_tab_reports_child_frames_before_top_level() {
        let tab = TabId::new(3);
        let mut reg = RealmRegistry::default();
        let (top, _) = reg.window(tab, FrameId::MAIN);
        let (child, _) = reg.window(tab, FrameId::new(9));
        let other = reg.window(TabId::new(4), FrameId::MAIN).0;
        assert_eq!(reg.remove_tab(tab), vec![child, top]);
        assert!(reg.resolve(&other).is_some());
    }

    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate
    // https://w3c.github.io/webdriver-bidi/#event-script-realmDestroyed
    #[test]
    fn awaited_calls_end_when_their_realm_is_destroyed() {
        let tab = TabId::new(7);
        let child = FrameId::new(3);
        let mut reg = RealmRegistry::default();
        let (top, _) = reg.window(tab, FrameId::MAIN);
        let (sandbox, _) = reg.sandbox(tab, child, "box");
        let mut top_call = reg.watch(&top, 1).expect("live realm");
        let mut finished = reg.watch(&top, 2).expect("live realm");
        let mut sandbox_call = reg.watch(&sandbox, 3).expect("live realm");
        assert!(reg.watch("realm-unknown", 4).is_none());

        reg.unwatch(&top, 2);
        assert!(finished.try_recv().is_err());
        reg.remove_frame(tab, child);
        assert!(matches!(
            sandbox_call.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        assert!(matches!(
            top_call.try_recv(),
            Err(oneshot::error::TryRecvError::Empty)
        ));
        reg.remove_tab(tab);
        assert!(matches!(
            top_call.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
        assert!(reg.watch(&top, 5).is_none());
    }

    fn started(worker: u64, owner: WorkerOwner, shared: bool) -> WorkerStart {
        WorkerStart {
            worker: WorkerId::new(worker),
            owner,
            url: format!("https://example.test/w{worker}.js"),
            shared,
        }
    }

    #[test]
    fn dedicated_workers_are_owned_by_their_creator_realm() {
        let tab = TabId::new(7);
        let mut reg = RealmRegistry::default();
        let (window, _) = reg.window(tab, FrameId::MAIN);
        let outer = reg
            .add_worker(
                tab,
                FrameId::MAIN,
                started(1, WorkerOwner::Document(FrameId::MAIN), false),
            )
            .info
            .expect("a dedicated worker realm");
        assert_eq!(realm_type(&outer), RealmType::DedicatedWorker);
        let RealmInfo::DedicatedWorkerRealmInfo(dedicated) = &outer else {
            panic!("a dedicated worker realm");
        };
        assert_eq!(dedicated.origin, "https://example.test/w1.js");
        assert_eq!(owner(&outer), Some(window.as_str()));
        let nested = reg
            .add_worker(
                tab,
                FrameId::MAIN,
                started(2, WorkerOwner::Worker(WorkerId::new(1)), false),
            )
            .info
            .expect("a nested dedicated worker realm");
        assert_eq!(owner(&nested), Some(realm_id(&outer)));
        let shared = reg
            .add_worker(
                tab,
                FrameId::MAIN,
                started(3, WorkerOwner::Document(FrameId::MAIN), true),
            )
            .info
            .expect("a shared worker realm");
        assert_eq!(realm_type(&shared), RealmType::SharedWorker);
        assert_eq!(owner(&shared), None, "a shared worker lists no owners");
        let realm = realm_id(&outer);
        assert_eq!(
            reg.resolve(realm),
            Some(RealmTarget::Worker {
                tab,
                worker: WorkerId::new(1),
            })
        );
        assert!(reg.worker_infos(tab, Some(FrameId::new(5))).is_empty());
        assert_eq!(reg.worker_infos(tab, Some(FrameId::MAIN)).len(), 3);
        assert_eq!(
            reg.remove_worker(tab, WorkerId::new(1)).as_deref(),
            Some(realm)
        );
        assert_eq!(
            reg.remove_worker(tab, WorkerId::new(1)),
            None,
            "a worker stops once"
        );
        assert!(reg.resolve(realm).is_none());
    }

    // https://w3c.github.io/webdriver-bidi/#event-script-realmCreated
    #[test]
    fn a_worker_of_an_unregistered_document_creates_its_window_realm() {
        let tab = TabId::new(11);
        let frame = FrameId::new(4);
        let mut reg = RealmRegistry::default();
        let added = reg.add_worker(tab, frame, started(1, WorkerOwner::Document(frame), false));
        let (owner_frame, window) = added.owner_realm.expect("the document's realm");
        assert_eq!(owner_frame, frame);
        assert_eq!(reg.window(tab, frame), (window.clone(), false));
        let info = added.info.expect("a dedicated worker realm");
        assert_eq!(owner(&info), Some(window.as_str()));
        let orphan = reg.add_worker(
            tab,
            frame,
            started(2, WorkerOwner::Worker(WorkerId::new(99)), false),
        );
        assert!(
            orphan.info.is_none(),
            "a dedicated worker realm without an owner realm has no realm info"
        );
        assert_eq!(reg.worker_infos(tab, Some(frame)).len(), 1);
    }

    #[test]
    fn workers_are_destroyed_before_their_document() {
        let tab = TabId::new(8);
        let child = FrameId::new(4);
        let mut reg = RealmRegistry::default();
        let (top, _) = reg.window(tab, FrameId::MAIN);
        let (inner, _) = reg.window(tab, child);
        let realm_of = |info: RealmInfo| realm_id(&info).to_owned();
        let in_child = realm_of(
            reg.add_worker(tab, child, started(1, WorkerOwner::Document(child), false))
                .info
                .expect("a dedicated worker realm"),
        );
        let in_top = realm_of(
            reg.add_worker(
                tab,
                FrameId::MAIN,
                started(2, WorkerOwner::Document(FrameId::MAIN), false),
            )
            .info
            .expect("a dedicated worker realm"),
        );
        assert_eq!(reg.remove_frame(tab, child), vec![in_child, inner]);
        assert_eq!(reg.remove_tab(tab), vec![in_top, top]);
    }

    // https://html.spec.whatwg.org/multipage/workers.html#shared-worker-creation-steps
    #[test]
    fn a_frame_leaving_keeps_a_shared_worker_alive_for_its_other_documents() {
        let tab = TabId::new(9);
        let creator = FrameId::new(2);
        let user = FrameId::new(3);
        let mut reg = RealmRegistry::default();
        let (creator_window, _) = reg.window(tab, creator);
        let _ = reg.window(tab, user);
        let shared = reg
            .add_worker(
                tab,
                creator,
                started(1, WorkerOwner::Document(creator), true),
            )
            .info
            .expect("a shared worker realm");
        let realm = realm_id(&shared).to_owned();
        reg.add_shared_owner(tab, WorkerId::new(1), user);
        assert_eq!(reg.worker_infos(tab, Some(creator)).len(), 1);
        assert_eq!(reg.worker_infos(tab, Some(user)).len(), 1);

        assert_eq!(reg.remove_frame(tab, creator), vec![creator_window]);
        assert!(reg.resolve(&realm).is_some(), "the shared worker lives on");
        assert_eq!(reg.worker_infos(tab, Some(user)).len(), 1);
        assert_eq!(reg.worker_infos(tab, Some(creator)).len(), 0);
    }

    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate
    // https://w3c.github.io/webdriver-bidi/#event-script-realmDestroyed
    #[test]
    fn a_stopped_worker_releases_its_awaited_calls() {
        let tab = TabId::new(10);
        let mut reg = RealmRegistry::default();
        let _ = reg.window(tab, FrameId::MAIN);
        let worker = reg
            .add_worker(
                tab,
                FrameId::MAIN,
                started(1, WorkerOwner::Document(FrameId::MAIN), false),
            )
            .info
            .expect("a dedicated worker realm");
        let realm = realm_id(&worker);
        let mut awaited = reg.watch(realm, 1).expect("live worker realm");
        assert_eq!(
            reg.remove_worker(tab, WorkerId::new(1)).as_deref(),
            Some(realm)
        );
        assert!(matches!(
            awaited.try_recv(),
            Err(oneshot::error::TryRecvError::Closed)
        ));
    }
}
