use std::collections::{BTreeMap, BTreeSet};

use ::extensions::{
    ExtensionApiEvent, ExtensionId, RegisteredContentScript, RegisteredUserScript,
    StorageAccessLevel, StorageAreaName, WakeableEvent, WorldProperties,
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
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/extension_registrar.cc — an install or update recorded while the browser was closed activates on the next profile load and delivers onInstalled once
    #[serde(default)]
    pub(crate) activated: BTreeMap<ExtensionId, String>,
    // https://developer.chrome.com/docs/extensions/reference/api/storage#method-StorageArea-setAccessLevel — the level follows the extension across sessions, and a content script reads an area only when the extension widened it to untrusted contexts.
    #[serde(default)]
    pub(crate) access_levels: BTreeMap<ExtensionId, BTreeMap<StorageAreaName, StorageAccessLevel>>,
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
        let activated = self.activated.remove(&extension).is_some();
        let access = self.access_levels.remove(&extension).is_some();
        listeners || scripts || user_scripts || worlds || activated || access
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/extension_registrar.cc — the recorded version is the run that already received its install or update event
    pub(crate) fn activation(&self, extension: ExtensionId) -> Option<&str> {
        self.activated.get(&extension).map(String::as_str)
    }

    pub(crate) fn record_activation(&mut self, extension: ExtensionId, version: &str) -> bool {
        if self.activation(extension) == Some(version) {
            return false;
        }
        self.activated.insert(extension, version.to_owned());
        true
    }

    // https://developer.chrome.com/docs/extensions/reference/api/storage#method-StorageArea-setAccessLevel — every area is exposed to content scripts except session, which stays trusted unless the extension widens it
    pub(crate) fn access_level(
        &self,
        extension: ExtensionId,
        area: StorageAreaName,
    ) -> StorageAccessLevel {
        self.access_levels
            .get(&extension)
            .and_then(|areas| areas.get(&area))
            .copied()
            .unwrap_or(match area {
                StorageAreaName::Session => StorageAccessLevel::TrustedContexts,
                StorageAreaName::Local | StorageAreaName::Sync | StorageAreaName::Managed => {
                    StorageAccessLevel::TrustedAndUntrustedContexts
                }
            })
    }

    pub(crate) fn set_access_level(
        &mut self,
        extension: ExtensionId,
        area: StorageAreaName,
        access_level: StorageAccessLevel,
    ) -> bool {
        if self.access_level(extension, area) == access_level {
            return false;
        }
        self.access_levels
            .entry(extension)
            .or_default()
            .insert(area, access_level);
        true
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
            ::extensions::TabsApiEvent::Attached { .. } => Some(WakeableEvent::TabsAttached),
            ::extensions::TabsApiEvent::Detached { .. } => Some(WakeableEvent::TabsDetached),
        },
        ExtensionApiEvent::Windows(event) => Some(match event {
            ::extensions::WindowsApiEvent::FocusChanged { .. } => {
                WakeableEvent::WindowsFocusChanged
            }
            ::extensions::WindowsApiEvent::Removed { .. } => WakeableEvent::WindowsRemoved,
        }),
        ExtensionApiEvent::Action(_) => Some(WakeableEvent::ActionClicked),
        ExtensionApiEvent::Notifications(_) => Some(WakeableEvent::NotificationsClicked),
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
        ExtensionApiEvent::Commands(_) => Some(WakeableEvent::CommandsOnCommand),
        ExtensionApiEvent::Test(_) => Some(WakeableEvent::TestMessage),
    }
}
