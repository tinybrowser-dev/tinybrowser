use std::collections::{BTreeMap, HashMap};
use std::fmt;

use renderer::{PageState, TabError};

use crate::actor::TabId;
use crate::browser::BrowserError;
use crate::context::UserContextId;

// https://drafts.csswg.org/cssom-view/#web-exposed-screen-area
pub const SCREEN_SIZE: (u32, u32) = (1280, 720);

// https://developer.chrome.com/docs/extensions/reference/api/windows#type-Window — `chrome.windows` and WebDriver BiDi report the same id for the same window.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WindowId(i64);

impl WindowId {
    pub(crate) const fn from_wire(raw: i64) -> Self {
        Self(raw)
    }

    pub(crate) const fn to_wire(self) -> i64 {
        self.0
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        raw.parse().ok().map(Self)
    }
}

impl fmt::Display for WindowId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0)
    }
}

// https://w3c.github.io/webdriver-bidi/#type-browser-ClientWindowInfo
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowState {
    Fullscreen,
    Maximized,
    Minimized,
    Normal,
}

impl WindowState {
    const fn fills_screen(self) -> bool {
        matches!(self, Self::Fullscreen | Self::Maximized)
    }
}

// https://w3c.github.io/webdriver-bidi/#cddl-type-browserclientwindowrectstate
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WindowBounds {
    pub x: Option<i64>,
    pub y: Option<i64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

// https://w3c.github.io/webdriver-bidi/#command-browser-setClientWindowState — only a normal window takes bounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowStateRequest {
    Fullscreen,
    Maximized,
    Minimized,
    Normal(WindowBounds),
}

// https://w3c.github.io/webdriver-bidi/#type-browser-ClientWindowInfo
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub id: WindowId,
    pub state: WindowState,
    pub focused: bool,
    pub x: i64,
    pub y: i64,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WindowError {
    UnknownWindow(WindowId),
    Tab(TabError),
}

impl fmt::Display for WindowError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownWindow(id) => write!(formatter, "unknown window: {id}"),
            Self::Tab(error) => write!(formatter, "{error}"),
        }
    }
}

impl std::error::Error for WindowError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PlacementError {
    UnknownWindow(WindowId),
    UnknownTab(TabId),
}

impl fmt::Display for PlacementError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownWindow(id) => write!(formatter, "No window with id: {id}."),
            Self::UnknownTab(id) => write!(formatter, "No tab with id: {id}."),
        }
    }
}

impl From<PlacementError> for BrowserError {
    fn from(error: PlacementError) -> Self {
        match error {
            PlacementError::UnknownWindow(_) => Self::UnknownWindow,
            PlacementError::UnknownTab(_) => Self::UnknownTab,
        }
    }
}

// https://w3c.github.io/webdriver-bidi/#command-browsingContext-create
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabPlacement {
    // https://developer.chrome.com/docs/extensions/reference/api/windows#the-current-window — the window of the user context that had focus last, or a new one when it has none.
    CurrentWindow,
    Window(WindowId),
    NewWindow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TabSlot {
    pub(crate) placement: TabPlacement,
    pub(crate) active: bool,
    // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-create — no index means the end of the tab strip.
    pub(crate) index: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TabPosition {
    pub(crate) window: WindowId,
    pub(crate) index: i64,
    pub(crate) selected: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RemovedTab {
    pub(crate) window: WindowId,
    // https://developer.chrome.com/docs/extensions/reference/api/tabs#event-onRemoved — `isWindowClosing`
    pub(crate) window_closed: bool,
    pub(crate) newly_selected: Option<TabId>,
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs#event-onDetached
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct TabTransfer {
    pub(crate) tab: TabId,
    pub(crate) from: TabPosition,
    pub(crate) newly_selected: Option<TabId>,
}

struct WindowRecord {
    user_context: UserContextId,
    tabs: Vec<TabId>,
    selected: TabId,
    state: WindowState,
    restore_size: Option<(u32, u32)>,
    x: i64,
    y: i64,
}

impl WindowRecord {
    fn new(user_context: UserContextId, tab: TabId) -> Self {
        Self {
            user_context,
            tabs: vec![tab],
            selected: tab,
            state: WindowState::Normal,
            restore_size: None,
            x: 0,
            y: 0,
        }
    }

    // https://w3c.github.io/webdriver-bidi/#command-browser-setClientWindowState
    fn transition(&mut self, request: WindowStateRequest, current: (u32, u32)) -> (u32, u32) {
        match request {
            WindowStateRequest::Fullscreen => self.fill_screen(WindowState::Fullscreen, current),
            WindowStateRequest::Maximized => self.fill_screen(WindowState::Maximized, current),
            WindowStateRequest::Minimized => {
                self.state = WindowState::Minimized;
                current
            }
            WindowStateRequest::Normal(bounds) => {
                let (width, height) = self.restore_size.take().unwrap_or(current);
                self.state = WindowState::Normal;
                self.x = bounds.x.unwrap_or(self.x);
                self.y = bounds.y.unwrap_or(self.y);
                (
                    bounds.width.unwrap_or(width),
                    bounds.height.unwrap_or(height),
                )
            }
        }
    }

    fn fill_screen(&mut self, state: WindowState, current: (u32, u32)) -> (u32, u32) {
        self.restore_size.get_or_insert(current);
        self.state = state;
        SCREEN_SIZE
    }
}

// https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/ui/browser_list.h — the browser owns its windows, and every protocol reads them from here. A window holds at least one tab and closes with its last one.
pub(crate) struct Windows {
    records: BTreeMap<WindowId, WindowRecord>,
    // https://source.chromium.org/chromium/chromium/src/+/main:chrome/browser/ui/browser_list.h — the last entry had focus most recently.
    focus_order: Vec<WindowId>,
    next: i64,
    // https://html.spec.whatwg.org/multipage/interaction.html#system-visibility-state
    announced: HashMap<TabId, PageState>,
}

impl Windows {
    pub(crate) fn new() -> Self {
        Self {
            records: BTreeMap::new(),
            focus_order: Vec::new(),
            next: 1,
            announced: HashMap::new(),
        }
    }

    pub(crate) fn insert_tab(
        &mut self,
        user_context: &UserContextId,
        slot: TabSlot,
        tab: TabId,
    ) -> Result<WindowId, PlacementError> {
        let existing = match slot.placement {
            TabPlacement::NewWindow => None,
            TabPlacement::CurrentWindow => self.current_in(user_context),
            TabPlacement::Window(id) => Some(id),
        };
        let id = if let Some(id) = existing {
            let window = self
                .records
                .get_mut(&id)
                .filter(|window| window.user_context == *user_context)
                .ok_or(PlacementError::UnknownWindow(id))?;
            let position = strip_position(slot.index.unwrap_or(-1), window.tabs.len());
            window.tabs.insert(position, tab);
            id
        } else {
            let id = WindowId(self.next);
            self.next += 1;
            self.records
                .insert(id, WindowRecord::new(user_context.clone(), tab));
            self.focus_order.insert(0, id);
            id
        };
        if slot.active {
            self.select(tab);
        }
        Ok(id)
    }

    pub(crate) fn remove_tab(&mut self, tab: TabId) -> Option<RemovedTab> {
        self.announced.remove(&tab);
        self.detach(tab)
    }

    fn detach(&mut self, tab: TabId) -> Option<RemovedTab> {
        let (id, window) = self.window_of_mut(tab)?;
        window.tabs.retain(|other| *other != tab);
        let mut newly_selected = None;
        // https://developer.chrome.com/docs/extensions/reference/api/tabs#event-onActivated — closing the active tab activates the newest one left in its window.
        if window.selected == tab
            && let Some(next) = window.tabs.iter().copied().max()
        {
            window.selected = next;
            newly_selected = Some(next);
        }
        let window_closed = window.tabs.is_empty();
        if window_closed {
            self.records.remove(&id);
            self.focus_order.retain(|other| *other != id);
        }
        Some(RemovedTab {
            window: id,
            window_closed,
            newly_selected,
        })
    }

    // https://w3c.github.io/webdriver-bidi/#command-browsingContext-activate — true when another tab was selected before.
    pub(crate) fn select(&mut self, tab: TabId) -> bool {
        let Some((id, window)) = self.window_of_mut(tab) else {
            return false;
        };
        let changed = window.selected != tab;
        window.selected = tab;
        if window.state == WindowState::Minimized {
            window.state = WindowState::Normal;
        }
        self.focus_order.retain(|other| *other != id);
        self.focus_order.push(id);
        changed
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#method-move — tabs move within their profile, and a window left empty closes.
    pub(crate) fn move_tabs(
        &mut self,
        id: WindowId,
        tabs: &[TabId],
        index: i64,
    ) -> Result<Vec<TabTransfer>, PlacementError> {
        let user_context = self
            .user_context(id)
            .ok_or(PlacementError::UnknownWindow(id))?;
        let mut transfers = Vec::new();
        for tab in tabs {
            let from = self
                .position(*tab)
                .filter(|from| self.user_context(from.window).as_ref() == Some(&user_context))
                .ok_or(PlacementError::UnknownTab(*tab))?;
            if from.window != id {
                transfers.push(TabTransfer {
                    tab: *tab,
                    from,
                    newly_selected: None,
                });
            }
        }
        for transfer in &mut transfers {
            transfer.newly_selected = self
                .detach(transfer.tab)
                .and_then(|removed| removed.newly_selected);
        }
        let window = self
            .records
            .get_mut(&id)
            .ok_or(PlacementError::UnknownWindow(id))?;
        window.tabs.retain(|tab| !tabs.contains(tab));
        let position = strip_position(index, window.tabs.len());
        window.tabs.splice(position..position, tabs.iter().copied());
        Ok(transfers)
    }

    pub(crate) fn position(&self, tab: TabId) -> Option<TabPosition> {
        self.records.iter().find_map(|(id, window)| {
            let (index, _) = (0_i64..)
                .zip(&window.tabs)
                .find(|(_, other)| **other == tab)?;
            Some(TabPosition {
                window: *id,
                index,
                selected: window.selected == tab,
            })
        })
    }

    pub(crate) fn window_of(&self, tab: TabId) -> Option<WindowId> {
        self.position(tab).map(|position| position.window)
    }

    fn window_of_mut(&mut self, tab: TabId) -> Option<(WindowId, &mut WindowRecord)> {
        self.records
            .iter_mut()
            .find(|(_, window)| window.tabs.contains(&tab))
            .map(|(id, window)| (*id, window))
    }

    pub(crate) fn ids(&self) -> Vec<WindowId> {
        self.records.keys().copied().collect()
    }

    pub(crate) fn user_context(&self, id: WindowId) -> Option<UserContextId> {
        self.records
            .get(&id)
            .map(|window| window.user_context.clone())
    }

    pub(crate) fn state(&self, id: WindowId) -> Option<WindowState> {
        self.records.get(&id).map(|window| window.state)
    }

    pub(crate) fn tabs(&self, id: WindowId) -> Vec<TabId> {
        self.records
            .get(&id)
            .map_or_default(|window| window.tabs.clone())
    }

    pub(crate) fn selected_tab(&self, id: WindowId) -> Option<TabId> {
        self.records.get(&id).map(|window| window.selected)
    }

    // https://developer.chrome.com/docs/extensions/reference/api/windows#the-current-window
    pub(crate) fn current_in(&self, user_context: &UserContextId) -> Option<WindowId> {
        self.focus_order.iter().rev().copied().find(|id| {
            self.records
                .get(id)
                .is_some_and(|window| window.user_context == *user_context)
        })
    }

    // https://developer.chrome.com/docs/extensions/reference/api/windows#method-getLastFocused
    pub(crate) fn last_focused(&self) -> Option<WindowId> {
        self.focus_order.last().copied()
    }

    // https://w3c.github.io/webdriver-bidi/#type-browser-ClientWindowInfo — a minimized window cannot have focus.
    pub(crate) fn focused(&self) -> Option<WindowId> {
        self.focus_order.iter().rev().copied().find(|id| {
            self.records
                .get(id)
                .is_some_and(|window| window.state != WindowState::Minimized)
        })
    }

    pub(crate) fn transition(
        &mut self,
        id: WindowId,
        request: WindowStateRequest,
        current: (u32, u32),
    ) -> Option<(u32, u32)> {
        self.records
            .get_mut(&id)
            .map(|window| window.transition(request, current))
    }

    pub(crate) fn view(&self, id: WindowId, (width, height): (u32, u32)) -> Option<Window> {
        let window = self.records.get(&id)?;
        let (x, y) = if window.state.fills_screen() {
            (0, 0)
        } else {
            (window.x, window.y)
        };
        Some(Window {
            id,
            state: window.state,
            focused: self.focused() == Some(id),
            x,
            y,
            width,
            height,
        })
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#system-visibility-state — the pages whose state differs from the one they were last told.
    pub(crate) fn take_page_state_changes(&mut self) -> Vec<(TabId, PageState)> {
        let focused = self.focused();
        let mut changes = Vec::new();
        for (id, window) in &self.records {
            for tab in &window.tabs {
                let selected = window.selected == *tab;
                let page = PageState {
                    hidden: !selected || window.state == WindowState::Minimized,
                    unfocused: !selected || focused != Some(*id),
                };
                if self.announced.insert(*tab, page) != Some(page) {
                    changes.push((*tab, page));
                }
            }
        }
        changes
    }
}

// https://developer.chrome.com/docs/extensions/reference/api/tabs#method-move — a negative index means the end of the strip.
fn strip_position(index: i64, len: usize) -> usize {
    usize::try_from(index).map_or(len, |index| index.min(len))
}

#[cfg(test)]
mod tests {
    use super::{
        PageState, PlacementError, SCREEN_SIZE, TabPlacement, TabSlot, WindowBounds, WindowId,
        WindowState, WindowStateRequest, Windows,
    };
    use crate::actor::TabId;
    use crate::context::UserContextId;

    const NORMAL_SIZE: (u32, u32) = (800, 600);

    fn page(visible: bool, focused: bool) -> PageState {
        PageState {
            hidden: !visible,
            unfocused: !focused,
        }
    }

    fn open(windows: &mut Windows, placement: TabPlacement, active: bool, tab: u32) -> TabId {
        let tab = TabId::new(tab);
        windows
            .insert_tab(
                &UserContextId::default_context(),
                TabSlot {
                    placement,
                    active,
                    index: None,
                },
                tab,
            )
            .expect("the window exists");
        tab
    }

    fn one_window() -> (Windows, TabId, WindowId) {
        let mut windows = Windows::new();
        let tab = open(&mut windows, TabPlacement::CurrentWindow, true, 1);
        let window = windows.window_of(tab).expect("a tab has a window");
        (windows, tab, window)
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#system-visibility-state
    #[test]
    fn a_tab_hides_the_tab_it_shares_a_window_with_and_a_window_does_not() {
        let (mut windows, top, _) = one_window();
        assert_eq!(
            windows.take_page_state_changes(),
            vec![(top, page(true, true))]
        );
        let tab = open(&mut windows, TabPlacement::CurrentWindow, true, 2);
        assert_eq!(
            windows.take_page_state_changes(),
            vec![(top, page(false, false)), (tab, page(true, true))]
        );
        assert!(windows.select(top));
        let other = open(&mut windows, TabPlacement::NewWindow, true, 3);
        assert_eq!(
            windows.take_page_state_changes(),
            vec![
                (top, page(true, false)),
                (tab, page(false, false)),
                (other, page(true, true)),
            ]
        );
        let removed = windows.remove_tab(other).expect("the tab had a window");
        assert!(removed.window_closed);
        assert_eq!(
            windows.take_page_state_changes(),
            vec![(top, page(true, true))]
        );
        assert_eq!(windows.take_page_state_changes(), Vec::new());
    }

    // https://w3c.github.io/webdriver-bidi/#command-browsingContext-create
    #[test]
    fn a_background_tab_stays_hidden_and_a_background_window_does_not() {
        let (mut windows, top, _) = one_window();
        let tab = open(&mut windows, TabPlacement::CurrentWindow, false, 2);
        let other = open(&mut windows, TabPlacement::NewWindow, false, 3);
        assert_eq!(
            windows.take_page_state_changes(),
            vec![
                (top, page(true, true)),
                (tab, page(false, false)),
                (other, page(true, false)),
            ]
        );
    }

    // https://developer.chrome.com/docs/extensions/reference/api/windows#the-current-window
    #[test]
    fn a_user_context_has_its_own_current_window() {
        let (mut windows, _, first) = one_window();
        let other = UserContextId::parse("user-context-b").expect("user context id");
        assert_eq!(windows.current_in(&other), None);
        let slot = |placement| TabSlot {
            placement,
            active: true,
            index: None,
        };
        let tab = TabId::new(2);
        let second = windows
            .insert_tab(&other, slot(TabPlacement::CurrentWindow), tab)
            .expect("a new window opens");
        assert_ne!(first, second);
        assert_eq!(windows.current_in(&other), Some(second));
        assert_eq!(windows.last_focused(), Some(second));
        assert_eq!(
            windows.insert_tab(&other, slot(TabPlacement::Window(first)), TabId::new(3)),
            Err(PlacementError::UnknownWindow(first)),
            "a window holds tabs of one user context"
        );
        windows.remove_tab(tab).expect("the tab had a window");
        assert_eq!(windows.last_focused(), Some(first));
    }

    // https://w3c.github.io/webdriver-bidi/#type-browser-ClientWindowInfo
    #[test]
    fn focus_leaves_a_minimized_window_until_it_is_activated() {
        let (mut windows, _, first) = one_window();
        let tab = open(&mut windows, TabPlacement::NewWindow, true, 2);
        let second = windows.window_of(tab).expect("a tab has a window");
        assert_eq!(windows.focused(), Some(second));
        windows.transition(second, WindowStateRequest::Minimized, NORMAL_SIZE);
        assert_eq!(windows.focused(), Some(first));
        windows.select(tab);
        assert_eq!(windows.focused(), Some(second));
        assert_eq!(windows.state(second), Some(WindowState::Normal));
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#event-onActivated
    #[test]
    fn closing_the_selected_tab_selects_the_newest_one_left() {
        let (mut windows, first, window) = one_window();
        let second = open(&mut windows, TabPlacement::CurrentWindow, false, 2);
        let third = open(&mut windows, TabPlacement::CurrentWindow, true, 3);
        windows
            .move_tabs(window, &[second], 0)
            .expect("the tab is in the window");
        assert_eq!(windows.tabs(window), vec![second, first, third]);
        assert_eq!(
            windows.move_tabs(window, &[TabId::new(9)], 0),
            Err(PlacementError::UnknownTab(TabId::new(9)))
        );
        let removed = windows.remove_tab(third).expect("the tab had a window");
        assert_eq!(removed.newly_selected, Some(second));
        assert!(!removed.window_closed);
        assert_eq!(windows.selected_tab(window), Some(second));
    }

    // https://developer.chrome.com/docs/extensions/reference/api/tabs#event-onDetached
    #[test]
    fn a_window_closes_when_its_last_tab_moves_away() {
        let (mut windows, first, window) = one_window();
        let moved = open(&mut windows, TabPlacement::NewWindow, true, 2);
        let old = windows.window_of(moved).expect("a tab has a window");
        let transfers = windows
            .move_tabs(window, &[moved], 0)
            .expect("both windows are in one user context");
        assert_eq!(transfers.len(), 1);
        assert_eq!(transfers[0].from.window, old);
        assert_eq!(windows.ids(), vec![window]);
        assert_eq!(windows.tabs(window), vec![moved, first]);
        assert_eq!(windows.selected_tab(window), Some(first));
    }

    // https://w3c.github.io/webdriver-bidi/#type-browser-ClientWindowInfo
    #[test]
    fn a_window_that_fills_the_screen_reports_the_origin() {
        let (mut windows, _, window) = one_window();
        let bounds = WindowBounds {
            x: Some(150),
            y: Some(250),
            ..WindowBounds::default()
        };
        windows.transition(window, WindowStateRequest::Normal(bounds), NORMAL_SIZE);
        for (request, state, position) in [
            (
                WindowStateRequest::Maximized,
                WindowState::Maximized,
                (0, 0),
            ),
            (
                WindowStateRequest::Fullscreen,
                WindowState::Fullscreen,
                (0, 0),
            ),
            (
                WindowStateRequest::Minimized,
                WindowState::Minimized,
                (150, 250),
            ),
            (
                WindowStateRequest::Normal(WindowBounds::default()),
                WindowState::Normal,
                (150, 250),
            ),
        ] {
            windows.transition(window, request, NORMAL_SIZE);
            let view = windows
                .view(window, NORMAL_SIZE)
                .expect("the window exists");
            assert_eq!(view.state, state);
            assert_eq!((view.x, view.y), position);
            assert_eq!(view.focused, state != WindowState::Minimized);
        }
    }

    // https://w3c.github.io/webdriver-bidi/#command-browser-setClientWindowState
    #[test]
    fn a_normal_window_gets_back_the_size_it_had_before_it_filled_the_screen() {
        let (mut windows, _, window) = one_window();
        let mut current = NORMAL_SIZE;
        for (request, size) in [
            (WindowStateRequest::Fullscreen, SCREEN_SIZE),
            (WindowStateRequest::Maximized, SCREEN_SIZE),
            (WindowStateRequest::Maximized, SCREEN_SIZE),
            (WindowStateRequest::Minimized, SCREEN_SIZE),
            (
                WindowStateRequest::Normal(WindowBounds::default()),
                NORMAL_SIZE,
            ),
            (
                WindowStateRequest::Normal(WindowBounds {
                    width: Some(650),
                    ..WindowBounds::default()
                }),
                (650, NORMAL_SIZE.1),
            ),
        ] {
            current = windows
                .transition(window, request, current)
                .expect("the window exists");
            assert_eq!(current, size, "{request:?}");
        }
    }
}
