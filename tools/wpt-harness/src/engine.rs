use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

use browser::{
    Browser, BrowserConfig, BrowserError, BrowserHandle, BrowserOptions, EmbeddedCarrier, Profile,
    ProfilePersistence, RendererCallPolicy, TabError, TabEvent, TabHandle, TransportFactory,
    UserContextId,
};
use renderer::{FrameId, RemoteValue};
use serde_json::Value;
use url::Url;

use crate::services::{self, FrameTransport, Origin};
use crate::sidecar::Sidecar;
pub use wpt_report::Subtest;
use wpt_report::SubtestStatus;

use crate::suite::{Fuzzy, Kind, Relation, TestCase};

#[derive(Clone, Copy, Debug)]
pub struct Budgets {
    pub normal: Duration,
    pub long: Duration,
}

impl Budgets {
    pub(crate) fn for_case(self, case: &TestCase) -> Duration {
        if case.long_timeout {
            self.long
        } else {
            self.normal
        }
    }
}

const POLL: &str =
    "String(globalThis.__tinybrowser_result === undefined ? '' : globalThis.__tinybrowser_result)";

// https://html.spec.whatwg.org/multipage/imagebitmap-and-animations.html#run-the-animation-frame-callbacks
const SCREENSHOT_FRAMES: u32 = 3;

const IDLE_POLL: Duration = Duration::from_micros(200);

const MAX_SLEEP: Duration = Duration::from_millis(50);

// https://docs.rs/tokio/latest/tokio/runtime/struct.Runtime.html#method.shutdown_timeout — a session owns an OS thread, a renderer carrier, and a blocking pool; teardown bounds each phase so one abandoned task cannot outlive the worker. The browser bounds its own close below this, so this is the last resort and the pool's shutdown gets the same bound.
pub const CLOSE_TIMEOUT: Duration = Duration::from_secs(10);

pub use wpt_report::Status;

#[derive(Clone, Debug)]
pub struct Outcome {
    pub id: String,
    pub kind: Kind,
    pub status: Status,
    pub message: Option<String>,
    pub subtests: Vec<Subtest>,
    pub duration: Duration,
}

pub struct Session {
    root: PathBuf,
    content_types: HashMap<String, String>,
    budgets: Budgets,
    sidecar: Option<Sidecar>,
    virtual_time: bool,
    engine: Option<Engine>,
}

struct Engine {
    runtime: tokio::runtime::Runtime,
    local: tokio::task::LocalSet,
    browser: Browser,
    manual: Option<Arc<ManualClock>>,
}

// https://w3c.github.io/hr-time/#dfn-monotonic-clock
struct ManualClock {
    wall_base: SystemTime,
    monotonic_base: Instant,
    offset_nanos: std::sync::atomic::AtomicU64,
}

impl Default for ManualClock {
    fn default() -> Self {
        Self::new()
    }
}

impl ManualClock {
    fn new() -> Self {
        Self {
            wall_base: SystemTime::now(),
            monotonic_base: Instant::now(),
            offset_nanos: std::sync::atomic::AtomicU64::new(0),
        }
    }

    fn advance(&self, duration: Duration) {
        let nanos = u64::try_from(duration.as_nanos()).unwrap_or(u64::MAX);
        self.offset_nanos
            .fetch_add(nanos, std::sync::atomic::Ordering::Relaxed);
    }

    fn elapsed(&self) -> Duration {
        // https://w3c.github.io/hr-time/#dfn-monotonic-clock — between virtual jumps the clock advances with real time, so performance.now and Date keep moving during a turn.
        self.monotonic_base.elapsed()
            + Duration::from_nanos(self.offset_nanos.load(std::sync::atomic::Ordering::Relaxed))
    }
}

impl rt::ClockSource for ManualClock {
    fn wall(&self) -> SystemTime {
        self.wall_base + self.elapsed()
    }

    fn monotonic(&self) -> Instant {
        self.monotonic_base + self.elapsed()
    }

    fn is_manual(&self) -> bool {
        true
    }
}

impl Session {
    #[must_use]
    pub fn new(
        root: &Path,
        content_types: HashMap<String, String>,
        budgets: Budgets,
        sidecar: Option<Sidecar>,
        virtual_time: bool,
    ) -> Self {
        Self {
            root: root.to_path_buf(),
            content_types,
            budgets,
            sidecar,
            virtual_time,
            engine: None,
        }
    }

    pub fn run(&mut self, case: &TestCase) -> Outcome {
        let started = Instant::now();
        let budgets = self.budgets;
        let outcome = match self.engine() {
            Ok(engine) => engine.run(case, budgets),
            Err(failure) => Err(failure),
        };
        let (status, message, subtests) = match outcome {
            Ok(result) => (result.status, result.message, result.subtests),
            Err(failure) => {
                let (status, message) = failure.into_parts();
                let subtests = vec![Subtest {
                    name: "Test".into(),
                    status: match status {
                        Status::Pass => SubtestStatus::Pass,
                        Status::Fail => SubtestStatus::Fail,
                        Status::Timeout => SubtestStatus::Timeout,
                        Status::Error | Status::Infra => SubtestStatus::NotRun,
                        Status::Skip => SubtestStatus::Skip,
                    },
                    message: message.clone(),
                }];
                (status, message, subtests)
            }
        };
        Outcome {
            id: case.id(),
            kind: case.kind,
            status,
            message,
            subtests,
            duration: started.elapsed(),
        }
    }

    fn engine(&mut self) -> Result<&mut Engine, Failure> {
        if self.engine.is_none() {
            self.engine = Some(self.launch()?);
        }
        Ok(self.engine.as_mut().expect("the engine was just built"))
    }

    fn launch(&self) -> Result<Engine, Failure> {
        // https://w3c.github.io/hr-time/#dfn-monotonic-clock
        let manual = self.virtual_time.then(|| Arc::new(ManualClock::new()));
        let clock = manual.as_ref().map_or_else(rt::Clock::default, |manual| {
            rt::Clock::new(Arc::clone(manual))
        });
        let origin = Arc::new(Origin::new(self.root.clone(), self.content_types.clone()));
        let transport: Arc<dyn net::Transport> =
            Arc::new(FrameTransport::new(origin, self.sidecar));
        let factory: TransportFactory = Arc::new(move || Arc::clone(&transport));
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|error| Failure::Error(format!("harness runtime: {error}")))?;
        let local = tokio::task::LocalSet::new();
        let turn_budget = self.budgets.long.max(self.budgets.normal);
        let browser = {
            let _entered = local.enter();
            runtime.block_on(local.run_until(async {
                Browser::new(BrowserOptions {
                    config: BrowserConfig {
                        profile: Profile::default(),
                        network: net::AgentOptions {
                            clock,
                            ..net::AgentOptions::default()
                        },
                        renderer_call_policy: RendererCallPolicy::default(),
                        ..BrowserConfig::default()
                    },
                    persistence: ProfilePersistence::Memory,
                    transport: browser::TransportConfig::Custom(factory),
                    carrier: Arc::new(
                        EmbeddedCarrier::new()
                            .with_turn_budget(turn_budget)
                            .with_expose_gc(true),
                    ),
                    permission_request: None,
                    extension_test: false,
                })
                .map_err(|error| Failure::Error(format!("browser: {error}")))
            }))?
        };
        Ok(Engine {
            runtime,
            local,
            browser,
            manual,
        })
    }

    pub fn restart(&mut self) {
        if let Some(engine) = self.engine.take() {
            close_engine(engine);
        }
    }

    pub fn close(self) {
        if let Some(engine) = self.engine {
            close_engine(engine);
        }
    }
}

fn close_engine(engine: Engine) {
    let Engine {
        runtime,
        local,
        browser,
        manual: _,
    } = engine;
    let _entered = local.enter();
    runtime.block_on(local.run_until(async {
        let _ = tokio::time::timeout(CLOSE_TIMEOUT, browser.close()).await;
    }));
    // https://docs.rs/tokio/latest/tokio/runtime/struct.Runtime.html#method.shutdown_timeout — a wptserve handler or a body read that never returns only owns a blocking thread; teardown must not wait for the pool's own shutdown.
    runtime.shutdown_timeout(CLOSE_TIMEOUT);
}

impl Engine {
    fn run(&mut self, case: &TestCase, budgets: Budgets) -> Result<Completed, Failure> {
        let deadline = Instant::now() + budgets.for_case(case);
        let target = target_url(&case.relative);
        let Engine {
            runtime,
            local,
            browser,
            manual,
        } = self;
        let _entered = local.enter();
        runtime.block_on(local.run_until(async move {
            let handle = browser.handle().clone();
            let context = handle
                .create_user_context()
                .await
                .map_err(|error| Failure::Infra(format!("browser context: {error}")))?;
            let tab = handle
                .create_tab(&context)
                .await
                .map_err(|error| Failure::Infra(format!("browser tab: {error}")))?;
            let run = Run {
                target,
                browser: handle.clone(),
                context: context.clone(),
                clock: manual.clone(),
                deadline,
            };
            let result = match case.kind {
                Kind::Testharness => run_testharness(&tab, &run).await,
                Kind::Crashtest => run_crashtest(&tab, &run).await,
                Kind::Reftest => run_reftest(&tab, &run, case).await,
                Kind::Testdriver => Err(Failure::Skip(
                    "testdriver requires the WebDriver lane".into(),
                )),
            };
            let tab_id = tab.id();
            drop(tab);
            // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-window-close — a test that closed its own window via window.close() removes the tab from the browser registry; that is a test error, not a renderer crash or harness infrastructure failure.
            let result = match result {
                Err(Failure::Tab(TabError::ActorStopped))
                    if matches!(handle.tab(tab_id), Err(BrowserError::UnknownTab)) =>
                {
                    Err(Failure::Error("the test closed its own window".into()))
                }
                other => other,
            };
            // https://html.spec.whatwg.org/multipage/webappapis.html#dom-window-close — a page that closed its own tab leaves nothing to close; any other cleanup failure leaves this reused browser holding the tab's renderer, so the worker must restart the session rather than carry that leak into the next file's renderer budget.
            let mut cleanup = None;
            if let Err(error) = handle.close_tab(tab_id).await
                && error != BrowserError::UnknownTab
            {
                cleanup = Some(Failure::Infra(format!("close tab: {error}")));
            }
            if let Err(error) = handle.remove_user_context(&context).await
                && error != BrowserError::UnknownUserContext
            {
                cleanup
                    .get_or_insert_with(|| Failure::Infra(format!("remove user context: {error}")));
            }
            cleanup.map_or(result, Err)
        }))
    }
}

struct Run {
    target: Url,
    browser: BrowserHandle,
    context: UserContextId,
    clock: Option<Arc<ManualClock>>,
    deadline: Instant,
}

impl Run {
    fn room(&self) -> Result<(), Failure> {
        if Instant::now() >= self.deadline {
            Err(Failure::Timeout)
        } else {
            Ok(())
        }
    }

    async fn within<T>(
        &self,
        call: impl Future<Output = Result<T, TabError>>,
    ) -> Result<T, Failure> {
        let deadline = tokio::time::Instant::from_std(self.deadline);
        match tokio::time::timeout_at(deadline, call).await {
            Ok(result) => result.map_err(Failure::Tab),
            Err(_) => Err(Failure::Timeout),
        }
    }

    fn with_target(&self, target: Url) -> Self {
        Self {
            target,
            browser: self.browser.clone(),
            context: self.context.clone(),
            clock: self.clock.clone(),
            deadline: self.deadline,
        }
    }
}

fn target_url(relative: &str) -> Url {
    Url::parse(&format!("{}{relative}", services::base_for(relative))).expect("a WPT test URL")
}

struct Completed {
    status: Status,
    message: Option<String>,
    subtests: Vec<Subtest>,
}

enum Failure {
    Tab(TabError),
    Timeout,
    Infra(String),
    Error(String),
    Skip(String),
}

impl Failure {
    fn into_parts(self) -> (Status, Option<String>) {
        match self {
            Self::Tab(error) => match error {
                TabError::RendererUnavailable { .. }
                | TabError::RendererCrashed
                | TabError::ActorStopped => (Status::Infra, Some(error.to_string())),
                error => (Status::Error, Some(error.to_string())),
            },
            Self::Timeout => (Status::Timeout, Some("harness budget elapsed".into())),
            Self::Infra(message) => (Status::Infra, Some(message)),
            Self::Error(message) => (Status::Error, Some(message)),
            Self::Skip(message) => (Status::Skip, Some(message)),
        }
    }
}

async fn advance(run: &Run, schedule: renderer::ScheduleState) -> Result<(), Failure> {
    let Some(nanos) = schedule.next_task_nanos else {
        tokio::time::sleep(IDLE_POLL).await;
        return Ok(());
    };
    advance_nanos(run, nanos).await
}

async fn advance_nanos(run: &Run, nanos: u64) -> Result<(), Failure> {
    let delay = Duration::from_nanos(nanos);
    if delay.is_zero() {
        tokio::task::yield_now().await;
        return Ok(());
    }
    // https://w3c.github.io/hr-time/#dfn-monotonic-clock — the clock is shared with host work the page started (tab and frame loads), so a jump is bounded; the caller re-reads the schedule after each step and only then skips further.
    let delay = delay.min(MAX_SLEEP);
    match &run.clock {
        Some(clock) => clock.advance(delay),
        None => tokio::time::sleep(delay).await,
    }
    Ok(())
}

// https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — the next timer, worker, or rendering deadline the event loop can advance to.
fn next_deadline_nanos(schedule: renderer::ScheduleState) -> Option<u64> {
    match (schedule.next_task_nanos, schedule.next_frame_nanos) {
        (Some(task), Some(frame)) => Some(task.min(frame)),
        (task, frame) => task.or(frame),
    }
}

fn min_deadline(left: Option<u64>, right: Option<u64>) -> Option<u64> {
    match (left, right) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}

// https://html.spec.whatwg.org/multipage/document-sequences.html#browsing-context-group — a noopener popup runs in its own renderer, so paused-clock advancement must observe every live tab in this test's user context before jumping time forward.
async fn context_schedule(tab: &TabHandle, run: &Run) -> Result<renderer::ScheduleState, Failure> {
    let mut schedule = run.within(tab.schedule_state()).await?;
    let Ok(ids) = run.browser.tabs(&run.context) else {
        return Ok(schedule);
    };
    for id in ids {
        if id == tab.id() {
            continue;
        }
        let Ok(other) = run.browser.tab(id) else {
            continue;
        };
        if other.has_pending_navigation() {
            schedule.pending_dials = true;
            continue;
        }
        match tokio::time::timeout(IDLE_POLL, other.schedule_state()).await {
            Ok(Ok(other_schedule)) => {
                schedule.pending_dials |= other_schedule.pending_dials;
                schedule.pending_images |= other_schedule.pending_images;
                schedule.active_workers |= other_schedule.active_workers;
                schedule.next_task_nanos =
                    min_deadline(schedule.next_task_nanos, other_schedule.next_task_nanos);
                schedule.next_frame_nanos =
                    min_deadline(schedule.next_frame_nanos, other_schedule.next_frame_nanos);
            }
            Ok(Err(_)) => {}
            Err(_) => {
                schedule.pending_dials = true;
            }
        }
    }
    let sw = run
        .browser
        .service_worker_schedule_state(&run.context)
        .await;
    schedule.pending_dials |= sw.pending_dials;
    schedule.pending_images |= sw.pending_images;
    schedule.active_workers |= sw.active_workers;
    schedule.next_task_nanos = min_deadline(schedule.next_task_nanos, sw.next_task_nanos);
    schedule.next_frame_nanos = min_deadline(schedule.next_frame_nanos, sw.next_frame_nanos);
    Ok(schedule)
}

async fn idle(tab: &TabHandle, run: &Run) -> Result<(), Failure> {
    let schedule = context_schedule(tab, run).await?;
    if schedule.pending_dials || schedule.active_workers {
        run.room()?;
        tokio::time::sleep(IDLE_POLL).await;
        return Ok(());
    }
    if let Some(nanos) = next_deadline_nanos(schedule) {
        return advance_nanos(run, nanos).await;
    }
    run.room()?;
    tokio::time::sleep(IDLE_POLL).await;
    Ok(())
}

async fn open(tab: &TabHandle, run: &Run) -> Result<(), Failure> {
    let mut events = tab.subscribe().map_err(Failure::Tab)?;
    run.within(tab.goto(run.target.as_str())).await?;
    loop {
        while let Ok(event) = events.try_recv() {
            match event {
                TabEvent::Load => return Ok(()),
                TabEvent::NavigationFailed(failure) => {
                    return Err(Failure::Infra(format!("navigation failed: {failure:?}")));
                }
                TabEvent::Crashed => {
                    return Err(Failure::Error("the tab crashed during navigation".into()));
                }
                TabEvent::Navigated
                | TabEvent::SameDocumentNavigation { .. }
                | TabEvent::NavigationStarted { .. }
                | TabEvent::HistoryUpdated { .. }
                | TabEvent::HistoryTraversal { .. }
                | TabEvent::LoadStopped
                | TabEvent::DomContentLoaded
                | TabEvent::NavigationBegan { .. }
                | TabEvent::NavigationRequested { .. }
                | TabEvent::NavigationResponded { .. }
                | TabEvent::DocumentCommitted { .. }
                | TabEvent::DocumentOpened
                | TabEvent::Binding { .. }
                | TabEvent::Console { .. }
                | TabEvent::FrameAttached { .. }
                | TabEvent::FrameNavigated { .. }
                | TabEvent::FrameDetached { .. }
                | TabEvent::FrameDomContentLoaded { .. }
                | TabEvent::FrameLoad { .. }
                | TabEvent::ExceptionThrown { .. }
                | TabEvent::Timer(..)
                | TabEvent::Fetch { .. }
                | TabEvent::FetchFailed
                | TabEvent::ScriptFailed
                | TabEvent::FileDialogOpened { .. }
                | TabEvent::DownloadWillBegin(_)
                | TabEvent::DownloadEnd(_)
                | TabEvent::WorkerStarted { .. }
                | TabEvent::WorkerOwnerAdded { .. }
                | TabEvent::WorkerStopped { .. }
                | TabEvent::ContentScriptWorld { .. }
                | TabEvent::ScreencastFrame(..)
                | TabEvent::WindowOpened(..) => {}
            }
        }
        run.room()?;
        idle(tab, run).await?;
    }
}

async fn run_testharness(tab: &TabHandle, run: &Run) -> Result<Completed, Failure> {
    open(tab, run).await?;
    loop {
        let result = run.within(tab.evaluate_text(FrameId::MAIN, POLL)).await?;
        if !result.is_empty() {
            return parse_result(&result);
        }
        run.room()?;
        idle(tab, run).await?;
    }
}

// https://web-platform-tests.org/writing-tests/crashtest.html — a crashtest completes once the load event has fired and the root element no longer carries `test-wait`; the harness then plays one rendering update. third_party/wpt/tools/wptrunner/wptrunner/executors/test-wait.js is the reference.
async fn run_crashtest(tab: &TabHandle, run: &Run) -> Result<Completed, Failure> {
    open(tab, run).await?;
    let mut rendered = false;
    let mut settled = false;
    loop {
        let schedule = context_schedule(tab, run).await?;
        if schedule.pending_dials || schedule.active_workers {
            run.room()?;
            tokio::time::sleep(IDLE_POLL).await;
            continue;
        }
        if schedule.next_task_nanos == Some(0) {
            advance(run, schedule).await?;
            continue;
        }
        let loaded = run
            .within(tab.evaluate_text(FrameId::MAIN, "String(document.readyState === 'complete')"))
            .await?;
        if loaded != "true" {
            advance_crashtest_deadline(run, schedule).await?;
            continue;
        }
        if root_is_waiting(tab, run).await? {
            if !rendered {
                run.within(tab.evaluate_text(
                    FrameId::MAIN,
                    "document.documentElement.dispatchEvent(new Event('TestRendered', {bubbles: true}))",
                ))
                .await?;
                rendered = true;
                continue;
            }
            advance_crashtest_deadline(run, schedule).await?;
            continue;
        }
        if settled {
            return Ok(crashtest_passed());
        }
        match schedule.next_frame_nanos {
            Some(nanos) => {
                settled = true;
                advance_nanos(run, nanos).await?;
            }
            None => return Ok(crashtest_passed()),
        }
    }
}

// https://web-platform-tests.org/writing-tests/crashtest.html — while the test is not complete, a frame or timer deadline is progress; no deadline means the page is stuck.
async fn advance_crashtest_deadline(
    run: &Run,
    schedule: renderer::ScheduleState,
) -> Result<(), Failure> {
    let Some(nanos) = next_deadline_nanos(schedule) else {
        return Err(Failure::Timeout);
    };
    advance_nanos(run, nanos).await
}

fn crashtest_passed() -> Completed {
    Completed {
        status: Status::Pass,
        message: None,
        subtests: vec![Subtest {
            name: "Crashtest".into(),
            status: SubtestStatus::Pass,
            message: None,
        }],
    }
}

async fn run_reftest(tab: &TabHandle, run: &Run, case: &TestCase) -> Result<Completed, Failure> {
    run.within(tab.set_viewport(renderer::DEFAULT_VIEWPORT))
        .await?;
    open(tab, run).await?;
    settle(tab, run, true).await?;
    let test = render_image(tab, run).await?;
    let mut differing = Vec::new();
    for reference in &case.refs {
        let reference_run = run.with_target(target_url(&reference.relative));
        open(tab, &reference_run).await?;
        settle(tab, &reference_run, false).await?;
        let image = render_image(tab, &reference_run).await?;
        let diff = compare_reftest(&test, &image, case.fuzzy.as_ref(), reference.relation);
        if !diff.matches {
            differing.push(format!(
                "{} (max channel difference {}, {} pixels)",
                reference.relative, diff.max_difference, diff.differing
            ));
        }
    }
    let subtest = |status: SubtestStatus, message: Option<String>| Subtest {
        name: "Reftest".into(),
        status,
        message,
    };
    if differing.is_empty() {
        Ok(Completed {
            status: Status::Pass,
            message: None,
            subtests: vec![subtest(SubtestStatus::Pass, None)],
        })
    } else {
        let message = format!("differs from {}", differing.join(", "));
        Ok(Completed {
            status: Status::Fail,
            message: Some(message.clone()),
            subtests: vec![subtest(SubtestStatus::Fail, Some(message))],
        })
    }
}

async fn render_image(tab: &TabHandle, run: &Run) -> Result<renderer::RgbaImage, Failure> {
    let frame = run.within(tab.render(FrameId::MAIN)).await?;
    Ok(renderer::RgbaImage {
        width: frame.width,
        height: frame.height,
        data: frame.pixels,
    })
}

async fn has_pending_frame_callbacks(tab: &TabHandle, run: &Run) -> bool {
    matches!(
        run.within(tab.execute_script(browser::ExecuteScriptOptions {
            target: browser::ExecutionTarget::MAIN,
            source: browser::ScriptSource::BrowserStrict("String(host.__tbPendingFrameCallbacks())"),
            timeout: None,
        }))
        .await,
        Ok(RemoteValue::String(count)) if count != "0"
    )
}

// https://web-platform-tests.org/writing-tests/reftests.html#reftest-wait — the root element is the one owner of the "not finished yet" class.
async fn root_is_waiting(tab: &TabHandle, run: &Run) -> Result<bool, Failure> {
    for class in ["test-wait", "reftest-wait"] {
        let waiting = run
            .within(tab.evaluate_text(
                FrameId::MAIN,
                &format!("String(document.documentElement.classList.contains({class:?}))"),
            ))
            .await?;
        if waiting == "true" {
            return Ok(true);
        }
    }
    Ok(false)
}

async fn settle(tab: &TabHandle, run: &Run, fire_test_rendered: bool) -> Result<(), Failure> {
    let mut rendered = false;
    // https://html.spec.whatwg.org/multipage/imagebitmap-and-animations.html#run-the-animation-frame-callbacks
    let mut frames_left = SCREENSHOT_FRAMES;
    loop {
        let schedule = context_schedule(tab, run).await?;
        if schedule.pending_dials || schedule.active_workers {
            run.room()?;
            tokio::time::sleep(IDLE_POLL).await;
            continue;
        }
        if fire_test_rendered && !rendered {
            run.within(tab.evaluate_text(
                FrameId::MAIN,
                "document.dispatchEvent(new Event('TestRendered'))",
            ))
            .await?;
            rendered = true;
            continue;
        }
        if !root_is_waiting(tab, run).await? && !schedule.pending_images {
            if frames_left > 0 && has_pending_frame_callbacks(tab, run).await {
                frames_left -= 1;
                if let Some(nanos) = next_deadline_nanos(schedule) {
                    advance_nanos(run, nanos).await?;
                    continue;
                }
            }
            return Ok(());
        }
        run.room()?;
        let Some(nanos) = next_deadline_nanos(schedule) else {
            return Err(Failure::Timeout);
        };
        advance_nanos(run, nanos).await?;
    }
}

fn compare_reftest(
    test: &renderer::RgbaImage,
    reference: &renderer::RgbaImage,
    fuzzy: Option<&Fuzzy>,
    relation: Relation,
) -> Diff {
    let (max_difference, differing) =
        if test.width != reference.width || test.height != reference.height {
            (u8::MAX, u64::from(test.width) * u64::from(test.height))
        } else {
            let mut max_difference = 0u8;
            let mut differing = 0u64;
            for (left, right) in test
                .data
                .as_chunks::<4>()
                .0
                .iter()
                .zip(reference.data.as_chunks::<4>().0.iter())
            {
                let mut pixel = 0u8;
                for channel in 0..4 {
                    pixel = pixel.max(left[channel].abs_diff(right[channel]));
                }
                if pixel > 0 {
                    differing += 1;
                    max_difference = max_difference.max(pixel);
                }
            }
            (max_difference, differing)
        };
    let matches = match fuzzy {
        Some(fuzzy) => max_difference <= fuzzy.max_difference && differing <= fuzzy.total_pixels,
        None => differing == 0,
    };
    Diff {
        max_difference,
        differing,
        matches: match relation {
            Relation::Match => matches,
            Relation::Mismatch => !matches,
        },
    }
}

struct Diff {
    max_difference: u8,
    differing: u64,
    matches: bool,
}

fn parse_result(raw: &str) -> Result<Completed, Failure> {
    let value: Value = serde_json::from_str(raw)
        .map_err(|error| Failure::Error(format!("bad harness result: {error}")))?;
    let harness_status = value
        .get("status")
        .and_then(Value::as_u64)
        .ok_or_else(|| Failure::Error("harness result has no status".into()))?;
    let subtests: Vec<Subtest> = value
        .get("tests")
        .and_then(Value::as_array)
        .map(|tests| tests.iter().map(parse_subtest).collect::<Result<_, _>>())
        .transpose()?
        .unwrap_or_default();
    let status = match harness_status {
        0 if subtests
            .iter()
            .all(|subtest| subtest.status == SubtestStatus::Pass) =>
        {
            Status::Pass
        }
        0 => Status::Fail,
        1 => Status::Error,
        2 => Status::Timeout,
        3 => Status::Skip,
        other => {
            return Err(Failure::Error(format!(
                "harness reported unknown status code {other}"
            )));
        }
    };
    let message = value
        .get("message")
        .and_then(Value::as_str)
        .filter(|message| !message.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            subtests
                .iter()
                .find(|subtest| subtest.status != SubtestStatus::Pass)
                .and_then(|subtest| subtest.message.clone())
        });
    Ok(Completed {
        status,
        message,
        subtests,
    })
}

fn parse_subtest(value: &Value) -> Result<Subtest, Failure> {
    let code = value.get("status").and_then(Value::as_u64).unwrap_or(3);
    let status = SubtestStatus::from_harness_code(code)
        .ok_or_else(|| Failure::Error(format!("subtest reported unknown status code {code}")))?;
    Ok(Subtest {
        name: value
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Test")
            .to_owned(),
        status,
        message: value
            .get("message")
            .and_then(Value::as_str)
            .filter(|message| !message.is_empty())
            .map(str::to_owned),
    })
}

#[cfg(test)]
mod manual_clock_tests {
    use std::time::Duration;

    use super::ManualClock;
    use rt::ClockSource as _;

    #[test]
    fn real_time_moves_the_clock_between_virtual_jumps() {
        let clock = ManualClock::new();
        let monotonic_start = clock.monotonic();
        let wall_start = clock.wall();
        std::thread::sleep(Duration::from_millis(5));
        assert!(
            clock.monotonic().saturating_duration_since(monotonic_start)
                >= Duration::from_millis(4),
            "real time advances the monotonic reading between timer jumps"
        );
        assert!(
            clock
                .wall()
                .duration_since(wall_start)
                .is_ok_and(|elapsed| elapsed >= Duration::from_millis(4)),
            "real time advances the wall reading between timer jumps"
        );
        clock.advance(Duration::from_secs(2));
        assert!(
            clock.monotonic().saturating_duration_since(monotonic_start) >= Duration::from_secs(2),
            "a virtual jump adds to the real elapsed time"
        );
    }
}

#[cfg(test)]
mod deadline_tests {
    use super::next_deadline_nanos;
    use renderer::ScheduleState;

    fn schedule(next_task_nanos: Option<u64>, next_frame_nanos: Option<u64>) -> ScheduleState {
        ScheduleState {
            pending_dials: false,
            active_workers: false,
            next_task_nanos,
            next_frame_nanos,
            pending_images: false,
        }
    }

    #[test]
    fn the_frame_deadline_alone_is_still_progress() {
        assert_eq!(
            next_deadline_nanos(schedule(Some(30), None)),
            Some(30),
            "a pending task is a deadline"
        );
        assert_eq!(
            next_deadline_nanos(schedule(None, Some(40))),
            Some(40),
            "a pending rendering update with no task is a deadline on its own"
        );
        assert_eq!(
            next_deadline_nanos(schedule(Some(30), Some(40))),
            Some(30),
            "the earlier of the two deadlines wins"
        );
        assert_eq!(next_deadline_nanos(schedule(None, None)), None);
    }
}

#[cfg(test)]
mod reftest_tests {
    use super::{Fuzzy, Relation, compare_reftest};
    use renderer::RgbaImage;

    fn solid(pixel: [u8; 4]) -> RgbaImage {
        RgbaImage {
            width: 2,
            height: 2,
            data: pixel.iter().copied().cycle().take(16).collect(),
        }
    }

    #[test]
    fn exact_match_and_mismatch() {
        let same = compare_reftest(
            &solid([1, 2, 3, 4]),
            &solid([1, 2, 3, 4]),
            None,
            Relation::Match,
        );
        assert!(same.matches);
        assert_eq!((same.max_difference, same.differing), (0, 0));
        let inverted = compare_reftest(
            &solid([1, 2, 3, 4]),
            &solid([1, 2, 3, 4]),
            None,
            Relation::Mismatch,
        );
        assert!(!inverted.matches);
    }

    #[test]
    fn fuzzy_tolerance_is_two_bounds() {
        let fuzzy = Some(Fuzzy {
            max_difference: 1,
            total_pixels: 4,
        });
        let pass = compare_reftest(
            &solid([0, 0, 0, 0]),
            &solid([1, 0, 0, 0]),
            fuzzy.as_ref(),
            Relation::Match,
        );
        assert!(pass.matches);
        assert_eq!((pass.max_difference, pass.differing), (1, 4));
        let too_many = compare_reftest(
            &solid([0, 0, 0, 0]),
            &solid([1, 0, 0, 0]),
            Some(&Fuzzy {
                max_difference: 1,
                total_pixels: 3,
            }),
            Relation::Match,
        );
        assert!(!too_many.matches);
        let too_different = compare_reftest(
            &solid([0, 0, 0, 0]),
            &solid([2, 0, 0, 0]),
            fuzzy.as_ref(),
            Relation::Match,
        );
        assert!(!too_different.matches);
    }

    #[test]
    fn a_size_change_never_matches() {
        let small = RgbaImage {
            width: 1,
            height: 1,
            data: vec![0, 0, 0, 0],
        };
        let large = RgbaImage {
            width: 2,
            height: 1,
            data: vec![0; 8],
        };
        assert!(!compare_reftest(&small, &large, None, Relation::Match).matches);
        assert!(compare_reftest(&small, &large, None, Relation::Mismatch).matches);
    }
}
