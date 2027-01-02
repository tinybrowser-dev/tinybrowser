use std::fmt;
use std::ops::{Deref, DerefMut};
use std::sync::{
    Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard, TryLockError,
};

use crate::panic::SharedWrite;

// https://doc.rust-lang.org/reference/destructors.html#r-destructors.operation — fields drop in order, so the lock is free before the write counts as over.
pub struct SyncMutexGuard<'a, T: ?Sized> {
    data: MutexGuard<'a, T>,
    _write: SharedWrite,
}

impl<T: ?Sized> Deref for SyncMutexGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.data
    }
}

impl<T: ?Sized> DerefMut for SyncMutexGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.data
    }
}

pub struct SyncRwLockWriteGuard<'a, T: ?Sized> {
    data: RwLockWriteGuard<'a, T>,
    _write: SharedWrite,
}

impl<T: ?Sized> Deref for SyncRwLockWriteGuard<'_, T> {
    type Target = T;

    fn deref(&self) -> &T {
        &self.data
    }
}

impl<T: ?Sized> DerefMut for SyncRwLockWriteGuard<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        &mut self.data
    }
}

// https://html.spec.whatwg.org/multipage/webappapis.html#agent-cluster — for data that only one renderer and its workers can reach: it ends with the renderer, so a panic that holds it stays contained.
pub struct RendererMutex<T: ?Sized>(Mutex<T>);

impl<T> RendererMutex<T> {
    #[must_use]
    pub const fn new(value: T) -> Self {
        Self(Mutex::new(value))
    }

    #[must_use]
    pub fn into_inner(self) -> T {
        self.0.into_inner().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<T: ?Sized> RendererMutex<T> {
    pub fn lock(&self) -> MutexGuard<'_, T> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn get_mut(&mut self) -> &mut T {
        self.0.get_mut().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct SyncMutex<T: ?Sized>(Mutex<T>);

impl<T> SyncMutex<T> {
    #[must_use]
    pub const fn new(value: T) -> Self {
        Self(Mutex::new(value))
    }

    #[must_use]
    pub fn into_inner(self) -> T {
        self.0.into_inner().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<T: ?Sized> SyncMutex<T> {
    pub fn lock(&self) -> SyncMutexGuard<'_, T> {
        SyncMutexGuard {
            data: self.0.lock().unwrap_or_else(PoisonError::into_inner),
            _write: SharedWrite::begin(),
        }
    }

    pub fn try_lock(&self) -> Option<SyncMutexGuard<'_, T>> {
        let data = match self.0.try_lock() {
            Ok(data) => data,
            Err(TryLockError::Poisoned(error)) => error.into_inner(),
            Err(TryLockError::WouldBlock) => return None,
        };
        Some(SyncMutexGuard {
            data,
            _write: SharedWrite::begin(),
        })
    }

    pub fn get_mut(&mut self) -> &mut T {
        self.0.get_mut().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<T: Default> Default for SyncMutex<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

impl<T: ?Sized + fmt::Debug> fmt::Debug for SyncMutex<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

impl<T> From<T> for SyncMutex<T> {
    fn from(value: T) -> Self {
        Self::new(value)
    }
}

pub struct SyncRwLock<T: ?Sized>(RwLock<T>);

impl<T> SyncRwLock<T> {
    #[must_use]
    pub const fn new(value: T) -> Self {
        Self(RwLock::new(value))
    }

    #[must_use]
    pub fn into_inner(self) -> T {
        self.0.into_inner().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<T: ?Sized> SyncRwLock<T> {
    pub fn read(&self) -> RwLockReadGuard<'_, T> {
        self.0.read().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn write(&self) -> SyncRwLockWriteGuard<'_, T> {
        SyncRwLockWriteGuard {
            data: self.0.write().unwrap_or_else(PoisonError::into_inner),
            _write: SharedWrite::begin(),
        }
    }

    pub fn get_mut(&mut self) -> &mut T {
        self.0.get_mut().unwrap_or_else(PoisonError::into_inner)
    }
}

impl<T: Default> Default for SyncRwLock<T> {
    fn default() -> Self {
        Self::new(T::default())
    }
}

impl<T: ?Sized + fmt::Debug> fmt::Debug for SyncRwLock<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, f)
    }
}

impl<T> From<T> for SyncRwLock<T> {
    fn from(value: T) -> Self {
        Self::new(value)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use super::{RendererMutex, SyncMutex, SyncRwLock};
    use crate::{contain_panics_on_this_thread, panics_are_contained};

    #[test]
    fn a_shared_write_is_the_only_panic_that_escapes_a_renderer_thread() {
        contain_panics_on_this_thread();
        let (shared, other) = (SyncMutex::new(1_u32), SyncRwLock::new(1_u32));
        let private = RendererMutex::new(1_u32);
        assert!(panics_are_contained());

        let held = shared.lock();
        let nested = other.write();
        assert!(!panics_are_contained());
        drop(held);
        assert!(!panics_are_contained());
        drop(nested);
        assert!(panics_are_contained());

        let held = shared.try_lock().expect("nobody holds it");
        assert!(!panics_are_contained());
        drop(held);

        let _read = other.read();
        let _private = private.lock();
        assert!(panics_are_contained());
    }

    #[test]
    fn sync_mutex_recovers_after_a_panicking_holder() {
        let mutex = Arc::new(SyncMutex::new(1_u32));
        let poisoned = Arc::clone(&mutex);
        let result = std::thread::spawn(move || {
            let mut guard = poisoned.lock();
            *guard = 42;
            panic!("poison holder");
        })
        .join();
        assert!(result.is_err());

        assert_eq!(*mutex.lock(), 42);
        assert_eq!(*mutex.try_lock().expect("uncontended after panic"), 42);
        let owned = Arc::try_unwrap(mutex).expect("sole owner");
        assert_eq!(owned.into_inner(), 42);
    }

    #[test]
    fn sync_rwlock_recovers_after_a_panicking_writer() {
        let lock = Arc::new(SyncRwLock::new(1_u32));
        let poisoned = Arc::clone(&lock);
        let result = std::thread::spawn(move || {
            let mut guard = poisoned.write();
            *guard = 99;
            panic!("poison writer");
        })
        .join();
        assert!(result.is_err());

        assert_eq!(*lock.read(), 99);
        *lock.write() = 100;
        let owned = Arc::try_unwrap(lock).expect("sole owner");
        assert_eq!(owned.into_inner(), 100);
    }
}
