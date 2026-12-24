use rquickjs::{Ctx, Result, Value};

use super::{host_node_id, throw_dom, world_for_node, wrap_node};
use crate::documents::{ActivePointer, BlitzDocument};
use crate::dom::tree::{NodeId, is_connected};

pub(crate) fn install(ctx: &Ctx<'_>) -> Result<()> {
    let host = crate::js::bridge::object(ctx)?;
    crate::js::host_fn::register_host_fns!(
        host,
        host.ctx(),
        [
            ("__tbPointerRegister", 3, wrap_register),
            ("__tbPointerRemove", 2, wrap_remove),
            ("__tbPendingCapture", 2, wrap_pending_capture),
            ("__tbSetPendingCapture", 3, wrap_set_pending_capture),
            ("__tbSetHoverOverride", 2, wrap_set_hover_override),
        ],
    );
    Ok(())
}

fn with_document_of<T>(
    ctx: &Ctx<'_>,
    node: NodeId,
    update: impl FnOnce(&mut BlitzDocument) -> T,
) -> Result<Option<T>> {
    let world = world_for_node(ctx, node)?;
    let world = world.borrow();
    Ok(world
        .document_mut(node)
        .map(|mut parsed| update(&mut parsed.document)))
}

// https://w3c.github.io/pointerevents/#dfn-active-pointer
fn register<'js>(
    ctx: Ctx<'js>,
    document: Value<'js>,
    pointer_id: i32,
    buttons_down: bool,
) -> Result<()> {
    let Some(node) = host_node_id(&ctx, &document) else {
        return Ok(());
    };
    with_document_of(&ctx, node, |document| {
        document
            .side
            .pointers
            .entry(pointer_id)
            .or_insert(ActivePointer {
                buttons_down,
                pending_capture: None,
            })
            .buttons_down = buttons_down;
    })?;
    Ok(())
}

// https://w3c.github.io/pointerevents/#dfn-active-pointer
fn remove<'js>(ctx: Ctx<'js>, document: Value<'js>, pointer_id: i32) -> Result<()> {
    let Some(node) = host_node_id(&ctx, &document) else {
        return Ok(());
    };
    with_document_of(&ctx, node, |document| {
        document.side.pointers.remove(&pointer_id);
    })?;
    Ok(())
}

// https://w3c.github.io/pointerevents/#process-pending-pointer-capture
fn pending_capture<'js>(
    ctx: Ctx<'js>,
    document: Value<'js>,
    pointer_id: i32,
) -> Result<Value<'js>> {
    let Some(node) = host_node_id(&ctx, &document) else {
        return Ok(Value::new_null(ctx));
    };
    let target = with_document_of(&ctx, node, |document| {
        let target = document.side.pointers.get(&pointer_id)?.pending_capture?;
        if is_connected(&document.base, target) {
            return Some(target);
        }
        // https://w3c.github.io/pointerevents/#implicit-release-of-pointer-capture
        document.side.pointers.get_mut(&pointer_id)?.pending_capture = None;
        None
    })?
    .flatten();
    match target {
        Some(target) => wrap_node(
            &ctx,
            NodeId {
                document: node.document,
                node: target,
            },
        ),
        None => Ok(Value::new_null(ctx)),
    }
}

fn set_pending_capture<'js>(
    ctx: Ctx<'js>,
    document: Value<'js>,
    pointer_id: i32,
    target: Value<'js>,
) -> Result<()> {
    let Some(node) = host_node_id(&ctx, &document) else {
        return Ok(());
    };
    let target = host_node_id(&ctx, &target).map(|target| target.node);
    with_document_of(&ctx, node, |document| {
        if let Some(pointer) = document.side.pointers.get_mut(&pointer_id) {
            pointer.pending_capture = target;
        }
    })?;
    Ok(())
}

fn set_hover_override<'js>(ctx: Ctx<'js>, document: Value<'js>, target: Value<'js>) -> Result<()> {
    let Some(node) = host_node_id(&ctx, &document) else {
        return Ok(());
    };
    let target = host_node_id(&ctx, &target).map(|target| target.node);
    with_document_of(&ctx, node, |document| {
        document.base.set_hover_override(target);
    })?;
    Ok(())
}

// https://w3c.github.io/pointerevents/#dom-element-setpointercapture
pub(super) fn capture(ctx: &Ctx<'_>, element: NodeId, pointer_id: i32) -> Result<()> {
    let found = with_document_of(ctx, element, |document| {
        let connected = is_connected(&document.base, element.node);
        let pointer = document.side.pointers.get_mut(&pointer_id)?;
        if connected && pointer.buttons_down {
            pointer.pending_capture = Some(element.node);
        }
        Some(connected)
    })?
    .flatten();
    match found {
        // https://w3c.github.io/pointerevents/#setting-pointer-capture — a pointer of another document is active but not in this one
        None if world_for_node(ctx, element)?
            .borrow()
            .runtime
            .documents
            .borrow()
            .has_active_pointer(pointer_id) =>
        {
            Ok(())
        }
        None => Err(throw_dom(
            ctx,
            "NotFoundError",
            "no active pointer has this pointerId",
        )),
        Some(false) => Err(throw_dom(
            ctx,
            "InvalidStateError",
            "the element is not connected",
        )),
        Some(true) => Ok(()),
    }
}

// https://w3c.github.io/pointerevents/#dom-element-releasepointercapture
pub(super) fn release(ctx: &Ctx<'_>, element: NodeId, pointer_id: i32) -> Result<()> {
    let found = with_document_of(ctx, element, |document| {
        let pointer = document.side.pointers.get_mut(&pointer_id)?;
        if pointer.pending_capture == Some(element.node) {
            pointer.pending_capture = None;
        }
        Some(())
    })?
    .flatten();
    found.ok_or_else(|| throw_dom(ctx, "NotFoundError", "no active pointer has this pointerId"))
}

// https://w3c.github.io/pointerevents/#dom-element-haspointercapture
pub(super) fn has_capture(ctx: &Ctx<'_>, element: NodeId, pointer_id: i32) -> Result<bool> {
    let captured = with_document_of(ctx, element, |document| {
        document
            .side
            .pointers
            .get(&pointer_id)
            .is_some_and(|pointer| pointer.pending_capture == Some(element.node))
    })?;
    Ok(captured == Some(true))
}

crate::js::host_fn::host_fn!(wrap_register = register(ctx, document: Value<'js>, pointer_id: i32, buttons_down: bool) -> try ());
crate::js::host_fn::host_fn!(wrap_remove = remove(ctx, document: Value<'js>, pointer_id: i32) -> try ());
crate::js::host_fn::host_fn!(wrap_pending_capture = pending_capture(ctx, document: Value<'js>, pointer_id: i32) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_set_pending_capture = set_pending_capture(ctx, document: Value<'js>, pointer_id: i32, target: Value<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_set_hover_override = set_hover_override(ctx, document: Value<'js>, target: Value<'js>) -> try ());
