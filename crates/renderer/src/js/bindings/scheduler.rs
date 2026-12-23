// https://wicg.github.io/scheduling-apis/#sec-processing-model

use rquickjs::{Ctx, Exception, Object, Result, Value};

use super::world;
use crate::js::js_number;
use crate::scheduler::{EffectivePriority, SchedulerTaskId};

fn priority(ctx: &Ctx<'_>, rank: u8) -> Result<EffectivePriority> {
    EffectivePriority::new(rank)
        .ok_or_else(|| Exception::throw_internal(ctx, "unknown scheduler task priority"))
}

fn task(ctx: &Ctx<'_>, id: f64) -> Result<SchedulerTaskId> {
    crate::js::bridge::enforce_range_u64(id)
        .map(SchedulerTaskId)
        .ok_or_else(|| Exception::throw_internal(ctx, "invalid scheduler task"))
}

// https://wicg.github.io/scheduling-apis/#queue-a-scheduler-task
fn queue(ctx: Ctx<'_>, rank: u8) -> Result<f64> {
    let priority = priority(&ctx, rank)?;
    let id = world(&ctx)?.borrow().queue_scheduler_task(priority);
    Ok(js_number(id.0))
}

// https://wicg.github.io/scheduling-apis/#tasksignal-priority-change-algorithms
fn prioritize(ctx: Ctx<'_>, id: f64, rank: u8) -> Result<()> {
    let (id, priority) = (task(&ctx, id)?, priority(&ctx, rank)?);
    world(&ctx)?
        .borrow()
        .prioritize_scheduler_task(id, priority);
    Ok(())
}

// https://wicg.github.io/scheduling-apis/#scheduler-task-queue-remove
fn remove(ctx: Ctx<'_>, id: f64) -> Result<()> {
    let id = task(&ctx, id)?;
    world(&ctx)?
        .borrow()
        .runtime
        .scheduler_tasks
        .borrow_mut()
        .remove(id);
    Ok(())
}

// https://wicg.github.io/scheduling-apis/#set-the-continuation-state-value
fn set_job_state<'js>(ctx: Ctx<'js>, state: Value<'js>) {
    ctx.set_job_state(state);
}

// https://wicg.github.io/scheduling-apis/#get-the-continuation-state-value
fn job_state(ctx: Ctx<'_>) -> Value<'_> {
    ctx.job_state()
}

crate::js::host_fn::host_fn!(wrap_queue = queue(ctx, rank: u8) -> try f64);
crate::js::host_fn::host_fn!(wrap_prioritize = prioritize(ctx, id: f64, rank: u8) -> try ());
crate::js::host_fn::host_fn!(wrap_remove = remove(ctx, id: f64) -> try ());
crate::js::host_fn::host_fn!(wrap_set_job_state = set_job_state(ctx, state: Value<'js>) -> ());
crate::js::host_fn::host_fn!(wrap_job_state = job_state(ctx) -> Value<'js>);

pub(crate) fn install<'js>(ctx: &Ctx<'js>, bridge: &Object<'js>) -> Result<()> {
    crate::js::host_fn::register_host_fns!(
        bridge,
        ctx,
        [
            ("__tbQueueSchedulerTask", 1, wrap_queue),
            ("__tbPrioritizeSchedulerTask", 2, wrap_prioritize),
            ("__tbRemoveSchedulerTask", 1, wrap_remove),
            ("__tbSetJobState", 1, wrap_set_job_state),
            ("__tbJobState", 0, wrap_job_state),
        ]
    );
    Ok(())
}
