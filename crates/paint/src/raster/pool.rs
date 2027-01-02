use std::collections::HashMap;
use std::sync::Arc;

use vello_cpu::Pixmap;

use crate::raster::damage::{BinnedScene, PixelRect};
use crate::raster::vello::VelloWorker;
use crate::scene::Scene;

pub(crate) struct BandTask {
    pub(crate) dirty_rect: PixelRect,
    pub(crate) render_rect: PixelRect,
}

pub(crate) struct BandResult {
    pub(crate) dirty_rect: PixelRect,
    pub(crate) render_rect: PixelRect,
    pub(crate) pixels: Vec<u8>,
}

pub(crate) struct SharedFrame {
    pub(crate) scene: Arc<Scene>,
    pub(crate) binned: Arc<BinnedScene>,
    pub(crate) images: HashMap<u64, Arc<Pixmap>>,
    pub(crate) omit_background: bool,
}

#[cfg(not(target_arch = "wasm32"))]
mod native {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
    use std::sync::{Arc, Condvar, Mutex, OnceLock};

    use super::{BandResult, BandTask, SharedFrame};
    use crate::raster::vello::VelloWorker;

    const MAX_EXTRA_WORKERS: usize = 5;

    struct Round {
        frame: Arc<SharedFrame>,
        tasks: Vec<BandTask>,
        next_task: AtomicUsize,
        results: Mutex<Vec<Option<BandResult>>>,
        failed: AtomicBool,
    }

    enum PoolState {
        Idle {
            round_id: u64,
        },
        Working {
            round_id: u64,
            round: Arc<Round>,
            wanted: usize,
        },
    }

    struct Shared {
        state: Mutex<PoolState>,
        wake: Condvar,
        done: Condvar,
        running: AtomicUsize,
    }

    struct GlobalPool {
        shared: Arc<Shared>,
        workers: usize,
        dispatch_lock: Mutex<()>,
    }

    static POOL: OnceLock<GlobalPool> = OnceLock::new();

    fn pool() -> &'static GlobalPool {
        POOL.get_or_init(|| {
            let total = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
            let extra = total.saturating_sub(1).min(MAX_EXTRA_WORKERS);
            let shared = Arc::new(Shared {
                state: Mutex::new(PoolState::Idle { round_id: 0 }),
                wake: Condvar::new(),
                done: Condvar::new(),
                running: AtomicUsize::new(0),
            });
            let mut spawned = 0usize;
            for worker_id in 1..=extra {
                let shared_clone = shared.clone();
                if std::thread::Builder::new()
                    .name(format!("tb-raster-{worker_id}"))
                    .spawn(move || worker_loop(&shared_clone, worker_id))
                    .is_ok()
                {
                    spawned += 1;
                }
            }
            GlobalPool {
                shared,
                workers: spawned,
                dispatch_lock: Mutex::new(()),
            }
        })
    }

    fn worker_loop(shared: &Shared, worker_id: usize) {
        rt::contain_panics_on_this_thread();
        let mut worker = VelloWorker::new();
        let mut last_round = 0u64;
        loop {
            let round = {
                let mut state = shared.state.lock().expect("raster pool state lock");
                loop {
                    if let PoolState::Working {
                        round_id,
                        round,
                        wanted,
                    } = &*state
                        && *round_id != last_round
                    {
                        last_round = *round_id;
                        if worker_id <= *wanted {
                            break round.clone();
                        }
                    }
                    state = shared.wake.wait(state).expect("raster pool wake condvar");
                }
            };
            if !finishes(|| run_round(&round, &mut worker)) {
                round.failed.store(true, Ordering::Release);
                worker = VelloWorker::new();
            }
            if shared.running.fetch_sub(1, Ordering::AcqRel) == 1 {
                let _guard = shared.state.lock().expect("raster pool done lock");
                shared.done.notify_all();
            }
        }
    }

    #[expect(
        clippy::disallowed_methods,
        reason = "every renderer shares this pool: the round must end for all of its threads before the panic goes on in the renderer that owns it"
    )]
    fn finishes(share: impl FnOnce()) -> bool {
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(share)).is_ok()
    }

    fn run_round(round: &Round, worker: &mut VelloWorker) {
        loop {
            let idx = round.next_task.fetch_add(1, Ordering::Relaxed);
            let Some(task) = round.tasks.get(idx) else {
                break;
            };
            let pixels = worker
                .render_region(
                    &round.frame.scene,
                    Some(&round.frame.binned),
                    Some(&round.frame.images),
                    task.render_rect,
                    round.frame.omit_background,
                )
                .to_vec();
            let mut results = round.results.lock().expect("raster results lock");
            results[idx] = Some(BandResult {
                dirty_rect: task.dirty_rect,
                render_rect: task.render_rect,
                pixels,
            });
        }
    }

    pub(crate) fn thread_count() -> usize {
        pool().workers + 1
    }

    pub(crate) fn run_bands(
        caller: &mut VelloWorker,
        frame: Arc<SharedFrame>,
        tasks: Vec<BandTask>,
    ) -> Vec<BandResult> {
        let p = pool();
        let task_count = tasks.len();
        if task_count <= 1 || p.workers == 0 {
            return run_sequential(caller, &frame, tasks);
        }
        let Ok(dispatch_guard) = p.dispatch_lock.try_lock() else {
            return run_sequential(caller, &frame, tasks);
        };
        let wanted = (task_count - 1).min(p.workers);
        let round = Arc::new(Round {
            frame,
            tasks,
            next_task: AtomicUsize::new(0),
            results: Mutex::new((0..task_count).map(|_| None).collect()),
            failed: AtomicBool::new(false),
        });
        {
            let mut state = p.shared.state.lock().expect("raster dispatch state lock");
            let next_id = match *state {
                PoolState::Idle { round_id } | PoolState::Working { round_id, .. } => {
                    round_id.wrapping_add(1)
                }
            };
            p.shared.running.store(wanted, Ordering::Release);
            *state = PoolState::Working {
                round_id: next_id,
                round: round.clone(),
                wanted,
            };
        }
        p.shared.wake.notify_all();
        let finished = finishes(|| run_round(&round, caller));
        {
            let mut state = p.shared.state.lock().expect("raster join lock");
            while p.shared.running.load(Ordering::Acquire) > 0 {
                state = p.shared.done.wait(state).expect("raster done condvar");
            }
            if let PoolState::Working { round_id, .. } = *state {
                *state = PoolState::Idle { round_id };
            }
        }
        drop(dispatch_guard);
        assert!(
            finished && !round.failed.load(Ordering::Acquire),
            "a raster thread panicked while it painted this page"
        );
        let mut guard = round.results.lock().expect("raster take results");
        guard.drain(..).flatten().collect()
    }

    fn run_sequential(
        caller: &mut VelloWorker,
        frame: &SharedFrame,
        tasks: Vec<BandTask>,
    ) -> Vec<BandResult> {
        tasks
            .into_iter()
            .map(|task| {
                let pixels = caller
                    .render_region(
                        &frame.scene,
                        Some(&frame.binned),
                        Some(&frame.images),
                        task.render_rect,
                        frame.omit_background,
                    )
                    .to_vec();
                BandResult {
                    dirty_rect: task.dirty_rect,
                    render_rect: task.render_rect,
                    pixels,
                }
            })
            .collect()
    }
}

#[cfg(target_arch = "wasm32")]
mod wasm {
    use std::sync::Arc;

    use super::{BandResult, BandTask, SharedFrame};
    use crate::raster::vello::VelloWorker;

    pub(crate) fn thread_count() -> usize {
        1
    }

    pub(crate) fn run_bands(
        caller: &mut VelloWorker,
        frame: Arc<SharedFrame>,
        tasks: Vec<BandTask>,
    ) -> Vec<BandResult> {
        tasks
            .into_iter()
            .map(|task| {
                let pixels = caller
                    .render_region(
                        &frame.scene,
                        Some(&frame.binned),
                        Some(&frame.images),
                        task.render_rect,
                        frame.omit_background,
                    )
                    .to_vec();
                BandResult {
                    dirty_rect: task.dirty_rect,
                    render_rect: task.render_rect,
                    pixels,
                }
            })
            .collect()
    }
}

pub(crate) fn thread_count() -> usize {
    #[cfg(not(target_arch = "wasm32"))]
    {
        native::thread_count()
    }
    #[cfg(target_arch = "wasm32")]
    {
        wasm::thread_count()
    }
}

pub(crate) fn run_bands(
    caller: &mut VelloWorker,
    frame: Arc<SharedFrame>,
    tasks: Vec<BandTask>,
) -> Vec<BandResult> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        native::run_bands(caller, frame, tasks)
    }
    #[cfg(target_arch = "wasm32")]
    {
        wasm::run_bands(caller, frame, tasks)
    }
}
