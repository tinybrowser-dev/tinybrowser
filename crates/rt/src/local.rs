use crate::SyncMutex;
use std::cell::RefCell;
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet, VecDeque};
use std::error::Error;
use std::fmt;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Weak};
use std::task::{Context, Poll, Wake, Waker};
use std::time::{Duration, Instant};

struct Executor {
    next_task: u64,
    ready: VecDeque<u64>,
    timers: BinaryHeap<Reverse<Timer>>,
    polling: HashSet<u64>,
    woken_while_polling: HashSet<u64>,
}

struct Task {
    future: Pin<Box<dyn Future<Output = ()>>>,
    waker: Waker,
    queued: Arc<AtomicBool>,
    abort: Arc<AtomicBool>,
}

struct Timer {
    deadline: Instant,
    waker: Waker,
    cancelled: Arc<AtomicBool>,
}

impl PartialEq for Timer {
    fn eq(&self, other: &Self) -> bool {
        self.deadline == other.deadline
    }
}

impl Eq for Timer {}

impl PartialOrd for Timer {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Timer {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.deadline.cmp(&other.deadline)
    }
}

struct TaskWaker {
    executor: Weak<SyncMutex<Executor>>,
    id: u64,
    queued: Arc<AtomicBool>,
}

impl Wake for TaskWaker {
    fn wake(self: Arc<Self>) {
        self.wake_by_ref();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        if self.queued.swap(true, Ordering::SeqCst) {
            return;
        }
        let Some(executor) = self.executor.upgrade() else {
            self.queued.store(false, Ordering::SeqCst);
            return;
        };
        executor.lock().ready.push_back(self.id);
    }
}

struct Slot<T> {
    abort: Arc<AtomicBool>,
    state: SyncMutex<SlotState<T>>,
}

struct SlotState<T> {
    result: Option<Result<T, JoinError>>,
    waker: Option<Waker>,
}

impl<T> Slot<T> {
    fn complete(&self, result: Result<T, JoinError>) {
        if self.abort.load(Ordering::SeqCst) {
            return;
        }
        self.store(result);
    }

    fn cancel(&self) {
        self.store(Err(JoinError));
    }

    fn store(&self, result: Result<T, JoinError>) {
        let waker = {
            let mut state = self.state.lock();
            if state.result.is_some() {
                return;
            }
            state.result = Some(result);
            state.waker.take()
        };
        if let Some(waker) = waker {
            waker.wake();
        }
    }

    fn poll(&self, context: &mut Context<'_>) -> Poll<Result<T, JoinError>> {
        let mut state = self.state.lock();
        if let Some(result) = state.result.take() {
            return Poll::Ready(result);
        }
        state.waker = Some(context.waker().clone());
        Poll::Pending
    }

    fn is_finished(&self) -> bool {
        self.state.lock().result.is_some()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JoinError;

impl JoinError {
    #[must_use]
    pub const fn is_cancelled(&self) -> bool {
        true
    }
}

impl fmt::Display for JoinError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("task was cancelled")
    }
}

impl Error for JoinError {}

pub struct JoinHandle<T> {
    id: u64,
    slot: Arc<Slot<T>>,
}

impl<T> JoinHandle<T> {
    pub fn abort(&self) {
        self.slot.abort.store(true, Ordering::SeqCst);
        self.slot.cancel();
        TASKS.with(|tasks| {
            tasks.borrow_mut().remove(&self.id);
        });
    }

    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.slot.is_finished()
    }
}

impl<T> Future for JoinHandle<T> {
    type Output = Result<T, JoinError>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        self.get_mut().slot.poll(context)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Elapsed;

impl fmt::Display for Elapsed {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("deadline has elapsed")
    }
}

impl Error for Elapsed {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockOnError {
    NoProgress,
    RoundsExhausted,
}

impl fmt::Display for BlockOnError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoProgress => formatter.write_str("no task made progress"),
            Self::RoundsExhausted => formatter.write_str("poll rounds exhausted"),
        }
    }
}

impl Error for BlockOnError {}

pub struct Sleep {
    deadline: Instant,
    executor: Weak<SyncMutex<Executor>>,
    registration: Option<Arc<AtomicBool>>,
}

impl Sleep {
    fn new(deadline: Instant) -> Self {
        Self {
            deadline,
            executor: Arc::downgrade(&current_executor()),
            registration: None,
        }
    }
}

impl Future for Sleep {
    type Output = ();

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        let this = self.get_mut();
        if Instant::now() >= this.deadline {
            return Poll::Ready(());
        }
        if this.registration.is_none() {
            let cancelled = Arc::new(AtomicBool::new(false));
            if let Some(executor) = this.executor.upgrade() {
                executor.lock().timers.push(Reverse(Timer {
                    deadline: this.deadline,
                    waker: context.waker().clone(),
                    cancelled: Arc::clone(&cancelled),
                }));
            }
            this.registration = Some(cancelled);
        }
        Poll::Pending
    }
}

impl Drop for Sleep {
    fn drop(&mut self) {
        if let Some(registration) = &self.registration {
            registration.store(true, Ordering::SeqCst);
        }
    }
}

thread_local! {
    static EXECUTOR: RefCell<Option<Arc<SyncMutex<Executor>>>> = const { RefCell::new(None) };
    static TASKS: RefCell<HashMap<u64, Task>> = RefCell::new(HashMap::new());
}

fn current_executor() -> Arc<SyncMutex<Executor>> {
    EXECUTOR.with(|slot| {
        slot.borrow_mut()
            .get_or_insert_with(|| {
                Arc::new(SyncMutex::new(Executor {
                    next_task: 0,
                    ready: VecDeque::new(),
                    timers: BinaryHeap::new(),
                    polling: HashSet::new(),
                    woken_while_polling: HashSet::new(),
                }))
            })
            .clone()
    })
}

#[must_use]
pub const fn available() -> bool {
    true
}

// https://docs.rs/tokio/latest/tokio/runtime/struct.Handle.html — the embedded executor lives on one thread, so a captured spawner is stateless.
#[derive(Clone, Copy, Default)]
pub struct Spawner;

impl Spawner {
    #[must_use]
    pub fn capture() -> Option<Self> {
        Some(Self)
    }

    pub fn spawn<F>(&self, future: F) -> JoinHandle<F::Output>
    where
        F: Future + 'static,
        F::Output: 'static,
    {
        spawn(future)
    }
}

pub fn spawn<F>(future: F) -> JoinHandle<F::Output>
where
    F: Future + 'static,
    F::Output: 'static,
{
    let executor = current_executor();
    let id = {
        let mut state = executor.lock();
        let id = state.next_task;
        state.next_task += 1;
        id
    };
    let slot = Arc::new(Slot {
        abort: Arc::new(AtomicBool::new(false)),
        state: SyncMutex::new(SlotState {
            result: None,
            waker: None,
        }),
    });
    let queued = Arc::new(AtomicBool::new(false));
    let waker = Waker::from(Arc::new(TaskWaker {
        executor: Arc::downgrade(&executor),
        id,
        queued: Arc::clone(&queued),
    }));
    let completion = Arc::clone(&slot);
    let future: Pin<Box<dyn Future<Output = ()>>> = Box::pin(async move {
        let output = future.await;
        completion.complete(Ok(output));
    });
    TASKS.with(|tasks| {
        tasks.borrow_mut().insert(
            id,
            Task {
                future,
                waker,
                queued: Arc::clone(&queued),
                abort: Arc::clone(&slot.abort),
            },
        );
    });
    queued.store(true, Ordering::SeqCst);
    executor.lock().ready.push_back(id);
    JoinHandle { id, slot }
}

pub fn spawn_local<F>(future: F) -> JoinHandle<F::Output>
where
    F: Future + 'static,
    F::Output: 'static,
{
    spawn(future)
}

#[must_use]
pub fn sleep_until(deadline: Instant) -> Sleep {
    Sleep::new(deadline)
}

#[must_use]
pub fn sleep(duration: Duration) -> Sleep {
    Sleep::new(Instant::now() + duration)
}

pub async fn timeout<F>(duration: Duration, future: F) -> Result<F::Output, Elapsed>
where
    F: Future,
{
    timeout_at(Instant::now() + duration, future).await
}

pub async fn timeout_at<F>(deadline: Instant, future: F) -> Result<F::Output, Elapsed>
where
    F: Future,
{
    let mut future = std::pin::pin!(future);
    let mut sleep = std::pin::pin!(Sleep::new(deadline));
    std::future::poll_fn(move |context| {
        if let Poll::Ready(output) = future.as_mut().poll(context) {
            return Poll::Ready(Ok(output));
        }
        match sleep.as_mut().poll(context) {
            Poll::Ready(()) => Poll::Ready(Err(Elapsed)),
            Poll::Pending => Poll::Pending,
        }
    })
    .await
}

#[must_use]
pub fn run_ready(budget: Duration) -> bool {
    let executor = current_executor();
    let started = Instant::now();
    let mut ran = false;
    loop {
        ran |= poll_ready(&executor);
        ran |= fire_timers(&executor);
        let pending = !executor.lock().ready.is_empty();
        if !pending || started.elapsed() >= budget {
            return ran;
        }
    }
}

pub fn block_on<F: Future>(future: F) -> Result<F::Output, BlockOnError> {
    const MAX_ROUNDS: usize = 1024;
    let mut future = std::pin::pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    for _ in 0..MAX_ROUNDS {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return Ok(output);
        }
        if !run_ready(Duration::from_millis(5)) {
            return Err(BlockOnError::NoProgress);
        }
    }
    Err(BlockOnError::RoundsExhausted)
}

#[must_use]
pub const fn process_id() -> u32 {
    0
}

pub async fn run_blocking<T, F>(work: F) -> Result<T, JoinError>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    std::future::ready(Ok(work())).await
}

// https://html.spec.whatwg.org/multipage/webappapis.html#event-loop — one thread runs every event loop here, so it takes turns with the caller.
pub fn spawn_event_loop<F, Fut>(
    _name: &str,
    _stack_bytes: usize,
    event_loop: F,
) -> io::Result<JoinHandle<()>>
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = ()> + 'static,
{
    Ok(spawn_local(event_loop()))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventLoopId;

impl EventLoopId {
    #[must_use]
    pub const fn current() -> Self {
        Self
    }
}

pub struct BlockingReceiver<T>(Arc<SyncMutex<Option<T>>>);

pub fn blocking_reply<T: Send + 'static>() -> (impl FnOnce(T) + Send + 'static, BlockingReceiver<T>)
{
    let slot = Arc::new(SyncMutex::new(None));
    let receiver = BlockingReceiver(Arc::clone(&slot));
    (move |value| *slot.lock() = Some(value), receiver)
}

impl<T> BlockingReceiver<T> {
    // https://fetch.spec.whatwg.org/#synchronous-flag — the only thread cannot wait for itself, so a reply that has not arrived yet never will.
    #[must_use]
    pub fn wait(self, _limit: Duration) -> Option<T> {
        self.0.lock().take()
    }
}

pub fn block_on_until<F: Future>(
    future: F,
    _deadline: Option<Instant>,
    cancelled: impl Fn() -> bool,
) -> Option<F::Output> {
    if cancelled() {
        return None;
    }
    block_on(future).ok()
}

#[must_use]
pub fn next_deadline() -> Option<Instant> {
    let executor = current_executor();
    let mut state = executor.lock();
    let runnable = state.ready.iter().copied().any(|id| {
        TASKS.with(|tasks| {
            tasks
                .borrow()
                .get(&id)
                .is_some_and(|task| !task.abort.load(Ordering::SeqCst))
        })
    });
    if runnable {
        return Some(Instant::now());
    }
    loop {
        let cancelled = match state.timers.peek() {
            Some(Reverse(timer)) => timer.cancelled.load(Ordering::SeqCst),
            None => return None,
        };
        if cancelled {
            state.timers.pop();
            continue;
        }
        return state.timers.peek().map(|Reverse(timer)| timer.deadline);
    }
}

fn poll_ready(executor: &Arc<SyncMutex<Executor>>) -> bool {
    let mut ids = std::mem::take(&mut executor.lock().ready);
    let mut polled = false;
    while let Some(id) = ids.pop_front() {
        let task = TASKS.with(|tasks| tasks.borrow_mut().remove(&id));
        let Some(mut task) = task else {
            let mut state = executor.lock();
            if state.polling.contains(&id) {
                state.woken_while_polling.insert(id);
            }
            continue;
        };
        task.queued.store(false, Ordering::SeqCst);
        if task.abort.load(Ordering::SeqCst) {
            continue;
        }
        polled = true;
        let mut context = Context::from_waker(&task.waker);
        executor.lock().polling.insert(id);
        let pending = task.future.as_mut().poll(&mut context).is_pending();
        let woken = {
            let mut state = executor.lock();
            state.polling.remove(&id);
            state.woken_while_polling.remove(&id)
        };
        if pending && !task.abort.load(Ordering::SeqCst) {
            let mut state = executor.lock();
            if woken {
                state.ready.push_back(id);
            }
            debug_assert_eq!(
                task.queued.load(Ordering::SeqCst),
                state.ready.contains(&id),
                "task {id} is queued but not ready, so its next wake is lost"
            );
            drop(state);
            TASKS.with(|tasks| tasks.borrow_mut().insert(id, task));
        }
    }
    polled
}

fn fire_timers(executor: &Arc<SyncMutex<Executor>>) -> bool {
    let mut fired = false;
    while let Some(timer) = pop_due_timer(executor) {
        if timer.cancelled.load(Ordering::SeqCst) {
            continue;
        }
        timer.waker.wake();
        fired = true;
    }
    fired
}

fn pop_due_timer(executor: &Arc<SyncMutex<Executor>>) -> Option<Timer> {
    let mut state = executor.lock();
    if state.timers.is_empty() {
        return None;
    }
    let now = Instant::now();
    match state.timers.peek() {
        Some(Reverse(timer)) if timer.deadline <= now => {
            state.timers.pop().map(|Reverse(timer)| timer)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use crate::SyncMutex;
    use std::cell::{Cell, RefCell};
    use std::future::{Future, pending, poll_fn};
    use std::pin::Pin;
    use std::rc::Rc;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::task::{Context, Poll, Waker};
    use std::thread;
    use std::time::{Duration, Instant};

    fn reset() {
        super::EXECUTOR.with(|slot| {
            if let Some(executor) = slot.borrow_mut().take() {
                let mut state = executor.lock();
                state.ready.clear();
                state.timers.clear();
            }
        });
        super::TASKS.with(|tasks| tasks.borrow_mut().clear());
    }

    fn block_on<F>(future: F) -> F::Output
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let handle = super::spawn(future);
        let mut handle = std::pin::pin!(handle);
        let mut context = Context::from_waker(Waker::noop());
        loop {
            if let Poll::Ready(output) = handle.as_mut().poll(&mut context) {
                return output.expect("task finished");
            }
            let _ = super::run_ready(Duration::from_millis(20));
        }
    }

    struct WakeTwice {
        polls: Arc<AtomicU64>,
    }

    impl Future for WakeTwice {
        type Output = ();

        fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
            if self.polls.fetch_add(1, Ordering::SeqCst) < 2 {
                context.waker().wake_by_ref();
                Poll::Pending
            } else {
                Poll::Ready(())
            }
        }
    }

    #[test]
    fn ready_tasks_run_in_spawn_order() {
        reset();
        let order = Arc::new(SyncMutex::new(Vec::new()));
        for id in 0..3 {
            let order = Arc::clone(&order);
            let _handle = super::spawn(async move {
                order.lock().push(id);
            });
        }
        assert!(super::run_ready(Duration::from_millis(50)));
        assert_eq!(*order.lock(), [0, 1, 2]);
    }

    #[test]
    fn abort_before_the_first_poll_drops_the_future() {
        reset();
        let ran = Arc::new(AtomicBool::new(false));
        let handle = {
            let ran = Arc::clone(&ran);
            super::spawn(async move {
                ran.store(true, Ordering::SeqCst);
            })
        };
        handle.abort();
        assert!(handle.is_finished());
        assert!(!super::run_ready(Duration::from_millis(20)));
        assert!(!ran.load(Ordering::SeqCst));
        assert!(block_on(handle).is_err());
    }

    #[test]
    fn abort_after_the_first_poll_stops_further_polls() {
        reset();
        let polls = Arc::new(AtomicU64::new(0));
        let handle = {
            let polls = Arc::clone(&polls);
            super::spawn(WakeTwice { polls })
        };
        assert!(super::run_ready(Duration::ZERO));
        assert_eq!(polls.load(Ordering::SeqCst), 1);
        handle.abort();
        assert!(!super::run_ready(Duration::from_millis(20)));
        assert_eq!(polls.load(Ordering::SeqCst), 1);
        assert!(block_on(handle).is_err());
    }

    #[test]
    fn timers_wake_in_deadline_order() {
        reset();
        let order = Arc::new(SyncMutex::new(Vec::new()));
        let base = Instant::now();
        for (id, delay) in [(0, 30), (1, 10), (2, 20)] {
            let order = Arc::clone(&order);
            let _handle = super::spawn(async move {
                super::sleep_until(base + Duration::from_millis(delay)).await;
                order.lock().push(id);
            });
        }
        let _started = super::run_ready(Duration::ZERO);
        assert_eq!(
            super::next_deadline(),
            Some(base + Duration::from_millis(10))
        );
        thread::sleep(Duration::from_millis(60));
        assert!(super::run_ready(Duration::from_millis(10)));
        assert_eq!(*order.lock(), [1, 2, 0]);
    }

    #[test]
    fn next_deadline_tracks_and_prunes_timers() {
        reset();
        assert_eq!(super::next_deadline(), None);
        let deadline = Instant::now() + Duration::from_millis(100);
        let handle = super::spawn(async move {
            super::sleep_until(deadline).await;
        });
        let _started = super::run_ready(Duration::ZERO);
        assert_eq!(super::next_deadline(), Some(deadline));
        handle.abort();
        assert_eq!(super::next_deadline(), None);
    }

    #[test]
    fn timeout_reports_elapsed_or_ready() {
        reset();
        let elapsed = block_on(super::timeout(Duration::from_millis(20), pending::<()>()));
        assert!(elapsed.is_err());
        let ready = block_on(super::timeout(Duration::from_secs(30), async { 7 }));
        assert_eq!(ready.ok(), Some(7));
    }

    #[test]
    fn a_task_that_wakes_itself_is_polled_again() {
        reset();
        let polls = Arc::new(AtomicU64::new(0));
        let _handle = {
            let polls = Arc::clone(&polls);
            super::spawn(poll_fn(move |context| {
                if polls.fetch_add(1, Ordering::SeqCst) < 2 {
                    context.waker().wake_by_ref();
                    Poll::Pending
                } else {
                    Poll::Ready(())
                }
            }))
        };
        assert!(super::run_ready(Duration::from_millis(100)));
        assert_eq!(polls.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn block_on_settles_a_future_from_another_task() {
        reset();
        let done = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&done);
        let _handle = super::spawn(async move {
            flag.store(true, Ordering::SeqCst);
        });
        let value = super::block_on(poll_fn(|_| {
            if done.load(Ordering::SeqCst) {
                Poll::Ready(7)
            } else {
                Poll::Pending
            }
        }));
        assert_eq!(value, Ok(7));
    }

    #[test]
    fn a_wake_during_its_own_nested_block_on_polls_the_task_again() {
        reset();
        let polls = Arc::new(AtomicU64::new(0));
        let counter = Arc::clone(&polls);
        let _task = super::spawn(poll_fn(move |context| {
            if counter.fetch_add(1, Ordering::SeqCst) > 0 {
                return Poll::Ready(());
            }
            let waker = context.waker().clone();
            let woke = Arc::new(AtomicBool::new(false));
            let flag = Arc::clone(&woke);
            let _waker_task = super::spawn(async move {
                waker.wake();
                flag.store(true, Ordering::SeqCst);
            });
            let nested = super::block_on(poll_fn(|_| {
                if woke.load(Ordering::SeqCst) {
                    Poll::Ready(())
                } else {
                    Poll::Pending
                }
            }));
            assert_eq!(nested, Ok(()));
            Poll::Pending
        }));
        assert!(super::run_ready(Duration::from_millis(50)));
        let _ = super::run_ready(Duration::from_millis(50));
        assert_eq!(polls.load(Ordering::SeqCst), 2);
    }

    struct Seeded(u64);

    impl Seeded {
        // https://www.jstatsoft.org/article/view/v008i14 — xorshift64.
        fn below(&mut self, bound: u64) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0 % bound
        }
    }

    fn wake_one(random: &Rc<RefCell<Seeded>>, mailbox: &Rc<RefCell<Vec<Waker>>>) {
        let waker = {
            let mut mailbox = mailbox.borrow_mut();
            if mailbox.is_empty() {
                return;
            }
            let index = random.borrow_mut().below(mailbox.len() as u64);
            mailbox.swap_remove(usize::try_from(index).expect("index fits"))
        };
        waker.wake();
    }

    #[test]
    fn random_wakes_inside_nested_block_on_never_strand_a_task() {
        for seed in 1..=400 {
            reset();
            let random = Rc::new(RefCell::new(Seeded(seed)));
            let mailbox = Rc::new(RefCell::new(Vec::<Waker>::new()));
            let finished = Rc::new(Cell::new(0_u64));
            let tasks = 2 + random.borrow_mut().below(6);
            for _ in 0..tasks {
                let mut remaining = 1 + random.borrow_mut().below(5);
                let random = Rc::clone(&random);
                let mailbox = Rc::clone(&mailbox);
                let finished = Rc::clone(&finished);
                let _task = super::spawn(poll_fn(move |context| {
                    if remaining == 0 {
                        finished.set(finished.get() + 1);
                        return Poll::Ready(());
                    }
                    remaining -= 1;
                    mailbox.borrow_mut().push(context.waker().clone());
                    let action = random.borrow_mut().below(4);
                    match action {
                        0 => wake_one(&random, &mailbox),
                        1 => {
                            let woke = Rc::new(Cell::new(false));
                            let _waker_task = {
                                let random = Rc::clone(&random);
                                let mailbox = Rc::clone(&mailbox);
                                let woke = Rc::clone(&woke);
                                super::spawn(async move {
                                    wake_one(&random, &mailbox);
                                    woke.set(true);
                                })
                            };
                            let nested = super::block_on(poll_fn(|_| {
                                if woke.get() {
                                    Poll::Ready(())
                                } else {
                                    Poll::Pending
                                }
                            }));
                            assert_eq!(nested, Ok(()), "seed {seed}");
                        }
                        2 => context.waker().wake_by_ref(),
                        _ => {}
                    }
                    Poll::Pending
                }));
            }
            loop {
                let ran = super::run_ready(Duration::from_millis(50));
                let parked: Vec<Waker> = mailbox.borrow_mut().drain(..).collect();
                if !ran && parked.is_empty() {
                    break;
                }
                parked.into_iter().for_each(Waker::wake);
            }
            assert_eq!(finished.get(), tasks, "seed {seed}");
        }
    }

    #[test]
    fn block_on_reports_no_progress_for_a_stalled_future() {
        reset();
        assert_eq!(
            super::block_on(std::future::pending::<()>()),
            Err(super::BlockOnError::NoProgress)
        );
    }

    #[test]
    fn next_deadline_reports_a_ready_task() {
        reset();
        let _handle = super::spawn(async { std::future::pending::<()>().await });
        assert!(super::next_deadline().is_some_and(|deadline| deadline <= Instant::now()));
        assert!(super::run_ready(Duration::from_millis(10)));
        assert_eq!(super::next_deadline(), None);
    }
}
