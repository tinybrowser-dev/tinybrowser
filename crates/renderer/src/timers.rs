use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::time::{Duration, Instant};

use crate::protocol::TimerId;

struct ScheduledTimer<T> {
    // https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#dom-settimeout
    when: Option<Instant>,
    fired: bool,
    payload: T,
}

// https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#timer-initialisation-steps
pub(crate) struct TimerQueue<T> {
    timers: HashMap<TimerId, ScheduledTimer<T>>,
    // https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#timer-initialisation-steps
    due: BinaryHeap<Reverse<(Instant, TimerId)>>,
    earliest: Option<Instant>,
    next_id: TimerId,
}

impl<T> Default for TimerQueue<T> {
    fn default() -> Self {
        Self {
            timers: HashMap::new(),
            due: BinaryHeap::new(),
            earliest: None,
            next_id: TimerId::default(),
        }
    }
}

impl<T> TimerQueue<T> {
    pub(crate) fn schedule(&mut self, now: Instant, delay: Duration, payload: T) -> TimerId {
        let id = self.next_id.take_next();
        let when = now.checked_add(delay);
        self.timers.insert(
            id,
            ScheduledTimer {
                when,
                fired: false,
                payload,
            },
        );
        if let Some(when) = when {
            self.due.push(Reverse((when, id)));
            if self.earliest.is_none_or(|earliest| when < earliest) {
                self.earliest = Some(when);
            }
        }
        id
    }

    pub(crate) fn remove(&mut self, id: TimerId) -> Option<T> {
        let timer = self.timers.remove(&id)?;
        // https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#clear-a-timer
        if timer.when.is_some() && timer.when == self.earliest {
            self.sync_earliest();
        }
        Some(timer.payload)
    }

    pub(crate) fn retain(&mut self, mut predicate: impl FnMut(&TimerId, &T) -> bool) {
        self.timers
            .retain(|id, timer| predicate(id, &timer.payload));
        self.rebuild_due();
    }

    pub(crate) fn clear(&mut self) {
        self.timers.clear();
        self.due.clear();
        self.earliest = None;
    }

    pub(crate) fn has_due(&self, now: Instant) -> bool {
        self.earliest.is_some_and(|earliest| earliest <= now)
    }

    pub(crate) fn next_deadline(&self) -> Option<Instant> {
        self.earliest
    }

    // https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#timer-initialisation-steps
    // https://html.spec.whatwg.org/multipage/webappapis.html#task-queue
    pub(crate) fn take_due(&mut self, now: Instant) -> Option<TimerId> {
        let id = loop {
            let Reverse((when, id)) = self.due.peek().copied()?;
            if when > now {
                return None;
            }
            self.due.pop();
            let current = self
                .timers
                .get(&id)
                .is_some_and(|timer| !timer.fired && timer.when == Some(when));
            if current {
                break id;
            }
        };
        if let Some(timer) = self.timers.get_mut(&id) {
            timer.fired = true;
        }
        self.sync_earliest();
        Some(id)
    }

    fn sync_earliest(&mut self) {
        while let Some(Reverse((when, id))) = self.due.peek().copied() {
            let current = self
                .timers
                .get(&id)
                .is_some_and(|timer| !timer.fired && timer.when == Some(when));
            if current {
                self.earliest = Some(when);
                return;
            }
            self.due.pop();
        }
        self.earliest = None;
    }

    fn rebuild_due(&mut self) {
        self.due.clear();
        self.due.extend(
            self.timers
                .iter()
                .filter(|(_, timer)| !timer.fired)
                .filter_map(|(id, timer)| timer.when.map(|when| Reverse((when, *id)))),
        );
        self.sync_earliest();
    }
}
