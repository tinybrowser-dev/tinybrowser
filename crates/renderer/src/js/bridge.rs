use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

use rquickjs::{
    CompiledScript, Context, Ctx, Exception, Function, Object, Persistent, Result, Runtime, Value,
    context::EvalOptions, object::Accessor, prelude::Func,
};

use super::World;
use super::bindings::{RealmWorld, world};

pub(crate) fn prepare(runtime: &Runtime, world: &Rc<RefCell<World>>) -> Result<()> {
    let registry = world.borrow().registry();
    if registry.borrow().private_slots.is_none() {
        let context = Context::full(runtime)?;
        let factory = context.with(|ctx| {
            let factory: Function = ctx.eval(include_str!("scripts/private_state.js"))?;
            Ok::<_, rquickjs::Error>(Persistent::save(&ctx, factory))
        })?;
        registry.borrow_mut().private_slots = Some(super::world::PrivateSlots {
            factory,
            realms: std::collections::HashSet::new(),
        });
    }
    Ok(())
}

pub(crate) fn install(ctx: &Ctx<'_>, world: &Rc<RefCell<World>>) -> Result<()> {
    let bridge = Object::new(ctx.clone())?;
    bridge.set_prototype(None)?;
    let registry = world.borrow().registry();
    let saved_slots = registry
        .borrow()
        .private_slots
        .as_ref()
        .map(|slots| slots.factory.clone());
    let slots = saved_slots
        .ok_or_else(|| Exception::throw_internal(ctx, "private slot service is not initialized"))?
        .restore(ctx)?;
    bridge.set("slots", slots)?;
    let reflect: Object = ctx.globals().get("Reflect")?;
    bridge.set("apply", reflect.get::<_, Function>("apply")?)?;
    let json: Object = ctx.globals().get("JSON")?;
    bridge.set("stringify", json.get::<_, Function>("stringify")?)?;
    let function: Object = ctx.globals().get("Function")?;
    bridge.set("__tb_function", function)?;
    let table = Object::new(ctx.clone())?;
    table.set_prototype(None)?;
    bridge.set("__tb_handles", table)?;
    crate::js::host_fn::register_host_fns!(
        bridge,
        ctx,
        [
            ("evaluatePage", 1, wrap_evaluate_page),
            ("__tbClassId", 1, wrap_class_id),
        ]
    );
    let isolated_world = RealmWorld::of(ctx);
    bridge.set(
        "__tb_mint",
        Func::from(move || {
            let handle = mint_handle();
            match isolated_world.upgrade() {
                Some(world) => world.borrow().scoped_handle(handle),
                None => handle,
            }
        }),
    )?;
    let secure_context = world.borrow().is_secure_context();
    bridge.set("__tbSecureContext", secure_context)?;
    let cross_origin_isolated = world.borrow().is_cross_origin_isolated();
    bridge.set("__tbCrossOriginIsolated", cross_origin_isolated)?;
    // https://w3c.github.io/hr-time/#dfn-current-high-resolution-time
    crate::js::host_fn::register_host_fns!(
        bridge,
        ctx,
        [("__tbPerformanceNow", 0, wrap_performance_now)]
    );
    // https://w3c.github.io/hr-time/#dfn-time-origin
    crate::js::host_fn::register_host_fns!(bridge, ctx, [("__tbWallNow", 0, wrap_wall_now)]);
    // https://cookiestore.spec.whatwg.org/#dom-cookiestore-get
    let opaque_origin = matches!(world.borrow().doc().origin, url::Origin::Opaque(_));
    bridge.set("__tbOpaqueOrigin", opaque_origin)?;
    super::deferred::install(ctx, &bridge)?;
    // https://w3c.github.io/hr-time/#the-performance-attribute — QuickJS defines its own `performance`.
    ctx.globals().remove("performance")?;
    super::bindings::install_timings(ctx, &bridge)?;
    super::bindings::install_scheduler(ctx, &bridge)?;
    let exports = Object::new(ctx.clone())?;
    exports.set_prototype(None)?;
    bridge.set("__tb_exports", exports)?;
    for shim in super::shims::CORE {
        evaluate_with_host(ctx, &bridge, shim)?;
    }
    if let Some(slots) = &mut registry.borrow_mut().private_slots {
        slots.realms.insert(ctx.as_raw().as_ptr() as usize);
    }
    world.borrow_mut().handles.bridge = Some(Persistent::save(ctx, bridge));
    // https://html.spec.whatwg.org/multipage/webappapis.html#dom-issecurecontext
    ctx.globals().prop(
        "isSecureContext",
        Accessor::new_get(move || secure_context)
            .enumerable()
            .configurable(),
    )?;
    // https://html.spec.whatwg.org/multipage/webappapis.html#dom-crossoriginisolated
    ctx.globals().prop(
        "crossOriginIsolated",
        Accessor::new_get(move || cross_origin_isolated)
            .enumerable()
            .configurable(),
    )?;
    Ok(())
}

static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);

// https://w3c.github.io/hr-time/#dom-performance-now
fn performance_now(ctx: Ctx<'_>) -> f64 {
    world(&ctx).map_or(0.0, |world| world.borrow().hr_now())
}

crate::js::host_fn::host_fn!(wrap_performance_now = performance_now(ctx) -> f64);

// https://w3c.github.io/hr-time/#dfn-time-origin
fn wall_now(ctx: Ctx<'_>) -> f64 {
    world(&ctx).map_or(0.0, |world| world.borrow().runtime.wall_millis())
}

crate::js::host_fn::host_fn!(wrap_wall_now = wall_now(ctx) -> f64);

// https://tc39.es/ecma262/#sec-object-internal-methods-and-internal-slots
fn class_id(value: Value<'_>) -> Option<u32> {
    value.class_id()
}

crate::js::host_fn::host_fn!(wrap_class_id = class_id(value: Value<'_>) -> Option<u32>);

pub(crate) fn mint_handle() -> String {
    let id = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
    format!("h{id}")
}

pub(crate) fn release(ctx: &Ctx<'_>, world: &Rc<RefCell<World>>) {
    let registry = world.borrow().registry();
    let mut registry = registry.borrow_mut();
    if let Some(slots) = &mut registry.private_slots {
        slots.realms.remove(&(ctx.as_raw().as_ptr() as usize));
        if slots.realms.is_empty() {
            registry.private_slots = None;
        }
    }
}

pub(crate) fn object<'js>(ctx: &Ctx<'js>) -> Result<Object<'js>> {
    world(ctx)?
        .borrow()
        .handles
        .bridge
        .clone()
        .ok_or_else(|| Exception::throw_internal(ctx, "realm bridge is not initialized"))?
        .restore(ctx)
}

// https://webidl.spec.whatwg.org/#abstract-opdef-converttoint
#[must_use]
pub(crate) fn enforce_range_u32(value: f64) -> Option<u32> {
    let value = enforce_range(value, 4_294_967_295.0)?;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the guard admits exactly the integers 0..=u32::MAX"
    )]
    Some(value as u32)
}

// https://webidl.spec.whatwg.org/#abstract-opdef-converttoint
#[must_use]
pub(crate) fn enforce_range_u64(value: f64) -> Option<u64> {
    let value = enforce_range(value, U64_MAX_EXACT)?;
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the guard admits exactly the integers 0..=u64::MAX"
    )]
    Some(value as u64)
}

const U64_MAX_EXACT: f64 = 1.844_674_407_370_955e19;

fn enforce_range(value: f64, max: f64) -> Option<f64> {
    if !value.is_finite() {
        return None;
    }
    let value = value.trunc();
    (value >= 0.0 && value <= max).then_some(value)
}

// https://tc39.es/ecma262/#sec-number.max_safe_integer
#[must_use]
pub(crate) fn js_number(id: u64) -> f64 {
    const MAX_EXACT: u64 = (1 << 53) - 1;

    if id > MAX_EXACT {
        return f64::NAN;
    }
    #[expect(
        clippy::cast_precision_loss,
        reason = "the guard admits only the integers a f64 holds exactly"
    )]
    let number = id as f64;
    number
}

#[must_use]
pub(crate) fn frame_id(value: f64) -> Option<crate::protocol::FrameId> {
    enforce_range_u64(value).map(crate::protocol::FrameId::new)
}

pub(crate) fn evaluate_shim(ctx: &Ctx<'_>, shim: &CompiledScript) -> Result<()> {
    evaluate_with_host(ctx, &object(ctx)?, shim)
}

pub(crate) fn evaluate_compressed_shim(
    ctx: &Ctx<'_>,
    shim: &super::shims::CompressedScript,
) -> Result<()> {
    evaluate_shim(ctx, &shim.decompress(ctx)?)
}

pub(super) fn evaluate_bundle(ctx: &Ctx<'_>, bundle: &super::shims::Bundle) -> Result<()> {
    let host = object(ctx)?;
    for script in bundle.scripts {
        evaluate_with_host(ctx, &host, script)?;
    }
    for module in bundle.deferred {
        super::deferred::install_module(ctx, module)?;
    }
    Ok(())
}

fn evaluate_with_host<'js>(
    ctx: &Ctx<'js>,
    host: &Object<'js>,
    shim: &CompiledScript,
) -> Result<()> {
    let exports: Object = host.get("__tb_exports")?;
    let initializer: Function = ctx.eval_compiled(shim)?;
    initializer.call((host.clone(), exports))
}

pub(crate) const ENGINE_FILENAME: &str = env!("TINYBROWSER_ENGINE_FILENAME");

pub(crate) fn is_engine_script(filename: &str) -> bool {
    filename
        .strip_prefix(ENGINE_FILENAME)
        .is_some_and(|module| module.is_empty() || module.starts_with('/'))
}

pub(crate) fn evaluate_page(ctx: Ctx<'_>, source: String) -> Result<Value<'_>> {
    let mut options = EvalOptions::default();
    options.strict = false;
    ctx.eval_with_options(source, options)
}

crate::js::host_fn::host_fn!(wrap_evaluate_page = evaluate_page(ctx, source: String) -> try Value<'js>);
