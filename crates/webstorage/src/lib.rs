// https://html.spec.whatwg.org/multipage/webstorage.html#the-localstorage-attribute
// https://w3c.github.io/IndexedDB/#database

mod blob;

pub use blob::{
    BlobEnvironment, BlobRecord, BlobRequester, MAX_OBJECT_URL_BYTES, NavigationBlob,
    ObjectUrlError, ObjectUrlStore, object_url_key,
};

use rt::SyncMutex;
use std::collections::HashMap;
use std::fmt;
use std::hash::Hash;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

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
    areas: SyncMutex<StorageMap>,
    dirty: AtomicBool,
    persistence: Option<Arc<dyn StoragePersistence>>,
}

impl StorageAreas {
    #[must_use]
    pub fn with_persistence(persistence: Arc<dyn StoragePersistence>) -> Self {
        Self {
            areas: SyncMutex::new(StorageMap::default()),
            dirty: AtomicBool::new(false),
            persistence: Some(persistence),
        }
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-getitem
    #[must_use]
    pub fn get(&self, origin: &StorageKey, key: &str) -> Option<String> {
        self.areas.lock().get(origin, key)
    }

    #[must_use]
    pub fn keys(&self, origin: &StorageKey) -> Vec<String> {
        self.areas.lock().keys(origin)
    }

    #[must_use]
    pub fn sorted_entries(&self, origin: &StorageKey) -> Vec<(String, String)> {
        self.areas.lock().sorted_entries(origin)
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#dom-storage-setitem
    pub fn set(
        &self,
        origin: &StorageKey,
        key: &str,
        value: &str,
    ) -> Result<Option<StorageChange>, StorageError> {
        let mut areas = self.areas.lock();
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
        let mut areas = self.areas.lock();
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
        let mut areas = self.areas.lock();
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
        self.areas.lock().clear_all();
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
        self.areas.lock().export()
    }

    pub fn import(&self, rows: impl IntoIterator<Item = (String, String, String)>) -> ImportReport {
        let mut areas = self.areas.lock();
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
        let report = self.areas.lock().import(rows, TOTAL_STORAGE_QUOTA_BYTES);
        self.dirty.store(false, Ordering::SeqCst);
        report
    }
}

pub struct SessionStorage<K> {
    namespaces: SyncMutex<HashMap<K, StorageMap>>,
}

impl<K> Default for SessionStorage<K> {
    fn default() -> Self {
        Self {
            namespaces: SyncMutex::new(HashMap::new()),
        }
    }
}

impl<K: Copy + Eq + Hash> SessionStorage<K> {
    pub fn create(&self, namespace: K) {
        self.namespaces.lock().entry(namespace).or_default();
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#copy-session-storage
    pub fn copy(&self, source: K, target: K) -> bool {
        let mut namespaces = self.namespaces.lock();
        let Some(namespace) = namespaces.get(&source).cloned() else {
            return false;
        };
        namespaces.insert(target, namespace);
        true
    }

    pub fn remove_namespace(&self, namespace: K) {
        self.namespaces.lock().remove(&namespace);
    }

    pub fn clear_all(&self) {
        self.namespaces.lock().clear();
    }

    #[must_use]
    pub fn get(&self, namespace: K, origin: &StorageKey, key: &str) -> Option<String> {
        self.namespaces
            .lock()
            .get(&namespace)
            .and_then(|areas| areas.get(origin, key))
    }

    #[must_use]
    pub fn keys(&self, namespace: K, origin: &StorageKey) -> Vec<String> {
        self.namespaces
            .lock()
            .get(&namespace)
            .map_or_default(|areas| areas.keys(origin))
    }

    #[must_use]
    pub fn sorted_entries(&self, namespace: K, origin: &StorageKey) -> Vec<(String, String)> {
        self.namespaces
            .lock()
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
        let mut namespaces = self.namespaces.lock();
        let Some(areas) = namespaces.get_mut(&namespace) else {
            return Ok(None);
        };
        areas.set(origin, key, value, SESSION_STORAGE_QUOTA_BYTES)
    }

    pub fn remove(&self, namespace: K, origin: &StorageKey, key: &str) -> Option<StorageChange> {
        self.namespaces
            .lock()
            .get_mut(&namespace)?
            .remove(origin, key)
    }

    pub fn clear(&self, namespace: K, origin: &StorageKey) -> Option<StorageChange> {
        self.namespaces.lock().get_mut(&namespace)?.clear(origin)
    }

    #[must_use]
    pub fn export(&self, namespace: K) -> Vec<(String, String, String)> {
        self.namespaces
            .lock()
            .get(&namespace)
            .map_or_default(StorageMap::export)
    }

    pub fn import(
        &self,
        namespace: K,
        rows: impl IntoIterator<Item = (String, String, String)>,
    ) -> ImportReport {
        let mut namespaces = self.namespaces.lock();
        let areas = namespaces.entry(namespace).or_default();
        areas.import(rows, SESSION_STORAGE_QUOTA_BYTES)
    }
}
