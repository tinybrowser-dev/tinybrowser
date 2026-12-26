use layout::MediaQueryEvalExt;
use rquickjs::function::Constructor;

mod bindings_strings {
    include!(concat!(env!("OUT_DIR"), "/bindings_strings", ".rs"));
}

pub(crate) use bindings_strings::{INTERFACE_COUNT, STRINGS};

const _: () = assert!(INTERFACE_COUNT > 0);

mod attributes;
pub(crate) use attributes::{HandlerUpdate, install_parsed_handlers};
mod clone;
mod collections;
mod cssom_host;
pub(crate) mod custom_elements;
mod document;
mod element_internals;
mod element_reference;
pub(crate) mod enumerated;
mod exceptions;
pub(crate) mod focus;
pub(crate) mod forms;
pub(crate) use forms::commit_user_change;
pub(crate) mod geometry;
mod held_keys;
pub(crate) mod host;
mod inner_text;
mod messaging;
mod mutation;
mod node;
mod origin;
mod performance;
mod pointer;
pub(crate) use node::document::{prepare_classic_script, prepare_parked_classic_script};
mod parsing;
mod range;
mod scheduler;
mod selection;
mod service_worker;
mod webidl;
mod window;
mod xpath;

use attributes::{AttrArgument, attribute_local_name};
pub(super) use attributes::{
    JsAttr, JsNamedNodeMap, JsTokenList, after_attribute_change, attached_attr_id, attr_owner,
    attr_state, attr_wrapper, import_attr, new_detached_attr, remove_attribute_sync,
    set_attribute_node, set_attribute_sync, touch_attr,
};
pub(super) use clone::{
    adopt_across_documents, adopt_into_document, clone_document, copy_nonce_subtree,
};
pub(super) use collections::{
    CollectionKind, CollectionQuery, JsHtmlCollection, JsNodeList, JsOptionsCollection,
    collect_document_named, collection_ids, document_has_named_property, document_supported_names,
    install_collection_brand,
};
use collections::{
    array_index, atom_name, named_key_visible, reject_indexed_write, static_node_list,
};
pub(super) use document::{
    document_base_url_string, document_is_html, document_is_html_content, document_is_xml_document,
    document_name_case, document_url_string, is_main_document,
};
pub(super) use element_reference::{
    ReflectedReference, get_element_reference, get_element_reference_list, set_element_reference,
    set_element_reference_list,
};
pub(super) use exceptions::JsDomException;
pub(super) use focus::{
    blur_node, element_click, fixup_focus_after_removal, focus_node, focusable_area_of,
    install_webdriver_bridge, is_focusable,
};
pub(super) use messaging::{
    BODY_WINDOW_HANDLERS, DOCUMENT_HANDLER_NAMES, HANDLER_ATTRIBUTES, WINDOW_HANDLER_NAMES,
    get_node_handler, get_window_handler, get_window_reflecting_handler, install_messaging,
    is_window_reflecting_handler, set_node_handler, set_window_handler,
    set_window_reflecting_handler,
};
pub(super) use mutation::{
    JsMutationObserver, JsMutationRecord, deliver_mutations, drain_mutation_journal,
    schedule_mutation_delivery, update_selectedcontents,
};
pub(super) use node::JsNode;
use node::{compare_node_position, create_node};
pub(super) use parsing::{JsDomParser, JsImplementation, JsXmlSerializer};
pub(crate) use performance::{
    PendingTimings, ResourceTiming, install as install_timings, queue_navigation_timing_entry,
    queue_resource_timing,
};
pub(super) use range::{JsRange, JsStaticRange};
pub(crate) use scheduler::install as install_scheduler;
pub(crate) use webidl::selector_matching_elements;
pub(super) use webidl::{
    LegacyNullString, NodeOrString, OptString, Optional, WebIdlCodeUnits, WebIdlString,
    WebIdlUnsignedLong, buffer_source_copy, convert_union_nodes_into_node, js_string_to_utf8,
    option_truthy, select_error, to_boolean, webidl_to_string, webidl_to_units,
    webidl_unsigned_long,
};
pub(super) use window::{
    fire_animation_event, fire_csp_violations, fire_dialog_close, fire_dom_content_loaded,
    fire_file_picker_cancel, fire_node_error, fire_node_load, fire_ready_state_change,
    fire_scroll_event, fire_selectionchange, fire_text_control_select, fire_toggle_task,
    fire_window_load, font_face_recheck, font_face_settled, install_location,
    window_add_event_listener, window_dispatch_event, window_dispatch_trusted_event,
    window_remove_event_listener,
};
pub(super) use xpath::{JsXPathEvaluator, JsXPathExpression, JsXPathResult};

use std::cell::RefCell;

use rustc_hash::FxHashMap;
use std::collections::HashMap;

use std::rc::{Rc, Weak};

use layout::NodeData;
use markup5ever::{LocalName, Namespace, Prefix, QualName};

use crate::dom::TreeError;
use crate::dom::tree::{NodeId, Sibling, is_element, sibling};

use rquickjs::{
    Array, Class, Ctx, Exception, FromJs, Function, Object, Persistent, Result, Value,
    prelude::This,
};

use node::element::{get_html_host, insert_html_unsafe_host, set_html_unsafe_host};

use super::events::{self, JsEvent, JsEventTarget};
use super::node_wrappers::{NodeWrappers, WrapperSlot};

use super::world::{Handle, RealmRegistry, WeakReferences, World};

thread_local! {
    static REALM_WORLDS: RefCell<FxHashMap<usize, Weak<RefCell<World>>>> =
        RefCell::new(FxHashMap::default());
    static REALM_REGISTRIES: RefCell<FxHashMap<usize, Weak<RefCell<RealmRegistry>>>> =
        RefCell::new(FxHashMap::default());
}

pub(super) fn attr_class<'js>(value: &Value<'js>) -> Option<Class<'js, JsAttr<'js>>> {
    if value.is_proxy() {
        return None;
    }
    let object = value.as_object()?;
    object.into_class::<JsAttr>().ok()
}

fn register_world(ctx: &Ctx<'_>, world: &Rc<RefCell<World>>) {
    let registry = world.borrow().registry();
    let context = ctx.as_raw().as_ptr() as usize;
    REALM_REGISTRIES.with(|registries| {
        registries
            .borrow_mut()
            .insert(context, Rc::downgrade(&registry));
    });
    REALM_WORLDS.with(|worlds| {
        worlds
            .borrow_mut()
            .insert(ctx.as_raw().as_ptr() as usize, Rc::downgrade(world));
    });
}

pub(crate) fn forget_world(context: &rquickjs::Context) {
    let context = context.as_raw().as_ptr() as usize;
    REALM_WORLDS.with(|worlds| {
        worlds.borrow_mut().remove(&context);
    });
}

pub(crate) fn forget_registry(registry: &Rc<RefCell<RealmRegistry>>) {
    REALM_REGISTRIES.with(|registries| {
        registries.borrow_mut().retain(|_, entry| {
            entry.strong_count() > 0 && !std::ptr::eq(entry.as_ptr(), Rc::as_ptr(registry))
        });
    });
}

pub(super) fn cached_selector_list(
    base: &layout::BaseDocument,
    selectors: &str,
) -> std::result::Result<layout::SelectorList, style_traits::ParseError> {
    const SELECTOR_CACHE_LIMIT: usize = 64;
    let key = (base.id(), selectors.to_owned());
    if let Some(list) = SELECTOR_CACHE.with(|cache| cache.borrow_mut().get(&key)) {
        return Ok(list);
    }
    let list = base.try_parse_selector_list(selectors)?;
    SELECTOR_CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        if cache.entries.len() >= SELECTOR_CACHE_LIMIT
            && let Some(oldest) = cache.order.pop_front()
        {
            cache.entries.remove(&oldest);
        }
        cache.order.push_back(key.clone());
        cache.entries.insert(key, list.clone());
    });
    Ok(list)
}

struct SelectorCache {
    entries: HashMap<(usize, String), layout::SelectorList>,
    order: std::collections::VecDeque<(usize, String)>,
}

impl SelectorCache {
    fn get(&mut self, key: &(usize, String)) -> Option<layout::SelectorList> {
        self.entries.get(key).cloned()
    }
}

thread_local! {
    static SELECTOR_CACHE: RefCell<SelectorCache> = RefCell::new(SelectorCache {
        entries: HashMap::new(),
        order: std::collections::VecDeque::new(),
    });
}

pub(crate) fn realm_registry(ctx: &Ctx<'_>) -> Result<Rc<RefCell<RealmRegistry>>> {
    REALM_REGISTRIES
        .with(|registries| {
            registries
                .borrow()
                .get(&(ctx.as_raw().as_ptr() as usize))
                .and_then(Weak::upgrade)
        })
        .ok_or_else(|| Exception::throw_internal(ctx, "missing JS agent"))
}

pub(crate) fn main_document(ctx: &Ctx<'_>) -> Result<NodeId> {
    world(ctx)?
        .borrow()
        .with_main_document(|parsed| NodeId {
            document: parsed.id,
            node: parsed.document.base.root_node().id,
        })
        .ok_or_else(|| Exception::throw_type(ctx, "no document"))
}

pub(crate) fn dom_exception_value<'js>(
    ctx: &Ctx<'js>,
    name: &str,
    message: &str,
) -> rquickjs::Result<Value<'js>> {
    let name = rquickjs::String::from_str(ctx.clone(), name)?;
    let message = rquickjs::String::from_str(ctx.clone(), message)?;
    Ok(host::instance(ctx, JsDomException { name, message })?.into_value())
}

pub(crate) fn throw_dom(ctx: &Ctx<'_>, name: &str, message: &str) -> rquickjs::Error {
    match dom_exception_value(ctx, name, message) {
        Ok(exception) => ctx.throw(exception),
        Err(err) => err,
    }
}

// https://dom.spec.whatwg.org/#dom-domerror
pub(crate) fn throw_dom_error(ctx: &Ctx<'_>, err: TreeError) -> rquickjs::Error {
    match err {
        TreeError::Hierarchy => throw_dom(ctx, "HierarchyRequestError", &err.to_string()),
        TreeError::NotFound => throw_dom(ctx, "NotFoundError", &err.to_string()),
        TreeError::Stale => Exception::throw_type(ctx, &err.to_string()),
    }
}

// https://html.spec.whatwg.org/multipage/webappapis.html#report-the-error
pub(super) fn report_exception_value<'js>(
    ctx: &Ctx<'js>,
    caught: Value<'js>,
    base_line: u32,
    filename: &str,
) {
    let Ok(report) =
        crate::js::bridge::object(ctx).and_then(|host| host.get::<_, Value>("__tbReportException"))
    else {
        return;
    };
    let Some(report) = report.as_function() else {
        return;
    };
    let Ok(meta) = Object::new(ctx.clone()) else {
        return;
    };
    if meta.set("baseLine", base_line).is_err() || meta.set("filename", filename).is_err() {
        return;
    }
    if report.call::<_, ()>((caught, meta)).is_err() {
        let _ = ctx.catch();
    }
}

// https://html.spec.whatwg.org/multipage/webappapis.html#unhandled-promise-rejections
struct TrackedRejection {
    world: Weak<RefCell<World>>,
    promise: Persistent<Value<'static>>,
    reason: Persistent<Value<'static>>,
}

thread_local! {
    static ABOUT_TO_NOTIFY: RefCell<Vec<TrackedRejection>> =
        const { RefCell::new(Vec::new()) };
    // https://html.spec.whatwg.org/multipage/webappapis.html#notify-about-rejected-promises
    static NOTIFICATION_TASKS: RefCell<Vec<TrackedRejection>> =
        const { RefCell::new(Vec::new()) };
    static OUTSTANDING: RefCell<Vec<TrackedRejection>> =
        const { RefCell::new(Vec::new()) };
    static HANDLED_TASKS: RefCell<Vec<TrackedRejection>> =
        const { RefCell::new(Vec::new()) };
}

fn holds_promise<'js>(ctx: &Ctx<'js>, entry: &TrackedRejection, promise: &Value<'js>) -> bool {
    entry
        .promise
        .clone()
        .restore(ctx)
        .is_ok_and(|stored| stored == *promise)
}

fn remove_promise<'js>(
    ctx: &Ctx<'js>,
    queue: &RefCell<Vec<TrackedRejection>>,
    promise: &Value<'js>,
) -> Option<TrackedRejection> {
    let mut queue = queue.borrow_mut();
    let index = queue
        .iter()
        .position(|entry| holds_promise(ctx, entry, promise))?;
    Some(queue.remove(index))
}

fn contains_promise<'js>(
    ctx: &Ctx<'js>,
    queue: &RefCell<Vec<TrackedRejection>>,
    promise: &Value<'js>,
) -> bool {
    queue
        .borrow()
        .iter()
        .any(|entry| holds_promise(ctx, entry, promise))
}

fn queue_rejection_task(ctx: &Ctx<'_>) {
    let Ok(world) = world(ctx) else {
        return;
    };
    world.borrow().queue_rejection_tasks();
}

// https://html.spec.whatwg.org/multipage/webappapis.html#hostpromiserejectiontracker
pub(super) fn note_rejection<'js>(
    ctx: &Ctx<'js>,
    promise: Value<'js>,
    reason: Value<'js>,
    handled: bool,
) {
    if handled {
        if ABOUT_TO_NOTIFY
            .with(|queue| remove_promise(ctx, queue, &promise))
            .is_some()
        {
            return;
        }
        if NOTIFICATION_TASKS
            .with(|queue| remove_promise(ctx, queue, &promise))
            .is_some()
        {
            return;
        }
        let Some(entry) = OUTSTANDING.with(|queue| remove_promise(ctx, queue, &promise)) else {
            return;
        };
        HANDLED_TASKS.with(|queue| queue.borrow_mut().push(entry));
        queue_rejection_task(ctx);
        return;
    }
    if ABOUT_TO_NOTIFY.with(|queue| contains_promise(ctx, queue, &promise))
        || NOTIFICATION_TASKS.with(|queue| contains_promise(ctx, queue, &promise))
        || OUTSTANDING.with(|queue| contains_promise(ctx, queue, &promise))
    {
        return;
    }
    let Ok(world) = world(ctx) else {
        return;
    };
    ABOUT_TO_NOTIFY.with(|queue| {
        queue.borrow_mut().push(TrackedRejection {
            world: Rc::downgrade(&world),
            promise: Persistent::save(ctx, promise),
            reason: Persistent::save(ctx, reason),
        });
    });
}

pub(super) fn forget_rejections(current: &Rc<RefCell<World>>) {
    for queue in [
        &ABOUT_TO_NOTIFY,
        &NOTIFICATION_TASKS,
        &OUTSTANDING,
        &HANDLED_TASKS,
    ] {
        queue.with(|queue| {
            queue.borrow_mut().retain(|entry| {
                entry
                    .world
                    .upgrade()
                    .is_some_and(|world| !Rc::ptr_eq(&world, current))
            });
        });
    }
}

fn take_for_realm(
    queue: &'static std::thread::LocalKey<RefCell<Vec<TrackedRejection>>>,
    current: &Rc<RefCell<World>>,
) -> Vec<TrackedRejection> {
    queue.with(|queue| {
        let mut queue = queue.borrow_mut();
        let mut mine = Vec::new();
        let mut rest = Vec::new();
        for entry in queue.drain(..) {
            let Some(world) = entry.world.upgrade() else {
                continue;
            };
            if Rc::ptr_eq(&world, current) {
                mine.push(entry);
            } else {
                rest.push(entry);
            }
        }
        *queue = rest;
        mine
    })
}

// https://html.spec.whatwg.org/multipage/webappapis.html#notify-about-rejected-promises
pub(super) fn notify_rejected_promises(ctx: &Ctx<'_>, current: &Rc<RefCell<World>>) {
    let rejected = take_for_realm(&ABOUT_TO_NOTIFY, current);
    if rejected.is_empty() {
        return;
    }
    NOTIFICATION_TASKS.with(|queue| {
        let mut queue = queue.borrow_mut();
        queue.extend(rejected);
    });
    queue_rejection_task(ctx);
}

// https://html.spec.whatwg.org/multipage/webappapis.html#notify-about-rejected-promises
pub(super) fn fire_rejection_tasks(ctx: &Ctx<'_>, current: &Rc<RefCell<World>>) {
    for entry in take_for_realm(&NOTIFICATION_TASKS, current) {
        let (Ok(promise), Ok(reason)) = (
            entry.promise.clone().restore(ctx),
            entry.reason.clone().restore(ctx),
        ) else {
            continue;
        };
        fire_rejection(ctx, false, promise, reason);
        OUTSTANDING.with(|queue| queue.borrow_mut().push(entry));
    }
    for entry in take_for_realm(&HANDLED_TASKS, current) {
        if let (Ok(promise), Ok(reason)) = (entry.promise.restore(ctx), entry.reason.restore(ctx)) {
            fire_rejection(ctx, true, promise, reason);
        }
    }
}

fn fire_rejection<'js>(ctx: &Ctx<'js>, handled: bool, promise: Value<'js>, reason: Value<'js>) {
    let Ok(report) = crate::js::bridge::object(ctx)
        .and_then(|host| host.get::<_, Value>("__tbPromiseRejection"))
    else {
        return;
    };
    let Some(report) = report.as_function() else {
        return;
    };
    if report.call::<_, Value>((handled, promise, reason)).is_err() {
        let _ = ctx.catch();
    }
}

impl<'js> rquickjs::FromJs<'js> for OptString {
    fn from_js(ctx: &Ctx<'js>, value: Value<'js>) -> Result<Self> {
        if value.is_null() || value.is_undefined() {
            return Ok(Self(None));
        }
        Ok(Self(Some(webidl_to_string(ctx, value)?)))
    }
}

impl<'js> rquickjs::FromJs<'js> for WebIdlString {
    fn from_js(ctx: &Ctx<'js>, value: Value<'js>) -> Result<Self> {
        Ok(Self(webidl_to_string(ctx, value)?))
    }
}

impl<'js> rquickjs::FromJs<'js> for LegacyNullString {
    fn from_js(ctx: &Ctx<'js>, value: Value<'js>) -> Result<Self> {
        if value.is_null() {
            return Ok(Self(String::new()));
        }
        Ok(Self(webidl_to_string(ctx, value)?))
    }
}

impl<'js> rquickjs::FromJs<'js> for WebIdlCodeUnits {
    fn from_js(ctx: &Ctx<'js>, value: Value<'js>) -> Result<Self> {
        Ok(Self(crate::dom_string::DomString::from_utf16(
            webidl_to_units(ctx, value)?,
        )))
    }
}

impl<'js> rquickjs::FromJs<'js> for WebIdlUnsignedLong {
    fn from_js(ctx: &Ctx<'js>, value: Value<'js>) -> Result<Self> {
        let pristine = world(ctx)?.borrow().handles.pristine_number.clone();
        if let Some(pristine) = pristine {
            let to_number: Function = pristine.restore(ctx)?;
            let number: f64 = to_number.call((value.clone(),))?;
            return Ok(Self(webidl_unsigned_long(number)));
        }
        let to_number: Function = ctx.globals().get("Number")?;
        let number: f64 = to_number.call((value,))?;
        Ok(Self(webidl_unsigned_long(number)))
    }
}

pub(super) fn handler_target<'js>(ctx: &Ctx<'js>, node: &Value<'js>) -> Result<NodeId> {
    host_node_id(ctx, node)
        .ok_or_else(|| Exception::throw_type(ctx, "event handler target is not a node"))
}

pub(crate) fn install(ctx: &Ctx<'_>, world: &Rc<RefCell<World>>) -> Result<()> {
    install_common(ctx, world)?;
    install_document(ctx, world)
}

pub(crate) fn install_worker(ctx: &Ctx<'_>, world: &Rc<RefCell<World>>) -> Result<()> {
    install_common(ctx, world)?;
    install_worker_global_hosts(ctx, world)?;
    let globals = ctx.globals();
    globals.set("self", globals.clone())?;
    Ok(())
}

// https://w3c.github.io/webappsec-csp/#effective-directive-for-a-request
// https://w3c.github.io/webappsec-csp/#script-pre-request
// https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
fn worker_script_blocked(creator: &World, worker: crate::worker::WorkerId, url: &url::Url) -> bool {
    let doc = creator.doc();
    let violations = creator
        .effective_csp()
        .check_request(net::csp::RequestCheck {
            origin: &doc.origin,
            document_url: &doc.document_url,
            request_url: url,
            destination: net::csp::Destination::Worker,
            // https://w3c.github.io/webappsec-csp/#script-src-strict-dynamic
            script: Some(net::csp::ScriptRequest {
                nonce: "",
                parser_inserted: false,
                integrity: "",
            }),
        });
    drop(doc);
    if violations.is_empty() {
        return false;
    }
    let blocked = net::csp::blocks(&violations);
    creator.queue_worker_blocked(worker, violations);
    blocked
}

// https://html.spec.whatwg.org/multipage/workers.html#dom-worker
fn install_worker_constructor_hosts(ctx: &Ctx<'_>, world: &Rc<RefCell<World>>) -> Result<()> {
    let host = crate::js::bridge::object(ctx)?;
    let url_world = Rc::clone(world);
    host.set(
        "__tbParseWorkerURL",
        rquickjs::prelude::Func::from(move |href: String, base: String| -> Option<String> {
            let world = url_world.borrow();
            worker_script_url(&world, &href, &base)
        }),
    )?;
    let create_world = Rc::clone(world);
    host.set(
        "__tbWorkerCreate",
        rquickjs::prelude::Func::from(
            move |ctx: Ctx<'_>,
                  url: String,
                  name: String,
                  module: bool,
                  credentials: String|
                  -> Result<u64> {
                let parsed = url::Url::parse(&url)
                    .map_err(|_| Exception::throw_type(&ctx, "Invalid worker script URL"))?;
                let credentials = net::cors::CredentialsMode::from_idl(&credentials)
                    .ok_or_else(|| Exception::throw_type(&ctx, "Invalid worker credentials"))?;
                let current = create_world.borrow();
                let id = current.runtime.next_worker_id();
                if worker_script_blocked(&current, id, &parsed) {
                    return Ok(id.get());
                }
                let created = crate::worker::CreatedWorker::from_creator(
                    &current,
                    id,
                    parsed,
                    name,
                    crate::worker::CreatedWorkerOptions::dedicated(module, credentials),
                );
                // https://html.spec.whatwg.org/multipage/workers.html#dom-worker
                current.runtime.worker_dir.spawn_worker(created);
                Ok(id.get())
            },
        ),
    )?;
    // https://html.spec.whatwg.org/multipage/workers.html#dom-sharedworker
    install_shared_worker_constructor_host(ctx, world)?;
    let post_world = Rc::clone(world);
    host.set(
        "__tbWorkerPost",
        rquickjs::prelude::Func::from(
            move |ctx: Ctx<'_>, id: u64, payload: String, ports: Vec<f64>| {
                let Some(ports) = messaging::accept_worker_transfer(&ctx, &payload, ports) else {
                    return;
                };
                let worker = crate::worker::WorkerId::new(id);
                let world = post_world.borrow();
                let message = world.take_serialized_message(payload, ports);
                // https://html.spec.whatwg.org/multipage/web-messaging.html#transfer-receiving-steps
                {
                    let shared_handle = world.shared();
                    let mut shared = shared_handle.lock();
                    for endpoint in &message.ports {
                        shared
                            .ports
                            .route(*endpoint, crate::protocol::ExecutionTarget::Worker(worker));
                    }
                }
                // https://html.spec.whatwg.org/multipage/web-messaging.html#transfer-receiving-steps
                let endpoints = message.ports.clone();
                if !world
                    .runtime
                    .worker_dir
                    .send(worker, crate::worker::WorkerCommand::Post { message })
                {
                    world.shared().lock().forget_endpoints(&endpoints);
                }
            },
        ),
    )?;
    let terminate_world = Rc::clone(world);
    host.set(
        "__tbWorkerTerminate",
        rquickjs::prelude::Func::from(move |id: u64| {
            terminate_world
                .borrow()
                .runtime
                .worker_dir
                .terminate(crate::worker::WorkerId::new(id));
        }),
    )?;
    Ok(())
}

// https://html.spec.whatwg.org/multipage/workers.html#dom-sharedworker
fn install_shared_worker_constructor_host(ctx: &Ctx<'_>, world: &Rc<RefCell<World>>) -> Result<()> {
    let host = crate::js::bridge::object(ctx)?;
    let shared_world = Rc::clone(world);
    host.set(
        "__tbSharedWorkerCreate",
        rquickjs::prelude::Func::from(
            move |ctx: Ctx<'_>,
                  url: String,
                  name: String,
                  module: bool,
                  credentials: String,
                  extended_lifetime: bool,
                  same_site_cookies: Option<String>|
                  -> Result<Vec<f64>> {
                let parsed = url::Url::parse(&url)
                    .map_err(|_| Exception::throw_type(&ctx, "Invalid worker script URL"))?;
                let credentials = net::cors::CredentialsMode::from_idl(&credentials)
                    .ok_or_else(|| Exception::throw_type(&ctx, "Invalid worker credentials"))?;
                let requested = match same_site_cookies.as_deref() {
                    None => None,
                    Some(value) => Some(
                        net::SameSiteCookiePolicy::parse_shared_worker(value)
                            .ok_or_else(|| {
                                Exception::throw_type(&ctx, "Invalid sameSiteCookies value")
                            })?,
                    ),
                };
                let current = shared_world.borrow();
                let first_party = current.doc().first_party;
                // https://privacycg.github.io/saa-non-cookie-storage/#shared-worker
                let same_site_cookies = match requested {
                    Some(net::SameSiteCookiePolicy::All) if !first_party => {
                        return Err(throw_dom(
                            &ctx,
                            "InvalidStateError",
                            "SharedWorker sameSiteCookies 'all' requires a first-party site context",
                        ));
                    }
                    Some(value) => value,
                    None if first_party => net::SameSiteCookiePolicy::All,
                    None => net::SameSiteCookiePolicy::NoneOnly,
                };
                let id = current.runtime.next_worker_id();
                let (target, shared) = (current.target(), current.shared());
                if worker_script_blocked(&current, id, &parsed) {
                    let (page_endpoint, worker_endpoint) =
                        shared.lock().ports.new_pair(target);
                    shared.lock().forget_endpoints(&[worker_endpoint]);
                    return Ok(vec![
                        crate::js::js_number(id.get()),
                        crate::js::js_number(page_endpoint),
                    ]);
                }
                let created = crate::worker::CreatedWorker::from_creator(
                    &current,
                    id,
                    parsed,
                    name,
                    crate::worker::CreatedWorkerOptions {
                        module,
                        shared: true,
                        credentials,
                        extended_lifetime,
                        same_site_cookies,
                    },
                );
                let (page_endpoint, worker_endpoint) = shared.lock().ports.new_pair(target);
                // https://html.spec.whatwg.org/multipage/web-messaging.html#transfer-receiving-steps
                if !shared.lock().ports.detach(worker_endpoint, target) {
                    return Err(Exception::throw_type(&ctx, "Cannot transfer MessagePort"));
                }
                current.runtime.push_worker_request_waking(
                    crate::worker::WorkerRequest::CreateShared {
                        created: Box::new(created),
                        endpoint: worker_endpoint,
                    },
                );
                Ok(vec![
                    crate::js::js_number(id.get()),
                    crate::js::js_number(page_endpoint),
                ])
            },
        ),
    )
}

// https://html.spec.whatwg.org/multipage/workers.html#dom-worker
fn worker_script_url(world: &World, href: &str, base: &str) -> Option<String> {
    let base = url::Url::parse(base).ok()?;
    let encoding = world
        .main_document()
        .map_or(encoding_rs::UTF_8, |parsed| parsed.character_set);
    crate::js::url_parts::encoding_parse_url(href, &base, encoding)
        .map(|url| url.as_str().to_owned())
}

fn install_worker_global_hosts(ctx: &Ctx<'_>, world: &Rc<RefCell<World>>) -> Result<()> {
    let host = crate::js::bridge::object(ctx)?;
    let name = world.borrow().worker_name().unwrap_or_default().to_owned();
    let url = world.borrow().doc().document_url.to_string();
    host.set("__tbIsWorker", true)?;
    host.set("__tbIsSharedWorker", world.borrow().is_shared_worker())?;
    host.set("__tbIsServiceWorker", world.borrow().is_service_worker())?;
    service_worker::install_worker(ctx, world)?;
    host.set("__tbWorkerName", name)?;
    host.set("__tbWorkerURL", url)?;
    host.set("__tbWorkerModule", world.borrow().worker_is_module())?;
    // https://html.spec.whatwg.org/multipage/workers.html#dom-worker
    install_worker_constructor_hosts(ctx, world)?;
    let unhandled_world = Rc::clone(world);
    host.set(
        "__tbWorkerUnhandled",
        rquickjs::prelude::Func::from(
            move |message: String, filename: String, lineno: u32, colno: u32| {
                let world = unhandled_world.borrow();
                let Some(worker) = world.worker_id() else {
                    return;
                };
                let Some(parent) = world.worker_parent() else {
                    return;
                };
                world
                    .runtime
                    .push_worker_request_waking(crate::worker::WorkerRequest::Error(Box::new(
                        crate::worker::WorkerError {
                            worker,
                            parent,
                            message,
                            filename,
                            lineno,
                            colno,
                        },
                    )));
            },
        ),
    )?;
    let parent_world = Rc::clone(world);
    host.set(
        "__tbWorkerPostToParent",
        rquickjs::prelude::Func::from(move |ctx: Ctx<'_>, payload: String, ports: Vec<f64>| {
            let Some(ports) = messaging::accept_worker_transfer(&ctx, &payload, ports) else {
                return;
            };
            let world = parent_world.borrow();
            let Some(worker) = world.worker_id() else {
                return;
            };
            let Some(parent) = world.worker_parent() else {
                return;
            };
            let message = world.take_serialized_message(payload, ports);
            world
                .runtime
                .push_worker_request_waking(crate::worker::WorkerRequest::PostToParent {
                    parent,
                    worker,
                    message,
                });
        }),
    )?;
    let close_world = Rc::clone(world);
    host.set(
        "__tbWorkerClose",
        rquickjs::prelude::Func::from(move || {
            let world = close_world.borrow();
            if world.worker_id().is_some() {
                // https://html.spec.whatwg.org/multipage/workers.html#close-a-worker
                world.worker_close_requested.set(true);
            }
        }),
    )?;
    Ok(())
}

fn install_common(ctx: &Ctx<'_>, world: &Rc<RefCell<World>>) -> Result<()> {
    register_world(ctx, world);
    crate::js::bridge::install(ctx, world)?;
    let globals = ctx.globals();
    world
        .borrow_mut()
        .set_window(Persistent::save(ctx, globals.clone()));
    Class::<JsEvent>::define(&globals)?;
    crate::js::bridge::evaluate_shim(ctx, &crate::js::shims::EVENTS_EVENT_CTOR)?;
    let bridge = crate::js::bridge::object(ctx)?;
    crate::js::host_fn::register_host_fns!(
        bridge,
        ctx,
        [
            ("__tb_new_custom_event", 0, wrap_construct_custom_event),
            ("__tb_init_custom_event", 0, wrap_init_custom_event),
        ],
    );
    crate::js::bridge::evaluate_shim(ctx, &crate::js::shims::EVENTS_CUSTOM_EVENT)?;
    crate::js::host_fn::register_host_fns!(
        bridge,
        ctx,
        [(
            "__tb_new_security_policy_violation_event",
            0,
            wrap_construct_security_policy_violation_event
        )]
    );
    crate::js::bridge::evaluate_shim(
        ctx,
        &crate::js::shims::EVENTS_SECURITY_POLICY_VIOLATION_EVENT,
    )?;
    Class::<JsEventTarget>::define(&globals)?;
    events::install_event_target_bridge(ctx)?;
    crate::js::bridge::evaluate_shim(ctx, &crate::js::shims::EVENTS_EVENT_TARGET_CTOR)?;
    Class::<JsDomException>::define(&globals)?;
    crate::js::bridge::evaluate_shim(ctx, &crate::js::shims::EVENTS_ABORT)?;
    install_host_functions(ctx)?;
    capture_host_primitives(ctx, &globals, world)?;
    crate::js::host_fn::register_host_fns!(
        globals,
        ctx,
        [
            ("addEventListener", 2, wrap_window_add_event_listener),
            ("removeEventListener", 2, wrap_window_remove_event_listener),
            ("dispatchEvent", 1, wrap_window_dispatch_event),
        ],
    );
    crate::js::host_fn::register_host_fns!(
        bridge,
        ctx,
        [("__tbDispatchTrusted", 1, wrap_window_dispatch_trusted_event)]
    );
    Ok(())
}

fn install_document(ctx: &Ctx<'_>, world: &Rc<RefCell<World>>) -> Result<()> {
    let globals = ctx.globals();
    install_webdriver_bridge(ctx)?;
    service_worker::install(ctx, world)?;
    // https://drafts.csswg.org/cssom-view/#dom-window-innerwidth
    Class::<JsNode>::define(&globals)?;
    Class::<JsNodeList>::define(&globals)?;
    Class::<JsHtmlCollection>::define(&globals)?;
    Class::<JsOptionsCollection>::define(&globals)?;
    Class::<JsImplementation>::define(&globals)?;
    Class::<JsTokenList>::define(&globals)?;
    Class::<JsNamedNodeMap>::define(&globals)?;
    forms::install(ctx, &crate::js::bridge::object(ctx)?)?;
    element_internals::install(&crate::js::bridge::object(ctx)?)?;
    Class::<JsDomParser>::define(&globals)?;
    crate::js::bridge::evaluate_shim(ctx, &crate::js::shims::PARSING_DOM_PARSER_CTOR)?;
    Class::<JsXmlSerializer>::define(&globals)?;
    Class::<JsMutationObserver>::define(&globals)?;
    Class::<JsRange>::define(&globals)?;
    Class::<JsStaticRange>::define(&globals)?;
    Class::<JsMutationRecord>::define(&globals)?;
    Class::<JsXPathResult>::define(&globals)?;
    Class::<JsXPathExpression>::define(&globals)?;
    Class::<JsXPathEvaluator>::define(&globals)?;
    custom_elements::install(ctx)?;
    crate::js::bridge::object(ctx)?.set("__tb_handlerNames", HANDLER_ATTRIBUTES.to_vec())?;
    crate::js::bridge::object(ctx)?
        .set("__tb_windowHandlerNames", WINDOW_HANDLER_NAMES.to_vec())?;
    crate::js::bridge::object(ctx)?
        .set("__tb_documentHandlerNames", DOCUMENT_HANDLER_NAMES.to_vec())?;
    crate::js::bridge::object(ctx)?
        .set("__tb_bodyWindowHandlers", BODY_WINDOW_HANDLERS.to_vec())?;
    crate::js::host_fn::register_host_fns!(
        crate::js::bridge::object(ctx)?,
        ctx,
        [
            ("__tbGetNodeHandler", 2, wrap_get_node_handler),
            ("__tbSetNodeHandler", 3, wrap_set_node_handler),
            (
                "__tbGetWindowReflectingHandler",
                2,
                wrap_get_window_reflecting_handler
            ),
            (
                "__tbSetWindowReflectingHandler",
                3,
                wrap_set_window_reflecting_handler
            ),
            ("__tbGetWindowHandler", 1, wrap_get_window_handler),
            ("__tbSetWindowHandler", 2, wrap_set_window_handler),
        ],
    );
    install_brands(ctx)?;
    node::install(ctx)?;
    range::install(ctx)?;
    Class::<JsAttr>::define(&globals)?;
    install_collection_brand(ctx)?;

    let document_id = world.borrow().with_main_document(|parsed| NodeId {
        document: parsed.id,
        node: parsed.document.base.root_node().id,
    });
    if let Some(id) = document_id {
        globals.set("document", wrap_node(ctx, id)?)?;
        // https://html.spec.whatwg.org/multipage/webappapis.html#event-handler-content-attributes
        attributes::install_parsed_handlers(ctx, id, HandlerUpdate::IfAbsent)?;
    }

    install_location(ctx, &globals, world)?;
    globals.set("window", globals.clone())?;
    globals.set("self", globals.clone())?;
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-frames
    globals.set("frames", globals.clone())?;
    globals.set("opener", Value::new_null(ctx.clone()))?;
    crate::js::bridge::object(ctx)?.set("__tbIsWorker", false)?;
    install_worker_constructor_hosts(ctx, world)?;
    Ok(())
}

// https://tc39.es/ecma262/#sec-isproxy
fn is_proxy(value: Value<'_>) -> bool {
    value.is_proxy()
}

fn install_host_functions(ctx: &Ctx<'_>) -> Result<()> {
    let bridge = crate::js::bridge::object(ctx)?;
    crate::js::host_fn::register_host_fns!(
        bridge,
        ctx,
        [
            ("__tbIsProxy", 1, wrap_is_proxy),
            ("__tbIdentity", 0, wrap_identity),
            ("__tbLanguages", 0, wrap_languages),
            ("__tbUserAgent", 0, wrap_user_agent),
            ("__tbNavigatorPlatform", 0, wrap_navigator_platform),
            ("__tbFullyActive", 0, wrap_fully_active),
            ("__tbEmulation", 0, wrap_emulation),
            ("__tbMatchMedia", 1, wrap_match_media),
            ("__tbMaxTouchPoints", 0, wrap_max_touch_points),
            ("__tb_deliver_mutations", 0, wrap_deliver_mutations),
            (
                "__tb_update_selectedcontents",
                0,
                wrap_update_selectedcontents
            ),
            ("__tb_viewport_size", 0, wrap_viewport_size),
            ("__tb_device_pixel_ratio", 0, wrap_device_pixel_ratio),
            ("__tb_construct", 1, wrap_construct_node),
            ("__tb_construct_in_frame", 2, wrap_construct_node_in_frame),
            ("__tb_resolved_style", 3, wrap_resolved_style),
            ("__tb_has_computed_style", 1, wrap_has_computed_style),
            ("__tb_parse_pseudo_element", 1, wrap_parse_pseudo_element),
            ("__tb_computed_style_names", 2, wrap_computed_style_names),
            ("__tbMarkHTMLDDA", 1, wrap_mark_html_dda),
        ],
    );
    node::scrolling::install(ctx)?;
    crate::js::host_fn::register_host_fns!(
        crate::js::bridge::object(ctx)?,
        ctx,
        [
            ("__tbGetHTML", 3, wrap_get_html_host),
            ("__tbSetHTMLUnsafe", 3, wrap_set_html_unsafe_host),
            ("__tbInsertHTMLUnsafe", 4, wrap_insert_html_unsafe_host),
        ],
    );
    parsing::install_xhr_parse(ctx)?;
    parsing::install_document_parse(ctx)?;
    cssom_host::install(ctx)?;
    origin::install(ctx)?;
    selection::install(ctx)?;
    pointer::install(ctx)?;
    Ok(())
}

// https://drafts.csswg.org/cssom/#resolved-values
fn resolved_style<'js>(
    ctx: Ctx<'js>,
    element: Value<'js>,
    property: rquickjs::String<'js>,
    pseudo: i32,
) -> String {
    let Ok(world) = world(&ctx) else {
        return String::new();
    };
    let Some(id) = host_node_id(&ctx, &element) else {
        return String::new();
    };
    let property = property.to_string().unwrap_or_default();
    let world = world.borrow();
    let Some(mut parsed) = world.document_mut(id) else {
        return String::new();
    };
    let base = &mut parsed.document.base;
    // https://drafts.csswg.org/cssom/#dom-window-getcomputedstyle
    base.resolve_if_needed(world.runtime.animation_seconds());
    match computed_pseudo_element(pseudo) {
        Some(pseudo) => base.resolved_pseudo_style_value(id.node, pseudo, &property),
        None if pseudo != 0 => String::new(),
        None => base.resolved_style_value(id.node, &property),
    }
}

fn computed_pseudo_element(code: i32) -> Option<servo_style::selector_parser::PseudoElement> {
    use servo_style::selector_parser::PseudoElement;
    match code {
        1 => Some(PseudoElement::Before),
        2 => Some(PseudoElement::After),
        3 => Some(PseudoElement::Selection),
        4 => Some(PseudoElement::FirstLine),
        5 => Some(PseudoElement::FirstLetter),
        7 => Some(PseudoElement::Placeholder),
        _ => None,
    }
}

// https://drafts.csswg.org/selectors-4/#typedef-pseudo-element-selector
fn parse_pseudo_element(text: String) -> i32 {
    use layout::ComputedPseudoElement;
    use servo_style::selector_parser::PseudoElement;
    match layout::parse_computed_pseudo_element(&text) {
        ComputedPseudoElement::Cascaded(PseudoElement::Before) => 1,
        ComputedPseudoElement::Cascaded(PseudoElement::After) => 2,
        ComputedPseudoElement::Cascaded(PseudoElement::Selection) => 3,
        ComputedPseudoElement::Cascaded(PseudoElement::FirstLine) => 4,
        ComputedPseudoElement::Cascaded(PseudoElement::FirstLetter) => 5,
        ComputedPseudoElement::Cascaded(PseudoElement::Placeholder) => 7,
        ComputedPseudoElement::Unsupported => 6,
        ComputedPseudoElement::Cascaded(_) | ComputedPseudoElement::Invalid => -1,
    }
}

// https://drafts.csswg.org/cssom/#dom-cssstyledeclaration-length
fn computed_style_names<'js>(
    ctx: Ctx<'js>,
    element: Value<'js>,
    pseudo: i32,
) -> Result<Array<'js>> {
    let array = Array::new(ctx.clone())?;
    let Ok(world) = world(&ctx) else {
        return Ok(array);
    };
    let Some(id) = host_node_id(&ctx, &element) else {
        return Ok(array);
    };
    let world = world.borrow();
    let Some(parsed) = world.document(id) else {
        return Ok(array);
    };
    let names = parsed
        .document
        .base
        .computed_style_property_names(id.node, computed_pseudo_element(pseudo));
    for (index, name) in names.into_iter().enumerate() {
        array.set(index, name)?;
    }
    Ok(array)
}

// https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#htmlallcollection
fn mark_html_dda(object: rquickjs::Object<'_>) {
    object.set_is_html_dda();
}

// https://drafts.csswg.org/cssom/#dom-window-getcomputedstyle
fn has_computed_style<'js>(ctx: Ctx<'js>, element: Value<'js>) -> bool {
    let Ok(world) = world(&ctx) else {
        return false;
    };
    let Some(id) = host_node_id(&ctx, &element) else {
        return false;
    };
    {
        let world = world.borrow();
        let Some(mut parsed) = world.document_mut(id) else {
            return false;
        };
        let base = &mut parsed.document.base;
        // https://drafts.csswg.org/cssom/#dom-window-getcomputedstyle
        base.resolve_if_needed(world.runtime.animation_seconds());
        if !crate::dom::tree::is_connected(base, id.node)
            || !crate::dom::tree::is_in_flat_tree(base, id.node)
        {
            return false;
        }
    }
    // https://dom.spec.whatwg.org/#concept-document-bc
    let Some(owner) = owning_world(&ctx, id) else {
        return false;
    };
    let has_context = owner.borrow().main_document_id() == Some(id.document_id());
    if !has_context {
        return false;
    }
    // https://html.spec.whatwg.org/multipage/rendering.html#being-rendered
    let Some(container) = owner.borrow().container() else {
        return true;
    };
    let world = world.borrow();
    let Some(mut parsed) = world.document_mut(container) else {
        return false;
    };
    let base = &mut parsed.document.base;
    base.resolve_if_needed(world.runtime.animation_seconds());
    base.styles()
        .stylo_data(container.node)
        .and_then(layout::node::StyloData::get)
        .and_then(|data| {
            data.styles
                .get_primary()
                .map(|styles| styles.get_box().get_display().is_none())
        })
        .is_some_and(|display_none| !display_none)
}

// https://drafts.csswg.org/cssom-view/#dom-window-innerwidth
fn viewport_size(ctx: Ctx<'_>) -> Vec<f64> {
    let viewport = world(&ctx)
        .ok()
        .map_or(crate::engine::DEFAULT_VIEWPORT, |world| {
            world.borrow().win().viewport.get()
        });
    vec![f64::from(viewport.width), f64::from(viewport.height)]
}

// https://drafts.csswg.org/cssom-view/#dom-window-devicepixelratio
fn device_pixel_ratio(ctx: Ctx<'_>) -> f64 {
    world(&ctx)
        .ok()
        .map_or(crate::protocol::DeviceScaleFactor::DEFAULT, |world| {
            world.borrow().win().viewport.get().device_scale_factor
        })
        .get()
}

// https://drafts.csswg.org/cssom-view/#dom-window-matchmedia
// https://drafts.csswg.org/mediaqueries-5/#evaluating
fn match_media(ctx: Ctx<'_>, query: String) -> bool {
    let Ok(world) = world(&ctx) else {
        return false;
    };
    let world = world.borrow();
    let trimmed = query.trim();
    if let Some(inner) = trimmed
        .strip_prefix('(')
        .and_then(|rest| rest.strip_suffix(')'))
        && !inner.contains('(')
        && !inner.contains(')')
    {
        let (name, value) = match inner.split_once(':') {
            Some((name, value)) => (
                name.trim().to_ascii_lowercase(),
                value.trim().to_ascii_lowercase(),
            ),
            None => (inner.trim().to_ascii_lowercase(), String::new()),
        };
        let emulation = world.runtime.emulation.borrow();
        if name == "forced-colors" {
            return match value.as_str() {
                "" | "active" => emulation.forced_colors.is_some(),
                "none" => emulation.forced_colors.is_none(),
                _ => false,
            };
        }
        if !matches!(
            name.as_str(),
            "prefers-color-scheme"
                | "prefers-contrast"
                | "prefers-reduced-motion"
                | "prefers-reduced-transparency"
        ) && let Some(matched) = emulation.match_media_feature(&name, &value)
        {
            return matches!(matched, crate::protocol::MediaMatch::Matched);
        }
    }
    let Some(mut parsed) = world.main_document_mut() else {
        return false;
    };
    layout::parse_media_query(&query).matches(&mut parsed.document.base)
}

// https://w3c.github.io/pointerevents/#dom-navigator-maxtouchpoints
// https://w3c.github.io/webdriver-bidi/#webdriver-bidi-emulated-max-touch-points
fn max_touch_points(ctx: Ctx<'_>) -> f64 {
    world(&ctx).ok().map_or(0.0, |world| {
        world
            .borrow()
            .runtime
            .emulation
            .borrow()
            .max_touch_points
            .map_or(0.0, f64::from)
    })
}

// https://wicg.github.io/ua-client-hints/#http-ua-hints
fn identity(ctx: Ctx<'_>) -> Result<Object<'_>> {
    world(&ctx)?.borrow().runtime.with_identity(|identity| {
        let identity = identity.as_identity();
        let object = Object::new(ctx.clone())?;
        object.set("userAgent", identity.user_agent.as_str().to_owned())?;
        object.set("platform", identity.platform.clone())?;
        object.set("platformVersion", identity.platform_version.clone())?;
        object.set("architecture", identity.architecture.clone())?;
        object.set("model", identity.model.clone())?;
        object.set("mobile", identity.mobile)?;
        object.set("bitness", identity.bitness.clone())?;
        object.set("wow64", identity.wow64)?;
        object.set("formFactors", identity.form_factors.clone())?;
        object.set("navigatorPlatform", identity.navigator_platform.clone())?;
        object.set("languages", identity.languages.clone())?;
        object.set("vendor", identity.vendor.clone())?;
        object.set("productSub", identity.product_sub.clone())?;
        object.set("geckoCompat", identity.is_gecko_compatibility_mode())?;
        object.set("brands", brand_array(&ctx, &identity.brands)?)?;
        object.set(
            "fullVersionList",
            brand_array(&ctx, &identity.full_version_list)?,
        )?;
        Ok(object)
    })
}

// https://html.spec.whatwg.org/multipage/system-state.html#dom-navigator-languages
// https://w3c.github.io/webdriver-bidi/#webdriver-bidi-emulated-language
fn languages(ctx: Ctx<'_>) -> Result<Vec<String>> {
    Ok(world(&ctx)?
        .borrow()
        .runtime
        .with_identity(|identity| identity.as_identity().languages.clone()))
}

// https://html.spec.whatwg.org/multipage/system-state.html#dom-navigator-useragent
fn user_agent(ctx: Ctx<'_>) -> Result<String> {
    Ok(world(&ctx)?
        .borrow()
        .runtime
        .with_identity(|identity| identity.as_identity().user_agent.as_str().to_owned()))
}

// https://html.spec.whatwg.org/multipage/system-state.html#dom-navigator-platform
fn navigator_platform(ctx: Ctx<'_>) -> Result<String> {
    Ok(world(&ctx)?
        .borrow()
        .runtime
        .with_identity(|identity| identity.as_identity().navigator_platform.clone()))
}

// https://html.spec.whatwg.org/multipage/document-sequences.html#fully-active
fn fully_active(ctx: Ctx<'_>) -> Result<bool> {
    Ok(world(&ctx)?.borrow().has_browsing_context())
}

// https://w3c.github.io/webdriver-bidi/#module-emulation
fn emulation(ctx: Ctx<'_>) -> Result<Object<'_>> {
    let emulation = world(&ctx)?.borrow().runtime.emulation.borrow().clone();
    let object = Object::new(ctx.clone())?;
    object.set("scriptingDisabled", emulation.scripting_disabled)?;
    object.set("offline", emulation.offline)?;
    let geolocation = match emulation.geolocation {
        None => Value::new_null(ctx.clone()),
        Some(crate::protocol::GeolocationEmulation::PositionUnavailable) => {
            let error = Object::new(ctx.clone())?;
            error.set("unavailable", true)?;
            error.into_value()
        }
        Some(crate::protocol::GeolocationEmulation::Position(coords)) => {
            let position = Object::new(ctx.clone())?;
            position.set("latitude", coords.latitude.get())?;
            position.set("longitude", coords.longitude.get())?;
            position.set("accuracy", coords.accuracy.get())?;
            for (name, value) in [
                ("altitude", coords.altitude),
                ("altitudeAccuracy", coords.altitude_accuracy),
                ("heading", coords.heading),
                ("speed", coords.speed),
            ] {
                let value = match value {
                    Some(number) => Value::new_float(ctx.clone(), number.get()),
                    None => Value::new_null(ctx.clone()),
                };
                position.set(name, value)?;
            }
            position.into_value()
        }
    };
    object.set("geolocation", geolocation)?;
    let orientation = match emulation.screen_orientation {
        None => Value::new_null(ctx.clone()),
        Some(orientation) => {
            let value = Object::new(ctx.clone())?;
            value.set("type", orientation.kind.as_str())?;
            value.set("angle", orientation.angle)?;
            value.into_value()
        }
    };
    object.set("screenOrientation", orientation)?;
    let forced_colors = match emulation.forced_colors {
        Some(theme) => rquickjs::String::from_str(ctx.clone(), theme.as_str())?.into_value(),
        None => Value::new_null(ctx.clone()),
    };
    object.set("forcedColors", forced_colors)?;
    Ok(object)
}

fn brand_array<'js>(ctx: &Ctx<'js>, brands: &[net::Brand]) -> Result<Array<'js>> {
    let array = Array::new(ctx.clone())?;
    for (index, brand) in brands.iter().enumerate() {
        let entry = Object::new(ctx.clone())?;
        entry.set("brand", brand.brand.clone())?;
        entry.set("version", brand.version.clone())?;
        array.set(index, entry)?;
    }
    Ok(array)
}

fn capture_host_primitives<'js>(
    ctx: &Ctx<'js>,
    globals: &Object<'js>,
    world: &Rc<RefCell<World>>,
) -> Result<()> {
    let number: Function = globals.get("Number")?;
    let boolean: Function = globals.get("Boolean")?;
    let eval_error: Function = globals.get("EvalError")?;
    let reflect: Object = globals.get("Reflect")?;
    let reflect_set: Function = reflect.get("set")?;
    let deliver: Function = crate::js::bridge::object(ctx)?.get("__tb_deliver_mutations")?;
    let update_selectedcontents: Function =
        crate::js::bridge::object(ctx)?.get("__tb_update_selectedcontents")?;
    let weak_ref: Constructor = globals.get("WeakRef")?;
    let weak_ref_prototype: Object = weak_ref.get("prototype")?;
    let weak_ref_deref: Function = weak_ref_prototype.get("deref")?;
    let mut world = world.borrow_mut();
    world.handles.weak_references = Some(WeakReferences {
        constructor: Persistent::save(ctx, weak_ref),
        deref: Persistent::save(ctx, weak_ref_deref),
    });
    world.handles.pristine_number = Some(Persistent::save(ctx, number));
    world.handles.pristine_boolean = Some(Persistent::save(ctx, boolean));
    world.handles.pristine_eval_error = Some(Persistent::save(ctx, eval_error));
    world.handles.pristine_reflect_set = Some(Persistent::save(ctx, reflect_set));
    world.handles.pristine_queue_microtask = globals
        .get::<_, Function>("queueMicrotask")
        .ok()
        .map(|queue| Persistent::save(ctx, queue));
    world.handles.deliver_mutations_fn = Some(Persistent::save(ctx, deliver));
    world.handles.update_selectedcontents_fn = Some(Persistent::save(ctx, update_selectedcontents));
    Ok(())
}

pub(crate) fn host_node_id<'js>(_ctx: &Ctx<'js>, value: &Value<'js>) -> Option<NodeId> {
    // https://webidl.spec.whatwg.org/#es-platform-objects
    if value.is_proxy() {
        return None;
    }
    let object = value.as_object()?;
    let node = object.as_class::<JsNode>()?;
    Some(node.borrow().node_id())
}

// https://w3c.github.io/webdriver/#elements
pub(super) fn webdriver_element(ctx: Ctx<'_>, remote_id: f64) -> Result<Value<'_>> {
    let Some(remote) = crate::js::bridge::enforce_range_u64(remote_id) else {
        return Ok(Value::new_null(ctx));
    };
    let world = world(&ctx)?;
    let Some(node) = world.borrow().node_for_remote(remote) else {
        return Ok(Value::new_null(ctx));
    };
    let valid = world.borrow().document(node).is_some_and(|parsed| {
        let base = &parsed.document.base;
        crate::dom::tree::is_connected(base, node.node)
            && base.get_node(node.node).is_some_and(|node| {
                matches!(
                    node.data,
                    NodeData::Element(_) | NodeData::ShadowRoot { .. }
                )
            })
    });
    if !valid {
        return Ok(Value::new_null(ctx));
    }
    wrap_node(&ctx, node)
}

// https://w3c.github.io/webdriver-bidi/#get-or-create-a-node-reference
pub(super) fn webdriver_node_reference<'js>(
    ctx: Ctx<'js>,
    value: Value<'js>,
) -> Result<Value<'js>> {
    let Some(node) = host_node_id(&ctx, &value) else {
        return Ok(Value::new_null(ctx));
    };
    let remote = world(&ctx)?.borrow_mut().remote_id(node);
    Ok(Value::new_number(ctx, crate::js::bridge::js_number(remote)))
}

// https://w3c.github.io/webdriver-bidi/#deserialize-shared-reference
pub(super) fn webdriver_node(ctx: Ctx<'_>, remote_id: f64) -> Result<Value<'_>> {
    let Some(remote) = crate::js::bridge::enforce_range_u64(remote_id) else {
        return Ok(Value::new_null(ctx));
    };
    let world = world(&ctx)?;
    let Some(node) = world.borrow().node_for_remote(remote) else {
        return Ok(Value::new_null(ctx));
    };
    let exists = world
        .borrow()
        .document(node)
        .is_some_and(|parsed| parsed.document.base.get_node(node.node).is_some());
    if !exists {
        return Ok(Value::new_null(ctx));
    }
    wrap_node(&ctx, node)
}

pub(crate) use node::element::{
    bounding_rect, element_client_quads, element_client_rects, quads_bounds, with_boxes,
};

// https://drafts.csswg.org/cssom-view/#dom-document-elementfrompoint
#[expect(
    clippy::cast_possible_truncation,
    reason = "Blitz layout is f32; a point inside the viewport is exactly representable"
)]
pub(crate) fn element_at_point(world: &World, document: NodeId, x: f64, y: f64) -> Option<NodeId> {
    let mut parsed = world.document_mut(document)?;
    crate::render::resolve_until_settled(
        &mut parsed.document.base,
        world.runtime.animation_seconds(),
    );
    parsed
        .document
        .base
        .element_from_point(x as f32, y as f32)
        .map(|node| NodeId {
            document: document.document,
            node,
        })
}

// https://drafts.csswg.org/cssom-view/#dom-document-elementsfrompoint
#[expect(
    clippy::cast_possible_truncation,
    reason = "Blitz layout is f32; a point inside the viewport is exactly representable"
)]
pub(crate) fn elements_at_point(world: &World, document: NodeId, x: f64, y: f64) -> Vec<NodeId> {
    let Some(mut parsed) = world.document_mut(document) else {
        return Vec::new();
    };
    crate::render::resolve_until_settled(
        &mut parsed.document.base,
        world.runtime.animation_seconds(),
    );
    parsed
        .document
        .base
        .elements_from_point(x as f32, y as f32)
        .into_iter()
        .map(|node| NodeId {
            document: document.document,
            node,
        })
        .collect()
}

pub(super) fn element_at_point_ctx(
    ctx: &Ctx<'_>,
    document: NodeId,
    x: f64,
    y: f64,
) -> Result<Option<NodeId>> {
    let world = world_for_node(ctx, document)?;
    Ok(element_at_point(&world.borrow(), document, x, y))
}

pub(super) fn rect_object<'js>(
    ctx: &Ctx<'js>,
    left: f64,
    top: f64,
    width: f64,
    height: f64,
) -> Result<Object<'js>> {
    let object = Object::new(ctx.clone())?;
    object.set("x", left)?;
    object.set("y", top)?;
    object.set("width", width)?;
    object.set("height", height)?;
    object.set("top", top)?;
    object.set("left", left)?;
    object.set("right", left + width)?;
    object.set("bottom", top + height)?;
    Ok(object)
}

// https://dom.spec.whatwg.org/#concept-node-adopt
pub(super) fn retarget_wrapper(ctx: &Ctx<'_>, from: NodeId, to: NodeId) -> Result<()> {
    let world_rc = world(ctx)?;
    if let Some(source) = world_rc.borrow().owner_world(from) {
        world_rc
            .borrow()
            .registry()
            .borrow_mut()
            .stamp_creation_realm(from, &source);
    }
    world_rc
        .borrow()
        .registry()
        .borrow_mut()
        .rekey_wrapper(from, to);
    world_rc.borrow_mut().rekey_input_files(from, to);
    let (shared, own) = {
        let world = world_rc.borrow();
        (
            Rc::clone(&world.runtime.wrappers),
            Rc::clone(&world.wrappers),
        )
    };
    retarget_cached_wrapper(ctx, &shared, from, to)?;
    if !Rc::ptr_eq(&shared, &own) {
        retarget_cached_wrapper(ctx, &own, from, to)?;
    }
    Ok(())
}

// https://dom.spec.whatwg.org/#concept-node-adopt
fn retarget_cached_wrapper(
    ctx: &Ctx<'_>,
    wrappers: &NodeWrappers,
    from: NodeId,
    to: NodeId,
) -> Result<()> {
    wrappers.rekey(from, to);
    let Some(saved) = wrappers.get(to) else {
        return Ok(());
    };
    let class = Class::<JsNode>::from_js(ctx, saved.restore(ctx)?)?;
    class.borrow().handle.set(Handle(to));
    Ok(())
}

pub(crate) fn wrap_node<'js>(ctx: &Ctx<'js>, id: NodeId) -> Result<Value<'js>> {
    let world = world(ctx)?;
    let wrappers = Rc::clone(&world.borrow().wrappers);
    if let Some(saved) = wrappers.get(id) {
        return saved.restore(ctx);
    }
    // https://webidl.spec.whatwg.org/#internally-create-a-new-object-implementing-the-interface — building the realm of the document wraps its nodes, so it comes before the wrapper is made.
    if let Some(creator) = node_creator(&world, id) {
        build_realm(ctx, &creator)?;
        if let Some(saved) = wrappers.get(id) {
            return saved.restore(ctx);
        }
    }
    let slot = wrappers.issue_slot();
    let serial = slot.serial();
    let value = instantiate_node(ctx, id, slot)?;
    wrappers.insert(id, serial, Persistent::save(ctx, value.clone()));
    Ok(value)
}

// https://webidl.spec.whatwg.org/#internally-create-a-new-object-implementing-the-interface — an object of a document belongs to the realm of its window, so making one is a use of that window.
pub(crate) fn build_realm(ctx: &Ctx<'_>, world: &Rc<RefCell<World>>) -> Result<()> {
    World::realm(world)
        .map(drop)
        .map_err(|error| Exception::throw_internal(ctx, &error.to_string()))
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element:html-element-removing-steps
// https://github.com/whatwg/html/issues/10194
pub(crate) fn destroy_child_navigables(ctx: &Ctx<'_>, containers: &[NodeId]) -> Result<()> {
    if containers.is_empty() {
        return Ok(());
    }
    let world = world(ctx)?;
    for container in containers {
        let Some(frame) = world.borrow().frame_for_container(*container) else {
            continue;
        };
        let child = world.borrow().frame_world(frame);
        if let Some(child) = &child {
            fire_frame_unload(child);
        }
        let shared = world.borrow().shared();
        let mut shared = shared.lock();
        if shared.tree.frame_for_container(*container) == Some(frame) {
            shared.remove_child_navigable(frame, *container);
        }
        drop(shared);
        if let Some(child) = child
            && let Some(mut parsed) = child.borrow().main_document_mut()
        {
            parsed.document.drop_rendering_state();
        }
    }
    Ok(())
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#unload
fn fire_frame_unload(world: &Rc<RefCell<World>>) {
    let Some(context) = world.borrow().realm_context.clone() else {
        return;
    };
    context.with(|realm_ctx| {
        if let Err(error) = crate::js::events::fire_document_unload(&realm_ctx) {
            host::report_callback_error(&realm_ctx, &error);
        }
    });
}

// https://html.spec.whatwg.org/multipage/window-object.html#windowproxy-get
pub(crate) fn realm_window<'js>(
    ctx: &Ctx<'js>,
    world: &Rc<RefCell<World>>,
) -> Result<Option<Object<'js>>> {
    build_realm(ctx, world)?;
    let window = world.borrow().window_object();
    window.map(|window| window.restore(ctx)).transpose()
}

pub(super) fn wrap_new_document<'js>(ctx: &Ctx<'js>, parsed: crate::Parsed) -> Result<Value<'js>> {
    wrap_new_document_in_world(ctx, parsed, &world(ctx)?)
}

// https://dom.spec.whatwg.org/#create-a-document
pub(super) fn wrap_new_document_in_world<'js>(
    ctx: &Ctx<'js>,
    parsed: crate::Parsed,
    world_rc: &Rc<RefCell<World>>,
) -> Result<Value<'js>> {
    let root = world_rc.borrow_mut().add_document(parsed);
    let registry = world_rc.borrow().registry();
    registry
        .borrow_mut()
        .insert_document(root.document_id(), world_rc);
    wrap_node(ctx, root)
}

fn instantiate_node<'js>(ctx: &Ctx<'js>, id: NodeId, slot: WrapperSlot) -> Result<Value<'js>> {
    let brand = with_node_data(ctx, id, |data| match data {
        Some(NodeData::Document(_)) => Some(if document_is_xml_document(ctx, id) {
            "XMLDocument"
        } else if document_is_html_content(ctx, id) {
            "HTMLDocument"
        } else {
            "Document"
        }),
        Some(NodeData::Fragment { .. }) => Some("DocumentFragment"),
        Some(NodeData::ShadowRoot { .. }) => Some("ShadowRoot"),
        Some(NodeData::Element(element)) => Some(element_interface(&element.name)),
        Some(NodeData::Text(_)) => Some("Text"),
        Some(NodeData::CDataSection { .. }) => Some("CDATASection"),
        Some(NodeData::Comment { .. }) => Some("Comment"),
        Some(NodeData::ProcessingInstruction { .. }) => Some("ProcessingInstruction"),
        Some(NodeData::Doctype { .. }) => Some("DocumentType"),
        _ => None,
    })?;
    let Some(brand) = brand else {
        return Err(Exception::throw_type(ctx, "stale node"));
    };
    wrap_with_brand(ctx, id, brand, slot)
}

fn wrap_with_brand<'js>(
    ctx: &Ctx<'js>,
    id: NodeId,
    brand: &str,
    slot: WrapperSlot,
) -> Result<Value<'js>> {
    let value = JsNode {
        handle: std::cell::Cell::new(Handle(id)),
        legacy: std::cell::Cell::new(node::LegacyShape::of_brand(brand)),
        slot,
    };
    let prototype = match node_wrapper_prototype(ctx, id, brand)? {
        Some(prototype) => prototype,
        None => Class::<JsNode>::prototype(ctx)?
            .ok_or_else(|| Exception::throw_internal(ctx, "native Node class has no prototype"))?,
    };
    let class = host::instance_proto(value, prototype)?;
    Ok(Class::into_value(class))
}

// https://dom.spec.whatwg.org/#concept-node-adopt
// https://github.com/whatwg/dom/issues/977
// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element:html-element-insertion-steps
fn node_creator(world: &Rc<RefCell<World>>, id: NodeId) -> Option<Rc<RefCell<World>>> {
    if world.borrow().is_isolated() {
        return None;
    }
    let owner = world.borrow().owner_world(id);
    let registry = world.borrow().registry();
    if let Some(owner) = owner.as_ref() {
        registry.borrow_mut().stamp_creation_realm(id, owner);
    }
    let creator = registry.borrow().creation_realm(id);
    creator
        .or(owner)
        .filter(|creator| !Rc::ptr_eq(creator, world))
}

fn node_wrapper_prototype<'js>(
    ctx: &Ctx<'js>,
    id: NodeId,
    brand: &str,
) -> Result<Option<Object<'js>>> {
    let world = world(ctx)?;
    let prototype = node_creator(&world, id)
        .and_then(|creator| creator.borrow().brand(brand))
        .or_else(|| world.borrow().brand(brand));
    prototype
        .map(|prototype| prototype.restore(ctx))
        .transpose()
}

// https://html.spec.whatwg.org/multipage/dom.html#elements-in-the-dom:html-element
// https://w3c.github.io/mathml-core/#dom-mathmlelement
fn element_interface(name: &QualName) -> &'static str {
    if name.ns == crate::dom::tree::html_namespace() {
        html_element_interface(name.local.as_str())
    } else if name.ns == crate::dom::tree::svg_namespace() {
        "SVGElement"
    } else if name.ns == crate::dom::tree::mathml_namespace() {
        "MathMLElement"
    } else {
        "Element"
    }
}

// https://html.spec.whatwg.org/multipage/dom.html#elements-in-the-dom:html-element
const ELEMENT_INTERFACES: &[(&str, &str)] = &[
    ("a", "HTMLAnchorElement"),
    ("abbr", "HTMLElement"),
    ("acronym", "HTMLElement"),
    ("address", "HTMLElement"),
    ("area", "HTMLAreaElement"),
    ("article", "HTMLElement"),
    ("aside", "HTMLElement"),
    ("audio", "HTMLAudioElement"),
    ("b", "HTMLElement"),
    ("base", "HTMLBaseElement"),
    ("bdi", "HTMLElement"),
    ("bdo", "HTMLElement"),
    ("bgsound", "HTMLElement"),
    ("big", "HTMLElement"),
    ("blockquote", "HTMLQuoteElement"),
    ("body", "HTMLBodyElement"),
    ("br", "HTMLBRElement"),
    ("button", "HTMLButtonElement"),
    ("canvas", "HTMLCanvasElement"),
    ("caption", "HTMLTableCaptionElement"),
    ("center", "HTMLElement"),
    ("cite", "HTMLElement"),
    ("code", "HTMLElement"),
    ("col", "HTMLTableColElement"),
    ("colgroup", "HTMLTableColElement"),
    ("data", "HTMLDataElement"),
    ("datalist", "HTMLDataListElement"),
    ("dd", "HTMLElement"),
    ("del", "HTMLModElement"),
    ("details", "HTMLDetailsElement"),
    ("dfn", "HTMLElement"),
    ("dialog", "HTMLDialogElement"),
    ("dir", "HTMLDirectoryElement"),
    ("div", "HTMLDivElement"),
    ("dl", "HTMLDListElement"),
    ("dt", "HTMLElement"),
    ("embed", "HTMLEmbedElement"),
    ("fieldset", "HTMLFieldSetElement"),
    ("figcaption", "HTMLElement"),
    ("figure", "HTMLElement"),
    ("font", "HTMLFontElement"),
    ("footer", "HTMLElement"),
    ("form", "HTMLFormElement"),
    ("frame", "HTMLFrameElement"),
    ("frameset", "HTMLFrameSetElement"),
    ("h1", "HTMLHeadingElement"),
    ("h2", "HTMLHeadingElement"),
    ("h3", "HTMLHeadingElement"),
    ("h4", "HTMLHeadingElement"),
    ("h5", "HTMLHeadingElement"),
    ("h6", "HTMLHeadingElement"),
    ("head", "HTMLHeadElement"),
    ("header", "HTMLElement"),
    ("hgroup", "HTMLElement"),
    ("hr", "HTMLHRElement"),
    ("html", "HTMLHtmlElement"),
    ("i", "HTMLElement"),
    ("iframe", "HTMLIFrameElement"),
    ("img", "HTMLImageElement"),
    ("input", "HTMLInputElement"),
    ("ins", "HTMLModElement"),
    ("isindex", "HTMLElement"),
    ("kbd", "HTMLElement"),
    ("label", "HTMLLabelElement"),
    ("legend", "HTMLLegendElement"),
    ("li", "HTMLLIElement"),
    ("link", "HTMLLinkElement"),
    ("listing", "HTMLPreElement"),
    ("main", "HTMLElement"),
    ("map", "HTMLMapElement"),
    ("mark", "HTMLElement"),
    ("marquee", "HTMLMarqueeElement"),
    ("menu", "HTMLMenuElement"),
    ("meta", "HTMLMetaElement"),
    ("meter", "HTMLMeterElement"),
    ("nav", "HTMLElement"),
    ("nobr", "HTMLElement"),
    ("noframes", "HTMLElement"),
    ("noscript", "HTMLElement"),
    ("object", "HTMLObjectElement"),
    ("ol", "HTMLOListElement"),
    ("optgroup", "HTMLOptGroupElement"),
    ("option", "HTMLOptionElement"),
    ("output", "HTMLOutputElement"),
    ("p", "HTMLParagraphElement"),
    ("param", "HTMLParamElement"),
    ("picture", "HTMLPictureElement"),
    ("pre", "HTMLPreElement"),
    ("progress", "HTMLProgressElement"),
    ("q", "HTMLQuoteElement"),
    ("rp", "HTMLElement"),
    ("rt", "HTMLElement"),
    ("ruby", "HTMLElement"),
    ("s", "HTMLElement"),
    ("samp", "HTMLElement"),
    ("script", "HTMLScriptElement"),
    ("section", "HTMLElement"),
    ("select", "HTMLSelectElement"),
    ("selectedcontent", "HTMLSelectedContentElement"),
    ("small", "HTMLElement"),
    ("source", "HTMLSourceElement"),
    ("slot", "HTMLSlotElement"),
    ("spacer", "HTMLElement"),
    ("span", "HTMLSpanElement"),
    ("strike", "HTMLElement"),
    ("style", "HTMLStyleElement"),
    ("sub", "HTMLElement"),
    ("summary", "HTMLElement"),
    ("sup", "HTMLElement"),
    ("table", "HTMLTableElement"),
    ("tbody", "HTMLTableSectionElement"),
    ("td", "HTMLTableCellElement"),
    ("template", "HTMLTemplateElement"),
    ("textarea", "HTMLTextAreaElement"),
    ("tfoot", "HTMLTableSectionElement"),
    ("th", "HTMLTableCellElement"),
    ("thead", "HTMLTableSectionElement"),
    ("time", "HTMLTimeElement"),
    ("title", "HTMLTitleElement"),
    ("tr", "HTMLTableRowElement"),
    ("track", "HTMLTrackElement"),
    ("tt", "HTMLElement"),
    ("u", "HTMLElement"),
    ("ul", "HTMLUListElement"),
    ("unknown", "HTMLUnknownElement"),
    ("var", "HTMLElement"),
    ("video", "HTMLVideoElement"),
    ("wbr", "HTMLElement"),
    ("xmp", "HTMLPreElement"),
];

// https://html.spec.whatwg.org/multipage/dom.html#htmlmediaelement
pub(super) const ELEMENT_INTERFACE_PARENTS: &[(&str, &str)] = &[
    ("HTMLAudioElement", "HTMLMediaElement"),
    ("HTMLVideoElement", "HTMLMediaElement"),
];

pub(super) fn html_element_interface(local: &str) -> &'static str {
    if let Some((_, interface)) = ELEMENT_INTERFACES.iter().find(|(name, _)| *name == local) {
        return interface;
    }
    if local.contains('-') {
        return "HTMLElement";
    }
    "HTMLUnknownElement"
}

pub(super) fn make_weak<'js>(ctx: &Ctx<'js>, target: Value<'js>) -> Result<Value<'js>> {
    let ctor = world(ctx)?
        .borrow()
        .handles
        .weak_references
        .as_ref()
        .ok_or_else(|| Exception::throw_internal(ctx, "weak references are not initialized"))?
        .constructor
        .clone()
        .restore(ctx)?;
    ctor.construct((target,))
}

pub(super) fn deref_weak<'js>(
    ctx: &Ctx<'js>,
    saved: Persistent<Value<'static>>,
) -> Result<Option<Value<'js>>> {
    let weak = saved.restore(ctx)?;
    let object = weak
        .as_object()
        .ok_or_else(|| Exception::throw_type(ctx, "weak wrapper"))?;
    let deref = world(ctx)?
        .borrow()
        .handles
        .weak_references
        .as_ref()
        .ok_or_else(|| Exception::throw_internal(ctx, "weak references are not initialized"))?
        .deref
        .clone()
        .restore(ctx)?;
    let value: Value = deref.call((This(object.clone()),))?;
    if value.is_undefined() {
        Ok(None)
    } else {
        Ok(Some(value))
    }
}

fn install_brands(ctx: &Ctx<'_>) -> Result<()> {
    crate::js::bridge::evaluate_shim(ctx, &crate::js::shims::BRANDS)?;
    let table: Object = crate::js::bridge::object(ctx)?.get("__tb_brandTable")?;
    let entries = table
        .props::<String, Object>()
        .collect::<Result<Vec<(String, Object)>>>()?;
    // https://html.spec.whatwg.org/multipage/dom.html#elements-in-the-dom
    let defined: std::collections::HashSet<&str> =
        entries.iter().map(|(name, _)| name.as_str()).collect();
    let missing: std::collections::BTreeSet<&str> = ELEMENT_INTERFACES
        .iter()
        .map(|(_, interface)| *interface)
        .filter(|interface| !defined.contains(interface))
        .collect();
    if !missing.is_empty() {
        let message = format!("brands: missing element prototypes: {missing:?}");
        return Err(Exception::throw_internal(ctx, message.as_str()));
    }
    for (name, proto) in entries {
        world(ctx)?
            .borrow_mut()
            .intern_brand(name, Persistent::save(ctx, proto));
    }
    crate::js::bridge::object(ctx)?.remove("__tb_brandTable")?;
    Ok(())
}

pub(crate) fn try_world(ctx: &Ctx<'_>) -> Option<Rc<RefCell<World>>> {
    REALM_WORLDS.with(|worlds| {
        worlds
            .borrow()
            .get(&(ctx.as_raw().as_ptr() as usize))
            .and_then(Weak::upgrade)
    })
}

pub(crate) fn world(ctx: &Ctx<'_>) -> Result<Rc<RefCell<World>>> {
    try_world(ctx).ok_or_else(|| Exception::throw_internal(ctx, "missing JS world"))
}

pub(crate) fn world_for_node(ctx: &Ctx<'_>, id: NodeId) -> Result<Rc<RefCell<World>>> {
    owning_world(ctx, id).ok_or_else(|| Exception::throw_type(ctx, "stale node"))
}

// https://html.spec.whatwg.org/multipage/webappapis.html#concept-relevant-realm — adopting a node into another document does not change its realm
pub(crate) fn relevant_world(ctx: &Ctx<'_>, id: NodeId) -> Option<Rc<RefCell<World>>> {
    let registry = realm_registry(ctx).ok()?;
    let registry = registry.borrow();
    registry
        .creation_realm(id)
        .or_else(|| registry.owner_world(id))
}

pub(crate) fn owning_world(ctx: &Ctx<'_>, id: NodeId) -> Option<Rc<RefCell<World>>> {
    realm_registry(ctx).ok()?.borrow().owner_world(id)
}

// https://drafts.csswg.org/cssom-view/#dom-element-scrolltop
pub(crate) fn active_world(ctx: &Ctx<'_>, id: NodeId) -> Option<Rc<RefCell<World>>> {
    let world = owning_world(ctx, id)?;
    if world.borrow().main_document_id() != Some(id.document) {
        return None;
    }
    Some(world)
}

pub(super) fn node_is_shadow_root(ctx: &Ctx<'_>, id: NodeId) -> Result<bool> {
    with_node_data(ctx, id, |data| {
        matches!(data, Some(NodeData::ShadowRoot { .. }))
    })
}

pub(super) fn with_node_data<T>(
    ctx: &Ctx<'_>,
    id: NodeId,
    read: impl FnOnce(Option<&NodeData>) -> T,
) -> Result<T> {
    let owner = world_for_node(ctx, id)?;
    let parsed = owner.borrow();
    let Some(parsed) = parsed.document(id) else {
        return Err(Exception::throw_type(ctx, "no document"));
    };
    Ok(read(
        parsed
            .document
            .base
            .get_node(id.node)
            .map(|node| &node.data),
    ))
}

pub(crate) fn character_data(ctx: &Ctx<'_>, id: NodeId) -> Result<crate::dom_string::DomString> {
    let owner = world_for_node(ctx, id)?;
    let parsed = owner.borrow();
    let Some(parsed) = parsed.document(id) else {
        return Err(Exception::throw_type(ctx, "no document"));
    };
    Ok(parsed.document.character_data(id.node))
}

pub(super) fn attribute_value(ctx: &Ctx<'_>, id: NodeId, local: &str) -> Result<String> {
    let owner = world_for_node(ctx, id)?;
    Ok(owner
        .borrow()
        .document(id)
        .and_then(|parsed| {
            crate::dom::tree::attr(&parsed.document.base, id.node, local).map(str::to_owned)
        })
        .unwrap_or_default())
}

// https://dom.spec.whatwg.org/#concept-cd-replace
pub(super) fn replace_character_data(
    ctx: &Ctx<'_>,
    id: NodeId,
    offset: u32,
    count: u32,
    data: &crate::dom_string::DomString,
) -> Result<()> {
    replace_character_data_inner(ctx, id, offset, count, data)
}

pub(super) fn set_character_data(
    ctx: &Ctx<'_>,
    id: NodeId,
    data: &crate::dom_string::DomString,
) -> Result<()> {
    replace_character_data_inner(ctx, id, 0, u32::MAX, data)
}

// https://dom.spec.whatwg.org/#update-data-from-attributes
pub(super) fn set_pi_attributes(
    ctx: &Ctx<'_>,
    id: NodeId,
    attributes: Vec<(String, String)>,
) -> Result<()> {
    let owner = world_for_node(ctx, id)?;
    let owner = owner.borrow();
    let Some(mut parsed) = owner.document_mut(id) else {
        return Ok(());
    };
    if !parsed
        .document
        .base
        .get_node(id.node)
        .is_some_and(|node| matches!(node.data, NodeData::ProcessingInstruction { .. }))
    {
        return Ok(());
    }
    let old_value = parsed.document.character_data(id.node);
    let old_length = old_value.units().len();
    let data = crate::dom_string::DomString::from(
        parsed
            .document
            .base
            .mutate()
            .set_processing_instruction_attributes(id.node, attributes),
    );
    crate::dom::range::adjust_for_replace_data(
        &mut parsed.document.side.ranges,
        id,
        0,
        u32::try_from(old_length).unwrap_or(u32::MAX),
        u32::try_from(data.units().len()).unwrap_or(u32::MAX),
    );
    parsed
        .document
        .record(crate::documents::JournalEntry::CharacterData {
            target: id,
            old_value,
        });
    drop(parsed);
    drop(owner);
    schedule_mutation_delivery(ctx)
}

fn write_character_data(
    base: &mut layout::BaseDocument,
    id: NodeId,
    data: crate::dom_string::DomString,
) -> bool {
    let Some(node) = base.get_node(id.node) else {
        return false;
    };
    match &node.data {
        NodeData::Text(_) => {
            base.mutate().set_node_text_dom(id.node, data);
            true
        }
        NodeData::Comment { .. } => {
            base.snapshot_node_state_only(id.node);
            base.get_node_mut(id.node)
                .and_then(|node| match &mut node.data {
                    NodeData::Comment { contents } => Some(contents),
                    _ => None,
                })
                .is_some_and(|contents| {
                    *contents = data;
                    true
                })
        }
        NodeData::ProcessingInstruction { .. } => {
            base.snapshot_node_state_only(id.node);
            // https://www.w3.org/TR/xml-stylesheet/#dt-parsing
            base.mutate()
                .set_processing_instruction_data_dom(id.node, data);
            true
        }
        NodeData::CDataSection { .. } => {
            base.snapshot_node_state_only(id.node);
            base.get_node_mut(id.node)
                .and_then(|node| match &mut node.data {
                    NodeData::CDataSection { contents } => Some(contents),
                    _ => None,
                })
                .is_some_and(|contents| {
                    *contents = data;
                    true
                })
        }
        _ => false,
    }
}

fn replace_character_data_inner(
    ctx: &Ctx<'_>,
    id: NodeId,
    offset: u32,
    count: u32,
    data: &crate::dom_string::DomString,
) -> Result<()> {
    let owner = world_for_node(ctx, id)?;
    let owner = owner.borrow();
    let Some(mut parsed) = owner.document_mut(id) else {
        return Ok(());
    };
    let old_value = {
        let is_character_data = parsed.document.base.get_node(id.node).is_some_and(|node| {
            matches!(
                node.data,
                NodeData::Text(_)
                    | NodeData::Comment { .. }
                    | NodeData::ProcessingInstruction { .. }
                    | NodeData::CDataSection { .. }
            )
        });
        if !is_character_data {
            return Ok(());
        }
        parsed.document.character_data(id.node)
    };
    // https://dom.spec.whatwg.org/#concept-cd-replace
    let old_units = old_value.units().into_owned();
    let offset = (offset as usize).min(old_units.len());
    let count = (count as usize).min(old_units.len() - offset);
    let replacement = data.units().into_owned();
    let mut units = old_units;
    units.splice(offset..offset + count, replacement.iter().copied());
    let exact = crate::dom_string::DomString::from_utf16(units);
    if !write_character_data(&mut parsed.document.base, id, exact) {
        return Ok(());
    }
    crate::dom::range::adjust_for_replace_data(
        &mut parsed.document.side.ranges,
        id,
        u32::try_from(offset).unwrap_or(u32::MAX),
        u32::try_from(count).unwrap_or(u32::MAX),
        u32::try_from(replacement.len()).unwrap_or(u32::MAX),
    );
    parsed
        .document
        .record(crate::documents::JournalEntry::CharacterData {
            target: id,
            old_value,
        });
    drop(parsed);
    drop(owner);
    schedule_mutation_delivery(ctx)
}

// https://dom.spec.whatwg.org/#concept-cd-substring
pub(crate) fn character_data_offset(ctx: &Ctx<'_>, offset: u32, length: usize) -> Result<usize> {
    let offset = usize::try_from(offset).unwrap_or(usize::MAX);
    if offset > length {
        return Err(throw_dom(
            ctx,
            "IndexSizeError",
            "offset is outside the data",
        ));
    }
    Ok(offset)
}

pub(super) fn required_node<'js>(ctx: &Ctx<'js>, value: &Value<'js>) -> Result<NodeId> {
    host_node_id(ctx, value).ok_or_else(|| Exception::throw_type(ctx, "argument is not a Node"))
}

pub(super) fn child_value<'js>(ctx: &Ctx<'js>, id: Option<NodeId>) -> Result<Value<'js>> {
    match id {
        Some(id) => wrap_node(ctx, id),
        None => Ok(Value::new_null(ctx.clone())),
    }
}

pub(super) fn sibling_value<'js>(
    ctx: &Ctx<'js>,
    id: NodeId,
    direction: Sibling,
) -> Result<Value<'js>> {
    let world = world(ctx)?;
    let sibling = world.borrow().document(id).and_then(|parsed| {
        sibling(&parsed.document.base, id.node, direction).map(|node| NodeId {
            document: id.document,
            node,
        })
    });
    child_value(ctx, sibling)
}

// https://dom.spec.whatwg.org/#dom-nondocumenttypechildnode-nextelementsibling
pub(super) fn element_sibling_value<'js>(
    ctx: &Ctx<'js>,
    id: NodeId,
    direction: Sibling,
) -> Result<Value<'js>> {
    let world = world(ctx)?;
    let found = {
        let parsed = world.borrow();
        let Some(parsed) = parsed.document(id) else {
            return Ok(Value::new_null(ctx.clone()));
        };
        let base = &parsed.document.base;
        let mut cursor = sibling(base, id.node, direction);
        while let Some(next) = cursor {
            if is_element(&parsed.document.base, next) {
                break;
            }
            cursor = sibling(base, next, direction);
        }
        cursor.map(|node| NodeId {
            document: id.document,
            node,
        })
    };
    child_value(ctx, found)
}

pub(super) fn string_value<'js>(ctx: &Ctx<'js>, text: &str) -> Result<Value<'js>> {
    Ok(rquickjs::String::from_str(ctx.clone(), text)?.into_value())
}

pub(crate) fn refresh_document_global(ctx: &Ctx<'_>) -> Result<()> {
    let world = world(ctx)?;
    let document_id = world.borrow().with_main_document(|parsed| NodeId {
        document: parsed.id,
        node: parsed.document.base.root_node().id,
    });
    if let Some(id) = document_id {
        ctx.globals().set("document", wrap_node(ctx, id)?)?;
        // https://html.spec.whatwg.org/multipage/webappapis.html#event-handler-content-attributes
        attributes::install_parsed_handlers(ctx, id, HandlerUpdate::IfAbsent)?;
    }
    // https://w3c.github.io/ServiceWorker/#service-worker-client-concept
    crate::js::deferred::evaluated_host_function(ctx, "__tbServiceWorkerAdoptClient")?
        .map_or(Ok(()), |adopt_client| adopt_client.call(()))
}

pub(crate) fn dom_string<'js>(
    ctx: &Ctx<'js>,
    value: &crate::dom_string::DomString,
) -> Result<rquickjs::String<'js>> {
    rquickjs::String::from_utf16(ctx.clone(), &value.units())
}

// https://dom.spec.whatwg.org/#validate-and-extract
#[derive(Clone, Copy)]
pub(super) enum NodeContext {
    Attribute,
    Element,
}

// https://dom.spec.whatwg.org/#validate-and-extract
pub(super) fn validate_and_extract(
    ctx: &Ctx<'_>,
    namespace: Option<&str>,
    qualified: &str,
    context: NodeContext,
) -> Result<QualName> {
    let namespace = namespace.filter(|namespace| !namespace.is_empty());
    let (prefix, local) = match qualified.split_once(':') {
        Some((prefix, local)) => {
            if !valid_namespace_prefix(prefix) {
                return Err(throw_dom(
                    ctx,
                    "InvalidCharacterError",
                    "invalid namespace prefix",
                ));
            }
            (Some(prefix), local)
        }
        None => (None, qualified),
    };
    let local_valid = match context {
        NodeContext::Attribute => valid_attribute_local_name(local),
        NodeContext::Element => valid_element_local_name(local),
    };
    if !local_valid {
        return Err(throw_dom(
            ctx,
            "InvalidCharacterError",
            "invalid local name",
        ));
    }
    let xml = "http://www.w3.org/XML/1998/namespace";
    let xmlns = "http://www.w3.org/2000/xmlns/";
    if prefix.is_some() && namespace.is_none() {
        return Err(throw_dom(ctx, "NamespaceError", "prefix without namespace"));
    }
    if prefix == Some("xml") && namespace != Some(xml) {
        return Err(throw_dom(
            ctx,
            "NamespaceError",
            "xml prefix with wrong namespace",
        ));
    }
    if (qualified == "xmlns" || prefix == Some("xmlns")) && namespace != Some(xmlns) {
        return Err(throw_dom(
            ctx,
            "NamespaceError",
            "xmlns name with wrong namespace",
        ));
    }
    if namespace == Some(xmlns) && qualified != "xmlns" && prefix != Some("xmlns") {
        return Err(throw_dom(
            ctx,
            "NamespaceError",
            "xmlns namespace without xmlns name",
        ));
    }
    Ok(QualName::new(
        prefix.map(Prefix::from),
        Namespace::from(namespace.unwrap_or("")),
        LocalName::from(local),
    ))
}

// https://dom.spec.whatwg.org/#valid-namespace-prefix
fn valid_namespace_prefix(prefix: &str) -> bool {
    !prefix.is_empty()
        && !prefix
            .chars()
            .any(|c| is_infra_whitespace(c) || matches!(c, '\0' | '/' | '>'))
}

// https://dom.spec.whatwg.org/#valid-attribute-local-name
pub(super) fn valid_attribute_local_name(local: &str) -> bool {
    !local.is_empty()
        && !local
            .chars()
            .any(|c| is_infra_whitespace(c) || matches!(c, '\0' | '/' | '=' | '>'))
}

// https://dom.spec.whatwg.org/#valid-element-local-name
pub(crate) fn valid_element_local_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if first.is_ascii_alphabetic() {
        return !name
            .chars()
            .any(|c| is_infra_whitespace(c) || matches!(c, '\0' | '/' | '>'));
    }
    if first != ':' && first != '_' && u32::from(first) < 0x80 {
        return false;
    }
    name.chars().all(|c| {
        c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | ':' | '_') || u32::from(c) >= 0x80
    })
}

fn is_infra_whitespace(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\u{c}' | '\r' | ' ')
}

pub(super) fn elements_by_tag<'js>(
    ctx: &Ctx<'js>,
    scope: NodeId,
    name: &str,
) -> Result<Value<'js>> {
    live_collection(
        ctx,
        scope,
        CollectionKind::ElementsByTag {
            name: name.to_owned(),
            html_document: document_is_html_content(ctx, scope),
        },
        Some("HTMLCollection"),
    )
}

pub(super) fn live_collection<'js>(
    ctx: &Ctx<'js>,
    scope: NodeId,
    kind: CollectionKind,
    brand: Option<&str>,
) -> Result<Value<'js>> {
    if brand.is_none()
        && let CollectionKind::Static(handles) = &kind
    {
        return static_node_list(ctx, handles);
    }
    let scope_pin = world(ctx)?.borrow().wrappers.pin(scope);
    let query = CollectionQuery::new(Handle(scope), kind, scope_pin);
    match brand {
        None => Ok(Class::into_value(host::instance_in_world(
            ctx,
            JsNodeList { query },
        )?)),
        Some("HTMLCollection") => Ok(Class::into_value(host::instance_in_world(
            ctx,
            JsHtmlCollection { query },
        )?)),
        Some("HTMLOptionsCollection") => Ok(Class::into_value(host::instance_in_world(
            ctx,
            JsOptionsCollection { query },
        )?)),
        Some(_) => Err(Exception::throw_type(
            ctx,
            "unsupported collection interface",
        )),
    }
}

pub(super) fn find_element_by_id(
    base: &layout::BaseDocument,
    document: u32,
    scope: crate::dom::tree::BlitzId,
    id: &str,
) -> Option<NodeId> {
    // https://dom.spec.whatwg.org/#concept-id
    if id.is_empty() {
        return None;
    }
    if scope == base.root_node().id
        && let Some(node) = base.get_element_by_id(id)
        && !in_shadow_tree(base, node)
    {
        return Some(NodeId { document, node });
    }
    let mut stack = vec![scope];
    while let Some(current) = stack.pop() {
        let Some(node) = base.get_node(current) else {
            continue;
        };
        if node.data.downcast_element().is_some_and(|element| {
            element
                .attr(markup5ever::LocalName::from("id"))
                .is_some_and(|value| value == id)
        }) {
            return Some(NodeId {
                document,
                node: current,
            });
        }
        stack.extend(node.children_iter(base.tree()).rev());
    }
    None
}

// https://dom.spec.whatwg.org/#concept-shadow-including-tree-order
fn in_shadow_tree(base: &layout::BaseDocument, node: crate::dom::tree::BlitzId) -> bool {
    let mut current = Some(node);
    while let Some(id) = current {
        let Some(tree) = base.get_node(id) else {
            return false;
        };
        if matches!(tree.data, NodeData::ShadowRoot { .. }) {
            return true;
        }
        current = tree.parent;
    }
    false
}

#[cfg(test)]
mod realm_tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::Arc;

    use rquickjs::{Ctx, Persistent, Value};
    use url::Url;

    use super::{world, wrap_node};
    use crate::dom::tree::NodeId;
    use crate::js::Stop;
    use crate::js::node_wrappers::NodeWrappers;
    use crate::js::{JsRealm, SharedJsRuntime, World};
    use crate::protocol::{BrowserServices, FrameId};
    use crate::test_services::{ManualClock, NullServices};

    fn world_with_document(
        js_runtime: &SharedJsRuntime,
        services: &Arc<dyn BrowserServices>,
        documents: &Rc<RefCell<crate::documents::DocumentStore>>,
        registry: &Rc<RefCell<crate::js::RealmRegistry>>,
        wrappers: &Rc<NodeWrappers>,
        url: &str,
        html: &str,
    ) -> Rc<RefCell<World>> {
        let identity = net::ValidIdentity::default();
        let common = Arc::new(crate::js::SharedRuntime::new(
            Arc::clone(services),
            identity,
            Arc::new(tokio::sync::Notify::new()),
            Arc::new(Stop::new()),
            crate::Fonts::system().into_font_context(),
        ));
        let worker_dir = Arc::new(crate::worker::WorkerDirectory::new(
            Arc::clone(&common),
            js_runtime.time_zone(),
            crate::worker::WorkerHosting::Threads,
        ));
        let runtime = crate::js::FrameRuntime {
            common,
            engine_id: 0,
            emulation: Rc::default(),
            page_state: Rc::default(),
            js_runtime: js_runtime.handle(),
            documents: Rc::clone(documents),
            registry: Rc::clone(registry),
            wrappers: Rc::clone(wrappers),
            pending_windows: std::rc::Weak::new(),
            pending_storage: Rc::new(RefCell::new(Vec::new())),
            scheduler_tasks: Rc::default(),
            task_order: crate::task_queue::TaskOrder::default(),
            turn_deadline: Rc::new(std::cell::Cell::new(None)),
            event_seq: Rc::new(std::cell::Cell::new(0)),
            worker_dir,
            font_ctx: crate::Fonts::system().into_font_context(),
            tab: Rc::new(std::cell::Cell::new(None)),
        };
        let mut world = World::new(
            Url::parse(url).expect("test url"),
            FrameId::MAIN,
            &runtime,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
        );
        let id = world.replace_document(
            crate::parse_html(
                html,
                layout::DocumentConfig {
                    font_ctx: Some(crate::Fonts::system().into_font_context()),
                    ..layout::DocumentConfig::default()
                },
            ),
            crate::js::world::WindowObject::New,
        );
        let world = Rc::new(RefCell::new(world));
        registry.borrow_mut().insert_document(id, &world);
        registry.borrow_mut().insert_frame(0, FrameId::MAIN, &world);
        world
    }

    fn realm_with(
        services: Arc<dyn BrowserServices>,
        url: &str,
        html: &str,
    ) -> (SharedJsRuntime, Arc<Stop>, Rc<RefCell<World>>, JsRealm) {
        let shared = SharedJsRuntime::default();
        let stop = Arc::new(Stop::new());
        let documents = Rc::new(RefCell::new(crate::documents::DocumentStore::default()));
        let registry = Rc::new(RefCell::new(crate::js::RealmRegistry::default()));
        let wrappers = NodeWrappers::new(&documents);
        let world = world_with_document(
            &shared, &services, &documents, &registry, &wrappers, url, html,
        );
        let realm =
            JsRealm::new(&shared.handle(), Rc::clone(&world), Arc::clone(&stop)).expect("realm");
        (shared, stop, world, realm)
    }

    fn default_realm(html: &str) -> (SharedJsRuntime, Arc<Stop>, Rc<RefCell<World>>, JsRealm) {
        realm_with(Arc::new(NullServices::default()), "https://a.test/", html)
    }

    #[test]
    fn dropping_a_realm_releases_the_requests_it_queued() {
        let (shared, _stop, world, realm) = default_realm("<!doctype html><p></p>");
        let weak = Rc::downgrade(&world);
        drop(world);
        realm
            .eval(
                "import('https://a.test/m.js').catch(() => {});\
                 fetch('https://a.test/x').catch(() => {});",
            )
            .expect("queue requests");
        assert!(
            weak.upgrade().expect("world").borrow().has_outbox_work(),
            "the import and fetch are queued, not yet adopted"
        );
        drop(realm);
        shared.collect();
        assert!(
            weak.upgrade().is_none(),
            "a queued request must not keep the closed realm's world alive"
        );
    }

    #[test]
    fn offscreen_canvas_needs_no_dom_node_and_exposes_no_bitmap_handle() {
        let (_shared, _stop, _world, realm) = default_realm("<!doctype html><p>offscreen</p>");
        realm
            .eval(
                r"
                var before = document.getElementsByTagName('*').length;
                var off = new OffscreenCanvas(4, 4);
                var after = document.getElementsByTagName('*').length;
                var context = off.getContext('2d');
                context.fillStyle = '#f00';
                context.fillRect(0, 0, 4, 4);
                var bitmap = off.transferToImageBitmap();
                var reader = document.createElement('canvas');
                reader.width = 4;
                reader.height = 4;
                var read = reader.getContext('2d');
                read.drawImage(bitmap, 0, 0);
                var pixel = read.getImageData(0, 0, 1, 1).data;
                var pending = new OffscreenCanvas(4, 4).convertToBlob();
                pending.then(function (blob) { globalThis.__contextless = blob.size > 0; },
                              function () { globalThis.__contextless = false; });
                var forged = document.createElement('canvas');
                forged.width = 4;
                forged.height = 4;
                var forgedContext = forged.getContext('2d');
                forgedContext.__tbCanvasId = 999999;
                var rejected = false;
                try { forgedContext.canvas; } catch (error) {
                  rejected = error.name === 'InvalidStateError';
                }
                globalThis.__probe = [
                  after - before,
                  '__tbCanvas' in off,
                  String(off.__tbCanvasId),
                  off.width,
                  pixel[0],
                  pixel[3],
                  rejected,
                ].join(',');
                'ok'
                ",
            )
            .expect("offscreen canvas");
        let outcome = realm
            .eval("[__probe, String(globalThis.__contextless)].join('|')")
            .expect("offscreen probe");
        assert_eq!(outcome, "0,false,undefined,4,255,255,true|true");
    }

    // https://w3c.github.io/hr-time/#dfn-current-high-resolution-time
    #[test]
    fn date_and_performance_advance_with_the_same_virtual_clock() {
        let clock = Arc::new(ManualClock::new());
        let services: Arc<dyn BrowserServices> =
            Arc::new(NullServices::with_clock(rt::Clock::new(Arc::clone(&clock))));
        let (shared, _stop, _world, realm) =
            realm_with(services, "https://a.test/", "<!doctype html><p></p>");
        let eval = |source: &str| realm.eval(source).expect("eval");
        assert_eq!(
            eval("performance.now() < 60000"),
            "true",
            "performance.now is relative to the time origin, not the epoch"
        );
        assert_eq!(
            eval("Math.abs(performance.now() - new Event('x').timeStamp) <= 200"),
            "true",
            "an event timestamp and performance.now read the same clock"
        );
        eval("window.perf0 = performance.now(); window.date0 = Date.now()");
        clock.advance_ms(1500);
        assert_eq!(
            eval("performance.now() - perf0"),
            "1500",
            "performance.now measured the advanced virtual time"
        );
        assert_eq!(
            eval("Date.now() - date0"),
            "1500",
            "Date.now advanced with the same virtual clock as performance.now"
        );
        assert_eq!(
            eval("Math.abs(performance.timeOrigin + performance.now() - Date.now()) <= 1"),
            "true",
            "the time origin and Date.now share the clock"
        );
        assert_eq!(
            eval("Math.abs(new Date().getTime() - Date.now()) <= 1"),
            "true",
            "constructing a Date reads the same clock"
        );
        assert_eq!(
            eval("Date.prototype.constructor === Date"),
            "true",
            "Date stays the native constructor"
        );
        assert_eq!(
            eval("Date.now.name"),
            "now",
            "Date.now stays the native method"
        );
        drop(realm);
        drop(shared);
    }

    // https://cookiestore.spec.whatwg.org/#process-cookie-changes
    #[test]
    fn a_cookie_change_queues_every_other_realm() {
        let services: Arc<dyn BrowserServices> = Arc::new(NullServices::default());
        let shared = SharedJsRuntime::default();
        let stop = Arc::new(Stop::new());
        let documents = Rc::new(RefCell::new(crate::documents::DocumentStore::default()));
        let registry = Rc::new(RefCell::new(crate::js::RealmRegistry::default()));
        let wrappers = NodeWrappers::new(&documents);
        let main = world_with_document(
            &shared,
            &services,
            &documents,
            &registry,
            &wrappers,
            "https://a.test/",
            "<!doctype html><p>page</p>",
        );
        let child_frame = FrameId::new(1);
        let child = Rc::new(RefCell::new(World::new(
            Url::parse("https://a.test/frame").expect("child URL"),
            child_frame,
            &main.borrow().runtime,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
        )));
        registry.borrow_mut().insert_frame(0, child_frame, &child);
        let _realm =
            JsRealm::new(&shared.handle(), main.clone(), Arc::clone(&stop)).expect("realm");

        main.borrow().notify_cookie_changes();
        assert!(
            !main.borrow().has_outbox_work(),
            "the realm that made the change processes it itself"
        );
        assert!(matches!(
            child.borrow().pop_outbox(),
            Some(crate::js::RealmRequest::CookieChanges)
        ));
        assert!(
            !child.borrow().has_outbox_work(),
            "one request per realm per change"
        );
    }

    #[test]
    fn realms_share_a_heap_and_resolve_their_own_world() {
        let services: Arc<dyn BrowserServices> = Arc::new(NullServices::default());
        let shared = SharedJsRuntime::default();
        let stop = Arc::new(Stop::new());
        let documents = Rc::new(RefCell::new(crate::documents::DocumentStore::default()));
        let registry = Rc::new(RefCell::new(crate::js::RealmRegistry::default()));
        let wrappers = NodeWrappers::new(&documents);
        let world_a = world_with_document(
            &shared,
            &services,
            &documents,
            &registry,
            &wrappers,
            "https://a.test/",
            "<!doctype html><p id=a></p>",
        );
        let world_b = world_with_document(
            &shared,
            &services,
            &documents,
            &registry,
            &wrappers,
            "https://b.test/",
            "<!doctype html><p id=b></p>",
        );
        let realm_a =
            JsRealm::new(&shared.handle(), world_a.clone(), Arc::clone(&stop)).expect("realm a");
        let realm_b =
            JsRealm::new(&shared.handle(), world_b.clone(), Arc::clone(&stop)).expect("realm b");

        for (realm, expected) in [(&realm_a, &world_a), (&realm_b, &world_b)] {
            realm.context.with(|ctx| {
                let resolved = world(&ctx).expect("world");
                assert!(
                    Rc::ptr_eq(&resolved, expected),
                    "realm resolved a foreign world"
                );
            });
        }

        let add_one = realm_a.context.with(|ctx| {
            let value: Value = super::super::eval_classic(&ctx, "(x) => x + 1").expect("function");
            Persistent::save(&ctx, value)
        });
        realm_b.context.with(|ctx| {
            let value = add_one.restore(&ctx).expect("restore");
            let function = value.into_function().expect("function value");
            let result: i32 = function.call((41,)).expect("call");
            assert_eq!(result, 42);
        });

        realm_a.context.with(|ctx| {
            let mine: bool =
                super::super::eval_classic(&ctx, "document.getElementById('a') !== null")
                    .expect("own tree");
            let theirs: bool =
                super::super::eval_classic(&ctx, "document.getElementById('b') === null")
                    .expect("foreign tree");
            assert!(mine && theirs);
        });
    }

    #[test]
    fn wrappers_are_shared_with_the_owner_realms_prototypes() {
        let services: Arc<dyn BrowserServices> = Arc::new(NullServices::default());
        let shared = SharedJsRuntime::default();
        let stop = Arc::new(Stop::new());
        let documents = Rc::new(RefCell::new(crate::documents::DocumentStore::default()));
        let registry = Rc::new(RefCell::new(crate::js::RealmRegistry::default()));
        let wrappers = NodeWrappers::new(&documents);
        let world_a = world_with_document(
            &shared,
            &services,
            &documents,
            &registry,
            &wrappers,
            "https://a.test/",
            "<!doctype html><p id=a></p>",
        );
        let world_b = world_with_document(
            &shared,
            &services,
            &documents,
            &registry,
            &wrappers,
            "https://b.test/",
            "<!doctype html><p id=b></p>",
        );
        let realm_a = JsRealm::new(&shared.handle(), world_a, Arc::clone(&stop)).expect("realm a");
        let realm_b =
            JsRealm::new(&shared.handle(), world_b.clone(), Arc::clone(&stop)).expect("realm b");
        let b_root = world_b
            .borrow()
            .with_main_document(|parsed| NodeId {
                document: parsed.id,
                node: parsed.document.base.root_node().id,
            })
            .expect("b document");

        let from_a = realm_a.context.with(|ctx| {
            let value = match wrap_node(&ctx, b_root) {
                Ok(value) => value,
                Err(err) => {
                    let caught = ctx.catch();
                    let message: String = caught
                        .as_object()
                        .and_then(|object| object.get("message").ok())
                        .unwrap_or_default();
                    panic!("wrap failed: {err:?}: {message}");
                }
            };
            Persistent::save(&ctx, value)
        });
        realm_b.context.with(|ctx| {
            let own: Value = super::super::eval_classic(&ctx, "document").expect("b document");
            let wrapped = from_a.restore(&ctx).expect("restore");
            assert_eq!(own, wrapped, "one wrapper is shared across realms");
            ctx.globals().set("__w", wrapped).expect("test global");
            let is_document: bool = super::super::eval_classic(
                &ctx,
                "Object.getPrototypeOf(__w) === HTMLDocument.prototype && __w instanceof Document",
            )
            .expect("prototype");
            assert!(is_document, "wrapper keeps the owner realm's prototype");
        });

        realm_a.context.with(|ctx| {
            let value = wrap_node(&ctx, b_root).expect("wrap b document in a");
            let object = value.into_object().expect("object");
            ctx.globals().set("__b", object).expect("test global");
            let _: () = super::super::eval_classic(&ctx, "__b.body.setAttribute('x', '1')")
                .expect("mutate");
        });
        realm_b.context.with(|ctx| {
            let seen: bool =
                super::super::eval_classic(&ctx, "document.body.getAttribute('x') === '1'")
                    .expect("read");
            assert!(seen, "mutations from realm A reach realm B's tree");
            let element: Value =
                super::super::eval_classic(&ctx, "document.documentElement").expect("element");
            ctx.globals().set("__el", element).expect("test global");
        });
        let element_from_a = realm_a.context.with(|ctx| {
            let value = wrap_node(&ctx, b_root).expect("wrap b document in a");
            let object = value.into_object().expect("object");
            let element: Value = object.get("documentElement").expect("documentElement");
            Persistent::save(&ctx, element)
        });
        realm_b.context.with(|ctx| {
            let restored = element_from_a.restore(&ctx).expect("restore");
            ctx.globals()
                .set("__el_from_a", restored)
                .expect("test global");
            let same: bool =
                super::super::eval_classic(&ctx, "__el_from_a === __el").expect("identity");
            assert!(same, "cross-realm property reads return the shared wrapper");
        });
    }

    #[test]
    fn one_drain_stops_four_runaway_timers() {
        let services: Arc<dyn BrowserServices> = Arc::new(NullServices::default());
        let stop = Arc::new(Stop::new());
        let wake = Arc::new(tokio::sync::Notify::new());
        let mut engine = crate::engine::Engine::new(
            services,
            stop,
            wake,
            net::ValidIdentity::default(),
            &crate::Fonts::system(),
        );
        let html = "<script>globalThis.__n = 0; for (let i = 0; i < 4; i++) setTimeout(() => { globalThis.__n++; for (;;) {} }, 0);</script>";
        engine
            .mount_frame(
                FrameId::MAIN,
                &crate::protocol::Mount {
                    head: crate::protocol::ResponseHead::local(
                        "https://example.test/".parse().expect("URL"),
                        Some("text/html".into()),
                        None,
                    ),
                    tab: crate::protocol::TabState::default(),
                    body: html.as_bytes().to_vec(),
                },
            )
            .expect("mount");
        let started = std::time::Instant::now();
        let yielded = engine.drain_ready_until(started + std::time::Duration::from_millis(400));
        let elapsed = started.elapsed();
        assert!(yielded, "ready timers stay queued after the deadline");
        assert!(
            engine.next_deadline().is_none(),
            "fired timers are queued tasks, not a deadline"
        );
        assert!(
            elapsed < std::time::Duration::from_secs(10),
            "one drain took {elapsed:?}"
        );
        assert!(engine.has_ready_work(), "ready work is still queued");
        let count = engine
            .eval_in(FrameId::MAIN, "String(globalThis.__n)")
            .expect("counter");
        assert_eq!(count, "1");
        let again = engine
            .drain_ready_until(std::time::Instant::now() + std::time::Duration::from_millis(400));
        assert!(again, "the queued timer is still ready");
        let count = engine
            .eval_in(FrameId::MAIN, "String(globalThis.__n)")
            .expect("counter");
        assert_eq!(count, "2");
    }

    // https://w3c.github.io/FileAPI/#dfn-createObjectURL — a blob URL names the blob's bytes, and those bytes are arbitrary binary data such as a captured PNG.
    #[test]
    fn object_url_round_trips_binary_blob_bytes() {
        let (_shared, _stop, main, realm) = default_realm("<html></html>");
        let url = realm
            .eval(
                "URL.createObjectURL(new Blob([new Uint8Array([0, 255, 128, 1, 254])], \
                 {type: 'image/png'}))",
            )
            .expect("object url");
        assert!(url.starts_with("blob:"), "a blob URL: {url}");
        assert_eq!(
            main.borrow().object_url_bytes(&url).as_deref(),
            Some(&[0, 255, 128, 1, 254][..])
        );
        assert_eq!(
            main.borrow().object_url_type(&url).as_deref(),
            Some("image/png")
        );
    }

    fn mount_html(engine: &mut crate::engine::Engine, html: &str) {
        engine
            .mount_frame(
                FrameId::MAIN,
                &crate::protocol::Mount {
                    head: crate::protocol::ResponseHead::local(
                        "https://example.test/".parse().expect("URL"),
                        Some("text/html".into()),
                        None,
                    ),
                    tab: crate::protocol::TabState::default(),
                    body: html.as_bytes().to_vec(),
                },
            )
            .expect("mount");
        let _ =
            engine.drain_ready_until(std::time::Instant::now() + std::time::Duration::from_secs(2));
    }

    fn load_state(engine: &mut crate::engine::Engine) -> (String, String) {
        (
            engine
                .eval_in(FrameId::MAIN, "document.readyState")
                .expect("readyState"),
            engine
                .eval_in(FrameId::MAIN, "String(globalThis.__loaded)")
                .expect("load flag"),
        )
    }

    #[test]
    fn document_write_after_open_keeps_queue_order() {
        let services: Arc<dyn BrowserServices> = Arc::new(NullServices::default());
        let mut engine = crate::engine::Engine::new(
            services,
            Arc::new(Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
            &crate::Fonts::system(),
        );
        mount_html(
            &mut engine,
            "<script>document.open(); \
             document.write('<p id=\"written\">hello</p>'); \
             document.close();</script>",
        );
        assert_eq!(
            engine
                .eval_in(
                    FrameId::MAIN,
                    "document.getElementById('written').textContent",
                )
                .expect("written element"),
            "hello"
        );
    }

    #[test]
    fn document_write_inserts_at_the_parser_position() {
        let services: Arc<dyn BrowserServices> = Arc::new(NullServices::default());
        let mut engine = crate::engine::Engine::new(
            services,
            Arc::new(Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
            &crate::Fonts::system(),
        );
        mount_html(
            &mut engine,
            "<title>t</title>\
             <script src=\"data:text/javascript,window.__harness=1\"></script>\
             <script src=\"data:text/javascript,window.__report=1\"></script>\
             <script>document.write(\"<i i\"); \
             document.write(\"d='test'>Filler Text\"); \
             globalThis.__written = document.body && document.body.firstChild && \
             document.body.firstChild.localName;</script><div id=\"log\"></div>",
        );
        assert_eq!(
            engine
                .eval_in(FrameId::MAIN, "String(__written)")
                .expect("written node"),
            "i"
        );
    }

    #[test]
    fn parser_inserted_iframe_has_a_document_before_the_next_script() {
        let services: Arc<dyn BrowserServices> = Arc::new(NullServices::default());
        let mut engine = crate::engine::Engine::new(
            services,
            Arc::new(Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
            &crate::Fonts::system(),
        );
        mount_html(
            &mut engine,
            "<iframe src=about:blank></iframe>\
             <script>globalThis.__frame = frames[0] && frames[0].document && \
             frames[0].document.documentElement.tagName;</script>",
        );
        assert_eq!(
            engine
                .eval_in(FrameId::MAIN, "String(__frame)")
                .expect("frame document"),
            "HTML"
        );
    }

    #[test]
    fn document_write_inserted_iframe_has_a_document_before_the_next_script() {
        let services: Arc<dyn BrowserServices> = Arc::new(NullServices::default());
        let mut engine = crate::engine::Engine::new(
            services,
            Arc::new(Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
            &crate::Fonts::system(),
        );
        mount_html(
            &mut engine,
            "<script>document.write('<iframe src=about:blank></iframe>\
             <script>globalThis.__frame = frames[0] && frames[0].document && \
             frames[0].document.documentElement.tagName;<\\/script>');</script>",
        );
        assert_eq!(
            engine
                .eval_in(FrameId::MAIN, "String(__frame)")
                .expect("frame document"),
            "HTML"
        );
    }

    #[test]
    fn replace_document_keeps_cancellations() {
        let services: Arc<dyn BrowserServices> = Arc::new(NullServices::default());
        let shared = SharedJsRuntime::default();
        let documents = Rc::new(RefCell::new(crate::documents::DocumentStore::default()));
        let registry = Rc::new(RefCell::new(crate::js::RealmRegistry::default()));
        let wrappers = NodeWrappers::new(&documents);
        let world = world_with_document(
            &shared,
            &services,
            &documents,
            &registry,
            &wrappers,
            "https://a.test/",
            "<!doctype html><p></p>",
        );
        world
            .borrow_mut()
            .outbox
            .borrow_mut()
            .push_back(crate::js::RealmRequest::ClearTimer(
                crate::js::ClearTimeoutRequest {
                    js_id: crate::js::PageTimerId(7),
                    realm: crate::task_queue::RealmId(1),
                },
            ));
        world.borrow_mut().replace_document(
            crate::parse_html(
                "<!doctype html><p>new</p>",
                layout::DocumentConfig::default(),
            ),
            crate::js::world::WindowObject::New,
        );
        assert!(matches!(
            world.borrow().pop_outbox(),
            Some(crate::js::RealmRequest::ClearTimer(
                crate::js::ClearTimeoutRequest {
                    js_id: crate::js::PageTimerId(7),
                    realm: crate::task_queue::RealmId(1),
                }
            ))
        ));
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element — a script-created parser in a new iframe meets an inline script before the iframe has a realm; the script, the rest of the input, and the parent's load still run.
    #[test]
    fn write_into_a_new_iframe_runs_its_scripts_and_finishes() {
        let services: Arc<dyn BrowserServices> = Arc::new(NullServices::default());
        let mut engine = crate::engine::Engine::new(
            services,
            Arc::new(Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
            &crate::Fonts::system(),
        );
        mount_html(
            &mut engine,
            "<body><script>globalThis.__loaded = false; \
             addEventListener('load', () => { globalThis.__loaded = true; }); \
             const frame = document.createElement('iframe'); \
             document.body.appendChild(frame); \
             const child = frame.contentDocument; \
             child.open(); \
             child.write('<!doctype html><html><head><script>var jscVersion = 1;<\\/script><script>globalThis.__second = 2;<\\/script></head><body><p>ad</p></body></html>'); \
             child.close(); \
             globalThis.__frame = frame;</script>",
        );
        let state = engine
            .eval_in(
                FrameId::MAIN,
                "const doc = globalThis.__frame.contentDocument; \
                 doc.readyState + ' ' + doc.scripts.length + ' ' + \
                 String(globalThis.__frame.contentWindow.__second) + ' ' + \
                 doc.documentElement.outerHTML",
            )
            .expect("child state");
        assert_eq!(
            state,
            "complete 2 2 <html><head><script>var jscVersion = 1;</script><script>globalThis.__second = 2;</script></head><body><p>ad</p></body></html>"
        );
        assert_eq!(load_state(&mut engine), ("complete".into(), "true".into()));
    }

    #[test]
    fn font_requested_by_a_stylesheet_delays_load() {
        let services: Arc<dyn BrowserServices> = Arc::new(NullServices::default());
        let mut engine = crate::engine::Engine::new(
            services,
            Arc::new(Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
            &crate::Fonts::system(),
        );
        mount_html(
            &mut engine,
            "<style>@font-face { font-family: X; \
             src: url(data:font/woff2;base64,AAAA) format('woff2'); }</style>\
             <p style=\"font-family: X\">x</p>\
             <script>globalThis.__loaded = false; \
             addEventListener('load', () => { globalThis.__loaded = true; });</script>",
        );
        assert_eq!(load_state(&mut engine), ("complete".into(), "true".into()));
    }

    #[test]
    fn no_engine_hooks_leak_onto_page_global() {
        let services: Arc<dyn BrowserServices> = Arc::new(NullServices::default());
        let mut engine = crate::engine::Engine::new(
            services,
            Arc::new(Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
            &crate::Fonts::system(),
        );
        mount_html(&mut engine, "<p>ok</p>");
        let leaked = engine
            .eval_in(
                FrameId::MAIN,
                "Object.getOwnPropertyNames(globalThis).filter(n => n.startsWith('__tb')).join(',')",
            )
            .expect("eval");
        assert_eq!(leaked, "");
    }

    #[test]
    fn embedded_browser_script_dispatches_trusted_input() {
        let services: Arc<dyn BrowserServices> = Arc::new(NullServices::default());
        let mut engine = crate::Engine::new(
            services,
            Arc::new(Stop::new()),
            Arc::new(tokio::sync::Notify::new()),
            net::ValidIdentity::default(),
            &crate::Fonts::system(),
        );
        let mount = crate::Mount {
            head: crate::ResponseHead::local(
                url::Url::parse("https://example.test/").expect("url"),
                Some("text/html; charset=utf-8".into()),
                None,
            ),
            tab: crate::TabState::default(),
            body: b"<!doctype html><body style=\"margin:0\">\
                    <button id=\"b\" style=\"width:120px;height:40px\">go</button>\
                    <script>\
                    window.__log = [];\
                    b.addEventListener('pointerdown', e => window.__log.push('pd:' + e.isTrusted));\
                    b.addEventListener('click', e => window.__log.push('ck:' + e.isTrusted));\
                    </script></body>"
                .to_vec(),
        };
        engine.mount_frame(FrameId::MAIN, &mount).expect("mount");
        let _ =
            engine.drain_ready_until(std::time::Instant::now() + std::time::Duration::from_secs(5));
        let _frame = engine
            .render_frame(
                FrameId::MAIN,
                &crate::RenderRequest {
                    viewport_width: 300,
                    viewport_height: 200,
                    clip: None,
                    omit_background: false,
                },
            )
            .expect("render");
        let mouse = || "mouse".to_owned();
        engine
            .dispatch_input(
                FrameId::MAIN,
                &[
                    crate::InputEvent::PointerMove {
                        id: mouse(),
                        pointer_type: Some(mouse()),
                        x: 20.0,
                        y: 20.0,
                        props: crate::PointerActionProps::default(),
                    },
                    crate::InputEvent::PointerDown {
                        id: mouse(),
                        pointer_type: Some(mouse()),
                        button: 0,
                        at: None,
                        click_count: None,
                        props: crate::PointerActionProps::default(),
                    },
                    crate::InputEvent::PointerUp {
                        id: mouse(),
                        pointer_type: Some(mouse()),
                        button: 0,
                        at: None,
                        click_count: None,
                        props: crate::PointerActionProps::default(),
                    },
                ],
                None,
            )
            .expect("input");
        let log = engine
            .eval_in(FrameId::MAIN, "window.__log.join(',')")
            .expect("eval");
        assert_eq!(log, "pd:true,ck:true");
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld
    #[test]
    fn isolated_realm_shares_live_document_and_bypasses_page_csp() {
        let (shared, stop, main, main_realm) = realm_with(
            Arc::new(NullServices::default()),
            "https://a.test/start",
            "<!doctype html><div id='target'></div>",
        );
        let isolated = Rc::new(RefCell::new(World::new_isolated(
            &main.borrow(),
            "iso".to_owned(),
        )));
        let isolated_realm =
            JsRealm::new(&shared.handle(), Rc::clone(&isolated), stop).expect("isolated");

        main.borrow().doc_mut().policy.csp = net::csp::List::from_headers(net::csp::CspHeaders {
            enforce: Some("script-src 'self'"),
            report_only: None,
        });
        main.borrow().doc_mut().document_url =
            Url::parse("https://a.test/updated#hash").expect("url");
        assert_eq!(
            isolated_realm.eval("location.href").expect("isolated url"),
            "https://a.test/updated#hash",
            "isolated realm reads live DocumentData updates without sync"
        );
        assert_eq!(
            main_realm
                .eval("try { eval('1+1'); 'ok' } catch (e) { e.name }")
                .expect("main csp"),
            "EvalError",
            "main realm enforces page CSP"
        );
        assert_eq!(
            isolated_realm.eval("eval('1 + 1')").expect("isolated csp"),
            "2",
            "isolated realm is not blocked by page CSP by default"
        );

        drop(isolated_realm);
        drop(isolated);
        drop(main_realm);
        drop(main);
        drop(shared);
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld
    #[test]
    fn isolated_realm_drop_preserves_main_listeners_and_document() {
        let (shared, stop, main, main_realm) = realm_with(
            Arc::new(NullServices::default()),
            "https://a.test/start",
            "<!doctype html><div id='target'></div>",
        );
        let isolated = Rc::new(RefCell::new(World::new_isolated(
            &main.borrow(),
            "iso".to_owned(),
        )));
        let isolated_realm =
            JsRealm::new(&shared.handle(), Rc::clone(&isolated), stop).expect("isolated");

        main_realm
            .eval(
                "window.__hits = [];\
                 window.addEventListener('ping', () => window.__hits.push('main'));\
                 document.getElementById('target').addEventListener('ping', () => window.__hits.push('main-el'));",
            )
            .expect("main listeners");
        isolated_realm
            .eval(
                "window.__isoHits = 0;\
                 window.addEventListener('ping', () => { window.__isoHits++; });\
                 document.getElementById('target').addEventListener('ping', () => { window.__isoHits += 10; });",
            )
            .expect("isolated listeners");
        main_realm
            .eval(
                "window.dispatchEvent(new Event('ping'));\
                 document.getElementById('target').dispatchEvent(new Event('ping'));",
            )
            .expect("dispatch before drop");
        assert_eq!(
            main_realm
                .eval("window.__hits.join(',')")
                .expect("main hits"),
            "main,main-el"
        );
        assert_eq!(
            isolated_realm.eval("window.__isoHits").expect("iso hits"),
            "11",
            "isolated realm shares WindowData event listeners"
        );

        let object_url = main_realm
            .eval("URL.createObjectURL(new Blob(['ok']))")
            .expect("blob url");
        main.borrow()
            .outbox
            .borrow_mut()
            .push_back(crate::js::RealmRequest::CookieChanges);

        drop(isolated_realm);
        drop(isolated);

        assert!(
            main.borrow().has_outbox_work(),
            "dropping an isolated realm must not clear the main outbox"
        );
        assert!(
            main.borrow().main_document().is_some(),
            "dropping an isolated realm must not remove the frame's documents"
        );
        assert!(
            object_url.starts_with("blob:"),
            "object URL must be a blob URL: {object_url}"
        );
        main_realm
            .eval(
                "window.__hits = [];\
                 window.dispatchEvent(new Event('ping'));\
                 document.getElementById('target').dispatchEvent(new Event('ping'));",
            )
            .expect("dispatch after drop");
        assert_eq!(
            main_realm
                .eval("window.__hits.join(',')")
                .expect("main hits after drop"),
            "main,main-el",
            "dropping an isolated realm removes only its listeners, keeping main listeners intact"
        );

        drop(main_realm);
        drop(main);
        drop(shared);
    }

    // https://w3c.github.io/selection-api/#selection-interface
    #[test]
    fn document_selection_is_live_across_dom_mutations_and_realms() {
        let (shared, stop, main, main_realm) = realm_with(
            Arc::new(NullServices::default()),
            "https://a.test/start",
            "<!doctype html><p id='p'>abcdef</p>",
        );
        let isolated = Rc::new(RefCell::new(World::new_isolated(
            &main.borrow(),
            "iso".to_owned(),
        )));
        let isolated_realm =
            JsRealm::new(&shared.handle(), Rc::clone(&isolated), stop).expect("isolated");

        let same_range = main_realm
            .eval(
                "window.__r = document.createRange();\
                 const text = document.getElementById('p').firstChild;\
                 __r.setStart(text, 2);\
                 __r.setEnd(text, 5);\
                 getSelection().addRange(__r);\
                 getSelection().getRangeAt(0) === __r",
            )
            .expect("addRange");
        assert_eq!(same_range, "true");
        assert_eq!(
            isolated_realm
                .eval("getSelection().toString()")
                .expect("iso read"),
            "cde",
            "isolated realm observes live document selection"
        );

        main_realm
            .eval("document.getElementById('p').firstChild.deleteData(0, 1);")
            .expect("deleteData");
        assert_eq!(
            isolated_realm
                .eval("`${getSelection().anchorOffset}:${getSelection().focusOffset}:${getSelection().toString()}`")
                .expect("after deleteData"),
            "1:4:cde",
            "DOM mutation updates selection range synchronously in SideTables"
        );

        main_realm
            .eval("window.__r.setStart(document.getElementById('p').firstChild, 2);")
            .expect("mutate range");
        assert_eq!(
            isolated_realm
                .eval("getSelection().toString()")
                .expect("after range mutate"),
            "de",
            "mutating the added Range updates selection in all realms"
        );

        assert_eq!(
            main_realm
                .eval("getSelection().removeRange(window.__r); getSelection().rangeCount")
                .expect("removeRange"),
            "0"
        );

        drop(isolated_realm);
        drop(isolated);
        drop(main_realm);
        drop(main);
        drop(shared);
    }

    // https://webidl.spec.whatwg.org/#es-platform-objects
    #[test]
    fn class_probes_reject_unrelated_values_without_leaving_an_exception() {
        fn assert_no_pending_exception(ctx: &Ctx<'_>) {
            assert!(
                !ctx.has_exception(),
                "a class probe must not leave an exception pending"
            );
            assert_eq!(
                ctx.catch().type_of(),
                rquickjs::Type::Uninitialized,
                "catch() on a clean context yields the uninitialized placeholder"
            );
        }

        let (shared, _stop, _world, realm) = realm_with(
            Arc::new(NullServices::default()),
            "https://probe.test/",
            "<!doctype html><body><div id=probe data-probe=yes></div></body>",
        );
        realm.context.with(|ctx| {
            let plain: rquickjs::Array = ctx
                .eval("Array.from({ length: 10000 }, (_, index) => ({ index }))")
                .expect("plain objects");
            let nodes: rquickjs::Array = ctx
                .eval("[document.documentElement, document.body, document.getElementById('probe')]")
                .expect("nodes");
            let attr: Value = ctx
                .eval("document.getElementById('probe').getAttributeNode('data-probe')")
                .expect("attr");
            for index in 0..plain.len() {
                let value: Value = plain.get(index).expect("plain value");
                assert!(
                    super::attr_class(&value).is_none(),
                    "a plain object is not an Attr"
                );
                assert!(
                    super::host_node_id(&ctx, &value).is_none(),
                    "a plain object is not a Node"
                );
            }
            assert_no_pending_exception(&ctx);
            for index in 0..nodes.len() {
                let value: Value = nodes.get(index).expect("node value");
                assert!(super::attr_class(&value).is_none(), "a Node is not an Attr");
                assert!(
                    super::host_node_id(&ctx, &value).is_some(),
                    "a Node must resolve"
                );
            }
            assert!(super::attr_class(&attr).is_some(), "an Attr must resolve");
            assert!(
                super::host_node_id(&ctx, &attr).is_none(),
                "an Attr is not a Node"
            );
            let stripped: Value = ctx
                .eval(
                    "(() => { const probe = document.getElementById('probe');\
                     Object.setPrototypeOf(probe, null);\
                     return probe; })()",
                )
                .expect("prototype-stripped node");
            assert!(
                super::attr_class(&stripped).is_none(),
                "a Node is not an Attr"
            );
            assert!(
                super::host_node_id(&ctx, &stripped).is_some(),
                "the class id lives on the object, not its prototype"
            );
            assert_no_pending_exception(&ctx);
        });
        drop(realm);
        drop(shared);
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    #[test]
    fn unreachable_detached_subtrees_are_reclaimed() {
        let (shared, _stop, world, realm) = realm_with(
            Arc::new(NullServices::default()),
            "https://gc.test/",
            "<!doctype html><body><div id='keep'>ok</div></body>",
        );
        let initial_nodes = world
            .borrow()
            .with_main_document(|parsed| parsed.document.base.node_count())
            .expect("main doc");

        realm
            .eval(
                "(() => {\
                   for (let i = 0; i < 200; i++) {\
                     const el = document.createElement('div');\
                     el.appendChild(document.createTextNode('x'));\
                   }\
                 })();",
            )
            .expect("create detached");
        let after_create = world
            .borrow()
            .with_main_document(|parsed| parsed.document.base.node_count())
            .expect("main doc");
        assert!(
            after_create >= initial_nodes + 400,
            "expected detached nodes in tree before sweep: {after_create} vs {initial_nodes}"
        );

        realm.context.with(|ctx| ctx.run_gc());
        let swept = world.borrow().reclaim_unreachable_nodes();
        assert!(swept >= 400, "expected >= 400 nodes reclaimed, got {swept}");
        let after_sweep = world
            .borrow()
            .with_main_document(|parsed| parsed.document.base.node_count())
            .expect("main doc");
        assert_eq!(
            after_sweep, initial_nodes,
            "connected tree stays intact while detached nodes are reclaimed"
        );

        drop(realm);
        drop(world);
        drop(shared);
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    #[test]
    fn pinned_detached_trees_and_inert_documents_follow_gc_roots() {
        let (shared, _stop, world, realm) = realm_with(
            Arc::new(NullServices::default()),
            "https://gc.test/",
            "<!doctype html><body><div id='keep'>ok</div></body>",
        );
        let initial_nodes = world
            .borrow()
            .with_main_document(|parsed| parsed.document.base.node_count())
            .expect("main doc");

        realm
            .eval(
                "(() => {\
                   const host = document.createElement('section');\
                   const child = document.createElement('span');\
                   child.textContent = 'alive';\
                   host.appendChild(child);\
                   const sr = host.attachShadow({ mode: 'open' });\
                   const srChild = document.createElement('em');\
                   srChild.textContent = 'shadow';\
                   sr.appendChild(srChild);\
                   const tpl = document.createElement('template');\
                   tpl.content.appendChild(document.createElement('b'));\
                   host.appendChild(tpl);\
                   window.__heldList = child.classList;\
                   window.__heldList.add('pinned');\
                   window.__hostRef = new WeakRef(host);\
                 })();",
            )
            .expect("build pinned detached tree");
        realm.context.with(|ctx| ctx.run_gc());
        let _ = world.borrow().reclaim_unreachable_nodes();
        assert_eq!(
            realm
                .eval("window.__heldList.contains('pinned')")
                .expect("pinned classList"),
            "true",
            "live DOMTokenList pin keeps detached host-including tree alive"
        );
        let pinned_nodes = world
            .borrow()
            .with_main_document(|parsed| parsed.document.base.node_count())
            .expect("main doc");
        assert!(
            pinned_nodes > initial_nodes,
            "pinned detached subtree must not be swept while classList is alive"
        );

        realm
            .eval("window.__heldList = null; window.__hostRef = null;")
            .expect("drop pin");
        realm.context.with(|ctx| ctx.run_gc());
        let _ = world.borrow().reclaim_unreachable_nodes();
        let after_unpin = world
            .borrow()
            .with_main_document(|parsed| parsed.document.base.node_count())
            .expect("main doc");
        assert_eq!(
            after_unpin, initial_nodes,
            "dropping DOMTokenList pin lets the entire detached subtree be reclaimed"
        );

        realm
            .eval(
                "(() => {\
                   const d1 = document.implementation.createHTMLDocument('dead');\
                   for (let i = 0; i < 50; i++) d1.body.appendChild(d1.createElement('p'));\
                   const d2 = document.implementation.createHTMLDocument('kept');\
                   const marker = d2.createElement('span');\
                   marker.id = 'm';\
                   d2.body.appendChild(marker);\
                   window.__detachedFromInert = d2.createElement('div');\
                 })();",
            )
            .expect("create inert docs");
        realm.context.with(|ctx| ctx.run_gc());
        let swept_inert = world.borrow().reclaim_unreachable_nodes();
        assert!(
            swept_inert >= 50,
            "dead inert document nodes must be reclaimed: {swept_inert}"
        );
        assert_eq!(
            realm
                .eval("window.__detachedFromInert.ownerDocument.getElementById('m').tagName")
                .expect("ownerDocument preserved"),
            "SPAN",
            "holding a detached node from an inert document keeps its ownerDocument tree intact"
        );

        drop(realm);
        drop(world);
        drop(shared);
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#concept-document-bc
    #[test]
    fn drop_rendering_state_clears_style_and_layout_while_preserving_dom() {
        let (shared, _stop, world, realm) = realm_with(
            Arc::new(NullServices::default()),
            "https://detach.test/",
            "<!doctype html><style>p::before { content: 'x'; } p { color: red; }</style><body><p id='t' data-k='v'>hello</p></body>",
        );
        {
            let world_ref = world.borrow();
            let mut parsed = world_ref.main_document_mut().expect("main doc");
            parsed.document.base.resolve_if_needed(0.0);
            assert!(
                parsed.document.base.tree().iter().any(|(id, _)| parsed
                    .document
                    .base
                    .primary_styles(id)
                    .is_some()),
                "resolved document should carry style data"
            );
            parsed.document.drop_rendering_state();
            assert_eq!(
                parsed.document.base.styles().len(),
                1,
                "drop_rendering_state must drop all element StyleSlots (keeping only root Document)"
            );
            assert!(
                !parsed.document.base.tree().iter().any(|(id, node)| {
                    node.element_data().is_some()
                        && parsed.document.base.primary_styles(id).is_some()
                }),
                "drop_rendering_state must clear element stylo data"
            );
            assert!(
                parsed.document.base.layout().is_empty(),
                "drop_rendering_state must clear LayoutTable"
            );
            assert!(
                parsed.document.base.fragment_tree().is_empty(),
                "drop_rendering_state must clear FragmentTree"
            );
            parsed.document.base.resolve_if_needed(0.0);
            assert!(
                !parsed.document.base.layout().is_empty()
                    && !parsed.document.base.fragment_tree().is_empty(),
                "resolve_if_needed must rebuild LayoutTable and FragmentTree after drop_rendering_state"
            );
            assert!(
                parsed.document.base.tree().iter().any(|(id, node)| {
                    node.element_data().is_some()
                        && parsed.document.base.primary_styles(id).is_some()
                }),
                "resolve_if_needed must cleanly restyle after drop_rendering_state"
            );
        }
        assert_eq!(
            realm
                .eval("const p = document.getElementById('t'); `${p.getAttribute('data-k')}:${p.textContent}`")
                .expect("dom intact"),
            "v:hello",
            "DOM attributes and text remain intact after dropping rendering state"
        );

        drop(realm);
        drop(world);
        drop(shared);
    }
}

crate::js::host_fn::host_fn!(wrap_deliver_mutations = deliver_mutations(ctx) -> try ());
crate::js::host_fn::host_fn!(wrap_update_selectedcontents = update_selectedcontents(ctx) -> try ());
crate::js::host_fn::host_fn!(wrap_is_proxy = is_proxy(value: Value<'js>) -> bool);
crate::js::host_fn::host_fn!(wrap_identity = identity(ctx) -> try Object<'js>);
crate::js::host_fn::host_fn!(wrap_languages = languages(ctx) -> try Vec<String>);
crate::js::host_fn::host_fn!(wrap_user_agent = user_agent(ctx) -> try String);
crate::js::host_fn::host_fn!(wrap_navigator_platform = navigator_platform(ctx) -> try String);
crate::js::host_fn::host_fn!(wrap_emulation = emulation(ctx) -> try Object<'js>);
crate::js::host_fn::host_fn!(wrap_fully_active = fully_active(ctx) -> try bool);
crate::js::host_fn::host_fn!(wrap_match_media = match_media(ctx, query: String) -> bool);
crate::js::host_fn::host_fn!(wrap_max_touch_points = max_touch_points(ctx) -> f64);
crate::js::host_fn::host_fn!(wrap_viewport_size = viewport_size(ctx) -> Vec<f64>);
crate::js::host_fn::host_fn!(wrap_device_pixel_ratio = device_pixel_ratio(ctx) -> f64);
crate::js::host_fn::host_fn!(wrap_resolved_style = resolved_style(ctx, element: Value<'js>, property: rquickjs::String<'js>, pseudo: i32) -> String);
crate::js::host_fn::host_fn!(wrap_has_computed_style = has_computed_style(ctx, element: Value<'js>) -> bool);
crate::js::host_fn::host_fn!(wrap_parse_pseudo_element = parse_pseudo_element(text: String) -> i32);
crate::js::host_fn::host_fn!(wrap_computed_style_names = computed_style_names(ctx, element: Value<'js>, pseudo: i32) -> try Array<'js>);
crate::js::host_fn::host_fn!(wrap_mark_html_dda = mark_html_dda(object: rquickjs::Object<'js>) -> ());
crate::js::host_fn::host_fn!(wrap_window_add_event_listener = window_add_event_listener(ctx, this: rquickjs::prelude::This<Value<'js>>, typ: Value<'js>, callback: Value<'js>, options: rquickjs::prelude::Opt<Value<'js>>) -> try ());
crate::js::host_fn::host_fn!(wrap_window_remove_event_listener = window_remove_event_listener(ctx, this: rquickjs::prelude::This<Value<'js>>, typ: Value<'js>, callback: Value<'js>, options: rquickjs::prelude::Opt<Value<'js>>) -> try ());
crate::js::host_fn::host_fn!(wrap_window_dispatch_event = window_dispatch_event(ctx, this: rquickjs::prelude::This<Value<'js>>, event: Class<'js, JsEvent>) -> try bool);
crate::js::host_fn::host_fn!(wrap_window_dispatch_trusted_event = window_dispatch_trusted_event(ctx, event: Class<'js, JsEvent>) -> try bool);
crate::js::host_fn::host_fn!(wrap_get_node_handler = get_node_handler(ctx, node: Value<'js>, name: String) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_set_node_handler = set_node_handler(ctx, node: Value<'js>, name: String, value: Value<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_get_window_reflecting_handler = get_window_reflecting_handler(ctx, node: Value<'js>, name: String) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_set_window_reflecting_handler = set_window_reflecting_handler(ctx, node: Value<'js>, name: String, value: Value<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_get_window_handler = get_window_handler(ctx, name: String) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_set_window_handler = set_window_handler(ctx, name: String, value: Value<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_get_html_host = get_html_host(ctx, value: Value<'js>, serializable: bool, shadow_roots: Vec<Value<'js>>) -> try rquickjs::String<'js>);
crate::js::host_fn::host_fn!(wrap_set_html_unsafe_host = set_html_unsafe_host(ctx, value: Value<'js>, html: String, run_scripts: bool) -> try ());
crate::js::host_fn::host_fn!(wrap_insert_html_unsafe_host = insert_html_unsafe_host(ctx, value: Value<'js>, html: String, position: String, run_scripts: bool) -> try ());

fn wrap_construct_custom_event<'js>(
    params: rquickjs::function::Params<'_, 'js>,
) -> Result<Value<'js>> {
    let ctx = params.ctx().clone();
    params.check_params(rquickjs::function::ParamRequirement::any())?;
    let mut access = params.access();
    let args = <rquickjs::function::Rest<Value<'js>> as rquickjs::function::FromParam>::from_param(
        &mut access,
    )?;
    events::construct_custom_event(ctx, args)
}

fn wrap_init_custom_event<'js>(params: rquickjs::function::Params<'_, 'js>) -> Result<Value<'js>> {
    let ctx = params.ctx().clone();
    params.check_params(rquickjs::function::ParamRequirement::any())?;
    let mut access = params.access();
    let args = <rquickjs::function::Rest<Value<'js>> as rquickjs::function::FromParam>::from_param(
        &mut access,
    )?;
    crate::js::host_fn::finish(events::init_custom_event(ctx.clone(), args)?, &ctx)
}

fn wrap_construct_security_policy_violation_event<'js>(
    params: rquickjs::function::Params<'_, 'js>,
) -> Result<Value<'js>> {
    let ctx = params.ctx().clone();
    params.check_params(rquickjs::function::ParamRequirement::any())?;
    let mut access = params.access();
    let args = <rquickjs::function::Rest<Value<'js>> as rquickjs::function::FromParam>::from_param(
        &mut access,
    )?;
    events::construct_security_policy_violation_event(ctx, args)
}

fn wrap_construct_node<'js>(params: rquickjs::function::Params<'_, 'js>) -> Result<Value<'js>> {
    let ctx = params.ctx().clone();
    params.check_params(rquickjs::function::ParamRequirement::single())?;
    let mut access = params.access();
    let name = <WebIdlString as rquickjs::function::FromParam>::from_param(&mut access)?;
    let args = <rquickjs::function::Rest<Value<'js>> as rquickjs::function::FromParam>::from_param(
        &mut access,
    )?;
    node::document::construct_node(ctx, name, args)
}

fn wrap_construct_node_in_frame<'js>(
    params: rquickjs::function::Params<'_, 'js>,
) -> Result<Value<'js>> {
    let ctx = params.ctx().clone();
    params.check_params(
        rquickjs::function::ParamRequirement::single()
            .combine(rquickjs::function::ParamRequirement::single()),
    )?;
    let mut access = params.access();
    let frame = <f64 as rquickjs::function::FromParam>::from_param(&mut access)?;
    let name = <WebIdlString as rquickjs::function::FromParam>::from_param(&mut access)?;
    let args = <rquickjs::function::Rest<Value<'js>> as rquickjs::function::FromParam>::from_param(
        &mut access,
    )?;
    node::document::construct_node_in_frame(ctx, frame, name, args)
}
