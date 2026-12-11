// https://html.spec.whatwg.org/multipage/webstorage.html#the-localstorage-attribute
// https://w3c.github.io/IndexedDB/#database

mod blob;

pub use blob::{
    BlobOrigin, BlobRecord, MAX_OBJECT_URL_BYTES, ObjectUrlError, ObjectUrlStore, object_url_key,
};

use std::collections::HashMap;
use std::fmt;
use std::hash::Hash;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};

use serde::{Deserialize, Serialize};

// https://html.spec.whatwg.org/multipage/webstorage.html#disk-space-2 — spec leaves quota to the user agent; tinybrowser uses 5 MiB per origin, 64 MiB aggregate, 16 MiB per tab session.
pub const STORAGE_QUOTA_BYTES: usize = 5 * 1024 * 1024;
pub const TOTAL_STORAGE_QUOTA_BYTES: usize = 64 * 1024 * 1024;
pub const SESSION_STORAGE_QUOTA_BYTES: usize = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StorageKind {
    Local,
    Session,
    // https://w3c.github.io/IndexedDB/#database
    IndexedDb,
}

impl StorageKind {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Session => "session",
            Self::IndexedDb => "indexeddb",
        }
    }

    #[must_use]
    pub fn parse(token: &str) -> Option<Self> {
        match token {
            "local" => Some(Self::Local),
            "session" => Some(Self::Session),
            "indexeddb" => Some(Self::IndexedDb),
            _ => None,
        }
    }
}

// https://html.spec.whatwg.org/multipage/webstorage.html#the-localstorage-attribute
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct StorageKey(url::Origin);

impl StorageKey {
    #[must_use]
    pub fn from_origin(origin: &url::Origin) -> Option<Self> {
        matches!(origin, url::Origin::Tuple(..)).then(|| Self(origin.clone()))
    }

    #[must_use]
    pub fn parse(spec: &str) -> Option<Self> {
        if spec == "null" {
            return None;
        }
        Self::from_origin(&web_origin::parse(spec)?)
    }

    #[must_use]
    pub fn origin(&self) -> &url::Origin {
        &self.0
    }
}

impl fmt::Display for StorageKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&web_origin::serialize(&self.0))
    }
}

impl Serialize for StorageKey {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl<'de> Deserialize<'de> for StorageKey {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let raw = String::deserialize(deserializer)?;
        Self::parse(&raw).ok_or_else(|| serde::de::Error::custom("a storage key is a tuple origin"))
    }
}

// https://html.spec.whatwg.org/multipage/webstorage.html#concept-storage-broadcast
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StorageChange {
    Set {
        key: String,
        old_value: Option<String>,
        new_value: String,
    },
    Remove {
        key: String,
        old_value: String,
    },
    Clear,
}

impl StorageChange {
    #[must_use]
    pub fn key(&self) -> Option<&str> {
        match self {
            Self::Set { key, .. } | Self::Remove { key, .. } => Some(key),
            Self::Clear => None,
        }
    }

    #[must_use]
    pub fn old_value(&self) -> Option<&str> {
        match self {
            Self::Set { old_value, .. } => old_value.as_deref(),
            Self::Remove { old_value, .. } => Some(old_value),
            Self::Clear => None,
        }
    }

    #[must_use]
    pub fn new_value(&self) -> Option<&str> {
        match self {
            Self::Set { new_value, .. } => Some(new_value),
            Self::Remove { .. } | Self::Clear => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StorageError {
    QuotaExceeded,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StorageLimits {
    pub per_origin: usize,
    pub aggregate_remaining: usize,
}

impl StorageLimits {
    #[must_use]
    pub fn effective_bytes(self) -> usize {
        self.per_origin.min(self.aggregate_remaining)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ImportReport {
    pub imported: usize,
    pub invalid_origins: Vec<String>,
    pub quota_exceeded: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct StorageArea {
    entries: Vec<(String, String)>,
}

impl StorageArea {
    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-getitem
    #[must_use]
    pub fn get(&self, key: &str) -> Option<String> {
        self.entries
            .iter()
            .find(|(stored, _)| stored == key)
            .map(|(_, value)| value.clone())
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-key
    #[must_use]
    pub fn keys(&self) -> Vec<String> {
        self.entries.iter().map(|(key, _)| key.clone()).collect()
    }

    pub fn entries(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
    }

    #[must_use]
    pub fn used_bytes(&self) -> usize {
        self.entries
            .iter()
            .map(|(stored_key, stored_value)| stored_key.len() + stored_value.len())
            .sum()
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-setitem
    pub fn set(
        &mut self,
        key: &str,
        value: &str,
        limits: StorageLimits,
    ) -> Result<Option<StorageChange>, StorageError> {
        let existing = self.entries.iter().position(|(stored, _)| stored == key);
        let old = existing.map(|index| self.entries[index].1.clone());
        if old.as_deref() == Some(value) {
            return Ok(None);
        }
        let used = self.used_bytes();
        let replaced = old.as_ref().map_or(0, |old| key.len() + old.len());
        if used - replaced + key.len() + value.len() > limits.effective_bytes() {
            return Err(StorageError::QuotaExceeded);
        }
        if let Some(index) = existing {
            value.clone_into(&mut self.entries[index].1);
        } else {
            self.entries.push((key.to_owned(), value.to_owned()));
        }
        Ok(Some(StorageChange::Set {
            key: key.to_owned(),
            old_value: old,
            new_value: value.to_owned(),
        }))
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-removeitem
    pub fn remove(&mut self, key: &str) -> Option<StorageChange> {
        let index = self.entries.iter().position(|(stored, _)| stored == key)?;
        let (_, old) = self.entries.remove(index);
        Some(StorageChange::Remove {
            key: key.to_owned(),
            old_value: old,
        })
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-clear
    pub fn clear(&mut self) -> Option<StorageChange> {
        if self.entries.is_empty() {
            return None;
        }
        self.entries.clear();
        Some(StorageChange::Clear)
    }
}

fn set_bounded_area(
    areas: &mut HashMap<StorageKey, StorageArea>,
    origin: &StorageKey,
    key: &str,
    value: &str,
    aggregate_limit: usize,
) -> Result<Option<StorageChange>, StorageError> {
    let other_used: usize = areas
        .iter()
        .filter(|(key_origin, _)| *key_origin != origin)
        .map(|(_, area)| area.used_bytes())
        .sum();
    let limits = StorageLimits {
        per_origin: STORAGE_QUOTA_BYTES,
        aggregate_remaining: aggregate_limit.saturating_sub(other_used),
    };
    areas
        .entry(origin.clone())
        .or_default()
        .set(key, value, limits)
}

fn import_rows(
    areas: &mut HashMap<StorageKey, StorageArea>,
    rows: impl IntoIterator<Item = (String, String, String)>,
    aggregate_limit: usize,
) -> ImportReport {
    let mut report = ImportReport::default();
    for (origin, key, value) in rows {
        let Some(parsed) = StorageKey::parse(&origin) else {
            report.invalid_origins.push(origin);
            continue;
        };
        match set_bounded_area(areas, &parsed, &key, &value, aggregate_limit) {
            Ok(_) => report.imported += 1,
            Err(StorageError::QuotaExceeded) => report.quota_exceeded.push(parsed.to_string()),
        }
    }
    report
}

#[derive(Default)]
pub struct StorageAreas {
    areas: Mutex<HashMap<StorageKey, StorageArea>>,
    dirty: AtomicBool,
}

impl StorageAreas {
    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-getitem
    #[must_use]
    pub fn get(&self, origin: &StorageKey, key: &str) -> Option<String> {
        self.areas
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(origin)
            .and_then(|area| area.get(key))
    }

    #[must_use]
    pub fn keys(&self, origin: &StorageKey) -> Vec<String> {
        self.areas
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(origin)
            .map_or_default(StorageArea::keys)
    }

    #[must_use]
    pub fn sorted_entries(&self, origin: &StorageKey) -> Vec<(String, String)> {
        let areas = self.areas.lock().unwrap_or_else(PoisonError::into_inner);
        let Some(area) = areas.get(origin) else {
            return Vec::new();
        };
        let mut entries: Vec<(String, String)> = area
            .entries()
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect();
        entries.sort_by(|left, right| left.0.cmp(&right.0));
        entries
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-setitem
    pub fn set(
        &self,
        origin: &StorageKey,
        key: &str,
        value: &str,
    ) -> Result<Option<StorageChange>, StorageError> {
        let mut areas = self.areas.lock().unwrap_or_else(PoisonError::into_inner);
        let change = set_bounded_area(&mut areas, origin, key, value, TOTAL_STORAGE_QUOTA_BYTES)?;
        let Some(change) = change else {
            return Ok(None);
        };
        drop(areas);
        self.dirty.store(true, Ordering::SeqCst);
        Ok(Some(change))
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-removeitem
    pub fn remove(&self, origin: &StorageKey, key: &str) -> Option<StorageChange> {
        let mut areas = self.areas.lock().unwrap_or_else(PoisonError::into_inner);
        let change = areas.get_mut(origin)?.remove(key)?;
        drop(areas);
        self.dirty.store(true, Ordering::SeqCst);
        Some(change)
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-clear
    pub fn clear(&self, origin: &StorageKey) -> Option<StorageChange> {
        let mut areas = self.areas.lock().unwrap_or_else(PoisonError::into_inner);
        let area = areas.get_mut(origin)?;
        let change = area.clear()?;
        drop(areas);
        self.dirty.store(true, Ordering::SeqCst);
        Some(change)
    }

    pub fn clear_all(&self) {
        self.areas
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        self.dirty.store(true, Ordering::SeqCst);
    }

    #[must_use]
    pub fn is_dirty(&self) -> bool {
        self.dirty.load(Ordering::SeqCst)
    }

    pub fn mark_clean(&self) {
        self.dirty.store(false, Ordering::SeqCst);
    }

    #[must_use]
    pub fn export(&self) -> Vec<(String, String, String)> {
        let areas = self.areas.lock().unwrap_or_else(PoisonError::into_inner);
        let mut rows = Vec::new();
        for (origin, area) in areas.iter() {
            for (key, value) in area.entries() {
                rows.push((origin.to_string(), key.to_owned(), value.to_owned()));
            }
        }
        rows.sort();
        rows
    }

    pub fn import(&self, rows: impl IntoIterator<Item = (String, String, String)>) -> ImportReport {
        let mut areas = self.areas.lock().unwrap_or_else(PoisonError::into_inner);
        areas.clear();
        import_rows(&mut areas, rows, TOTAL_STORAGE_QUOTA_BYTES)
    }
}

pub struct SessionStorage<K> {
    namespaces: Mutex<HashMap<K, HashMap<StorageKey, StorageArea>>>,
}

impl<K> Default for SessionStorage<K> {
    fn default() -> Self {
        Self {
            namespaces: Mutex::new(HashMap::new()),
        }
    }
}

impl<K: Copy + Eq + Hash> SessionStorage<K> {
    pub fn create(&self, namespace: K) {
        self.namespaces
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(namespace)
            .or_default();
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#copy-session-storage
    pub fn copy(&self, source: K, target: K) -> bool {
        let mut namespaces = self
            .namespaces
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(namespace) = namespaces.get(&source).cloned() else {
            return false;
        };
        namespaces.insert(target, namespace);
        true
    }

    pub fn remove_namespace(&self, namespace: K) {
        self.namespaces
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&namespace);
    }

    pub fn clear_all(&self) {
        self.namespaces
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    #[must_use]
    pub fn get(&self, namespace: K, origin: &StorageKey, key: &str) -> Option<String> {
        self.namespaces
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&namespace)
            .and_then(|areas| areas.get(origin))
            .and_then(|area| area.get(key))
    }

    #[must_use]
    pub fn keys(&self, namespace: K, origin: &StorageKey) -> Vec<String> {
        self.namespaces
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&namespace)
            .and_then(|areas| areas.get(origin))
            .map_or_default(StorageArea::keys)
    }

    #[must_use]
    pub fn sorted_entries(&self, namespace: K, origin: &StorageKey) -> Vec<(String, String)> {
        let namespaces = self
            .namespaces
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(area) = namespaces
            .get(&namespace)
            .and_then(|areas| areas.get(origin))
        else {
            return Vec::new();
        };
        let mut entries: Vec<(String, String)> = area
            .entries()
            .map(|(key, value)| (key.to_owned(), value.to_owned()))
            .collect();
        entries.sort_by(|left, right| left.0.cmp(&right.0));
        entries
    }

    pub fn set(
        &self,
        namespace: K,
        origin: &StorageKey,
        key: &str,
        value: &str,
    ) -> Result<Option<StorageChange>, StorageError> {
        let mut namespaces = self
            .namespaces
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(areas) = namespaces.get_mut(&namespace) else {
            return Ok(None);
        };
        set_bounded_area(areas, origin, key, value, SESSION_STORAGE_QUOTA_BYTES)
    }

    pub fn remove(&self, namespace: K, origin: &StorageKey, key: &str) -> Option<StorageChange> {
        self.namespaces
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(&namespace)?
            .get_mut(origin)?
            .remove(key)
    }

    pub fn clear(&self, namespace: K, origin: &StorageKey) -> Option<StorageChange> {
        self.namespaces
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(&namespace)?
            .get_mut(origin)?
            .clear()
    }

    #[must_use]
    pub fn export(&self, namespace: K) -> Vec<(String, String, String)> {
        let namespaces = self
            .namespaces
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some(areas) = namespaces.get(&namespace) else {
            return Vec::new();
        };
        let mut rows = Vec::new();
        for (origin, area) in areas {
            for (key, value) in area.entries() {
                rows.push((origin.to_string(), key.to_owned(), value.to_owned()));
            }
        }
        rows.sort();
        rows
    }

    pub fn import(
        &self,
        namespace: K,
        rows: impl IntoIterator<Item = (String, String, String)>,
    ) -> ImportReport {
        let mut namespaces = self
            .namespaces
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let areas = namespaces.entry(namespace).or_default();
        areas.clear();
        import_rows(areas, rows, SESSION_STORAGE_QUOTA_BYTES)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageTarget<K> {
    Local { origin: StorageKey },
    Session { namespace: K, origin: StorageKey },
    IndexedDb { origin: StorageKey },
}

pub struct StorageService<K> {
    local: StorageAreas,
    indexed_db: StorageAreas,
    session: SessionStorage<K>,
}

impl<K> Default for StorageService<K> {
    fn default() -> Self {
        Self {
            local: StorageAreas::default(),
            indexed_db: StorageAreas::default(),
            session: SessionStorage::default(),
        }
    }
}

impl<K: Copy + Eq + Hash> StorageService<K> {
    #[must_use]
    pub fn local(&self) -> &StorageAreas {
        &self.local
    }

    #[must_use]
    pub fn indexed_db(&self) -> &StorageAreas {
        &self.indexed_db
    }

    #[must_use]
    pub fn session(&self) -> &SessionStorage<K> {
        &self.session
    }

    pub fn create_session(&self, namespace: K) {
        self.session.create(namespace);
    }

    pub fn copy_session(&self, source: K, target: K) -> bool {
        self.session.copy(source, target)
    }

    pub fn remove_session(&self, namespace: K) {
        self.session.remove_namespace(namespace);
    }

    pub fn clear_all(&self) {
        self.local.clear_all();
        self.indexed_db.clear_all();
        self.session.clear_all();
    }

    #[must_use]
    pub fn get(&self, target: &StorageTarget<K>, key: &str) -> Option<String> {
        match target {
            StorageTarget::Local { origin } => self.local.get(origin, key),
            StorageTarget::Session { namespace, origin } => {
                self.session.get(*namespace, origin, key)
            }
            StorageTarget::IndexedDb { origin } => self.indexed_db.get(origin, key),
        }
    }

    #[must_use]
    pub fn keys(&self, target: &StorageTarget<K>) -> Vec<String> {
        match target {
            StorageTarget::Local { origin } => self.local.keys(origin),
            StorageTarget::Session { namespace, origin } => self.session.keys(*namespace, origin),
            StorageTarget::IndexedDb { origin } => self.indexed_db.keys(origin),
        }
    }

    pub fn set(
        &self,
        target: &StorageTarget<K>,
        key: &str,
        value: &str,
    ) -> Result<Option<StorageChange>, StorageError> {
        match target {
            StorageTarget::Local { origin } => self.local.set(origin, key, value),
            StorageTarget::Session { namespace, origin } => {
                self.session.set(*namespace, origin, key, value)
            }
            StorageTarget::IndexedDb { origin } => self.indexed_db.set(origin, key, value),
        }
    }

    pub fn remove(&self, target: &StorageTarget<K>, key: &str) -> Option<StorageChange> {
        match target {
            StorageTarget::Local { origin } => self.local.remove(origin, key),
            StorageTarget::Session { namespace, origin } => {
                self.session.remove(*namespace, origin, key)
            }
            StorageTarget::IndexedDb { origin } => self.indexed_db.remove(origin, key),
        }
    }

    pub fn clear(&self, target: &StorageTarget<K>) -> Option<StorageChange> {
        match target {
            StorageTarget::Local { origin } => self.local.clear(origin),
            StorageTarget::Session { namespace, origin } => self.session.clear(*namespace, origin),
            StorageTarget::IndexedDb { origin } => self.indexed_db.clear(origin),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ImportReport, SESSION_STORAGE_QUOTA_BYTES, STORAGE_QUOTA_BYTES, SessionStorage,
        StorageArea, StorageAreas, StorageChange, StorageError, StorageKey, StorageLimits,
        StorageService, StorageTarget,
    };

    #[test]
    fn storage_normalizes_every_spelling_of_one_origin() {
        let storage = StorageAreas::default();
        storage.import(vec![
            (
                "https://example.test/a?b#c".to_owned(),
                "one".to_owned(),
                "1".to_owned(),
            ),
            (
                "https://example.test/".to_owned(),
                "two".to_owned(),
                "2".to_owned(),
            ),
            (
                "about:blank".to_owned(),
                "opaque".to_owned(),
                "3".to_owned(),
            ),
            ("null".to_owned(), "null".to_owned(), "4".to_owned()),
        ]);
        let key = StorageKey::parse("HTTPS://EXAMPLE.TEST").expect("a tuple origin");
        assert_eq!(storage.get(&key, "one").as_deref(), Some("1"));
        assert_eq!(storage.get(&key, "two").as_deref(), Some("2"));
        assert_eq!(storage.get(&key, "opaque"), None);
        assert_eq!(storage.get(&key, "null"), None);

        let rows = storage.export();
        assert_eq!(rows.len(), 2);
        assert!(
            rows.iter()
                .all(|(origin, _, _)| origin == "https://example.test")
        );
    }

    #[test]
    fn storage_service_isolates_kinds_enforces_quotas_and_emits_changes() {
        let service: StorageService<u64> = StorageService::default();
        service.create_session(1);
        let origin = StorageKey::parse("https://app.test").expect("origin");
        let local = StorageTarget::Local {
            origin: origin.clone(),
        };
        let session_one = StorageTarget::Session {
            namespace: 1,
            origin: origin.clone(),
        };
        let session_two = StorageTarget::Session {
            namespace: 2,
            origin,
        };

        assert_eq!(
            service.set(&local, "k", "v1"),
            Ok(Some(StorageChange::Set {
                key: "k".to_owned(),
                old_value: None,
                new_value: "v1".to_owned(),
            }))
        );
        assert_eq!(
            service.set(&local, "k", "v1"),
            Ok(None),
            "unchanged writes produce no storage change event"
        );
        assert_eq!(
            service.set(&session_one, "k", "s1"),
            Ok(Some(StorageChange::Set {
                key: "k".to_owned(),
                old_value: None,
                new_value: "s1".to_owned(),
            }))
        );
        assert!(service.copy_session(1, 2));
        assert_eq!(
            service.get(&session_two, "k").as_deref(),
            Some("s1"),
            "copy_session copies the existing namespace to the target"
        );
        let _ = service.set(&session_two, "k", "s2");
        assert_eq!(
            service.get(&session_one, "k").as_deref(),
            Some("s1"),
            "copied session namespaces diverge independently"
        );
        assert!(
            !service.copy_session(9, 10),
            "copying an absent namespace reports that nothing was copied"
        );

        let huge = "x".repeat(STORAGE_QUOTA_BYTES + 1);
        assert_eq!(
            service.set(&local, "big", &huge),
            Err(StorageError::QuotaExceeded)
        );
    }

    #[test]
    fn storage_limits_make_the_effective_ceiling_explicit() {
        let half = STORAGE_QUOTA_BYTES / 2;
        let aggregate = StorageLimits {
            per_origin: STORAGE_QUOTA_BYTES,
            aggregate_remaining: half,
        };
        assert_eq!(aggregate.effective_bytes(), half);
        let mut area = StorageArea::default();
        assert_eq!(
            area.set("k", &"x".repeat(half), aggregate),
            Err(StorageError::QuotaExceeded),
            "the aggregate remainder bounds a write below the origin quota"
        );

        let per_origin = StorageLimits {
            per_origin: half,
            aggregate_remaining: STORAGE_QUOTA_BYTES,
        };
        assert!(area.set("k", &"x".repeat(half - 1), per_origin).is_ok());
    }

    #[test]
    fn session_storage_export_import_round_trips_sorted_rows() {
        let storage: SessionStorage<u64> = SessionStorage::default();
        storage.create(7);
        let origin = StorageKey::parse("https://app.test").expect("a tuple origin");
        let _ = storage.set(7, &origin, "b", "2");
        let _ = storage.set(7, &origin, "a", "1");

        let rows = storage.export(7);
        assert_eq!(
            rows,
            vec![
                (
                    "https://app.test".to_owned(),
                    "a".to_owned(),
                    "1".to_owned()
                ),
                (
                    "https://app.test".to_owned(),
                    "b".to_owned(),
                    "2".to_owned()
                ),
            ],
            "export drops the sort in (origin, key, value) order"
        );

        storage.remove_namespace(7);
        storage.import(7, rows.clone());
        assert_eq!(
            storage.export(7),
            rows,
            "import drops a key or value from the exported rows"
        );
    }

    #[test]
    fn session_storage_import_normalizes_origins() {
        let storage: SessionStorage<u64> = SessionStorage::default();
        storage.import(
            1,
            vec![
                (
                    "https://example.test/a?b#c".to_owned(),
                    "one".to_owned(),
                    "1".to_owned(),
                ),
                (
                    "HTTPS://EXAMPLE.TEST/".to_owned(),
                    "two".to_owned(),
                    "2".to_owned(),
                ),
                (
                    "about:blank".to_owned(),
                    "opaque".to_owned(),
                    "3".to_owned(),
                ),
            ],
        );
        let key = StorageKey::parse("https://example.test").expect("a tuple origin");
        assert_eq!(
            storage.get(1, &key, "one").as_deref(),
            Some("1"),
            "import keeps the raw origin instead of parsing it"
        );
        assert_eq!(
            storage.get(1, &key, "two").as_deref(),
            Some("2"),
            "import treats two spellings of one origin as different areas"
        );
        assert_eq!(storage.export(1).len(), 2, "import stores an opaque origin");
    }

    #[test]
    fn session_storage_export_import_isolates_namespaces() {
        let storage: SessionStorage<u64> = SessionStorage::default();
        storage.create(1);
        storage.create(2);
        let origin = StorageKey::parse("https://app.test").expect("a tuple origin");
        let _ = storage.set(1, &origin, "one", "1");
        let _ = storage.set(2, &origin, "two", "2");

        let rows = storage.export(1);
        assert_eq!(
            rows.len(),
            1,
            "export reads every namespace instead of the requested one"
        );
        storage.import(3, rows.clone());
        assert_eq!(
            storage.export(1),
            rows,
            "importing another namespace mutates the source namespace"
        );
        assert_eq!(
            storage.export(2),
            vec![(
                "https://app.test".to_owned(),
                "two".to_owned(),
                "2".to_owned()
            )],
            "import overwrites a namespace it was not given"
        );
        assert_eq!(
            storage.export(3),
            rows,
            "import does not create the target namespace"
        );
    }

    #[test]
    fn session_storage_import_replaces_existing_namespace_areas() {
        let storage: SessionStorage<u64> = SessionStorage::default();
        let old = StorageKey::parse("https://old.test").expect("a tuple origin");
        let new = StorageKey::parse("https://new.test").expect("a tuple origin");
        storage.create(5);
        let _ = storage.set(5, &old, "stale", "1");
        storage.import(
            5,
            vec![(
                "https://new.test".to_owned(),
                "fresh".to_owned(),
                "2".to_owned(),
            )],
        );

        assert_eq!(
            storage.get(5, &old, "stale"),
            None,
            "import merges into the existing areas instead of replacing them"
        );
        assert_eq!(storage.get(5, &new, "fresh").as_deref(), Some("2"));
    }

    #[test]
    fn session_storage_import_enforces_namespace_quota() {
        let storage: SessionStorage<u64> = SessionStorage::default();
        let origin = StorageKey::parse("https://app.test").expect("a tuple origin");
        let huge = "x".repeat(SESSION_STORAGE_QUOTA_BYTES + 1);
        storage.import(
            1,
            vec![("https://app.test".to_owned(), "big".to_owned(), huge)],
        );

        assert_eq!(
            storage.export(1),
            Vec::new(),
            "import bounds rows by the aggregate quota instead of the session quota"
        );
        assert_eq!(
            storage.set(1, &origin, "small", "v"),
            Ok(Some(StorageChange::Set {
                key: "small".to_owned(),
                old_value: None,
                new_value: "v".to_owned(),
            })),
            "a rejected oversized row must not consume the namespace quota"
        );
    }

    #[test]
    fn overwriting_near_the_origin_quota_counts_the_replaced_bytes() {
        let storage = StorageAreas::default();
        let origin = StorageKey::parse("https://app.test").expect("a tuple origin");
        let value = "x".repeat(STORAGE_QUOTA_BYTES - 1);
        assert!(matches!(
            storage.set(&origin, "k", &value),
            Ok(Some(StorageChange::Set { .. }))
        ));
        let replacement = "y".repeat(STORAGE_QUOTA_BYTES - 1);
        assert_eq!(
            storage.set(&origin, "k", &replacement),
            Ok(Some(StorageChange::Set {
                key: "k".to_owned(),
                old_value: Some(value),
                new_value: replacement,
            }))
        );
        let overflow = "z".repeat(STORAGE_QUOTA_BYTES);
        assert_eq!(
            storage.set(&origin, "k", &overflow),
            Err(StorageError::QuotaExceeded)
        );
    }

    #[test]
    fn the_thirteenth_origin_is_bounded_by_the_aggregate_quota() {
        let storage = StorageAreas::default();
        let value = "x".repeat(STORAGE_QUOTA_BYTES - 1);
        let origin = |index: usize| {
            StorageKey::parse(&format!("https://o{index}.test")).expect("a tuple origin")
        };
        for index in 0..12 {
            assert!(storage.set(&origin(index), "k", &value).is_ok());
        }
        let thirteenth = origin(12);
        assert_eq!(
            storage.set(&thirteenth, "k", &value),
            Err(StorageError::QuotaExceeded),
            "12 origins at the 5 MiB origin quota leave 4 MiB of the 64 MiB total"
        );
        let fits = "x".repeat(4 * 1024 * 1024 - 1);
        assert!(storage.set(&thirteenth, "k", &fits).is_ok());
        assert_eq!(storage.export().len(), 13);
        assert_eq!(
            storage.set(&origin(13), "k", "v"),
            Err(StorageError::QuotaExceeded)
        );
    }

    #[test]
    fn session_storage_shares_one_aggregate_quota_across_origins() {
        let storage: SessionStorage<u64> = SessionStorage::default();
        storage.create(1);
        let value = "x".repeat(STORAGE_QUOTA_BYTES - 1);
        let origin = |index: usize| {
            StorageKey::parse(&format!("https://o{index}.test")).expect("a tuple origin")
        };
        for index in 0..3 {
            assert!(storage.set(1, &origin(index), "k", &value).is_ok());
        }
        assert_eq!(
            storage.set(1, &origin(3), "k", &value),
            Err(StorageError::QuotaExceeded),
            "three 5 MiB origins leave 1 MiB of the 16 MiB session total"
        );
        let fits = "x".repeat(1024 * 1024 - 1);
        assert!(storage.set(1, &origin(3), "k", &fits).is_ok());
        assert_eq!(
            storage.set(1, &origin(4), "k", "v"),
            Err(StorageError::QuotaExceeded)
        );
    }

    #[test]
    fn import_drops_rows_past_the_aggregate_quota_without_partial_writes() {
        let storage = StorageAreas::default();
        let value = "x".repeat(STORAGE_QUOTA_BYTES - 1);
        let rows: Vec<(String, String, String)> = (0..14)
            .map(|index| {
                (
                    format!("https://o{index}.test"),
                    "k".to_owned(),
                    value.clone(),
                )
            })
            .collect();
        let report = storage.import(rows);
        assert_eq!(
            report,
            ImportReport {
                imported: 12,
                invalid_origins: Vec::new(),
                quota_exceeded: vec!["https://o12.test".to_owned(), "https://o13.test".to_owned()],
            },
            "import reports the rows it had to drop"
        );
        let exported = storage.export();
        assert_eq!(
            exported.len(),
            12,
            "the 13th 5 MiB origin exceeds the 4 MiB left in the 64 MiB total"
        );
        assert!(
            exported
                .iter()
                .all(|(origin, _, _)| origin != "https://o12.test" && origin != "https://o13.test")
        );
        assert_eq!(
            storage.set(
                &StorageKey::parse("https://o12.test").expect("a tuple origin"),
                "k",
                "v"
            ),
            Ok(Some(StorageChange::Set {
                key: "k".to_owned(),
                old_value: None,
                new_value: "v".to_owned(),
            })),
            "a rejected import row must not reserve quota"
        );
    }

    #[test]
    fn import_reports_invalid_origins_instead_of_silently_dropping_them() {
        let storage = StorageAreas::default();
        let report = storage.import(vec![
            ("https://ok.test".to_owned(), "k".to_owned(), "1".to_owned()),
            (
                "about:blank".to_owned(),
                "opaque".to_owned(),
                "2".to_owned(),
            ),
            ("null".to_owned(), "null".to_owned(), "3".to_owned()),
        ]);
        assert_eq!(
            report,
            ImportReport {
                imported: 1,
                invalid_origins: vec!["about:blank".to_owned(), "null".to_owned()],
                quota_exceeded: Vec::new(),
            }
        );
        assert_eq!(storage.export().len(), 1);
    }
}
