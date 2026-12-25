use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;

use crate::dom::tree::NodeId;
use rquickjs::function::{Args, Params};
use rquickjs::{Array, Ctx, Exception, FromJs, Function, Object, Persistent, Result, Value};

use crate::protocol::ExecutionTarget;

use super::bindings::custom_elements::collect;
use super::bindings::{host, host_node_id, world};
use super::world::RealmRegistry;

struct Reaction {
    element: Persistent<Object<'static>>,
    callback: Persistent<Function<'static>>,
    arguments: Persistent<Array<'static>>,
    owner: ExecutionTarget,
}

#[derive(Default)]
pub(crate) struct CustomElementReactions {
    stack: Vec<Vec<NodeId>>,
    element_reactions: HashMap<NodeId, VecDeque<Reaction>>,
    backup: Vec<NodeId>,
    backup_scheduled: bool,
}

impl CustomElementReactions {
    pub(crate) fn forget_owner(&mut self, owner: ExecutionTarget) {
        self.element_reactions.retain(|_, reactions| {
            reactions.retain(|reaction| reaction.owner != owner);
            !reactions.is_empty()
        });
    }

    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn is_queueing(&self) -> bool {
        !self.stack.is_empty()
    }

    fn next(&mut self, element: NodeId) -> Option<Reaction> {
        let reactions = self.element_reactions.get_mut(&element)?;
        let reaction = reactions.pop_front();
        if reactions.is_empty() {
            self.element_reactions.remove(&element);
        }
        reaction
    }

    // https://dom.spec.whatwg.org/#concept-node-adopt
    pub(crate) fn rekey(&mut self, from: NodeId, to: NodeId) {
        let Some(reactions) = self.element_reactions.remove(&from) else {
            return;
        };
        self.element_reactions.insert(to, reactions);
        for queue in self.stack.iter_mut().chain([&mut self.backup]) {
            for element in queue.iter_mut().filter(|element| **element == from) {
                *element = to;
            }
        }
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub(crate) fn collect_roots(&self, out: &mut Vec<NodeId>) {
        out.extend(self.element_reactions.keys().copied());
        for queue in &self.stack {
            out.extend(queue.iter().copied());
        }
        out.extend(self.backup.iter().copied());
    }
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#cereactions
#[inline(never)]
pub(crate) fn enter(ctx: &Ctx<'_>) -> Result<()> {
    push(ctx)
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#cereactions
#[inline(never)]
pub(crate) fn finish<'js>(ctx: &Ctx<'js>, result: Result<Value<'js>>) -> Result<Value<'js>> {
    let exception = result
        .as_ref()
        .err()
        .filter(|error| error.is_exception())
        .map(|_| ctx.catch());
    let delivery = pop(ctx);
    if result.is_err() {
        if let Err(error) = delivery {
            host::report_callback_error(ctx, &error);
        }
        return match exception {
            Some(exception) => Err(ctx.throw(exception)),
            None => result,
        };
    }
    delivery?;
    result
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#cereactions
pub(crate) fn scoped(ctx: &Ctx<'_>, operation: impl FnOnce() -> Result<()>) -> Result<()> {
    enter(ctx)?;
    let result = operation().map(|()| Value::new_undefined(ctx.clone()));
    finish(ctx, result).map(drop)
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#custom-element-reactions
pub(crate) fn flush(ctx: &Ctx<'_>) -> Result<()> {
    push(ctx)?;
    pop(ctx)
}

pub(crate) fn any_defined(ctx: &Ctx<'_>) -> Result<bool> {
    let registry = world(ctx)?.borrow().registry();
    let active = registry.borrow().custom_elements.is_active();
    Ok(active)
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#cereactions — changes made inside an outer reaction belong to its queue; the parser's changes have no queue, so the new one takes them.
fn push(ctx: &Ctx<'_>) -> Result<()> {
    let registry = world(ctx)?.borrow().registry();
    let nested = !registry.borrow().reactions.stack.is_empty();
    if nested {
        collect(ctx)?;
    }
    registry.borrow_mut().reactions.stack.push(Vec::new());
    if nested {
        return Ok(());
    }
    let collection = collect(ctx);
    if collection.is_err() {
        registry.borrow_mut().reactions.stack.pop();
    }
    collection
}

fn pop(ctx: &Ctx<'_>) -> Result<()> {
    let collection = collect(ctx);
    let registry = world(ctx)?.borrow().registry();
    let queue =
        registry.borrow_mut().reactions.stack.pop().ok_or_else(|| {
            Exception::throw_internal(ctx, "custom element reaction stack is empty")
        })?;
    let exception = collection
        .as_ref()
        .err()
        .filter(|error| error.is_exception())
        .map(|_| ctx.catch());
    invoke(ctx, &registry, queue);
    if let Some(exception) = exception {
        return Err(ctx.throw(exception));
    }
    collection
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#invoke-custom-element-reactions
fn invoke(ctx: &Ctx<'_>, registry: &Rc<RefCell<RealmRegistry>>, queue: Vec<NodeId>) {
    for element in queue {
        loop {
            let reaction = {
                let mut registry = registry.borrow_mut();
                let element = registry.live_node_id(element);
                registry.reactions.next(element)
            };
            let Some(reaction) = reaction else { break };
            let result: Result<()> = (|| {
                let home = reaction.callback.clone().restore(ctx)?.realm()?;
                let callback = reaction.callback.restore(&home)?;
                let element = reaction.element.restore(&home)?;
                let arguments = reaction.arguments.restore(&home)?;
                let mut call = Args::new(home.clone(), arguments.len());
                call.this(element)?;
                for argument in arguments.iter::<Value>() {
                    call.push_arg(argument?)?;
                }
                if let Err(error) = callback.call_arg::<()>(call) {
                    host::report_callback_error(&home, &error);
                }
                Ok(())
            })();
            if let Err(error) = result {
                host::report_callback_error(ctx, &error);
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Bridge {
    Enqueue,
    Push,
    Pop,
    DeliverBackup,
    Drop,
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#enqueue-a-custom-element-callback-reaction
fn enqueue(params: &Params<'_, '_>) -> Result<()> {
    let ctx = params.ctx();
    host::require_arguments(params, 3)?;
    let element = params
        .arg(0)
        .ok_or_else(|| Exception::throw_type(ctx, "missing reaction element"))?;
    let id = host_node_id(ctx, &element)
        .ok_or_else(|| Exception::throw_type(ctx, "reaction element is not a node"))?;
    let element = Object::from_js(ctx, element)?;
    let callback = Function::from_js(
        ctx,
        params
            .arg(1)
            .ok_or_else(|| Exception::throw_type(ctx, "missing reaction callback"))?,
    )?;
    let arguments = Array::from_js(
        ctx,
        params
            .arg(2)
            .ok_or_else(|| Exception::throw_type(ctx, "missing reaction arguments"))?,
    )?;
    // https://html.spec.whatwg.org/multipage/webappapis.html#realms-settings-objects-global-objects — a reaction lives as long as the window whose function it calls.
    let owner = world(&callback.realm()?)?.borrow().target();
    let world = world(ctx)?;
    let (registry, microtask) = {
        let world = world.borrow();
        (
            world.registry(),
            world.handles.pristine_queue_microtask.clone(),
        )
    };
    let schedule = {
        let mut registry = registry.borrow_mut();
        let reactions = &mut registry.reactions;
        reactions
            .element_reactions
            .entry(id)
            .or_default()
            .push_back(Reaction {
                element: Persistent::save(ctx, element),
                callback: Persistent::save(ctx, callback),
                arguments: Persistent::save(ctx, arguments),
                owner,
            });
        if let Some(queue) = reactions.stack.last_mut() {
            queue.push(id);
            false
        } else {
            reactions.backup.push(id);
            let schedule = !reactions.backup_scheduled;
            reactions.backup_scheduled = true;
            schedule
        }
    };
    if schedule {
        let result = (|| {
            let microtask = microtask
                .ok_or_else(|| {
                    Exception::throw_internal(ctx, "custom element microtask scheduler is missing")
                })?
                .restore(ctx)?;
            let deliver = Function::new_native(
                ctx.clone(),
                host::HostCall::new(dispatch, host::Operation::new(3)),
            )?;
            microtask.call::<_, ()>((deliver,))
        })();
        if result.is_err() {
            registry.borrow_mut().reactions.backup_scheduled = false;
        }
        result?;
    }
    Ok(())
}

fn dispatch<'js>(operation: host::Operation, params: &Params<'_, 'js>) -> Result<Value<'js>> {
    let operation = match operation.index() {
        0 => Bridge::Enqueue,
        1 => Bridge::Push,
        2 => Bridge::Pop,
        3 => Bridge::DeliverBackup,
        4 => Bridge::Drop,
        _ => {
            return Err(Exception::throw_internal(
                params.ctx(),
                "unknown custom element bridge operation",
            ));
        }
    };
    operation.call(params)
}

impl Bridge {
    fn call<'js>(self, params: &Params<'_, 'js>) -> Result<Value<'js>> {
        let ctx = params.ctx();
        match self {
            Self::Push => push(ctx)?,
            Self::Pop => pop(ctx)?,
            Self::Drop => {
                let element = params
                    .arg(0)
                    .and_then(|element| host_node_id(ctx, &element))
                    .ok_or_else(|| Exception::throw_type(ctx, "reaction element is not a node"))?;
                world(ctx)?
                    .borrow()
                    .registry()
                    .borrow_mut()
                    .reactions
                    .element_reactions
                    .remove(&element);
            }
            Self::DeliverBackup => {
                let registry = world(ctx)?.borrow().registry();
                loop {
                    let queue = std::mem::take(&mut registry.borrow_mut().reactions.backup);
                    if queue.is_empty() {
                        break;
                    }
                    invoke(ctx, &registry, queue);
                }
                registry.borrow_mut().reactions.backup_scheduled = false;
            }
            Self::Enqueue => enqueue(params)?,
        }
        Ok(Value::new_undefined(ctx.clone()))
    }
}

pub(crate) fn install(ctx: &Ctx<'_>) -> Result<()> {
    for (name, operation) in [
        ("__tbEnqueueCustomReaction", 0),
        ("__tbPushCustomReactions", 1),
        ("__tbPopCustomReactions", 2),
        ("__tbDropCustomReactions", 4),
    ] {
        super::bridge::object(ctx)?.set(
            name,
            Function::new_native(
                ctx.clone(),
                host::HostCall::new(dispatch, host::Operation::new(operation)),
            )?,
        )?;
    }
    Ok(())
}
