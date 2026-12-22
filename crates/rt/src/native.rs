use std::error::Error;
use std::fmt;
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

pub type Sleep = tokio::time::Sleep;

pub struct JoinError(tokio::task::JoinError);

impl JoinError {
    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0.is_cancelled()
    }

    #[must_use]
    pub fn is_panic(&self) -> bool {
        self.0.is_panic()
    }
}

impl fmt::Debug for JoinError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&self.0, formatter)
    }
}

impl fmt::Display for JoinError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&self.0, formatter)
    }
}

impl Error for JoinError {}

pub struct JoinHandle<T> {
    inner: tokio::task::JoinHandle<T>,
}

impl<T> JoinHandle<T> {
    pub fn abort(&self) {
        self.inner.abort();
    }

    #[must_use]
    pub fn is_finished(&self) -> bool {
        self.inner.is_finished()
    }
}

impl<T> Future for JoinHandle<T> {
    type Output = Result<T, JoinError>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Self::Output> {
        let this = self.get_mut();
        Pin::new(&mut this.inner).poll(context).map_err(JoinError)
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

#[must_use]
pub fn available() -> bool {
    tokio::runtime::Handle::try_current().is_ok()
}

// https://docs.rs/tokio/latest/tokio/runtime/struct.Handle.html — a thread that is not part of a runtime (a renderer thread) still schedules work onto the runtime that owns the browser.
#[derive(Clone)]
pub struct Spawner(tokio::runtime::Handle);

impl Spawner {
    #[must_use]
    pub fn capture() -> Option<Self> {
        tokio::runtime::Handle::try_current().ok().map(Self)
    }

    pub fn spawn<F>(&self, future: F) -> JoinHandle<F::Output>
    where
        F: Future + Send + 'static,
        F::Output: Send + 'static,
    {
        JoinHandle {
            inner: self.0.spawn(future),
        }
    }
}

pub fn spawn<F>(future: F) -> JoinHandle<F::Output>
where
    F: Future + Send + 'static,
    F::Output: Send + 'static,
{
    JoinHandle {
        inner: tokio::spawn(future),
    }
}

pub fn spawn_local<F>(future: F) -> JoinHandle<F::Output>
where
    F: Future + 'static,
    F::Output: 'static,
{
    JoinHandle {
        inner: tokio::task::spawn_local(future),
    }
}

pub fn sleep_until(deadline: Instant) -> Sleep {
    tokio::time::sleep_until(tokio::time::Instant::from_std(deadline))
}

pub fn sleep(duration: Duration) -> Sleep {
    tokio::time::sleep(duration)
}

pub async fn timeout<F>(duration: Duration, future: F) -> Result<F::Output, Elapsed>
where
    F: Future,
{
    tokio::time::timeout(duration, future)
        .await
        .map_err(|_| Elapsed)
}

pub async fn timeout_at<F>(deadline: Instant, future: F) -> Result<F::Output, Elapsed>
where
    F: Future,
{
    tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), future)
        .await
        .map_err(|_| Elapsed)
}

#[must_use]
pub fn process_id() -> u32 {
    std::process::id()
}

// https://docs.rs/tokio/latest/tokio/task/fn.spawn_blocking.html
pub async fn run_blocking<T, F>(work: F) -> Result<T, JoinError>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    tokio::task::spawn_blocking(work).await.map_err(JoinError)
}

// https://html.spec.whatwg.org/multipage/webappapis.html#event-loop — a task that blocks its thread gets a thread of its own, so the caller's event loop keeps running.
pub fn spawn_event_loop<F, Fut>(
    name: &str,
    stack_bytes: usize,
    event_loop: F,
) -> io::Result<JoinHandle<()>>
where
    F: FnOnce() -> Fut + Send + 'static,
    Fut: Future<Output = ()>,
{
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let (exited, exit) = tokio::sync::oneshot::channel::<()>();
    std::thread::Builder::new()
        .name(name.to_owned())
        .stack_size(stack_bytes)
        .spawn(move || {
            let local = tokio::task::LocalSet::new();
            runtime.block_on(local.run_until(event_loop()));
            drop(exited);
        })?;
    Ok(spawn(async move {
        let _exited = exit.await;
    }))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventLoopId(std::thread::ThreadId);

impl EventLoopId {
    #[must_use]
    pub fn current() -> Self {
        Self(std::thread::current().id())
    }
}

pub struct BlockingReceiver<T>(std::sync::mpsc::Receiver<T>);

pub fn blocking_reply<T: Send + 'static>() -> (impl FnOnce(T) + Send + 'static, BlockingReceiver<T>)
{
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    (
        move |value| {
            let _sent = sender.send(value);
        },
        BlockingReceiver(receiver),
    )
}

impl<T> BlockingReceiver<T> {
    #[must_use]
    pub fn wait(self, limit: Duration) -> Option<T> {
        self.0.recv_timeout(limit).ok()
    }
}

const BLOCK_ON_POLL: Duration = Duration::from_millis(2);

struct Unpark(std::thread::Thread);

impl std::task::Wake for Unpark {
    fn wake(self: std::sync::Arc<Self>) {
        self.0.unpark();
    }

    fn wake_by_ref(self: &std::sync::Arc<Self>) {
        self.0.unpark();
    }
}

// https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — a nested block_on on a runtime thread stops that runtime's timer driver, so the bound is wall-clock polling of the deadline and `cancelled`.
// https://docs.rs/tokio/latest/tokio/task/coop/fn.unconstrained.html — the blocked task's cooperative budget is never replenished here, so the future opts out or it starves on a ready channel.
pub fn block_on_until<F: Future>(
    future: F,
    deadline: Option<Instant>,
    cancelled: impl Fn() -> bool,
) -> Option<F::Output> {
    if cancelled() {
        return None;
    }
    let waker = std::task::Waker::from(std::sync::Arc::new(Unpark(std::thread::current())));
    let mut context = Context::from_waker(&waker);
    let mut future = std::pin::pin!(tokio::task::coop::unconstrained(future));
    loop {
        if let Poll::Ready(value) = future.as_mut().poll(&mut context) {
            return Some(value);
        }
        if cancelled() {
            return None;
        }
        let Some(deadline) = deadline else {
            std::thread::park_timeout(BLOCK_ON_POLL);
            continue;
        };
        let now = Instant::now();
        if now >= deadline {
            return None;
        }
        std::thread::park_timeout((deadline - now).min(BLOCK_ON_POLL));
    }
}

#[cfg(test)]
mod tests {
    // https://docs.rs/tokio/latest/tokio/task/coop/fn.unconstrained.html
    #[test]
    fn a_blocking_wait_ignores_an_exhausted_task_budget() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("runtime");
        runtime.block_on(async {
            super::spawn(async {
                let (sender, mut receiver) = tokio::sync::mpsc::channel(1);
                sender.send(7u8).await.expect("buffered chunk");
                while tokio::task::coop::has_budget_remaining() {
                    tokio::task::coop::consume_budget().await;
                }
                assert_eq!(
                    super::block_on_until(receiver.recv(), Some(std::time::Instant::now()), || {
                        false
                    }),
                    Some(Some(7)),
                    "a buffered chunk is ready no matter how much budget the caller spent"
                );
            })
            .await
            .expect("read task");
        });
    }
}
