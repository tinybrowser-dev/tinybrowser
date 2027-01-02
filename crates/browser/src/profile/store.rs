use std::io;
use std::sync::Arc;

use webstorage::StoragePersistence;

use crate::extension::ExtensionState;
use crate::script_cache::{MemoryScriptCache, ScriptCache};
use crate::storage::{CookieStore, StorageAreas};

pub(crate) trait ProfileStorage: Send + Sync {
    fn script_cache(&self) -> Arc<dyn ScriptCache>;
    fn load_cookies(&self, cookies: &CookieStore) -> io::Result<()>;
    fn save_cookies(&self, cookies: &CookieStore) -> io::Result<()>;
    fn load_local_storage(&self, storage: &StorageAreas) -> io::Result<()>;
    fn save_local_storage(&self, storage: &StorageAreas) -> io::Result<()>;
    fn put_local_storage(&self, _origin: &str, _key: &str, _value: &str) -> io::Result<()> {
        Ok(())
    }
    fn remove_local_storage(&self, _origin: &str, _key: &str) -> io::Result<()> {
        Ok(())
    }
    fn clear_local_storage_origin(&self, _origin: &str) -> io::Result<()> {
        Ok(())
    }
    fn clear_local_storage_all(&self) -> io::Result<()> {
        Ok(())
    }
    fn replace_local_storage(&self, _rows: &[(String, String, String)]) -> io::Result<()> {
        Ok(())
    }
    fn load_indexed_db(&self, storage: &StorageAreas) -> io::Result<()>;
    fn save_indexed_db(&self, storage: &StorageAreas) -> io::Result<()>;
    fn put_indexed_db(&self, _origin: &str, _key: &str, _value: &str) -> io::Result<()> {
        Ok(())
    }
    fn remove_indexed_db(&self, _origin: &str, _key: &str) -> io::Result<()> {
        Ok(())
    }
    fn clear_indexed_db_origin(&self, _origin: &str) -> io::Result<()> {
        Ok(())
    }
    fn clear_indexed_db_all(&self) -> io::Result<()> {
        Ok(())
    }
    fn replace_indexed_db(&self, _rows: &[(String, String, String)]) -> io::Result<()> {
        Ok(())
    }
    fn load_extensions(&self, extensions: &ExtensionState) -> io::Result<()>;
    fn save_extensions(&self, extensions: &ExtensionState) -> io::Result<()>;
    // https://developer.chrome.com/docs/extensions/reference/api/storage — the local and sync areas are profile data, like cookies and local storage.
    fn load_extension_storage(&self, storage: &mut crate::extension::StorageData)
    -> io::Result<()>;
    fn save_extension_storage(&self, storage: &crate::extension::StorageData) -> io::Result<()>;
    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/event_router.cc — kRegisteredServiceWorkerEvents is profile data, so a worker can be woken from a listener its previous run registered
    fn load_extension_prefs(&self, prefs: &mut crate::extension::ExtensionPrefs) -> io::Result<()>;
    fn save_extension_prefs(&self, prefs: &crate::extension::ExtensionPrefs) -> io::Result<()>;
}

struct LocalStorageSink(Arc<dyn ProfileStorage>);

impl StoragePersistence for LocalStorageSink {
    fn put(&self, origin: &str, key: &str, value: &str) {
        if let Err(error) = self.0.put_local_storage(origin, key, value) {
            logging::warn!(target: "browser::profile", "localStorage write failed: {error}");
        }
    }

    fn remove(&self, origin: &str, key: &str) {
        if let Err(error) = self.0.remove_local_storage(origin, key) {
            logging::warn!(target: "browser::profile", "localStorage remove failed: {error}");
        }
    }

    fn clear_origin(&self, origin: &str) {
        if let Err(error) = self.0.clear_local_storage_origin(origin) {
            logging::warn!(target: "browser::profile", "localStorage clear failed: {error}");
        }
    }

    fn clear_all(&self) {
        if let Err(error) = self.0.clear_local_storage_all() {
            logging::warn!(target: "browser::profile", "localStorage clear_all failed: {error}");
        }
    }

    fn replace_all(&self, rows: &[(String, String, String)]) {
        if let Err(error) = self.0.replace_local_storage(rows) {
            logging::warn!(target: "browser::profile", "localStorage replace failed: {error}");
        }
    }
}

struct IndexedDbSink(Arc<dyn ProfileStorage>);

impl StoragePersistence for IndexedDbSink {
    fn put(&self, origin: &str, key: &str, value: &str) {
        if let Err(error) = self.0.put_indexed_db(origin, key, value) {
            logging::warn!(target: "browser::profile", "indexedDB write failed: {error}");
        }
    }

    fn remove(&self, origin: &str, key: &str) {
        if let Err(error) = self.0.remove_indexed_db(origin, key) {
            logging::warn!(target: "browser::profile", "indexedDB remove failed: {error}");
        }
    }

    fn clear_origin(&self, origin: &str) {
        if let Err(error) = self.0.clear_indexed_db_origin(origin) {
            logging::warn!(target: "browser::profile", "indexedDB clear failed: {error}");
        }
    }

    fn clear_all(&self) {
        if let Err(error) = self.0.clear_indexed_db_all() {
            logging::warn!(target: "browser::profile", "indexedDB clear_all failed: {error}");
        }
    }

    fn replace_all(&self, rows: &[(String, String, String)]) {
        if let Err(error) = self.0.replace_indexed_db(rows) {
            logging::warn!(target: "browser::profile", "indexedDB replace failed: {error}");
        }
    }
}

pub(crate) fn local_storage_persistence(
    store: Arc<dyn ProfileStorage>,
) -> Arc<dyn StoragePersistence> {
    Arc::new(LocalStorageSink(store))
}

pub(crate) fn indexed_db_persistence(
    store: Arc<dyn ProfileStorage>,
) -> Arc<dyn StoragePersistence> {
    Arc::new(IndexedDbSink(store))
}

#[derive(Default)]
pub(crate) struct MemoryProfileStorage;

impl ProfileStorage for MemoryProfileStorage {
    fn script_cache(&self) -> Arc<dyn ScriptCache> {
        Arc::new(MemoryScriptCache::default())
    }

    fn load_cookies(&self, cookies: &CookieStore) -> io::Result<()> {
        cookies.import_loaded(Vec::new());
        Ok(())
    }

    fn save_cookies(&self, cookies: &CookieStore) -> io::Result<()> {
        if let Some((_, revision)) = cookies.export_dirty() {
            cookies.mark_clean_at(revision);
        }
        Ok(())
    }

    fn load_local_storage(&self, _storage: &StorageAreas) -> io::Result<()> {
        Ok(())
    }

    fn save_local_storage(&self, storage: &StorageAreas) -> io::Result<()> {
        storage.mark_clean();
        Ok(())
    }

    fn load_indexed_db(&self, _storage: &StorageAreas) -> io::Result<()> {
        Ok(())
    }

    fn save_indexed_db(&self, storage: &StorageAreas) -> io::Result<()> {
        storage.mark_clean();
        Ok(())
    }

    fn load_extensions(&self, _extensions: &ExtensionState) -> io::Result<()> {
        Ok(())
    }

    fn save_extensions(&self, extensions: &ExtensionState) -> io::Result<()> {
        extensions.mark_clean();
        Ok(())
    }

    fn load_extension_storage(
        &self,
        _storage: &mut crate::extension::StorageData,
    ) -> io::Result<()> {
        Ok(())
    }

    fn save_extension_storage(&self, _storage: &crate::extension::StorageData) -> io::Result<()> {
        Ok(())
    }

    fn load_extension_prefs(
        &self,
        _prefs: &mut crate::extension::ExtensionPrefs,
    ) -> io::Result<()> {
        Ok(())
    }

    fn save_extension_prefs(&self, _prefs: &crate::extension::ExtensionPrefs) -> io::Result<()> {
        Ok(())
    }
}
