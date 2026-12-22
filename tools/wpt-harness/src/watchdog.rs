use rt::SyncMutex;
use std::time::{Duration, Instant};

pub const GRACE: Duration = Duration::from_secs(30);

// https://web-platform-tests.org/running-tests/from-local-system.html — a slot value no test index can take: the worker holds it while it tears its session down.
pub const CLOSING: usize = usize::MAX;

struct Slot {
    active: SyncMutex<Option<(usize, u64)>>,
}

pub struct Watchdog {
    epoch: Instant,
    slots: Vec<Slot>,
}

impl Watchdog {
    #[must_use]
    pub fn new(workers: usize) -> Self {
        Self {
            epoch: Instant::now(),
            slots: (0..workers)
                .map(|_| Slot {
                    active: SyncMutex::new(None),
                })
                .collect(),
        }
    }

    pub fn enter(&self, worker: usize, case: usize, budget: Duration) {
        self.arm(worker, case, budget + GRACE);
    }

    // https://web-platform-tests.org/running-tests/from-local-system.html — teardown after the last file is as able to hang as a file is, so it holds the slot for exactly its own bound.
    pub fn enter_close(&self, worker: usize, budget: Duration) {
        self.arm(worker, CLOSING, budget);
    }

    fn arm(&self, worker: usize, case: usize, window: Duration) {
        let expires = self.millis(Instant::now() + window);
        *self.slots[worker].active.lock() = Some((case, expires));
    }

    pub fn leave(&self, worker: usize) {
        *self.slots[worker].active.lock() = None;
    }

    pub fn expired(&self) -> Option<usize> {
        self.expired_at(Instant::now())
    }

    fn expired_at(&self, now: Instant) -> Option<usize> {
        let now = self.millis(now);
        self.slots.iter().find_map(|slot| {
            let (case, expires) = (*slot.active.lock())?;
            (now > expires).then_some(case)
        })
    }

    fn millis(&self, at: Instant) -> u64 {
        u64::try_from(at.duration_since(self.epoch).as_millis()).unwrap_or(u64::MAX)
    }
}
