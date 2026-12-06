use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, OnceLock};
use std::task::{Context, Poll, Waker};
#[cfg(target_family = "wasm")]
use std::time::Duration;
use std::time::Instant;

use browser::PromptRequest;
use browser::{
    Browser, BrowserHandle, BrowserOptions, EmbeddedCarrier, Profile, ProfilePersistence,
    TransportConfig,
};
use net::Transport;
use renderer::{PromptKind, PromptOutcome};

use crate::bindings::tinybrowser::browser::host;
use crate::bindings::tinybrowser::browser::types::{
    PromptKind as WitPromptKind, PromptOutcome as WitPromptOutcome,
};
use crate::host_transport::HostTransport;

#[cfg(target_family = "wasm")]
pub(crate) const PUMP_BUDGET: Duration = Duration::from_millis(5);

const MAX_SETTLE_ROUNDS: usize = 1024;

thread_local! {
    static BROWSER: OnceLock<Browser> = const { OnceLock::new() };
}

pub(crate) fn shared_transport() -> Arc<HostTransport> {
    static TRANSPORT: OnceLock<Arc<HostTransport>> = OnceLock::new();
    Arc::clone(TRANSPORT.get_or_init(|| {
        Arc::new(HostTransport::new(
            u64::try_from(renderer::MAX_RESPONSE_BODY_BYTES).unwrap_or(u64::MAX),
        ))
    }))
}

fn open_browser() -> Result<Browser, String> {
    let transport = shared_transport();
    let factory: TransportConfig = TransportConfig::Custom(Arc::new(move || {
        Arc::clone(&transport) as Arc<dyn Transport>
    }));
    let prompt: Arc<browser::PromptHandler> = Arc::new(|request| host_prompt(&request));
    let browser = Browser::new(BrowserOptions {
        profile: Profile::default(),
        persistence: ProfilePersistence::Memory,
        network: net::AgentOptions::default(),
        transport: factory,
        carrier: Arc::new(EmbeddedCarrier::new().with_prompt_handler(prompt)),
    })
    .map_err(|error| error.to_string())?;
    drive_sync(browser.handle().ensure_renderer_ready())
        .map_err(|_| "the renderer did not settle without host input".to_owned())?
        .map_err(|error| error.to_string())?;
    Ok(browser)
}

pub(crate) fn handle() -> Result<BrowserHandle, String> {
    BROWSER.with(|slot| {
        if let Some(browser) = slot.get() {
            return Ok(browser.handle().clone());
        }
        let browser = open_browser()?;
        let handle = browser.handle().clone();
        let _ = slot.set(browser);
        Ok(handle)
    })
}

fn host_prompt(request: &PromptRequest) -> PromptOutcome {
    let kind = match request.kind {
        PromptKind::Alert => WitPromptKind::Alert,
        PromptKind::Confirm => WitPromptKind::Confirm,
        PromptKind::Prompt => WitPromptKind::Prompt,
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
