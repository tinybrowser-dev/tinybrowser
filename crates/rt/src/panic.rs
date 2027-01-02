use std::cell::Cell;
use std::marker::PhantomData;

thread_local! {
    static CONTAINED: Cell<bool> = const { Cell::new(false) };
    static SHARED_WRITES: Cell<usize> = const { Cell::new(0) };
}

// https://doc.rust-lang.org/std/panic/fn.set_hook.html — the hook asks the panicking thread, before it unwinds, whether the panic ends one renderer or the whole browser.
pub fn contain_panics_on_this_thread() {
    CONTAINED.set(true);
}

// https://doc.rust-lang.org/std/sync/struct.Mutex.html#poisoning — a panic inside a write can leave the data half changed for every tab, so it ends the browser even on a renderer's thread.
#[must_use]
pub fn panics_are_contained() -> bool {
    CONTAINED.get() && SHARED_WRITES.get() == 0
}

// https://doc.rust-lang.org/std/sync/struct.MutexGuard.html#impl-Send-for-MutexGuard%3C'_,+T%3E — like the lock guard it stands for, it stays on the thread that took the lock.
pub(crate) struct SharedWrite(PhantomData<*const ()>);

impl SharedWrite {
    pub(crate) fn begin() -> Self {
        SHARED_WRITES.set(SHARED_WRITES.get() + 1);
        Self(PhantomData)
    }
}

impl Drop for SharedWrite {
    fn drop(&mut self) {
        SHARED_WRITES.set(SHARED_WRITES.get() - 1);
    }
}
