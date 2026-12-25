// https://html.spec.whatwg.org/multipage/webappapis.html#event-loop

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::rc::Rc;

use crate::dom::ToggleState;
use crate::dom::tree::NodeId;

// https://tc39.es/ecma262/#sec-code-realms
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct RealmId(pub(crate) u64);

impl RealmId {
    pub(crate) const NONE: Self = Self(0);
}

// https://html.spec.whatwg.org/multipage/webappapis.html#task-source
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum TaskSource {
    DomManipulation,
    UserInteraction,
    Networking,
    Timer,
    PostedMessage,
    // https://websockets.spec.whatwg.org/#feedback-from-the-protocol
    WebSocket,
}

impl TaskSource {
    const COUNT: usize = 6;

    const ALL: [Self; Self::COUNT] = [
        Self::DomManipulation,
        Self::UserInteraction,
        Self::Networking,
        Self::Timer,
        Self::PostedMessage,
        Self::WebSocket,
    ];

    const fn index(self) -> usize {
        match self {
            Self::DomManipulation => 0,
            Self::UserInteraction => 1,
            Self::Networking => 2,
            Self::Timer => 3,
            Self::PostedMessage => 4,
            Self::WebSocket => 5,
        }
    }
}

// https://html.spec.whatwg.org/multipage/webappapis.html#event-loop
pub(crate) enum RealmTask {
    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#set-the-selection-range
    TextControlSelect(NodeId),
    // https://w3c.github.io/selection-api/#dfn-schedule-a-selectionchange-event
    SelectionChange(NodeId),
    // https://html.spec.whatwg.org/multipage/interactive-elements.html#queue-a-details-toggle-event-task
    // https://html.spec.whatwg.org/multipage/interactive-elements.html#queue-a-dialog-toggle-event-task
    ToggleEvent {
        id: NodeId,
        old_state: ToggleState,
        new_state: ToggleState,
    },
    // https://html.spec.whatwg.org/multipage/interactive-elements.html#the-dialog-element:close-event
    DialogClose(NodeId),
    // https://html.spec.whatwg.org/multipage/input.html#common-input-element-apis:show-the-picker,-if-applicable
    FilePickerCancel(NodeId),
    // https://html.spec.whatwg.org/multipage/webappapis.html#notify-about-rejected-promises
    RejectionTasks(RealmId),
    // https://wicg.github.io/scheduling-apis/#sec-patches-html-event-loop-processing
    SchedulerTurn,
}

// https://html.spec.whatwg.org/multipage/webappapis.html#event-loop — the documents of one page share an event loop, so their tasks share one order.
#[derive(Clone, Default)]
pub(crate) struct TaskOrder(Rc<Cell<u64>>);

impl TaskOrder {
    pub(crate) fn next(&self) -> u64 {
        let order = self.0.get();
        self.0.set(order.wrapping_add(1));
        order
    }
}

struct TaskQueueInner<T> {
    queues: [VecDeque<(u64, T)>; TaskSource::COUNT],
    order: TaskOrder,
}

// https://html.spec.whatwg.org/multipage/webappapis.html#task-queue
pub(crate) struct TaskQueue<T>(Rc<RefCell<TaskQueueInner<T>>>);

impl<T> Clone for TaskQueue<T> {
    fn clone(&self) -> Self {
        Self(Rc::clone(&self.0))
    }
}

impl<T> TaskQueue<T> {
    pub(crate) fn new(order: TaskOrder) -> Self {
        Self(Rc::new(RefCell::new(TaskQueueInner {
            queues: std::array::from_fn(|_| VecDeque::new()),
            order,
        })))
    }

    pub(crate) fn oldest(&self) -> Option<u64> {
        self.0
            .borrow()
            .queues
            .iter()
            .filter_map(|queue| queue.front().map(|(order, _)| *order))
            .min()
    }

    pub(crate) fn push(&self, source: TaskSource, kind: T) {
        let mut inner = self.0.borrow_mut();
        let order = inner.order.next();
        inner.queues[source.index()].push_back((order, kind));
    }

    pub(crate) fn pop_front(&self) -> Option<T> {
        self.pop_front_with_source().map(|(_, kind)| kind)
    }

    pub(crate) fn pop_front_with_source(&self) -> Option<(TaskSource, T)> {
        let mut inner = self.0.borrow_mut();
        let best = TaskSource::ALL
            .into_iter()
            .filter_map(|source| {
                inner.queues[source.index()]
                    .front()
                    .map(|(seq, _)| (source, *seq))
            })
            .min_by_key(|(_, seq)| *seq)
            .map(|(source, _)| source)?;
        inner.queues[best.index()]
            .pop_front()
            .map(|(_, kind)| (best, kind))
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0
            .borrow()
            .queues
            .iter()
            .all(std::collections::VecDeque::is_empty)
    }

    pub(crate) fn has_source(&self, source: TaskSource) -> bool {
        !self.0.borrow().queues[source.index()].is_empty()
    }

    pub(crate) fn append(&self, other: &mut VecDeque<(TaskSource, T)>) {
        while let Some((source, kind)) = other.pop_front() {
            self.push(source, kind);
        }
    }

    pub(crate) fn take_all(&self) -> Vec<T> {
        let mut drained = Vec::new();
        while let Some(task) = self.pop_front() {
            drained.push(task);
        }
        drained
    }
}

// https://html.spec.whatwg.org/multipage/webappapis.html#queue-a-task
#[derive(Clone)]
pub(crate) struct TaskSink(Rc<dyn Fn(TaskSource, RealmTask)>);

impl TaskSink {
    pub(crate) fn noop() -> Self {
        Self(Rc::new(|_, _| {}))
    }

    pub(crate) fn new(f: impl Fn(TaskSource, RealmTask) + 'static) -> Self {
        Self(Rc::new(f))
    }

    pub(crate) fn push(&self, source: TaskSource, task: RealmTask) {
        (self.0)(source, task);
    }
}

// https://html.spec.whatwg.org/multipage/interactive-elements.html#queue-a-details-toggle-event-task
// https://html.spec.whatwg.org/multipage/interactive-elements.html#queue-a-dialog-toggle-event-task
#[derive(Clone, Default)]
pub(crate) struct ToggleCoalescer(Rc<RefCell<Vec<(NodeId, ToggleState, ToggleState)>>>);

impl ToggleCoalescer {
    pub(crate) fn push(
        &self,
        node: NodeId,
        old_state: ToggleState,
        new_state: ToggleState,
    ) -> bool {
        let mut toggles = self.0.borrow_mut();
        if let Some(pending) = toggles.iter_mut().find(|(id, _, _)| *id == node) {
            pending.2 = new_state;
            return false;
        }
        toggles.push((node, old_state, new_state));
        true
    }

    pub(crate) fn take(&self, node: NodeId) -> Option<(ToggleState, ToggleState)> {
        let mut toggles = self.0.borrow_mut();
        let index = toggles.iter().position(|(id, _, _)| *id == node)?;
        let (_, old_state, new_state) = toggles.remove(index);
        Some((old_state, new_state))
    }

    pub(crate) fn clear(&self) {
        self.0.borrow_mut().clear();
    }
}
