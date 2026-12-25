use std::collections::{BTreeMap, HashSet};

use rquickjs::{Function, Object, Persistent};

use crate::documents::{DocumentStore, JournalEntry};
use crate::dom::tree::NodeId;
use crate::protocol::ExecutionTarget;

use super::world::{
    NodeReference, Observation, ObserverOptions, ObserverState, ReadyObserver, RecordData,
    inclusive_ancestors, match_observation, observes_region,
};

// https://dom.spec.whatwg.org/#mutation-observers
#[derive(Default)]
pub(crate) struct MutationObservers {
    observers: BTreeMap<u64, ObserverState>,
    next_id: u64,
    next_registration: u64,
    pending: Vec<u64>,
    pending_ids: HashSet<u64>,
    pub(crate) scheduled: bool,
    // https://html.spec.whatwg.org/multipage/custom-elements.html#custom-element-reactions
    custom_element_changes: Option<Vec<JournalEntry>>,
}

impl MutationObservers {
    pub(crate) fn create(
        &mut self,
        owner: ExecutionTarget,
        callback: Persistent<Function<'static>>,
    ) -> u64 {
        self.next_id += 1;
        let id = self.next_id;
        self.observers.insert(
            id,
            ObserverState {
                owner,
                callback,
                object: None,
                observations: BTreeMap::new(),
                transient: BTreeMap::new(),
                queue: Vec::new(),
            },
        );
        id
    }

    // https://dom.spec.whatwg.org/#dom-mutationobserver-observe
    pub(crate) fn observe(
        &mut self,
        id: u64,
        target: NodeReference,
        options: ObserverOptions,
        object: Persistent<Object<'static>>,
        documents: &mut DocumentStore,
    ) {
        self.drain(documents);
        if let Some(observer) = self.observers.get_mut(&id) {
            if let Some(existing) = observer.observations.get_mut(&target) {
                let order = existing.order;
                existing.options = options;
                // https://dom.spec.whatwg.org/#dom-mutationobserver-observe
                observer
                    .transient
                    .retain(|(_, transient_order), _| *transient_order != order);
            } else {
                self.next_registration += 1;
                observer.observations.insert(
                    target,
                    Observation {
                        options,
                        order: self.next_registration,
                    },
                );
            }
            observer.object = Some(object);
            if let Some(parsed) = documents.get_mut(target.scope().document_id()) {
                parsed.document.set_recording(true);
            }
        }
    }

    // https://dom.spec.whatwg.org/#dom-mutationobserver-disconnect
    pub(crate) fn disconnect(&mut self, id: u64, documents: &mut DocumentStore) {
        self.drain(documents);
        if let Some(observer) = self.observers.get_mut(&id) {
            observer.queue.clear();
            observer.observations.clear();
            observer.transient.clear();
            observer.object = None;
        }
        self.refresh_recording(documents);
    }

    // https://dom.spec.whatwg.org/#dom-mutationobserver-takerecords
    pub(crate) fn take_records(
        &mut self,
        id: u64,
        documents: &mut DocumentStore,
    ) -> Vec<RecordData> {
        self.drain(documents);
        self.observers
            .get_mut(&id)
            .map_or_default(|observer| std::mem::take(&mut observer.queue))
    }

    pub(crate) fn forget_owner(&mut self, owner: ExecutionTarget, documents: &mut DocumentStore) {
        self.drain(documents);
        self.observers.retain(|_, observer| observer.owner != owner);
        self.pending.retain(|id| self.observers.contains_key(id));
        self.pending_ids
            .retain(|id| self.observers.contains_key(id));
        self.refresh_recording(documents);
    }

    // https://html.spec.whatwg.org/multipage/custom-elements.html#custom-element-reactions
    pub(crate) fn record_custom_element_changes(
        &mut self,
        wanted: bool,
        documents: &mut DocumentStore,
    ) {
        if wanted == self.custom_element_changes.is_some() {
            return;
        }
        self.drain(documents);
        self.custom_element_changes = wanted.then(Vec::new);
        documents.set_recording_all(wanted);
        self.refresh_recording(documents);
    }

    pub(crate) fn take_custom_element_changes(
        &mut self,
        documents: &mut DocumentStore,
    ) -> Vec<JournalEntry> {
        self.drain(documents);
        self.custom_element_changes
            .as_mut()
            .map_or_default(std::mem::take)
    }

    pub(crate) fn has_custom_element_changes(&self) -> bool {
        self.custom_element_changes
            .as_ref()
            .is_some_and(|changes| !changes.is_empty())
    }

    fn refresh_recording(&self, documents: &mut DocumentStore) {
        for parsed in documents.values_mut() {
            let id = parsed.id;
            let watched = self.custom_element_changes.is_some()
                || self.observers.values().any(|observer| {
                    observer
                        .observations
                        .keys()
                        .any(|target| target.scope().document_id() == id)
                });
            parsed.document.set_recording(watched);
        }
    }

    // https://dom.spec.whatwg.org/#queue-a-mutation-record — notifies interested observers in ancestor/registration order per DOM rather than Chromium's creation-priority sort
    pub(crate) fn drain(&mut self, documents: &mut DocumentStore) -> (usize, bool) {
        if self.custom_element_changes.is_none()
            && !self
                .observers
                .values()
                .any(|observer| !observer.observations.is_empty() || !observer.transient.is_empty())
        {
            return (0, false);
        }
        let mut mutations = Vec::new();
        for parsed in documents.values_mut() {
            if parsed.document.side.journal.is_empty() {
                continue;
            }
            let id = parsed.id;
            mutations.extend(
                std::mem::take(&mut parsed.document.side.journal)
                    .into_iter()
                    .map(|(position, entry)| (position, id, entry)),
            );
        }
        if mutations.is_empty() {
            return (0, false);
        }
        mutations.sort_unstable_by_key(|(position, _, _)| *position);
        let queued = mutations.len();
        let mut observed = false;
        let mut interested: Vec<(usize, u64, u64, RecordData)> = Vec::new();
        for (_, document, entry) in mutations {
            if let Some(parsed) = documents.get(document) {
                interested.extend(self.observers.iter().filter_map(|(&id, observer)| {
                    match_observation(&parsed.document.base, document, observer, &entry)
                        .map(|(depth, order, record)| (depth, order, id, record))
                }));
                if interested.is_empty() && !observed {
                    observed = self.observers.values().any(|observer| {
                        observes_region(&parsed.document.base, document, observer, &entry)
                    });
                }
                // https://dom.spec.whatwg.org/#queue-a-mutation-record — notifies interested observers in ancestor/registration order per DOM rather than Chromium's creation-priority sort
                interested.sort_by_key(|(depth, order, _, _)| (*depth, *order));
                for (_, _, id, record) in interested.drain(..) {
                    if let Some(observer) = self.observers.get_mut(&id) {
                        observer.queue.push(record);
                    }
                    if self.pending_ids.insert(id) {
                        self.pending.push(id);
                    }
                }
                self.register_transients(&parsed.document.base, document, &entry);
            }
            if let Some(changes) = &mut self.custom_element_changes
                && !matches!(entry, JournalEntry::CharacterData { .. })
            {
                changes.push(entry);
            }
        }
        (queued, observed)
    }

    // https://dom.spec.whatwg.org/#mutation-observers
    fn register_transients(
        &mut self,
        base: &blitz_dom::BaseDocument,
        document: u32,
        entry: &JournalEntry,
    ) {
        let JournalEntry::ChildList {
            target, removed, ..
        } = entry
        else {
            return;
        };
        if removed.is_empty() {
            return;
        }
        if target.document != document {
            return;
        }
        let mut sources: Vec<(u64, ObserverOptions, u64)> = Vec::new();
        for (&id, observer) in &self.observers {
            sources.extend(
                inclusive_ancestors(base, *target)
                    .flat_map(|ancestor| observer.registered_on(ancestor))
                    .filter(|observation| observation.options.subtree)
                    .map(|observation| (id, observation.options.clone(), observation.order)),
            );
        }
        for (id, options, order) in sources {
            let Some(observer) = self.observers.get_mut(&id) else {
                continue;
            };
            for removed_id in removed {
                let root = NodeReference::Tree(NodeId {
                    document: removed_id.document,
                    node: removed_id.node,
                });
                observer
                    .transient
                    .entry((root, order))
                    .or_insert_with(|| Observation {
                        options: options.clone(),
                        order,
                    });
            }
        }
    }

    pub(crate) fn needs_notification(&self) -> bool {
        !self.scheduled && !self.pending.is_empty()
    }

    // https://dom.spec.whatwg.org/#notify-mutation-observers
    pub(crate) fn begin_notification(&mut self, documents: &mut DocumentStore) -> Vec<u64> {
        self.drain(documents);
        self.scheduled = false;
        // https://dom.spec.whatwg.org/#notify-mutation-observers
        for observer in self.observers.values_mut() {
            observer.transient.clear();
        }
        self.pending_ids.clear();
        std::mem::take(&mut self.pending)
    }

    pub(crate) fn delivery(&mut self, id: u64) -> Option<ReadyObserver> {
        let observer = self.observers.get_mut(&id)?;
        let records = std::mem::take(&mut observer.queue);
        if records.is_empty() {
            return None;
        }
        Some(ReadyObserver {
            callback: observer.callback.clone(),
            object: observer.object.clone()?,
            records,
        })
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub(crate) fn collect_roots(&self, out: &mut Vec<NodeId>) {
        for observer in self.observers.values() {
            out.extend(observer.observations.keys().map(|target| target.scope()));
            out.extend(observer.transient.keys().map(|(target, _)| target.scope()));
            for record in &observer.queue {
                out.push(record.target.0);
                out.extend(record.added.iter().map(|handle| handle.0));
                out.extend(record.removed.iter().map(|handle| handle.0));
                if let Some(previous) = record.previous {
                    out.push(previous.0);
                }
                if let Some(next) = record.next {
                    out.push(next.0);
                }
            }
        }
        if let Some(changes) = &self.custom_element_changes {
            for entry in changes {
                match entry {
                    JournalEntry::ChildList {
                        target,
                        added,
                        removed,
                        previous,
                        next,
                    } => {
                        out.push(*target);
                        out.extend(added.iter().copied());
                        out.extend(removed.iter().copied());
                        if let Some(previous) = previous {
                            out.push(*previous);
                        }
                        if let Some(next) = next {
                            out.push(*next);
                        }
                    }
                    JournalEntry::Attributes { target, .. }
                    | JournalEntry::CharacterData { target, .. } => out.push(*target),
                    JournalEntry::Adopted { node, old_document } => {
                        out.push(*node);
                        out.push(*old_document);
                    }
                }
            }
        }
    }
}
