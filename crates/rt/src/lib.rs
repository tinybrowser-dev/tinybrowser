mod clock;
mod panic;
mod sync;

pub use clock::{Clock, ClockSource};
pub use panic::{contain_panics_on_this_thread, panics_are_contained};
pub use sync::{RendererMutex, SyncMutex, SyncMutexGuard, SyncRwLock, SyncRwLockWriteGuard};

#[cfg(not(target_family = "wasm"))]
mod native;

#[cfg(not(target_family = "wasm"))]
pub use native::{
    Elapsed, JoinError, JoinHandle, Sleep, Spawner, SpawnerGuard, available, block_on_until,
    process_id, run_blocking, sleep, sleep_until, spawn, spawn_event_loop, spawn_local, timeout,
    timeout_at,
};

#[cfg(any(test, target_family = "wasm"))]
pub mod local;

#[cfg(any(test, target_family = "wasm"))]
pub use local::BlockOnError;

#[cfg(target_family = "wasm")]
pub use local::{
    Elapsed, JoinError, JoinHandle, Sleep, Spawner, SpawnerGuard, available, block_on_until,
    next_deadline, process_id, run_blocking, run_ready, sleep, sleep_until, spawn,
    spawn_event_loop, spawn_local, timeout, timeout_at,
};
