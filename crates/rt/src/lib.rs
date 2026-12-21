mod clock;
mod sync;

pub use clock::{Clock, ClockSource};
pub use sync::{SyncMutex, SyncRwLock};

#[cfg(not(target_family = "wasm"))]
mod native;

#[cfg(not(target_family = "wasm"))]
pub use native::{
    Elapsed, JoinError, JoinHandle, Sleep, Spawner, available, sleep, sleep_until, spawn,
    spawn_local, timeout, timeout_at,
};

#[cfg(any(test, target_family = "wasm"))]
pub mod local;

#[cfg(any(test, target_family = "wasm"))]
pub use local::BlockOnError;

#[cfg(target_family = "wasm")]
pub use local::{
    Elapsed, JoinError, JoinHandle, Sleep, Spawner, available, next_deadline, run_ready, sleep,
    sleep_until, spawn, spawn_local, timeout, timeout_at,
};
