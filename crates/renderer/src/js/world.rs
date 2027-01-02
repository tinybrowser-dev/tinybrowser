use std::cell::{Cell, OnceCell, Ref, RefCell, RefMut};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::hash::Hash;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::{Duration, Instant};

use net::ReferrerPolicy;
use rquickjs::class::{Trace, Tracer};
use rquickjs::{Constructor, Object, Persistent, Value, function::Function};
use rustc_hash::FxHashMap;
use url::Url;

use crate::documents::JournalEntry;
use crate::documents::{DocumentStore, ParsedRef};
use crate::dom::tree::{NodeId, attr, is_child_navigable_container, is_connected, is_html_tag};
use crate::dom_string::DomString;
use crate::js::bindings::ReflectedReference;
use crate::js::document_guard::{DocumentRef, DocumentRefMut};

use crate::js::FrameRuntime;
use crate::js::canvas::{Canvas2D, CanvasId, Gradient, Pattern, SourceImage};
use crate::js::node_wrappers::NodeWrappers;
use crate::js::retired_documents::WindowFate;
use crate::messaging::{MAX_FRAMES, SharedHandle};
use crate::protocol::{
    ExecutionTarget, FrameId, QueuedTraversal, SandboxFlag, SandboxFlags, StorageChange,
    StorageError, StorageKey, StorageKind, StreamId, TargetName, UploadId, UploadPart, WebSocketId,
    WebSocketOpenRequest, WebSocketPayload, WebSocketTarget,
};
use crate::scheduler::{EffectivePriority, SchedulerTaskId, Urgency};

pub(crate) use crate::protocol::PolicyContainer;
use crate::storage::PendingStorageEvent;
use crate::{Parsed, ReadyState};

const FILE_PICKER_CAPACITY: usize = 32;

pub(crate) type SharedInitScripts = Rc<RefCell<Vec<crate::InitScript>>>;

#[derive(Default)]
pub(crate) struct RealmRegistry {
    pub(crate) attributes: AttributeRegistry,
    pub(crate) observers: super::observers::MutationObservers,
    pub(crate) reactions: super::reactions::CustomElementReactions,
    pub(crate) custom_elements: super::bindings::custom_elements::CustomElements,
    pub(crate) private_slots: Option<PrivateSlots>,
    documents: FxHashMap<u32, Weak<RefCell<World>>>,
    released_realms: bool,
    pub(crate) retired: super::retired_documents::Retired,
    frames: HashMap<(u64, FrameId), Weak<RefCell<World>>>,
    windows: HashMap<crate::protocol::WindowId, Weak<RefCell<World>>>,
    next_engine: u64,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
    navigating_engines: HashSet<u64>,
    frame_documents: HashMap<NodeId, NodeId>,
    // https://dom.spec.whatwg.org/#concept-node-adopt
    // https://github.com/whatwg/dom/issues/977
    creation_realms: HashMap<NodeId, Weak<RefCell<World>>>,
    // https://dom.spec.whatwg.org/#concept-node-adopt
    next_remote: u64,
    canvases: HashMap<CanvasId, CanvasSlot>,
    canvas_nodes: HashMap<NodeId, CanvasId>,
    // https://html.spec.whatwg.org/multipage/canvas.html#the-canvas-element — every write to a canvas bitmap changes what a paint produces, and none of those writes runs a style or layout pass.
    canvas_generation: u64,
    next_canvas: u64,
    next_realm: u64,
    bitmaps: HashMap<u64, BitmapPixels>,
    pub(crate) svg_rasters: super::canvas::SvgRasterCache,
    next_bitmap: u64,
    next_decoder: u64,
    last_wrapper_prune_epoch: u64,
    last_wrapper_prune_len: usize,
    isolated_wrappers: Vec<Weak<NodeWrappers>>,
}

pub(crate) struct PrivateSlots {
    pub(crate) factory: Persistent<Function<'static>>,
    pub(crate) realms: HashSet<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum SameObject {
    ClassList,
    Blocking,
    Sandbox,
    RelList,
    Sizes,
    HtmlFor,
    Attributes,
    Style,
    Dataset,
    ChildNodes,
    Children,
    Scripts,
    Links,
    Images,
    Forms,
    Embeds,
    Canvas2d,
    CanvasBitmap,
}

pub(crate) const MAX_CANVAS_BYTES: usize = 64 * 1024 * 1024;
const MAX_TOTAL_BITMAP_BYTES: usize = 256 * 1024 * 1024;

pub(crate) fn canvas_bytes(width: u32, height: u32) -> Option<usize> {
    usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?
        .checked_mul(4)
        .filter(|bytes| *bytes <= MAX_CANVAS_BYTES)
}

pub(crate) struct BitmapPixels {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: Arc<[u8]>,
    pub(crate) origin_clean: bool,
}

// https://html.spec.whatwg.org/multipage/canvas.html#offscreencanvas
#[derive(Clone, Copy, Debug)]
pub(crate) enum CanvasOwner {
    Element(NodeId),
    Offscreen {
        realm: crate::task_queue::RealmId,
        document: Option<u32>,
    },
}

// https://html.spec.whatwg.org/multipage/canvas.html#concept-canvas-context-mode
// https://html.spec.whatwg.org/multipage/canvas.html#offscreencanvas-context-mode
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CanvasMode {
    None,
    TwoD,
    Bitmap,
    Detached,
}

pub(crate) struct CanvasSlot {
    pub(crate) owner: CanvasOwner,
    pub(crate) mode: CanvasMode,
    pub(crate) width: u32,
    pub(crate) height: u32,
    canvas: Option<Canvas2D>,
}

impl RealmRegistry {
    pub(crate) fn insert_bitmap(
        &mut self,
        width: u32,
        height: u32,
        pixels: Arc<[u8]>,
        origin_clean: bool,
    ) -> u64 {
        let incoming = pixels.len();
        let mut total: usize = self.bitmaps.values().map(|b| b.pixels.len()).sum();
        while total.saturating_add(incoming) > MAX_TOTAL_BITMAP_BYTES {
            let Some(&oldest) = self.bitmaps.keys().min() else {
                break;
            };
            if let Some(removed) = self.bitmaps.remove(&oldest) {
                total = total.saturating_sub(removed.pixels.len());
            }
        }
        self.next_bitmap = self.next_bitmap.saturating_add(1);
        let id = self.next_bitmap;
        self.bitmaps.insert(
            id,
            BitmapPixels {
                width,
                height,
                pixels,
                origin_clean,
            },
        );
        id
    }

    pub(crate) fn bitmap(&self, id: u64) -> Option<SourceImage> {
        let bitmap = self.bitmaps.get(&id)?;
        Some(SourceImage {
            width: bitmap.width,
            height: bitmap.height,
            pixels: bitmap.pixels.clone(),
            origin_clean: bitmap.origin_clean,
        })
    }

    pub(crate) fn remove_bitmap(&mut self, id: u64) {
        self.bitmaps.remove(&id);
    }

    fn allocate_canvas(&mut self) -> CanvasId {
        self.next_canvas = self.next_canvas.saturating_add(1);
        CanvasId(self.next_canvas)
    }

    pub(crate) fn allocate_realm(&mut self) -> crate::task_queue::RealmId {
        self.next_realm = self.next_realm.saturating_add(1);
        crate::task_queue::RealmId(self.next_realm)
    }

    // https://html.spec.whatwg.org/multipage/canvas.html#dom-canvas-getcontext
    pub(crate) fn element_canvas(&mut self, node: NodeId, width: u32, height: u32) -> CanvasId {
        if let Some(id) = self.canvas_nodes.get(&node) {
            return *id;
        }
        let id = self.allocate_canvas();
        self.canvas_nodes.insert(node, id);
        self.canvases.insert(
            id,
            CanvasSlot {
                owner: CanvasOwner::Element(node),
                mode: CanvasMode::None,
                width,
                height,
                canvas: None,
            },
        );
        id
    }

    // https://html.spec.whatwg.org/multipage/canvas.html#offscreencanvas
    pub(crate) fn offscreen_canvas(
        &mut self,
        realm: crate::task_queue::RealmId,
        document: Option<u32>,
        width: u32,
        height: u32,
    ) -> CanvasId {
        let id = self.allocate_canvas();
        self.canvases.insert(
            id,
            CanvasSlot {
                owner: CanvasOwner::Offscreen { realm, document },
                mode: CanvasMode::None,
                width,
                height,
                canvas: None,
            },
        );
        id
    }

    pub(crate) fn canvas_id_for_node(&self, node: NodeId) -> Option<CanvasId> {
        self.canvas_nodes.get(&node).copied()
    }

    pub(crate) fn owns_canvas(&self, id: CanvasId, world: &World) -> bool {
        let Some(slot) = self.canvases.get(&id) else {
            return false;
        };
        match slot.owner {
            CanvasOwner::Element(node) => {
                world.owns_node(node)
                    && world
                        .with_document(node, |parsed| {
                            parsed
                                .base()
                                .get_node(node)
                                .is_some_and(|node| is_html_tag(Some(&node.data), "canvas"))
                        })
                        .unwrap_or(false)
            }
            CanvasOwner::Offscreen { realm, .. } => realm == world.realm_id(),
        }
    }

    pub(crate) fn canvas_mode(&self, id: CanvasId) -> Option<CanvasMode> {
        self.canvases.get(&id).map(|slot| slot.mode)
    }

    // https://html.spec.whatwg.org/multipage/canvas.html#concept-canvas-context-mode
    pub(crate) fn canvas_mode_for_node(&self, node: NodeId) -> Option<CanvasMode> {
        let id = self.canvas_nodes.get(&node)?;
        self.canvases.get(id).map(|slot| slot.mode)
    }

    pub(crate) fn forget_realm(&mut self, realm: crate::task_queue::RealmId) {
        self.canvases.retain(|_, slot| {
            !matches!(slot.owner, CanvasOwner::Offscreen { realm: owner, .. } if owner == realm)
        });
    }

    pub(crate) fn set_canvas_mode(&mut self, id: CanvasId, mode: CanvasMode) {
        if let Some(slot) = self.canvases.get_mut(&id) {
            slot.mode = mode;
            self.canvas_generation = self.canvas_generation.wrapping_add(1);
        }
    }

    pub(crate) fn canvas_generation(&self) -> u64 {
        self.canvas_generation
    }

    pub(crate) fn canvas_node(&self, id: CanvasId) -> Option<NodeId> {
        match self.canvases.get(&id)?.owner {
            CanvasOwner::Element(node) => Some(node),
            CanvasOwner::Offscreen { .. } => None,
        }
    }

    pub(crate) fn canvas_dimensions(&self, id: CanvasId) -> Option<(u32, u32)> {
        self.canvases.get(&id).map(|slot| (slot.width, slot.height))
    }

    // https://html.spec.whatwg.org/multipage/canvas.html#dom-canvas-width
    pub(crate) fn reset_canvas(&mut self, id: NodeId, width: u32, height: u32) {
        let Some(canvas_id) = self.canvas_nodes.get(&id).copied() else {
            return;
        };
        self.resize_canvas(canvas_id, width, height);
    }

    pub(crate) fn resize_canvas(&mut self, id: CanvasId, width: u32, height: u32) {
        let Some(slot) = self.canvases.get_mut(&id) else {
            return;
        };
        slot.width = width;
        slot.height = height;
        if let Some(canvas) = &mut slot.canvas {
            canvas.reset_for_resize(width, height);
        }
        self.canvas_generation = self.canvas_generation.wrapping_add(1);
    }

    pub(crate) fn detach_canvas(&mut self, id: CanvasId) {
        if let Some(slot) = self.canvases.get_mut(&id) {
            slot.mode = CanvasMode::Detached;
            slot.width = 0;
            slot.height = 0;
            slot.canvas = None;
            self.canvas_generation = self.canvas_generation.wrapping_add(1);
        }
    }

    pub(crate) fn canvas_mut(&mut self, id: CanvasId) -> Option<&mut Canvas2D> {
        let slot = self.canvases.get_mut(&id)?;
        if slot.mode == CanvasMode::Detached {
            return None;
        }
        self.canvas_generation = self.canvas_generation.wrapping_add(1);
        let (width, height) = (slot.width, slot.height);
        Some(
            slot.canvas
                .get_or_insert_with(|| Canvas2D::new(width, height)),
        )
    }

    pub(crate) fn canvas_has_open_layer(&self, id: CanvasId) -> bool {
        self.canvases
            .get(&id)
            .and_then(|slot| slot.canvas.as_ref())
            .is_some_and(Canvas2D::has_open_layer)
    }

    pub(crate) fn canvas_origin_clean(&self, id: CanvasId) -> Option<bool> {
        self.canvases
            .get(&id)
            .and_then(|slot| slot.canvas.as_ref())
            .map(Canvas2D::origin_clean)
    }

    pub(crate) fn canvas_png(&self, id: CanvasId) -> Option<Vec<u8>> {
        self.canvases.get(&id)?.canvas.as_ref()?.to_png()
    }

    pub(crate) fn canvas_jpeg(&self, id: CanvasId, quality: jpeg::Quality) -> Option<Vec<u8>> {
        self.canvases.get(&id)?.canvas.as_ref()?.to_jpeg(quality)
    }

    pub(crate) fn clear_canvas_bitmap(&mut self, id: CanvasId) -> bool {
        let Some(slot) = self.canvases.get_mut(&id) else {
            return false;
        };
        let Some(canvas) = &mut slot.canvas else {
            return false;
        };
        canvas.clear_bitmap();
        self.canvas_generation = self.canvas_generation.wrapping_add(1);
        true
    }

    pub(crate) fn canvas_snapshot(&self, id: CanvasId) -> Option<SourceImage> {
        let canvas = self.canvases.get(&id)?.canvas.as_ref()?;
        Some(SourceImage {
            width: canvas.width,
            height: canvas.height,
            pixels: canvas
                .read_pixels(0, 0, canvas.width, canvas.height)?
                .into(),
            origin_clean: canvas.origin_clean(),
        })
    }

    pub(crate) fn document_canvas_snapshots(
        &self,
        base: layout::DocRef<'_>,
    ) -> Vec<(crate::dom::tree::NodeId, u32, u32, Vec<u8>)> {
        let mut snapshots = Vec::new();
        for (&node, &canvas_id) in &self.canvas_nodes {
            if base.get_node(node).is_none() {
                continue;
            }
            let Some(canvas) = self
                .canvases
                .get(&canvas_id)
                .and_then(|s| s.canvas.as_ref())
            else {
                continue;
            };
            if canvas.width == 0 || canvas.height == 0 {
                continue;
            }
            if let Some(pixels) = canvas.read_pixels(0, 0, canvas.width, canvas.height) {
                snapshots.push((node, canvas.width, canvas.height, pixels));
            }
        }
        snapshots
    }

    // https://html.spec.whatwg.org/multipage/canvas.html#canvasgradient
    pub(crate) fn canvas_gradient(&self, id: CanvasId, resource: u32) -> Option<Gradient> {
        self.canvases
            .get(&id)?
            .canvas
            .as_ref()?
            .gradient_definition(resource)
    }

    // https://html.spec.whatwg.org/multipage/canvas.html#canvaspattern
    pub(crate) fn canvas_pattern(&self, id: CanvasId, resource: u32) -> Option<Pattern> {
        self.canvases
            .get(&id)?
            .canvas
            .as_ref()?
            .pattern_definition(resource)
    }

    // https://tc39.es/ecma262/#sec-number.max_safe_integer
    pub(crate) fn allocate_remote(&mut self) -> u64 {
        self.next_remote = self.next_remote.saturating_add(1);
        self.next_remote
    }

    pub(crate) fn allocate_decoder(&mut self) -> u64 {
        self.next_decoder = self.next_decoder.saturating_add(1);
        self.next_decoder
    }
}

impl RealmRegistry {
    pub(crate) fn allocate_engine(&mut self) -> u64 {
        self.next_engine = self.next_engine.saturating_add(1);
        self.next_engine
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate — a script can navigate a window that another engine runs.
    pub(crate) fn take_navigations_outside(&mut self, engine: u64) -> bool {
        std::mem::take(&mut self.navigating_engines)
            .into_iter()
            .any(|navigating| navigating != engine)
    }

    pub(crate) fn insert_document(&mut self, id: u32, world: &Rc<RefCell<World>>) {
        self.documents.insert(id, Rc::downgrade(world));
    }

    pub(crate) fn insert_frame(&mut self, engine: u64, frame: FrameId, world: &Rc<RefCell<World>>) {
        self.frames.insert((engine, frame), Rc::downgrade(world));
    }

    pub(crate) fn frame_world(&self, engine: u64, frame: FrameId) -> Option<Rc<RefCell<World>>> {
        self.frames.get(&(engine, frame)).and_then(Weak::upgrade)
    }

    pub(crate) fn forget_frame_world(&mut self, engine: u64, frame: FrameId) {
        self.frames.remove(&(engine, frame));
    }

    pub(crate) fn forget_engine_frames(&mut self, engine: u64) {
        self.frames.retain(|&(owner, _), _| owner != engine);
    }

    pub(crate) fn insert_window(
        &mut self,
        window: crate::protocol::WindowId,
        world: &Rc<RefCell<World>>,
    ) {
        self.windows.insert(window, Rc::downgrade(world));
    }

    pub(crate) fn window_world(
        &self,
        window: crate::protocol::WindowId,
    ) -> Option<Rc<RefCell<World>>> {
        self.windows.get(&window).and_then(Weak::upgrade)
    }

    pub(crate) fn forget_window(&mut self, window: crate::protocol::WindowId) {
        self.windows.remove(&window);
    }

    // https://cookiestore.spec.whatwg.org/#process-cookie-changes
    pub(crate) fn live_worlds(&self) -> Vec<Rc<RefCell<World>>> {
        self.frames.values().filter_map(Weak::upgrade).collect()
    }

    pub(crate) fn has_released_realms(&self) -> bool {
        self.released_realms
    }

    pub(crate) fn forget_released_realms(&mut self) {
        self.released_realms = false;
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub(crate) fn expect_collection(&mut self) {
        self.released_realms = true;
    }

    pub(crate) fn forget_frame_document(&mut self, documents: &DocumentStore, document: u32) {
        self.frame_documents
            .retain(|_, root| documents.owner_document(*root) != Some(document));
    }

    pub(crate) fn document_world(&self, document: u32) -> Option<Rc<RefCell<World>>> {
        self.documents.get(&document).and_then(Weak::upgrade)
    }

    pub(crate) fn forget_document(&mut self, id: u32, documents: &DocumentStore) {
        self.attributes
            .forget_document(|node| documents.contains_node(node));
        self.custom_elements.forget_document(id);
        self.documents.remove(&id);
        self.canvas_nodes
            .retain(|node, _| documents.contains_node(*node));
        self.canvases.retain(|_, slot| match slot.owner {
            CanvasOwner::Element(node) => documents.contains_node(node),
            CanvasOwner::Offscreen { document, .. } => document != Some(id),
        });
        self.frame_documents
            .retain(|_, document| documents.contains_node(*document));
        self.creation_realms
            .retain(|node, _| documents.contains_node(*node));
    }

    pub(crate) fn prune_dead_wrappers(
        &mut self,
        documents: &DocumentStore,
        wrappers: usize,
    ) -> bool {
        if wrappers <= 256 {
            return false;
        }
        let epoch = documents.mutation_epoch();
        let grown = wrappers >= self.last_wrapper_prune_len.saturating_add(256);
        let mutated = epoch.wrapping_sub(self.last_wrapper_prune_epoch) >= 64;
        if !grown && !mutated {
            return false;
        }
        self.last_wrapper_prune_epoch = epoch;
        self.last_wrapper_prune_len = wrappers;
        self.creation_realms
            .retain(|node, _| documents.contains_node(*node));
        self.canvas_nodes
            .retain(|node, _| documents.contains_node(*node));
        self.canvases.retain(|_, slot| match slot.owner {
            CanvasOwner::Element(node) => documents.contains_node(node),
            CanvasOwner::Offscreen { .. } => true,
        });
        true
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub(crate) fn register_isolated_wrappers(&mut self, wrappers: &Rc<NodeWrappers>) {
        self.isolated_wrappers
            .retain(|existing| existing.strong_count() > 0);
        self.isolated_wrappers.push(Rc::downgrade(wrappers));
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub(crate) fn isolated_wrappers(&mut self) -> Vec<Rc<NodeWrappers>> {
        let mut live = Vec::new();
        self.isolated_wrappers.retain(|weak| {
            weak.upgrade().is_some_and(|wrappers| {
                live.push(wrappers);
                true
            })
        });
        live
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub(crate) fn collect_roots(&self, out: &mut Vec<NodeId>) {
        self.attributes.collect_roots(out);
        self.observers.collect_roots(out);
        self.reactions.collect_roots(out);
        for (&container, &document) in &self.frame_documents {
            out.push(container);
            out.push(document);
        }
        for slot in self.canvases.values() {
            if let CanvasOwner::Element(node) = slot.owner {
                out.push(node);
            }
        }
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub(crate) fn all_live_worlds(&self) -> Vec<Rc<RefCell<World>>> {
        let mut seen = HashSet::new();
        let mut worlds = Vec::new();
        for weak in self
            .frames
            .values()
            .chain(self.windows.values())
            .chain(self.documents.values())
        {
            if let Some(world) = weak.upgrade()
                && seen.insert(Rc::as_ptr(&world) as usize)
            {
                worlds.push(world);
            }
        }
        worlds
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub(crate) fn prune_dead_nodes(&mut self, documents: &DocumentStore) {
        self.creation_realms
            .retain(|node, _| documents.contains_node(*node));
        self.canvas_nodes
            .retain(|node, _| documents.contains_node(*node));
        self.canvases.retain(|_, slot| match slot.owner {
            CanvasOwner::Element(node) => documents.contains_node(node),
            CanvasOwner::Offscreen { .. } => true,
        });
    }

    pub(crate) fn stamp_creation_realm(&mut self, id: NodeId, world: &Rc<RefCell<World>>) {
        self.creation_realms
            .entry(id)
            .or_insert_with(|| Rc::downgrade(world));
    }

    // https://webidl.spec.whatwg.org/#internally-create-a-new-object-implementing-the-interface — the frame of a closed realm can hold a page of another origin next, so its nodes must not take their prototypes from there
    pub(crate) fn move_creation_realm(
        &mut self,
        closed: &Rc<RefCell<World>>,
        windowless: Option<&Rc<RefCell<World>>>,
    ) {
        self.creation_realms.retain(|_, creator| {
            if !std::ptr::eq(creator.as_ptr(), Rc::as_ptr(closed)) {
                return true;
            }
            windowless.is_some_and(|windowless| {
                *creator = Rc::downgrade(windowless);
                true
            })
        });
    }

    pub(crate) fn creation_realm(&self, id: NodeId) -> Option<Rc<RefCell<World>>> {
        self.creation_realms.get(&id).and_then(Weak::upgrade)
    }

    pub(crate) fn frame_document(&self, container: NodeId) -> Option<NodeId> {
        self.frame_documents.get(&container).copied()
    }

    pub(crate) fn set_frame_document(&mut self, container: NodeId, document: NodeId) {
        self.frame_documents.insert(container, document);
    }

    pub(crate) fn forget_frame(&mut self, container: NodeId) {
        self.frame_documents.remove(&container);
    }

    pub(crate) fn clear(&mut self) {
        self.attributes.clear();
        self.reactions.clear();
        self.custom_elements = super::bindings::custom_elements::CustomElements::default();
        self.private_slots = None;
        self.documents.clear();
        self.frames.clear();
        self.frame_documents.clear();
        self.creation_realms.clear();
        self.canvases.clear();
        self.canvas_nodes.clear();
        self.bitmaps.clear();
        self.isolated_wrappers.clear();
    }
}

#[derive(Clone)]
pub(crate) enum NavigationTarget {
    Container(NodeId),
    Frame(FrameId),
    Target(crate::protocol::TargetName),
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-open
#[derive(Clone, Copy, Debug)]
pub(crate) enum NavigationReferrer {
    Client {
        // https://html.spec.whatwg.org/multipage/links.html#hyperlink-referrer-policy
        policy: Option<ReferrerPolicy>,
    },
    NoReferrer,
}

impl Default for NavigationReferrer {
    fn default() -> Self {
        Self::Client { policy: None }
    }
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#plan-to-navigate — the navigation is a task on the DOM manipulation task source, so every task queued before it runs first.
#[derive(Clone, Copy)]
pub(crate) struct PlannedNavigation {
    form: NodeId,
    order: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum NavigationKind {
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
    Navigate,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#reload
    Reload,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#apply-the-history-step
    Traverse,
}

// https://url.spec.whatwg.org/#concept-url-blob-entry — the entry a blob: URL named when it was parsed; a later revocation does not affect it
#[derive(Clone)]
pub(crate) struct BlobUrlEntry {
    key: String,
    record: Arc<crate::protocol::BlobRecord>,
}

impl BlobUrlEntry {
    pub(crate) fn record_of(&self, url: &Url) -> Option<Arc<crate::protocol::BlobRecord>> {
        (webstorage::object_url_key(url.as_str()) == self.key).then(|| Arc::clone(&self.record))
    }
}

#[derive(Clone)]
pub(crate) struct FrameNavigation {
    pub(crate) kind: NavigationKind,
    pub(crate) target: NavigationTarget,
    pub(crate) spec: String,
    pub(crate) blob: Option<BlobUrlEntry>,
    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#attr-iframe-srcdoc
    pub(crate) srcdoc: Option<String>,
    pub(crate) method: net::Method,
    pub(crate) body: Vec<u8>,
    pub(crate) content_type: Option<String>,
    pub(crate) referrer: NavigationReferrer,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#determine-navigation-params
    pub(crate) sandbox: SandboxFlags,
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-location-href
    pub(crate) source: Option<FrameId>,
    // https://w3c.github.io/webappsec-fetch-metadata/#sec-fetch-user-header
    pub(crate) user_activated: bool,
    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#planned-navigation
    pub(crate) planned: Option<PlannedNavigation>,
    // https://fetch.spec.whatwg.org/#concept-request-cache-mode
    pub(crate) cache: net::RequestCache,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate — the source chose historyHandling "replace".
    pub(crate) replace: bool,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#restore-persisted-state — what the new document restores.
    pub(crate) restore: crate::protocol::DocumentRestore,
}

impl FrameNavigation {
    pub(crate) fn get(target: NavigationTarget, spec: String) -> Self {
        Self {
            kind: NavigationKind::Navigate,
            target,
            spec,
            blob: None,
            srcdoc: None,
            method: net::Method::GET,
            body: Vec::new(),
            content_type: None,
            referrer: NavigationReferrer::default(),
            sandbox: SandboxFlags::default(),
            source: None,
            user_activated: false,
            planned: None,
            cache: net::RequestCache::Default,
            replace: false,
            restore: crate::protocol::DocumentRestore::default(),
        }
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#attr-iframe-srcdoc
    pub(crate) fn srcdoc(target: NavigationTarget, markup: String) -> Self {
        let mut navigation = Self::get(target, String::new());
        navigation.srcdoc = Some(markup);
        navigation
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#create-navigation-params-by-fetching
    pub(crate) fn request(&mut self, url: &str, payload: crate::protocol::NavigationPayload) {
        let crate::protocol::NavigationPayload {
            method,
            body,
            content_type,
        } = payload;
        url.clone_into(&mut self.spec);
        self.method = method;
        self.body = body;
        self.content_type = content_type;
    }

    pub(crate) fn with_kind(mut self, kind: NavigationKind) -> Self {
        self.kind = kind;
        self
    }

    pub(crate) fn with_referrer_policy(mut self, policy: Option<ReferrerPolicy>) -> Self {
        if let NavigationReferrer::Client { policy: current } = &mut self.referrer {
            *current = policy;
        }
        self
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate-to-a-javascript:-url — it keeps the document unless the script returns a string
    fn runs_javascript(&self) -> bool {
        self.srcdoc.is_none()
            && self
                .spec
                .trim_start_matches(|c: char| c <= ' ')
                .get(..11)
                .is_some_and(|scheme| scheme.eq_ignore_ascii_case("javascript:"))
    }

    pub(crate) fn with_blob(mut self, blob: Option<BlobUrlEntry>) -> Self {
        self.blob = blob;
        self
    }

    pub(crate) fn with_sandbox(mut self, sandbox: SandboxFlags) -> Self {
        self.sandbox = sandbox;
        self
    }

    pub(crate) fn without_referrer(mut self) -> Self {
        self.referrer = NavigationReferrer::NoReferrer;
        self
    }

    pub(crate) fn with_source(mut self, source: FrameId) -> Self {
        self.source = Some(source);
        self
    }

    // https://w3c.github.io/webappsec-fetch-metadata/#sec-fetch-user-header
    pub(crate) fn with_user_activation(mut self, user_activated: bool) -> Self {
        self.user_activated = user_activated;
        self
    }
}

#[derive(Clone, Copy, rquickjs::JsLifetime)]
pub(crate) struct Handle(pub(crate) NodeId);

impl<'js> Trace<'js> for Handle {
    fn trace<'a>(&self, _tracer: rquickjs::class::Tracer<'a, 'js>) {}
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "each bool is a MutationObserverInit dictionary member"
)]
#[derive(Clone, Default)]
pub(crate) struct ObserverOptions {
    pub child_list: bool,
    pub attributes: bool,
    pub character_data: bool,
    pub subtree: bool,
    pub attribute_old_value: bool,
    pub character_data_old_value: bool,
    pub attribute_filter: Option<Vec<Vec<u16>>>,
}

#[derive(Clone)]
pub(crate) struct Observation {
    pub options: ObserverOptions,
    pub order: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum NodeReference {
    Tree(NodeId),
    Attribute { scope: NodeId, id: u64 },
}

impl NodeReference {
    pub(crate) fn tree(self) -> Option<NodeId> {
        match self {
            Self::Tree(id) => Some(id),
            Self::Attribute { .. } => None,
        }
    }

    pub(crate) fn scope(self) -> NodeId {
        match self {
            Self::Tree(id) | Self::Attribute { scope: id, .. } => id,
        }
    }
}

#[derive(Clone, rquickjs::JsLifetime, Trace)]
pub(crate) struct RecordData {
    pub typ: String,
    pub target: Handle,
    pub added: Vec<Handle>,
    pub removed: Vec<Handle>,
    pub previous: Option<Handle>,
    pub next: Option<Handle>,
    pub attribute_name: Option<String>,
    pub attribute_namespace: Option<String>,
    #[qjs(skip_trace)]
    pub old_value: Option<crate::dom_string::DomString>,
}

impl RecordData {
    pub(crate) fn new(typ: &str, target: Handle) -> Self {
        Self {
            typ: typ.to_owned(),
            target,
            added: Vec::new(),
            removed: Vec::new(),
            previous: None,
            next: None,
            attribute_name: None,
            attribute_namespace: None,
            old_value: None,
        }
    }
}

pub(crate) struct ObserverState {
    pub owner: ExecutionTarget,
    pub callback: Persistent<Function<'static>>,
    // https://dom.spec.whatwg.org/#notify-mutation-observers
    pub object: Option<Persistent<Object<'static>>>,
    pub observations: BTreeMap<NodeReference, Observation>,
    // https://dom.spec.whatwg.org/#mutation-observers
    pub transient: BTreeMap<(NodeReference, u64), Observation>,
    pub queue: Vec<RecordData>,
}

impl ObserverState {
    // https://dom.spec.whatwg.org/#registered-observer-list
    pub(crate) fn registered_on(&self, target: NodeId) -> impl Iterator<Item = &Observation> {
        let target = NodeReference::Tree(target);
        self.observations.get(&target).into_iter().chain(
            self.transient
                .range((target, u64::MIN)..=(target, u64::MAX))
                .map(|(_, observation)| observation),
        )
    }
}

pub(crate) struct ReadyObserver {
    pub callback: Persistent<Function<'static>>,
    pub object: Persistent<Object<'static>>,
    pub records: Vec<RecordData>,
}

pub(crate) struct Listener {
    pub typ: String,
    pub callback: Option<Persistent<Value<'static>>>,
    pub capture: bool,
    pub once: bool,
    pub passive: bool,
    pub signal: Option<Persistent<Object<'static>>>,
    // https://dom.spec.whatwg.org/#concept-event-listener
    pub removed: Cell<bool>,
    // https://html.spec.whatwg.org/multipage/webappapis.html#the-event-handler-processing-algorithm
    pub handler_name: Option<String>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld
    pub realm: crate::task_queue::RealmId,
    // https://webidl.spec.whatwg.org/#dfn-callback-context
    pub callback_context: Weak<RefCell<World>>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum EventTargetKey {
    Window,
    Node(NodeId),
    Attribute { scope: NodeId, id: u64 },
    Standalone(u64),
}

impl From<Option<NodeId>> for EventTargetKey {
    fn from(node: Option<NodeId>) -> Self {
        node.map_or(EventTargetKey::Window, EventTargetKey::Node)
    }
}

pub(crate) fn same_document_url(document_url: &Url, url: &Url) -> bool {
    let mut own = document_url.clone();
    let mut other = url.clone();
    own.set_fragment(None);
    other.set_fragment(None);
    own == other
}

fn opaque_url_matches(
    document_url: &Url,
    captured: &url::Origin,
    url: &Url,
    blob_origin: Option<&url::Origin>,
) -> bool {
    if same_document_url(document_url, url) {
        return true;
    }
    url.scheme() == "blob" && blob_origin.is_some_and(|origin| origin == captured)
}

pub(crate) struct WeakReferences {
    pub(crate) constructor: Persistent<rquickjs::function::Constructor<'static>>,
    pub(crate) deref: Persistent<Function<'static>>,
}

pub(crate) type ChildFrameHost = Rc<dyn Fn(&Rc<RefCell<World>>, FrameId, NodeId)>;

pub(crate) type FontFaceKey = (
    parley::fontique::FontWidth,
    parley::fontique::FontStyle,
    parley::fontique::FontWeight,
);

pub(crate) type FontFamilyEntry = (parley::fontique::FamilyId, Vec<FontFaceKey>);

pub(crate) struct FontRegistration {
    pub(crate) document: Option<u32>,
    pub(crate) document_fonts: Vec<FontFamilyEntry>,
    pub(crate) runtime_fonts: Vec<FontFamilyEntry>,
}

// https://html.spec.whatwg.org/multipage/urls-and-fetching.html#cors-settings-attributes
// https://html.spec.whatwg.org/multipage/urls-and-fetching.html#referrer-policy-attributes
#[derive(Default)]
pub(crate) struct SubresourceOptions {
    pub(crate) crossorigin: Option<dom::request::CorsSetting>,
    pub(crate) referrer_policy: Option<dom::request::ReferrerPolicy>,
}

// https://html.spec.whatwg.org/multipage/workers.html#dedicatedworkerglobalscope
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum GlobalKind {
    Document,
    DedicatedWorker {
        id: crate::worker::WorkerId,
        parent: ExecutionTarget,
        name: String,
        // https://html.spec.whatwg.org/multipage/workers.html#dom-workerglobalscope-importscripts
        module: bool,
    },
    // https://html.spec.whatwg.org/multipage/workers.html#shared-workers-and-the-sharedworkerglobalscope-interface
    SharedWorker {
        id: crate::worker::WorkerId,
        name: String,
        module: bool,
    },
    // https://w3c.github.io/ServiceWorker/#serviceworkerglobalscope-interface
    ServiceWorker {
        id: crate::worker::WorkerId,
        worker: u64,
        scope: String,
        script_fetch: service_workers::ScriptFetch,
        module: bool,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct ParentContext {
    pub(crate) origin: url::Origin,
    pub(crate) first_party: bool,
    // https://www.w3.org/TR/mixed-content/#categorize-settings-object
    pub(crate) restricts_mixed_content: bool,
}

// https://html.spec.whatwg.org/multipage/document-lifecycle.html#initialise-the-document-object
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WindowObject {
    New,
    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#initialise-the-document-object — a same origin-domain document that replaces the initial about:blank takes over its window.
    Reused,
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld
pub(crate) struct IsolatedRealm {
    pub(crate) name: String,
    // https://w3c.github.io/webappsec-csp/#csp-list
    pub(crate) csp: Option<net::csp::List>,
    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds — the extension whose content script owns this world.
    pub(crate) extension: Option<::extensions::ExtensionId>,
}

#[derive(Default)]
pub(crate) struct RealmCaches {
    // https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#reflecting-content-attributes-in-idl-attributes:element
    pub(crate) element_reference_cache: HashMap<ReflectedReference, ElementReferenceCache>,
    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-nameditem
    pub(crate) document_named: HashMap<(NodeId, String), Persistent<Value<'static>>>,
    pub(crate) implementations: HashMap<u32, Persistent<Value<'static>>>,
    // https://html.spec.whatwg.org/multipage/forms.html#dom-form-nameditem
    pub(crate) form_named_lists: HashMap<(NodeId, String), Persistent<Value<'static>>>,
    // https://w3c.github.io/selection-api/#selection-interface
    pub(crate) selection_range: HashMap<u32, (usize, Persistent<Value<'static>>)>,
}

impl RealmCaches {
    pub(crate) fn clear(&mut self) {
        self.element_reference_cache.clear();
        self.document_named.clear();
        self.implementations.clear();
        self.form_named_lists.clear();
        self.selection_range.clear();
    }

    pub(crate) fn forget_document(&mut self, document: u32, keep: impl Fn(NodeId) -> bool) {
        self.prune_dead_nodes(keep);
        self.implementations.remove(&document);
        self.selection_range.remove(&document);
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub(crate) fn prune_dead_nodes(&mut self, keep: impl Fn(NodeId) -> bool) {
        self.element_reference_cache
            .retain(|reference, _| keep(reference.key.element));
        self.document_named.retain(|(node, _), _| keep(*node));
        self.form_named_lists.retain(|(node, _), _| keep(*node));
    }
}

// https://html.spec.whatwg.org/multipage/dom.html#is-initial-about:blank
// https://html.spec.whatwg.org/multipage/document-lifecycle.html#completely-loaded-time
// https://html.spec.whatwg.org/multipage/browsers.html#creating-a-new-browsing-context — the initial about:blank is completely loaded when it is created.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum DocumentLifecycle {
    InitialAboutBlank,
    Loading,
    CompletelyLoaded,
}

// https://html.spec.whatwg.org/multipage/browsing-the-web.html#nested-history — an iframe the parser inserts takes the history of the one at the same place in the document this one repopulates.
#[derive(Default)]
pub(crate) struct ParsedFrames {
    positions: HashMap<NodeId, u32>,
    pub(crate) nested: Vec<crate::protocol::NestedNavigable>,
}

impl ParsedFrames {
    pub(crate) fn insert(&mut self, container: NodeId) {
        let next = u32::try_from(self.positions.len()).unwrap_or(u32::MAX);
        self.positions.entry(container).or_insert(next);
    }

    pub(crate) fn position(&self, container: NodeId) -> Option<u32> {
        self.positions.get(&container).copied()
    }

    pub(crate) fn take_nested(
        &mut self,
        position: u32,
    ) -> Option<crate::protocol::NestedNavigable> {
        let index = self
            .nested
            .iter()
            .position(|nested| nested.position == position)?;
        Some(self.nested.swap_remove(index))
    }
}

// https://html.spec.whatwg.org/multipage/webappapis.html#environment-settings-object — what a document keeps when its navigable leaves it
pub(crate) struct DocumentEnvironment {
    pub(crate) url: Url,
    base_url: Option<Url>,
    origin: url::Origin,
    domain: Rc<RefCell<Option<String>>>,
    top_level: Option<url::Origin>,
    policy: PolicyContainer,
    sandbox: SandboxFlags,
}

// https://html.spec.whatwg.org/multipage/dom.html#document
pub(crate) struct DocumentData {
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#finalize-a-cross-document-navigation — the environment of the old document, set once a navigation has written that of the new one
    pub(crate) left: Option<DocumentEnvironment>,
    pub(crate) parsed_frames: ParsedFrames,
    pub(crate) document: Option<u32>,
    pub(crate) owned: HashSet<u32>,
    pub(crate) pending_frames: Vec<(FrameId, NodeId)>,
    pub document_url: Url,
    // https://cookiestore.spec.whatwg.org/#dom-cookiestore-get
    pub(crate) creation_url: Url,
    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-cookie
    pub(crate) inherited_cookie_url: Option<Url>,
    // https://w3c.github.io/webappsec-referrer-policy/#determine-requests-referrer
    pub(crate) referrer_url: Url,
    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#creating-and-initializing-a-document-object
    pub(crate) document_referrer: Option<Url>,
    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#fallback-base-url
    pub(crate) base_url: Option<Url>,
    // https://html.spec.whatwg.org/multipage/browsers.html#concept-origin
    pub(crate) origin: url::Origin,
    // https://html.spec.whatwg.org/multipage/browsers.html#relaxing-the-same-origin-restriction
    pub(crate) domain: Rc<RefCell<Option<String>>>,
    // https://html.spec.whatwg.org/multipage/webappapis.html#concept-environment-top-level-origin
    pub(crate) top_level: Option<url::Origin>,
    // https://privacycg.github.io/storage-access/#first-party-site-context
    pub(crate) first_party: bool,
    pub(crate) parent_context: Option<ParentContext>,
    // https://privacycg.github.io/saa-non-cookie-storage/#shared-worker
    pub(crate) same_site_cookie_policy: net::SameSiteCookiePolicy,
    pub(crate) policy: PolicyContainer,
    // https://html.spec.whatwg.org/multipage/webappapis.html#import-maps
    pub(crate) import_map: crate::js::modules::ImportMap,
    // https://html.spec.whatwg.org/multipage/browsers.html#sandboxing-flag-set
    pub(crate) sandbox: SandboxFlags,
    pub(crate) history: crate::tab_history::DocumentHistory,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#restore-scroll-position-data — the position still to restore in this document.
    pub(crate) scroll_restore: Option<crate::protocol::ScrollPositionData>,
    // https://w3c.github.io/navigation-timing/#dom-performancenavigationtiming-type
    pub(crate) navigation_type: crate::protocol::NavigationType,
    pub(crate) lifecycle: DocumentLifecycle,
    // https://html.spec.whatwg.org/multipage/input.html#dom-input-files
    pub(crate) input_files: HashMap<NodeId, Vec<Persistent<Value<'static>>>>,
    pub(crate) input_file_list: HashMap<NodeId, Persistent<Value<'static>>>,
    pub(crate) font_registrations: HashMap<u32, FontRegistration>,
    pub(crate) next_font_registration: u32,
    pub parser_active: bool,
    pub(crate) state: DocumentState,
    // https://w3c.github.io/FileAPI/#lifeTime
    pub(crate) blob_scope: u64,
    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element:html-element-insertion-steps
    pub(crate) insertion_load_fired: HashSet<NodeId>,
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-write-steps — set by `document.close()` so the renderer publishes the finished frame.
    pub(crate) stream_closed: bool,
}

impl DocumentData {
    pub(crate) fn environment(&self) -> DocumentEnvironment {
        DocumentEnvironment {
            url: self.document_url.clone(),
            base_url: self.base_url.clone(),
            origin: self.origin.clone(),
            domain: Rc::clone(&self.domain),
            top_level: self.top_level.clone(),
            policy: self.policy.clone(),
            sandbox: self.sandbox,
        }
    }

    pub(crate) fn enter(&mut self, environment: DocumentEnvironment) {
        let DocumentEnvironment {
            url,
            base_url,
            origin,
            domain,
            top_level,
            policy,
            sandbox,
        } = environment;
        self.document_url = url;
        self.base_url = base_url;
        self.origin = origin;
        self.domain = domain;
        self.top_level = top_level;
        self.policy = policy;
        self.sandbox = sandbox;
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#completely-finish-loading
    pub(crate) fn finish_loading(&mut self) {
        if self.lifecycle == DocumentLifecycle::Loading {
            self.lifecycle = DocumentLifecycle::CompletelyLoaded;
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#url-and-history-update-steps
    pub(crate) fn history_handling(
        &self,
        requested: crate::protocol::HistoryHandling,
    ) -> crate::protocol::HistoryHandling {
        if self.lifecycle == DocumentLifecycle::InitialAboutBlank {
            crate::protocol::HistoryHandling::Replace
        } else {
            requested
        }
    }

    // https://www.w3.org/TR/mixed-content/#categorize-settings-object
    pub(crate) fn ancestor_restricts_mixed_content(&self) -> bool {
        self.parent_context
            .as_ref()
            .is_some_and(|parent| parent.restricts_mixed_content)
    }

    // https://www.w3.org/TR/mixed-content/#categorize-settings-object
    pub(crate) fn restricts_mixed_content(&self) -> bool {
        matches!(&self.origin, url::Origin::Tuple(scheme, _, _) if scheme == "https")
            || self.ancestor_restricts_mixed_content()
    }

    // https://privacycg.github.io/storage-access/#first-party-site-context
    fn refresh_first_party(&mut self) {
        self.first_party = self.parent_context.as_ref().is_none_or(|parent| {
            parent.first_party && net::origins_same_site(&self.origin, &parent.origin)
        });
    }
}

pub(crate) enum EvaluationSlot {
    Pending,
    Complete(String),
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#window
pub(crate) struct WindowData {
    pub(crate) target: ExecutionTarget,
    pub(crate) own_window: Option<crate::protocol::WindowId>,
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#script-closable
    pub(crate) script_created: bool,
    // https://html.spec.whatwg.org/multipage/document-sequences.html#is-closing
    pub(crate) closing: Cell<bool>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-addScriptToEvaluateOnNewDocument
    pub(crate) init_scripts: SharedInitScripts,
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-addBinding
    pub(crate) bindings: Rc<RefCell<Vec<String>>>,
    pub(crate) viewport: Cell<crate::protocol::Viewport>,
    pub(crate) frame_host: Option<ChildFrameHost>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-evaluate — replies live outside the realm: a document.open() step replaces it mid-evaluation.
    pub(crate) evaluation_replies: Rc<RefCell<HashMap<String, EvaluationSlot>>>,
    pub(crate) events: EventTargetState,
    // https://html.spec.whatwg.org/multipage/interaction.html#dom-click
    pub(crate) clicks_in_progress: HashSet<NodeId>,
    // https://html.spec.whatwg.org/multipage/interaction.html#transient-activation
    pub(crate) transient_activation: Option<Instant>,
    // https://html.spec.whatwg.org/multipage/interaction.html#dom-useractivation-hasbeenactive
    pub(crate) sticky_activation: bool,
}

pub(crate) struct World {
    pub(crate) runtime: FrameRuntime,
    // https://w3c.github.io/hr-time/#dfn-time-origin
    hr_origin: Instant,
    pub(crate) kind: GlobalKind,
    realm: crate::task_queue::RealmId,
    pub(crate) doc: Rc<RefCell<DocumentData>>,
    pub(crate) win: Rc<RefCell<WindowData>>,
    pub(crate) realm_context: Option<rquickjs::Context>,
    // https://tc39.es/ecma262/#sec-code-realms
    realm_slot: Weak<OnceCell<crate::js::JsRealm>>,
    // https://html.spec.whatwg.org/multipage/workers.html#dom-dedicatedworkerglobalscope-close
    pub(crate) worker_close_requested: Rc<Cell<bool>>,
    // https://w3c.github.io/webappsec-csp/#can-compile-strings
    pub(crate) compiling_handler: Cell<bool>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#method-evaluate
    pub(crate) browser_eval_depth: Cell<usize>,
    // https://w3c.github.io/webdriver-bidi/#command-script-evaluate
    pub(crate) driver_timers: RefCell<HashSet<i32>>,
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld
    pub(crate) isolated: Option<IsolatedRealm>,
    pub(crate) wrappers: Rc<NodeWrappers>,
    pub(crate) handles: RealmHandles,
    // https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#timer-initialisation-steps
    pub(crate) timer_string: Cell<bool>,
    pub(crate) outbox: Outbox,
    // https://drafts.csswg.org/resize-observer/#html-event-loop
    // https://w3c.github.io/IntersectionObserver/#run-the-update-intersection-observations-steps
    pub(crate) observations_pending: Rc<Cell<bool>>,
    // https://html.spec.whatwg.org/multipage/webappapis.html#queue-a-task
    task_sink: crate::task_queue::TaskSink,
    // https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializeinternal
    pub(crate) shared_buffers: RefCell<SharedBufferState>,
    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-file-dialog-opened
    file_pickers: BTreeMap<u64, NodeId>,
    next_file_picker: u64,
    // https://tc39.es/ecma262/#sec-code-realms — set in the world of a closed window while script can reach its realm
    pub(crate) closed_window: Weak<()>,
}

// https://tc39.es/ecma262/#sec-code-realms
#[derive(Default)]
pub(crate) struct RealmHandles {
    pub(crate) window_object: Option<Persistent<Object<'static>>>,
    pub(crate) standalone_targets: HashMap<u64, Persistent<Object<'static>>>,
    pub(crate) standalone_listeners: HashMap<u64, Vec<Rc<Listener>>>,
    // https://html.spec.whatwg.org/multipage/webappapis.html#activate-an-event-handler
    pub(crate) standalone_managed_handlers: HashSet<(u64, String)>,
    pub(crate) next_standalone_target: u64,
    pub(crate) caches: RealmCaches,
    pub(crate) brands: HashMap<String, Persistent<Object<'static>>>,
    pub(crate) bridge: Option<Persistent<Object<'static>>>,
    pub(crate) deferred: crate::js::deferred::Definitions,
    pub(crate) pending_timings: crate::js::bindings::PendingTimings,
    pub(crate) animation_clock: crate::js::bindings::web_animations::AnimationClock,
    pub(crate) scroll_promises: Vec<crate::js::bindings::ScrollPromise>,
    pub(crate) location_object: Option<Persistent<Object<'static>>>,
    // https://dom.spec.whatwg.org/#concept-event-listener-inner-invoke
    pub(crate) current_event: Option<Persistent<Value<'static>>>,
    pub(crate) pristine_number: Option<Persistent<Function<'static>>>,
    pub(crate) pristine_boolean: Option<Persistent<Function<'static>>>,
    pub(crate) pristine_reflect_set: Option<Persistent<Function<'static>>>,
    pub(crate) pristine_queue_microtask: Option<Persistent<Function<'static>>>,
    pub(crate) pristine_eval_error: Option<Persistent<Function<'static>>>,
    pub(crate) pristine_blob: Option<Persistent<Constructor<'static>>>,
    pub(crate) pristine_set_timeout: Option<Persistent<Function<'static>>>,
    pub(crate) event_ctors: HashMap<String, Persistent<Object<'static>>>,
    pub(crate) weak_references: Option<WeakReferences>,
    pub(crate) deliver_mutations_fn: Option<Persistent<Function<'static>>>,
    pub(crate) update_selectedcontents_fn: Option<Persistent<Function<'static>>>,
}

// https://dom.spec.whatwg.org/#garbage-collection — dropped after every cell of the world is free again
pub(crate) type ScriptValues = Vec<Box<dyn std::any::Any>>;

fn trace_values<'a, 'b, 'js, T: Trace<'js> + 'b>(
    tracer: Tracer<'a, 'js>,
    values: impl IntoIterator<Item = &'b T>,
) {
    for value in values {
        value.trace(tracer);
    }
}

// https://dom.spec.whatwg.org/#garbage-collection
impl<'js> Trace<'js> for RealmHandles {
    fn trace<'a>(&self, tracer: Tracer<'a, 'js>) {
        let Self {
            window_object,
            standalone_targets,
            standalone_listeners,
            standalone_managed_handlers: _,
            next_standalone_target: _,
            caches,
            brands,
            bridge,
            deferred,
            pending_timings: _,
            animation_clock: _,
            scroll_promises,
            location_object,
            current_event,
            pristine_number,
            pristine_boolean,
            pristine_reflect_set,
            pristine_queue_microtask,
            pristine_eval_error,
            pristine_blob,
            pristine_set_timeout,
            event_ctors,
            weak_references,
            deliver_mutations_fn,
            update_selectedcontents_fn,
        } = self;
        trace_values(tracer, [window_object, bridge, location_object]);
        trace_values(tracer, standalone_targets.values());
        trace_values(tracer, brands.values());
        trace_values(tracer, event_ctors.values());
        trace_values(tracer, scroll_promises);
        trace_listeners(tracer, standalone_listeners.values().flatten());
        caches.trace(tracer);
        deferred.trace(tracer);
        current_event.trace(tracer);
        pristine_blob.trace(tracer);
        trace_values(
            tracer,
            [
                pristine_number,
                pristine_boolean,
                pristine_reflect_set,
                pristine_queue_microtask,
                pristine_eval_error,
                pristine_set_timeout,
                deliver_mutations_fn,
                update_selectedcontents_fn,
            ],
        );
        if let Some(WeakReferences { constructor, deref }) = weak_references {
            constructor.trace(tracer);
            deref.trace(tracer);
        }
    }
}

impl RealmHandles {
    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-document — aborting the document ends what its window still waits for
    pub(crate) fn leave_window(&mut self) {
        self.standalone_targets.clear();
        self.standalone_listeners.clear();
        self.standalone_managed_handlers.clear();
        self.scroll_promises.clear();
        self.current_event = None;
        self.caches.clear();
    }
}

impl<'js> Trace<'js> for RealmCaches {
    fn trace<'a>(&self, tracer: Tracer<'a, 'js>) {
        let Self {
            element_reference_cache,
            document_named,
            implementations,
            form_named_lists,
            selection_range,
        } = self;
        trace_values(
            tracer,
            element_reference_cache.values().map(|entry| &entry.object),
        );
        trace_values(tracer, document_named.values());
        trace_values(tracer, implementations.values());
        trace_values(tracer, form_named_lists.values());
        trace_values(tracer, selection_range.values().map(|(_, range)| range));
    }
}

// https://dom.spec.whatwg.org/#concept-event-listener-inner-invoke — a dispatch that runs shares the listener, and what it still uses must stay
fn trace_listeners<'a, 'b, 'js>(
    tracer: Tracer<'a, 'js>,
    listeners: impl IntoIterator<Item = &'b Rc<Listener>>,
) {
    for listener in listeners {
        if Rc::strong_count(listener) == 1 {
            listener.callback.trace(tracer);
            listener.signal.trace(tracer);
        }
    }
}

// https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializeinternal
#[derive(Default)]
pub(crate) struct SharedBufferState {
    buffers: Vec<rquickjs::SharedBufferLease>,
    bases: Vec<usize>,
    completed: Vec<rquickjs::SharedBufferLease>,
    message: Option<Vec<rquickjs::SharedBufferLease>>,
}

// https://html.spec.whatwg.org/multipage/webappapis.html#event-handler-value
#[derive(Clone)]
pub(crate) enum HandlerValue {
    Null,
    Value(Persistent<Value<'static>>),
    Raw(String),
}

// https://html.spec.whatwg.org/multipage/webappapis.html#event-handler-map
#[derive(Clone)]
pub(crate) struct EventHandlerSlot {
    pub(crate) value: HandlerValue,
    pub(crate) listener: Option<Rc<Listener>>,
}

// https://html.spec.whatwg.org/multipage/webappapis.html#event-handler-map — every script world of a frame has its own map, so a content script cannot read or replace a handler of the page.
#[derive(PartialEq, Eq, Hash)]
struct HandlerKey {
    script_world: crate::task_queue::RealmId,
    node: Option<NodeId>,
    name: String,
}

impl HandlerKey {
    fn new(script_world: crate::task_queue::RealmId, node: Option<NodeId>, name: &str) -> Self {
        Self {
            script_world,
            node,
            name: name.to_owned(),
        }
    }
}

// https://dom.spec.whatwg.org/#interface-eventtarget
// https://html.spec.whatwg.org/multipage/webappapis.html#event-handlers
#[derive(Default)]
pub(crate) struct EventTargetState {
    listeners: HashMap<EventTargetKey, Vec<Rc<Listener>>>,
    // https://html.spec.whatwg.org/multipage/webappapis.html#event-handlers
    handlers: HashMap<HandlerKey, EventHandlerSlot>,
}

impl EventTargetState {
    // https://dom.spec.whatwg.org/#garbage-collection
    fn trace(&self, tracer: Tracer<'_, '_>) {
        trace_listeners(tracer, self.listeners.values().flatten());
        for slot in self.handlers.values() {
            if let HandlerValue::Value(value) = &slot.value {
                value.trace(tracer);
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
    fn window_listens_to(&self, typ: &str) -> bool {
        self.listeners
            .get(&EventTargetKey::Window)
            .is_some_and(|list| {
                list.iter()
                    .any(|listener| listener.typ == typ && !listener.removed.get())
            })
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#event-handlers
    fn reset_for_navigation(&mut self) {
        self.listeners.clear();
        self.handlers.retain(|key, slot| {
            if key.node.is_none() {
                slot.listener = None;
                true
            } else {
                false
            }
        });
    }

    fn forget_document(&mut self, keep: impl Fn(NodeId) -> bool) {
        self.handlers.retain(|key, _| key.node.is_none_or(&keep));
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps
    fn clear_document(&mut self, in_document: impl Fn(NodeId) -> bool, erase_window: bool) {
        self.listeners.retain(|key, list| {
            let erase = match key {
                EventTargetKey::Node(node) => in_document(*node),
                EventTargetKey::Attribute { scope, .. } => in_document(*scope),
                EventTargetKey::Window => erase_window,
                EventTargetKey::Standalone(_) => false,
            };
            if erase {
                // https://dom.spec.whatwg.org/#concept-event-listener-inner-invoke — a dispatch holding this listener must skip it.
                for listener in list.iter() {
                    listener.removed.set(true);
                }
            }
            !erase
        });
        self.handlers.retain(|key, _| match key.node {
            None => !erase_window,
            Some(node) => !in_document(node),
        });
    }

    fn forget_realm(&mut self, realm: crate::task_queue::RealmId) {
        for list in self.listeners.values_mut() {
            list.retain(|listener| listener.realm != realm);
        }
        self.listeners.retain(|_, list| !list.is_empty());
        self.handlers.retain(|key, _| key.script_world != realm);
    }

    fn clear_realm(&mut self) {
        self.listeners.clear();
        self.handlers.clear();
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    fn prune_dead_nodes(&mut self, keep: impl Fn(NodeId) -> bool) {
        self.listeners.retain(|key, list| {
            let alive = match key {
                EventTargetKey::Node(node) => keep(*node),
                EventTargetKey::Attribute { scope, .. } => keep(*scope),
                EventTargetKey::Window | EventTargetKey::Standalone(_) => true,
            };
            if !alive {
                for listener in list.iter() {
                    listener.removed.set(true);
                }
            }
            alive
        });
        self.handlers.retain(|key, _| key.node.is_none_or(&keep));
    }
}

pub(crate) struct DynamicImportRequest {
    pub(crate) realm: crate::task_queue::RealmId,
    pub(crate) token: rquickjs::Persistent<rquickjs::Value<'static>>,
    pub(crate) basename: String,
    pub(crate) specifier: String,
    pub(crate) base_url: url::Url,
    pub(crate) key: crate::js::modules::ModuleKey,
    pub(crate) module_type: crate::js::modules::ModuleType,
    pub(crate) credentials: net::cors::CredentialsMode,
    pub(crate) nonce: String,
    pub(crate) referrer_policy: Option<net::ReferrerPolicy>,
    pub(crate) destination: net::csp::Destination,
}

pub(crate) enum RealmRequest {
    // https://html.spec.whatwg.org/multipage/webappapis.html#hostloadimportedmodule
    DynamicImport(DynamicImportRequest),
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps
    DocumentOpened(u32),
    Timer(super::TimeoutRequest),
    ClearTimer(super::ClearTimeoutRequest),
    Fetch(Box<super::JsFetchRequest>),
    AbortFetch(super::AbortFetchRequest),
    // https://fetch.spec.whatwg.org/#concept-http-network-fetch
    ReadBody {
        realm: crate::task_queue::RealmId,
        stream: StreamId,
    },
    // https://fetch.spec.whatwg.org/#fetch-controller-abort
    CancelBody(StreamId),
    // https://fetch.spec.whatwg.org/#concept-request-transmit-body
    SendUpload {
        realm: crate::task_queue::RealmId,
        upload: UploadId,
        part: UploadPart,
    },
    // https://websockets.spec.whatwg.org/#the-websocket-interface
    WebSocketOpen(WebSocketOpenRequest),
    // https://websockets.spec.whatwg.org/#concept-websocket-establish
    WebSocketFail {
        target: WebSocketTarget,
        id: WebSocketId,
    },
    WebSocketSend {
        id: WebSocketId,
        payload: WebSocketPayload,
    },
    WebSocketClose {
        id: WebSocketId,
        code: u16,
        reason: String,
    },
    WebSocketCancel(WebSocketId),
    Script {
        element: NodeId,
        run: ScriptRunMode,
        // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element — the parser decided the script kind and source before later scripts could mutate the element.
        prepared: Option<super::Script>,
    },
    Record(Box<crate::protocol::BrowserEvent>),
    HistoryPush {
        url: String,
        state: Option<String>,
        handling: crate::protocol::HistoryHandling,
    },
    HistoryTraverse {
        traversal: QueuedTraversal,
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#tn-current-session-history-step — when the traversal was queued.
        step: u64,
    },
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#stop-document-loading
    StopLoading,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate-to-a-fragment
    FragmentNavigation {
        old_url: Url,
        url: Url,
        handling: crate::protocol::HistoryHandling,
    },
    // https://cookiestore.spec.whatwg.org/#process-cookie-changes
    CookieChanges,
    // https://w3c.github.io/webappsec-csp/#report-violation
    CspViolation(Option<NodeId>, Vec<net::csp::Violation>),
    // https://w3c.github.io/webappsec-csp/#should-block-request
    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    WorkerBlocked(crate::worker::WorkerId, Vec<net::csp::Violation>),
    // https://html.spec.whatwg.org/multipage/semantics.html#attr-meta-http-equiv-refresh
    DeclarativeRefresh(String),
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-bindingCalled
    Binding {
        name: String,
        payload: String,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-consoleAPICalled
    Console {
        level: crate::protocol::ConsoleLevel,
        args: String,
        // https://w3c.github.io/webdriver-bidi/#type-script-StackTrace
        stack: Vec<crate::protocol::StackFrame>,
        // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld
        world: Option<String>,
    },
    // https://chromedevtools.github.io/devtools-protocol/tot/Runtime/#event-exceptionThrown
    ExceptionThrown {
        text: String,
        filename: String,
        line: u32,
        column: u32,
        // https://w3c.github.io/webdriver-bidi/#type-script-StackTrace
        stack: Vec<crate::protocol::StackFrame>,
    },
    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-file-dialog-opened
    // https://html.spec.whatwg.org/multipage/links.html#downloading-hyperlinks
    Browser(crate::protocol::BrowserEvent),
}

pub(crate) type Outbox = Rc<RefCell<VecDeque<RealmRequest>>>;

// https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#reflecting-content-attributes-in-idl-attributes:element
pub(crate) struct ElementReferenceCache {
    pub(crate) nodes: Vec<NodeId>,
    pub(crate) object: Persistent<Value<'static>>,
}

// https://html.spec.whatwg.org/multipage/webappapis.html#script-fetch-options
#[derive(Clone, Default)]
pub(crate) struct ScriptFetchOptions {
    pub(crate) credentials: net::cors::CredentialsMode,
    pub(crate) nonce: String,
    pub(crate) referrer_policy: Option<net::ReferrerPolicy>,
}

#[derive(Default)]
pub(crate) struct PendingStylesheet {
    pub(crate) count: usize,
    pub(crate) blocks: bool,
}

// https://w3c.github.io/ServiceWorker/#service-worker-client-concept
#[derive(Default)]
enum ServiceWorkerClient {
    #[default]
    Unregistered,
    // https://w3c.github.io/ServiceWorker/#service-worker-client-concept — the browser refuses a document that cannot have a service worker.
    Refused,
    Registered(Box<service_workers::RegisteredClient>),
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#iframe-load-in-progress
// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#mute-iframe-load
#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum IframeLoadState {
    #[default]
    Idle,
    InProgress,
    Muted,
}

#[derive(Default)]
pub(crate) struct DocumentState {
    service_worker_client: ServiceWorkerClient,
    pub(crate) applied_csp_metas: HashSet<NodeId>,
    // https://w3c.github.io/webappsec-csp/#is-base-allowed-for-document
    pub(crate) blocked_bases: HashSet<NodeId>,
    // https://html.spec.whatwg.org/multipage/semantics.html#frozen-base-url — the element whose href the document uses now
    frozen_base: Option<NodeId>,
    // https://html.spec.whatwg.org/multipage/semantics.html#the-base-element
    pub(crate) base_href_seen: HashMap<NodeId, Option<String>>,
    base_results: HashMap<NodeId, Option<Url>>,
    frame_navigations: Vec<FrameNavigation>,
    pub(crate) lazy_frames: super::lazy_load::LazyFrames,
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
    pub(crate) unload_counter: u32,
    // https://html.spec.whatwg.org/multipage/scripting.html#parser-inserted
    pub(crate) parser_inserted: HashSet<NodeId>,
    // https://html.spec.whatwg.org/multipage/semantics.html#has-a-style-sheet-that-is-blocking-scripts
    pub(crate) pending_stylesheets: HashMap<(String, Option<NodeId>), PendingStylesheet>,
    // https://html.spec.whatwg.org/multipage/semantics.html#has-a-style-sheet-that-is-blocking-scripts
    pub(crate) parser_stylesheet_urls: HashSet<String>,
    // https://html.spec.whatwg.org/multipage/semantics.html#has-a-style-sheet-that-is-blocking-scripts
    pub(crate) settled_stylesheets: HashSet<(String, NodeId)>,
    // https://html.spec.whatwg.org/multipage/scripting.html#script-force-async
    pub(crate) script_force_async_cleared: HashSet<NodeId>,
    // https://encoding.spec.whatwg.org/#dom-textdecoder-decode
    pub(crate) decoders: HashMap<u64, DecoderSession>,
    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-currentscript
    pub current_script: Option<NodeId>,
    // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-the-descendants-of-and-link-a-module-script
    pub(crate) module_fetch_root: Option<NodeId>,
    // https://html.spec.whatwg.org/multipage/timers-and-user-prompts.html#timer-initialisation-steps
    pub(crate) timer_script: Option<ScriptFetchOptions>,
    // https://html.spec.whatwg.org/multipage/webappapis.html#script-fetch-options
    pub(crate) classic_script_options: HashMap<String, ScriptFetchOptions>,
    // https://w3c.github.io/webdriver-bidi/#type-script-StackFrame
    pub(crate) inline_script_lines: HashMap<String, u32>,
    // https://html.spec.whatwg.org/multipage/webappapis.html#module-map
    pub(crate) module_map: crate::js::modules::ModuleMap,
    // https://tc39.es/ecma262/#sec-hostresolveimportedmodule
    pub(crate) current_script_url: Option<Url>,
    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    pub(crate) module_client_origin: Option<url::Origin>,
    // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-a-single-module-script
    pub(crate) module_credentials: Option<net::cors::CredentialsMode>,
    // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-a-single-module-script
    pub(crate) declaring_module: bool,
    // https://w3c.github.io/webappsec-referrer-policy/#integration-with-html
    pub(crate) worker_referrer_policy: Option<net::ReferrerPolicy>,
    // https://html.spec.whatwg.org/multipage/browsers.html#initialize-a-policy-container-from-a-fetch-response
    pub(crate) worker_module_csp: Option<net::csp::List>,
    // https://html.spec.whatwg.org/multipage/webappapis.html#fetch-a-single-module-script
    // https://html.spec.whatwg.org/multipage/workers.html#worker-processing-model
    pub(crate) worker_owner_csp: Option<net::csp::List>,
    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-csp-is-bypassed
    pub(crate) bypass_csp: bool,

    remote_ids: HashMap<NodeId, u64>,
    remote_nodes: HashMap<u64, NodeId>,
    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#nonce-attributes
    pub(crate) nonce_slots: HashMap<NodeId, String>,
    // https://html.spec.whatwg.org/multipage/interactive-elements.html#the-dialog-element:dom-dialog-returnvalue
    pub(crate) dialog_return_values: HashMap<NodeId, crate::dom_string::DomString>,
    // https://html.spec.whatwg.org/multipage/interactive-elements.html#the-dialog-element:previously-focused-element
    pub(crate) dialog_previously_focused: HashMap<NodeId, Option<NodeId>>,
    // https://html.spec.whatwg.org/multipage/forms.html#past-names-map
    pub(crate) form_past_names: std::cell::RefCell<HashMap<NodeId, Vec<(String, NodeId)>>>,
    // https://w3c.github.io/webappsec-csp/#create-violation-for-global
    pub(crate) creator_stacks: HashMap<NodeId, CreatorInfo>,
    // https://w3c.github.io/webappsec-csp/#report-violation
    pub(crate) reported_handlers: HashMap<(NodeId, String), String>,
    pub(crate) controls: HashMap<NodeId, ControlState>,
    // https://html.spec.whatwg.org/multipage/parsing.html#the-input-stream — keyed by document so `document.open()` on an inert document cannot disturb the main parser.
    pub(crate) html_parsers: HashMap<u32, crate::html_parse::HtmlParser>,
    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element — a script the tokenizer paused on before the realm existed or before document_start scripts ran.
    pub(crate) pending_parser_script: Option<(u32, NodeId, bool)>,
    // https://html.spec.whatwg.org/multipage/parsing.html#script-nesting-level
    pub(crate) script_nesting_level: usize,
    // https://html.spec.whatwg.org/multipage/parsing.html#create-an-element-for-the-token
    pub(crate) parser_calling_script: crate::document::parser::CallingScript,
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#throw-on-dynamic-markup-insertion-counter
    pub(crate) throw_on_dynamic_markup_insertion: usize,
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#ignore-opens-during-unload-counter
    pub(crate) ignore_opens_during_unload: usize,
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#ignore-destructive-writes-counter
    pub(crate) ignore_destructive_writes: HashMap<u32, std::num::NonZeroUsize>,
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#active-parser-was-aborted
    pub(crate) active_parser_aborted: bool,
    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#iframe-load-event-steps
    pub(crate) iframe_load: IframeLoadState,
    // https://html.spec.whatwg.org/multipage/scripting.html#pending-parsing-blocking-script
    pub(crate) pending_blocking_script: Option<NodeId>,
    // https://html.spec.whatwg.org/multipage/scripting.html#list-of-scripts-that-will-execute-when-the-document-has-finished-parsing
    pub(crate) deferred_parser_scripts: std::collections::VecDeque<NodeId>,
    // https://html.spec.whatwg.org/multipage/scripting.html#list-of-scripts-that-will-execute-in-order-as-soon-as-possible
    pub(crate) in_order_scripts: std::collections::VecDeque<NodeId>,
    // https://html.spec.whatwg.org/multipage/dom.html#block-rendering — the scripts that joined the render-blocking element set when they were prepared.
    pub(crate) render_blocking_scripts: HashSet<NodeId>,
    // https://html.spec.whatwg.org/multipage/scripting.html#execute-the-script-element — a script's result while its execution is deferred.
    pub(crate) classic_script_results: HashMap<NodeId, ClassicScriptResult>,
    // https://html.spec.whatwg.org/multipage/parsing.html#the-end — `document.close()` finished the tokenizer; the document still owes the end steps.
    pub(crate) parser_end_pending: HashSet<u32>,
}

// https://html.spec.whatwg.org/multipage/urls-and-fetching.html#blocking-attributes
pub(crate) fn has_render_blocking_token(base: layout::DocRef<'_>, element: layout::NodeId) -> bool {
    crate::dom::tree::attr(base, element, "blocking").is_some_and(|tokens| {
        tokens
            .split_ascii_whitespace()
            .any(|token| token.eq_ignore_ascii_case("render"))
    })
}

// https://html.spec.whatwg.org/multipage/scripting.html#execute-the-script-element
pub(crate) enum ClassicScriptResult {
    Pending,
    Ready { source: String, filename: String },
    Failed,
}

// https://html.spec.whatwg.org/multipage/scripting.html#execute-the-script-element
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScriptRunMode {
    // https://html.spec.whatwg.org/multipage/scripting.html#set-of-scripts-that-will-execute-as-soon-as-possible
    WhenReady,
    // https://html.spec.whatwg.org/multipage/scripting.html#list-of-scripts-that-will-execute-in-order-as-soon-as-possible
    InOrder,
    // https://html.spec.whatwg.org/multipage/scripting.html#list-of-scripts-that-will-execute-when-the-document-has-finished-parsing
    WhenDocumentFinishedParsing,
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#the-constraint-validation-api
#[derive(Clone, Debug, Default)]
pub(crate) struct ControlState {
    pub(crate) user_edited: bool,
    pub(crate) value_before_user_edit: Option<String>,
    pub(crate) bad_input: bool,
    pub(crate) custom_validity: Vec<u16>,
    pub(crate) number_buffer: Option<String>,
    pub(crate) caret: Option<u32>,
    pub(crate) output_value_mode: bool,
    pub(crate) output_default_value: Option<Vec<u16>>,
}

impl ControlState {
    pub(crate) fn clear_edit_state(&mut self) {
        self.user_edited = false;
        self.bad_input = false;
        self.number_buffer = None;
        self.caret = None;
    }

    pub(crate) fn clear_edit_position(&mut self) {
        self.number_buffer = None;
        self.caret = None;
    }
}

impl DocumentState {
    fn reset(&mut self) {
        self.service_worker_client = ServiceWorkerClient::Unregistered;
        self.applied_csp_metas.clear();
        self.blocked_bases.clear();
        self.frozen_base = None;
        self.base_href_seen.clear();
        self.base_results.clear();
        self.frame_navigations.clear();
        self.lazy_frames.clear();
        self.unload_counter = 0;
        self.parser_inserted.clear();
        self.pending_stylesheets.clear();
        self.parser_stylesheet_urls.clear();
        self.settled_stylesheets.clear();
        self.script_force_async_cleared.clear();
        self.decoders.clear();
        self.current_script = None;
        self.module_fetch_root = None;
        self.module_map.clear();
        self.current_script_url = None;
        self.timer_script = None;
        self.classic_script_options.clear();
        self.inline_script_lines.clear();
        self.module_client_origin = None;
        self.module_credentials = None;
        self.declaring_module = false;
        self.worker_referrer_policy = None;
        self.worker_module_csp = None;
        self.worker_owner_csp = None;
        self.remote_ids.clear();
        self.remote_nodes.clear();
        self.dialog_return_values.clear();
        self.dialog_previously_focused.clear();
        self.form_past_names.borrow_mut().clear();
        self.html_parsers.clear();
        self.pending_parser_script = None;
        self.script_nesting_level = 0;
        self.throw_on_dynamic_markup_insertion = 0;
        self.ignore_opens_during_unload = 0;
        self.ignore_destructive_writes.clear();
        self.active_parser_aborted = false;
        self.iframe_load = IframeLoadState::Idle;
        self.pending_blocking_script = None;
        self.deferred_parser_scripts.clear();
        self.in_order_scripts.clear();
        self.render_blocking_scripts.clear();
        self.classic_script_results.clear();
        self.parser_end_pending.clear();
    }

    // https://dom.spec.whatwg.org/#concept-node-adopt
    pub(crate) fn transfer_node(&mut self, target: &mut Self, node: NodeId) {
        if let Some(nonce) = self.nonce_slots.remove(&node) {
            target.nonce_slots.insert(node, nonce);
        }
        if let Some(control) = self.controls.remove(&node) {
            target.controls.insert(node, control);
        }
        if let Some(value) = self.dialog_return_values.remove(&node) {
            target.dialog_return_values.insert(node, value);
        }
        if let Some(focused) = self.dialog_previously_focused.remove(&node) {
            target.dialog_previously_focused.insert(node, focused);
        }
        // https://html.spec.whatwg.org/multipage/scripting.html#script-force-async
        if self.script_force_async_cleared.remove(&node) {
            target.script_force_async_cleared.insert(node);
        }
        // https://html.spec.whatwg.org/multipage/scripting.html#parser-document
        if self.parser_inserted.remove(&node) {
            target.parser_inserted.insert(node);
        }
    }

    fn forget_document(&mut self, document: u32, keep: impl Fn(NodeId) -> bool) {
        self.prune_dead_nodes(&keep);
        self.remote_ids.retain(|node, _| keep(*node));
        self.remote_nodes.retain(|_, node| keep(*node));
        self.in_order_scripts.retain(|node| keep(*node));
        self.ignore_destructive_writes.remove(&document);
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    fn collect_roots(&self, out: &mut Vec<NodeId>, edges: &mut Vec<(NodeId, NodeId)>) {
        for (_, node) in self.pending_stylesheets.keys() {
            if let Some(node) = node {
                out.push(*node);
            }
        }
        if let Some(script) = self.current_script {
            out.push(script);
        }
        if let Some(root) = self.module_fetch_root {
            out.push(root);
        }
        out.extend(self.remote_nodes.values().copied());
        for (&dialog, &focused) in &self.dialog_previously_focused {
            if let Some(focused) = focused {
                edges.push((dialog, focused));
            }
        }
        for (&form, entries) in self.form_past_names.borrow().iter() {
            for (_, control) in entries {
                edges.push((form, *control));
            }
        }
        for parser in self.html_parsers.values() {
            parser.collect_nodes(out);
        }
        if let Some((_, node, _)) = self.pending_parser_script {
            out.push(node);
        }
        if let Some(script) = self.pending_blocking_script {
            out.push(script);
        }
        out.extend(self.deferred_parser_scripts.iter().copied());
        out.extend(self.in_order_scripts.iter().copied());
        out.extend(self.render_blocking_scripts.iter().copied());
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    fn prune_dead_nodes(&mut self, keep: impl Fn(NodeId) -> bool) {
        self.lazy_frames.retain(&keep);
        self.applied_csp_metas.retain(|node| keep(*node));
        self.blocked_bases.retain(|node| keep(*node));
        self.base_href_seen.retain(|node, _| keep(*node));
        self.base_results.retain(|node, _| keep(*node));
        self.parser_inserted.retain(|node| keep(*node));
        self.settled_stylesheets.retain(|(_, node)| keep(*node));
        self.script_force_async_cleared.retain(|node| keep(*node));
        self.nonce_slots.retain(|node, _| keep(*node));
        self.creator_stacks.retain(|node, _| keep(*node));
        self.reported_handlers.retain(|(node, _), _| keep(*node));
        self.controls.retain(|node, _| keep(*node));
        self.dialog_return_values.retain(|node, _| keep(*node));
        self.dialog_previously_focused.retain(|node, _| keep(*node));
        self.classic_script_results.retain(|node, _| keep(*node));
        self.form_past_names.borrow_mut().retain(|form, entries| {
            if !keep(*form) {
                return false;
            }
            entries.retain(|(_, control)| keep(*control));
            !entries.is_empty()
        });
    }
}

#[derive(Clone, Debug)]
pub(crate) struct CreatorInfo {
    pub url: String,
    pub line: u32,
    pub column: u32,
}

pub(crate) struct DecoderSession {
    pub(crate) decoder: encoding_rs::Decoder,
    pub(crate) encoding: &'static encoding_rs::Encoding,
    pub(crate) ignore_bom: bool,
    pub(crate) carry: Vec<u8>,
}

impl DecoderSession {
    pub(crate) fn fresh(encoding: &'static encoding_rs::Encoding, ignore_bom: bool) -> Self {
        let decoder = if ignore_bom {
            encoding.new_decoder_without_bom_handling()
        } else {
            encoding.new_decoder_with_bom_removal()
        };
        Self {
            decoder,
            encoding,
            ignore_bom,
            carry: Vec::new(),
        }
    }
}

impl Drop for World {
    fn drop(&mut self) {
        if self.isolated.is_none() {
            self.unload_object_urls_for_frame();
        }
    }
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
pub(crate) struct WindowOpenPlan {
    pub(crate) url: Option<Url>,
    pub(crate) opener: crate::protocol::OpenerPolicy,
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
    pub(crate) withholds: bool,
}

// https://html.spec.whatwg.org/multipage/document-sequences.html#the-rules-for-choosing-a-navigable
pub(crate) struct NavigationIntent<'a> {
    pub(crate) url: Option<&'a Url>,
    pub(crate) target: &'a TargetName,
    pub(crate) opener: crate::protocol::OpenerPolicy,
    pub(crate) payload: &'a crate::protocol::NavigationPayload,
    pub(crate) referrer_policy: Option<net::ReferrerPolicy>,
    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#planned-navigation
    pub(crate) form: Option<NodeId>,
    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#form-submission-algorithm — the navigable whose history entry is replaced if it is the chosen one.
    pub(crate) replaces: Option<FrameId>,
}

// https://html.spec.whatwg.org/multipage/document-sequences.html#creating-a-new-auxiliary-browsing-context
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpenedNavigable {
    Frame(FrameId),
    Tab(crate::protocol::WindowId),
}

macro_rules! build_world {
    (
        $runtime:expr,
        $hr_origin:expr,
        $realm:expr,
        $doc:expr,
        $win:expr,
        $isolated:expr,
        $wrappers:expr,
        $outbox:expr,
        $observations_pending:expr,
        $task_sink:expr
    ) => {
        World {
            runtime: $runtime,
            hr_origin: $hr_origin,
            kind: GlobalKind::Document,
            realm: $realm,
            doc: $doc,
            win: $win,
            realm_context: None,
            realm_slot: Weak::new(),
            worker_close_requested: Rc::new(Cell::new(false)),
            closed_window: Weak::new(),
            compiling_handler: Cell::new(false),
            browser_eval_depth: Cell::new(0),
            driver_timers: RefCell::new(HashSet::new()),
            isolated: $isolated,
            wrappers: $wrappers,
            handles: RealmHandles::default(),
            timer_string: Cell::new(false),
            outbox: $outbox,
            observations_pending: $observations_pending,
            task_sink: $task_sink,
            shared_buffers: RefCell::new(SharedBufferState::default()),
            file_pickers: BTreeMap::new(),
            next_file_picker: 0,
        }
    };
}

// https://html.spec.whatwg.org/multipage/semantics.html#the-base-element
pub(crate) fn first_base_element(
    parsed: crate::documents::ParsedRef<'_>,
) -> Option<(NodeId, String)> {
    let base = parsed.base();
    let mut stack = vec![base.root_node().id];
    while let Some(current) = stack.pop() {
        let Some(node) = base.get_node(current) else {
            continue;
        };
        if node.data.downcast_element().is_some_and(|element| {
            element.name.ns == crate::dom::tree::html_namespace()
                && element.name.local.as_str() == "base"
        }) && let Some(value) = crate::dom::tree::attr(base, current, "href")
        {
            return Some((current, value.to_owned()));
        }
        stack.extend(node.children_iter(base.tree()).rev());
    }
    None
}

impl World {
    pub(crate) fn new(
        document_url: Url,
        frame: FrameId,
        runtime: &FrameRuntime,
        init_scripts: SharedInitScripts,
        bindings: Rc<RefCell<Vec<String>>>,
    ) -> Self {
        Self::with_target(
            document_url,
            ExecutionTarget::Frame(frame),
            runtime,
            init_scripts,
            bindings,
        )
    }

    fn with_target(
        document_url: Url,
        target: ExecutionTarget,
        runtime: &FrameRuntime,
        init_scripts: SharedInitScripts,
        bindings: Rc<RefCell<Vec<String>>>,
    ) -> Self {
        let secure_context = secure_context::is_secure_environment(
            &document_url,
            secure_context::CreatorContext::None,
        );
        let realm = runtime.registry.borrow_mut().allocate_realm();
        let origin = web_origin::from_url(&document_url);
        let doc = Rc::new(RefCell::new(DocumentData {
            left: None,
            document: None,
            owned: HashSet::new(),
            pending_frames: Vec::new(),
            parsed_frames: ParsedFrames::default(),
            referrer_url: document_url.clone(),
            document_referrer: None,
            creation_url: document_url.clone(),
            inherited_cookie_url: None,
            document_url,
            base_url: None,
            origin,
            domain: Rc::new(RefCell::new(None)),
            top_level: None,
            first_party: true,
            parent_context: None,
            same_site_cookie_policy: net::SameSiteCookiePolicy::All,
            policy: PolicyContainer {
                secure_context,
                ..PolicyContainer::default()
            },
            import_map: crate::js::modules::ImportMap::default(),
            sandbox: SandboxFlags::default(),
            history: crate::tab_history::DocumentHistory::new(runtime.shared.clone(), target),
            scroll_restore: None,
            navigation_type: crate::protocol::NavigationType::default(),
            lifecycle: DocumentLifecycle::InitialAboutBlank,
            input_files: HashMap::new(),
            input_file_list: HashMap::new(),
            font_registrations: HashMap::new(),
            next_font_registration: 1,
            parser_active: false,
            state: DocumentState::default(),
            blob_scope: runtime.next_blob_scope(),
            insertion_load_fired: HashSet::new(),
            stream_closed: false,
        }));
        let win = Rc::new(RefCell::new(WindowData {
            target,
            own_window: None,
            script_created: false,
            closing: Cell::new(false),
            init_scripts,
            bindings,
            viewport: Cell::new(crate::engine::DEFAULT_VIEWPORT),
            frame_host: None,
            evaluation_replies: Rc::new(RefCell::new(HashMap::new())),
            events: EventTargetState::default(),
            clicks_in_progress: HashSet::new(),
            transient_activation: None,
            sticky_activation: false,
        }));
        build_world!(
            runtime.clone(),
            runtime.clock.monotonic(),
            realm,
            doc,
            win,
            None,
            Rc::clone(&runtime.wrappers),
            Rc::new(RefCell::new(VecDeque::new())),
            Rc::new(Cell::new(false)),
            crate::task_queue::TaskSink::noop()
        )
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld
    pub(crate) fn new_isolated(main: &Self, name: String) -> Self {
        let wrappers = NodeWrappers::new(&main.runtime.documents);
        let realm = {
            let mut registry = main.runtime.registry.borrow_mut();
            registry.register_isolated_wrappers(&wrappers);
            registry.allocate_realm()
        };
        build_world!(
            main.runtime.clone(),
            main.hr_origin,
            realm,
            Rc::clone(&main.doc),
            Rc::clone(&main.win),
            Some(IsolatedRealm {
                name,
                csp: None,
                extension: None,
            }),
            wrappers,
            Rc::clone(&main.outbox),
            Rc::clone(&main.observations_pending),
            main.task_sink.clone()
        )
    }

    pub(crate) fn doc(&self) -> Ref<'_, DocumentData> {
        self.doc.borrow()
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#concept-n-noscript
    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-scripting-is-enabled
    pub(crate) fn scripting_disabled(&self) -> bool {
        self.doc().sandbox.scripts_disabled() || self.runtime.emulation.borrow().scripting_disabled
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#concept-n-script — a document without a browsing context never has scripting enabled.
    pub(crate) fn scripting_enabled_for(&self, node: NodeId) -> bool {
        self.owner_document(node)
            .is_some_and(|document| self.scripting_enabled_in(document))
    }

    pub(crate) fn scripting_enabled_in(&self, document: u32) -> bool {
        !self.scripting_disabled()
            && self
                .runtime
                .documents
                .borrow()
                .parsed_ref(document)
                .is_some_and(|parsed| parsed.document.base.scripting_enabled())
    }

    pub(crate) fn doc_mut(&self) -> RefMut<'_, DocumentData> {
        self.doc.borrow_mut()
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
    pub(crate) fn is_unloading(&self) -> bool {
        self.doc.borrow().state.unload_counter > 0
    }

    pub(crate) fn win(&self) -> Ref<'_, WindowData> {
        self.win.borrow()
    }

    pub(crate) fn win_mut(&self) -> RefMut<'_, WindowData> {
        self.win.borrow_mut()
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld — the main world of every frame is one script world, and each isolated world is its own.
    pub(crate) fn script_world(&self) -> crate::task_queue::RealmId {
        if self.is_isolated() {
            self.realm_id()
        } else {
            crate::task_queue::RealmId::NONE
        }
    }

    pub(crate) fn shares_window_with(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.win, &other.win)
    }

    pub(crate) fn is_isolated(&self) -> bool {
        self.isolated.is_some()
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld
    pub(crate) fn isolated_name(&self) -> Option<&str> {
        self.isolated
            .as_ref()
            .map(|isolated| isolated.name.as_str())
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds
    pub(crate) fn isolated_extension(&self) -> Option<::extensions::ExtensionId> {
        self.isolated
            .as_ref()
            .and_then(|isolated| isolated.extension)
    }

    // https://developer.chrome.com/docs/extensions/develop/concepts/content-scripts#work-in-isolated-worlds
    pub(crate) fn set_isolated_extension(&mut self, extension: ::extensions::ExtensionId) {
        if let Some(isolated) = self.isolated.as_mut() {
            isolated.extension = Some(extension);
        }
    }

    // https://w3c.github.io/webappsec-csp/#csp-list
    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld
    pub(crate) fn effective_csp(&self) -> net::csp::List {
        match &self.isolated {
            Some(isolated) => isolated.csp.clone().unwrap_or_default(),
            None => self.doc.borrow().policy.csp.clone(),
        }
    }

    // https://html.spec.whatwg.org/multipage/workers.html#dedicated-workers-and-the-dedicatedworkerglobalscope-interface
    pub(crate) fn new_worker(
        document_url: Url,
        parent: ExecutionTarget,
        runtime: &FrameRuntime,
        id: crate::worker::WorkerId,
        name: String,
        module: bool,
    ) -> Self {
        let mut world = Self::with_target(
            document_url,
            ExecutionTarget::Worker(id),
            runtime,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
        );
        world.kind = GlobalKind::DedicatedWorker {
            id,
            parent,
            name,
            module,
        };
        world
    }

    // https://w3c.github.io/ServiceWorker/#serviceworkerglobalscope-interface
    pub(crate) fn new_service_worker(
        document_url: Url,
        runtime: &FrameRuntime,
        id: crate::worker::WorkerId,
        service_worker: crate::worker::ServiceWorkerContext,
        module: bool,
    ) -> Self {
        let mut world = Self::with_target(
            document_url,
            ExecutionTarget::Worker(id),
            runtime,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
        );
        world.kind = GlobalKind::ServiceWorker {
            id,
            worker: service_worker.worker,
            scope: service_worker.scope,
            script_fetch: service_worker.script_fetch,
            module,
        };
        world
    }

    // https://html.spec.whatwg.org/multipage/workers.html#shared-workers-and-the-sharedworkerglobalscope-interface
    pub(crate) fn new_shared_worker(
        document_url: Url,
        runtime: &FrameRuntime,
        id: crate::worker::WorkerId,
        name: String,
        module: bool,
    ) -> Self {
        let mut world = Self::with_target(
            document_url,
            ExecutionTarget::Worker(id),
            runtime,
            Rc::new(RefCell::new(Vec::new())),
            Rc::new(RefCell::new(Vec::new())),
        );
        world.kind = GlobalKind::SharedWorker { id, name, module };
        world
    }

    pub(crate) fn is_shared_worker(&self) -> bool {
        matches!(self.kind, GlobalKind::SharedWorker { .. })
    }

    // https://w3c.github.io/ServiceWorker/#serviceworkerglobalscope-interface
    pub(crate) fn is_service_worker(&self) -> bool {
        matches!(self.kind, GlobalKind::ServiceWorker { .. })
    }

    pub(crate) fn service_worker(&self) -> Option<(u64, &str)> {
        match &self.kind {
            GlobalKind::ServiceWorker { worker, scope, .. } => Some((*worker, scope)),
            _ => None,
        }
    }

    // https://w3c.github.io/ServiceWorker/#update-algorithm — step 8
    pub(crate) fn worker_script_cache(&self) -> net::RequestCache {
        match &self.kind {
            GlobalKind::ServiceWorker { script_fetch, .. } if script_fetch.revalidates_script() => {
                net::RequestCache::NoCache
            }
            _ => net::RequestCache::Default,
        }
    }

    // https://w3c.github.io/ServiceWorker/#importscripts-method
    pub(crate) fn imported_script_cache(&self) -> net::RequestCache {
        match &self.kind {
            GlobalKind::ServiceWorker { script_fetch, .. }
                if script_fetch.revalidates_imports() =>
            {
                net::RequestCache::NoCache
            }
            _ => net::RequestCache::Default,
        }
    }

    pub(crate) fn worker_is_module(&self) -> bool {
        match &self.kind {
            GlobalKind::Document => false,
            GlobalKind::DedicatedWorker { module, .. }
            | GlobalKind::SharedWorker { module, .. }
            | GlobalKind::ServiceWorker { module, .. } => *module,
        }
    }

    pub(crate) fn worker_name(&self) -> Option<&str> {
        match &self.kind {
            GlobalKind::Document | GlobalKind::ServiceWorker { .. } => None,
            GlobalKind::DedicatedWorker { name, .. } | GlobalKind::SharedWorker { name, .. } => {
                Some(name)
            }
        }
    }

    pub(crate) fn worker_id(&self) -> Option<crate::worker::WorkerId> {
        match &self.kind {
            GlobalKind::Document => None,
            GlobalKind::DedicatedWorker { id, .. }
            | GlobalKind::SharedWorker { id, .. }
            | GlobalKind::ServiceWorker { id, .. } => Some(*id),
        }
    }

    pub(crate) fn worker_parent(&self) -> Option<ExecutionTarget> {
        match &self.kind {
            GlobalKind::Document
            | GlobalKind::SharedWorker { .. }
            | GlobalKind::ServiceWorker { .. } => None,
            GlobalKind::DedicatedWorker { parent, .. } => Some(*parent),
        }
    }

    pub(crate) fn clear_observers(&mut self) {
        let owner = self.target();
        self.runtime
            .registry
            .borrow_mut()
            .observers
            .forget_owner(owner, &mut self.runtime.documents.borrow_mut());
    }

    pub(crate) fn replace_document(&mut self, parsed: Parsed, window: WindowObject) -> u32 {
        let replaced = self.main_document_id();
        self.drop_active_document();
        let id = self.runtime.documents.borrow_mut().insert(parsed);
        {
            let mut doc = self.doc.borrow_mut();
            doc.document = Some(id);
            doc.lifecycle = DocumentLifecycle::Loading;
            doc.owned.insert(id);
            doc.state.reset();
        }
        if let Some(container) = self.container()
            && let Some(root) = self.main_document_root()
        {
            self.runtime
                .registry
                .borrow_mut()
                .set_frame_document(container, root);
        }
        self.handles.caches.clear();
        self.clear_outbox();
        match window {
            WindowObject::New => {
                // https://html.spec.whatwg.org/multipage/interaction.html#user-activation-data-model
                self.forget_user_activation();
                // https://html.spec.whatwg.org/multipage/webappapis.html#event-handlers
                self.win.borrow_mut().events.reset_for_navigation();
                self.handles.pending_timings = crate::js::bindings::PendingTimings::default();
                // https://html.spec.whatwg.org/multipage/webappapis.html#event-handlers
                crate::js::events::reactivate_window_handlers(self);
            }
            WindowObject::Reused => {
                if let Some(replaced) = replaced {
                    self.clear_document_events(replaced, false);
                }
            }
        }
        self.clear_observers();
        id
    }

    pub(crate) fn set_document(&mut self, parsed: Parsed) -> u32 {
        let id = self.runtime.documents.borrow_mut().insert(parsed);
        if self.doc.borrow().document != Some(id) {
            self.drop_active_document();
            let mut doc = self.doc.borrow_mut();
            doc.document = Some(id);
            doc.owned.insert(id);
        }
        let mut doc = self.doc.borrow_mut();
        doc.state.current_script = None;
        doc.state.module_fetch_root = None;
        doc.state.current_script_url = None;
        doc.state.declaring_module = false;
        id
    }

    fn drop_active_document(&mut self) {
        let (old, old_blob_scope) = {
            let mut doc = self.doc.borrow_mut();
            let Some(old) = doc.document else {
                return;
            };
            doc.owned.remove(&old);
            let old_blob_scope =
                std::mem::replace(&mut doc.blob_scope, self.runtime.next_blob_scope());
            (old, old_blob_scope)
        };
        self.runtime.services.unload_object_urls(old_blob_scope);
        let _windowless = self.release_documents(vec![old], WindowFate::Stays);
        self.doc.borrow_mut().document = None;
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-document
    pub(crate) fn remove_document(&mut self, document: u32) {
        let removed = self.runtime.documents.borrow_mut().remove(document);
        drop(removed);
        let documents = Rc::clone(&self.runtime.documents);
        let documents = documents.borrow();
        let keep = |node| documents.contains_node(node);
        {
            let mut doc = self.doc.borrow_mut();
            doc.input_files.retain(|node, _| keep(*node));
            doc.input_file_list.retain(|node, _| keep(*node));
            doc.state.forget_document(document, keep);
        }
        self.handles.caches.forget_document(document, keep);
        self.runtime
            .registry
            .borrow_mut()
            .forget_document(document, &documents);
        self.wrappers.retain(keep);
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-document — returns the world of the documents that stay because script holds one of them
    pub(crate) fn forget_owned_documents(
        &mut self,
        window: WindowFate,
    ) -> Option<Rc<RefCell<Self>>> {
        let mut windowless = None;
        if self.isolated.is_none() {
            let old_blob_scope = {
                let mut doc = self.doc.borrow_mut();
                std::mem::replace(&mut doc.blob_scope, self.runtime.next_blob_scope())
            };
            self.runtime.services.unload_object_urls(old_blob_scope);
            let ids: Vec<u32> = self.doc.borrow_mut().owned.drain().collect();
            windowless = self.release_documents(ids, window);
            {
                let documents = self.runtime.documents.borrow();
                self.win
                    .borrow_mut()
                    .events
                    .forget_document(|node| documents.contains_node(node));
            }
            self.doc.borrow_mut().document = None;
        }
        self.runtime
            .registry
            .borrow_mut()
            .forget_realm(self.realm_id());
        windowless
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    fn collect_world_roots(
        &self,
        documents: &DocumentStore,
        seen_docs: &mut HashSet<usize>,
        seen_wins: &mut HashSet<usize>,
        out: &mut Vec<NodeId>,
        edges: &mut Vec<(NodeId, NodeId)>,
    ) {
        if seen_docs.insert(Rc::as_ptr(&self.doc) as usize) {
            let doc = self.doc.borrow();
            if let Some(doc_id) = doc.document
                && let Some(parsed) = documents.parsed_ref(doc_id)
            {
                out.push(parsed.base().root_node().id);
            }
            for &(_, container) in &doc.pending_frames {
                out.push(container);
            }
            doc.state.collect_roots(out, edges);
        }
        if seen_wins.insert(Rc::as_ptr(&self.win) as usize) {
            let win = self.win.borrow();
            out.extend(win.clicks_in_progress.iter().copied());
        }
        out.extend(self.file_pickers.values().copied());
        for request in self.outbox.borrow().iter() {
            match request {
                RealmRequest::Script { element, .. } => out.push(*element),
                RealmRequest::CspViolation(Some(node), _) => out.push(*node),
                _ => {}
            }
        }
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    fn prune_world_dead_nodes(
        &self,
        documents: &DocumentStore,
        seen_docs: &mut HashSet<usize>,
        seen_wins: &mut HashSet<usize>,
    ) {
        if seen_docs.insert(Rc::as_ptr(&self.doc) as usize) {
            let mut doc = self.doc.borrow_mut();
            doc.insertion_load_fired
                .retain(|node| documents.contains_node(*node));
            doc.input_files
                .retain(|node, _| documents.contains_node(*node));
            doc.input_file_list
                .retain(|node, _| documents.contains_node(*node));
            doc.state
                .prune_dead_nodes(|node| documents.contains_node(node));
        }
        if seen_wins.insert(Rc::as_ptr(&self.win) as usize) {
            self.win
                .borrow_mut()
                .events
                .prune_dead_nodes(|node| documents.contains_node(node));
        }
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub(crate) fn reclaim_unreachable_nodes(&self) -> usize {
        let (isolated_wrappers, live_worlds) = {
            let mut registry = self.runtime.registry.borrow_mut();
            (registry.isolated_wrappers(), registry.all_live_worlds())
        };
        let mut roots = Vec::new();
        let mut edges = Vec::new();
        self.runtime.wrappers.live_nodes(&mut roots);
        for wrappers in &isolated_wrappers {
            wrappers.live_nodes(&mut roots);
        }
        {
            let registry = self.runtime.registry.borrow();
            registry.collect_roots(&mut roots);
        }
        {
            let documents = self.runtime.documents.borrow();
            let mut seen_docs = HashSet::new();
            let mut seen_wins = HashSet::new();
            self.collect_world_roots(
                &documents,
                &mut seen_docs,
                &mut seen_wins,
                &mut roots,
                &mut edges,
            );
            for world in &live_worlds {
                if std::ptr::eq(world.as_ptr().cast_const(), std::ptr::from_ref(self)) {
                    continue;
                }
                if let Ok(other) = world.try_borrow() {
                    other.collect_world_roots(
                        &documents,
                        &mut seen_docs,
                        &mut seen_wins,
                        &mut roots,
                        &mut edges,
                    );
                }
            }
        }
        let swept = self
            .runtime
            .documents
            .borrow_mut()
            .sweep_unreachable(&roots, &edges);
        self.runtime.wrappers.reset_released_since_sweep();
        for wrappers in &isolated_wrappers {
            wrappers.reset_released_since_sweep();
        }
        if swept > 0 {
            let documents = self.runtime.documents.borrow();
            self.runtime
                .registry
                .borrow_mut()
                .prune_dead_nodes(&documents);
            let mut seen_docs = HashSet::new();
            let mut seen_wins = HashSet::new();
            self.prune_world_dead_nodes(&documents, &mut seen_docs, &mut seen_wins);
            for world in &live_worlds {
                if std::ptr::eq(world.as_ptr().cast_const(), std::ptr::from_ref(self)) {
                    continue;
                }
                if let Ok(mut other) = world.try_borrow_mut() {
                    other.prune_world_dead_nodes(&documents, &mut seen_docs, &mut seen_wins);
                    other
                        .handles
                        .caches
                        .prune_dead_nodes(|node| documents.contains_node(node));
                }
            }
        }
        swept
    }

    pub(crate) fn prune_dead_wrappers(&self) {
        let released = {
            let isolated = self.runtime.registry.borrow_mut().isolated_wrappers();
            isolated
                .iter()
                .fold(self.runtime.wrappers.released_since_sweep(), |acc, w| {
                    acc.saturating_add(w.released_since_sweep())
                })
        };
        let threshold = (self.runtime.documents.borrow().total_nodes() / 4).max(512);
        if released >= threshold {
            let _ = self.reclaim_unreachable_nodes();
        }
        let pruned = self.runtime.registry.borrow_mut().prune_dead_wrappers(
            &self.runtime.documents.borrow(),
            self.runtime.wrappers.len(),
        );
        if pruned {
            let documents = Rc::clone(&self.runtime.documents);
            self.runtime
                .wrappers
                .retain(|node| documents.borrow().contains_node(node));
        }
    }

    pub(crate) fn registry(&self) -> Rc<RefCell<RealmRegistry>> {
        Rc::clone(&self.runtime.registry)
    }

    pub(crate) fn canvas_generation(&self) -> u64 {
        self.runtime.registry.borrow().canvas_generation()
    }

    // https://dom.spec.whatwg.org/#concept-node-document
    pub(crate) fn owner_document(&self, id: NodeId) -> Option<u32> {
        self.runtime.documents.borrow().owner_document(id)
    }

    // https://dom.spec.whatwg.org/#concept-node-document
    pub(crate) fn is_main_document_node(&self, id: NodeId) -> bool {
        let document = self.main_document_id();
        document.is_some() && self.owner_document(id) == document
    }

    pub(crate) fn owner_world(&self, id: NodeId) -> Option<Rc<RefCell<World>>> {
        let document = self.owner_document(id)?;
        self.runtime.registry.borrow().document_world(document)
    }

    pub(crate) fn main_document(&self) -> Option<DocumentRef<'_>> {
        let id = self.doc.borrow().document?;
        DocumentRef::borrow(&self.runtime.documents, id)
    }

    pub(crate) fn main_document_mut(&self) -> Option<DocumentRefMut<'_>> {
        let id = self.doc.borrow().document?;
        DocumentRefMut::borrow_mut(&self.runtime.documents, id)
    }

    pub(crate) fn implementation(&self, id: NodeId) -> Option<Persistent<Value<'static>>> {
        self.handles
            .caches
            .implementations
            .get(&self.owner_document(id)?)
            .cloned()
    }

    pub(crate) fn intern_implementation(&mut self, id: NodeId, value: Persistent<Value<'static>>) {
        let Some(document) = self.owner_document(id) else {
            return;
        };
        self.handles.caches.implementations.insert(document, value);
    }

    pub(crate) fn document(&self, id: NodeId) -> Option<DocumentRef<'_>> {
        DocumentRef::borrow_owner(&self.runtime.documents, id)
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#cors-settings-attributes
    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#referrer-policy-attribute
    pub(crate) fn subresource_options(&self, element: NodeId) -> SubresourceOptions {
        let Some(parsed) = self.document(element) else {
            return SubresourceOptions::default();
        };
        let base = parsed.base();
        SubresourceOptions {
            crossorigin: crate::dom::tree::attr(base, element, "crossorigin")
                .map(dom::request::CorsSetting::parse),
            referrer_policy: crate::dom::tree::attr(base, element, "referrerpolicy")
                .and_then(dom::request::ReferrerPolicy::parse),
        }
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#nonce-attributes
    pub(crate) fn element_nonce(&self, element: NodeId) -> String {
        let slot = self.doc.borrow().state.nonce_slots.get(&element).cloned();
        self.document(element).map_or_else(String::new, |parsed| {
            crate::csp::element_nonce(parsed.base(), element, slot.as_deref()).0
        })
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#script-fetch-options
    pub(crate) fn script_fetch_options(
        &self,
        script: Option<NodeId>,
        name: &str,
    ) -> ScriptFetchOptions {
        let doc = self.doc();
        if let Some(element) = script {
            let options = self.subresource_options(element);
            return ScriptFetchOptions {
                credentials: crate::protocol::cross_origin_credentials(
                    crate::protocol::cross_origin(options.crossorigin),
                ),
                nonce: self.element_nonce(element),
                referrer_policy: options
                    .referrer_policy
                    .map(crate::protocol::referrer_policy),
            };
        }
        if let Some(timer) = doc.state.timer_script.clone() {
            return ScriptFetchOptions {
                credentials: timer.credentials,
                nonce: timer.nonce,
                referrer_policy: timer.referrer_policy,
            };
        }
        if let Some(options) = doc.state.classic_script_options.get(name) {
            return options.clone();
        }
        if let Some(key) = crate::js::modules::ModuleKey::from_name(name)
            && let Some(module) = doc.state.module_map.get(&key)
        {
            return ScriptFetchOptions {
                credentials: module.credentials,
                nonce: module.nonce.clone(),
                referrer_policy: Some(module.referrer_policy),
            };
        }
        ScriptFetchOptions::default()
    }

    pub(crate) fn store(&self) -> Ref<'_, DocumentStore> {
        self.runtime.documents.borrow()
    }

    pub(crate) fn owns_node(&self, id: NodeId) -> bool {
        self.owner_document(id)
            .is_some_and(|document| self.doc.borrow().owned.contains(&document))
    }

    pub(crate) fn with_document<R>(
        &self,
        id: NodeId,
        reader: impl FnOnce(ParsedRef<'_>) -> R,
    ) -> Option<R> {
        let store = self.runtime.documents.borrow();
        store.parsed_of(id).map(reader)
    }

    pub(crate) fn with_main_document<R>(
        &self,
        reader: impl FnOnce(ParsedRef<'_>) -> R,
    ) -> Option<R> {
        let id = self.doc.borrow().document?;
        let store = self.runtime.documents.borrow();
        store.parsed_ref(id).map(reader)
    }

    pub(crate) fn document_mut(&self, id: NodeId) -> Option<DocumentRefMut<'_>> {
        DocumentRefMut::borrow_owner_mut(&self.runtime.documents, id)
    }

    pub(crate) fn document_by_id(&self, document: u32) -> Option<DocumentRef<'_>> {
        DocumentRef::borrow(&self.runtime.documents, document)
    }

    pub(crate) fn document_mut_by_id(&self, document: u32) -> Option<DocumentRefMut<'_>> {
        DocumentRefMut::borrow_mut(&self.runtime.documents, document)
    }

    pub(crate) fn add_document(&mut self, mut parsed: Parsed) -> NodeId {
        let mut documents = self.runtime.documents.borrow_mut();
        parsed.document.mark_without_browsing_context();
        documents
            .view_mut(&mut parsed)
            .doc_mut()
            .drop_rendering_state();
        let node = parsed.document.base.root_node_id();
        let document = documents.insert(parsed);
        drop(documents);
        self.doc.borrow_mut().owned.insert(document);
        node
    }

    pub(crate) fn frame_document(&self, container: NodeId) -> Option<NodeId> {
        self.runtime.registry.borrow().frame_document(container)
    }

    pub(crate) fn realm_id(&self) -> crate::task_queue::RealmId {
        self.realm
    }

    pub(crate) fn set_task_sink(&mut self, sink: crate::task_queue::TaskSink) {
        self.task_sink = sink;
    }

    // https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld
    pub(crate) fn scoped_handle(&self, handle: String) -> String {
        let scoped = format!("r{}-{}-{handle}", rt::process_id(), self.realm.0);
        match &self.isolated {
            Some(isolated) => format!("iw:{}:{scoped}", isolated.name),
            None => scoped,
        }
    }

    pub(crate) fn main_document_id(&self) -> Option<u32> {
        self.doc.borrow().document
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#environment-settings-object
    pub(crate) fn target(&self) -> ExecutionTarget {
        self.win.borrow().target
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-bc
    pub(crate) fn frame(&self) -> Option<FrameId> {
        self.target().frame()
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#nav-container
    pub(crate) fn container(&self) -> Option<NodeId> {
        let frame = self.frame()?;
        self.runtime.shared.lock().tree.container(frame)
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-location-href
    pub(crate) fn has_browsing_context(&self) -> bool {
        self.frame()
            .is_some_and(|frame| self.runtime.shared.lock().tree.is_alive(frame))
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#concept-environment-top-level-origin
    pub(crate) fn top_level_origin(&self) -> url::Origin {
        let doc = self.doc.borrow();
        doc.top_level.clone().unwrap_or_else(|| doc.origin.clone())
    }

    // https://privacycg.github.io/storage-access/#first-party-site-context
    pub(crate) fn set_parent_context(&mut self, parent: &Self) {
        let context = {
            let parent_doc = parent.doc.borrow();
            ParentContext {
                origin: parent_doc.origin.clone(),
                first_party: parent_doc.first_party,
                restricts_mixed_content: parent_doc.document_url.scheme() == "https"
                    || parent_doc.restricts_mixed_content(),
            }
        };
        let mut doc = self.doc.borrow_mut();
        doc.parent_context = Some(context);
        doc.refresh_first_party();
    }

    // https://github.com/privacycg/CHIPS#computing-the-cookie-partition-key
    pub(crate) fn partition_key(&self) -> Option<String> {
        net::site_for_origin(&self.top_level_origin()).map(|site| site.to_string())
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#dom-document-hasfocus
    pub(crate) fn has_focus(&self) -> bool {
        self.frame()
            .is_some_and(|frame| self.focus_chain_includes(frame))
            && !self.runtime.page_state.borrow().unfocused
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#nav-container
    pub(crate) fn frame_container(&self, frame: FrameId) -> Option<NodeId> {
        self.runtime.shared.lock().tree.container(frame)
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#document-tree
    pub(crate) fn frame_chain(&self, frame: FrameId) -> Vec<FrameId> {
        let shared = self.runtime.shared.lock();
        let mut chain = vec![frame];
        let mut current = frame;
        while let Some(parent) = shared.tree.parent(current) {
            chain.push(parent);
            current = parent;
        }
        chain.reverse();
        chain
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#focus-chain
    pub(crate) fn focus_chain_includes(&self, frame: FrameId) -> bool {
        let mut current = frame;
        loop {
            let (parent, container) = {
                let shared = self.runtime.shared.lock();
                (shared.tree.parent(current), shared.tree.container(current))
            };
            let (Some(parent), Some(container)) = (parent, container) else {
                return current == FrameId::MAIN;
            };
            let holds = self
                .frame_world(parent)
                .is_some_and(|world| world.borrow().focused_area() == Some(container));
            if !holds {
                return false;
            }
            current = parent;
        }
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#focused-area-of-the-document
    pub(crate) fn focused_area(&self) -> Option<NodeId> {
        self.active_element(self.main_document_id()?)
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#focused-area-of-the-document
    pub(crate) fn focused_frame_from(&self, frame: FrameId) -> FrameId {
        let mut current = frame;
        while let Some(child) = self
            .frame_world(current)
            .and_then(|world| world.borrow().focused_area())
            .and_then(|area| self.frame_for_container(area))
        {
            current = child;
        }
        current
    }

    // https://w3c.github.io/ServiceWorker/#service-worker-client-concept — a document is a client from its creation, so its controller is the worker that is active then and not the one that is active when script first asks.
    pub(crate) fn service_worker_client(
        world: &Rc<RefCell<Self>>,
    ) -> Option<service_workers::RegisteredClient> {
        match &world.borrow().doc().state.service_worker_client {
            ServiceWorkerClient::Unregistered => {}
            ServiceWorkerClient::Refused => return None,
            ServiceWorkerClient::Registered(client) => return Some((**client).clone()),
        }
        let client = {
            let world = world.borrow();
            let frame = world.frame()?;
            let client_url = world.doc().document_url.to_string();
            let visibility_state = if world.runtime.page_state.borrow().hidden {
                "hidden"
            } else {
                "visible"
            };
            world.runtime.services.service_worker_client(
                frame,
                &client_url,
                if frame == FrameId::MAIN {
                    "top-level"
                } else {
                    "nested"
                },
                world.has_focus(),
                visibility_state,
            )
        };
        world.borrow().doc_mut().state.service_worker_client = client
            .clone()
            .map_or(ServiceWorkerClient::Refused, |client| {
                ServiceWorkerClient::Registered(Box::new(client))
            });
        client
    }

    pub(crate) fn is_secure_context(&self) -> bool {
        self.doc.borrow().policy.secure_context
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#concept-settings-object-cross-origin-isolated-capability
    pub(crate) fn is_cross_origin_isolated(&self) -> bool {
        self.doc.borrow().policy.cross_origin_isolated
    }

    // https://w3c.github.io/hr-time/#dfn-current-high-resolution-time
    pub(crate) fn time_resolution_micros(&self) -> u32 {
        if self.is_cross_origin_isolated() {
            5
        } else {
            100
        }
    }

    // https://w3c.github.io/hr-time/#dfn-time-origin
    pub(crate) fn set_time_origin(&mut self, origin: Instant) {
        self.hr_origin = origin;
    }

    // https://w3c.github.io/hr-time/#dfn-time-origin
    pub(crate) fn reset_time_origin(&mut self) {
        self.hr_origin = self.runtime.clock.monotonic();
    }

    // https://w3c.github.io/hr-time/#dfn-current-high-resolution-time
    pub(crate) fn hr_now(&self) -> f64 {
        self.hr_time_at(self.runtime.clock.monotonic())
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#update-the-rendering — every substep of one rendering update measures the same frame time, relative to this document's time origin.
    pub(crate) fn hr_time_at(&self, now: Instant) -> f64 {
        let millis = now.saturating_duration_since(self.hr_origin).as_secs_f64() * 1000.0;
        clamp_time(millis, self.time_resolution_micros())
    }

    pub(crate) fn is_attached(&self) -> bool {
        let Some(frame) = self.frame() else {
            return false;
        };
        if frame == FrameId::MAIN {
            return true;
        }
        let container = self.runtime.shared.lock().tree.container(frame);
        let Some(container) = container else {
            return self.runtime.shared.lock().tree.contains(frame);
        };
        self.owner_world(container).is_some_and(|owner| {
            owner
                .borrow()
                .main_document()
                .is_some_and(|parsed| is_connected(parsed.base(), container))
        })
    }

    pub(crate) fn shared(&self) -> SharedHandle {
        self.runtime.shared.clone()
    }

    // https://html.spec.whatwg.org/multipage/structured-data.html#structuredserializeinternal
    pub(crate) fn begin_shared_serialization(&self) {
        let mut state = self.shared_buffers.borrow_mut();
        let base = state.buffers.len();
        state.bases.push(base);
    }

    pub(crate) fn finish_shared_serialization(&self) {
        let mut state = self.shared_buffers.borrow_mut();
        let Some(base) = state.bases.pop() else {
            return;
        };
        state.completed = state.buffers.split_off(base);
    }

    pub(crate) fn abort_shared_serialization(&self) {
        let mut state = self.shared_buffers.borrow_mut();
        let Some(base) = state.bases.pop() else {
            return;
        };
        state.buffers.truncate(base);
    }

    pub(crate) fn register_shared_buffer(&self, lease: rquickjs::SharedBufferLease) -> Option<u64> {
        let mut state = self.shared_buffers.borrow_mut();
        let base = *state.bases.last()?;
        let index = u64::try_from(state.buffers.len() - base).ok()?;
        state.buffers.push(lease);
        Some(index)
    }

    pub(crate) fn completed_shared_buffer(
        &self,
        index: u64,
    ) -> Option<rquickjs::SharedBufferLease> {
        self.shared_buffers
            .borrow()
            .completed
            .get(usize::try_from(index).ok()?)
            .cloned()
    }

    pub(crate) fn message_shared_buffer(&self, index: u64) -> Option<rquickjs::SharedBufferLease> {
        self.shared_buffers
            .borrow()
            .message
            .as_ref()?
            .get(usize::try_from(index).ok()?)
            .cloned()
    }

    pub(crate) fn clear_completed_shared_buffers(&self) {
        self.shared_buffers.borrow_mut().completed.clear();
    }

    pub(crate) fn install_message_shared_buffers(
        &self,
        buffers: Vec<rquickjs::SharedBufferLease>,
    ) -> Option<Vec<rquickjs::SharedBufferLease>> {
        self.shared_buffers.borrow_mut().message.replace(buffers)
    }

    pub(crate) fn restore_message_shared_buffers(
        &self,
        previous: Option<Vec<rquickjs::SharedBufferLease>>,
    ) {
        self.shared_buffers.borrow_mut().message = previous;
    }

    pub(crate) fn take_serialized_message(
        &self,
        data: String,
        ports: Vec<u64>,
    ) -> crate::messaging::SerializedMessage {
        let shared_buffers = std::mem::take(&mut self.shared_buffers.borrow_mut().completed);
        crate::messaging::SerializedMessage::with_shared_buffers(data, ports, shared_buffers)
    }

    pub(crate) fn register_pending_frames(&mut self, before: Option<NodeId>) -> Vec<NodeId> {
        let mut created = Vec::new();
        let containers = self.iframe_containers_before(before);
        for container in containers {
            if self.register_frame_for_container(container) {
                created.push(container);
            }
        }
        created
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element:html-element-insertion-steps
    pub(crate) fn register_frame_for_container(&mut self, container: NodeId) -> bool {
        if self
            .runtime
            .shared
            .lock()
            .tree
            .frame_for_container(container)
            .is_some()
        {
            return false;
        }
        let Some(parent) = self.frame() else {
            return false;
        };
        let eligible = self
            .with_document(container, |parsed| {
                let base = parsed.base();
                is_child_navigable_container(base, container) && is_connected(base, container)
            })
            .unwrap_or(false);
        if !eligible || self.runtime.shared.lock().tree.len() >= MAX_FRAMES {
            return false;
        }
        let name = self
            .with_document(container, |parsed| {
                attr(parsed.base(), container, "name")
                    .unwrap_or("")
                    .to_owned()
            })
            .unwrap_or_default();
        let before = self.frame_sort_before(container);
        let frame = {
            let mut shared = self.runtime.shared.lock();
            let frame = shared.allocate_frame();
            shared.tree.add_container(parent, frame, container, before);
            if !name.is_empty() {
                shared.tree.set_name(frame, name);
            }
            frame
        };
        self.doc
            .borrow_mut()
            .pending_frames
            .push((frame, container));
        self.process_inserted_frame(container);
        true
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#document-tree-child-navigable
    pub(crate) fn frame_sort_before(&self, container: NodeId) -> Option<FrameId> {
        self.with_document(container, |parsed| {
            let base = parsed.base();
            let mut stack = vec![base.root_node().id];
            let mut seen = false;
            while let Some(id) = stack.pop() {
                if id == container {
                    seen = true;
                } else if seen
                    && is_child_navigable_container(base, id)
                    && is_connected(base, id)
                    && let Some(frame) = self.frame_for_container(id)
                {
                    return Some(frame);
                }
                if let Some(node) = base.get_node(id) {
                    stack.extend(node.children_iter(base.tree()).rev());
                }
            }
            None
        })?
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element:html-element-insertion-steps
    pub(crate) fn materialize_iframe(world_rc: &Rc<RefCell<World>>, container: NodeId) -> bool {
        world_rc
            .borrow_mut()
            .register_frame_for_container(container);
        let pending = {
            let world = world_rc.borrow();
            let mut doc = world.doc.borrow_mut();
            doc.pending_frames
                .iter()
                .position(|(_, existing)| *existing == container)
                .map(|index| doc.pending_frames.remove(index))
        };
        let Some((frame, container)) = pending else {
            return world_rc
                .borrow()
                .runtime
                .registry
                .borrow()
                .frame_document(container)
                .is_some();
        };
        let host = world_rc.borrow().win.borrow().frame_host.clone();
        let Some(host) = host else {
            world_rc
                .borrow()
                .doc
                .borrow_mut()
                .pending_frames
                .push((frame, container));
            return false;
        };
        host(world_rc, frame, container);
        true
    }

    pub(crate) fn set_frame_host(&mut self, host: ChildFrameHost) {
        self.win.borrow_mut().frame_host = Some(host);
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-creation-sandboxing-flags
    // https://html.spec.whatwg.org/multipage/browsers.html#popup-sandboxing-flag-set
    pub(crate) fn install_sandbox(&mut self, created: SandboxFlags) {
        let popup = self.frame().map_or_else(SandboxFlags::default, |frame| {
            self.runtime.shared.lock().tree.popup_sandbox(frame)
        });
        self.doc.borrow_mut().sandbox = created.union(popup);
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-auxiliary-navigation-browsing-context-flag
    pub(crate) fn allows_auxiliary_navigation(&self) -> bool {
        !self
            .doc
            .borrow()
            .sandbox
            .contains(SandboxFlag::AuxiliaryNavigation)
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#get-noopener-for-window-open
    pub(crate) fn plan_window_open(
        &self,
        url: &str,
        target: &TargetName,
        features: &str,
    ) -> Option<WindowOpenPlan> {
        // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
        let url = if url.is_empty() {
            None
        } else {
            Some(self.resolve_relative(url)?)
        };
        let blob_origin = url
            .as_ref()
            .and_then(|url| self.object_url_origin(url.as_str()));
        let opener = crate::window_features::WindowFeatures::parse(features)
            .opener_policy(blob_origin.as_ref(), &self.top_level_origin());
        Some(WindowOpenPlan {
            url,
            opener,
            withholds: opener != crate::protocol::OpenerPolicy::Keep && target.noopener_withholds(),
        })
    }

    // https://w3c.github.io/webappsec-referrer-policy/#determine-requests-referrer
    pub(crate) fn navigation_source(&self) -> Option<crate::protocol::NavigationSource> {
        let frame = self.frame()?;
        let doc = self.doc.borrow();
        Some(crate::protocol::NavigationSource {
            origin: crate::protocol::SerializedOrigin::from(&doc.origin),
            referrer: doc.referrer_url.clone(),
            referrer_policy: doc.policy.referrer_policy.unwrap_or_default(),
            frame,
            secure_context: doc.policy.secure_context,
            user_activated: self.user_activation_active(),
        })
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#the-rules-for-choosing-a-navigable
    pub(crate) fn open_navigable(
        world_rc: &Rc<RefCell<World>>,
        intent: NavigationIntent<'_>,
    ) -> Option<OpenedNavigable> {
        let NavigationIntent {
            url,
            target,
            opener,
            payload,
            referrer_policy,
            ..
        } = intent;
        let (selected, source) = {
            let world = world_rc.borrow();
            let selected = world
                .runtime
                .shared
                .lock()
                .tree
                .choose_navigable(target, world.frame()?);
            let mut source = world.navigation_source()?;
            if let Some(policy) = referrer_policy {
                source.referrer_policy = policy;
            }
            (selected, source)
        };
        if let Some(frame) = selected {
            World::navigate_selected(world_rc, frame, intent);
            return Some(OpenedNavigable::Frame(frame));
        }
        let services = world_rc.borrow().runtime.services.clone();
        if let TargetName::Named(name) = target
            && let Some(tab) = services.navigate_named(name, url, opener, &source, payload)
        {
            return Some(OpenedNavigable::Tab(tab));
        }
        // https://html.spec.whatwg.org/multipage/browsers.html#sandboxed-auxiliary-navigation-browsing-context-flag
        if !world_rc.borrow().allows_auxiliary_navigation() {
            return None;
        }
        // https://html.spec.whatwg.org/multipage/document-sequences.html#the-rules-for-choosing-a-navigable
        world_rc.borrow_mut().consume_user_activation();
        let opened = services.window_open(url, target, opener, &source, payload)?;
        if let Some(local) = opened.local
            && let Some(popup_services) = services.for_assignment(local.assignment)
            && let Some(pending) = world_rc.borrow().runtime.pending_windows.upgrade()
        {
            let popup = crate::Engine::for_local_popup(world_rc, popup_services, &local, opener);
            pending.borrow_mut().push((local.assignment, popup));
        }
        Some(OpenedNavigable::Tab(opened.id))
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#window-open-steps
    pub(crate) fn navigate_selected(
        world_rc: &Rc<RefCell<World>>,
        frame: FrameId,
        intent: NavigationIntent<'_>,
    ) {
        let NavigationIntent {
            url,
            target: _,
            opener,
            payload,
            referrer_policy,
            form,
            replaces,
        } = intent;
        let Some(url) = url else {
            return;
        };
        let user_activated = world_rc.borrow().user_activation_active();
        let mut navigation = FrameNavigation::get(NavigationTarget::Frame(frame), url.to_string())
            .with_user_activation(user_activated)
            .with_referrer_policy(referrer_policy);
        navigation.replace = replaces == Some(frame);
        navigation.method.clone_from(&payload.method);
        navigation.body.clone_from(&payload.body);
        navigation.content_type.clone_from(&payload.content_type);
        navigation.planned = form.map(|form| PlannedNavigation {
            form,
            order: world_rc.borrow().runtime.task_order.next(),
        });
        if opener == crate::protocol::OpenerPolicy::NoReferrer {
            navigation = navigation.without_referrer();
        }
        world_rc.borrow_mut().queue_frame_navigation(navigation);
    }

    pub(crate) fn take_pending_frames(&mut self) -> Vec<(FrameId, NodeId)> {
        std::mem::take(&mut self.doc.borrow_mut().pending_frames)
    }

    fn iframe_containers_before(&self, before: Option<NodeId>) -> Vec<NodeId> {
        self.with_main_document(|parsed| {
            let base = parsed.base();
            let mut containers = Vec::new();
            let mut stack = vec![base.root_node().id];
            while let Some(id) = stack.pop() {
                if before == Some(id) {
                    break;
                }
                if is_child_navigable_container(base, id) && is_connected(base, id) {
                    containers.push(id);
                }
                if let Some(node) = base.get_node(id) {
                    stack.extend(node.children_iter(base.tree()).rev());
                }
            }
            containers
        })
        .unwrap_or_default()
    }

    pub(crate) fn frame_world(&self, frame: FrameId) -> Option<Rc<RefCell<World>>> {
        self.runtime
            .registry
            .borrow()
            .frame_world(self.runtime.engine_id, frame)
    }

    pub(crate) fn window_world(
        &self,
        window: crate::protocol::WindowId,
    ) -> Option<Rc<RefCell<World>>> {
        self.runtime.registry.borrow().window_world(window)
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#dom-iframe-contentwindow
    pub(crate) fn frame_for_container(&self, container: NodeId) -> Option<FrameId> {
        self.runtime
            .shared
            .lock()
            .tree
            .frame_for_container(container)
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#concept-origin
    pub(crate) fn origin_string(&self) -> String {
        web_origin::serialize(&self.doc.borrow().origin)
    }

    pub(crate) fn set_url(&mut self, url: Url) {
        let origin = web_origin::from_url(&url);
        self.set_url_with_origin(url, origin);
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#determining-the-origin
    pub(crate) fn set_url_with_origin(&mut self, url: Url, origin: url::Origin) {
        let mut doc = self.doc.borrow_mut();
        doc.referrer_url = url.clone();
        doc.document_url = url;
        doc.origin = origin;
        // https://html.spec.whatwg.org/multipage/browsers.html#relaxing-the-same-origin-restriction
        doc.domain = Rc::new(RefCell::new(None));
        doc.refresh_first_party();
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate-to-a-fragment
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#update-the-document-for-history-step-application
    pub(crate) fn apply_fragment_url(
        &mut self,
        url: &Url,
        force_replace: bool,
    ) -> (Url, crate::protocol::HistoryHandling) {
        let (old_url, origin, domain, replace) = {
            let doc = self.doc.borrow();
            (
                doc.document_url.clone(),
                doc.origin.clone(),
                Rc::clone(&doc.domain),
                force_replace || doc.document_url == *url,
            )
        };
        self.set_url_with_origin(url.clone(), origin);
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#url-and-history-update-steps
        let requested = if replace {
            crate::protocol::HistoryHandling::Replace
        } else {
            crate::protocol::HistoryHandling::Push
        };
        let handling = self.doc.borrow().history_handling(requested);
        {
            let mut doc = self.doc.borrow_mut();
            // https://html.spec.whatwg.org/multipage/browsers.html#relaxing-the-same-origin-restriction
            doc.domain = domain;
            doc.history.apply(None, handling);
        }
        self.sync_base_url();
        (old_url, handling)
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#scroll-position-data
    pub(crate) fn scroll_position_data(&self) -> Option<crate::protocol::ScrollPositionData> {
        self.main_document()
            .map(|parsed| crate::scroll_position::capture(parsed.view()))
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#save-persisted-state — a position still being restored is not the user's, so the entry keeps the saved one.
    pub(crate) fn leaving_scroll_position(&self) -> Option<crate::protocol::ScrollPositionData> {
        if self.doc.borrow().scroll_restore.is_some() {
            return None;
        }
        self.scroll_position_data()
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#save-persisted-state
    pub(crate) fn queue_scroll_report(&self) {
        if let Some(scroll) = self.leaving_scroll_position() {
            self.outbox
                .borrow_mut()
                .push_back(RealmRequest::Record(Box::new(
                    crate::protocol::BrowserEvent::ScrollPositionChanged { scroll },
                )));
        }
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#traverse-the-history-by-a-delta
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#reload — a delta of zero.
    pub(crate) fn queue_traversal(&self, delta: i32) {
        // https://source.chromium.org/chromium/chromium/src/+/main:third_party/blink/renderer/core/frame/history.cc — `History::go` does nothing while beforeunload or unload runs.
        if self.is_unloading() || !self.has_browsing_context() {
            return;
        }
        self.queue_scroll_report();
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#apply-the-history-step — ongoing from this call on, because a load that finishes before the browser hears of the traversal must wait for it too.
        let (id, step) = {
            let history = &mut self.runtime.shared.lock().history;
            (history.ask_traversal(), history.current_step())
        };
        self.outbox
            .borrow_mut()
            .push_back(RealmRequest::HistoryTraverse {
                traversal: QueuedTraversal { id, delta },
                step,
            });
    }

    pub(crate) fn queued_traversals(&self) -> Vec<(QueuedTraversal, u64)> {
        self.outbox
            .borrow()
            .iter()
            .filter_map(|request| match request {
                RealmRequest::HistoryTraverse { traversal, step } => Some((*traversal, *step)),
                _ => None,
            })
            .collect()
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#scroll-to-the-fragment-identifier
    pub(crate) fn scroll_to_document_fragment(&self) {
        let url = self.doc.borrow().document_url.clone();
        self.apply_fragment_target(&url);
    }

    // https://drafts.csswg.org/selectors-4/#the-target-pseudo
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#scroll-to-fragid
    pub(crate) fn mark_fragment_target(&self, url: &Url) {
        let Some(mut parsed) = self.main_document_mut() else {
            return;
        };
        let target = url.fragment().map(|fragment| {
            percent_encoding::percent_decode_str(fragment)
                .decode_utf8_lossy()
                .into_owned()
        });
        parsed.base_mut().set_url_target(target.as_deref());
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#scroll-to-fragid
    pub(crate) fn apply_fragment_target(&self, url: &Url) {
        self.mark_fragment_target(url);
        let Some(mut parsed) = self.main_document_mut() else {
            return;
        };
        let Some(fragment) = url.fragment() else {
            return;
        };
        parsed
            .base_mut()
            .resolve_if_needed(self.runtime.animation_seconds());
        parsed.base_mut().scroll_to_fragment(fragment);
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#concept-origin-effective-domain
    pub(crate) fn effective_domain(&self) -> Option<String> {
        let doc = self.doc.borrow();
        match &doc.origin {
            url::Origin::Tuple(_, host, _) => Some(
                doc.domain
                    .borrow()
                    .clone()
                    .unwrap_or_else(|| host.to_string()),
            ),
            url::Origin::Opaque(_) => None,
        }
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#same-origin-domain
    pub(crate) fn same_origin_domain_with(&self, other: &Self) -> bool {
        let left_doc = self.doc.borrow();
        let right_doc = other.doc.borrow();
        match (&left_doc.origin, &right_doc.origin) {
            (url::Origin::Tuple(left_scheme, _, _), url::Origin::Tuple(right_scheme, _, _)) => {
                match (&*left_doc.domain.borrow(), &*right_doc.domain.borrow()) {
                    (Some(left), Some(right)) => left_scheme == right_scheme && left == right,
                    _ => {
                        left_doc.domain.borrow().is_none()
                            && right_doc.domain.borrow().is_none()
                            && left_doc.origin == right_doc.origin
                    }
                }
            }
            _ => left_doc.origin == right_doc.origin,
        }
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#api-base-url
    pub(crate) fn resolve_relative(&self, spec: &str) -> Option<Url> {
        self.main_base_url().join(spec).ok()
    }

    pub(crate) fn main_character_set(&self) -> &'static encoding_rs::Encoding {
        self.main_document()
            .map_or(encoding_rs::UTF_8, |parsed| parsed.base().character_set())
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#encoding-parsing-a-url
    pub(crate) fn encoding_parse_url(&self, spec: &str) -> Option<Url> {
        ::dom::encoding_parse_url(spec, &self.main_base_url(), self.main_character_set())
    }

    pub(crate) fn url_matches_origin(&self, url: &Url) -> bool {
        let (document_url, origin) = {
            let doc = self.doc.borrow();
            (doc.document_url.clone(), doc.origin.clone())
        };
        match origin {
            url::Origin::Tuple(..) => web_origin::from_url(url) == origin,
            url::Origin::Opaque(_) => {
                let blob_origin = if url.scheme() == "blob" {
                    self.object_url_origin(url.as_str())
                } else {
                    None
                };
                opaque_url_matches(&document_url, &origin, url, blob_origin.as_ref())
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#can-have-its-url-rewritten
    pub(crate) fn history_url_allowed(&self, url: &Url) -> bool {
        crate::history_url::can_have_url_rewritten(&self.doc.borrow().document_url, url)
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#the-localstorage-attribute
    pub(crate) fn storage_origin(&self) -> Option<StorageKey> {
        StorageKey::from_origin(&self.doc.borrow().origin)
    }

    pub(crate) fn storage_get(&self, kind: StorageKind, key: &str) -> Option<String> {
        let origin = self.storage_origin()?;
        self.runtime.services.storage_get(kind, &origin, key)
    }

    pub(crate) fn storage_keys(&self, kind: StorageKind) -> Vec<String> {
        let Some(origin) = self.storage_origin() else {
            return Vec::new();
        };
        self.runtime.services.storage_keys(kind, &origin)
    }

    // https://html.spec.whatwg.org/multipage/webstorage.html#concept-storage-broadcast
    pub(crate) fn storage_set(
        &self,
        kind: StorageKind,
        key: &str,
        value: &str,
    ) -> Result<Option<StorageChange>, StorageError> {
        let Some(origin) = self.storage_origin() else {
            return Ok(None);
        };
        let document_url = self.doc.borrow().document_url.to_string();
        let change = self.runtime.services.storage_set(
            kind,
            &origin,
            &document_url,
            key,
            value,
            self.target(),
        )?;
        if let Some(change) = &change {
            self.queue_storage_event(kind, &origin, change);
        }
        Ok(change)
    }

    pub(crate) fn storage_remove(&self, kind: StorageKind, key: &str) -> Option<StorageChange> {
        let origin = self.storage_origin()?;
        let document_url = self.doc.borrow().document_url.to_string();
        let change =
            self.runtime
                .services
                .storage_remove(kind, &origin, &document_url, key, self.target());
        if let Some(change) = &change {
            self.queue_storage_event(kind, &origin, change);
        }
        change
    }

    pub(crate) fn storage_clear(&self, kind: StorageKind) -> Option<StorageChange> {
        let origin = self.storage_origin()?;
        let document_url = self.doc.borrow().document_url.to_string();
        let change =
            self.runtime
                .services
                .storage_clear(kind, &origin, &document_url, self.target());
        if let Some(change) = &change {
            self.queue_storage_event(kind, &origin, change);
        }
        change
    }

    fn queue_storage_event(&self, kind: StorageKind, origin: &StorageKey, change: &StorageChange) {
        if kind != StorageKind::Session {
            return;
        }
        let url = self.doc.borrow().document_url.to_string();
        self.runtime
            .pending_storage
            .borrow_mut()
            .push(PendingStorageEvent {
                source: self.frame(),
                origin: origin.clone(),
                kind,
                key: change.key().map(str::to_owned),
                old_value: change.old_value().map(str::to_owned),
                new_value: change.new_value().map(str::to_owned),
                url,
            });
    }

    pub(crate) fn main_document_root(&self) -> Option<NodeId> {
        self.main_document()
            .map(|parsed| parsed.base().root_node().id)
    }

    // https://dom.spec.whatwg.org/#dom-document-url
    pub(crate) fn document_url_of(&self, id: NodeId) -> String {
        if let Some(url) = self.document(id).and_then(|parsed| parsed.url.clone()) {
            return url;
        }
        if self.is_main_document(id) {
            return self.doc.borrow().document_url.as_str().to_owned();
        }
        "about:blank".to_owned()
    }

    // https://html.spec.whatwg.org/multipage/semantics.html#the-base-element
    // https://w3c.github.io/webappsec-csp/#is-base-allowed-for-document
    pub(crate) fn apply_base_element(&mut self, id: NodeId) -> Option<Url> {
        let resolved = self.resolve_base_element(id);
        if self.is_main_document(id) {
            self.refreeze_base_url();
        }
        resolved
    }

    // https://html.spec.whatwg.org/multipage/semantics.html#frozen-base-url
    fn refreeze_base_url(&self) {
        let frozen = self
            .main_document()
            .and_then(|parsed| first_base_element(parsed.view()))
            .map(|(element, _)| element);
        self.doc.borrow_mut().state.frozen_base = frozen;
        self.sync_base_url();
    }

    // https://html.spec.whatwg.org/multipage/semantics.html#the-base-element — another base element takes over when the one in use leaves the document
    pub(crate) fn notice_removed_base(&self) {
        let Some(frozen) = self.doc.borrow().state.frozen_base else {
            return;
        };
        let connected = self
            .main_document()
            .is_some_and(|parsed| crate::dom::tree::is_connected(parsed.base(), frozen));
        if !connected {
            self.refreeze_base_url();
        }
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#document-base-url — images, style sheets and CSS resolve against the copy in the layout document
    pub(crate) fn sync_base_url(&self) {
        let frozen = self.doc.borrow().state.frozen_base.is_some();
        let url = if frozen {
            self.main_base_url()
        } else {
            self.fallback_base_url()
        };
        if let Some(mut parsed) = self.main_document_mut() {
            parsed.document.base.set_base_url(url);
        }
    }

    // https://html.spec.whatwg.org/multipage/semantics.html#set-the-frozen-base-url
    fn resolve_base_element(&mut self, id: NodeId) -> Option<Url> {
        let href = self.document(id).and_then(|parsed| {
            crate::dom::tree::attr(parsed.base(), id, "href").map(str::to_owned)
        });
        {
            let mut doc = self.doc.borrow_mut();
            if doc.state.base_href_seen.get(&id) == Some(&href) {
                return doc.state.base_results.get(&id).cloned().flatten();
            }
            doc.state.base_href_seen.insert(id, href.clone());
            if href.is_none() {
                doc.state.blocked_bases.remove(&id);
                doc.state.base_results.insert(id, None);
                return None;
            }
        }
        let href = href?;
        let fallback = self.document_base_url(id);
        // https://html.spec.whatwg.org/multipage/semantics.html#the-base-element
        let Some(url) = fallback
            .join(&href)
            .ok()
            .filter(|url| !matches!(url.scheme(), "data" | "javascript"))
        else {
            let mut doc = self.doc.borrow_mut();
            doc.state.blocked_bases.remove(&id);
            doc.state.base_results.insert(id, None);
            return None;
        };
        let document_url = Url::parse(&self.document_url_of(id))
            .unwrap_or_else(|_| self.doc.borrow().document_url.clone());
        let violations = {
            let doc = self.doc.borrow();
            doc.policy.csp.check_base(&doc.origin, &document_url, &url)
        };
        if !violations.is_empty() {
            self.queue_csp_violations(Some(id), violations.clone());
        }
        let mut doc = self.doc.borrow_mut();
        if net::csp::blocks(&violations) {
            doc.state.blocked_bases.insert(id);
            doc.state.base_results.insert(id, None);
            None
        } else {
            doc.state.blocked_bases.remove(&id);
            doc.state.base_results.insert(id, Some(url.clone()));
            Some(url)
        }
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#document-base-url
    pub(crate) fn document_base_url_of(&self, id: NodeId) -> String {
        self.document_base_url(id).to_string()
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#document-base-url
    pub(crate) fn document_base_url(&self, id: NodeId) -> Url {
        let document_url = self.document_url_of(id);
        let parsed = Url::parse(&document_url).ok();
        // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#fallback-base-url
        let fallback = self
            .is_main_document(id)
            .then(|| self.doc.borrow().base_url.clone())
            .flatten()
            .or(parsed)
            .unwrap_or_else(|| Url::parse("about:blank").expect("static URL parses"));
        let Some(parsed) = self.document(id) else {
            return fallback;
        };
        let Some(href) = self.frozen_base_href(parsed.view()) else {
            return fallback;
        };
        // https://html.spec.whatwg.org/multipage/semantics.html#the-base-element
        fallback
            .join(&href)
            .ok()
            .filter(|url| !matches!(url.scheme(), "data" | "javascript"))
            .unwrap_or(fallback)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-cookie
    pub(crate) fn cookie_url(&self) -> Url {
        let doc = self.doc.borrow();
        doc.inherited_cookie_url
            .clone()
            .unwrap_or_else(|| doc.creation_url.clone())
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#fallback-base-url
    fn fallback_base_url(&self) -> Url {
        let doc = self.doc.borrow();
        doc.base_url
            .clone()
            .unwrap_or_else(|| doc.document_url.clone())
    }

    pub(crate) fn main_base_url(&self) -> Url {
        let fallback = self.fallback_base_url();
        let Some(parsed) = self.main_document() else {
            return fallback;
        };
        let Some(href) = self.frozen_base_href(parsed.view()) else {
            return fallback;
        };
        fallback
            .join(&href)
            .ok()
            .filter(|url| !matches!(url.scheme(), "data" | "javascript"))
            .unwrap_or(fallback)
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#document-base-url
    // https://w3c.github.io/webappsec-csp/#is-base-allowed-for-document
    pub(crate) fn frozen_base_href(
        &self,
        parsed: crate::documents::ParsedRef<'_>,
    ) -> Option<String> {
        let (element, href) = first_base_element(parsed)?;
        let blocked = self.doc.borrow().state.blocked_bases.contains(&element);
        (!blocked).then_some(href)
    }

    pub(crate) fn queue_frame_navigation(&mut self, mut navigation: FrameNavigation) {
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#navigate
        if let Some(frame) = self.navigation_destination(&navigation) {
            self.cancel_lazy_navigation(frame);
            let other = (Some(frame) != self.frame())
                .then(|| self.frame_world(frame))
                .flatten();
            let other = other.as_ref().map(|world| world.borrow());
            let target = other.as_deref().unwrap_or(self);
            if target.is_unloading() {
                return;
            }
            if !navigation.runs_javascript() {
                target.cancel_queued_reload();
            }
        }
        navigation.blob = match navigation
            .source
            .filter(|source| Some(*source) != self.frame())
            .and_then(|source| self.frame_world(source))
        {
            Some(source) => source.borrow().blob_url_entry(&navigation.spec),
            None => navigation
                .blob
                .or_else(|| self.blob_url_entry(&navigation.spec)),
        };
        self.runtime
            .registry
            .borrow_mut()
            .navigating_engines
            .insert(self.runtime.engine_id);
        self.doc
            .borrow_mut()
            .state
            .frame_navigations
            .push(navigation);
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#reload
    // https://github.com/whatwg/html/issues/11562 — the later of a reload and a navigation wins, as in Chromium and Firefox
    pub(crate) fn queue_reload(&self) {
        // https://source.chromium.org/chromium/chromium/src/+/main:third_party/blink/renderer/core/frame/history.cc — `History::go` does nothing while beforeunload or unload runs.
        if self.is_unloading() {
            return;
        }
        // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/renderer_host/navigation_controller_impl.cc — `Reload` does nothing on an initial empty document that nothing has committed over.
        if self.doc().lifecycle == DocumentLifecycle::InitialAboutBlank {
            return;
        }
        if let Some(frame) = self.frame() {
            self.cancel_queued_navigations(frame);
            let embedder = self.runtime.shared.lock().tree.parent(frame);
            if let Some(embedder) = embedder.and_then(|embedder| self.frame_world(embedder)) {
                embedder.borrow().cancel_queued_navigations(frame);
            }
        }
        self.queue_traversal(0);
    }

    fn cancel_queued_navigations(&self, frame: FrameId) {
        let mut navigations = std::mem::take(&mut self.doc.borrow_mut().state.frame_navigations);
        navigations.retain(|navigation| {
            navigation.runs_javascript() || self.navigation_destination(navigation) != Some(frame)
        });
        self.doc.borrow_mut().state.frame_navigations = navigations;
    }

    fn cancel_queued_reload(&self) {
        let history = &mut self.runtime.shared.lock().history;
        self.outbox.borrow_mut().retain(|request| match request {
            RealmRequest::HistoryTraverse { traversal, .. } if traversal.delta == 0 => {
                history.finish_traversal(traversal.id);
                false
            }
            _ => true,
        });
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#the-rules-for-choosing-a-navigable
    fn navigation_destination(&self, navigation: &FrameNavigation) -> Option<FrameId> {
        match &navigation.target {
            NavigationTarget::Frame(frame) => Some(*frame),
            NavigationTarget::Container(container) => self.frame_for_container(*container),
            NavigationTarget::Target(name) => {
                let current = self.frame()?;
                self.runtime
                    .shared
                    .lock()
                    .tree
                    .choose_navigable(name, current)
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#planned-navigation
    pub(crate) fn cancel_planned_navigation(&mut self, form: NodeId) {
        self.doc
            .borrow_mut()
            .state
            .frame_navigations
            .retain(|navigation| {
                navigation
                    .planned
                    .is_none_or(|planned| planned.form != form)
            });
    }

    pub(crate) fn take_frame_navigations(
        &mut self,
        oldest_task: Option<u64>,
    ) -> Vec<FrameNavigation> {
        self.doc
            .borrow_mut()
            .state
            .frame_navigations
            .extract_if(.., |navigation| {
                navigation
                    .planned
                    .is_none_or(|planned| oldest_task.is_none_or(|oldest| planned.order < oldest))
            })
            .collect()
    }

    pub(crate) fn has_frame_navigations(&self) -> bool {
        !self.doc.borrow().state.frame_navigations.is_empty()
    }

    pub(crate) fn has_container_navigations(&self) -> bool {
        self.doc
            .borrow()
            .state
            .frame_navigations
            .iter()
            .any(|navigation| {
                matches!(navigation.target, NavigationTarget::Container(container)
                    if !self.frame_was_lazy_loaded(container))
                    && navigation.srcdoc.is_none()
                    && !navigation.spec.is_empty()
            })
    }

    // https://cookiestore.spec.whatwg.org/#process-cookie-changes
    pub(crate) fn queue_cookie_changes(&self) {
        let mut outbox = self.outbox.borrow_mut();
        if matches!(outbox.back(), Some(RealmRequest::CookieChanges)) {
            return;
        }
        outbox.push_back(RealmRequest::CookieChanges);
    }

    // https://cookiestore.spec.whatwg.org/#process-cookie-changes
    pub(crate) fn notify_cookie_changes(&self) {
        let target = self.target();
        let worlds = self.runtime.registry.borrow().live_worlds();
        for world in worlds {
            if world.borrow().target() == target {
                continue;
            }
            world.borrow().queue_cookie_changes();
        }
    }

    // https://html.spec.whatwg.org/multipage/dom.html#block-rendering
    pub(crate) fn block_rendering_on_script(&self, script: NodeId) {
        let blocks = self.document(script).is_some_and(|parsed| {
            let base = parsed.base();
            parsed.content_type == "text/html"
                && base.find_body_node().is_none()
                && has_render_blocking_token(base, script)
        });
        if blocks {
            self.doc_mut().state.render_blocking_scripts.insert(script);
        }
    }

    pub(crate) fn queue_script(&mut self, element: NodeId, run: ScriptRunMode) {
        self.block_rendering_on_script(element);
        // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element — the URL is parsed at insertion, before the inserting script can change or revoke it.
        let prepared = super::script_at(self, element).filter(super::Script::has_url);
        self.outbox.borrow_mut().push_back(RealmRequest::Script {
            element,
            run,
            prepared,
        });
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
    pub(crate) fn queue_prepared_script(
        &mut self,
        element: NodeId,
        run: ScriptRunMode,
        script: super::Script,
    ) {
        self.block_rendering_on_script(element);
        self.outbox.borrow_mut().push_back(RealmRequest::Script {
            element,
            run,
            prepared: Some(script),
        });
    }

    pub(crate) fn queue_declarative_refresh(&mut self, value: String) {
        self.outbox
            .borrow_mut()
            .push_back(RealmRequest::DeclarativeRefresh(value));
    }

    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#set-the-selection-range
    pub(crate) fn queue_text_control_select(&mut self, id: NodeId) {
        self.task_sink.push(
            crate::task_queue::TaskSource::UserInteraction,
            crate::task_queue::RealmTask::TextControlSelect(id),
        );
    }

    // https://w3c.github.io/selection-api/#dfn-schedule-a-selectionchange-event
    pub(crate) fn queue_selectionchange_events(&self) {
        for parsed in self.runtime.documents.borrow_mut().values_mut() {
            for node in parsed.document.take_selectionchange_targets() {
                self.task_sink.push(
                    crate::task_queue::TaskSource::UserInteraction,
                    crate::task_queue::RealmTask::SelectionChange(node),
                );
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/interactive-elements.html#queue-a-details-toggle-event-task
    // https://html.spec.whatwg.org/multipage/interactive-elements.html#queue-a-dialog-toggle-event-task
    pub(crate) fn queue_toggle_task(
        &mut self,
        id: NodeId,
        old_state: crate::dom::ToggleState,
        new_state: crate::dom::ToggleState,
    ) {
        self.task_sink.push(
            crate::task_queue::TaskSource::DomManipulation,
            crate::task_queue::RealmTask::ToggleEvent {
                id,
                old_state,
                new_state,
            },
        );
    }

    // https://html.spec.whatwg.org/multipage/interactive-elements.html#the-dialog-element:close-event
    pub(crate) fn queue_dialog_close(&mut self, id: NodeId) {
        self.task_sink.push(
            crate::task_queue::TaskSource::UserInteraction,
            crate::task_queue::RealmTask::DialogClose(id),
        );
    }

    // https://html.spec.whatwg.org/multipage/input.html#common-input-element-apis:show-the-picker,-if-applicable
    pub(crate) fn queue_file_picker_cancel(&mut self, id: NodeId) {
        self.task_sink.push(
            crate::task_queue::TaskSource::UserInteraction,
            crate::task_queue::RealmTask::FilePickerCancel(id),
        );
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-file-dialog-opened — UA-defined: the 32 most recent picker ids stay resolvable.
    pub(crate) fn track_file_picker(&mut self, node: NodeId) -> u64 {
        self.next_file_picker = self.next_file_picker.wrapping_add(1);
        let picker = self.next_file_picker;
        self.file_pickers.insert(picker, node);
        while self.file_pickers.len() > FILE_PICKER_CAPACITY {
            if let Some(oldest) = self.file_pickers.keys().next().copied() {
                self.file_pickers.remove(&oldest);
            }
        }
        picker
    }

    #[must_use]
    pub(crate) fn file_picker_node(&self, picker: u64) -> Option<NodeId> {
        self.file_pickers.get(&picker).copied()
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#notify-about-rejected-promises
    pub(crate) fn queue_rejection_tasks(&self) {
        self.task_sink.push(
            crate::task_queue::TaskSource::DomManipulation,
            crate::task_queue::RealmTask::RejectionTasks(self.realm),
        );
    }

    // https://wicg.github.io/scheduling-apis/#queue-a-scheduler-task
    pub(crate) fn queue_scheduler_task(&self, priority: EffectivePriority) -> SchedulerTaskId {
        let id = self
            .runtime
            .scheduler_tasks
            .borrow_mut()
            .queue(self.realm, priority);
        self.request_scheduler_turn(priority);
        id
    }

    // https://wicg.github.io/scheduling-apis/#tasksignal-priority-change-algorithms
    pub(crate) fn prioritize_scheduler_task(
        &self,
        id: SchedulerTaskId,
        priority: EffectivePriority,
    ) {
        self.runtime
            .scheduler_tasks
            .borrow_mut()
            .prioritize(id, priority);
        self.request_scheduler_turn(priority);
    }

    // https://wicg.github.io/scheduling-apis/#sec-patches-html-event-loop-processing
    fn request_scheduler_turn(&self, priority: EffectivePriority) {
        if Urgency::from(priority) == Urgency::Normal {
            self.task_sink.push(
                crate::task_queue::TaskSource::PostedMessage,
                crate::task_queue::RealmTask::SchedulerTurn,
            );
        }
    }

    pub(crate) fn queue_csp_violations(
        &mut self,
        target: Option<NodeId>,
        violations: Vec<net::csp::Violation>,
    ) {
        self.outbox
            .borrow_mut()
            .push_back(RealmRequest::CspViolation(target, violations));
    }

    // https://w3c.github.io/webappsec-csp/#report-violation
    pub(crate) fn queue_worker_blocked(
        &self,
        worker: crate::worker::WorkerId,
        violations: Vec<net::csp::Violation>,
    ) {
        self.outbox
            .borrow_mut()
            .push_back(RealmRequest::WorkerBlocked(worker, violations));
    }

    pub(crate) fn pop_outbox(&self) -> Option<RealmRequest> {
        self.outbox.borrow_mut().pop_front()
    }

    // https://fetch.spec.whatwg.org/#keepalive-flag
    pub(crate) fn take_queued_keepalive_fetches(&self) -> Vec<RealmRequest> {
        let mut outbox = self.outbox.borrow_mut();
        let mut taken = Vec::new();
        let mut kept = VecDeque::with_capacity(outbox.len());
        for request in outbox.drain(..) {
            if matches!(&request, RealmRequest::Fetch(fetch) if fetch.options.keepalive) {
                taken.push(request);
            } else {
                kept.push_back(request);
            }
        }
        *outbox = kept;
        taken
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#url-and-history-update-steps
    pub(crate) fn has_unrecorded_history_update(&self) -> bool {
        self.outbox.borrow().iter().any(|request| {
            matches!(
                request,
                RealmRequest::HistoryPush { .. } | RealmRequest::FragmentNavigation { .. }
            )
        })
    }

    pub(crate) fn has_outbox_work(&self) -> bool {
        !self.outbox.borrow().is_empty()
    }

    pub(crate) fn clear_outbox(&self) {
        let mut outbox = self.outbox.borrow_mut();
        outbox.retain(|request| {
            matches!(
                request,
                RealmRequest::ClearTimer(_)
                    | RealmRequest::AbortFetch(_)
                    | RealmRequest::HistoryPush { .. }
                    | RealmRequest::HistoryTraverse { .. }
                    | RealmRequest::Binding { .. }
                    | RealmRequest::Console { .. }
            )
        });
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps — the window stays, with its timers, fetches and sockets.
    pub(crate) fn clear_outbox_for_open(&self) {
        let mut outbox = self.outbox.borrow_mut();
        outbox.retain(|request| {
            matches!(
                request,
                RealmRequest::Timer(_)
                    | RealmRequest::ClearTimer(_)
                    | RealmRequest::Fetch(_)
                    | RealmRequest::WebSocketOpen(_)
                    | RealmRequest::WebSocketFail { .. }
                    | RealmRequest::WebSocketSend { .. }
                    | RealmRequest::WebSocketClose { .. }
                    | RealmRequest::WebSocketCancel(_)
                    | RealmRequest::AbortFetch(_)
                    | RealmRequest::HistoryPush { .. }
                    | RealmRequest::HistoryTraverse { .. }
                    | RealmRequest::Binding { .. }
                    | RealmRequest::Console { .. }
            )
        });
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps
    pub(crate) fn clear_document_event_targets(&self, document: u32) {
        // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps — the relevant global object's listeners are erased only when this document is its associated Document.
        let erase_window = self.doc.borrow().document == Some(document);
        self.clear_document_events(document, erase_window);
    }

    fn clear_document_events(&self, document: u32, erase_window: bool) {
        let documents = self.runtime.documents.borrow();
        self.win.borrow_mut().events.clear_document(
            |node| {
                documents
                    .owner_document(node)
                    .is_none_or(|owner| owner == document)
            },
            erase_window,
        );
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps
    pub(crate) fn queue_document_opened(&self, document: u32) {
        self.outbox
            .borrow_mut()
            .push_back(RealmRequest::DocumentOpened(document));
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#hostloadimportedmodule
    pub(crate) fn queue_dynamic_import(&self, request: DynamicImportRequest) {
        self.outbox
            .borrow_mut()
            .push_back(RealmRequest::DynamicImport(request));
    }

    // https://html.spec.whatwg.org/multipage/semantics.html#attr-meta-http-equiv-refresh
    pub(crate) fn meta_refresh(&self, id: NodeId) -> Option<String> {
        let parsed = self.document(id)?;
        let base = parsed.base();
        if !crate::dom::tree::is_connected(base, id) {
            return None;
        }
        let equiv = crate::dom::tree::attr(base, id, "http-equiv")?;
        if !equiv.eq_ignore_ascii_case("refresh") {
            return None;
        }
        crate::dom::tree::attr(base, id, "content")
            .filter(|content| !content.is_empty())
            .map(str::to_owned)
    }

    // https://w3c.github.io/webappsec-csp/#meta-element
    pub(crate) fn apply_meta_policy(&mut self, id: NodeId) {
        if self.doc.borrow().state.applied_csp_metas.contains(&id) {
            return;
        }
        if self.csp_bypassed() {
            return;
        }
        let content = self
            .document(id)
            .and_then(|parsed| crate::csp::meta_policy(parsed.base(), id));
        if let Some(content) = content {
            let mut doc = self.doc.borrow_mut();
            if doc.state.applied_csp_metas.insert(id) {
                doc.policy.csp.push_meta(&content);
            }
        }
    }

    // https://w3c.github.io/webdriver-bidi/#webdriver-bidi-csp-is-bypassed
    pub(crate) fn csp_bypassed(&self) -> bool {
        self.doc.borrow().state.bypass_csp
            || self
                .frame()
                .is_some_and(|frame| self.shared().lock().tree.bypass_csp(frame))
    }

    // https://html.spec.whatwg.org/multipage/semantics.html#meta-referrer
    pub(crate) fn apply_meta_referrer(&mut self, id: NodeId) {
        let policy = self.document(id).and_then(|parsed| {
            let base = parsed.base();
            let name = crate::dom::tree::attr(base, id, "name").unwrap_or_default();
            if !name.eq_ignore_ascii_case("referrer") {
                return None;
            }
            let content = crate::dom::tree::attr(base, id, "content").unwrap_or_default();
            net::ReferrerPolicy::from_meta(content)
        });
        if let Some(policy) = policy {
            self.doc.borrow_mut().policy.referrer_policy = Some(policy);
        }
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#parser-inserted
    pub(crate) fn mark_parser_inserted(&mut self, id: NodeId) {
        let mut doc = self.doc.borrow_mut();
        doc.state.parser_inserted.insert(id);
        doc.state.script_force_async_cleared.insert(id);
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#script-force-async
    pub(crate) fn clear_script_force_async(&mut self, id: NodeId) {
        self.doc
            .borrow_mut()
            .state
            .script_force_async_cleared
            .insert(id);
    }

    pub(crate) fn script_force_async(&self, id: NodeId) -> bool {
        !self
            .doc
            .borrow()
            .state
            .script_force_async_cleared
            .contains(&id)
    }

    pub(crate) fn clear_parser_inserted(&self, id: NodeId) {
        self.doc.borrow_mut().state.parser_inserted.remove(&id);
    }

    pub(crate) fn is_parser_inserted(&self, id: NodeId) -> bool {
        self.doc.borrow().state.parser_inserted.contains(&id)
    }

    pub(crate) fn set_input_files(&mut self, id: NodeId, files: Vec<Persistent<Value<'static>>>) {
        self.doc.borrow_mut().input_files.insert(id, files);
    }

    // https://html.spec.whatwg.org/multipage/input.html#dom-input-value-filename
    // https://html.spec.whatwg.org/multipage/input.html#the-input-element:concept-form-reset-control
    pub(crate) fn clear_input_files(&mut self, id: NodeId) {
        {
            let mut doc = self.doc.borrow_mut();
            doc.input_files.remove(&id);
            doc.input_file_list.remove(&id);
        }
        self.label_file_input(id, &[]);
    }

    // https://html.spec.whatwg.org/multipage/rendering.html#the-input-element-as-a-file-upload-control
    pub(crate) fn label_file_input(&self, id: NodeId, names: &[String]) {
        if let Some(mut parsed) = self.document_mut(id) {
            parsed.mutate().set_file_input_label(id, names);
        }
    }

    pub(crate) fn input_files(&self, id: NodeId) -> Option<Vec<Persistent<Value<'static>>>> {
        self.doc.borrow().input_files.get(&id).cloned()
    }

    // https://dom.spec.whatwg.org/#concept-node-adopt
    pub(crate) fn transfer_node_state(&self, target: &Self, node: NodeId) {
        let mut from = self.doc.borrow_mut();
        let mut to = target.doc.borrow_mut();
        if let Some(files) = from.input_files.remove(&node) {
            to.input_files.insert(node, files);
        }
        if let Some(list) = from.input_file_list.remove(&node) {
            to.input_file_list.insert(node, list);
        }
        from.state.transfer_node(&mut to.state, node);
    }

    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#the-constraint-validation-api
    pub(crate) fn clear_edit_position(&self, node: NodeId) {
        if let Some(control) = self.doc.borrow_mut().state.controls.get_mut(&node) {
            control.clear_edit_position();
        }
    }

    pub(crate) fn set_input_file_list(&mut self, id: NodeId, list: Persistent<Value<'static>>) {
        self.doc.borrow_mut().input_file_list.insert(id, list);
    }

    pub(crate) fn input_file_list(&self, id: NodeId) -> Option<Persistent<Value<'static>>> {
        self.doc.borrow().input_file_list.get(&id).cloned()
    }

    pub(crate) fn with_control_mut<R>(
        &self,
        id: NodeId,
        f: impl FnOnce(&mut ControlState) -> R,
    ) -> R {
        let mut doc = self.doc.borrow_mut();
        let control = doc.state.controls.entry(id).or_default();
        f(control)
    }

    pub(crate) fn with_control_state<R>(
        &self,
        id: NodeId,
        f: impl FnOnce(&ControlState) -> R,
    ) -> Option<R> {
        let doc = self.doc.borrow();
        doc.state.controls.get(&id).map(f)
    }

    pub(crate) fn clear_control_edit_state(&mut self, id: NodeId) {
        if let Some(control) = self.doc.borrow_mut().state.controls.get_mut(&id) {
            control.clear_edit_state();
        }
    }

    // https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
    pub(crate) fn image_request(&self, id: NodeId) -> Option<layout::ImageRequestState> {
        let parsed = self.document(id)?;
        parsed.document.base.image_request(id).cloned()
    }

    pub(crate) fn image_size(&self, id: NodeId) -> Option<(u32, u32)> {
        let parsed = self.document(id)?;
        let _ = parsed.base().get_node(id)?;
        match parsed.document.base.layout().image_data(id)? {
            layout::node::ImageData::Raster(raster) => Some((raster.width, raster.height)),
            layout::node::ImageData::Svg(svg) => Some(crate::render::svg_natural_size(svg)),
            layout::node::ImageData::None => None,
        }
    }

    fn blob_scope_and_origin(&self) -> (u64, crate::protocol::SerializedOrigin) {
        let doc = self.doc.borrow();
        (
            doc.blob_scope,
            crate::protocol::SerializedOrigin::from(&doc.origin),
        )
    }

    pub(crate) fn create_object_url(
        &mut self,
        contents: Vec<u8>,
        content_type: String,
    ) -> Option<String> {
        let (scope, origin) = self.blob_scope_and_origin();
        self.runtime
            .services
            .create_object_url(scope, &origin, contents, content_type)
    }

    // https://fetch.spec.whatwg.org/#scheme-fetch — isTopLevelSelfFetch; a fragment does not change which blob URL entry a URL names.
    fn is_top_level_self_fetch(&self, url: &str) -> bool {
        self.frame()
            .is_some_and(|frame| self.runtime.shared.lock().tree.top_level(frame) == frame)
            && webstorage::object_url_key(self.doc.borrow().creation_url.as_str())
                == webstorage::object_url_key(url)
    }

    // https://w3c.github.io/FileAPI/#blob-url-obtain-object
    pub(crate) fn object_url(&self, url: &str) -> Option<crate::protocol::BlobRecord> {
        let (scope, origin) = self.blob_scope_and_origin();
        let requester = if self.is_top_level_self_fetch(url) {
            crate::protocol::BlobRequester::TopLevelSelfFetch
        } else {
            crate::protocol::BlobRequester::Environment
        };
        self.runtime
            .services
            .resolve_object_url(scope, &origin, requester, url)
    }

    // https://url.spec.whatwg.org/#concept-url-parser — step 3 sets the blob URL entry
    pub(crate) fn blob_url_entry(&self, spec: &str) -> Option<BlobUrlEntry> {
        let trimmed = spec.trim_start_matches(|c: char| c <= ' ');
        let scheme = trimmed.get(..5)?;
        if !scheme.eq_ignore_ascii_case("blob:") {
            return None;
        }
        let url = self.encoding_parse_url(spec)?;
        let record = Arc::new(self.object_url(url.as_str())?);
        Some(BlobUrlEntry {
            key: webstorage::object_url_key(url.as_str()).to_owned(),
            record,
        })
    }

    pub(crate) fn object_url_bytes(&self, url: &str) -> Option<Vec<u8>> {
        self.object_url(url).map(|record| record.contents)
    }

    pub(crate) fn object_url_text(&self, url: &str) -> Option<String> {
        Some(String::from_utf8_lossy(&self.object_url_bytes(url)?).into_owned())
    }

    pub(crate) fn object_url_type(&self, url: &str) -> Option<Arc<str>> {
        self.object_url(url)
            .map(|record| Arc::from(record.content_type))
    }

    // https://url.spec.whatwg.org/#concept-url-origin
    pub(crate) fn object_url_origin(&self, url: &str) -> Option<url::Origin> {
        let (scope, origin) = self.blob_scope_and_origin();
        self.runtime
            .services
            .object_url_is_same_origin(scope, &origin, url)
            .then(|| self.doc.borrow().origin.clone())
    }

    pub(crate) fn set_blob_scope(&mut self, scope: u64) {
        self.doc.borrow_mut().blob_scope = scope;
    }

    pub(crate) fn unload_object_urls_for_frame(&mut self) {
        let scope = self.doc.borrow().blob_scope;
        self.runtime.services.unload_object_urls(scope);
    }

    pub(crate) fn revoke_object_url(&mut self, url: &str) {
        // https://w3c.github.io/FileAPI/#dfn-revokeObjectURL
        let (scope, origin) = self.blob_scope_and_origin();
        self.runtime.services.revoke_object_url(scope, &origin, url);
    }

    pub(crate) fn add_listener(&mut self, target: EventTargetKey, listener: Rc<Listener>) {
        match target {
            EventTargetKey::Attribute { id, .. } => {
                if let Some(entry) = self
                    .runtime
                    .registry
                    .borrow_mut()
                    .attributes
                    .entries
                    .get_mut(&id)
                {
                    entry.listeners.push(listener);
                }
            }
            EventTargetKey::Standalone(id) => {
                self.handles
                    .standalone_listeners
                    .entry(id)
                    .or_default()
                    .push(listener);
            }
            EventTargetKey::Window | EventTargetKey::Node(_) => {
                self.win
                    .borrow_mut()
                    .events
                    .listeners
                    .entry(target)
                    .or_default()
                    .push(listener);
            }
        }
    }

    // https://dom.spec.whatwg.org/#concept-event-listener-invoke
    pub(crate) fn listener_snapshot(&self, target: EventTargetKey) -> Vec<Rc<Listener>> {
        match target {
            EventTargetKey::Attribute { id, .. } => self
                .runtime
                .registry
                .borrow()
                .attributes
                .entries
                .get(&id)
                .map_or_default(|entry| entry.listeners.clone()),
            EventTargetKey::Standalone(id) => self
                .handles
                .standalone_listeners
                .get(&id)
                .cloned()
                .unwrap_or_default(),
            EventTargetKey::Window | EventTargetKey::Node(_) => self
                .win
                .borrow()
                .events
                .listeners
                .get(&target)
                .cloned()
                .unwrap_or_default(),
        }
    }

    pub(crate) fn remove_listener(&mut self, target: EventTargetKey, listener: &Rc<Listener>) {
        match target {
            EventTargetKey::Attribute { id, .. } => {
                if let Some(entry) = self
                    .runtime
                    .registry
                    .borrow_mut()
                    .attributes
                    .entries
                    .get_mut(&id)
                {
                    entry
                        .listeners
                        .retain(|existing| !Rc::ptr_eq(existing, listener));
                }
            }
            EventTargetKey::Standalone(id) => {
                if let Some(list) = self.handles.standalone_listeners.get_mut(&id) {
                    list.retain(|existing| !Rc::ptr_eq(existing, listener));
                }
            }
            EventTargetKey::Window | EventTargetKey::Node(_) => {
                if let Some(list) = self.win.borrow_mut().events.listeners.get_mut(&target) {
                    list.retain(|existing| !Rc::ptr_eq(existing, listener));
                }
            }
        }
    }

    pub(crate) fn next_standalone_target(&mut self) -> u64 {
        let id = self.handles.next_standalone_target;
        self.handles.next_standalone_target = self.handles.next_standalone_target.wrapping_add(1);
        id
    }

    pub(crate) fn intern_standalone_target(
        &mut self,
        id: u64,
        target: Persistent<Object<'static>>,
    ) {
        self.handles.standalone_targets.insert(id, target);
    }

    pub(crate) fn standalone_target(&self, id: u64) -> Option<Persistent<Object<'static>>> {
        self.handles.standalone_targets.get(&id).cloned()
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#activate-an-event-handler
    pub(crate) fn mark_managed_handler(&mut self, id: u64, typ: String) {
        self.handles.standalone_managed_handlers.insert((id, typ));
    }

    pub(crate) fn is_managed_handler(&self, id: u64, typ: &str) -> bool {
        self.handles
            .standalone_managed_handlers
            .iter()
            .any(|(target, name)| *target == id && name == typ)
    }

    pub(crate) fn set_window(&mut self, window: Persistent<Object<'static>>) {
        self.handles.window_object = Some(window);
    }

    pub(crate) fn set_realm_slot(&mut self, slot: &Rc<OnceCell<crate::js::JsRealm>>) {
        self.realm_slot = Rc::downgrade(slot);
    }

    // https://tc39.es/ecma262/#sec-code-realms — Chromium also builds a window's realm on first use (WindowProxy::InitializeIfNeeded).
    pub(crate) fn realm(
        world: &Rc<RefCell<Self>>,
    ) -> Result<Option<rquickjs::Context>, crate::js::JsError> {
        let (slot, js_runtime, stop) = {
            let world = world.borrow();
            if world.realm_context.is_some() {
                return Ok(world.realm_context.clone());
            }
            (
                world.realm_slot.upgrade(),
                world.runtime.js_runtime.clone(),
                std::sync::Arc::clone(&world.runtime.stop),
            )
        };
        let Some(slot) = slot else {
            return Ok(None);
        };
        let realm = crate::js::JsRealm::new(&js_runtime, Rc::clone(world), stop)?;
        Ok(Some(slot.get_or_init(|| realm).context.clone()))
    }

    pub(crate) fn window_object(&self) -> Option<Persistent<Object<'static>>> {
        self.handles.window_object.clone()
    }

    // https://html.spec.whatwg.org/multipage/dom.html#current-document-readiness
    pub(crate) fn main_ready_state(&self) -> ReadyState {
        self.main_document()
            .map_or(ReadyState::Complete, |parsed| parsed.ready_state)
    }

    pub(crate) fn set_main_ready_state(&mut self, state: ReadyState) {
        if let Some(mut parsed) = self.main_document_mut() {
            parsed.ready_state = state;
        }
    }

    // https://dom.spec.whatwg.org/#slotable-assigned
    pub(crate) fn assigned_slot(&self, id: NodeId) -> Option<NodeId> {
        self.document(id).and_then(|parsed| {
            let base = parsed.base();
            base.get_node(id)
                .and_then(|node| node.assigned_slot_id(base.tree()))
        })
    }

    pub(crate) fn node_parent(&self, id: NodeId) -> Option<NodeId> {
        self.document(id)
            .and_then(|parsed| parsed.base().get_node(id).and_then(|node| node.parent))
    }

    pub(crate) fn node_is_document(&self, id: NodeId) -> bool {
        self.document(id)
            .is_some_and(|parsed| parsed.base().root_node().id == id)
    }

    // https://dom.spec.whatwg.org/#concept-shadow-root
    pub(crate) fn shadow_root_host(&self, id: NodeId) -> Option<NodeId> {
        self.document(id)
            .and_then(|parsed| crate::dom::tree::shadow_root_host(parsed.base(), id))
    }

    // https://dom.spec.whatwg.org/#garbage-collection — a cell that is borrowed keeps its values, here and in `take_script_values`
    pub(crate) fn trace_script_values(&self, tracer: Tracer<'_, '_>) {
        self.handles.trace(tracer);
        if let Ok(win) = self.win.try_borrow_mut() {
            win.events.trace(tracer);
        }
        let Ok(doc) = self.doc.try_borrow_mut() else {
            return;
        };
        trace_values(tracer, doc.input_files.values().flatten());
        trace_values(tracer, doc.input_file_list.values());
        if let (Ok(registry), Ok(documents)) = (
            self.runtime.registry.try_borrow_mut(),
            self.runtime.documents.try_borrow(),
        ) {
            registry.attributes.trace(tracer, |document| {
                documents
                    .owner_document(document)
                    .is_some_and(|id| doc.owned.contains(&id))
            });
        }
    }

    pub(crate) fn take_script_values(&mut self) -> ScriptValues {
        let mut values: ScriptValues = vec![Box::new(std::mem::take(&mut self.handles))];
        if let Ok(mut win) = self.win.try_borrow_mut() {
            values.push(Box::new(std::mem::take(&mut win.events)));
        }
        let Ok(mut doc) = self.doc.try_borrow_mut() else {
            return values;
        };
        values.push(Box::new(std::mem::take(&mut doc.input_files)));
        values.push(Box::new(std::mem::take(&mut doc.input_file_list)));
        if let (Ok(mut registry), Ok(documents)) = (
            self.runtime.registry.try_borrow_mut(),
            self.runtime.documents.try_borrow(),
        ) {
            registry.attributes.take_script_values(
                |document| {
                    documents
                        .owner_document(document)
                        .is_some_and(|id| doc.owned.contains(&id))
                },
                &mut values,
            );
        }
        values
    }

    pub(crate) fn forget_realm_registrations(&mut self) {
        self.runtime.registry.borrow_mut().expect_collection();
        self.runtime
            .scheduler_tasks
            .borrow_mut()
            .forget_realm(self.realm);
        {
            let mut registry = self.runtime.registry.borrow_mut();
            let registry = &mut *registry;
            registry.custom_elements.forget_realm(self.realm);
            registry.observers.record_custom_element_changes(
                registry.custom_elements.is_active(),
                &mut self.runtime.documents.borrow_mut(),
            );
        }
        if self.isolated.is_some() {
            self.win.borrow_mut().events.forget_realm(self.realm);
            return;
        }
        self.win.borrow_mut().events.clear_realm();
        self.clear_observers();
        let owner = self.target();
        self.runtime
            .registry
            .borrow_mut()
            .reactions
            .forget_owner(owner);
        self.clear_outbox();
        let mut doc = self.doc.borrow_mut();
        // https://w3c.github.io/FileAPI/#file
        doc.input_files.clear();
        doc.input_file_list.clear();
        // https://html.spec.whatwg.org/multipage/webappapis.html#module-map
        doc.state.module_map.clear();
    }

    pub(crate) fn same_object(
        &self,
        id: NodeId,
        member: SameObject,
    ) -> Option<Persistent<Value<'static>>> {
        self.wrappers.same_object(id, member)
    }

    pub(crate) fn intern_same_object(
        &self,
        id: NodeId,
        member: SameObject,
        value: Persistent<Value<'static>>,
    ) {
        self.wrappers.intern_same_object(id, member, value);
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#focused-area-of-the-document
    pub(crate) fn active_element_in_document_of(&self, node: NodeId) -> Option<NodeId> {
        self.active_element(self.owner_document(node)?)
    }

    pub(crate) fn active_element(&self, document: u32) -> Option<NodeId> {
        self.runtime
            .documents
            .borrow()
            .parsed_ref(document)
            .and_then(|parsed| parsed.document.active_element())
    }

    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#textFieldSelection
    pub(crate) fn selection_of(&self, id: NodeId) -> crate::documents::TextSelection {
        self.runtime
            .documents
            .borrow()
            .parsed_of(id)
            .map_or_default(|parsed| parsed.document.text_selection(id))
    }

    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#textFieldSelection
    pub(crate) fn set_selection(
        &mut self,
        id: NodeId,
        start: u32,
        end: u32,
        direction: crate::documents::SelectionDirection,
    ) {
        if let Some(mut parsed) = self.runtime.documents.borrow_mut().parsed_of_mut(id) {
            parsed.document.set_text_selection(
                id,
                crate::documents::TextSelection {
                    start,
                    end,
                    direction,
                },
            );
        }
    }

    // https://w3c.github.io/webdriver/#elements
    pub(crate) fn remote_id(&mut self, node: NodeId) -> u64 {
        if let Some(&remote) = self.doc.borrow().state.remote_ids.get(&node) {
            return remote;
        }
        let remote = self.runtime.registry.borrow_mut().allocate_remote();
        let mut doc = self.doc.borrow_mut();
        doc.state.remote_ids.insert(node, remote);
        doc.state.remote_nodes.insert(remote, node);
        remote
    }

    pub(crate) fn node_for_remote(&self, remote: u64) -> Option<NodeId> {
        self.doc.borrow().state.remote_nodes.get(&remote).copied()
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-document-defaultview
    pub(crate) fn is_main_document(&self, node: NodeId) -> bool {
        self.owner_document(node)
            .is_some_and(|document| self.doc.borrow().document == Some(document))
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#event-handler-map
    pub(crate) fn handler_slot(
        &self,
        script_world: crate::task_queue::RealmId,
        node: Option<NodeId>,
        name: &str,
    ) -> Option<EventHandlerSlot> {
        self.win
            .borrow()
            .events
            .handlers
            .get(&HandlerKey::new(script_world, node, name))
            .cloned()
    }

    pub(crate) fn set_handler_value(
        &mut self,
        script_world: crate::task_queue::RealmId,
        node: Option<NodeId>,
        name: &str,
        value: HandlerValue,
    ) {
        let mut win = self.win.borrow_mut();
        let entry = win
            .events
            .handlers
            .entry(HandlerKey::new(script_world, node, name))
            .or_insert_with(|| EventHandlerSlot {
                value: HandlerValue::Null,
                listener: None,
            });
        entry.value = value;
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#activate-an-event-handler
    pub(crate) fn set_handler_listener(
        &mut self,
        script_world: crate::task_queue::RealmId,
        node: Option<NodeId>,
        name: &str,
        listener: Option<Rc<Listener>>,
    ) {
        let mut win = self.win.borrow_mut();
        let entry = win
            .events
            .handlers
            .entry(HandlerKey::new(script_world, node, name))
            .or_insert_with(|| EventHandlerSlot {
                value: HandlerValue::Null,
                listener: None,
            });
        entry.listener = listener;
    }

    pub(crate) fn handler_names(
        &self,
        node: Option<NodeId>,
    ) -> Vec<(crate::task_queue::RealmId, String)> {
        self.win
            .borrow()
            .events
            .handlers
            .keys()
            .filter(|key| key.node == node)
            .map(|key| (key.script_world, key.name.clone()))
            .collect()
    }

    // https://html.spec.whatwg.org/multipage/webappapis.html#deactivate-an-event-handler
    pub(crate) fn deactivate_handler_slot(
        &mut self,
        script_world: crate::task_queue::RealmId,
        node: Option<NodeId>,
        name: &str,
    ) {
        let mut win = self.win.borrow_mut();
        if let Some(entry) = win
            .events
            .handlers
            .get_mut(&HandlerKey::new(script_world, node, name))
        {
            entry.value = HandlerValue::Null;
            entry.listener = None;
        } else {
            win.events.handlers.insert(
                HandlerKey::new(script_world, node, name),
                EventHandlerSlot {
                    value: HandlerValue::Null,
                    listener: None,
                },
            );
        }
    }

    pub(crate) fn take_handler(
        &mut self,
        script_world: crate::task_queue::RealmId,
        node: Option<NodeId>,
        name: &str,
    ) -> Option<EventHandlerSlot> {
        self.win
            .borrow_mut()
            .events
            .handlers
            .remove(&HandlerKey::new(script_world, node, name))
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#focused-area-of-the-document
    // https://drafts.csswg.org/selectors-4/#the-focus-pseudo
    pub(crate) fn set_active_element(&mut self, document: u32, node: Option<NodeId>) {
        let mut documents = self.runtime.documents.borrow_mut();
        let node = node.filter(|id| documents.owner_document(*id) == Some(document));
        if let Some(mut parsed) = documents.parsed_mut(document) {
            parsed.doc_mut().set_active_element(node);
        }
    }

    pub(crate) fn click_in_progress(&self, node: NodeId) -> bool {
        self.win.borrow().clicks_in_progress.contains(&node)
    }

    pub(crate) fn set_click_in_progress(&mut self, node: NodeId, running: bool) {
        let mut win = self.win.borrow_mut();
        if running {
            win.clicks_in_progress.insert(node);
        } else {
            win.clicks_in_progress.remove(&node);
        }
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#activation-notification
    pub(crate) fn activate_user(&mut self) {
        let mut win = self.win.borrow_mut();
        win.transient_activation = Some(Instant::now() + Duration::from_secs(5));
        win.sticky_activation = true;
    }

    fn forget_user_activation(&self) {
        let mut win = self.win.borrow_mut();
        win.transient_activation = None;
        win.sticky_activation = false;
    }

    pub(crate) fn user_activation_active(&self) -> bool {
        self.win
            .borrow()
            .transient_activation
            .is_some_and(|expires| Instant::now() < expires)
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#checking-if-unloading-is-canceled
    pub(crate) fn listens_for_beforeunload(&self) -> bool {
        self.win.borrow().events.window_listens_to("beforeunload")
    }

    pub(crate) fn user_activation_sticky(&self) -> bool {
        self.win.borrow().sticky_activation
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#consume-user-activation
    pub(crate) fn consume_user_activation(&mut self) -> bool {
        if self.user_activation_active() {
            self.win.borrow_mut().transient_activation = None;
            true
        } else {
            false
        }
    }

    pub(crate) fn intern_brand(
        &mut self,
        name: impl Into<String>,
        proto: Persistent<Object<'static>>,
    ) {
        self.handles.brands.insert(name.into(), proto);
    }

    pub(crate) fn brand(&self, name: &str) -> Option<Persistent<Object<'static>>> {
        self.handles.brands.get(name).cloned()
    }
}

// https://w3c.github.io/hr-time/#dfn-current-high-resolution-time
fn clamp_time(millis: f64, resolution_micros: u32) -> f64 {
    let step = f64::from(resolution_micros);
    ((millis * 1000.0) / step).floor() * step / 1000.0
}

// https://dom.spec.whatwg.org/#concept-mo-queue
pub(super) fn match_observation(
    base: layout::DocRef<'_>,
    observer: &ObserverState,
    entry: &JournalEntry,
) -> Option<(usize, u64, RecordData)> {
    let (target, kind) = match entry {
        JournalEntry::ChildList { target, .. } => (*target, 0_u8),
        JournalEntry::Attributes { target, .. } => (*target, 1_u8),
        JournalEntry::CharacterData { target, .. } => (*target, 2_u8),
        JournalEntry::Adopted { .. } => return None,
    };
    let mut first_registration = None;
    let mut want_attribute_old_value = false;
    let mut want_character_data_old_value = false;
    let registrations = inclusive_ancestors(base, target).enumerate();
    for (depth, observation) in registrations.flat_map(|(depth, ancestor)| {
        observer
            .registered_on(ancestor)
            .map(move |observation| (depth, observation))
    }) {
        if depth != 0 && !observation.options.subtree {
            continue;
        }
        let enabled = match kind {
            0 => observation.options.child_list,
            1 => {
                observation.options.attributes
                    && match (&observation.options.attribute_filter, entry) {
                        // https://dom.spec.whatwg.org/#queue-a-mutation-record
                        (
                            Some(filter),
                            JournalEntry::Attributes {
                                name, namespace, ..
                            },
                        ) => {
                            namespace.is_empty()
                                && filter
                                    .iter()
                                    .any(|wanted| wanted.iter().copied().eq(name.encode_utf16()))
                        }
                        _ => true,
                    }
            }
            _ => observation.options.character_data,
        };
        if !enabled {
            continue;
        }
        let position = (depth, observation.order);
        first_registration =
            Some(first_registration.map_or(position, |first: (usize, u64)| first.min(position)));
        want_attribute_old_value |= observation.options.attribute_old_value;
        want_character_data_old_value |= observation.options.character_data_old_value;
    }
    let (depth, order) = first_registration?;
    let record = record(
        want_attribute_old_value,
        want_character_data_old_value,
        entry,
    )?;
    Some((depth, order, record))
}

fn record(
    want_attribute_old_value: bool,
    want_character_data_old_value: bool,
    entry: &JournalEntry,
) -> Option<RecordData> {
    Some(match entry {
        JournalEntry::ChildList {
            target,
            added,
            removed,
            previous,
            next,
        } => RecordData {
            added: added.iter().copied().map(Handle).collect(),
            removed: removed.iter().copied().map(Handle).collect(),
            previous: previous.map(Handle),
            next: next.map(Handle),
            ..RecordData::new("childList", Handle(*target))
        },
        JournalEntry::Attributes {
            target,
            name,
            namespace,
            old_value,
        } => RecordData {
            attribute_name: Some(name.clone()),
            attribute_namespace: (!namespace.is_empty()).then(|| namespace.clone()),
            old_value: want_attribute_old_value
                .then(|| old_value.clone())
                .flatten()
                .map(DomString::from),
            ..RecordData::new("attributes", Handle(*target))
        },
        JournalEntry::CharacterData { target, old_value } => RecordData {
            old_value: want_character_data_old_value.then(|| old_value.clone()),
            ..RecordData::new("characterData", Handle(*target))
        },
        JournalEntry::Adopted { .. } => return None,
    })
}

pub(super) fn observes_region(
    base: layout::DocRef<'_>,
    observer: &ObserverState,
    entry: &JournalEntry,
) -> bool {
    let target = match entry {
        JournalEntry::ChildList { target, .. }
        | JournalEntry::Attributes { target, .. }
        | JournalEntry::CharacterData { target, .. } => *target,
        JournalEntry::Adopted { .. } => return false,
    };
    inclusive_ancestors(base, target)
        .any(|ancestor| observer.registered_on(ancestor).next().is_some())
}

// https://dom.spec.whatwg.org/#concept-tree-inclusive-ancestor
pub(super) fn inclusive_ancestors(
    base: layout::DocRef<'_>,
    node: NodeId,
) -> impl Iterator<Item = NodeId> {
    std::iter::successors(Some(node), move |current| {
        let parent = base.get_node(*current)?.parent?;
        Some(parent)
    })
}

#[derive(Clone)]
pub(crate) struct AttrState {
    pub scope: NodeId,
    pub document: NodeId,
    pub owner: Option<NodeId>,
    pub value: String,
    pub namespace: String,
    pub prefix: Option<String>,
    pub local: String,
    pub qualified: String,
}

// https://dom.spec.whatwg.org/#concept-element-attributes-append
#[derive(Default)]
pub(crate) struct AttributeRegistry {
    entries: HashMap<u64, AttrEntry>,
    attached: HashMap<(NodeId, String, String), u64>,
    next_id: u64,
}

struct AttrEntry {
    state: AttrState,
    wrapper: Option<Persistent<Value<'static>>>,
    listeners: Vec<Rc<Listener>>,
}

pub(crate) enum AttrAttachError {
    Stale,
    InUse,
    NotAnElement,
}

impl AttributeRegistry {
    pub(crate) fn create(&mut self, state: AttrState) -> Option<u64> {
        let id = self.next_id.checked_add(1)?;
        self.next_id = id;
        if let Some(owner) = state.owner {
            self.attached
                .insert((owner, state.namespace.clone(), state.local.clone()), id);
        }
        self.entries.insert(
            id,
            AttrEntry {
                state,
                wrapper: None,
                listeners: Vec::new(),
            },
        );
        Some(id)
    }

    pub(crate) fn state(&self, id: u64) -> Option<&AttrState> {
        self.entries.get(&id).map(|entry| &entry.state)
    }

    pub(crate) fn state_mut(&mut self, id: u64) -> Option<&mut AttrState> {
        self.entries.get_mut(&id).map(|entry| &mut entry.state)
    }

    pub(crate) fn wrapper(&self, id: u64) -> Option<Persistent<Value<'static>>> {
        self.entries
            .get(&id)
            .and_then(|entry| entry.wrapper.clone())
    }

    pub(crate) fn intern_wrapper(&mut self, id: u64, value: Persistent<Value<'static>>) {
        if let Some(entry) = self.entries.get_mut(&id) {
            entry.wrapper = Some(value);
        }
    }

    pub(crate) fn attached(&self, element: NodeId, namespace: &str, local: &str) -> Option<u64> {
        self.attached
            .get(&(element, namespace.to_owned(), local.to_owned()))
            .copied()
    }

    // https://dom.spec.whatwg.org/#concept-node-adopt
    pub(crate) fn adopt(&mut self, base: layout::DocRef<'_>, element: NodeId) {
        if self.attached.is_empty() {
            return;
        }
        let Some(data) = base
            .get_node(element)
            .and_then(|node| node.data.downcast_element())
        else {
            return;
        };
        let document = base.root_node().id;
        for attribute in data.attrs() {
            if let Some(id) = self.attached(element, &attribute.name.ns, &attribute.name.local)
                && let Some(state) = self.state_mut(id)
            {
                state.document = document;
            }
        }
    }

    pub(crate) fn detach(&mut self, element: NodeId, namespace: &str, local: &str) {
        if let Some(id) = self
            .attached
            .remove(&(element, namespace.to_owned(), local.to_owned()))
            && let Some(state) = self.state_mut(id)
        {
            state.owner = None;
        }
    }

    pub(crate) fn touch(&mut self, element: NodeId, namespace: &str, local: &str, value: String) {
        if let Some(id) = self.attached(element, namespace, local)
            && let Some(state) = self.state_mut(id)
        {
            state.value = value;
        }
    }

    // https://dom.spec.whatwg.org/#concept-element-attributes-set
    pub(crate) fn attach(
        &mut self,
        id: u64,
        base: &mut layout::DocMut<'_>,
        element: NodeId,
        value: String,
    ) -> Result<Option<u64>, AttrAttachError> {
        let entry = self.entries.get_mut(&id).ok_or(AttrAttachError::Stale)?;
        let state = &mut entry.state;
        if state.owner.is_some_and(|owner| owner != element) {
            return Err(AttrAttachError::InUse);
        }
        let key = (element, state.namespace.clone(), state.local.clone());
        let previous = self.attached.get(&key).copied();
        if previous == Some(id) {
            return Ok(previous);
        }
        let Some(node) = base.get_node(element) else {
            return Err(AttrAttachError::Stale);
        };
        if node.data.downcast_element().is_none() {
            return Err(AttrAttachError::NotAnElement);
        }
        let name = markup5ever::QualName::new(
            state.prefix.clone().map(markup5ever::Prefix::from),
            markup5ever::Namespace::from(state.namespace.clone()),
            markup5ever::LocalName::from(state.local.clone()),
        );
        base.mutate().set_attribute(element, name, &value);
        state.owner = Some(element);
        state.document = base.root_node().id;
        state.value = value;
        if let Some(previous) = previous
            && let Some(state) = self.state_mut(previous)
        {
            state.owner = None;
        }
        self.attached.insert(key, id);
        Ok(previous)
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    fn trace(&self, tracer: Tracer<'_, '_>, owned: impl Fn(NodeId) -> bool) {
        for entry in self.entries.values() {
            if owned(entry.state.document) {
                entry.wrapper.trace(tracer);
                trace_listeners(tracer, &entry.listeners);
            }
        }
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    fn take_script_values(&mut self, owned: impl Fn(NodeId) -> bool, values: &mut ScriptValues) {
        for entry in self.entries.values_mut() {
            if owned(entry.state.document) {
                values.push(Box::new(entry.wrapper.take()));
                values.push(Box::new(std::mem::take(&mut entry.listeners)));
            }
        }
    }

    fn forget_document(&mut self, keep: impl Fn(NodeId) -> bool) {
        self.entries.retain(|_, entry| keep(entry.state.document));
        self.attached.retain(|(element, _, _), _| keep(*element));
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.attached.clear();
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub(crate) fn collect_roots(&self, out: &mut Vec<NodeId>) {
        for entry in self.entries.values() {
            out.push(entry.state.document);
            if let Some(owner) = entry.state.owner {
                out.push(owner);
            }
        }
    }
}

pub(crate) fn is_focusable_in(base: layout::DocRef<'_>, node: NodeId) -> bool {
    crate::js::bindings::focus::is_focusable_in(base, node)
}

impl crate::js::JsRealm {
    // https://html.spec.whatwg.org/multipage/interaction.html#focusing-steps
    pub(crate) fn focus_node(&self, node: NodeId) -> Result<(), crate::js::JsError> {
        self.context
            .with(|ctx| crate::js::bindings::focus::focus_node(&ctx, node))
            .map_err(crate::js::JsError::from)
    }
}
