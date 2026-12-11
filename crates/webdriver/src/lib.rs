// https://w3c.github.io/webdriver/
// https://w3c.github.io/webdriver-bidi/

mod actions;
mod bidi;
mod classic;
mod core;
mod navigation;
mod session;

#[cfg(feature = "native")]
mod native;

use std::sync::{Mutex as SyncMutex, MutexGuard, PoisonError};

pub(crate) fn lock<T>(mutex: &SyncMutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub use crate::bidi::Connection;
pub use crate::core::{
    Core, Endpoint, ExtensionSourceError, ExtensionSourceFuture, ExtensionSources, Flow,
    UploadFuture, Uploads,
};
#[cfg(feature = "native")]
pub use crate::native::{BidiClient, BidiClientError};
#[cfg(feature = "native")]
pub use crate::native::{Router, serve};
