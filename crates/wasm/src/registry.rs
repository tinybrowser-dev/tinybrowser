use rt::SyncMutex;
use std::collections::BTreeMap;
use std::sync::Arc;

use crate::bindings::exports::tinybrowser::browser::engine::SnapshotUserContext;
use crate::context::ContextState;
use crate::tab::TabState;

pub(crate) struct Registry {
    contexts: SyncMutex<BTreeMap<String, Arc<ContextState>>>,
    tabs: SyncMutex<BTreeMap<u64, Arc<TabState>>>,
}

impl Registry {
    pub(crate) fn new() -> Self {
        Self {
            contexts: SyncMutex::new(BTreeMap::new()),
            tabs: SyncMutex::new(BTreeMap::new()),
        }
    }

    pub(crate) fn insert_context(&self, context: Arc<ContextState>) {
        self.contexts
            .lock()
            .insert(context.id().as_str().to_owned(), context);
    }

    pub(crate) fn context(&self, id: &str) -> Option<Arc<ContextState>> {
        self.contexts.lock().get(id).cloned()
    }

    pub(crate) fn context_ids(&self) -> Vec<String> {
        self.contexts.lock().keys().cloned().collect()
    }

    pub(crate) fn remove_context(&self, id: &str) {
        self.contexts.lock().remove(id);
        self.tabs
            .lock()
            .retain(|_, tab| tab.user_context().as_str() != id);
    }

    pub(crate) fn insert_tab(&self, tab: Arc<TabState>) {
        self.tabs.lock().insert(tab.id(), tab);
    }

    pub(crate) fn tab(&self, id: u64) -> Option<Arc<TabState>> {
        self.tabs.lock().get(&id).cloned()
    }

    pub(crate) fn contains_tab(&self, id: u64) -> bool {
        self.tabs.lock().contains_key(&id)
    }

    pub(crate) fn tab_ids_in(&self, user_context: &str) -> Vec<u64> {
        self.tabs
            .lock()
            .values()
            .filter(|tab| tab.user_context().as_str() == user_context)
            .map(|tab| tab.id())
            .collect()
    }

    pub(crate) fn remove_tab(&self, id: u64) {
        self.tabs.lock().remove(&id);
    }

    pub(crate) fn sync_lifecycle(&self) {
        let contexts: Vec<Arc<ContextState>> = self.contexts.lock().values().cloned().collect();
        for context in contexts {
            context.drain_lifecycle(self);
        }
    }

    pub(crate) fn context_count(&self) -> u32 {
        u32::try_from(self.contexts.lock().len()).unwrap_or(u32::MAX)
    }

    pub(crate) fn tab_count(&self) -> u32 {
        u32::try_from(self.tabs.lock().len()).unwrap_or(u32::MAX)
    }

    pub(crate) fn manifest(&self) -> Vec<SnapshotUserContext> {
        self.context_ids()
            .into_iter()
            .map(|id| SnapshotUserContext {
                tabs: self.tab_ids_in(&id),
                id,
            })
            .collect()
    }
}
