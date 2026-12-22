use std::io;
use std::sync::Arc;

use super::store::ProfileStorage;
use crate::storage::{CookieStore, StorageAreas};

pub(crate) async fn persist(
    store: Arc<dyn ProfileStorage>,
    cookies: Arc<CookieStore>,
    local_storage: Arc<StorageAreas>,
    indexed_db: Arc<StorageAreas>,
) -> io::Result<()> {
    rt::run_blocking(move || save(&*store, &cookies, &local_storage, &indexed_db))
        .await
        .map_err(io::Error::other)?
}

fn save(
    store: &dyn ProfileStorage,
    cookies: &CookieStore,
    local_storage: &StorageAreas,
    indexed_db: &StorageAreas,
) -> io::Result<()> {
    store.save_cookies(cookies)?;
    store.save_local_storage(local_storage)?;
    store.save_indexed_db(indexed_db)
}
