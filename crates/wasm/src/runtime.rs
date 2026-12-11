use std::future::Future;
use std::pin::Pin;
use std::task::{Context, Poll, Waker};
#[cfg(target_family = "wasm")]
use std::time::Duration;
use std::time::Instant;

use browser::PromptRequest;
use renderer::{PromptKind, PromptOutcome};

use crate::bindings::tinybrowser::browser::host;
use crate::bindings::tinybrowser::browser::types::{
    PromptKind as WitPromptKind, PromptOutcome as WitPromptOutcome,
};

#[cfg(target_family = "wasm")]
pub(crate) const PUMP_BUDGET: Duration = Duration::from_millis(5);

const MAX_SETTLE_ROUNDS: usize = 1024;

pub(crate) fn host_prompt(request: &PromptRequest) -> PromptOutcome {
    let kind = match request.kind {
        PromptKind::Alert => WitPromptKind::Alert,
        PromptKind::Confirm => WitPromptKind::Confirm,
        PromptKind::Prompt => WitPromptKind::Prompt,
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
        PromptKind::BeforeUnload => return PromptOutcome::Accepted { text: None },
    };
    match host::user_prompt(
        request.frame.get(),
        kind,
        &request.message,
        request.default_value.as_deref(),
    ) {
        WitPromptOutcome::Accepted(text) => PromptOutcome::Accepted { text },
        WitPromptOutcome::Dismissed => PromptOutcome::Dismissed,
    }
}

pub(crate) fn settle<F: Future>(future: F) -> Result<F::Output, Pin<Box<F>>> {
    let mut future = Box::pin(future);
    let waker = Waker::noop();
    let mut context = Context::from_waker(waker);
    for _ in 0..MAX_SETTLE_ROUNDS {
        match future.as_mut().poll(&mut context) {
            Poll::Ready(value) => return Ok(value),
            Poll::Pending => {
                if !run_ready() {
                    return Err(future);
                }
            }
        }
    }
    Err(future)
}

#[cfg(target_family = "wasm")]
fn run_ready() -> bool {
    rt::run_ready(PUMP_BUDGET)
}

#[cfg(not(target_family = "wasm"))]
fn run_ready() -> bool {
    false
}

pub(crate) fn drive_sync<F: Future>(future: F) -> Result<F::Output, String> {
    settle(future).map_err(|_| "the manager did not settle without host input".to_owned())
}

pub(crate) fn pump() -> bool {
    run_ready()
}

pub(crate) fn next_delay() -> Option<u64> {
    next_deadline().map(deadline_millis)
}

#[cfg(target_family = "wasm")]
fn next_deadline() -> Option<Instant> {
    rt::next_deadline()
}

#[cfg(not(target_family = "wasm"))]
fn next_deadline() -> Option<Instant> {
    None
}

pub(crate) fn step_all() -> Option<u64> {
    if pump() {
        return Some(0);
    }
    next_delay()
}

fn deadline_millis(deadline: Instant) -> u64 {
    let now = Instant::now();
    if deadline <= now {
        return 0;
    }
    let nanos = deadline
        .duration_since(now)
        .as_nanos()
        .saturating_add(999_999);
    u64::try_from(nanos / 1_000_000).unwrap_or(u64::MAX)
}
