// https://wicg.github.io/scheduling-apis/#sec-scheduler

use std::collections::BTreeMap;

use crate::task_queue::RealmId;

// https://wicg.github.io/scheduling-apis/#scheduler-task-enqueue-order
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct SchedulerTaskId(pub(crate) u64);

// https://wicg.github.io/scheduling-apis/#scheduler-task-queue-effective-priority
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct EffectivePriority(u8);

impl EffectivePriority {
    const ALL: [Self; 6] = [Self(0), Self(1), Self(2), Self(3), Self(4), Self(5)];

    const USER_VISIBLE: Self = Self(2);

    pub(crate) fn new(rank: u8) -> Option<Self> {
        Self::ALL.get(usize::from(rank)).copied()
    }
}

// https://wicg.github.io/scheduling-apis/#sec-patches-html-event-loop-processing — which queue runs first is implementation-defined: these precede, interleave with, or follow the event loop's other tasks.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Urgency {
    Deferred,
    Normal,
    Urgent,
}

impl From<EffectivePriority> for Urgency {
    fn from(priority: EffectivePriority) -> Self {
        match priority.cmp(&EffectivePriority::USER_VISIBLE) {
            std::cmp::Ordering::Less => Self::Deferred,
            std::cmp::Ordering::Equal => Self::Normal,
            std::cmp::Ordering::Greater => Self::Urgent,
        }
    }
}

// https://wicg.github.io/scheduling-apis/#sec-scheduler
#[derive(Default)]
pub(crate) struct SchedulerTasks {
    next_order: u64,
    queues: [BTreeMap<SchedulerTaskId, RealmId>; EffectivePriority::ALL.len()],
}

impl SchedulerTasks {
    // https://wicg.github.io/scheduling-apis/#queue-a-scheduler-task
    pub(crate) fn queue(&mut self, realm: RealmId, priority: EffectivePriority) -> SchedulerTaskId {
        self.next_order = self.next_order.saturating_add(1);
        let id = SchedulerTaskId(self.next_order);
        self.queues[usize::from(priority.0)].insert(id, realm);
        id
    }

    // https://wicg.github.io/scheduling-apis/#tasksignal-priority-change-algorithms
    pub(crate) fn prioritize(&mut self, id: SchedulerTaskId, priority: EffectivePriority) {
        if let Some(realm) = self.remove(id) {
            self.queues[usize::from(priority.0)].insert(id, realm);
        }
    }

    // https://wicg.github.io/scheduling-apis/#scheduler-task-queue-remove
    pub(crate) fn remove(&mut self, id: SchedulerTaskId) -> Option<RealmId> {
        self.queues.iter_mut().find_map(|queue| queue.remove(&id))
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#concept-task-runnable
    pub(crate) fn forget_realm(&mut self, realm: RealmId) {
        for queue in &mut self.queues {
            queue.retain(|_, owner| *owner != realm);
        }
    }

    // https://wicg.github.io/scheduling-apis/#select-the-next-scheduler-task-queue-from-all-schedulers
    pub(crate) fn next(&self) -> Option<(SchedulerTaskId, RealmId, Urgency)> {
        EffectivePriority::ALL
            .into_iter()
            .zip(&self.queues)
            .rev()
            .find_map(|(priority, queue)| {
                let (id, realm) = queue.first_key_value()?;
                Some((*id, *realm, Urgency::from(priority)))
            })
    }
}
