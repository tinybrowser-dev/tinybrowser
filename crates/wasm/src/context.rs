use rt::SyncMutex;
use std::collections::HashSet;
use std::ops::Deref;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::SystemTime;

use browser::{
    BrowserHandle, BrowserLifecycleEvent, InitScriptId, TabId, UserContextId, UserContextOptions,
};
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::TryRecvError;

use crate::bindings::exports::tinybrowser::browser::engine::{
    BindError, Cookie, GuestUserContext, OpenedTab, StorageEntry, StorageState, Tab as ExportTab,
};
use crate::browser_resource::extension_id;
use crate::registry::Registry;
use crate::runtime;
use crate::tab::{TabBinding, TabState};

const CLOSED_ERROR: &str = "user context is closed";

pub(crate) struct ContextState {
    browser: BrowserHandle,
    id: UserContextId,
    lifecycle: SyncMutex<broadcast::Receiver<BrowserLifecycleEvent>>,
    pending_opened: SyncMutex<Vec<(u64, Option<u64>)>>,
    pending_closed: SyncMutex<Vec<u64>>,
    closed: AtomicBool,
}

impl ContextState {
    pub(crate) fn open(
        browser: BrowserHandle,
        identity: Option<net::ValidIdentity>,
        time_zone: Option<String>,
    ) -> Result<Arc<Self>, String> {
        let options = UserContextOptions {
            identity,
            time_zone,
            ..UserContextOptions::default()
        };
        let id = runtime::drive_sync(browser.create_user_context_with(options))?;
        let id = id.map_err(|error| error.to_string())?;
        let lifecycle = browser.subscribe();
        Ok(Arc::new(Self {
            browser,
            id,
            lifecycle: SyncMutex::new(lifecycle),
            pending_opened: SyncMutex::new(Vec::new()),
            pending_closed: SyncMutex::new(Vec::new()),
            closed: AtomicBool::new(false),
        }))
    }

    pub(crate) const fn id(&self) -> &UserContextId {
        &self.id
    }

    fn ensure_open(&self) -> Result<(), String> {
        if self.closed.load(Ordering::Acquire) {
            Err(CLOSED_ERROR.to_owned())
        } else {
            Ok(())
        }
    }

    // https://w3c.github.io/webdriver-bidi/#event-browsingContext-contextCreated
    pub(crate) fn drain_lifecycle(&self, registry: &Registry) {
        loop {
            let event = self.lifecycle.lock().try_recv();
            match event {
                Ok(BrowserLifecycleEvent::TabCreated {
                    tab,
                    user_context,
                    opener,
                    ..
                }) => {
                    if user_context != self.id || registry.contains_tab(u64::from(tab.get())) {
                        continue;
                    }
                    if let Ok(handle) = self.browser.tab(tab) {
                        registry.insert_tab(TabState::open(handle, self.browser.clone()));
                        self.pending_opened.lock().push((
                            u64::from(tab.get()),
                            opener.map(|opener| u64::from(opener.get())),
                        ));
                    }
                }
                Ok(BrowserLifecycleEvent::TabClosed {
                    tab, user_context, ..
                }) => {
                    if user_context == self.id {
                        registry.remove_tab(u64::from(tab.get()));
                        self.pending_closed.lock().push(u64::from(tab.get()));
                    }
                }
                Err(TryRecvError::Empty | TryRecvError::Closed) => break,
                Err(TryRecvError::Lagged(skipped)) => {
                    logging::warn!(
                        target: "wasm",
                        "lifecycle broadcast lagged by {skipped} events; resyncing tabs"
                    );
                    self.resync_tabs(registry);
                }
                Ok(
                    BrowserLifecycleEvent::RendererCrashed { .. }
                    | BrowserLifecycleEvent::RendererReloadedAfterCrash { .. },
                ) => {}
            }
        }
    }

    fn resync_tabs(&self, registry: &Registry) {
        let live: Vec<_> = self
            .browser
            .all_tabs()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|tab| self.browser.tab(tab).ok())
            .filter(|tab| tab.user_context() == &self.id)
            .collect();
        let live_ids: HashSet<u64> = live.iter().map(|tab| u64::from(tab.id().get())).collect();
        for stale in registry.tab_ids_in(self.id.as_str()) {
            if !live_ids.contains(&stale) {
                registry.remove_tab(stale);
                self.pending_closed.lock().push(stale);
            }
        }
        for handle in live {
            let id = u64::from(handle.id().get());
            if registry.contains_tab(id) {
                continue;
            }
            let Ok(Ok(opener)) = runtime::drive_sync(handle.opener()) else {
                continue;
            };
            registry.insert_tab(TabState::open(handle, self.browser.clone()));
            self.pending_opened
                .lock()
                .push((id, opener.map(|opener| u64::from(opener.get()))));
        }
    }
}

pub(crate) struct UserContextBinding {
    state: Arc<ContextState>,
    registry: Arc<Registry>,
}

impl UserContextBinding {
    pub(crate) const fn new(state: Arc<ContextState>, registry: Arc<Registry>) -> Self {
        Self { state, registry }
    }

    fn bind(&self, tab: Arc<TabState>) -> ExportTab {
        ExportTab::new(TabBinding::new(tab, Arc::clone(&self.registry)))
    }
}

impl Deref for UserContextBinding {
    type Target = ContextState;

    fn deref(&self) -> &ContextState {
        &self.state
    }
}

impl GuestUserContext for UserContextBinding {
    fn id(&self) -> String {
        self.id.as_str().to_owned()
    }

    fn tab_ids(&self) -> Vec<u64> {
        self.drain_lifecycle(&self.registry);
        self.registry.tab_ids_in(self.id.as_str())
    }

    fn bind_tab(&self, id: u64) -> Result<ExportTab, BindError> {
        if runtime::is_frozen() {
            return Err(BindError::Frozen);
        }
        self.drain_lifecycle(&self.registry);
        let tab = self
            .registry
            .tab(id)
            .filter(|tab| tab.user_context() == &self.id)
            .ok_or(BindError::NoSuchTab(id))?;
        Ok(self.bind(tab))
    }

    // https://w3c.github.io/webdriver-bidi/#command-browser-removeUserContext
    fn close(&self) -> Result<(), String> {
        self.ensure_open()?;
        runtime::drive_sync(self.browser.remove_user_context(&self.id))?
            .map_err(|error| error.to_string())?;
        self.closed.store(true, Ordering::Release);
        self.registry.remove_context(self.id.as_str());
        Ok(())
    }

    fn create_tab(&self) -> Result<ExportTab, String> {
        self.ensure_open()?;
        let handle = runtime::drive_sync(self.browser.create_tab(&self.id))?;
        let handle = handle.map_err(|error| error.to_string())?;
        // https://html.spec.whatwg.org/multipage/document-sequences.html#creating-a-new-top-level-traversable — the tab keeps its initial about:blank document until the first navigation replaces it.
        let tab = TabState::open(handle, self.browser.clone());
        self.registry.insert_tab(Arc::clone(&tab));
        Ok(self.bind(tab))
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
        self.ensure_open()?;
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
        self.ensure_open()?;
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

    // https://w3c.github.io/webdriver-bidi/#command-script-addPreloadScript
    fn add_preload_script(&self, script: String) -> Result<u64, String> {
        self.ensure_open()?;
        let id = runtime::drive_sync(self.browser.add_context_init_script(&self.id, script))?
            .map_err(|error| error.to_string())?;
        match id {
            InitScriptId::Context(id) => Ok(id),
            InitScriptId::Tab(_) => Err(format!("user context returned a tab script id {id:?}")),
        }
    }

    // https://w3c.github.io/webdriver-bidi/#command-script-removePreloadScript
    fn remove_preload_script(&self, id: u64) -> Result<(), String> {
        self.ensure_open()?;
        let removed = runtime::drive_sync(
            self.browser
                .remove_context_init_script(&self.id, InitScriptId::Context(id)),
        )?
        .map_err(|error| error.to_string())?;
        if removed {
            Ok(())
        } else {
            Err(format!("no such preload script: {id}"))
        }
    }

    fn clear_cache(&self) {
        let _ = self.browser.clear_cache(&self.id);
    }

    fn set_cache_disabled(&self, disabled: bool) {
        let _ = self.browser.set_cache_disabled(&self.id, disabled);
    }

    // https://developer.chrome.com/docs/extensions/reference/api/action
    fn trigger_extension_action(&self, id: String, tab: u64) -> Result<Option<ExportTab>, String> {
        self.ensure_open()?;
        let id = extension_id(&id)?;
        let source = self
            .browser
            .tab(TabId::try_from(tab).map_err(|_| format!("unknown tab {tab}"))?)
            .map_err(|error| error.to_string())?;
        if *source.user_context() != self.id {
            return Err(format!("tab {tab} is not in this user context"));
        }
        let result = runtime::drive_sync(self.browser.trigger_extension_action(id, source.id()))?;
        Ok(match result.map_err(|error| error.to_string())? {
            browser::ExtensionActionResult::Popup(popup) => {
                let tab = TabState::open(popup, self.browser.clone());
                self.registry.insert_tab(Arc::clone(&tab));
                Some(self.bind(tab))
            }
            browser::ExtensionActionResult::Clicked(_) => None,
        })
    }

    fn take_opened_tabs(&self) -> Vec<OpenedTab> {
        self.drain_lifecycle(&self.registry);
        let opened = std::mem::take(&mut *self.pending_opened.lock());
        opened
            .into_iter()
            .filter_map(|(id, opener)| {
                let tab = self.registry.tab(id)?;
                Some(OpenedTab {
                    id,
                    opener,
                    tab: self.bind(tab),
                })
            })
            .collect()
    }

    fn take_closed_tabs(&self) -> Vec<u64> {
        self.drain_lifecycle(&self.registry);
        std::mem::take(&mut *self.pending_closed.lock())
    }
}
