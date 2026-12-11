use std::collections::HashMap;
use std::sync::{Mutex, MutexGuard, PoisonError};

use ::extensions::ExtensionId;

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

#[derive(Default)]
pub(crate) struct ExtensionActionState {
    tied: Mutex<HashMap<TabId, TabId>>,
    clicks: Mutex<Vec<ExtensionActionClick>>,
}

impl ExtensionActionState {
    // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-query — the popup's active tab is the tab the action was triggered from
    pub(crate) fn tie(&self, popup: TabId, source: TabId) {
        lock(&self.tied).insert(popup, source);
    }

    pub(crate) fn tied_tab(&self, popup: TabId) -> Option<TabId> {
        lock(&self.tied).get(&popup).copied()
    }

    pub(crate) fn push_click(&self, extension: ExtensionId, tab: TabId) {
        lock(&self.clicks).push(ExtensionActionClick { extension, tab });
    }

    pub(crate) fn take_clicks(&self) -> Vec<ExtensionActionClick> {
        std::mem::take(&mut *lock(&self.clicks))
    }

    pub(crate) fn tab_closed(&self, tab: TabId) {
        lock(&self.tied).remove(&tab);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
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
}
