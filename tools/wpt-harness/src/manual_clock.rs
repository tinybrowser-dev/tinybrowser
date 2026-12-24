use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

use rt::SyncMutex;
use tokio::sync::Notify;

// https://w3c.github.io/hr-time/#dfn-monotonic-clock
pub(crate) struct ManualClock {
    wall_base: SystemTime,
    monotonic_base: Instant,
    offset_nanos: AtomicU64,
    test_offset_nanos: AtomicU64,
    advanced: Notify,
    next_delay: AtomicU64,
    delays: SyncMutex<HashMap<u64, Instant>>,
}

struct Delay {
    clock: Arc<ManualClock>,
    id: u64,
}

impl Drop for Delay {
    fn drop(&mut self) {
        self.clock.delays.lock().remove(&self.id);
    }
}

impl ManualClock {
    pub(crate) fn new() -> Self {
        Self {
            wall_base: SystemTime::now(),
            monotonic_base: Instant::now(),
            offset_nanos: AtomicU64::new(0),
            test_offset_nanos: AtomicU64::new(0),
            advanced: Notify::new(),
            next_delay: AtomicU64::new(0),
            delays: SyncMutex::new(HashMap::new()),
        }
    }

    pub(crate) fn advance(&self, duration: Duration) {
        let nanos = u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX);
        self.offset_nanos.fetch_add(nanos, Ordering::Relaxed);
        self.advanced.notify_waiters();
    }

    // https://www.rfc-editor.org/rfc/rfc9111#section-4.2 — wptserve dates its responses with the real time, so jumps that add up over a run would make every response stale.
    pub(crate) fn start_test(&self) {
        let offset = self.offset_nanos.load(Ordering::Relaxed);
        self.test_offset_nanos.store(offset, Ordering::Relaxed);
    }

    fn elapsed(&self) -> Duration {
        // https://w3c.github.io/hr-time/#dfn-monotonic-clock — between virtual jumps the clock advances with real time, so performance.now and Date keep moving during a turn.
        self.monotonic_base.elapsed()
            + Duration::from_nanos(self.offset_nanos.load(Ordering::Relaxed))
    }

    fn now(&self) -> Instant {
        self.monotonic_base + self.elapsed()
    }

    // https://web-platform-tests.org/writing-tests/server-pipes.html#trickle
    pub(crate) async fn delay(self: Arc<Self>, duration: Duration) {
        let deadline = self.now() + duration;
        let id = self.next_delay.fetch_add(1, Ordering::Relaxed);
        self.delays.lock().insert(id, deadline);
        let delay = Delay { clock: self, id };
        loop {
            let advanced = delay.clock.advanced.notified();
            let remaining = deadline.saturating_duration_since(delay.clock.now());
            if remaining.is_zero() {
                return;
            }
            let _ = tokio::time::timeout(remaining, advanced).await;
        }
    }

    // https://web-platform-tests.org/writing-tests/server-pipes.html#trickle — the time to the first `trickle` delay that ends, when every open request waits for one.
    pub(crate) fn next_delay_nanos(&self, requests: usize) -> Option<u64> {
        let now = self.now();
        let delays = self.delays.lock();
        if delays.len() != requests {
            return None;
        }
        let first = *delays.values().min()?;
        let remaining = first.checked_duration_since(now)?;
        u64::try_from(remaining.as_nanos()).ok()
    }
}

impl rt::ClockSource for ManualClock {
    fn wall(&self) -> SystemTime {
        let before = Duration::from_nanos(self.test_offset_nanos.load(Ordering::Relaxed));
        self.wall_base + self.elapsed().saturating_sub(before)
    }

    fn monotonic(&self) -> Instant {
        self.now()
    }

    fn is_manual(&self) -> bool {
        true
    }
}
