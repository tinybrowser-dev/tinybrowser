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
use std::sync::{Arc, Mutex, PoisonError};

use indexmap::IndexMap;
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

pub trait StoragePersistence: Send + Sync {
    fn put(&self, origin: &str, key: &str, value: &str);
    fn remove(&self, origin: &str, key: &str);
    fn clear_origin(&self, origin: &str);
    fn clear_all(&self);
    fn replace_all(&self, rows: &[(String, String, String)]);
}

#[derive(Clone, Debug, Default)]
pub struct StorageArea {
    entries: IndexMap<String, String>,
    used_bytes: usize,
}

impl StorageArea {
    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-getitem
    #[must_use]
    pub fn get(&self, key: &str) -> Option<String> {
        self.entries.get(key).cloned()
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-key
    #[must_use]
    pub fn keys(&self) -> Vec<String> {
        self.entries.keys().cloned().collect()
    }

    pub fn entries(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
    }

    #[must_use]
    pub fn used_bytes(&self) -> usize {
        self.used_bytes
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-setitem
    pub fn set(
        &mut self,
        key: &str,
        value: &str,
        limits: StorageLimits,
    ) -> Result<Option<StorageChange>, StorageError> {
        if let Some(existing) = self.entries.get(key) {
            if existing == value {
                return Ok(None);
            }
            let replaced = key.len() + existing.len();
            let next_used = self.used_bytes - replaced + key.len() + value.len();
            if next_used > limits.effective_bytes() {
                return Err(StorageError::QuotaExceeded);
            }
            let old = existing.clone();
            if let Some(slot) = self.entries.get_mut(key) {
                value.clone_into(slot);
            }
            self.used_bytes = next_used;
            return Ok(Some(StorageChange::Set {
                key: key.to_owned(),
                old_value: Some(old),
                new_value: value.to_owned(),
            }));
        }
        let next_used = self.used_bytes + key.len() + value.len();
        if next_used > limits.effective_bytes() {
            return Err(StorageError::QuotaExceeded);
        }
        self.entries.insert(key.to_owned(), value.to_owned());
        self.used_bytes = next_used;
        Ok(Some(StorageChange::Set {
            key: key.to_owned(),
            old_value: None,
            new_value: value.to_owned(),
        }))
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-removeitem
    pub fn remove(&mut self, key: &str) -> Option<StorageChange> {
        let (removed_key, old) = self.entries.shift_remove_entry(key)?;
        self.used_bytes -= removed_key.len() + old.len();
        Some(StorageChange::Remove {
            key: removed_key,
            old_value: old,
        })
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-clear
    pub fn clear(&mut self) -> Option<StorageChange> {
        if self.entries.is_empty() {
            return None;
        }
        self.entries.clear();
        self.used_bytes = 0;
        Some(StorageChange::Clear)
    }
}

#[derive(Clone, Default)]
struct StorageMap {
    areas: HashMap<StorageKey, StorageArea>,
    total_used_bytes: usize,
}

impl StorageMap {
    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-getitem
    fn get(&self, origin: &StorageKey, key: &str) -> Option<String> {
        self.areas.get(origin).and_then(|area| area.get(key))
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-key
    fn keys(&self, origin: &StorageKey) -> Vec<String> {
        self.areas.get(origin).map_or_default(StorageArea::keys)
    }

    fn sorted_entries(&self, origin: &StorageKey) -> Vec<(String, String)> {
        let Some(area) = self.areas.get(origin) else {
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
    fn set(
        &mut self,
        origin: &StorageKey,
        key: &str,
        value: &str,
        aggregate_limit: usize,
    ) -> Result<Option<StorageChange>, StorageError> {
        let current_used = self.areas.get(origin).map_or(0, StorageArea::used_bytes);
        let other_used = self.total_used_bytes - current_used;
        let limits = StorageLimits {
            per_origin: STORAGE_QUOTA_BYTES,
            aggregate_remaining: aggregate_limit.saturating_sub(other_used),
        };
        let area = self.areas.entry(origin.clone()).or_default();
        let change = area.set(key, value, limits)?;
        self.total_used_bytes = other_used + area.used_bytes();
        Ok(change)
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-removeitem
    fn remove(&mut self, origin: &StorageKey, key: &str) -> Option<StorageChange> {
        let area = self.areas.get_mut(origin)?;
        let before = area.used_bytes();
        let change = area.remove(key)?;
        self.total_used_bytes -= before - area.used_bytes();
        Some(change)
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-clear
    fn clear(&mut self, origin: &StorageKey) -> Option<StorageChange> {
        let area = self.areas.get_mut(origin)?;
        let before = area.used_bytes();
        let change = area.clear()?;
        self.total_used_bytes -= before;
        Some(change)
    }

    fn clear_all(&mut self) {
        self.areas.clear();
        self.total_used_bytes = 0;
    }

    fn export(&self) -> Vec<(String, String, String)> {
        let mut rows = Vec::new();
        for (origin, area) in &self.areas {
            for (key, value) in area.entries() {
                rows.push((origin.to_string(), key.to_owned(), value.to_owned()));
            }
        }
        rows.sort();
        rows
    }

    fn import(
        &mut self,
        rows: impl IntoIterator<Item = (String, String, String)>,
        aggregate_limit: usize,
    ) -> ImportReport {
        self.areas.clear();
        self.total_used_bytes = 0;
        let mut report = ImportReport::default();
        for (origin, key, value) in rows {
            let Some(parsed) = StorageKey::parse(&origin) else {
                report.invalid_origins.push(origin);
                continue;
            };
            match self.set(&parsed, &key, &value, aggregate_limit) {
                Ok(_) => report.imported += 1,
                Err(StorageError::QuotaExceeded) => report.quota_exceeded.push(parsed.to_string()),
            }
        }
        report
    }
}

#[derive(Default)]
pub struct StorageAreas {
    areas: Mutex<StorageMap>,
    dirty: AtomicBool,
    persistence: Option<Arc<dyn StoragePersistence>>,
}

impl StorageAreas {
    #[must_use]
    pub fn with_persistence(persistence: Arc<dyn StoragePersistence>) -> Self {
        Self {
            areas: Mutex::new(StorageMap::default()),
            dirty: AtomicBool::new(false),
            persistence: Some(persistence),
        }
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-getitem
    #[must_use]
    pub fn get(&self, origin: &StorageKey, key: &str) -> Option<String> {
        self.areas
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(origin, key)
    }

    #[must_use]
    pub fn keys(&self, origin: &StorageKey) -> Vec<String> {
        self.areas
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .keys(origin)
    }

    #[must_use]
    pub fn sorted_entries(&self, origin: &StorageKey) -> Vec<(String, String)> {
        self.areas
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .sorted_entries(origin)
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-setitem
    pub fn set(
        &self,
        origin: &StorageKey,
        key: &str,
        value: &str,
    ) -> Result<Option<StorageChange>, StorageError> {
        let mut areas = self.areas.lock().unwrap_or_else(PoisonError::into_inner);
        let change = areas.set(origin, key, value, TOTAL_STORAGE_QUOTA_BYTES)?;
        let Some(change) = change else {
            return Ok(None);
        };
        drop(areas);
        if let Some(persistence) = &self.persistence {
            persistence.put(&origin.to_string(), key, value);
        } else {
            self.dirty.store(true, Ordering::SeqCst);
        }
        Ok(Some(change))
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-removeitem
    pub fn remove(&self, origin: &StorageKey, key: &str) -> Option<StorageChange> {
        let mut areas = self.areas.lock().unwrap_or_else(PoisonError::into_inner);
        let change = areas.remove(origin, key)?;
        drop(areas);
        if let Some(persistence) = &self.persistence {
            persistence.remove(&origin.to_string(), key);
        } else {
            self.dirty.store(true, Ordering::SeqCst);
        }
        Some(change)
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-clear
    pub fn clear(&self, origin: &StorageKey) -> Option<StorageChange> {
        let mut areas = self.areas.lock().unwrap_or_else(PoisonError::into_inner);
        let change = areas.clear(origin)?;
        drop(areas);
        if let Some(persistence) = &self.persistence {
            persistence.clear_origin(&origin.to_string());
        } else {
            self.dirty.store(true, Ordering::SeqCst);
        }
        Some(change)
    }

    pub fn clear_all(&self) {
        self.areas
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear_all();
        if let Some(persistence) = &self.persistence {
            persistence.clear_all();
        } else {
            self.dirty.store(true, Ordering::SeqCst);
        }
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
        self.areas
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .export()
    }

    pub fn import(&self, rows: impl IntoIterator<Item = (String, String, String)>) -> ImportReport {
        let mut areas = self.areas.lock().unwrap_or_else(PoisonError::into_inner);
        let report = areas.import(rows, TOTAL_STORAGE_QUOTA_BYTES);
        let snapshot = self.persistence.as_ref().map(|_| areas.export());
        drop(areas);
        if let (Some(persistence), Some(snapshot)) = (&self.persistence, snapshot) {
            persistence.replace_all(&snapshot);
        } else {
            self.dirty.store(true, Ordering::SeqCst);
        }
        report
    }

    pub fn import_loaded(
        &self,
        rows: impl IntoIterator<Item = (String, String, String)>,
    ) -> ImportReport {
        let report = self
            .areas
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .import(rows, TOTAL_STORAGE_QUOTA_BYTES);
        self.dirty.store(false, Ordering::SeqCst);
        report
    }
}

pub struct SessionStorage<K> {
    namespaces: Mutex<HashMap<K, StorageMap>>,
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
            .and_then(|areas| areas.get(origin, key))
    }

    #[must_use]
    pub fn keys(&self, namespace: K, origin: &StorageKey) -> Vec<String> {
        self.namespaces
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&namespace)
            .map_or_default(|areas| areas.keys(origin))
    }

    #[must_use]
    pub fn sorted_entries(&self, namespace: K, origin: &StorageKey) -> Vec<(String, String)> {
        self.namespaces
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&namespace)
            .map_or_default(|areas| areas.sorted_entries(origin))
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
        areas.set(origin, key, value, SESSION_STORAGE_QUOTA_BYTES)
    }

    pub fn remove(&self, namespace: K, origin: &StorageKey, key: &str) -> Option<StorageChange> {
        self.namespaces
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(&namespace)?
            .remove(origin, key)
    }

    pub fn clear(&self, namespace: K, origin: &StorageKey) -> Option<StorageChange> {
        self.namespaces
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get_mut(&namespace)?
            .clear(origin)
    }

    #[must_use]
    pub fn export(&self, namespace: K) -> Vec<(String, String, String)> {
        self.namespaces
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&namespace)
            .map_or_default(StorageMap::export)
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
        areas.import(rows, SESSION_STORAGE_QUOTA_BYTES)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        ImportReport, SESSION_STORAGE_QUOTA_BYTES, STORAGE_QUOTA_BYTES, SessionStorage,
        StorageArea, StorageAreas, StorageChange, StorageError, StorageKey, StorageLimits,
    };

    #[test]
    fn storage_normalizes_every_spelling_of_one_origin() {
        let rows = vec![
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
            ("null".to_owned(), "null".to_owned(), "4".to_owned()),
        ];
        let key = StorageKey::parse("HTTPS://EXAMPLE.TEST").expect("a tuple origin");
        let storage = StorageAreas::default();
        storage.import(rows.clone());
        assert_eq!(storage.get(&key, "one").as_deref(), Some("1"));
        assert_eq!(storage.get(&key, "two").as_deref(), Some("2"));
        assert_eq!(storage.get(&key, "opaque"), None);
        assert_eq!(storage.get(&key, "null"), None);

        let exported = storage.export();
        assert_eq!(exported.len(), 2);
        assert!(
            exported
                .iter()
                .all(|(origin, _, _)| origin == "https://example.test")
        );

        let session: SessionStorage<u64> = SessionStorage::default();
        session.import(1, rows);
        assert_eq!(session.get(1, &key, "one").as_deref(), Some("1"));
        assert_eq!(session.get(1, &key, "two").as_deref(), Some("2"));
        assert_eq!(session.export(1).len(), 2, "import drops opaque origins");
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
            "export sorts rows in (origin, key, value) order"
        );

        storage.remove_namespace(7);
        storage.import(7, rows.clone());
        assert_eq!(
            storage.export(7),
            rows,
            "import round trips the exported rows"
        );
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
        assert_eq!(rows.len(), 1, "export reads only the requested namespace");
        storage.import(3, rows.clone());
        assert_eq!(
            storage.export(1),
            rows,
            "importing another namespace leaves the source namespace unchanged"
        );
        assert_eq!(
            storage.export(2),
            vec![(
                "https://app.test".to_owned(),
                "two".to_owned(),
                "2".to_owned()
            )],
            "import replaces only the target namespace"
        );
        assert_eq!(
            storage.export(3),
            rows,
            "import creates the target namespace"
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
            "import replaces the existing areas"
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
            "import bounds rows by the session quota"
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

    #[test]
    fn storage_area_preserves_insertion_order_and_tracks_used_bytes() {
        let limits = StorageLimits {
            per_origin: STORAGE_QUOTA_BYTES,
            aggregate_remaining: STORAGE_QUOTA_BYTES,
        };
        let mut area = StorageArea::default();
        assert_eq!(area.used_bytes(), 0);
        assert!(area.set("first", "11", limits).is_ok());
        assert!(area.set("second", "222", limits).is_ok());
        assert!(area.set("third", "3333", limits).is_ok());
        assert_eq!(area.keys(), vec!["first", "second", "third"]);
        assert_eq!(area.used_bytes(), (5 + 2) + (6 + 3) + (5 + 4));

        assert!(area.set("second", "2", limits).is_ok());
        assert_eq!(area.keys(), vec!["first", "second", "third"]);
        assert_eq!(area.used_bytes(), (5 + 2) + (6 + 1) + (5 + 4));

        assert!(area.remove("second").is_some());
        assert_eq!(area.keys(), vec!["first", "third"]);
        assert_eq!(area.used_bytes(), (5 + 2) + (5 + 4));

        assert!(area.clear().is_some());
        assert_eq!(area.keys(), Vec::<String>::new());
        assert_eq!(area.used_bytes(), 0);
    }

    #[test]
    fn storage_areas_forward_mutations_to_persistence_without_dirtying_on_load() {
        use std::sync::{Arc, Mutex, PoisonError};

        use super::StoragePersistence;

        #[derive(Default)]
        struct RecordingPersistence(Mutex<Vec<String>>);

        impl StoragePersistence for RecordingPersistence {
            fn put(&self, origin: &str, key: &str, value: &str) {
                self.0
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(format!("put:{origin}:{key}={value}"));
            }

            fn remove(&self, origin: &str, key: &str) {
                self.0
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(format!("remove:{origin}:{key}"));
            }

            fn clear_origin(&self, origin: &str) {
                self.0
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(format!("clear:{origin}"));
            }

            fn clear_all(&self) {
                self.0
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push("clear_all".to_owned());
            }

            fn replace_all(&self, rows: &[(String, String, String)]) {
                self.0
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .push(format!("replace:{}", rows.len()));
            }
        }

        let log = Arc::new(RecordingPersistence::default());
        let storage =
            StorageAreas::with_persistence(Arc::clone(&log) as Arc<dyn StoragePersistence>);
        let origin = StorageKey::parse("https://app.test").expect("origin");

        storage.import_loaded(vec![(
            "https://app.test".to_owned(),
            "loaded".to_owned(),
            "1".to_owned(),
        )]);
        assert!(!storage.is_dirty());
        assert_eq!(
            *log.0.lock().unwrap_or_else(PoisonError::into_inner),
            Vec::<String>::new()
        );

        assert!(storage.set(&origin, "a", "1").is_ok());
        assert_eq!(storage.set(&origin, "a", "1"), Ok(None));
        assert!(storage.remove(&origin, "a").is_some());
        assert!(storage.clear(&origin).is_some());
        storage.clear_all();
        storage.import(vec![(
            "https://app.test".to_owned(),
            "b".to_owned(),
            "2".to_owned(),
        )]);

        assert_eq!(
            *log.0.lock().unwrap_or_else(PoisonError::into_inner),
            vec![
                "put:https://app.test:a=1",
                "remove:https://app.test:a",
                "clear:https://app.test",
                "clear_all",
                "replace:1",
            ]
        );
    }
}
