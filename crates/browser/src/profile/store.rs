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
}
