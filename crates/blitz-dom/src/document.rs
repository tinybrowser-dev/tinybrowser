use crate::Dirtiness;
use crate::NodeTree;
use crate::StyleTable;
use crate::layout::construct::ConstructionTask;
use crate::layout::damage::ALL_DAMAGE;
use crate::mutator::ViewportMut;
use crate::net::{
    PendingImport, PendingResourceKind, Resource, ResourceLoadResponse, ResourceRequest,
    StylesheetLoader,
};
use crate::node::{
    CustomElementRegistry, ImageData, NodeFlags, RasterImageData, SpecialElementData, Status,
    TextBrush,
};
use crate::scrolling::{ScrollAnimations, ScrollTarget};
use crate::stylo::{DeviceChanges, make_device, make_media_data};
use crate::stylo::{StyleView, UserAgentStylesheet, init_stylo_prefs};
use crate::traversal::TreeTraverser;
use crate::url::DocumentUrl;
use crate::util::ImageType;
use crate::{
    DocumentConfig, DocumentMutator, DummyHtmlParserProvider, ElementData, FormControlState,
    HtmlParserProvider, Node, NodeData, StyleThreading, TextNodeData, nsname,
};
use bitflags::bitflags;
use blitz_traits::HitResult;
use blitz_traits::net::{AbortSignal, Bytes, Request, ResponseInfo};
use blitz_traits::node_id::NodeId;
use blitz_traits::shell::Viewport;
use blitz_traits::time::Timestamp;
use linebender_resource_handle::Blob;
use markup5ever::{LocalName, local_name};
use parley::FontContext;
use parley_web::{InlineBuilderScratch, TextEditorDriver};
use selectors::matching::{ElementSelectorFlags, QuirksMode};
use smallvec::SmallVec;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use style::Atom;
use style::animation::{AnimationSetKey, DocumentAnimationSet};
use style::attr::{AttrIdentifier, AttrValue};
use style::computed_value_flags::ComputedValueFlags;
use style::invalidation::element::restyle_hints::RestyleHint;
use style::media_queries::MediaType;
use style::properties::style_structs::Font;
use style::properties::{
    ComputedValues, PropertyDeclarationBlock, PropertyId, parse_style_attribute,
};
use style::selector_parser::{ServoElementSnapshot, SnapshotFlags};
use style::servo_arc::Arc as ServoArc;
use style::values::GenericAtomIdent;
use style::{
    device::Device,
    media_queries::MediaList,
    selector_parser::SnapshotMap,
    shared_lock::{Locked, SharedRwLock, StylesheetGuards},
    stylesheets::{
        AllowImportRules, CssRule, CssRuleType, DocumentStyleSheet, FontFaceRule, Origin,
        Stylesheet, StylesheetInDocument,
    },
    stylist::Stylist,
};
use style_dom::ElementState;
use url::Url;

/// How focus was moved to an element. Determines whether the element
/// matches `:focus-visible` (keyboard and script focus show a focus ring;
/// pointer focus only does so for keyboard-input elements).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusSource {
    Keyboard,
    Pointer,
    Script,
}

pub struct BaseDocument {
    id: usize,
    pub(crate) url: DocumentUrl,
    pub(crate) viewport: Viewport,
    pub(crate) media_type: MediaType,
    pub(crate) scripting_enabled: bool,
    pub(crate) allow_declarative_shadow_roots: bool,
    pub(crate) custom_element_registry: CustomElementRegistry,
    pub(crate) pending_device_changes: DeviceChanges,
    pub(crate) flags: DocumentFlags,
    pub(crate) style_threading: StyleThreading,
    pub(crate) incremental_layout: bool,
    pub(crate) time_origin: Timestamp,
    pub(crate) frame_time: Timestamp,

    pub(crate) resource_loading_enabled: bool,
    pub(crate) next_resource_request_id: usize,
    pub(crate) pending_resource_requests: Vec<ResourceRequest>,
    pub(crate) in_flight_resources: HashMap<usize, PendingResourceKind>,
    pub(crate) pending_image_failures: Vec<(NodeId, u64)>,
    pub(crate) pending_image_settlements: Vec<ImageSettlement>,
    pub(crate) redraw_requested: bool,

    pub(crate) nodes: NodeTree,
    pub(crate) styles: StyleTable,
    pub(crate) layout: crate::LayoutTable,
    pub(crate) fragment_tree: crate::FragmentTree,
    pub(crate) root_node_id: NodeId,

    pub(crate) stylist: Stylist,
    pub(crate) animations: DocumentAnimationSet,
    pub(crate) guard: SharedRwLock,
    pub(crate) snapshots: SnapshotMap,

    pub(crate) font_ctx: Arc<Mutex<parley::FontContext>>,
    pub(crate) layout_ctx: parley::LayoutContext<TextBrush>,
    pub(crate) inline_scratch: InlineBuilderScratch,

    pub(crate) hover_node_id: Option<NodeId>,
    pub(crate) hover_chain: Vec<NodeId>,
    pub(crate) hover_refresh_pending: bool,
    pub(crate) hover_hit_node_id: Option<NodeId>,
    pub(crate) hover_override: Option<NodeId>,
    pub(crate) hover_node_is_text: bool,
    pub(crate) last_client_pointer_position: Option<taffy::Point<f32>>,
    pub(crate) window_focused: bool,
    pub(crate) focus_node_id: Option<NodeId>,
    pub(crate) url_target: Option<NodeId>,
    pub(crate) active_node_id: Option<NodeId>,
    pub(crate) active_chain: Vec<NodeId>,
    pub(crate) scroll_animations: ScrollAnimations,
    pub(crate) pending_scrolls: Vec<crate::scrolling::ScrollEventTarget>,
    pub(crate) pending_scrollends: Vec<crate::scrolling::ScrollEventTarget>,
    pub(crate) active_scroll_nodes: Vec<ScrollTarget>,
    pub(crate) pending_animation_events: Vec<crate::animation_events::PendingAnimationEvent>,
    pub(crate) pending_font_face_events: Vec<crate::font_face_events::PendingFontFaceEvent>,
    pub(crate) font_face_states:
        HashMap<crate::font_face_events::FontFaceId, crate::font_face_events::FontFaceRuleStatus>,
    pub(crate) font_face_rules:
        HashMap<crate::font_face_events::FontFaceId, crate::font_face_events::FontFaceRuleRecord>,
    pub(crate) next_font_face_id: u64,
    pub(crate) font_faces: Vec<crate::net::FontFaceRecord>,
    pub(crate) font_invalidation_pending: bool,
    pub(crate) animation_time_ms: f64,
    pub(crate) highlights: Option<crate::Highlights>,

    pub(crate) has_active_animations: bool,
    pub(crate) has_canvas: bool,

    pub(crate) nodes_to_id: HashMap<String, SmallVec<[NodeId; 1]>>,
    pub(crate) nodes_to_stylesheet: BTreeMap<NodeId, DocumentStyleSheet>,
    pub(crate) shadow_nodes_to_stylesheet: BTreeMap<NodeId, (NodeId, DocumentStyleSheet)>,
    pub(crate) shadow_roots: Vec<NodeId>,
    pub(crate) adopted_stylesheets: Vec<DocumentStyleSheet>,
    pub(crate) stylesheet_generation: u64,
    pub(crate) cssom_sheets: HashMap<u64, crate::cssom::CssomSheetRecord>,
    pub(crate) node_cssom_sheet: HashMap<NodeId, u64>,
    pub(crate) imported_cssom_sheets: Vec<(ServoArc<Stylesheet>, u64)>,
    pub(crate) next_cssom_sheet: u64,
    pub(crate) controls_to_form: HashMap<NodeId, NodeId>,
    pub(crate) pi_stylesheet_requests: HashMap<NodeId, usize>,
    pub(crate) has_changes: bool,
    pub(crate) deferred_construction_nodes: Vec<ConstructionTask>,

    pub(crate) image_cache:
        HashMap<Url, HashMap<Option<blitz_traits::net::CorsSetting>, CachedImage>>,
    pub(crate) pending_images:
        HashMap<Url, HashMap<Option<blitz_traits::net::CorsSetting>, PendingImage>>,
    pub(crate) image_requests: HashMap<NodeId, ImageRequestState>,
    pub(crate) object_elements: HashMap<NodeId, Option<bool>>,
    pub(crate) image_request_generation: u64,
    pub(crate) pending_style_image_nodes: Vec<NodeId>,
    pub(crate) image_referrers: HashMap<String, url::Url>,
    pub(crate) pending_critical_resources: HashMap<usize, NodeId>,
    parse_errors: Vec<String>,

    pub html_parser_provider: Arc<dyn HtmlParserProvider>,
    pub(crate) abort_signal: Option<AbortSignal>,
    pub(crate) scratch: DocumentScratch,
}

/// An in-flight image fetch and the nodes waiting on it.
pub(crate) struct PendingImage {
    pub(crate) request_id: usize,
    pub(crate) waiters: Vec<(NodeId, ImageType)>,
}

/// Buffers reused across runs of document-wide passes to avoid reallocating
/// them. Recursive passes use them as stacks: each level pushes above the
/// length it found and truncates back to it before returning.
#[derive(Default)]
pub(crate) struct DocumentScratch {
    /// `(paint order, node)` pairs of the paint lists under construction in
    /// `build_paint_tree_impl`.
    pub(crate) keyed_children: Vec<((i32, i32), NodeId)>,
}

bitflags! {
    /// Document-wide work for the next [`resolve`](BaseDocument::resolve_frame).
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub(crate) struct DocumentFlags: u8 {
        /// Recompute the transform and scrollable overflow of every node, not
        /// only of the damaged ones. Both are kept in device pixels, so a scale
        /// change makes them stale throughout the tree.
        const RESOLVE_ALL_TRANSFORMS = 0b0000_0001;
    }
}

/// Whether a fetched stylesheet response is origin-clean.
///
/// Same tuple origin as the document is clean. A cross-origin response is
/// not, because this fetch path does not record a CORS approval
/// (<https://drafts.csswg.org/cssom/#concept-css-style-sheet-origin-clean-flag>).
fn stylesheet_response_origin_clean(document: &url::Url, resolved: &str) -> bool {
    let Ok(resolved) = url::Url::parse(resolved) else {
        return false;
    };
    let document_origin = document.origin();
    let response_origin = resolved.origin();
    match (document_origin, response_origin) {
        (url::Origin::Tuple(..), url::Origin::Tuple(..)) => document.origin() == resolved.origin(),
        (url::Origin::Opaque(_), url::Origin::Opaque(_)) => document.scheme() == resolved.scheme(),
        _ => false,
    }
}

/// The key an image is cached and deduplicated under: the URL the request was
/// made with and the state of the element's `crossorigin` content attribute.
/// Two images on one URL with different CORS settings are different requests
/// (<https://html.spec.whatwg.org/multipage/urls-and-fetching.html#cors-settings-attributes>).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ImageKey {
    /// The URL the request was made with.
    pub url: Url,
    /// The state of the element's `crossorigin` content attribute.
    pub crossorigin: Option<blitz_traits::net::CorsSetting>,
}

/// The image request a node's pixels belong to.
#[derive(Clone, Debug)]
pub struct ImageRequestState {
    /// The request the node's pixels belong to, or `None` when the element's
    /// source named no absolute URL. A source that cannot be resolved starts
    /// no request, so there is no URL to key one by; the element is already
    /// broken and settles without pixels.
    pub key: Option<ImageKey>,
    /// The element's `referrerpolicy` state at request creation. It is parsed,
    /// so a write that changes only the spelling does not restart the request
    /// (<https://html.spec.whatwg.org/multipage/urls-and-fetching.html#referrer-policy-attribute>).
    pub referrer_policy: Option<blitz_traits::net::ReferrerPolicy>,
    /// Whether the request is waiting for pixels, and if not, what it settled
    /// as. This is the element's one request record: `currentSrc`, `complete`,
    /// `naturalWidth`, and `drawImage` read it instead of keeping copies
    /// (<https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data>).
    pub status: ImageRequestStatus,
    /// The response's final URL after redirects, once one arrived.
    pub final_url: Option<Url>,
    /// Whether the settled pixels are origin-clean for canvas
    /// (<https://html.spec.whatwg.org/multipage/canvas.html#the-image-argument>).
    pub origin_clean: bool,
    /// Which update-the-image-data run wrote this record. A failure that is
    /// queued for a later turn carries its generation, so it cannot mark a
    /// newer request broken
    /// (<https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data>).
    pub generation: u64,
    /// The request is held back because the element's `loading="lazy"` source
    /// is outside the viewport margin. The element keeps the request identity
    /// (and stays incomplete) until a later resolve brings it near the
    /// viewport (<https://html.spec.whatwg.org/multipage/images.html#lazy-loading>).
    pub deferred: bool,
}

/// Where an image request stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageRequestStatus {
    /// The request has not settled: the element cannot be drawn or read.
    Pending,
    /// The request finished and the element holds its decoded image.
    Loaded,
    /// The request finished without usable pixels.
    Failed,
}

/// One decoded image in the document's cache, with the taint its response
/// settled with, so a node answered from the cache keeps the taint its own
/// request would have carried
/// (<https://html.spec.whatwg.org/multipage/canvas.html#the-image-argument>).
#[derive(Clone)]
pub(crate) struct CachedImage {
    pub(crate) image: ImageData,
    pub(crate) origin_clean: bool,
    pub(crate) final_url: Option<Url>,
}

impl CachedImage {
    /// The cache entry a request settles with.
    pub(crate) fn new(image: ImageData, final_url: Option<Url>, origin_clean: bool) -> Self {
        Self {
            image,
            origin_clean,
            final_url,
        }
    }
}

/// One image request outcome for one node, reported to the embedder so it can
/// attach its load-delay token and queue the element's event without keeping a
/// copy of request state.
#[derive(Clone, Debug)]
pub struct ImageSettlement {
    pub node: NodeId,
    pub outcome: ImageOutcome,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageOutcome {
    /// The node's current request became this key and is waiting for pixels.
    /// A `loading="lazy"` image does not delay the load event, not even once
    /// it is near the viewport
    /// (<https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data>).
    Started { delays_load_event: bool },
    /// The request finished and the node holds its decoded image.
    Loaded,
    /// The request finished without usable pixels.
    Failed,
    /// The request was aborted and no event fires for it: the element has
    /// neither a `src` nor a source set left, or its new request is lazy and
    /// has not started
    /// (<https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data>).
    Aborted,
}

impl BaseDocument {
    /// The image request `node`'s pixels belong to.
    #[must_use]
    pub fn image_request(&self, node: NodeId) -> Option<&ImageRequestState> {
        self.image_requests.get(&node)
    }

    /// Restarts `node`'s image request. A `picture` move changes the source
    /// set without an attribute write, which HTML counts as a relevant
    /// mutation
    /// (<https://html.spec.whatwg.org/multipage/images.html#relevant-mutations>).
    pub fn restart_image(&mut self, node: NodeId) {
        self.mutate()
            .load_image(node, crate::mutator::ImageMutation::Src);
    }

    /// Takes the nodes waiting on one image request, dropping the empty maps
    /// behind it.
    pub(crate) fn take_pending(
        &mut self,
        key: &ImageKey,
        request_id: usize,
    ) -> Vec<(NodeId, ImageType)> {
        let Some(by_crossorigin) = self.pending_images.get_mut(&key.url) else {
            return Vec::new();
        };
        let matches = by_crossorigin
            .get(&key.crossorigin)
            .is_some_and(|pending| pending.request_id == request_id);
        if !matches {
            return Vec::new();
        }
        let waiters = by_crossorigin
            .remove(&key.crossorigin)
            .map(|pending| pending.waiters)
            .unwrap_or_default();
        if by_crossorigin.is_empty() {
            self.pending_images.remove(&key.url);
        }
        waiters
    }

    pub(crate) fn notify_image_settled(&mut self, node: NodeId, outcome: ImageOutcome) {
        self.pending_image_settlements
            .push(ImageSettlement { node, outcome });
    }

    pub fn take_image_settlements(&mut self) -> Vec<ImageSettlement> {
        std::mem::take(&mut self.pending_image_settlements)
    }

    pub fn take_resource_requests(&mut self) -> Vec<ResourceRequest> {
        std::mem::take(&mut self.pending_resource_requests)
    }

    #[must_use]
    pub fn has_pending_resource_requests(&self) -> bool {
        !self.pending_resource_requests.is_empty()
    }

    pub fn take_redraw_requested(&mut self) -> bool {
        std::mem::take(&mut self.redraw_requested)
    }

    pub(crate) fn enqueue_resource_request(
        &mut self,
        request: Request,
        kind: PendingResourceKind,
    ) -> usize {
        let id = self.next_resource_request_id;
        self.next_resource_request_id = self.next_resource_request_id.wrapping_add(1).max(1);
        self.in_flight_resources.insert(id, kind);
        self.pending_resource_requests
            .push(ResourceRequest { id, request });
        id
    }

    pub(crate) fn enqueue_import_requests(&mut self, imports: Vec<PendingImport>) {
        for import in imports {
            let request = crate::net::stylesheet_request(
                crate::net::stamped_request(import.url.clone(), self.abort_signal.as_ref())
                    .kind(blitz_traits::net::RequestKind::Stylesheet)
                    .style_sheet(import.sheet_url),
            );
            self.enqueue_resource_request(
                request,
                PendingResourceKind::NestedStylesheet {
                    request_url: import.url,
                    media: import.media,
                    import_rule: import.import_rule,
                    import_depth: import.import_depth,
                },
            );
        }
    }

    /// Delivers response bytes for an in-flight resource request emitted via
    /// [`Self::take_resource_requests`].
    pub fn deliver_resource(
        &mut self,
        request_id: usize,
        resolved_url: String,
        bytes: Bytes,
        info: ResponseInfo,
    ) {
        let Some(kind) = self.in_flight_resources.remove(&request_id) else {
            return;
        };
        self.request_redraw();
        let response = match kind {
            PendingResourceKind::Stylesheet {
                node_id,
                request_url,
            } => {
                let media = ServoArc::new(self.guard.wrap(MediaList::empty()));
                let (sheet, imports) =
                    crate::net::parse_stylesheet_bytes(&bytes, &request_url, media, &self.guard, 0);
                self.enqueue_import_requests(imports);
                ResourceLoadResponse {
                    request_id,
                    node_id: Some(node_id),
                    request_url: request_url.to_string(),
                    resolved_url: Some(resolved_url),
                    image_key: None,
                    object_generation: None,
                    origin_clean: false,
                    font_face: None,
                    result: Ok(Resource::Css(DocumentStyleSheet(ServoArc::new(sheet)))),
                }
            }
            PendingResourceKind::NestedStylesheet {
                request_url,
                media,
                import_rule,
                import_depth,
            } => {
                let (sheet, imports) = crate::net::parse_stylesheet_bytes(
                    &bytes,
                    &request_url,
                    media,
                    &self.guard,
                    import_depth,
                );
                self.enqueue_import_requests(imports);
                ResourceLoadResponse {
                    request_id,
                    node_id: None,
                    request_url: request_url.to_string(),
                    resolved_url: Some(resolved_url),
                    image_key: None,
                    object_generation: None,
                    origin_clean: false,
                    font_face: None,
                    result: Ok(Resource::ImportedCss(import_rule, ServoArc::new(sheet))),
                }
            }
            PendingResourceKind::FontFace {
                node_id,
                request_url,
                key,
                format,
                overrides,
            } => ResourceLoadResponse {
                request_id,
                node_id,
                request_url: request_url.to_string(),
                resolved_url: Some(resolved_url),
                image_key: None,
                object_generation: None,
                origin_clean: false,
                font_face: Some(key),
                result: crate::net::parse_font_bytes(format, overrides, bytes),
            },
            PendingResourceKind::Image {
                request_url,
                kind,
                key,
            } => ResourceLoadResponse {
                request_id,
                node_id: None,
                request_url: request_url.to_string(),
                resolved_url: Some(resolved_url),
                image_key: Some(key),
                object_generation: None,
                origin_clean: info.origin_clean,
                font_face: None,
                result: crate::net::parse_image_bytes(kind, &self.font_ctx, bytes),
            },
            PendingResourceKind::ObjectImage {
                node_id,
                request_url,
                generation,
            } => ResourceLoadResponse {
                request_id,
                node_id: Some(node_id),
                request_url: request_url.to_string(),
                resolved_url: Some(resolved_url),
                image_key: None,
                object_generation: Some(generation),
                origin_clean: info.origin_clean,
                font_face: None,
                result: crate::net::parse_image_bytes(ImageType::Image, &self.font_ctx, bytes),
            },
        };
        self.load_resource(response);
    }

    /// Reports fetch failure for an in-flight resource request emitted via
    /// [`Self::take_resource_requests`].
    pub fn fail_resource(&mut self, request_id: usize, url: String, error: String) {
        let Some(kind) = self.in_flight_resources.remove(&request_id) else {
            return;
        };
        self.request_redraw();
        let response = match kind {
            PendingResourceKind::Stylesheet {
                node_id,
                request_url,
            } => ResourceLoadResponse {
                request_id,
                node_id: Some(node_id),
                request_url: request_url.to_string(),
                resolved_url: Some(url),
                image_key: None,
                object_generation: None,
                origin_clean: false,
                font_face: None,
                result: Err(error),
            },
            PendingResourceKind::NestedStylesheet { request_url, .. } => ResourceLoadResponse {
                request_id,
                node_id: None,
                request_url: request_url.to_string(),
                resolved_url: Some(url),
                image_key: None,
                object_generation: None,
                origin_clean: false,
                font_face: None,
                result: Err(error),
            },
            PendingResourceKind::FontFace {
                node_id,
                request_url,
                key,
                ..
            } => ResourceLoadResponse {
                request_id,
                node_id,
                request_url: request_url.to_string(),
                resolved_url: Some(url),
                image_key: None,
                object_generation: None,
                origin_clean: false,
                font_face: Some(key),
                result: Err(error),
            },
            PendingResourceKind::Image {
                request_url, key, ..
            } => ResourceLoadResponse {
                request_id,
                node_id: None,
                request_url: request_url.to_string(),
                resolved_url: Some(url),
                image_key: Some(key),
                object_generation: None,
                origin_clean: false,
                font_face: None,
                result: Err(error),
            },
            PendingResourceKind::ObjectImage {
                node_id,
                request_url,
                generation,
            } => ResourceLoadResponse {
                request_id,
                node_id: Some(node_id),
                request_url: request_url.to_string(),
                resolved_url: Some(url),
                image_key: None,
                object_generation: Some(generation),
                origin_clean: false,
                font_face: None,
                result: Err(error),
            },
        };
        self.load_resource(response);
    }

    /// Whether a `loading="lazy"` image at `node` is close enough to the
    /// viewport to start its fetch. The user agent picks the distance; one
    /// viewport of margin keeps the next screenful ready without fetching a
    /// whole long document up front
    /// (<https://html.spec.whatwg.org/multipage/images.html#lazy-loading>).
    pub(crate) fn lazy_image_in_viewport(&self, node_id: NodeId) -> bool {
        let Some(node) = self.nodes.get(node_id) else {
            return false;
        };
        if matches!(node.taffy_display(&self.styles), taffy::Display::None) {
            return false;
        }
        let position = node.absolute_position(&self.nodes, &self.layout, 0.0, 0.0);
        let size = self.layout.final_layout(node_id).size;
        let rect = self.transformed_below(
            node_id,
            None,
            kurbo::Rect::from_origin_size(
                (f64::from(position.x), f64::from(position.y)),
                (f64::from(size.width), f64::from(size.height)),
            ),
        );
        let viewport = self.viewport();
        let (logical_width, logical_height) = viewport.logical_size();
        let viewport_width = f64::from(logical_width);
        let viewport_height = f64::from(logical_height);
        let scroll = self.viewport_scroll();
        let margin = viewport_height;
        rect.x1 >= scroll.x - margin
            && rect.x0 <= scroll.x + viewport_width + margin
            && rect.y1 >= scroll.y - margin
            && rect.y0 <= scroll.y + viewport_height + margin
    }
}

impl BaseDocument {
    /// The document's Parley font context, including fonts registered by
    /// `@font-face` rules. Canvas text must shape with the same database as
    /// page text so a canvas `font-family` sees the same faces.
    pub fn font_context(&self) -> Arc<Mutex<parley::FontContext>> {
        self.font_ctx.clone()
    }

    pub(crate) fn request_redraw(&mut self) {
        self.has_changes = true;
        self.redraw_requested = true;
    }

    /// Create a new (empty) [`BaseDocument`] with the specified configuration
    pub fn new(config: DocumentConfig) -> Self {
        init_stylo_prefs();

        static ID_GENERATOR: AtomicUsize = AtomicUsize::new(1);

        let id = ID_GENERATOR.fetch_add(1, Ordering::SeqCst);

        let font_ctx = config
            .font_ctx
            .map(|mut font_ctx| {
                font_ctx.source_cache.make_shared();
                // font_ctx.collection.make_shared();
                font_ctx
            })
            .unwrap_or_else(|| {
                use parley::fontique::{Collection, CollectionOptions, SourceCache};
                let mut font_ctx = FontContext {
                    source_cache: SourceCache::new_shared(),
                    collection: Collection::new(CollectionOptions {
                        shared: false,
                        system_fonts: cfg!(all(
                            feature = "system-fonts",
                            not(target_arch = "wasm32")
                        )),
                    }),
                };
                font_ctx
                    .collection
                    .register_fonts(Blob::new(Arc::new(crate::BULLET_FONT) as _), None);
                font_ctx
            });
        let font_ctx = Arc::new(Mutex::new(font_ctx));

        let viewport = config.viewport.unwrap_or_default();
        let media_type = config.media_type.unwrap_or_else(MediaType::screen);
        let device = make_device(&viewport, media_type.clone(), font_ctx.clone());
        let quirks_mode = config.quirks_mode.unwrap_or(QuirksMode::NoQuirks);
        let quirks_locked = config.quirks_mode.is_some();
        let stylist = Stylist::new(device, quirks_mode);
        let snapshots = SnapshotMap::new();
        let mut nodes = NodeTree::new();
        nodes.set_quirks_mode(quirks_mode);
        if quirks_locked {
            nodes.lock_quirks_mode();
        }
        let guard = SharedRwLock::new();
        let nodes_to_id = HashMap::new();

        let base_url = config
            .base_url
            .and_then(|url| DocumentUrl::from_str(&url).ok())
            .unwrap_or_default();
        nodes.set_base_url(base_url.shared());

        let html_parser_provider = config
            .html_parser_provider
            .unwrap_or_else(|| Arc::new(DummyHtmlParserProvider));

        let mut doc = Self {
            id,
            resource_loading_enabled: config.resource_loading_enabled,
            next_resource_request_id: 1,
            pending_resource_requests: Vec::new(),
            in_flight_resources: HashMap::new(),
            pending_image_failures: Vec::new(),
            pending_image_settlements: Vec::new(),
            redraw_requested: false,

            guard,
            nodes,
            styles: StyleTable::new(),
            layout: crate::LayoutTable::new(),
            fragment_tree: crate::FragmentTree::empty(),
            root_node_id: NodeId::default(),
            stylist,
            animations: DocumentAnimationSet::default(),
            snapshots,
            nodes_to_id,
            viewport,
            media_type,
            scripting_enabled: config.scripting_enabled,
            allow_declarative_shadow_roots: config.allow_declarative_shadow_roots,
            custom_element_registry: CustomElementRegistry::Global,
            pending_device_changes: DeviceChanges::empty(),
            flags: DocumentFlags::empty(),
            style_threading: config.style_threading,
            incremental_layout: config.incremental.unwrap_or(true),
            time_origin: config.time_origin,
            frame_time: config.time_origin,
            url: base_url,
            nodes_to_stylesheet: BTreeMap::new(),
            shadow_nodes_to_stylesheet: BTreeMap::new(),
            shadow_roots: Vec::new(),
            adopted_stylesheets: Vec::new(),
            stylesheet_generation: 0,
            cssom_sheets: HashMap::new(),
            node_cssom_sheet: HashMap::new(),
            imported_cssom_sheets: Vec::new(),
            next_cssom_sheet: 1,
            font_ctx,
            layout_ctx: parley::LayoutContext::new(),
            inline_scratch: InlineBuilderScratch::default(),

            hover_node_id: None,
            hover_chain: Vec::new(),
            hover_refresh_pending: false,
            hover_hit_node_id: None,
            hover_override: None,
            hover_node_is_text: false,
            last_client_pointer_position: None,
            window_focused: true,
            focus_node_id: None,
            url_target: None,
            active_node_id: None,
            active_chain: Vec::new(),
            has_active_animations: false,
            has_canvas: false,

            has_changes: false,
            deferred_construction_nodes: Vec::new(),
            image_cache: HashMap::new(),
            pending_images: HashMap::new(),
            image_requests: HashMap::new(),
            object_elements: HashMap::new(),
            image_request_generation: 0,
            pending_style_image_nodes: Vec::new(),
            image_referrers: HashMap::new(),
            pending_critical_resources: HashMap::new(),
            parse_errors: Vec::new(),
            controls_to_form: HashMap::new(),
            pi_stylesheet_requests: HashMap::new(),
            html_parser_provider,
            abort_signal: config.abort_signal,
            scroll_animations: ScrollAnimations::default(),
            pending_scrolls: Vec::new(),
            pending_scrollends: Vec::new(),
            active_scroll_nodes: Vec::new(),
            pending_animation_events: Vec::new(),
            pending_font_face_events: Vec::new(),
            font_face_states: HashMap::new(),
            font_face_rules: HashMap::new(),
            next_font_face_id: 1,
            font_faces: Vec::new(),
            font_invalidation_pending: false,
            animation_time_ms: 0.0,
            highlights: None,
            scratch: DocumentScratch::default(),
        };

        // Initialise document with root Document node
        doc.root_node_id = doc.create_node(NodeData::Document(Box::default()));
        doc.root_node_mut().flags.insert(NodeFlags::IS_IN_DOCUMENT);

        for sheet in config.ua_stylesheets {
            doc.add_user_agent_stylesheet(sheet);
        }

        // Stylo data on the root node container is needed to render the node
        doc.init_root_style();

        doc
    }

    fn init_root_style(&mut self) {
        let initial =
            ComputedValues::initial_values_with_font_override(Font::initial_values()).to_arc();
        self.styles
            .ensure_root_initial_style(self.root_node_id, initial);
    }

    pub fn styles(&self) -> &StyleTable {
        &self.styles
    }

    pub fn styles_mut(&mut self) -> &mut StyleTable {
        &mut self.styles
    }

    pub fn layout(&self) -> &crate::LayoutTable {
        &self.layout
    }

    pub fn layout_mut(&mut self) -> &mut crate::LayoutTable {
        &mut self.layout
    }

    pub fn fragment_tree(&self) -> &crate::FragmentTree {
        &self.fragment_tree
    }

    pub(crate) fn rebuild_fragment_tree(&mut self) {
        let root_element_id = self.try_root_element().map(|root| root.id);
        self.fragment_tree = crate::FragmentTree::build(
            &self.nodes,
            &self.styles,
            &self.layout,
            root_element_id,
            self.viewport.scale_f64(),
            self.viewport_scroll(),
        );
    }

    pub fn primary_styles(&self, id: NodeId) -> Option<crate::node::StyleDataRef<'_>> {
        self.styles.primary_styles(id)
    }

    pub fn computed_styles(&self, id: NodeId) -> Option<crate::node::ComputedStyleRef<'_>> {
        self.styles.computed_styles(id)
    }

    pub fn before(&self, id: NodeId) -> Option<NodeId> {
        self.styles.before(id)
    }

    pub fn after(&self, id: NodeId) -> Option<NodeId> {
        self.styles.after(id)
    }

    pub fn mark_ancestors_dirty(&self, id: NodeId) {
        self.styles.mark_ancestors_dirty(&self.nodes, id);
    }

    pub fn mark_damaged(&self, id: NodeId) {
        self.styles.mark_damaged(&self.nodes, id);
    }

    pub fn set_restyle_hint(&mut self, id: NodeId, hint: RestyleHint) {
        self.styles.set_restyle_hint(&self.nodes, id, hint);
    }

    pub fn insert_damage(&mut self, id: NodeId, damage: style::selector_parser::RestyleDamage) {
        self.styles.insert_damage(&self.nodes, id, damage);
    }

    pub fn clear_image_data(&mut self, id: NodeId) {
        let had_image = self
            .nodes
            .get_mut(id)
            .and_then(Node::element_data_mut)
            .is_some_and(|el| {
                if matches!(el.special_data, SpecialElementData::Image(_)) {
                    el.special_data = SpecialElementData::None;
                    true
                } else {
                    false
                }
            });
        if had_image {
            self.layout.clear_layout_cache(id);
            self.insert_damage(id, ALL_DAMAGE);
        }
    }

    pub fn set_html_parser_provider(&mut self, html_parser_provider: Arc<dyn HtmlParserProvider>) {
        self.html_parser_provider = html_parser_provider;
    }

    /// Set base url for resolving linked resources (stylesheets, images, fonts, etc)
    pub fn set_base_url(&mut self, url: &str) {
        let parsed = DocumentUrl::from(Url::parse(url).unwrap());
        self.nodes.set_base_url(parsed.shared());
        self.url = parsed;
    }

    /// The base url used for resolving linked resources (stylesheets, images, fonts, etc)
    pub fn base_url(&self) -> &Url {
        &self.url
    }

    pub fn guard(&self) -> &SharedRwLock {
        &self.guard
    }

    /// Read-only access to the document's Stylo [`Stylist`].
    ///
    /// This does not flush pending changes. Call [`Self::resolve_frame`] before
    /// reading cascade data that needs to reflect stylesheet changes.
    ///
    /// ```
    /// use blitz_dom::{BaseDocument, DocumentConfig};
    /// use style::stylesheets::{CssRule, Origin, StylesheetInDocument};
    ///
    /// let mut doc = BaseDocument::new(DocumentConfig::default());
    /// let sheet = doc.make_stylesheet(
    ///     "@font-face { font-family: Example; src: local(Example); }
    ///      @media not all { @font-face { font-family: Hidden; src: local(Hidden); } }",
    ///     Origin::Author,
    /// );
    /// let stylist = doc.stylist();
    /// let custom_media = stylist.cascade_data().borrow_for_origin(Origin::Author).custom_media_map();
    /// let guard = doc.guard().read();
    /// let font_faces = sheet.contents(&guard)
    ///     .effective_rules(stylist.device(), custom_media, &guard)
    ///     .filter(|rule| matches!(rule, CssRule::FontFace(_)));
    /// assert_eq!(font_faces.count(), 1);
    /// ```
    pub fn stylist(&self) -> &Stylist {
        &self.stylist
    }

    pub fn tree(&self) -> &NodeTree {
        &self.nodes
    }

    pub fn id(&self) -> usize {
        self.id
    }

    /// Wrapper around [`crate::net::stamped_request`]. Use the free function
    /// when `&self` would conflict with a held `&mut` borrow on a field.
    pub(crate) fn build_request(&self, url: url::Url) -> Request {
        crate::net::stamped_request(url, self.abort_signal.as_ref())
    }

    /// Remove `node_id` from all in-flight `ImageType::Image` waiter lists without
    /// dropping the `pending_images` entry itself (preserving in-flight coalescing).
    pub(crate) fn remove_pending_image_waiter(&mut self, node_id: NodeId) {
        let target = (node_id, ImageType::Image);
        for by_crossorigin in self.pending_images.values_mut() {
            for pending in by_crossorigin.values_mut() {
                pending.waiters.retain(|entry| *entry != target);
            }
        }
    }

    pub fn favicon_url(&self) -> Option<String> {
        self.tree().iter().find_map(|(_, node)| {
            let data = &node.data;
            if !data.is_element_with_tag_name(&local_name!("link")) {
                return None;
            }
            let rel = data.attr(local_name!("rel"))?;
            if !rel
                .split_ascii_whitespace()
                .any(|v| v.eq_ignore_ascii_case("icon"))
            {
                return None;
            }
            data.attr(local_name!("href")).map(|s| s.to_string())
        })
    }

    pub fn get_node(&self, node_id: NodeId) -> Option<&Node> {
        self.nodes.get(node_id)
    }

    pub fn get_node_mut(&mut self, node_id: NodeId) -> Option<&mut Node> {
        self.nodes.get_mut(node_id)
    }

    pub fn has_focus(&self) -> bool {
        self.window_focused
    }

    pub fn get_focussed_node_id(&self) -> Option<NodeId> {
        self.focus_node_id
    }

    pub fn mutate<'doc>(&'doc mut self) -> DocumentMutator<'doc> {
        DocumentMutator::new(self)
    }

    pub fn label_bound_input_element(&self, label_node_id: NodeId) -> Option<&Node> {
        let label_element = self.nodes[label_node_id].element_data()?;
        if let Some(target_element_dom_id) = label_element.attr(local_name!("for")) {
            TreeTraverser::new(self)
                .filter_map(|id| {
                    let node = self.get_node(id)?;
                    let element_data = node.element_data()?;
                    if element_data.name.local != local_name!("input") {
                        return None;
                    }
                    let id = element_data.id.as_ref()?;
                    if *id == *target_element_dom_id {
                        Some(node)
                    } else {
                        None
                    }
                })
                .next()
        } else {
            TreeTraverser::new_with_root(self, label_node_id)
                .filter_map(|child_id| {
                    let node = self.get_node(child_id)?;
                    let element_data = node.element_data()?;
                    if element_data.name.local == local_name!("input") {
                        Some(node)
                    } else {
                        None
                    }
                })
                .next()
        }
    }

    pub fn toggle_checkbox(el: &mut ElementData) -> bool {
        let Some(is_checked) = el.checkbox_input_checked() else {
            return false;
        };
        let checked = !is_checked;
        // A user interaction sets the dirty checkedness flag, so a later
        // `checked` attribute write cannot undo the click
        // (<https://html.spec.whatwg.org/multipage/input.html#concept-input-checked-dirty>).
        el.store_checkedness(checked, Dirtiness::Set);

        checked
    }

    pub fn toggle_radio(&mut self, radio_set_name: String, target_radio_id: NodeId) {
        let radio_ids: Vec<NodeId> = self
            .nodes
            .iter()
            .filter_map(|(i, node)| {
                let el = node.data.downcast_element()?;
                (el.attr(local_name!("name")) == Some(&radio_set_name)
                    && el.checkbox_input_checked().is_some())
                .then_some(i)
            })
            .collect();

        for i in radio_ids {
            let checked = i == target_radio_id;
            // Only the radio the user actuated gets dirty; clearing its group
            // members is an algorithm step
            // (<https://html.spec.whatwg.org/multipage/input.html#concept-input-checked-dirty>).
            let dirtiness = if checked {
                Dirtiness::Set
            } else {
                Dirtiness::Keep
            };
            self.snapshot_node_and(i, ElementState::CHECKED, |node| {
                if let Some(el) = node.element_data_mut() {
                    el.store_checkedness(checked, dirtiness);
                }
            });
            self.mark_ancestors_dirty(i);
        }
    }

    /// Toggle the `open` attribute of a `<details>` element, expanding or
    /// collapsing it. This is the default action triggered when the element's
    /// first `<summary>` child is activated.
    pub fn toggle_details_open(&mut self, details_id: NodeId) {
        use crate::qual_name;

        let node = &self.nodes[details_id];
        if !node.data.is_element_with_tag_name(&local_name!("details")) {
            return;
        }
        let is_open = node.data.has_attr(local_name!("open"));

        // Note: HTML attributes are in the empty (null) namespace, so the
        // QualName must not use the html namespace here, else it won't match
        // an `open` attribute created by the HTML parser.
        let mut mutator = self.mutate();
        if is_open {
            mutator.clear_attribute(details_id, qual_name!("open"));
        } else {
            mutator.set_attribute(details_id, qual_name!("open"), "");
        }
        drop(mutator);

        self.request_redraw();
    }

    /// The quirks mode style matching and author stylesheets use.
    pub fn quirks_mode(&self) -> QuirksMode {
        self.nodes.quirks_mode()
    }

    /// The document's scripting flag.
    /// (<https://html.spec.whatwg.org/multipage/scripting.html#the-noscript-element>)
    pub fn scripting_enabled(&self) -> bool {
        self.scripting_enabled
    }

    /// Whether any node of this document hosts a shadow root.
    pub fn has_shadow_roots(&self) -> bool {
        !self.shadow_roots.is_empty()
    }

    /// Whether the HTML parser may attach declarative shadow roots.
    /// (<https://dom.spec.whatwg.org/#document-allow-declarative-shadow-roots>)
    pub fn allow_declarative_shadow_roots(&self) -> bool {
        self.allow_declarative_shadow_roots
    }

    /// Whether `node_id` is a shadow-including descendant of the contents of a
    /// `<template>`
    /// (<https://html.spec.whatwg.org/multipage/scripting.html#template-contents>).
    pub fn is_in_template_contents(&self, node_id: NodeId) -> bool {
        let mut current = self.get_node(node_id);
        while let Some(node) = current {
            let next = match &node.data {
                NodeData::Fragment { host } => return host.is_some(),
                NodeData::ShadowRoot { host, .. } => Some(*host),
                _ => node.parent,
            };
            current = next.and_then(|id| self.get_node(id));
        }
        false
    }

    /// The document's own custom element registry
    /// (<https://dom.spec.whatwg.org/#document-custom-element-registry>).
    pub fn custom_element_registry(&self) -> CustomElementRegistry {
        self.custom_element_registry
    }

    /// Give the document a custom element registry
    /// (<https://html.spec.whatwg.org/multipage/custom-elements.html#dom-customelementregistry-initialize>).
    pub fn set_custom_element_registry(&mut self, registry: CustomElementRegistry) {
        self.custom_element_registry = registry;
    }

    /// Look up a custom element registry
    /// (<https://html.spec.whatwg.org/multipage/custom-elements.html#look-up-a-custom-element-registry>).
    pub fn look_up_custom_element_registry(&self, node_id: NodeId) -> CustomElementRegistry {
        match self.get_node(node_id).map(|node| &node.data) {
            Some(NodeData::Element(element)) => element.custom_element_registry(),
            Some(NodeData::AnonymousBlock(anon)) => anon.element.custom_element_registry(),
            Some(NodeData::ShadowRoot { init, .. }) => init.custom_element_registry,
            Some(NodeData::Document(_)) => self.custom_element_registry,
            _ => CustomElementRegistry::Null,
        }
    }

    /// Applies a parser quirks mode unless the caller locked one in
    /// [`DocumentConfig`](crate::DocumentConfig).
    ///
    /// <https://html.spec.whatwg.org/multipage/parsing.html#the-initial-insertion-mode>
    pub fn set_quirks_mode(&mut self, mode: QuirksMode) {
        if self.nodes.quirks_locked() {
            return;
        }
        self.nodes.set_quirks_mode(mode);
        self.stylist.set_quirks_mode(mode);
    }

    pub fn set_style_property(&mut self, node_id: NodeId, name: &str, value: &str) {
        self.set_style_property_with_importance(node_id, name, value, false);
    }

    /// [`Self::set_style_property`] with an explicit `!important` flag, for
    /// `CSSStyleDeclaration.setProperty(name, value, "important")`
    /// (<https://drafts.csswg.org/cssom/#dom-cssstyledeclaration-setproperty>).
    pub fn set_style_property_with_importance(
        &mut self,
        node_id: NodeId,
        name: &str,
        value: &str,
        important: bool,
    ) {
        let quirks = self.quirks_mode();
        let node = &mut self.nodes[node_id];
        let did_change = node
            .element_data_mut()
            .unwrap()
            .set_style_property_with_importance(
                name,
                value,
                important,
                &self.guard,
                self.url.url_extra_data(),
                quirks,
            );
        if did_change {
            self.set_restyle_hint(node_id, RestyleHint::RESTYLE_STYLE_ATTRIBUTE);
            self.has_changes = true;
        }
    }

    pub fn remove_style_property(&mut self, node_id: NodeId, name: &str) {
        let quirks = self.quirks_mode();
        let node = &mut self.nodes[node_id];
        let did_change = node.element_data_mut().unwrap().remove_style_property(
            name,
            &self.guard,
            self.url.url_extra_data(),
            quirks,
        );
        if did_change {
            self.set_restyle_hint(node_id, RestyleHint::RESTYLE_STYLE_ATTRIBUTE);
            self.has_changes = true;
        }
    }

    /// The parsed `style` attribute of `node_id`, which backs the inline
    /// `CSSStyleDeclaration`. `None` when the element has no `style`
    /// attribute (<https://drafts.csswg.org/cssom/#css-declaration-blocks>).
    fn inline_style_block(
        &self,
        node_id: NodeId,
    ) -> Option<&ServoArc<Locked<PropertyDeclarationBlock>>> {
        self.get_node(node_id)?
            .element_data()?
            .style_attribute
            .as_ref()
    }

    /// The inline declaration block serialized per CSSOM, or `None` when the
    /// element has no `style` attribute
    /// (<https://drafts.csswg.org/cssom/#serialize-a-css-declaration-block>).
    pub fn inline_style_css_text(&self, node_id: NodeId) -> Option<String> {
        let block = self.inline_style_block(node_id)?;
        let guard = self.guard.read();
        let mut css = String::new();
        block.read_with(&guard).to_css(&mut css).ok()?;
        Some(css)
    }

    /// The declaration names of the inline block in specified order, which is
    /// what the indexed getter and `length` expose. The style engine already
    /// expands shorthands into their longhands here, matching CSSOM's
    /// `declarations` list
    /// (<https://drafts.csswg.org/cssom/#dom-cssstyledeclaration-length>).
    pub fn inline_style_property_names(&self, node_id: NodeId) -> Option<Vec<String>> {
        let block = self.inline_style_block(node_id)?;
        let guard = self.guard.read();
        Some(
            block
                .read_with(&guard)
                .declarations()
                .iter()
                .map(|declaration| declaration.id().name().into_owned())
                .collect(),
        )
    }

    /// The serialized value and `!important` flag of `property` in the inline
    /// block (`CSSStyleDeclaration.getPropertyValue()` and
    /// `getPropertyPriority()`). An unset or unknown property serializes to the
    /// empty string; the flag is reported for a shorthand only when every
    /// longhand agrees, which `property_priority` already decides
    /// (<https://drafts.csswg.org/cssom/#dom-cssstyledeclaration-getpropertyvalue>).
    pub fn inline_style_get_property(
        &self,
        node_id: NodeId,
        property: &str,
    ) -> Option<(String, bool)> {
        let block = self.inline_style_block(node_id)?;
        let guard = self.guard.read();
        let block = block.read_with(&guard);
        let Ok(property_id) = PropertyId::parse_enabled_for_all_content(property) else {
            return Some((String::new(), false));
        };
        let mut css = String::new();
        let _ = block.property_value_to_css(&property_id, &mut css);
        Some((css, block.property_priority(&property_id).important()))
    }

    /// Replace the inline declarations with those parsed from `css`
    /// (`CSSStyleDeclaration.cssText` setter). Parsing a declaration list
    /// never fails; declarations it cannot parse are dropped
    /// (<https://drafts.csswg.org/cssom/#dom-cssstyledeclaration-csstext>,
    /// <https://drafts.csswg.org/css-syntax/#parse-a-list-of-declarations>).
    pub fn set_inline_style_css_text(&mut self, node_id: NodeId, css: &str) {
        let quirks = self.quirks_mode();
        let url = self.url.url_extra_data();
        let node = &mut self.nodes[node_id];
        let Some(element) = node.element_data_mut() else {
            return;
        };
        element.style_attribute = Some(ServoArc::new(self.guard.wrap(parse_style_attribute(
            css,
            &url,
            None,
            quirks,
            CssRuleType::Style,
        ))));
        self.set_restyle_hint(node_id, RestyleHint::RESTYLE_STYLE_ATTRIBUTE);
        self.has_changes = true;
    }

    pub fn root_node(&self) -> &Node {
        &self.nodes[self.root_node_id]
    }

    pub fn root_node_mut(&mut self) -> &mut Node {
        &mut self.nodes[self.root_node_id]
    }

    /// Whether this tree is an HTML document, which decides attribute-name
    /// case sensitivity in selectors
    /// (<https://drafts.csswg.org/selectors-4/#attribute-case>).
    pub fn is_html_document(&self) -> bool {
        match &self.root_node().data {
            crate::node::NodeData::Document(document) => document.is_html_document,
            _ => true,
        }
    }

    /// Records that XML parsing built this tree, so attribute names in
    /// selectors match case-sensitively
    /// (<https://drafts.csswg.org/selectors-4/#attribute-case>).
    pub fn set_is_html_document(&mut self, is_html: bool) {
        if let crate::node::NodeData::Document(document) = &mut self.root_node_mut().data {
            document.is_html_document = is_html;
        }
    }

    /// Stores the container `<frame>`/`<iframe>` element's `marginwidth` and
    /// `marginheight` attributes as document-level presentational hints for
    /// `<body>` without mutating the DOM tree
    /// (<https://html.spec.whatwg.org/multipage/rendering.html#the-page>).
    pub fn set_frame_margins(&mut self, width: Option<&str>, height: Option<&str>) {
        let parse = |raw: Option<&str>| {
            raw.and_then(|value| style::servo::attr::parse_unsigned_integer(value.chars()).ok())
        };
        let width = parse(width);
        let height = parse(height);
        let guard = self.guard.clone();
        let changed = match &mut self.root_node_mut().data {
            crate::node::NodeData::Document(document) => {
                if document.frame_margins.width == width && document.frame_margins.height == height
                {
                    false
                } else {
                    document.frame_margins.width = width;
                    document.frame_margins.height = height;
                    document.frame_margins.horizontal =
                        width.map(|pixels| crate::stylo::frame_margin_block(&guard, true, pixels));
                    document.frame_margins.vertical = height
                        .map(|pixels| crate::stylo::frame_margin_block(&guard, false, pixels));
                    true
                }
            }
            _ => false,
        };
        if !changed {
            return;
        }
        let body_id = self
            .try_root_element()
            .and_then(|html| {
                html.children_iter(&self.nodes)
                    .filter_map(|id| self.get_node(id))
                    .find(|node| node.data.is_element_with_tag_name(&local_name!("body")))
            })
            .map(|body| body.id);
        if let Some(body_id) = body_id {
            self.set_restyle_hint(body_id, RestyleHint::RESTYLE_SELF);
        }
    }

    pub fn try_root_element(&self) -> Option<&Node> {
        self.root_node().first_element_child(&self.nodes)
    }

    pub fn root_element(&self) -> &Node {
        self.try_root_element().unwrap()
    }

    pub fn create_node(&mut self, node_data: NodeData) -> NodeId {
        let id = self.nodes.insert_with_key(|id| Node::new(id, node_data));

        self.has_changes = true;
        id
    }

    /// Remove a node from the node tree, clearing any interaction state
    /// (hover/active/focus/mousedown/selection/drag/scrollbar) that references
    /// it so that stale NodeIds are never dereferenced after the slot is freed.
    pub(crate) fn remove_node_from_tree(&mut self, node_id: NodeId) -> Option<Node> {
        self.clear_interaction_state_for_removed_node(node_id);
        self.styles.remove(node_id);
        self.layout.remove(node_id);
        self.nodes.remove(node_id)
    }

    /// Clear any interaction state (hover/active/focus/mousedown/selection/
    /// drag/scrollbar) that references `node_id`, which is being removed from
    /// the document, running the usual teardown steps. `node_id` must still be
    /// present in the slab.
    ///
    /// This matches browser semantics (WebKit `hoveredElementDidDetach` /
    /// `elementInActiveChainDidDetach`, Blink `HoveredElementDetached` /
    /// `ActiveChainNodeDetached`):
    /// - When the node is on the hover or active chain, the chain is cut there:
    ///   it and everything below it in the flat tree lose the state, and its flat
    ///   tree parent becomes the hovered or active node. The next
    ///   [`Self::refresh_hover`] corrects the hovered node from the pointer.
    /// - Focus resets to the body (encoded as `None`), running blur
    ///   side-effects (clearing focus element state and disabling IME for
    ///   text inputs).
    pub(crate) fn clear_interaction_state_for_removed_node(&mut self, node_id: NodeId) {
        if !self.nodes.contains_key(node_id) {
            return;
        }

        if let Some(at) = self.hover_chain.iter().position(|&id| id == node_id) {
            let detached = self.hover_chain.split_off(at);
            self.move_state_along(
                &detached,
                &[],
                ElementState::HOVER,
                NodeTree::hover,
                NodeTree::unhover,
            );
            self.hover_node_id = self.hover_chain.last().copied();
            self.hover_node_is_text = false;
        }
        if self.hover_hit_node_id == Some(node_id) {
            self.hover_hit_node_id = None;
        }
        if let Some(at) = self.active_chain.iter().position(|&id| id == node_id) {
            let detached = self.active_chain.split_off(at);
            self.move_state_along(
                &detached,
                &[],
                ElementState::ACTIVE,
                NodeTree::active,
                NodeTree::unactive,
            );
            self.active_node_id = self.active_chain.last().copied();
        }
        if self.focus_node_id == Some(node_id) {
            self.nodes.blur(node_id);
            self.mark_ancestors_dirty(node_id);
            let mut maybe_id = Some(node_id);
            while let Some(node) = maybe_id.and_then(|id| self.get_node(id)) {
                let id = node.id;
                let in_doc = node.flags.is_in_document();
                maybe_id = node.parent;
                if in_doc {
                    self.snapshot_node_and(id, ElementState::FOCUS_WITHIN, |node| {
                        if let Some(data) = node.element_data_mut() {
                            data.element_state.remove(ElementState::FOCUS_WITHIN);
                        }
                    });
                    self.mark_ancestors_dirty(id);
                } else {
                    self.nodes.remove_focus_within(id);
                    self.mark_ancestors_dirty(id);
                }
            }
            self.focus_node_id = None;
        }
        if self.hover_override == Some(node_id) {
            self.hover_override = None;
        }
    }

    pub(crate) fn drop_node_ignoring_parent(&mut self, node_id: NodeId) -> Option<Node> {
        self.drop_node_ignoring_parent_with(node_id, &mut |_| {})
    }

    /// Like [`Self::drop_node_ignoring_parent`], but calls `on_drop` with the id of
    /// every dropped node (the node itself and all of its descendants).
    pub(crate) fn drop_node_ignoring_parent_with(
        &mut self,
        node_id: NodeId,
        on_drop: &mut dyn FnMut(NodeId),
    ) -> Option<Node> {
        let before = self.styles.before(node_id);
        let after = self.styles.after(node_id);
        let anon_blocks = self.layout.take_anonymous_blocks(node_id);
        let mut node = self.remove_node_from_tree(node_id);
        if let Some(node) = &mut node {
            on_drop(node_id);
            if let Some(before) = before {
                self.drop_node_ignoring_parent_with(before, on_drop);
            }
            if let Some(after) = after {
                self.drop_node_ignoring_parent_with(after, on_drop);
            }

            if let NodeData::AnonymousBlock(anon) = &node.data {
                for &child in &anon.children {
                    self.drop_node_ignoring_parent_with(child, on_drop);
                }
            } else {
                let mut child = node.first_child;
                while let Some(child_id) = child {
                    let next = self.nodes.get(child_id).and_then(|n| n.next_sibling);
                    self.drop_node_ignoring_parent_with(child_id, on_drop);
                    child = next;
                }
            }

            // Anonymous blocks live only in the slab, so deallocate the ones this
            // node owns rather than leaking them.
            for anon_id in anon_blocks {
                self.deallocate_anonymous_block(anon_id);
            }

            // A dropped template element takes its contents fragment with it.
            // (Detach keeps the contents: the slot travels with the element,
            // so moves preserve it.)
            if let NodeData::Element(element) = &node.data
                && let Some(contents) = element.template_contents()
            {
                self.drop_node_ignoring_parent_with(contents, on_drop);
            }
        }
        node
    }

    /// Deallocate an anonymous block created in a previous construction
    /// round, along with any anonymous blocks nested within it.
    pub(crate) fn deallocate_anonymous_block(&mut self, anon_id: NodeId) {
        // The block may already have been removed from the slab (e.g. a
        // whitespace-only anonymous block dropped during construction).
        if !self.nodes.contains_key(anon_id) {
            return;
        }

        // Free any anonymous blocks that this block owns before removing it.
        let nested = self.layout.take_anonymous_blocks(anon_id);
        for nested_id in nested {
            self.deallocate_anonymous_block(nested_id);
        }

        self.remove_node_from_tree(anon_id);
    }

    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#concept-document-bc
    pub fn drop_rendering_state(&mut self) {
        let mut anon_blocks = Vec::new();
        let mut pseudos = Vec::new();
        for (_, slot) in self.layout.iter_mut() {
            anon_blocks.extend(std::mem::take(&mut slot.anonymous_blocks));
        }
        for (_, slot) in self.styles.iter_mut() {
            if let Some(before) = slot.before.take() {
                pseudos.push(before);
            }
            if let Some(after) = slot.after.take() {
                pseudos.push(after);
            }
        }
        for anon_id in anon_blocks {
            self.deallocate_anonymous_block(anon_id);
        }
        for pseudo_id in pseudos {
            self.drop_node_ignoring_parent(pseudo_id);
        }
        self.styles.clear();
        self.layout.clear();
        self.fragment_tree.clear();
        self.init_root_style();
        for (_, node) in self.nodes.iter_mut() {
            node.flags.reset_construction_flags();
        }
        self.snapshots.clear();
        self.animations = DocumentAnimationSet::default();
        self.scroll_animations = ScrollAnimations::default();
        self.pending_scrolls.clear();
        self.pending_scrollends.clear();
        self.active_scroll_nodes.clear();
        self.pending_animation_events.clear();
        self.pending_font_face_events.clear();
        self.deferred_construction_nodes.clear();
        self.pending_style_image_nodes.clear();
        self.scratch.keyed_children.clear();
        self.inline_scratch = InlineBuilderScratch::default();
        self.layout_ctx = parley::LayoutContext::new();
        self.highlights = None;
        self.image_cache.clear();
        self.pending_images.clear();
        self.pending_critical_resources.clear();
        self.hover_node_id = None;
        self.hover_chain.clear();
        self.hover_refresh_pending = false;
        self.hover_hit_node_id = None;
        self.hover_override = None;
        self.hover_node_is_text = false;
        self.active_node_id = None;
        self.active_chain.clear();
        self.pending_resource_requests.clear();
        self.in_flight_resources.clear();
        self.pending_image_failures.clear();
        self.pending_image_settlements.clear();
        self.redraw_requested = false;
        self.has_active_animations = false;
        self.has_changes = true;
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub fn mark_live_nodes(&self, roots: &[NodeId], live: &mut HashSet<NodeId>) -> bool {
        let mut added = false;
        let mut stack = Vec::new();
        for &root in roots {
            if !self.nodes.contains_key(root) || live.contains(&root) {
                continue;
            }
            let mut top = root;
            let mut climbed = 0usize;
            while climbed < self.nodes.len() {
                let Some(node) = self.nodes.get(top) else {
                    break;
                };
                let next = match node.data {
                    NodeData::ShadowRoot { host, .. } => Some(host),
                    NodeData::Fragment { host: Some(host) } => Some(host),
                    _ => node.parent,
                };
                let Some(parent) = next else {
                    break;
                };
                if !self.nodes.contains_key(parent) {
                    break;
                }
                top = parent;
                climbed += 1;
                if live.contains(&top) {
                    break;
                }
            }
            if !live.contains(&top) {
                stack.push(top);
            }
            if !live.contains(&root) {
                stack.push(root);
            }
        }
        while let Some(id) = stack.pop() {
            if !self.nodes.contains_key(id) || !live.insert(id) {
                continue;
            }
            added = true;
            let node = &self.nodes[id];
            if let Some(before) = self.styles.before(id) {
                stack.push(before);
            }
            if let Some(after) = self.styles.after(id) {
                stack.push(after);
            }
            stack.extend(self.layout.anonymous_blocks(id).iter().copied());
            match &node.data {
                NodeData::AnonymousBlock(anon) => {
                    stack.extend(anon.children.iter().copied());
                }
                NodeData::Element(el) => {
                    stack.extend(node.children_iter(&self.nodes));
                    if let Some(shadow_root) = el.shadow_root() {
                        stack.push(shadow_root);
                    }
                    if let Some(contents) = el.template_contents() {
                        stack.push(contents);
                    }
                    if let SpecialElementData::Slot(assigned) = &el.special_data {
                        stack.extend(assigned.iter().copied());
                    }
                }
                _ => {
                    stack.extend(node.children_iter(&self.nodes));
                }
            }
        }
        added
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub fn sweep_unreachable(&mut self, live: &HashSet<NodeId>) -> usize {
        if !live.contains(&self.root_node_id) {
            self.drop_rendering_state();
            self.nodes.detach_all_children(self.root_node_id);
        }
        let dead: Vec<NodeId> = self
            .nodes
            .iter()
            .filter_map(|(id, _)| (id != self.root_node_id && !live.contains(&id)).then_some(id))
            .collect();
        if dead.is_empty() {
            return 0;
        }
        for &id in &dead {
            self.remove_node_from_tree(id);
        }
        self.prune_dead_node_tables();
        dead.len()
    }

    fn prune_dead_node_tables(&mut self) {
        let nodes = &self.nodes;
        self.nodes_to_id.retain(|_, ids| {
            ids.retain(|id| nodes.contains_key(*id));
            !ids.is_empty()
        });
        self.shadow_roots.retain(|id| nodes.contains_key(*id));
        self.nodes_to_stylesheet
            .retain(|id, _| nodes.contains_key(*id));
        self.shadow_nodes_to_stylesheet
            .retain(|id, (shadow_root, _)| {
                nodes.contains_key(*id) && nodes.contains_key(*shadow_root)
            });
        self.node_cssom_sheet
            .retain(|id, _| nodes.contains_key(*id));
        self.controls_to_form
            .retain(|control, form| nodes.contains_key(*control) && nodes.contains_key(*form));
        self.pi_stylesheet_requests
            .retain(|id, _| nodes.contains_key(*id));
        self.image_requests.retain(|id, _| nodes.contains_key(*id));
        self.object_elements.retain(|id, _| nodes.contains_key(*id));
        self.pending_style_image_nodes
            .retain(|id| nodes.contains_key(*id));
        self.deferred_construction_nodes
            .retain(|task| nodes.contains_key(task.node_id));
        self.pending_critical_resources
            .retain(|_, id| nodes.contains_key(*id));
        for by_cors in self.pending_images.values_mut() {
            for pending in by_cors.values_mut() {
                pending.waiters.retain(|(id, _)| nodes.contains_key(*id));
            }
        }
        if self.url_target.is_some_and(|id| !nodes.contains_key(id)) {
            self.url_target = None;
        }
        self.active_scroll_nodes.retain(|target| match target {
            ScrollTarget::Viewport => true,
            ScrollTarget::Node(id) => nodes.contains_key(*id),
        });
        self.pending_scrolls.retain(|target| match target {
            crate::scrolling::ScrollEventTarget::Viewport => true,
            crate::scrolling::ScrollEventTarget::Element(id) => nodes.contains_key(*id),
        });
        self.pending_scrollends.retain(|target| match target {
            crate::scrolling::ScrollEventTarget::Viewport => true,
            crate::scrolling::ScrollEventTarget::Element(id) => nodes.contains_key(*id),
        });
    }

    /// Whether the tree has pending style or layout work. [`Self::resolve`]
    /// consumes the flag at the start of a pass, so a change made while that
    /// pass runs is still reported afterwards.
    pub fn has_changes(&self) -> bool {
        self.has_changes
    }

    /// Forgets pending work without resolving it. An embedder that owns the
    /// frame loop uses this only when it discards the frame, since a plain
    /// `resolve` already consumes the flag.
    pub fn clear_changes(&mut self) {
        self.has_changes = false;
    }

    pub fn create_text_node(&mut self, text: &str) -> NodeId {
        let content = text.to_string();
        let data = NodeData::Text(TextNodeData::new(content));
        self.create_node(data)
    }

    pub fn deep_clone_node(&mut self, node_id: NodeId) -> NodeId {
        // Load existing node
        let node = &self.nodes[node_id];
        let mut data = node.data.clone();

        match &mut data {
            NodeData::Element(elem) => {
                if let Some(arc) = elem.style_attribute.as_mut() {
                    let read_guard = self.guard().read();
                    let block = arc.read_with(&read_guard);
                    *arc = ServoArc::new(self.guard().wrap(block.clone()));
                }
            }
            NodeData::AnonymousBlock(anon) => {
                if let Some(arc) = anon.element.style_attribute.as_mut() {
                    let read_guard = self.guard().read();
                    let block = arc.read_with(&read_guard);
                    *arc = ServoArc::new(self.guard().wrap(block.clone()));
                }
            }
            _ => {}
        }

        let children: Vec<NodeId> = node.children_iter(&self.nodes).collect();

        // Create new node
        let new_node_id = self.create_node(data);

        // A cloned template element gets a cloned contents fragment: the
        // cloned element data still points at the original fragment.
        let old_contents = match &self.nodes[new_node_id].data {
            NodeData::Element(elem) => elem.template_contents(),
            _ => None,
        };
        if let Some(old_contents) = old_contents {
            if self.get_node(old_contents).is_some() {
                let new_contents = self.deep_clone_node(old_contents);
                if let Some(data) = self.nodes[new_node_id].data.downcast_element_mut() {
                    data.set_template_contents(Some(new_contents));
                }
                if let Some(NodeData::Fragment { host }) =
                    self.nodes.get_mut(new_contents).map(|node| &mut node.data)
                {
                    *host = Some(new_node_id);
                }
            } else if let Some(data) = self.nodes[new_node_id].data.downcast_element_mut() {
                // Original fragment is gone: clear the stale id rather than
                // pointing at a dead node.
                data.set_template_contents(None);
            }
        }

        // A directly cloned fragment is nobody's contents.
        if let Some(NodeData::Fragment { host }) =
            self.nodes.get_mut(new_node_id).map(|node| &mut node.data)
        {
            *host = None;
        }

        // Recursively clone children
        let new_children: Vec<NodeId> = children
            .into_iter()
            .map(|child_id| self.deep_clone_node(child_id))
            .collect();
        if self.nodes[new_node_id].is_anonymous() {
            for &child_id in &new_children {
                self.nodes[child_id].parent = Some(new_node_id);
            }
            self.nodes[new_node_id]
                .anon_children_mut()
                .extend(new_children);
        } else {
            for child_id in new_children {
                self.nodes.append_child(new_node_id, child_id);
            }
        }

        self.clone_shadow_root(node_id, new_node_id);

        new_node_id
    }

    /// Attach a copy of `node_id`'s clonable shadow root to `copy`
    /// (<https://dom.spec.whatwg.org/#concept-node-clone>).
    fn clone_shadow_root(&mut self, node_id: NodeId, copy: NodeId) {
        let Some(shadow) = self.nodes[node_id]
            .element_data()
            .and_then(|element| element.shadow_root())
        else {
            return;
        };
        let NodeData::ShadowRoot { init, .. } = self.nodes[shadow].data else {
            return;
        };
        if !init.clonable {
            return;
        }
        let children: Vec<NodeId> = self.nodes.children(shadow).collect();
        let new_children: Vec<NodeId> = children
            .into_iter()
            .map(|child| self.deep_clone_node(child))
            .collect();
        let mut mutator = self.mutate();
        let new_shadow = mutator.attach_shadow_root(copy, init);
        mutator.append_children(new_shadow, &new_children);
    }

    pub(crate) fn remove_and_drop_pe(&mut self, node_id: NodeId) -> Option<Node> {
        fn remove_pe_ignoring_parent(doc: &mut BaseDocument, node_id: NodeId) -> Option<Node> {
            let anon_blocks = doc.layout.take_anonymous_blocks(node_id);
            let mut node = doc.remove_node_from_tree(node_id);
            if let Some(node) = &mut node {
                if let NodeData::AnonymousBlock(anon) = &node.data {
                    for &child in &anon.children {
                        remove_pe_ignoring_parent(doc, child);
                    }
                } else {
                    let mut child = node.first_child;
                    while let Some(child_id) = child {
                        let next = doc.nodes.get(child_id).and_then(|n| n.next_sibling);
                        remove_pe_ignoring_parent(doc, child_id);
                        child = next;
                    }
                }
                for anon_id in anon_blocks {
                    doc.deallocate_anonymous_block(anon_id);
                }
                // A dropped template element takes its contents fragment with
                // it, like `drop_node_ignoring_parent_with`.
                if let NodeData::Element(element) = &node.data
                    && let Some(contents) = element.template_contents()
                {
                    remove_pe_ignoring_parent(doc, contents);
                }
            }
            node
        }

        let _ = self.nodes.unlink_child(node_id);
        remove_pe_ignoring_parent(self, node_id)
    }

    /// Resolves `raw` against the document base URL, or `None` when it cannot
    /// be resolved (for example a relative reference against a `data:` base,
    /// which has no host or path to resolve against). Callers skip the fetch
    /// or fall back to a same-document reference instead of panicking: an
    /// unresolvable URL in markup must never crash the engine. Tinybrowser
    /// reuses this for sub-resource URLs; keep semantics in sync with
    /// `crates/browser/src/actor.rs` rather than forking resolution.
    pub fn resolve_url(&self, raw: &str) -> Option<url::Url> {
        self.url.resolve_relative(raw)
    }

    pub fn print_tree(&self) {
        crate::util::walk_tree(&self.nodes, 0, self.root_node());
    }

    pub fn print_subtree(&self, node_id: NodeId) {
        crate::util::walk_tree(&self.nodes, 0, &self.nodes[node_id]);
    }

    /// Fetches the sheet at `url` for its owning node and returns the request
    /// id. The owner is a `<link>` or an `xml-stylesheet` processing
    /// instruction; only an element carries `crossorigin`, `referrerpolicy`,
    /// and an `error` event. A sheet in `head` delays the document's load
    /// event
    /// (<https://html.spec.whatwg.org/multipage/links.html#link-type-stylesheet>,
    /// <https://www.w3.org/TR/xml-stylesheet/>).
    pub fn fetch_stylesheet(&mut self, owner: NodeId, url: url::Url, critical: bool) -> usize {
        let element = self
            .get_node(owner)
            .is_some_and(|node| node.element_data().is_some())
            .then_some(owner);
        let mut request = crate::net::stylesheet_request(
            self.build_request(url.clone())
                .kind(blitz_traits::net::RequestKind::Stylesheet),
        );
        if let Some(element) = element {
            let node = self.get_node(element).expect("checked above");
            request = request.node(element);
            if let Some(setting) = node.cors_setting() {
                request = request.crossorigin(setting);
            }
            if let Some(policy) = node.referrer_policy() {
                request = request.referrer_policy(policy);
            }
        }
        let request_id = self.enqueue_resource_request(
            request,
            PendingResourceKind::Stylesheet {
                node_id: owner,
                request_url: url,
            },
        );
        if critical && self.resource_loading_enabled {
            self.pending_critical_resources.insert(request_id, owner);
        }
        request_id
    }

    pub fn process_style_element(&mut self, target_id: NodeId) {
        // The document parser already supplies the style element's text.
        // HTML raw text and XML CDATA must retain literal entity spellings.
        let css = self.nodes[target_id].text_content(&self.nodes);
        let sheet = self.make_stylesheet(&css, Origin::Author);
        self.add_stylesheet_for_node(sheet, target_id);
    }

    pub fn remove_user_agent_stylesheet(&mut self, sheet: &UserAgentStylesheet) {
        if self.useragent_stylesheets().any(|s| *s == sheet.0) {
            self.stylist
                .remove_stylesheet(sheet.0.clone(), &self.guard.read());
        }
    }

    /// The document's base URL
    pub fn url(&self) -> &url::Url {
        &self.url
    }

    /// Iterate over the author stylesheets (from `<style>` and `<link>` nodes)
    /// currently associated with this document, in tree order.
    pub fn author_stylesheets(&self) -> impl Iterator<Item = &DocumentStyleSheet> {
        self.stylesheet_owners_in_tree_order()
            .into_iter()
            .filter_map(|owner| self.nodes_to_stylesheet.get(&owner))
    }

    /// Iterate over the user-agent stylesheets currently associated with this document
    pub fn useragent_stylesheets(&self) -> impl Iterator<Item = &DocumentStyleSheet> {
        (0..self.stylist.sheet_count(Origin::UserAgent))
            .filter_map(|i| self.stylist.sheet_at(Origin::UserAgent, i))
    }

    /// Append a user-agent stylesheet. Adding a sheet that is already present is a no-op.
    pub fn add_user_agent_stylesheet(&mut self, sheet: UserAgentStylesheet) {
        if self.useragent_stylesheets().any(|s| *s == sheet.0) {
            return;
        }
        self.stylist.append_stylesheet(sheet.0, &self.guard.read());
    }

    /// Records the image URLs `sheet` references, so the image requests it
    /// triggers send the sheet's URL as their referrer
    /// (<https://w3c.github.io/webappsec-referrer-policy/#integration-with-css>).
    /// `response_url` is the URL the sheet was fetched from, which differs from
    /// the URL that was requested when the response redirected.
    fn record_sheet_images(&mut self, sheet: &Stylesheet, response_url: Option<&str>) {
        use style::stylesheets::StylesheetInDocument;
        let Some(sheet_url) = response_url.and_then(|raw| url::Url::parse(raw).ok()) else {
            return;
        };
        let guard = self.guard.read();
        crate::sheet_images::record_image_referrers(
            sheet.contents(&guard).rules(&guard),
            &guard,
            &sheet_url,
            &mut self.image_referrers,
        );
    }

    pub fn make_stylesheet(&mut self, css: impl AsRef<str>, origin: Origin) -> DocumentStyleSheet {
        // An inline `<style>` sheet has no location of its own, so its
        // requests use the document's referrer and policy
        // (<https://w3c.github.io/webappsec-referrer-policy/#integration-with-css>).
        let loader = StylesheetLoader::new(0, None);
        let data = Stylesheet::from_str(
            css.as_ref(),
            self.url.url_extra_data(),
            origin,
            ServoArc::new(self.guard.wrap(MediaList::empty())),
            self.guard.clone(),
            Some(&loader),
            None,
            self.quirks_mode(),
            AllowImportRules::Yes,
        );
        self.enqueue_import_requests(loader.into_imports());

        DocumentStyleSheet(ServoArc::new(data))
    }

    pub fn upsert_stylesheet_for_node(&mut self, node_id: NodeId) {
        let raw_styles = self.nodes[node_id].text_content(&self.nodes);
        let sheet = self.make_stylesheet(raw_styles, Origin::Author);
        self.add_stylesheet_for_node(sheet, node_id);
    }

    /// Keeps a CSSOM handle for `stylesheet` and makes it the owner's live sheet.
    /// The previous handle stays in `cssom_sheets` only while script holds a
    /// `CSSStyleSheet` for it, so that object still addresses the old rules
    /// (<https://drafts.csswg.org/cssom/#concept-css-style-sheet>).
    pub(crate) fn retain_cssom_sheet(
        &mut self,
        stylesheet: DocumentStyleSheet,
        node_id: NodeId,
        origin_clean: bool,
    ) -> u64 {
        let id = self.next_cssom_sheet;
        self.next_cssom_sheet = self.next_cssom_sheet.saturating_add(1);
        if let Some(previous) = self.node_cssom_sheet.insert(node_id, id) {
            self.retire_cssom_sheet(previous);
        }
        self.cssom_sheets.insert(
            id,
            crate::cssom::CssomSheetRecord {
                sheet: stylesheet,
                origin_clean,
                live: true,
                shadow_roots: Vec::new(),
                owner: Some(node_id),
                constructable: false,
                held_by_script: false,
            },
        );
        id
    }

    /// Sets the origin-clean flag of the owner's live sheet.
    pub fn set_cssom_origin_clean(&mut self, node_id: NodeId, origin_clean: bool) {
        let Some(id) = self.node_cssom_sheet.get(&node_id).copied() else {
            return;
        };
        if let Some(record) = self.cssom_sheets.get_mut(&id) {
            record.origin_clean = origin_clean;
        }
    }

    /// Drops the live association, keeping the sheet object for CSSOM only
    /// while script holds it.
    pub(crate) fn detach_cssom_sheet(&mut self, node_id: NodeId) {
        let Some(id) = self.node_cssom_sheet.remove(&node_id) else {
            return;
        };
        self.forget_sheet_font_faces(id);
        self.retire_cssom_sheet(id);
        if let Some(record) = self.cssom_sheets.get_mut(&id) {
            record.shadow_roots.clear();
        }
    }

    /// Takes a sheet its owner no longer has out of the cascade. Script that
    /// holds the `CSSStyleSheet` still reads its rules, so only a sheet no
    /// script reached is freed
    /// (<https://drafts.csswg.org/cssom/#remove-a-css-style-sheet>).
    fn retire_cssom_sheet(&mut self, id: u64) {
        let held = self
            .cssom_sheets
            .get(&id)
            .is_some_and(|record| record.held_by_script);
        if !held {
            self.cssom_sheets.remove(&id);
            return;
        }
        if let Some(record) = self.cssom_sheets.get_mut(&id) {
            record.live = false;
        }
    }

    pub(crate) fn containing_shadow_root(&self, node_id: NodeId) -> Option<NodeId> {
        let mut current = self.nodes.get(node_id)?.parent;
        while let Some(id) = current {
            let node = self.nodes.get(id)?;
            if matches!(node.data, NodeData::ShadowRoot { .. }) {
                return Some(id);
            }
            current = node.parent;
        }
        None
    }

    pub(crate) fn mark_shadow_tree_dirty(&mut self, shadow_id: NodeId) {
        let Some(NodeData::ShadowRoot { host, .. }) =
            self.nodes.get(shadow_id).map(|node| &node.data)
        else {
            return;
        };
        let host = *host;
        let shadow_children: Vec<NodeId> = self.nodes.children(shadow_id).collect();
        let light_children: Vec<NodeId> = self
            .nodes
            .get(host)
            .map(|node| node.children_iter(&self.nodes).collect())
            .unwrap_or_default();
        if self.nodes.contains_key(host) {
            self.set_restyle_hint(
                host,
                style::invalidation::element::restyle_hints::RestyleHint::restyle_subtree(),
            );
            self.insert_damage(host, ALL_DAMAGE);
        }
        for child in shadow_children.into_iter().chain(light_children) {
            if self.nodes.contains_key(child) {
                self.set_restyle_hint(
                    child,
                    style::invalidation::element::restyle_hints::RestyleHint::restyle_subtree(),
                );
                self.insert_damage(child, ALL_DAMAGE);
            }
        }
        self.has_changes = true;
    }

    /// Whether `earlier` comes before `later` in tree order
    /// (<https://dom.spec.whatwg.org/#concept-tree-order>).
    ///
    /// An ancestor precedes its descendants. Nodes in different trees do not
    /// precede each other.
    pub fn precedes_in_tree_order(&self, earlier: NodeId, later: NodeId) -> bool {
        if earlier == later {
            return false;
        }
        let earlier_chain = self.inclusive_ancestor_chain(earlier);
        let later_chain = self.inclusive_ancestor_chain(later);
        let (Some(earlier_root), Some(later_root)) =
            (earlier_chain.last().copied(), later_chain.last().copied())
        else {
            return false;
        };
        if earlier_root != later_root {
            return false;
        }
        let mut shared = 0;
        while shared < earlier_chain.len()
            && shared < later_chain.len()
            && earlier_chain[earlier_chain.len() - 1 - shared]
                == later_chain[later_chain.len() - 1 - shared]
        {
            shared += 1;
        }
        if shared == earlier_chain.len() {
            return true;
        }
        if shared == later_chain.len() {
            return false;
        }
        let parent = earlier_chain[earlier_chain.len() - shared];
        let earlier_child = earlier_chain[earlier_chain.len() - shared - 1];
        let later_child = later_chain[later_chain.len() - shared - 1];
        let Some(parent_node) = self.get_node(parent) else {
            return false;
        };
        let Some(earlier_index) = parent_node.index_of_child(&self.nodes, earlier_child) else {
            return false;
        };
        let Some(later_index) = parent_node.index_of_child(&self.nodes, later_child) else {
            return false;
        };
        earlier_index < later_index
    }

    fn inclusive_ancestor_chain(&self, mut id: NodeId) -> Vec<NodeId> {
        let mut chain = Vec::new();
        loop {
            if self.get_node(id).is_none() {
                break;
            }
            chain.push(id);
            let Some(parent) = self.nodes[id].parent else {
                break;
            };
            id = parent;
        }
        chain
    }

    pub fn add_stylesheet_for_node(&mut self, stylesheet: DocumentStyleSheet, node_id: NodeId) {
        if let Some(media) = self.nodes[node_id].element_data().and_then(|element| {
            element
                .attrs
                .iter()
                .find(|attr| attr.name.expanded() == nsname!("media"))
        }) {
            self.set_stylesheet_media(&stylesheet, media.value.as_lossy_str());
        }
        if let Some(shadow_id) = self.containing_shadow_root(node_id) {
            let cssom_sheet = self.retain_cssom_sheet(stylesheet.clone(), node_id, true);
            if let Some(record) = self.cssom_sheets.get_mut(&cssom_sheet) {
                record.live = false;
                record.shadow_roots.push(shadow_id);
            }
            let old = self
                .shadow_nodes_to_stylesheet
                .insert(node_id, (shadow_id, stylesheet.clone()));
            self.stylesheet_generation += 1;
            // The owner is taking a new sheet: its old rules must not stay queued.
            self.font_faces
                .retain(|pending| pending.node_id != Some(node_id));
            self.load_sheet_font_faces(&stylesheet, Some(node_id), cssom_sheet);
            if let Some(element) = self.nodes[node_id].element_data_mut() {
                element.special_data = SpecialElementData::Stylesheet(stylesheet.clone());
            }
            let insertion_point = self
                .shadow_nodes_to_stylesheet
                .iter()
                .filter(|(owner, (sr, _))| {
                    *sr == shadow_id
                        && **owner != node_id
                        && self.precedes_in_tree_order(node_id, **owner)
                })
                .min_by(|(left, _), (right, _)| {
                    if self.precedes_in_tree_order(**left, **right) {
                        std::cmp::Ordering::Less
                    } else {
                        std::cmp::Ordering::Greater
                    }
                })
                .map(|(_, (_, sheet))| sheet.clone());
            if let Some(NodeData::ShadowRoot {
                author_styles,
                adopted_stylesheets,
                ..
            }) = self.nodes.get_mut(shadow_id).map(|node| &mut node.data)
            {
                let guard = self.guard.read();
                if let Some((_, old_sheet)) = old {
                    author_styles.0.stylesheets.remove_stylesheet(
                        None,
                        author_styles.0.data.custom_media_map(),
                        old_sheet,
                        &guard,
                    );
                }
                if let Some(before) = insertion_point {
                    author_styles
                        .0
                        .stylesheets
                        .insert_stylesheet_before(stylesheet, before, &guard);
                } else if let Some(first_adopted) = adopted_stylesheets.first().cloned() {
                    author_styles.0.stylesheets.insert_stylesheet_before(
                        stylesheet,
                        first_adopted,
                        &guard,
                    );
                } else {
                    author_styles
                        .0
                        .stylesheets
                        .append_stylesheet(stylesheet, &guard);
                }
                author_styles.0.stylesheets.force_dirty();
            }
            self.mark_shadow_tree_dirty(shadow_id);
            return;
        }
        // Inline sheets are same-document. A fetched `<link>` sheet overwrites
        // this with the response URL's origin-clean flag before script runs
        // (<https://drafts.csswg.org/cssom/#concept-css-style-sheet-origin-clean-flag>).
        let cssom_sheet = self.retain_cssom_sheet(stylesheet.clone(), node_id, true);
        self.has_changes = true;
        let old = self.nodes_to_stylesheet.insert(node_id, stylesheet.clone());
        self.stylesheet_generation += 1;

        if let Some(old) = old {
            self.stylist.remove_stylesheet(old, &self.guard.read())
        }

        // Queue @font-face rules for the families and codepoints the document
        // later resolves. The CSSOM registration names the sheet, so the rules
        // report their outcomes at the address it just got.
        // The owner is taking a new sheet: its old rules must not stay queued.
        self.font_faces
            .retain(|pending| pending.node_id != Some(node_id));
        self.load_sheet_font_faces(&stylesheet, Some(node_id), cssom_sheet);

        // Store data on element. A processing instruction owns its sheet
        // without element storage; the owner map still records its tree
        // position
        // (<https://www.w3.org/TR/xml-stylesheet/#the-xml-stylesheet-processing-instruction>).
        if let Some(element) = self.nodes[node_id].element_data_mut() {
            element.special_data = SpecialElementData::Stylesheet(stylesheet.clone());
        }

        self.insert_stylesheet_in_tree_order(node_id, stylesheet);
    }

    /// Put `stylesheet`, already owned by `node_id`, back into the stylist at
    /// the owner's current tree position. Does not fetch fonts or replace the
    /// stored sheet: `move` changes document order without the load steps
    /// (<https://dom.spec.whatwg.org/#concept-node-move>,
    /// <https://drafts.csswg.org/cssom/#concept-document-or-shadow-root-css-style-sheets>).
    fn insert_stylesheet_in_tree_order(&mut self, node_id: NodeId, stylesheet: DocumentStyleSheet) {
        use style::stylesheets::StylesheetInDocument;

        let guard = self.guard.read();
        let origin = stylesheet.contents(&guard).origin;
        // Only a sheet of the same origin can be the insertion point: the
        // stylist keeps one set per origin, and `insert_stylesheet_before`
        // looks the point up in that set. Origin sorts before document order
        // in the cascade, so a sheet's position relative to other origins
        // carries no meaning (<https://drafts.csswg.org/css-cascade-5/#cascade-sort>).
        let insertion_point = self
            .nodes_to_stylesheet
            .iter()
            .filter(|(owner, sheet)| {
                **owner != node_id
                    && sheet.contents(&guard).origin == origin
                    && self.precedes_in_tree_order(node_id, **owner)
            })
            .min_by(|(left, _), (right, _)| {
                if self.precedes_in_tree_order(**left, **right) {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Greater
                }
            })
            .map(|(_, sheet)| sheet.clone());

        if let Some(insertion_point) = insertion_point {
            self.stylist
                .insert_stylesheet_before(stylesheet, insertion_point, &guard)
        } else if let Some(first_adopted) = self
            .adopted_stylesheets
            .iter()
            .find(|sheet| sheet.contents(&guard).origin == origin)
        {
            // A document sheet always precedes the document's adopted sheets
            // (<https://drafts.csswg.org/cssom/#extensions-to-the-document-or-shadow-root-interface>).
            self.stylist
                .insert_stylesheet_before(stylesheet, first_adopted.clone(), &guard)
        } else {
            self.stylist.append_stylesheet(stylesheet, &guard)
        }
    }

    /// Re-seat every stylesheet whose owner is in `root`'s subtree so cascade
    /// position follows the tree after a move.
    pub fn reorder_stylesheets_in_subtree(&mut self, root: NodeId) {
        let mut owners: Vec<NodeId> = self
            .nodes_to_stylesheet
            .keys()
            .copied()
            .filter(|owner| self.is_inclusive_descendant(*owner, root))
            .collect();
        owners.sort_by(|left, right| {
            if self.precedes_in_tree_order(*left, *right) {
                std::cmp::Ordering::Less
            } else if self.precedes_in_tree_order(*right, *left) {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        });
        for owner in owners {
            let Some(stylesheet) = self.nodes_to_stylesheet.get(&owner).cloned() else {
                continue;
            };
            self.stylist
                .remove_stylesheet(stylesheet.clone(), &self.guard.read());
            self.insert_stylesheet_in_tree_order(owner, stylesheet);
        }
    }

    fn is_inclusive_descendant(&self, node: NodeId, ancestor: NodeId) -> bool {
        let mut current = Some(node);
        while let Some(id) = current {
            if id == ancestor {
                return true;
            }
            current = self.nodes[id].parent;
        }
        false
    }

    pub fn flush_pending_image_failures(&mut self) {
        if self.pending_image_failures.is_empty() {
            return;
        }
        let failures = std::mem::take(&mut self.pending_image_failures);
        self.has_changes = true;
        for (node, generation) in failures {
            if self
                .image_requests
                .get(&node)
                .is_some_and(|request| request.generation == generation)
            {
                self.fail_image_request(node, None);
                self.notify_image_settled(node, ImageOutcome::Failed);
                self.mutate().reload_descendant_objects(node);
            }
        }
    }

    /// Whether the Document has pending requests for "critical" resources (that should block rendering)
    pub fn has_pending_critical_resources(&self) -> bool {
        !self.pending_critical_resources.is_empty()
    }

    /// The elements whose "critical" resource requests are still in flight, so
    /// the embedder can decide which of them block rendering.
    pub fn pending_critical_resource_nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.pending_critical_resources.values().copied()
    }

    /// Forgets an image request that no node waits on any more. An embedder that
    /// queues requests asks before it sends one: a script can replace the
    /// request in the task that made it, and HTML only fetches what is still
    /// selected once that script is done
    /// (<https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data>).
    pub fn forget_unawaited_image_request(&mut self, key: &ImageKey) -> bool {
        let Some(by_crossorigin) = self.pending_images.get_mut(&key.url) else {
            return false;
        };
        let unawaited = by_crossorigin
            .get(&key.crossorigin)
            .is_some_and(|pending| pending.waiters.is_empty());
        if unawaited {
            by_crossorigin.remove(&key.crossorigin);
            if by_crossorigin.is_empty() {
                self.pending_images.remove(&key.url);
            }
        }
        unawaited
    }

    /// Whether an image request started by this Document is still waiting for
    /// its response, so a paint taken now would omit it.
    pub fn has_pending_images(&self) -> bool {
        !self.pending_images.is_empty()
    }

    /// Drains the parse errors reported since the last drain, in report
    /// order. XML consumers call this after parsing: a non-empty result
    /// means the input was not well-formed.
    pub fn take_parse_errors(&mut self) -> Vec<String> {
        std::mem::take(&mut self.parse_errors)
    }

    /// Records a sink parse error on the document. XML sinks call this;
    /// HTML fragment sinks must not (they share a live document).
    pub fn push_parse_error(&mut self, msg: String) {
        self.parse_errors.push(msg);
    }

    /// Records the `@font-face` rules of `sheet`. A rule starts its fetch
    /// when a rendered `(font-family, font-style, font-weight, font-width)`
    /// and codepoint select it, not when the sheet is added
    /// (<https://drafts.csswg.org/css-fonts-4/#font-face-rule-processing>).
    /// The sheet's location is the referrer for every font it names, and its
    /// response carried the policy the embedder applies
    /// (<https://w3c.github.io/webappsec-referrer-policy/#integration-with-css>).
    fn load_sheet_font_faces(
        &mut self,
        sheet: &DocumentStyleSheet,
        node_id: Option<NodeId>,
        cssom_sheet: u64,
    ) {
        type SheetFontFace = (
            ServoArc<Locked<FontFaceRule>>,
            Option<String>,
            Option<Vec<cssparser::UnicodeRange>>,
            crate::font_face_match::FaceDescriptors,
            Option<url::Url>,
        );
        let faces: Vec<SheetFontFace> = {
            let guard = self.guard.read();
            let contents = sheet.contents(&guard);
            let sheet_url = Some(contents.url_data.0.as_ref().clone());
            contents
                .rules(&guard)
                .iter()
                .filter_map(|rule| {
                    let CssRule::FontFace(rule) = rule else {
                        return None;
                    };
                    let descriptors = &rule.read_with(&guard).descriptors;
                    Some((
                        rule.clone(),
                        descriptors
                            .font_family
                            .as_ref()
                            .map(|family| family.name.to_ascii_lowercase().to_string()),
                        descriptors.unicode_range.clone(),
                        crate::font_face_match::FaceDescriptors::from_descriptors(descriptors),
                        sheet_url.clone(),
                    ))
                })
                .collect()
        };
        for (rule, family, unicode_range, descriptors, sheet_url) in faces {
            let id = self.font_face_id(&rule, cssom_sheet);
            self.queue_font_face(
                crate::net::FontFaceLoadKey {
                    id,
                    rule,
                    sheet_url,
                    source_index: 0,
                    cssom_sheet,
                },
                node_id,
                family,
                unicode_range,
                descriptors,
            );
        }
    }

    /// Defers one rule's load. A rule with no `font-family` can never be used,
    /// so it settles as an error immediately instead of becoming a face
    /// (<https://drafts.csswg.org/css-fonts-4/#font-family-desc>).
    fn queue_font_face(
        &mut self,
        key: crate::net::FontFaceLoadKey,
        node_id: Option<NodeId>,
        family: Option<String>,
        unicode_range: Option<Vec<cssparser::UnicodeRange>>,
        descriptors: crate::font_face_match::FaceDescriptors,
    ) {
        let Some(family) = family else {
            self.record_font_face_settled(
                key.id,
                crate::font_face_events::FontFaceLoadStatus::Error,
                None,
            );
            return;
        };
        // A re-added or re-walked sheet replaces its old records.
        self.font_faces.retain(|face| face.key.id != key.id);
        self.font_faces.push(crate::net::FontFaceRecord {
            key,
            node_id,
            family,
            unicode_range,
            descriptors,
            started: false,
            failed: false,
        });
    }

    /// Defers the `@font-face` load of one rule the CSSOM inserted, which no
    /// sheet walk would find. It starts when the document uses the rule's
    /// family, like a rule parsed from a sheet
    /// (<https://drafts.csswg.org/css-fonts-4/#font-face-rule-processing>).
    pub(crate) fn load_font_face_rule(
        &mut self,
        rule: &ServoArc<Locked<FontFaceRule>>,
        sheet_url: Option<url::Url>,
        node_id: Option<NodeId>,
        cssom_sheet: u64,
    ) {
        let (family, unicode_range, descriptors) = {
            let guard = self.guard.read();
            let descriptors = &rule.read_with(&guard).descriptors;
            (
                descriptors
                    .font_family
                    .as_ref()
                    .map(|family| family.name.to_ascii_lowercase().to_string()),
                descriptors.unicode_range.clone(),
                crate::font_face_match::FaceDescriptors::from_descriptors(descriptors),
            )
        };
        let id = self.font_face_id(rule, cssom_sheet);
        self.queue_font_face(
            crate::net::FontFaceLoadKey {
                id,
                rule: rule.clone(),
                sheet_url,
                source_index: 0,
                cssom_sheet,
            },
            node_id,
            family,
            unicode_range,
            descriptors,
        );
    }

    /// Starts the deferred `@font-face` loads that rendered text needs.
    ///
    /// Text contributes the codepoints it renders together with its computed
    /// `font-style`, `font-weight` and `font-width`, grouped by every named
    /// family in its `font-family` list. A rule starts when font matching
    /// selects it for one of those combinations and its `unicode-range` covers
    /// one of that combination's codepoints
    /// (<https://drafts.csswg.org/css-fonts-4/#font-face-rule-processing>).
    /// Runs after box construction so `::before`/`::after` text nodes exist.
    pub(crate) fn load_used_font_faces(&mut self) {
        use crate::font_face_match::UsedFace;
        use style::values::computed::font::SingleFontFamily;

        // `FontFaceRecord::family` is already lowercased (see `queue_font_face`).
        let mut unstarted_families: HashSet<&str> = HashSet::new();
        for face in &self.font_faces {
            if !face.started && !face.failed {
                unstarted_families.insert(face.family.as_str());
            }
        }
        if unstarted_families.is_empty() {
            return;
        }

        // `UsedFace` derives neither `Eq` nor `Hash` (its fields wrap floats),
        // so runs are grouped by family in a map and matched within the family.
        let mut used: HashMap<&str, Vec<(UsedFace, HashSet<char>)>> = HashMap::new();
        for (_, node) in self.nodes.iter() {
            // A text node is styled by its parent; an input carries its own
            // text, which no child text node mirrors.
            let (style_node_id, content) = match &node.data {
                NodeData::Text(text) => {
                    let Some(parent) = node.parent else {
                        continue;
                    };
                    (parent, text.content.as_lossy_str())
                }
                NodeData::Element(element) => {
                    if element.text_input_data().is_none() {
                        continue;
                    }
                    (
                        node.id,
                        element.form_state().map_or("", FormControlState::value),
                    )
                }
                _ => continue,
            };
            if content.is_empty() {
                continue;
            }
            let Some(styles) = self.styles.primary_styles(style_node_id) else {
                continue;
            };
            let font = styles.get_font();
            let face = UsedFace {
                style: font.font_style,
                weight: font.font_weight,
                width: font.font_width,
            };
            if matches!(
                self.nodes[style_node_id].taffy_display(&self.styles),
                taffy::Display::None
            ) {
                continue;
            }
            let mut matching: SmallVec<[&str; 4]> = SmallVec::new();
            for family in font.font_family.families.iter() {
                let SingleFontFamily::FamilyName(name) = family else {
                    continue;
                };
                let name = name.name.as_str();
                let Some(&unstarted) = unstarted_families
                    .iter()
                    .find(|unstarted| name.eq_ignore_ascii_case(unstarted))
                else {
                    continue;
                };
                if !matching.contains(&unstarted) {
                    matching.push(unstarted);
                }
            }
            if matching.is_empty() {
                continue;
            }
            // Text inside a `display: none` subtree is not rendered, so it
            // cannot need the face either
            // (<https://drafts.csswg.org/css-display-4/#valdef-display-none>).
            let mut ancestor = Some(style_node_id);
            let mut displayed = true;
            while let Some(id) = ancestor {
                let Some(current) = self.nodes.get(id) else {
                    break;
                };
                if matches!(current.taffy_display(&self.styles), taffy::Display::None) {
                    displayed = false;
                    break;
                }
                ancestor = current.parent;
            }
            if !displayed {
                continue;
            }
            for family in matching {
                let runs = used.entry(family).or_default();
                match runs.iter_mut().find(|run| run.0 == face) {
                    Some((_, codepoints)) => codepoints.extend(content.chars()),
                    None => runs.push((face, content.chars().collect())),
                }
            }
        }
        if used.is_empty() {
            return;
        }

        // Font matching needs the whole family, including faces whose fetch
        // already started, so group the non-failed faces by family once.
        let mut family_faces: HashMap<&str, Vec<usize>> = HashMap::new();
        for (index, face) in self.font_faces.iter().enumerate() {
            if !face.failed {
                family_faces
                    .entry(face.family.as_str())
                    .or_default()
                    .push(index);
            }
        }

        let mut ready: Vec<usize> = Vec::new();
        for (family_name, runs) in &used {
            let Some(faces) = family_faces.get(*family_name) else {
                continue;
            };
            let descriptors: Vec<_> = faces
                .iter()
                .map(|&index| self.font_faces[index].descriptors.clone())
                .collect();
            for (run_face, codepoints) in runs {
                for position in crate::font_face_match::matching_faces(&descriptors, *run_face) {
                    let index = faces[position];
                    let face = &self.font_faces[index];
                    if !face.started && face.covers_any(codepoints) {
                        ready.push(index);
                    }
                }
            }
        }
        ready.sort_unstable();
        ready.dedup();

        for index in ready {
            self.font_faces[index].started = true;
            let face = self.font_faces[index].clone();
            self.load_font_face_sources(face.key, face.node_id);
        }
    }

    /// Starts the load of the `@font-face` rule `id` because script asked for
    /// it, whether or not rendered text uses the face
    /// (<https://drafts.csswg.org/css-font-loading/#dom-fontface-load>).
    /// Returns whether the document has a face for the rule: one inside a
    /// conditional group that does not apply has none.
    pub fn load_font_face(&mut self, id: crate::font_face_events::FontFaceId) -> bool {
        let Some(face) = self.font_faces.iter_mut().find(|face| face.key.id == id) else {
            return false;
        };
        if !face.started && !face.failed {
            face.started = true;
            let face = face.clone();
            self.load_font_face_sources(face.key, face.node_id);
        }
        true
    }

    /// Walks `key.rule`'s `src` list from `key.source_index`
    /// (<https://drafts.csswg.org/css-fonts-4/#src-desc>): a source that
    /// cannot name a font — a `local()` family (see
    /// [`crate::net::FontFaceSourceEntry`]), an unsupported format, an
    /// unresolvable url — is skipped, a `url()` source starts a fetch whose
    /// response re-enters this walk at the next index, and a list that runs
    /// out settles the rule as an error.
    fn load_font_face_sources(
        &mut self,
        key: crate::net::FontFaceLoadKey,
        node_id: Option<NodeId>,
    ) {
        // The list's length bounds the walk: an entry past the end means the
        // list ran out (<https://drafts.csswg.org/css-fonts-4/#src-desc>).
        let source_count = {
            let guard = self.guard.read();
            key.rule
                .read_with(&guard)
                .descriptors
                .src
                .as_ref()
                .map_or(0, |list| list.0.len())
        };
        for index in key.source_index..source_count {
            let source = {
                let guard = self.guard.read();
                crate::net::font_face_source(&key.rule, &guard, index)
            };
            let Some(source) = source else { continue };
            let crate::net::FontFaceSourceEntry::Url(url, format) = source;
            let overrides = {
                let guard = self.guard.read();
                crate::net::font_face_overrides(&key.rule, &guard)
            };
            let Some(overrides) = overrides else {
                // A rule with no family to alias the bytes under (an
                // unquoted generic keyword in `font-family`, which stylo
                // records as no family) cannot register a face from any
                // source: the rule settles as an error, rather than leaving a
                // face the embedder creates from it waiting forever
                // (<https://drafts.csswg.org/css-fonts-4/#font-family-desc>).
                self.record_font_face_settled(
                    key.id,
                    crate::font_face_events::FontFaceLoadStatus::Error,
                    None,
                );
                return;
            };
            self.set_font_face_loading(key.id);
            let font_key = crate::net::FontFaceLoadKey {
                source_index: index,
                ..key
            };
            let request = crate::net::stamped_request(url.clone(), self.abort_signal.as_ref())
                .kind(blitz_traits::net::RequestKind::Font)
                .style_sheet(font_key.sheet_url.clone());
            self.enqueue_resource_request(
                request,
                PendingResourceKind::FontFace {
                    node_id,
                    request_url: url,
                    key: font_key,
                    format,
                    overrides,
                },
            );
            return;
        }
        self.record_font_face_settled(
            key.id,
            crate::font_face_events::FontFaceLoadStatus::Error,
            None,
        );
    }

    pub fn load_resource(&mut self, res: ResourceLoadResponse) {
        self.pending_critical_resources.remove(&res.request_id);

        let resource = match res.result {
            Ok(resource) => resource,
            Err(_err) => {
                if let Some(key) = res.image_key.as_ref() {
                    let waiters = self.take_pending(key, res.request_id);
                    let final_url = res
                        .resolved_url
                        .as_deref()
                        .and_then(|url| Url::parse(url).ok());
                    for (node, image_type) in waiters {
                        if matches!(image_type, ImageType::Image) {
                            self.fail_image_request(node, final_url.clone());
                            self.notify_image_settled(node, ImageOutcome::Failed);
                        }
                    }
                }
                if let (Some(node), Some(generation)) = (res.node_id, res.object_generation)
                    && self.is_current_object_request(node, generation)
                {
                    let final_url = res
                        .resolved_url
                        .as_deref()
                        .and_then(|url| Url::parse(url).ok());
                    self.fail_image_request(node, final_url);
                    self.notify_image_settled(node, ImageOutcome::Failed);
                    self.mutate().reload_descendant_objects(node);
                }
                if let Some(key) = res.font_face {
                    self.load_font_face_sources(
                        crate::net::FontFaceLoadKey {
                            source_index: key.source_index + 1,
                            ..key
                        },
                        res.node_id,
                    );
                }

                return;
            }
        };

        match resource {
            Resource::Css(css) => {
                let node_id = res.node_id.unwrap();
                // A response that outlives the tree it was requested from has
                // no owner left to attach the sheet to. A document that is
                // rebuilt in place (`parsererror` for a non-well-formed XML
                // response, `document.open`) drops the old nodes, and node ids
                // are generation-checked, so a missing node can only be the
                // request's own owner: no surviving node can answer for it.
                // Installing on a reused slot instead would silently give an
                // unrelated element a sheet.
                let Some(node) = self.nodes.get(node_id) else {
                    return;
                };
                // A processing instruction accepts only the response of the
                // load its current data started. No entry means the data
                // stopped naming a sheet, so a late response installs nothing.
                if matches!(node.data, NodeData::ProcessingInstruction { .. })
                    && self.pi_stylesheet_requests.get(&node_id) != Some(&res.request_id)
                {
                    return;
                }
                self.record_sheet_images(&css.0, res.resolved_url.as_deref());
                self.add_stylesheet_for_node(css, node_id);
                let clean = res
                    .resolved_url
                    .as_deref()
                    .is_some_and(|resolved| stylesheet_response_origin_clean(&self.url, resolved));
                self.set_cssom_origin_clean(node_id, clean);
            }
            Resource::ImportedCss(import_rule, sheet) => {
                self.record_sheet_images(&sheet, res.resolved_url.as_deref());
                let mut guard = self.guard.write();
                import_rule.write_with(&mut guard).stylesheet =
                    style::stylesheets::import_rule::ImportSheet::Sheet(sheet.clone());
                drop(guard);
                self.stylist
                    .force_stylesheet_origins_dirty(style::stylesheets::OriginSet::all());
                // Fetch the fonts the imported sheet names, now that the rule
                // owns it (<https://drafts.csswg.org/css-fonts-4/#font-face-rule-processing>).
                // The sheet registers for CSSOM first, so the rules report
                // their outcomes at the address `CSSImportRule.styleSheet`
                // later hands script. The record carries the response's
                // origin-clean flag, the same one a directly loaded sheet
                // gets.
                let clean = res
                    .resolved_url
                    .as_deref()
                    .is_some_and(|resolved| stylesheet_response_origin_clean(&self.url, resolved));
                let imported = DocumentStyleSheet(sheet);
                let cssom_sheet = self.register_imported_cssom_sheet(&imported, clean);
                self.load_sheet_font_faces(&imported, None, cssom_sheet);
            }
            Resource::Image(_kind, width, height, image_data) => {
                // Create the ImageData and cache it
                let image = ImageData::Raster(RasterImageData::new(width, height, image_data));

                let final_url = res
                    .resolved_url
                    .as_deref()
                    .and_then(|url| Url::parse(url).ok());
                if let (Some(node), Some(generation)) = (res.node_id, res.object_generation) {
                    self.apply_object_image(node, generation, image, final_url, res.origin_clean);
                } else if let Some(key) = res.image_key.clone() {
                    self.apply_loaded_image(
                        &key,
                        res.request_id,
                        image,
                        final_url,
                        res.origin_clean,
                    );
                }
            }
            #[cfg(feature = "svg")]
            Resource::Svg(_kind, svg) => {
                // Create the ImageData and cache it
                let image = ImageData::Svg(svg);

                let final_url = res
                    .resolved_url
                    .as_deref()
                    .and_then(|url| Url::parse(url).ok());
                if let (Some(node), Some(generation)) = (res.node_id, res.object_generation) {
                    self.apply_object_image(node, generation, image, final_url, res.origin_clean);
                } else if let Some(key) = res.image_key.clone() {
                    self.apply_loaded_image(
                        &key,
                        res.request_id,
                        image,
                        final_url,
                        res.origin_clean,
                    );
                }
            }
            Resource::Font(bytes, overrides) => {
                let font = Blob::new(Arc::new(bytes));

                // Build a `FontInfoOverride` from the `@font-face` descriptors
                // captured during stylesheet parsing. Without this, parley
                // reads the family name from the TTF's own metadata, which
                // means CSS `font-family: 'Avenir Book'` won't match a font
                // file that internally identifies as `Avenir 45 Book`. fontique takes one
                // weight and one style, so a range registers as its lowest.
                let unicode_range = overrides
                    .descriptors
                    .unicode_range
                    .map(parley::fontique::UnicodeRangeSet::new);
                let info_override = parley::fontique::FontInfoOverride {
                    family_name: overrides.family_name.as_deref(),
                    weight: overrides.descriptors.weight.map(|(min, _)| min),
                    style: overrides.descriptors.style.map(|(min, _)| min),
                    width: overrides.descriptors.width.map(|(min, _)| min),
                    unicode_range: unicode_range.as_ref(),
                    ..Default::default()
                };

                let mut global_font_ctx = self.font_ctx.lock().unwrap();
                let families = global_font_ctx
                    .collection
                    .register_fonts(font.clone(), Some(info_override))
                    .len();
                drop(global_font_ctx);

                if families == 0 {
                    // A source whose bytes register no face is a failed
                    // source: the rule moves to its next source, and settles
                    // as an error when the list runs out
                    // (<https://drafts.csswg.org/css-fonts-4/#src-desc>).
                    if let Some(key) = res.font_face {
                        self.load_font_face_sources(
                            crate::net::FontFaceLoadKey {
                                source_index: key.source_index + 1,
                                ..key
                            },
                            res.node_id,
                        );
                    }
                    return;
                }
                if let Some(key) = res.font_face {
                    self.record_font_face_settled(
                        key.id,
                        crate::font_face_events::FontFaceLoadStatus::Loaded,
                        res.resolved_url,
                    );
                }

                // Font-relative CSS units can have been computed with the fallback face.
                if let Some(root_id) = self.try_root_element().map(|root| root.id) {
                    self.set_restyle_hint(root_id, RestyleHint::recascade_subtree());
                }
                // A font arrival changes the fonts inline layouts can use.
                // Defer invalidation to the start of the next resolve pass so
                // a batch of arrivals shares one invalidation.
                self.font_invalidation_pending = true;
            }
            Resource::None => {
                // Do nothing
            }
        }
    }

    /// Cache a loaded image and apply it to all nodes waiting on it
    /// (`<img>` elements, `background-image` layers and `mask-image` layers).
    fn apply_loaded_image(
        &mut self,
        key: &ImageKey,
        request_id: usize,
        image: ImageData,
        final_url: Option<Url>,
        origin_clean: bool,
    ) {
        let waiting_nodes = self.take_pending(key, request_id);

        self.image_cache.entry(key.url.clone()).or_default().insert(
            key.crossorigin,
            CachedImage::new(image.clone(), final_url.clone(), origin_clean),
        );

        for (node_id, image_type) in waiting_nodes {
            match image_type {
                ImageType::Image => {
                    if self.get_node(node_id).is_none()
                        || !self
                            .image_requests
                            .get(&node_id)
                            .is_some_and(|request| request.key.as_ref() == Some(key))
                    {
                        continue;
                    }
                    let node = &mut self.nodes[node_id];
                    let element = node.element_data_mut().unwrap();
                    element.special_data = SpecialElementData::Image(Box::new(image.clone()));

                    self.layout.clear_layout_cache(node_id);
                    self.insert_damage(node_id, ALL_DAMAGE);
                    if let Some(request) = self.image_requests.get_mut(&node_id) {
                        request.status = ImageRequestStatus::Loaded;
                        request.final_url = final_url.clone();
                        request.origin_clean = origin_clean;
                    }
                    self.notify_image_settled(node_id, ImageOutcome::Loaded);
                }
                ImageType::Background(idx) | ImageType::Mask(idx) | ImageType::Content(idx) => {
                    if !self.nodes.contains_key(node_id) {
                        continue;
                    }
                    let layer_image = self.styles.get_mut(node_id).and_then(|slot| {
                        let images = match image_type {
                            ImageType::Background(_) => &mut slot.background_images,
                            ImageType::Mask(_) => &mut slot.mask_images,
                            ImageType::Content(_) => &mut slot.content_images,
                            ImageType::Image => unreachable!(),
                        };
                        images.get_mut(idx)
                    });
                    // A restyle can reuse this layer index for a different URL mid-fetch.
                    if let Some(Some(layer_image)) = layer_image
                        && layer_image.url.as_str() == key.url.as_str()
                    {
                        layer_image.status = Status::Ok;
                        layer_image.image = image.clone();
                    }
                }
            }
        }
    }

    fn is_current_object_request(&self, node: NodeId, generation: u64) -> bool {
        self.image_requests
            .get(&node)
            .is_some_and(|request| request.generation == generation)
    }

    /// The object now represents its image, so its fallback descendants are no
    /// longer shown
    /// (<https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-object-element>).
    fn apply_object_image(
        &mut self,
        node_id: NodeId,
        generation: u64,
        image: ImageData,
        final_url: Option<Url>,
        origin_clean: bool,
    ) {
        if !self.is_current_object_request(node_id, generation) {
            return;
        }
        let node = &mut self.nodes[node_id];
        if let Some(element) = node.element_data_mut() {
            element.special_data = SpecialElementData::Image(Box::new(image));
        }
        self.layout.clear_layout_cache(node_id);
        self.insert_damage(node_id, ALL_DAMAGE);
        if let Some(request) = self.image_requests.get_mut(&node_id) {
            request.status = ImageRequestStatus::Loaded;
            request.final_url = final_url;
            request.origin_clean = origin_clean;
        }
        self.notify_image_settled(node_id, ImageOutcome::Loaded);
    }

    /// Marks one `<img>`'s request broken: the delivery failed and nothing
    /// replaced the request while it was in flight. `final_url` is the
    /// response URL when one arrived (a decode failure), so `currentSrc` still
    /// reports it (<https://html.spec.whatwg.org/multipage/embedded-content.html#dom-img-currentsrc>).
    fn fail_image_request(&mut self, node: NodeId, final_url: Option<Url>) {
        if let Some(request) = self.image_requests.get_mut(&node) {
            request.status = ImageRequestStatus::Failed;
            request.final_url = final_url;
            request.origin_clean = false;
        }
    }

    /// Snapshot the node's pre-mutation state (element state and attributes) ahead of
    /// an attribute mutation, so that the next style traversal can diff selector matches
    /// then-vs-now and invalidate the affected elements. `attr` is the attribute about to
    /// change; it is recorded as changed even if the element does not have it yet.
    pub fn snapshot_node(&mut self, node_id: NodeId, attr: &LocalName) {
        self.snapshot_node_impl(node_id, Some(attr))
    }

    /// Snapshot only the node's pre-change [`ElementState`] ahead of a state change
    /// (hover/focus/active/etc). Cheaper than [`Self::snapshot_node`] as it does not
    /// copy attributes or trigger attribute/class/id invalidation work.
    pub fn snapshot_node_state_only(&mut self, node_id: NodeId) {
        self.snapshot_node_impl(node_id, None)
    }

    fn snapshot_node_impl(&mut self, node_id: NodeId, changed_attr: Option<&LocalName>) {
        // Do not snapshot nodes that have never been styled. A snapshot records an element's
        // pre-mutation state so a restyle can diff selector matches then-vs-now. An element
        // that has never been styled has no "then" to diff against. Snapshotting it anyway
        // makes Stylo's invalidation unwrap its (absent) primary style and panic.
        if !self.styles.has_primary_styles(node_id) {
            return;
        }

        let opaque_node_id = self.nodes[node_id].opaque();
        if let Some(slot) = self.styles.get_mut(node_id) {
            slot.has_snapshot = true;
            slot.snapshot_handled
                .store(false, std::sync::atomic::Ordering::SeqCst);
        }
        // The style traversal only reaches a snapshot below dirty ancestors, and
        // the flush discards the snapshots it did not reach.
        self.mark_ancestors_dirty(node_id);
        self.has_changes = true;

        // A snapshot records the element's state/attributes as they were *before the first
        // mutation* since the last style flush (matching Gecko's ServoElementSnapshot
        // semantics): state is captured at most once, and attributes are captured at most
        // once, but a state-only snapshot is upgraded to also capture attributes if an
        // attribute mutation follows.
        let needs_attrs = changed_attr.is_some()
            && self
                .snapshots
                .get_mut(&opaque_node_id)
                .is_none_or(|snapshot| snapshot.attrs.is_none());

        let (attrs, changed_attrs) = if needs_attrs {
            let node = &self.nodes[node_id];
            let attrs: Option<Vec<_>> = node.attrs().map(|attrs| {
                attrs
                    .iter()
                    .map(|attr| {
                        let ident = AttrIdentifier {
                            local_name: GenericAtomIdent(attr.name.local.clone()),
                            name: GenericAtomIdent(attr.name.local.clone()),
                            namespace: GenericAtomIdent(attr.name.ns.clone()),
                            prefix: None,
                        };

                        let value_str = attr.value.as_lossy_str();
                        let value = if attr.name.local == local_name!("id") {
                            AttrValue::Atom(Atom::from(value_str))
                        } else if attr.name.local == local_name!("class") {
                            let classes =
                                value_str.split_ascii_whitespace().map(Atom::from).collect();
                            AttrValue::TokenList(OnceLock::from(value_str.to_owned()), classes)
                        } else {
                            AttrValue::String(value_str.to_owned())
                        };

                        (ident, value)
                    })
                    .collect()
            });

            let mut changed_attrs: Vec<_> = attrs
                .as_ref()
                .map(|attrs| attrs.iter().map(|attr| attr.0.name.clone()).collect())
                .unwrap_or_default();
            if let Some(attr) = changed_attr
                && !changed_attrs.iter().any(|name| name.0 == *attr)
            {
                changed_attrs.push(GenericAtomIdent(attr.clone()));
            }

            (attrs, changed_attrs)
        } else {
            (None, Vec::new())
        };

        if let Some(snapshot) = self.snapshots.get_mut(&opaque_node_id) {
            // The existing snapshot's state is preserved: it records the state before
            // the *first* change since the last style flush.
            if needs_attrs {
                snapshot.attrs = attrs;
                snapshot.changed_attrs = changed_attrs;
                snapshot.flags.insert(
                    SnapshotFlags::CLASS_CHANGED
                        | SnapshotFlags::ID_CHANGED
                        | SnapshotFlags::OTHER_ATTRIBUTES_CHANGED,
                );
            } else if let Some(attr) = changed_attr
                && !snapshot.changed_attrs.iter().any(|name| name.0 == *attr)
            {
                snapshot.changed_attrs.push(GenericAtomIdent(attr.clone()));
            }
        } else {
            self.snapshots.insert(
                opaque_node_id,
                ServoElementSnapshot {
                    state: Some(*self.nodes[node_id].element_state()),
                    attrs,
                    changed_attrs,
                    flags: if needs_attrs {
                        SnapshotFlags::CLASS_CHANGED
                            | SnapshotFlags::ID_CHANGED
                            | SnapshotFlags::OTHER_ATTRIBUTES_CHANGED
                    } else {
                        SnapshotFlags::empty()
                    },
                },
            );
        }
    }

    /// Returns whether any style rule depends on any of the given [`ElementState`] bits.
    /// If not, changing those bits cannot affect styling and snapshotting can be skipped.
    pub fn style_depends_on_state(&self, state: ElementState) -> bool {
        self.stylist.iter_origins().any(|(data, _)| {
            data.has_state_dependency(state) || data.has_nth_of_state_dependency(state)
        })
    }

    /// Apply a state change (hover/focus/active/etc affecting the given [`ElementState`]
    /// bits) to a node, taking a state-only snapshot beforehand if any style rule
    /// depends on those bits.
    pub fn snapshot_node_and(
        &mut self,
        node_id: NodeId,
        state: ElementState,
        cb: impl FnOnce(&mut Node),
    ) {
        if self.style_depends_on_state(state) {
            self.snapshot_node_state_only(node_id);
        }
        cb(&mut self.nodes[node_id]);
        // `:has()` matches against the subtree below its anchor, so a state
        // change below an anchor invalidates the rules keyed on it even though
        // the changed element keeps its own hint.
        self.restyle_relative_selector_anchors(node_id);
    }

    /// Restyle every `:has()` anchor above `node_id`. A relative selector
    /// matches against the whole subtree below its anchor, and this engine's
    /// restyle hints only flow downwards, so a change anywhere below the anchor
    /// must hint the anchor's subtree itself. The anchor carries
    /// `ANCHORS_RELATIVE_SELECTOR` when `:has()` is the rule's subject and
    /// `ANCHORS_RELATIVE_SELECTOR_NON_SUBJECT` when it is not
    /// (<https://drafts.csswg.org/selectors/#relational>). Servo stores the
    /// finer-grained invalidation maps this engine does not have, so the hinted
    /// subtree is the correctness fallback rather than the fast path.
    pub(crate) fn restyle_relative_selector_anchors(&mut self, node_id: NodeId) {
        let mut current = Some(node_id);
        while let Some(id) = current {
            let node = &mut self.nodes[id];
            current = node.parent;
            // Selector flags live on element, anonymous-block, and document
            // nodes; the document takes the flags its root element's selectors
            // deposit (`apply_selector_flags`'s `for_parent()` half). A shadow
            // root or a fragment has none.
            if !matches!(
                node.data,
                NodeData::Element(_) | NodeData::AnonymousBlock(_) | NodeData::Document(_)
            ) {
                continue;
            }
            if self.styles.selector_flags(id).is_some_and(|flags| {
                flags.get().intersects(
                    ElementSelectorFlags::ANCHORS_RELATIVE_SELECTOR
                        | ElementSelectorFlags::ANCHORS_RELATIVE_SELECTOR_NON_SUBJECT,
                )
            }) {
                self.set_restyle_hint(id, RestyleHint::restyle_subtree());
            }
        }
    }

    /// Applies HTML's "update the target element" for `fragment`, already
    /// percent-decoded: the first element in tree order whose ID is the
    /// fragment, or failing that the first `a` whose `name` is. The previously
    /// targeted element loses [`ElementState::URLTARGET`] in the same pass, and
    /// each element is snapshotted first so the cascade invalidates exactly the
    /// rules that read it
    /// (<https://html.spec.whatwg.org/multipage/browsing-the-web.html#scroll-to-fragid>,
    /// <https://drafts.csswg.org/selectors-4/#the-target-pseudo>).
    pub fn set_url_target(&mut self, fragment: Option<&str>) {
        if let Some(previous) = self.url_target.take() {
            self.snapshot_node_and(previous, ElementState::URLTARGET, |node| {
                if let Some(element) = node.element_data_mut() {
                    element.element_state.remove(ElementState::URLTARGET);
                }
            });
            self.mark_ancestors_dirty(previous);
            self.has_changes = true;
        }
        let Some(fragment) = fragment.filter(|fragment| !fragment.is_empty()) else {
            return;
        };
        let Some(target) = self.find_url_target(fragment) else {
            return;
        };
        self.snapshot_node_and(target, ElementState::URLTARGET, |node| {
            if let Some(element) = node.element_data_mut() {
                element.element_state.insert(ElementState::URLTARGET);
            }
        });
        self.mark_ancestors_dirty(target);
        self.url_target = Some(target);
        self.has_changes = true;
    }

    /// The element a fragment names: its ID first, then an `a` element whose
    /// `name` matches, both in tree order
    /// (<https://html.spec.whatwg.org/multipage/browsing-the-web.html#scroll-to-fragid>).
    fn find_url_target(&self, fragment: &str) -> Option<NodeId> {
        if let Some(id) = self.get_element_by_id(fragment) {
            return Some(id);
        }
        let mut stack = vec![self.root_node_id];
        while let Some(current) = stack.pop() {
            let node = self.get_node(current)?;
            if let Some(element) = node.element_data()
                && element.name.local.as_str() == "a"
                && element
                    .attr(local_name!("name"))
                    .is_some_and(|name| name == fragment)
            {
                return Some(current);
            }
            stack.extend(node.children_iter(&self.nodes).rev());
        }
        None
    }

    pub fn hit(&self, x: f32, y: f32) -> Option<HitResult> {
        self.root_node().first_element_child(&self.nodes)?;
        let scroll = self.viewport_scroll();
        self.fragment_tree.hit(
            &self.nodes,
            &self.styles,
            &self.layout,
            x + scroll.x as f32,
            y + scroll.y as f32,
        )
    }

    /// The topmost element at viewport coordinates (x, y), or `None` if the point
    /// is outside the viewport. Anonymous boxes and text nodes are resolved to
    /// their nearest element; a point over the background hits the root element.
    ///
    /// This implements the hit-testing semantics of `document.elementFromPoint()`.
    /// Hit testing consults layout, so [`resolve`](Self::resolve_frame) should be called
    /// before this method to ensure layout is up to date.
    pub fn element_from_point(&self, x: f32, y: f32) -> Option<NodeId> {
        let viewport = self.viewport();
        let (viewport_width, viewport_height) = viewport.logical_size();
        if !(0.0..=viewport_width).contains(&x) || !(0.0..=viewport_height).contains(&y) {
            return None;
        }

        let Some(hit) = self.hit(x, y) else {
            // The point is within the viewport but over no box: the root element
            // (which covers the viewport in an HTML document) is the hit target
            return self.try_root_element().map(|root| root.id);
        };

        // Resolve anonymous boxes / pseudo-elements, then text nodes, to elements
        self.hit_element(hit.node_id)
    }

    /// All elements at viewport coordinates (x, y) in paint order, topmost
    /// first, as for `document.elementsFromPoint()`.
    ///
    /// The list is the hit-test walk's whole output rather than the topmost
    /// element plus its ancestors: two overlapping siblings are both under the
    /// point, and paint order decides which comes first
    /// (<https://drafts.csswg.org/cssom-view/#dom-document-elementsfrompoint>).
    /// As with [`element_from_point`](Self::element_from_point), layout should
    /// be resolved before calling this method.
    pub fn elements_from_point(&self, x: f32, y: f32) -> Vec<NodeId> {
        let viewport = self.viewport();
        let (viewport_width, viewport_height) = viewport.logical_size();
        if x < 0.0 || y < 0.0 || x > viewport_width || y > viewport_height {
            return Vec::new();
        }
        if self.root_node().first_element_child(&self.nodes).is_none() {
            return Vec::new();
        }

        let scroll = self.viewport_scroll();
        let mut collector = crate::node::HitCollector::all();
        if let Some(root) = self.fragment_tree.root() {
            self.fragment_tree.hit_inner(
                &self.nodes,
                &self.styles,
                &self.layout,
                root,
                taffy::Point {
                    x: x + scroll.x as f32,
                    y: y + scroll.y as f32,
                },
                &mut collector,
            );
        }
        let hits = collector.into_hits();
        if hits.is_empty() {
            // The point is within the viewport but over no box: the root
            // element covers the viewport in an HTML document, so it is the
            // only element under the point
            // (<https://drafts.csswg.org/cssom-view/#dom-document-elementsfrompoint>).
            return self
                .try_root_element()
                .map(|root| root.id)
                .into_iter()
                .collect();
        }

        let mut element_ids = Vec::new();
        for hit in hits {
            let Some(element) = self.hit_element(hit.node_id) else {
                continue;
            };
            // A text run and its inline ancestor, or a box and its ancestor,
            // both lie under the point; the list names each element once, at
            // its topmost box.
            if !element_ids.contains(&element) {
                element_ids.push(element);
            }
        }
        element_ids
    }

    /// The element a hit result names: an anonymous box or pseudo-element
    /// resolves to its nearest real ancestor, a text node to the element that
    /// contains it.
    fn hit_element(&self, node_id: NodeId) -> Option<NodeId> {
        let mut node_id = self.nearest_non_anonymous_ancestor(node_id)?;
        loop {
            let node = self.get_node(node_id)?;
            if node.is_element() {
                return Some(node_id);
            }
            node_id = node.parent?;
        }
    }

    /// Walk up the tree to the nearest DOM node whose id is stable across
    /// box-tree reconstruction, so canonicalized interaction state never goes
    /// stale.
    ///
    /// Layout-generated nodes (anonymous blocks and `::before`/`::after`
    /// pseudo-elements, both stored as anonymous blocks) get new ids on every
    /// reconstruction, so we skip any anonymous node *and* a non-anonymous node
    /// whose parent is anonymous (the pseudo's text content). The first
    /// non-anonymous node with a non-anonymous parent is a real DOM node; the
    /// root element's `Document` parent guarantees termination.
    ///
    /// Returns `None` if `node_id` (or an ancestor) no longer exists.
    pub fn nearest_non_anonymous_ancestor(&self, node_id: NodeId) -> Option<NodeId> {
        // Recurse up the tree keeping a window of the current node and its
        // parent, advancing one step per iteration so each node is looked up
        // exactly once.
        let mut node = self.get_node(node_id)?;
        loop {
            let parent = match node.parent {
                Some(parent_id) => self.get_node(parent_id)?,
                None => return Some(node.id),
            };
            if !node.is_anonymous() && !parent.is_anonymous() {
                return Some(node.id);
            }
            node = parent;
        }
    }

    pub fn clear_focus(&mut self) {
        if let Some(id) = self.focus_node_id {
            self.snapshot_node_and(id, ElementState::FOCUS | ElementState::FOCUSRING, |node| {
                if let Some(data) = node.element_data_mut() {
                    data.element_state
                        .remove(ElementState::FOCUS | ElementState::FOCUSRING);
                }
            });
            self.mark_ancestors_dirty(id);
            for &ancestor in self.node_element_ancestors(id).iter() {
                self.snapshot_node_and(ancestor, ElementState::FOCUS_WITHIN, |node| {
                    if let Some(data) = node.element_data_mut() {
                        data.element_state.remove(ElementState::FOCUS_WITHIN);
                    }
                });
                self.mark_ancestors_dirty(ancestor);
            }
            self.focus_node_id = None;
            self.request_redraw();
        }
    }

    pub fn set_focus_to(&mut self, focus_node_id: NodeId) -> bool {
        self.set_focus_to_with_source(focus_node_id, FocusSource::Script)
    }

    pub fn set_focus_to_with_source(&mut self, focus_node_id: NodeId, source: FocusSource) -> bool {
        let Some(focus_node_id) = self.nearest_non_anonymous_ancestor(focus_node_id) else {
            return false;
        };
        let focus_visible = match source {
            FocusSource::Keyboard | FocusSource::Script => true,
            FocusSource::Pointer => self.nodes[focus_node_id]
                .element_data()
                .is_some_and(|el| el.text_input_data().is_some()),
        };
        if Some(focus_node_id) == self.focus_node_id {
            let has_ring = self.nodes[focus_node_id]
                .element_state()
                .contains(ElementState::FOCUSRING);
            if has_ring != focus_visible {
                self.snapshot_node_and(focus_node_id, ElementState::FOCUSRING, |node| {
                    if let Some(data) = node.element_data_mut() {
                        data.element_state
                            .set(ElementState::FOCUSRING, focus_visible);
                    }
                });
                self.mark_ancestors_dirty(focus_node_id);
            }
            return false;
        }
        if !self.nodes[focus_node_id].flags.is_in_document() {
            return false;
        }

        let old_focus_node_id = self.focus_node_id;
        if let Some(id) = old_focus_node_id {
            self.snapshot_node_and(id, ElementState::FOCUS | ElementState::FOCUSRING, |node| {
                if let Some(data) = node.element_data_mut() {
                    data.element_state
                        .remove(ElementState::FOCUS | ElementState::FOCUSRING);
                }
            });
            self.mark_ancestors_dirty(id);
        }

        self.snapshot_node_and(
            focus_node_id,
            ElementState::FOCUS | ElementState::FOCUSRING,
            |node| {
                if let Some(data) = node.element_data_mut() {
                    data.element_state.insert(ElementState::FOCUS);
                    data.element_state
                        .set(ElementState::FOCUSRING, focus_visible);
                }
            },
        );
        self.mark_ancestors_dirty(focus_node_id);

        let old_node_path = self.maybe_node_element_ancestors(self.focus_node_id);
        let new_node_path = self.node_element_ancestors(focus_node_id);
        let same_count = old_node_path
            .iter()
            .zip(&new_node_path)
            .take_while(|(o, n)| o == n)
            .count();
        for &id in old_node_path.iter().skip(same_count) {
            self.snapshot_node_and(id, ElementState::FOCUS_WITHIN, |node| {
                if let Some(data) = node.element_data_mut() {
                    data.element_state.remove(ElementState::FOCUS_WITHIN);
                }
            });
            self.mark_ancestors_dirty(id);
        }
        for &id in new_node_path.iter().skip(same_count) {
            self.snapshot_node_and(id, ElementState::FOCUS_WITHIN, |node| {
                if let Some(data) = node.element_data_mut() {
                    data.element_state.insert(ElementState::FOCUS_WITHIN);
                }
            });
            self.mark_ancestors_dirty(id);
        }

        self.focus_node_id = Some(focus_node_id);
        self.has_changes = true;
        self.request_redraw();
        true
    }

    /// Move an element state from the chain that has it to `new_chain`, both
    /// outermost first. Nodes of the old chain may be detached or gone by now.
    fn move_state_along(
        &mut self,
        old_chain: &[NodeId],
        new_chain: &[NodeId],
        state: ElementState,
        set: fn(&mut NodeTree, NodeId),
        clear: fn(&mut NodeTree, NodeId),
    ) {
        let shared = old_chain
            .iter()
            .zip(new_chain)
            .take_while(|(old, new)| old == new)
            .count();
        let cleared = old_chain[shared..].iter().map(|&id| (id, clear));
        let marked = new_chain[shared..].iter().map(|&id| (id, set));
        for (id, apply) in cleared.chain(marked) {
            let Some(node) = self.nodes.get(id) else {
                continue;
            };
            if node.flags.is_in_document() {
                if self.style_depends_on_state(state) {
                    self.snapshot_node_state_only(id);
                }
                apply(&mut self.nodes, id);
                self.mark_ancestors_dirty(id);
                self.restyle_relative_selector_anchors(id);
            } else {
                apply(&mut self.nodes, id);
                self.mark_ancestors_dirty(id);
            }
        }
    }

    /// Make the hovered node the active one. Returns whether there is one.
    pub fn active_node(&mut self) -> bool {
        let Some(hover_node_id) = self.get_hover_node_id() else {
            return false;
        };
        self.set_active_node(hover_node_id);
        true
    }

    /// Make `node_id` and its flat-tree ancestors match `:active`.
    pub fn set_active_node(&mut self, node_id: NodeId) {
        if self.active_node_id == Some(node_id) {
            return;
        }

        debug_assert!(
            self.get_node(node_id)
                .is_some_and(|node| !node.is_anonymous()),
            "interaction state must reference DOM nodes, not layout-generated nodes"
        );

        let old_chain = std::mem::take(&mut self.active_chain);
        let new_chain = self.flat_tree_element_ancestors(Some(node_id));
        self.move_state_along(
            &old_chain,
            &new_chain,
            ElementState::ACTIVE,
            NodeTree::active,
            NodeTree::unactive,
        );
        self.active_chain = new_chain;
        self.active_node_id = Some(node_id);
    }

    pub fn unactive_node(&mut self) -> bool {
        let old_chain = std::mem::take(&mut self.active_chain);
        self.move_state_along(
            &old_chain,
            &[],
            ElementState::ACTIVE,
            NodeTree::active,
            NodeTree::unactive,
        );
        self.active_node_id.take().is_some()
    }

    pub fn set_hover_to(&mut self, x: f32, y: f32) -> bool {
        self.last_client_pointer_position = Some(taffy::Point { x, y });
        if let Some(target) = self.hover_override {
            return self.set_hover_node(Some(target), false);
        }

        let hit = self.hit(x, y);
        let hit_node_id = hit.map(|hit| hit.node_id);
        let new_is_text = hit.map(|hit| hit.is_text).unwrap_or(false);

        self.set_hover_node(hit_node_id, new_is_text)
    }

    // https://w3c.github.io/pointerevents/#setting-pointer-capture
    pub fn set_hover_override(&mut self, target: Option<NodeId>) {
        self.hover_override = target;
        if let Some(pos) = self.last_client_pointer_position {
            self.set_hover_to(pos.x, pos.y);
        }
    }

    fn set_hover_node(&mut self, hit_node_id: Option<NodeId>, is_text: bool) -> bool {
        let hover_node_id = hit_node_id.and_then(|id| self.nearest_non_anonymous_ancestor(id));

        self.hover_hit_node_id = hit_node_id;
        self.hover_node_is_text = is_text;

        let new_chain = self.flat_tree_element_ancestors(hover_node_id);
        let node_changed = hover_node_id != self.hover_node_id;
        if !node_changed && new_chain == self.hover_chain {
            return false;
        }

        let old_chain = std::mem::take(&mut self.hover_chain);
        self.move_state_along(
            &old_chain,
            &new_chain,
            ElementState::HOVER,
            NodeTree::hover,
            NodeTree::unhover,
        );
        self.hover_chain = new_chain;
        self.hover_node_id = hover_node_id;

        self.request_redraw();

        node_changed
    }

    pub fn clear_hover(&mut self) -> bool {
        self.last_client_pointer_position = None;
        self.hover_hit_node_id = None;

        let old_chain = std::mem::take(&mut self.hover_chain);
        self.move_state_along(
            &old_chain,
            &[],
            ElementState::HOVER,
            NodeTree::hover,
            NodeTree::unhover,
        );
        if self.hover_node_id.take().is_none() {
            return false;
        }
        self.hover_node_is_text = false;

        self.request_redraw();

        true
    }

    pub fn hover_refresh_pending(&self) -> bool {
        self.hover_refresh_pending && self.last_client_pointer_position.is_some()
    }

    pub fn refresh_hover(&mut self) -> bool {
        self.hover_refresh_pending = false;
        let Some(pos) = self.last_client_pointer_position else {
            return false;
        };
        self.set_hover_to(pos.x, pos.y)
    }

    pub fn get_hover_node_id(&self) -> Option<NodeId> {
        self.hover_node_id
    }

    pub fn set_viewport(&mut self, viewport: Viewport) {
        let changes = DeviceChanges::from_viewports(&self.viewport, &viewport);
        self.viewport = viewport;
        self.queue_device_changes(changes);
    }

    /// Returns the current CSS media type used to evaluate `@media` rules.
    pub fn media_type(&self) -> &MediaType {
        &self.media_type
    }

    /// Sets the CSS media type used to evaluate `@media` rules (e.g. `screen` or `print`)
    /// and queues a stylist device rebuild so updated rules apply on the next restyle.
    pub fn set_media_type(&mut self, media_type: MediaType) {
        if self.media_type == media_type {
            return;
        }
        self.media_type = media_type;
        self.queue_device_changes(DeviceChanges::MEDIA_TYPE);
    }

    pub fn viewport(&self) -> &Viewport {
        &self.viewport
    }

    pub fn viewport_mut(&mut self) -> ViewportMut<'_> {
        ViewportMut::new(self)
    }

    pub fn zoom_by(&mut self, increment: f32) {
        *self.viewport_mut().zoom_mut() += increment;
    }

    pub fn zoom_to(&mut self, zoom: f32) {
        *self.viewport_mut().zoom_mut() = zoom;
    }

    pub fn get_viewport(&self) -> Viewport {
        self.viewport.clone()
    }

    /// Returns whether incremental layout is currently enabled for this document.
    ///
    /// Both modes run the same style → damage → box construction → layout
    /// pipeline. In incremental mode only nodes carrying `RestyleDamage` (from
    /// mutations or restyles) are reconstructed and have their layout caches
    /// cleared; in non-incremental mode every node is marked damaged at the
    /// start of each `resolve`, so everything is rebuilt each frame.
    pub fn incremental_layout(&self) -> bool {
        self.incremental_layout
    }

    /// Enables or disables incremental layout for this document.
    ///
    /// Disabling it does not switch to a separate code path: all nodes are
    /// simply treated as damaged on every `resolve` (see [`Self::incremental_layout`]).
    pub fn set_incremental_layout(&mut self, enabled: bool) {
        self.incremental_layout = enabled;
    }

    pub fn frame_time(&self) -> Timestamp {
        self.frame_time
    }

    /// Start a new frame at `now` (on the same clock as the document's
    /// [`time_origin`](Self::time_origin)) without resolving. Followed by
    /// [`resolve_at_frame_time`](Self::resolve_at_frame_time), this is equivalent to
    /// [`resolve_frame`](Self::resolve_frame).
    pub fn set_frame_time(&mut self, now: Timestamp) {
        debug_assert!(
            now >= self.frame_time,
            "set_frame_time called with a time before the current frame"
        );
        self.frame_time = now;
    }

    /// The time the document was created, on the embedder's clock
    pub fn time_origin(&self) -> Timestamp {
        self.time_origin
    }

    /// Move the document onto another clock whose current time is `now`, keeping the time
    /// elapsed on the document's timeline.
    ///
    /// For documents which join an embedder whose clock is already running (e.g. a page
    /// loaded into a browser tab, or a replacement document), so that animations started
    /// before they joined aren't fast-forwarded by the embedder's uptime.
    pub fn rebase_clock(&mut self, now: Timestamp) {
        let elapsed = self.frame_time - self.time_origin;
        self.time_origin = Timestamp::from_duration(now.since_origin().saturating_sub(elapsed));
        self.frame_time = now;
    }

    /// The current time of the document's animation timeline, in seconds
    pub(crate) fn animation_time(&self) -> f64 {
        self.frame_elapsed().as_secs_f64()
    }

    /// Frame time relative to the document origin, so animation state survives a clock rebase.
    pub(crate) fn frame_elapsed(&self) -> Duration {
        self.frame_time - self.time_origin
    }

    pub fn is_animating(&self) -> bool {
        self.has_canvas | self.has_active_animations | self.scroll_animations.is_animating()
    }

    /// Whether a CSS animation or transition is still ticking and can reach
    /// its end, so the embedder owes the document a rendering opportunity each
    /// frame until it settles. An infinite animation never settles, so it is
    /// excluded: a host that treated it as pending work would never reach
    /// quiescence, and a page that wants frames for it asks with
    /// `requestAnimationFrame`. Unlike [`Self::is_animating`] this also
    /// excludes a canvas and a subdocument, which do not need a style resolve
    /// to advance (<https://drafts.csswg.org/css-animations-1/#events>).
    pub fn has_finishing_css_animations(&self) -> bool {
        if !self.has_active_animations {
            return false;
        }
        let sets = self.animations.sets.read();
        sets.values().any(|set| {
            set.transitions.iter().any(|transition| {
                matches!(
                    transition.state,
                    style::animation::AnimationState::Pending
                        | style::animation::AnimationState::Running
                )
            }) || set.animations.iter().any(|animation| {
                matches!(
                    animation.state,
                    style::animation::AnimationState::Pending
                        | style::animation::AnimationState::Running
                ) && matches!(
                    animation.iteration_state,
                    style::animation::KeyframesIterationState::Finite(_, _)
                )
            })
        })
    }

    /// Whether `node_id` currently has any running or pending CSS animations or
    /// transitions (excluding pseudo-elements).
    ///
    /// Reflects the state as of the last style resolve (call
    /// [`resolve_at_frame_time`](Self::resolve_at_frame_time) first if DOM or
    /// style mutations have not yet been resolved). Returns `false` for
    /// finished, canceled, or paused animations, and for nodes that are not in
    /// the document.
    pub fn has_active_animations(&self, node_id: NodeId) -> bool {
        let Some(node) = self.nodes.get(node_id) else {
            return false;
        };
        if !node.flags.is_in_document()
            || !self
                .styles
                .get(node_id)
                .is_some_and(|slot| slot.may_have_animations.load(Ordering::Relaxed))
        {
            return false;
        }
        let key = AnimationSetKey::new_for_non_pseudo(node.opaque());
        self.animations
            .sets
            .read()
            .get(&key)
            .is_some_and(|set| set.needs_animation_ticks())
    }

    /// Record pending [`DeviceChanges`] and request a redraw so that they are
    /// flushed (via [`Self::flush_pending_device_changes`]) on the next resolve.
    pub(crate) fn queue_device_changes(&mut self, changes: DeviceChanges) {
        if changes.is_empty() {
            return;
        }
        self.pending_device_changes |= changes;
        self.request_redraw();
    }

    /// Apply any pending device changes to the stylist's device, coalescing all
    /// changes since the last flush into a single update of its [`MediaData`](style::device::servo::MediaData).
    pub(crate) fn flush_pending_device_changes(&mut self) {
        let changes = std::mem::take(&mut self.pending_device_changes);
        if changes.is_empty() {
            return;
        }

        let media_data = make_media_data(&self.viewport, self.media_type.clone());
        let device = self.stylist.device_mut();
        let old_viewport_size = device.au_viewport_size();
        device.set_media_data(media_data);
        let viewport_units_changed =
            old_viewport_size != device.au_viewport_size() && device.used_viewport_size();
        self.restyle_for_device_change(viewport_units_changed);

        // Text is shaped at a specific scale factor, so cached inline layouts
        // must be invalidated when the scale changes, as must every node's
        // transform and scrollable overflow (kept in device pixels).
        if changes.contains(DeviceChanges::SCALE) {
            self.invalidate_inline_contexts();
            self.flags.insert(DocumentFlags::RESOLVE_ALL_TRANSFORMS);
        }

        // Color-scheme changes affect values that are resolved at cascade time
        // (`light-dark()`, system colors) without necessarily flipping any
        // media query result, so conservatively recascade the whole tree.
        if changes.contains(DeviceChanges::COLOR_SCHEME)
            && let Some(root_id) = self.try_root_element().map(|el| el.id)
        {
            self.set_restyle_hint(root_id, RestyleHint::recascade_subtree());
        }
    }

    /// Update the device and reset the stylist to process the new size
    pub fn set_stylist_device(&mut self, device: Device) {
        // Seed the new device with the root element's current style and font-relative
        // unit state (used to resolve rem/rlh/rex/rch/rcap/ric units). Stylo only
        // updates this state when the root element's style *changes* during a restyle,
        // so a freshly-built device would otherwise resolve these units against the
        // default font-size (16px) until the root's font-size next changes.
        let root_styles = self
            .try_root_element()
            .and_then(|root| self.styles.primary_styles(root.id));
        if let Some(root_style) = root_styles.as_deref() {
            device.set_root_style(root_style);

            let font = root_style.get_font();
            let font_size = font.slow_clone_font_size().computed_size();
            device.set_root_font_size(root_style.effective_zoom.unzoom(font_size.px()));

            let line_height = device
                .calc_line_height(font, root_style.writing_mode, None)
                .0;
            device.set_root_line_height(root_style.effective_zoom.unzoom(line_height.px()));
        }
        drop(root_styles);

        let viewport_size_changed =
            self.stylist.device().au_viewport_size() != device.au_viewport_size();
        let styles_used_viewport_units = self.stylist.device().used_viewport_size();
        *self.stylist.device_mut() = device;
        self.restyle_for_device_change(viewport_size_changed && styles_used_viewport_units);
    }

    /// Invalidate the styles that a change to the stylist's device affects.
    /// `viewport_units_changed` is whether styles that used viewport units need recomputing.
    fn restyle_for_device_change(&mut self, viewport_units_changed: bool) {
        let origins = {
            let guard = &self.guard;
            let guards = StylesheetGuards {
                author: &guard.read(),
                ua_or_user: &guard.read(),
            };
            self.stylist
                .media_features_change_changed_style(&guards, self.stylist.device())
        };

        // Only fully invalidate element styles when the media query results of
        // some origin actually changed. `force_stylesheet_origins_dirty` fully
        // invalidates styles even when `origins` is empty, which would force a
        // full restyle on every viewport resize.
        if !origins.is_empty() {
            self.stylist.force_stylesheet_origins_dirty(origins);
        }

        // Styles that resolve viewport units (vw/vh/etc) still need recomputing
        // when the viewport size changes, even if no media query results
        // changed. Invalidate just the elements whose styles use viewport
        // units (tracked via per-element computed value flags).
        if viewport_units_changed {
            if self
                .stylist
                .get_custom_property_initial_values_flags()
                .intersects(ComputedValueFlags::USES_VIEWPORT_UNITS)
            {
                self.stylist.rebuild_initial_values_for_custom_properties();
            }
            if let Some(root_id) = self.try_root_element().map(|root| root.id) {
                StyleView::enter(&self.nodes, Some(&self.styles), &self.guard, |view| {
                    style::invalidation::viewport_units::invalidate(view.node(root_id));
                });
            }
        }
    }

    pub fn stylist_device(&mut self) -> &Device {
        self.flush_pending_device_changes();
        self.stylist.device()
    }

    /// The current stylo [`Device`] without flushing pending changes.
    ///
    /// Read-only callers (value sanitization, hit testing) cannot force a
    /// restyle; the device is current as of the last [`Self::resolve`].
    pub fn device(&self) -> &Device {
        self.stylist.device()
    }

    pub fn viewport_scroll(&self) -> crate::Point<f64> {
        self.nodes.viewport_scroll()
    }

    pub fn set_viewport_scroll(&mut self, scroll: crate::Point<f64>) {
        let prev = self.nodes.viewport_scroll();
        self.nodes.set_viewport_scroll(scroll);
        if scroll != prev && !self.fragment_tree.is_empty() {
            self.rebuild_fragment_tree();
        }
    }

    /// Find the node targeted by a URL fragment (the `#...` part of a URL).
    ///
    /// Per the HTML spec, this is the element whose `id` matches the fragment, falling
    /// back to the first `<a>` element whose `name` attribute matches.
    pub fn get_fragment_target(&self, fragment: &str) -> Option<NodeId> {
        if let Some(node_id) = self.get_element_by_id(fragment) {
            return Some(node_id);
        }

        // Fall back to a named anchor: `<a name="...">`
        self.nodes.iter().find_map(|(id, node)| {
            let el = node.element_data()?;
            (el.name.local == local_name!("a") && el.attr(local_name!("name")) == Some(fragment))
                .then_some(id)
        })
    }

    /// `node_id`'s document-relative position and unrounded (sub-pixel) layout in physical
    /// coordinates, for CSSOM geometry APIs such as `getBoundingClientRect`.
    /// Also says whether the node or a box on its containing-block chain has a transform, which
    /// this position leaves out.
    #[cfg(not(feature = "writing-mode"))]
    pub(crate) fn chain_geometry(
        &self,
        node_id: NodeId,
    ) -> (crate::util::Point<f32>, taffy::Layout, bool) {
        let mut pos = crate::util::Point { x: 0.0, y: 0.0 };
        let mut transformed = false;
        let mut current = Some(node_id);
        while let Some(id) = current {
            if !self.nodes.contains_key(id) {
                break;
            }
            let unrounded = self.layout.unrounded_layout(id);
            pos.x += unrounded.location.x;
            pos.y += unrounded.location.y;
            // A box's scrolling moves its contents, not the box itself.
            if id != node_id {
                let scroll = self.layout.scroll_offset(id);
                pos.x -= scroll.x as f32;
                pos.y -= scroll.y as f32;
            }
            transformed |= self.layout.transform(id).is_some();
            current = self.layout.containing_block(id);
        }
        (pos, *self.layout.unrounded_layout(node_id), transformed)
    }

    /// The page scroll to take off a node's position to get client coordinates. Zero for a
    /// box anchored to the viewport (see [`Node::is_viewport_anchored`]), which does not move
    /// with the page.
    pub(crate) fn client_scroll_offset(&self, node: &Node) -> crate::Point<f64> {
        match node.is_viewport_anchored(&self.nodes, &self.styles, &self.layout) {
            true => crate::Point::ZERO,
            false => self.viewport_scroll(),
        }
    }

    /// CSSOM View's `offsetLeft`/`offsetTop`/`offsetWidth`/`offsetHeight` as a single rect:
    /// the node's border box, positioned relative to the padding edge of its `offsetParent`
    /// (or to the initial containing block when the `offsetParent` is a non-positioned
    /// `body`, or there is none).
    ///
    /// Nodes with their own layout box use that box directly. A non-atomic inline element
    /// has no layout box: its origin is the first fragment's and its size is the union of
    /// the per-line-box fragments', which matches Blink (probed with a multi-line inline),
    /// and its `offsetParent` is resolved from the containing inline root.
    pub fn offset_rect(&self, node_id: NodeId) -> Option<BoundingRect> {
        let node = self.get_node(node_id)?;

        // Nodes with their own layout box: use it directly
        let Some(fragments) = node.inline_fragment_boxes(&self.nodes, &self.styles, &self.layout)
        else {
            let pos = node.offset_top_left(&self.nodes, &self.styles, &self.layout);
            // A table with captions measures as its wrapper box, which starts at
            // the top captions and ends after the grid or the bottom captions.
            if let Some((grid_offset, wrapper_size)) = self.layout.table_wrapper(node_id) {
                return Some(BoundingRect {
                    x: f64::from(pos.x - grid_offset.x),
                    y: f64::from(pos.y - grid_offset.y),
                    width: f64::from(wrapper_size.width),
                    height: f64::from(wrapper_size.height),
                });
            }
            let size = self.layout.unrounded_layout(node_id).size;
            #[cfg(feature = "writing-mode")]
            let size = match self.layout.containing_block(node_id) {
                Some(parent) if self.layout.layout_data(parent).writing_mode.is_vertical() => {
                    size.transpose()
                }
                _ => size,
            };
            return Some(BoundingRect {
                x: pos.x as f64,
                y: pos.y as f64,
                width: size.width as f64,
                height: size.height as f64,
            });
        };

        // CSSOM View's offsetLeft/offsetTop use the first box associated with
        // the element, while offsetWidth/offsetHeight cover all of them
        // (<https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsettop>).
        let bounds = fragments.reduce(|bounds, rect| taffy::Rect {
            left: bounds.left.min(rect.left),
            top: bounds.top.min(rect.top),
            right: bounds.right.max(rect.right),
            bottom: bounds.bottom.max(rect.bottom),
        })?;
        let pos = node.offset_top_left(&self.nodes, &self.styles, &self.layout);
        Some(BoundingRect {
            x: f64::from(pos.x),
            y: f64::from(pos.y),
            width: snap_to_layout_unit((bounds.right - bounds.left) as f64),
            height: snap_to_layout_unit((bounds.bottom - bounds.top) as f64),
        })
    }

    /// The first element in tree order with the given tag name. The root element and
    /// its children are checked first as a fast path before a full tree search, making
    /// this suitable for the `documentElement`/`head`/`body` document accessors.
    pub fn find_element_by_tag_name(&self, tag: &LocalName) -> Option<&Node> {
        let root = self.try_root_element()?;
        if root.data.is_element_with_tag_name(tag) {
            return Some(root);
        }
        root.children_iter(&self.nodes)
            .find(|child_id| {
                self.get_node(*child_id)
                    .is_some_and(|child| child.data.is_element_with_tag_name(tag))
            })
            .or_else(|| {
                TreeTraverser::new(self)
                    .find(|node_id| self.nodes[*node_id].data.is_element_with_tag_name(tag))
            })
            .map(|node_id| &self.nodes[node_id])
    }

    /// The document's `body` element, as for `document.body`
    pub fn find_body_node(&self) -> Option<&Node> {
        self.find_element_by_tag_name(&local_name!("body"))
    }

    /// The document's `head` element, as for `document.head`
    pub fn find_head_node(&self) -> Option<&Node> {
        self.find_element_by_tag_name(&local_name!("head"))
    }

    /// The document's `title` element
    pub fn find_title_node(&self) -> Option<&Node> {
        self.find_element_by_tag_name(&local_name!("title"))
    }

    pub fn with_text_input(
        &mut self,
        node_id: NodeId,
        cb: impl FnOnce(TextEditorDriver<TextBrush>),
    ) {
        let Some(node) = self.nodes.get_mut(node_id) else {
            return;
        };

        if let Some(text_input) = node
            .element_data_mut()
            .and_then(|el| el.text_input_data_mut())
        {
            let mut font_ctx = self.font_ctx.lock().unwrap();
            let driver = text_input
                .editor
                .driver(&mut font_ctx, &mut self.layout_ctx);
            cb(driver);
        }
    }

    /// Recompute the scroll offset of the text input at `node_id` (if any) so that its caret
    /// remains visible within the input's content box.
    pub(crate) fn clamp_text_input_scroll(&mut self, node_id: NodeId) {
        let Some(node) = self.nodes.get_mut(node_id) else {
            return;
        };

        let final_layout = self.layout.final_layout(node_id);
        let content_box_width = final_layout.content_box_width();
        let content_box_height = final_layout.content_box_height();

        if let Some(text_input) = node
            .element_data_mut()
            .and_then(|el| el.text_input_data_mut())
        {
            text_input.clamp_scroll_offset(content_box_width, content_box_height);
        }
    }

    pub(crate) fn compute_has_canvas(&self) -> bool {
        TreeTraverser::new(self).any(|node_id| {
            let node = &self.nodes[node_id];
            let Some(element) = node.element_data() else {
                return false;
            };
            element.name.local == local_name!("canvas") && element.has_attr(local_name!("src"))
        })
    }

    // Text selection methods

    /// Select the caret, word or line of a text control that a single, double or triple
    /// click at a viewport point in CSS pixels selects
    /// (<https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#textFieldSelection>).
    /// `None` if `node_id` is not a text control.
    pub fn select_text_control_at(
        &mut self,
        node_id: NodeId,
        x: f32,
        y: f32,
        click_count: u16,
    ) -> Option<crate::node::TextControlSelection> {
        let hit = self.hit(x, y).filter(|hit| hit.node_id == node_id);
        let node = self.get_node(node_id)?;
        let input = node.element_data()?.text_input_data()?;
        let local = match hit {
            Some(hit) => taffy::Point { x: hit.x, y: hit.y },
            None => {
                let point = kurbo::Point::new(x.into(), y.into());
                let local = self.client_to_local(node_id, point)?;
                taffy::Point {
                    x: local.x as f32,
                    y: local.y as f32,
                }
            }
        };
        let layout = self.layout.final_layout(node_id);
        let (scroll_x, scroll_y) = if input.is_multiline {
            (0.0, input.scroll_offset)
        } else {
            (input.scroll_offset, 0.0)
        };
        let point = taffy::Point {
            x: local.x - layout.padding.left - layout.border.left + scroll_x,
            y: local.y
                - layout.padding.top
                - layout.border.top
                - node.text_input_v_centering_offset(&self.layout) as f32
                + scroll_y,
        };

        let SpecialElementData::TextInput(input) = &mut self.nodes[node_id]
            .data
            .downcast_element_mut()?
            .special_data
        else {
            return None;
        };
        input.click_at_point(
            &mut self.font_ctx.lock().unwrap(),
            &mut self.layout_ctx,
            point,
            click_count,
            false,
        );
        let selection = input.selection_data();
        self.request_redraw();
        Some(selection)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BoundingRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl BoundingRect {
    /// The smallest rect containing both `self` and `other`.
    pub fn union(self, other: BoundingRect) -> BoundingRect {
        let x = self.x.min(other.x);
        let y = self.y.min(other.y);
        BoundingRect {
            x,
            y,
            width: (self.x + self.width).max(other.x + other.width) - x,
            height: (self.y + self.height).max(other.y + other.height) - y,
        }
    }
}

/// Snap a CSSOM geometry value to a 1/64px grid (the precision of Blink's `LayoutUnit`).
/// Layout values are accumulated in `f32`, so e.g. seven `55/7`-wide flex items would
/// otherwise end at `55.0000005` and appear to overflow their 55px container.
pub(crate) fn snap_to_layout_unit(value: f64) -> f64 {
    (value * 64.0).round() / 64.0
}

impl AsRef<BaseDocument> for BaseDocument {
    fn as_ref(&self) -> &BaseDocument {
        self
    }
}

impl AsMut<BaseDocument> for BaseDocument {
    fn as_mut(&mut self) -> &mut BaseDocument {
        self
    }
}

#[cfg(test)]
mod zoom_tests {
    use super::*;
    use blitz_traits::shell::ColorScheme;

    #[test]
    fn zoom_requests_redraw() {
        let mut doc = BaseDocument::new(DocumentConfig {
            viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
            ..Default::default()
        });
        doc.resolve_at_frame_time();
        doc.take_redraw_requested();

        doc.zoom_by(0.5);
        assert!(doc.take_redraw_requested());

        doc.zoom_to(1.0);
        assert!(doc.take_redraw_requested());
    }
}

#[cfg(test)]
mod hover_state_tests {
    use super::*;
    use crate::{Attribute, qual_name};
    use blitz_traits::shell::ColorScheme;

    /// Build `<html><body style="margin:0"><div style="width:300px">some text
    /// <div style="height:50px"></div></div></body></html>` manually (the HTML
    /// parser lives in blitz-html, which would be a circular dev-dependency).
    /// The bare text next to a block sibling gets wrapped in an anonymous
    /// block, which becomes the inline root: text hits report the anonymous
    /// block as the hit node.
    fn make_doc() -> (BaseDocument, NodeId) {
        let mut doc = BaseDocument::new(DocumentConfig {
            viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
            ..Default::default()
        });
        let root_id = doc.root_node().id;
        let style = |value: &str| Attribute {
            name: qual_name!("style"),
            value: value.into(),
        };

        let mut mutator = doc.mutate();
        let html = mutator.create_element(qual_name!("html"), vec![]);
        let body = mutator.create_element(qual_name!("body"), vec![style("margin:0")]);
        let container = mutator.create_element(qual_name!("div"), vec![style("width:300px")]);
        let text = mutator.create_text_node("some text");
        let block = mutator.create_element(qual_name!("div"), vec![style("height:50px")]);
        mutator.append_children(container, &[text, block]);
        mutator.append_children(body, &[container]);
        mutator.append_children(html, &[body]);
        mutator.append_children(root_id, &[html]);
        drop(mutator);

        doc.resolve_at_frame_time();
        (doc, container)
    }

    /// Whether text laid out with a real (non-zero-metric) font. Without the
    /// `system-fonts` feature text measures 0x0 and text hits are impossible,
    /// making these tests vacuous.
    fn text_has_size(doc: &BaseDocument, container: NodeId) -> bool {
        doc.layout().final_layout(container).size.height > 50.0
    }

    /// Regression test: hovering bare text wrapped in an anonymous block must
    /// report a text cursor. The hit node for such text is the anonymous
    /// inline root itself, while the *stored* hover target is canonicalized to
    #[test]
    fn hovering_text_in_anonymous_block_reports_text_hit() {
        let (mut doc, container) = make_doc();
        if !text_has_size(&doc, container) {
            eprintln!("skipping: no usable font (text measures 0x0)");
            return;
        }

        doc.set_hover_to(5.0, 8.0);
        assert!(doc.hover_node_is_text, "expected a text hit");
        let hit_id = doc.hover_hit_node_id.expect("expected a hit node");
        assert!(
            doc.nodes[hit_id].is_anonymous(),
            "expected the hit node to be the anonymous inline root"
        );
        assert_eq!(
            doc.get_hover_node_id(),
            Some(container),
            "expected the stored hover target to be the containing element"
        );
    }

    #[test]
    fn hovering_anonymous_block_whitespace_is_not_text_hit() {
        let (mut doc, container) = make_doc();
        if !text_has_size(&doc, container) {
            eprintln!("skipping: no usable font (text measures 0x0)");
            return;
        }

        doc.set_hover_to(250.0, 8.0);
        assert!(!doc.hover_node_is_text);
        assert_eq!(doc.get_hover_node_id(), Some(container));
    }

    #[test]
    fn hovering_below_content_hits_no_node() {
        let (mut doc, _) = make_doc();

        doc.set_hover_to(5.0, 250.0);
        assert_eq!(doc.get_hover_node_id(), None);
    }
}

#[cfg(test)]
mod hover_invalidation_tests {
    use super::*;
    use crate::{Attribute, QualName, qual_name};
    use blitz_traits::shell::ColorScheme;

    /// Build `<html><body style="margin:0"><div style="width:300px;height:100px">
    /// <span>text</span></div></body></html>` with a `div:hover` rule.
    fn make_doc() -> (BaseDocument, NodeId, NodeId) {
        let mut doc = BaseDocument::new(DocumentConfig {
            viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
            ..Default::default()
        });
        let sheet = UserAgentStylesheet::parse(
            "div:hover { background-color: rgb(255, 0, 0); } div:hover span { color: rgb(0, 255, 0); }",
        );
        doc.add_user_agent_stylesheet(sheet);
        let root_id = doc.root_node().id;
        let style = |value: &str| Attribute {
            name: qual_name!("style"),
            value: value.into(),
        };

        let mut mutator = doc.mutate();
        let html = mutator.create_element(qual_name!("html"), vec![]);
        let body = mutator.create_element(qual_name!("body"), vec![style("margin:0")]);
        let div = mutator.create_element(
            qual_name!("div"),
            vec![style("display:block;width:300px;height:100px")],
        );
        let span = mutator.create_element(qual_name!("span"), vec![]);
        let text = mutator.create_text_node("some text");
        mutator.append_children(span, &[text]);
        mutator.append_children(div, &[span]);
        mutator.append_children(body, &[div]);
        mutator.append_children(html, &[body]);
        mutator.append_children(root_id, &[html]);
        drop(mutator);

        doc.resolve_at_frame_time();
        (doc, div, span)
    }

    fn bg_color(doc: &BaseDocument, id: NodeId) -> String {
        format!(
            "{:?}",
            doc.primary_styles(id)
                .unwrap()
                .get_background()
                .background_color
        )
    }

    fn text_color(doc: &BaseDocument, id: NodeId) -> String {
        format!(
            "{:?}",
            doc.primary_styles(id).unwrap().get_inherited_text().color
        )
    }

    #[test]
    fn hover_styles_apply_and_clear() {
        let (mut doc, div, span) = make_doc();
        let initial_bg = bg_color(&doc, div);
        let initial_color = text_color(&doc, span);

        // Hover the div
        doc.set_hover_to(10.0, 10.0);
        assert!(doc.nodes[div].is_hovered());
        doc.resolve_at_frame_time();
        let hovered_bg = bg_color(&doc, div);
        let hovered_color = text_color(&doc, span);
        assert_ne!(initial_bg, hovered_bg, "hover should change div background");
        assert_ne!(
            initial_color, hovered_color,
            "hover should change span color"
        );

        // Move the pointer off the div (below it, over the body)
        doc.set_hover_to(10.0, 200.0);
        assert!(!doc.nodes[div].is_hovered());
        doc.resolve_at_frame_time();
        assert_eq!(
            bg_color(&doc, div),
            initial_bg,
            "unhover should restore div background"
        );
        assert_eq!(
            text_color(&doc, span),
            initial_color,
            "unhover should restore span color"
        );
    }

    /// Mimics BBC's headline hover pattern: `a:link:hover .headline` with the
    /// headline several levels below the anchor.
    #[test]
    fn ancestor_hover_with_link_state_updates_descendant() {
        let mut doc = BaseDocument::new(DocumentConfig {
            viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
            ..Default::default()
        });
        let sheet = UserAgentStylesheet::parse(
            ".promo:link:hover .headline, .promo:visited:hover .headline { color: rgb(184, 0, 0); text-decoration-line: underline; }",
        );
        doc.add_user_agent_stylesheet(sheet);
        let root_id = doc.root_node().id;
        let attr = |name: QualName, value: &str| Attribute {
            name,
            value: value.into(),
        };

        let mut mutator = doc.mutate();
        let html = mutator.create_element(qual_name!("html"), vec![]);
        let body = mutator.create_element(
            qual_name!("body"),
            vec![attr(qual_name!("style"), "margin:0")],
        );
        let a = mutator.create_element(
            qual_name!("a"),
            vec![
                attr(qual_name!("href"), "https://example.com"),
                attr(qual_name!("class"), "promo"),
                attr(
                    qual_name!("style"),
                    "display:block;width:300px;height:100px",
                ),
            ],
        );
        let p = mutator.create_element(qual_name!("p"), vec![]);
        let span = mutator.create_element(
            qual_name!("span"),
            vec![attr(qual_name!("class"), "headline")],
        );
        let text = mutator.create_text_node("Headline text");
        mutator.append_children(span, &[text]);
        mutator.append_children(p, &[span]);
        mutator.append_children(a, &[p]);
        mutator.append_children(body, &[a]);
        mutator.append_children(html, &[body]);
        mutator.append_children(root_id, &[html]);
        drop(mutator);

        doc.resolve_at_frame_time();
        let initial_color = text_color(&doc, span);

        doc.set_hover_to(10.0, 10.0);
        assert!(doc.nodes[a].is_hovered());
        doc.resolve_at_frame_time();
        let hovered_color = text_color(&doc, span);
        assert_ne!(
            initial_color, hovered_color,
            "hovering the anchor should change the headline color"
        );

        doc.set_hover_to(10.0, 200.0);
        assert!(!doc.nodes[a].is_hovered());
        doc.resolve_at_frame_time();
        assert_eq!(
            text_color(&doc, span),
            initial_color,
            "unhovering the anchor should restore the headline color"
        );
    }

    /// Toggling a checkbox must invalidate `:checked`-dependent styles.
    #[test]
    fn checkbox_toggle_updates_checked_styles() {
        let mut doc = BaseDocument::new(DocumentConfig {
            viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
            ..Default::default()
        });
        let sheet = UserAgentStylesheet::parse(
            "input:checked { color: rgb(184, 0, 0); } input:checked + label { color: rgb(0, 184, 0); }",
        );
        doc.add_user_agent_stylesheet(sheet);
        let root_id = doc.root_node().id;
        let attr = |name: QualName, value: &str| Attribute {
            name,
            value: value.into(),
        };

        let mut mutator = doc.mutate();
        let html = mutator.create_element(qual_name!("html"), vec![]);
        let body = mutator.create_element(
            qual_name!("body"),
            vec![attr(qual_name!("style"), "margin:0")],
        );
        let input = mutator.create_element(
            qual_name!("input"),
            vec![attr(qual_name!("type"), "checkbox")],
        );
        let label = mutator.create_element(qual_name!("label"), vec![]);
        let text = mutator.create_text_node("label text");
        mutator.append_children(label, &[text]);
        mutator.append_children(body, &[input, label]);
        mutator.append_children(html, &[body]);
        mutator.append_children(root_id, &[html]);
        drop(mutator);

        doc.resolve_at_frame_time();
        let initial_input_color = text_color(&doc, input);
        let initial_label_color = text_color(&doc, label);

        // Toggle the checkbox on (as the click handler does)
        doc.snapshot_node_and(input, ElementState::CHECKED, |node| {
            if let Some(el) = node.element_data_mut() {
                BaseDocument::toggle_checkbox(el);
            }
        });
        doc.mark_ancestors_dirty(input);
        doc.resolve_at_frame_time();
        assert_ne!(
            text_color(&doc, input),
            initial_input_color,
            "checking should change the input color"
        );
        assert_ne!(
            text_color(&doc, label),
            initial_label_color,
            "checking should change the sibling label color"
        );

        // Toggle the checkbox back off
        doc.snapshot_node_and(input, ElementState::CHECKED, |node| {
            if let Some(el) = node.element_data_mut() {
                BaseDocument::toggle_checkbox(el);
            }
        });
        doc.mark_ancestors_dirty(input);
        doc.resolve_at_frame_time();
        assert_eq!(
            text_color(&doc, input),
            initial_input_color,
            "unchecking should restore the input color"
        );
        assert_eq!(
            text_color(&doc, label),
            initial_label_color,
            "unchecking should restore the sibling label color"
        );
    }

    /// A repaint-only style change to an existing `::before` pseudo-element
    /// (no box construction damage) must be flushed to the pseudo-element's
    /// anonymous node during the style traversal.
    #[test]
    fn hover_updates_existing_pseudo_element_style() {
        let mut doc = BaseDocument::new(DocumentConfig {
            viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
            ..Default::default()
        });
        let sheet = UserAgentStylesheet::parse(
            "div::before { content: \"x\"; color: rgb(1, 2, 3); } \
             div:hover::before { color: rgb(0, 0, 255); }",
        );
        doc.add_user_agent_stylesheet(sheet);
        let root_id = doc.root_node().id;
        let style = |value: &str| Attribute {
            name: qual_name!("style"),
            value: value.into(),
        };

        let mut mutator = doc.mutate();
        let html = mutator.create_element(qual_name!("html"), vec![]);
        let body = mutator.create_element(qual_name!("body"), vec![style("margin:0")]);
        let div = mutator.create_element(
            qual_name!("div"),
            vec![style("display:block;width:300px;height:100px")],
        );
        let text = mutator.create_text_node("some text");
        mutator.append_children(div, &[text]);
        mutator.append_children(body, &[div]);
        mutator.append_children(html, &[body]);
        mutator.append_children(root_id, &[html]);
        drop(mutator);

        doc.resolve_at_frame_time();
        let before = doc.before(div).expect("::before node should exist");
        let initial_color = text_color(&doc, before);

        doc.set_hover_to(10.0, 10.0);
        assert!(doc.nodes[div].is_hovered());
        doc.resolve_at_frame_time();
        assert_ne!(
            text_color(&doc, before),
            initial_color,
            "hover should change the ::before color"
        );

        doc.set_hover_to(10.0, 200.0);
        assert!(!doc.nodes[div].is_hovered());
        doc.resolve_at_frame_time();
        assert_eq!(
            text_color(&doc, before),
            initial_color,
            "unhover should restore the ::before color"
        );
    }

    /// Background-image layers must be flushed to the node's dedicated image
    /// storage when its style changes (queued during the style traversal),
    /// now that image flushing no longer runs on every node in the flush pass.
    #[test]
    fn hover_updates_background_image_layers() {
        let mut doc = BaseDocument::new(DocumentConfig {
            viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
            ..Default::default()
        });
        let sheet = UserAgentStylesheet::parse(
            "div { background-image: url(\"https://example.com/a.png\"); } \
             div:hover { background-image: url(\"https://example.com/b.png\"); }",
        );
        doc.add_user_agent_stylesheet(sheet);
        let root_id = doc.root_node().id;
        let style = |value: &str| Attribute {
            name: qual_name!("style"),
            value: value.into(),
        };

        let mut mutator = doc.mutate();
        let html = mutator.create_element(qual_name!("html"), vec![]);
        let body = mutator.create_element(qual_name!("body"), vec![style("margin:0")]);
        let div = mutator.create_element(
            qual_name!("div"),
            vec![style("display:block;width:300px;height:100px")],
        );
        mutator.append_children(body, &[div]);
        mutator.append_children(html, &[body]);
        mutator.append_children(root_id, &[html]);
        drop(mutator);

        let background_image_url = |doc: &BaseDocument, id: NodeId| -> Option<String> {
            doc.styles()
                .background_images(id)
                .first()
                .and_then(|img| img.as_ref())
                .map(|img| img.url.as_str().to_string())
        };

        doc.resolve_at_frame_time();
        assert_eq!(
            background_image_url(&doc, div).as_deref(),
            Some("https://example.com/a.png"),
            "initial resolve should flush the background image"
        );

        doc.set_hover_to(10.0, 10.0);
        assert!(doc.nodes[div].is_hovered());
        doc.resolve_at_frame_time();
        assert_eq!(
            background_image_url(&doc, div).as_deref(),
            Some("https://example.com/b.png"),
            "hover should flush the changed background image"
        );

        doc.set_hover_to(10.0, 200.0);
        assert!(!doc.nodes[div].is_hovered());
        doc.resolve_at_frame_time();
        assert_eq!(
            background_image_url(&doc, div).as_deref(),
            Some("https://example.com/a.png"),
            "unhover should flush the restored background image"
        );
    }
}

#[cfg(test)]
mod picture_display_tests {
    use super::*;
    use crate::qual_name;
    use blitz_traits::shell::ColorScheme;

    /// `<picture>` must generate a box (inline, as in browsers): the
    /// aspect-ratio wrapper pattern relies on it for its absolutely positioned
    /// child. `display: contents` would leave the `<img>` in flow instead.
    #[test]
    fn picture_is_not_display_contents() {
        let mut doc = BaseDocument::new(DocumentConfig {
            viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
            ..Default::default()
        });
        let root_id = doc.root_node().id;
        let mut mutator = doc.mutate();
        let html = mutator.create_element(qual_name!("html"), vec![]);
        let body = mutator.create_element(qual_name!("body"), vec![]);
        let picture = mutator.create_element(qual_name!("picture"), vec![]);
        mutator.append_children(body, &[picture]);
        mutator.append_children(html, &[body]);
        mutator.append_children(root_id, &[html]);
        drop(mutator);

        doc.resolve_at_frame_time();
        let display = doc
            .primary_styles(picture)
            .expect("picture should be styled")
            .get_box()
            .display;
        assert!(!display.is_contents());
    }
}

#[cfg(test)]
mod inline_with_only_block_children_tests {
    use super::*;
    use crate::qual_name;
    use blitz_traits::shell::ColorScheme;

    #[test]
    fn inline_with_only_block_children_is_detected() {
        let mut doc = BaseDocument::new(DocumentConfig {
            viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
            ..Default::default()
        });
        doc.add_user_agent_stylesheet(crate::UserAgentStylesheet::parse(
            "html, body, div { display: block } b { display: contents }",
        ));
        let root_id = doc.root_node().id;
        let mut mutator = doc.mutate();
        let html = mutator.create_element(qual_name!("html"), vec![]);
        mutator.append_children(root_id, &[html]);
        let body = mutator.create_element(qual_name!("body"), vec![]);
        mutator.append_children(html, &[body]);

        let inline_with_block = mutator.create_element(qual_name!("span"), vec![]);
        mutator.append_children(body, &[inline_with_block]);
        let block_child = mutator.create_element(qual_name!("div"), vec![]);
        mutator.append_children(inline_with_block, &[block_child]);

        let inline_with_whitespace_and_block = mutator.create_element(qual_name!("span"), vec![]);
        mutator.append_children(body, &[inline_with_whitespace_and_block]);
        let whitespace = mutator.create_text_node("\n  ");
        mutator.append_children(inline_with_whitespace_and_block, &[whitespace]);
        let block_child = mutator.create_element(qual_name!("div"), vec![]);
        mutator.append_children(inline_with_whitespace_and_block, &[block_child]);

        let inline_with_text_and_block = mutator.create_element(qual_name!("span"), vec![]);
        mutator.append_children(body, &[inline_with_text_and_block]);
        let text = mutator.create_text_node("text");
        mutator.append_children(inline_with_text_and_block, &[text]);
        let block_child = mutator.create_element(qual_name!("div"), vec![]);
        mutator.append_children(inline_with_text_and_block, &[block_child]);

        // The nested span is itself laid out as a block box, so the outer span has
        // block-level content only. Chrome paints nothing for the outer span either.
        let inline_with_nested_block = mutator.create_element(qual_name!("span"), vec![]);
        mutator.append_children(body, &[inline_with_nested_block]);
        let nested_inline = mutator.create_element(qual_name!("span"), vec![]);
        mutator.append_children(inline_with_nested_block, &[nested_inline]);
        let block_child = mutator.create_element(qual_name!("div"), vec![]);
        mutator.append_children(nested_inline, &[block_child]);

        let inline_with_comment_and_block = mutator.create_element(qual_name!("span"), vec![]);
        mutator.append_children(body, &[inline_with_comment_and_block]);
        let comment = mutator.create_comment_node("comment");
        mutator.append_children(inline_with_comment_and_block, &[comment]);
        let block_child = mutator.create_element(qual_name!("div"), vec![]);
        mutator.append_children(inline_with_comment_and_block, &[block_child]);

        let inline_with_contents_text_and_block =
            mutator.create_element(qual_name!("span"), vec![]);
        mutator.append_children(body, &[inline_with_contents_text_and_block]);
        let contents = mutator.create_element(qual_name!("b"), vec![]);
        mutator.append_children(inline_with_contents_text_and_block, &[contents]);
        let text = mutator.create_text_node("text");
        mutator.append_children(contents, &[text]);
        let block_child = mutator.create_element(qual_name!("div"), vec![]);
        mutator.append_children(inline_with_contents_text_and_block, &[block_child]);

        let inline_with_text = mutator.create_element(qual_name!("span"), vec![]);
        mutator.append_children(body, &[inline_with_text]);
        let text = mutator.create_text_node("text");
        mutator.append_children(inline_with_text, &[text]);

        let empty_inline = mutator.create_element(qual_name!("span"), vec![]);
        mutator.append_children(body, &[empty_inline]);

        let block_with_block = mutator.create_element(qual_name!("div"), vec![]);
        mutator.append_children(body, &[block_with_block]);
        let nested_block = mutator.create_element(qual_name!("div"), vec![]);
        mutator.append_children(block_with_block, &[nested_block]);
        drop(mutator);

        doc.resolve_at_frame_time();
        assert!(doc.nodes[inline_with_block].is_inline_with_only_block_children());
        assert!(doc.nodes[inline_with_whitespace_and_block].is_inline_with_only_block_children());
        assert!(!doc.nodes[inline_with_text_and_block].is_inline_with_only_block_children());
        assert!(doc.nodes[inline_with_nested_block].is_inline_with_only_block_children());
        assert!(doc.nodes[inline_with_comment_and_block].is_inline_with_only_block_children());
        assert!(
            !doc.nodes[inline_with_contents_text_and_block].is_inline_with_only_block_children()
        );
        assert!(!doc.nodes[inline_with_text].is_inline_with_only_block_children());
        assert!(!doc.nodes[empty_inline].is_inline_with_only_block_children());
        assert!(!doc.nodes[block_with_block].is_inline_with_only_block_children());
    }

    #[test]
    fn inline_with_only_block_children_follows_child_edits() {
        let mut doc = BaseDocument::new(DocumentConfig {
            viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
            ..Default::default()
        });
        doc.add_user_agent_stylesheet(crate::UserAgentStylesheet::parse(
            "html, body, div { display: block }",
        ));
        let root_id = doc.root_node().id;
        let mut mutator = doc.mutate();
        let html = mutator.create_element(qual_name!("html"), vec![]);
        mutator.append_children(root_id, &[html]);
        let body = mutator.create_element(qual_name!("body"), vec![]);
        mutator.append_children(html, &[body]);
        let span = mutator.create_element(qual_name!("span"), vec![]);
        mutator.append_children(body, &[span]);
        let text = mutator.create_text_node("text");
        mutator.append_children(span, &[text]);
        let block_child = mutator.create_element(qual_name!("div"), vec![]);
        mutator.append_children(span, &[block_child]);
        drop(mutator);
        doc.resolve_at_frame_time();
        assert!(!doc.nodes[span].is_inline_with_only_block_children());

        let mut mutator = doc.mutate();
        mutator.remove_and_drop_node(text);
        drop(mutator);
        doc.resolve_at_frame_time();
        assert!(doc.nodes[span].is_inline_with_only_block_children());

        let mut mutator = doc.mutate();
        let inline_child = mutator.create_element(qual_name!("span"), vec![]);
        mutator.append_children(span, &[inline_child]);
        drop(mutator);
        doc.resolve_at_frame_time();
        assert!(!doc.nodes[span].is_inline_with_only_block_children());
    }

    #[test]
    fn inline_with_only_block_children_follows_text_edits() {
        let mut doc = BaseDocument::new(DocumentConfig {
            viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
            ..Default::default()
        });
        doc.add_user_agent_stylesheet(crate::UserAgentStylesheet::parse(
            "html, body, div { display: block }",
        ));
        let root_id = doc.root_node().id;
        let mut mutator = doc.mutate();
        let html = mutator.create_element(qual_name!("html"), vec![]);
        mutator.append_children(root_id, &[html]);
        let body = mutator.create_element(qual_name!("body"), vec![]);
        mutator.append_children(html, &[body]);
        let span = mutator.create_element(qual_name!("span"), vec![]);
        mutator.append_children(body, &[span]);
        let whitespace = mutator.create_text_node("\n  ");
        mutator.append_children(span, &[whitespace]);
        let block_child = mutator.create_element(qual_name!("div"), vec![]);
        mutator.append_children(span, &[block_child]);
        drop(mutator);
        doc.resolve_at_frame_time();
        assert!(doc.nodes[span].is_inline_with_only_block_children());

        let mut mutator = doc.mutate();
        mutator.append_text_to_node(whitespace, "x").unwrap();
        drop(mutator);
        doc.resolve_at_frame_time();
        assert!(!doc.nodes[span].is_inline_with_only_block_children());
    }

    #[test]
    fn inline_with_only_block_children_follows_contents_descendant_edits() {
        let mut doc = BaseDocument::new(DocumentConfig {
            viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
            ..Default::default()
        });
        doc.add_user_agent_stylesheet(crate::UserAgentStylesheet::parse(
            "html, body, div { display: block } b { display: contents }",
        ));
        let root_id = doc.root_node().id;
        let mut mutator = doc.mutate();
        let html = mutator.create_element(qual_name!("html"), vec![]);
        mutator.append_children(root_id, &[html]);
        let body = mutator.create_element(qual_name!("body"), vec![]);
        mutator.append_children(html, &[body]);
        let span = mutator.create_element(qual_name!("span"), vec![]);
        mutator.append_children(body, &[span]);
        let contents = mutator.create_element(qual_name!("b"), vec![]);
        mutator.append_children(span, &[contents]);
        let block_in_contents = mutator.create_element(qual_name!("div"), vec![]);
        mutator.append_children(contents, &[block_in_contents]);
        let block_child = mutator.create_element(qual_name!("div"), vec![]);
        mutator.append_children(span, &[block_child]);
        drop(mutator);
        doc.resolve_at_frame_time();
        assert!(doc.nodes[span].is_inline_with_only_block_children());

        let mut mutator = doc.mutate();
        let text = mutator.create_text_node("text");
        mutator.append_children(contents, &[text]);
        drop(mutator);
        doc.resolve_at_frame_time();
        assert!(!doc.nodes[span].is_inline_with_only_block_children());
    }
}

#[cfg(test)]
mod stale_resource_response_tests {
    use super::*;
    use crate::net::{Resource, ResourceLoadResponse};
    use crate::qual_name;

    /// A stylesheet response whose owner node no longer exists installs
    /// nothing.
    ///
    /// A document rebuilt in place — the `parsererror` tree for a
    /// non-well-formed XML response, `document.open` — drops the old nodes
    /// while the fetches they started are still in flight. The response used
    /// to index the removed node and abort the whole process, which is what
    /// `css/CSS2/text/white-space-processing-00{5,6,7}.xht` hit after their
    /// character references were (wrongly) reported as XML errors.
    #[test]
    fn stylesheet_response_after_owner_dropped_is_ignored() {
        let mut document = BaseDocument::new(DocumentConfig::default());
        let root = document.root_node().id;
        let link = document
            .mutate()
            .create_element(qual_name!("link"), Vec::new());
        document.mutate().append_children(root, &[link]);

        // The `@import`/`<link>` sheet the fetch would deliver.
        let sheet = document.make_stylesheet("div { color: red }", Origin::Author);

        // Drop the tree the node belongs to, as a rebuilt document does.
        document.mutate().remove_and_drop_all_children(root);
        assert!(
            document.get_node(link).is_none(),
            "the wipe must free the link's slot"
        );

        document.load_resource(ResourceLoadResponse {
            request_id: 0,
            request_url: String::new(),
            node_id: Some(link),
            resolved_url: None,
            image_key: None,
            object_generation: None,
            origin_clean: false,
            font_face: None,
            result: Ok(Resource::Css(sheet)),
        });

        assert_eq!(
            document.stylesheet_owner_nodes().count(),
            0,
            "a response that outlived its owner must not install a sheet"
        );
    }
}

#[cfg(test)]
mod table_root_tests {
    use super::*;
    use crate::node::{CanvasData, SpecialElementData};
    use crate::qual_name;
    use blitz_traits::shell::ColorScheme;

    /// A table box can be a replaced element (`display: table` on a canvas), so
    /// the table context cannot share the element's `special_data` slot: doing
    /// so destroyed the canvas data, and the replaced-element intrinsic size
    /// switch then hit `unreachable!()` and aborted the process
    /// (`html/rendering/replaced-elements/embedded-content-rendering-rules/canvas-fallback.html`).
    #[test]
    fn display_table_canvas_keeps_its_canvas_data() {
        let mut doc = BaseDocument::new(DocumentConfig {
            viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
            ..Default::default()
        });
        doc.add_user_agent_stylesheet(crate::UserAgentStylesheet::parse(
            "html, body { display: block } canvas { display: table; width: 10px; height: 10px }",
        ));
        let root_id = doc.root_node().id;
        let mut mutator = doc.mutate();
        let html = mutator.create_element(qual_name!("html"), vec![]);
        mutator.append_children(root_id, &[html]);
        let body = mutator.create_element(qual_name!("body"), vec![]);
        mutator.append_children(html, &[body]);
        let canvas = mutator.create_element(qual_name!("canvas"), vec![]);
        mutator.append_children(body, &[canvas]);
        // Fallback content, so construction does not stop at the empty node
        // before it builds the table box.
        let fallback = mutator.create_text_node("FAIL");
        mutator.append_children(canvas, &[fallback]);
        drop(mutator);

        // The embedder attaches the paint source before layout runs.
        doc.nodes[canvas].element_data_mut().unwrap().special_data =
            SpecialElementData::Canvas(CanvasData {
                custom_paint_source_id: 1,
            });

        doc.resolve_at_time_origin();

        let element = doc.nodes[canvas].element_data().unwrap();
        assert!(
            doc.layout().table_root(canvas).is_some(),
            "a table box must record its table context"
        );
        assert!(
            matches!(element.special_data, SpecialElementData::Canvas(_)),
            "the table context must not overwrite the represented content"
        );
    }
}

#[cfg(test)]
mod font_face_override_tests {
    use super::*;
    use crate::net::{FontFaceOverrides, Resource, ResourceLoadResponse};
    use crate::text::FaceDescriptors;
    use crate::text::parlance::{FontStyle, FontWeight};

    /// Regression-pin for the `@font-face` descriptor-honouring fix.
    ///
    /// The bug was that `Resource::Font` carried only the raw font bytes,
    /// so `load_resource` registered fonts with `info_override = None` and
    /// parley fell back to the TTF's internal `name` table. After the fix,
    /// `Resource::Font` carries `FontFaceOverrides` and `load_resource`
    /// builds a `FontInfoOverride` from them — meaning a CSS-declared
    /// `font-family` alias wins over the file's own metadata.
    ///
    /// We drive `load_resource` directly with a fabricated response rather
    /// than go through HTML parsing → `fetch_font_face`, because the
    /// downstream HTML parser lives in `blitz-html` (would be a circular
    /// crate dependency). The mapping from `@font-face` descriptors into
    /// `FontFaceOverrides` is covered by the unit tests in `text/fonts.rs`; this
    /// test pins the load-side of the pipeline.
    #[test]
    fn font_face_overrides_alias_family_name() {
        const ALIAS: &str = "AliasedFamily";

        let mut document = BaseDocument::new(DocumentConfig::default());

        // Sanity: the alias name is not registered before we feed the font.
        {
            let mut ctx = document.font_ctx.lock().unwrap();
            assert!(
                ctx.collection.family_id(ALIAS).is_none(),
                "alias must not exist before registration",
            );
        }

        // Drive `load_resource` with a `Resource::Font` whose overrides
        // assert the CSS-side family name. We use the bullet font as a
        // valid font payload — its internal `name` table is irrelevant to
        // the assertion; what matters is whether the override wins.
        let response = ResourceLoadResponse {
            request_id: 0,
            node_id: None,
            request_url: String::from("test://aliased-family"),
            resolved_url: Some(String::from("test://aliased-family")),
            image_key: None,
            object_generation: None,
            origin_clean: false,
            font_face: None,
            result: Ok(Resource::Font(
                blitz_traits::net::Bytes::from_static(crate::BULLET_FONT),
                FontFaceOverrides {
                    family_name: Some(String::from(ALIAS)),
                    descriptors: FaceDescriptors {
                        weight: Some((FontWeight::new(800.0), FontWeight::new(800.0))),
                        style: Some((FontStyle::Italic, FontStyle::Italic)),
                        width: None,
                        unicode_range: None,
                    },
                },
            )),
        };
        document.load_resource(response);

        // The override must have taken effect: parley's `Collection` now
        // resolves the CSS-declared alias to a registered family.
        let mut ctx = document.font_ctx.lock().unwrap();
        let family_id = ctx
            .collection
            .family_id(ALIAS)
            .expect("CSS-declared family name should be registered as a family alias");
        let resolved_name = ctx
            .collection
            .family_name(family_id)
            .expect("family id should resolve back to a name");
        assert_eq!(
            resolved_name, ALIAS,
            "registered family should report the CSS-declared name, \
             not the font file's internal `name` table entry",
        );
    }
}

#[cfg(test)]
mod font_face_source_loop_tests {
    use super::*;
    use crate::font_face_events::FontFaceLoadStatus;
    use crate::net::FontFaceLoadKey;

    /// The source walk is driven with the document's own sheet parsing: a
    /// rule's `Arc` is read back out of a made stylesheet, so the walk sees
    /// exactly what a live document's sheet holds.
    fn font_face_rule(document: &mut BaseDocument, css: &str) -> ServoArc<Locked<FontFaceRule>> {
        let sheet = document.make_stylesheet(css, Origin::Author);
        let guard = document.guard.read();
        sheet
            .contents(&guard)
            .rules(&guard)
            .iter()
            .find_map(|rule| match rule {
                CssRule::FontFace(rule) => Some(rule.clone()),
                _ => None,
            })
            .expect("the sheet must hold a @font-face rule")
    }

    fn walk_key(
        document: &mut BaseDocument,
        rule: &ServoArc<Locked<FontFaceRule>>,
        source_index: usize,
    ) -> FontFaceLoadKey {
        FontFaceLoadKey {
            id: document.font_face_id(rule, 0),
            rule: rule.clone(),
            sheet_url: None,
            source_index,
            cssom_sheet: 0,
        }
    }

    /// Registers the bullet font under `alias` through the load path, so
    /// `local(alias)` has a family the collection answers for.
    fn register_bullet_font(document: &mut BaseDocument, alias: &str) {
        document.load_resource(ResourceLoadResponse {
            request_id: 0,
            request_url: String::new(),
            node_id: None,
            resolved_url: None,
            image_key: None,
            object_generation: None,
            origin_clean: false,
            font_face: None,
            result: Ok(Resource::Font(
                blitz_traits::net::Bytes::from_static(crate::BULLET_FONT),
                crate::net::FontFaceOverrides {
                    family_name: Some(String::from(alias)),
                    descriptors: crate::text::FaceDescriptors::default(),
                },
            )),
        });
    }

    /// A `local()` entry is a failed source the walk falls through (see
    /// [`crate::net::FontFaceSourceEntry`]) even when the family is held, so
    /// a rule whose remaining entries cannot name a font settles as an error
    /// (<https://drafts.csswg.org/css-fonts-4/#src-desc>).
    #[test]
    fn a_local_family_falls_through_to_the_next_source() {
        let mut document = BaseDocument::new(DocumentConfig::default());
        register_bullet_font(&mut document, "HeldFace");
        let rule = font_face_rule(
            &mut document,
            "@font-face { font-family: X; src: local(HeldFace), url(dead.svg) }",
        );
        let key = walk_key(&mut document, &rule, 0);
        let id = key.id;
        document.load_font_face_sources(key, None);
        let events = document.take_pending_font_face_events();
        assert_eq!(events.len(), 1, "the skipped sources settle the rule once");
        assert_eq!(events[0].status, FontFaceLoadStatus::Error);
        assert_eq!(events[0].id, id);
    }

    /// Bytes that register no face are a failed source: the load moves the
    /// rule's list past them, and a list with nothing usable left settles as
    /// an error (<https://drafts.csswg.org/css-fonts-4/#src-desc>).
    #[test]
    fn a_face_that_registers_nothing_advances_the_list() {
        let mut document = BaseDocument::new(DocumentConfig::default());
        let rule = font_face_rule(
            &mut document,
            "@font-face { font-family: X; src: url(dead.ttf), local(HeldFace), url(dead2.svg) }",
        );
        let key = walk_key(&mut document, &rule, 0);
        let id = key.id;
        document.load_resource(ResourceLoadResponse {
            request_id: 0,
            request_url: String::new(),
            node_id: None,
            resolved_url: Some(String::from("test://dead")),
            image_key: None,
            object_generation: None,
            origin_clean: false,
            font_face: Some(key),
            // Bytes that parse as no font face: the source failed.
            result: Ok(Resource::Font(
                blitz_traits::net::Bytes::from_static(b"not a font at all"),
                crate::net::FontFaceOverrides {
                    family_name: Some(String::from("X")),
                    descriptors: crate::text::FaceDescriptors::default(),
                },
            )),
        });
        let events = document.take_pending_font_face_events();
        assert_eq!(events.len(), 1, "the advance settles the rule once");
        assert_eq!(events[0].status, FontFaceLoadStatus::Error);
        assert_eq!(events[0].id, id);
    }

    #[test]
    fn font_face_status_tracks_loading_and_persists_after_drain() {
        use crate::font_face_events::FontFaceRuleStatus;

        let mut document = BaseDocument::new(DocumentConfig::default());
        let rule = font_face_rule(
            &mut document,
            "@font-face { font-family: TestFace; src: url(https://example.test/font.ttf) }",
        );
        let id = document.font_face_id(&rule, 7);
        assert_eq!(document.font_face_status(id), FontFaceRuleStatus::Unloaded);

        let key = FontFaceLoadKey {
            id,
            rule: rule.clone(),
            sheet_url: None,
            source_index: 0,
            cssom_sheet: 7,
        };
        document.load_font_face_sources(key.clone(), None);
        assert_eq!(document.font_face_status(id), FontFaceRuleStatus::Loading);

        document.load_resource(ResourceLoadResponse {
            request_id: 0,
            request_url: String::new(),
            node_id: None,
            resolved_url: Some(String::from("https://example.test/font.ttf")),
            image_key: None,
            object_generation: None,
            origin_clean: false,
            font_face: Some(key),
            result: Ok(Resource::Font(
                blitz_traits::net::Bytes::from_static(crate::BULLET_FONT),
                crate::net::FontFaceOverrides {
                    family_name: Some(String::from("TestFace")),
                    descriptors: crate::text::FaceDescriptors::default(),
                },
            )),
        });
        let events = document.take_pending_font_face_events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].status, FontFaceLoadStatus::Loaded);
        assert_eq!(document.font_face_status(id), FontFaceRuleStatus::Loaded);
    }
}

#[cfg(test)]
mod lazy_loading_tests {
    use super::*;
    use crate::{Attribute, qual_name};
    use blitz_traits::shell::ColorScheme;

    /// A document whose body has `body_style` and `text`, plus whatever
    /// `extra` appends. `css` is an author sheet owned by the body.
    fn build_document(
        css: &str,
        body_style: &str,
        text: &str,
        extra: impl FnOnce(&mut BaseDocument, NodeId),
    ) -> BaseDocument {
        let mut doc = BaseDocument::new(DocumentConfig {
            viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
            base_url: Some(String::from("https://example.test/")),
            resource_loading_enabled: true,
            ..Default::default()
        });
        let root = doc.root_node().id;
        let html = doc.mutate().create_element(
            qual_name!("html"),
            vec![Attribute {
                name: qual_name!("style"),
                value: "display: block".into(),
            }],
        );
        let body = doc.mutate().create_element(
            qual_name!("body"),
            vec![Attribute {
                name: qual_name!("style"),
                value: format!("display: block; {body_style}").into(),
            }],
        );
        if !text.is_empty() {
            let text_node = doc.mutate().create_text_node(text);
            doc.mutate().append_children(body, &[text_node]);
        }
        extra(&mut doc, body);
        doc.mutate().append_children(html, &[body]);
        doc.mutate().append_children(root, &[html]);
        let sheet = doc.make_stylesheet(css, Origin::Author);
        doc.add_stylesheet_for_node(sheet, body);
        doc
    }

    #[test]
    fn only_the_family_the_document_uses_is_fetched() {
        // The `Unused` face must stay unloaded: a `@font-face` with no user
        // is never downloaded
        // (<https://drafts.csswg.org/css-fonts-4/#font-face-rule-processing>).
        let mut doc = build_document(
            "@font-face { font-family: Used; src: url(used.ttf) }
             @font-face { font-family: Unused; src: url(unused.ttf) }",
            "font-family: Used",
            "body text",
            |_, _| {},
        );
        doc.resolve_at_time_origin();

        assert_eq!(doc.take_resource_requests().len(), 1);
        assert_eq!(doc.font_faces.len(), 2);
        assert!(doc.font_faces[0].started);
        assert_eq!(doc.font_faces[1].family, "unused");
        assert!(!doc.font_faces[1].started);
    }

    #[test]
    fn a_face_is_fetched_only_when_its_unicode_range_covers_rendered_text() {
        let css = "@font-face {
            font-family: Icons;
            src: url(icons.ttf);
            unicode-range: U+E000-E0FF;
        }";

        // ASCII text is outside the range, so the face is not needed.
        let mut doc = build_document(css, "font-family: Icons", "plain ascii", |_, _| {});
        doc.resolve_at_time_origin();
        assert_eq!(doc.take_resource_requests().len(), 0);
        assert_eq!(doc.font_faces.len(), 1);
        assert!(!doc.font_faces[0].started);

        // A private-use codepoint the range covers starts the fetch.
        let mut doc = build_document(css, "font-family: Icons", "\u{e000}", |_, _| {});
        doc.resolve_at_time_origin();
        assert_eq!(doc.take_resource_requests().len(), 1);
        assert!(doc.font_faces[0].started);
    }

    #[test]
    fn a_family_is_not_triggered_by_text_of_another_family() {
        // The codepoints that decide `unicode-range` are the ones rendered
        // with that family, not every codepoint in the document
        // (<https://drafts.csswg.org/css-fonts-4/#unicode-range-desc>).
        let mut doc = build_document(
            "@font-face {
                font-family: Icons;
                src: url(icons.ttf);
                unicode-range: U+E000-E0FF;
            }",
            "font-family: sans-serif",
            "\u{e000}",
            |doc, body| {
                let icon = doc.mutate().create_element(
                    qual_name!("div"),
                    vec![Attribute {
                        name: qual_name!("style"),
                        value: "font-family: Icons".into(),
                    }],
                );
                doc.mutate().append_children(body, &[icon]);
            },
        );
        doc.resolve_at_time_origin();

        assert_eq!(doc.take_resource_requests().len(), 0);
        assert!(!doc.font_faces[0].started);
    }

    #[test]
    fn only_the_weight_rendered_text_uses_is_fetched() {
        // A family declared at several weights loads only the face matching
        // the computed weight
        // (<https://drafts.csswg.org/css-fonts-4/#font-weight-matching>).
        let mut doc = build_document(
            "@font-face { font-family: Icons; font-weight: 100; src: url(thin.ttf) }
             @font-face { font-family: Icons; font-weight: 200; src: url(light.ttf) }
             @font-face { font-family: Icons; font-weight: 300; src: url(regular.ttf) }",
            "font-family: Icons; font-weight: 300",
            "body text",
            |_, _| {},
        );
        doc.resolve_at_time_origin();

        assert_eq!(doc.take_resource_requests().len(), 1);
        let started: Vec<bool> = doc.font_faces.iter().map(|face| face.started).collect();
        assert_eq!(started, vec![false, false, true]);
    }

    #[test]
    fn a_missing_weight_starts_the_nearest_face() {
        // No face is declared at 600, so the weight search goes up first
        // (<https://drafts.csswg.org/css-fonts-4/#font-weight-matching>).
        let mut doc = build_document(
            "@font-face { font-family: Text; font-weight: 400; src: url(normal.ttf) }
             @font-face { font-family: Text; font-weight: 700; src: url(bold.ttf) }",
            "font-family: Text; font-weight: 600",
            "body text",
            |_, _| {},
        );
        doc.resolve_at_time_origin();

        assert_eq!(doc.take_resource_requests().len(), 1);
        let started: Vec<bool> = doc.font_faces.iter().map(|face| face.started).collect();
        assert_eq!(started, vec![false, true]);
    }

    #[test]
    fn only_the_style_rendered_text_uses_is_fetched() {
        let css = "@font-face { font-family: Text; font-style: normal; src: url(roman.ttf) }
                   @font-face { font-family: Text; font-style: italic; src: url(italic.ttf) }";
        let mut doc = build_document(css, "font-family: Text", "body text", |_, _| {});
        doc.resolve_at_time_origin();
        assert_eq!(doc.take_resource_requests().len(), 1);
        let started: Vec<bool> = doc.font_faces.iter().map(|face| face.started).collect();
        assert_eq!(started, vec![true, false]);

        let mut doc = build_document(
            css,
            "font-family: Text; font-style: italic",
            "body text",
            |_, _| {},
        );
        doc.resolve_at_time_origin();
        assert_eq!(doc.take_resource_requests().len(), 1);
        let started: Vec<bool> = doc.font_faces.iter().map(|face| face.started).collect();
        assert_eq!(started, vec![false, true]);
    }

    #[test]
    fn a_family_used_only_by_a_generated_box_is_fetched() {
        let mut doc = build_document(
            "@font-face { font-family: IconFace; src: url(icon.ttf) }
             .icon::before { content: \"\\e000\"; font-family: IconFace }",
            "",
            "",
            |doc, body| {
                let icon = doc.mutate().create_element(
                    qual_name!("div"),
                    vec![Attribute {
                        name: qual_name!("class"),
                        value: "icon".into(),
                    }],
                );
                doc.mutate().append_children(body, &[icon]);
            },
        );
        doc.resolve_at_time_origin();

        assert_eq!(doc.take_resource_requests().len(), 1);
        assert!(doc.font_faces[0].started);
    }

    #[test]
    fn a_face_for_text_in_a_hidden_subtree_is_not_fetched() {
        let mut doc = build_document(
            "@font-face { font-family: HiddenFace; src: url(hidden.ttf) }",
            "",
            "",
            |doc, body| {
                let hidden = doc.mutate().create_element(
                    qual_name!("div"),
                    vec![Attribute {
                        name: qual_name!("style"),
                        value: "display: none; font-family: HiddenFace".into(),
                    }],
                );
                let text = doc.mutate().create_text_node("hidden text");
                doc.mutate().append_children(hidden, &[text]);
                doc.mutate().append_children(body, &[hidden]);
            },
        );
        doc.resolve_at_time_origin();

        assert_eq!(doc.take_resource_requests().len(), 0);
        assert_eq!(doc.font_faces.len(), 1);
        assert!(!doc.font_faces[0].started);
    }

    #[test]
    fn a_face_used_by_an_input_value_is_fetched() {
        let mut doc = build_document(
            "@font-face { font-family: InputFace; src: url(input.ttf) }
             input { font-family: InputFace }",
            "",
            "",
            |doc, body| {
                let input = doc.mutate().create_element(
                    qual_name!("input"),
                    vec![Attribute {
                        name: qual_name!("value"),
                        value: "hello".into(),
                    }],
                );
                doc.mutate().append_children(body, &[input]);
            },
        );
        doc.resolve_at_time_origin();

        assert_eq!(doc.take_resource_requests().len(), 1);
    }

    fn image_attributes(id: &str, src: &str, lazy: bool) -> Vec<Attribute> {
        let mut attributes = vec![
            Attribute {
                name: qual_name!("id"),
                value: id.into(),
            },
            Attribute {
                name: qual_name!("src"),
                value: src.into(),
            },
        ];
        if lazy {
            attributes.push(Attribute {
                name: qual_name!("loading"),
                value: "lazy".into(),
            });
        }
        attributes
    }

    fn spacer(height: &str) -> Attribute {
        Attribute {
            name: qual_name!("style"),
            value: format!("display: block; height: {height}").into(),
        }
    }

    #[test]
    fn a_lazy_image_waits_until_it_reaches_the_viewport() {
        // One viewport of margin: the far image is 2000px down in a 300px
        // viewport, so the first resolve leaves it deferred and the scroll
        // brings it close enough
        // (<https://html.spec.whatwg.org/multipage/images.html#lazy-loading>).
        let mut doc = build_document("", "margin: 0", "", |doc, body| {
            let top = doc
                .mutate()
                .create_element(qual_name!("img"), image_attributes("top", "top.png", false));
            let gap = doc
                .mutate()
                .create_element(qual_name!("div"), vec![spacer("2000px")]);
            let far = doc
                .mutate()
                .create_element(qual_name!("img"), image_attributes("far", "far.png", true));
            doc.mutate().append_children(body, &[top, gap, far]);
        });

        doc.resolve_at_time_origin();
        let far = doc.get_element_by_id("far").unwrap();
        assert_eq!(
            doc.take_resource_requests().len(),
            1,
            "only the eager image is fetched"
        );
        assert!(doc.image_requests[&far].deferred);

        doc.set_viewport_scroll(crate::Point { x: 0.0, y: 1800.0 });
        doc.resolve_frame(Timestamp::from_duration(
            std::time::Duration::from_secs_f64(0.016),
        ));
        assert_eq!(
            doc.take_resource_requests().len(),
            1,
            "the scrolled-to image is fetched"
        );
        assert!(!doc.image_requests[&far].deferred);
    }

    #[test]
    fn a_deferred_image_does_not_report_a_start_until_triggered() {
        let mut doc = BaseDocument::new(DocumentConfig {
            viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
            base_url: Some(String::from("https://example.test/")),
            resource_loading_enabled: true,
            ..Default::default()
        });
        let root = doc.root_node().id;
        let html = doc.mutate().create_element(
            qual_name!("html"),
            vec![Attribute {
                name: qual_name!("style"),
                value: "display: block".into(),
            }],
        );
        let body = doc.mutate().create_element(
            qual_name!("body"),
            vec![Attribute {
                name: qual_name!("style"),
                value: "display: block; margin: 0".into(),
            }],
        );
        let far = doc
            .mutate()
            .create_element(qual_name!("img"), image_attributes("far", "far.png", true));
        let gap = doc
            .mutate()
            .create_element(qual_name!("div"), vec![spacer("2000px")]);
        doc.mutate().append_children(body, &[gap, far]);
        doc.mutate().append_children(html, &[body]);
        doc.mutate().append_children(root, &[html]);

        doc.resolve_at_time_origin();
        let started = |settlements: Vec<crate::ImageSettlement>| -> Vec<NodeId> {
            settlements
                .into_iter()
                .filter(|s| matches!(s.outcome, crate::ImageOutcome::Started { .. }))
                .map(|s| s.node)
                .collect()
        };
        assert_eq!(
            started(doc.take_image_settlements()).len(),
            0,
            "a deferred image has not started its request"
        );

        doc.set_viewport_scroll(crate::Point { x: 0.0, y: 1800.0 });
        doc.resolve_frame(Timestamp::from_duration(
            std::time::Duration::from_secs_f64(0.016),
        ));
        assert_eq!(
            started(doc.take_image_settlements()),
            vec![far],
            "the trigger reports the start once"
        );
    }

    #[test]
    fn a_lazy_image_in_the_initial_viewport_loads_after_layout() {
        let mut doc = build_document("", "margin: 0", "", |doc, body| {
            let img = doc.mutate().create_element(
                qual_name!("img"),
                image_attributes("near", "near.png", true),
            );
            doc.mutate().append_children(body, &[img]);
        });

        doc.resolve_at_time_origin();
        assert_eq!(doc.take_resource_requests().len(), 1);
        let near = doc.get_element_by_id("near").unwrap();
        assert!(!doc.image_requests[&near].deferred);
    }
}

#[cfg(test)]
mod change_tracking_tests {
    use super::*;
    use crate::qual_name;
    use blitz_traits::shell::ColorScheme;

    #[test]
    fn mutations_and_focus_changes_are_tracked() {
        let mut doc = BaseDocument::new(DocumentConfig {
            viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
            ..Default::default()
        });
        let root_id = doc.root_node().id;
        let mut mutator = doc.mutate();
        let html = mutator.create_element(qual_name!("html"), vec![]);
        let body = mutator.create_element(qual_name!("body"), vec![]);
        let button = mutator.create_element(qual_name!("button"), vec![]);
        mutator.append_children(body, &[button]);
        mutator.append_children(html, &[body]);
        mutator.append_children(root_id, &[html]);
        drop(mutator);
        doc.resolve_at_frame_time();
        assert!(!doc.has_changes(), "a resolve consumes the pending changes");

        doc.mutate()
            .set_attribute(button, qual_name!("aria-label"), "Submit");
        assert!(doc.has_changes());

        doc.clear_changes();
        assert!(doc.set_focus_to(button));
        assert!(doc.has_changes());

        doc.clear_changes();
        doc.clear_focus();
        assert!(doc.has_changes());
    }
}

#[cfg(test)]
mod cascade_position_tests {
    use super::*;
    use crate::node::ShadowRootInit;
    use crate::{Attribute, UserAgentStylesheet, qual_name};
    use blitz_traits::shell::ColorScheme;

    fn text_color(doc: &BaseDocument, id: NodeId) -> String {
        format!(
            "{:?}",
            doc.primary_styles(id).unwrap().get_inherited_text().color
        )
    }

    fn document() -> BaseDocument {
        BaseDocument::new(DocumentConfig {
            viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
            ..Default::default()
        })
    }

    #[test]
    fn moving_a_style_element_moves_its_cascade_position() {
        let mut doc = document();
        let root = doc.root_node().id;
        let (first, second, paragraph, red, blue) = {
            let mut mutator = doc.mutate();
            let html = mutator.create_element(qual_name!("html"), vec![]);
            let body = mutator.create_element(qual_name!("body"), vec![]);
            let first = mutator.create_element(qual_name!("style"), vec![]);
            let first_text = mutator.create_text_node("p { color: rgb(1, 0, 0); }");
            mutator.append_children(first, &[first_text]);
            let second = mutator.create_element(qual_name!("style"), vec![]);
            let second_text = mutator.create_text_node("p { color: rgb(0, 0, 1); }");
            mutator.append_children(second, &[second_text]);
            let paragraph = mutator.create_element(qual_name!("p"), vec![]);
            let red = mutator.create_element(
                qual_name!("span"),
                vec![Attribute {
                    name: qual_name!("style"),
                    value: "color: rgb(1, 0, 0)".into(),
                }],
            );
            let blue = mutator.create_element(
                qual_name!("span"),
                vec![Attribute {
                    name: qual_name!("style"),
                    value: "color: rgb(0, 0, 1)".into(),
                }],
            );
            mutator.append_children(body, &[first, second, paragraph, red, blue]);
            mutator.append_children(html, &[body]);
            mutator.append_children(root, &[html]);
            (first, second, paragraph, red, blue)
        };
        doc.resolve_at_time_origin();
        assert_eq!(
            doc.stylesheet_owner_nodes().collect::<Vec<_>>(),
            vec![first, second],
            "document order is the earlier sheet, then the later one"
        );
        assert_eq!(
            text_color(&doc, paragraph),
            text_color(&doc, blue),
            "the later sheet wins before the move"
        );
        {
            let mut mutator = doc.mutate();
            mutator.remove_node(second);
            mutator.insert_nodes_before(first, &[second]);
        }
        doc.resolve_at_time_origin();
        assert_eq!(
            doc.stylesheet_owner_nodes().collect::<Vec<_>>(),
            vec![second, first],
            "moving the later sheet ahead of the earlier one changes owner order"
        );
        assert_eq!(
            text_color(&doc, paragraph),
            text_color(&doc, red),
            "the moved sheet wins after the move"
        );
    }

    // https://drafts.csswg.org/cssom/#remove-a-css-style-sheet
    #[test]
    fn a_replaced_sheet_is_kept_only_while_script_holds_it() {
        let mut doc = document();
        let root = doc.root_node().id;
        let style = {
            let mut mutator = doc.mutate();
            let html = mutator.create_element(qual_name!("html"), vec![]);
            let body = mutator.create_element(qual_name!("body"), vec![]);
            let style = mutator.create_element(qual_name!("style"), vec![]);
            mutator.append_children(body, &[style]);
            mutator.append_children(html, &[body]);
            mutator.append_children(root, &[html]);
            style
        };
        for rule in ["a {}", "b {}", "i {}"] {
            let mut mutator = doc.mutate();
            let text = mutator.create_text_node(rule);
            mutator.append_children(style, &[text]);
        }
        doc.resolve_at_time_origin();
        assert_eq!(
            doc.cssom_sheets.len(),
            1,
            "sheets no script reached are freed when the text changes"
        );
        let held = doc.hold_node_cssom_sheet_for_script(style).unwrap();
        {
            let mut mutator = doc.mutate();
            let text = mutator.create_text_node("u {}");
            mutator.append_children(style, &[text]);
        }
        doc.resolve_at_time_origin();
        let current = doc.node_cssom_sheet_id(style).unwrap();
        assert_ne!(current, held);
        assert_eq!(
            doc.cssom_sheets.len(),
            2,
            "the sheet script holds outlives its replacement"
        );
        assert!(!doc.cssom_sheets[&held].live);
        doc.mutate().remove_node(style);
        doc.resolve_at_time_origin();
        assert_eq!(doc.node_cssom_sheet_id(style), None);
        assert!(
            !doc.cssom_sheets.contains_key(&current),
            "removing the owner frees the sheet no script reached"
        );
        assert!(doc.cssom_sheets.contains_key(&held));
    }

    #[test]
    fn placeholder_shown_matches_an_empty_text_control() {
        let mut doc = document();
        doc.add_user_agent_stylesheet(UserAgentStylesheet::parse(
            "input:placeholder-shown { color: rgb(9, 8, 7); }",
        ));
        let root = doc.root_node().id;
        let (empty, filled) = {
            let mut mutator = doc.mutate();
            let html = mutator.create_element(qual_name!("html"), vec![]);
            let body = mutator.create_element(qual_name!("body"), vec![]);
            let empty = mutator.create_element(
                qual_name!("input"),
                vec![Attribute {
                    name: qual_name!("placeholder"),
                    value: "Search".into(),
                }],
            );
            let filled = mutator.create_element(
                qual_name!("input"),
                vec![
                    Attribute {
                        name: qual_name!("placeholder"),
                        value: "Search".into(),
                    },
                    Attribute {
                        name: qual_name!("value"),
                        value: "typed".into(),
                    },
                ],
            );
            mutator.append_children(body, &[empty, filled]);
            mutator.append_children(html, &[body]);
            mutator.append_children(root, &[html]);
            (empty, filled)
        };
        doc.resolve_at_time_origin();
        assert_ne!(
            text_color(&doc, empty),
            text_color(&doc, filled),
            "only the empty control shows its placeholder"
        );

        {
            let mut mutator = doc.mutate();
            mutator.set_attribute(filled, qual_name!("value"), "");
        }
        doc.resolve_at_time_origin();
        assert_eq!(
            text_color(&doc, empty),
            text_color(&doc, filled),
            "clearing the value shows the placeholder"
        );

        {
            let mut mutator = doc.mutate();
            mutator.set_value(empty, "typed".to_owned(), Dirtiness::Set);
        }
        assert_eq!(
            doc.nodes[empty].attr(local_name!("value")),
            None,
            "typing does not write the value attribute"
        );
        doc.resolve_at_time_origin();
        assert_ne!(
            text_color(&doc, empty),
            text_color(&doc, filled),
            "a non-empty editor hides the placeholder"
        );
        assert!(
            !doc.nodes[empty]
                .element_data()
                .unwrap()
                .element_state
                .contains(style_dom::ElementState::PLACEHOLDER_SHOWN),
            "PLACEHOLDER_SHOWN follows the editor"
        );
    }

    #[test]
    fn move_node_reorders_sheets_without_reloading_them() {
        let mut doc = document();
        let root = doc.root_node().id;
        let (first, second, paragraph) = {
            let mut mutator = doc.mutate();
            let html = mutator.create_element(qual_name!("html"), vec![]);
            let body = mutator.create_element(qual_name!("body"), vec![]);
            let first = mutator.create_element(qual_name!("style"), vec![]);
            let first_text = mutator.create_text_node("p { color: rgb(1, 0, 0); }");
            mutator.append_children(first, &[first_text]);
            let second = mutator.create_element(qual_name!("style"), vec![]);
            let second_text = mutator.create_text_node("p { color: rgb(0, 0, 1); }");
            mutator.append_children(second, &[second_text]);
            let paragraph = mutator.create_element(qual_name!("p"), vec![]);
            mutator.append_children(body, &[first, second, paragraph]);
            mutator.append_children(html, &[body]);
            mutator.append_children(root, &[html]);
            (first, second, paragraph)
        };
        doc.resolve_at_time_origin();
        let before = text_color(&doc, paragraph);
        let generation = doc.stylesheet_generation;
        let parent = doc.nodes[first].parent.unwrap();
        {
            let mut mutator = doc.mutate();
            mutator.move_node(first, parent, None);
        }
        assert_eq!(
            doc.stylesheet_generation, generation,
            "a move does not rebuild the sheet"
        );
        assert!(doc.nodes[first].flags.is_in_document());
        doc.resolve_at_time_origin();
        assert_ne!(
            before,
            text_color(&doc, paragraph),
            "moving the earlier sheet after the later one should change the winning color"
        );
        let _ = second;
    }

    #[test]
    fn shadow_root_hosts_its_children() {
        let mut doc = document();
        let root = doc.root_node().id;
        let (div, shadow, child) = {
            let mut mutator = doc.mutate();
            let html = mutator.create_element(qual_name!("html"), vec![]);
            let body = mutator.create_element(qual_name!("body"), vec![]);
            let div = mutator.create_element(qual_name!("div"), vec![]);
            mutator.append_children(body, &[div]);
            mutator.append_children(html, &[body]);
            mutator.append_children(root, &[html]);
            let shadow = mutator.attach_shadow_root(div, ShadowRootInit::default());
            let child = mutator.create_element(qual_name!("span"), vec![]);
            mutator.append_children(shadow, &[child]);
            (div, shadow, child)
        };
        assert_eq!(
            doc.nodes[div].element_data().unwrap().shadow_root(),
            Some(shadow)
        );
        assert_eq!(doc.nodes[child].parent, Some(shadow));
        doc.resolve_at_time_origin();
    }

    #[test]
    fn shadow_host_styles_light_and_shadow_children() {
        let mut doc = document();
        let root = doc.root_node().id;
        let (shadow_child, light_child) = {
            let mut mutator = doc.mutate();
            let html = mutator.create_element(qual_name!("html"), vec![]);
            let body = mutator.create_element(qual_name!("body"), vec![]);
            let host = mutator.create_element(qual_name!("div"), vec![]);
            mutator.append_children(body, &[host]);
            mutator.append_children(html, &[body]);
            mutator.append_children(root, &[html]);
            let shadow = mutator.attach_shadow_root(host, ShadowRootInit::default());
            let shadow_child = mutator.create_element(qual_name!("p"), vec![]);
            mutator.append_children(shadow, &[shadow_child]);
            let light_child = mutator.create_element(qual_name!("span"), vec![]);
            mutator.append_children(host, &[light_child]);
            (shadow_child, light_child)
        };
        doc.resolve_at_time_origin();
        assert!(doc.primary_styles(shadow_child).is_some());
        assert!(doc.primary_styles(light_child).is_some());
    }

    #[test]
    fn position_fixed_element_from_point_while_scrolled() {
        let mut doc = document();
        doc.set_viewport(blitz_traits::shell::Viewport::new(
            800,
            600,
            1.0,
            ColorScheme::Light,
        ));
        let root = doc.root_node().id;
        let (fixed, fixed_hoisted) = {
            let mut mutator = doc.mutate();
            let html = mutator.create_element(
                qual_name!("html"),
                vec![Attribute {
                    name: qual_name!("style"),
                    value: "display: block;".into(),
                }],
            );
            let body = mutator.create_element(
                qual_name!("body"),
                vec![Attribute {
                    name: qual_name!("style"),
                    value: "display: block; margin: 0; height: 3000px;".into(),
                }],
            );
            let fixed = mutator.create_element(
                qual_name!("button"),
                vec![Attribute {
                    name: qual_name!("style"),
                    value: "display: block; position: fixed; top: 0; left: 0; width: 200px; height: 40px;".into(),
                }],
            );
            let fixed_hoisted = mutator.create_element(
                qual_name!("button"),
                vec![Attribute {
                    name: qual_name!("style"),
                    value: "display: block; position: fixed; top: 100px; left: 0; width: 200px; height: 40px; z-index: 10;".into(),
                }],
            );
            mutator.append_children(body, &[fixed, fixed_hoisted]);
            mutator.append_children(html, &[body]);
            mutator.append_children(root, &[html]);
            (fixed, fixed_hoisted)
        };
        doc.resolve_at_time_origin();
        assert_eq!(doc.element_from_point(50.0, 20.0), Some(fixed));
        assert_eq!(doc.element_from_point(50.0, 120.0), Some(fixed_hoisted));
        doc.set_viewport_scroll(crate::Point { x: 0.0, y: 500.0 });
        assert_eq!(doc.element_from_point(50.0, 20.0), Some(fixed));
        assert_eq!(doc.element_from_point(50.0, 120.0), Some(fixed_hoisted));
    }

    #[test]
    fn option_label_handles_empty_attr_whitespace_and_listbox_label() {
        let mut doc = document();
        let root = doc.root_node().id;
        let (opt_empty, opt_label, opt_ws) = {
            let mut mutator = doc.mutate();
            let html = mutator.create_element(qual_name!("html"), vec![]);
            let body = mutator.create_element(qual_name!("body"), vec![]);
            let select = mutator.create_element(
                qual_name!("select"),
                vec![Attribute {
                    name: qual_name!("size"),
                    value: "4".into(),
                }],
            );
            let opt_empty = mutator.create_element(
                qual_name!("option"),
                vec![Attribute {
                    name: qual_name!("label"),
                    value: "".into(),
                }],
            );
            let t1 = mutator.create_text_node("  Fallback   Text  ");
            mutator.append_children(opt_empty, &[t1]);

            let opt_label = mutator.create_element(
                qual_name!("option"),
                vec![Attribute {
                    name: qual_name!("label"),
                    value: "Label Text".into(),
                }],
            );
            let t2 = mutator.create_text_node("Element Text");
            mutator.append_children(opt_label, &[t2]);

            let opt_ws = mutator.create_element(qual_name!("option"), vec![]);
            let t3 = mutator.create_text_node("\n  Alpha\t\tBeta \n");
            let script = mutator.create_element(qual_name!("script"), vec![]);
            let st = mutator.create_text_node("ignored()");
            mutator.append_children(script, &[st]);
            mutator.append_children(opt_ws, &[t3, script]);

            mutator.append_children(select, &[opt_empty, opt_label, opt_ws]);
            mutator.append_children(body, &[select]);
            mutator.append_children(html, &[body]);
            mutator.append_children(root, &[html]);
            (opt_empty, opt_label, opt_ws)
        };
        doc.resolve_at_time_origin();
        assert_eq!(
            crate::layout::inline::option_shown_text(&doc.nodes, opt_empty).as_deref(),
            Some("Fallback Text")
        );
        assert_eq!(
            crate::layout::inline::option_shown_text(&doc.nodes, opt_label).as_deref(),
            Some("Label Text")
        );
        assert_eq!(
            crate::layout::inline::option_shown_text(&doc.nodes, opt_ws).as_deref(),
            Some("Alpha Beta")
        );
    }

    #[test]
    fn shadow_root_attached_after_layout_relays_out() {
        let mut doc = document();
        let root = doc.root_node().id;
        let host = {
            let mut mutator = doc.mutate();
            let html = mutator.create_element(
                qual_name!("html"),
                vec![Attribute {
                    name: qual_name!("style"),
                    value: "display: block;".into(),
                }],
            );
            let body = mutator.create_element(
                qual_name!("body"),
                vec![Attribute {
                    name: qual_name!("style"),
                    value: "display: block; margin: 0;".into(),
                }],
            );
            let host = mutator.create_element(
                qual_name!("div"),
                vec![Attribute {
                    name: qual_name!("style"),
                    value: "display: block; width: 100px; height: 100px;".into(),
                }],
            );
            mutator.append_children(body, &[host]);
            mutator.append_children(html, &[body]);
            mutator.append_children(root, &[html]);
            host
        };
        doc.resolve_at_time_origin();
        let shadow_child = {
            let mut mutator = doc.mutate();
            let shadow = mutator.attach_shadow_root(host, ShadowRootInit::default());
            let shadow_child = mutator.create_element(
                qual_name!("p"),
                vec![Attribute {
                    name: qual_name!("style"),
                    value: "display: block; width: 100px; height: 100px;".into(),
                }],
            );
            mutator.append_children(shadow, &[shadow_child]);
            shadow_child
        };
        doc.resolve_at_time_origin();
        assert!(
            doc.primary_styles(shadow_child).is_some(),
            "a shadow child appended after layout must be styled"
        );
        let layout = doc.layout().final_layout(shadow_child);
        assert_eq!(layout.size.width, 100.0);
        assert_eq!(layout.size.height, 100.0);
    }

    #[test]
    fn viewport_resize_with_display_none_descendant_does_not_panic() {
        let mut doc = document();
        doc.set_viewport(blitz_traits::shell::Viewport::new(
            800,
            600,
            1.0,
            ColorScheme::Light,
        ));
        let root = doc.root_node().id;
        let (vh_box, hidden) = {
            let mut mutator = doc.mutate();
            let html = mutator.create_element(
                qual_name!("html"),
                vec![Attribute {
                    name: qual_name!("style"),
                    value: "display: block;".into(),
                }],
            );
            let body = mutator.create_element(
                qual_name!("body"),
                vec![Attribute {
                    name: qual_name!("style"),
                    value: "display: block; margin: 0;".into(),
                }],
            );
            let vh_box = mutator.create_element(
                qual_name!("div"),
                vec![Attribute {
                    name: qual_name!("style"),
                    value: "display: block; height: 50vh;".into(),
                }],
            );
            let hidden = mutator.create_element(
                qual_name!("div"),
                vec![Attribute {
                    name: qual_name!("style"),
                    value: "display: none;".into(),
                }],
            );
            mutator.append_children(body, &[vh_box, hidden]);
            mutator.append_children(html, &[body]);
            mutator.append_children(root, &[html]);
            (vh_box, hidden)
        };
        doc.resolve_at_time_origin();
        assert_eq!(doc.layout().final_layout(vh_box).size.height, 300.0);

        {
            let mut mutator = doc.mutate();
            let late_child = mutator.create_element(qual_name!("span"), vec![]);
            mutator.append_children(hidden, &[late_child]);
        }

        doc.set_viewport(blitz_traits::shell::Viewport::new(
            800,
            1200,
            1.0,
            ColorScheme::Light,
        ));
        doc.resolve_at_time_origin();
        assert_eq!(doc.layout().final_layout(vh_box).size.height, 600.0);
    }

    #[test]
    fn inert_document_selector_queries_allocate_no_element_style_slots() {
        let mut doc = document();
        let root = doc.root_node().id;
        let (div, span) = {
            let mut mutator = doc.mutate();
            let html = mutator.create_element(qual_name!("html"), vec![]);
            let body = mutator.create_element(qual_name!("body"), vec![]);
            let div = mutator.create_element(
                qual_name!("div"),
                vec![Attribute {
                    name: qual_name!("class"),
                    value: "box".into(),
                }],
            );
            let span = mutator.create_element(
                qual_name!("span"),
                vec![Attribute {
                    name: qual_name!("id"),
                    value: "leaf".into(),
                }],
            );
            mutator.append_children(div, &[span]);
            mutator.append_children(body, &[div]);
            mutator.append_children(html, &[body]);
            mutator.append_children(root, &[html]);
            (div, span)
        };
        assert_eq!(
            doc.styles().len(),
            1,
            "fresh document only has the root Document StyleSlot"
        );
        assert_eq!(
            doc.query_selector(".box > #leaf").expect("valid selector"),
            Some(span)
        );
        assert_eq!(
            doc.query_selector_all("div, span")
                .expect("valid selector")
                .as_slice(),
            &[div, span]
        );
        assert!(doc.matches_selector(span, "#leaf").expect("valid selector"));
        assert_eq!(
            doc.styles().len(),
            1,
            "selector matching on an unstyled document must not allocate element StyleSlots"
        );
        assert!(
            doc.layout().is_empty(),
            "unstyled document must allocate zero BoxSlots in LayoutTable"
        );
        assert!(
            doc.fragment_tree().is_empty(),
            "unstyled document must have an empty FragmentTree"
        );
        assert!(
            std::mem::size_of::<ElementData>() <= 128,
            "ElementData should stay compact after extracting StyleTable, ElementRareData, and LayoutTable, got {} bytes",
            std::mem::size_of::<ElementData>()
        );
        assert!(
            std::mem::size_of::<Node>() <= 192,
            "Node should stay compact after extracting all layout and paint state, got {} bytes",
            std::mem::size_of::<Node>()
        );
    }

    #[test]
    fn layout_table_fragment_tree_and_fc_cache_lifecycle() {
        let mut doc = document();
        doc.set_viewport(blitz_traits::shell::Viewport::new(
            800,
            600,
            1.0,
            ColorScheme::Light,
        ));
        let root = doc.root_node().id;
        let fc_box = {
            let mut mutator = doc.mutate();
            let html = mutator.create_element(
                qual_name!("html"),
                vec![Attribute {
                    name: qual_name!("style"),
                    value: "display: block;".into(),
                }],
            );
            let body = mutator.create_element(
                qual_name!("body"),
                vec![Attribute {
                    name: qual_name!("style"),
                    value: "display: flex; margin: 0;".into(),
                }],
            );
            let fc_box = mutator.create_element(
                qual_name!("div"),
                vec![Attribute {
                    name: qual_name!("style"),
                    value: "display: flow-root; width: 120px; height: 80px;".into(),
                }],
            );
            mutator.append_children(body, &[fc_box]);
            mutator.append_children(html, &[body]);
            mutator.append_children(root, &[html]);
            fc_box
        };
        assert!(doc.layout().is_empty());
        assert!(doc.fragment_tree().is_empty());

        doc.resolve_at_time_origin();
        assert!(!doc.layout().is_empty());
        assert!(!doc.fragment_tree().is_empty());
        assert!(
            !doc.layout().fc_cache().is_empty(),
            "formatting-context root should populate FcSubtreeCache"
        );
        assert_eq!(doc.layout().final_layout(fc_box).size.width, 120.0);
        let frag = doc
            .fragment_tree()
            .fragment_for_node(fc_box)
            .expect("fc_box fragment must exist");
        assert_eq!(frag.final_layout.size.width, 120.0);
        assert_eq!(frag.final_layout.size.height, 80.0);
        assert_eq!(doc.element_from_point(50.0, 40.0), Some(fc_box));

        {
            let mut mutator = doc.mutate();
            mutator.set_style_property(fc_box, "width", "240px");
        }
        doc.resolve_at_time_origin();
        assert_eq!(doc.layout().final_layout(fc_box).size.width, 240.0);
        assert_eq!(
            doc.fragment_tree()
                .fragment_for_node(fc_box)
                .unwrap()
                .final_layout
                .size
                .width,
            240.0
        );

        doc.drop_rendering_state();
        assert!(doc.layout().is_empty());
        assert!(doc.fragment_tree().is_empty());

        doc.resolve_at_time_origin();
        assert!(!doc.layout().is_empty());
        assert!(!doc.fragment_tree().is_empty());
        assert_eq!(
            doc.fragment_tree()
                .fragment_for_node(fc_box)
                .unwrap()
                .final_layout
                .size
                .width,
            240.0
        );
    }
}
