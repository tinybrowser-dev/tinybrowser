// https://html.spec.whatwg.org/multipage/web-messaging.html#broadcasting-to-other-browsing-contexts

use rt::SyncMutex;
use std::sync::{Arc, Weak};

use renderer::{FrameId, StorageKey, StorageKind};

use crate::wire::RendererAssignmentId;

#[derive(Clone, Debug)]
pub(crate) struct BroadcastMessage {
    pub(crate) origin: StorageKey,
    pub(crate) name: String,
    pub(crate) payload: String,
    pub(crate) source: (RendererAssignmentId, u64),
}

#[derive(Clone, Debug)]
pub(crate) struct StorageBroadcast {
    pub(crate) origin: StorageKey,
    pub(crate) kind: StorageKind,
    pub(crate) key: Option<String>,
    pub(crate) old_value: Option<String>,
    pub(crate) new_value: Option<String>,
    pub(crate) url: String,
    pub(crate) source: Option<(RendererAssignmentId, FrameId)>,
}

#[derive(Clone, Debug)]
pub(crate) enum ContextEvent {
    Storage(StorageBroadcast),
    Broadcast(BroadcastMessage),
}

impl ContextEvent {
    pub(crate) fn origin(&self) -> &StorageKey {
        match self {
            Self::Storage(event) => &event.origin,
            Self::Broadcast(message) => &message.origin,
        }
    }
}

pub(crate) type EventSink = Box<dyn Fn(&ContextEvent) -> bool + Send + Sync>;

#[derive(Default)]
pub(crate) struct RendererEventHub {
    listeners: SyncMutex<Listeners>,
}

#[derive(Default)]
struct Listeners {
    next: u64,
    sinks: Vec<(u64, EventSink)>,
}

#[must_use = "dropping the subscription unsubscribes its sink"]
pub(crate) struct EventSubscription {
    hub: Weak<RendererEventHub>,
    id: u64,
}

impl Drop for EventSubscription {
    fn drop(&mut self) {
        if let Some(hub) = self.hub.upgrade() {
            hub.unsubscribe(self.id);
        }
    }
}

impl RendererEventHub {
    pub(crate) fn subscribe(self: &Arc<Self>, sink: EventSink) -> EventSubscription {
        let mut listeners = self.listeners.lock();
        let id = listeners.next;
        listeners.next += 1;
        listeners.sinks.push((id, sink));
        EventSubscription {
            hub: Arc::downgrade(self),
            id,
        }
    }

    fn unsubscribe(&self, id: u64) {
        let removed: Vec<EventSink> = {
            let mut listeners = self.listeners.lock();
            let (removed, kept) = std::mem::take(&mut listeners.sinks)
                .into_iter()
                .partition(|(listener, _)| *listener == id);
            listeners.sinks = kept;
            removed.into_iter().map(|(_, sink)| sink).collect()
        };
        drop(removed);
    }

    pub(crate) fn broadcast(&self, event: &ContextEvent) {
        let removed: Vec<EventSink> = {
            let mut listeners = self.listeners.lock();
            let (kept, removed) = std::mem::take(&mut listeners.sinks)
                .into_iter()
                .partition(|(_, listener)| listener(event));
            listeners.sinks = kept;
            removed.into_iter().map(|(_, sink)| sink).collect()
        };
        drop(removed);
    }

    #[cfg(test)]
    pub(crate) fn listener_count(&self) -> usize {
        self.listeners.lock().sinks.len()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::RendererEventHub;

    // https://html.spec.whatwg.org/multipage/web-messaging.html#broadcasting-to-other-browsing-contexts
    #[test]
    fn dropping_a_subscription_removes_its_sink() {
        let hub = Arc::new(RendererEventHub::default());
        let kept = hub.subscribe(Box::new(|_| true));
        let dropped = hub.subscribe(Box::new(|_| true));
        assert_eq!(hub.listener_count(), 2);
        drop(dropped);
        assert_eq!(
            hub.listener_count(),
            1,
            "only the live subscription keeps a sink"
        );
        drop(kept);
        assert_eq!(hub.listener_count(), 0);
    }
}
