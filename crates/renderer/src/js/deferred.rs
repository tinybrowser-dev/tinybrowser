use std::cell::Cell;
use std::rc::Rc;

use rquickjs::class::{Trace, Tracer};
use rquickjs::{Atom, Ctx, Exception, Function, IntoAtom, Object, Persistent, Result};

use super::bindings::world;
use super::bridge;
use super::shims::CompressedScript;
use super::world::GlobalKind;

// https://tc39.es/proposal-defer-import-eval/ — a module evaluated when something first reads one of these names.
pub(crate) struct DeferredModule {
    pub(crate) script: &'static CompressedScript,
    pub(crate) globals: &'static [DeferredGlobal],
    pub(crate) members: &'static [DeferredMember],
    pub(crate) host: &'static [&'static str],
    pub(crate) exports: &'static [&'static str],
}

// https://webidl.spec.whatwg.org/#define-the-global-property-references
// https://webidl.spec.whatwg.org/#define-the-attributes
pub(crate) struct DeferredGlobal {
    pub(crate) name: &'static str,
    pub(crate) enumerable: bool,
    pub(crate) secure_context: bool,
    pub(crate) window_only: bool,
}

// https://webidl.spec.whatwg.org/#interface-prototype-object
pub(crate) struct DeferredMember {
    pub(crate) interface: &'static str,
    pub(crate) name: &'static str,
}

#[derive(Default)]
pub(crate) struct Definitions(Vec<Definition>);

impl<'js> Trace<'js> for Definitions {
    fn trace<'a>(&self, tracer: Tracer<'a, 'js>) {
        for definition in &self.0 {
            if let Definition::Function(function) = definition {
                function.trace(tracer);
            }
        }
    }
}

#[derive(Clone)]
enum Definition {
    Function(Persistent<Function<'static>>),
    Module {
        module: &'static DeferredModule,
        evaluated: Rc<Cell<bool>>,
    },
}

fn add(ctx: &Ctx<'_>, definition: Definition) -> Result<u32> {
    let world = world(ctx)?;
    let mut world = world.borrow_mut();
    let definitions = &mut world.handles.deferred.0;
    let key = u32::try_from(definitions.len())
        .map_err(|_| Exception::throw_internal(ctx, "too many deferred definitions"))?;
    definitions.push(definition);
    Ok(key)
}

pub(crate) fn define<'js>(
    ctx: &Ctx<'js>,
    object: &Object<'js>,
    name: &Atom<'js>,
    key: u32,
) -> Result<()> {
    let definition = world(ctx)?
        .borrow()
        .handles
        .deferred
        .0
        .get(key as usize)
        .cloned()
        .ok_or_else(|| Exception::throw_internal(ctx, "unknown deferred definition"))?;
    match definition {
        Definition::Function(function) => function
            .restore(ctx)?
            .call((object.clone(), name.to_js_string()?)),
        Definition::Module { module, evaluated } => {
            if evaluated.replace(true) {
                return Ok(());
            }
            let outcome = bridge::evaluate_compressed_shim(ctx, module.script);
            if outcome.is_err() {
                evaluated.set(false);
            }
            outcome
        }
    }
}

fn awaits_evaluation(ctx: &Ctx<'_>, host_name: &str) -> Result<bool> {
    let world = world(ctx)?;
    let world = world.borrow();
    Ok(world
        .handles
        .deferred
        .0
        .iter()
        .any(|definition| match definition {
            Definition::Module { module, evaluated } => {
                !evaluated.get() && module.host.contains(&host_name)
            }
            Definition::Function(_) => false,
        }))
}

pub(crate) fn evaluated_host_function<'js>(
    ctx: &Ctx<'js>,
    name: &str,
) -> Result<Option<Function<'js>>> {
    if awaits_evaluation(ctx, name)? {
        return Ok(None);
    }
    bridge::object(ctx)?.get(name)
}

pub(crate) fn install<'js>(ctx: &Ctx<'js>, bridge: &Object<'js>) -> Result<()> {
    crate::js::host_fn::register_host_fns!(bridge, ctx, [("defer", 4, wrap_defer)]);
    Ok(())
}

pub(crate) fn install_names<'js, N: IntoAtom<'js>>(
    object: &Object<'js>,
    names: impl IntoIterator<Item = N>,
    enumerable: bool,
    define: Function<'js>,
) -> Result<()> {
    let ctx = object.ctx();
    let key = add(ctx, Definition::Function(Persistent::save(ctx, define)))?;
    for name in names {
        object.defer_prop(name, key, enumerable)?;
    }
    Ok(())
}

fn defer<'js>(
    object: Object<'js>,
    names: Vec<rquickjs::String<'js>>,
    enumerable: bool,
    define: Function<'js>,
) -> Result<()> {
    install_names(&object, names, enumerable, define)
}

crate::js::host_fn::host_fn!(wrap_defer = defer(object: Object<'js>, names: Vec<rquickjs::String<'js>>, enumerable: bool, define: Function<'js>) -> try ());

pub(crate) fn install_module(ctx: &Ctx<'_>, module: &'static DeferredModule) -> Result<()> {
    let key = add(
        ctx,
        Definition::Module {
            module,
            evaluated: Rc::new(Cell::new(false)),
        },
    )?;
    let bridge = bridge::object(ctx)?;
    for name in module.host {
        bridge.defer_prop(*name, key, true)?;
    }
    let exports: Object = bridge.get("__tb_exports")?;
    for name in module.exports {
        exports.defer_prop(*name, key, true)?;
    }
    let globals = ctx.globals();
    let (secure_context, window) = {
        let world = world(ctx)?;
        let world = world.borrow();
        (
            world.is_secure_context(),
            world.kind == GlobalKind::Document,
        )
    };
    for global in module.globals {
        if (secure_context || !global.secure_context) && (window || !global.window_only) {
            globals.defer_prop(global.name, key, global.enumerable)?;
        }
    }
    for member in module.members {
        let interface: Object = globals.get(member.interface)?;
        let prototype: Object = interface.get("prototype")?;
        prototype.defer_prop(member.name, key, true)?;
    }
    Ok(())
}
