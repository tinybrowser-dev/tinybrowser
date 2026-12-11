use std::io;

use crate::extension::ExtensionState;
use crate::storage::{CookieStore, StorageAreas};

pub(crate) trait ProfileStorage: Send + Sync {
    fn load_cookies(&self, cookies: &CookieStore) -> io::Result<()>;
    fn save_cookies(&self, cookies: &CookieStore) -> io::Result<()>;
    fn load_local_storage(&self, storage: &StorageAreas) -> io::Result<()>;
    fn save_local_storage(&self, storage: &StorageAreas) -> io::Result<()>;
    fn load_indexed_db(&self, storage: &StorageAreas) -> io::Result<()>;
    fn save_indexed_db(&self, storage: &StorageAreas) -> io::Result<()>;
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

#[derive(Default)]
pub(crate) struct MemoryProfileStorage;

impl ProfileStorage for MemoryProfileStorage {
    fn load_cookies(&self, _cookies: &CookieStore) -> io::Result<()> {
        Ok(())
    }

    fn save_cookies(&self, _cookies: &CookieStore) -> io::Result<()> {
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
