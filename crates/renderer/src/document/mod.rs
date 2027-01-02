use enumerated::Enumerated;
use layout::LayoutNodeExt;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant as WallClock;

use tokio::sync::Notify;

use net::cors::CrossOrigin;
use url::Url;

use crate::Parsed;
use crate::ReadyState;
use crate::js::world::WindowObject;
use crate::js::{
    FrameNavigation, FrameRuntime, JsFetchId, JsRuntimeHandle, PageTimerId, PolicyContainer, World,
};
use crate::messaging::{DocumentId, SharedHandle};
use crate::protocol::TargetOrigin;
use crate::protocol::{
    BrowserEvent, BrowserServices, DialOutcome, DialRequest, FrameId, Mount, QueuedTraversal,
    RendererEvent, ResponseBody, ResponseHead, ScriptFailure, StreamId, TabError, TimerId,
    Viewport,
};

use self::dials::DialLedger;
use self::load::{FrameLoads, LoadDelay, LoadDelayGuard};
use self::modules::{ModuleContinuation, ModuleFetches, ModuleJobId, ModuleRoot};
use self::state::{CspState, DocumentBody, InitialBlank, RefreshState, ResponseStage};
use crate::body_streams::{BodyEvent, DocumentBodies};
use crate::js::world::DocumentLifecycle;

mod csp;
pub(crate) mod dial;
mod dials;
pub(crate) mod dom;
mod drain;
mod intern;
pub(crate) use intern::remote_script_deadline;
mod load;
mod modules;
pub(crate) mod parser;
mod persisted;
mod rendering;
mod state;

pub(crate) use crate::js::ScriptValue;

// https://html.spec.whatwg.org/multipage/document-sequences.html#create-a-new-child-navigable
pub(crate) struct CreatedFrame {
    pub(crate) frame: FrameId,
    pub(crate) container: crate::dom::tree::NodeId,
    // https://url.spec.whatwg.org/#concept-url-blob-entry — of the src the insertion parsed
    pub(crate) blob: Option<crate::js::world::BlobUrlEntry>,
    pub(crate) document: Document,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct EventOverflow {
    pub dropped: usize,
}

impl std::fmt::Display for EventOverflow {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "the retained event queue dropped {} event(s)",
            self.dropped
        )
    }
}

impl std::error::Error for EventOverflow {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LoadCheck {
    EndOfTask,
    AfterDocumentClose,
}

// https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — a document either loads fresh, so the browser matches the declarations against it, or its markup rewrites the running document, which keeps the worlds already installed.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ContentScriptSource {
    Match,
    Keep,
}

// https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering
#[derive(Default)]
struct ViewportChanges {
    // https://drafts.csswg.org/cssom-view/#run-the-resize-steps
    resize_pending: bool,
    // https://drafts.csswg.org/cssom-view/#evaluate-media-queries-and-report-changes
    media_environment_changed: bool,
    // https://drafts.csswg.org/cssom-view/#run-the-scroll-steps
    last_scroll: Option<(u32, layout::Point<f64>)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ParserDrive {
    Continue,
    FinishInput,
}

const MAX_PENDING_JS_FETCHES: usize = 256;
const MAX_PENDING_EVENTS: usize = 2048;

pub(crate) fn layout_viewport(viewport: Viewport) -> ::dom::shell::Viewport {
    layout_viewport_for_emulation(viewport, &crate::protocol::Emulation::default())
}

pub(crate) fn layout_viewport_for_emulation(
    viewport: Viewport,
    emulation: &crate::protocol::Emulation,
) -> ::dom::shell::Viewport {
    use crate::protocol::{ForcedColorsTheme, MediaFeature, MediaFeatureValue, MediaKeyword};
    use ::dom::shell::{
        ColorScheme, ContrastPreference, MediaOverrides, PointerAccuracy, PointerOverrides,
        ReducedMotionPreference, ReducedTransparencyPreference,
    };

    let (physical_width, physical_height) = viewport.physical_size();
    let scale = ::dom::number::f64_to_f32(viewport.device_scale_factor.get());
    let side = |length: u32| ::dom::number::f64_to_f32(f64::from(length));
    let (width, height) = (side(viewport.width), side(viewport.height));
    let color_scheme = match emulation
        .media_features
        .get(&MediaFeature::PrefersColorScheme)
    {
        Some(MediaFeatureValue::Keyword(MediaKeyword::Dark)) => ColorScheme::Dark,
        Some(MediaFeatureValue::Keyword(MediaKeyword::Light)) => ColorScheme::Light,
        _ => match emulation.forced_colors {
            Some(ForcedColorsTheme::Dark) => ColorScheme::Dark,
            Some(ForcedColorsTheme::Light) | None => ColorScheme::Light,
        },
    };
    let prefers_contrast = match emulation.media_features.get(&MediaFeature::PrefersContrast) {
        Some(MediaFeatureValue::Keyword(MediaKeyword::More)) => ContrastPreference::More,
        Some(MediaFeatureValue::Keyword(MediaKeyword::Less)) => ContrastPreference::Less,
        Some(MediaFeatureValue::Keyword(MediaKeyword::Custom)) => ContrastPreference::Custom,
        _ => ContrastPreference::NoPreference,
    };
    let prefers_reduced_motion = match emulation
        .media_features
        .get(&MediaFeature::PrefersReducedMotion)
    {
        Some(MediaFeatureValue::Keyword(MediaKeyword::Reduce)) => ReducedMotionPreference::Reduce,
        _ => ReducedMotionPreference::NoPreference,
    };
    let prefers_reduced_transparency = match emulation
        .media_features
        .get(&MediaFeature::PrefersReducedTransparency)
    {
        Some(MediaFeatureValue::Keyword(MediaKeyword::Reduce)) => {
            ReducedTransparencyPreference::Reduce
        }
        _ => ReducedTransparencyPreference::NoPreference,
    };
    let pointer_overrides = |pointer: MediaFeature, hover: MediaFeature| PointerOverrides {
        accuracy: match emulation.media_features.get(&pointer) {
            Some(MediaFeatureValue::Keyword(MediaKeyword::None)) => Some(PointerAccuracy::None),
            Some(MediaFeatureValue::Keyword(MediaKeyword::Coarse)) => Some(PointerAccuracy::Coarse),
            Some(MediaFeatureValue::Keyword(MediaKeyword::Fine)) => Some(PointerAccuracy::Fine),
            _ => None,
        },
        can_hover: emulation
            .media_features
            .get(&hover)
            .map(|value| *value == MediaFeatureValue::Keyword(MediaKeyword::Hover)),
    };
    let media_overrides = MediaOverrides {
        prefers_contrast,
        prefers_reduced_motion,
        prefers_reduced_transparency,
        primary_pointer: pointer_overrides(MediaFeature::Pointer, MediaFeature::Hover),
        all_pointers: pointer_overrides(MediaFeature::AnyPointer, MediaFeature::AnyHover),
    };
    ::dom::shell::Viewport::new(physical_width, physical_height, scale, color_scheme)
        .with_layout_size(width, height)
        .with_media_overrides(media_overrides)
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub(crate) struct DialId(u64);

impl DialId {
    fn take_next(&mut self) -> Self {
        let id = *self;
        self.0 += 1;
        id
    }
}

// https://w3c.github.io/resource-timing/#resources-included-in-the-performanceresourcetiming-interface — the document of a frame's container reports the frame's load.
pub(crate) struct ContainerTiming {
    request_url: Url,
    outcome: DialOutcome,
    encoded_body_size: u64,
    started: std::time::Instant,
    ended: std::time::Instant,
}

impl ContainerTiming {
    fn finish(&mut self, encoded_body_size: u64, ended: std::time::Instant) {
        self.encoded_body_size = encoded_body_size;
        self.ended = ended;
    }
}

#[derive(Clone, Copy)]
struct DialTiming {
    start: f64,
    end: f64,
}

enum Task {
    Timer(TimerId),
    // https://wicg.github.io/scheduling-apis/#sec-patches-html-event-loop-processing
    SchedulerTurn,
    DeferredSchedulerTurn,
    DialFinished(DialId, Box<CompletedDial>),
    DialFailed(DialId, Box<FailedDial>),
    Body(crate::task_queue::RealmId, BodyEvent),
    WindowMessage(WindowMessage),
    StorageEvent(crate::storage::PendingStorageEvent),
    RemoteMessage(crate::protocol::WindowId, crate::protocol::PostedMessage),
    // https://w3c.github.io/ServiceWorker/#serviceworkerregistration-interface
    ServiceWorkerNotice(String),
    BroadcastMessage {
        origin: String,
        name: String,
        message: crate::messaging::SerializedMessage,
        source: Option<u64>,
    },
    ExtensionEvent {
        extension: ::extensions::ExtensionId,
        event: crate::ExtensionApiEvent,
    },
    PortMessage {
        endpoint: u64,
        message: crate::messaging::SerializedMessage,
    },
    PortClosed {
        endpoint: u64,
    },
    WorkerMessage {
        worker: crate::worker::WorkerId,
        message: crate::messaging::SerializedMessage,
    },
    WorkerError(crate::worker::WorkerError),
    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    WorkerLoadFailed(crate::worker::WorkerId),
    // https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
    // https://html.spec.whatwg.org/multipage/semantics.html#the-link-element
    NodeLoad(crate::dom::tree::NodeId),
    // https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data — the guard delays the load event until the task has run.
    ImageLoad(crate::dom::tree::NodeId, LoadDelayGuard),
    ImageError(crate::dom::tree::NodeId, LoadDelayGuard),
    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#iframe-load-event-steps — the guard delays the load event of the container's document until the task has run.
    FrameLoad(crate::dom::tree::NodeId, LoadDelayGuard),
    NodeError(crate::dom::tree::NodeId),
    // https://w3c.github.io/webappsec-csp/#report-violation
    CspViolation(Vec<net::csp::Violation>),
    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#set-the-selection-range
    TextControlSelect(crate::dom::tree::NodeId),
    // https://w3c.github.io/selection-api/#dfn-schedule-a-selectionchange-event
    SelectionChange(crate::dom::tree::NodeId),
    // https://html.spec.whatwg.org/multipage/interactive-elements.html#queue-a-details-toggle-event-task
    // https://html.spec.whatwg.org/multipage/interactive-elements.html#queue-a-dialog-toggle-event-task
    ToggleEvent(crate::dom::tree::NodeId),
    // https://drafts.csswg.org/css-contain-2/#content-visibility-auto-state-changed
    ContentVisibilityChange(layout::web_dom::content_visibility::ContentVisibilityChange),
    // https://html.spec.whatwg.org/multipage/interactive-elements.html#the-dialog-element:close-event
    DialogClose(crate::dom::tree::NodeId),
    // https://html.spec.whatwg.org/multipage/input.html#common-input-element-apis:show-the-picker,-if-applicable
    FilePickerCancel(crate::dom::tree::NodeId),
    // https://html.spec.whatwg.org/multipage/webappapis.html#notify-about-rejected-promises
    RejectionTasks(crate::task_queue::RealmId),
    // https://websockets.spec.whatwg.org/#feedback-from-the-protocol
    WebSocketEvent {
        realm: crate::task_queue::RealmId,
        id: crate::protocol::WebSocketId,
        event: crate::protocol::WebSocketEvent,
    },
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#fire-a-hashchange-event
    FragmentHashChange {
        old_url: String,
        url: String,
    },
    // https://html.spec.whatwg.org/multipage/parsing.html#the-end
    DocumentEnd,
    // https://html.spec.whatwg.org/multipage/parsing.html#execute-the-pending-parsing-blocking-scripts
    StylesheetSettled,
}

// https://html.spec.whatwg.org/multipage/webappapis.html#queue-a-global-task
// https://html.spec.whatwg.org/multipage/webappapis.html#concept-task-runnable
pub(crate) struct WindowMessage {
    pub(crate) source: FrameId,
    pub(crate) origin: String,
    pub(crate) target_origin: TargetOrigin,
    pub(crate) message: crate::messaging::SerializedMessage,
}

#[derive(Clone)]
pub(crate) enum DialContext {
    JsFetch {
        id: JsFetchId,
        // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld
        realm: crate::task_queue::RealmId,
    },
    // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-a-single-module-script
    ModuleScript {
        job: ModuleJobId,
        key: crate::js::modules::ModuleKey,
        delays_load: bool,
    },
    ClassicScript {
        element: crate::dom::tree::NodeId,
        // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
        run: crate::js::world::ScriptRunMode,
        // https://url.spec.whatwg.org/#concept-url-blob-entry
        blob: Option<crate::protocol::BlobRecord>,
    },
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
    FrameLoad {
        embedder: Option<FrameId>,
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#determine-navigation-params
        sandbox: crate::protocol::SandboxFlags,
        // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#process-the-iframe-attributes
        from_container: bool,
        restore: crate::protocol::DocumentRestore,
    },
    DocumentResource {
        id: u64,
        destination: Option<net::csp::Destination>,
    },
    // https://html.spec.whatwg.org/multipage/parsing.html#speculative-html-parsing
    PreloadStylesheet {
        key: SubresourceKey,
    },
    // https://w3c.github.io/webappsec-csp/#report-violation
    CspReport,
}

pub(crate) struct QueuedDial {
    pub(crate) context: DialContext,
    pub(crate) req: DialRequest,
    pub(crate) started: std::time::Instant,
    // https://w3c.github.io/webappsec-csp/#frame-ancestors-navigation-response
    pub(crate) ancestors: Vec<Url>,
}

impl QueuedDial {
    pub(crate) fn new(
        context: DialContext,
        policy: crate::protocol::RequestPolicy,
        url: &Url,
        initiator: &url::Origin,
    ) -> Self {
        Self {
            req: crate::protocol::DialRequest::new(policy, url, initiator),
            context,
            started: std::time::Instant::now(),
            ancestors: Vec::new(),
        }
    }
}

// https://github.com/privacycg/CHIPS#computing-the-cookie-partition-key
fn default_partition_key(request: &mut DialRequest, current: Option<String>) {
    if request.partition_key.is_none() {
        request.partition_key = current;
    }
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#update-document-for-history-step-application
struct SyncedState(Option<String>);

// https://html.spec.whatwg.org/multipage/document-lifecycle.html#creating-and-initializing-a-document-object
struct PendingFrameInstall {
    head: ResponseHead,
    body: FrameBody,
    referrer: Option<Url>,
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-history-length
    history: Option<SyncedState>,
}

enum FrameBody {
    Bytes(Vec<u8>),
    Streamed {
        stream: StreamId,
        timing: Option<Box<ContainerTiming>>,
    },
}

pub(crate) struct FailedDial {
    pub(crate) context: DialContext,
    pub(crate) url: Url,
    pub(crate) failure: crate::protocol::DialFailure,
}

pub(crate) struct CompletedDial {
    pub(crate) context: DialContext,
    pub(crate) outcome: DialOutcome,
    pub(crate) req: DialRequest,
    pub(crate) started: std::time::Instant,
    pub(crate) ancestors: Vec<Url>,
}

struct ActiveParse {
    buffer: String,
    delay: LoadDelayGuard,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#session-history-entry
#[derive(Clone)]
pub(crate) struct LocalDocumentState {
    pub(crate) url: Url,
    pub(crate) base_url: Option<Url>,
    pub(crate) cookie_url: Option<Url>,
    pub(crate) referrer: Option<Url>,
    pub(crate) referrer_url: Url,
    pub(crate) origin: url::Origin,
    pub(crate) policy: PolicyContainer,
    pub(crate) sandbox: crate::protocol::SandboxFlags,
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element:html-element-insertion-steps
fn subresource_request(
    kind: ::dom::request::RequestKind,
    crossorigin: Option<CrossOrigin>,
) -> (
    crate::protocol::RequestPolicy,
    Option<net::csp::Destination>,
) {
    use ::dom::request::RequestKind;
    match kind {
        RequestKind::Stylesheet => (
            crate::protocol::RequestPolicy::Stylesheet { crossorigin },
            Some(net::csp::Destination::StyleSheet),
        ),
        RequestKind::Image => (
            crate::protocol::RequestPolicy::Image { crossorigin },
            Some(net::csp::Destination::Img),
        ),
        RequestKind::Font => (
            crate::protocol::RequestPolicy::Font { crossorigin },
            Some(net::csp::Destination::Font),
        ),
        RequestKind::Object => (
            crate::protocol::RequestPolicy::Object,
            Some(net::csp::Destination::Object),
        ),
        RequestKind::Other => (
            crate::protocol::RequestPolicy::Fetch(net::CorsRequest {
                mode: net::CorsMode::NoCors,
                credentials: net::cors::CredentialsMode::Include,
                redirect: net::cors::RedirectMode::Follow,
            }),
            None,
        ),
    }
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-object-element — the "determine the resource type" steps.
fn object_resource_type(
    headers: &[(String, String)],
    type_attribute: Option<&net::mime::MimeType>,
    body: &[u8],
) -> Option<net::mime::MimeType> {
    let octet_stream = |mime: &net::mime::MimeType| mime.essence() == "application/octet-stream";
    let content_type = net::combined_header_in(headers, "content-type")
        .and_then(|value| crate::sniff::extract_mime_type(&value));
    if let Some(content_type) = content_type {
        let binary = octet_stream(&content_type)
            || (content_type.essence() == "text/plain"
                && crate::sniff::sniff_mime(body, Some(&content_type), false, true)
                    != "text/plain");
        if !binary {
            return Some(content_type);
        }
        return type_attribute
            .filter(|mime| !octet_stream(mime) && mime.image() && !mime.xml())
            .cloned();
    }
    let tentative = type_attribute.cloned().or_else(|| {
        net::mime::parse_mime_type(&crate::sniff::sniff_mime(body, None, false, false))
    });
    tentative.filter(|mime| !octet_stream(mime))
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#document-state
struct FrameCommit {
    restore: crate::protocol::DocumentRestore,
    request: crate::protocol::DocumentRequest,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#tn-session-history-traversal-queue
pub(crate) struct QueuedTraversals {
    pub(crate) traversals: Vec<QueuedTraversal>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#tn-current-session-history-step — when the first of them was queued.
    pub(crate) step: u64,
}

fn frame_host(new_frames: &Rc<RefCell<Vec<CreatedFrame>>>) -> crate::js::world::ChildFrameHost {
    let new_frames = Rc::clone(new_frames);
    Rc::new(move |world_rc: &Rc<RefCell<World>>, frame, container| {
        materialize_iframe_document(world_rc, frame, container, &new_frames);
    })
}

// https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-document — a script can still use the document of an iframe it just removed, so the latest ones stay until its task ends.
const REMOVED_FRAMES_KEPT: usize = 16;

// https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-document
fn destroy_removed_frames(
    shared: &crate::messaging::SharedHandle,
    new_frames: &Rc<RefCell<Vec<CreatedFrame>>>,
) {
    let destroyed: Vec<CreatedFrame> = {
        let mut new_frames = new_frames.borrow_mut();
        let shared = shared.lock();
        let removed = new_frames
            .iter()
            .filter(|created| !shared.tree.is_alive(created.frame))
            .count();
        new_frames
            .extract_if(.., |created| !shared.tree.is_alive(created.frame))
            .take(removed.saturating_sub(REMOVED_FRAMES_KEPT))
            .collect()
    };
    for mut created in destroyed {
        created.document.flush_keepalive_fetches();
    }
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element:html-element-insertion-steps
fn materialize_iframe_document(
    world_rc: &Rc<RefCell<World>>,
    frame: FrameId,
    container: crate::dom::tree::NodeId,
    new_frames: &Rc<RefCell<Vec<CreatedFrame>>>,
) {
    destroy_removed_frames(&world_rc.borrow().shared(), new_frames);
    // https://html.spec.whatwg.org/multipage/document-sequences.html#creating-browsing-contexts
    let base_url = world_rc.borrow().main_base_url();
    let (runtime, referrer_url, init_scripts, bindings, viewport) = {
        let world = world_rc.borrow();
        let doc = world.doc();
        let win = world.win();
        (
            world.runtime.clone(),
            doc.referrer_url.clone(),
            Rc::clone(&win.init_scripts),
            Rc::clone(&win.bindings),
            win.viewport.get(),
        )
    };
    // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-creation-sandboxing-flags
    let sandbox = sandboxing_flags(world_rc, container);
    let origin = if sandbox.origin_is_opaque() {
        url::Origin::new_opaque()
    } else {
        world_rc.borrow().doc().origin.clone()
    };
    let mut document = Document::with_shared(frame, &runtime, &init_scripts, &bindings);
    document.set_viewport_without_relayout(viewport);
    {
        let world_handle = document.world();
        let mut world = world_handle.borrow_mut();
        {
            let mut doc = world.doc_mut();
            doc.policy = world_rc.borrow().doc().policy.clone();
            doc.sandbox = sandbox;
            doc.top_level = Some(world_rc.borrow().top_level_origin());
        }
        world.set_parent_context(&world_rc.borrow());
    }
    document.load_about_blank_tree(
        Some(&base_url),
        &world_rc.borrow().cookie_url(),
        Some(InheritedOrigin {
            origin,
            domain: Rc::clone(&world_rc.borrow().doc().domain),
        }),
    );
    // https://html.spec.whatwg.org/multipage/browsers.html#creating-a-new-browsing-context
    document.set_document_referrer(Some(referrer_url));
    if let Some(root) = document.document_root() {
        world_rc
            .borrow()
            .registry()
            .borrow_mut()
            .set_frame_document(container, root);
    }
    let blob = frame_blob_entry(world_rc, container);
    new_frames.borrow_mut().push(CreatedFrame {
        frame,
        container,
        blob,
        document,
    });
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#shared-attribute-processing-steps-for-iframe-and-frame-elements — the insertion parses src, so the blob URL entry is the one of that moment
fn frame_blob_entry(
    world_rc: &Rc<RefCell<World>>,
    container: crate::dom::tree::NodeId,
) -> Option<crate::js::world::BlobUrlEntry> {
    let world = world_rc.borrow();
    let src = world.document(container).and_then(|parsed| {
        crate::dom::tree::attr(parsed.base(), container, "src").map(str::to_owned)
    })?;
    world.blob_url_entry(&src)
}

// https://html.spec.whatwg.org/multipage/browsers.html#determining-the-creation-sandboxing-flags
pub(crate) fn sandboxing_flags(
    world_rc: &Rc<RefCell<World>>,
    container: crate::dom::tree::NodeId,
) -> crate::protocol::SandboxFlags {
    let world = world_rc.borrow();
    let sandbox = world.doc().sandbox;
    let Some(parsed) = world.document(container) else {
        return sandbox;
    };
    let base = parsed.base();
    if !crate::dom::tree::is_html_element(base, container, "iframe") {
        return sandbox;
    }
    let attribute = crate::dom::tree::attr(base, container, "sandbox");
    crate::protocol::SandboxFlags::parse(attribute).union(sandbox)
}

enum ParseStep {
    Base(crate::dom::tree::NodeId),
    Meta(crate::dom::tree::NodeId),
    Script(crate::dom::tree::NodeId),
}

// https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
struct ParseWalk {
    document: u32,
    generation: u64,
    stack: Vec<crate::dom::tree::NodeId>,
}

type SubresourceKey = (Url, Option<::dom::request::CorsSetting>);

const SUBRESOURCE_CACHE_CAPACITY: usize = 4 * 1024 * 1024;
const SUBRESOURCE_ENTRY_MAX: usize = 2 * 1024 * 1024;
// https://html.spec.whatwg.org/multipage/rendering.html#the-noscript-element — scripting is enabled, so the element is not rendered; the namespace guard keeps an SVG `noscript` visible.
const NOSCRIPT_HIDDEN_CSS: &str = "@namespace html url(http://www.w3.org/1999/xhtml);\nhtml|noscript { display: none !important; }";

enum HeldSubresource {
    Blob(crate::protocol::BlobRecord),
    Delivered(DeliveredSubresource),
}

#[derive(Clone)]
struct DeliveredSubresource {
    bytes: ::dom::request::Bytes,
    charset: Option<&'static encoding_rs::Encoding>,
    final_url: Url,
    origin_clean: bool,
}

// https://html.spec.whatwg.org/multipage/links.html#link-type-stylesheet
#[derive(Default)]
struct SubresourceBytes {
    entries: HashMap<SubresourceKey, (DeliveredSubresource, u64)>,
    order: VecDeque<(SubresourceKey, u64)>,
    total: usize,
    next_sequence: u64,
}

impl SubresourceBytes {
    fn get(&self, key: &SubresourceKey) -> Option<DeliveredSubresource> {
        self.entries
            .get(key)
            .map(|(delivered, _)| delivered.clone())
    }

    fn insert(&mut self, key: SubresourceKey, value: DeliveredSubresource) {
        if value.bytes.len() > SUBRESOURCE_ENTRY_MAX {
            return;
        }
        if let Some((previous, _)) = self.entries.remove(&key) {
            self.total = self.total.saturating_sub(previous.bytes.len());
        }
        while self.total + value.bytes.len() > SUBRESOURCE_CACHE_CAPACITY {
            let Some((oldest_key, oldest_sequence)) = self.order.pop_front() else {
                break;
            };
            if matches!(self.entries.get(&oldest_key), Some((_, sequence)) if *sequence == oldest_sequence)
                && let Some((evicted, _)) = self.entries.remove(&oldest_key)
            {
                self.total = self.total.saturating_sub(evicted.bytes.len());
            }
        }
        self.total += value.bytes.len();
        let sequence = self.next_sequence;
        self.next_sequence = self.next_sequence.wrapping_add(1);
        self.order.push_back((key.clone(), sequence));
        self.entries.insert(key, (value, sequence));
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.total = 0;
    }
}

// https://fetch.spec.whatwg.org/#concept-request-client
struct DocumentResourceRequest {
    id: u64,
    document: u32,
    resource_id: usize,
    key: layout::ImageKey,
    node: Option<crate::dom::tree::NodeId>,
    destination: Option<net::csp::Destination>,
}

pub(crate) use net::about_blank;

#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool mirrors an HTML document or parser flag"
)]
pub(crate) struct Document {
    services: Arc<dyn BrowserServices>,
    world: Rc<RefCell<World>>,
    js_runtime: JsRuntimeHandle,
    wake: Arc<Notify>,
    #[cfg(test)]
    layout_resolve_passes: u64,
    next_document_resource_id: u64,
    resource_requests: HashMap<u64, DocumentResourceRequest>,
    // https://drafts.csswg.org/css-fonts-4/#font-face-loading
    // https://html.spec.whatwg.org/multipage/semantics.html#the-link-element
    resource_response_pending: bool,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation — a committed frame response waits one turn so the host hears the commit before the new document's scripts run.
    pending_frame_install: Option<Box<PendingFrameInstall>>,
    // https://html.spec.whatwg.org/multipage/links.html#link-type-stylesheet
    // https://drafts.csswg.org/css-fonts-4/#font-face-rule
    subresource_bytes: SubresourceBytes,
    // https://w3c.github.io/webappsec-referrer-policy/#integration-with-css
    style_policies: HashMap<String, net::ReferrerPolicy>,
    frame: FrameId,
    // https://w3c.github.io/hr-time/#dfn-time-origin
    nav_start: Option<std::time::Instant>,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
    committed: bool,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
    name_resolved: bool,
    // https://chromedevtools.github.io/devtools-protocol/tot/Emulation/#method-setDeviceMetricsOverride
    pub(crate) viewport: Viewport,
    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element
    // https://drafts.csswg.org/cssom-view/#dom-window-innerwidth
    layout_epoch: u64,
    parent_layout_epoch: u64,
    synced_frame_viewport: Option<Viewport>,
    shared: SharedHandle,
    url: Url,
    tasks: crate::task_queue::TaskQueue<Task>,
    toggles: crate::task_queue::ToggleCoalescer,
    viewport_changes: ViewportChanges,
    // https://drafts.csswg.org/resize-observer/#html-event-loop
    // https://w3c.github.io/IntersectionObserver/#run-the-update-intersection-observations-steps
    observations_pending: Rc<Cell<bool>>,
    timers: crate::timers::TimerQueue<Option<(crate::task_queue::RealmId, PageTimerId)>>,
    dials: DialLedger,
    // https://fetch.spec.whatwg.org/#concept-body-stream
    bodies: DocumentBodies,
    // https://html.spec.whatwg.org/multipage/images.html#update-the-image-data
    deferred_image_events: VecDeque<(crate::task_queue::TaskSource, Task)>,
    // https://html.spec.whatwg.org/multipage/images.html#update-the-image-data
    // https://html.spec.whatwg.org/multipage/parsing.html#delay-the-load-event
    image_load_delays: HashMap<crate::dom::tree::NodeId, LoadDelayGuard>,
    // https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
    connected_images: HashSet<crate::dom::tree::NodeId>,
    // https://html.spec.whatwg.org/multipage/links.html#link-type-stylesheet
    link_sheet_requests: HashMap<crate::dom::tree::NodeId, u64>,
    // https://html.spec.whatwg.org/multipage/links.html#link-type-stylesheet
    fetched_link_sheets: Vec<crate::dom::tree::NodeId>,
    // https://html.spec.whatwg.org/multipage/parsing.html#speculative-html-parsing
    preloaded_stylesheets: HashSet<SubresourceKey>,
    failed_preloads: HashSet<SubresourceKey>,
    in_flight_preloads: HashMap<SubresourceKey, Vec<(DocumentResourceRequest, LoadDelayGuard)>>,
    // https://html.spec.whatwg.org/multipage/links.html#link-type-modulepreload
    modulepreload_links: HashMap<crate::dom::tree::NodeId, String>,
    modulepreload_candidates: HashSet<crate::dom::tree::NodeId>,
    modulepreload_pending_roots: Vec<crate::dom::tree::NodeId>,
    modulepreload_generation: u64,
    modulepreload_mutation_generation: u64,
    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#process-the-iframe-attributes
    initial_blank: InitialBlank,
    // https://html.spec.whatwg.org/multipage/parsing.html#delay-the-load-event
    frame_loads: FrameLoads,
    frame_traversals: Option<QueuedTraversals>,
    // https://html.spec.whatwg.org/multipage/document-sequences.html#document-tree-child-navigable
    new_frames: Rc<RefCell<Vec<CreatedFrame>>>,
    load_fired: bool,
    // https://html.spec.whatwg.org/multipage/parsing.html#the-end — set when the removal of a frame leaves nothing that delays the load event
    load_undelayed: bool,
    // https://html.spec.whatwg.org/multipage/webappapis.html#run-a-module-script
    dom_content_loaded_fired: bool,
    // https://html.spec.whatwg.org/multipage/parsing.html#the-end
    pending_document_end: bool,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#stop-document-loading
    loading_stopped: bool,
    refresh: RefreshState,
    event_seq: Rc<std::cell::Cell<u64>>,
    events: VecDeque<(u64, RendererEvent)>,
    events_dropped: usize,
    js: Rc<OnceCell<crate::js::JsRealm>>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld
    isolated_js: HashMap<crate::task_queue::RealmId, (Rc<RefCell<World>>, crate::js::JsRealm)>,
    isolated_names: HashMap<String, crate::task_queue::RealmId>,
    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds
    extension_worlds: HashMap<::extensions::ExtensionId, crate::task_queue::RealmId>,
    content_scripts: Vec<::extensions::ContentScriptInjection>,
    content_style: Vec<::extensions::ContentScriptInjection>,
    // https://developer.chrome.com/docs/extensions/reference/api/scripting#method-insertCSS — the browser names each insertion, and removal rebuilds the aggregated sheet. Insertion order is kept because a later sheet wins a cascade tie.
    injected_style: Vec<(u64, ::extensions::StyleOrigin, String)>,
    content_scripts_requested: bool,
    content_scripts_started: bool,
    js_timers: HashMap<(crate::task_queue::RealmId, PageTimerId), TimerId>,
    // https://websockets.spec.whatwg.org/#concept-websocket-connection — the document owns the sockets its realms opened, so unloading it closes them.
    websockets: Vec<crate::protocol::WebSocketId>,
    load_delay: LoadDelay,
    init_scripts_deferred: bool,
    defer_js: bool,
    active_parse: Option<ActiveParse>,
    // https://html.spec.whatwg.org/multipage/parsing.html#delay-the-load-event
    stream_guard: Option<LoadDelayGuard>,
    parse_walk: Option<ParseWalk>,
    // https://html.spec.whatwg.org/multipage/parsing.html#the-end
    running_scripts: usize,
    executed_scripts: HashSet<crate::dom::tree::NodeId>,
    parser_eof: bool,
    decoder: Option<dial::ResponseDecoder>,
    response: ResponseStage,
    csp: CspState,
    deferred_modules: Vec<DeferredModule>,
    // https://html.spec.whatwg.org/multipage/webappapis.html#run-a-module-script
    pending_module_evals: Vec<PendingModuleEval>,
    module_fetches: ModuleFetches,
    // https://html.spec.whatwg.org/multipage/parsing.html#the-end — the deferred script list is waiting on a fetch before the remaining end steps.
    parser_end_waiting: bool,
    // https://html.spec.whatwg.org/multipage/scripting.html#list-of-scripts-that-will-execute-when-the-document-has-finished-parsing — a module that settles synchronously must not start a second drain of the list.
    running_deferred_scripts: bool,
    // https://html.spec.whatwg.org/multipage/parsing.html#execute-the-pending-parsing-blocking-scripts — a parser-inserted classic script parked on its fetch while a script-blocking style sheet loads.
    stylesheet_blocked_external: Option<(crate::dom::tree::NodeId, Option<(String, String)>)>,
    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element — a parser-inserted inline classic script parked while a script-blocking style sheet loads.
    stylesheet_blocked_inline: Option<(crate::dom::tree::NodeId, String, u32)>,
    // https://html.spec.whatwg.org/multipage/dom.html#render-blocked — when the document became render-blocked, so the UA-defined timeout can expire.
    render_blocking_started: Option<WallClock>,
    stop: Arc<crate::js::Stop>,
}

struct PendingModuleEval {
    element: crate::dom::tree::NodeId,
    key: crate::js::modules::ModuleKey,
}

enum DeferredModule {
    Waiting {
        element: crate::dom::tree::NodeId,
    },
    Ready {
        element: crate::dom::tree::NodeId,
        key: crate::js::modules::ModuleKey,
    },
    // https://html.spec.whatwg.org/multipage/webappapis.html#run-a-module-script
    ErrorToRethrow {
        element: crate::dom::tree::NodeId,
        key: crate::js::modules::ModuleKey,
    },
    Blocked(crate::dom::tree::NodeId),
    Failed(crate::dom::tree::NodeId),
}

enum DeferredScriptStep {
    Waiting,
    Ready(crate::js::modules::ModuleKey),
    // https://html.spec.whatwg.org/multipage/webappapis.html#concept-script-error-to-rethrow
    ErrorToRethrow(crate::js::modules::ModuleKey),
    Failed,
    // https://html.spec.whatwg.org/multipage/scripting.html#execute-the-script-element — a parser-inserted script that is not a module (an external import map).
    Dynamic,
    Skip,
}

impl DeferredModule {
    fn element(&self) -> crate::dom::tree::NodeId {
        match self {
            Self::Waiting { element }
            | Self::Ready { element, .. }
            | Self::ErrorToRethrow { element, .. }
            | Self::Blocked(element)
            | Self::Failed(element) => *element,
        }
    }
}

impl Drop for Document {
    fn drop(&mut self) {
        self.release();
    }
}

// https://html.spec.whatwg.org/multipage/semantics.html#has-a-style-sheet-that-is-blocking-scripts — media is evaluated by media type only; feature conditions assume a match.
pub(super) fn script_blocking_stylesheet_pending(world: &RefCell<World>) -> bool {
    let world = world.borrow();
    let Some(parsed) = world.main_document() else {
        return false;
    };
    let base = parsed.base();
    let connected = |node: crate::dom::tree::NodeId| crate::dom::tree::is_connected(base, node);
    if world
        .doc()
        .state
        .pending_stylesheets
        .iter()
        .any(|(key, pending)| pending.blocks && key.1.is_none_or(connected))
    {
        return true;
    }
    let env_type = stylesheet_env_type(base);
    if base.pending_critical_resource_nodes().any(|node| {
        crate::dom::tree::is_connected(base, node)
            && crate::dom::tree::is_html_element(base, node, "link")
            && crate::dom::tree::attr(base, node, "rel").is_some_and(|rels| {
                rels.split_ascii_whitespace()
                    .any(|rel| rel.eq_ignore_ascii_case("stylesheet"))
            })
            && world.is_parser_inserted(node)
            && media_list_type_matches(crate::dom::tree::attr(base, node, "media"), &env_type)
    }) {
        return true;
    }
    // https://html.spec.whatwg.org/multipage/semantics.html#has-a-style-sheet-that-is-blocking-scripts
    let owners: HashSet<::dom::NodeId> = base.stylesheet_owner_nodes().collect();
    let doc = world.doc();
    doc.state.parser_inserted.iter().any(|id| {
        connected(*id)
            && crate::dom::tree::is_html_element(base, *id, "link")
            && crate::dom::tree::attr(base, *id, "rel").is_some_and(|rels| {
                rels.split_ascii_whitespace()
                    .any(|rel| rel.eq_ignore_ascii_case("stylesheet"))
            })
            && media_list_type_matches(crate::dom::tree::attr(base, *id, "media"), &env_type)
            && !owners.contains(id)
            && crate::dom::tree::attr(base, *id, "href")
                .and_then(|href| base.resolve_url(href))
                .is_some_and(|url| {
                    !doc.state
                        .settled_stylesheets
                        .contains(&(url.to_string(), *id))
                })
    })
}

// https://html.spec.whatwg.org/multipage/semantics.html#has-a-style-sheet-that-is-blocking-scripts
fn stylesheet_env_type(base: layout::DocRef<'_>) -> String {
    base.media_type().0.0.to_string()
}

// https://html.spec.whatwg.org/multipage/semantics.html#has-a-style-sheet-that-is-blocking-scripts — media is evaluated by media type only; feature conditions assume a match.
fn media_list_type_matches(media: Option<&str>, env_type: &str) -> bool {
    let Some(media) = media else {
        return true;
    };
    if media.trim().is_empty() {
        return true;
    }
    media.split(',').any(|query| {
        let query = query.trim().to_ascii_lowercase();
        if query.is_empty() {
            return true;
        }
        let (negated, rest) = match query.strip_prefix("not ") {
            Some(rest) => (true, rest.trim()),
            None => (false, query.as_str()),
        };
        let rest = rest.strip_prefix("only ").unwrap_or(rest).trim();
        let type_token = rest
            .split(|ch: char| ch.is_whitespace() || ch == '(')
            .next()
            .unwrap_or("");
        let type_matches = type_token.is_empty() || type_token == "all" || type_token == env_type;
        if negated { !type_matches } else { type_matches }
    })
}

// https://html.spec.whatwg.org/multipage/semantics.html#attr-meta-http-equiv-refresh
fn parse_declarative_refresh(
    input: &str,
    document_url: &Url,
) -> Option<(Url, std::time::Duration)> {
    let mut position = 0;
    skip_ascii_whitespace(input, &mut position);
    let time_start = position;
    while next_char(input, position).is_some_and(|c| c.is_ascii_digit()) {
        position += 1;
    }
    let time = if position == time_start {
        if next_char(input, position) != Some('.') {
            return None;
        }
        0
    } else {
        input[time_start..position]
            .parse::<u64>()
            .unwrap_or(u64::MAX)
    };
    while next_char(input, position).is_some_and(|c| c.is_ascii_digit() || c == '.') {
        position += 1;
    }
    let mut target = document_url.clone();
    if position < input.len() {
        let separator = next_char(input, position)?;
        if separator != ';' && separator != ',' && !separator.is_ascii_whitespace() {
            return None;
        }
        skip_ascii_whitespace(input, &mut position);
        if matches!(next_char(input, position), Some(';' | ',')) {
            position += 1;
        }
        skip_ascii_whitespace(input, &mut position);
    }
    if position < input.len() {
        let mut url_start = position;
        if starts_with_ascii_case(&input[position..], "url") {
            let mut probe = position + 3;
            skip_ascii_whitespace(input, &mut probe);
            if next_char(input, probe) == Some('=') {
                probe += 1;
                skip_ascii_whitespace(input, &mut probe);
                url_start = probe;
            }
        }
        let mut text = input.get(url_start..)?;
        let quote = match text.chars().next() {
            Some(quote @ ('\'' | '"')) => {
                text = &text[1..];
                Some(quote)
            }
            _ => None,
        };
        let text = match quote {
            Some(quote) => text.split_once(quote).map_or(text, |(before, _)| before),
            None => text,
        };
        let text = text.trim();
        target = if text.is_empty() {
            document_url.clone()
        } else {
            document_url.join(text).ok()?
        };
        if target.scheme() == "javascript" {
            return None;
        }
    }
    Some((target, std::time::Duration::from_secs(time)))
}

fn skip_ascii_whitespace(input: &str, position: &mut usize) {
    while let Some(rest) = input.get(*position..) {
        match rest.chars().next() {
            Some(character) if character.is_ascii_whitespace() => {
                *position += character.len_utf8();
            }
            _ => break,
        }
    }
}

fn next_char(input: &str, position: usize) -> Option<char> {
    input.get(position..)?.chars().next()
}

fn starts_with_ascii_case(input: &str, prefix: &str) -> bool {
    input.len() >= prefix.len() && input[..prefix.len()].eq_ignore_ascii_case(prefix)
}

// https://html.spec.whatwg.org/multipage/browsers.html#relaxing-the-same-origin-restriction
pub(crate) struct InheritedOrigin {
    pub(crate) origin: url::Origin,
    pub(crate) domain: Rc<RefCell<Option<String>>>,
}

fn document_task_sink(
    tasks: crate::task_queue::TaskQueue<Task>,
    toggles: crate::task_queue::ToggleCoalescer,
) -> crate::task_queue::TaskSink {
    crate::task_queue::TaskSink::new(move |source, task| match task {
        crate::task_queue::RealmTask::TextControlSelect(id) => {
            tasks.push(source, Task::TextControlSelect(id));
        }
        crate::task_queue::RealmTask::SelectionChange(id) => {
            tasks.push(source, Task::SelectionChange(id));
        }
        crate::task_queue::RealmTask::ToggleEvent {
            id,
            old_state,
            new_state,
        } => {
            if toggles.push(id, old_state, new_state) {
                tasks.push(source, Task::ToggleEvent(id));
            }
        }
        crate::task_queue::RealmTask::DialogClose(id) => {
            tasks.push(source, Task::DialogClose(id));
        }
        crate::task_queue::RealmTask::FilePickerCancel(id) => {
            tasks.push(source, Task::FilePickerCancel(id));
        }
        crate::task_queue::RealmTask::RejectionTasks(realm) => {
            tasks.push(source, Task::RejectionTasks(realm));
        }
        crate::task_queue::RealmTask::SchedulerTurn => {
            tasks.push(source, Task::SchedulerTurn);
        }
    })
}

struct NewWorld {
    world: Rc<RefCell<World>>,
    js: Rc<OnceCell<crate::js::JsRealm>>,
    new_frames: Rc<RefCell<Vec<CreatedFrame>>>,
    tasks: crate::task_queue::TaskQueue<Task>,
    toggles: crate::task_queue::ToggleCoalescer,
}

fn new_world(
    frame: FrameId,
    runtime: &FrameRuntime,
    init_scripts: &crate::js::world::SharedInitScripts,
    bindings: &Rc<RefCell<Vec<String>>>,
) -> NewWorld {
    let world = Rc::new(RefCell::new(World::new(
        about_blank(),
        frame,
        runtime,
        Rc::clone(init_scripts),
        Rc::clone(bindings),
    )));
    runtime
        .registry
        .borrow_mut()
        .insert_frame(runtime.engine_id, frame, &world);
    let tasks = crate::task_queue::TaskQueue::new(runtime.task_order.clone());
    let toggles = crate::task_queue::ToggleCoalescer::default();
    world
        .borrow_mut()
        .set_task_sink(document_task_sink(tasks.clone(), toggles.clone()));
    let new_frames: Rc<RefCell<Vec<CreatedFrame>>> = Rc::new(RefCell::new(Vec::new()));
    world.borrow_mut().set_frame_host(frame_host(&new_frames));
    let js = Rc::new(OnceCell::new());
    world.borrow_mut().set_realm_slot(&js);
    NewWorld {
        world,
        js,
        new_frames,
        tasks,
        toggles,
    }
}

impl Document {
    pub(crate) fn with_shared(
        frame: FrameId,
        runtime: &FrameRuntime,
        init_scripts: &crate::js::world::SharedInitScripts,
        bindings: &Rc<RefCell<Vec<String>>>,
    ) -> Self {
        runtime.shared.lock().begin_document(frame);
        let NewWorld {
            world,
            js,
            new_frames,
            tasks,
            toggles,
        } = new_world(frame, runtime, init_scripts, bindings);
        let observations_pending = Rc::clone(&world.borrow().observations_pending);
        Self {
            world,
            services: Arc::clone(&runtime.services),
            js_runtime: runtime.js_runtime.clone(),
            wake: Arc::clone(&runtime.wake),
            #[cfg(test)]
            layout_resolve_passes: 0,
            next_document_resource_id: 1,
            resource_requests: HashMap::new(),
            resource_response_pending: false,
            pending_frame_install: None,
            subresource_bytes: SubresourceBytes::default(),
            style_policies: HashMap::new(),
            frame,
            nav_start: None,
            committed: false,
            name_resolved: false,
            viewport: crate::engine::DEFAULT_VIEWPORT,
            layout_epoch: 0,
            parent_layout_epoch: u64::MAX,
            synced_frame_viewport: None,
            shared: runtime.shared.clone(),
            url: about_blank(),
            tasks,
            toggles,
            viewport_changes: ViewportChanges::default(),
            observations_pending,
            timers: crate::timers::TimerQueue::default(),
            dials: DialLedger::new(Arc::clone(&runtime.stop), Arc::clone(&runtime.wake)),
            bodies: DocumentBodies::new(),
            deferred_image_events: VecDeque::new(),
            image_load_delays: HashMap::new(),
            connected_images: HashSet::new(),
            link_sheet_requests: HashMap::new(),
            fetched_link_sheets: Vec::new(),
            preloaded_stylesheets: HashSet::new(),
            failed_preloads: HashSet::new(),
            in_flight_preloads: HashMap::new(),
            modulepreload_links: HashMap::new(),
            modulepreload_candidates: HashSet::new(),
            modulepreload_pending_roots: Vec::new(),
            modulepreload_generation: 0,
            modulepreload_mutation_generation: 0,
            initial_blank: InitialBlank::new(),
            frame_loads: FrameLoads::default(),
            frame_traversals: None,
            new_frames,
            load_fired: false,
            load_undelayed: false,
            dom_content_loaded_fired: false,
            pending_document_end: false,
            loading_stopped: false,
            refresh: RefreshState::default(),
            event_seq: Rc::clone(&runtime.event_seq),
            events: VecDeque::new(),
            events_dropped: 0,
            js,
            isolated_js: HashMap::new(),
            isolated_names: HashMap::new(),
            extension_worlds: HashMap::new(),
            content_scripts: Vec::new(),
            content_style: Vec::new(),
            injected_style: Vec::new(),
            content_scripts_requested: false,
            content_scripts_started: false,
            js_timers: HashMap::new(),
            websockets: Vec::new(),
            load_delay: LoadDelay::default(),
            init_scripts_deferred: false,
            defer_js: false,
            active_parse: None,
            stream_guard: None,
            parse_walk: None,
            running_scripts: 0,
            executed_scripts: HashSet::new(),
            parser_eof: true,
            decoder: None,
            response: ResponseStage::default(),
            csp: CspState::default(),
            deferred_modules: Vec::new(),
            pending_module_evals: Vec::new(),
            module_fetches: ModuleFetches::default(),
            parser_end_waiting: false,
            running_deferred_scripts: false,
            stylesheet_blocked_external: None,
            stylesheet_blocked_inline: None,
            render_blocking_started: None,
            stop: Arc::clone(&runtime.stop),
        }
    }

    pub(crate) fn world(&self) -> Rc<RefCell<World>> {
        Rc::clone(&self.world)
    }

    #[cfg(test)]
    pub(crate) fn isolated_worlds(&self) -> Vec<std::rc::Weak<RefCell<World>>> {
        self.isolated_js
            .values()
            .map(|(world, _)| Rc::downgrade(world))
            .collect()
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#the-localstorage-attribute
    pub(crate) fn storage_key(&self) -> Option<crate::protocol::StorageKey> {
        self.world.borrow().storage_origin()
    }

    pub(crate) fn document_root(&self) -> Option<crate::dom::tree::NodeId> {
        self.world
            .borrow()
            .with_main_document(|parsed| parsed.base().root_node().id)
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#attr-iframe-referrerpolicy
    #[must_use]
    pub(crate) fn frame_referrer_policy(
        &self,
        container: crate::dom::tree::NodeId,
    ) -> Option<net::ReferrerPolicy> {
        let world = self.world.borrow();
        world.document(container).and_then(|parsed| {
            crate::dom::tree::attr(parsed.base(), container, "referrerpolicy")
                .and_then(net::ReferrerPolicy::parse)
        })
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#attr-iframe-src
    #[must_use]
    pub(crate) fn frame_src(&self, container: crate::dom::tree::NodeId) -> Option<String> {
        let world = self.world.borrow();
        let value = world.document(container).and_then(|parsed| {
            crate::dom::tree::attr(parsed.base(), container, "src").map(str::to_owned)
        })?;
        (!value.is_empty()).then_some(value)
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#attr-iframe-srcdoc
    #[must_use]
    pub(crate) fn frame_srcdoc(&self, container: crate::dom::tree::NodeId) -> Option<String> {
        let world = self.world.borrow();
        world.document(container).and_then(|parsed| {
            crate::dom::tree::attr(parsed.base(), container, "srcdoc").map(str::to_owned)
        })
    }

    // https://w3c.github.io/webappsec-cspee/#required-csp
    #[must_use]
    pub(crate) fn frame_csp(&self, container: crate::dom::tree::NodeId) -> Option<String> {
        let world = self.world.borrow();
        world.document(container).and_then(|parsed| {
            crate::dom::tree::attr(parsed.base(), container, "csp").map(str::to_owned)
        })
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#parse-a-url
    #[must_use]
    pub(crate) fn resolve_frame_url(&self, spec: &str) -> Option<Url> {
        self.world.borrow().encoding_parse_url(spec)
    }

    // https://url.spec.whatwg.org/#concept-url-blob-entry
    #[must_use]
    pub(crate) fn blob_url_entry(&self, spec: &str) -> Option<crate::js::world::BlobUrlEntry> {
        self.world.borrow().blob_url_entry(spec)
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#process-the-iframe-attributes
    pub(crate) fn adopt_pending_frames(&mut self) {
        self.adopt_pending_frames_before_node(None);
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element:html-element-insertion-steps
    fn adopt_pending_frames_before_node(&mut self, before: Option<crate::dom::tree::NodeId>) {
        let created = self.world.borrow_mut().register_pending_frames(before);
        self.materialize_pending_frames();
        for container in created {
            // https://html.spec.whatwg.org/multipage/parsing.html#delay-the-load-event
            if !self.world.borrow().frame_was_lazy_loaded(container) {
                self.mark_frame_load_pending(container);
            }
        }
    }

    fn materialize_pending_frames(&mut self) {
        let pending = self.world.borrow_mut().take_pending_frames();
        if pending.is_empty() {
            return;
        }
        let base_url = self.base_url();
        let (runtime, referrer_url, origin, init_scripts, bindings, viewport) = {
            let world = self.world.borrow();
            let doc = world.doc();
            let win = world.win();
            (
                world.runtime.clone(),
                doc.referrer_url.clone(),
                doc.origin.clone(),
                Rc::clone(&win.init_scripts),
                Rc::clone(&win.bindings),
                win.viewport.get(),
            )
        };
        let mut loaded = Vec::with_capacity(pending.len());
        let inherited = self.world.borrow().doc().policy.clone();
        let top_level = self.world.borrow().top_level_origin();
        for (frame, container) in pending {
            // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-creation-sandboxing-flags
            let sandbox = sandboxing_flags(&self.world, container);
            let origin = if sandbox.origin_is_opaque() {
                url::Origin::new_opaque()
            } else {
                origin.clone()
            };
            let mut document = Document::with_shared(frame, &runtime, &init_scripts, &bindings);
            // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element:html-element-insertion-steps
            document.set_viewport_without_relayout(viewport);
            {
                let world_handle = document.world();
                let mut world = world_handle.borrow_mut();
                {
                    let mut doc = world.doc_mut();
                    doc.policy = inherited.clone();
                    doc.sandbox = sandbox;
                    doc.top_level = Some(top_level.clone());
                }
                world.set_parent_context(&self.world.borrow());
            }
            // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element:html-element-insertion-steps
            let cookie_url = self.world.borrow().cookie_url();
            document.load_about_blank_tree(
                Some(&base_url),
                &cookie_url,
                Some(InheritedOrigin {
                    origin,
                    domain: Rc::clone(&self.world.borrow().doc().domain),
                }),
            );
            document.set_document_referrer(Some(referrer_url.clone()));
            if let Some(root) = document.document_root() {
                document
                    .world()
                    .borrow()
                    .registry()
                    .borrow_mut()
                    .set_frame_document(container, root);
            }
            let blob = frame_blob_entry(&self.world, container);
            loaded.push(CreatedFrame {
                frame,
                container,
                blob,
                document,
            });
        }
        self.new_frames.borrow_mut().extend(loaded);
    }

    #[must_use]
    pub(crate) fn has_new_frames(&self) -> bool {
        !self.new_frames.borrow().is_empty()
    }

    pub(crate) fn take_new_frames(&mut self) -> Vec<CreatedFrame> {
        std::mem::take(&mut *self.new_frames.borrow_mut())
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#nested-history
    pub(crate) fn parsed_frame_position(&self, container: crate::dom::tree::NodeId) -> Option<u32> {
        self.world.borrow().doc().parsed_frames.position(container)
    }

    pub(crate) fn take_nested_navigable(
        &mut self,
        position: u32,
    ) -> Option<crate::protocol::NestedNavigable> {
        self.world
            .borrow()
            .doc_mut()
            .parsed_frames
            .take_nested(position)
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-origin
    #[must_use]
    pub(crate) fn inherited_url(&self) -> Url {
        self.url.clone()
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#creating-a-new-browsing-context
    pub(crate) fn set_document_referrer(&mut self, referrer: Option<Url>) {
        self.world.borrow().doc_mut().document_referrer = referrer;
    }

    pub(crate) fn local_document_state(&self) -> LocalDocumentState {
        let world = self.world.borrow();
        let doc = world.doc();
        LocalDocumentState {
            url: self.url.clone(),
            base_url: doc.base_url.clone(),
            cookie_url: doc.inherited_cookie_url.clone(),
            referrer: doc.document_referrer.clone(),
            referrer_url: doc.referrer_url.clone(),
            origin: doc.origin.clone(),
            policy: doc.policy.clone(),
            sandbox: doc.sandbox,
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#apply-the-history-step
    pub(crate) fn restore_local_document(
        &mut self,
        state: &LocalDocumentState,
        srcdoc: Option<&str>,
    ) {
        self.initial_blank.active = false;
        self.world.borrow_mut().install_sandbox(state.sandbox);
        if let Some(markup) = srcdoc {
            let base = state.base_url.as_ref().unwrap_or(&state.url);
            let cookie_url = state
                .cookie_url
                .clone()
                .unwrap_or_else(|| state.url.clone());
            self.load_frame_srcdoc(
                base,
                &cookie_url,
                &state.referrer_url,
                InheritedOrigin {
                    origin: state.origin.clone(),
                    domain: Rc::new(RefCell::new(None)),
                },
                &state.policy,
                markup,
            );
            return;
        }
        let cookie_url = state
            .cookie_url
            .clone()
            .unwrap_or_else(|| state.url.clone());
        self.load_about_blank(
            state.base_url.as_ref(),
            &cookie_url,
            Some(InheritedOrigin {
                origin: state.origin.clone(),
                domain: Rc::new(RefCell::new(None)),
            }),
        );
        self.set_document_referrer(state.referrer.clone());
        self.world.borrow().doc_mut().policy = state.policy.clone();
    }

    pub(crate) fn take_removed_containers(&mut self) -> Vec<crate::dom::tree::NodeId> {
        let disconnected_images = {
            let world = self.world.borrow();
            let Some(mut parsed) = world.main_document_mut() else {
                return Vec::new();
            };
            let (added, removed) = parsed.document.take_tree_changes();
            if added.is_empty() && removed.is_empty() {
                return Vec::new();
            }
            self.modulepreload_pending_roots
                .extend(added.iter().copied());
            let layout::documents::ParsedMut { nodes, parsed } = parsed.view_mut();
            let layout::documents::WebDocument { base, side, .. } = &mut parsed.document;
            let base = layout::DocRef::new(nodes, base);
            for root in &removed {
                let mut stack = vec![*root];
                while let Some(node) = stack.pop() {
                    side.tracked_images.remove(&node);
                    if let Some(tree) = base.get_node(node) {
                        stack.extend(tree.children_iter(base.tree()));
                    }
                }
            }
            for root in &added {
                let mut stack = vec![*root];
                while let Some(node) = stack.pop() {
                    // https://html.spec.whatwg.org/multipage/images.html#update-the-image-data
                    if crate::dom::tree::is_html_element(base, node, "img") {
                        side.tracked_images.insert(node);
                    }
                    if let Some(tree) = base.get_node(node) {
                        stack.extend(tree.children_iter(base.tree()));
                    }
                }
            }
            side.tracked_images
                .retain(|node| crate::dom::tree::is_connected(base, *node));
            let images: std::collections::HashSet<crate::dom::tree::NodeId> =
                side.tracked_images.iter().copied().collect();
            let previous = std::mem::replace(&mut self.connected_images, images);
            previous
                .into_iter()
                .filter(|element| !self.connected_images.contains(element))
                .collect::<std::collections::HashSet<_>>()
        };
        for element in disconnected_images {
            self.disconnect_image(element);
        }
        let known: Vec<crate::dom::tree::NodeId> = {
            let shared = self.shared.lock();
            shared
                .tree
                .children(self.frame)
                .iter()
                .filter_map(|child| shared.tree.container(*child))
                .collect()
        };
        let world = self.world.borrow();
        let Some(parsed) = world.main_document() else {
            return Vec::new();
        };
        let base = parsed.base();
        // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element — a frame stays while its container is connected.
        known
            .into_iter()
            .filter(|container| !crate::dom::tree::is_connected(base, *container))
            .collect()
    }

    pub(crate) fn oldest_task(&self) -> Option<u64> {
        self.tasks.oldest()
    }

    pub(crate) fn take_frame_navigations(
        &mut self,
        oldest_task: Option<u64>,
    ) -> Vec<FrameNavigation> {
        self.world.borrow_mut().take_frame_navigations(oldest_task)
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#traverse-the-history-by-a-delta
    pub(in crate::document) fn queue_traversal(&mut self, traversal: QueuedTraversal, step: u64) {
        self.frame_traversals
            .get_or_insert_with(|| QueuedTraversals {
                traversals: Vec::new(),
                step,
            })
            .traversals
            .push(traversal);
    }

    pub(crate) fn take_frame_traversals(&mut self) -> Option<QueuedTraversals> {
        self.frame_traversals.take()
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#tn-session-history-traversal-queue — the queue belongs to the traversable, so a traversal outlives the frame that asked for it.
    pub(crate) fn take_traversals_on_removal(&mut self) -> Option<QueuedTraversals> {
        let unread = self.world.borrow().queued_traversals();
        for (traversal, step) in unread {
            self.queue_traversal(traversal, step);
        }
        self.take_frame_traversals()
    }

    pub(crate) fn take_stream_publish(&mut self) -> Option<bool> {
        let closed = std::mem::take(&mut self.world.borrow().doc_mut().stream_closed);
        closed.then_some(true)
    }

    pub(crate) fn fire_node_load(&mut self, id: crate::dom::tree::NodeId) {
        self.fire_js(|js| js.fire_node_load(id));
        self.adopt_js_work();
    }

    // https://html.spec.whatwg.org/multipage/images.html#update-the-image-data
    fn disconnect_image(&mut self, element: crate::dom::tree::NodeId) {
        self.world
            .borrow()
            .doc_mut()
            .state
            .creator_stacks
            .remove(&element);
    }

    // https://w3c.github.io/webappsec-upgrade-insecure-requests/#upgrade-request
    fn queue_dial(&mut self, mut dial: QueuedDial) {
        // https://w3c.github.io/hr-time/#dfn-monotonic-clock
        dial.started = self.monotonic_now();
        // https://developer.chrome.com/docs/extensions/reference/api/declarativeNetRequest#rule-evaluation — a rule matches the frame that made the request, so every document request names its frame
        if dial.req.frame.is_none() {
            dial.req.frame = Some(self.frame);
        }
        // https://github.com/privacycg/CHIPS#computing-the-cookie-partition-key
        let current = self.world.borrow().partition_key();
        default_partition_key(&mut dial.req, current);
        // https://www.w3.org/TR/mixed-content/#categorize-settings-object
        let ancestor_restricts = self.world.borrow().doc().ancestor_restricts_mixed_content();
        dial.req.ancestor_mixed_content = if ancestor_restricts {
            net::AncestorMixedContent::Restricted
        } else {
            net::AncestorMixedContent::Allowed
        };
        if self
            .world
            .borrow()
            .doc()
            .policy
            .csp
            .upgrades_insecure_requests()
        {
            let nested = matches!(
                dial.context,
                DialContext::FrameLoad {
                    embedder: Some(_),
                    ..
                }
            );
            let upgrades =
                if dial.req.policy.kind() == crate::protocol::DialKind::FrameLoad && !nested {
                    // https://w3c.github.io/webappsec-upgrade-insecure-requests/#upgrade-request
                    Self::same_host_port(&dial.req.url, &self.url)
                } else {
                    true
                };
            if upgrades {
                Self::upgrade_scheme(&mut dial.req.url);
            }
        }
        // https://w3c.github.io/webappsec-upgrade-insecure-requests/#upgrade-insecure-requests-http-request-header-field
        if dial.req.policy.kind() == crate::protocol::DialKind::FrameLoad
            && !dial
                .req
                .headers
                .iter()
                .any(|(name, _)| name.eq_ignore_ascii_case("upgrade-insecure-requests"))
        {
            dial.req
                .headers
                .push(("Upgrade-Insecure-Requests".to_owned(), "1".to_owned()));
        }
        self.dials.queue(dial, &self.load_delay);
    }

    // https://url.spec.whatwg.org/#concept-url-host
    fn same_host_port(left: &Url, right: &Url) -> bool {
        left.host_str() == right.host_str()
            && left.port_or_known_default() == right.port_or_known_default()
    }

    fn upgrade_scheme(url: &mut Url) {
        if url.scheme() == "http" && url.set_scheme("https").is_ok() {}
    }

    pub(crate) fn navigate(
        &mut self,
        embedder: Option<FrameId>,
        mut req: crate::protocol::DialRequest,
        ancestors: Vec<Url>,
        navigation: &FrameNavigation,
    ) {
        // https://w3c.github.io/hr-time/#dfn-time-origin
        self.begin_navigation();
        req.delivery = crate::protocol::BodyDelivery::Stream;
        self.dials.cancel_frame_loads();
        self.initial_blank.active = false;
        self.queue_dial(QueuedDial {
            context: DialContext::FrameLoad {
                embedder,
                sandbox: navigation.sandbox,
                restore: navigation.restore.clone(),
                from_container: matches!(
                    navigation.target,
                    crate::js::world::NavigationTarget::Container(_)
                ),
            },
            req,
            started: std::time::Instant::now(),
            ancestors,
        });
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#aborting-navigation
    pub(crate) fn cancel_frame_navigation(&mut self) {
        self.dials.cancel_frame_loads();
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#secure-contexts
    pub(crate) fn set_creator_secure_context(&mut self, creator: Option<bool>) {
        self.response.creator_secure_context = creator;
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#concept-settings-object-cross-origin-isolated-capability
    pub(crate) fn set_creator_cross_origin_isolated(&mut self, creator: Option<bool>) {
        self.response.creator_cross_origin_isolated = creator;
    }

    fn apply_blank_url(
        &mut self,
        inherited_url: Option<&Url>,
        cookie_url: &Url,
        inherited: Option<InheritedOrigin>,
    ) {
        let Some(base) = inherited_url else {
            return;
        };
        let blank = about_blank();
        // https://html.spec.whatwg.org/multipage/browsers.html#relaxing-the-same-origin-restriction
        let shares_domain =
            inherited.is_some() && !self.world.borrow().doc().sandbox.origin_is_opaque();
        let (origin, domain) = match inherited {
            Some(inherited) => (
                self.sandboxed_origin(Some(inherited.origin)),
                inherited.domain,
            ),
            None => (None, Rc::new(RefCell::new(None))),
        };
        self.commit_document_url(blank, origin);
        if shares_domain {
            self.world.borrow().doc_mut().domain = domain;
        }
        let world = self.world.borrow();
        let mut doc = world.doc_mut();
        doc.base_url = Some(base.clone());
        // https://html.spec.whatwg.org/multipage/dom.html#dom-document-cookie
        doc.inherited_cookie_url = Some(cookie_url.clone());
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#process-the-iframe-attributes
    // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-origin
    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#fallback-base-url
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#session-history-entry
    pub(crate) fn load_about_blank(
        &mut self,
        inherited_url: Option<&Url>,
        cookie_url: &Url,
        inherited: Option<InheritedOrigin>,
    ) {
        self.apply_blank_url(inherited_url, cookie_url, inherited);
        // https://html.spec.whatwg.org/multipage/browsers.html#creating-a-new-browsing-context
        self.world.borrow().doc_mut().document_referrer = inherited_url.cloned();
        self.csp.http_status = 0;
        self.load_html("", ContentScriptSource::Match);
        if !self.builds_realm_on_demand() {
            self.ensure_js_ok();
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#attempt-to-populate-the-history-entry's-document — a failed or blocked navigation shows an inline document of an opaque origin, so the embedder's contentDocument is null.
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation — only a null document leaves the session history alone, so the error document adds its entry.
    pub(crate) fn load_error_document(&mut self, url: &Url) {
        self.record_navigated(url, crate::protocol::DocumentRequest::default());
        self.load_about_blank(
            Some(&about_blank()),
            &about_blank(),
            Some(InheritedOrigin {
                origin: url::Origin::new_opaque(),
                domain: Rc::new(RefCell::new(None)),
            }),
        );
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#attr-iframe-srcdoc
    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#fallback-base-url
    pub(crate) fn load_frame_srcdoc(
        &mut self,
        base: &Url,
        cookie_url: &Url,
        referrer_url: &Url,
        inherited: InheritedOrigin,
        policy: &PolicyContainer,
        markup: &str,
    ) {
        let url = Url::parse("about:srcdoc").expect("about:srcdoc parses");
        self.csp.http_status = 0;
        // https://html.spec.whatwg.org/multipage/browsers.html#relaxing-the-same-origin-restriction
        let shares_domain = !self.world.borrow().doc().sandbox.origin_is_opaque();
        let domain = inherited.domain;
        let origin = self.sandboxed_origin(Some(inherited.origin));
        self.commit_document_url(url, origin);
        if shares_domain {
            self.world.borrow().doc_mut().domain = domain;
        }
        {
            let world = self.world.borrow();
            let mut doc = world.doc_mut();
            doc.base_url = Some(base.clone());
            // https://html.spec.whatwg.org/multipage/dom.html#dom-document-cookie
            doc.inherited_cookie_url = Some(cookie_url.clone());
            doc.referrer_url = referrer_url.clone();
            // https://html.spec.whatwg.org/multipage/browsers.html#creating-a-new-browsing-context
            doc.document_referrer = Some(referrer_url.clone());
        }
        self.response.inherited_policy = Some(policy.clone());
        self.initial_blank.active = false;
        self.load_html(markup, ContentScriptSource::Match);
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#process-the-iframe-attributes
    pub(crate) fn load_about_blank_tree(
        &mut self,
        inherited_url: Option<&Url>,
        cookie_url: &Url,
        inherited: Option<InheritedOrigin>,
    ) {
        self.apply_blank_url(inherited_url, cookie_url, inherited);
        // https://html.spec.whatwg.org/multipage/browsers.html#creating-a-new-browsing-context
        self.world.borrow().doc_mut().document_referrer = inherited_url.cloned();
        self.defer_js = true;
        self.load_html("", ContentScriptSource::Keep);
        self.defer_js = false;
        self.initial_blank.active = true;
        self.world.borrow().doc_mut().lifecycle = DocumentLifecycle::InitialAboutBlank;
        self.keep_window_for_next_document();
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#initialise-the-document-object — the first navigation of a browsing context keeps its window if the origin stays the same.
    fn keep_window_for_next_document(&mut self) {
        let world = self.world.borrow();
        let doc = world.doc();
        self.initial_blank.origin = Some(InheritedOrigin {
            origin: doc.origin.clone(),
            domain: Rc::clone(&doc.domain),
        });
    }

    #[must_use]
    pub(crate) fn is_initial_blank(&self) -> bool {
        self.initial_blank.active
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate — the initial about:blank stays the active document until a response commits, so every navigation before that replaces its entry.
    pub(crate) fn shows_initial_blank(&self) -> bool {
        self.world.borrow().doc().lifecycle == DocumentLifecycle::InitialAboutBlank
    }

    pub(crate) fn leave_initial_blank(&mut self) {
        self.world.borrow().doc_mut().lifecycle = DocumentLifecycle::CompletelyLoaded;
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#javascript-protocol
    pub(crate) fn load_javascript_frame(&mut self, script: &str, blocked: bool) {
        if self.js.get().is_none() {
            self.ensure_js_ok();
        }
        self.eval_frame_script(script, blocked);
    }

    // https://w3c.github.io/webappsec-csp/#should-block-navigation-request
    // https://w3c.github.io/webappsec-csp/#report-violation
    #[must_use]
    pub(crate) fn javascript_url_violations(&self, source: &str) -> Vec<net::csp::Violation> {
        let world = self.world.borrow();
        Self::navigation_script_violations(&world.doc().policy.csp, &self.url, source)
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#javascript-protocol
    pub(crate) fn eval_frame_script(&mut self, script: &str, blocked: bool) {
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#javascript-protocol
        if script.is_empty() || self.world.borrow().scripting_disabled() || blocked {
            return;
        }
        match self.eval(script) {
            Ok(result) if !result.is_empty() => {
                self.load_html(&result, ContentScriptSource::Keep);
            }
            Ok(_) => {}
            Err(_) => self.record_event(RendererEvent::ScriptFailed),
        }
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-origin-browsing-context-flag
    fn sandboxed_origin(&self, origin: Option<url::Origin>) -> Option<url::Origin> {
        if self.world.borrow().doc().sandbox.origin_is_opaque() {
            Some(url::Origin::new_opaque())
        } else {
            origin
        }
    }

    fn set_document_url(&mut self, url: Url, origin: Option<url::Origin>) {
        let mut world = self.world.borrow_mut();
        match origin {
            Some(origin) => world.set_url_with_origin(url.clone(), origin),
            None => world.set_url(url.clone()),
        }
        drop(world);
        self.url = url;
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#secure-contexts
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
    fn commit_document_url(&mut self, url: Url, origin: Option<url::Origin>) {
        let url = net::without_fragment_directive(url);
        let new_origin = origin.clone().unwrap_or_else(|| web_origin::from_url(&url));
        let frame = self.frame;
        let previous = self.world.borrow().doc().origin.clone();
        let first_document = !self.committed;
        let resolved_by_browser = std::mem::take(&mut self.name_resolved);
        self.committed = true;
        let creation_url = url.clone();
        {
            let world = self.world.borrow();
            let left = world.doc().environment();
            world.doc_mut().left = Some(left);
        }
        self.set_document_url(url, origin);
        // https://html.spec.whatwg.org/multipage/document-lifecycle.html#concept-document-creation-url
        self.world.borrow().doc_mut().creation_url = creation_url;
        if first_document || resolved_by_browser {
            return;
        }
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
        let cleared = self
            .world
            .borrow()
            .shared()
            .lock()
            .tree
            .reset_name_on_cross_origin_navigation(frame, previous == new_origin);
        if cleared && frame == FrameId::MAIN {
            let services = self.world.borrow().runtime.services.clone();
            services.set_window_name(crate::protocol::NameChange::Reset);
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate-to-a-fragment
    pub(crate) fn navigate_fragment(&mut self, url: &Url, replace: bool) {
        self.report_scroll();
        let url = net::without_fragment_directive(url.clone());
        let (old_url, handling) = self.world.borrow_mut().apply_fragment_url(&url, replace);
        self.finish_fragment_navigation(&old_url, &url, handling);
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#update-document-for-history-step-application
        self.fire_js(|js| {
            let state = js.restore_history(None)?;
            js.fire_popstate(&state)
        });
        self.world.borrow().scroll_to_document_fragment();
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#url-and-history-update-steps
    pub(crate) fn finish_fragment_navigation(
        &mut self,
        old_url: &Url,
        url: &Url,
        handling: crate::protocol::HistoryHandling,
    ) {
        self.url = url.clone();
        self.record_event(RendererEvent::Browser(BrowserEvent::HistoryUpdated {
            url: url.to_string(),
            state: None,
            handling,
            kind: crate::protocol::HistoryUpdateKind::Fragment,
        }));
        self.queue_hash_change(old_url, url);
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#update-document-for-history-step-application
    fn queue_hash_change(&mut self, old_url: &Url, url: &Url) {
        if old_url.fragment() == url.fragment() {
            return;
        }
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#fire-a-hashchange-event
        self.tasks.push(
            crate::task_queue::TaskSource::DomManipulation,
            Task::FragmentHashChange {
                old_url: old_url.to_string(),
                url: url.to_string(),
            },
        );
    }

    // https://drafts.csswg.org/selectors-4/#the-target-pseudo
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#scroll-to-fragid
    fn update_url_target(&self) {
        let world = self.world.borrow();
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#restore-scroll-position-data — Chromium does not scroll to the fragment of a document whose saved position it restores.
        if world.doc().scroll_restore.is_some() {
            world.mark_fragment_target(&self.url);
        } else {
            world.apply_fragment_target(&self.url);
        }
    }

    fn apply_document_url_same_origin(&mut self, url: &str) {
        if let Ok(url) = Url::parse(url) {
            let (origin, domain) = {
                let world = self.world.borrow();
                let doc = world.doc();
                (doc.origin.clone(), Rc::clone(&doc.domain))
            };
            self.set_document_url(url, Some(origin));
            // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate-to-a-fragment
            self.world.borrow().doc_mut().domain = domain;
        }
    }

    pub(crate) fn set_history_state(&mut self, state: Option<String>) {
        self.world.borrow().doc_mut().history.state = state;
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#update-document-for-history-step-application
    pub(crate) fn update_history_state(&mut self, state: Option<String>) {
        if let Some(pending) = self.pending_frame_install.as_mut() {
            pending.history = Some(SyncedState(state));
            return;
        }
        if let Some(js) = self.js.get() {
            let _ = js.restore_history(state.as_deref());
        }
        self.set_history_state(state);
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#url-and-history-update-steps
    pub(crate) fn has_unpublished_history(&self) -> bool {
        self.world.borrow().has_unrecorded_history_update()
            || self.events.iter().any(|(_, event)| event.changes_history())
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#update-document-for-history-step-application
    pub(crate) fn traverse_history(
        &mut self,
        url: &str,
        history: &crate::protocol::HistorySnapshot,
    ) -> Result<(), TabError> {
        let state = history.restore.state.as_deref();
        let url = Url::parse(url).map_err(|_| TabError::InvalidUrl {
            spec: url.to_owned(),
        })?;
        if !self.world.borrow().history_url_allowed(&url) {
            return Err(TabError::InvalidUrl { spec: url.into() });
        }
        let previous_url = self.url.clone();
        let previous_state = self.world.borrow().doc().history.state.clone();
        self.apply_document_url_same_origin(url.as_str());
        self.set_history_state(state.map(str::to_owned));
        let restored_state = self
            .js
            .get()
            .map(|js| js.restore_history(state))
            .transpose();
        let restored_state = match restored_state {
            Ok(state) => state,
            Err(error) => {
                self.apply_document_url_same_origin(previous_url.as_str());
                self.set_history_state(previous_state);
                return Err(TabError::from(error));
            }
        };
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#restore-persisted-state — the traversal leaves the entry whose position was still being restored.
        {
            let world = self.world.borrow();
            let mut doc = world.doc_mut();
            doc.history.restoration = history.restore.persisted.restoration;
            doc.scroll_restore = None;
        }
        self.queue_hash_change(&previous_url, &url);
        let before = self.scroll_offset_before_popstate();
        if let Some(state) = restored_state {
            self.fire_js(|js| js.fire_popstate(&state));
        }
        self.restore_traversed_scroll(&history.restore.persisted, before);
        Ok(())
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#posted-message-task-source
    pub(crate) fn push_window_message(&mut self, message: WindowMessage) {
        self.tasks.push(
            crate::task_queue::TaskSource::PostedMessage,
            Task::WindowMessage(message),
        );
    }

    pub(crate) fn matches_document(&self, id: DocumentId) -> bool {
        self.shared.lock().document_id(self.frame) == Some(id)
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#concept-storage-broadcast
    pub(crate) fn push_storage_event(&mut self, event: crate::storage::PendingStorageEvent) {
        self.tasks.push(
            crate::task_queue::TaskSource::DomManipulation,
            Task::StorageEvent(event),
        );
    }

    // https://websockets.spec.whatwg.org/#feedback-from-the-protocol
    pub(crate) fn push_websocket_event(
        &mut self,
        target: crate::protocol::WebSocketTarget,
        id: crate::protocol::WebSocketId,
        event: crate::protocol::WebSocketEvent,
    ) {
        let crate::protocol::WebSocketTarget::Document { realm, .. } = target else {
            return;
        };
        let realm = crate::task_queue::RealmId(realm);
        let live = self.world.borrow().realm_id() == realm || self.isolated_js.contains_key(&realm);
        if live {
            self.tasks.push(
                crate::task_queue::TaskSource::WebSocket,
                Task::WebSocketEvent { realm, id, event },
            );
        }
    }

    // https://w3c.github.io/ServiceWorker/#serviceworkerregistration-interface
    pub(crate) fn push_service_worker_notice(&mut self, notice: String) {
        self.tasks.push(
            crate::task_queue::TaskSource::DomManipulation,
            Task::ServiceWorkerNotice(notice),
        );
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#posted-message-task-source
    pub(crate) fn push_remote_message(
        &mut self,
        sender: crate::protocol::WindowId,
        message: crate::protocol::PostedMessage,
    ) {
        self.tasks.push(
            crate::task_queue::TaskSource::PostedMessage,
            Task::RemoteMessage(sender, message),
        );
    }

    // https://html.spec.whatwg.org/multipage/web-messaging.html#broadcasting-to-other-browsing-contexts
    pub(crate) fn push_broadcast_message(
        &mut self,
        origin: String,
        name: String,
        message: crate::messaging::SerializedMessage,
        source: Option<u64>,
    ) {
        self.tasks.push(
            crate::task_queue::TaskSource::PostedMessage,
            Task::BroadcastMessage {
                origin,
                name,
                message,
                source,
            },
        );
    }

    pub(crate) fn push_extension_event(
        &mut self,
        extension: ::extensions::ExtensionId,
        event: crate::ExtensionApiEvent,
    ) {
        self.tasks.push(
            crate::task_queue::TaskSource::DomManipulation,
            Task::ExtensionEvent { extension, event },
        );
    }

    pub(crate) fn push_port_message(
        &mut self,
        endpoint: u64,
        message: crate::messaging::SerializedMessage,
    ) {
        self.tasks.push(
            crate::task_queue::TaskSource::PostedMessage,
            Task::PortMessage { endpoint, message },
        );
    }

    pub(crate) fn push_port_closed(&mut self, endpoint: u64) {
        self.tasks.push(
            crate::task_queue::TaskSource::PostedMessage,
            Task::PortClosed { endpoint },
        );
    }

    pub(crate) fn push_worker_message(
        &mut self,
        worker: crate::worker::WorkerId,
        message: crate::messaging::SerializedMessage,
    ) {
        self.tasks.push(
            crate::task_queue::TaskSource::PostedMessage,
            Task::WorkerMessage { worker, message },
        );
    }

    pub(crate) fn push_worker_error(&mut self, error: crate::worker::WorkerError) {
        self.tasks.push(
            crate::task_queue::TaskSource::DomManipulation,
            Task::WorkerError(error),
        );
    }

    pub(crate) fn push_worker_load_failed(&mut self, worker: crate::worker::WorkerId) {
        self.tasks.push(
            crate::task_queue::TaskSource::DomManipulation,
            Task::WorkerLoadFailed(worker),
        );
    }

    // https://w3c.github.io/webappsec-csp/#report-violation
    pub(crate) fn push_csp_violations(&mut self, violations: Vec<net::csp::Violation>) {
        self.tasks.push(
            crate::task_queue::TaskSource::DomManipulation,
            Task::CspViolation(violations),
        );
    }

    fn deliver_remote_message(
        &mut self,
        sender: crate::protocol::WindowId,
        message: &crate::protocol::PostedMessage,
    ) {
        // https://html.spec.whatwg.org/multipage/web-messaging.html#window-post-message-steps
        if !message
            .target_origin
            .admits(&self.world.borrow().doc().origin)
        {
            return;
        }
        if !self.ensure_js_ok() {
            return;
        }
        let origin = message.origin.to_string();
        let source = (message.source == FrameId::MAIN).then_some(sender);
        self.fire_js(|js| js.deliver_remote_message(&origin, &message.payload, source));
        self.adopt_js_work();
    }

    fn deliver_broadcast_message(
        &mut self,
        origin: &str,
        name: &str,
        message: &crate::messaging::SerializedMessage,
        source: Option<u64>,
    ) {
        if !self.ensure_js_ok() {
            return;
        }
        let delivered = self.with_message_buffers(message, || {
            self.js
                .get()
                .map(|js| js.deliver_broadcast_message(origin, name, &message.data, source))
        });
        if matches!(delivered, Some(Err(_))) {
            self.record_event(RendererEvent::ScriptFailed);
        }
        self.adopt_js_work();
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#concept-storage-broadcast
    fn deliver_storage_event(&mut self, event: &crate::storage::PendingStorageEvent) {
        if !self.ensure_js_ok() {
            return;
        }
        self.fire_js(|js| js.fire_storage_event(event));
        self.adopt_js_work();
    }

    // https://developer.chrome.com/docs/extensions/reference/api — an extension event only reaches a context of the same extension.
    fn deliver_extension_event(
        &mut self,
        extension: ::extensions::ExtensionId,
        event: &crate::ExtensionApiEvent,
    ) {
        if !self.ensure_js_ok() {
            return;
        }
        let page_context = matches!(
            self.world.borrow().doc().origin,
            url::Origin::Tuple(ref scheme, _, _) if scheme == "chrome-extension"
        );
        if page_context
            && self
                .js
                .get()
                .is_some_and(|js| js.deliver_extension_event(event).is_err())
        {
            self.record_event(RendererEvent::ScriptFailed);
        }
        // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds
        if let Some(realm) = self.extension_worlds.get(&extension).copied()
            && self
                .isolated_js
                .get(&realm)
                .is_some_and(|(_, js)| js.deliver_extension_event(event).is_err())
        {
            self.record_event(RendererEvent::ScriptFailed);
        }
        self.adopt_js_work();
    }

    fn deliver_window_message(&mut self, message: &WindowMessage) {
        // https://html.spec.whatwg.org/multipage/web-messaging.html#window-post-message-steps
        if !message
            .target_origin
            .admits(&self.world.borrow().doc().origin)
        {
            self.shared.lock().forget_endpoints(&message.message.ports);
            return;
        }
        if !self.ensure_js_ok() {
            return;
        }
        let delivered = self.with_message_buffers(&message.message, || {
            self.js.get().map(|js| {
                js.deliver_window_message(
                    message.source.get(),
                    &message.origin,
                    &message.message.data,
                    &message.message.ports,
                )
            })
        });
        match delivered {
            Some(Ok(true)) => {}
            Some(Ok(false)) => self.fire_js(|js| {
                js.deliver_window_message_error(message.source.get(), &message.origin)
            }),
            Some(Err(_)) => self.record_event(RendererEvent::ScriptFailed),
            None => return,
        }
        self.adopt_js_work();
    }

    fn deliver_port_message(
        &mut self,
        endpoint: u64,
        message: crate::messaging::SerializedMessage,
    ) {
        // https://html.spec.whatwg.org/multipage/web-messaging.html#message-port-post-message-steps
        let Some(message) =
            self.shared
                .take_port_message_unless_owned(endpoint, self.frame.into(), message)
        else {
            return;
        };
        if !self.ensure_js_ok() {
            return;
        }
        let delivered = self.with_message_buffers(&message, || {
            self.js
                .get()
                .map(|js| js.deliver_port_message(endpoint, &message.data, &message.ports))
        });
        match delivered {
            Some(Ok(true)) => {}
            Some(Ok(false)) => self.fire_js(|js| js.deliver_port_message_error(endpoint)),
            Some(Err(_)) => self.record_event(RendererEvent::ScriptFailed),
            None => return,
        }
        self.adopt_js_work();
    }

    fn with_message_buffers<T>(
        &self,
        message: &crate::messaging::SerializedMessage,
        operation: impl FnOnce() -> T,
    ) -> T {
        let previous = self
            .world
            .borrow()
            .install_message_shared_buffers(message.shared_buffers.clone());
        let result = operation();
        self.world.borrow().restore_message_shared_buffers(previous);
        result
    }

    fn deliver_port_close(&mut self, endpoint: u64) {
        if !self
            .shared
            .take_port_close_unless_owned(endpoint, self.frame.into())
        {
            return;
        }
        if !self.ensure_js_ok() {
            return;
        }
        self.fire_js(|js| js.deliver_port_close(endpoint));
        self.adopt_js_work();
    }

    #[must_use]
    pub(crate) fn url(&self) -> &Url {
        &self.url
    }

    pub(crate) fn eval(&mut self, source: &str) -> Result<String, TabError> {
        // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element:html-element-insertion-steps
        if !self.world.borrow().doc().parser_active {
            self.adopt_pending_frames();
        }
        self.ensure_js()?;
        let Some(js) = self.js.get() else {
            return Err(TabError::Script(ScriptFailure::HostMissing));
        };
        let out = js.eval(source).map_err(TabError::from);
        self.adopt_js_work();
        out
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld
    pub(in crate::document) fn isolated_realm(&self, name: &str) -> Option<&crate::js::JsRealm> {
        let realm_id = self.isolated_names.get(name)?;
        self.isolated_js.get(realm_id).map(|(_, realm)| realm)
    }

    fn create_isolated(
        &self,
        name: &str,
        extension: Option<::extensions::ExtensionId>,
    ) -> Result<
        (
            crate::task_queue::RealmId,
            Rc<RefCell<World>>,
            crate::js::JsRealm,
        ),
        TabError,
    > {
        let isolated_world = Rc::new(RefCell::new(World::new_isolated(
            &self.world.borrow(),
            name.to_owned(),
        )));
        if let Some(extension) = extension {
            isolated_world
                .borrow_mut()
                .set_isolated_extension(extension);
        }
        let realm_id = isolated_world.borrow().realm_id();
        let realm = crate::js::JsRealm::new(
            &self.js_runtime,
            Rc::clone(&isolated_world),
            Arc::clone(&self.stop),
        )
        .map_err(TabError::from)?;
        Ok((realm_id, isolated_world, realm))
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld
    fn ensure_isolated(&mut self, name: &str) -> Result<(), TabError> {
        if self.isolated_names.contains_key(name) {
            return Ok(());
        }
        let (realm_id, isolated_world, realm) = self.create_isolated(name, None)?;
        self.isolated_names.insert(name.to_owned(), realm_id);
        self.isolated_js.insert(realm_id, (isolated_world, realm));
        Ok(())
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds — one isolated world per extension per frame.
    fn ensure_extension_world(
        &mut self,
        extension: ::extensions::ExtensionId,
        name: &str,
        default: bool,
    ) -> Result<crate::task_queue::RealmId, TabError> {
        if default && let Some(realm) = self.extension_worlds.get(&extension) {
            return Ok(*realm);
        }
        // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld — a world already named this way (a sandbox or another extension) is reused instead of creating a second one.
        if let Some(&realm) = self.isolated_names.get(name)
            && let Some((world, js)) = self.isolated_js.get(&realm)
        {
            let owner = world.borrow().isolated_extension();
            let adopt = owner.is_none();
            if adopt {
                world.borrow_mut().set_isolated_extension(extension);
                js.install_extension_api(::extensions::ExtensionContext::ContentScript {
                    extension,
                })
                .map_err(TabError::from)?;
            }
            if adopt || owner == Some(extension) {
                if default {
                    self.extension_worlds.insert(extension, realm);
                }
                return Ok(realm);
            }
        }
        let (realm_id, isolated_world, realm) = self.create_isolated(name, Some(extension))?;
        self.isolated_names
            .entry(name.to_owned())
            .or_insert(realm_id);
        if default {
            self.extension_worlds.insert(extension, realm_id);
        }
        self.isolated_js.insert(realm_id, (isolated_world, realm));
        Ok(realm_id)
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts — the browser matches this document against every installed declaration, once per document.
    fn load_content_scripts(&mut self, url: &Url) {
        if self.content_scripts_requested {
            return;
        }
        self.content_scripts_requested = true;
        let injections = self.services.document_content_scripts(self.frame, url);
        for injection in injections {
            if !injection.css.is_empty() {
                self.content_style.push(injection.clone());
            }
            if !injection.js.is_empty() {
                self.content_scripts.push(injection);
            }
        }
        // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — nothing waits on the document element when no script runs at document_start.
        self.content_scripts_started = !self
            .content_scripts
            .iter()
            .any(|injection| injection.run_at == ::extensions::RunAt::DocumentStart);
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — CSS is installed before any script runs, in the user origin.
    fn inject_content_script_styles(&mut self) {
        if self.content_style.is_empty() {
            return;
        }
        self.rebuild_injected_styles(::extensions::StyleOrigin::User);
    }

    // https://developer.chrome.com/docs/extensions/reference/api/scripting#method-insertCSS
    pub(crate) fn insert_content_css(
        &mut self,
        id: u64,
        css: &str,
        origin: ::extensions::StyleOrigin,
    ) {
        self.injected_style
            .retain(|(existing, _, _)| *existing != id);
        self.injected_style.push((id, origin, css.to_owned()));
        self.rebuild_injected_styles(origin);
    }

    // https://developer.chrome.com/docs/extensions/reference/api/scripting#method-removeCSS
    pub(crate) fn remove_content_css(&mut self, id: u64) {
        let Some(index) = self
            .injected_style
            .iter()
            .position(|(existing, _, _)| *existing == id)
        else {
            return;
        };
        let (_, origin, _) = self.injected_style.remove(index);
        self.rebuild_injected_styles(origin);
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — Chrome installs content script CSS as user-origin sheets; this document-level sheet keeps the user origin but attributes no owner.
    fn rebuild_injected_styles(&mut self, origin: ::extensions::StyleOrigin) {
        let css = match origin {
            ::extensions::StyleOrigin::User => self
                .content_style
                .iter()
                .flat_map(|injection| &injection.css)
                .map(String::as_str)
                .chain(
                    self.injected_style
                        .iter()
                        .filter(|(_, sheet_origin, _)| *sheet_origin == origin)
                        .map(|(_, _, css)| css.as_str()),
                )
                .collect::<Vec<_>>()
                .join("\n"),
            ::extensions::StyleOrigin::Author => self
                .injected_style
                .iter()
                .filter(|(_, sheet_origin, _)| *sheet_origin == origin)
                .map(|(_, _, css)| css.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        };
        let style_origin = match origin {
            ::extensions::StyleOrigin::User => servo_style::stylesheets::Origin::User,
            ::extensions::StyleOrigin::Author => servo_style::stylesheets::Origin::Author,
        };
        let world = self.world.borrow();
        let Some(mut parsed) = world.main_document_mut() else {
            return;
        };
        let root = parsed.base().root_node().id;
        // https://developer.chrome.com/docs/extensions/reference/api/scripting#method-insertCSS — an author sheet belongs after the document's own sheets, so it is owned by the document element.
        let owner = match origin {
            ::extensions::StyleOrigin::User => Some(root),
            ::extensions::StyleOrigin::Author => {
                crate::dom::namespaces::document_element_of(parsed.doc(), root)
            }
        };
        let Some(owner) = owner else {
            return;
        };
        let sheet = parsed.document.base.make_stylesheet(&css, style_origin);
        parsed.base_mut().add_stylesheet_for_node(sheet, owner);
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — Chrome injects document_start when the parser creates the document element, before any page script.
    fn run_document_start_content_scripts(&mut self) -> bool {
        if self.content_scripts_started {
            return false;
        }
        if !self.document_element_exists() {
            return false;
        }
        self.run_content_scripts(::extensions::RunAt::DocumentStart);
        true
    }

    fn document_element_exists(&self) -> bool {
        let world = self.world.borrow();
        let Some(parsed) = world.main_document() else {
            return false;
        };
        let root = parsed.base().root_node().id;
        crate::dom::namespaces::document_element_of(parsed.doc(), root).is_some()
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time
    fn run_content_scripts(&mut self, run_at: ::extensions::RunAt) {
        if run_at == ::extensions::RunAt::DocumentStart {
            self.content_scripts_started = true;
        }
        let scripts: Vec<::extensions::ContentScriptInjection> = self
            .content_scripts
            .iter()
            .filter(|injection| injection.run_at == run_at)
            .cloned()
            .collect();
        if scripts.is_empty() {
            return;
        }
        self.content_scripts
            .retain(|injection| injection.run_at != run_at);
        for injection in scripts {
            if injection.world == ::extensions::World::Main {
                if !self.ensure_js_ok() {
                    return;
                }
                for source in &injection.js {
                    if self.js.get().is_none_or(|js| js.eval(source).is_err()) {
                        self.record_event(RendererEvent::ScriptFailed);
                    }
                }
                self.adopt_js_work();
                continue;
            }
            if !self.ensure_js_ok() {
                return;
            }
            let (world, default) = match injection.world {
                ::extensions::World::Isolated => (injection.name.clone(), true),
                ::extensions::World::UserScript => (
                    ::extensions::user_script_world_name(
                        &injection.name,
                        injection.world_id.as_deref(),
                    ),
                    false,
                ),
                ::extensions::World::Main => unreachable!("the page world ran above"),
            };
            let Ok(realm) = self.ensure_extension_world(injection.extension, &world, default)
            else {
                self.record_event(RendererEvent::ScriptFailed);
                continue;
            };
            for source in &injection.js {
                let failed = self
                    .isolated_js
                    .get(&realm)
                    .is_none_or(|(_, js)| js.eval(source).is_err());
                if failed {
                    self.record_event(RendererEvent::ScriptFailed);
                }
            }
            self.adopt_js_work();
        }
    }

    pub(crate) fn execute_script_deadline(
        &mut self,
        source: crate::ScriptSource<&str>,
        deadline: Option<WallClock>,
    ) -> Result<ScriptValue, TabError> {
        self.ensure_js()?;
        match source {
            crate::ScriptSource::Isolated { world: name, .. } => {
                self.ensure_isolated(name)?;
                let Some(isolated_realm) = self.isolated_realm(name) else {
                    return Err(TabError::Script(ScriptFailure::HostMissing));
                };
                let out = isolated_realm
                    .eval_value_deadline(source, deadline)
                    .map_err(TabError::from);
                self.adopt_js_work();
                return out;
            }
            crate::ScriptSource::ExtensionIsolated {
                extension,
                world: name,
                ..
            } => {
                let realm = self.ensure_extension_world(extension, name, true)?;
                let Some((_, isolated_realm)) = self.isolated_js.get(&realm) else {
                    return Err(TabError::Script(ScriptFailure::HostMissing));
                };
                let out = isolated_realm
                    .eval_value_deadline(source, deadline)
                    .map_err(TabError::from);
                self.adopt_js_work();
                return out;
            }
            crate::ScriptSource::ExtensionUserScript {
                extension,
                world: name,
                ..
            } => {
                let realm = self.ensure_extension_world(extension, name, false)?;
                let Some((_, isolated_realm)) = self.isolated_js.get(&realm) else {
                    return Err(TabError::Script(ScriptFailure::HostMissing));
                };
                let out = isolated_realm
                    .eval_value_deadline(source, deadline)
                    .map_err(TabError::from);
                self.adopt_js_work();
                return out;
            }
            crate::ScriptSource::Page(_)
            | crate::ScriptSource::DriverEval(_)
            | crate::ScriptSource::BrowserStrict(_) => {}
        }
        let Some(js) = self.js.get() else {
            return Err(TabError::Script(ScriptFailure::HostMissing));
        };
        let out = js
            .eval_value_deadline(source, deadline)
            .map_err(TabError::from);
        self.adopt_js_work();
        out
    }

    pub(crate) fn take_events(&mut self) -> Result<Vec<(u64, RendererEvent)>, EventOverflow> {
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#save-persisted-state — a scroll no rendering step has seen yet reaches the entry before the browser handles its next command.
        if self.scroll_events_pending() {
            self.report_scroll();
        }
        let dropped = std::mem::take(&mut self.events_dropped);
        if dropped > 0 {
            self.events.clear();
            return Err(EventOverflow { dropped });
        }
        Ok(std::mem::take(&mut self.events).into_iter().collect())
    }

    pub(crate) fn mount(&mut self, mount: &Mount) {
        // https://w3c.github.io/hr-time/#dfn-time-origin
        self.begin_navigation();
        self.set_history_state(mount.head.history.restore.state.clone());
        // https://html.spec.whatwg.org/multipage/document-lifecycle.html#initialise-the-document-object
        self.set_document_referrer(mount.head.referrer.clone());
        self.install_tab_state(&mount.tab);
        self.install_response(&mount.head, &mount.body, None);
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-name
    // https://html.spec.whatwg.org/multipage/browsers.html#popup-sandboxing-flag-set
    pub(crate) fn install_tab_state(&mut self, tab: &crate::protocol::TabState) {
        debug_assert_eq!(
            self.frame,
            FrameId::MAIN,
            "a tab's browsing-context state belongs to its top-level document"
        );
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
        self.name_resolved = true;
        let frame = self.frame;
        {
            let world = self.world.borrow();
            let shared = world.shared();
            let mut shared = shared.lock();
            shared.tree.set_name(
                frame,
                tab.name
                    .as_ref()
                    .map_or_else(String::new, |name| name.as_str().to_owned()),
            );
            shared
                .tree
                .set_main_auxiliary_with_opener(tab.auxiliary_with_opener);
            shared.tree.set_popup_sandbox(frame, tab.popup_sandbox);
            // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-csp-is-bypassed
            shared.tree.set_bypass_csp(frame, tab.emulation.bypass_csp);
        }
        self.world.borrow_mut().install_sandbox(tab.popup_sandbox);
        {
            let world = self.world.borrow();
            let mut window = world.win_mut();
            window.own_window = tab.id;
            window.script_created = tab.script_created;
        }
        self.world.borrow().runtime.tab.set(tab.id);
        if let Some(window_id) = tab.id {
            self.world
                .borrow()
                .runtime
                .registry
                .borrow_mut()
                .insert_window(window_id, &self.world);
        }
        self.set_creator_secure_context(tab.secure_context);
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#creating-a-new-auxiliary-browsing-context
    pub(crate) fn install_local_popup(
        &mut self,
        opener_world: &Rc<RefCell<World>>,
        tab: &crate::protocol::TabState,
        opener: crate::protocol::OpenerPolicy,
    ) {
        let (opener_url, opener_cookie_url, opener_origin, opener_domain, opener_policy, viewport) = {
            let world = opener_world.borrow();
            let doc = world.doc();
            (
                doc.document_url.clone(),
                world.cookie_url(),
                doc.origin.clone(),
                Rc::clone(&doc.domain),
                doc.policy.clone(),
                world.win().viewport.get(),
            )
        };
        self.set_viewport_without_relayout(viewport);
        self.world.borrow().doc_mut().policy = opener_policy;
        self.install_tab_state(tab);
        // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-csp-is-bypassed
        if self.csp_bypassed() {
            self.world.borrow().doc_mut().policy.bypass_csp();
        }
        let origin = if tab.popup_sandbox.origin_is_opaque() {
            url::Origin::new_opaque()
        } else {
            opener_origin
        };
        self.load_about_blank(
            Some(&opener_url),
            &opener_cookie_url,
            Some(InheritedOrigin {
                origin,
                domain: opener_domain,
            }),
        );
        if opener == crate::protocol::OpenerPolicy::NoReferrer {
            self.set_document_referrer(None);
        }
        self.keep_window_for_next_document();
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream
    fn streams_html(&self) -> bool {
        self.response
            .content_type
            .as_deref()
            .and_then(crate::sniff::extract_mime_type)
            .is_some_and(|mime| mime.essence() == "text/html")
            // https://mimesniff.spec.whatwg.org/#xml-mime-type
            && self
                .response
                .content_type
                .as_deref()
                .and_then(crate::xml::navigated_content_type)
                .is_none()
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#creating-and-inserting-nodes
    fn start_streaming_parser(&mut self) {
        let config = self.layout_config();
        let documents = Rc::clone(&self.world.borrow().runtime.documents);
        let mut parsed = documents.borrow_mut().create_empty_html(config);
        if let Some(header) = self.response.content_type.as_deref() {
            parsed.content_type = crate::xml::document_content_type(header);
        }
        let window = std::mem::replace(&mut self.initial_blank.window, WindowObject::New);
        let document = self.world.borrow_mut().replace_document(parsed, window);
        self.register_document(document);
        self.apply_viewport();
        self.install_policy();
        self::parser::start(&self.world, document);
        self.world.borrow().doc_mut().parser_active = true;
        self.stream_guard = Some(self.load_delay.guard());
        // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — CSS lands before document_start scripts.
        self.inject_content_script_styles();
        self.register_service_worker_client();
        if !self.enter_reused_window() && !self.builds_realm_on_demand() {
            self.ensure_js_ok();
        }
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream
    fn start_buffered_parser(&mut self) {
        self.active_parse = Some(ActiveParse {
            buffer: String::new(),
            delay: self.load_delay.guard(),
        });
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#encoding-sniffing-algorithm — a same-origin container document lends its encoding unless it is UTF-16; the implementation-defined default is windows-1252.
    fn default_encoding(&self) -> &'static encoding_rs::Encoding {
        let world = self.world.borrow();
        let parent = self.shared.lock().tree.parent(self.frame);
        parent
            .and_then(|parent| world.frame_world(parent))
            .and_then(|container| {
                let container = container.borrow();
                let same_origin = container.doc().origin == world.doc().origin;
                container
                    .main_document()
                    .map(|parsed| parsed.base().character_set())
                    .filter(|encoding| {
                        same_origin
                            && *encoding != encoding_rs::UTF_16BE
                            && *encoding != encoding_rs::UTF_16LE
                    })
            })
            .unwrap_or(encoding_rs::WINDOWS_1252)
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-csp-is-bypassed
    fn csp_bypassed(&self) -> bool {
        self.shared.lock().tree.bypass_csp(self.frame)
    }

    pub(crate) fn install_head(&mut self, head: &ResponseHead, origin: Option<url::Origin>) {
        let bypassed;
        let head = if head.has_csp() && self.csp_bypassed() {
            let mut stripped = head.clone();
            stripped.bypass_csp();
            bypassed = stripped;
            &bypassed
        } else {
            head
        };
        // https://w3c.github.io/hr-time/#dfn-time-origin
        let time_origin = self
            .nav_start
            .take()
            .unwrap_or_else(|| self.world.borrow().runtime.clock.monotonic());
        self.world.borrow_mut().set_time_origin(time_origin);
        let policy = head.source.policy();
        // https://w3c.github.io/webappsec-csp/#sandbox
        if !policy.sandbox.is_empty() {
            let world = self.world.borrow();
            let mut doc = world.doc_mut();
            doc.sandbox = doc.sandbox.union(policy.sandbox);
        }
        self.install_response_url(head, origin);
        self.reset_js_realm();
        // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — the injections are fixed at document commit.
        self.load_content_scripts(&head.url);
        // https://w3c.github.io/webappsec-csp/#create-violation-for-global
        self.csp.http_status = head.source.status();
        self.set_reporting_endpoints(head.source.reporting_endpoints());
        if let Some(viewport) = head.viewport {
            self.viewport = viewport;
        }
        {
            let world = self.world.borrow();
            let mut doc = world.doc_mut();
            doc.base_url = None;
            doc.inherited_cookie_url = None;
        }
        self.response.reset_for_parse();
        let top_level = {
            let shared = self.shared.lock();
            shared.tree.top_level(self.frame) == self.frame
        };
        self.response.stage_head(head, top_level);
        self.restore(&head.history.restore);
        // https://fetch.spec.whatwg.org/#concept-header-extract-mime-type
        self.decoder = Some(dial::ResponseDecoder::new(
            head.content_type
                .as_deref()
                .and_then(crate::sniff::extract_mime_type),
            self.default_encoding(),
        ));
        self.parser_eof = false;
        if self.streams_html() {
            self.start_streaming_parser();
        } else {
            self.start_buffered_parser();
        }
        // https://html.spec.whatwg.org/multipage/document-lifecycle.html#creating-and-initializing-a-document-object
        if let Some(refresh) = head.source.refresh() {
            self.start_declarative_refresh(refresh);
        }
    }

    // https://w3c.github.io/FileAPI/#blob-url-entry
    // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-origin
    fn install_response_url(&mut self, head: &ResponseHead, origin: Option<url::Origin>) {
        self.initial_blank.active = false;
        let origin = self.sandboxed_origin(origin);
        self.commit_document_url(head.url.clone(), origin);
    }

    fn install_response(&mut self, head: &ResponseHead, body: &[u8], origin: Option<url::Origin>) {
        self.install_head(head, origin);
        self.write_body(body);
        self.end_body();
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-frameNavigated
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#resetBCName
    pub(crate) fn record_navigated(
        &mut self,
        url: &Url,
        request: crate::protocol::DocumentRequest,
    ) {
        let outgoing_name = {
            let shared = self.shared.lock();
            crate::protocol::ContextName::parse(shared.tree.name(self.frame))
        };
        self.record_event(RendererEvent::Browser(BrowserEvent::Navigated {
            url: url.to_string(),
            outgoing_name,
            request,
        }));
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation
        self.shared.lock().history.commit(self.frame);
    }

    pub(crate) fn install_frame_response(
        &mut self,
        head: &ResponseHead,
        body: &[u8],
        origin: Option<url::Origin>,
    ) {
        self.install_response(head, body, origin);
        self.ensure_top_level_realm();
    }

    // https://html.spec.whatwg.org/multipage/window-object.html#the-window-object
    fn ensure_top_level_realm(&mut self) {
        if self.js.get().is_none() && self.shared.lock().tree.parent(self.frame).is_none() {
            self.ensure_js_ok();
        }
    }

    // https://w3c.github.io/reporting/#header
    fn set_reporting_endpoints(&mut self, endpoints: Option<&str>) {
        self.csp.set_reporting_endpoints(endpoints);
    }

    fn set_character_set(&mut self, encoding: &'static encoding_rs::Encoding) {
        self.response.character_set = encoding;
        let world = self.world.borrow();
        if let Some(mut parsed) = world.main_document_mut() {
            parsed.base_mut().set_character_set(encoding);
        }
    }

    pub(crate) fn write_body(&mut self, bytes: &[u8]) {
        self.response.push_sniff_bytes(bytes);
        let Some(decoder) = self.decoder.as_mut() else {
            return;
        };
        let text = decoder.push(bytes);
        if let Some(encoding) = decoder.encoding() {
            self.set_character_set(encoding);
        }
        self.write_text(&text);
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream
    fn streaming_document(&self) -> Option<u32> {
        let document = self.world.borrow().main_document_id()?;
        self::parser::has_parser(&self.world, document).then_some(document)
    }

    pub(crate) fn write_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if let Some(document) = self.streaming_document() {
            // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#script-created-parser — a `document.open()` aborted the network parse; its remaining bytes are dead.
            if self::parser::network_open(&self.world, document) {
                self.push_network_text(document, text);
            }
        } else if let Some(parse) = self.active_parse.as_mut() {
            parse.buffer.push_str(text);
        }
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — while document_start scripts wait for the document element the parser reads the input in pieces, so it cannot build the rest of the document before them.
    fn push_network_text(&mut self, document: u32, text: &str) {
        let mut rest = text;
        // https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream — a start tag ends at its own `>`, so feeding the input up to each `>` lets the parser stop exactly when the tree builder inserted the document element.
        while !self.content_scripts_started && !rest.is_empty() {
            let (piece, tail) = match rest.find('>') {
                Some(end) => rest.split_at(end + 1),
                None => (rest, ""),
            };
            self::parser::push_network(&self.world, document, piece);
            self.drive_streaming_parser(document);
            rest = tail;
        }
        if !rest.is_empty() {
            self::parser::push_network(&self.world, document, rest);
            self.drive_streaming_parser(document);
        }
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream
    fn drive_parser_in_turn(&self, document: u32, drive: ParserDrive) -> self::parser::Drive {
        let world = &self.world;
        let stops = self::parser::ParserStops {
            document_element: !self.content_scripts_started,
            script: self.js.get().is_none(),
        };
        let calling_script = if crate::js::is_execution_context_stack_empty() {
            self::parser::CallingScript::None
        } else {
            self::parser::CallingScript::Running
        };
        let run = || match drive {
            ParserDrive::Continue => self::parser::drive(world, document, stops, calling_script),
            ParserDrive::FinishInput => {
                self::parser::close_input(world, document, stops, calling_script)
            }
        };
        match self.js.get() {
            Some(js) => js.with_parser_turn(run),
            None => run(),
        }
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream
    fn drive_parser(&mut self, document: u32, drive: ParserDrive) {
        loop {
            let outcome = self.drive_parser_in_turn(document, drive);
            if outcome == self::parser::Drive::DocumentElement
                && self.run_document_start_content_scripts()
            {
                continue;
            }
            if outcome == self::parser::Drive::Script {
                if self.ensure_js_ok() {
                    continue;
                }
                return;
            }
            if outcome == self::parser::Drive::Finished {
                // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — the input can end without the parser reporting the document element, and document_start still runs before document_end.
                self.run_document_start_content_scripts();
            }
            self.adopt_js_work();
            self.deliver_mutations();
            if outcome == self::parser::Drive::Finished {
                self.finish_streaming_document(document);
            } else if self
                .world
                .borrow()
                .doc()
                .state
                .pending_blocking_script
                .is_some()
                && self::parser::network_open(&self.world, document)
            {
                self.preload_pending_stylesheets(document);
            }
            return;
        }
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream
    fn drive_streaming_parser(&mut self, document: u32) {
        self.drive_parser(document, ParserDrive::Continue);
    }

    fn finish_input(&mut self) {
        self.parser_eof = true;
        if let Some(document) = self.streaming_document() {
            if self::parser::network_open(&self.world, document) {
                self.drive_parser(document, ParserDrive::FinishInput);
            }
        } else {
            self.finish_parse();
        }
    }

    pub(crate) fn end_body(&mut self) {
        if let Some(decoder) = self.decoder.take() {
            let (text, encoding) = decoder.finish();
            self.set_character_set(encoding);
            self.write_text(&text);
        }
        self.finish_input();
    }

    pub(crate) fn abort_body(&mut self) {
        self.decoder = None;
        self.finish_input();
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#stop-document-loading
    pub(crate) fn stop_loading(&mut self) {
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#abort-a-document
        self.dials.abort_document();
        self.cancel_document_body();
        if let Some(document) = self.streaming_document() {
            self::parser::abort(&self.world, document);
            // https://html.spec.whatwg.org/multipage/parsing.html#abort-a-parser
            self.set_ready_state(ReadyState::Interactive);
            self.world.borrow().doc_mut().parser_active = false;
        }
        self.stylesheet_blocked_external = None;
        self.stylesheet_blocked_inline = None;
        self.deferred_modules.clear();
        self.pending_module_evals.clear();
        self.module_fetches = ModuleFetches::default();
        self.running_scripts = 0;
        self.parser_end_waiting = false;
        self.stream_guard = None;
        self.loading_stopped = true;
        // https://html.spec.whatwg.org/multipage/document-lifecycle.html#completely-finish-loading — Chromium counts a stopped document as loaded.
        self.world.borrow().doc_mut().finish_loading();
        // https://html.spec.whatwg.org/multipage/dom.html#current-document-readiness — Chromium completes the document and skips the load event when loading is stopped.
        self.set_ready_state(ReadyState::Complete);
        self.attempt_scroll_restore(crate::scroll_position::RestoreAttempt::Final);
        self.record_event(RendererEvent::Browser(BrowserEvent::LoadStopped));
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
    pub(crate) fn fire_beforeunload(&mut self) -> bool {
        self.world.borrow().doc_mut().state.unload_counter += 1;
        let canceled = self.fire_js_bool(crate::js::JsRealm::fire_beforeunload);
        self.world.borrow().doc_mut().state.unload_counter -= 1;
        let world = self.world.borrow();
        canceled
            && world.user_activation_sticky()
            && !world
                .doc()
                .sandbox
                .contains(crate::protocol::SandboxFlag::Modals)
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#unload
    pub(crate) fn fire_unload(&mut self) {
        {
            let world = self.world.borrow();
            let mut doc = world.doc_mut();
            doc.state.unload_counter += 1;
            doc.state.ignore_opens_during_unload += 1;
        }
        self.fire_js(crate::js::JsRealm::fire_unload);
        {
            let world = self.world.borrow();
            let mut doc = world.doc_mut();
            doc.state.unload_counter = doc.state.unload_counter.saturating_sub(1);
            doc.state.ignore_opens_during_unload =
                doc.state.ignore_opens_during_unload.saturating_sub(1);
        }
        self.flush_keepalive_fetches();
    }

    // https://html.spec.whatwg.org/multipage/input.html#common-input-element-apis:show-the-picker,-if-applicable
    pub(crate) fn cancel_file_picker(&self, picker: u64) {
        let Some(node) = self.world.borrow().file_picker_node(picker) else {
            return;
        };
        self.world.borrow_mut().queue_file_picker_cancel(node);
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#javascript-protocol
    pub(crate) fn load_html(&mut self, input: &str, content_scripts: ContentScriptSource) {
        // https://w3c.github.io/hr-time/#dfn-time-origin
        self.reset_time_origin();
        self.reset_js_realm();
        if content_scripts == ContentScriptSource::Match {
            // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — the browser matches the new document's URL.
            self.load_content_scripts(&self.url.clone());
        }
        self.response.reset_for_parse();
        self.start_buffered_parser();
        if let Some(parse) = self.active_parse.as_mut() {
            parse.buffer.push_str(input);
        }
        self.parser_eof = true;
        self.finish_parse();
    }

    fn register_document(&self, document: u32) {
        let registry = self.world.borrow().registry();
        registry.borrow_mut().insert_document(document, &self.world);
    }

    fn fire_js(
        &mut self,
        operation: impl FnOnce(&crate::js::JsRealm) -> Result<(), crate::js::JsError>,
    ) {
        let failed = self.js.get().is_some_and(|js| operation(js).is_err());
        if failed {
            self.record_event(RendererEvent::ScriptFailed);
        }
    }

    // https://drafts.csswg.org/resize-observer-1/#broadcast-resize-notifications-h — reports whether the operation delivered anything, so the caller can run another round.
    fn fire_js_bool(
        &mut self,
        operation: impl FnOnce(&crate::js::JsRealm) -> Result<bool, crate::js::JsError>,
    ) -> bool {
        match self.js.get().map(operation) {
            Some(Ok(delivered)) => delivered,
            Some(Err(_)) => {
                self.record_event(RendererEvent::ScriptFailed);
                false
            }
            None => false,
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld
    fn fire_realm(
        &mut self,
        realm: crate::task_queue::RealmId,
        operation: impl FnOnce(&crate::js::JsRealm) -> Result<(), crate::js::JsError>,
    ) {
        let main_realm = self.world.borrow().realm_id();
        let failed = if main_realm == realm {
            self.js.get().is_some_and(|js| operation(js).is_err())
        } else {
            self.isolated_js
                .get(&realm)
                .is_some_and(|(_, js)| operation(js).is_err())
        };
        if failed {
            self.record_event(RendererEvent::ScriptFailed);
        }
    }

    pub(crate) fn ensure_js_ok(&mut self) -> bool {
        if self.ensure_js().is_err() {
            self.record_event(RendererEvent::ScriptFailed);
            return false;
        }
        true
    }

    fn ensure_js(&mut self) -> Result<(), TabError> {
        if self.js.get().is_none() {
            World::realm(&self.world).map_err(TabError::from)?;
            if self.decoder.is_some() && self.active_parse.is_some() {
                self.init_scripts_deferred = true;
            } else {
                self.run_init_scripts();
            }
        }
        Ok(())
    }

    fn run_init_scripts(&mut self) {
        let _turn = self.js.get().map(crate::js::JsRealm::enter_turn);
        let scripts: Vec<std::sync::Arc<crate::ScriptSource>> = self
            .world
            .borrow()
            .win()
            .init_scripts
            .borrow()
            .iter()
            .map(|(_, source)| std::sync::Arc::clone(source))
            .collect();
        for source in scripts {
            if self.js.get().is_none() {
                return;
            }
            if !self.eval_init_script(&source) {
                self.record_event(RendererEvent::ScriptFailed);
            }
        }
        // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — document_start runs after preload scripts, before any page script.
        self.run_document_start_content_scripts();
    }

    // https://w3c.github.io/webdriver-bidi/#run-webdriver-bidi-preload-scripts — a preload runs with browser privileges or in a named sandbox.
    fn eval_init_script(&mut self, source: &crate::ScriptSource) -> bool {
        match source {
            crate::ScriptSource::Page(source) => {
                self.js.get().is_some_and(|js| js.eval(source).is_ok())
            }
            source => self.execute_script_deadline(source.as_ref(), None).is_ok(),
        }
    }

    pub(crate) fn run_init_script(&mut self, source: &crate::ScriptSource) {
        if !self.ensure_js_ok() {
            return;
        }
        if !self.eval_init_script(source) {
            self.record_event(RendererEvent::ScriptFailed);
        }
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding
    pub(crate) fn run_binding(&mut self, name: &str) {
        if !self.ensure_js_ok() {
            return;
        }
        let failed = match self.js.get() {
            Some(js) => js.add_binding(name).is_err(),
            None => true,
        };
        if failed {
            self.record_event(RendererEvent::ScriptFailed);
        }
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps
    fn document_opened(&mut self, document: u32) {
        if self.world.borrow().main_document_id() != Some(document) {
            return;
        }
        self.cancel_document_body();
        self.load_fired = false;
        self.load_undelayed = false;
        self.dom_content_loaded_fired = false;
        self.pending_document_end = false;
        self.loading_stopped = false;
        self.parser_end_waiting = false;
        self.load_delay = LoadDelay::default();
        self.stream_guard = Some(self.load_delay.guard());
        self.frame_loads = FrameLoads::default();
        if let Some(id) = self.refresh.reset() {
            self.timers.remove(id);
        }
        self.events.retain(|(_, event)| {
            !matches!(
                event,
                RendererEvent::Browser(
                    BrowserEvent::Load { .. } | BrowserEvent::DomContentLoaded { .. }
                )
            )
        });
        // https://chromedevtools.github.io/devtools-protocol/tot/Page/#event-documentOpened
        self.record_event(RendererEvent::Browser(BrowserEvent::DocumentOpened));
    }

    fn close_js_realms(&mut self) {
        self.close_isolated_realms();
        self.js = Rc::new(OnceCell::new());
        self.world.borrow_mut().set_realm_slot(&self.js);
    }

    fn close_isolated_realms(&mut self) {
        self.isolated_js.clear();
        self.isolated_names.clear();
        self.extension_worlds.clear();
        self.content_scripts.clear();
        self.content_style.clear();
        self.content_scripts_requested = false;
        self.content_scripts_started = true;
    }

    // https://html.spec.whatwg.org/multipage/links.html#link-type-modulepreload
    fn reset_modulepreloads(&mut self) {
        self.modulepreload_links.clear();
        self.modulepreload_candidates.clear();
        self.modulepreload_pending_roots.clear();
        self.modulepreload_generation = 0;
        self.modulepreload_mutation_generation = 0;
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#initialise-the-document-object
    fn next_window_object(&mut self) -> WindowObject {
        let world = self.world.borrow();
        let doc = world.doc();
        let reused = self.initial_blank.origin.take().is_some_and(|blank| {
            blank.origin == doc.origin && *blank.domain.borrow() == *doc.domain.borrow()
        });
        if reused {
            WindowObject::Reused
        } else {
            WindowObject::New
        }
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#abort-a-document
    fn end_network_activity(&mut self) {
        let old = std::mem::replace(
            &mut self.dials,
            DialLedger::new(Arc::clone(&self.stop), Arc::clone(&self.wake)),
        );
        old.terminate();
        self.cancel_bodies();
        // https://websockets.spec.whatwg.org/#close-the-websocket
        for id in std::mem::take(&mut self.websockets) {
            self.services.websocket_cancel(id);
        }
    }

    fn reset_js_realm(&mut self) {
        // https://html.spec.whatwg.org/multipage/webappapis.html#concept-task-runnable
        for task in self.tasks.take_all() {
            match task {
                Task::WindowMessage(message) => {
                    self.shared.lock().forget_endpoints(&message.message.ports);
                }
                Task::PortMessage { message, .. } => {
                    self.shared.lock().forget_endpoints(&message.ports);
                }
                _ => {}
            }
        }
        self.shared.lock().begin_document(self.frame);
        // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-evaluate — a result computed before the navigation is the reply the client is owed; only an unfinished evaluation is destroyed.
        self.world
            .borrow()
            .win()
            .evaluation_replies
            .borrow_mut()
            .retain(|_, slot| matches!(slot, crate::js::world::EvaluationSlot::Complete(_)));
        self.end_network_activity();
        self.forget_restored();
        self.load_delay = LoadDelay::default();
        self.events.retain(|(_, event)| {
            !matches!(
                event,
                RendererEvent::Browser(
                    BrowserEvent::Load { .. } | BrowserEvent::DomContentLoaded { .. }
                )
            )
        });
        // https://html.spec.whatwg.org/multipage/web-messaging.html#disentangle
        {
            let mut shared = self.shared.lock();
            shared.close_target_ports(self.frame.into());
            let history = shared.history.nested_history_on_unload(self.frame);
            shared.detach_child_frames(self.frame, history);
        }
        // https://drafts.csswg.org/cssom-view/#run-the-resize-steps — a resize of the previous document is not a change of the new one
        self.viewport_changes.resize_pending = false;
        self.load_fired = false;
        self.load_undelayed = false;
        self.dom_content_loaded_fired = false;
        self.pending_document_end = false;
        self.loading_stopped = false;
        if let Some(id) = self.refresh.reset() {
            self.timers.remove(id);
        }
        self.frame_loads = FrameLoads::default();
        self.resource_requests.clear();
        self.subresource_bytes.clear();
        self.preloaded_stylesheets.clear();
        self.failed_preloads.clear();
        self.in_flight_preloads.clear();
        self.style_policies.clear();
        self.deferred_image_events.clear();
        self.csp.clear_pending_events();
        self.image_load_delays.clear();
        self.connected_images.clear();
        self.reset_modulepreloads();
        if let Some(mut parsed) = self.world.borrow().main_document_mut() {
            parsed.document.invalidate_tree_tracking();
        }
        self.timers.retain(|_, handle| handle.is_none());
        self.js_timers.clear();
        self.toggles.clear();
        self.initial_blank.window = self.next_window_object();
        match self.initial_blank.window {
            WindowObject::New => self.close_js_realms(),
            WindowObject::Reused => self.close_isolated_realms(),
        }
        self.init_scripts_deferred = false;
        self.active_parse = None;
        self.stream_guard = None;
        self.parser_eof = true;
        {
            let world = self.world.borrow();
            let mut doc = world.doc_mut();
            doc.parser_active = false;
            doc.state.current_script = None;
            doc.state.html_parsers.clear();
            doc.state.pending_parser_script = None;
            doc.state.pending_blocking_script = None;
            doc.state.deferred_parser_scripts.clear();
            doc.state.in_order_scripts.clear();
            doc.state.classic_script_results.clear();
            doc.state.parser_end_pending.clear();
            doc.import_map.clear();
        }
        self.world.borrow().clear_outbox();
        self.stylesheet_blocked_external = None;
        self.stylesheet_blocked_inline = None;
        self.deferred_modules.clear();
        self.pending_module_evals.clear();
        self.module_fetches = ModuleFetches::default();
        self.running_scripts = 0;
        self.parser_end_waiting = false;
    }

    fn eval_classic(
        &mut self,
        source: &str,
        element: Option<crate::dom::tree::NodeId>,
        base_line: u32,
        filename: &str,
    ) {
        let inline = element.is_some_and(|element| {
            matches!(
                crate::js::script_at(&self.world.borrow(), element),
                Some(crate::js::Script::Classic(
                    crate::js::ScriptElementSource::Inline { .. }
                ))
            )
        });
        // https://html.spec.whatwg.org/multipage/webappapis.html#script-fetch-options
        let eval_name = match element {
            Some(element) if inline => crate::js::stack_trace::inline_script_name(
                &self.world.borrow(),
                filename,
                element,
                base_line,
            ),
            _ => filename.to_owned(),
        };
        if let Some(element) = element {
            let options = self
                .world
                .borrow()
                .script_fetch_options(Some(element), &eval_name);
            self.world
                .borrow()
                .doc_mut()
                .state
                .classic_script_options
                .insert(eval_name.clone(), options);
        }
        // https://html.spec.whatwg.org/multipage/webappapis.html#run-a-classic-script
        let previous = self.world.borrow().doc().state.current_script;
        {
            let world = self.world.borrow();
            let mut doc = world.doc_mut();
            doc.state.current_script = element;
            doc.state.script_nesting_level += 1;
        }
        if !self.ensure_js_ok() {
            let world = self.world.borrow();
            let mut doc = world.doc_mut();
            doc.state.script_nesting_level = doc.state.script_nesting_level.saturating_sub(1);
            return;
        }
        self.fire_js(|js| js.eval_classic_script(source, base_line, &eval_name, filename));
        {
            let world = self.world.borrow();
            let mut doc = world.doc_mut();
            doc.state.script_nesting_level = doc.state.script_nesting_level.saturating_sub(1);
            // https://html.spec.whatwg.org/multipage/webappapis.html#clean-up-after-running-a-script
            doc.state.throw_on_dynamic_markup_insertion = 0;
            doc.state.current_script = previous;
        }
        self.adopt_js_work();
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#perform-a-microtask-checkpoint
    fn deliver_mutations(&mut self) {
        self.fire_js(crate::js::JsRealm::deliver_mutations);
    }

    fn layout_config(&self) -> layout::DocumentConfig {
        // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#document-base-url
        let base_url = self.base_url();
        // https://html.spec.whatwg.org/multipage/scripting.html#the-noscript-element
        let scripting_enabled = !self.world.borrow().scripting_disabled();
        let mut ua_stylesheets = vec![layout::UserAgentStylesheet::default_sheet()];
        if scripting_enabled {
            ua_stylesheets.push(layout::UserAgentStylesheet::parse(NOSCRIPT_HIDDEN_CSS));
        }
        layout::DocumentConfig {
            ua_stylesheets,
            scripting_enabled,
            // https://html.spec.whatwg.org/multipage/document-lifecycle.html#initialise-the-document-object
            allow_declarative_shadow_roots: true,
            resource_loading_enabled: true,
            base_url: Some(crate::render::layout_base_url(&base_url)),
            font_ctx: Some(self.shared_font_ctx()),
            ..layout::DocumentConfig::default()
        }
    }

    fn shared_font_ctx(&self) -> parley::FontContext {
        self.world.borrow().runtime.font_ctx.clone()
    }

    // https://html.spec.whatwg.org/multipage/window-object.html#the-window-object
    fn skip_nested_html_realm(&self, parsed: crate::documents::ParsedRef<'_>) -> bool {
        !parsed.xml_document && !html_needs_realm(parsed) && self.builds_realm_on_demand()
    }

    // https://html.spec.whatwg.org/multipage/window-object.html#the-window-object — the browser reads the realm of a top-level document, so only a child frame waits for its first use.
    fn builds_realm_on_demand(&self) -> bool {
        if !self.world.borrow().win().init_scripts.borrow().is_empty() {
            return false;
        }
        // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — a content script needs a realm in every frame it matches.
        if self
            .content_scripts
            .iter()
            .any(|injection| !injection.js.is_empty())
        {
            return false;
        }
        self.shared.lock().tree.parent(self.frame).is_some()
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-client-concept — only a document of a fetched URL can match a registration.
    fn register_service_worker_client(&self) {
        let fetched = {
            let world = self.world.borrow();
            world.is_secure_context()
                && matches!(world.doc().document_url.scheme(), "http" | "https")
        };
        if fetched {
            World::service_worker_client(&self.world);
        }
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#initialise-the-document-object — init scripts run once per document, also when the window stays.
    fn enter_reused_window(&mut self) -> bool {
        let Some(js) = self.js.get() else {
            return false;
        };
        if js.replace_navigation_timing_entry().is_err() {
            self.record_event(RendererEvent::ScriptFailed);
        }
        self.init_scripts_deferred = true;
        self.bind_realm_document();
        true
    }

    fn install_parsed(&mut self, mut parsed: Parsed) -> bool {
        let window = std::mem::replace(&mut self.initial_blank.window, WindowObject::New);
        if self.js.get().is_none() || window == WindowObject::Reused {
            // https://w3c.github.io/webdriver-bidi/#run-webdriver-bidi-preload-scripts — init scripts take the realm even for an iframe's initial about:blank.
            let has_init_scripts = !self.world.borrow().win().init_scripts.borrow().is_empty();
            let skip_js = {
                let documents = Rc::clone(&self.world.borrow().runtime.documents);
                let mut documents = documents.borrow_mut();
                let view = documents.view_mut(&mut parsed);
                (self.defer_js && !has_init_scripts) || self.skip_nested_html_realm(view.as_ref())
            };
            let document = self.world.borrow_mut().replace_document(parsed, window);
            self.register_document(document);
            self.apply_viewport();
            self.install_policy();
            self.mark_parser_scripts();
            // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — CSS lands before document_start scripts.
            self.inject_content_script_styles();
            self.register_service_worker_client();
            if self.enter_reused_window() {
                return true;
            }
            if skip_js {
                return true;
            }
            if self.ensure_js().is_err() {
                return false;
            }
            if std::mem::take(&mut self.init_scripts_deferred) {
                self.run_init_scripts();
            }
            true
        } else {
            let document = self.world.borrow_mut().set_document(parsed);
            self.register_document(document);
            self.apply_viewport();
            self.bind_realm_document();
            self.install_policy();
            self.mark_parser_scripts();
            true
        }
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#parser-inserted
    fn mark_parser_scripts(&mut self) {
        let scripts: Vec<crate::dom::tree::NodeId> = {
            let world = self.world.borrow();
            let Some(parsed) = world.main_document() else {
                return;
            };
            let base = parsed.base();
            let mut scripts = Vec::new();
            let mut stack = vec![base.root_node().id];
            while let Some(node) = stack.pop() {
                let Some(tree) = base.get_node(node) else {
                    continue;
                };
                stack.extend(tree.children_iter(base.tree()));
                // https://html.spec.whatwg.org/multipage/parsing.html#parser-inserted — a parser-created style sheet link or style element is implicitly potentially render-blocking.
                if crate::dom::tree::is_html_element(base, node, "script")
                    || crate::dom::tree::is_html_element(base, node, "style")
                    || (crate::dom::tree::is_html_element(base, node, "link")
                        && crate::dom::tree::attr(base, node, "rel").is_some_and(|rels| {
                            rels.split_ascii_whitespace()
                                .any(|rel| rel.eq_ignore_ascii_case("stylesheet"))
                        }))
                {
                    scripts.push(node);
                }
            }
            scripts
        };
        let mut world = self.world.borrow_mut();
        for id in scripts {
            world.mark_parser_inserted(id);
        }
    }

    fn install_policy(&mut self) {
        if let Some(policy) = self.response.policy.clone() {
            self.world.borrow().doc_mut().policy = policy;
            return;
        }
        if let Some(policy) = self.response.inherited_policy.take() {
            self.world.borrow().doc_mut().policy = policy;
        }
    }

    fn bind_realm_document(&mut self) {
        if let Some(js) = self.js.get()
            && js.refresh_document().is_err()
        {
            self.record_event(RendererEvent::ScriptFailed);
        }
        if std::mem::take(&mut self.init_scripts_deferred) {
            self.run_init_scripts();
        }
    }

    fn apply_viewport(&mut self) {
        self.viewport_changes.media_environment_changed = true;
        self.world.borrow().win().viewport.set(self.viewport);
        let world = self.world.borrow();
        let Some(mut parsed) = world.main_document_mut() else {
            return;
        };
        let emulation = world.runtime.emulation.borrow();
        parsed
            .document
            .base
            .set_viewport(layout_viewport_for_emulation(self.viewport, &emulation));
    }

    fn restart_images(&mut self) {
        let images: Vec<_> = self.connected_images.iter().copied().collect();
        let world = self.world.borrow();
        let Some(mut parsed) = world.main_document_mut() else {
            return;
        };
        for image in images {
            if crate::dom::tree::is_connected(parsed.base(), image)
                && crate::dom::tree::is_html_element(parsed.base(), image, "img")
            {
                parsed.base_mut().restart_image(image);
            }
        }
    }

    pub(crate) fn set_viewport(&mut self, viewport: Viewport) {
        let scale_changed = self.viewport.device_scale_factor != viewport.device_scale_factor;
        if self.viewport != viewport {
            // https://drafts.csswg.org/cssom-view/#run-the-resize-steps
            self.viewport_changes.resize_pending = true;
        }
        self.viewport = viewport;
        self.apply_viewport();
        if scale_changed {
            self.restart_images();
        }
        self.settle_layout();
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#update-the-visibility-state
    pub(crate) fn report_visibility_change(&mut self) {
        self.fire_js(super::js::JsRealm::report_visibility_change);
    }

    // https://w3c.github.io/webdriver-bidi/#module-emulation
    pub(crate) fn report_emulation_changes(&mut self) {
        self.apply_viewport();
        self.fire_js(super::js::JsRealm::report_emulation_changes);
        self.fire_js(super::js::JsRealm::report_network_state_changes);
        let failed = self
            .isolated_js
            .values()
            .any(|(_, realm)| realm.report_emulation_changes().is_err());
        if failed {
            self.record_event(RendererEvent::ScriptFailed);
        }
    }

    pub(crate) fn set_viewport_without_relayout(&mut self, viewport: Viewport) {
        self.viewport = viewport;
        self.world.borrow().win().viewport.set(viewport);
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-getLayoutMetrics
    pub(crate) fn content_size(&mut self) -> (f32, f32) {
        let side = |length: u32| ::dom::number::f64_to_f32(f64::from(length));
        let mut content = (side(self.viewport.width), side(self.viewport.height));
        self.settle_layout();
        let world = self.world.borrow();
        let Some(mut parsed) = world.main_document_mut() else {
            return content;
        };
        let base = &mut parsed.base_mut();
        // https://drafts.csswg.org/cssom-view/#scrolling-element
        let root = base.root_element();
        content.0 = content
            .0
            .max(root.scroll_width(base.styles(), base.layout()));
        content.1 = content
            .1
            .max(root.scroll_height(base.styles(), base.layout()));
        content
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-end
    fn finish_streaming_document(&mut self, document: u32) {
        let pending = self
            .world
            .borrow()
            .doc()
            .state
            .parser_end_pending
            .contains(&document);
        if !pending || self.world.borrow().main_document_id() != Some(document) {
            return;
        }
        self.response.sniff_content_type();
        let charset = self.response.character_set;
        let content_type = self.response.content_type.clone();
        {
            let world = self.world.borrow();
            let Some(mut parsed) = world.main_document_mut() else {
                return;
            };
            parsed.base_mut().set_character_set(charset);
            if let Some(header) = content_type.as_deref() {
                parsed.content_type = crate::xml::document_content_type(header);
            }
            // https://html.spec.whatwg.org/multipage/parsing.html#the-initial-insertion-mode
            parsed.quirks_mode = match parsed.document.base.quirks_mode() {
                layout::StyleQuirksMode::Quirks => markup5ever::interface::QuirksMode::Quirks,
                layout::StyleQuirksMode::LimitedQuirks => {
                    markup5ever::interface::QuirksMode::LimitedQuirks
                }
                layout::StyleQuirksMode::NoQuirks => markup5ever::interface::QuirksMode::NoQuirks,
            };
            crate::dom::forms::initialize_control_state(&mut parsed.view_mut());
        }
        self.stream_guard = None;
        {
            let world = self.world.borrow();
            let mut doc = world.doc_mut();
            doc.parser_active = false;
            doc.state.parser_end_pending.remove(&document);
        }
        // https://html.spec.whatwg.org/multipage/parsing.html#creating-and-inserting-nodes
        self::parser::drain_inserted(&self.world, document);
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#scroll-to-fragid
        self.update_url_target();
        // https://w3c.github.io/webappsec-csp/#should-block-inline
        // https://html.spec.whatwg.org/multipage/webappapis.html#event-handler-content-attributes
        self.check_parser_handler_attributes();
        self.deliver_mutations();
        self.fire_document_end();
        let _ = self.check_load();
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-end
    fn finish_parse(&mut self) {
        if !self.parser_eof {
            return;
        }
        self.adopt_js_work();
        let Some(ActiveParse { buffer, delay }) = self.active_parse.take() else {
            return;
        };
        drop(delay);
        self.response.sniff_content_type();
        // https://html.spec.whatwg.org/multipage/parsing.html#xml-parser
        // https://mimesniff.spec.whatwg.org/#xml-mime-type
        let config = layout::DocumentConfig {
            character_set: self.response.character_set,
            ..self.layout_config()
        };
        let documents = Rc::clone(&self.world.borrow().runtime.documents);
        let parsed = if let Some(content_type) = self
            .response
            .content_type
            .as_deref()
            .and_then(crate::xml::navigated_content_type)
        {
            let mut parsed =
                documents
                    .borrow_mut()
                    .parse_xml_navigated(&buffer, content_type, config);
            if let Some(header) = self.response.content_type.as_deref() {
                parsed.content_type = crate::xml::document_content_type(header);
            }
            parsed
        } else {
            // https://mimesniff.spec.whatwg.org/#sniffing-a-mime-type
            // https://html.spec.whatwg.org/multipage/rendering.html#the-pre-element
            let plain = self
                .response
                .content_type
                .as_deref()
                .and_then(crate::sniff::extract_mime_type)
                .is_some_and(|mime| mime.essence() == "text/plain");
            let markup = if plain {
                let escaped = buffer
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                format!("<pre>\n{escaped}</pre>")
            } else {
                buffer
            };
            let mut parsed = documents.borrow_mut().parse_html(&markup, config);
            // https://html.spec.whatwg.org/multipage/nav-history-apis.html#concept-document-content-type
            if let Some(header) = self.response.content_type.as_deref() {
                parsed.content_type = crate::xml::document_content_type(header);
            }
            parsed
        };
        if !self.install_parsed(parsed) {
            self.world.borrow().doc_mut().parser_active = false;
            self.record_event(RendererEvent::ScriptFailed);
            return;
        }
        self.deliver_mutations();
        self.resume_scripts();
    }

    // https://w3c.github.io/webappsec-csp/#should-block-inline
    // https://html.spec.whatwg.org/multipage/webappapis.html#event-handler-content-attributes
    fn check_parser_handler_attributes(&mut self) {
        let handlers: Vec<(crate::dom::tree::NodeId, String)> = {
            let world = self.world.borrow();
            let Some(parsed) = world.main_document() else {
                return;
            };
            let base = parsed.base();
            let mut handlers = Vec::new();
            let mut stack = vec![base.root_node().id];
            while let Some(node) = stack.pop() {
                let Some(tree) = base.get_node(node) else {
                    continue;
                };
                stack.extend(tree.children_iter(base.tree()));
                let Some(element) = tree.data.downcast_element() else {
                    continue;
                };
                let id = node;
                for attribute in element.attrs.iter() {
                    if !attribute.name.ns.is_empty() {
                        continue;
                    }
                    let name = attribute.name.local.as_str();
                    let Some(typ) = name.strip_prefix("on") else {
                        continue;
                    };
                    if typ.is_empty()
                        || !typ.chars().all(|character| {
                            character.is_ascii_lowercase() || character.is_ascii_digit()
                        })
                        || attribute.value.as_lossy_str().trim().is_empty()
                    {
                        continue;
                    }
                    handlers.push((id, attribute.value.as_lossy_str().to_owned()));
                }
            }
            handlers
        };
        for (id, source) in handlers {
            let violations =
                crate::js::handler_attribute_violations(&self.world.borrow(), id, &source);
            if violations.is_empty() {
                continue;
            }
            let repeated = self
                .world
                .borrow()
                .doc_mut()
                .state
                .reported_handlers
                .insert((id, source.clone()), source.clone())
                .is_some_and(|previous| previous == source);
            if repeated {
                continue;
            }
            self.fire_csp_violations(id, &violations);
        }
    }

    fn resume_scripts(&mut self) {
        let _turn = self.js.get().map(crate::js::JsRealm::enter_turn);
        if self.run_scripts() {
            return;
        }
        self.world.borrow().doc_mut().parser_active = false;
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#scroll-to-fragid
        self.update_url_target();
        self.check_parser_handler_attributes();
        self.deliver_mutations();
        self.fire_document_end();
        let _ = self.check_load();
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#pending-parsing-blocking-script
    pub(super) fn resume_unblocked_parser(&mut self) {
        if let Some(document) = self.streaming_document() {
            self.drive_streaming_parser(document);
        } else {
            self.resume_scripts();
        }
    }

    // https://w3c.github.io/webappsec-csp/#meta-element
    fn apply_meta_csp(&mut self, id: crate::dom::tree::NodeId) {
        self.world.borrow_mut().apply_meta_policy(id);
    }

    pub(in crate::document) fn inline_script_violations(
        &self,
        source: &str,
        id: crate::dom::tree::NodeId,
    ) -> Vec<net::csp::Violation> {
        let world = self.world.borrow();
        let doc = world.doc();
        let slot = doc.state.nonce_slots.get(&id).map(String::as_str);
        let parser_inserted = doc.state.parser_inserted.contains(&id);
        let (nonce, nonceable) = world.document(id).map_or_else(
            || (String::new(), false),
            |parsed| crate::csp::element_nonce(parsed.base(), id, slot),
        );
        let mut violations = doc.policy.csp.check_inline(
            &self.url,
            &net::csp::InlineScript {
                source,
                nonce: &nonce,
                nonceable,
                parser_inserted,
                kind: net::csp::InlineKind::Script,
            },
        );
        for violation in &mut violations {
            // https://w3c.github.io/webappsec-csp/#report-violation
            violation.element = Some(id.as_u64());
        }
        violations
    }

    fn navigation_script_violations(
        policy: &net::csp::List,
        document_url: &Url,
        source: &str,
    ) -> Vec<net::csp::Violation> {
        policy.check_inline(
            document_url,
            &net::csp::InlineScript {
                source,
                nonce: "",
                nonceable: false,
                parser_inserted: false,
                kind: net::csp::InlineKind::Navigation,
            },
        )
    }

    pub(in crate::document) fn script_url_violations(
        &self,
        url: &Url,
        id: crate::dom::tree::NodeId,
    ) -> Vec<net::csp::Violation> {
        let world = self.world.borrow();
        let doc = world.doc();
        let slot = doc.state.nonce_slots.get(&id).map(String::as_str);
        let parser_inserted = doc.state.parser_inserted.contains(&id);
        let (nonce, integrity) = world.document(id).map_or_else(
            || (String::new(), String::new()),
            |parsed| {
                let (nonce, _) = crate::csp::element_nonce(parsed.base(), id, slot);
                let integrity = crate::dom::tree::attr(parsed.base(), id, "integrity")
                    .unwrap_or_default()
                    .to_owned();
                (nonce, integrity)
            },
        );
        doc.policy.csp.check_request(net::csp::RequestCheck {
            origin: &doc.origin,
            document_url: &doc.document_url,
            request_url: url,
            destination: net::csp::Destination::Script,
            script: Some(net::csp::ScriptRequest {
                nonce: &nonce,
                parser_inserted,
                integrity: &integrity,
            }),
        })
    }

    pub(crate) fn document_node(&self) -> Option<crate::dom::tree::NodeId> {
        self.world
            .borrow()
            .with_main_document(|parsed| parsed.base().root_node().id)
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
    fn run_inline_parse_script(
        &mut self,
        id: crate::dom::tree::NodeId,
        source: &str,
        line: u32,
    ) -> bool {
        let violations = self.inline_script_violations(source, id);
        if !violations.is_empty() {
            self.fire_csp_violations(id, &violations);
        }
        if net::csp::blocks(&violations) {
            return false;
        }
        if self.park_inline_script_on_stylesheet(id, source, line) {
            return true;
        }
        let filename = self.url.as_str().to_owned();
        self.eval_classic(source, Some(id), line, &filename);
        false
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
    fn park_inline_script_on_stylesheet(
        &mut self,
        id: crate::dom::tree::NodeId,
        source: &str,
        line: u32,
    ) -> bool {
        let (parser_inserted, nesting_level) = {
            let world = self.world.borrow();
            let doc = world.doc();
            (
                doc.state.parser_inserted.contains(&id),
                doc.state.script_nesting_level,
            )
        };
        if !(parser_inserted && nesting_level <= 1 && self.has_script_blocking_stylesheet()) {
            return false;
        }
        self.stylesheet_blocked_inline = Some((id, source.to_owned(), line));
        self.world.borrow().doc_mut().state.pending_blocking_script = Some(id);
        true
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
    fn next_parse_step(&mut self) -> Option<ParseStep> {
        let world = self.world.borrow();
        let Some(parsed) = world.main_document() else {
            self.parse_walk = None;
            return None;
        };
        let base = parsed.base();
        let document = parsed.id;
        let generation = parsed.document.tree_generation();
        let root = base.root_node().id;
        let walk = self.parse_walk.get_or_insert_with(|| ParseWalk {
            document,
            generation,
            stack: vec![root],
        });
        if walk.document != document || walk.generation != generation {
            walk.document = document;
            walk.generation = generation;
            walk.stack.clear();
            walk.stack.push(root);
        }
        while let Some(id) = walk.stack.pop() {
            let Some(node) = base.get_node(id) else {
                continue;
            };
            walk.stack.extend(node.children_iter(base.tree()).rev());
            let node_id = id;
            // https://html.spec.whatwg.org/multipage/semantics.html#meta-referrer
            let referrer_meta = crate::dom::tree::is_html_element(base, id, "meta")
                && crate::dom::tree::attr(base, id, "name")
                    .is_some_and(|name| name.eq_ignore_ascii_case("referrer"));
            if referrer_meta || crate::csp::meta_policy(base, id).is_some() {
                return Some(ParseStep::Meta(node_id));
            }
            // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#document-base-url
            if crate::dom::tree::is_html_element(base, id, "base")
                && crate::dom::tree::attr(base, id, "href").is_some()
            {
                return Some(ParseStep::Base(node_id));
            }
            // https://html.spec.whatwg.org/multipage/scripting.html#parser-inserted
            if crate::dom::tree::is_html_element(base, id, "script")
                && !world.scripting_disabled()
                && world.is_parser_inserted(node_id)
            {
                return Some(ParseStep::Script(node_id));
            }
        }
        self.parse_walk = None;
        None
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#pending-parsing-blocking-script
    // https://html.spec.whatwg.org/multipage/parsing.html#parsing-main-intext
    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
    fn run_scripts(&mut self) -> bool {
        self.running_scripts += 1;
        let blocked = self.run_scripts_inner();
        self.running_scripts -= 1;
        blocked
    }

    fn run_scripts_inner(&mut self) -> bool {
        let mut parse_base = self.fallback_base_url();
        let mut base_seen = false;
        let _turn = self.js.get().map(crate::js::JsRealm::enter_turn);
        while let Some(step) = self.next_parse_step() {
            let id = match step {
                ParseStep::Base(id) => {
                    if !base_seen {
                        base_seen = true;
                        // https://w3c.github.io/webappsec-csp/#is-base-allowed-for-document
                        if let Some(resolved) = self.world.borrow_mut().apply_base_element(id) {
                            parse_base = resolved;
                        }
                    }
                    continue;
                }
                ParseStep::Meta(id) => {
                    self.world.borrow_mut().apply_meta_referrer(id);
                    self.apply_meta_csp(id);
                    let refresh = self.world.borrow().meta_refresh(id);
                    if let Some(value) = refresh {
                        self.start_declarative_refresh(&value);
                    }
                    continue;
                }
                ParseStep::Script(id) => id,
            };
            if !self.ensure_js_ok() {
                return false;
            }
            if !self.executed_scripts.insert(id) {
                continue;
            }
            let launched = self.dynamic_script_launched(id);
            // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
            if let Some(mut parsed) = self.world.borrow().document_mut(id) {
                parsed.document.mark_script_started(id);
            }
            // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element:html-element-insertion-steps
            self.adopt_pending_frames_before_node(Some(id));
            self.deliver_mutations();
            let script = crate::js::script_at(&self.world.borrow(), id);
            match script {
                Some(crate::js::Script::Classic(crate::js::ScriptElementSource::Inline {
                    source,
                    line,
                })) => {
                    if self.run_inline_parse_script(id, &source, line) {
                        return true;
                    }
                }
                Some(crate::js::Script::Classic(crate::js::ScriptElementSource::Src(
                    src,
                    blob,
                ))) => {
                    // https://html.spec.whatwg.org/multipage/scripting.html#attr-script-async
                    let mode = crate::js::parser_script_mode(&self.world.borrow(), id);
                    if mode == crate::js::ParserScriptMode::Deferred && !launched {
                        let world = self.world.borrow();
                        let mut doc = world.doc_mut();
                        doc.state.deferred_parser_scripts.push_back(id);
                        doc.state
                            .classic_script_results
                            .insert(id, crate::js::world::ClassicScriptResult::Pending);
                    }
                    if self.start_src_script(id, &src, blob, launched, &parse_base, mode) {
                        return true;
                    }
                }
                Some(crate::js::Script::Module(source)) => {
                    // https://html.spec.whatwg.org/multipage/scripting.html#list-of-scripts-that-will-execute-when-the-document-has-finished-parsing
                    self.world
                        .borrow()
                        .doc_mut()
                        .state
                        .deferred_parser_scripts
                        .push_back(id);
                    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
                    self.prepare_deferred_module(id, &source);
                }
                Some(crate::js::Script::ImportMap(crate::js::ScriptElementSource::Inline {
                    source,
                    ..
                })) => {
                    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
                    let violations = self.inline_script_violations(&source, id);
                    if !violations.is_empty() {
                        self.fire_csp_violations(id, &violations);
                    }
                    if net::csp::blocks(&violations) {
                        continue;
                    }
                    if let Ok(map) = crate::js::modules::ImportMap::parse(&source, &parse_base) {
                        self.world.borrow().doc_mut().import_map.merge(map);
                    }
                }
                Some(crate::js::Script::ImportMap(crate::js::ScriptElementSource::Src(..))) => {
                    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
                    self.tasks.push(
                        crate::task_queue::TaskSource::DomManipulation,
                        Task::NodeError(id),
                    );
                }
                None => {}
            }
        }
        // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element:html-element-insertion-steps
        self.adopt_pending_frames();
        false
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
    fn dynamic_script_launched(&self, id: crate::dom::tree::NodeId) -> bool {
        self.world
            .borrow()
            .document(id)
            .is_some_and(|parsed| parsed.document.script_already_started(id))
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
    fn start_src_script(
        &mut self,
        id: crate::dom::tree::NodeId,
        src: &str,
        blob: Option<crate::protocol::BlobRecord>,
        launched: bool,
        base: &Url,
        mode: crate::js::ParserScriptMode,
    ) -> bool {
        if launched {
            return false;
        }
        let run = crate::js::parser_run_mode(mode);
        let Ok(url) = self.resolve_script_url(base, src) else {
            self.reject_script(id, run);
            return false;
        };
        let violations = self.script_url_violations(&url, id);
        if !violations.is_empty() {
            self.fire_csp_violations(id, &violations);
        }
        if net::csp::blocks(&violations) {
            self.reject_script(id, run);
            return false;
        }
        // https://html.spec.whatwg.org/multipage/scripting.html#pending-parsing-blocking-script
        let blocking = mode == crate::js::ParserScriptMode::Blocking;
        if blocking {
            self.world.borrow().doc_mut().state.pending_blocking_script = Some(id);
        }
        self.world.borrow().block_rendering_on_script(id);
        let options = self.world.borrow().subresource_options(id);
        let mut dial = QueuedDial::new(
            DialContext::ClassicScript {
                element: id,
                run,
                blob,
            },
            crate::protocol::RequestPolicy::ClassicScript {
                crossorigin: crate::protocol::cross_origin(options.crossorigin),
            },
            &url,
            &self.dial_initiator(),
        );
        dial.req.referrer = crate::protocol::ReferrerRequest::Client {
            url: self.referrer_url(),
        };
        dial.req.referrer_policy = options
            .referrer_policy
            .map(crate::protocol::referrer_policy)
            .or(self.world.borrow().doc().policy.referrer_policy)
            .unwrap_or_default();
        dial.req.csp = Some(Box::new(self.redirect_gate(net::csp::Destination::Script)));
        dial.req.integrity = self.script_integrity(id);
        self.queue_dial(dial);
        blocking
    }

    // https://www.w3.org/TR/SRI/#parse-metadata
    fn script_integrity(&self, id: crate::dom::tree::NodeId) -> Option<String> {
        let world = self.world.borrow();
        world.document(id).and_then(|parsed| {
            crate::dom::tree::attr(parsed.base(), id, "integrity").map(str::to_owned)
        })
    }

    pub(in crate::document) fn resolve_dial_url(&self, spec: &str) -> Result<Url, TabError> {
        let url = self
            .resolve_frame_url(spec)
            .ok_or_else(|| TabError::InvalidUrl { spec: spec.into() })?;
        // https://fetch.spec.whatwg.org/#scheme-fetch
        if !matches!(
            url.scheme(),
            "http" | "https" | "data" | web_origin::EXTENSION_SCHEME
        ) {
            return Err(TabError::InvalidUrl { spec: spec.into() });
        }
        Ok(url)
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#concept-origin
    // https://fetch.spec.whatwg.org/#concept-request-origin
    pub(crate) fn dial_initiator(&self) -> url::Origin {
        self.world.borrow().doc().origin.clone()
    }

    // https://w3c.github.io/hr-time/#dfn-monotonic-clock
    pub(in crate::document) fn monotonic_now(&self) -> std::time::Instant {
        self.world.borrow().runtime.clock.monotonic()
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — a substep reads the rendering update's own frame time, not the clock again.
    fn performance_now_at(&self, now: std::time::Instant) -> f64 {
        self.world.borrow().hr_time_at(now)
    }

    // https://w3c.github.io/hr-time/#dfn-time-origin
    pub(crate) fn begin_navigation(&mut self) {
        self.nav_start = Some(self.world.borrow().runtime.clock.monotonic());
    }

    // https://w3c.github.io/hr-time/#dfn-time-origin
    pub(crate) fn reset_time_origin(&mut self) {
        self.world.borrow_mut().reset_time_origin();
    }

    // https://fetch.spec.whatwg.org/#concept-tao-check
    fn timing_allow_origin_passed(&self, outcome: &crate::protocol::DialOutcome) -> bool {
        if !outcome.crossed_origin {
            return true;
        }
        let origin = web_origin::serialize(&self.world.borrow().doc().origin);
        outcome.headers.iter().any(|(name, value)| {
            name.eq_ignore_ascii_case("timing-allow-origin")
                && value.split(',').any(|part| {
                    let token = part.trim();
                    token == "*" || (origin != "null" && token == origin)
                })
        })
    }

    // https://w3c.github.io/resource-timing/#dfn-add-a-performanceresourcetiming-entry
    fn queue_resource_timing(
        &mut self,
        request_url: &Url,
        outcome: &crate::protocol::DialOutcome,
        initiator_type: &str,
        timing: DialTiming,
        encoded_body_size: u64,
    ) {
        let entry = crate::js::ResourceTiming {
            name: request_url.to_string(),
            initiator_type: initiator_type.to_owned(),
            start_time: timing.start,
            end_time: timing.end,
            response_status: outcome.status,
            encoded_body_size,
            decoded_body_size: encoded_body_size,
            tao_passed: self.timing_allow_origin_passed(outcome),
        };
        if self.js.get().is_some() {
            self.fire_js(|js| js.queue_resource_timing(entry));
        } else {
            self.world.borrow_mut().handles.pending_timings.add(entry);
        }
    }

    pub(crate) fn take_container_timing(&mut self) -> Option<Box<ContainerTiming>> {
        self.response.container_timing.take()
    }

    // https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-initiatortype
    pub(crate) fn queue_frame_timing(
        &mut self,
        container: crate::dom::tree::NodeId,
        timing: &ContainerTiming,
    ) {
        let initiator_type = self
            .world
            .borrow()
            .with_document(container, |parsed| {
                parsed
                    .base()
                    .get_node(container)
                    .and_then(|node| node.element_data())
                    .map(|element| element.name.local.to_string())
            })
            .flatten();
        let Some(initiator_type) = initiator_type else {
            return;
        };
        let dial = DialTiming {
            start: self.performance_now_at(timing.started),
            end: self.performance_now_at(timing.ended),
        };
        self.queue_resource_timing(
            &timing.request_url,
            &timing.outcome,
            &initiator_type,
            dial,
            timing.encoded_body_size,
        );
    }

    // https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-initiatortype
    fn queue_classic_script_timing(
        &mut self,
        request_url: &Url,
        outcome: &crate::protocol::DialOutcome,
        timing: DialTiming,
    ) {
        let encoded = match &outcome.body {
            crate::protocol::ResponseBody::Bytes(body) => body.len() as u64,
            crate::protocol::ResponseBody::Undecodable
            | crate::protocol::ResponseBody::Streamed(_) => 0,
        };
        self.queue_resource_timing(request_url, outcome, "script", timing, encoded);
    }

    // https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-initiatortype
    fn subresource_initiator(destination: Option<net::csp::Destination>) -> &'static str {
        match destination {
            Some(net::csp::Destination::Img) => "img",
            Some(net::csp::Destination::StyleSheet) => "link",
            Some(net::csp::Destination::Font) => "css",
            Some(net::csp::Destination::Object) => "object",
            Some(
                net::csp::Destination::Connect
                | net::csp::Destination::Script
                | net::csp::Destination::Frame
                | net::csp::Destination::Worker,
            )
            | None => "other",
        }
    }

    // https://w3c.github.io/webappsec-referrer-policy/#determine-requests-referrer
    pub(crate) fn referrer_url(&self) -> Url {
        self.world.borrow().doc().referrer_url.clone()
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#document-base-url
    pub(crate) fn base_url(&self) -> Url {
        // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#document-base-url
        self.world.borrow().main_base_url()
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#fallback-base-url
    fn fallback_base_url(&self) -> Url {
        let world = self.world.borrow();
        let base_url = world.doc().base_url.clone();
        base_url.unwrap_or_else(|| self.url.clone())
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
    fn resolve_script_url(&self, base: &Url, spec: &str) -> Result<Url, TabError> {
        let encoding = self.world.borrow().main_character_set();
        let url = ::dom::encoding_parse_url(spec, base, encoding)
            .ok_or_else(|| TabError::InvalidUrl { spec: spec.into() })?;
        if !matches!(
            url.scheme(),
            "http" | "https" | "data" | "blob" | web_origin::EXTENSION_SCHEME
        ) {
            return Err(TabError::InvalidUrl { spec: spec.into() });
        }
        Ok(url)
    }

    fn finish_js_fetch_dial(
        &mut self,
        id: crate::js::JsFetchId,
        realm: crate::task_queue::RealmId,
        redirected: bool,
        request_url: &Url,
        outcome: DialOutcome,
    ) {
        self.record_event(RendererEvent::Fetch {
            status: outcome.status,
        });
        // https://w3c.github.io/webappsec-csp/#should-block-response
        let blocked = redirected
            && self.response_url_blocked(
                &outcome.final_url,
                request_url,
                net::csp::Destination::Connect,
                None,
            );
        if blocked {
            // https://fetch.spec.whatwg.org/#concept-response-body
            if let crate::protocol::ResponseBody::Streamed(stream) = outcome.body {
                self.services.cancel_stream(stream);
            }
            self.settle_js_fetch(id, realm, None);
        } else {
            self.settle_js_fetch(id, realm, Some(outcome));
        }
    }

    pub(in crate::document) fn finish_dial(&mut self, done: CompletedDial) {
        let CompletedDial {
            context,
            outcome,
            req,
            started,
            ancestors,
        } = done;
        // https://w3c.github.io/resource-timing/#sec-resource-timing
        let ended = self.monotonic_now();
        let timing = DialTiming {
            start: self.performance_now_at(started),
            end: self.performance_now_at(ended),
        };
        let redirected = outcome.final_url != req.url;
        // https://cookiestore.spec.whatwg.org/#process-cookie-changes
        let cookies_stored = outcome.cookies_stored;
        let request_origin = match &req.initiator {
            net::SerializedOrigin::Tuple(origin) => origin.clone(),
            net::SerializedOrigin::Opaque => url::Origin::new_opaque(),
        };
        match context {
            DialContext::JsFetch { id, realm } => {
                self.finish_js_fetch_dial(id, realm, redirected, &req.url, outcome);
            }
            DialContext::ModuleScript { job, key, .. } => {
                self.finish_module_fetch(job, &key, outcome);
            }
            DialContext::ClassicScript { element, run, .. } => {
                self.finish_classic_script_dial(element, run, &req.url, &outcome, timing);
            }
            DialContext::FrameLoad {
                embedder,
                sandbox,
                restore,
                from_container,
            } => {
                self.finish_frame_load_dial(
                    embedder,
                    sandbox,
                    restore,
                    from_container,
                    outcome,
                    req,
                    &ancestors,
                    &request_origin,
                    redirected,
                    started,
                    ended,
                );
            }
            DialContext::DocumentResource { id, .. } => {
                let cors_clean = req.policy.cors().mode == net::cors::RequestMode::Cors;
                if let Some(request) = self.resource_requests.remove(&id) {
                    self.deliver_document_resource(
                        &outcome, request, redirected, cors_clean, timing,
                    );
                }
            }
            DialContext::PreloadStylesheet { key } => {
                let cors_clean = req.policy.cors().mode == net::cors::RequestMode::Cors;
                self.finish_preload_stylesheet(key, &outcome, redirected, cors_clean, timing);
            }
            DialContext::CspReport => {}
        }
        if cookies_stored {
            self.world.borrow().notify_cookie_changes();
            self.fire_js(crate::js::JsRealm::process_cookie_changes);
        }
        self.adopt_js_work();
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "frame load completion carries request metadata, redirect state, and timestamps"
    )]
    fn finish_frame_load_dial(
        &mut self,
        embedder: Option<FrameId>,
        sandbox: crate::protocol::SandboxFlags,
        restore: crate::protocol::DocumentRestore,
        from_container: bool,
        mut outcome: DialOutcome,
        req: DialRequest,
        ancestors: &[Url],
        request_origin: &url::Origin,
        redirected: bool,
        started: std::time::Instant,
        ended: std::time::Instant,
    ) {
        let body = std::mem::replace(&mut outcome.body, ResponseBody::Bytes(Vec::new()));
        let encoded_body_size = match &body {
            ResponseBody::Bytes(bytes) => bytes.len() as u64,
            ResponseBody::Undecodable | ResponseBody::Streamed(_) => 0,
        };
        // https://w3c.github.io/webappsec-csp/#should-block-response
        let head = if redirected
            && let Some(embedder) = embedder
            && let Some(gate) = req.csp.as_deref()
            && self.note_frame_redirect(embedder, gate, &outcome.final_url, &req.url)
        {
            None
        } else {
            self.world.borrow_mut().install_sandbox(sandbox);
            self.commit_frame_response(
                &outcome,
                embedder,
                ancestors,
                req.required_csp.as_deref(),
                request_origin,
                FrameCommit {
                    restore,
                    request: crate::protocol::DocumentRequest::sent(
                        crate::protocol::NavigationPayload {
                            method: req.method.clone(),
                            body: req.body.clone(),
                            content_type: req.content_type.clone(),
                        },
                        &outcome.final_method,
                        outcome.referrer.clone(),
                    ),
                },
            )
        };
        let referrer = outcome.referrer.clone();
        let timing = (from_container && matches!(req.url.scheme(), "http" | "https")).then(|| {
            // https://w3c.github.io/resource-timing/#dom-performanceresourcetiming-responsestatus — a navigation to another origin hides its status, whatever `Timing-Allow-Origin` says.
            let status = if outcome.crossed_origin {
                0
            } else {
                outcome.status
            };
            Box::new(ContainerTiming {
                request_url: req.url,
                outcome: DialOutcome { status, ..outcome },
                encoded_body_size,
                started,
                ended,
            })
        });
        self.deliver_frame_body(head, body, referrer, timing);
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#execute-the-script-element — "If el's preparation-time document is not the same as document, then return."
    fn execute_external_classic_script(
        &mut self,
        element: crate::dom::tree::NodeId,
        result: Option<(String, String)>,
    ) {
        if !self.world.borrow().is_main_document_node(element) {
            return;
        }
        let Some((source, filename)) = result else {
            self.fire_js(|js| js.fire_node_error(element));
            return;
        };
        self.at_insertion_point(|this| {
            this.with_neutralized_document(element, |this| {
                this.eval_classic(&source, Some(element), 1, &filename);
            });
        });
        self.fire_js(|js| js.fire_node_load(element));
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#execute-the-pending-parsing-blocking-scripts — "Let the insertion point be just before the next input character."
    fn at_insertion_point(&mut self, operation: impl FnOnce(&mut Self)) {
        let document = self.world.borrow().main_document_id();
        if let Some(document) = document {
            self::parser::begin_insertion_point(&self.world, document);
        }
        operation(self);
        if let Some(document) = document {
            self::parser::end_insertion_point(&self.world, document);
        }
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#fetch-a-classic-script
    fn finish_classic_script_dial(
        &mut self,
        element: crate::dom::tree::NodeId,
        run: crate::js::world::ScriptRunMode,
        request_url: &Url,
        outcome: &DialOutcome,
        timing: DialTiming,
    ) {
        self.record_event(RendererEvent::Fetch {
            status: outcome.status,
        });
        let pending_blocking = self.world.borrow().doc().state.pending_blocking_script;
        let unblocks_parser = pending_blocking.is_none_or(|waiting| waiting == element);
        // https://html.spec.whatwg.org/multipage/parsing.html#execute-the-pending-parsing-blocking-scripts
        let park_on_stylesheet = pending_blocking == Some(element)
            && run == crate::js::world::ScriptRunMode::WhenReady
            && self.has_script_blocking_stylesheet();
        if unblocks_parser && !park_on_stylesheet {
            self.world.borrow().doc_mut().state.pending_blocking_script = None;
        }
        // https://w3c.github.io/webappsec-csp/#should-block-response
        let blocked = outcome.final_url != *request_url
            && self.response_url_blocked(
                &outcome.final_url,
                request_url,
                net::csp::Destination::Script,
                Some(element),
            );
        let body = match &outcome.body {
            crate::protocol::ResponseBody::Bytes(body) => Some(body.as_slice()),
            crate::protocol::ResponseBody::Undecodable
            | crate::protocol::ResponseBody::Streamed(_) => None,
        };
        // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
        let mime_ok = crate::js::classic_script_mime(outcome.content_type.as_deref());
        // https://w3c.github.io/resource-timing/#resources-included-in-the-performanceresourcetiming-interface
        if !blocked {
            self.queue_classic_script_timing(request_url, outcome, timing);
        }
        let ready = if !blocked
            && mime_ok
            && let Some(body) = body
            && (200..300).contains(&outcome.status)
        {
            Some((
                String::from_utf8_lossy(body).into_owned(),
                outcome.final_url.to_string(),
            ))
        } else {
            None
        };
        match run {
            crate::js::world::ScriptRunMode::WhenDocumentFinishedParsing => {
                let state = match ready {
                    Some((source, filename)) => {
                        crate::js::world::ClassicScriptResult::Ready { source, filename }
                    }
                    None => crate::js::world::ClassicScriptResult::Failed,
                };
                self.world
                    .borrow()
                    .doc_mut()
                    .state
                    .classic_script_results
                    .insert(element, state);
                self.finish_deferred_document_end();
            }
            // https://html.spec.whatwg.org/multipage/scripting.html#list-of-scripts-that-will-execute-in-order-as-soon-as-possible
            crate::js::world::ScriptRunMode::InOrder => {
                let state = match ready {
                    Some((source, filename)) => {
                        crate::js::world::ClassicScriptResult::Ready { source, filename }
                    }
                    None => crate::js::world::ClassicScriptResult::Failed,
                };
                self.world
                    .borrow()
                    .doc_mut()
                    .state
                    .classic_script_results
                    .insert(element, state);
                self.run_in_order_scripts();
            }
            crate::js::world::ScriptRunMode::WhenReady => {
                // https://html.spec.whatwg.org/multipage/parsing.html#execute-the-pending-parsing-blocking-scripts
                if park_on_stylesheet {
                    self.stylesheet_blocked_external = Some((element, ready));
                } else {
                    self.execute_external_classic_script(element, ready);
                }
                if unblocks_parser && !park_on_stylesheet {
                    self.resume_unblocked_parser();
                }
            }
        }
    }

    // https://w3c.github.io/webappsec-csp/#frame-ancestors-navigation-response
    fn commit_frame_response(
        &mut self,
        outcome: &DialOutcome,
        embedder: Option<FrameId>,
        ancestors: &[Url],
        required_csp: Option<&str>,
        request_origin: &url::Origin,
        commit: FrameCommit,
    ) -> Option<ResponseHead> {
        let url = &outcome.final_url;
        let mut head = ResponseHead::http(
            outcome.status,
            url.clone(),
            outcome.content_type.clone(),
            &outcome.headers,
            outcome.address_space,
        );
        head.history.restore = commit.restore;
        // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-csp-is-bypassed
        if self.csp_bypassed() {
            head.bypass_csp();
        }
        let policy = &head.source.policy().csp;
        self.set_reporting_endpoints(head.source.reporting_endpoints());
        if embedder.is_some()
            && !ancestors.is_empty()
            && self.note_frame_ancestors_block(embedder, url, policy, ancestors)
        {
            return None;
        }
        // https://w3c.github.io/webappsec-cspee/#process-response
        if let Some(required) = required_csp
            && !self.csp_bypassed()
        {
            let blanket = Self::allow_csp_from_allows(&outcome.headers, request_origin);
            let decision = net::csp::required_csp_decision(
                required,
                &head.source.policy().csp,
                &url.origin(),
                blanket,
            );
            match decision {
                net::csp::RequiredCspDecision::Blocked => {
                    self.load_error_document(url);
                    return None;
                }
                net::csp::RequiredCspDecision::AllowedWithRequired => {
                    let required_list = net::csp::List::from_serialized_policy(required);
                    if let crate::protocol::ResponseSource::Http(http_head) = &mut head.source {
                        http_head.policy.csp.append(required_list);
                        let flags = http_head.policy.csp.sandbox_flags();
                        let sandbox = http_head.policy.sandbox.union(flags);
                        http_head.policy.sandbox = sandbox;
                    }
                }
                net::csp::RequiredCspDecision::Allowed => {}
            }
            if let crate::protocol::ResponseSource::Http(http_head) = &mut head.source {
                http_head.policy.required_csp = Some(required.to_owned());
            }
        }
        self.record_navigated(url, commit.request);
        Some(head)
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#navigate-html
    fn deliver_frame_body(
        &mut self,
        head: Option<ResponseHead>,
        body: ResponseBody,
        referrer: Option<Url>,
        timing: Option<Box<ContainerTiming>>,
    ) {
        let (head, body) = match (head, body) {
            (Some(head), ResponseBody::Bytes(bytes)) => {
                self.response.container_timing = timing;
                (head, FrameBody::Bytes(bytes))
            }
            (Some(head), ResponseBody::Streamed(stream)) => {
                (head, FrameBody::Streamed { stream, timing })
            }
            (None, ResponseBody::Streamed(stream)) => {
                self.services.cancel_stream(stream);
                self.response.container_timing = timing;
                return;
            }
            (None, ResponseBody::Bytes(_)) | (_, ResponseBody::Undecodable) => {
                self.response.container_timing = timing;
                return;
            }
        };
        let install = PendingFrameInstall {
            head,
            body,
            referrer,
            history: None,
        };
        if self.frame == FrameId::MAIN {
            self.install_frame(install);
        } else {
            self.pending_frame_install = Some(Box::new(install));
        }
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#creating-and-initializing-a-document-object
    pub(crate) fn install_pending_frame_response(&mut self) -> bool {
        let Some(pending) = self.pending_frame_install.take() else {
            return false;
        };
        self.install_frame(*pending);
        true
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#creating-and-initializing-a-document-object
    fn install_frame(&mut self, install: PendingFrameInstall) {
        let PendingFrameInstall {
            head,
            body,
            referrer,
            history,
        } = install;
        self.set_document_referrer(referrer);
        match body {
            FrameBody::Bytes(bytes) => self.install_frame_response(&head, &bytes, None),
            FrameBody::Streamed { stream, timing } => {
                self.install_head(&head, None);
                self.stream_document_body(DocumentBody {
                    stream,
                    received: 0,
                    timing,
                });
            }
        }
        if let Some(SyncedState(state)) = history {
            self.update_history_state(state);
        }
    }

    #[must_use]
    pub(crate) fn has_pending_frame_install(&self) -> bool {
        self.pending_frame_install.is_some()
    }

    // https://html.spec.whatwg.org/multipage/semantics.html#has-a-style-sheet-that-is-blocking-scripts — media is evaluated by media type only; feature conditions assume a match.
    fn track_pending_stylesheet(
        &self,
        url: &str,
        node: Option<crate::dom::tree::NodeId>,
        parent_sheet: Option<&str>,
    ) {
        let blocks = {
            let world = self.world.borrow();
            let from_parent = match parent_sheet {
                Some(parent) => world.doc().state.parser_stylesheet_urls.contains(parent),
                None => node.is_none() && world.doc().parser_active,
            };
            let from_node = node.is_some_and(|node| {
                world.is_parser_inserted(node)
                    && world
                        .with_document(node, |parsed| {
                            let base = parsed.base();
                            crate::dom::tree::is_connected(base, node)
                                && crate::dom::tree::is_html_element(base, node, "link")
                                && crate::dom::tree::attr(base, node, "rel").is_some_and(|rels| {
                                    rels.split_ascii_whitespace()
                                        .any(|rel| rel.eq_ignore_ascii_case("stylesheet"))
                                })
                                && media_list_type_matches(
                                    crate::dom::tree::attr(base, node, "media"),
                                    &stylesheet_env_type(base),
                                )
                        })
                        .unwrap_or(false)
            });
            from_parent || from_node
        };
        let world = self.world.borrow();
        let mut doc = world.doc_mut();
        let entry = doc
            .state
            .pending_stylesheets
            .entry((url.to_owned(), node))
            .or_default();
        entry.count += 1;
        entry.blocks |= blocks;
        if blocks {
            doc.state.parser_stylesheet_urls.insert(url.to_owned());
        }
    }

    // https://html.spec.whatwg.org/multipage/semantics.html#has-a-style-sheet-that-is-blocking-scripts
    fn untrack_pending_stylesheet(&self, url: &str, node: Option<crate::dom::tree::NodeId>) {
        let world = self.world.borrow();
        let mut doc = world.doc_mut();
        let key = (url.to_owned(), node);
        if let Some(node) = node {
            doc.state.settled_stylesheets.insert((url.to_owned(), node));
        }
        let drained = match doc.state.pending_stylesheets.get_mut(&key) {
            Some(entry) => {
                entry.count = entry.count.saturating_sub(1);
                entry.count == 0
            }
            None => false,
        };
        if drained {
            doc.state.pending_stylesheets.remove(&key);
        }
    }

    // https://html.spec.whatwg.org/multipage/links.html#link-type-stylesheet
    fn start_link_sheet_request(&mut self, link: crate::dom::tree::NodeId, request: u64) {
        self.link_sheet_requests.insert(link, request);
        self.fetched_link_sheets.retain(|fetched| *fetched != link);
    }

    // https://html.spec.whatwg.org/multipage/links.html#link-type-stylesheet
    fn link_sheet_request_superseded(&self, request: &DocumentResourceRequest) -> bool {
        request.destination == Some(net::csp::Destination::StyleSheet)
            && request
                .node
                .is_some_and(|link| self.link_sheet_requests.get(&link) != Some(&request.id))
    }

    fn stylesheet_delivered(&mut self, url: &str, link: Option<crate::dom::tree::NodeId>) {
        // https://html.spec.whatwg.org/multipage/links.html#link-type-stylesheet
        if let Some(link) = link {
            self.link_sheet_requests.remove(&link);
            self.fetched_link_sheets.push(link);
        }
        self.stylesheet_settled(url, link);
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#execute-the-deferred-scripts
    fn stylesheet_settled(&mut self, url: &str, link: Option<crate::dom::tree::NodeId>) {
        self.untrack_pending_stylesheet(url, link);
        self.tasks.push(
            crate::task_queue::TaskSource::Networking,
            Task::StylesheetSettled,
        );
    }

    fn deliver_document_resource(
        &mut self,
        outcome: &DialOutcome,
        request: DocumentResourceRequest,
        redirected: bool,
        cors_clean: bool,
        timing: DialTiming,
    ) {
        let destination = request.destination;
        if let (Some(pre_upgrade), Some(destination)) = (&outcome.upgraded_redirect, destination) {
            self.report_upgraded_redirect_violations(pre_upgrade, &request.key.url, destination);
        }
        let blocked = redirected
            && destination.is_some_and(|destination| {
                self.response_url_blocked(&outcome.final_url, &request.key.url, destination, None)
            });
        let body = match &outcome.body {
            crate::protocol::ResponseBody::Bytes(body) => Some(body.as_slice()),
            crate::protocol::ResponseBody::Undecodable
            | crate::protocol::ResponseBody::Streamed(_) => None,
        };
        // https://w3c.github.io/resource-timing/#resources-included-in-the-performanceresourcetiming-interface
        if !blocked {
            self.queue_resource_timing(
                &request.key.url,
                outcome,
                Self::subresource_initiator(destination),
                timing,
                body.map_or(0, |body| body.len() as u64),
            );
        }
        let succeeded = !blocked && (200..300).contains(&outcome.status) && body.is_some();
        // https://fetch.spec.whatwg.org/#concept-request-response-tainting
        // https://html.spec.whatwg.org/multipage/canvas.html#the-image-argument
        let origin_clean = cors_clean || !outcome.crossed_origin;
        // https://w3c.github.io/webappsec-referrer-policy/#integration-with-css
        if destination == Some(net::csp::Destination::StyleSheet)
            && !blocked
            && (200..300).contains(&outcome.status)
        {
            let inherited = self
                .world
                .borrow()
                .doc()
                .policy
                .referrer_policy
                .unwrap_or_default();
            let policy = net::ReferrerPolicy::from_header(
                outcome
                    .headers
                    .iter()
                    .filter(|(name, _)| name.eq_ignore_ascii_case("referrer-policy"))
                    .map(|(_, value)| value.as_str()),
            )
            .unwrap_or(inherited);
            let final_url = &outcome.final_url;
            self.style_policies.insert(final_url.to_string(), policy);
            if &request.key.url != final_url {
                self.style_policies
                    .insert(request.key.url.to_string(), policy);
            }
        }
        let succeeded = succeeded
            && (destination != Some(net::csp::Destination::Object)
                || self.object_resource_is_image(
                    request.node,
                    &outcome.headers,
                    body.unwrap_or_default(),
                ));
        if !succeeded || self.link_sheet_request_superseded(&request) {
            self.fail_document_resource(request);
            return;
        }
        self.resource_response_pending = true;
        let shared = ::dom::request::Bytes::from(body.unwrap_or_default().to_vec());
        // https://drafts.csswg.org/css-syntax-3/#protocol-encoding
        let charset = outcome
            .headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
            .and_then(|(_, value)| crate::sniff::charset_from_content_type(value));
        if !destination.is_some_and(net::csp::Destination::settles_as_image) {
            self.subresource_bytes.insert(
                (request.key.url.clone(), request.key.crossorigin),
                DeliveredSubresource {
                    bytes: shared.clone(),
                    charset,
                    final_url: outcome.final_url.clone(),
                    origin_clean,
                },
            );
        }
        self.ingest_document_resource(
            request.document,
            request.resource_id,
            outcome.final_url.to_string(),
            shared,
            ::dom::request::ResponseInfo {
                origin_clean,
                charset,
            },
        );
        if destination == Some(net::csp::Destination::StyleSheet) {
            self.stylesheet_delivered(request.key.url.as_str(), request.node);
        }
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-object-element — only an image is represented; SVG is an XML type the spec loads in a child navigable, which `<object>` does not have, so it is represented as an image.
    fn object_resource_is_image(
        &self,
        element: Option<crate::dom::tree::NodeId>,
        headers: &[(String, String)],
        body: &[u8],
    ) -> bool {
        let type_attribute = element.and_then(|element| {
            let world = self.world.borrow();
            let parsed = world.document(element)?;
            crate::dom::tree::attr(parsed.base(), element, "type")
                .and_then(net::mime::parse_mime_type)
        });
        object_resource_type(headers, type_attribute.as_ref(), body).is_some_and(|resource| {
            resource.image() && (!resource.xml() || resource.essence() == "image/svg+xml")
        })
    }

    pub(in crate::document) fn fail_dial(&mut self, fail: &FailedDial) {
        self.record_event(RendererEvent::FetchFailed);
        match &fail.context {
            DialContext::JsFetch { id, realm } => {
                self.settle_js_fetch(*id, *realm, None);
            }
            DialContext::ModuleScript { job, .. } => {
                self.fail_module_job(*job, &crate::js::modules::ModuleError::Fetch);
            }
            DialContext::ClassicScript { element, run, .. } => {
                let pending_blocking = self.world.borrow().doc().state.pending_blocking_script;
                let unblocks_parser = pending_blocking.is_none_or(|waiting| waiting == *element);
                // https://html.spec.whatwg.org/multipage/parsing.html#execute-the-pending-parsing-blocking-scripts
                let park_on_stylesheet = pending_blocking == Some(*element)
                    && *run == crate::js::world::ScriptRunMode::WhenReady
                    && self.has_script_blocking_stylesheet();
                if unblocks_parser && !park_on_stylesheet {
                    self.world.borrow().doc_mut().state.pending_blocking_script = None;
                }
                match run {
                    crate::js::world::ScriptRunMode::WhenDocumentFinishedParsing => {
                        self.world
                            .borrow()
                            .doc_mut()
                            .state
                            .classic_script_results
                            .insert(*element, crate::js::world::ClassicScriptResult::Failed);
                        self.finish_deferred_document_end();
                    }
                    crate::js::world::ScriptRunMode::InOrder => {
                        self.world
                            .borrow()
                            .doc_mut()
                            .state
                            .classic_script_results
                            .insert(*element, crate::js::world::ClassicScriptResult::Failed);
                        self.run_in_order_scripts();
                    }
                    crate::js::world::ScriptRunMode::WhenReady => {
                        // https://html.spec.whatwg.org/multipage/parsing.html#execute-the-pending-parsing-blocking-scripts
                        if park_on_stylesheet {
                            self.stylesheet_blocked_external = Some((*element, None));
                        } else {
                            self.fire_js(|js| js.fire_node_error(*element));
                            if unblocks_parser {
                                self.resume_unblocked_parser();
                            }
                        }
                    }
                }
            }
            DialContext::FrameLoad { embedder, .. } => {
                if embedder.is_some() && fail.failure != crate::protocol::DialFailure::Cancelled {
                    self.load_error_document(&fail.url);
                }
            }
            DialContext::CspReport => {}
            DialContext::PreloadStylesheet { key } => self.fail_preload_stylesheet(key),
            DialContext::DocumentResource { id, .. } => {
                if let Some(request) = self.resource_requests.remove(id) {
                    self.fail_document_resource(request);
                }
            }
        }
        // https://cookiestore.spec.whatwg.org/#process-cookie-changes
        self.world.borrow().notify_cookie_changes();
        self.fire_js(crate::js::JsRealm::process_cookie_changes);
        self.adopt_js_work();
    }

    fn scroll_animation_active(&self) -> bool {
        let world = self.world.borrow();
        world
            .main_document()
            .is_some_and(|parsed| parsed.document.base.has_scroll_animation())
    }

    // https://drafts.csswg.org/css-animations-1/#events
    fn css_animation_active(&self) -> bool {
        let world = self.world.borrow();
        world
            .main_document()
            .is_some_and(|parsed| parsed.document.base.has_finishing_css_animations())
    }

    fn settle_layout(&mut self) -> Option<u32> {
        let passes = {
            let world = self.world.borrow();
            let mut parsed = world.main_document_mut()?;
            crate::render::resolve_until_settled(
                &mut parsed.base_mut(),
                world.runtime.animation_seconds(),
            )
        };
        if passes > 0 {
            self.bump_layout_epoch();
        }
        Some(passes)
    }

    fn settle_layout_and_drain(&mut self) {
        let now = self.world.borrow().runtime.now();
        // https://html.spec.whatwg.org/multipage/dom.html#render-blocked — a style computed without the blocking style sheet would become the before-change style of a transition.
        if !self.is_render_blocked(now) {
            let Some(passes) = self.settle_layout() else {
                return;
            };
            let _ = passes;
            #[cfg(test)]
            {
                self.layout_resolve_passes += u64::from(passes);
            }
        }
        // https://drafts.csswg.org/web-animations-1/#update-animations-and-send-events — this resolve only queues the events it creates; `update_animations_and_send_events` is the one dispatcher.
        self.note_linked_stylesheets();
        self.drain_image_settlements();
        self.drain_font_face_settlements();
    }

    // https://drafts.csswg.org/css-font-loading/#dom-fontfaceset-ready
    fn drain_font_face_settlements(&mut self) {
        let settled: Vec<(u64, bool)> = {
            let world = self.world.borrow();
            let Some(mut parsed) = world.main_document_mut() else {
                return;
            };
            parsed
                .document
                .base
                .take_pending_font_face_events()
                .into_iter()
                .map(|event| {
                    let loaded = matches!(
                        event.status,
                        layout::font_face_events::FontFaceLoadStatus::Loaded
                    );
                    (event.id.0, loaded)
                })
                .collect()
        };
        let apply = |js: &crate::js::JsRealm| {
            if settled.is_empty() {
                // https://drafts.csswg.org/css-font-loading/#fontfaceset-pending-on-the-environment
                js.font_face_recheck()?;
            } else {
                for (id, loaded) in &settled {
                    js.font_face_settled(*id, *loaded)?;
                }
            }
            Ok(())
        };
        self.fire_js(apply);
        let failed = self
            .isolated_js
            .values()
            .map(|(_, realm)| apply(realm).is_err())
            .fold(false, |any, failed| any | failed);
        if failed {
            self.record_event(RendererEvent::ScriptFailed);
        }
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element
    // https://drafts.csswg.org/cssom-view/#dom-window-innerwidth
    pub(crate) fn layout_epoch(&self) -> u64 {
        self.layout_epoch
    }

    pub(crate) fn bump_layout_epoch(&mut self) {
        self.layout_epoch = self.layout_epoch.wrapping_add(1);
    }

    #[must_use]
    pub(crate) fn frame_viewport_matches(&self, epoch: u64) -> bool {
        self.parent_layout_epoch == epoch && self.synced_frame_viewport == Some(self.viewport)
    }

    pub(crate) fn set_frame_viewport(&mut self, epoch: u64, viewport: Viewport) {
        self.parent_layout_epoch = epoch;
        self.synced_frame_viewport = Some(viewport);
    }

    #[cfg(test)]
    pub(crate) fn layout_resolve_passes(&self) -> u64 {
        self.layout_resolve_passes
    }

    #[cfg(test)]
    pub(crate) fn reset_layout_resolve_passes(&mut self) {
        self.layout_resolve_passes = 0;
    }

    pub(super) fn has_pending_document_resources(&self) -> bool {
        self.world
            .borrow()
            .with_main_document(|parsed| parsed.document.base.has_pending_resource_requests())
            .unwrap_or(false)
    }

    pub(super) fn has_pending_image_settlements(&self) -> bool {
        self.world
            .borrow()
            .with_main_document(|parsed| parsed.document.base.has_pending_image_settlements())
            .unwrap_or(false)
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering
    pub(crate) fn finish_rendering_update(&mut self) {
        self.adopt_js_work();
        self.drain_image_settlements();
        self.drain_font_face_settlements();
    }

    fn ingest_document_resource(
        &self,
        document: u32,
        resource_id: usize,
        resolved_url: String,
        bytes: ::dom::request::Bytes,
        info: ::dom::request::ResponseInfo,
    ) {
        let world = self.world.borrow();
        if let Some(mut parsed) = world.document_mut_by_id(document) {
            parsed
                .base_mut()
                .deliver_resource(resource_id, resolved_url, bytes, info);
        }
    }

    fn layout_work_pending(&self) -> bool {
        self.resource_response_pending
            || self.has_pending_document_resources()
            || self
                .world
                .borrow()
                .with_main_document(|parsed| {
                    parsed.document.base.has_changes() || parsed.document.base.is_animating()
                })
                .unwrap_or(false)
            || self.scroll_animation_active()
            || self.css_animation_active()
    }

    // https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
    fn pump_document_resources(&mut self) {
        let arrived = self.resource_response_pending;
        {
            let world = self.world.borrow();
            if let Some(mut parsed) = world.main_document_mut() {
                parsed.base_mut().flush_pending_image_failures();
            }
        }
        self.resource_response_pending = false;
        if arrived {
            self.bump_layout_epoch();
        }
    }

    // https://html.spec.whatwg.org/multipage/links.html#link-type-modulepreload
    pub(super) fn note_modulepreloads(&mut self) {
        let (document, generation, mutation_generation, tree_changed, arrivals, candidates) = {
            let world = self.world.borrow();
            let Some(parsed) = world.main_document() else {
                return;
            };
            let base = parsed.base();
            let generation = parsed.document.tree_generation();
            let mutation_generation = parsed.document.side.mutation_generation;
            let tree_changed = generation != self.modulepreload_generation;
            if !tree_changed && mutation_generation == self.modulepreload_mutation_generation {
                return;
            }
            let document = parsed.id;
            let mut arrivals = Vec::new();
            let mut candidates = Vec::new();
            let mut visited: HashSet<layout::NodeId> = HashSet::new();
            if tree_changed {
                let mut stack: Vec<layout::NodeId> = Vec::new();
                if parsed.document.side.tree_roots_initialized {
                    stack.extend(self.modulepreload_pending_roots.iter().copied());
                    stack.extend(parsed.document.side.added_roots.iter().copied());
                } else {
                    stack.push(base.root_node().id);
                }
                while let Some(id) = stack.pop() {
                    if !visited.insert(id) {
                        continue;
                    }
                    let Some(node) = base.get_node(id) else {
                        continue;
                    };
                    stack.extend(node.children_iter(base.tree()).rev());
                    if crate::dom::tree::is_html_element(base, id, "link") {
                        candidates.push(id);
                    }
                    if let Some(found) = modulepreload_arrival(base, id) {
                        arrivals.push(found);
                    }
                }
            }
            for candidate in &self.modulepreload_candidates {
                if visited.contains(candidate) {
                    continue;
                }
                if let Some(found) = modulepreload_arrival(base, *candidate) {
                    arrivals.push(found);
                }
            }
            (
                document,
                generation,
                mutation_generation,
                tree_changed,
                arrivals,
                candidates,
            )
        };
        self.modulepreload_generation = generation;
        self.modulepreload_mutation_generation = mutation_generation;
        {
            let world = self.world.borrow();
            if tree_changed {
                self.modulepreload_pending_roots
                    .retain(|root| world.owner_document(*root) != Some(document));
            }
            self.modulepreload_candidates
                .retain(|candidate| world.owner_document(*candidate) == Some(document));
        }
        self.modulepreload_candidates.extend(candidates);
        for (element, href) in arrivals {
            if self.modulepreload_links.get(&element) == Some(&href) {
                continue;
            }
            let Ok(url) = Url::parse(&href) else {
                continue;
            };
            self.modulepreload_links.insert(element, href);
            let realm = self.world.borrow().realm_id();
            let inputs = self.with_module_root(Some(element), |this| {
                crate::js::modules::module_fetch_inputs(&this.world.borrow(), url.as_str())
            });
            self.start_module_job(
                realm,
                inputs,
                crate::document::modules::ModuleContinuation::Preload { element },
                Some(element),
                crate::document::modules::ModuleRoot::External(
                    crate::js::modules::ModuleKey::new(
                        url,
                        crate::js::modules::ModuleType::JavaScript,
                    ),
                    None,
                ),
                false,
            );
        }
    }

    // https://html.spec.whatwg.org/multipage/links.html#link-type-stylesheet
    fn note_linked_stylesheets(&mut self) {
        if self.fetched_link_sheets.is_empty() {
            return;
        }
        let (installed, waiting) = {
            let world = self.world.borrow();
            let Some(parsed) = world.main_document() else {
                return;
            };
            let base = parsed.base();
            std::mem::take(&mut self.fetched_link_sheets)
                .into_iter()
                .filter(|link| {
                    crate::dom::tree::is_stylesheet_link(base, *link)
                        && crate::dom::tree::is_connected(base, *link)
                })
                .partition::<Vec<_>, _>(|link| base.node_has_stylesheet(*link))
        };
        self.fetched_link_sheets = waiting;
        for link in installed {
            self.tasks.push(
                crate::task_queue::TaskSource::Networking,
                Task::NodeLoad(link),
            );
        }
    }

    pub(in crate::document) fn settle_js_fetch(
        &mut self,
        id: JsFetchId,
        realm: crate::task_queue::RealmId,
        outcome: Option<DialOutcome>,
    ) {
        self.fire_realm(realm, |js| js.finish_js_fetch(id, outcome));
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-end
    fn fire_document_end(&mut self) {
        let ready_state = self.world.borrow().main_ready_state();
        if ready_state == ReadyState::Complete || self.dom_content_loaded_fired {
            return;
        }
        if ready_state == ReadyState::Loading {
            self.world
                .borrow_mut()
                .set_main_ready_state(ReadyState::Interactive);
            self.fire_js(crate::js::JsRealm::fire_ready_state_change);
            // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-document-write — a write during the "interactive" event opened a new document.
            if self.world.borrow().main_ready_state() != ReadyState::Interactive {
                return;
            }
        }
        // https://html.spec.whatwg.org/multipage/parsing.html#the-end
        self.advance_document_end();
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-end — the deferred script list can still be fetching when the end steps start.
    fn advance_document_end(&mut self) {
        if self.dom_content_loaded_fired {
            return;
        }
        if !self.run_parser_deferred_scripts() {
            self.parser_end_waiting = true;
            return;
        }
        self.parser_end_waiting = false;
        // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-document-write — a script in the deferred list opened a new document.
        if self.world.borrow().main_ready_state() != ReadyState::Interactive {
            return;
        }
        self.dom_content_loaded_fired = true;
        // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — document_end runs after the DOM is complete and before DOMContentLoaded.
        self.run_content_scripts(::extensions::RunAt::DocumentEnd);
        // https://html.spec.whatwg.org/multipage/parsing.html#the-end
        self.fire_js(crate::js::JsRealm::fire_dom_content_loaded);
        // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps — apply the open reset before deciding whether this run still owns the document; otherwise the reset lands after the reopened document's end steps and readiness stays "loading" forever.
        self.adopt_js_work();
        if self.world.borrow().main_ready_state() != ReadyState::Interactive {
            return;
        }
        self.record_event(RendererEvent::Browser(BrowserEvent::DomContentLoaded {
            url: self.url.to_string(),
        }));
        // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#run-time — document_idle runs after DOMContentLoaded.
        self.run_content_scripts(::extensions::RunAt::DocumentIdle);
        // https://html.spec.whatwg.org/multipage/parsing.html#delay-the-load-event
        self.adopt_pending_frames();
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-end — a deferred script fetch settled while the list was waiting; the end steps run in their own task.
    fn finish_deferred_document_end(&mut self) {
        if !self.parser_end_waiting || self.pending_document_end {
            return;
        }
        self.pending_document_end = true;
        self.tasks.push(
            crate::task_queue::TaskSource::DomManipulation,
            Task::DocumentEnd,
        );
    }

    // https://html.spec.whatwg.org/multipage/semantics.html#has-a-style-sheet-that-is-blocking-scripts — media is evaluated by media type only; feature conditions assume a match.
    fn has_script_blocking_stylesheet(&self) -> bool {
        script_blocking_stylesheet_pending(&self.world)
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#execute-the-pending-parsing-blocking-scripts
    fn resume_stylesheet_blocked_scripts(&mut self) {
        self.pump_document_resources();
        if self.has_script_blocking_stylesheet() {
            return;
        }
        if let Some((element, result)) = self.stylesheet_blocked_external.take() {
            self.world.borrow().doc_mut().state.pending_blocking_script = None;
            self.execute_external_classic_script(element, result);
            self.adopt_js_work();
            self.resume_unblocked_parser();
            return;
        }
        if let Some((element, source, line)) = self.stylesheet_blocked_inline.take() {
            self.world.borrow().doc_mut().state.pending_blocking_script = None;
            let filename = self.url.as_str().to_owned();
            // https://html.spec.whatwg.org/multipage/scripting.html#execute-the-script-element
            if self.world.borrow().is_main_document_node(element) {
                self.at_insertion_point(|this| {
                    this.eval_classic(&source, Some(element), line, &filename);
                });
            }
            self.resume_scripts();
            return;
        }
        if let Some(document) = self.streaming_document() {
            let waiting = self
                .world
                .borrow()
                .doc()
                .state
                .pending_parser_script
                .is_some_and(|(pending_document, _, _)| pending_document == document);
            if waiting {
                self.drive_streaming_parser(document);
                return;
            }
        }
        self.finish_deferred_document_end();
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#list-of-scripts-that-will-execute-when-the-document-has-finished-parsing
    fn run_parser_deferred_scripts(&mut self) -> bool {
        if self.running_deferred_scripts {
            return false;
        }
        self.running_deferred_scripts = true;
        let finished = self.run_parser_deferred_scripts_inner();
        self.running_deferred_scripts = false;
        finished
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#list-of-scripts-that-will-execute-when-the-document-has-finished-parsing
    fn run_parser_deferred_scripts_inner(&mut self) -> bool {
        loop {
            let Some(element) = self
                .world
                .borrow()
                .doc()
                .state
                .deferred_parser_scripts
                .front()
                .copied()
            else {
                return true;
            };
            // https://html.spec.whatwg.org/multipage/parsing.html#execute-the-deferred-scripts
            if self.has_script_blocking_stylesheet() {
                return false;
            }
            let Some(finished) = self.run_deferred_classic_script(element) else {
                match self.deferred_module_step(element) {
                    DeferredScriptStep::Waiting => return false,
                    DeferredScriptStep::Skip => {
                        self.pop_deferred_parser_script();
                        continue;
                    }
                    DeferredScriptStep::Dynamic => {
                        self.pop_deferred_parser_script();
                        let run = crate::js::dynamic_script_run_mode(&self.world.borrow(), element);
                        self.queue_dynamic_script(element, run, None);
                        continue;
                    }
                    DeferredScriptStep::Ready(key) => {
                        self.deferred_modules
                            .retain(|module| module.element() != element);
                        self.pop_deferred_parser_script();
                        if self.element_in_document(element) {
                            self.eval_deferred_module(element, &key);
                        }
                        continue;
                    }
                    DeferredScriptStep::ErrorToRethrow(key) => {
                        self.deferred_modules
                            .retain(|module| module.element() != element);
                        self.pop_deferred_parser_script();
                        if self.element_in_document(element) {
                            self.record_event(RendererEvent::ScriptFailed);
                            self.report_module_error(&key);
                            // https://html.spec.whatwg.org/multipage/scripting.html#execute-the-script-block
                            if self.module_script_from_external_file(element) {
                                self.tasks.push(
                                    crate::task_queue::TaskSource::DomManipulation,
                                    crate::document::Task::NodeLoad(element),
                                );
                            }
                        }
                        self.adopt_js_work();
                        continue;
                    }
                    DeferredScriptStep::Failed => {
                        self.deferred_modules
                            .retain(|module| module.element() != element);
                        self.record_event(RendererEvent::ScriptFailed);
                        if self.element_in_document(element) {
                            self.tasks.push(
                                crate::task_queue::TaskSource::DomManipulation,
                                crate::document::Task::NodeError(element),
                            );
                        }
                        self.adopt_js_work();
                        self.pop_deferred_parser_script();
                        continue;
                    }
                }
            };
            if !finished {
                return false;
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#list-of-scripts-that-will-execute-when-the-document-has-finished-parsing
    fn run_deferred_classic_script(&mut self, element: crate::dom::tree::NodeId) -> Option<bool> {
        let result = {
            let world = self.world.borrow();
            match world.doc().state.classic_script_results.get(&element) {
                None => return None,
                Some(crate::js::world::ClassicScriptResult::Pending) => None,
                Some(crate::js::world::ClassicScriptResult::Failed) => Some(None),
                Some(crate::js::world::ClassicScriptResult::Ready { source, filename }) => {
                    Some(Some((source.clone(), filename.clone())))
                }
            }
        };
        let Some(result) = result else {
            return Some(false);
        };
        {
            let world = self.world.borrow();
            let mut doc = world.doc_mut();
            doc.state.deferred_parser_scripts.pop_front();
            doc.state.classic_script_results.remove(&element);
        }
        self.execute_external_classic_script(element, result);
        Some(true)
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#list-of-scripts-that-will-execute-when-the-document-has-finished-parsing
    fn deferred_module_step(&mut self, element: crate::dom::tree::NodeId) -> DeferredScriptStep {
        let Some(crate::js::Script::Module(source)) =
            crate::js::script_at(&self.world.borrow(), element)
        else {
            return DeferredScriptStep::Dynamic;
        };
        let started = self
            .world
            .borrow()
            .with_document(element, |parsed| {
                parsed.document.script_already_started(element)
            })
            .unwrap_or(true);
        if !started {
            if let Some(mut parsed) = self.world.borrow().document_mut(element) {
                parsed.document.mark_script_started(element);
            }
            self.prepare_deferred_module(element, &source);
        }
        match self
            .deferred_modules
            .iter()
            .find(|module| module.element() == element)
        {
            None => DeferredScriptStep::Skip,
            Some(DeferredModule::Waiting { .. }) => DeferredScriptStep::Waiting,
            Some(DeferredModule::Ready { key, .. }) => DeferredScriptStep::Ready(key.clone()),
            Some(DeferredModule::ErrorToRethrow { key, .. }) => {
                DeferredScriptStep::ErrorToRethrow(key.clone())
            }
            Some(DeferredModule::Blocked(_) | DeferredModule::Failed(_)) => {
                DeferredScriptStep::Failed
            }
        }
    }

    fn pop_deferred_parser_script(&mut self) {
        self.world
            .borrow_mut()
            .doc_mut()
            .state
            .deferred_parser_scripts
            .pop_front();
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#list-of-scripts-that-will-execute-in-order-as-soon-as-possible
    pub(super) fn run_in_order_scripts(&mut self) {
        loop {
            let Some(element) = self
                .world
                .borrow()
                .doc()
                .state
                .in_order_scripts
                .front()
                .copied()
            else {
                return;
            };
            let result = {
                let world = self.world.borrow();
                match world.doc().state.classic_script_results.get(&element) {
                    Some(crate::js::world::ClassicScriptResult::Pending) | None => None,
                    Some(crate::js::world::ClassicScriptResult::Failed) => Some(None),
                    Some(crate::js::world::ClassicScriptResult::Ready { source, filename }) => {
                        Some(Some((source.clone(), filename.clone())))
                    }
                }
            };
            let Some(result) = result else {
                return;
            };
            {
                let world = self.world.borrow();
                let mut doc = world.doc_mut();
                doc.state.in_order_scripts.pop_front();
                doc.state.classic_script_results.remove(&element);
            }
            self.execute_external_classic_script(element, result);
        }
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
    // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-the-descendants-of-and-link-a-module-script
    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-currentscript
    pub(super) fn element_in_document(&self, element: crate::dom::tree::NodeId) -> bool {
        let world = self.world.borrow();
        world.is_main_document_node(element)
            && world
                .with_document(element, |parsed| {
                    crate::dom::tree::is_connected(parsed.base(), element)
                })
                .unwrap_or(false)
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#execute-the-script-block
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#ignore-destructive-writes-counter
    pub(super) fn with_neutralized_document<R>(
        &mut self,
        element: crate::dom::tree::NodeId,
        body: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let Some(document) = self.world.borrow().owner_document(element) else {
            return body(self);
        };
        {
            let world = self.world.borrow();
            let mut doc = world.doc_mut();
            doc.state
                .ignore_destructive_writes
                .entry(document)
                .and_modify(|count| *count = count.saturating_add(1))
                .or_insert(std::num::NonZeroUsize::MIN);
        }
        let result = body(self);
        {
            let world = self.world.borrow();
            let mut doc = world.doc_mut();
            let counters = &mut doc.state.ignore_destructive_writes;
            if let Some(count) = counters.get(&document).copied() {
                match std::num::NonZeroUsize::new(count.get() - 1) {
                    Some(rest) => {
                        counters.insert(document, rest);
                    }
                    None => {
                        counters.remove(&document);
                    }
                }
            }
        }
        result
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#execute-the-script-block
    fn module_script_from_external_file(&self, element: crate::dom::tree::NodeId) -> bool {
        matches!(
            crate::js::script_at(&self.world.borrow(), element),
            Some(crate::js::Script::Module(
                crate::js::ScriptElementSource::Src(..)
            ))
        )
    }

    pub(in crate::document) fn with_module_root<R>(
        &mut self,
        element: Option<crate::dom::tree::NodeId>,
        body: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let previous = self.world.borrow().doc().state.module_fetch_root;
        self.world.borrow().doc_mut().state.module_fetch_root = element;
        let result = body(self);
        self.world.borrow().doc_mut().state.module_fetch_root = previous;
        result
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
    // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-an-inline-module-script-graph
    // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-a-module-script-tree
    fn prepare_deferred_module(
        &mut self,
        element: crate::dom::tree::NodeId,
        source: &crate::js::ScriptElementSource,
    ) {
        // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
        if !self.element_in_document(element) {
            return;
        }
        if !self.ensure_js_ok() {
            self.deferred_modules.push(DeferredModule::Failed(element));
            return;
        }
        let realm = self.world.borrow().realm_id();
        match source {
            crate::js::ScriptElementSource::Inline { source: text, line } => {
                let violations = self.inline_script_violations(text, element);
                if !violations.is_empty() {
                    self.fire_csp_violations(element, &violations);
                }
                if net::csp::blocks(&violations) {
                    self.deferred_modules.push(DeferredModule::Blocked(element));
                    return;
                }
                let Ok(name) = Url::parse(&format!("{}#inline-module-{element:?}", self.url))
                else {
                    self.deferred_modules.push(DeferredModule::Failed(element));
                    return;
                };
                let base_url = self
                    .world
                    .borrow()
                    .doc()
                    .base_url
                    .clone()
                    .unwrap_or_else(|| self.url.clone());
                self.deferred_modules
                    .push(DeferredModule::Waiting { element });
                let inputs = self.with_module_root(Some(element), |this| {
                    crate::js::modules::module_fetch_inputs(&this.world.borrow(), name.as_str())
                });
                self.start_module_job(
                    realm,
                    inputs,
                    ModuleContinuation::Deferred { element },
                    Some(element),
                    ModuleRoot::Inline {
                        name,
                        source: text.clone(),
                        base_url,
                        line: *line,
                    },
                    true,
                );
            }
            crate::js::ScriptElementSource::Src(src, blob) => {
                match self.resolve_script_url(&self.base_url(), src) {
                    Ok(url) => {
                        let violations = self.script_url_violations(&url, element);
                        if !violations.is_empty() {
                            self.fire_csp_violations(element, &violations);
                        }
                        if net::csp::blocks(&violations) {
                            self.deferred_modules.push(DeferredModule::Blocked(element));
                            return;
                        }
                        self.deferred_modules
                            .push(DeferredModule::Waiting { element });
                        let inputs = self.with_module_root(Some(element), |this| {
                            crate::js::modules::module_fetch_inputs(
                                &this.world.borrow(),
                                url.as_str(),
                            )
                        });
                        self.start_module_job(
                            realm,
                            inputs,
                            ModuleContinuation::Deferred { element },
                            Some(element),
                            ModuleRoot::External(
                                crate::js::modules::ModuleKey::new(
                                    url,
                                    crate::js::modules::ModuleType::JavaScript,
                                ),
                                blob.clone(),
                            ),
                            true,
                        );
                    }
                    Err(_) => self.deferred_modules.push(DeferredModule::Failed(element)),
                }
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#report-an-exception
    fn report_module_error(&mut self, key: &crate::js::modules::ModuleKey) {
        let realm = self.world.borrow().realm_id();
        if let Some(js) = self.realm_js(realm) {
            js.report_module_error(key);
        }
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#run-a-module-script
    fn eval_deferred_module(
        &mut self,
        element: crate::dom::tree::NodeId,
        key: &crate::js::modules::ModuleKey,
    ) {
        let external = self.module_script_from_external_file(element);
        match self.with_neutralized_document(element, |this| this.eval_module_script(element, key))
        {
            // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-the-descendants-of-and-link-a-module-script
            Err(crate::js::ModuleEvalError::Link) => {
                self.record_event(RendererEvent::ScriptFailed);
                // https://html.spec.whatwg.org/multipage/scripting.html#execute-the-script-block
                if external {
                    self.fire_js(|js| js.fire_node_load(element));
                }
            }
            Err(crate::js::ModuleEvalError::Runtime) => {
                self.record_event(RendererEvent::ScriptFailed);
                // https://html.spec.whatwg.org/multipage/scripting.html#execute-the-script-block
                if external {
                    self.fire_js(|js| js.fire_node_load(element));
                }
            }
            // https://html.spec.whatwg.org/multipage/scripting.html#execute-the-script-block
            Ok(()) => {
                if external {
                    self.fire_js(|js| js.fire_node_load(element));
                }
            }
            Err(crate::js::ModuleEvalError::Pending) => {
                // https://html.spec.whatwg.org/multipage/scripting.html#execute-the-script-block
                if external {
                    self.fire_js(|js| js.fire_node_load(element));
                }
                self.pending_module_evals.push(PendingModuleEval {
                    element,
                    key: key.clone(),
                });
            }
        }
        self.adopt_js_work();
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#run-a-module-script
    pub(super) fn retry_pending_module_evals(&mut self) {
        if self.pending_module_evals.is_empty() {
            return;
        }
        let pending = std::mem::take(&mut self.pending_module_evals);
        for eval in pending {
            match self.eval_module_script(eval.element, &eval.key) {
                // https://html.spec.whatwg.org/multipage/scripting.html#execute-the-script-block — the load event already fired when evaluation started.
                Err(crate::js::ModuleEvalError::Link | crate::js::ModuleEvalError::Runtime) => {
                    self.record_event(RendererEvent::ScriptFailed);
                }
                Ok(()) => {}
                Err(crate::js::ModuleEvalError::Pending) => {
                    self.pending_module_evals.push(eval);
                }
            }
        }
        self.adopt_js_work();
        self.maybe_finish_document_end();
    }

    // https://html.spec.whatwg.org/multipage/semantics.html#attr-meta-http-equiv-refresh
    fn start_declarative_refresh(&mut self, value: &str) {
        if self.refresh.is_scheduled()
            || self
                .world
                .borrow()
                .doc()
                .sandbox
                .contains(crate::protocol::SandboxFlag::AutomaticFeatures)
        {
            return;
        }
        let document_url = self.world.borrow().doc().document_url.clone();
        let Some((target, delay)) = parse_declarative_refresh(value, &document_url) else {
            return;
        };
        self.refresh.schedule(target, delay);
        self.arm_refresh();
    }

    // https://html.spec.whatwg.org/multipage/semantics.html#attr-meta-http-equiv-refresh
    fn arm_refresh(&mut self) {
        if !self.load_fired {
            return;
        }
        let mut refresh = std::mem::take(&mut self.refresh);
        refresh.arm(|delay| self.schedule_timer(delay));
        self.refresh = refresh;
    }

    fn fire_refresh(&mut self, target: &Url) {
        let mut navigation = FrameNavigation::get(
            crate::js::NavigationTarget::Target(crate::protocol::TargetName::Current),
            target.to_string(),
        );
        // https://html.spec.whatwg.org/multipage/document-lifecycle.html#shared-declarative-refresh-steps — Chromium adds an entry for a delay over one second; this follows the spec.
        navigation.replace = true;
        self.world.borrow_mut().queue_frame_navigation(navigation);
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-end
    pub(crate) fn check_load(&mut self) -> bool {
        // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#closing-the-input-stream — `document.close()` finished the tokenizer inside a script; the end steps still belong to the document.
        let pending_end = {
            let world = self.world.borrow();
            world
                .main_document_id()
                .filter(|document| world.doc().state.parser_end_pending.contains(document))
        };
        if let Some(document) = pending_end {
            self.finish_streaming_document(document);
        }
        self.check_load_inner(LoadCheck::AfterDocumentClose)
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-end
    fn check_load_after_task(&mut self) -> bool {
        self.check_load_inner(LoadCheck::EndOfTask)
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#the-end
    fn check_load_inner(&mut self, check: LoadCheck) -> bool {
        if check == LoadCheck::AfterDocumentClose && self.load_fired && !self.layout_work_pending()
        {
            self.note_linked_stylesheets();
            self.drain_image_settlements();
            self.drain_font_face_settlements();
        } else {
            self.pump_document_resources();
            match check {
                // https://html.spec.whatwg.org/multipage/images.html#update-the-image-data
                LoadCheck::AfterDocumentClose => self.settle_layout_and_drain(),
                LoadCheck::EndOfTask => {
                    if let Some(mut parsed) = self.world.borrow().main_document_mut() {
                        parsed.document.base.take_redraw_requested();
                    }
                    self.drain_image_settlements();
                    self.drain_font_face_settlements();
                }
            }
            self.drain_document_resources();
        }
        if !self.world.borrow().doc().parser_active {
            self.tasks.append(&mut self.deferred_image_events);
            self.tasks.append(&mut self.csp.pending_events);
        }
        if self.load_fired {
            return false;
        }
        if self.loading_stopped {
            return false;
        }
        // https://html.spec.whatwg.org/multipage/webappapis.html#run-a-module-script
        if !self.dom_content_loaded_fired
            && self
                .world
                .borrow()
                .with_main_document(|parsed| !parsed.xml_document)
                .unwrap_or(false)
        {
            return false;
        }
        // https://html.spec.whatwg.org/multipage/parsing.html#execute-the-deferred-scripts
        if self.parser_end_waiting {
            return false;
        }
        if check == LoadCheck::EndOfTask
            && self
                .world
                .borrow()
                .with_main_document(|parsed| parsed.document.base.has_changes())
                .unwrap_or(false)
        {
            return false;
        }
        if self.world.borrow().main_ready_state() == ReadyState::Loading {
            return false;
        }
        if self.load_delayed() {
            return false;
        }
        // https://html.spec.whatwg.org/multipage/webappapis.html#event-loop-processing-model — UA task-queue choice: timers already due run before the queued load event.
        if self.timers.has_due(self.world.borrow().runtime.now())
            || self.tasks.has_source(crate::task_queue::TaskSource::Timer)
        {
            return false;
        }
        self.complete_ready_state();
        self.attempt_scroll_restore(crate::scroll_position::RestoreAttempt::Final);
        self.load_fired = true;
        self.arm_refresh();
        self.record_event(RendererEvent::Browser(BrowserEvent::Load {
            url: self.url.to_string(),
        }));
        self.fire_js(crate::js::JsRealm::fire_load);
        // https://html.spec.whatwg.org/multipage/document-lifecycle.html#completely-finish-loading
        self.world.borrow().doc_mut().finish_loading();
        // https://w3c.github.io/navigation-timing/#marking-navigation-timing
        if self.js.get().is_some() {
            self.fire_js(crate::js::JsRealm::fire_navigation_timing_entry);
        } else {
            let mut world = self.world.borrow_mut();
            let now = world.hr_now();
            world.handles.pending_timings.end_load_event(now);
        }
        self.adopt_js_work();
        true
    }

    fn set_ready_state(&mut self, state: ReadyState) {
        if self.world.borrow().main_ready_state() == state {
            return;
        }
        self.world.borrow_mut().set_main_ready_state(state);
        self.fire_js(crate::js::JsRealm::fire_ready_state_change);
    }

    fn complete_ready_state(&mut self) {
        self.set_ready_state(ReadyState::Complete);
    }

    fn held_subresource(
        &self,
        request: &::dom::request::Request,
        destination: Option<net::csp::Destination>,
    ) -> Option<HeldSubresource> {
        // https://w3c.github.io/webappsec-subresource-integrity/#does-response-match-metadatalist — the network checks the bytes against the metadata.
        if request.integrity.is_some() {
            return None;
        }
        let url = &request.url;
        // https://w3c.github.io/FileAPI/#blob-url-entry — a blob URL names bytes the document already holds, so it never reaches the network.
        if url.scheme() == "blob"
            && let Some(record) = self.world.borrow().object_url(url.as_str())
        {
            return Some(HeldSubresource::Blob(record));
        }
        if destination.is_some_and(net::csp::Destination::settles_as_image) {
            return None;
        }
        self.subresource_bytes
            .get(&(url.clone(), request.crossorigin))
            .map(HeldSubresource::Delivered)
    }

    fn deliver_held_subresource(
        &mut self,
        held: HeldSubresource,
        request: DocumentResourceRequest,
    ) {
        let DeliveredSubresource {
            bytes,
            charset,
            final_url,
            origin_clean,
        } = match held {
            HeldSubresource::Blob(record) => {
                // https://w3c.github.io/FileAPI/#blob-url-entry — the entry's type is the response's Content-Type.
                if request.destination == Some(net::csp::Destination::Object) {
                    let headers = [("content-type".to_owned(), record.content_type.clone())];
                    if !self.object_resource_is_image(request.node, &headers, &record.contents) {
                        self.fail_document_resource(request);
                        return;
                    }
                }
                DeliveredSubresource {
                    charset: crate::sniff::charset_from_content_type(&record.content_type),
                    bytes: ::dom::request::Bytes::from(record.contents),
                    final_url: request.key.url.clone(),
                    origin_clean: false,
                }
            }
            HeldSubresource::Delivered(delivered) => delivered,
        };
        self.resource_response_pending = true;
        self.ingest_document_resource(
            request.document,
            request.resource_id,
            final_url.to_string(),
            bytes,
            ::dom::request::ResponseInfo {
                origin_clean,
                charset,
            },
        );
        if request.destination == Some(net::csp::Destination::StyleSheet) {
            self.stylesheet_delivered(request.key.url.as_str(), request.node);
        }
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#speculative-html-parsing
    fn blocking_script_foreign_depth(&self) -> Option<usize> {
        let world = self.world.borrow();
        let blocking = world.doc().state.pending_blocking_script?;
        world
            .with_main_document(|parsed| {
                let base = parsed.base();
                if !crate::dom::tree::is_connected(base, blocking) {
                    return None;
                }
                let mut depth = 0_usize;
                let mut current = base.get_node(blocking).and_then(|node| node.parent);
                while let Some(ancestor) = current {
                    let Some(node) = base.get_node(ancestor) else {
                        break;
                    };
                    if let Some(el) = node.element_data()
                        && matches!(el.name.local.as_ref(), "svg" | "math")
                    {
                        depth += 1;
                    }
                    current = node.parent;
                }
                Some(depth)
            })
            .flatten()
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#speculative-html-parsing
    fn preload_pending_stylesheets(&mut self, document: u32) {
        let Some(foreign_depth) = self.blocking_script_foreign_depth() else {
            return;
        };
        let candidates = self::parser::scan_preloads(&self.world, document, foreign_depth);
        if candidates.is_empty() {
            return;
        }
        let (env_type, encoding, has_base_url) = {
            let world = self.world.borrow();
            let env_type = world
                .with_main_document(|parsed| stylesheet_env_type(parsed.base()))
                .unwrap_or_else(|| "screen".to_owned());
            (
                env_type,
                world.main_character_set(),
                world.doc().base_url.is_some(),
            )
        };
        for candidate in candidates {
            if !media_list_type_matches(candidate.media.as_deref(), &env_type) {
                continue;
            }
            let base = if has_base_url {
                self.base_url()
            } else if let Some(base_href) = candidate.base_href.as_deref() {
                ::dom::encoding_parse_url(base_href, &self.url, encoding)
                    .unwrap_or_else(|| self.base_url())
            } else {
                self.base_url()
            };
            let Some(url) = ::dom::encoding_parse_url(&candidate.href, &base, encoding) else {
                continue;
            };
            if !matches!(url.scheme(), "http" | "https") {
                continue;
            }
            let crossorigin = candidate
                .crossorigin
                .as_deref()
                .map(::dom::request::CorsSetting::parse);
            let key = (url.clone(), crossorigin);
            if self.subresource_bytes.get(&key).is_some()
                || !self.preloaded_stylesheets.insert(key.clone())
            {
                continue;
            }
            // https://w3c.github.io/webappsec-csp/#should-block-request — skip preloading when any CSP rule triggers so the real element handles reporting and blocking.
            if !self
                .subresource_violations(&url, net::csp::Destination::StyleSheet)
                .is_empty()
            {
                continue;
            }
            let (policy, _) = subresource_request(
                ::dom::request::RequestKind::Stylesheet,
                crate::protocol::cross_origin(crossorigin),
            );
            let req_policy = candidate
                .referrer_policy
                .as_deref()
                .and_then(::dom::request::ReferrerPolicy::parse);
            let (referrer, referrer_policy) = self.document_resource_referrer(None, req_policy);
            let mut dial = QueuedDial::new(
                DialContext::PreloadStylesheet { key: key.clone() },
                policy,
                &url,
                &self.dial_initiator(),
            );
            dial.req.referrer = referrer;
            dial.req.referrer_policy = referrer_policy;
            dial.req.csp = Some(Box::new(
                self.redirect_gate(net::csp::Destination::StyleSheet),
            ));
            self.in_flight_preloads.insert(key, Vec::new());
            self.queue_dial(dial);
        }
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#speculative-html-parsing
    fn finish_preload_stylesheet(
        &mut self,
        key: SubresourceKey,
        outcome: &DialOutcome,
        redirected: bool,
        cors_clean: bool,
        timing: DialTiming,
    ) {
        let waiters = self.in_flight_preloads.remove(&key).unwrap_or_default();
        let blocked = redirected
            && self.response_url_blocked(
                &outcome.final_url,
                &key.0,
                net::csp::Destination::StyleSheet,
                None,
            );
        let body = match &outcome.body {
            crate::protocol::ResponseBody::Bytes(body) => Some(body.as_slice()),
            crate::protocol::ResponseBody::Undecodable
            | crate::protocol::ResponseBody::Streamed(_) => None,
        };
        if !blocked {
            self.queue_resource_timing(
                &key.0,
                outcome,
                "link",
                timing,
                body.map_or(0, |body| body.len() as u64),
            );
        }
        let succeeded = !blocked && (200..300).contains(&outcome.status) && body.is_some();
        if !succeeded {
            if waiters.is_empty() {
                self.failed_preloads.insert(key);
            } else {
                for (request, _delay) in waiters {
                    self.fail_document_resource(request);
                }
            }
            return;
        }
        let origin_clean = cors_clean || !outcome.crossed_origin;
        // https://w3c.github.io/webappsec-referrer-policy/#integration-with-css
        let inherited = self
            .world
            .borrow()
            .doc()
            .policy
            .referrer_policy
            .unwrap_or_default();
        let policy = net::ReferrerPolicy::from_header(
            outcome
                .headers
                .iter()
                .filter(|(name, _)| name.eq_ignore_ascii_case("referrer-policy"))
                .map(|(_, value)| value.as_str()),
        )
        .unwrap_or(inherited);
        self.style_policies
            .insert(outcome.final_url.to_string(), policy);
        if key.0 != outcome.final_url {
            self.style_policies.insert(key.0.to_string(), policy);
        }
        let shared = ::dom::request::Bytes::from(body.unwrap_or_default().to_vec());
        let charset = outcome
            .headers
            .iter()
            .find(|(name, _)| name.eq_ignore_ascii_case("content-type"))
            .and_then(|(_, value)| crate::sniff::charset_from_content_type(value));
        let delivered = DeliveredSubresource {
            bytes: shared,
            charset,
            final_url: outcome.final_url.clone(),
            origin_clean,
        };
        self.subresource_bytes.insert(key, delivered.clone());
        for (request, _delay) in waiters {
            if self.link_sheet_request_superseded(&request) {
                self.fail_document_resource(request);
            } else {
                self.deliver_held_subresource(
                    HeldSubresource::Delivered(delivered.clone()),
                    request,
                );
            }
        }
    }

    fn fail_preload_stylesheet(&mut self, key: &SubresourceKey) {
        if let Some(waiters) = self.in_flight_preloads.remove(key) {
            if waiters.is_empty() {
                self.failed_preloads.insert(key.clone());
            } else {
                for (request, _delay) in waiters {
                    self.fail_document_resource(request);
                }
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data — the fetch starts in a microtask, so a request that the same script replaced is never sent.
    fn image_request_unawaited(&self, request: &::dom::request::Request) -> bool {
        request.kind == ::dom::request::RequestKind::Image
            && self
                .world
                .borrow()
                .main_document_mut()
                .is_some_and(|mut parsed| {
                    parsed
                        .document
                        .base
                        .forget_unawaited_image_request(&layout::ImageKey::of(request))
                })
    }

    fn drain_document_resources(&mut self) {
        let mut queued: VecDeque<(u32, layout::ResourceRequest)> = VecDeque::new();
        loop {
            let taken: Vec<(u32, layout::ResourceRequest)> = {
                let world = self.world.borrow();
                world.main_document_mut().map_or_default(|mut parsed| {
                    let doc_id = parsed.id;
                    parsed
                        .document
                        .base
                        .take_resource_requests()
                        .into_iter()
                        .map(|request| (doc_id, request))
                        .collect()
                })
            };
            queued.extend(taken);
            let Some((document, fetch)) = queued.pop_front() else {
                break;
            };
            self.dispatch_document_resource(document, fetch);
        }
    }

    fn dispatch_document_resource(&mut self, document: u32, fetch: layout::ResourceRequest) {
        if self.image_request_unawaited(&fetch.request) {
            return;
        }
        let fetch_id = self.next_document_resource_id;
        self.next_document_resource_id = self.next_document_resource_id.wrapping_add(1).max(1);
        let incoming = fetch.request;
        let element = incoming.node;
        let (policy, destination) = subresource_request(
            incoming.kind,
            crate::protocol::cross_origin(incoming.crossorigin),
        );
        // https://html.spec.whatwg.org/multipage/links.html#link-type-stylesheet
        if destination == Some(net::csp::Destination::StyleSheet)
            && let Some(link) = element
        {
            self.start_link_sheet_request(link, fetch_id);
        }
        let held = self.held_subresource(&incoming, destination);
        let key = layout::ImageKey::of(&incoming);
        let image_initiator = self.image_initiator(element);
        let request = DocumentResourceRequest {
            id: fetch_id,
            document,
            resource_id: fetch.id,
            key,
            node: element,
            destination,
        };
        // https://html.spec.whatwg.org/multipage/semantics.html#has-a-style-sheet-that-is-blocking-scripts
        if destination == Some(net::csp::Destination::StyleSheet) {
            self.track_pending_stylesheet(
                incoming.url.as_str(),
                element,
                incoming.style_sheet.as_ref().map(url::Url::as_str),
            );
        }
        // https://w3c.github.io/webappsec-csp/#should-block-request
        if let Some(destination) = destination {
            let mut violations = self.subresource_violations(&incoming.url, destination);
            // https://w3c.github.io/webappsec-csp/#report-violation — bytes already delivered were reported when they were fetched; only a policy added since can block them.
            if matches!(held, Some(HeldSubresource::Delivered(_))) {
                violations
                    .retain(|violation| violation.disposition == net::csp::Disposition::Enforce);
            }
            let target = element.or_else(|| self.document_node());
            if !violations.is_empty()
                && let Some(target) = target
            {
                self.fire_csp_violations(target, &violations);
            }
            if net::csp::blocks(&violations) {
                self.fail_document_resource(request);
                return;
            }
        }
        if let Some(held) = held {
            self.deliver_held_subresource(held, request);
            return;
        }
        if destination == Some(net::csp::Destination::StyleSheet) && incoming.integrity.is_none() {
            let preload_key = (incoming.url.clone(), incoming.crossorigin);
            if self.failed_preloads.remove(&preload_key) {
                self.fail_document_resource(request);
                return;
            }
            if let Some(waiters) = self.in_flight_preloads.get_mut(&preload_key) {
                waiters.push((request, self.load_delay.guard()));
                return;
            }
        }
        let (referrer, referrer_policy) = self
            .document_resource_referrer(incoming.style_sheet.clone(), request.key.referrer_policy);
        let mut dial = QueuedDial::new(
            DialContext::DocumentResource {
                id: fetch_id,
                destination,
            },
            policy,
            &incoming.url,
            &self.dial_initiator(),
        );
        self.resource_requests.insert(fetch_id, request);
        dial.req.image_initiator = image_initiator;
        dial.req.integrity = incoming.integrity;
        dial.req.referrer = referrer;
        dial.req.referrer_policy = referrer_policy;
        dial.req.csp = destination.map(|destination| Box::new(self.redirect_gate(destination)));
        self.queue_dial(dial);
    }

    // https://www.w3.org/TR/mixed-content/#upgrade-algorithm — an img in a picture element or with srcset loads as an imageset request.
    fn image_initiator(&self, element: Option<crate::dom::tree::NodeId>) -> net::ImageInitiator {
        let is_imageset = element.is_some_and(|element| {
            let world = self.world.borrow();
            let Some(parsed) = world.document(element) else {
                return false;
            };
            let base = parsed.base();
            crate::dom::tree::is_html_element(base, element, "img")
                && (crate::dom::tree::attr(base, element, "srcset").is_some()
                    || crate::dom::tree::ancestor_chain(base, element)
                        .iter()
                        .any(|ancestor| {
                            crate::dom::tree::is_html_element(base, *ancestor, "picture")
                        }))
        });
        if is_imageset {
            net::ImageInitiator::Imageset
        } else {
            net::ImageInitiator::Standard
        }
    }

    // https://fetch.spec.whatwg.org/#concept-request-initiator
    fn document_resource_referrer(
        &self,
        style_sheet: Option<url::Url>,
        request_policy: Option<::dom::request::ReferrerPolicy>,
    ) -> (crate::protocol::ReferrerRequest, net::ReferrerPolicy) {
        if let Some(sheet) = style_sheet {
            // https://w3c.github.io/webappsec-referrer-policy/#integration-with-css
            // https://drafts.csswg.org/css-values-5/#apply-request-modifiers-from-url-value
            let policy = request_policy
                .map(crate::protocol::referrer_policy)
                .or_else(|| self.style_policies.get(sheet.as_str()).copied())
                .or(self.world.borrow().doc().policy.referrer_policy)
                .unwrap_or_default();
            (crate::protocol::ReferrerRequest::Url(sheet), policy)
        } else {
            // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#referrer-policy-attribute
            let policy = request_policy
                .map(crate::protocol::referrer_policy)
                .or(self.world.borrow().doc().policy.referrer_policy)
                .unwrap_or_default();
            (
                crate::protocol::ReferrerRequest::Client {
                    url: self.referrer_url(),
                },
                policy,
            )
        }
    }

    fn fail_document_resource(&mut self, request: DocumentResourceRequest) {
        let superseded = self.link_sheet_request_superseded(&request);
        let DocumentResourceRequest {
            document,
            resource_id,
            key,
            node,
            destination,
            ..
        } = request;
        self.resource_response_pending = true;
        if superseded {
            let world = self.world.borrow();
            if let Some(mut parsed) = world.document_mut_by_id(document) {
                parsed.base_mut().fail_resource(
                    resource_id,
                    key.url.to_string(),
                    "superseded".to_owned(),
                );
            }
        } else {
            // https://html.spec.whatwg.org/multipage/links.html#link-type-stylesheet — Chromium and WPT keep an empty sheet for a link that failed; the spec gives it none.
            self.ingest_document_resource(
                document,
                resource_id,
                String::new(),
                ::dom::request::Bytes::new(),
                ::dom::request::ResponseInfo {
                    origin_clean: false,
                    charset: None,
                },
            );
        }
        // https://html.spec.whatwg.org/multipage/semantics.html#has-a-style-sheet-that-is-blocking-scripts
        if destination == Some(net::csp::Destination::StyleSheet) {
            self.stylesheet_settled(key.url.as_str(), node);
        }
        if superseded || destination.is_some_and(net::csp::Destination::settles_as_image) {
            return;
        }
        if let Some(node) = node {
            if destination == Some(net::csp::Destination::StyleSheet) {
                self.link_sheet_requests.remove(&node);
            }
            self.tasks.push(
                crate::task_queue::TaskSource::Networking,
                Task::NodeError(node),
            );
        }
    }

    pub(crate) fn redirect_gate(&self, destination: net::csp::Destination) -> crate::RedirectGate {
        let world = self.world.borrow();
        let doc = world.doc();
        crate::RedirectGate::new(doc.policy.csp.clone(), &doc.origin, destination)
    }

    fn note_frame_redirect(
        &mut self,
        embedder: FrameId,
        gate: &crate::RedirectGate,
        final_url: &Url,
        request_url: &Url,
    ) -> bool {
        let violations = gate.redirected_violations(&self.url, final_url, request_url);
        let blocked = net::csp::blocks(&violations);
        if !violations.is_empty() {
            self.csp.embedder_reports.push((embedder, violations));
        }
        blocked
    }

    // https://w3c.github.io/webappsec-cspee/#origin-allowed
    fn allow_csp_from_allows(headers: &[(String, String)], request_origin: &url::Origin) -> bool {
        let Some(value) = net::combined_header_in(headers, "allow-csp-from") else {
            return false;
        };
        let value = value.trim();
        value == "*" || Url::parse(value).is_ok_and(|url| url.origin() == *request_origin)
    }

    // https://w3c.github.io/webappsec-csp/#should-navigation-response-to-navigation-request-of-type-in-target-be-blocked-by-content-security-policy
    fn note_frame_ancestors_block(
        &mut self,
        embedder: Option<FrameId>,
        child_url: &Url,
        policy: &net::csp::List,
        ancestors: &[Url],
    ) -> bool {
        if embedder.is_none() {
            return false;
        }
        let violations = policy.check_frame_ancestors(child_url, ancestors);
        let blocked = net::csp::blocks(&violations);
        if !violations.is_empty() {
            self.queue_csp_reports(&violations);
        }
        if blocked {
            self.load_error_document(child_url);
        }
        blocked
    }

    pub(crate) fn take_embedder_csp_reports(&mut self) -> Vec<(FrameId, Vec<net::csp::Violation>)> {
        std::mem::take(&mut self.csp.embedder_reports)
    }

    // https://www.w3.org/TR/upgrade-insecure-requests/#upgrade-request
    fn report_upgraded_redirect_violations(
        &mut self,
        pre_upgrade_url: &Url,
        request_url: &Url,
        destination: net::csp::Destination,
    ) {
        let violations: Vec<_> = {
            let world = self.world.borrow();
            let doc = world.doc();
            doc.policy
                .csp
                .check_redirected_request(
                    &doc.origin,
                    &doc.document_url,
                    pre_upgrade_url,
                    request_url,
                    destination,
                )
                .into_iter()
                .filter(|v| v.disposition == net::csp::Disposition::Report)
                .collect()
        };
        if !violations.is_empty()
            && let Some(target) = self.document_node()
        {
            self.fire_csp_violations(target, &violations);
        }
    }

    // https://w3c.github.io/webappsec-csp/#should-block-response
    pub(in crate::document) fn response_url_blocked(
        &mut self,
        final_url: &Url,
        request_url: &Url,
        destination: net::csp::Destination,
        target: Option<crate::dom::tree::NodeId>,
    ) -> bool {
        let violations = {
            let world = self.world.borrow();
            let doc = world.doc();
            doc.policy.csp.check_redirected_request(
                &doc.origin,
                &doc.document_url,
                final_url,
                request_url,
                destination,
            )
        };
        if !violations.is_empty()
            && let Some(target) = target.or_else(|| self.document_node())
        {
            self.fire_csp_violations(target, &violations);
        }
        net::csp::blocks(&violations)
    }

    pub(in crate::document) fn subresource_violations(
        &self,
        url: &Url,
        destination: net::csp::Destination,
    ) -> Vec<net::csp::Violation> {
        let world = self.world.borrow();
        let doc = world.doc();
        doc.policy.csp.check_request(net::csp::RequestCheck {
            origin: &doc.origin,
            document_url: &doc.document_url,
            request_url: url,
            destination,
            script: None,
        })
    }

    fn queue_image_event(&mut self, event: Task) {
        if self.world.borrow().doc().parser_active {
            self.deferred_image_events
                .push_back((crate::task_queue::TaskSource::DomManipulation, event));
        } else {
            self.tasks
                .push(crate::task_queue::TaskSource::DomManipulation, event);
        }
    }

    // https://html.spec.whatwg.org/multipage/images.html#update-the-image-data
    fn drain_image_settlements(&mut self) {
        let settlements = {
            let world = self.world.borrow();
            let Some(mut parsed) = world.main_document_mut() else {
                return;
            };
            parsed.document.base.take_image_settlements()
        };
        let mut settled_image = false;
        for settlement in settlements {
            let element = settlement.node;
            match settlement.outcome {
                layout::ImageOutcome::Started { delays_load_event } => {
                    if delays_load_event {
                        let delay = self.load_delay.guard();
                        self.image_load_delays.insert(element, delay);
                    } else {
                        self.image_load_delays.remove(&element);
                    }
                }
                layout::ImageOutcome::Loaded => {
                    let delay = self.load_delay.guard();
                    self.image_load_delays.remove(&element);
                    self.queue_image_event(Task::ImageLoad(element, delay));
                    settled_image = true;
                }
                layout::ImageOutcome::Failed => {
                    let delay = self.load_delay.guard();
                    self.image_load_delays.remove(&element);
                    self.queue_image_event(Task::ImageError(element, delay));
                    settled_image = true;
                }
                layout::ImageOutcome::Aborted => {
                    self.image_load_delays.remove(&element);
                }
            }
        }
        if settled_image {
            self.bump_layout_epoch();
        }
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element:potentially-delays-the-load-event
    pub(crate) fn mark_frame_load_pending(&mut self, container: crate::dom::tree::NodeId) {
        let delay = if self.world.borrow().frame_was_lazy_loaded(container) {
            LoadDelayGuard::without_delay()
        } else {
            self.load_delay.guard()
        };
        self.frame_loads.start(container, delay);
    }

    pub(crate) fn pending_frame_loads(&self) -> Vec<crate::dom::tree::NodeId> {
        self.frame_loads.pending()
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#completely-finish-loading — "If container is an iframe element, then queue an element task on the DOM manipulation task source given container to run the iframe load event steps given container."
    pub(crate) fn finish_frame_load(&mut self, container: crate::dom::tree::NodeId) -> bool {
        let Some(delay) = self.frame_loads.take_pending(container) else {
            return false;
        };
        // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element:html-element-insertion-steps
        let already_fired = self
            .world
            .borrow()
            .doc_mut()
            .insertion_load_fired
            .remove(&container);
        if !already_fired {
            self.frame_loads.queue_event(container, delay);
        }
        true
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#iframe-load-event-steps
    fn run_frame_load(&mut self, container: crate::dom::tree::NodeId) {
        let Some(frame) = self.world.borrow().frame_for_container(container) else {
            return;
        };
        let child = self.world.borrow().frame_world(frame);
        let child_doc = if let Some(child) = &child {
            let child_ref = child.borrow();
            let mut doc = child_ref.doc_mut();
            if doc.state.iframe_load == crate::js::world::IframeLoadState::Muted {
                return;
            }
            doc.state.iframe_load = crate::js::world::IframeLoadState::InProgress;
            doc.document
        } else {
            None
        };
        self.fire_node_load(container);
        if let Some(child) = &child {
            let child_ref = child.borrow();
            let mut doc = child_ref.doc_mut();
            if doc.document == child_doc
                && doc.state.iframe_load == crate::js::world::IframeLoadState::InProgress
            {
                doc.state.iframe_load = crate::js::world::IframeLoadState::Idle;
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#destroy-a-child-navigable
    // https://html.spec.whatwg.org/multipage/parsing.html#the-end — Chromium looks for the end of the load when it detaches a frame, so a page that inserts the frame again in the same task still loads
    pub(crate) fn frame_removed(&mut self, container: crate::dom::tree::NodeId) {
        let removed = self.frame_loads.take_pending(container);
        let was_pending = removed.is_some();
        drop(removed);
        if was_pending && !self.load_delay.is_pending() && self.dom_content_loaded_fired {
            self.load_undelayed = true;
        }
    }

    pub(crate) fn cancel_frame_load(&mut self, container: crate::dom::tree::NodeId) {
        let _ = self
            .world
            .borrow()
            .doc_mut()
            .insertion_load_fired
            .remove(&container);
        self.world
            .borrow()
            .doc_mut()
            .state
            .lazy_frames
            .forget(container);
        let _ = self.frame_loads.take_pending(container);
    }

    pub(in crate::document) fn record_event(&mut self, event: RendererEvent) {
        if self.events.len() >= MAX_PENDING_EVENTS && !evict_oldest_diagnostic(&mut self.events) {
            if !event.is_diagnostic() {
                self.events_dropped += 1;
            }
            return;
        }
        let seq = self.event_seq.get();
        self.event_seq.set(seq.wrapping_add(1));
        self.events.push_back((seq, event));
    }
}

fn modulepreload_arrival(
    base: layout::DocRef<'_>,
    id: layout::NodeId,
) -> Option<(crate::dom::tree::NodeId, String)> {
    if !crate::dom::tree::is_html_element(base, id, "link")
        || !crate::dom::tree::is_connected(base, id)
    {
        return None;
    }
    let rel = crate::dom::tree::attr(base, id, "rel").unwrap_or("");
    if !rel
        .split_ascii_whitespace()
        .any(|token| token.eq_ignore_ascii_case("modulepreload"))
    {
        return None;
    }
    let url = crate::dom::tree::attr(base, id, "href").and_then(|href| base.resolve_url(href))?;
    Some((id, url.to_string()))
}

fn evict_oldest_diagnostic(events: &mut VecDeque<(u64, RendererEvent)>) -> bool {
    let Some(index) = events.iter().position(|(_, event)| event.is_diagnostic()) else {
        return false;
    };
    events.remove(index).is_some()
}

fn html_needs_realm(parsed: crate::documents::ParsedRef<'_>) -> bool {
    let base = parsed.base();
    let mut stack = vec![base.root_node().id];
    while let Some(id) = stack.pop() {
        let Some(node) = base.get_node(id) else {
            continue;
        };
        if crate::dom::tree::is_html_element(base, id, "script") {
            return true;
        }
        if let Some(element) = node.data.downcast_element()
            && element.attrs.iter().any(|attribute| {
                attribute.name.prefix.as_ref().is_none()
                    && attribute.name.ns.as_str().is_empty()
                    && crate::dom::tree::is_handler_attribute_name(attribute.name.local.as_str())
            })
        {
            return true;
        }
        stack.extend(node.children_iter(base.tree()).rev());
    }
    false
}

impl From<crate::js::JsError> for TabError {
    fn from(err: crate::js::JsError) -> Self {
        match err {
            crate::js::JsError::Engine(message) => Self::Script(ScriptFailure::Engine { message }),
            crate::js::JsError::Interrupted => Self::Script(ScriptFailure::Interrupted),
            crate::js::JsError::BadTimerId => Self::Script(ScriptFailure::BadTimerId),
        }
    }
}
