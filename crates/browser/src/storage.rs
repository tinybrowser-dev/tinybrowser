// https://html.spec.whatwg.org/multipage/webstorage.html#the-localstorage-attribute
// https://w3c.github.io/IndexedDB/#database

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use net::{
    Cookie, CookieFilter, CookieJar, CookieOp, DirectCookie, InitiatorKind, MethodSafety,
    RedirectContext, RetrievalKind, SameSiteCookiePolicy, ScriptCookieWrite, Site,
};
use renderer::ScriptCookie;
use rt::Clock;
use url::Url;
use webstorage::{StorageKey, StorageKind};

use crate::actor::TabId;
use crate::broadcast::{ContextEvent, StorageBroadcast};
use crate::context::PartitionServices;
use crate::profile::store::ProfileStorage;

pub(crate) use webstorage::StorageAreas;
pub(crate) type SessionStorage = webstorage::SessionStorage<TabId>;

// https://html.spec.whatwg.org/multipage/webstorage.html#the-localstorage-attribute
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OriginStorage {
    pub origin: String,
    pub entries: Vec<(String, String)>,
}

// https://html.spec.whatwg.org/multipage/webstorage.html#the-localstorage-attribute
// https://w3c.github.io/IndexedDB/#database
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StorageState {
    pub cookies: Vec<Cookie>,
    pub local_storage: Vec<OriginStorage>,
    pub indexed_db: Vec<OriginStorage>,
}

pub(crate) fn group_origin_rows(rows: Vec<(String, String, String)>) -> Vec<OriginStorage> {
    let mut groups: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
    for (origin, key, value) in rows {
        groups.entry(origin).or_default().push((key, value));
    }
    groups
        .into_iter()
        .map(|(origin, entries)| OriginStorage { origin, entries })
        .collect()
}

pub(crate) fn origin_storage_rows(
    groups: Vec<OriginStorage>,
) -> Option<Vec<(String, String, String)>> {
    let mut rows = Vec::new();
    for group in groups {
        let key = StorageKey::parse(&group.origin)?;
        let origin = key.to_string();
        for (key, value) in group.entries {
            rows.push((origin.clone(), key, value));
        }
    }
    Some(rows)
}

pub(crate) fn changed_origins(
    before: &[(String, String, String)],
    after: &[(String, String, String)],
) -> Vec<String> {
    let group = |rows: &[(String, String, String)]| {
        let mut groups: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        for (origin, key, value) in rows {
            groups
                .entry(origin.clone())
                .or_default()
                .push((key.clone(), value.clone()));
        }
        groups
    };
    let before = group(before);
    let after = group(after);
    let origins: BTreeSet<&String> = before.keys().chain(after.keys()).collect();
    origins
        .into_iter()
        .filter(|origin| before.get(*origin) != after.get(*origin))
        .cloned()
        .collect()
}

pub(crate) fn storage_event_url(origin: &StorageKey) -> String {
    net::origin_url(origin.origin()).map_or_default(|url| url.to_string())
}

pub(crate) fn broadcast_storage_change(
    partition: &PartitionServices,
    origin: &StorageKey,
    kind: StorageKind,
    change: &webstorage::StorageChange,
) {
    partition
        .events
        .broadcast(&ContextEvent::Storage(StorageBroadcast {
            origin: origin.clone(),
            kind,
            key: change.key().map(str::to_owned),
            old_value: change.old_value().map(str::to_owned),
            new_value: change.new_value().map(str::to_owned),
            url: storage_event_url(origin),
            source: None,
        }));
}

// https://developer.chrome.com/docs/extensions/reference/api/cookies#method-getAllCookieStores — Chrome numbers the default profile store "0"; our other user contexts are already named.
#[derive(Default)]
pub(crate) struct CookieStores {
    stores: Mutex<BTreeMap<String, Arc<CookieStore>>>,
}

impl CookieStores {
    pub(crate) fn register(&self, user_context: &str, store: Arc<CookieStore>) {
        self.stores
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(user_context.to_owned(), store);
    }

    pub(crate) fn unregister(&self, user_context: &str) {
        self.stores
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(user_context);
    }

    pub(crate) fn store(&self, store_id: &str) -> Option<Arc<CookieStore>> {
        let context = if store_id == DEFAULT_STORE_ID {
            DEFAULT_CONTEXT
        } else {
            store_id
        };
        self.stores
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(context)
            .cloned()
    }

    pub(crate) fn entries(&self) -> Vec<(String, String, Arc<CookieStore>)> {
        self.stores
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .map(|(context, store)| {
                let store_id = if context == DEFAULT_CONTEXT {
                    DEFAULT_STORE_ID.to_owned()
                } else {
                    context.clone()
                };
                (store_id, context.clone(), Arc::clone(store))
            })
            .collect()
    }
}

const DEFAULT_STORE_ID: &str = "0";
const DEFAULT_CONTEXT: &str = "default";

// https://httpwg.org/http-extensions/draft-ietf-httpbis-rfc6265bis.html
pub(crate) struct CookieStore {
    jar: Arc<Mutex<CookieJar>>,
    clock: Clock,
    persistence: Option<Arc<dyn ProfileStorage>>,
}
impl CookieStore {
    pub(crate) fn new(clock: Clock) -> Self {
        Self {
            jar: Arc::new(Mutex::new(CookieJar::default())),
            clock,
            persistence: None,
        }
    }

    pub(crate) fn with_persistence(clock: Clock, persistence: Arc<dyn ProfileStorage>) -> Self {
        Self {
            jar: Arc::new(Mutex::new(CookieJar::default())),
            clock,
            persistence: Some(persistence),
        }
    }

    pub(crate) fn flush_if_dirty(&self) {
        let Some(store) = &self.persistence else {
            return;
        };
        if !self.lock().is_dirty() {
            return;
        }
        if let Err(error) = store.save_cookies(self) {
            logging::warn!(target: "browser::profile", "cookie write failed: {error}");
        }
    }

    pub(crate) fn jar(&self) -> Arc<Mutex<CookieJar>> {
        Arc::clone(&self.jar)
    }

    fn lock(&self) -> MutexGuard<'_, CookieJar> {
        self.jar.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn fetch_op<'a>(
        &self,
        url: &'a Url,
        origin: &'a url::Origin,
        kind: RetrievalKind,
        partition_key: Option<&'a str>,
    ) -> CookieOp<'a> {
        CookieOp {
            url,
            now: self.clock.now(),
            kind,
            initiator_kind: InitiatorKind::Fetch,
            method_safety: MethodSafety::Safe,
            initiator: Some(origin),
            redirect_context: RedirectContext::FirstParty,
            same_site_policy: SameSiteCookiePolicy::All,
            partition_key: partition_key.and_then(Site::parse),
        }
    }

    pub(crate) fn cookies_for(&self, url: &Url, partition_key: Option<&str>) -> String {
        let origin = url.origin();
        self.lock().cookie_header_and_touch(&self.fetch_op(
            url,
            &origin,
            RetrievalKind::NonHttp,
            partition_key,
        ))
    }

    pub(crate) fn set_cookie(&self, value: &str, url: &Url, partition_key: Option<&str>) {
        let origin = url.origin();
        let stored = self.lock().store(
            value,
            &self.fetch_op(url, &origin, RetrievalKind::NonHttp, partition_key),
        );
        if stored {
            self.flush_if_dirty();
        }
    }

    pub(crate) fn cookie_store_records(
        &self,
        url: &Url,
        partition_key: Option<&str>,
    ) -> Vec<ScriptCookie> {
        let origin = url.origin();
        self.lock()
            .records_for_and_touch(&self.fetch_op(
                url,
                &origin,
                RetrievalKind::NonHttp,
                partition_key,
            ))
            .into_iter()
            .map(|record| ScriptCookie::from_record(&record))
            .collect()
    }

    pub(crate) fn cookie_store_store(
        &self,
        write: &ScriptCookieWrite,
        url: &Url,
        partition_key: Option<&str>,
    ) {
        let origin = url.origin();
        self.lock().store_cookie_store_write(
            write,
            &self.fetch_op(url, &origin, RetrievalKind::NonHttp, partition_key),
        );
        self.flush_if_dirty();
    }

    pub(crate) fn cookie_records(&self, url: &Url) -> Vec<Cookie> {
        let origin = url.origin();
        self.lock()
            .records_for_and_touch(&self.fetch_op(url, &origin, RetrievalKind::Http, None))
    }

    pub(crate) fn add_cookie(&self, cookie: &str, url: &Url) -> bool {
        let origin = url.origin();
        let stored = self.lock().store(
            cookie,
            &self.fetch_op(url, &origin, RetrievalKind::Http, None),
        );
        if stored {
            self.flush_if_dirty();
        }
        stored
    }

    pub(crate) fn all_records(&self) -> Vec<Cookie> {
        let now = self.clock.now();
        self.lock().all_records(now)
    }

    pub(crate) fn matching_records(&self, filter: &CookieFilter) -> Vec<Cookie> {
        let now = self.clock.now();
        self.lock().matching_records(filter, now)
    }

    pub(crate) fn set_direct(&self, cookie: DirectCookie) -> bool {
        let now = self.clock.now();
        let stored = self.lock().set_direct(cookie, now);
        if stored {
            self.flush_if_dirty();
        }
        stored
    }

    pub(crate) fn delete_matching(&self, filter: &CookieFilter) -> usize {
        let now = self.clock.now();
        let deleted = self.lock().delete_matching(filter, now);
        if deleted > 0 {
            self.flush_if_dirty();
        }
        deleted
    }

    pub(crate) fn delete_for_url(
        &self,
        url: &Url,
        name: Option<&str>,
        partition_key: Option<&str>,
    ) -> usize {
        let origin = url.origin();
        let deleted = self.lock().delete_for_url(
            &self.fetch_op(url, &origin, RetrievalKind::Http, partition_key),
            name,
        );
        if deleted > 0 {
            self.flush_if_dirty();
        }
        deleted
    }

    pub(crate) fn clear(&self) {
        self.lock().clear();
        self.flush_if_dirty();
    }

    pub(crate) fn import(&self, records: Vec<Cookie>) {
        self.lock().restore(records, self.clock.now());
        self.flush_if_dirty();
    }

    pub(crate) fn import_loaded(&self, records: Vec<Cookie>) {
        let mut jar = self.lock();
        jar.restore(records, self.clock.now());
        jar.mark_clean();
    }

    pub(crate) fn export_dirty(&self) -> Option<(Vec<Cookie>, u64)> {
        let jar = self.lock();
        if !jar.is_dirty() {
            return None;
        }
        Some((jar.snapshot(), jar.revision()))
    }

    pub(crate) fn mark_clean_at(&self, revision: u64) {
        self.lock().mark_clean_at(revision);
    }

    pub(crate) fn can_restore(&self, records: &[Cookie]) -> bool {
        self.lock().validate_restore(records, self.clock.now())
    }
}
