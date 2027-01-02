// https://w3c.github.io/resource-timing/#dfn-add-a-performanceresourcetiming-entry

use rquickjs::{Ctx, Function, Object, Result};

use super::world;
use crate::js::deferred::evaluated_host_function;

// https://w3c.github.io/resource-timing/#dfn-resource-timing-buffer-size-limit
const RESOURCE_TIMING_BUFFER_SIZE: usize = 250;

pub(crate) struct ResourceTiming {
    pub(crate) name: String,
    pub(crate) initiator_type: String,
    pub(crate) start_time: f64,
    pub(crate) end_time: f64,
    pub(crate) response_status: u16,
    pub(crate) encoded_body_size: u64,
    pub(crate) decoded_body_size: u64,
    pub(crate) tao_passed: bool,
}

// https://w3c.github.io/performance-timeline/#performance-entry-buffer-map — the entries of a window whose script has not read the timeline yet.
#[derive(Default)]
pub(crate) struct PendingTimings {
    load_event_end: Option<f64>,
    resources: Vec<ResourceTiming>,
    dropped: u32,
}

impl PendingTimings {
    // https://w3c.github.io/resource-timing/#dfn-add-a-performanceresourcetiming-entry
    pub(crate) fn add(&mut self, entry: ResourceTiming) {
        if self.resources.len() < RESOURCE_TIMING_BUFFER_SIZE {
            self.resources.push(entry);
        } else {
            self.dropped = self.dropped.saturating_add(1);
        }
    }

    // https://w3c.github.io/navigation-timing/#marking-navigation-timing
    pub(crate) fn end_load_event(&mut self, time: f64) {
        self.load_event_end = Some(time);
    }
}

fn call_with_resource(function: &Function<'_>, entry: ResourceTiming) -> Result<()> {
    let mut args = rquickjs::function::Args::new(function.ctx().clone(), 8);
    args.push_arg(entry.name)?;
    args.push_arg(entry.initiator_type)?;
    args.push_arg(entry.start_time)?;
    args.push_arg(entry.end_time)?;
    args.push_arg(entry.response_status)?;
    args.push_arg(entry.encoded_body_size)?;
    args.push_arg(entry.decoded_body_size)?;
    args.push_arg(entry.tao_passed)?;
    function.call_arg::<()>(args)
}

pub(crate) fn queue_resource_timing(ctx: &Ctx<'_>, entry: ResourceTiming) -> Result<()> {
    if let Some(queue) = evaluated_host_function(ctx, "__tbQueueResourceTiming")? {
        return call_with_resource(&queue, entry);
    }
    world(ctx)?.borrow_mut().handles.pending_timings.add(entry);
    Ok(())
}

// https://w3c.github.io/navigation-timing/#sec-PerformanceNavigationTiming
fn describe_navigation<'js>(ctx: &Ctx<'js>, bridge: &Object<'js>) -> Result<()> {
    let world = world(ctx)?;
    let world = world.borrow();
    bridge.set("__tbNavigationURL", world.doc().document_url.as_str())?;
    bridge.set("__tbNavigationType", world.doc().navigation_type.as_str())
}

// https://html.spec.whatwg.org/multipage/document-lifecycle.html#initialise-the-document-object — the document that takes over the window of the initial about:blank has its own navigation timing
pub(crate) fn replace_navigation_timing_entry(ctx: &Ctx<'_>) -> Result<()> {
    describe_navigation(ctx, &crate::js::bridge::object(ctx)?)?;
    match evaluated_host_function(ctx, "__tbReplaceNavigationTiming")? {
        Some(replace) => replace.call(()),
        None => Ok(()),
    }
}

// https://w3c.github.io/navigation-timing/#marking-navigation-timing
pub(crate) fn queue_navigation_timing_entry(ctx: &Ctx<'_>) -> Result<()> {
    let world = world(ctx)?;
    let load_event_end = world.borrow().hr_now();
    if let Some(queue) = evaluated_host_function(ctx, "__tbQueueNavigationTiming")? {
        return queue.call((load_event_end,));
    }
    world
        .borrow_mut()
        .handles
        .pending_timings
        .end_load_event(load_event_end);
    Ok(())
}

fn add_resource_timing<'js>(ctx: Ctx<'js>, entry: Object<'js>) -> Result<()> {
    let body_size = entry.get("bodySize")?;
    queue_resource_timing(
        &ctx,
        ResourceTiming {
            name: entry.get("name")?,
            initiator_type: entry.get("initiatorType")?,
            start_time: entry.get("startTime")?,
            end_time: entry.get("endTime")?,
            response_status: entry.get("responseStatus")?,
            encoded_body_size: body_size,
            decoded_body_size: body_size,
            tao_passed: entry.get("taoPassed")?,
        },
    )
}

fn take_pending_timings<'js>(
    ctx: Ctx<'js>,
    queue_navigation: Function<'js>,
    queue_resource: Function<'js>,
    report_dropped: Function<'js>,
) -> Result<()> {
    let pending = std::mem::take(&mut world(&ctx)?.borrow_mut().handles.pending_timings);
    if let Some(load_event_end) = pending.load_event_end {
        queue_navigation.call::<_, ()>((load_event_end,))?;
    }
    for entry in pending.resources {
        call_with_resource(&queue_resource, entry)?;
    }
    report_dropped.call((pending.dropped,))
}

crate::js::host_fn::host_fn!(wrap_add_resource_timing = add_resource_timing(ctx, entry: Object<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_take_pending_timings = take_pending_timings(ctx, queue_navigation: Function<'js>, queue_resource: Function<'js>, report_dropped: Function<'js>) -> try ());

pub(crate) fn install<'js>(ctx: &Ctx<'js>, bridge: &Object<'js>) -> Result<()> {
    crate::js::host_fn::register_host_fns!(
        bridge,
        ctx,
        [
            ("__tbAddResourceTiming", 1, wrap_add_resource_timing),
            ("__tbTakePendingTimings", 3, wrap_take_pending_timings),
        ]
    );
    let world = world(ctx)?;
    let world = world.borrow();
    // https://w3c.github.io/hr-time/#dfn-time-origin
    bridge.set(
        "__tbTimeOrigin",
        world.runtime.wall_millis() - world.hr_now(),
    )?;
    drop(world);
    describe_navigation(ctx, bridge)
}
