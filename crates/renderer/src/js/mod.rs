#![expect(
    clippy::needless_pass_by_value,
    reason = "the rquickjs native-function ABI passes Ctx and JS arguments by value"
)]

mod animation_frames;
mod bindings;
mod bridge;
mod canvas;
mod closed_window;
mod compression;
mod crypto;
pub(crate) mod deferred;
pub(crate) mod document_guard;
mod encoding;
mod events;
mod extension;

pub(crate) use events::handler_attribute_violations;
pub(crate) mod fonts;
mod host_fn;
mod intl;
pub(crate) mod lazy_load;
pub(crate) mod modules;
mod runtime;
mod script_cache;
mod shims;
mod stack;
pub(crate) mod stack_trace;
mod url_parts;
mod url_pattern;
pub(crate) mod world;

pub(crate) mod node_wrappers;
mod observers;
mod reactions;
pub(crate) mod retired_documents;

pub(crate) use bindings::ResourceTiming;
pub(crate) use bindings::finish_adoption;
pub(crate) use bindings::selector_matching_elements;
pub(crate) use bindings::{HandlerUpdate, install_parsed_handlers};
pub(crate) use bindings::{
    bounding_rect, element_at_point, element_client_quads, element_client_rects, quads_bounds,
    with_boxes,
};
pub(crate) use bindings::{custom_elements, host};

// https://w3c.github.io/IntersectionObserver/#compute-the-intersection
#[derive(Clone, Copy)]
pub(crate) enum ImplicitRootClip {
    TopLevel,
    ClippedOut {
        cross_origin: bool,
    },
    CrossOrigin {
        rect: [f64; 4],
    },
    SameOrigin {
        top_viewport: [f64; 4],
        ancestor_clip: [f64; 4],
    },
}
pub(crate) use bindings::{prepare_classic_script, prepare_parked_classic_script};
pub(crate) use bridge::js_number;
pub use runtime::Stop;
pub(crate) use runtime::{FrameRuntime, SharedRuntime};
pub(crate) use world::{FrameNavigation, NavigationTarget, RealmRegistry};

use crate::body_streams::BodyEvent;
use crate::engine::input::FrameInput;
use crate::protocol::TimeZone;
use crate::scheduler::SchedulerTaskId;
use crate::time_zone::{self, TimeZoneCell};

use enumerated::Enumerated;
use std::cell::{Cell, OnceCell, RefCell};
use std::fmt;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use rquickjs::{
    Array, Coerced, Context, Ctx, Exception, FromJs, Function, Object, Persistent, Runtime,
    TypedArray, Value, context::EvalOptions, prelude::Func,
};
use url::Url;

use ::extensions::ExtensionContext;

use crate::protocol::{
    ConsoleLevel, DialRequest, ExecutionTarget, FrameId, JsHeapLimit, ReferrerRequest,
    RequestPolicy, TargetName, WebSocketId, WebSocketOpenRequest, WebSocketPayload,
    WebSocketTarget, WindowId,
};

pub(crate) use world::{CreatorInfo, NavigationReferrer, PolicyContainer, RealmRequest, World};

const MAX_WORKER_RUNTIME_MEMORY: usize = 64 * 1024 * 1024;

// https://tc39.es/ecma262/#sec-agents
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RuntimeKind {
    Window,
    Worker,
}

#[derive(Default)]
struct RuntimeLimits {
    window_heap: Cell<JsHeapLimit>,
    // https://html.spec.whatwg.org/multipage/webappapis.html#the-javascript-agent
    applied: Cell<Option<(usize, usize)>>,
}

impl RuntimeLimits {
    fn heap_bytes(&self, kind: RuntimeKind) -> usize {
        match kind {
            RuntimeKind::Window => self.window_heap.get().bytes(),
            RuntimeKind::Worker => MAX_WORKER_RUNTIME_MEMORY,
        }
    }
}
const DEFAULT_SCRIPT_BUDGET: Duration = Duration::from_secs(20);
// https://github.com/quickjs-ng/quickjs/blob/master/quickjs.c#L578 — UA-chosen 50 interrupt polls per millisecond; the ceiling only cuts a turn while the host clock has not advanced since the turn began, so a working clock stops a runaway script at its deadline however fast the interpreter polls, and a frozen clock still bounds the loop.
const JS_INTERRUPT_POLLS_PER_MS: u64 = 50;
pub const TURN_SCRIPT_BUDGET: Duration = Duration::from_secs(45);

// https://github.com/tinybrowser-dev/tinybrowser/issues/610 — cooperative hosting runs every worker on the one thread that must answer a synchronous network call, so such a call cannot make progress there.
const BLOCKING_NETWORK_ISSUE: &str = "https://github.com/tinybrowser-dev/tinybrowser/issues/610";

fn unsupported_blocking_network(feature: &str) -> String {
    format!("{feature} is not supported by the wasm surface; see {BLOCKING_NETWORK_ISSUE}")
}

#[derive(Clone, Copy)]
enum MicrotaskCheckpoint {
    Perform,
    Defer,
}

const BUILT_REALM_GC_THRESHOLD: usize = 4 * 1024 * 1024;

// https://webidl.spec.whatwg.org/#define-the-attributes
// https://webidl.spec.whatwg.org/#define-the-operations
const ISOLATED_DEFERRED_MEMBERS: &[&str] = &[
    "fetch",
    "navigator",
    "customElements",
    "structuredClone",
    "performance",
    "indexedDB",
    "crypto",
    "history",
    "cookieStore",
    "scheduler",
    "createImageBitmap",
    "postMessage",
    "origin",
    "parent",
    "top",
    "name",
    "open",
    "close",
    "length",
    "localStorage",
    "sessionStorage",
];

// https://webidl.spec.whatwg.org/#define-the-global-property-references
const ISOLATED_DEFERRED_INTERFACES: &[&str] = &[
    "Scheduler",
    "TaskController",
    "TaskPriorityChangeEvent",
    "TaskSignal",
    "Intl",
    "Request",
    "Response",
    "Headers",
    "TextEncoder",
    "TextDecoder",
    "TextEncoderStream",
    "TextDecoderStream",
    "ReadableStream",
    "WritableStream",
    "TransformStream",
    "CompressionStream",
    "DecompressionStream",
    "ByteLengthQueuingStrategy",
    "CountQueuingStrategy",
    "Blob",
    "File",
    "FileReader",
    "FileList",
    "XMLHttpRequest",
    "XMLHttpRequestEventTarget",
    "XMLHttpRequestUpload",
    "ProgressEvent",
    "WebSocket",
    "CloseEvent",
    "Navigator",
    "Origin",
    "CustomElementRegistry",
    "ElementInternals",
    "CustomStateSet",
    "MessageChannel",
    "MessagePort",
    "MessageEvent",
    "BroadcastChannel",
    "Performance",
    "PerformanceEntry",
    "PerformanceMark",
    "PerformanceMeasure",
    "PerformanceObserver",
    "PerformanceResourceTiming",
    "IDBFactory",
    "IDBDatabase",
    "IDBTransaction",
    "IDBObjectStore",
    "IDBIndex",
    "IDBCursor",
    "IDBKeyRange",
    "IDBRequest",
    "IDBOpenDBRequest",
    "Crypto",
    "SubtleCrypto",
    "CryptoKey",
    "PopStateEvent",
    "FormData",
    "Worker",
    "SharedWorker",
    "CookieStore",
    "CookieChangeEvent",
    "WebAssembly",
    "OffscreenCanvas",
    "FontFace",
    "FontFaceSet",
    "CanvasFilter",
    "DataTransfer",
    "OffscreenCanvasRenderingContext2D",
    "Storage",
    "StorageEvent",
    "FontFaceSetLoadEvent",
    "CSSRGB",
    "CSSHSL",
    "PluginArray",
    "MimeTypeArray",
    "WindowControlsOverlay",
    "NavigatorUAData",
    "UserActivation",
    "ReadableStreamDefaultReader",
    "ReadableStreamBYOBReader",
    "ReadableStreamDefaultController",
    "ReadableByteStreamController",
    "ReadableStreamBYOBRequest",
    "WritableStreamDefaultWriter",
    "WritableStreamDefaultController",
    "TransformStreamDefaultController",
    "Geolocation",
    "GeolocationPositionError",
    "GeolocationPosition",
    "GeolocationCoordinates",
    "PerformanceObserverEntryList",
    "PerformanceTiming",
    "PerformanceNavigation",
    "PerformanceNavigationTiming",
    "DOMStringList",
    "IDBVersionChangeEvent",
    "IDBRecord",
    "IDBCursorWithValue",
];

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-window-item
fn frame_indexes() -> impl Iterator<Item = String> {
    (0..crate::messaging::MAX_FRAMES).map(|index| index.to_string())
}

#[derive(Clone, Debug, PartialEq)]
pub enum ScriptValue {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    String(String),
    Node(crate::dom::tree::NodeId),
    List(Vec<ScriptValue>),
    Map(Vec<(String, ScriptValue)>),
}

// https://html.spec.whatwg.org/multipage/webappapis.html#prepare-the-script-element
#[derive(Clone)]
pub(crate) enum Script {
    Classic(ScriptElementSource),
    Module(ScriptElementSource),
    // https://html.spec.whatwg.org/multipage/webappapis.html#import-maps
    ImportMap(ScriptElementSource),
}

#[derive(Clone)]
pub(crate) enum ScriptElementSource {
    Inline { source: String, line: u32 },
    // https://url.spec.whatwg.org/#concept-url-blob-entry — parsing the URL takes the entry, so a later revocation does not reach it.
    Src(String, Option<crate::protocol::BlobRecord>),
}

impl Script {
    pub(crate) fn has_url(&self) -> bool {
        match self {
            Self::Classic(source) | Self::Module(source) | Self::ImportMap(source) => {
                matches!(source, ScriptElementSource::Src(..))
            }
        }
    }
}

#[derive(Debug)]
pub(crate) enum JsError {
    Engine(Box<str>),
    Interrupted,
    BadTimerId,
}

impl JsError {
    fn engine(err: impl fmt::Display) -> Self {
        Self::Engine(err.to_string().into_boxed_str())
    }
}

impl fmt::Display for JsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Engine(message) => f.write_str(message),
            Self::Interrupted => f.write_str("interrupted"),
            Self::BadTimerId => f.write_str("bad timer id"),
        }
    }
}

impl std::error::Error for JsError {}

// https://html.spec.whatwg.org/multipage/webappapis.html#run-a-module-script
pub(crate) enum ModuleEvalError {
    // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-the-descendants-of-and-link-a-module-script
    Link,
    // https://html.spec.whatwg.org/multipage/webappapis.html#run-a-module-script
    Runtime,
    Pending,
}

// https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
pub(crate) enum WorkerScriptError {
    Parse,
    Runtime,
    Interrupted,
}

impl From<rquickjs::Error> for JsError {
    fn from(err: rquickjs::Error) -> Self {
        Self::Engine(err.to_string().into_boxed_str())
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct JsFetchId(i32);

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct PageTimerId(i32);

pub(crate) struct TimeoutRequest {
    pub delay: Duration,
    pub js_id: PageTimerId,
    pub realm: crate::task_queue::RealmId,
}

pub(crate) struct ClearTimeoutRequest {
    pub js_id: PageTimerId,
    pub realm: crate::task_queue::RealmId,
}

pub(crate) struct AbortFetchRequest {
    pub js_id: JsFetchId,
    pub realm: crate::task_queue::RealmId,
}

pub(crate) struct JsFetchRequest {
    pub url: String,
    pub js_id: JsFetchId,
    pub realm: crate::task_queue::RealmId,
    pub method: net::Method,
    pub body: Vec<u8>,
    pub content_type: Option<String>,
    pub headers: Vec<(String, String)>,
    pub options: DialOptions,
}

pub(crate) struct DialOptions {
    pub(crate) referrer: crate::protocol::ReferrerRequest,
    pub(crate) cors: crate::protocol::CorsRequest,
    pub(crate) keepalive: bool,
    pub(crate) body_len: u64,
    // https://fetch.spec.whatwg.org/#concept-request-body
    pub(crate) has_body: bool,
    // https://fetch.spec.whatwg.org/#concept-body-source
    pub(crate) upload: Option<crate::protocol::UploadId>,
    pub(crate) integrity: Option<String>,
    pub(crate) cache: crate::protocol::RequestCache,
    pub(crate) delivery: crate::protocol::BodyDelivery,
    pub(crate) referrer_policy: Option<net::ReferrerPolicy>,
    // https://w3c.github.io/webdriver-bidi/#type-network-request-data
    pub(crate) initiator_type: Option<net::RequestInitiator>,
    // https://w3c.github.io/beacon/#sec-sendBeacon-method
    pub(crate) beacon: bool,
}

impl DialOptions {
    fn from_js(options: &Object<'_>, client_url: &url::Url) -> rquickjs::Result<Self> {
        fn enum_member<T>(
            ctx: &Ctx<'_>,
            options: &Object<'_>,
            key: &'static str,
            parse: impl Fn(&str) -> Option<T>,
        ) -> rquickjs::Result<T> {
            let value: String = options.get(key)?;
            parse(&value).ok_or_else(|| invalid_option(ctx, key, &value))
        }

        fn nullable_enum_member<T>(
            ctx: &Ctx<'_>,
            options: &Object<'_>,
            key: &'static str,
            parse: impl Fn(&str) -> Option<T>,
        ) -> rquickjs::Result<Option<T>> {
            match options.get::<_, Option<String>>(key)? {
                None => Ok(None),
                Some(value) => parse(&value)
                    .map(Some)
                    .ok_or_else(|| invalid_option(ctx, key, &value)),
            }
        }

        fn invalid_option(ctx: &Ctx<'_>, key: &'static str, value: &str) -> rquickjs::Error {
            Exception::throw_type(ctx, &format!("{key}: {value:?} is not a request option"))
        }

        let ctx = options.ctx();
        let referrer = match options.get::<_, Option<String>>("referrer")? {
            Some(value) => crate::protocol::ReferrerRequest::from_idl(&value, client_url)
                .ok_or_else(|| {
                    Exception::throw_type(ctx, &format!("referrer: {value:?} is not a referrer"))
                })?,
            None => crate::protocol::ReferrerRequest::NoReferrer,
        };
        let cors = crate::protocol::CorsRequest {
            // https://fetch.spec.whatwg.org/#concept-request-mode
            mode: enum_member(ctx, options, "mode", crate::protocol::CorsMode::from_idl)?,
            credentials: enum_member(
                ctx,
                options,
                "credentials",
                net::cors::CredentialsMode::from_idl,
            )?,
            redirect: enum_member(ctx, options, "redirect", net::cors::RedirectMode::from_idl)?,
        };
        let cache = nullable_enum_member(
            ctx,
            options,
            "cache",
            crate::protocol::RequestCache::from_idl,
        )?
        .unwrap_or_default();
        let delivery = enum_member(
            ctx,
            options,
            "delivery",
            crate::protocol::BodyDelivery::from_idl,
        )?;
        let referrer_policy =
            nullable_enum_member(ctx, options, "referrerPolicy", net::ReferrerPolicy::parse)?;
        Ok(Self {
            referrer,
            cors,
            keepalive: options
                .get::<_, Option<bool>>("keepalive")?
                .unwrap_or(false),
            body_len: options.get::<_, Option<u64>>("bodySize")?.unwrap_or(0),
            has_body: options.get::<_, Option<bool>>("hasBody")?.unwrap_or(false),
            upload: options
                .get::<_, Option<u64>>("upload")?
                .map(crate::protocol::UploadId::new),
            integrity: options.get::<_, Option<String>>("integrity")?,
            cache,
            delivery,
            referrer_policy,
            initiator_type: nullable_enum_member(
                ctx,
                options,
                "initiator",
                net::RequestInitiator::from_idl,
            )?,
            beacon: options.get::<_, Option<bool>>("beacon")?.unwrap_or(false),
        })
    }
}

// https://tc39.es/ecma262/#sec-math.random
// https://prng.di.unimi.it/splitmix64.c
#[must_use]
pub const fn derive_random_seed(seed: u64, index: u64) -> u64 {
    let mut mixed = seed.wrapping_add(index.wrapping_add(1).wrapping_mul(0x9E37_79B9_7F4A_7C15));
    mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    mixed ^ (mixed >> 31)
}

// https://bellard.org/quickjs/quickjs.html
#[derive(Clone)]
pub(crate) struct SharedJsRuntime {
    slot: Rc<OnceCell<Result<Runtime, Box<str>>>>,
    limits: Rc<RuntimeLimits>,
    // https://tc39.es/ecma262/#sec-systemtimezoneidentifier
    time_zone: TimeZoneCell,
}

impl Default for SharedJsRuntime {
    fn default() -> Self {
        Self::new(time_zone::time_zone_cell(TimeZone::host()))
    }
}

#[derive(Clone)]
pub(crate) struct JsRuntimeHandle {
    slot: Weak<OnceCell<Result<Runtime, Box<str>>>>,
    limits: Weak<RuntimeLimits>,
    time_zone: TimeZoneCell,
}

impl JsRuntimeHandle {
    pub(crate) fn shared(&self) -> Option<SharedJsRuntime> {
        Some(SharedJsRuntime {
            slot: self.slot.upgrade()?,
            limits: self.limits.upgrade()?,
            time_zone: Arc::clone(&self.time_zone),
        })
    }

    pub(crate) fn time_zone(&self) -> TimeZoneCell {
        Arc::clone(&self.time_zone)
    }

    pub(crate) fn set_time_zone(&self, zone: TimeZone) {
        time_zone::write_time_zone(&self.time_zone, zone);
    }

    // https://tc39.es/ecma262/#sec-math.random
    pub(crate) fn reseed_random(&self, seed: u64) {
        if let Some(shared) = self.shared() {
            shared.reseed_random(seed);
        }
    }

    fn set_limits(&self, kind: RuntimeKind, clock: &rt::Clock) {
        if let Some(shared) = self.shared() {
            shared.set_limits(kind, clock);
        }
    }

    fn get(&self, clock: &rt::Clock) -> Result<Runtime, JsError> {
        let owner = self
            .slot
            .upgrade()
            .ok_or_else(|| JsError::Engine("renderer JS runtime has been released".into()))?;
        SharedJsRuntime {
            slot: owner,
            limits: self
                .limits
                .upgrade()
                .ok_or_else(|| JsError::Engine("renderer JS runtime has been released".into()))?,
            time_zone: Arc::clone(&self.time_zone),
        }
        .get(clock)
        .cloned()
    }
}

impl SharedJsRuntime {
    pub(crate) fn new(time_zone: TimeZoneCell) -> Self {
        Self {
            slot: Rc::new(OnceCell::new()),
            limits: Rc::new(RuntimeLimits::default()),
            time_zone,
        }
    }

    pub(crate) fn time_zone(&self) -> TimeZoneCell {
        Arc::clone(&self.time_zone)
    }

    pub(crate) fn handle(&self) -> JsRuntimeHandle {
        JsRuntimeHandle {
            slot: Rc::downgrade(&self.slot),
            limits: Rc::downgrade(&self.limits),
            time_zone: Arc::clone(&self.time_zone),
        }
    }

    pub(crate) fn collect(&self) {
        if let Some(Ok(runtime)) = self.slot.get() {
            runtime.run_gc();
        }
    }

    // https://tc39.es/ecma262/#sec-math.random
    pub(crate) fn reseed_random(&self, seed: u64) {
        if let Some(Ok(runtime)) = self.slot.get() {
            runtime.reseed_random(seed);
        }
    }

    pub(crate) fn set_window_heap_limit(&self, limit: JsHeapLimit) {
        self.limits.window_heap.set(limit);
    }

    // https://tc39.es/ecma262/#sec-agents
    pub(crate) fn set_limits(&self, kind: RuntimeKind, clock: &rt::Clock) {
        let limits = (self.limits.heap_bytes(kind), stack::MAX_RUNTIME_STACK);
        if self.limits.applied.get() == Some(limits) {
            return;
        }
        if let Ok(runtime) = self.get(clock) {
            runtime.set_memory_limit(limits.0);
            runtime.set_max_stack_size(limits.1);
            self.limits.applied.set(Some(limits));
        }
    }

    pub(crate) fn get(&self, clock: &rt::Clock) -> Result<&Runtime, JsError> {
        let slot = self.slot.get_or_init(|| {
            let runtime = Runtime::new().map_err(|err| err.to_string().into_boxed_str())?;
            runtime.set_gc_threshold(BUILT_REALM_GC_THRESHOLD);
            // https://tc39.es/ecma262/#sec-date.now
            // https://w3c.github.io/hr-time/#dfn-time-origin
            let date_clock = clock.clone();
            runtime.set_date_now_handler(Some(Box::new(move || {
                runtime::date_now_millis(&date_clock)
            })));
            // https://tc39.es/ecma262/#sec-local-time-zone-adjustment
            let zone = Arc::clone(&self.time_zone);
            runtime.set_time_zone_offset_handler(Some(Box::new(move |epoch_ms| {
                time_zone::read_time_zone(&zone).offset_seconds(epoch_ms)
            })));
            // https://tc39.es/ecma262/#sec-abstract-operations-for-sharedarraybuffer-objects
            runtime.install_shared_array_buffer_hooks();
            runtime.set_loader(modules::WebModuleResolver, modules::WebModuleLoader);
            // https://html.spec.whatwg.org/multipage/webappapis.html#hostloadimportedmodule
            runtime.set_dynamic_import_handler(Some(Box::new(dynamic_import)));
            // https://tc39.es/proposal-defer-import-eval/
            runtime.set_deferred_property_handler(Box::new(|ctx, object, name, key| {
                deferred::define(&ctx, &object, &name, key)
            }));
            // https://html.spec.whatwg.org/multipage/webappapis.html#unhandled-promise-rejections
            runtime.set_host_promise_rejection_tracker(Some(Box::new(
                |ctx, promise, reason, handled| {
                    bindings::note_rejection(&ctx, promise, reason, handled);
                },
            )));
            // https://tc39.es/ecma262/#sec-evaluatecall
            // https://w3c.github.io/webappsec-csp/#can-compile-strings
            runtime.set_can_compile_strings(Some(Box::new(|ctx, source| {
                let Some(world) = bindings::try_world(&ctx) else {
                    return true;
                };
                if world.borrow().timer_string.replace(false) {
                    return true;
                }
                // https://w3c.github.io/webappsec-csp/#can-compile-strings
                if world.borrow().compiling_handler.get() {
                    return true;
                }
                // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-evaluate
                if world.borrow().browser_eval_depth.get() > 0 {
                    return true;
                }
                match csp_eval_violations(&ctx, &world, source) {
                    Ok(violations) if !net::csp::blocks(&violations) => true,
                    Ok(violations) => {
                        throw_eval_error(&ctx, &eval_denied_message(&violations));
                        false
                    }
                    Err(_) => false,
                }
            })));
            Ok(runtime)
        });
        slot.as_ref()
            .map_err(|message| JsError::Engine(message.clone()))
    }
}

// https://w3c.github.io/webappsec-csp/#effective-directive-for-a-request
fn module_destination(attributes: Option<&Value<'_>>) -> net::csp::Destination {
    let module_type = attributes
        .and_then(Value::as_object)
        .and_then(|attributes| attributes.get::<_, Option<String>>("type").ok().flatten());
    match module_type.as_deref() {
        Some("css") => net::csp::Destination::StyleSheet,
        Some("json" | "text") => net::csp::Destination::Connect,
        _ => net::csp::Destination::Script,
    }
}

// https://html.spec.whatwg.org/multipage/webappapis.html#hostloadimportedmodule
fn dynamic_import<'js>(
    ctx: Ctx<'js>,
    basename: &str,
    specifier: &str,
    attributes: Option<Value<'js>>,
    token: Value<'js>,
) {
    let Some(world) = bindings::try_world(&ctx) else {
        return;
    };
    let worker = matches!(
        world.borrow().kind,
        world::GlobalKind::DedicatedWorker { .. }
            | world::GlobalKind::SharedWorker { .. }
            | world::GlobalKind::ServiceWorker { .. }
    );
    if worker {
        if let Ok(promise) = rquickjs::Module::load_dynamic(&ctx, basename, specifier, attributes) {
            let _ = rquickjs::module::finish_dynamic_import(&ctx, token, Ok(promise));
        } else {
            let exception = ctx.catch();
            let _ = rquickjs::module::finish_dynamic_import(&ctx, token, Err(exception));
        }
        return;
    }
    let Ok(module_type) = modules::module_type_from_options(&ctx, attributes.as_ref()) else {
        let exception = ctx.catch();
        let _ = rquickjs::module::finish_dynamic_import(&ctx, token, Err(exception));
        return;
    };
    let (resolved, script) = {
        let world = world.borrow();
        (
            modules::resolve_module_reference(&world, basename, specifier),
            world
                .doc()
                .state
                .module_fetch_root
                .or(world.doc().state.current_script),
        )
    };
    let Some((base_url, url)) = resolved else {
        let message = format!("Failed to fetch dynamically imported module: {specifier}");
        let _ = Exception::throw_type(&ctx, &message);
        let exception = ctx.catch();
        let _ = rquickjs::module::finish_dynamic_import(&ctx, token, Err(exception));
        return;
    };
    let key = modules::ModuleKey::new(url, module_type);
    if modules::module_graph_loaded(&world.borrow(), &key) {
        let attributes = modules::dynamic_import_attributes(&ctx, module_type)
            .ok()
            .flatten();
        if let Ok(promise) = rquickjs::Module::load_dynamic(&ctx, basename, specifier, attributes) {
            let _ = rquickjs::module::finish_dynamic_import(&ctx, token, Ok(promise));
        } else {
            let exception = ctx.catch();
            let _ = rquickjs::module::finish_dynamic_import(&ctx, token, Err(exception));
        }
        return;
    }
    let options = world.borrow().script_fetch_options(script, basename);
    let destination = module_destination(attributes.as_ref());
    let realm = world.borrow().realm_id();
    let token = Persistent::save(&ctx, token);
    world
        .borrow()
        .queue_dynamic_import(world::DynamicImportRequest {
            realm,
            token,
            basename: basename.to_owned(),
            specifier: specifier.to_owned(),
            base_url,
            key,
            module_type,
            credentials: options.credentials,
            nonce: options.nonce,
            referrer_policy: options.referrer_policy,
            destination,
        });
}

// https://html.spec.whatwg.org/multipage/webappapis.html#perform-a-microtask-checkpoint
pub(super) fn perform_microtask_checkpoint(ctx: &Ctx<'_>) {
    JsRealm::perform_microtask_checkpoint(ctx);
}

// https://dom.spec.whatwg.org/#queue-a-mutation-observer-microtask
pub(crate) fn deliver_parser_mutations(ctx: &Ctx<'_>) {
    if let Err(error) = bindings::schedule_mutation_delivery(ctx) {
        bindings::host::report_callback_error(ctx, &error);
    }
    perform_microtask_checkpoint(ctx);
}

pub(crate) struct JsRealm {
    runtime: Runtime,
    context: Context,
    world: Rc<RefCell<World>>,
    stop: Arc<Stop>,
    terminate: Option<Arc<AtomicBool>>,
    budget_depth: Cell<usize>,
    turn_deadline: Rc<Cell<Option<Instant>>>,
    // https://html.spec.whatwg.org/multipage/imagebitmap-and-animations.html#animation-frames
    animation_frames: Rc<RefCell<animation_frames::AnimationFrames>>,
}

// https://html.spec.whatwg.org/multipage/webappapis.html#perform-a-microtask-checkpoint
thread_local! {
    static JS_TURN_DEPTH: Cell<usize> = const { Cell::new(0) };
    static ONLY_USER_INPUT_ON_STACK: Cell<bool> = const { Cell::new(false) };
    // https://html.spec.whatwg.org/multipage/webappapis.html#entry
    static ENTRY_WORLDS: RefCell<Vec<Weak<RefCell<World>>>> = const { RefCell::new(Vec::new()) };
    static BACKUP_INCUMBENTS: RefCell<Vec<BackupIncumbent>> = const { RefCell::new(Vec::new()) };
}

// https://tc39.es/ecma262/#execution-context-stack
pub(crate) fn is_execution_context_stack_empty() -> bool {
    JS_TURN_DEPTH.with(|depth| depth.get() == 0)
}

// https://html.spec.whatwg.org/multipage/webappapis.html#clean-up-after-running-script — the engine's input handling is not script, so the stack under a listener it calls is empty
pub(crate) fn run_user_input<T>(dispatch: impl FnOnce() -> T) -> T {
    let outer = ONLY_USER_INPUT_ON_STACK.replace(true);
    let result = dispatch();
    ONLY_USER_INPUT_ON_STACK.set(outer);
    result
}

// https://html.spec.whatwg.org/multipage/webappapis.html#clean-up-after-running-a-callback
pub(crate) fn run_callback<T>(
    ctx: &Ctx<'_>,
    callback_context: Weak<RefCell<World>>,
    callback: impl FnOnce() -> T,
) -> T {
    let stack_becomes_empty = ONLY_USER_INPUT_ON_STACK.replace(false);
    let context = CallbackContext::prepare(ctx, callback_context);
    let result = callback();
    drop(context);
    if stack_becomes_empty {
        perform_microtask_checkpoint(ctx);
        ONLY_USER_INPUT_ON_STACK.set(true);
    }
    result
}

pub(crate) fn forget_registry(registry: &Rc<RefCell<RealmRegistry>>) {
    bindings::forget_registry(registry);
}

// https://html.spec.whatwg.org/multipage/webappapis.html#entry-realm
pub(crate) fn entry_world() -> Option<Rc<RefCell<World>>> {
    ENTRY_WORLDS.with(|worlds| worlds.borrow().last().and_then(Weak::upgrade))
}

// https://html.spec.whatwg.org/multipage/webappapis.html#prepare-to-run-script
struct EntryWorld;

impl EntryWorld {
    fn push(world: &Rc<RefCell<World>>) -> Self {
        ENTRY_WORLDS.with(|worlds| worlds.borrow_mut().push(Rc::downgrade(world)));
        Self
    }
}

// https://html.spec.whatwg.org/multipage/webappapis.html#clean-up-after-running-script
impl Drop for EntryWorld {
    fn drop(&mut self) {
        ENTRY_WORLDS.with(|worlds| {
            worlds.borrow_mut().pop();
        });
    }
}

// https://html.spec.whatwg.org/multipage/webappapis.html#backup-incumbent-settings-object-stack — a script below `stack_depth` has a skip-when-determining-incumbent counter above zero
struct BackupIncumbent {
    world: Weak<RefCell<World>>,
    stack_depth: usize,
}

// https://html.spec.whatwg.org/multipage/webappapis.html#prepare-to-run-a-callback
struct CallbackContext;

impl CallbackContext {
    fn prepare(ctx: &Ctx<'_>, world: Weak<RefCell<World>>) -> Self {
        let stack_depth = ctx.stack_depth();
        BACKUP_INCUMBENTS.with(|incumbents| {
            incumbents
                .borrow_mut()
                .push(BackupIncumbent { world, stack_depth });
        });
        Self
    }
}

// https://html.spec.whatwg.org/multipage/webappapis.html#clean-up-after-running-a-callback
impl Drop for CallbackContext {
    fn drop(&mut self) {
        BACKUP_INCUMBENTS.with(|incumbents| {
            incumbents.borrow_mut().pop();
        });
    }
}

// https://html.spec.whatwg.org/multipage/webappapis.html#incumbent-settings-object — a callback that stores no callback context has the settings object of the running host function
pub(crate) fn incumbent_world(ctx: &Ctx<'_>) -> Option<Rc<RefCell<World>>> {
    let stack_depth = ctx.stack_depth();
    let (callback_depth, callback_context) = BACKUP_INCUMBENTS.with(|incumbents| {
        incumbents.borrow().last().map_or((0, None), |incumbent| {
            (incumbent.stack_depth, incumbent.world.upgrade())
        })
    });
    // https://html.spec.whatwg.org/multipage/webappapis.html#topmost-script-having-execution-context — a function of an engine script stands for a host function, which has no script
    (0..stack_depth.saturating_sub(callback_depth))
        .find_map(|level| {
            let realm = ctx.stack_frame_realm(level)?;
            let script = ctx.script_or_module_name(level.cast_signed())?;
            (!bridge::is_engine_script(&script.to_string().ok()?)).then_some(realm)
        })
        .and_then(|realm| bindings::try_world(&realm))
        .or(callback_context)
        .or_else(|| bindings::try_world(ctx))
}

struct JsTurn {
    outer: bool,
}

impl JsTurn {
    fn enter() -> Self {
        JS_TURN_DEPTH.with(|depth| {
            let outer = depth.get() == 0;
            depth.set(depth.get().saturating_add(1));
            Self { outer }
        })
    }
}

impl Drop for JsTurn {
    fn drop(&mut self) {
        JS_TURN_DEPTH.with(|depth| depth.set(depth.get().saturating_sub(1)));
    }
}

impl JsRealm {
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding
    pub(crate) fn add_binding(&self, name: &str) -> Result<(), JsError> {
        let world = self.world.clone();
        self.context
            .with(|ctx| install_binding_global(&ctx, &world, name))
    }

    pub(crate) fn new(
        shared: &JsRuntimeHandle,
        world: Rc<RefCell<World>>,
        stop: Arc<Stop>,
    ) -> Result<Self, JsError> {
        Self::with_install(shared, world, stop, None, RuntimeKind::Window)
    }

    pub(crate) fn new_worker(
        shared: &JsRuntimeHandle,
        world: Rc<RefCell<World>>,
        stop: Arc<Stop>,
        terminate: Arc<AtomicBool>,
    ) -> Result<Self, JsError> {
        Self::with_install(shared, world, stop, Some(terminate), RuntimeKind::Worker)
    }

    fn with_install(
        shared: &JsRuntimeHandle,
        world: Rc<RefCell<World>>,
        stop: Arc<Stop>,
        terminate: Option<Arc<AtomicBool>>,
        kind: RuntimeKind,
    ) -> Result<Self, JsError> {
        let clock = world.borrow().runtime.clock.clone();
        shared.set_limits(kind, &clock);
        let runtime = shared.get(&clock)?;
        let context = Context::full(&runtime)?;
        let turn_deadline = Rc::clone(&world.borrow().runtime.turn_deadline);
        let host = Self {
            runtime,
            context,
            world,
            stop,
            terminate,
            budget_depth: Cell::new(0),
            turn_deadline,
            animation_frames: Rc::new(RefCell::new(animation_frames::AnimationFrames::default())),
        };
        if kind == RuntimeKind::Worker {
            if let Err(error) = host.install_worker() {
                return Err(host.install_failure(error));
            }
        } else if let Err(error) = host.install() {
            return Err(host.install_failure(error));
        }
        if host.world.borrow().runtime.services.expose_gc()
            && let Err(error) = host.context.with(|ctx| -> Result<(), JsError> {
                let func = Function::new(ctx.clone(), |ctx: Ctx<'_>| {
                    ctx.run_gc();
                    if let Ok(world) = bindings::world(&ctx) {
                        let _ = world.borrow().reclaim_unreachable_nodes();
                    }
                })?;
                let global = ctx.globals();
                let prop = rquickjs::object::Property::from(func)
                    .writable()
                    .configurable();
                global.prop("gc", prop)?;
                Ok(())
            })
        {
            return Err(host.install_failure(error));
        }
        host.world.borrow_mut().realm_context = Some(host.context.clone());
        Ok(host)
    }

    fn install_failure(&self, error: JsError) -> JsError {
        let message = self.context.with(|ctx| {
            let value = ctx.catch();
            value
                .as_string()
                .and_then(|text| text.to_string().ok())
                .or_else(|| {
                    value.as_object().and_then(|object| {
                        let read = |name| object.get::<_, Option<String>>(name).ok().flatten();
                        Some(format!("{}\n{}", read("message")?, read("stack")?))
                    })
                })
                .unwrap_or_else(|| format!("{value:?}"))
        });
        JsError::Engine(format!("realm install failed: {error}: {message}").into_boxed_str())
    }

    pub(crate) fn enter_turn(&self) -> ScriptTurn {
        ScriptTurn::enter(&self.turn_deadline)
    }

    pub(crate) fn eval(&self, source: &str) -> Result<String, JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let value: Value = eval_classic(&ctx, source)?;
                render_eval_result(&ctx, value)
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#report-the-error
    // https://tc39.es/ecma262/#sec-hostresolveimportedmodule
    fn enter_script_url<T>(&self, url: &str, run: impl FnOnce() -> T) -> T {
        let previous = {
            let world = self.world.borrow();
            let mut doc = world.doc_mut();
            let previous = doc.state.current_script_url.take();
            doc.state.current_script_url = url::Url::parse(url).ok();
            previous
        };
        let result = run();
        self.world.borrow().doc_mut().state.current_script_url = previous;
        result
    }

    pub(crate) fn eval_classic_script(
        &self,
        source: &str,
        base_line: u32,
        filename: &str,
        report_filename: &str,
    ) -> Result<(), JsError> {
        let services = self.world.borrow().runtime.services.clone();
        self.enter_script_url(filename, || {
            self.with_budget(None, MicrotaskCheckpoint::Perform, || {
                self.context.with(|ctx| {
                    let run = || {
                        script_cache::compile_classic(&ctx, &*services, source, filename)?
                            .eval::<Value>()
                    };
                    match run() {
                        Ok(_) => Ok(()),
                        Err(error) => {
                            report_script_error(&ctx, &error, base_line, report_filename);
                            Err(JsError::from(error))
                        }
                    }
                })
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    pub(crate) fn eval_worker_script(
        &self,
        source: &str,
        filename: &str,
    ) -> Result<(), WorkerScriptError> {
        let services = self.world.borrow().runtime.services.clone();
        let outcome = self.enter_script_url(filename, || {
            self.with_budget(None, MicrotaskCheckpoint::Perform, || {
                self.context.with(|ctx| {
                    let run = || {
                        script_cache::compile_classic(&ctx, &*services, source, filename)?
                            .eval::<Value>()
                    };
                    match run() {
                        Ok(_) => Ok(None),
                        Err(error) if !error.is_exception() => {
                            report_script_error(&ctx, &error, 0, filename);
                            Ok(Some(WorkerScriptError::Runtime))
                        }
                        Err(_) => {
                            let caught = ctx.catch();
                            if is_script_parse_error(&caught) {
                                Ok(Some(WorkerScriptError::Parse))
                            } else {
                                bindings::report_exception_value(&ctx, caught, 0, filename);
                                Ok(Some(WorkerScriptError::Runtime))
                            }
                        }
                    }
                })
            })
        });
        match outcome {
            Ok(None) => Ok(()),
            Ok(Some(error)) => Err(error),
            // https://html.spec.whatwg.org/multipage/webappapis.html#clean-up-after-running-script
            Err(JsError::Interrupted) => Err(WorkerScriptError::Interrupted),
            Err(_) => Err(WorkerScriptError::Runtime),
        }
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-a-single-module-script
    pub(crate) fn declare_module(
        &self,
        name: &str,
    ) -> std::result::Result<Vec<modules::ModuleKey>, modules::ModuleError> {
        let failure = std::cell::RefCell::new(None);
        let Some(key) = modules::ModuleKey::from_name(name) else {
            return Err(modules::ModuleError::Fetch);
        };
        let result = self.enter_script_url(name, || {
            self.with_budget(None, MicrotaskCheckpoint::Defer, || {
                self.context
                    .with(|ctx| match modules::declare_cached(&ctx, &key) {
                        Ok((_, requests)) => Ok(requests),
                        Err(error) => {
                            // https://html.spec.whatwg.org/multipage/webappapis.html#concept-script-error-to-rethrow
                            let caught = ctx.catch();
                            if !caught.is_undefined() {
                                *failure.borrow_mut() =
                                    Some(rquickjs::Persistent::save(&ctx, caught));
                            }
                            Err(error.into())
                        }
                    })
            })
        });
        match result {
            Ok(requests) => Ok(requests),
            Err(_) => Err(failure
                .into_inner()
                .map_or(modules::ModuleError::Fetch, modules::ModuleError::Script)),
        }
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#run-a-module-script
    pub(crate) fn eval_cached_module(&self, name: &str) -> Result<(), ModuleEvalError> {
        let mut outcome: Result<(), modules::ModuleEvalFailure> = Ok(());
        self.enter_script_url(name, || {
            self.with_budget(None, MicrotaskCheckpoint::Perform, || {
                self.context.with(|ctx| {
                    outcome = modules::eval_cached(&ctx, name);
                    Ok(())
                })
            })
        })
        .map_err(|_| ModuleEvalError::Runtime)?;
        match std::mem::replace(&mut outcome, Ok(())) {
            Ok(()) => Ok(()),
            Err(modules::ModuleEvalFailure::Link(exception)) => {
                if let Some(exception) = exception {
                    self.report_module_exception(name, &exception);
                }
                Err(ModuleEvalError::Link)
            }
            Err(modules::ModuleEvalFailure::Pending) => Err(ModuleEvalError::Pending),
            Err(modules::ModuleEvalFailure::Runtime(exception)) => {
                self.report_module_exception(name, &exception);
                Err(ModuleEvalError::Runtime)
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#report-an-exception
    fn report_module_exception(&self, name: &str, exception: &Persistent<Value<'static>>) {
        self.context.with(|ctx| {
            if let Ok(caught) = exception.clone().restore(&ctx) {
                let (base_line, filename) =
                    modules::module_error_location(&self.world.borrow(), name);
                bindings::report_exception_value(&ctx, caught, base_line, &filename);
            }
        });
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#concept-script-error-to-rethrow
    pub(crate) fn report_module_error(&self, key: &modules::ModuleKey) {
        let error = self.world.borrow().doc().state.module_map.error(key);
        if let Some(modules::ModuleError::Script(exception)) = error {
            self.report_module_exception(key.url.as_ref(), &exception);
        }
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#hostloadimportedmodule
    pub(crate) fn finish_dynamic_import(
        &self,
        token: Persistent<Value<'static>>,
        basename: &str,
        specifier: &str,
        module_type: modules::ModuleType,
    ) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let token = token.restore(&ctx)?;
                let attributes = modules::dynamic_import_attributes(&ctx, module_type)?;
                if let Ok(promise) =
                    rquickjs::Module::load_dynamic(&ctx, basename, specifier, attributes)
                {
                    self.runtime
                        .finish_dynamic_import(&ctx, token, Ok(promise))?;
                } else {
                    let exception = ctx.catch();
                    self.runtime
                        .finish_dynamic_import(&ctx, token, Err(exception))?;
                }
                Ok(())
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#hostloadimportedmodule
    pub(crate) fn fail_dynamic_import(
        &self,
        token: Persistent<Value<'static>>,
        specifier: &str,
        error: modules::ModuleError,
    ) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let token = token.restore(&ctx)?;
                match error {
                    modules::ModuleError::Fetch => {
                        let message =
                            format!("Failed to fetch dynamically imported module: {specifier}");
                        let _ = Exception::throw_type(&ctx, &message);
                    }
                    // https://html.spec.whatwg.org/multipage/webappapis.html#concept-script-error-to-rethrow
                    modules::ModuleError::Script(value) => {
                        let value = value.restore(&ctx)?;
                        let _ = ctx.throw(value);
                    }
                }
                let exception = ctx.catch();
                self.runtime
                    .finish_dynamic_import(&ctx, token, Err(exception))?;
                Ok(())
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    pub(crate) fn eval_worker_module(&self, url: &str) -> Result<(), WorkerScriptError> {
        let outcome = self.enter_script_url(url, || {
            self.with_budget(None, MicrotaskCheckpoint::Perform, || {
                self.context.with(|ctx| {
                    let Ok(module) = modules::load_module(&ctx, url) else {
                        return Ok(Some(WorkerScriptError::Parse));
                    };
                    // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-the-descendants-of-and-link-a-module-script
                    let previous = {
                        let world = self.world.borrow();
                        let mut doc = world.doc_mut();
                        let previous = (
                            doc.state.declaring_module,
                            doc.state.current_script_url.take(),
                        );
                        doc.state.declaring_module = true;
                        doc.state.current_script_url = Url::parse(url).ok();
                        previous
                    };
                    let evaluated = module.eval();
                    {
                        let world = self.world.borrow();
                        let mut doc = world.doc_mut();
                        doc.state.declaring_module = previous.0;
                        doc.state.current_script_url = previous.1;
                    }
                    let Ok((_, promise)) = evaluated else {
                        return Ok(Some(WorkerScriptError::Parse));
                    };
                    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
                    self.world.borrow().doc_mut().state.module_client_origin = None;
                    match promise.finish::<()>() {
                        Ok(()) => Ok(None),
                        Err(error) => {
                            report_script_error(&ctx, &error, 0, url);
                            Ok(Some(WorkerScriptError::Runtime))
                        }
                    }
                })
            })
        });
        // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
        self.world.borrow().doc_mut().state.module_client_origin = None;
        match outcome {
            Ok(None) => Ok(()),
            Ok(Some(error)) => Err(error),
            Err(JsError::Interrupted) => Err(WorkerScriptError::Interrupted),
            Err(_) => Err(WorkerScriptError::Runtime),
        }
    }

    pub(crate) fn eval_value_deadline(
        &self,
        source: crate::ScriptSource<&str>,
        deadline: Option<Instant>,
    ) -> Result<crate::js::ScriptValue, JsError> {
        // https://w3c.github.io/webdriver-bidi/#command-script-evaluate
        let _driver = match source {
            crate::ScriptSource::DriverEval(_)
            | crate::ScriptSource::Isolated { .. }
            | crate::ScriptSource::ExtensionIsolated { .. }
            | crate::ScriptSource::ExtensionUserScript { .. } => {
                Some(DriverScope::enter(&self.world))
            }
            crate::ScriptSource::Page(_) | crate::ScriptSource::BrowserStrict(_) => None,
        };
        self.with_budget(deadline, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let value: Value = match source {
                    crate::ScriptSource::Page(source) => eval_classic(&ctx, source)?,
                    crate::ScriptSource::DriverEval(source) => {
                        let evaluate: Function = ctx.eval(format!(
                            "(function(host) {{ 'use strict'; return (\n{}\n); }})",
                            source.as_str()
                        ))?;
                        match evaluate.call((bridge::object(&ctx)?,)) {
                            Ok(value) => value,
                            Err(error) => return Err(caught_error(&ctx, error)),
                        }
                    }
                    crate::ScriptSource::BrowserStrict(source)
                    | crate::ScriptSource::Isolated { source, .. }
                    | crate::ScriptSource::ExtensionIsolated { source, .. }
                    | crate::ScriptSource::ExtensionUserScript { source, .. } => {
                        let evaluate: Function = ctx.eval(format!(
                            "(function(host) {{ 'use strict'; return (\n{source}\n); }})"
                        ))?;
                        match evaluate.call((bridge::object(&ctx)?,)) {
                            Ok(value) => value,
                            Err(error) => return Err(caught_error(&ctx, error)),
                        }
                    }
                };
                decode_value(&ctx, value)
            })
        })
    }

    pub(crate) fn node_for_handle(
        &self,
        object_id: &str,
    ) -> Result<Option<crate::dom::tree::NodeId>, JsError> {
        self.context
            .with(
                |ctx| -> rquickjs::Result<Option<crate::dom::tree::NodeId>> {
                    let host = bridge::object(&ctx)?;
                    let handles: Object = host.get("__tb_handles")?;
                    let value: Value = handles.get(object_id)?;
                    Ok(bindings::host_node_id(&ctx, &value))
                },
            )
            .map_err(JsError::engine)
    }

    pub(crate) fn intern_node(
        &self,
        node: crate::dom::tree::NodeId,
    ) -> Result<crate::DomRemoteNode, JsError> {
        self.context
            .with(|ctx| -> rquickjs::Result<crate::DomRemoteNode> {
                let host = bridge::object(&ctx)?;
                let value = bindings::wrap_node(&ctx, node)?;
                // https://chromedevtools.github.io/devtools-protocol/tot/DOM/#method-resolveNode
                let object_id = {
                    let remote = self.world.borrow_mut().remote_id(node);
                    self.world.borrow().scoped_handle(format!("dom-{remote}"))
                };
                let handles: Object = host.get("__tb_handles")?;
                handles.set(object_id.as_str(), value)?;
                let description = {
                    let world = self.world.borrow();
                    world.document(node).map_or_else(String::new, |parsed| {
                        crate::dom::tree::node_name(
                            parsed.base(),
                            node,
                            crate::dom::tree::NameCase::for_content_type(parsed.content_type),
                        )
                        .unwrap_or_default()
                    })
                };
                Ok(crate::DomRemoteNode {
                    object_id,
                    class_name: "Node".to_owned(),
                    description,
                })
            })
            .map_err(JsError::engine)
    }

    // https://wicg.github.io/scheduling-apis/#sec-patches-html-event-loop-processing
    pub(crate) fn run_scheduler_task(&self, id: SchedulerTaskId) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let run: Function = bridge::object(&ctx)?.get("__tbRunSchedulerTask")?;
                let ran = run.call::<_, ()>((js_number(id.0),));
                // https://wicg.github.io/scheduling-apis/#set-the-continuation-state-value
                ctx.set_job_state(Value::new_undefined(ctx.clone()));
                Ok(ran?)
            })
        })
    }

    pub(crate) fn fire_timer(&self, js_id: PageTimerId) -> Result<(), JsError> {
        // https://w3c.github.io/webdriver-bidi/#command-script-evaluate
        let driver = self
            .world
            .borrow()
            .driver_timers
            .borrow_mut()
            .remove(&js_id.0);
        let _driver = driver.then(|| DriverScope::enter(&self.world));
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let timeouts: Array = bridge::object(&ctx)?.get("__tb_timeouts")?;
                let idx = usize::try_from(js_id.0).map_err(|_| JsError::BadTimerId)?;
                // https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#timers
                let value: Value = timeouts.get(idx)?;
                timeouts.as_object().remove(js_id.0)?;
                if value.is_undefined() || value.is_null() {
                    return Ok(());
                }
                if let Some(func) = value.as_function() {
                    if let Err(error) = func.call::<_, ()>(()) {
                        bindings::host::report_callback_error(&ctx, &error);
                    }
                    return Ok(());
                }
                // https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#dom-settimeout
                let code = Coerced::<String>::from_js(&ctx, value)?.0;
                let mut options = EvalOptions::default();
                options.strict = false;
                if let Err(error) = ctx.eval_with_options::<Value, _>(code.as_str(), options) {
                    report_script_error(&ctx, &error, 0, "");
                }
                Ok(())
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/workers.html#dom-worker-postmessage
    // https://w3c.github.io/ServiceWorker/#serviceworkercontainer-interface
    pub(crate) fn deliver_service_worker_notice(&self, notice: &str) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let deliver: Function = bridge::object(&ctx)?.get("__tbServiceWorkerNotice")?;
                deliver.call::<_, ()>((notice,))?;
                Ok(())
            })
        })
    }

    // https://w3c.github.io/ServiceWorker/#extendableevent-interface
    pub(crate) fn deliver_service_worker_event(
        &self,
        event: &service_workers::ServiceWorkerEvent,
    ) -> Result<(), JsError> {
        let Ok(json) = serde_json::to_string(event) else {
            return Ok(());
        };
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let deliver: Function = bridge::object(&ctx)?.get("__tbServiceWorkerEvent")?;
                deliver.call::<_, ()>((json,))?;
                Ok(())
            })
        })
    }

    pub(crate) fn deliver_worker_event(
        &self,
        worker: u64,
        payload: &str,
        ports: &[u64],
    ) -> Result<(), JsError> {
        let ports = ports.to_vec();
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let deliver: Function = bridge::object(&ctx)?.get("__tbWorkerEvent")?;
                deliver.call::<_, ()>((worker, payload, ports))?;
                Ok(())
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#message-port-post-message-steps
    pub(crate) fn deliver_worker_message(
        &self,
        payload: &str,
        ports: &[u64],
    ) -> Result<(), JsError> {
        let ports = ports.to_vec();
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let deliver: Function = bridge::object(&ctx)?.get("__tbWorkerDeliverMessage")?;
                deliver.call::<_, ()>((payload, ports))?;
                Ok(())
            })
        })
    }

    pub(crate) fn deliver_worker_error(
        &self,
        worker: u64,
        message: &str,
        filename: &str,
        lineno: u32,
        colno: u32,
    ) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let deliver: Function = bridge::object(&ctx)?.get("__tbWorkerErrorEvent")?;
                deliver.call::<_, ()>((worker, message, filename, lineno, colno))?;
                Ok(())
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    pub(crate) fn deliver_worker_load_error(&self, worker: u64) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let deliver: Function = bridge::object(&ctx)?.get("__tbWorkerLoadErrorEvent")?;
                deliver.call::<_, ()>((worker,))?;
                Ok(())
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/workers.html#dom-sharedworkerglobalscope-onconnect
    pub(crate) fn deliver_shared_connect(&self, endpoint: u64) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let deliver: Function = bridge::object(&ctx)?.get("__tbWorkerConnect")?;
                deliver.call::<_, ()>((endpoint,))?;
                Ok(())
            })
        })
    }

    // https://drafts.csswg.org/cssom-view/#run-the-resize-steps
    pub(crate) fn report_visual_viewport_changes(&self) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let host = bridge::object(&ctx)?;
                let Some(func) =
                    host.get::<_, Option<Function>>("__tbReportVisualViewportChanges")?
                else {
                    return Ok(());
                };
                func.call::<_, ()>(())?;
                Ok(())
            })
        })
    }

    // https://drafts.csswg.org/cssom-view/#evaluate-media-queries-and-report-changes
    // https://w3c.github.io/webdriver-bidi/#module-emulation
    pub(crate) fn report_emulation_changes(&self) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                for name in ["__tbEmulationChanged", "__tbGeolocationEmulationChanged"] {
                    if let Some(func) = deferred::evaluated_host_function(&ctx, name)? {
                        func.call::<_, ()>(())?;
                    }
                }
                Ok(())
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#update-the-visibility-state
    pub(crate) fn report_visibility_change(&self) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let host = bridge::object(&ctx)?;
                let Some(func) = host.get::<_, Option<Function>>("__tbVisibilityChanged")? else {
                    return Ok(());
                };
                func.call::<_, ()>(())?;
                Ok(())
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/system-state.html#event-online
    pub(crate) fn report_network_state_changes(&self) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let host = bridge::object(&ctx)?;
                let Some(func) = host.get::<_, Option<Function>>("__tbNetworkStateChanged")? else {
                    return Ok(());
                };
                func.call::<_, ()>(())?;
                Ok(())
            })
        })
    }

    pub(crate) fn report_media_changes(&self) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let host = bridge::object(&ctx)?;
                let Some(func) = host.get::<_, Option<Function>>("__tbReportMediaChanges")? else {
                    return Ok(());
                };
                func.call::<_, ()>(())?;
                Ok(())
            })
        })
    }

    // https://fetch.spec.whatwg.org/#concept-http-network-fetch
    pub(crate) fn deliver_body_event(&self, event: BodyEvent) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let bridge = bridge::object(&ctx)?;
                match event {
                    BodyEvent::Read { stream, read } => {
                        let finish: Function = bridge.get("__tbFinishBodyRead")?;
                        let failed = read.is_err();
                        let ended = read.as_ref().is_ok_and(|part| part.ended);
                        let chunk = read
                            .ok()
                            .filter(|part| !part.bytes.is_empty())
                            .map(|part| TypedArray::new(ctx.clone(), part.bytes))
                            .transpose()?;
                        finish.call::<_, ()>((stream.get(), chunk, ended, failed))?;
                    }
                    BodyEvent::Upload { upload, wants_more } => {
                        let resume: Function = bridge.get("__tbResumeUpload")?;
                        resume.call::<_, ()>((upload.get(), wants_more))?;
                    }
                }
                Ok(())
            })
        })
    }

    pub(crate) fn finish_js_fetch(
        &self,
        js_id: JsFetchId,
        outcome: Option<crate::protocol::DialOutcome>,
    ) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let cbs: Object = bridge::object(&ctx)?.get("__tb_fetchCbs")?;
                let Some(func) = cbs.get::<_, Option<Function>>(js_id.0)? else {
                    if let Some(crate::protocol::ResponseBody::Streamed(id)) =
                        outcome.as_ref().map(|outcome| &outcome.body)
                    {
                        self.world.borrow().runtime.services.cancel_stream(*id);
                    }
                    return Ok(());
                };
                // https://fetch.spec.whatwg.org/#concept-header-extract-mime-type
                let callback = Object::new(ctx.clone())?;
                if let Some(outcome) = outcome {
                    callback.set("status", i32::from(outcome.status))?;
                    callback.set("statusText", outcome.status_text)?;
                    // https://fetch.spec.whatwg.org/#concept-filtered-response-opaque
                    let url = if outcome.response_type.is_opaque() {
                        String::new()
                    } else {
                        outcome.final_url.to_string()
                    };
                    callback.set("url", url)?;
                    callback.set("contentType", outcome.content_type.unwrap_or_default())?;
                    callback.set(
                        "headers",
                        outcome
                            .headers
                            .into_iter()
                            .map(|(name, value)| vec![name, value])
                            .collect::<Vec<_>>(),
                    )?;
                    callback.set("responseType", outcome.response_type.as_str())?;
                    callback.set("redirectCount", outcome.redirect_count)?;
                    // https://fetch.spec.whatwg.org/#concept-response-body
                    let body = Object::new(ctx.clone())?;
                    match outcome.body {
                        crate::protocol::ResponseBody::Bytes(bytes) => {
                            body.set("kind", "bytes")?;
                            body.set("bytes", TypedArray::new(ctx.clone(), bytes)?)?;
                        }
                        crate::protocol::ResponseBody::Undecodable => {
                            body.set("kind", "undecodable")?;
                        }
                        crate::protocol::ResponseBody::Streamed(id) => {
                            body.set("kind", "stream")?;
                            body.set("id", id.get())?;
                        }
                    }
                    callback.set("body", body)?;
                } else {
                    // https://fetch.spec.whatwg.org/#concept-network-error
                    callback.set("status", 0i32)?;
                    callback.set("statusText", "")?;
                    callback.set("url", "")?;
                    callback.set("contentType", "")?;
                    callback.set("headers", Vec::<Vec<String>>::new())?;
                    callback.set("responseType", "error")?;
                    callback.set("redirectCount", 0u32)?;
                    let body = Object::new(ctx.clone())?;
                    body.set("kind", "bytes")?;
                    body.set("bytes", TypedArray::new(ctx.clone(), Vec::<u8>::new())?)?;
                    callback.set("body", body)?;
                }
                if let Err(error) = func.call::<_, ()>((callback,)) {
                    bindings::host::report_callback_error(&ctx, &error);
                }
                Ok(())
            })
        })
    }

    pub(crate) fn fire_load(&self) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                bindings::fire_window_load(&ctx)?;
                Ok(())
            })
        })
    }

    // https://w3c.github.io/navigation-timing/#marking-navigation-timing
    pub(crate) fn fire_navigation_timing_entry(&self) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                bindings::queue_navigation_timing_entry(&ctx)?;
                Ok(())
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#initialise-the-document-object
    pub(crate) fn replace_navigation_timing_entry(&self) -> Result<(), JsError> {
        self.context.with(|ctx| {
            bindings::replace_navigation_timing_entry(&ctx)?;
            Ok(())
        })
    }

    pub(crate) fn refresh_document(&self) -> Result<(), JsError> {
        self.context.with(|ctx| {
            bindings::refresh_document_global(&ctx)?;
            Ok(())
        })
    }

    // https://w3c.github.io/webdriver/#dfn-get-coordinates-relative-to-an-origin
    pub(crate) fn pointer_pos(&self, id: &str) -> Result<[f64; 2], JsError> {
        self.context.with(|ctx| {
            let get_pos: Function = bridge::object(&ctx)?.get("__tbWebDriverPointerPos")?;
            let pos: rquickjs::Array = get_pos.call((id,))?;
            let x: f64 = pos.get(0)?;
            let y: f64 = pos.get(1)?;
            Ok([x, y])
        })
    }

    // https://w3c.github.io/webdriver-bidi/#get-a-node
    pub(crate) fn has_bidi_attr_shared_id(&self, shared_id: &str) -> bool {
        self.context
            .with(|ctx| -> rquickjs::Result<bool> {
                let host = bridge::object(&ctx)?;
                let state: Value = host.get("__tbBidiState")?;
                let Some(state) = state.as_object() else {
                    return Ok(false);
                };
                let attr_by_id: Value = state.get("attrById")?;
                let Some(attr_by_id) = attr_by_id.as_object() else {
                    return Ok(false);
                };
                attr_by_id.contains_key(shared_id)
            })
            .unwrap_or(false)
    }

    // https://w3c.github.io/webdriver/#dfn-dispatch-tick-actions
    pub(crate) fn dispatch_input(
        &self,
        input: &FrameInput,
        deadline: Option<Instant>,
    ) -> Result<bool, JsError> {
        self.with_budget(deadline, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let dispatch: Function = bridge::object(&ctx)?.get("__tbWebDriverDispatchInput")?;
                Ok(dispatch.call((build_frame_entry(&ctx, input)?,))?)
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#update-document-for-history-step-application
    pub(crate) fn restore_history(
        &self,
        state: Option<&str>,
    ) -> Result<Persistent<Value<'static>>, JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Defer, || {
            self.context.with(|ctx| {
                let restore: Function = bridge::object(&ctx)?.get("__tbHistoryRestore")?;
                let state: Value = restore.call((state,))?;
                Ok(Persistent::save(&ctx, state))
            })
        })
    }

    // https://cookiestore.spec.whatwg.org/#process-cookie-changes
    pub(crate) fn process_cookie_changes(&self) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                process_cookie_changes_now(&ctx)?;
                Ok(())
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#the-hashchangeevent-interface
    pub(crate) fn fire_hash_change(&self, old_url: &str, new_url: &str) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                events::fire_trusted_hashchange(&ctx, old_url, new_url)?;
                Ok(())
            })
        })
    }

    pub(crate) fn fire_popstate(&self, state: &Persistent<Value<'static>>) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let state = state.clone().restore(&ctx)?;
                if let Err(error) = events::fire_trusted_popstate(&ctx, state) {
                    bindings::host::report_callback_error(&ctx, &error);
                }
                Ok(())
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
    pub(crate) fn fire_beforeunload(&self) -> Result<bool, JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                Ok(match events::fire_trusted_beforeunload(&ctx) {
                    Ok(canceled) => canceled,
                    Err(error) => {
                        bindings::host::report_callback_error(&ctx, &error);
                        false
                    }
                })
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#unload
    pub(crate) fn fire_unload(&self) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                if let Err(error) = events::fire_document_unload(&ctx) {
                    bindings::host::report_callback_error(&ctx, &error);
                }
                Ok(())
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-end
    pub(crate) fn fire_dom_content_loaded(&self) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                bindings::fire_dom_content_loaded(&ctx)?;
                Ok(())
            })
        })
    }

    pub(crate) fn fire_ready_state_change(&self) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                bindings::fire_ready_state_change(&ctx)?;
                Ok(())
            })
        })
    }

    pub(crate) fn fire_node_load(&self, id: crate::dom::tree::NodeId) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                bindings::fire_node_load(&ctx, id)?;
                Ok(())
            })
        })
    }

    pub(crate) fn font_face_settled(&self, id: u64, loaded: bool) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                bindings::font_face_settled(&ctx, id, loaded)?;
                Ok(())
            })
        })
    }

    // https://drafts.csswg.org/css-font-loading/#fontfaceset-pending-on-the-environment
    pub(crate) fn font_face_recheck(&self) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                bindings::font_face_recheck(&ctx)?;
                Ok(())
            })
        })
    }

    // https://w3c.github.io/resource-timing/#dfn-add-a-performanceresourcetiming-entry
    pub(crate) fn queue_resource_timing(
        &self,
        entry: bindings::ResourceTiming,
    ) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                bindings::queue_resource_timing(&ctx, entry)?;
                Ok(())
            })
        })
    }

    pub(crate) fn fire_node_error(&self, id: crate::dom::tree::NodeId) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                bindings::fire_node_error(&ctx, id)?;
                Ok(())
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#set-the-selection-range
    pub(crate) fn fire_text_control_select(
        &self,
        id: crate::dom::tree::NodeId,
    ) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                bindings::fire_text_control_select(&ctx, id)?;
                Ok(())
            })
        })
    }

    // https://w3c.github.io/selection-api/#dfn-fire-a-selectionchange-event
    pub(crate) fn fire_selectionchange(&self, id: crate::dom::tree::NodeId) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                bindings::fire_selectionchange(&ctx, id)?;
                Ok(())
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/interactive-elements.html#queue-a-details-toggle-event-task
    // https://html.spec.whatwg.org/multipage/interactive-elements.html#queue-a-dialog-toggle-event-task
    pub(crate) fn fire_toggle_task(
        &self,
        id: crate::dom::tree::NodeId,
        old_state: crate::dom::ToggleState,
        new_state: crate::dom::ToggleState,
    ) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                bindings::fire_toggle_task(&ctx, id, old_state, new_state)?;
                Ok(())
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/interactive-elements.html#the-dialog-element:close-event
    pub(crate) fn fire_dialog_close(&self, id: crate::dom::tree::NodeId) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                bindings::fire_dialog_close(&ctx, id)?;
                Ok(())
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/input.html#common-input-element-apis:show-the-picker,-if-applicable
    pub(crate) fn fire_file_picker_cancel(
        &self,
        id: crate::dom::tree::NodeId,
    ) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                bindings::fire_file_picker_cancel(&ctx, id)?;
                Ok(())
            })
        })
    }

    // https://drafts.csswg.org/cssom-view/#run-the-resize-steps
    pub(crate) fn fire_resize(&self) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                events::fire_trusted(&ctx, world::EventTargetKey::Window, "resize", false, false)?;
                Ok(())
            })
        })
    }

    // https://drafts.csswg.org/cssom-view/#run-the-scroll-steps
    pub(crate) fn fire_scroll_events(
        &self,
        events: &[layout::PendingScrollEvent],
    ) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                for event in events {
                    bindings::fire_scroll_event(&ctx, *event)?;
                }
                Ok(())
            })
        })
    }

    // https://drafts.csswg.org/cssom-view/#scrolling
    pub(crate) fn has_settled_scrolls(&self) -> bool {
        self.world
            .borrow()
            .handles
            .scroll_promises
            .iter()
            .any(bindings::ScrollPromise::can_settle)
    }

    // https://drafts.csswg.org/cssom-view/#scrolling
    pub(crate) fn settle_scroll_promises(&self) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                bindings::settle_scroll_promises(&ctx)?;
                Ok(())
            })
        })
    }

    // https://drafts.csswg.org/web-animations-1/#update-animations-and-send-events
    pub(crate) fn update_animations(&self, frame_time: f64) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                bindings::web_animations::update_animations(&ctx, frame_time)?;
                Ok(())
            })
        })
    }

    // https://drafts.csswg.org/web-animations-1/#waiting-for-the-associated-effect
    pub(crate) fn start_pending_animations(&self) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                bindings::web_animations::start_pending_animations(&ctx)?;
                Ok(())
            })
        })
    }

    // https://drafts.csswg.org/web-animations-1/#pending-animation-event-queue
    pub(crate) fn send_playback_events(&self) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                bindings::web_animations::send_playback_events(&ctx)?;
                Ok(())
            })
        })
    }

    pub(crate) fn animation_update_requested(&self) -> bool {
        self.world
            .borrow()
            .handles
            .animation_clock
            .update_requested()
    }

    // https://drafts.csswg.org/css-animations-1/#events
    pub(crate) fn fire_animation_events(
        &self,
        events: &[layout::animation_events::PendingAnimationEvent],
    ) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                for event in events {
                    bindings::fire_animation_event(&ctx, event)?;
                }
                Ok(())
            })
        })
    }

    // https://drafts.csswg.org/css-contain-2/#content-visibility-auto-state-changed
    pub(crate) fn fire_content_visibility_change(
        &self,
        change: layout::web_dom::content_visibility::ContentVisibilityChange,
    ) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                bindings::fire_content_visibility_change(&ctx, change)?;
                Ok(())
            })
        })
    }

    // https://drafts.csswg.org/resize-observer-1/#broadcast-resize-notifications-h
    pub(crate) fn broadcast_resize_observations(&self) -> Result<bool, JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let host = bridge::object(&ctx)?;
                let func = host.get::<_, Function>("__tbBroadcastResizeObservations")?;
                let delivered = func.call::<_, bool>(())?;
                Ok(delivered)
            })
        })
    }

    // https://drafts.csswg.org/resize-observer-1/#has-skipped-resize-observations
    pub(crate) fn has_pending_resize_observations(&self) -> Result<bool, JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let host = bridge::object(&ctx)?;
                let func = host.get::<_, Function>("__tbHasPendingResizeObservations")?;
                let pending = func.call::<_, bool>(())?;
                Ok(pending)
            })
        })
    }

    // https://drafts.csswg.org/resize-observer-1/#deliver-resize-error
    pub(crate) fn fire_resize_loop_error(&self) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let host = bridge::object(&ctx)?;
                let func = host.get::<_, Function>("__tbResizeLoopError")?;
                func.call::<_, ()>(())?;
                Ok(())
            })
        })
    }

    // https://w3c.github.io/IntersectionObserver/#run-the-update-intersection-observations-steps
    pub(crate) fn update_intersection_observations(
        &self,
        timestamp: f64,
        implicit_clip: ImplicitRootClip,
    ) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let host = bridge::object(&ctx)?;
                let func = host.get::<_, Function>("__tbUpdateIntersectionObservations")?;
                let to_array = |rect: [f64; 4]| -> Result<Value<'_>, rquickjs::Error> {
                    let array = rquickjs::Array::new(ctx.clone())?;
                    for (index, coord) in rect.into_iter().enumerate() {
                        array.set(index, coord)?;
                    }
                    Ok(array.into_value())
                };
                let (clip, ancestor_clip, cross_origin): (Value<'_>, Value<'_>, bool) =
                    match implicit_clip {
                        ImplicitRootClip::TopLevel => (
                            Value::new_null(ctx.clone()),
                            Value::new_null(ctx.clone()),
                            false,
                        ),
                        ImplicitRootClip::ClippedOut { cross_origin } => (
                            Value::new_bool(ctx.clone(), false),
                            Value::new_null(ctx.clone()),
                            cross_origin,
                        ),
                        ImplicitRootClip::CrossOrigin { rect } => {
                            (to_array(rect)?, Value::new_null(ctx.clone()), true)
                        }
                        ImplicitRootClip::SameOrigin {
                            top_viewport,
                            ancestor_clip,
                        } => (to_array(top_viewport)?, to_array(ancestor_clip)?, false),
                    };
                func.call::<_, ()>((timestamp, clip, ancestor_clip, cross_origin))?;
                Ok(())
            })
        })
    }

    pub(crate) fn fire_csp_violations(
        &self,
        target: crate::dom::tree::NodeId,
        violations: &[net::csp::Violation],
    ) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                bindings::fire_csp_violations(&ctx, target, violations)?;
                Ok(())
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#window-post-message-steps
    pub(crate) fn deliver_window_message(
        &self,
        source: u64,
        origin: &str,
        payload: &str,
        ports: &[u64],
    ) -> Result<bool, JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            let payload = payload.to_owned();
            let origin = origin.to_owned();
            let ports: Vec<f64> = ports.iter().map(|port| js_number(*port)).collect();
            let source = js_number(source);
            self.context.with(|ctx| {
                let deliver: Function = bridge::object(&ctx)?.get("__tbDeliverMessage")?;
                Ok(deliver.call((payload, source, origin, ports))?)
            })
        })
    }

    pub(crate) fn deliver_window_message_error(
        &self,
        source: u64,
        origin: &str,
    ) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            let origin = origin.to_owned();
            let source = js_number(source);
            self.context.with(|ctx| {
                let deliver: Function = bridge::object(&ctx)?.get("__tbDeliverMessageError")?;
                deliver.call::<_, ()>((source, origin))?;
                Ok(())
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#concept-storage-broadcast
    pub(crate) fn fire_storage_event(
        &self,
        event: &crate::storage::PendingStorageEvent,
    ) -> Result<(), JsError> {
        let kind = event.kind.as_str();
        let key = event.key.clone();
        let old_value = event.old_value.clone();
        let new_value = event.new_value.clone();
        let url = event.url.clone();
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let fire: Function = bridge::object(&ctx)?.get("__tbFireStorageEvent")?;
                fire.call::<_, ()>((kind, key, old_value, new_value, url))?;
                Ok(())
            })
        })
    }

    // https://websockets.spec.whatwg.org/#feedback-from-the-protocol
    pub(crate) fn fire_websocket_event(
        &self,
        id: WebSocketId,
        event: &crate::protocol::WebSocketEvent,
    ) -> Result<(), JsError> {
        let id = u32::try_from(id.0).unwrap_or(u32::MAX);
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                match event {
                    crate::protocol::WebSocketEvent::Open {
                        protocol,
                        extensions,
                    } => {
                        let fire: Function = bridge::object(&ctx)?.get("__tbWebSocketOpened")?;
                        fire.call::<_, ()>((id, protocol.clone(), extensions.clone()))?;
                    }
                    crate::protocol::WebSocketEvent::Message(payload) => match payload {
                        crate::protocol::WebSocketPayload::Text(text) => {
                            let fire: Function =
                                bridge::object(&ctx)?.get("__tbFireWebSocketEvent")?;
                            fire.call::<_, ()>((
                                id,
                                "message",
                                Some(text.clone()),
                                Option::<TypedArray<'_, u8>>::None,
                                0_u16,
                                String::new(),
                                true,
                            ))?;
                        }
                        crate::protocol::WebSocketPayload::Binary(bytes) => {
                            let fire: Function =
                                bridge::object(&ctx)?.get("__tbFireWebSocketEvent")?;
                            let bytes = TypedArray::new(ctx.clone(), bytes.clone())?;
                            fire.call::<_, ()>((
                                id,
                                "message",
                                Option::<String>::None,
                                Some(bytes),
                                0_u16,
                                String::new(),
                                true,
                            ))?;
                        }
                    },
                    crate::protocol::WebSocketEvent::Sent { bytes } => {
                        let fire: Function = bridge::object(&ctx)?.get("__tbWebSocketSent")?;
                        fire.call::<_, ()>((id, u32::try_from(*bytes).unwrap_or(u32::MAX)))?;
                    }
                    crate::protocol::WebSocketEvent::Fail => {
                        let fire: Function = bridge::object(&ctx)?.get("__tbFireWebSocketEvent")?;
                        fire.call::<_, ()>((
                            id,
                            "fail",
                            Option::<String>::None,
                            Option::<TypedArray<'_, u8>>::None,
                            0_u16,
                            String::new(),
                            true,
                        ))?;
                    }
                    crate::protocol::WebSocketEvent::Close {
                        code,
                        reason,
                        clean,
                    } => {
                        let fire: Function = bridge::object(&ctx)?.get("__tbFireWebSocketEvent")?;
                        fire.call::<_, ()>((
                            id,
                            "close",
                            Option::<String>::None,
                            Option::<TypedArray<'_, u8>>::None,
                            *code,
                            reason.clone(),
                            *clean,
                        ))?;
                    }
                }
                Ok(())
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#window-post-message-steps
    pub(crate) fn deliver_remote_message(
        &self,
        origin: &str,
        payload: &str,
        source: Option<WindowId>,
    ) -> Result<(), JsError> {
        let origin = origin.to_owned();
        let payload = payload.to_owned();
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let deliver: Function = bridge::object(&ctx)?.get("__tbDeliverRemoteMessage")?;
                deliver.call::<_, ()>((origin, payload, source.map(WindowId::get)))?;
                Ok(())
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#broadcasting-to-other-browsing-contexts
    pub(crate) fn deliver_broadcast_message(
        &self,
        origin: &str,
        name: &str,
        payload: &str,
        source: Option<u64>,
    ) -> Result<(), JsError> {
        let origin = origin.to_owned();
        let name = name.to_owned();
        let payload = payload.to_owned();
        let source = source.map(crate::js::js_number);
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let deliver: Function = bridge::object(&ctx)?.get("__tbDeliverBroadcast")?;
                deliver.call::<_, ()>((name, payload, origin, source))?;
                Ok(())
            })
        })
    }

    // https://developer.chrome.com/docs/extensions/reference/api — the shim turns the typed event into the listener call for the namespace it belongs to.
    pub(crate) fn deliver_extension_event(
        &self,
        event: &crate::ExtensionApiEvent,
    ) -> Result<(), JsError> {
        let payload = event.to_json();
        let payload =
            serde_json::to_string(&payload).map_err(|error| JsError::engine(error.to_string()))?;
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                let deliver: Function = bridge::object(&ctx)?.get("__tbDeliverExtensionEvent")?;
                deliver.call::<_, ()>((payload,))?;
                Ok(())
            })
        })
    }

    pub(crate) fn deliver_port_message(
        &self,
        endpoint: u64,
        payload: &str,
        ports: &[u64],
    ) -> Result<bool, JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            let payload = payload.to_owned();
            let ports: Vec<f64> = ports.iter().map(|port| js_number(*port)).collect();
            let endpoint = js_number(endpoint);
            self.context.with(|ctx| {
                let deliver: Function = bridge::object(&ctx)?.get("__tbDeliverPortMessage")?;
                Ok(deliver.call((endpoint, payload, ports))?)
            })
        })
    }

    pub(crate) fn deliver_port_message_error(&self, endpoint: u64) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            let endpoint = js_number(endpoint);
            self.context.with(|ctx| {
                let deliver: Function = bridge::object(&ctx)?.get("__tbDeliverPortMessageError")?;
                deliver.call::<_, ()>((endpoint,))?;
                Ok(())
            })
        })
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#disentangle
    pub(crate) fn deliver_port_close(&self, endpoint: u64) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            let endpoint = js_number(endpoint);
            self.context.with(|ctx| {
                let deliver: Function = bridge::object(&ctx)?.get("__tbDeliverPortClose")?;
                deliver.call::<_, ()>((endpoint,))?;
                Ok(())
            })
        })
    }

    pub(crate) fn deliver_mutations(&self) -> Result<(), JsError> {
        self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            self.context.with(|ctx| {
                bindings::schedule_mutation_delivery(&ctx)?;
                Ok(())
            })
        })
    }

    fn interrupt_poll_ceiling(budget: Duration) -> u64 {
        let polls = budget
            .as_nanos()
            .saturating_mul(u128::from(JS_INTERRUPT_POLLS_PER_MS))
            / 1_000_000;
        u64::try_from(polls).unwrap_or(u64::MAX)
    }

    fn with_budget<T>(
        &self,
        deadline: Option<Instant>,
        checkpoint: MicrotaskCheckpoint,
        operation: impl FnOnce() -> Result<T, JsError>,
    ) -> Result<T, JsError> {
        let _entry = EntryWorld::push(&self.world);
        if self.budget_depth.get() > 0 {
            return operation();
        }
        self.budget_depth.set(1);
        let outcome = self.with_budget_outer(deadline, checkpoint, operation);
        self.budget_depth.set(0);
        outcome
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#script-nesting-level
    pub(crate) fn with_parser_turn<T>(&self, operation: impl FnOnce() -> T) -> T {
        let mut slot = None;
        let _ = self.with_budget(None, MicrotaskCheckpoint::Perform, || {
            slot = Some(operation());
            Ok(())
        });
        slot.expect("the parser turn operation always runs")
    }

    fn with_budget_outer<T>(
        &self,
        deadline: Option<Instant>,
        checkpoint: MicrotaskCheckpoint,
        operation: impl FnOnce() -> Result<T, JsError>,
    ) -> Result<T, JsError> {
        // https://html.spec.whatwg.org/multipage/webappapis.html#perform-a-microtask-checkpoint
        let turn = JsTurn::enter();
        if !turn.outer {
            return operation();
        }
        let entry = deadline.unwrap_or_else(|| Instant::now() + DEFAULT_SCRIPT_BUDGET);
        let deadline = self
            .turn_deadline
            .get()
            .map_or(entry, |turn| entry.min(turn));
        let budget = deadline.saturating_duration_since(Instant::now());
        let poll_ceiling = Self::interrupt_poll_ceiling(budget);
        let interrupted = Rc::new(Cell::new(false));
        let flag = Rc::clone(&interrupted);
        let polls = Rc::new(Cell::new(0_u64));
        let poll_count = Rc::clone(&polls);
        let stop = Arc::clone(&self.stop);
        let terminate = self.terminate.clone();
        let interrupt_started = Instant::now();
        self.runtime.set_interrupt_handler(Some(Box::new(move || {
            let poll = poll_count.get().saturating_add(1);
            poll_count.set(poll);
            let now = Instant::now();
            let should_interrupt = stop.is_set()
                || terminate
                    .as_ref()
                    .is_some_and(|terminate| terminate.load(Ordering::Relaxed))
                || now >= deadline
                || (poll >= poll_ceiling && now == interrupt_started);
            flag.set(should_interrupt);
            should_interrupt
        })));
        let _clear = ClearInterrupt {
            runtime: &self.runtime,
        };
        let result = operation();
        // https://html.spec.whatwg.org/multipage/webappapis.html#clean-up-after-running-script
        let jobs = match checkpoint {
            MicrotaskCheckpoint::Perform => {
                let jobs = self.run_jobs();
                self.report_pending_rejections();
                jobs
            }
            MicrotaskCheckpoint::Defer => Ok(()),
        };
        if interrupted.get() {
            Err(JsError::Interrupted)
        } else {
            result.and_then(|value| jobs.map(|()| value))
        }
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#notify-about-rejected-promises
    fn report_pending_rejections(&self) {
        self.context.with(|ctx| {
            bindings::notify_rejected_promises(&ctx, &self.world);
        });
    }

    pub(crate) fn fire_rejection_tasks(&self) {
        self.context.with(|ctx| {
            bindings::fire_rejection_tasks(&ctx, &self.world);
        });
    }

    fn run_jobs(&self) -> Result<(), JsError> {
        self.context
            .with(|ctx| ctx.drain_jobs().map_err(JsError::engine))
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#perform-a-microtask-checkpoint
    pub(super) fn perform_microtask_checkpoint(ctx: &Ctx<'_>) {
        while ctx.drain_jobs().is_err() {}
        if let Ok(world) = bindings::world(ctx) {
            bindings::notify_rejected_promises(ctx, &world);
        }
    }

    fn capture_event_ctors(ctx: &Ctx<'_>, world: &Rc<RefCell<World>>) {
        for name in [
            "AnimationEvent",
            "BeforeUnloadEvent",
            "CompositionEvent",
            "ContentVisibilityAutoStateChangeEvent",
            "CustomEvent",
            "DeviceMotionEvent",
            "DeviceOrientationEvent",
            "DragEvent",
            "ErrorEvent",
            "FocusEvent",
            "HashChangeEvent",
            "KeyboardEvent",
            "MessageEvent",
            "MouseEvent",
            "PointerEvent",
            "SecurityPolicyViolationEvent",
            "StorageEvent",
            "TextEvent",
            "ToggleEvent",
            "TouchEvent",
            "TransitionEvent",
            "UIEvent",
        ] {
            if let Ok(ctor) = ctx.globals().get::<_, Object>(name) {
                world
                    .borrow_mut()
                    .handles
                    .event_ctors
                    .insert(name.to_owned(), Persistent::save(ctx, ctor));
            }
        }
    }

    fn install_isolated_extra_stubs(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
        let loaded = Cell::new(false);
        let extra_world = bindings::RealmWorld::of(ctx);
        let load = Function::new(ctx.clone(), move |ctx: Ctx<'_>| -> rquickjs::Result<()> {
            if loaded.replace(true) {
                return Ok(());
            }
            let Some(extra_world) = extra_world.upgrade() else {
                return Ok(());
            };
            let globals = ctx.globals();
            for name in ISOLATED_DEFERRED_MEMBERS
                .iter()
                .chain(ISOLATED_DEFERRED_INTERFACES)
            {
                globals.remove(*name)?;
            }
            for index in frame_indexes() {
                globals.remove(index)?;
            }
            fonts::install(&ctx)?;
            intl::install(&ctx)?;
            crypto::install(&ctx)
                .map_err(|err| Exception::throw_internal(&ctx, &err.to_string()))?;
            compression::install(&ctx)?;
            encoding::install(&ctx)?;
            Self::install_websocket_host_functions(&ctx, &extra_world)
                .map_err(|err| Exception::throw_internal(&ctx, &err.to_string()))?;
            bridge::evaluate_bundle(&ctx, &shims::ISOLATED_EXTRA)?;
            crate::js::canvas::install_serialization(&ctx)?;
            bindings::custom_elements::capture(&ctx)?;
            if let Ok(constructor) = ctx.globals().get::<_, Object>("PopStateEvent")
                && let Ok(prototype) = constructor.get::<_, Object>("prototype")
            {
                extra_world
                    .borrow_mut()
                    .intern_brand("PopStateEvent", Persistent::save(&ctx, prototype));
            }
            Self::capture_event_ctors(&ctx, &extra_world);
            Ok(())
        })?;
        bridge::object(ctx)?.set("__tbLoadWebApis", load.clone())?;
        let document: Object = ctx.globals().get("Document")?;
        let prototype: Object = document.get("prototype")?;
        let globals = ctx.globals();
        let members = ISOLATED_DEFERRED_MEMBERS.iter().copied();
        deferred::install_names(&globals, members, true, load.clone())?;
        let interfaces = ISOLATED_DEFERRED_INTERFACES.iter().copied();
        deferred::install_names(&globals, interfaces, false, load.clone())?;
        deferred::install_names(&globals, frame_indexes(), false, load.clone())?;
        deferred::install_names(&prototype, ["fonts"], true, load)
    }

    fn install(&self) -> Result<(), JsError> {
        let world = self.world.clone();
        let isolated = world.borrow().is_isolated();
        let observations_pending = Rc::clone(&world.borrow().observations_pending);
        bridge::prepare(&self.runtime, &world)?;
        self.context.with(|ctx| {
            bindings::install(&ctx, &world)?;
            self.install_task_host_functions(&ctx, &world)?;
            Self::install_animation_frame_host_functions(&ctx, &self.animation_frames)?;
            install_observation_host_functions(&ctx, &observations_pending)?;
            Self::install_document_host_functions(&ctx)?;
            Self::install_websocket_host_functions(&ctx, &world)?;
            Self::install_url_host_functions(&ctx)?;
            install_storage_host_functions(&ctx)?;
            install_window_host_functions(&ctx)?;
            install_window_messaging_functions(&ctx)?;
            install_history_host_functions(&ctx, &world)?;
            url_parts::install(&ctx)?;
            url_pattern::install(&ctx)?;
            bindings::install_messaging(&ctx)?;
            reactions::install(&ctx)?;
            if isolated {
                bridge::evaluate_bundle(&ctx, &shims::ISOLATED_CORE)?;
                let constructor: Object = ctx.globals().get("HashChangeEvent")?;
                let prototype: Object = constructor.get("prototype")?;
                world
                    .borrow_mut()
                    .intern_brand("HashChangeEvent", Persistent::save(&ctx, prototype));
                Self::capture_event_ctors(&ctx, &world);
                Self::install_isolated_extra_stubs(&ctx)?;
            } else {
                fonts::install(&ctx)?;
                intl::install(&ctx)?;
                crypto::install(&ctx)?;
                compression::install(&ctx)?;
                encoding::install(&ctx)?;
                bridge::evaluate_bundle(&ctx, &shims::WINDOW)?;
                crate::js::canvas::install_serialization(&ctx)?;
                bindings::custom_elements::capture(&ctx)?;
                for name in ["PopStateEvent", "HashChangeEvent"] {
                    let constructor: Object = ctx.globals().get(name)?;
                    let prototype: Object = constructor.get("prototype")?;
                    world
                        .borrow_mut()
                        .intern_brand(name, Persistent::save(&ctx, prototype));
                }
                Self::capture_event_ctors(&ctx, &world);
            }
            if let Some(context) = extension_context(&world) {
                Self::install_extension_api_ctx(&ctx, context)?;
            }
            Ok(())
        })
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds — a sandbox world adopted by an extension gains the chrome.* surface of that extension.
    pub(crate) fn install_extension_api(&self, context: ExtensionContext) -> Result<(), JsError> {
        self.context
            .with(|ctx| Self::install_extension_api_ctx(&ctx, context))
    }

    fn install_extension_api_ctx(ctx: &Ctx<'_>, context: ExtensionContext) -> Result<(), JsError> {
        crate::js::extension::install(ctx, context)?;
        bridge::evaluate_shim(ctx, &shims::CHROME)?;
        Ok(())
    }

    // https://html.spec.whatwg.org/multipage/workers.html#the-workerglobalscope-common-interface
    fn install_worker(&self) -> Result<(), JsError> {
        let world = self.world.clone();
        bridge::prepare(&self.runtime, &world)?;
        self.context.with(|ctx| {
            bindings::install_worker(&ctx, &world)?;
            intl::install(&ctx)?;
            self.install_task_host_functions(&ctx, &world)?;
            Self::install_url_host_functions(&ctx)?;
            Self::install_websocket_host_functions(&ctx, &world)?;
            Self::install_import_scripts_host(&ctx)?;
            crypto::install(&ctx)?;
            install_storage_host_functions(&ctx)?;
            url_parts::install(&ctx)?;
            url_pattern::install(&ctx)?;
            compression::install(&ctx)?;
            encoding::install(&ctx)?;
            bindings::install_messaging(&ctx)?;
            // https://html.spec.whatwg.org/multipage/workers.html#apis-available-to-workers
            crate::js::canvas::install(&ctx)?;
            bridge::evaluate_bundle(&ctx, &shims::WORKER)?;
            if let Some(context) = extension_context(&world) {
                Self::install_extension_api_ctx(&ctx, context)?;
            }
            Ok(())
        })
    }

    // https://html.spec.whatwg.org/multipage/workers.html#dom-workerglobalscope-importscripts
    fn install_import_scripts_host(ctx: &Ctx<'_>) -> Result<(), JsError> {
        let import_world = bindings::RealmWorld::of(ctx);
        bridge::object(ctx)?.set(
            "__tbImportScripts",
            Func::from(
                move |ctx: Ctx<'_>, url: String| -> rquickjs::Result<Option<String>> {
                    let Some(import_world) = import_world.upgrade() else {
                        return Ok(None);
                    };
                    resolve_imported_script(&ctx, &import_world, &url)
                },
            ),
        )?;
        // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-a-classic-worker-imported-script
        bridge::object(ctx)?.set(
            "__tbEvalImportedScript",
            Func::from(
                |ctx: Ctx<'_>, url: String, source: String| -> rquickjs::Result<()> {
                    let mut options = EvalOptions::default();
                    options.strict = false;
                    options.filename = Some(url);
                    match ctx.eval_with_options::<Value, _>(source.as_str(), options) {
                        Ok(_) => Ok(()),
                        Err(error) => {
                            let caught = if error.is_exception() {
                                ctx.catch()
                            } else {
                                rquickjs::String::from_str(ctx.clone(), &error.to_string())?
                                    .into_value()
                            };
                            Err(ctx.throw(caught))
                        }
                    }
                },
            ),
        )?;
        Ok(())
    }

    fn install_timer_host_functions(
        ctx: &Ctx<'_>,
        outbox: &crate::js::world::Outbox,
        realm: crate::task_queue::RealmId,
    ) -> Result<(), JsError> {
        let schedule_outbox = Rc::clone(outbox);
        bridge::object(ctx)?.set(
            "__scheduleTimeout",
            Func::from(move |ctx: Ctx<'_>, js_id: i32, delay: f64| {
                // https://w3c.github.io/webdriver-bidi/#command-script-evaluate
                if let Some(world) = bindings::try_world(&ctx) {
                    let world = world.borrow();
                    if world.browser_eval_depth.get() > 0 {
                        world.driver_timers.borrow_mut().insert(js_id);
                    }
                }
                schedule_outbox
                    .borrow_mut()
                    .push_back(RealmRequest::Timer(TimeoutRequest {
                        delay: Duration::from_millis(u64::from(millis(delay))),
                        js_id: PageTimerId(js_id),
                        realm,
                    }));
            }),
        )?;

        let cancel_outbox = Rc::clone(outbox);
        bridge::object(ctx)?.set(
            "__cancelTimeout",
            Func::from(move |ctx: Ctx<'_>, js_id: i32| {
                // https://w3c.github.io/webdriver-bidi/#command-script-evaluate
                if let Some(world) = bindings::try_world(&ctx) {
                    world.borrow().driver_timers.borrow_mut().remove(&js_id);
                }
                cancel_outbox
                    .borrow_mut()
                    .push_back(RealmRequest::ClearTimer(ClearTimeoutRequest {
                        js_id: PageTimerId(js_id),
                        realm,
                    }));
            }),
        )?;

        // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-consoleAPICalled
        let console_outbox = Rc::clone(outbox);
        bridge::object(ctx)?.set(
            "__tbConsoleCall",
            Func::from(
                move |ctx: Ctx<'_>, level: String, args: String| -> rquickjs::Result<()> {
                    let level = ConsoleLevel::parse_js(&level)
                        .ok_or_else(|| Exception::throw_type(&ctx, "unknown console level"))?;
                    // https://w3c.github.io/webdriver-bidi/#get-the-source
                    let world = bindings::try_world(&ctx)
                        .and_then(|world| world.borrow().isolated_name().map(str::to_owned));
                    let stack = stack_trace::current_frames(&ctx);
                    console_outbox
                        .borrow_mut()
                        .push_back(RealmRequest::Console {
                            level,
                            args,
                            stack,
                            world,
                        });
                    Ok(())
                },
            ),
        )?;

        // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-exceptionThrown
        let exception_outbox = Rc::clone(outbox);
        bridge::object(ctx)?.set(
            "__tbExceptionThrown",
            Func::from(
                move |ctx: Ctx<'_>,
                      text: String,
                      filename: String,
                      line: u32,
                      column: u32,
                      stack: rquickjs::function::Opt<String>| {
                    let stack = stack.0.unwrap_or_default();
                    let stack = match bindings::try_world(&ctx) {
                        Some(world) => stack_trace::call_frames_for(&world.borrow(), &stack),
                        None => Vec::new(),
                    };
                    exception_outbox
                        .borrow_mut()
                        .push_back(RealmRequest::ExceptionThrown {
                            text,
                            filename,
                            line,
                            column,
                            stack,
                        });
                },
            ),
        )?;

        Ok(())
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding
    fn install_binding_globals(ctx: &Ctx<'_>, world: &Rc<RefCell<World>>) -> Result<(), JsError> {
        let names: Vec<String> = world.borrow().win().bindings.borrow().clone();
        for name in names {
            install_binding_global(ctx, world, &name)?;
        }
        Ok(())
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-evaluate
    fn install_evaluation_host_functions(ctx: &Ctx<'_>) -> Result<(), JsError> {
        let begin_world = bindings::RealmWorld::of(ctx);
        bridge::object(ctx)?.set(
            "__tbBeginEvaluation",
            Func::from(move |id: String| {
                if let Some(begin_world) = begin_world.upgrade() {
                    begin_world
                        .borrow()
                        .win()
                        .evaluation_replies
                        .borrow_mut()
                        .insert(id, world::EvaluationSlot::Pending);
                }
            }),
        )?;

        let complete_world = bindings::RealmWorld::of(ctx);
        bridge::object(ctx)?.set(
            "__tbCompleteEvaluation",
            Func::from(move |id: String, text: String| {
                if let Some(complete_world) = complete_world.upgrade()
                    && let Some(slot) = complete_world
                        .borrow()
                        .win()
                        .evaluation_replies
                        .borrow_mut()
                        .get_mut(&id)
                {
                    *slot = world::EvaluationSlot::Complete(text);
                }
            }),
        )?;

        let pending_world = bindings::RealmWorld::of(ctx);
        bridge::object(ctx)?.set(
            "__tbEvaluationPending",
            Func::from(move |id: String| {
                pending_world.upgrade().is_some_and(|pending_world| {
                    matches!(
                        pending_world
                            .borrow()
                            .win()
                            .evaluation_replies
                            .borrow()
                            .get(&id),
                        Some(world::EvaluationSlot::Pending)
                    )
                })
            }),
        )?;

        let take_world = bindings::RealmWorld::of(ctx);
        bridge::object(ctx)?.set(
            "__tbTakeEvaluation",
            Func::from(move |id: String| -> String {
                let Some(take_world) = take_world.upgrade() else {
                    return r#"{"destroyed":true}"#.to_owned();
                };
                let world = take_world.borrow();
                let win = world.win();
                let mut replies = win.evaluation_replies.borrow_mut();
                match replies.remove(&id) {
                    Some(world::EvaluationSlot::Complete(text)) => text,
                    Some(world::EvaluationSlot::Pending) => {
                        replies.insert(id, world::EvaluationSlot::Pending);
                        r#"{"pending":true}"#.to_owned()
                    }
                    None => r#"{"destroyed":true}"#.to_owned(),
                }
            }),
        )?;

        let cancel_world = bindings::RealmWorld::of(ctx);
        bridge::object(ctx)?.set(
            "__tbCancelEvaluation",
            Func::from(move |id: String| {
                if let Some(cancel_world) = cancel_world.upgrade() {
                    cancel_world
                        .borrow()
                        .win()
                        .evaluation_replies
                        .borrow_mut()
                        .remove(&id);
                }
            }),
        )?;

        Ok(())
    }

    fn install_task_host_functions(
        &self,
        ctx: &Ctx<'_>,
        world: &Rc<RefCell<World>>,
    ) -> Result<(), JsError> {
        let outbox = Rc::clone(&self.world.borrow().outbox);
        let realm = self.world.borrow().realm_id();
        Self::install_timer_host_functions(ctx, &outbox, realm)?;
        Self::install_evaluation_host_functions(ctx)?;
        Self::install_binding_globals(ctx, world)?;
        install_header_policy_host_functions(ctx)?;
        install_mime_host_functions(ctx)?;
        install_sync_fetch(ctx)?;
        install_stream_host_functions(ctx, world)?;
        Self::install_csp_host_functions(ctx)?;
        let fetch_outbox = Rc::clone(&outbox);
        let fetch_world = bindings::RealmWorld::of(ctx);
        bridge::object(ctx)?.set(
            "__queueFetch",
            Func::from(
                move |url: String,
                      js_id: i32,
                      method: String,
                      body: TypedArray<'_, u8>,
                      content_type: Option<String>,
                      headers: Vec<Vec<String>>,
                      options: Object<'_>| {
                    let Some(fetch_world) = fetch_world.upgrade() else {
                        return Ok(());
                    };
                    let headers = header_pairs(headers)?;
                    let method = net::Method::parse(&method)
                        .map_err(|_| rquickjs::Error::new_from_js("method", "HTTP method"))?;
                    let client_url = fetch_world.borrow().doc().referrer_url.clone();
                    let options = DialOptions::from_js(&options, &client_url)?;
                    fetch_outbox
                        .borrow_mut()
                        .push_back(RealmRequest::Fetch(Box::new(JsFetchRequest {
                            url,
                            js_id: JsFetchId(js_id),
                            realm,
                            method,
                            body: crate::js::bindings::buffer_source_copy(&body),
                            content_type,
                            headers,
                            options,
                        })));
                    Ok::<(), rquickjs::Error>(())
                },
            ),
        )?;
        let cancel_fetch_outbox = Rc::clone(&outbox);
        bridge::object(ctx)?.set(
            "__cancelFetch",
            Func::from(move |js_id: i32| {
                cancel_fetch_outbox
                    .borrow_mut()
                    .push_back(RealmRequest::AbortFetch(AbortFetchRequest {
                        js_id: JsFetchId(js_id),
                        realm,
                    }));
            }),
        )?;
        Ok(())
    }

    // https://websockets.spec.whatwg.org/#the-websocket-interface
    fn install_websocket_host_functions(
        ctx: &Ctx<'_>,
        world: &Rc<RefCell<World>>,
    ) -> Result<(), JsError> {
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let outbox = Rc::clone(&world.borrow().outbox);
        let target = {
            let world = world.borrow();
            match world.target() {
                ExecutionTarget::Frame(frame) => WebSocketTarget::Document {
                    frame,
                    realm: world.realm_id().0,
                },
                ExecutionTarget::Worker(worker) => WebSocketTarget::Worker { worker },
            }
        };
        bridge::object(ctx)?.set(
            "__tbNextWebSocketId",
            Func::from(|| NEXT_ID.fetch_add(1, Ordering::Relaxed)),
        )?;
        Self::install_websocket_open_host(ctx, world, &outbox, target)?;
        let send_outbox = Rc::clone(&outbox);
        bridge::object(ctx)?.set(
            "__tbWebSocketSend",
            Func::from(
                move |id: u32, text: Option<String>, bytes: Option<TypedArray<'_, u8>>| -> bool {
                    let payload = match (text, bytes) {
                        (Some(text), _) => WebSocketPayload::Text(text),
                        (None, Some(bytes)) => WebSocketPayload::Binary(
                            crate::js::bindings::buffer_source_copy(&bytes),
                        ),
                        (None, None) => return false,
                    };
                    send_outbox
                        .borrow_mut()
                        .push_back(RealmRequest::WebSocketSend {
                            id: WebSocketId(u64::from(id)),
                            payload,
                        });
                    true
                },
            ),
        )?;
        let close_outbox = Rc::clone(&outbox);
        bridge::object(ctx)?.set(
            "__tbWebSocketClose",
            Func::from(move |id: u32, code: u16, reason: String| {
                close_outbox
                    .borrow_mut()
                    .push_back(RealmRequest::WebSocketClose {
                        id: WebSocketId(u64::from(id)),
                        code,
                        reason,
                    });
            }),
        )?;
        let cancel_outbox = Rc::clone(&outbox);
        bridge::object(ctx)?.set(
            "__tbWebSocketCancel",
            Func::from(move |id: u32| {
                cancel_outbox
                    .borrow_mut()
                    .push_back(RealmRequest::WebSocketCancel(WebSocketId(u64::from(id))));
            }),
        )?;
        Ok(())
    }

    // https://websockets.spec.whatwg.org/#the-websocket-interface
    fn install_websocket_open_host(
        ctx: &Ctx<'_>,
        world: &Rc<RefCell<World>>,
        outbox: &crate::js::world::Outbox,
        target: WebSocketTarget,
    ) -> Result<(), JsError> {
        let open_outbox = Rc::clone(outbox);
        let csp_world = bindings::RealmWorld::of(ctx);
        let initiator = {
            let world = world.borrow();
            let origin = world.doc.borrow().origin.clone();
            crate::protocol::SerializedOrigin::from(&origin)
        };
        bridge::object(ctx)?.set(
            "__tbWebSocketOpen",
            Func::from(
                move |id: u32, url: String, protocols: Vec<String>| -> bool {
                    let Ok(url) = Url::parse(&url) else {
                        return false;
                    };
                    if !matches!(url.scheme(), "ws" | "wss") || url.fragment().is_some() {
                        return false;
                    }
                    let id = WebSocketId(u64::from(id));
                    // https://websockets.spec.whatwg.org/#concept-websocket-establish — the CSP check runs on the request URL after ws becomes http and wss becomes https.
                    let mut csp_url = url.clone();
                    let csp_scheme = if url.scheme() == "ws" {
                        "http"
                    } else {
                        "https"
                    };
                    if csp_url.set_scheme(csp_scheme).is_err() {
                        return false;
                    }
                    let Some(csp_world) = csp_world.upgrade() else {
                        return false;
                    };
                    if !Self::csp_connect_allows(&csp_world, &csp_url) {
                        open_outbox
                            .borrow_mut()
                            .push_back(RealmRequest::WebSocketFail { target, id });
                        return true;
                    }
                    let ancestor_restricts_mixed_content =
                        csp_world.borrow().doc().ancestor_restricts_mixed_content();
                    open_outbox
                        .borrow_mut()
                        .push_back(RealmRequest::WebSocketOpen(WebSocketOpenRequest {
                            id,
                            target,
                            url,
                            initiator: initiator.clone(),
                            ancestor_restricts_mixed_content,
                            protocols,
                        }));
                    true
                },
            ),
        )?;
        Ok(())
    }

    fn install_csp_host_functions(ctx: &Ctx<'_>) -> Result<(), JsError> {
        let eval_world = bindings::RealmWorld::of(ctx);
        let csp_world = bindings::RealmWorld::of(ctx);
        bridge::object(ctx)?.set(
            "__tbCspAllowsEval",
            Func::from(
                move |ctx: Ctx<'_>, source: String| -> rquickjs::Result<bool> {
                    let Some(eval_world) = eval_world.upgrade() else {
                        return Ok(false);
                    };
                    let violations = csp_eval_violations(&ctx, &eval_world, &source)?;
                    Ok(!net::csp::blocks(&violations))
                },
            ),
        )?;
        let eval_world = bindings::RealmWorld::of(ctx);
        bridge::object(ctx)?.set(
            "__tbTimerEval",
            Func::from(
                move |ctx: Ctx<'_>,
                      code: String,
                      base: String,
                      credentials: String,
                      nonce: String,
                      referrer_policy: String|
                      -> rquickjs::Result<()> {
                    let Some(eval_world) = eval_world.upgrade() else {
                        return Ok(());
                    };
                    // https://html.spec.whatwg.org/multipage/webappapis.html#creating-a-classic-script
                    if eval_world.borrow().scripting_disabled() {
                        return Ok(());
                    }
                    let timer = crate::js::world::ScriptFetchOptions {
                        credentials: net::cors::CredentialsMode::from_idl(&credentials)
                            .unwrap_or_default(),
                        nonce,
                        referrer_policy: <net::ReferrerPolicy as enumerated::Enumerated>::parse(
                            &referrer_policy,
                        ),
                    };
                    let eval_name = base.clone();
                    let previous = {
                        let world = eval_world.borrow();
                        let mut doc = world.doc_mut();
                        let previous_url = doc.state.current_script_url.take();
                        doc.state.current_script_url = Url::parse(&base).ok();
                        doc.state
                            .classic_script_options
                            .insert(eval_name.clone(), timer.clone());
                        let previous_timer = doc.state.timer_script.replace(timer);
                        world.timer_string.set(true);
                        (previous_url, previous_timer)
                    };
                    let mut eval_options = rquickjs::context::EvalOptions::default();
                    eval_options.strict = false;
                    eval_options.filename = Some(eval_name);
                    let result = ctx
                        .eval_with_options::<Value, _>(code.as_str(), eval_options)
                        .map(|_| ());
                    let world = eval_world.borrow();
                    {
                        let mut doc = world.doc_mut();
                        doc.state.current_script_url = previous.0;
                        doc.state.timer_script = previous.1;
                    }
                    world.timer_string.set(false);
                    result
                },
            ),
        )?;
        Self::install_script_fetch_options_host(ctx)?;
        // https://w3c.github.io/webappsec-csp/#should-request-be-blocked-by-content-security-policy
        bridge::object(ctx)?.set(
            "__tbCspAllowsConnect",
            Func::from(move |url: String| {
                csp_world.upgrade().is_some_and(|csp_world| {
                    Url::parse(&url).is_ok_and(|url| Self::csp_connect_allows(&csp_world, &url))
                })
            }),
        )?;
        Ok(())
    }

    // https://w3c.github.io/webappsec-csp/#should-request-be-blocked-by-content-security-policy
    fn csp_connect_allows(world: &Rc<RefCell<World>>, url: &Url) -> bool {
        let world = world.borrow();
        let csp = world.effective_csp();
        let violations = {
            let doc = world.doc();
            csp.check_request(net::csp::RequestCheck {
                origin: &doc.origin,
                document_url: &doc.document_url,
                request_url: url,
                destination: net::csp::Destination::Connect,
                script: None,
            })
        };
        let blocked = net::csp::blocks(&violations);
        if blocked {
            let target = world.with_main_document(|parsed| parsed.base().root_node().id);
            world
                .outbox
                .borrow_mut()
                .push_back(RealmRequest::CspViolation(target, violations));
        }
        !blocked
    }

    // https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#timer-initialisation-steps
    fn install_script_fetch_options_host(ctx: &Ctx<'_>) -> Result<(), JsError> {
        let script_options = bindings::RealmWorld::of(ctx);
        bridge::object(ctx)?.set(
            "__tbCurrentScriptFetchOptions",
            Func::from(move || -> Vec<String> {
                let Some(script_options) = script_options.upgrade() else {
                    return Vec::new();
                };
                let world = script_options.borrow();
                let doc = world.doc();
                let script = doc.state.module_fetch_root.or(doc.state.current_script);
                let name = doc
                    .state
                    .current_script_url
                    .as_ref()
                    .map_or("", Url::as_str);
                let options = world.script_fetch_options(script, name);
                let base = doc
                    .state
                    .current_script_url
                    .clone()
                    .or_else(|| doc.base_url.clone())
                    .unwrap_or_else(|| doc.document_url.clone());
                vec![
                    base.to_string(),
                    options.credentials.as_keyword().to_owned(),
                    options.nonce,
                    options.referrer_policy.map_or_else(String::new, |policy| {
                        enumerated::Enumerated::keyword(policy).to_owned()
                    }),
                ]
            }),
        )?;
        Ok(())
    }

    fn install_document_host_functions(ctx: &Ctx<'_>) -> Result<(), JsError> {
        let cookie_get = bindings::RealmWorld::of(ctx);
        let cookie_set = bindings::RealmWorld::of(ctx);

        bridge::object(ctx)?.set(
            "__cookieGet",
            Func::from(move || {
                let Some(cookie_get) = cookie_get.upgrade() else {
                    return String::new();
                };
                let (services, url, partition_key) = {
                    let world = cookie_get.borrow();
                    (
                        world.runtime.services.clone(),
                        world.doc().document_url.clone(),
                        world.partition_key(),
                    )
                };
                services.cookies_for(&url, partition_key.as_deref())
            }),
        )?;

        crate::js::host_fn::register_host_fns!(
            bridge::object(ctx)?,
            ctx,
            [("__tbCookieAverse", 1, wrap_cookie_averse)]
        );

        bridge::object(ctx)?.set(
            "__cookieSet",
            Func::from(move |ctx: Ctx<'_>, value: String| -> rquickjs::Result<()> {
                let Some(cookie_set) = cookie_set.upgrade() else {
                    return Ok(());
                };
                let (services, url, partition_key) = {
                    let world = cookie_set.borrow();
                    (
                        world.runtime.services.clone(),
                        world.doc().document_url.clone(),
                        world.partition_key(),
                    )
                };
                services.set_cookie(&value, &url, partition_key.as_deref());
                // https://cookiestore.spec.whatwg.org/#process-cookie-changes
                cookie_set.borrow().notify_cookie_changes();
                report_cookie_change_failure(&ctx, process_cookie_changes_now(&ctx));
                Ok(())
            }),
        )?;

        Self::install_cookie_store_host_functions(ctx)
    }

    // https://cookiestore.spec.whatwg.org/#cookie-store-interface
    fn install_cookie_store_host_functions(ctx: &Ctx<'_>) -> Result<(), JsError> {
        // https://cookiestore.spec.whatwg.org/#dom-cookiestore-get
        let creation_url = bindings::RealmWorld::of(ctx);
        bridge::object(ctx)?.set(
            "__tbCookieStoreCreationUrl",
            Func::from(move || {
                creation_url
                    .upgrade()
                    .map_or_default(|world| cookie_store_url(&world.borrow()).to_string())
            }),
        )?;

        // https://cookiestore.spec.whatwg.org/#set-a-cookie
        crate::js::host_fn::register_host_fns!(
            bridge::object(ctx)?,
            ctx,
            [(
                "__tbCookieStorePublicSuffix",
                1,
                wrap_cookie_store_public_suffix
            )]
        );

        // https://cookiestore.spec.whatwg.org/#set-a-cookie
        crate::js::host_fn::register_host_fns!(
            bridge::object(ctx)?,
            ctx,
            [(
                "__tbCookieStoreParseDomain",
                1,
                wrap_cookie_store_parse_domain
            )]
        );

        // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#is-a-registrable-domain-suffix-of-or-is-equal-to
        crate::js::host_fn::register_host_fns!(
            bridge::object(ctx)?,
            ctx,
            [("__tbCookieStoreIsIp", 1, wrap_cookie_store_is_ip)]
        );

        // https://html.spec.whatwg.org/multipage/webappapis.html#api-base-url
        let api_base = bindings::RealmWorld::of(ctx);
        bridge::object(ctx)?.set(
            "__tbCookieStoreApiBaseUrl",
            Func::from(move || {
                api_base
                    .upgrade()
                    .map_or_default(|world| world.borrow().main_base_url().to_string())
            }),
        )?;

        let store_get_all = bindings::RealmWorld::of(ctx);
        bridge::object(ctx)?.set(
            "__tbCookieStoreGetAll",
            Func::from(move || {
                let Some(store_get_all) = store_get_all.upgrade() else {
                    return "[]".to_owned();
                };
                let (services, url, partition_key) = {
                    let world = store_get_all.borrow();
                    (
                        world.runtime.services.clone(),
                        cookie_store_url(&world),
                        world.partition_key(),
                    )
                };
                // https://datatracker.ietf.org/doc/html/rfc6265#section-4.1.1
                let records = services.cookie_store_records(&url, partition_key.as_deref());
                serde_json::to_string(&records).unwrap_or_else(|_| "[]".to_owned())
            }),
        )?;

        let store_set = bindings::RealmWorld::of(ctx);
        bridge::object(ctx)?.set(
            "__tbCookieStoreSet",
            Func::from(
                move |ctx: Ctx<'_>, options: Object<'_>| -> rquickjs::Result<()> {
                    let Some(store_set) = store_set.upgrade() else {
                        return Ok(());
                    };
                    let write = cookie_store_write(&options)?;
                    let (services, url, partition_key) = {
                        let world = store_set.borrow();
                        (
                            world.runtime.services.clone(),
                            cookie_store_url(&world),
                            world.partition_key(),
                        )
                    };
                    services.cookie_store_store(&write, &url, partition_key.as_deref());
                    store_set.borrow().notify_cookie_changes();
                    report_cookie_change_failure(&ctx, process_cookie_changes_now(&ctx));
                    Ok(())
                },
            ),
        )?;
        Ok(())
    }

    // https://html.spec.whatwg.org/multipage/workers.html#the-workerglobalscope-common-interface
    fn install_url_host_functions<'js>(ctx: &Ctx<'js>) -> Result<(), JsError> {
        let object_url_create = bindings::RealmWorld::of(ctx);
        let object_url_revoke = bindings::RealmWorld::of(ctx);
        let object_url_bytes = bindings::RealmWorld::of(ctx);
        let object_url_type = bindings::RealmWorld::of(ctx);
        let url_resolve = bindings::RealmWorld::of(ctx);
        let realm_origin = bindings::RealmWorld::of(ctx);

        bridge::object(ctx)?.set(
            "__tbCreateObjectURL",
            Func::from(move |contents: TypedArray<'_, u8>, content_type: String| {
                object_url_create.upgrade().map_or_default(|world| {
                    world.borrow_mut().create_object_url(
                        crate::js::bindings::buffer_source_copy(&contents),
                        content_type,
                    )
                })
            }),
        )?;

        bridge::object(ctx)?.set(
            "__tbRevokeObjectURL",
            Func::from(move |url: String| {
                if let Some(object_url_revoke) = object_url_revoke.upgrade() {
                    object_url_revoke.borrow_mut().revoke_object_url(&url);
                }
            }),
        )?;

        bridge::object(ctx)?.set(
            "__tbObjectUrlBytes",
            Func::from(
                move |ctx: Ctx<'js>, url: String| -> rquickjs::Result<Value<'js>> {
                    let Some(object_url_bytes) = object_url_bytes.upgrade() else {
                        return Ok(Value::new_null(ctx));
                    };
                    match object_url_bytes.borrow().object_url_bytes(&url) {
                        Some(bytes) => Ok(TypedArray::new(ctx, bytes)?.into_value()),
                        None => Ok(Value::new_null(ctx)),
                    }
                },
            ),
        )?;

        bridge::object(ctx)?.set(
            "__tbObjectUrlType",
            Func::from(move |url: String| {
                object_url_type.upgrade().and_then(|world| {
                    world
                        .borrow()
                        .object_url_type(&url)
                        .map(|content_type| content_type.to_string())
                })
            }),
        )?;

        crate::js::host_fn::register_host_fns!(
            bridge::object(ctx)?,
            ctx,
            [("__tbParseUrl", 1, wrap_parse_url)]
        );

        bridge::object(ctx)?.set(
            "__tbResolveUrl",
            Func::from(move |input: String, base: Option<String>| {
                let resolved = match base {
                    Some(base) => url::Url::parse(&base)
                        .ok()
                        .and_then(|base| base.join(&input).ok()),
                    None => url_resolve
                        .upgrade()
                        .and_then(|world| world.borrow().resolve_relative(&input)),
                };
                resolved.map(|url| url.to_string())
            }),
        )?;

        // https://html.spec.whatwg.org/multipage/browsers.html#concept-origin
        bridge::object(ctx)?.set(
            "__tbOrigin",
            Func::from(move || {
                realm_origin
                    .upgrade()
                    .map_or_default(|world| world.borrow().origin_string())
            }),
        )?;
        Ok(())
    }
}

// https://cookiestore.spec.whatwg.org/#process-cookie-changes
fn process_cookie_changes_now(ctx: &Ctx<'_>) -> rquickjs::Result<()> {
    let Some(process) = deferred::evaluated_host_function(ctx, "__tbCookieStoreProcessChanges")?
    else {
        return Ok(());
    };
    let _: Value = process.call(())?;
    Ok(())
}

// https://html.spec.whatwg.org/multipage/webappapis.html#report-the-error
fn report_cookie_change_failure(ctx: &Ctx<'_>, result: rquickjs::Result<()>) {
    if let Err(error) = result {
        bindings::host::report_callback_error(ctx, &error);
    }
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#shared-history-push/replace-state-steps
fn install_history_host_functions(
    ctx: &Ctx<'_>,
    world: &Rc<RefCell<World>>,
) -> Result<(), JsError> {
    let state = world.borrow().doc().history.state.clone();
    let length_world = bindings::RealmWorld::of(ctx);
    bridge::object(ctx)?.set(
        "__tbHistoryLength",
        Func::from(move || {
            length_world
                .upgrade()
                .map_or(1, |world| world.borrow().doc().history.length())
        }),
    )?;
    bridge::object(ctx)?.set("__tbHistoryState", state)?;
    let update = |handling: crate::protocol::HistoryHandling| {
        let update_world = bindings::RealmWorld::of(ctx);
        move |ctx: Ctx<'_>, url: String, state: String| {
            if state.len() > crate::protocol::MAX_HISTORY_STATE_BYTES {
                return Err(Exception::throw_range(
                    &ctx,
                    "History state exceeds size limit",
                ));
            }
            if url.len() > crate::protocol::MAX_HISTORY_URL_BYTES {
                return Err(Exception::throw_range(
                    &ctx,
                    "History URL exceeds size limit",
                ));
            }
            let next = Url::parse(&url)
                .map(net::without_fragment_directive)
                .map_err(|_| bindings::throw_dom(&ctx, "SecurityError", "Invalid history URL"))?;
            let Some(update_world) = update_world.upgrade() else {
                return Ok::<(), rquickjs::Error>(());
            };
            let world = update_world.borrow();
            if !world.history_url_allowed(&next) {
                return Err(bindings::throw_dom(
                    &ctx,
                    "SecurityError",
                    "Document URL cannot be rewritten to the history URL",
                ));
            }
            world.queue_scroll_report();
            let handling = {
                let mut doc = world.doc_mut();
                doc.document_url = next.clone();
                // https://html.spec.whatwg.org/multipage/browsing-the-web.html#url-and-history-update-steps
                let handling = doc.history_handling(handling);
                doc.history.apply(Some(state.clone()), handling);
                handling
            };
            world.sync_base_url();
            world
                .outbox
                .borrow_mut()
                .push_back(RealmRequest::HistoryPush {
                    url: next.into(),
                    state: Some(state),
                    handling,
                });
            Ok::<(), rquickjs::Error>(())
        }
    };
    bridge::object(ctx)?.set(
        "__tbHistoryPush",
        Func::from(update(crate::protocol::HistoryHandling::Push)),
    )?;
    bridge::object(ctx)?.set(
        "__tbHistoryReplace",
        Func::from(update(crate::protocol::HistoryHandling::Replace)),
    )?;
    install_scroll_restoration_host_functions(ctx)?;
    let traverse_world = bindings::RealmWorld::of(ctx);
    bridge::object(ctx)?.set(
        "__tbHistoryTraverse",
        Func::from(move |delta: i32| {
            if let Some(traverse_world) = traverse_world.upgrade() {
                let world = traverse_world.borrow();
                // https://html.spec.whatwg.org/multipage/nav-history-apis.html#delta-traverse — "If delta is 0, then reload"
                if delta == 0 {
                    world.queue_reload();
                } else {
                    world.queue_traversal(delta);
                }
            }
        }),
    )?;
    Ok(())
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-history-scroll-restoration
fn install_scroll_restoration_host_functions(ctx: &Ctx<'_>) -> Result<(), JsError> {
    let get_world = bindings::RealmWorld::of(ctx);
    bridge::object(ctx)?.set(
        "__tbHistoryScrollRestoration",
        Func::from(move || {
            let restoration = get_world
                .upgrade()
                .map_or_default(|world| world.borrow().doc().history.restoration);
            match restoration {
                crate::protocol::ScrollRestoration::Auto => "auto",
                crate::protocol::ScrollRestoration::Manual => "manual",
            }
        }),
    )?;
    let set_world = bindings::RealmWorld::of(ctx);
    bridge::object(ctx)?.set(
        "__tbHistorySetScrollRestoration",
        Func::from(move |value: String| {
            // https://webidl.spec.whatwg.org/#dfn-attribute-setter — a value outside the enumeration is ignored.
            let restoration = match value.as_str() {
                "auto" => crate::protocol::ScrollRestoration::Auto,
                "manual" => crate::protocol::ScrollRestoration::Manual,
                _ => return,
            };
            if let Some(world) = set_world.upgrade() {
                let world = world.borrow();
                world.doc_mut().history.restoration = restoration;
                world
                    .outbox
                    .borrow_mut()
                    .push_back(RealmRequest::Record(Box::new(
                        crate::protocol::BrowserEvent::ScrollRestorationChanged { restoration },
                    )));
            }
        }),
    )?;
    Ok(())
}

// https://drafts.csswg.org/resize-observer/#html-event-loop
// https://w3c.github.io/IntersectionObserver/#run-the-update-intersection-observations-steps
fn install_observation_host_functions(
    ctx: &Ctx<'_>,
    pending: &Rc<Cell<bool>>,
) -> Result<(), JsError> {
    let pending = Rc::clone(pending);
    bridge::object(ctx)?.set(
        "__tbObservationPending",
        Func::from(move || {
            pending.set(true);
        }),
    )?;
    Ok(())
}

fn install_window_host_functions(ctx: &Ctx<'_>) -> Result<(), JsError> {
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
    let window_open = bindings::RealmWorld::of(ctx);
    bridge::object(ctx)?.set(
        "__tbOpen",
        Func::from(move |url: String, name: String, features: String| {
            let window_open = window_open.upgrade()?;
            open_window(&window_open, &url, &name, &features)
        }),
    )?;

    let window_close = bindings::RealmWorld::of(ctx);
    bridge::object(ctx)?.set(
        "__tbWindowClose",
        Func::from(move |window: u64| {
            if let Some(window_close) = window_close.upgrade() {
                window_close
                    .borrow()
                    .runtime
                    .services
                    .window_close(crate::protocol::WindowId::new(window));
            }
        }),
    )?;

    let opener = bindings::RealmWorld::of(ctx);
    bridge::object(ctx)?.set(
        "__tbWindowOpener",
        Func::from(move || {
            let opener = opener.upgrade()?;
            let world = opener.borrow();
            // https://html.spec.whatwg.org/multipage/window-object.html#dom-opener
            if world.frame() != Some(FrameId::MAIN) {
                return None;
            }
            world
                .runtime
                .services
                .window_opener()
                .map(|window| crate::js::js_number(window.get()))
        }),
    )?;

    let disowner = bindings::RealmWorld::of(ctx);
    bridge::object(ctx)?.set(
        "__tbDisownOpener",
        Func::from(move || {
            if let Some(world) = disowner.upgrade()
                && world.borrow().frame() == Some(FrameId::MAIN)
            {
                world.borrow().runtime.services.disown_opener();
            }
        }),
    )?;

    // https://html.spec.whatwg.org/multipage/window-object.html#dom-window-stop
    let stop = bindings::RealmWorld::of(ctx);
    bridge::object(ctx)?.set(
        "__tbStop",
        Func::from(move || {
            if let Some(stop) = stop.upgrade() {
                let world = stop.borrow();
                world
                    .outbox
                    .borrow_mut()
                    .push_back(RealmRequest::StopLoading);
                world.runtime.wake.notify_one();
            }
        }),
    )?;

    // https://html.spec.whatwg.org/multipage/window-object.html#windowproxy-get
    let bridge = bridge::object(ctx)?;
    crate::js::host_fn::register_host_fns!(
        bridge,
        ctx,
        [
            ("__tbWindowGlobal", 1, wrap_window_global),
            ("__tbWindowDocument", 1, wrap_window_document),
            ("__tbWindowName", 1, wrap_window_name),
            ("__tbSetWindowName", 2, wrap_set_window_name),
            ("__tbOwnWindow", 0, wrap_window_own_id),
            ("__tbWindowClosing", 0, wrap_window_closing),
            ("__tbWindowClosed", 1, wrap_window_is_closed),
            ("__tbWindowOpenerId", 1, wrap_window_opener_id),
        ],
    );

    install_user_prompt_host_function(ctx)?;
    install_window_close_host_function(ctx)?;
    Ok(())
}

// https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#simple-dialogs
fn install_user_prompt_host_function(ctx: &Ctx<'_>) -> Result<(), JsError> {
    let prompt_world = bindings::RealmWorld::of(ctx);
    bridge::object(ctx)?.set(
        "__tbUserPrompt",
        Func::from(
            move |ctx: Ctx<'_>,
                  kind: String,
                  message: String,
                  default_value: Option<String>|
                  -> rquickjs::Result<PromptJsAnswer> {
                let kind = crate::protocol::PromptKind::parse_js(&kind)
                    .ok_or_else(|| Exception::throw_type(&ctx, "unknown prompt kind"))?;
                let Some(prompt_world) = prompt_world.upgrade() else {
                    return Ok(PromptJsAnswer {
                        kind,
                        outcome: crate::protocol::PromptOutcome::Dismissed,
                    });
                };
                let (frame, blocked, services) = {
                    let world = prompt_world.borrow();
                    (
                        world.frame(),
                        world
                            .doc()
                            .sandbox
                            .contains(crate::protocol::SandboxFlag::Modals),
                        world.runtime.services.clone(),
                    )
                };
                let outcome = match frame {
                    Some(frame) if !blocked => {
                        services.user_prompt(frame, kind, &message, default_value.as_deref())
                    }
                    _ => crate::protocol::PromptOutcome::Dismissed,
                };
                Ok(PromptJsAnswer { kind, outcome })
            },
        ),
    )?;
    Ok(())
}

fn install_window_messaging_functions(ctx: &Ctx<'_>) -> Result<(), JsError> {
    bridge::object(ctx)?.set(
        "__tbWindowPostMessage",
        Func::from(
            |ctx: Ctx<'_>, window: u64, target_origin: String, payload: String| {
                let world = bindings::world(&ctx)?;
                let world = world.borrow();
                // https://html.spec.whatwg.org/multipage/web-messaging.html#window-post-message-steps
                let Some(incumbent) = incumbent_world(&ctx) else {
                    return Ok(());
                };
                let incumbent = incumbent.borrow();
                let Some(source) = incumbent.frame() else {
                    return Ok(());
                };
                let origin = incumbent.doc().origin.clone();
                let message = world.take_serialized_message(payload, Vec::new());
                // https://html.spec.whatwg.org/multipage/web-messaging.html#window-post-message-steps
                let Some(target) =
                    crate::protocol::TargetOrigin::parse(&target_origin, Some(&origin))
                else {
                    return Err(crate::js::bindings::throw_dom(
                        &ctx,
                        "SyntaxError",
                        "Invalid target origin",
                    ));
                };
                if matches!(
                    &target,
                    crate::protocol::TargetOrigin::Exact(url::Origin::Opaque(_))
                ) {
                    return Ok(());
                }
                world.runtime.services.window_post_message(
                    crate::protocol::WindowId::new(window),
                    crate::protocol::PostedMessage {
                        source,
                        origin: crate::protocol::SerializedOrigin::from(&origin),
                        target_origin: target,
                        payload: message.data,
                    },
                );
                Ok(())
            },
        ),
    )?;

    let remote_session = bindings::RealmWorld::of(ctx);
    bridge::object(ctx)?.set(
        "__tbRemoteSessionGet",
        Func::from(move |window: u64, key: String| {
            let remote_session = remote_session.upgrade()?;
            let world = remote_session.borrow();
            world.storage_origin().and_then(|origin| {
                world.runtime.services.remote_session_get(
                    crate::protocol::WindowId::new(window),
                    &origin,
                    &key,
                )
            })
        }),
    )?;
    Ok(())
}

// https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#simple-dialogs
struct PromptJsAnswer {
    kind: crate::protocol::PromptKind,
    outcome: crate::protocol::PromptOutcome,
}

impl<'js> rquickjs::IntoJs<'js> for PromptJsAnswer {
    fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
        match (self.kind, self.outcome) {
            (crate::protocol::PromptKind::Alert | crate::protocol::PromptKind::BeforeUnload, _) => {
                Ok(Value::new_undefined(ctx.clone()))
            }
            (
                crate::protocol::PromptKind::Confirm,
                crate::protocol::PromptOutcome::Accepted { .. },
            ) => Ok(Value::new_bool(ctx.clone(), true)),
            (crate::protocol::PromptKind::Confirm, crate::protocol::PromptOutcome::Dismissed) => {
                Ok(Value::new_bool(ctx.clone(), false))
            }
            (
                crate::protocol::PromptKind::Prompt,
                crate::protocol::PromptOutcome::Accepted { text },
            ) => rquickjs::String::from_str(ctx.clone(), &text.unwrap_or_default())
                .map(rquickjs::String::into_value),
            (crate::protocol::PromptKind::Prompt, crate::protocol::PromptOutcome::Dismissed) => {
                Ok(Value::new_null(ctx.clone()))
            }
        }
    }
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
struct WindowOpenAnswer {
    context: OpenedContext,
    withholds: bool,
}

enum OpenedContext {
    Frame(FrameId),
    Tab(WindowId),
}

impl<'js> rquickjs::IntoJs<'js> for WindowOpenAnswer {
    fn into_js(self, ctx: &Ctx<'js>) -> rquickjs::Result<Value<'js>> {
        let (kind, id) = match self.context {
            OpenedContext::Frame(frame) => ("frame", frame.get()),
            OpenedContext::Tab(window) => ("tab", window.get()),
        };
        let opened = Object::new(ctx.clone())?;
        opened.set("kind", kind)?;
        opened.set("id", js_number(id))?;
        opened.set("withholds", self.withholds)?;
        Ok(opened.into_value())
    }
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
fn open_window(
    world: &Rc<RefCell<World>>,
    url: &str,
    name: &str,
    features: &str,
) -> Option<WindowOpenAnswer> {
    let target = TargetName::for_window_open(name);
    let plan = world.borrow().plan_window_open(url, &target, features)?;
    let payload = crate::protocol::NavigationPayload::get();
    let opened = World::open_navigable(
        world,
        crate::js::world::NavigationIntent {
            url: plan.url.as_ref(),
            target: &target,
            opener: plan.opener,
            payload: &payload,
            referrer_policy: None,
            form: None,
            replaces: None,
        },
    )?;
    Some(WindowOpenAnswer {
        context: match opened {
            crate::js::world::OpenedNavigable::Frame(frame) => OpenedContext::Frame(frame),
            crate::js::world::OpenedNavigable::Tab(tab) => OpenedContext::Tab(tab),
        },
        withholds: plan.withholds,
    })
}

// https://html.spec.whatwg.org/multipage/window-object.html#windowproxy-get
fn same_origin_window(ctx: &Ctx<'_>, window: u64) -> rquickjs::Result<Option<Rc<RefCell<World>>>> {
    let current = bindings::world(ctx)?;
    let Some(target) = current
        .borrow()
        .window_world(crate::protocol::WindowId::new(window))
    else {
        return Ok(None);
    };
    let same_origin = target.borrow().same_origin_domain_with(&current.borrow());
    Ok(same_origin.then_some(target))
}

fn window_global(ctx: Ctx<'_>, window: u64) -> rquickjs::Result<Option<rquickjs::Object<'_>>> {
    let Some(target) = same_origin_window(&ctx, window)? else {
        return Ok(None);
    };
    bindings::realm_window(&ctx, &target)
}

fn window_document(ctx: Ctx<'_>, window: u64) -> rquickjs::Result<rquickjs::Value<'_>> {
    let Some(target) = same_origin_window(&ctx, window)? else {
        return Ok(rquickjs::Value::new_null(ctx));
    };
    let root = target.borrow().main_document_root();
    match root {
        Some(node) => bindings::wrap_node(&ctx, node),
        None => Ok(rquickjs::Value::new_null(ctx)),
    }
}

// https://html.spec.whatwg.org/multipage/window-object.html#dom-window
fn window_own_id(ctx: Ctx<'_>) -> rquickjs::Result<Option<u64>> {
    Ok(bindings::world(&ctx)?
        .borrow()
        .win()
        .own_window
        .map(crate::protocol::WindowId::get))
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-window-closed
fn window_closing(ctx: Ctx<'_>) -> rquickjs::Result<bool> {
    Ok(bindings::world(&ctx)?.borrow().win().closing.get())
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-window-closed
fn window_is_closed(ctx: Ctx<'_>, window: u64) -> rquickjs::Result<bool> {
    let services = bindings::world(&ctx)?.borrow().runtime.services.clone();
    Ok(services.window_is_closed(crate::protocol::WindowId::new(window)))
}

// https://html.spec.whatwg.org/multipage/window-object.html#dom-opener
fn window_opener_id(ctx: Ctx<'_>, window: u64) -> rquickjs::Result<Option<u64>> {
    let world = bindings::world(&ctx)?;
    let Some(target) = world
        .borrow()
        .window_world(crate::protocol::WindowId::new(window))
    else {
        return Ok(None);
    };
    let services = target.borrow().runtime.services.clone();
    Ok(services.window_opener().map(crate::protocol::WindowId::get))
}

fn window_name(ctx: Ctx<'_>, window: u64) -> rquickjs::Result<String> {
    let Some(target) = same_origin_window(&ctx, window)? else {
        return Ok(String::new());
    };
    let shared = target.borrow().shared();
    Ok(shared.lock().tree.name(FrameId::MAIN).to_owned())
}

fn set_window_name(ctx: Ctx<'_>, window: u64, name: String) -> rquickjs::Result<()> {
    let Some(target) = same_origin_window(&ctx, window)? else {
        return Ok(());
    };
    let (services, changed) = {
        let target = target.borrow();
        let services = target.runtime.services.clone();
        let shared = target.shared();
        let mut shared = shared.lock();
        let changed = shared.tree.name(FrameId::MAIN) != name;
        shared.tree.set_name(FrameId::MAIN, name.clone());
        (services, changed)
    };
    if changed {
        services.set_window_name(crate::protocol::NameChange::Assigned(
            crate::protocol::ContextName::parse(&name),
        ));
    }
    Ok(())
}

fn install_window_close_host_function(ctx: &Ctx<'_>) -> Result<(), JsError> {
    let close = bindings::RealmWorld::of(ctx);
    bridge::object(ctx)?.set(
        "__tbCloseWindow",
        Func::from(move || {
            let Some(close) = close.upgrade() else {
                return;
            };
            // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-window-close
            let window = {
                let world = close.borrow();
                if world.frame() != Some(FrameId::MAIN) {
                    return;
                }
                let window = world.win();
                let Some(id) = window.own_window else {
                    return;
                };
                // https://html.spec.whatwg.org/multipage/nav-history-apis.html#script-closable
                let closable = window.script_created || world.doc().history.length() == 1;
                if !closable || window.closing.replace(true) {
                    return;
                }
                id
            };
            // https://html.spec.whatwg.org/multipage/document-sequences.html#close-a-top-level-traversable
            close.borrow().runtime.services.window_close(window);
        }),
    )?;
    Ok(())
}

fn install_storage_host_functions(ctx: &Ctx<'_>) -> Result<(), JsError> {
    let origin = bindings::RealmWorld::of(ctx);
    bridge::object(ctx)?.set(
        "__tbStorageOrigin",
        Func::from(move || {
            origin
                .upgrade()
                .and_then(|world| world.borrow().storage_origin().map(|key| key.to_string()))
        }),
    )?;

    let get = bindings::RealmWorld::of(ctx);
    bridge::object(ctx)?.set(
        "__tbStorageGet",
        Func::from(
            move |ctx: Ctx<'_>, kind: String, key: String| -> rquickjs::Result<Option<String>> {
                let kind = storage_area(&ctx, &kind)?;
                Ok(get
                    .upgrade()
                    .and_then(|world| world.borrow().storage_get(kind, &key)))
            },
        ),
    )?;

    let keys = bindings::RealmWorld::of(ctx);
    bridge::object(ctx)?.set(
        "__tbStorageKeys",
        Func::from(
            move |ctx: Ctx<'_>, kind: String| -> rquickjs::Result<Vec<String>> {
                let kind = storage_area(&ctx, &kind)?;
                Ok(keys
                    .upgrade()
                    .map_or_default(|world| world.borrow().storage_keys(kind)))
            },
        ),
    )?;

    let set = bindings::RealmWorld::of(ctx);
    bridge::object(ctx)?.set(
        "__tbStorageSet",
        Func::from(
            move |ctx: Ctx<'_>,
                  kind: String,
                  key: String,
                  value: String|
                  -> rquickjs::Result<bool> {
                let kind = storage_area(&ctx, &kind)?;
                Ok(set
                    .upgrade()
                    .is_some_and(|world| world.borrow().storage_set(kind, &key, &value).is_ok()))
            },
        ),
    )?;

    let remove = bindings::RealmWorld::of(ctx);
    bridge::object(ctx)?.set(
        "__tbStorageRemove",
        Func::from(
            move |ctx: Ctx<'_>, kind: String, key: String| -> rquickjs::Result<bool> {
                let kind = storage_area(&ctx, &kind)?;
                Ok(remove
                    .upgrade()
                    .is_some_and(|world| world.borrow().storage_remove(kind, &key).is_some()))
            },
        ),
    )?;

    let clear = bindings::RealmWorld::of(ctx);
    bridge::object(ctx)?.set(
        "__tbStorageClear",
        Func::from(
            move |ctx: Ctx<'_>, kind: String| -> rquickjs::Result<bool> {
                let kind = storage_area(&ctx, &kind)?;
                Ok(clear
                    .upgrade()
                    .is_some_and(|world| world.borrow().storage_clear(kind).is_some()))
            },
        ),
    )?;
    Ok(())
}

fn storage_area(ctx: &Ctx<'_>, kind: &str) -> rquickjs::Result<crate::protocol::StorageKind> {
    crate::protocol::StorageKind::parse(kind)
        .ok_or_else(|| rquickjs::Exception::throw_type(ctx, "unknown storage area"))
}

// https://developer.chrome.com/docs/extensions/reference/api — chrome.* exists only in an extension context, never on a web origin.
fn extension_context(world: &Rc<RefCell<World>>) -> Option<ExtensionContext> {
    if let Some(extension) = world.borrow().isolated_extension() {
        return Some(ExtensionContext::ContentScript { extension });
    }
    matches!(
        world.borrow().doc().origin,
        url::Origin::Tuple(ref scheme, _, _) if scheme == "chrome-extension"
    )
    .then_some(ExtensionContext::Page)
}

impl Drop for JsRealm {
    fn drop(&mut self) {
        // https://html.spec.whatwg.org/multipage/imagebitmap-and-animations.html#run-the-animation-frame-callbacks
        self.animation_frames.borrow_mut().clear();
        bindings::forget_rejections(&self.world);
        bindings::forget_world(&self.context);
        self.context.with(|ctx| bridge::release(&ctx, &self.world));
        let world = self.world.clone();
        let mut world = world.borrow_mut();
        let context = world.realm_context.take();
        let windowless = world.forget_owned_documents(retired_documents::WindowFate::Closes);
        world
            .registry()
            .borrow_mut()
            .move_creation_realm(&self.world, windowless.as_ref());
        world.forget_realm_registrations();
        let mut handles = std::mem::take(&mut world.handles);
        let isolated_wrappers = world.isolated.as_ref().map(|_| Rc::clone(&world.wrappers));
        drop(world);
        if let Some(wrappers) = isolated_wrappers {
            wrappers.clear();
        }
        // https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-document — a function of this realm that script still holds works on the documents that stay
        match (windowless, &context) {
            (Some(windowless), Some(context)) => {
                handles.leave_window();
                closed_window::close(context, &windowless, handles);
            }
            _ => drop(handles),
        }
        drop(context);
    }
}

// https://html.spec.whatwg.org/multipage/scripting.html#attr-script-async
// https://html.spec.whatwg.org/multipage/scripting.html#attr-script-defer
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ParserScriptMode {
    // https://html.spec.whatwg.org/multipage/scripting.html#pending-parsing-blocking-script
    Blocking,
    // https://html.spec.whatwg.org/multipage/scripting.html#list-of-scripts-that-will-execute-when-the-document-has-finished-parsing
    Deferred,
    // https://html.spec.whatwg.org/multipage/scripting.html#set-of-scripts-that-will-execute-as-soon-as-possible
    AsSoonAsPossible,
}

pub(crate) fn parser_script_mode(world: &World, id: crate::dom::tree::NodeId) -> ParserScriptMode {
    let Some(parsed) = world.document(id) else {
        return ParserScriptMode::Blocking;
    };
    let base = parsed.base();
    // https://html.spec.whatwg.org/multipage/scripting.html#attr-script-async — async wins over defer.
    if crate::dom::tree::attr(base, id, "async").is_some() {
        ParserScriptMode::AsSoonAsPossible
    } else if crate::dom::tree::attr(base, id, "defer").is_some() {
        ParserScriptMode::Deferred
    } else {
        ParserScriptMode::Blocking
    }
}

// https://html.spec.whatwg.org/multipage/scripting.html#script-force-async
pub(crate) fn dynamic_script_run_mode(
    world: &World,
    id: crate::dom::tree::NodeId,
) -> crate::js::world::ScriptRunMode {
    let has_async = world
        .document(id)
        .is_some_and(|parsed| crate::dom::tree::attr(parsed.base(), id, "async").is_some());
    if has_async || world.script_force_async(id) {
        crate::js::world::ScriptRunMode::WhenReady
    } else {
        crate::js::world::ScriptRunMode::InOrder
    }
}

// https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
pub(crate) fn parser_run_mode(mode: ParserScriptMode) -> crate::js::world::ScriptRunMode {
    match mode {
        ParserScriptMode::Deferred => crate::js::world::ScriptRunMode::WhenDocumentFinishedParsing,
        ParserScriptMode::Blocking | ParserScriptMode::AsSoonAsPossible => {
            crate::js::world::ScriptRunMode::WhenReady
        }
    }
}

pub(crate) fn script_at(world: &World, id: crate::dom::tree::NodeId) -> Option<Script> {
    let parsed = world.document(id)?;
    let base = parsed.base();
    let node = base.get_node(id)?;
    let element = node.data.downcast_element()?;
    let name = &element.name;
    if name.ns != crate::dom::tree::html_namespace()
        || !name.local.as_str().eq_ignore_ascii_case("script")
    {
        return None;
    }
    let source = match crate::dom::tree::attr(base, id, "src") {
        Some(src) if !src.trim().is_empty() => {
            // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
            let blob = url::Url::parse(src)
                .ok()
                .filter(|url| url.scheme() == "blob")
                .and_then(|url| world.object_url(url.as_str()));
            ScriptElementSource::Src(src.to_owned(), blob)
        }
        _ => ScriptElementSource::Inline {
            source: crate::dom::text::child_text_content(base, id),
            line: parsed.script_lines.get(&id).copied().unwrap_or(0),
        },
    };
    let typ = crate::dom::tree::attr(base, id, "type");
    let language = crate::dom::tree::attr(base, id, "language");
    Some(match script_type(typ, language)? {
        ScriptType::Module => Script::Module(source),
        ScriptType::ImportMap => Script::ImportMap(source),
        ScriptType::Classic => Script::Classic(source),
    })
}

// https://html.spec.whatwg.org/multipage/scripting.html#attr-script-nomodule
pub(crate) fn is_module_fallback(
    world: &World,
    id: crate::dom::tree::NodeId,
    script: Option<&Script>,
) -> bool {
    matches!(script, Some(Script::Classic(_)))
        && world
            .document(id)
            .is_some_and(|parsed| crate::dom::tree::attr(parsed.base(), id, "nomodule").is_some())
}

// https://html.spec.whatwg.org/multipage/scripting.html#concept-script-type
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ScriptType {
    Classic,
    Module,
    ImportMap,
}

// https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
pub(crate) fn script_type(typ: Option<&str>, language: Option<&str>) -> Option<ScriptType> {
    let type_string = match (typ, language) {
        (Some(""), _) | (None, Some("") | None) => "text/javascript".to_owned(),
        (Some(typ), _) => typ.to_owned(),
        (None, Some(language)) => format!("text/{language}"),
    };
    if type_string.eq_ignore_ascii_case("module") {
        Some(ScriptType::Module)
    } else if type_string.eq_ignore_ascii_case("importmap") {
        Some(ScriptType::ImportMap)
    } else if javascript_mime_essence(type_string.trim_ascii()) {
        Some(ScriptType::Classic)
    } else {
        None
    }
}

pub(super) fn javascript_module_mime(typ: Option<&str>) -> bool {
    // https://fetch.spec.whatwg.org/#concept-header-extract-mime-type
    typ.and_then(crate::sniff::extract_mime_type)
        .is_some_and(|mime| mime.is_javascript())
}

// https://mimesniff.spec.whatwg.org/#json-mime-type
pub(super) fn json_module_mime(typ: Option<&str>) -> bool {
    // https://fetch.spec.whatwg.org/#concept-header-extract-mime-type
    let Some(mime) = typ.and_then(crate::sniff::extract_mime_type) else {
        return false;
    };
    let essence = mime.essence();
    if essence == "application/json" || essence == "text/json" {
        return true;
    }
    essence
        .split_once('/')
        .is_some_and(|(_, subtype)| subtype.ends_with("+json"))
}

// https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
pub(crate) fn classic_script_mime(typ: Option<&str>) -> bool {
    let Some(typ) = typ.map(str::trim).filter(|typ| !typ.is_empty()) else {
        return true;
    };
    let essence = typ
        .split(';')
        .next()
        .unwrap_or(typ)
        .trim()
        .to_ascii_lowercase();
    essence == "text/html" || essence == "text/plain" || javascript_mime_essence(&essence)
}

// https://html.spec.whatwg.org/multipage/scripting.html#javascript-mime-type-essence-match
pub(crate) fn javascript_mime_essence(typ: &str) -> bool {
    net::mime::is_javascript_essence(typ)
}

#[must_use]
pub(crate) struct ScriptTurn {
    slot: Rc<Cell<Option<Instant>>>,
    owned: bool,
}

impl ScriptTurn {
    fn enter(slot: &Rc<Cell<Option<Instant>>>) -> Self {
        Self::enter_at(slot, Instant::now() + TURN_SCRIPT_BUDGET)
    }

    pub(crate) fn enter_at(slot: &Rc<Cell<Option<Instant>>>, deadline: Instant) -> Self {
        let owned = slot.get().is_none();
        if owned {
            slot.set(Some(deadline));
        }
        Self {
            slot: Rc::clone(slot),
            owned,
        }
    }
}

impl Drop for ScriptTurn {
    fn drop(&mut self) {
        if self.owned {
            self.slot.set(None);
        }
    }
}

struct ClearInterrupt<'a> {
    runtime: &'a Runtime,
}

impl Drop for ClearInterrupt<'_> {
    fn drop(&mut self) {
        self.runtime.set_interrupt_handler(None);
    }
}

type SyncFetchList = rquickjs::prelude::List<(i32, Vec<u8>, String, Vec<Vec<String>>)>;

struct SyncPageFetch {
    url: String,
    method: net::Method,
    body: Vec<u8>,
    content_type: Option<String>,
    headers: Vec<(String, String)>,
    referrer: crate::protocol::ReferrerRequest,
    with_credentials: bool,
    timeout: f64,
}

fn install_mime_host_functions(ctx: &Ctx<'_>) -> Result<(), JsError> {
    // https://mimesniff.spec.whatwg.org/#parse-a-mime-type
    crate::js::host_fn::register_host_fns!(
        bridge::object(ctx)?,
        ctx,
        [
            ("__tbParseMimeType", 1, wrap_parse_mime_type),
            ("__tbMimeTypeParts", 1, wrap_mime_type_parts),
        ],
    );
    // https://fetch.spec.whatwg.org/#concept-header-extract-mime-type
    crate::js::host_fn::register_host_fns!(
        bridge::object(ctx)?,
        ctx,
        [("__tbExtractMimeType", 1, wrap_extract_mime_type)]
    );
    Ok(())
}

fn install_header_policy_host_functions(ctx: &Ctx<'_>) -> Result<(), JsError> {
    crate::js::host_fn::register_host_fns!(
        bridge::object(ctx)?,
        ctx,
        [
            (
                "__tbIsForbiddenRequestHeader",
                2,
                wrap_is_forbidden_request_header
            ),
            (
                "__tbIsNoCorsSafelistedHeader",
                2,
                wrap_is_no_cors_safelisted_header
            ),
            (
                "__tbIsCorsSafelistedMethod",
                1,
                wrap_is_cors_safelisted_method
            ),
        ],
    );
    Ok(())
}

fn install_stream_host_functions(ctx: &Ctx<'_>, world: &Rc<RefCell<World>>) -> Result<(), JsError> {
    let beacon_world = bindings::RealmWorld::of(ctx);
    bridge::object(ctx)?.set(
        "__tbBeaconBlockedByMixedContent",
        Func::from(move |url: String| -> bool {
            let Some(beacon_world) = beacon_world.upgrade() else {
                return false;
            };
            let world = beacon_world.borrow();
            let doc = world.doc();
            if !doc.restricts_mixed_content() || doc.policy.csp.upgrades_insecure_requests() {
                return false;
            }
            url::Url::parse(&url)
                .is_ok_and(|parsed| !secure_context::is_potentially_trustworthy(&parsed))
        }),
    )?;
    let realm = world.borrow().realm_id();
    let read_outbox = Rc::clone(&world.borrow().outbox);
    bridge::object(ctx)?.set(
        "__tbReadBody",
        Func::from(move |stream: u64| {
            read_outbox.borrow_mut().push_back(RealmRequest::ReadBody {
                realm,
                stream: crate::protocol::StreamId::from_page(stream),
            });
        }),
    )?;
    // https://fetch.spec.whatwg.org/#concept-request-transmit-body
    let upload_world = bindings::RealmWorld::of(ctx);
    bridge::object(ctx)?.set(
        "__tbOpenUpload",
        Func::from(move |ctx: Ctx<'_>| {
            upload_world
                .upgrade()
                .map(|world| world.borrow().runtime.next_upload_id().get())
                .ok_or_else(|| Exception::throw_internal(&ctx, "the realm is gone"))
        }),
    )?;
    let upload_outbox = Rc::clone(&world.borrow().outbox);
    bridge::object(ctx)?.set(
        "__tbSendUpload",
        Func::from(move |upload: u64, chunk: Option<TypedArray<'_, u8>>| {
            upload_outbox
                .borrow_mut()
                .push_back(RealmRequest::SendUpload {
                    realm,
                    upload: crate::protocol::UploadId::new(upload),
                    part: chunk.map_or(crate::protocol::UploadPart::End, |chunk| {
                        crate::protocol::UploadPart::Chunk(bindings::buffer_source_copy(&chunk))
                    }),
                });
        }),
    )?;
    let abort_outbox = Rc::clone(&world.borrow().outbox);
    bridge::object(ctx)?.set(
        "__tbAbortUpload",
        Func::from(move |upload: u64| {
            abort_outbox
                .borrow_mut()
                .push_back(RealmRequest::SendUpload {
                    realm,
                    upload: crate::protocol::UploadId::new(upload),
                    part: crate::protocol::UploadPart::Abort,
                });
        }),
    )?;
    let cancel_outbox = Rc::clone(&world.borrow().outbox);
    bridge::object(ctx)?.set(
        "__tbCancelBody",
        Func::from(move |stream: u64| {
            cancel_outbox
                .borrow_mut()
                .push_back(RealmRequest::CancelBody(
                    crate::protocol::StreamId::from_page(stream),
                ));
        }),
    )?;
    Ok(())
}

fn install_sync_fetch(ctx: &Ctx<'_>) -> Result<(), JsError> {
    let sync_world = bindings::RealmWorld::of(ctx);
    bridge::object(ctx)?.set(
        "__tbSyncFetch",
        Func::from(
            move |url: String,
                  method: String,
                  body: TypedArray<'_, u8>,
                  content_type: Option<String>,
                  headers: Vec<Vec<String>>,
                  options: Object<'_>,
                  timeout_ms: f64| {
                let Some(sync_world) = sync_world.upgrade() else {
                    return Ok(None);
                };
                // https://github.com/tinybrowser-dev/tinybrowser/issues/610 — a cooperative surface cannot block its only thread on the network.
                if let Ok(parsed) = url::Url::parse(&url)
                    && matches!(parsed.scheme(), "http" | "https")
                    && !sync_world
                        .borrow()
                        .runtime
                        .worker_dir
                        .hosting()
                        .allows_blocking_network()
                {
                    return Err(bindings::throw_dom(
                        options.ctx(),
                        "NetworkError",
                        &unsupported_blocking_network(&format!(
                            "synchronous XMLHttpRequest to {}: URLs",
                            parsed.scheme()
                        )),
                    ));
                }
                let headers = header_pairs(headers)?;
                let method = net::Method::parse(&method)
                    .map_err(|_| rquickjs::Error::new_from_js("method", "HTTP method"))?;
                // https://fetch.spec.whatwg.org/#concept-request-referrer
                // https://xhr.spec.whatwg.org/#the-withcredentials-attribute
                let client_url = sync_world.borrow().doc().referrer_url.clone();
                let referrer = match options.get::<_, Option<String>>("referrer")? {
                    Some(value) => crate::protocol::ReferrerRequest::from_idl(&value, &client_url)
                        .ok_or_else(|| {
                            Exception::throw_type(
                                options.ctx(),
                                &format!("referrer: {value:?} is not a referrer"),
                            )
                        })?,
                    None => crate::protocol::ReferrerRequest::default(),
                };
                let with_credentials = options
                    .get::<_, Option<bool>>("withCredentials")?
                    .unwrap_or(false);
                Ok::<_, rquickjs::Error>(sync_page_fetch(
                    &sync_world.borrow(),
                    SyncPageFetch {
                        url,
                        method,
                        body: crate::js::bindings::buffer_source_copy(&body),
                        content_type,
                        headers,
                        referrer,
                        with_credentials,
                        timeout: timeout_ms,
                    },
                ))
            },
        ),
    )?;
    Ok(())
}

// https://html.spec.whatwg.org/multipage/webappapis.html#fetch-a-classic-worker-imported-script
fn resolve_imported_script(
    ctx: &Ctx<'_>,
    import_world: &Rc<RefCell<World>>,
    url: &str,
) -> rquickjs::Result<Option<String>> {
    let Some(parsed) = url::Url::parse(url).ok() else {
        return Ok(None);
    };
    // https://w3c.github.io/webappsec-csp/#should-block-request
    let (csp, origin) = {
        let world = import_world.borrow();
        (world.effective_csp(), world.doc().origin.clone())
    };
    if modules::script_request_blocked(
        import_world,
        ctx,
        url,
        &origin,
        &csp,
        net::csp::Destination::Script,
        "",
    )
    .is_err()
    {
        return Ok(None);
    }
    let body = if parsed.scheme() == "data" {
        let Some((content_type, body)) = crate::engine::decode_data_url_bounded(url) else {
            return Ok(None);
        };
        if !crate::sniff::extract_mime_type(&content_type).is_some_and(|mime| mime.is_javascript())
        {
            return Ok(None);
        }
        body
    } else if parsed.scheme() == "blob" {
        let record = import_world.borrow().object_url(parsed.as_str());
        let Some(record) =
            record.filter(|record| javascript_module_mime(Some(&record.content_type)))
        else {
            return Ok(None);
        };
        record.contents
    } else {
        let Some(body) = dial_imported_script(ctx, import_world, &parsed, csp)? else {
            return Ok(None);
        };
        body
    };
    // https://infra.spec.whatwg.org/#utf-8-decode
    let source = String::from_utf8_lossy(&body);
    let source = source.strip_prefix('\u{feff}').unwrap_or(&source);
    Ok(Some(source.to_owned()))
}

// https://html.spec.whatwg.org/multipage/webappapis.html#fetch-a-classic-worker-imported-script
fn dial_imported_script(
    ctx: &Ctx<'_>,
    import_world: &Rc<RefCell<World>>,
    parsed: &url::Url,
    csp: net::csp::List,
) -> rquickjs::Result<Option<Vec<u8>>> {
    if !matches!(
        parsed.scheme(),
        "http" | "https" | web_origin::EXTENSION_SCHEME
    ) {
        return Ok(None);
    }
    let world = import_world.borrow();
    // https://github.com/tinybrowser-dev/tinybrowser/issues/610 — an http(s) import needs a network round trip the cooperative surface cannot make.
    if parsed.scheme() != web_origin::EXTENSION_SCHEME
        && !world.runtime.worker_dir.hosting().allows_blocking_network()
    {
        return Err(bindings::throw_dom(
            ctx,
            "NetworkError",
            &unsupported_blocking_network(&format!("importScripts of {}: URLs", parsed.scheme())),
        ));
    }
    let partition_key = world.partition_key();
    let doc = world.doc();
    let mut dial = DialRequest::new(
        RequestPolicy::ClassicScript { crossorigin: None },
        parsed,
        &doc.origin,
    );
    // https://w3c.github.io/webappsec-csp/#should-block-response
    dial.csp = Some(Box::new(crate::RedirectGate::new(
        csp,
        &doc.origin,
        net::csp::Destination::Script,
    )));
    // https://fetch.spec.whatwg.org/#concept-request-traversable-for-user-prompts
    dial.user_prompts = false;
    dial.cache = world.imported_script_cache();
    dial.partition_key = partition_key;
    dial.referrer = ReferrerRequest::Client {
        url: doc.referrer_url.clone(),
    };
    dial.referrer_policy = doc.policy.referrer_policy.unwrap_or_default();
    drop(doc);
    dial.timeout = net::RequestTimeout::At(Duration::from_secs(30));
    let outcome = world
        .runtime
        .services
        .dial_blocking(dial, Some(Duration::from_secs(30)));
    let Ok(outcome) = outcome else {
        return Ok(None);
    };
    if !(200..300).contains(&outcome.status) {
        return Ok(None);
    }
    if let Some(content_type) = &outcome.content_type
        && !crate::sniff::extract_mime_type(content_type).is_some_and(|mime| mime.is_javascript())
    {
        return Ok(None);
    }
    match outcome.body {
        crate::protocol::ResponseBody::Bytes(body) => Ok(Some(body)),
        crate::protocol::ResponseBody::Streamed(_) | crate::protocol::ResponseBody::Undecodable => {
            Ok(None)
        }
    }
}

fn header_pairs(headers: Vec<Vec<String>>) -> rquickjs::Result<Vec<(String, String)>> {
    headers
        .into_iter()
        .map(|field| match field.as_slice() {
            [name, value] => Ok((name.clone(), value.clone())),
            _ => Err(rquickjs::Error::new_from_js("array", "header pair")),
        })
        .collect()
}

// https://xhr.spec.whatwg.org/#the-timeout-attribute
fn sync_page_fetch(world: &World, request: SyncPageFetch) -> Option<SyncFetchList> {
    if request.url.starts_with("data:") {
        let (content_type, body) = crate::engine::decode_data_url_bounded(&request.url)?;
        // https://fetch.spec.whatwg.org/#data-url-processor
        let headers = vec![vec!["content-type".to_owned(), content_type]];
        return Some(sync_fetch_value(200, body, request.url, headers));
    }
    let Ok(parsed) = url::Url::parse(&request.url) else {
        return None;
    };
    if !matches!(
        parsed.scheme(),
        "http" | "https" | web_origin::EXTENSION_SCHEME
    ) {
        return None;
    }
    let (origin, referrer_policy) = {
        let doc = world.doc();
        (
            doc.origin.clone(),
            doc.policy.referrer_policy.unwrap_or_default(),
        )
    };
    let mut dial = crate::protocol::DialRequest::new(
        crate::protocol::RequestPolicy::Fetch(crate::protocol::CorsRequest {
            mode: crate::protocol::CorsMode::Cors,
            // https://xhr.spec.whatwg.org/#the-withcredentials-attribute
            credentials: if request.with_credentials {
                net::cors::CredentialsMode::Include
            } else {
                net::cors::CredentialsMode::SameOrigin
            },
            redirect: net::cors::RedirectMode::Follow,
        }),
        &parsed,
        &origin,
    );
    // https://fetch.spec.whatwg.org/#concept-request-traversable-for-user-prompts
    dial.user_prompts = matches!(world.kind, crate::js::world::GlobalKind::Document);
    dial.partition_key = world.partition_key();
    dial.method = request.method;
    dial.body = request.body;
    dial.content_type = request.content_type;
    dial.headers = request.headers;
    dial.referrer = request.referrer;
    let timeout = millis(request.timeout);
    dial.timeout = if timeout == 0 {
        net::RequestTimeout::PageDefault
    } else {
        net::RequestTimeout::At(Duration::from_millis(u64::from(timeout)))
    };
    dial.referrer_policy = referrer_policy;
    let outcome = world.runtime.services.dial_blocking(dial, None);
    match outcome {
        // https://fetch.spec.whatwg.org/#concept-response-header-list
        Ok(outcome) => {
            // https://fetch.spec.whatwg.org/#concept-filtered-response-opaque
            let url = if outcome.response_type.is_opaque() {
                String::new()
            } else {
                outcome.final_url.to_string()
            };
            let crate::protocol::ResponseBody::Bytes(body) = outcome.body else {
                return None;
            };
            Some(sync_fetch_value(
                i32::from(outcome.status),
                body,
                url,
                outcome
                    .headers
                    .into_iter()
                    .map(|(name, value)| vec![name, value])
                    .collect(),
            ))
        }
        Err(_) => None,
    }
}

fn sync_fetch_value(
    status: i32,
    body: Vec<u8>,
    url: String,
    headers: Vec<Vec<String>>,
) -> SyncFetchList {
    rquickjs::prelude::List((status, body, url, headers))
}

// https://w3c.github.io/webdriver-bidi/#command-script-evaluate
struct DriverScope(Rc<RefCell<World>>);

impl DriverScope {
    fn enter(world: &Rc<RefCell<World>>) -> Self {
        {
            let world = world.borrow();
            world
                .browser_eval_depth
                .set(world.browser_eval_depth.get().saturating_add(1));
        }
        Self(Rc::clone(world))
    }
}

impl Drop for DriverScope {
    fn drop(&mut self) {
        let world = self.0.borrow();
        world
            .browser_eval_depth
            .set(world.browser_eval_depth.get().saturating_sub(1));
    }
}

// https://w3c.github.io/webappsec-csp/#can-compile-strings
// https://w3c.github.io/webappsec-csp/#create-violation-for-global
fn csp_eval_violations(
    ctx: &Ctx<'_>,
    world: &Rc<RefCell<World>>,
    source: &str,
) -> rquickjs::Result<Vec<net::csp::Violation>> {
    let caller = error_stack_top(ctx);
    let mut violations = {
        let world = world.borrow();
        let csp = world.effective_csp();
        let doc = world.doc();
        csp.check_inline(
            &doc.document_url,
            &net::csp::InlineScript {
                source,
                nonce: "",
                nonceable: false,
                parser_inserted: false,
                kind: net::csp::InlineKind::Evaluation,
            },
        )
    };
    if let Some((url, line, column)) = caller {
        for violation in &mut violations {
            violation.source_file = Some(url.clone());
            violation.line_number = line;
            violation.column_number = column;
        }
    }
    if !violations.is_empty() {
        let target = world
            .borrow()
            .with_main_document(|parsed| parsed.base().root_node().id);
        if let Some(target) = target {
            bindings::fire_csp_violations(ctx, target, &violations)?;
        }
    }
    Ok(violations)
}

fn eval_denied_message(violations: &[net::csp::Violation]) -> String {
    let directive = violations
        .iter()
        .find(|violation| violation.blocks())
        .map_or("script-src", |violation| {
            violation.effective_directive.as_str()
        });
    format!(
        "Refused to evaluate a string as JavaScript because 'unsafe-eval' is not an allowed \
         source of script in the following Content Security Policy directive: \"{directive}\""
    )
}

// https://tc39.es/ecma262/#sec-eval-x
fn throw_eval_error(ctx: &Ctx<'_>, message: &str) -> rquickjs::Error {
    let constructor = bindings::try_world(ctx)
        .and_then(|world| world.borrow().handles.pristine_eval_error.clone())
        .and_then(|saved| saved.restore(ctx).ok());
    let Some(constructor) = constructor else {
        return Exception::throw_internal(ctx, message);
    };
    match constructor.call::<_, Object>((message,)) {
        Ok(error) => ctx.throw(error.into_value()),
        Err(error) => error,
    }
}

// https://w3c.github.io/webappsec-csp/#create-violation-for-global
pub(crate) fn error_stack_top(ctx: &Ctx<'_>) -> Option<(String, u32, u32)> {
    let mut level = 0;
    loop {
        let frame = ctx.stack_frame(level)?;
        level += 1;
        if frame.native {
            continue;
        }
        let Some(url) = frame.filename.and_then(|atom| atom.to_string().ok()) else {
            continue;
        };
        if crate::js::bridge::is_engine_script(&url) {
            continue;
        }
        return Some((url, frame.line, frame.column));
    }
}

fn eval_classic<'js, V: FromJs<'js>>(ctx: &rquickjs::Ctx<'js>, source: &str) -> Result<V, JsError> {
    let mut options = EvalOptions::default();
    options.strict = false;
    ctx.eval_with_options(source, options)
        .map_err(|error| match error {
            rquickjs::Error::Exception => JsError::engine(
                exception_text(ctx.catch()).unwrap_or_else(|| "uncaught exception".into()),
            ),
            other => JsError::engine(other),
        })
}

fn exception_text(caught: Value<'_>) -> Option<String> {
    if let Some(exception) = caught.as_exception() {
        return Some(format!(
            "{} | {}",
            exception.message().unwrap_or_default(),
            exception.stack().unwrap_or_default()
        ));
    }
    if caught.is_null() {
        return Some("null".to_owned());
    }
    if caught.is_undefined() {
        return Some("undefined".to_owned());
    }
    if let Some(text) = caught.as_string().and_then(|text| text.to_string().ok()) {
        return Some(text);
    }
    if let Some(number) = caught.as_number() {
        return Some(number.to_string());
    }
    if let Some(flag) = caught.as_bool() {
        return Some(flag.to_string());
    }
    let ctx = caught.ctx().clone();
    rquickjs::Coerced::<String>::from_js(&ctx, caught)
        .ok()
        .map(|coerced| coerced.0)
}

fn caught_error(ctx: &rquickjs::Ctx<'_>, error: rquickjs::Error) -> JsError {
    if !error.is_exception() {
        return JsError::from(error);
    }
    JsError::engine(
        exception_text(ctx.catch()).unwrap_or_else(|| String::from("uncaught exception")),
    )
}

// https://html.spec.whatwg.org/multipage/webappapis.html#report-the-error
fn report_script_error(
    ctx: &rquickjs::Ctx<'_>,
    error: &rquickjs::Error,
    base_line: u32,
    filename: &str,
) {
    let caught = if error.is_exception() {
        ctx.catch()
    } else {
        match rquickjs::String::from_str(ctx.clone(), &error.to_string()) {
            Ok(text) => text.into_value(),
            Err(_) => return,
        }
    };
    bindings::report_exception_value(ctx, caught, base_line, filename);
}

fn is_script_parse_error(caught: &Value<'_>) -> bool {
    let Some(object) = caught.as_object() else {
        return false;
    };
    if object
        .get::<_, Option<String>>("name")
        .ok()
        .flatten()
        .as_deref()
        != Some("SyntaxError")
    {
        return false;
    }
    let stack: Option<String> = object.get("stack").ok().flatten();
    let Some(stack) = stack else {
        return false;
    };
    let frames: Vec<&str> = stack
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    frames.len() == 1 && !frames[0].contains('(')
}

// https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-bindingCalled
fn install_binding_global(
    ctx: &Ctx<'_>,
    world: &Rc<RefCell<World>>,
    name: &str,
) -> Result<(), JsError> {
    let outbox = Rc::clone(&world.borrow().outbox);
    let binding_name = name.to_owned();
    let global_name = binding_name.clone();
    ctx.globals().set(
        global_name.as_str(),
        Func::from(move |payload: String| {
            outbox.borrow_mut().push_back(RealmRequest::Binding {
                name: binding_name.clone(),
                payload,
            });
        }),
    )?;
    Ok(())
}

// https://w3c.github.io/webdriver/#dfn-clone-an-object
// https://webidl.spec.whatwg.org/#dfn-indexed-property-getter
fn indexed_length(object: &Object<'_>) -> Result<Option<u32>, JsError> {
    let Some(length) = object.get::<_, Option<f64>>("length")? else {
        return Ok(None);
    };
    if !(length.is_finite() && length >= 0.0 && length.fract() == 0.0 && length <= 1_000_000.0) {
        return Ok(None);
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "checked finite, non-negative, integral, and bounded above"
    )]
    let length = length as u32;
    let constructor = object
        .get::<_, Option<Object>>("constructor")?
        .and_then(|constructor| constructor.get::<_, Option<String>>("name").ok().flatten());
    match constructor.as_deref() {
        // https://262.ecma-international.org/#sec-arguments-exotic-objects
        Some("Object") => {
            if !object.contains_key("callee")? {
                return Ok(None);
            }
        }
        Some("Array") | None => return Ok(None),
        Some(_) => {}
    }
    for index in 0..length {
        if object.get::<_, Value>(index)?.is_undefined() {
            return Ok(None);
        }
    }
    Ok(Some(length))
}

fn decode_value<'js>(ctx: &rquickjs::Ctx<'js>, value: Value<'js>) -> Result<ScriptValue, JsError> {
    decode_value_inner(ctx, value, 0)
}

fn decode_value_inner<'js>(
    ctx: &rquickjs::Ctx<'js>,
    value: Value<'js>,
    depth: u8,
) -> Result<ScriptValue, JsError> {
    if depth > 32 {
        return Ok(ScriptValue::Null);
    }
    if value.is_undefined() {
        return Ok(ScriptValue::Undefined);
    }
    if value.is_null() {
        return Ok(ScriptValue::Null);
    }
    if let Some(flag) = value.as_bool() {
        return Ok(ScriptValue::Bool(flag));
    }
    if let Some(number) = value.as_number() {
        return Ok(ScriptValue::Number(number));
    }
    if let Ok(node) = rquickjs::Class::<bindings::JsNode>::from_js(ctx, value.clone()) {
        return Ok(ScriptValue::Node(node.borrow().node_id()));
    }
    if let Some(id) = bindings::host_node_id(ctx, &value) {
        return Ok(ScriptValue::Node(id));
    }
    if let Some(array) = value.as_array() {
        let mut items = Vec::with_capacity(array.len());
        for index in 0..array.len() {
            let item: Value = array.get(index)?;
            items.push(decode_value_inner(ctx, item, depth.saturating_add(1))?);
        }
        return Ok(ScriptValue::List(items));
    }
    if value.as_function().is_some() {
        return Ok(ScriptValue::Null);
    }
    if let Some(object) = value.as_object() {
        if let Some(length) = indexed_length(object)? {
            let mut items = Vec::with_capacity(length as usize);
            for index in 0..length {
                let item: Value = object.get(index)?;
                items.push(decode_value_inner(ctx, item, depth.saturating_add(1))?);
            }
            return Ok(ScriptValue::List(items));
        }
        let mut map = Vec::new();
        for key in object.keys::<String>() {
            let key = key?;
            let nested: Value = object.get(key.as_str())?;
            map.push((
                key,
                decode_value_inner(ctx, nested, depth.saturating_add(1))?,
            ));
        }
        return Ok(ScriptValue::Map(map));
    }
    Ok(ScriptValue::String(
        Coerced::<String>::from_js(ctx, value)?.0,
    ))
}

fn render_eval_result<'js>(ctx: &rquickjs::Ctx<'js>, value: Value<'js>) -> Result<String, JsError> {
    if value.is_undefined() || value.is_null() {
        return Ok(String::new());
    }
    Ok(Coerced::<String>::from_js(ctx, value)?.0)
}

// https://cookiestore.spec.whatwg.org/#set-a-cookie
fn cookie_store_write(options: &Object<'_>) -> rquickjs::Result<net::ScriptCookieWrite> {
    let same_site = match options.get::<_, String>("sameSite")?.as_str() {
        "strict" => net::SameSite::Strict,
        "lax" => net::SameSite::Lax,
        "none" => net::SameSite::None,
        other => {
            return Err(Exception::throw_type(
                options.ctx(),
                &format!("sameSite: {other:?} is not a CookieSameSite"),
            ));
        }
    };
    let lifetime = match (
        options.get::<_, Option<i64>>("expires")?,
        options.get::<_, Option<i64>>("maxAge")?,
    ) {
        (Some(_), Some(_)) => {
            return Err(Exception::throw_type(
                options.ctx(),
                "expires and maxAge cannot both be present",
            ));
        }
        (Some(millis), None) => Some(net::ScriptLifetime::Expiry(
            net::unix_millis(millis)
                .ok_or_else(|| Exception::throw_type(options.ctx(), "expires is out of range"))?,
        )),
        (None, Some(seconds)) => Some(net::ScriptLifetime::MaxAge(seconds)),
        (None, None) => None,
    };
    net::ScriptCookieWrite::new(
        options.get("name")?,
        options.get("value")?,
        lifetime,
        options.get("domain")?,
        options.get("path")?,
        same_site,
        options.get("partitioned")?,
    )
    .ok_or_else(|| Exception::throw_type(options.ctx(), "cookie rejected"))
}

// https://cookiestore.spec.whatwg.org/#dom-cookiestore-get
// https://html.spec.whatwg.org/multipage/dom.html#dom-document-cookie
fn cookie_store_url(world: &World) -> Url {
    world.cookie_url()
}

// https://html.spec.whatwg.org/multipage/dom.html#cookie-averse-document-object
fn cookie_averse<'js>(ctx: Ctx<'js>, document: Value<'js>) -> bool {
    let Some(id) = bindings::host_node_id(&ctx, &document) else {
        return true;
    };
    let Ok(world) = bindings::world(&ctx) else {
        return true;
    };
    let world = world.borrow();
    if !world.is_main_document(id) {
        return true;
    }
    !world
        .document_url_of(id)
        .parse::<Url>()
        .is_ok_and(|url| matches!(url.scheme(), "http" | "https"))
}

fn millis(delay: f64) -> u32 {
    if !delay.is_finite() || delay <= 0.0 {
        return 0;
    }
    let duration = Duration::from_secs_f64((delay / 1000.0).clamp(0.0, 86_400.0));
    u32::try_from(duration.as_millis()).unwrap_or(u32::MAX)
}

crate::js::host_fn::host_fn!(wrap_cookie_averse = cookie_averse(ctx, document: Value<'js>) -> bool);
crate::js::host_fn::host_fn!(wrap_window_global = window_global(ctx, window: u64) -> try Option<Object<'js>>);
crate::js::host_fn::host_fn!(wrap_window_document = window_document(ctx, window: u64) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_window_name = window_name(ctx, window: u64) -> try String);
crate::js::host_fn::host_fn!(wrap_set_window_name = set_window_name(ctx, window: u64, name: String) -> try ());
crate::js::host_fn::host_fn!(wrap_window_own_id = window_own_id(ctx) -> try Option<u64>);
crate::js::host_fn::host_fn!(wrap_window_closing = window_closing(ctx) -> try bool);
crate::js::host_fn::host_fn!(wrap_window_is_closed = window_is_closed(ctx, window: u64) -> try bool);
crate::js::host_fn::host_fn!(wrap_window_opener_id = window_opener_id(ctx, window: u64) -> try Option<u64>);

fn cookie_store_public_suffix(domain: String) -> bool {
    net::is_public_suffix(&domain)
}

fn cookie_store_parse_domain(domain: String) -> Option<String> {
    url::Host::parse(&domain).ok().map(|host| host.to_string())
}

fn cookie_store_is_ip(host: String) -> bool {
    let bare = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .unwrap_or(&host);
    bare.parse::<std::net::IpAddr>().is_ok()
}

fn parse_url(input: String) -> Option<String> {
    url::Url::parse(&input).ok().map(|url| url.to_string())
}

fn parse_mime_type(value: String) -> String {
    crate::sniff::parse_serialized_mime_type(&value)
}

fn mime_type_parts(value: String) -> Vec<String> {
    crate::sniff::mime_type_parts(&value)
        .map_or_else(Vec::new, |(essence, boundary)| vec![essence, boundary])
}

fn extract_mime_type(value: String) -> String {
    crate::sniff::extract_mime_type(&value).map_or_else(String::new, |mime| mime.serialize())
}

fn is_forbidden_request_header(name: String, value: String) -> bool {
    net::isomorphic_encode(&value)
        .is_some_and(|value| net::cors::is_forbidden_request_header(&name, &value))
}

fn is_no_cors_safelisted_header(name: String, value: String) -> bool {
    net::isomorphic_encode(&value)
        .is_some_and(|value| net::cors::is_no_cors_safelisted_request_header(&name, &value))
}

fn is_cors_safelisted_method(method: String) -> bool {
    net::Method::parse(&method).is_ok_and(|method| net::cors::is_cors_safelisted_method(&method))
}

crate::js::host_fn::host_fn!(wrap_cookie_store_public_suffix = cookie_store_public_suffix(domain: String) -> bool);
crate::js::host_fn::host_fn!(wrap_cookie_store_parse_domain = cookie_store_parse_domain(domain: String) -> Option<String>);
crate::js::host_fn::host_fn!(wrap_cookie_store_is_ip = cookie_store_is_ip(host: String) -> bool);
crate::js::host_fn::host_fn!(wrap_parse_url = parse_url(input: String) -> Option<String>);
crate::js::host_fn::host_fn!(wrap_parse_mime_type = parse_mime_type(value: String) -> String);
crate::js::host_fn::host_fn!(wrap_mime_type_parts = mime_type_parts(value: String) -> Vec<String>);
crate::js::host_fn::host_fn!(wrap_extract_mime_type = extract_mime_type(value: String) -> String);
crate::js::host_fn::host_fn!(wrap_is_forbidden_request_header = is_forbidden_request_header(name: String, value: String) -> bool);
crate::js::host_fn::host_fn!(wrap_is_no_cors_safelisted_header = is_no_cors_safelisted_header(name: String, value: String) -> bool);
crate::js::host_fn::host_fn!(wrap_is_cors_safelisted_method = is_cors_safelisted_method(method: String) -> bool);

fn apply_pointer_props(
    item: &rquickjs::Object<'_>,
    props: &crate::PointerActionProps,
) -> rquickjs::Result<()> {
    if let Some(v) = props.width {
        item.set("width", v)?;
    }
    if let Some(v) = props.height {
        item.set("height", v)?;
    }
    if let Some(v) = props.pressure {
        item.set("pressure", v)?;
    }
    if let Some(v) = props.tangential_pressure {
        item.set("tangentialPressure", v)?;
    }
    if let Some(v) = props.twist {
        item.set("twist", v)?;
    }
    if let Some(v) = props.tilt_x {
        item.set("tiltX", v)?;
    }
    if let Some(v) = props.tilt_y {
        item.set("tiltY", v)?;
    }
    if let Some(v) = props.altitude_angle {
        item.set("altitudeAngle", v)?;
    }
    if let Some(v) = props.azimuth_angle {
        item.set("azimuthAngle", v)?;
    }
    item.set("modifiers", props.modifiers.bits())?;
    Ok(())
}

fn pointer_source<'js>(
    ctx: &rquickjs::Ctx<'js>,
    id: &str,
    pointer_type: Option<&str>,
) -> rquickjs::Result<rquickjs::Object<'js>> {
    let source = rquickjs::Object::new(ctx.clone())?;
    source.set("type", "pointer")?;
    source.set("id", id)?;
    if let Some(pointer_type) = pointer_type {
        let params = rquickjs::Object::new(ctx.clone())?;
        params.set("pointerType", pointer_type)?;
        source.set("parameters", params)?;
    }
    Ok(source)
}

fn build_frame_entry<'js>(
    ctx: &rquickjs::Ctx<'js>,
    input: &FrameInput,
) -> rquickjs::Result<rquickjs::Object<'js>> {
    match input {
        FrameInput::Event { event, screen } => {
            let entry = build_input_entry(ctx, event)?;
            if let Some(screen) = screen
                && entry.contains_key("item")?
            {
                set_screen_point(&entry.get("item")?, *screen)?;
            }
            Ok(entry)
        }
        FrameInput::PointerOverContainer {
            id,
            pointer_type,
            point,
            screen,
        } => {
            let entry = pointer_entry(ctx, id, pointer_type.as_deref(), "pointerOver")?;
            let item: rquickjs::Object = entry.get("item")?;
            item.set("x", point[0])?;
            item.set("y", point[1])?;
            set_screen_point(&item, *screen)?;
            Ok(entry)
        }
        FrameInput::PointerPosition {
            id,
            pointer_type,
            point,
        } => {
            let entry = pointer_entry(ctx, id, pointer_type.as_deref(), "pointerPosition")?;
            let item: rquickjs::Object = entry.get("item")?;
            item.set("x", point[0])?;
            item.set("y", point[1])?;
            Ok(entry)
        }
        FrameInput::PointerLeave {
            id,
            pointer_type,
            screen,
        } => {
            let entry = pointer_entry(ctx, id, pointer_type.as_deref(), "pointerLeave")?;
            set_screen_point(&entry.get("item")?, *screen)?;
            Ok(entry)
        }
        FrameInput::ScrollFrom { container, delta } => {
            let entry = rquickjs::Object::new(ctx.clone())?;
            entry.set("kind", "scrollFrom")?;
            entry.set("node", bindings::wrap_node(ctx, *container)?)?;
            entry.set("deltaX", delta[0])?;
            entry.set("deltaY", delta[1])?;
            Ok(entry)
        }
    }
}

fn pointer_entry<'js>(
    ctx: &rquickjs::Ctx<'js>,
    id: &str,
    pointer_type: Option<&str>,
    kind: &str,
) -> rquickjs::Result<rquickjs::Object<'js>> {
    let entry = rquickjs::Object::new(ctx.clone())?;
    entry.set("source", pointer_source(ctx, id, pointer_type)?)?;
    let item = rquickjs::Object::new(ctx.clone())?;
    item.set("type", kind)?;
    entry.set("item", item)?;
    Ok(entry)
}

// https://drafts.csswg.org/cssom-view/#dom-mouseevent-screenx
fn set_screen_point(item: &rquickjs::Object<'_>, screen: [f64; 2]) -> rquickjs::Result<()> {
    item.set("screenX", screen[0])?;
    item.set("screenY", screen[1])
}

fn build_input_entry<'js>(
    ctx: &rquickjs::Ctx<'js>,
    event: &crate::InputEvent,
) -> rquickjs::Result<rquickjs::Object<'js>> {
    let entry = rquickjs::Object::new(ctx.clone())?;
    match event {
        crate::InputEvent::ClearClickChain => {
            entry.set("kind", "clearClickChain")?;
        }
        crate::InputEvent::ReleaseAll => {
            entry.set("kind", "releaseAll")?;
        }
        crate::InputEvent::PointerMove {
            id,
            pointer_type,
            x,
            y,
            props,
        } => {
            entry.set("source", pointer_source(ctx, id, pointer_type.as_deref())?)?;
            let item = rquickjs::Object::new(ctx.clone())?;
            item.set("type", "pointerMove")?;
            item.set("origin", "viewport")?;
            item.set("x", *x)?;
            item.set("y", *y)?;
            apply_pointer_props(&item, props)?;
            entry.set("item", item)?;
        }
        crate::InputEvent::PointerDown {
            id,
            pointer_type,
            button,
            at,
            click_count,
            props,
        } => {
            entry.set("source", pointer_source(ctx, id, pointer_type.as_deref())?)?;
            let item = pointer_button_item(ctx, "pointerDown", *button, *at, *click_count, props)?;
            entry.set("item", item)?;
        }
        crate::InputEvent::PointerUp {
            id,
            pointer_type,
            button,
            at,
            click_count,
            props,
        } => {
            entry.set("source", pointer_source(ctx, id, pointer_type.as_deref())?)?;
            let item = pointer_button_item(ctx, "pointerUp", *button, *at, *click_count, props)?;
            entry.set("item", item)?;
        }
        crate::InputEvent::PointerCancel { id, pointer_type } => {
            entry.set("source", pointer_source(ctx, id, pointer_type.as_deref())?)?;
            let item = rquickjs::Object::new(ctx.clone())?;
            item.set("type", "pointerCancel")?;
            entry.set("item", item)?;
        }
        crate::InputEvent::KeyDown {
            id,
            value,
            modifiers,
        } => set_key_entry(ctx, &entry, id, "keyDown", value, *modifiers)?,
        crate::InputEvent::KeyUp {
            id,
            value,
            modifiers,
        } => set_key_entry(ctx, &entry, id, "keyUp", value, *modifiers)?,
        crate::InputEvent::InsertText { id, value } => {
            set_key_entry(
                ctx,
                &entry,
                id,
                "insertText",
                value,
                crate::protocol::Modifiers::empty(),
            )?;
        }
        crate::InputEvent::WheelScroll {
            x,
            y,
            delta_x,
            delta_y,
        } => {
            let source = rquickjs::Object::new(ctx.clone())?;
            source.set("type", "wheel")?;
            source.set("id", "wheel")?;
            entry.set("source", source)?;
            let item = rquickjs::Object::new(ctx.clone())?;
            item.set("type", "scroll")?;
            item.set("origin", "viewport")?;
            item.set("x", *x)?;
            item.set("y", *y)?;
            item.set("deltaX", *delta_x)?;
            item.set("deltaY", *delta_y)?;
            entry.set("item", item)?;
        }
    }
    Ok(entry)
}

// https://w3c.github.io/webdriver/#dfn-dispatch-a-pointerdown-action
fn pointer_button_item<'js>(
    ctx: &rquickjs::Ctx<'js>,
    kind: &str,
    button: u32,
    at: Option<[f64; 2]>,
    click_count: Option<u32>,
    props: &crate::PointerActionProps,
) -> rquickjs::Result<rquickjs::Object<'js>> {
    let item = rquickjs::Object::new(ctx.clone())?;
    item.set("type", kind)?;
    item.set("button", button)?;
    if let Some([x, y]) = at {
        item.set("x", x)?;
        item.set("y", y)?;
    }
    if let Some(count) = click_count {
        item.set("clickCount", count)?;
    }
    apply_pointer_props(&item, props)?;
    Ok(item)
}

fn set_key_entry<'js>(
    ctx: &rquickjs::Ctx<'js>,
    entry: &rquickjs::Object<'js>,
    id: &str,
    kind: &str,
    value: &str,
    modifiers: crate::protocol::Modifiers,
) -> rquickjs::Result<()> {
    let source = rquickjs::Object::new(ctx.clone())?;
    source.set("type", "key")?;
    source.set("id", id)?;
    entry.set("source", source)?;
    let item = rquickjs::Object::new(ctx.clone())?;
    item.set("type", kind)?;
    item.set("value", value)?;
    item.set("modifiers", modifiers.bits())?;
    entry.set("item", item)?;
    Ok(())
}
