use super::{handler_target, throw_dom, world, world_for_node, wrap_node};

use std::cell::RefCell;

use std::rc::Rc;

use crate::dom::tree::NodeId;

use rquickjs::{Ctx, Exception, Object, Persistent, Result, Value};

use crate::js::world::World;

use crate::messaging::{Delivery, MAX_FRAMES, PAYLOAD_VERSION, Shared};
use crate::protocol::TargetOrigin;

use crate::protocol::FrameId;

pub(crate) fn install_messaging(ctx: &Ctx<'_>) -> Result<()> {
    let globals = crate::js::bridge::object(ctx)?;
    let world = world(ctx)?;
    let frame = world.borrow().frame();
    globals.set(
        "__tb_frameId",
        frame.map(|frame| crate::js::js_number(frame.get())),
    )?;
    if let Some(tab) = world.borrow().runtime.tab.get() {
        globals.set("__tb_tabId", crate::js::js_number(tab.get()))?;
    }
    globals.set(
        "__tb_maxFrames",
        crate::js::js_number(u64::try_from(MAX_FRAMES).unwrap_or(u64::MAX)),
    )?;

    crate::js::host_fn::register_host_fns!(
        globals,
        globals.ctx(),
        [
            ("__tbPostWindowMessage", 4, wrap_post_window_message),
            ("__tbValidateTargetOrigin", 1, wrap_validate_target_origin),
            ("__tbPortNew", 0, wrap_port_new),
            ("__tbPortPost", 3, wrap_port_post),
            ("__tbPortStart", 1, wrap_port_start),
            ("__tbPortClose", 1, wrap_port_close),
            ("__tbPortDetach", 1, wrap_port_detach),
            ("__tbPortAdopt", 1, wrap_port_adopt),
            ("__tbPortPeer", 1, wrap_port_peer),
        ],
    );
    install_frame_functions(&globals)?;
    crate::js::host_fn::register_host_fns!(
        globals,
        globals.ctx(),
        [
            ("__tbRegisterSharedBuffer", 1, wrap_register_shared_buffer),
            ("__tbCreateSharedBuffer", 4, wrap_create_shared_buffer),
            (
                "__tbBeginSharedSerialization",
                0,
                wrap_begin_shared_serialization
            ),
            (
                "__tbFinishSharedSerialization",
                0,
                wrap_finish_shared_serialization
            ),
            (
                "__tbAbortSharedSerialization",
                0,
                wrap_abort_shared_serialization
            ),
            ("__tbClearSharedBuffers", 0, wrap_clear_shared_buffers),
        ],
    );
    Ok(())
}

fn install_frame_functions(globals: &Object<'_>) -> Result<()> {
    crate::js::host_fn::register_host_fns!(
        globals,
        globals.ctx(),
        [
            ("__tbFrameParent", 1, wrap_frame_parent),
            ("__tbFrameTop", 1, wrap_frame_top),
            ("__tbFrameChildCount", 1, wrap_frame_child_count),
            ("__tbFrameChild", 2, wrap_frame_child),
            ("__tbFrameGlobal", 1, wrap_frame_global),
            ("__tbFrameDocument", 1, wrap_frame_document),
            ("__tbFrameRegistered", 1, wrap_frame_registered),
            ("__tbFrameName", 1, wrap_frame_name),
            ("__tbFrameSameOrigin", 1, wrap_frame_same_origin),
            ("__tbFrameLocation", 1, wrap_frame_location),
            ("__tbFrameSetLocation", 2, wrap_frame_set_location),
            ("__tbSetFrameName", 2, wrap_set_frame_name),
            ("__tbBroadcastChannelId", 0, wrap_broadcast_channel_id),
            ("__tbBroadcastPost", 3, wrap_broadcast_post),
            ("__tbIsOutOfBoundsView", 1, wrap_is_out_of_bounds_view),
            ("__tbCloseFrame", 1, wrap_close_frame),
            ("__tbFrameAwaitingReplay", 1, wrap_frame_awaiting_replay),
            (
                "__tbFrameAddEventListener",
                3,
                wrap_frame_add_event_listener
            ),
            (
                "__tbFrameRemoveEventListener",
                3,
                wrap_frame_remove_event_listener
            ),
            ("__tbFrameDispatchEvent", 2, wrap_frame_dispatch_event),
            ("__tbFrameElement", 0, wrap_frame_element),
            ("__tbFrameViewportSize", 1, wrap_frame_viewport_size),
            ("__tbFrameViewportScroll", 1, wrap_frame_viewport_scroll),
            ("__tbFrameScrollViewport", 4, wrap_frame_scroll_viewport),
        ],
    );
    Ok(())
}

// https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializeinternal
fn register_shared_buffer(ctx: Ctx<'_>, value: Value<'_>) -> Result<Option<u64>> {
    let Some(lease) = rquickjs::SharedBufferLease::new(&ctx, &value) else {
        return Ok(None);
    };
    let world = world(&ctx)?;
    Ok(world.borrow().register_shared_buffer(lease))
}

fn begin_shared_serialization(ctx: Ctx<'_>) {
    if let Ok(world) = world(&ctx) {
        world.borrow().begin_shared_serialization();
    }
}

fn finish_shared_serialization(ctx: Ctx<'_>) {
    if let Ok(world) = world(&ctx) {
        world.borrow().finish_shared_serialization();
    }
}

fn abort_shared_serialization(ctx: Ctx<'_>) {
    if let Ok(world) = world(&ctx) {
        world.borrow().abort_shared_serialization();
    }
}

fn clear_shared_buffers(ctx: Ctx<'_>) {
    if let Ok(world) = world(&ctx) {
        world.borrow().clear_completed_shared_buffers();
    }
}

fn create_shared_buffer(
    ctx: Ctx<'_>,
    index: u64,
    byte_length: u64,
    max_byte_length: u64,
    local: bool,
) -> Result<Option<rquickjs::ArrayBuffer<'_>>> {
    let world = world(&ctx)?;
    let lease = {
        let world = world.borrow();
        if local {
            world.completed_shared_buffer(index)
        } else {
            world.message_shared_buffer(index)
        }
    };
    let Some(lease) = lease else {
        return Ok(None);
    };
    let invalid = || Exception::throw_range(&ctx, "invalid SharedArrayBuffer length");
    let byte_length = usize::try_from(byte_length).map_err(|_| invalid())?;
    let max_byte_length = if max_byte_length == 0 {
        None
    } else {
        Some(usize::try_from(max_byte_length).map_err(|_| invalid())?)
    };
    if byte_length > lease.len()
        || max_byte_length.is_some_and(|max| max < byte_length || max > lease.len())
    {
        return Err(invalid());
    }
    lease
        .to_array_buffer_with(&ctx, byte_length, max_byte_length)
        .map(Some)
}

// https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializeinternal
fn is_out_of_bounds_view(value: rquickjs::Value<'_>) -> bool {
    rquickjs::is_out_of_bounds_view(&value)
}

// https://html.spec.whatwg.org/multipage/browsers.html#crossoriginproperties-(-o-
// https://html.spec.whatwg.org/multipage/window-object.html#dom-window-close
fn close_frame(ctx: Ctx<'_>, frame: f64) {
    let Some(frame) = protocol_id(frame) else {
        return;
    };
    let Ok(world) = world(&ctx) else {
        return;
    };
    let Some(caller) = world.borrow().frame() else {
        return;
    };
    let frame = FrameId::new(frame);
    {
        let shared = world.borrow().shared();
        if shared.lock().tree.opener(frame) != Some(caller) {
            return;
        }
    }
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#unload
    world.borrow().close_auxiliary(frame);
}

// https://html.spec.whatwg.org/multipage/window-object.html#the-windowproxy-exotic-object
// https://dom.spec.whatwg.org/#interface-eventtarget
fn frame_event_target(ctx: &Ctx<'_>, frame: u64) -> Result<Rc<RefCell<World>>> {
    let current = world(ctx)?;
    let Some(target) = current.borrow().frame_world(FrameId::new(frame)) else {
        return Err(Exception::throw_type(ctx, "incompatible receiver"));
    };
    let same_origin = target.borrow().same_origin_domain_with(&current.borrow());
    if !same_origin {
        return Err(Exception::throw_type(ctx, "incompatible receiver"));
    }
    Ok(target)
}

// https://html.spec.whatwg.org/multipage/window-object.html#windowproxy-set
fn frame_awaiting_replay(ctx: Ctx<'_>, frame: f64) -> Result<bool> {
    let Some(frame) = protocol_id(frame) else {
        return Ok(false);
    };
    let current = world(&ctx)?;
    Ok(current
        .borrow()
        .frame_world(FrameId::new(frame))
        .is_some_and(|target| target.borrow().needs_proxy_sets_replay()))
}

// https://dom.spec.whatwg.org/#dom-eventtarget-addeventlistener
fn frame_add_event_listener<'js>(
    ctx: Ctx<'js>,
    frame: f64,
    typ: Value<'js>,
    callback: Value<'js>,
    options: rquickjs::function::Opt<Value<'js>>,
) -> Result<()> {
    let Some(frame) = protocol_id(frame) else {
        return Err(Exception::throw_type(&ctx, "incompatible receiver"));
    };
    let target = frame_event_target(&ctx, frame)?;
    crate::js::events::add_listener_in(
        &ctx,
        &target,
        crate::js::world::EventTargetKey::Window,
        typ,
        callback,
        options.0,
    )
}

// https://dom.spec.whatwg.org/#dom-eventtarget-removeeventlistener
fn frame_remove_event_listener<'js>(
    ctx: Ctx<'js>,
    frame: f64,
    typ: Value<'js>,
    callback: Value<'js>,
    options: rquickjs::function::Opt<Value<'js>>,
) -> Result<()> {
    let Some(frame) = protocol_id(frame) else {
        return Err(Exception::throw_type(&ctx, "incompatible receiver"));
    };
    let target = frame_event_target(&ctx, frame)?;
    crate::js::events::remove_listener_in(
        &ctx,
        &target,
        crate::js::world::EventTargetKey::Window,
        typ,
        callback,
        options.0,
    )
}

// https://dom.spec.whatwg.org/#dom-eventtarget-dispatchevent
fn frame_dispatch_event<'js>(
    ctx: Ctx<'js>,
    frame: f64,
    event: rquickjs::Class<'js, crate::js::events::JsEvent>,
) -> Result<bool> {
    let Some(frame) = protocol_id(frame) else {
        return Err(Exception::throw_type(&ctx, "incompatible receiver"));
    };
    let target = frame_event_target(&ctx, frame)?;
    crate::js::events::dispatch_event_for_window(&ctx, &target, &event)
}

fn broadcast_channel_id(ctx: Ctx<'_>) -> Result<f64> {
    let world = world(&ctx)?;
    let world = world.borrow();
    let next = world.runtime.next_broadcast_id();
    Ok(crate::js::js_number(next))
}

// https://html.spec.whatwg.org/multipage/web-messaging.html#dom-broadcastchannel-postmessage
fn broadcast_post(ctx: Ctx<'_>, name: String, payload: String, channel: u64) {
    let Ok(world) = world(&ctx) else {
        return;
    };
    let world = world.borrow();
    if world.worker_id().is_none() && !world.is_attached() {
        return;
    }
    let message = world.take_serialized_message(payload, Vec::new());
    match world.storage_origin() {
        Some(origin) => {
            world
                .runtime
                .services
                .broadcast_post(&origin, &name, &message.data, channel);
        }
        None => {
            world
                .runtime
                .push_worker_request_waking(crate::worker::WorkerRequest::BroadcastPost {
                    origin: world.doc().origin.clone(),
                    name,
                    message,
                    channel,
                });
        }
    }
}

// https://html.spec.whatwg.org/multipage/web-messaging.html#window-post-message-steps
fn validate_target_origin(ctx: Ctx<'_>, target_origin: String) -> Result<()> {
    let origin = world(&ctx)?.borrow().doc().origin.clone();
    TargetOrigin::parse(&target_origin, Some(&origin))
        .map(|_| ())
        .ok_or_else(|| throw_dom(&ctx, "SyntaxError", "Invalid target origin"))
}

// https://html.spec.whatwg.org/multipage/web-messaging.html#window-post-message-steps
fn post_window_message(
    ctx: Ctx<'_>,
    target: f64,
    target_origin: String,
    payload: String,
    ports: Vec<f64>,
) -> Result<()> {
    let Some(target) = protocol_id(target) else {
        return Ok(());
    };
    let Some(ports) = protocol_ids(ports) else {
        return Ok(());
    };
    if !payload.starts_with(PAYLOAD_VERSION) {
        return Ok(());
    }
    let world = world(&ctx)?;
    let message = world.borrow().take_serialized_message(payload, ports);
    let (source, origin, origin_identity, shared) = {
        let world = world.borrow();
        let Some(source) = world.frame() else {
            return Ok(());
        };
        (
            source,
            world.origin_string(),
            world.doc().origin.clone(),
            world.shared(),
        )
    };
    // https://html.spec.whatwg.org/multipage/web-messaging.html#transfer-receiving-steps
    if !shared
        .lock()
        .ports
        .all_in_transit_from(&message.ports, source.into())
    {
        return Ok(());
    }
    // https://html.spec.whatwg.org/multipage/web-messaging.html#window-post-message-steps
    let Some(target_origin) = TargetOrigin::parse(&target_origin, Some(&origin_identity)) else {
        shared.lock().forget_endpoints(&message.ports);
        return Ok(());
    };
    // https://html.spec.whatwg.org/multipage/webappapis.html#queue-a-global-task
    let Some(document) = shared.lock().document_id(FrameId::new(target)) else {
        shared.lock().forget_endpoints(&message.ports);
        return Ok(());
    };
    shared.lock().deliveries.push(Delivery::WindowMessage {
        target: FrameId::new(target),
        document,
        source,
        origin,
        target_origin,
        message,
    });
    Ok(())
}

// https://html.spec.whatwg.org/multipage/web-messaging.html#transfer-receiving-steps
pub(super) fn accept_worker_transfer(
    ctx: &Ctx<'_>,
    payload: &str,
    ports: Vec<f64>,
) -> Option<Vec<u64>> {
    if !payload.starts_with(PAYLOAD_VERSION) {
        return None;
    }
    let ports = protocol_ids(ports)?;
    let world = world(ctx).ok()?;
    let (frame, shared) = {
        let world = world.borrow();
        (world.target(), world.shared())
    };
    shared
        .lock()
        .ports
        .all_in_transit_from(&ports, frame)
        .then_some(ports)
}

fn port_new(ctx: Ctx<'_>) -> Result<Vec<f64>> {
    let world = world(&ctx)?;
    let (frame, shared) = {
        let world = world.borrow();
        (world.target(), world.shared())
    };
    let (first, second) = shared.lock().ports.new_pair(frame);
    Ok(vec![
        crate::js::js_number(first),
        crate::js::js_number(second),
    ])
}

fn port_post(ctx: Ctx<'_>, endpoint: f64, payload: String, ports: Vec<f64>) -> Result<()> {
    let Some(endpoint) = protocol_id(endpoint) else {
        return Ok(());
    };
    let Some(ports) = protocol_ids(ports) else {
        return Ok(());
    };
    if !payload.starts_with(PAYLOAD_VERSION) {
        return Ok(());
    }
    let world = world(&ctx)?;
    if !endpoint_owned(&world, endpoint) {
        return Ok(());
    }
    let (frame, shared, message) = {
        let world = world.borrow();
        (
            world.target(),
            world.shared(),
            world.take_serialized_message(payload, ports),
        )
    };
    let woke = {
        // https://html.spec.whatwg.org/multipage/web-messaging.html#message-port-post-message-steps
        let mut shared = shared.lock();
        if !shared.ports.all_in_transit_from(&message.ports, frame) {
            return Ok(());
        }
        let Shared {
            ports: table,
            deliveries,
            ..
        } = &mut *shared;
        let before = deliveries.len();
        table.post(endpoint, message, deliveries);
        deliveries.len() > before
    };
    if woke {
        world.borrow().runtime.wake.notify_one();
    }
    Ok(())
}

fn port_start(ctx: Ctx<'_>, endpoint: f64) -> Result<()> {
    let Some(endpoint) = protocol_id(endpoint) else {
        return Ok(());
    };
    let world = world(&ctx)?;
    if !endpoint_owned(&world, endpoint) {
        return Ok(());
    }
    let shared = world.borrow().shared();
    let woke = {
        let mut shared = shared.lock();
        let Shared {
            ports: table,
            deliveries,
            ..
        } = &mut *shared;
        let before = deliveries.len();
        table.start(endpoint, deliveries);
        deliveries.len() > before
    };
    if woke {
        world.borrow().runtime.wake.notify_one();
    }
    Ok(())
}

fn port_close(ctx: Ctx<'_>, endpoint: f64) -> Result<()> {
    let Some(endpoint) = protocol_id(endpoint) else {
        return Ok(());
    };
    let world = world(&ctx)?;
    if !endpoint_owned(&world, endpoint) {
        return Ok(());
    }
    let shared = world.borrow().shared();
    let woke = {
        let mut shared = shared.lock();
        let Shared {
            ports: table,
            deliveries,
            ..
        } = &mut *shared;
        let before = deliveries.len();
        table.close(endpoint, deliveries);
        deliveries.len() > before
    };
    if woke {
        world.borrow().runtime.wake.notify_one();
    }
    Ok(())
}

fn port_detach(ctx: Ctx<'_>, endpoint: f64) -> Result<bool> {
    let Some(endpoint) = protocol_id(endpoint) else {
        return Ok(false);
    };
    let world = world(&ctx)?;
    let (frame, shared) = {
        let world = world.borrow();
        (world.target(), world.shared())
    };
    Ok(shared.lock().ports.detach(endpoint, frame))
}

fn port_adopt(ctx: Ctx<'_>, endpoint: f64) -> Result<Option<bool>> {
    let Some(endpoint) = protocol_id(endpoint) else {
        return Ok(None);
    };
    let world = world(&ctx)?;
    let (frame, shared) = {
        let world = world.borrow();
        (world.target(), world.shared())
    };
    Ok(shared.lock().ports.adopt(endpoint, frame))
}

fn port_peer(ctx: Ctx<'_>, endpoint: f64) -> Result<Option<f64>> {
    let Some(endpoint) = protocol_id(endpoint) else {
        return Ok(None);
    };
    let world = world(&ctx)?;
    if !endpoint_owned(&world, endpoint) {
        return Ok(None);
    }
    let shared = world.borrow().shared();
    let Some(peer) = shared.lock().ports.peer(endpoint) else {
        return Ok(None);
    };
    Ok(Some(crate::js::js_number(peer)))
}

fn frame_parent(ctx: Ctx<'_>, frame: f64) -> Result<Option<f64>> {
    let Some(frame) = protocol_id(frame) else {
        return Ok(None);
    };
    let world = world(&ctx)?;
    let shared = world.borrow().shared();
    let Some(parent) = shared.lock().tree.parent(FrameId::new(frame)) else {
        return Ok(None);
    };
    Ok(Some(crate::js::js_number(parent.get())))
}

fn frame_top(ctx: Ctx<'_>, frame: f64) -> Result<Option<f64>> {
    let Some(frame) = protocol_id(frame) else {
        return Ok(None);
    };
    let mut frame = FrameId::new(frame);
    let world = world(&ctx)?;
    let shared = world.borrow().shared();
    let shared = shared.lock();
    while let Some(parent) = shared.tree.parent(frame) {
        frame = parent;
    }
    Ok(Some(crate::js::js_number(frame.get())))
}

fn frame_child_count(ctx: Ctx<'_>, frame: f64) -> Result<f64> {
    let Some(frame) = protocol_id(frame) else {
        return Ok(0.0);
    };
    let world = world(&ctx)?;
    let shared = world.borrow().shared();
    let count = shared.lock().tree.children(FrameId::new(frame)).len();
    Ok(crate::js::js_number(
        u64::try_from(count).unwrap_or(u64::MAX),
    ))
}

fn frame_child(ctx: Ctx<'_>, frame: f64, index: f64) -> Result<Option<f64>> {
    let Some(frame) = protocol_id(frame) else {
        return Ok(None);
    };
    let Some(index) = protocol_id(index).and_then(|index| usize::try_from(index).ok()) else {
        return Ok(None);
    };
    let world = world(&ctx)?;
    let shared = world.borrow().shared();
    let Some(child) = shared
        .lock()
        .tree
        .children(FrameId::new(frame))
        .get(index)
        .copied()
    else {
        return Ok(None);
    };
    Ok(Some(crate::js::js_number(child.get())))
}

// https://html.spec.whatwg.org/multipage/window-object.html#windowproxy-get
fn frame_world_with_origin(
    ctx: &Ctx<'_>,
    frame: u64,
) -> Result<Option<(Rc<RefCell<World>>, bool)>> {
    let current = world(ctx)?;
    let Some(target) = current.borrow().frame_world(FrameId::new(frame)) else {
        return Ok(None);
    };
    // https://html.spec.whatwg.org/multipage/browsers.html#same-origin-domain
    let same_origin = target.borrow().same_origin_domain_with(&current.borrow());
    Ok(Some((target, same_origin)))
}

// https://html.spec.whatwg.org/multipage/window-object.html#windowproxy-get
fn frame_global(ctx: Ctx<'_>, frame: f64) -> Result<Option<Object<'_>>> {
    let Some(frame) = protocol_id(frame) else {
        return Ok(None);
    };
    let frame = FrameId::new(frame);
    let current = world(&ctx)?;
    if current.borrow().frame() == Some(frame) {
        return Ok(Some(ctx.globals()));
    }
    let Some((target, same_origin)) = frame_world_with_origin(&ctx, frame.get())? else {
        return Ok(None);
    };
    if !same_origin {
        return Ok(None);
    }
    let Some(window) = target.borrow().window_object() else {
        return Ok(None);
    };
    Ok(Some(window.restore(&ctx)?))
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#dom-iframe-contentdocument
pub(crate) fn frame_document(ctx: Ctx<'_>, frame: f64) -> Result<Value<'_>> {
    let Some(frame) = protocol_id(frame) else {
        return Ok(Value::new_null(ctx));
    };
    let Some((target, same_origin)) = frame_world_with_origin(&ctx, frame)? else {
        return Ok(Value::new_null(ctx));
    };
    let root = target.borrow().main_document_root();
    if !same_origin {
        return Err(throw_dom(
            &ctx,
            "SecurityError",
            "Blocked a frame from accessing a cross-origin frame.",
        ));
    }
    match root {
        Some(root) => wrap_node(&ctx, root),
        None => Ok(Value::new_null(ctx)),
    }
}

// https://html.spec.whatwg.org/multipage/browsers.html#same-origin
fn same_origin_with(ctx: &Ctx<'_>, frame: FrameId) -> Result<bool> {
    match frame_world_with_origin(ctx, frame.get())? {
        Some((_, same_origin)) => Ok(same_origin),
        None => frame_same_origin(ctx.clone(), crate::js::js_number(frame.get())),
    }
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-frameelement
fn frame_element(ctx: Ctx<'_>) -> Result<Value<'_>> {
    let world = world(&ctx)?;
    let Some(frame) = world.borrow().frame() else {
        return Ok(Value::new_null(ctx));
    };
    let shared = world.borrow().shared();
    let (container, parent) = {
        let shared = shared.lock();
        (shared.tree.container(frame), shared.tree.parent(frame))
    };
    let Some(container) = container else {
        return Ok(Value::new_null(ctx));
    };
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-frameelement
    if let Some(parent) = parent
        && !super::messaging::same_origin_with(&ctx, parent)?
    {
        return Err(throw_dom(
            &ctx,
            "SecurityError",
            "Blocked a frame from accessing a cross-origin frame.",
        ));
    }
    wrap_node(&ctx, container)
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-name
fn frame_name(ctx: Ctx<'_>, frame: f64) -> Result<String> {
    let Some(frame) = protocol_id(frame) else {
        return Ok(String::new());
    };
    let world = world(&ctx)?;
    let shared = world.borrow().shared();
    Ok(shared.lock().tree.name(FrameId::new(frame)).to_owned())
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-name
// https://html.spec.whatwg.org/multipage/document-sequences.html#the-rules-for-choosing-a-navigable
fn set_frame_name(ctx: Ctx<'_>, frame: f64, name: String) -> Result<()> {
    let Some(frame) = protocol_id(frame) else {
        return Ok(());
    };
    let world = world(&ctx)?;
    let frame = FrameId::new(frame);
    let (services, changed) = {
        let world = world.borrow();
        let services = world.runtime.services.clone();
        let shared_world = world.shared();
        let mut shared = shared_world.lock();
        let changed = shared.tree.name(frame) != name;
        shared.tree.set_name(frame, name.clone());
        (services, changed)
    };
    if changed && frame == FrameId::MAIN {
        services.set_window_name(crate::protocol::NameChange::Assigned(
            crate::protocol::ContextName::parse(&name),
        ));
    }
    Ok(())
}

// https://html.spec.whatwg.org/multipage/window-object.html#windowproxy-set
fn frame_registered(ctx: Ctx<'_>, frame: f64) -> Result<bool> {
    let Some(frame) = protocol_id(frame) else {
        return Ok(false);
    };
    let world = world(&ctx)?;
    let shared = world.borrow().shared();
    Ok(shared.lock().tree.contains(FrameId::new(frame)))
}

// https://html.spec.whatwg.org/multipage/window-object.html#windowproxy-get
fn same_origin_frame(ctx: &Ctx<'_>, frame: f64) -> Result<Option<Rc<RefCell<World>>>> {
    let Some(frame) = protocol_id(frame) else {
        return Ok(None);
    };
    Ok(frame_world_with_origin(ctx, frame)?
        .and_then(|(target, same_origin)| if same_origin { Some(target) } else { None }))
}

// https://html.spec.whatwg.org/multipage/window-object.html#windowproxy-get
fn frame_same_origin(ctx: Ctx<'_>, frame: f64) -> Result<bool> {
    Ok(same_origin_frame(&ctx, frame)?.is_some())
}

// https://drafts.csswg.org/cssom-view/#the-visualviewport-interface
fn frame_viewport_size(ctx: Ctx<'_>, frame: f64) -> Vec<f64> {
    let Ok(Some(target)) = same_origin_frame(&ctx, frame) else {
        return vec![0.0, 0.0];
    };
    let viewport = target.borrow().win().viewport.get();
    vec![f64::from(viewport.width), f64::from(viewport.height)]
}

// https://drafts.csswg.org/cssom-view/#dom-visualviewport-pageleft
fn frame_viewport_scroll(ctx: Ctx<'_>, frame: f64) -> Vec<f64> {
    let Ok(Some(target)) = same_origin_frame(&ctx, frame) else {
        return vec![0.0, 0.0];
    };
    let world = target.borrow();
    let Some(document) = world.main_document_id() else {
        return vec![0.0, 0.0];
    };
    let Some(mut parsed) = world.document_mut_by_id(document) else {
        return vec![0.0, 0.0];
    };
    parsed
        .document
        .base
        .resolve_if_needed(world.runtime.animation_seconds());
    let scroll = parsed.document.base.viewport_scroll();
    vec![scroll.x, scroll.y]
}

// https://drafts.csswg.org/cssom-view/#dom-window-scrollto
fn frame_scroll_viewport<'js>(
    ctx: Ctx<'js>,
    frame: f64,
    x: f64,
    y: f64,
    behavior: Value<'js>,
) -> Result<()> {
    let behavior =
        super::node::element::element_generated::ScrollBehavior::from_value(&ctx, behavior)?;
    let behavior = blitz_dom::ScrollBehavior::from(behavior);
    let Ok(Some(target)) = same_origin_frame(&ctx, frame) else {
        return Ok(());
    };
    let world = target.borrow();
    let Some(document) = world.main_document_id() else {
        return Ok(());
    };
    let Some(mut parsed) = world.document_mut_by_id(document) else {
        return Ok(());
    };
    parsed
        .document
        .base
        .resolve_if_needed(world.runtime.animation_seconds());
    let Some(root) = super::node::scrolling::root_element(&parsed) else {
        return Ok(());
    };
    parsed.document.base.scroll_to(root.node, x, y, behavior);
    Ok(())
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#the-location-interface
fn frame_location(ctx: Ctx<'_>, frame: f64) -> Result<Option<Object<'_>>> {
    let Some(target) = same_origin_frame(&ctx, frame)? else {
        return Ok(None);
    };
    Ok(Some(super::window::build_location(&ctx, &target)?))
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-location-href
fn frame_set_location(ctx: Ctx<'_>, frame: f64, value: Value<'_>) -> Result<()> {
    let Some(target) = same_origin_frame(&ctx, frame)? else {
        return Err(throw_dom(
            &ctx,
            "SecurityError",
            "Blocked a frame from accessing a cross-origin frame.",
        ));
    };
    super::window::set_location_href(&target, value)
}

// https://html.spec.whatwg.org/multipage/webappapis.html#event-handler-idl-attributes
pub(crate) const HANDLER_ATTRIBUTES: &[&str] = &[
    "onabort",
    // https://drafts.csswg.org/css-animations-1/#extensions-to-the-globaleventhandlers-mixin
    // https://drafts.csswg.org/css-transitions-1/#extensions-to-the-globaleventhandlers-mixin
    "onanimationcancel",
    "onanimationend",
    "onanimationiteration",
    "onanimationstart",
    "onauxclick",
    "onbeforeinput",
    "onbeforematch",
    "onbeforetoggle",
    "onblur",
    "oncancel",
    "oncanplay",
    "oncanplaythrough",
    "onchange",
    "onclick",
    "onclose",
    "oncommand",
    "oncontextlost",
    "oncontextmenu",
    "oncontextrestored",
    "oncopy",
    "oncuechange",
    "oncut",
    "ondblclick",
    "ondrag",
    "ondragend",
    "ondragenter",
    "ondragleave",
    "ondragover",
    "ondragstart",
    "ondrop",
    "ondurationchange",
    "onemptied",
    "onended",
    "onerror",
    "onfocus",
    "onformdata",
    "oninput",
    "oninvalid",
    "onkeydown",
    "onkeypress",
    "onkeyup",
    "onload",
    "onloadeddata",
    "onloadedmetadata",
    "onloadstart",
    "onmousedown",
    "onmouseenter",
    "onmouseleave",
    "onmousemove",
    "onmouseout",
    "onmouseover",
    "onmouseup",
    "onpaste",
    "onpause",
    "onplay",
    "onplaying",
    // https://w3c.github.io/pointerevents/#extensions-to-the-globaleventhandlers-mixin
    "onpointercancel",
    "onpointerdown",
    "onpointerenter",
    "onpointerleave",
    "onpointermove",
    "onpointerout",
    "onpointerover",
    "onpointerrawupdate",
    "onpointerup",
    "ongotpointercapture",
    "onlostpointercapture",
    "onprogress",
    "onratechange",
    "onreset",
    "onresize",
    "onscroll",
    "onscrollend",
    "onsecuritypolicyviolation",
    "onseeked",
    "onseeking",
    "onselect",
    "onselectionchange",
    "onselectstart",
    "onslotchange",
    "onsnapchanged",
    "onsnapchanging",
    "onstalled",
    "onsubmit",
    "onsuspend",
    "ontimeupdate",
    "ontoggle",
    // https://w3c.github.io/touch-events/#extensions-to-the-globaleventhandlers-mixin
    "ontouchcancel",
    "ontouchend",
    "ontouchmove",
    "ontouchstart",
    "ontransitioncancel",
    "ontransitionend",
    "ontransitionrun",
    "ontransitionstart",
    "onvolumechange",
    "onwaiting",
    "onwebkitanimationend",
    "onwebkitanimationiteration",
    "onwebkitanimationstart",
    "onwebkittransitionend",
    "onwheel",
];

// https://html.spec.whatwg.org/multipage/webappapis.html#windoweventhandlers
pub(crate) const WINDOW_HANDLER_NAMES: &[&str] = &[
    "onafterprint",
    "onbeforeprint",
    "onbeforeunload",
    "onhashchange",
    "onlanguagechange",
    "onmessage",
    "onmessageerror",
    "onoffline",
    "ononline",
    "onpagehide",
    "onpagereveal",
    "onpageshow",
    "onpageswap",
    "onpopstate",
    "onrejectionhandled",
    "onstorage",
    "onunhandledrejection",
    "onunload",
];

// https://html.spec.whatwg.org/multipage/webappapis.html#window-reflecting-body-element-event-handler-set
pub(crate) const BODY_WINDOW_HANDLERS: &[&str] = &[
    "onblur", "onerror", "onfocus", "onload", "onresize", "onscroll",
];

pub(crate) fn is_window_reflecting_handler(name: &str) -> bool {
    BODY_WINDOW_HANDLERS.contains(&name) || WINDOW_HANDLER_NAMES.contains(&name)
}

// https://html.spec.whatwg.org/multipage/dom.html#the-document-object
// https://w3c.github.io/page-lifecycle/#sec-api
// https://fullscreen.spec.whatwg.org/#api
// https://w3c.github.io/pointerlock/#extensions-to-the-document-interface
pub(crate) const DOCUMENT_HANDLER_NAMES: &[&str] = &[
    "onfullscreenchange",
    "onfullscreenerror",
    "onfreeze",
    "onpointerlockchange",
    "onpointerlockerror",
    "onreadystatechange",
    "onresume",
    "onvisibilitychange",
];

pub(crate) fn get_node_handler<'js>(
    ctx: Ctx<'js>,
    node: Value<'js>,
    name: String,
) -> Result<Value<'js>> {
    let id = handler_target(&ctx, &node)?;
    get_handler(&ctx, Some(id), &name)
}

pub(crate) fn set_node_handler<'js>(
    ctx: Ctx<'js>,
    node: Value<'js>,
    name: String,
    value: Value<'js>,
) -> Result<()> {
    let id = handler_target(&ctx, &node)?;
    set_handler(&ctx, Some(id), &name, value)
}

// https://html.spec.whatwg.org/multipage/webappapis.html#window-reflecting-body-element-event-handler-set
// https://html.spec.whatwg.org/multipage/dom.html#body-element-event-handlers
pub(crate) fn get_window_reflecting_handler<'js>(
    ctx: Ctx<'js>,
    node: Value<'js>,
    name: String,
) -> Result<Value<'js>> {
    let id = handler_target(&ctx, &node)?;
    match super::owning_world(&ctx, id) {
        Some(world) if world.borrow().main_document_id() == Some(id.document_id()) => {
            get_handler_in(&world, None, &name, &ctx)
        }
        _ => Ok(Value::new_null(ctx.clone())),
    }
}

pub(crate) fn set_window_reflecting_handler<'js>(
    ctx: Ctx<'js>,
    node: Value<'js>,
    name: String,
    value: Value<'js>,
) -> Result<()> {
    let id = handler_target(&ctx, &node)?;
    if let Some(world) = super::owning_world(&ctx, id)
        && world.borrow().main_document_id() == Some(id.document_id())
    {
        set_handler_in(&world, None, &name, value, &ctx);
    }
    Ok(())
}

pub(crate) fn get_window_handler(ctx: Ctx<'_>, name: String) -> Result<Value<'_>> {
    let world = world(&ctx)?;
    get_handler_in(&world, None, &name, &ctx)
}

pub(crate) fn set_window_handler<'js>(
    ctx: Ctx<'js>,
    name: String,
    value: Value<'js>,
) -> Result<()> {
    let world = world(&ctx)?;
    set_handler_in(&world, None, &name, value, &ctx);
    Ok(())
}

fn get_handler<'js>(ctx: &Ctx<'js>, target: Option<NodeId>, name: &str) -> Result<Value<'js>> {
    let world = match target {
        Some(id) => world_for_node(ctx, id)?,
        None => world(ctx)?,
    };
    get_handler_in(&world, target, name, ctx)
}

fn get_handler_in<'js>(
    world: &Rc<RefCell<World>>,
    target: Option<NodeId>,
    name: &str,
    ctx: &Ctx<'js>,
) -> Result<Value<'js>> {
    crate::js::events::current_handler_value(ctx, world, target, name)
}

// https://webidl.spec.whatwg.org/#LegacyTreatNonObjectAsNull
fn set_handler<'js>(
    ctx: &Ctx<'js>,
    target: Option<NodeId>,
    name: &str,
    value: Value<'js>,
) -> Result<()> {
    let world = match target {
        Some(id) => world_for_node(ctx, id)?,
        None => world(ctx)?,
    };
    set_handler_in(&world, target, name, value, ctx);
    Ok(())
}

fn set_handler_in<'js>(
    world: &Rc<RefCell<World>>,
    target: Option<NodeId>,
    name: &str,
    value: Value<'js>,
    ctx: &Ctx<'js>,
) {
    // https://webidl.spec.whatwg.org/#LegacyTreatNonObjectAsNull
    // https://html.spec.whatwg.org/multipage/webappapis.html#event-handler-idl-attributes
    if value.is_object() {
        world.borrow_mut().set_handler_value(
            target,
            name,
            crate::js::world::HandlerValue::Value(Persistent::save(ctx, value)),
        );
        crate::js::events::activate_handler(&mut world.borrow_mut(), target, name);
    } else {
        crate::js::events::deactivate_handler(world, target, name);
    }
}

// https://html.spec.whatwg.org/multipage/web-messaging.html#transfer-receiving-steps
fn endpoint_owned(world: &Rc<RefCell<World>>, endpoint: u64) -> bool {
    let (frame, shared) = {
        let world = world.borrow();
        (world.target(), world.shared())
    };
    shared.lock().ports.owner(endpoint) == Some(frame)
}

fn protocol_id(value: f64) -> Option<u64> {
    crate::js::bridge::enforce_range_u64(value)
}

fn protocol_ids(values: Vec<f64>) -> Option<Vec<u64>> {
    values.into_iter().map(protocol_id).collect()
}

crate::js::host_fn::host_fn!(wrap_post_window_message = post_window_message(ctx, target: f64, target_origin: String, payload: String, ports: Vec<f64>) -> try ());
crate::js::host_fn::host_fn!(wrap_validate_target_origin = validate_target_origin(ctx, target_origin: String) -> try ());
crate::js::host_fn::host_fn!(wrap_port_new = port_new(ctx, ) -> try Vec<f64>);
crate::js::host_fn::host_fn!(wrap_port_post = port_post(ctx, endpoint: f64, payload: String, ports: Vec<f64>) -> try ());
crate::js::host_fn::host_fn!(wrap_port_start = port_start(ctx, endpoint: f64) -> try ());
crate::js::host_fn::host_fn!(wrap_port_close = port_close(ctx, endpoint: f64) -> try ());
crate::js::host_fn::host_fn!(wrap_port_detach = port_detach(ctx, endpoint: f64) -> try bool);
crate::js::host_fn::host_fn!(wrap_port_adopt = port_adopt(ctx, endpoint: f64) -> try Option<bool>);
crate::js::host_fn::host_fn!(wrap_port_peer = port_peer(ctx, endpoint: f64) -> try Option<f64>);
crate::js::host_fn::host_fn!(wrap_register_shared_buffer = register_shared_buffer(ctx, value: Value<'_>) -> try Option<u64>);
crate::js::host_fn::host_fn!(wrap_create_shared_buffer = create_shared_buffer(ctx, index: u64, byte_length: u64, max_byte_length: u64, local: bool) -> try Option<rquickjs::ArrayBuffer<'_>>);
crate::js::host_fn::host_fn!(wrap_begin_shared_serialization = begin_shared_serialization(ctx, ) -> ());
crate::js::host_fn::host_fn!(wrap_finish_shared_serialization = finish_shared_serialization(ctx, ) -> ());
crate::js::host_fn::host_fn!(wrap_abort_shared_serialization = abort_shared_serialization(ctx, ) -> ());
crate::js::host_fn::host_fn!(wrap_clear_shared_buffers = clear_shared_buffers(ctx, ) -> ());
crate::js::host_fn::host_fn!(wrap_frame_parent = frame_parent(ctx, frame: f64) -> try Option<f64>);
crate::js::host_fn::host_fn!(wrap_frame_top = frame_top(ctx, frame: f64) -> try Option<f64>);
crate::js::host_fn::host_fn!(wrap_frame_child_count = frame_child_count(ctx, frame: f64) -> try f64);
crate::js::host_fn::host_fn!(wrap_frame_child = frame_child(ctx, frame: f64, index: f64) -> try Option<f64>);
crate::js::host_fn::host_fn!(wrap_frame_global = frame_global(ctx, frame: f64) -> try Option<Object<'_>>);
crate::js::host_fn::host_fn!(wrap_frame_document = frame_document(ctx, frame: f64) -> try Value<'_>);
crate::js::host_fn::host_fn!(wrap_frame_registered = frame_registered(ctx, frame: f64) -> try bool);
crate::js::host_fn::host_fn!(wrap_frame_name = frame_name(ctx, frame: f64) -> try String);
crate::js::host_fn::host_fn!(wrap_frame_same_origin = frame_same_origin(ctx, frame: f64) -> try bool);
crate::js::host_fn::host_fn!(wrap_frame_location = frame_location(ctx, frame: f64) -> try Option<Object<'_>>);
crate::js::host_fn::host_fn!(wrap_frame_set_location = frame_set_location(ctx, frame: f64, value: Value<'_>) -> try ());
crate::js::host_fn::host_fn!(wrap_set_frame_name = set_frame_name(ctx, frame: f64, name: String) -> try ());
crate::js::host_fn::host_fn!(wrap_broadcast_channel_id = broadcast_channel_id(ctx, ) -> try f64);
crate::js::host_fn::host_fn!(wrap_broadcast_post = broadcast_post(ctx, name: String, payload: String, channel: u64) -> ());
crate::js::host_fn::host_fn!(wrap_is_out_of_bounds_view = is_out_of_bounds_view(value: rquickjs::Value<'_>) -> bool);
crate::js::host_fn::host_fn!(wrap_close_frame = close_frame(ctx, frame: f64) -> ());
crate::js::host_fn::host_fn!(wrap_frame_awaiting_replay = frame_awaiting_replay(ctx, frame: f64) -> try bool);
crate::js::host_fn::host_fn!(wrap_frame_add_event_listener = frame_add_event_listener(ctx, frame: f64, typ: Value<'js>, callback: Value<'js>, options: rquickjs::function::Opt<Value<'js>>) -> try ());
crate::js::host_fn::host_fn!(wrap_frame_remove_event_listener = frame_remove_event_listener(ctx, frame: f64, typ: Value<'js>, callback: Value<'js>, options: rquickjs::function::Opt<Value<'js>>) -> try ());
crate::js::host_fn::host_fn!(wrap_frame_dispatch_event = frame_dispatch_event(ctx, frame: f64, event: rquickjs::Class<'js, crate::js::events::JsEvent>) -> try bool);
crate::js::host_fn::host_fn!(wrap_frame_element = frame_element(ctx, ) -> try Value<'_>);
crate::js::host_fn::host_fn!(wrap_frame_viewport_size = frame_viewport_size(ctx, frame: f64) -> Vec<f64>);
crate::js::host_fn::host_fn!(wrap_frame_viewport_scroll = frame_viewport_scroll(ctx, frame: f64) -> Vec<f64>);
crate::js::host_fn::host_fn!(wrap_frame_scroll_viewport = frame_scroll_viewport(ctx, frame: f64, x: f64, y: f64, behavior: Value<'js>) -> try ());
