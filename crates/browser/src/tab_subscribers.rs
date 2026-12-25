use std::collections::HashMap;
use std::collections::hash_map::Entry;

use rt::SyncMutex;
use tokio::sync::mpsc;

use crate::actor::TabId;

pub(crate) struct TabSubscribers<T> {
    capacity: usize,
    senders: SyncMutex<HashMap<TabId, Vec<mpsc::Sender<T>>>>,
}

impl<T: Clone> TabSubscribers<T> {
    pub(crate) fn new(capacity: usize) -> Self {
        Self {
            capacity,
            senders: SyncMutex::new(HashMap::new()),
        }
    }

    pub(crate) fn subscribe(&self, tab: TabId) -> mpsc::Receiver<T> {
        let (sender, receiver) = mpsc::channel(self.capacity);
        self.senders.lock().entry(tab).or_default().push(sender);
        receiver
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.senders
            .lock()
            .values()
            .flatten()
            .all(mpsc::Sender::is_closed)
    }

    pub(crate) fn send(&self, tab: TabId, event: &T) {
        let mut senders = self.senders.lock();
        let Entry::Occupied(mut subscribers) = senders.entry(tab) else {
            return;
        };
        subscribers
            .get_mut()
            .retain(|subscriber| match subscriber.try_send(event.clone()) {
                Ok(()) => true,
                Err(mpsc::error::TrySendError::Full(_)) => {
                    logging::warn!(target: "browser::subscribers", "a subscriber of tab {tab} fell behind; dropped an event");
                    true
                }
                Err(mpsc::error::TrySendError::Closed(_)) => false,
            });
        if subscribers.get().is_empty() {
            subscribers.remove();
        }
    }

    pub(crate) fn remove(&self, tab: TabId) {
        self.senders.lock().remove(&tab);
    }
}
