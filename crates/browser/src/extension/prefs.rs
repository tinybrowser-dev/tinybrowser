use std::collections::{BTreeMap, BTreeSet};

use ::extensions::{
    ExtensionApiEvent, ExtensionId, RegisteredContentScript, RegisteredUserScript, WakeableEvent,
    WorldProperties,
};
use serde::{Deserialize, Serialize};

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/event_router.cc — kRegisteredServiceWorkerEvents is the last run's listener set, and it decides which events can wake a stopped worker
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct ExtensionPrefs {
    #[serde(default)]
    pub(crate) service_worker_listeners: BTreeMap<ExtensionId, BTreeSet<WakeableEvent>>,
    // https://developer.chrome.com/docs/extensions/reference/api/scripting#method-registerContentScripts — a registration with `persistAcrossSessions` belongs to the profile, and survives a restart.
    #[serde(default)]
    pub(crate) registered_content_scripts: BTreeMap<ExtensionId, Vec<RegisteredContentScript>>,
    // https://developer.chrome.com/docs/extensions/reference/api/userScripts — Chrome keeps registered user scripts and configured worlds in the profile.
    #[serde(default)]
    pub(crate) registered_user_scripts: BTreeMap<ExtensionId, Vec<RegisteredUserScript>>,
    #[serde(default)]
    pub(crate) user_script_worlds: BTreeMap<ExtensionId, Vec<WorldProperties>>,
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
        let listeners = self.service_worker_listeners.remove(&extension).is_some();
        let scripts = self.registered_content_scripts.remove(&extension).is_some();
        let user_scripts = self.registered_user_scripts.remove(&extension).is_some();
        let worlds = self.user_script_worlds.remove(&extension).is_some();
        listeners || scripts || user_scripts || worlds
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/event_router.cc — the router knows an event by the same name the binding registers, so a persisted listener gates the wake of its event; an API reply only reaches a context that is already running
#[must_use]
pub(crate) fn event_listener_name(event: &ExtensionApiEvent) -> Option<WakeableEvent> {
    match event {
        ExtensionApiEvent::Runtime(runtime) => match runtime {
            ::extensions::RuntimeApiEvent::Startup => Some(WakeableEvent::RuntimeStartup),
            ::extensions::RuntimeApiEvent::Installed { .. } => {
                Some(WakeableEvent::RuntimeInstalled)
            }
            ::extensions::RuntimeApiEvent::Message { .. }
            | ::extensions::RuntimeApiEvent::MessageResponse { .. } => {
                Some(WakeableEvent::RuntimeMessage)
            }
            ::extensions::RuntimeApiEvent::PortConnect { .. }
            | ::extensions::RuntimeApiEvent::PortMessage { .. }
            | ::extensions::RuntimeApiEvent::PortDisconnect { .. } => {
                Some(WakeableEvent::RuntimeConnect)
            }
            ::extensions::RuntimeApiEvent::ApiResponse { .. } => None,
        },
        ExtensionApiEvent::Storage(_) => Some(WakeableEvent::StorageChanged),
        ExtensionApiEvent::Alarms(_) => Some(WakeableEvent::AlarmsAlarm),
        ExtensionApiEvent::Permissions(permissions) => match permissions {
            ::extensions::PermissionsApiEvent::Added { .. } => {
                Some(WakeableEvent::PermissionsAdded)
            }
            ::extensions::PermissionsApiEvent::Removed { .. } => {
                Some(WakeableEvent::PermissionsRemoved)
            }
        },
        ExtensionApiEvent::Tabs(tabs) => match tabs {
            ::extensions::TabsApiEvent::Created { .. } => Some(WakeableEvent::TabsCreated),
            ::extensions::TabsApiEvent::Updated { .. } => Some(WakeableEvent::TabsUpdated),
            ::extensions::TabsApiEvent::Removed { .. } => Some(WakeableEvent::TabsRemoved),
            ::extensions::TabsApiEvent::Activated { .. } => Some(WakeableEvent::TabsActivated),
            ::extensions::TabsApiEvent::Replaced { .. } => Some(WakeableEvent::TabsReplaced),
        },
        ExtensionApiEvent::Action(_) => Some(WakeableEvent::ActionClicked),
        // https://developer.chrome.com/docs/extensions/reference/api/scripting — a pending result is delivered to a running worker without a registered listener, so this name only feeds the persisted-listener lookup.
        ExtensionApiEvent::Scripting(_) => Some(WakeableEvent::RuntimeMessage),
        ExtensionApiEvent::Debugger(event) => Some(match event {
            ::extensions::DebuggerApiEvent::Detach { .. } => WakeableEvent::DebuggerDetach,
            ::extensions::DebuggerApiEvent::Event { .. }
            | ::extensions::DebuggerApiEvent::CommandResult { .. } => WakeableEvent::DebuggerEvent,
        }),
        ExtensionApiEvent::WebNavigation(event) => Some(match event {
            ::extensions::WebNavigationApiEvent::BeforeNavigate { .. } => {
                WakeableEvent::WebNavigationBeforeNavigate
            }
            ::extensions::WebNavigationApiEvent::Committed { .. } => {
                WakeableEvent::WebNavigationCommitted
            }
            ::extensions::WebNavigationApiEvent::DomContentLoaded { .. } => {
                WakeableEvent::WebNavigationDomContentLoaded
            }
            ::extensions::WebNavigationApiEvent::Completed { .. } => {
                WakeableEvent::WebNavigationCompleted
            }
            ::extensions::WebNavigationApiEvent::ErrorOccurred { .. } => {
                WakeableEvent::WebNavigationErrorOccurred
            }
            ::extensions::WebNavigationApiEvent::HistoryStateUpdated { .. } => {
                WakeableEvent::WebNavigationHistoryStateUpdated
            }
            ::extensions::WebNavigationApiEvent::ReferenceFragmentUpdated { .. } => {
                WakeableEvent::WebNavigationReferenceFragmentUpdated
            }
            ::extensions::WebNavigationApiEvent::CreatedNavigationTarget { .. } => {
                WakeableEvent::WebNavigationCreatedNavigationTarget
            }
        }),
        ExtensionApiEvent::Cookies(_) => Some(WakeableEvent::CookiesChanged),
        ExtensionApiEvent::TabGroups(event) => Some(match event {
            ::extensions::TabGroupsApiEvent::Created { .. } => WakeableEvent::TabGroupsCreated,
            ::extensions::TabGroupsApiEvent::Updated { .. } => WakeableEvent::TabGroupsUpdated,
            ::extensions::TabGroupsApiEvent::Moved { .. } => WakeableEvent::TabGroupsMoved,
            ::extensions::TabGroupsApiEvent::Removed { .. } => WakeableEvent::TabGroupsRemoved,
        }),
        ExtensionApiEvent::Test(_) => Some(WakeableEvent::TestMessage),
    }
}
