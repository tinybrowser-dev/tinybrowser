// https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-document — a window whose document was destroyed stays usable for the script that still holds one of its functions or nodes

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use rquickjs::class::{Trace, Tracer};
use rquickjs::{Class, Context, Ctx, Function, Object, Result};

use super::bindings::move_realm;
use super::bridge;
use super::world::{RealmHandles, World};

// https://dom.spec.whatwg.org/#garbage-collection — the realm owns this object, so the collector sees the values of its world and frees them together with the realm
#[derive(rquickjs::JsLifetime)]
#[rquickjs::class]
struct ClosedWindow {
    world: Weak<RefCell<World>>,
    _reachable: Rc<()>,
}

impl<'js> Trace<'js> for ClosedWindow {
    fn trace<'a>(&self, tracer: Tracer<'a, 'js>) {
        if let Some(world) = self.world.upgrade()
            && let Ok(world) = world.try_borrow_mut()
        {
            world.trace_script_values(tracer);
        }
    }
}

impl Drop for ClosedWindow {
    fn drop(&mut self) {
        if let Some(world) = self.world.upgrade() {
            let released = world
                .try_borrow_mut()
                .map(|mut world| world.take_script_values());
            drop(released);
        }
    }
}

// https://html.spec.whatwg.org/multipage/webappapis.html#realms-settings-objects-global-objects
pub(crate) fn close(context: &Context, windowless: &Rc<RefCell<World>>, handles: RealmHandles) {
    windowless.borrow_mut().handles = handles;
    move_realm(context, windowless);
    if context.with(|ctx| keep(&ctx, windowless)).is_err() {
        let released = windowless.borrow_mut().take_script_values();
        drop(released);
    }
}

fn keep(ctx: &Ctx<'_>, world: &Rc<RefCell<World>>) -> Result<()> {
    let prototype = Object::new(ctx.clone())?;
    prototype.set_prototype(None)?;
    let reachable = Rc::new(());
    world.borrow_mut().closed_window = Rc::downgrade(&reachable);
    let window = Class::instance_proto(
        ClosedWindow {
            world: Rc::downgrade(world),
            _reachable: reachable,
        },
        prototype,
    )?;
    let bridge = bridge::object(ctx)?;
    bridge.set("closedWindow", window)?;
    let replace: Function = bridge.get("__tbReplaceWindow")?;
    replace.call(())
}
