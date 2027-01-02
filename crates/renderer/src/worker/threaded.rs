// https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
// https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model

use std::sync::Arc;
use std::sync::mpsc::Receiver;

use super::{
    BusyGuard, CommandSender, CreatedWorker, InlineStart, QueuedCommand, WorkerDirectory,
    WorkerThreadState,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerHosting {
    #[cfg(not(target_family = "wasm"))]
    Threads,
    Cooperative,
}

impl WorkerHosting {
    #[cfg(not(target_family = "wasm"))]
    pub const PLATFORM: Self = Self::Threads;
    #[cfg(target_family = "wasm")]
    pub const PLATFORM: Self = Self::Cooperative;

    // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — the page's event loop runs a cooperative worker, so a command for the worker has to wake that loop.
    pub(super) const fn shares_the_page_event_loop(self) -> bool {
        matches!(self, Self::Cooperative)
    }

    // https://fetch.spec.whatwg.org/#synchronous-flag — cooperative hosting runs every worker on the one thread that also answers the host, so a synchronous network call would wait for the thread that must settle it.
    #[must_use]
    pub const fn allows_blocking_network(self) -> bool {
        #[cfg(target_family = "wasm")]
        {
            let _ = self;
            false
        }
        #[cfg(not(target_family = "wasm"))]
        {
            matches!(self, Self::Threads)
        }
    }
}

pub(super) fn spawn_hosted(
    directory: &Arc<WorkerDirectory>,
    created: CreatedWorker,
    commands_tx: CommandSender,
    received: Receiver<QueuedCommand>,
    state: WorkerThreadState,
    startup_guard: BusyGuard,
) {
    match directory.hosting() {
        // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
        #[cfg(not(target_family = "wasm"))]
        WorkerHosting::Threads => {
            native::spawn_thread(
                directory,
                created,
                commands_tx,
                received,
                state,
                startup_guard,
            );
        }
        // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model
        WorkerHosting::Cooperative => {
            directory.pending_inline().push_back(InlineStart {
                created,
                commands: received,
                commands_tx,
                state,
                startup_guard,
            });
        }
    }
}

#[cfg(not(target_family = "wasm"))]
mod native {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::Receiver;
    use std::time::{Duration, Instant};

    use service_workers::JobError;

    use crate::js::{FrameRuntime, SharedJsRuntime};
    use crate::protocol::DialRequest;

    use super::super::{
        BusyGuard, CommandSender, CreatedWorker, InitialScript, LoadedScript, PendingFetchGuard,
        QueuedCommand, Worker, WorkerCommand, WorkerDirectory, WorkerId, WorkerThreadState,
        encode_deadline, finish_dialed_script, finish_worker_thread, prepare_worker_script,
        report_service_worker_script_loaded, report_worker_load_failure, signal_worker_started,
        signal_worker_stopped,
    };

    // https://html.spec.whatwg.org/multipage/workers.html#run-a-worker
    struct RunningRealm<'a> {
        directory: &'a WorkerDirectory,
        worker: WorkerId,
    }

    impl<'a> RunningRealm<'a> {
        fn start(directory: &'a WorkerDirectory, created: &CreatedWorker) -> Self {
            signal_worker_started(directory, created);
            Self {
                directory,
                worker: created.id,
            }
        }
    }

    impl Drop for RunningRealm<'_> {
        fn drop(&mut self) {
            signal_worker_stopped(self.directory, self.worker);
        }
    }

    struct EndRendererOnPanic(Arc<dyn crate::protocol::BrowserServices>);

    impl Drop for EndRendererOnPanic {
        fn drop(&mut self) {
            if std::thread::panicking() {
                self.0.end_renderer();
            }
        }
    }

    pub(super) fn spawn_thread(
        directory: &Arc<WorkerDirectory>,
        created: CreatedWorker,
        commands_tx: CommandSender,
        received: Receiver<QueuedCommand>,
        state: WorkerThreadState,
        startup_guard: BusyGuard,
    ) {
        let dir = Arc::clone(directory);
        let closed = Arc::clone(&state.closed);
        let failure = created.clone();
        let spawned = std::thread::Builder::new()
            .name(format!("tinybrowser-worker-{}", created.id.get()))
            .spawn(move || {
                rt::contain_panics_on_this_thread();
                let _renderer = EndRendererOnPanic(Arc::clone(&dir.runtime.services));
                run_worker(
                    &created,
                    &dir,
                    commands_tx,
                    &received,
                    &state,
                    startup_guard,
                );
            });
        if spawned.is_err() {
            // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
            closed.store(true, Ordering::Release);
            directory.report_spawn_failure(&failure);
        }
    }

    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    fn await_script_dial(
        created: &CreatedWorker,
        runtime: &FrameRuntime,
        dial: DialRequest,
        commands_tx: &CommandSender,
        commands: &Receiver<QueuedCommand>,
        state: &WorkerThreadState,
        startup_guard: BusyGuard,
    ) -> Option<(
        Result<LoadedScript, JobError>,
        Vec<WorkerCommand>,
        BusyGuard,
    )> {
        if state.terminate.load(Ordering::Acquire) {
            return None;
        }
        let _pending = PendingFetchGuard::acquire(&state.pending_fetches);
        let tx = commands_tx.clone();
        let cancel = runtime.services.start_dial(
            dial,
            Box::new(move |outcome| {
                let _ = tx.send(WorkerCommand::ScriptLoaded {
                    outcome: outcome.ok().map(Box::new),
                });
            }),
        );
        drop(startup_guard);
        let deadline = Instant::now() + Duration::from_secs(30);
        let mut deferred = Vec::new();
        loop {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                cancel();
                return Some((
                    Err(JobError::Type),
                    deferred,
                    BusyGuard::acquire(&state.active, &state.wake),
                ));
            }
            match commands.recv_timeout(remaining) {
                Ok(QueuedCommand {
                    command: WorkerCommand::Terminate,
                    ..
                })
                | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    cancel();
                    return None;
                }
                Ok(QueuedCommand {
                    command: WorkerCommand::ScriptLoaded { outcome },
                    guard,
                }) => {
                    let loaded = finish_dialed_script(created, outcome.map(|outcome| *outcome));
                    return Some((loaded, deferred, guard));
                }
                Ok(QueuedCommand { command, .. }) => deferred.push(command),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    cancel();
                    return Some((
                        Err(JobError::Type),
                        deferred,
                        BusyGuard::acquire(&state.active, &state.wake),
                    ));
                }
            }
        }
    }

    fn drain_until_idle(worker: &mut Worker, terminate: &Arc<AtomicBool>) -> bool {
        let mut ran = false;
        while !terminate.load(Ordering::Acquire) {
            if !worker.drain_step() {
                break;
            }
            ran = true;
        }
        ran
    }

    fn run_worker(
        created: &CreatedWorker,
        directory: &Arc<WorkerDirectory>,
        commands_tx: CommandSender,
        commands: &Receiver<QueuedCommand>,
        state: &WorkerThreadState,
        startup_guard: BusyGuard,
    ) {
        let js_runtime = SharedJsRuntime::new(directory.time_zone());
        let runtime = directory.thread_runtime(js_runtime.handle());
        let service_worker = created
            .service_worker
            .as_ref()
            .map(|service_worker| service_worker.worker);
        let (loaded, deferred, startup_guard) = match prepare_worker_script(created) {
            InitialScript::Ready(loaded) => (loaded, Vec::new(), startup_guard),
            InitialScript::Dial(dial) => {
                let Some(result) = await_script_dial(
                    created,
                    &runtime,
                    *dial,
                    &commands_tx,
                    commands,
                    state,
                    startup_guard,
                ) else {
                    finish_worker_thread(directory, state, service_worker);
                    return;
                };
                result
            }
        };
        if state.terminate.load(Ordering::Acquire) {
            finish_worker_thread(directory, state, service_worker);
            return;
        }
        let started = loaded.and_then(|loaded| {
            Worker::from_loaded(created, loaded, &runtime, &js_runtime, commands_tx, state)
                .map_err(|()| JobError::Type)
        });
        let mut worker = match started {
            Ok(worker) => worker,
            Err(error) => {
                if !report_service_worker_script_loaded(created, &runtime, Err(error)) {
                    report_worker_load_failure(created, &runtime);
                }
                finish_worker_thread(directory, state, service_worker);
                return;
            }
        };
        let realm = created
            .service_worker
            .is_none()
            .then(|| RunningRealm::start(directory, created));
        let epoch = runtime.common.animation_epoch;
        // https://html.spec.whatwg.org/multipage/workers.html#dom-worker
        drain_until_idle(&mut worker, &state.terminate);
        if created.service_worker.is_some() {
            // https://w3c.github.io/ServiceWorker/#update-algorithm — step 8 — a script that fails to evaluate never reaches the install event.
            let running = !worker.is_closed() && !state.terminate.load(Ordering::Acquire);
            report_service_worker_script_loaded(
                created,
                &runtime,
                running.then_some(()).ok_or(JobError::Type),
            );
        }
        worker.settle_waiters();
        for command in deferred {
            if worker.is_closed() || state.terminate.load(Ordering::Acquire) {
                break;
            }
            worker.apply_command(command);
            drain_until_idle(&mut worker, &state.terminate);
            worker.settle_waiters();
        }
        if worker.is_closed() || state.terminate.load(Ordering::Acquire) {
            drop(realm);
            finish_worker_thread(directory, state, service_worker);
            return;
        }
        let next_deadline = worker.timers.next_deadline();
        state
            .next_deadline_nanos
            .store(encode_deadline(next_deadline, epoch), Ordering::Release);
        drop(startup_guard);
        run_worker_loop(&mut worker, &runtime, commands, state, next_deadline, epoch);
        drop(realm);
        finish_worker_thread(
            directory,
            state,
            created
                .service_worker
                .as_ref()
                .map(|service_worker| service_worker.worker),
        );
    }

    fn run_worker_loop(
        worker: &mut Worker,
        runtime: &FrameRuntime,
        commands: &Receiver<QueuedCommand>,
        state: &WorkerThreadState,
        mut next_deadline: Option<Instant>,
        epoch: Instant,
    ) {
        loop {
            let received = if !runtime.common.clock.is_manual()
                && let Some(deadline) = next_deadline
            {
                let wait = deadline.saturating_duration_since(runtime.common.now());
                match commands.recv_timeout(wait) {
                    Ok(queued) => Ok(queued),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        let _guard = BusyGuard::acquire(&state.active, &state.wake);
                        drain_until_idle(worker, &state.terminate);
                        worker.settle_waiters();
                        if worker.is_closed() || state.terminate.load(Ordering::Acquire) {
                            return;
                        }
                        next_deadline = worker.timers.next_deadline();
                        state
                            .next_deadline_nanos
                            .store(encode_deadline(next_deadline, epoch), Ordering::Release);
                        continue;
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                }
            } else {
                commands.recv().map_err(|_| ())
            };
            let Ok(QueuedCommand {
                command,
                guard: _guard,
            }) = received
            else {
                return;
            };
            if matches!(command, WorkerCommand::Terminate) {
                return;
            }
            worker.apply_command(command);
            drain_until_idle(worker, &state.terminate);
            worker.settle_waiters();
            if worker.is_closed() || state.terminate.load(Ordering::Acquire) {
                return;
            }
            next_deadline = worker.timers.next_deadline();
            state
                .next_deadline_nanos
                .store(encode_deadline(next_deadline, epoch), Ordering::Release);
        }
    }
}
