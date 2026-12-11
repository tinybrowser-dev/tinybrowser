use std::collections::{BTreeMap, BTreeSet};

use ::extensions::{ExtensionApiEvent, ExtensionId, WakeableEvent};
use serde::{Deserialize, Serialize};

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/event_router.cc — kRegisteredServiceWorkerEvents is the last run's listener set, and it decides which events can wake a stopped worker
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct ExtensionPrefs {
    #[serde(default)]
    pub(crate) service_worker_listeners: BTreeMap<ExtensionId, BTreeSet<WakeableEvent>>,
}

impl ExtensionPrefs {
    pub(crate) fn set_listener(
        &mut self,
        extension: ExtensionId,
        event: WakeableEvent,
        added: bool,
    ) -> bool {
        let listeners = self.service_worker_listeners.entry(extension).or_default();
        let changed = if added {
            listeners.insert(event)
        } else {
            listeners.remove(&event)
        };
        if listeners.is_empty() {
            self.service_worker_listeners.remove(&extension);
        }
        changed
    }

    pub(crate) fn listens(&self, extension: ExtensionId, event: WakeableEvent) -> bool {
        self.service_worker_listeners
            .get(&extension)
            .is_some_and(|listeners| listeners.contains(&event))
    }

    pub(crate) fn clear(&mut self, extension: ExtensionId) -> bool {
        self.service_worker_listeners.remove(&extension).is_some()
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/event_router.cc — the router knows an event by the same name the binding registers, so a persisted listener gates the wake of its event
#[must_use]
pub(crate) fn event_listener_name(event: &ExtensionApiEvent) -> WakeableEvent {
    match event {
        ExtensionApiEvent::Runtime(runtime) => match runtime {
            ::extensions::RuntimeApiEvent::Startup => WakeableEvent::RuntimeStartup,
            ::extensions::RuntimeApiEvent::Installed { .. } => WakeableEvent::RuntimeInstalled,
            ::extensions::RuntimeApiEvent::Message { .. }
            | ::extensions::RuntimeApiEvent::MessageResponse { .. } => {
                WakeableEvent::RuntimeMessage
            }
            ::extensions::RuntimeApiEvent::PortConnect { .. }
            | ::extensions::RuntimeApiEvent::PortMessage { .. }
            | ::extensions::RuntimeApiEvent::PortDisconnect { .. } => WakeableEvent::RuntimeConnect,
        },
        ExtensionApiEvent::Storage(_) => WakeableEvent::StorageChanged,
        ExtensionApiEvent::Alarms(_) => WakeableEvent::AlarmsAlarm,
        ExtensionApiEvent::Permissions(permissions) => match permissions {
            ::extensions::PermissionsApiEvent::Added { .. } => WakeableEvent::PermissionsAdded,
            ::extensions::PermissionsApiEvent::Removed { .. } => WakeableEvent::PermissionsRemoved,
        },
        ExtensionApiEvent::Test(_) => WakeableEvent::TestMessage,
    }
}
