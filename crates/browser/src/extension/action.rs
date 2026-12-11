use std::collections::{BTreeMap, HashMap};
use std::sync::{Mutex, MutexGuard, PoisonError};

use ::extensions::{ActionIcon, ExtensionId};
use tokio::sync::broadcast;

use crate::{BrowserError, TabError, TabHandle, TabId};

use super::registry::ExtensionActionError;

// https://developer.chrome.com/docs/extensions/reference/api/action#event-onClicked — an action with no popup reports a click to the extension
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExtensionActionClick {
    pub extension: ExtensionId,
    pub tab: TabId,
}

// https://developer.chrome.com/docs/extensions/reference/api/action#method-setPopup — triggerAction opens the popup as a normal page tied to the tab it was triggered from
#[derive(Clone)]
pub enum ExtensionActionResult {
    Popup(TabHandle),
    Clicked(ExtensionActionClick),
}

#[derive(Debug, thiserror::Error)]
pub enum ExtensionTriggerError {
    #[error(transparent)]
    Extension(#[from] ExtensionActionError),
    #[error("unknown tab: {0}")]
    UnknownTab(TabId),
    #[error(transparent)]
    Browser(#[from] BrowserError),
    #[error(transparent)]
    Tab(#[from] TabError),
}

// https://developer.chrome.com/docs/extensions/reference/api/action — the browser keeps the explicit per-tab and global settings; the manifest supplies the defaults.
#[derive(Clone, Debug, PartialEq)]
pub struct ExtensionActionView {
    pub extension: ExtensionId,
    pub tab: Option<TabId>,
    pub badge_text: String,
    pub badge_background_color: Option<[u8; 4]>,
    pub badge_text_color: Option<[u8; 4]>,
    pub title: Option<String>,
    pub popup: Option<String>,
    pub icon: Option<ActionIcon>,
    pub enabled: bool,
}

// https://developer.chrome.com/docs/extensions/reference/api/action — an embedder redraws the toolbar entry when the state it named changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExtensionActionChange {
    pub extension: ExtensionId,
    pub tab: Option<TabId>,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct ActionSettings {
    badge_text: Option<String>,
    badge_background_color: Option<[u8; 4]>,
    badge_text_color: Option<[u8; 4]>,
    title: Option<String>,
    popup: Option<String>,
    icon: Option<ActionIcon>,
    enabled: Option<bool>,
}

impl ActionSettings {
    fn overlay(&self, other: &ActionSettings) -> ActionSettings {
        ActionSettings {
            badge_text: other.badge_text.clone().or_else(|| self.badge_text.clone()),
            badge_background_color: other.badge_background_color.or(self.badge_background_color),
            badge_text_color: other.badge_text_color.or(self.badge_text_color),
            title: other.title.clone().or_else(|| self.title.clone()),
            popup: other.popup.clone().or_else(|| self.popup.clone()),
            icon: other.icon.clone().or_else(|| self.icon.clone()),
            enabled: other.enabled.or(self.enabled),
        }
    }
}

#[derive(Default)]
struct ActionRecord {
    global: ActionSettings,
    per_tab: HashMap<TabId, ActionSettings>,
}

impl ActionRecord {
    fn merge(&self, tab: Option<TabId>) -> ActionSettings {
        match tab.and_then(|tab| self.per_tab.get(&tab)) {
            Some(settings) => self.global.overlay(settings),
            None => self.global.clone(),
        }
    }

    fn settings_mut(&mut self, tab: Option<TabId>) -> &mut ActionSettings {
        match tab {
            Some(tab) => self.per_tab.entry(tab).or_default(),
            None => &mut self.global,
        }
    }
}

pub(crate) struct ExtensionActionState {
    records: Mutex<BTreeMap<ExtensionId, ActionRecord>>,
    tied: Mutex<HashMap<TabId, TabId>>,
    clicks: Mutex<Vec<ExtensionActionClick>>,
    changes: broadcast::Sender<ExtensionActionChange>,
}

impl Default for ExtensionActionState {
    fn default() -> Self {
        Self {
            records: Mutex::new(BTreeMap::new()),
            tied: Mutex::new(HashMap::new()),
            clicks: Mutex::new(Vec::new()),
            changes: broadcast::channel(64).0,
        }
    }
}

impl ExtensionActionState {
    fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
        mutex.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<ExtensionActionChange> {
        self.changes.subscribe()
    }

    fn publish(&self, change: ExtensionActionChange) {
        let _ = self.changes.send(change);
    }

    pub(crate) fn view(&self, extension: ExtensionId, tab: Option<TabId>) -> ExtensionActionView {
        let settings = Self::lock(&self.records)
            .get(&extension)
            .map_or_default(|record| record.merge(tab));
        ExtensionActionView {
            extension,
            tab,
            badge_text: settings.badge_text.unwrap_or_default(),
            badge_background_color: settings.badge_background_color,
            badge_text_color: settings.badge_text_color,
            title: settings.title,
            popup: settings.popup,
            icon: settings.icon,
            enabled: settings.enabled.unwrap_or(true),
        }
    }

    fn update(
        &self,
        extension: ExtensionId,
        tab: Option<TabId>,
        change: impl FnOnce(&mut ActionSettings),
    ) {
        let mut records = Self::lock(&self.records);
        change(records.entry(extension).or_default().settings_mut(tab));
        drop(records);
        self.publish(ExtensionActionChange { extension, tab });
    }

    pub(crate) fn set_badge_text(&self, extension: ExtensionId, tab: Option<TabId>, text: String) {
        self.update(extension, tab, |settings| {
            settings.badge_text = Some(text);
        });
    }

    pub(crate) fn set_badge_background_color(
        &self,
        extension: ExtensionId,
        tab: Option<TabId>,
        color: [u8; 4],
    ) {
        self.update(extension, tab, |settings| {
            settings.badge_background_color = Some(color);
        });
    }

    pub(crate) fn set_badge_text_color(
        &self,
        extension: ExtensionId,
        tab: Option<TabId>,
        color: [u8; 4],
    ) {
        self.update(extension, tab, |settings| {
            settings.badge_text_color = Some(color);
        });
    }

    pub(crate) fn set_title(&self, extension: ExtensionId, tab: Option<TabId>, title: String) {
        self.update(extension, tab, |settings| {
            settings.title = Some(title);
        });
    }

    pub(crate) fn set_popup(&self, extension: ExtensionId, tab: Option<TabId>, popup: String) {
        self.update(extension, tab, |settings| {
            settings.popup = Some(popup);
        });
    }

    pub(crate) fn set_icon(&self, extension: ExtensionId, tab: Option<TabId>, icon: ActionIcon) {
        self.update(extension, tab, |settings| {
            settings.icon = Some(icon);
        });
    }

    pub(crate) fn set_enabled(&self, extension: ExtensionId, tab: Option<TabId>, enabled: bool) {
        self.update(extension, tab, |settings| {
            settings.enabled = Some(enabled);
        });
    }

    // https://developer.chrome.com/docs/extensions/reference/api/action#method-setPopup — the popup's active tab is the tab the action was triggered from
    pub(crate) fn tie(&self, popup: TabId, source: TabId) {
        Self::lock(&self.tied).insert(popup, source);
    }

    pub(crate) fn tied_tab(&self, popup: TabId) -> Option<TabId> {
        Self::lock(&self.tied).get(&popup).copied()
    }

    pub(crate) fn push_click(&self, extension: ExtensionId, tab: TabId) {
        Self::lock(&self.clicks).push(ExtensionActionClick { extension, tab });
    }

    pub(crate) fn take_clicks(&self) -> Vec<ExtensionActionClick> {
        std::mem::take(&mut *Self::lock(&self.clicks))
    }

    pub(crate) fn tab_closed(&self, tab: TabId) {
        Self::lock(&self.tied).remove(&tab);
        for record in Self::lock(&self.records).values_mut() {
            record.per_tab.remove(&tab);
        }
    }
}

#[cfg(test)]
mod tests {
    use ::extensions::ExtensionId;

    use super::ExtensionActionState;
    use crate::TabId;

    // https://developer.chrome.com/docs/extensions/reference/api/action#event-onClicked
    #[test]
    fn a_popup_stays_tied_until_its_tab_closes() {
        let state = ExtensionActionState::default();
        let popup = TabId::new(1);
        let source = TabId::new(2);
        state.tie(popup, source);
        assert_eq!(state.tied_tab(popup), Some(source));
        state.tab_closed(popup);
        assert_eq!(state.tied_tab(popup), None);
    }

    #[test]
    fn clicks_drain_once() {
        let state = ExtensionActionState::default();
        let id = ExtensionId::parse("cfhdojbkjhnklbpkdaibdccddilifddb").expect("id");
        state.push_click(id, TabId::new(3));
        let clicks = state.take_clicks();
        assert_eq!(clicks.len(), 1);
        assert_eq!(clicks[0].extension, id);
        assert_eq!(clicks[0].tab, TabId::new(3));
        assert_eq!(state.take_clicks(), Vec::new());
    }

    // https://developer.chrome.com/docs/extensions/reference/api/action#method-getBadgeText — a per-tab value wins over the global one
    #[test]
    fn per_tab_settings_override_the_global_settings() {
        let state = ExtensionActionState::default();
        let id = ExtensionId::parse("cfhdojbkjhnklbpkdaibdccddilifddb").expect("id");
        let tab = TabId::new(7);
        state.set_badge_text(id, None, "global".to_owned());
        state.set_badge_text(id, Some(tab), "tab".to_owned());
        assert_eq!(state.view(id, None).badge_text, "global");
        assert_eq!(state.view(id, Some(tab)).badge_text, "tab");
        assert!(state.view(id, Some(TabId::new(8))).enabled);
    }
}
