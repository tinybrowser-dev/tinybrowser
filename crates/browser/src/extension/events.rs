use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};

use ::extensions::{ExtensionApiEvent, ExtensionId, WakeableEvent};

use crate::actor::TabId;
use crate::wire::RendererAssignmentId;

pub(crate) type ExtensionEventSink =
    Box<dyn Fn(&ExtensionApiEvent, Option<renderer::FrameId>) -> bool + Send + Sync>;

#[derive(Default)]
pub(crate) struct ExtensionEventHub {
    next: AtomicU64,
    listeners: Mutex<BTreeMap<u64, Listener>>,
}

// https://developer.chrome.com/docs/extensions/develop/concepts/messaging — an extension page or worker and a content script are different receivers: runtime.sendMessage reaches only the extension's own contexts, tabs.sendMessage only the content scripts of one tab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExtensionListenerKind {
    ExtensionContext,
    // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-sendMessage — a content-script listener belongs to the tab its assignment hosts, so the browser addresses one tab.
    ContentScript { tab: Option<TabId> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Receivers {
    Every,
    ExtensionContexts,
    ContentScriptsInTab(TabId),
}

struct Listener {
    extension: ExtensionId,
    assignment: RendererAssignmentId,
    kind: ExtensionListenerKind,
    // https://chromium.googlesource.com/chromium/src/+/main/extensions/docs/events.md — an event reaches a context only when that context registered a listener for it.
    events: BTreeSet<WakeableEvent>,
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
        kind: ExtensionListenerKind,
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
                    kind,
                    events: BTreeSet::new(),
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
        self.deliver_filtered(extension, source, Receivers::Every, None, None, event)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/runtime#method-sendMessage — the message reaches every frame of the extension except the sender's, and never a content script.
    pub(crate) fn broadcast_to_extension_contexts(
        &self,
        extension: ExtensionId,
        source: Option<RendererAssignmentId>,
        listening: Option<WakeableEvent>,
        event: &ExtensionApiEvent,
    ) -> usize {
        self.deliver_filtered(
            extension,
            source,
            Receivers::ExtensionContexts,
            None,
            listening,
            event,
        )
    }

    // https://chromium.googlesource.com/chromium/src/+/main/extensions/docs/events.md — a page reports its listeners so the browser knows it can receive that event.
    pub(crate) fn set_listener(
        &self,
        extension: ExtensionId,
        assignment: RendererAssignmentId,
        event: WakeableEvent,
        added: bool,
    ) {
        let mut listeners = self
            .listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        for listener in listeners.values_mut() {
            if listener.extension != extension
                || listener.assignment != assignment
                || listener.kind != ExtensionListenerKind::ExtensionContext
            {
                continue;
            }
            if added {
                listener.events.insert(event);
            } else {
                listener.events.remove(&event);
            }
        }
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-sendMessage — the event reaches only the contexts of the tab addressed, and only the frame the caller named.
    pub(crate) fn broadcast_in_tab(
        &self,
        extension: ExtensionId,
        tab: TabId,
        frame: Option<renderer::FrameId>,
        event: &ExtensionApiEvent,
    ) -> usize {
        self.deliver_filtered(
            extension,
            None,
            Receivers::ContentScriptsInTab(tab),
            frame,
            None,
            event,
        )
    }

    // https://developer.chrome.com/docs/extensions/reference/api — an API reply settles the exact context that awaited it.
    pub(crate) fn deliver_to(
        &self,
        extension: ExtensionId,
        assignment: RendererAssignmentId,
        event: &ExtensionApiEvent,
    ) -> bool {
        let listeners = self
            .listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        listeners
            .values()
            .filter(|listener| listener.extension == extension && listener.assignment == assignment)
            .any(|listener| (listener.sink)(event, None))
    }

    fn deliver_filtered(
        &self,
        extension: ExtensionId,
        source: Option<RendererAssignmentId>,
        receivers: Receivers,
        frame: Option<renderer::FrameId>,
        listening: Option<WakeableEvent>,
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
                let accepts = match (receivers, listener.kind) {
                    (Receivers::Every, _)
                    | (Receivers::ExtensionContexts, ExtensionListenerKind::ExtensionContext) => {
                        true
                    }
                    (
                        Receivers::ContentScriptsInTab(tab),
                        ExtensionListenerKind::ContentScript { tab: hosted },
                    ) => hosted == Some(tab),
                    (Receivers::ExtensionContexts, ExtensionListenerKind::ContentScript { .. })
                    | (
                        Receivers::ContentScriptsInTab(_),
                        ExtensionListenerKind::ExtensionContext,
                    ) => false,
                };
                if !accepts {
                    continue;
                }
                if listening.is_some_and(|listening| !listener.events.contains(&listening)) {
                    continue;
                }
                delivered += 1;
                if !(listener.sink)(event, frame) {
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
