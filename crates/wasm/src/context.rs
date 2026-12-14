use std::cell::RefCell;
use std::collections::HashSet;
use std::time::SystemTime;

use browser::{
    BrowserHandle, BrowserLifecycleEvent, InitScriptId, TabHandle, TabId, UserContextId,
    UserContextOptions,
};
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::TryRecvError;

use crate::bindings::exports::tinybrowser::browser::engine::{
    Cookie, GuestUserContext, OpenedTab, StorageEntry, StorageState, Tab as ExportTab,
};
use crate::browser_resource::extension_id;
use crate::runtime;
use crate::tab::Tab;

pub(crate) struct UserContext {
    browser: BrowserHandle,
    id: UserContextId,
    lifecycle: RefCell<broadcast::Receiver<BrowserLifecycleEvent>>,
    known_tabs: RefCell<HashSet<u64>>,
    pending_opened: RefCell<Vec<(TabId, Option<TabId>, TabHandle)>>,
    pending_closed: RefCell<Vec<u64>>,
}

impl UserContext {
    pub(crate) fn open(
        browser: BrowserHandle,
        identity: Option<net::ValidIdentity>,
        time_zone: Option<String>,
    ) -> Result<Self, String> {
        let options = UserContextOptions {
            identity,
            time_zone,
            ..UserContextOptions::default()
        };
        let id = runtime::drive_sync(browser.create_user_context_with(options))?;
        let id = id.map_err(|error| error.to_string())?;
        let lifecycle = browser.subscribe();
        Ok(Self {
            browser,
            id,
            lifecycle: RefCell::new(lifecycle),
            known_tabs: RefCell::new(HashSet::new()),
            pending_opened: RefCell::new(Vec::new()),
            pending_closed: RefCell::new(Vec::new()),
        })
    }

    fn drain_lifecycle(&self) {
        loop {
            let event = self.lifecycle.borrow_mut().try_recv();
            match event {
                Ok(BrowserLifecycleEvent::TabCreated {
                    tab,
                    user_context,
                    opener,
                    ..
                }) => {
                    if user_context != self.id {
                        continue;
                    }
                    if self.known_tabs.borrow_mut().remove(&tab.get()) {
                        continue;
                    }
                    if let Ok(handle) = self.browser.tab(tab) {
                        self.pending_opened.borrow_mut().push((tab, opener, handle));
                    }
                }
                Ok(BrowserLifecycleEvent::TabClosed {
                    tab, user_context, ..
                }) => {
                    if user_context == self.id {
                        self.known_tabs.borrow_mut().remove(&tab.get());
                        self.pending_closed.borrow_mut().push(tab.get());
                    }
                }
                Err(TryRecvError::Empty | TryRecvError::Closed) => break,
                Ok(
                    BrowserLifecycleEvent::RendererCrashed { .. }
                    | BrowserLifecycleEvent::RendererReloadedAfterCrash { .. },
                )
                | Err(TryRecvError::Lagged(_)) => {}
            }
        }
    }
}

impl Drop for UserContext {
    fn drop(&mut self) {
        let _ = runtime::drive_sync(self.browser.remove_user_context(&self.id));
    }
}

impl GuestUserContext for UserContext {
    fn create_tab(&self) -> Result<ExportTab, String> {
        let handle = runtime::drive_sync(self.browser.create_tab(&self.id))?;
        let handle = handle.map_err(|error| error.to_string())?;
        self.known_tabs.borrow_mut().insert(handle.id().get());
        // https://html.spec.whatwg.org/multipage/document-sequences.html#creating-a-new-top-level-traversable — the tab keeps its initial about:blank document until the first navigation replaces it.
        let tab = Tab::new(handle, self.browser.clone());
        Ok(ExportTab::new(tab))
    }

    fn user_agent(&self) -> String {
        self.browser.user_context_identity(&self.id).map_or_else(
            |_| String::new(),
            |identity| identity.as_identity().user_agent.as_str().to_owned(),
        )
    }

    fn get_cookies(&self) -> Vec<Cookie> {
        self.browser
            .all_cookie_records(&self.id)
            .unwrap_or_default()
            .into_iter()
            .map(crate::cookie_from_record)
            .collect()
    }

    fn export_storage_state(&self) -> StorageState {
        let Ok(state) = self.browser.export_storage_state(&self.id) else {
            return StorageState {
                cookies: Vec::new(),
                local_storage: Vec::new(),
                indexed_db: Vec::new(),
            };
        };
        StorageState {
            cookies: state
                .cookies
                .into_iter()
                .map(crate::cookie_from_record)
                .collect(),
            local_storage: state
                .local_storage
                .into_iter()
                .map(crate::origin_storage_from)
                .collect(),
            indexed_db: state
                .indexed_db
                .into_iter()
                .map(crate::origin_storage_from)
                .collect(),
        }
    }

    fn import_storage_state(&self, state: StorageState) -> Result<(), String> {
        let now = SystemTime::now();
        let mut cookies = Vec::with_capacity(state.cookies.len());
        for cookie in state.cookies {
            let same_site = crate::parse_same_site(&cookie.same_site)?;
            let expiry = match cookie.expires {
                Some(seconds) => Some(
                    crate::system_time_from_unix_seconds(seconds)
                        .ok_or_else(|| format!("invalid cookie expiry: {seconds}"))?,
                ),
                None => None,
            };
            let domain = if cookie.host_only {
                net::CookieDomain::HostOnly(cookie.domain)
            } else {
                net::CookieDomain::Domain(cookie.domain)
            };
            let partition_key = cookie
                .partition_key
                .map(|key| {
                    net::Site::parse(&key).ok_or_else(|| format!("invalid partition key: {key}"))
                })
                .transpose()?;
            cookies.push(net::Cookie {
                name: cookie.name,
                value: cookie.value,
                expiry,
                domain,
                path: cookie.path,
                created: now,
                last_access: now,
                secure: cookie.secure,
                http_only: cookie.http_only,
                same_site,
                partition_key,
            });
        }
        let local_storage = crate::storage_rows_from(state.local_storage);
        let indexed_db = crate::storage_rows_from(state.indexed_db);
        runtime::drive_sync(self.browser.import_storage_state(
            &self.id,
            browser::StorageState {
                cookies,
                local_storage,
                indexed_db,
            },
        ))?
        .map_err(|error| error.to_string())
    }

    fn set_cookie(&self, url: String, header: String) -> Result<bool, String> {
        let parsed = url::Url::parse(&url).map_err(|_| format!("invalid url: {url}"))?;
        self.browser
            .add_cookie(&self.id, &header, &parsed)
            .map_err(|error| error.to_string())
    }

    fn delete_cookies(&self) {
        let _ = self.browser.clear_cookies(&self.id);
    }

    fn local_storage(&self, origin: String) -> Vec<StorageEntry> {
        self.browser
            .local_storage(&self.id, &origin)
            .unwrap_or_default()
            .into_iter()
            .map(|(key, value)| StorageEntry { key, value })
            .collect()
    }

    fn clear_local_storage(&self, origin: String) {
        let _ = self.browser.clear_local_storage(&self.id, &origin);
    }

    fn add_preload_script(&self, script: String) -> u64 {
        self.browser
            .add_context_init_script(&self.id, script)
            .map_or(0, InitScriptId::get)
    }

    fn remove_preload_script(&self, id: u64) {
        let _ = self
            .browser
            .remove_context_init_script(&self.id, InitScriptId::from_raw(id));
    }

    fn clear_cache(&self) {
        let _ = self.browser.clear_cache(&self.id);
    }

    fn set_cache_disabled(&self, disabled: bool) {
        let _ = self.browser.set_cache_disabled(&self.id, disabled);
    }

    // https://developer.chrome.com/docs/extensions/reference/api/action
    fn trigger_extension_action(&self, id: String, tab: u64) -> Result<Option<ExportTab>, String> {
        let id = extension_id(&id)?;
        let source = self
            .browser
            .tab(TabId::new(tab))
            .map_err(|error| error.to_string())?;
        if *source.user_context() != self.id {
            return Err(format!("tab {tab} is not in this user context"));
        }
        let result = runtime::drive_sync(self.browser.trigger_extension_action(id, source.id()))?;
        Ok(match result.map_err(|error| error.to_string())? {
            browser::ExtensionActionResult::Popup(popup) => {
                self.known_tabs.borrow_mut().insert(popup.id().get());
                Some(ExportTab::new(Tab::new(popup, self.browser.clone())))
            }
            browser::ExtensionActionResult::Clicked(_) => None,
        })
    }

    fn take_opened_tabs(&self) -> Vec<OpenedTab> {
        self.drain_lifecycle();
        let opened = std::mem::take(&mut *self.pending_opened.borrow_mut());
        opened
            .into_iter()
            .map(|(tab, opener, handle)| OpenedTab {
                id: tab.get(),
                opener: opener.map(TabId::get),
                tab: ExportTab::new(Tab::new(handle, self.browser.clone())),
            })
            .collect()
    }

    fn take_closed_tabs(&self) -> Vec<u64> {
        self.drain_lifecycle();
        std::mem::take(&mut *self.pending_closed.borrow_mut())
    }
}
