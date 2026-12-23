use std::fmt;
use std::sync::{
    Condvar, Mutex, MutexGuard, PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard,
    TryLockError,
};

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
    pub fn lock(&self) -> MutexGuard<'_, T> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn try_lock(&self) -> Option<MutexGuard<'_, T>> {
        match self.0.try_lock() {
            Ok(guard) => Some(guard),
            Err(TryLockError::Poisoned(error)) => Some(error.into_inner()),
            Err(TryLockError::WouldBlock) => None,
        }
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

#[derive(Debug, Default)]
pub struct SyncCondvar(Condvar);

impl SyncCondvar {
    #[must_use]
    pub const fn new() -> Self {
        Self(Condvar::new())
    }

    pub fn wait<'a, T>(&self, guard: MutexGuard<'a, T>) -> MutexGuard<'a, T> {
        self.0.wait(guard).unwrap_or_else(PoisonError::into_inner)
    }

    pub fn notify_one(&self) {
        self.0.notify_one();
    }

    pub fn notify_all(&self) {
        self.0.notify_all();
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

    pub fn write(&self) -> RwLockWriteGuard<'_, T> {
        self.0.write().unwrap_or_else(PoisonError::into_inner)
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

    use super::{SyncMutex, SyncRwLock};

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
