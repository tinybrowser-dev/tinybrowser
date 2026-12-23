mod clock;
mod sync;

pub use clock::{Clock, ClockSource};
pub use sync::{SyncCondvar, SyncMutex, SyncRwLock};

#[cfg(not(target_family = "wasm"))]
mod native;

#[cfg(not(target_family = "wasm"))]
pub use native::{
    BlockingReceiver, Elapsed, EventLoopId, JoinError, JoinHandle, Sleep, Spawner, available,
    block_on_until, blocking_reply, process_id, run_blocking, sleep, sleep_until, spawn,
    spawn_event_loop, spawn_local, timeout, timeout_at,
};

#[cfg(any(test, target_family = "wasm"))]
pub mod local;

#[cfg(any(test, target_family = "wasm"))]
pub use local::BlockOnError;

#[cfg(target_family = "wasm")]
pub use local::{
    BlockingReceiver, Elapsed, EventLoopId, JoinError, JoinHandle, Sleep, Spawner, available,
    block_on_until, blocking_reply, next_deadline, process_id, run_blocking, run_ready, sleep,
    sleep_until, spawn, spawn_event_loop, spawn_local, timeout, timeout_at,
};
