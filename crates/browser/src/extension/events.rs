use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use ::extensions::{ExtensionApiEvent, ExtensionId};

use crate::wire::RendererAssignmentId;

pub(crate) type ExtensionEventSink = Box<dyn Fn(&ExtensionApiEvent) -> bool + Send + Sync>;

#[derive(Default)]
pub(crate) struct ExtensionEventHub {
    next: AtomicU64,
    listeners: Mutex<BTreeMap<u64, Listener>>,
}

struct Listener {
    extension: ExtensionId,
    assignment: RendererAssignmentId,
    sink: ExtensionEventSink,
}

#[must_use = "dropping the subscription unsubscribes its sink"]
pub(crate) struct ExtensionEventSubscription {
    hub: Weak<ExtensionEventHub>,
    id: u64,
}

impl Drop for ExtensionEventSubscription {
    fn drop(&mut self) {
        if let Some(hub) = self.hub.upgrade() {
            hub.unsubscribe(self.id);
        }
    }
}

impl ExtensionEventHub {
    // https://developer.chrome.com/docs/extensions/reference/api — a listener belongs to one extension context, so a broadcast counts contexts and skips the sender's.
    pub(crate) fn subscribe(
        self: &Arc<Self>,
        extension: ExtensionId,
        assignment: RendererAssignmentId,
        sink: ExtensionEventSink,
    ) -> ExtensionEventSubscription {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        self.listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                id,
                Listener {
                    extension,
                    assignment,
                    sink,
                },
            );
        ExtensionEventSubscription {
            hub: Arc::downgrade(self),
            id,
        }
    }

    fn unsubscribe(&self, id: u64) {
        self.listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&id);
    }

    // https://developer.chrome.com/docs/extensions/reference/api/runtime#method-sendMessage — every other context of the extension receives the event; the sender's own context never does.
    pub(crate) fn broadcast(
        &self,
        extension: ExtensionId,
        source: Option<RendererAssignmentId>,
        event: &ExtensionApiEvent,
    ) -> usize {
        let mut saturated = Vec::new();
        let mut delivered = 0;
        {
            let listeners = self
                .listeners
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            for (id, listener) in listeners.iter() {
                if listener.extension != extension {
                    continue;
                }
                if Some(listener.assignment) == source {
                    continue;
                }
                delivered += 1;
                if !(listener.sink)(event) {
                    saturated.push(*id);
                }
            }
        }
        if !saturated.is_empty() {
            let mut listeners = self
                .listeners
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            for id in saturated {
                listeners.remove(&id);
            }
        }
        delivered
    }
}
