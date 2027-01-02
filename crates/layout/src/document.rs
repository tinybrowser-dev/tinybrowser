use crate::Attribute;
use crate::Dirtiness;
use crate::LayoutNodeExt;
use crate::NodeTree;
use crate::StyleTable;
use crate::layout::construct::ConstructionTask;
use crate::layout::damage::ALL_DAMAGE;
use crate::layout::inline::{InlineFragment, InlineFragments};
use crate::mutator::ViewportMut;
use crate::net::{
    PendingImport, PendingResourceKind, Resource, ResourceLoadResponse, ResourceRequest,
    StylesheetLoader,
};
use crate::node::{
    CustomElementRegistry, ImageData, NodeFlags, RasterImageData, SpecialElementData, Status,
    TextBrush,
};
use crate::parley_web::{InlineBuilderScratch, TextEditorDriver};
use crate::scrolling::{ScrollAnimations, ScrollTarget};
use crate::stylo_driver::{DeviceChanges, make_device, make_media_data};
use crate::stylo_driver::{StyleView, UserAgentStylesheet, init_stylo_prefs};
use crate::stylo_taffy::CopyStyleGetters;
use crate::traversal::TreeTraverser;
use crate::util::ImageType;
use crate::{
    DocumentConfig, DocumentMutator, DummyHtmlParserProvider, ElementData, FormControlState,
    HtmlParserProvider, Node, NodeData, StyleThreading, TextNodeData, nsname,
};
use bitflags::bitflags;
use dom::DocumentUrl;
use dom::HitResult;
use dom::NodeId;
use dom::request::{AbortSignal, Bytes, Request, ResponseInfo};
use dom::shell::Viewport;
use dom::time::Timestamp;
use linebender_resource_handle::Blob;
use markup5ever::{LocalName, local_name};
use parley::FontContext;
use selectors::matching::QuirksMode;
use servo_style::Atom;
use servo_style::animation::{AnimationSetKey, DocumentAnimationSet};
use servo_style::attr::{AttrIdentifier, AttrValue};
use servo_style::computed_value_flags::ComputedValueFlags;
use servo_style::invalidation::element::restyle_hints::RestyleHint;
use servo_style::media_queries::MediaType;
use servo_style::properties::style_structs::Font;
use servo_style::properties::{
    ComputedValues, PropertyDeclarationBlock, PropertyId, parse_style_attribute,
};
use servo_style::selector_parser::{ServoElementSnapshot, SnapshotFlags};
use servo_style::servo_arc::Arc as ServoArc;
use servo_style::values::GenericAtomIdent;
use servo_style::{
    device::Device,
    media_queries::MediaList,
    selector_parser::SnapshotMap,
    shared_lock::{Locked, SharedRwLock, StylesheetGuards},
    stylesheets::{
        AllowImportRules, CssRuleType, DocumentStyleSheet, FontFaceRule, Origin, Stylesheet,
        StylesheetInDocument, UrlExtraData,
    },
    stylist::Stylist,
};
use smallvec::SmallVec;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::{Deref, DerefMut};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;
use style::driver::script_animations::ScriptAnimations;
use style::{DocumentUrlExt, StyledNodeExt, from_style_quirks_mode, to_style_quirks_mode};
use style_dom::ElementState;
use url::Url;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FocusSource {
    Keyboard,
    Pointer,
    Script,
}

#[expect(
    clippy::struct_excessive_bools,
    reason = "CSS layout/paint state flags"
)]
pub struct BaseDocument {
    id: usize,
    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#document-base-url
    pub(crate) url: DocumentUrl,
    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#fallback-base-url — has the origin of the document, which a base element does not change
    pub(crate) fallback_base_url: Url,
    // https://dom.spec.whatwg.org/#concept-document-encoding
    pub(crate) character_set: &'static encoding_rs::Encoding,
    pub(crate) url_extra_data: UrlExtraData,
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

    pub(crate) doc_id: u32,
    pub(crate) quirks_mode: dom::QuirksMode,
    pub(crate) quirks_locked: bool,
    pub(crate) geometry_generation: AtomicU64,
    pub(crate) viewport_scroll: crate::Point<f64>,
    pub(crate) is_html_document: bool,
    pub(crate) styles: StyleTable,
    pub(crate) layout: crate::LayoutTable,
    fragment_tree: std::cell::OnceCell<crate::FragmentTree>,
    pub(crate) root_node_id: NodeId,

    pub(crate) stylist: Stylist,
    pub(crate) animations: DocumentAnimationSet,
    pub(crate) script_animations: ScriptAnimations,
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

    pub(crate) image_cache: crate::util::ImageCache,
    pub(crate) pending_images: HashMap<ImageKey, PendingImage>,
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

#[derive(Clone, Copy)]
pub struct DocRef<'a> {
    pub nodes: &'a NodeTree,
    pub doc: &'a BaseDocument,
}

pub struct DocMut<'a> {
    pub nodes: &'a mut NodeTree,
    pub doc: &'a mut BaseDocument,
}

pub struct StandaloneDocument {
    pub nodes: NodeTree,
    pub base: BaseDocument,
}

impl Deref for DocRef<'_> {
    type Target = BaseDocument;

    #[inline]
    fn deref(&self) -> &BaseDocument {
        self.doc
    }
}

impl Deref for DocMut<'_> {
    type Target = BaseDocument;

    #[inline]
    fn deref(&self) -> &BaseDocument {
        self.doc
    }
}

impl DerefMut for DocMut<'_> {
    #[inline]
    fn deref_mut(&mut self) -> &mut BaseDocument {
        self.doc
    }
}

impl<'a> DocRef<'a> {
    #[inline]
    #[must_use]
    pub fn new(nodes: &'a NodeTree, doc: &'a BaseDocument) -> Self {
        Self { nodes, doc }
    }

    #[inline]
    #[must_use]
    pub fn tree(self) -> &'a NodeTree {
        self.nodes
    }

    #[inline]
    #[must_use]
    pub fn get_node(self, node_id: NodeId) -> Option<&'a Node> {
        self.nodes
            .get(node_id)
            .filter(|node| node.owner_document() == self.doc.doc_id)
    }

    #[inline]
    #[must_use]
    pub fn root_node(self) -> &'a Node {
        &self.nodes[self.doc.root_node_id]
    }

    #[inline]
    #[must_use]
    pub fn try_root_element(self) -> Option<&'a Node> {
        self.root_node().first_element_child(self.nodes)
    }

    #[inline]
    #[must_use]
    pub fn root_element(self) -> &'a Node {
        self.try_root_element().unwrap()
    }

    #[inline]
    #[must_use]
    pub fn node_count(self) -> usize {
        self.nodes.document_node_count(self.doc.doc_id)
    }

    #[inline]
    pub fn iter_nodes(self) -> impl Iterator<Item = (NodeId, &'a Node)> {
        self.nodes.iter_document(self.doc.doc_id)
    }
}

impl<'a> DocMut<'a> {
    #[inline]
    pub fn new(nodes: &'a mut NodeTree, doc: &'a mut BaseDocument) -> Self {
        Self { nodes, doc }
    }

    #[inline]
    #[must_use]
    pub fn as_ref(&self) -> DocRef<'_> {
        DocRef {
            nodes: self.nodes,
            doc: self.doc,
        }
    }

    #[inline]
    pub fn reborrow(&mut self) -> DocMut<'_> {
        DocMut {
            nodes: self.nodes,
            doc: self.doc,
        }
    }

    #[inline]
    #[must_use]
    pub fn tree(&self) -> &NodeTree {
        self.nodes
    }

    #[inline]
    pub fn tree_mut(&mut self) -> &mut NodeTree {
        self.nodes
    }

    #[inline]
    #[must_use]
    pub fn get_node(&self, node_id: NodeId) -> Option<&Node> {
        self.as_ref().get_node(node_id)
    }

    #[inline]
    pub fn get_node_mut(&mut self, node_id: NodeId) -> Option<&mut Node> {
        let doc_id = self.doc.doc_id;
        self.nodes
            .get_mut(node_id)
            .filter(|node| node.owner_document() == doc_id)
    }

    #[inline]
    #[must_use]
    pub fn root_node(&self) -> &Node {
        self.as_ref().root_node()
    }

    #[inline]
    pub fn root_node_mut(&mut self) -> &mut Node {
        &mut self.nodes[self.doc.root_node_id]
    }

    #[inline]
    #[must_use]
    pub fn try_root_element(&self) -> Option<&Node> {
        self.as_ref().try_root_element()
    }

    #[inline]
    #[must_use]
    pub fn root_element(&self) -> &Node {
        self.as_ref().root_element()
    }

    #[inline]
    #[must_use]
    pub fn node_count(&self) -> usize {
        self.as_ref().node_count()
    }

    #[inline]
    pub fn iter_nodes(&self) -> impl Iterator<Item = (NodeId, &Node)> {
        self.nodes.iter_document(self.doc.doc_id)
    }

    #[inline]
    pub fn mark_ancestors_dirty(&self, id: NodeId) {
        self.as_ref().mark_ancestors_dirty(id);
    }

    #[inline]
    pub fn mark_damaged(&self, id: NodeId) {
        self.as_ref().mark_damaged(id);
    }

    #[inline]
    #[must_use]
    pub fn get_element_by_id(&self, id: &str) -> Option<NodeId> {
        self.as_ref().get_element_by_id(id)
    }

    #[inline]
    #[must_use]
    pub fn get_fragment_target(&self, fragment: &str) -> Option<NodeId> {
        self.as_ref().get_fragment_target(fragment)
    }

    #[inline]
    #[must_use]
    pub fn find_element_by_tag_name(&self, tag: &LocalName) -> Option<&Node> {
        self.as_ref().find_element_by_tag_name(tag)
    }

    #[inline]
    #[must_use]
    pub fn find_body_node(&self) -> Option<&Node> {
        self.as_ref().find_body_node()
    }

    #[inline]
    #[must_use]
    pub fn find_head_node(&self) -> Option<&Node> {
        self.as_ref().find_head_node()
    }

    #[inline]
    #[must_use]
    pub fn find_title_node(&self) -> Option<&Node> {
        self.as_ref().find_title_node()
    }

    #[inline]
    #[must_use]
    pub fn hit(&self, x: f32, y: f32) -> Option<HitResult> {
        self.as_ref().hit(x, y)
    }

    #[inline]
    #[must_use]
    pub fn element_from_point(&self, x: f32, y: f32) -> Option<NodeId> {
        self.as_ref().element_from_point(x, y)
    }

    #[inline]
    #[must_use]
    pub fn elements_from_point(&self, x: f32, y: f32) -> Vec<NodeId> {
        self.as_ref().elements_from_point(x, y)
    }

    #[inline]
    #[must_use]
    pub fn offset_rect(&self, node_id: NodeId) -> Option<BoundingRect> {
        self.as_ref().offset_rect(node_id)
    }

    #[inline]
    #[must_use]
    pub fn is_in_template_contents(&self, node_id: NodeId) -> bool {
        self.as_ref().is_in_template_contents(node_id)
    }

    #[inline]
    #[must_use]
    pub fn look_up_custom_element_registry(&self, node_id: NodeId) -> CustomElementRegistry {
        self.as_ref().look_up_custom_element_registry(node_id)
    }

    #[inline]
    #[must_use]
    pub fn containing_shadow_root(&self, node_id: NodeId) -> Option<NodeId> {
        self.as_ref().containing_shadow_root(node_id)
    }

    #[inline]
    #[must_use]
    pub fn precedes_in_tree_order(&self, a: NodeId, b: NodeId) -> bool {
        self.as_ref().precedes_in_tree_order(a, b)
    }

    #[inline]
    #[must_use]
    pub fn is_inclusive_descendant(&self, node_id: NodeId, ancestor: NodeId) -> bool {
        self.as_ref().is_inclusive_descendant(node_id, ancestor)
    }

    #[inline]
    #[must_use]
    pub fn nearest_non_anonymous_ancestor(&self, node_id: NodeId) -> Option<NodeId> {
        self.as_ref().nearest_non_anonymous_ancestor(node_id)
    }

    #[inline]
    pub fn mark_live_nodes(&self, roots: &[NodeId], live: &mut HashSet<NodeId>) -> bool {
        self.as_ref().mark_live_nodes(roots, live)
    }

    #[inline]
    pub fn query_selector(
        &self,
        selector: &str,
    ) -> Result<Option<NodeId>, style_traits::ParseError> {
        self.as_ref().query_selector(selector)
    }

    #[inline]
    pub fn query_selector_all(
        &self,
        selector: &str,
    ) -> Result<SmallVec<[NodeId; 32]>, style_traits::ParseError> {
        self.as_ref().query_selector_all(selector)
    }

    #[inline]
    pub(crate) fn lazy_element_in_viewport(&self, node_id: NodeId) -> bool {
        self.as_ref().lazy_element_in_viewport(node_id)
    }

    #[inline]
    pub(crate) fn find_url_target(&self, fragment: &str) -> Option<NodeId> {
        self.as_ref().find_url_target(fragment)
    }

    #[inline]
    pub(crate) fn compute_has_canvas(&self) -> bool {
        self.as_ref().compute_has_canvas()
    }

    #[inline]
    #[must_use]
    pub fn node_chain(&self, node_id: NodeId) -> Vec<NodeId> {
        self.as_ref().node_chain(node_id)
    }

    #[inline]
    #[must_use]
    pub fn favicon_url(&self) -> Option<String> {
        self.as_ref().favicon_url()
    }
}

impl StandaloneDocument {
    #[must_use]
    pub fn new(config: DocumentConfig) -> Self {
        let mut nodes = NodeTree::new();
        let base = BaseDocument::new_in(&mut nodes, 0, config);
        Self { nodes, base }
    }

    #[inline]
    #[must_use]
    pub fn as_ref(&self) -> DocRef<'_> {
        DocRef {
            nodes: &self.nodes,
            doc: &self.base,
        }
    }

    #[inline]
    pub fn as_mut(&mut self) -> DocMut<'_> {
        DocMut {
            nodes: &mut self.nodes,
            doc: &mut self.base,
        }
    }
}

pub(crate) struct PendingImage {
    pub(crate) request_id: usize,
    pub(crate) waiters: Vec<(NodeId, ImageType)>,
}

#[derive(Default)]
pub(crate) struct DocumentScratch {
    pub(crate) keyed_children: Vec<((i32, i32), NodeId)>,
}

bitflags! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
    pub(crate) struct DocumentFlags: u8 {
        const RESOLVE_ALL_TRANSFORMS = 0b0000_0001;
    }
}

// https://drafts.csswg.org/cssom/#concept-css-style-sheet-origin-clean-flag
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

// https://html.spec.whatwg.org/multipage/urls-and-fetching.html#cors-settings-attributes
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ImageKey {
    pub url: Url,
    pub crossorigin: Option<dom::request::CorsSetting>,
    // https://fetch.spec.whatwg.org/#concept-request-integrity-metadata
    pub integrity: Option<String>,
    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#referrer-policy-attribute
    pub referrer_policy: Option<dom::request::ReferrerPolicy>,
}

impl ImageKey {
    #[must_use]
    pub fn of(request: &Request) -> Self {
        Self {
            url: request.url.clone(),
            crossorigin: request.crossorigin,
            integrity: request.integrity.clone(),
            referrer_policy: request.referrer_policy,
        }
    }

    pub(crate) fn fetch_mode(&self) -> ImageFetchMode {
        ImageFetchMode {
            crossorigin: self.crossorigin,
            integrity: self.integrity.clone(),
        }
    }
}

// https://html.spec.whatwg.org/multipage/images.html#list-of-available-images
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct ImageFetchMode {
    crossorigin: Option<dom::request::CorsSetting>,
    integrity: Option<String>,
}

#[derive(Clone, Debug)]
pub struct ImageRequestState {
    pub key: Option<ImageKey>,
    // https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
    pub status: ImageRequestStatus,
    pub final_url: Option<Url>,
    // https://html.spec.whatwg.org/multipage/canvas.html#the-image-argument
    pub origin_clean: bool,
    // https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
    pub generation: u64,
    // https://html.spec.whatwg.org/multipage/images.html#lazy-loading
    pub deferred: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageRequestStatus {
    Pending,
    Loaded,
    Failed,
}

// https://html.spec.whatwg.org/multipage/canvas.html#the-image-argument
#[derive(Clone)]
pub(crate) struct CachedImage {
    pub(crate) image: ImageData,
    pub(crate) origin_clean: bool,
    pub(crate) final_url: Option<Url>,
}

impl CachedImage {
    pub(crate) fn new(image: ImageData, final_url: Option<Url>, origin_clean: bool) -> Self {
        Self {
            image,
            origin_clean,
            final_url,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ImageSettlement {
    pub node: NodeId,
    pub outcome: ImageOutcome,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageOutcome {
    // https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
    Started { delays_load_event: bool },
    Loaded,
    Failed,
    // https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
    Aborted,
}

impl BaseDocument {
    #[must_use]
    pub fn image_request(&self, node: NodeId) -> Option<&ImageRequestState> {
        self.image_requests.get(&node)
    }

    pub(crate) fn take_pending(
        &mut self,
        key: &ImageKey,
        request_id: usize,
    ) -> Vec<(NodeId, ImageType)> {
        if self
            .pending_images
            .get(key)
            .is_none_or(|pending| pending.request_id != request_id)
        {
            return Vec::new();
        }
        self.pending_images
            .remove(key)
            .map_or_default(|pending| pending.waiters)
    }

    pub(crate) fn notify_image_settled(&mut self, node: NodeId, outcome: ImageOutcome) {
        self.pending_image_settlements
            .push(ImageSettlement { node, outcome });
    }

    pub fn take_image_settlements(&mut self) -> Vec<ImageSettlement> {
        std::mem::take(&mut self.pending_image_settlements)
    }

    #[must_use]
    pub fn has_pending_image_settlements(&self) -> bool {
        !self.pending_image_settlements.is_empty()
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
            let request = crate::net::stylesheet_request(style::request_modifiers::apply(
                crate::net::stamped_request(import.url.clone(), self.abort_signal.as_ref())
                    .kind(dom::request::RequestKind::Stylesheet)
                    .style_sheet(import.sheet_url),
                import.modifiers.as_deref(),
            ));
            self.enqueue_resource_request(
                request,
                PendingResourceKind::NestedStylesheet {
                    request_url: import.url,
                    media: import.media,
                    import_rule: import.import_rule,
                    import_depth: import.import_depth,
                    environment_encoding: import.environment_encoding,
                },
            );
        }
    }
}

fn snapshot_attribute(attr: &Attribute) -> (AttrIdentifier, AttrValue) {
    let ident = AttrIdentifier {
        local_name: GenericAtomIdent(attr.name.local.clone()),
        name: GenericAtomIdent(attr.name.local.clone()),
        namespace: GenericAtomIdent(attr.name.ns.clone()),
        prefix: None,
    };
    let text = attr.value.as_lossy_str();
    let value = match attr.name.local {
        local_name!("id") => AttrValue::Atom(Atom::from(text)),
        local_name!("class") => AttrValue::TokenList(
            OnceLock::from(text.to_owned()),
            text.split_ascii_whitespace().map(Atom::from).collect(),
        ),
        _ => AttrValue::String(text.to_owned()),
    };
    (ident, value)
}

impl DocMut<'_> {
    // https://html.spec.whatwg.org/multipage/images.html#relevant-mutations
    pub fn restart_image(&mut self, node: NodeId) {
        self.mutate()
            .load_image(node, crate::mutator::ImageMutation::Src);
    }

    // https://html.spec.whatwg.org/multipage/images.html#reacting-to-dom-mutations — the adopting steps of an img element update its image data.
    pub(crate) fn update_adopted_images(&mut self, subtree: &[NodeId]) {
        for &id in subtree {
            let is_image = crate::web_dom::tree::is_html_element(self.as_ref(), id, "img");
            if is_image {
                self.mutate()
                    .load_image(id, crate::mutator::ImageMutation::Adopt);
            }
        }
    }

    // https://drafts.csswg.org/css-syntax-3/#input-byte-stream
    fn parse_loaded_sheet(
        &mut self,
        bytes: &Bytes,
        (protocol, environment): (
            Option<&'static encoding_rs::Encoding>,
            &'static encoding_rs::Encoding,
        ),
        url: &Url,
        media: ServoArc<Locked<MediaList>>,
        import_depth: usize,
    ) -> ServoArc<Stylesheet> {
        let (sheet, imports) = crate::net::parse_stylesheet_bytes(
            bytes,
            protocol,
            environment,
            url,
            media,
            &self.guard,
            import_depth,
        );
        self.enqueue_import_requests(imports);
        ServoArc::new(sheet)
    }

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
                environment_encoding,
            } => {
                let media = ServoArc::new(self.guard.wrap(MediaList::empty()));
                let encodings = (info.charset, environment_encoding);
                let sheet = self.parse_loaded_sheet(&bytes, encodings, &request_url, media, 0);
                ResourceLoadResponse {
                    node_id: Some(node_id),
                    ..ResourceLoadResponse::new(
                        request_id,
                        &request_url,
                        resolved_url,
                        Ok(Resource::Css(DocumentStyleSheet(sheet))),
                    )
                }
            }
            PendingResourceKind::NestedStylesheet {
                request_url,
                media,
                import_rule,
                import_depth,
                environment_encoding,
            } => {
                let encodings = (info.charset, environment_encoding);
                let sheet =
                    self.parse_loaded_sheet(&bytes, encodings, &request_url, media, import_depth);
                ResourceLoadResponse::new(
                    request_id,
                    &request_url,
                    resolved_url,
                    Ok(Resource::ImportedCss(import_rule, sheet)),
                )
            }
            PendingResourceKind::FontFace {
                node_id,
                request_url,
                key,
                format,
                overrides,
            } => ResourceLoadResponse {
                node_id,
                font_face: Some(key),
                ..ResourceLoadResponse::new(
                    request_id,
                    &request_url,
                    resolved_url,
                    crate::net::parse_font_bytes(format, overrides, bytes),
                )
            },
            PendingResourceKind::Image {
                request_url,
                kind,
                key,
            } => ResourceLoadResponse {
                image_key: Some(key),
                origin_clean: info.origin_clean,
                ..ResourceLoadResponse::new(
                    request_id,
                    &request_url,
                    resolved_url,
                    crate::net::parse_image_bytes(kind, &self.font_ctx, bytes),
                )
            },
            PendingResourceKind::ObjectImage {
                node_id,
                request_url,
                generation,
            } => ResourceLoadResponse {
                node_id: Some(node_id),
                object_generation: Some(generation),
                origin_clean: info.origin_clean,
                ..ResourceLoadResponse::new(
                    request_id,
                    &request_url,
                    resolved_url,
                    crate::net::parse_image_bytes(ImageType::Image, &self.font_ctx, bytes),
                )
            },
        };
        self.load_resource(response);
    }

    pub fn fail_resource(&mut self, request_id: usize, url: String, error: String) {
        let Some(kind) = self.in_flight_resources.remove(&request_id) else {
            return;
        };
        self.request_redraw();
        let response = match kind {
            PendingResourceKind::Stylesheet {
                node_id,
                request_url,
                ..
            } => ResourceLoadResponse {
                node_id: Some(node_id),
                ..ResourceLoadResponse::new(request_id, &request_url, url, Err(error))
            },
            PendingResourceKind::NestedStylesheet { request_url, .. } => {
                ResourceLoadResponse::new(request_id, &request_url, url, Err(error))
            }
            PendingResourceKind::FontFace {
                node_id,
                request_url,
                key,
                ..
            } => ResourceLoadResponse {
                node_id,
                font_face: Some(key),
                ..ResourceLoadResponse::new(request_id, &request_url, url, Err(error))
            },
            PendingResourceKind::Image {
                request_url, key, ..
            } => ResourceLoadResponse {
                image_key: Some(key),
                ..ResourceLoadResponse::new(request_id, &request_url, url, Err(error))
            },
            PendingResourceKind::ObjectImage {
                node_id,
                request_url,
                generation,
            } => ResourceLoadResponse {
                node_id: Some(node_id),
                object_generation: Some(generation),
                ..ResourceLoadResponse::new(request_id, &request_url, url, Err(error))
            },
        };
        self.load_resource(response);
    }
}

impl DocRef<'_> {
    // https://html.spec.whatwg.org/multipage/rendering.html#being-rendered
    pub(crate) fn is_being_rendered(self, node_id: NodeId) -> bool {
        let Some(node) = self.nodes.get(node_id) else {
            return false;
        };
        if !node.flags.is_in_document()
            || self
                .doc
                .styles
                .primary_styles(node_id)
                .is_none_or(|styles| styles.clone_display().is_contents())
        {
            return false;
        }
        let mut current = Some(node);
        while let Some(node) = current {
            if node.is_element()
                && self
                    .doc
                    .styles
                    .primary_styles(node.id)
                    .is_none_or(|styles| styles.clone_display().is_none())
            {
                return false;
            }
            current = node
                .flat_parent(self.nodes)
                .map(|parent| &self.nodes[parent]);
        }
        true
    }
    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#lazy-load-intersection-observer
    #[must_use]
    pub fn lazy_element_in_viewport(self, node_id: NodeId) -> bool {
        let Some(node) = self.get_node(node_id) else {
            return false;
        };
        if !self.is_being_rendered(node_id) {
            return false;
        }
        let position = node.absolute_position(self.nodes, &self.doc.layout, 0.0, 0.0);
        let size = self.doc.layout.final_layout(node_id).size;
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
    pub fn font_context(&self) -> Arc<Mutex<parley::FontContext>> {
        self.font_ctx.clone()
    }

    pub(crate) fn request_redraw(&mut self) {
        self.has_changes = true;
        self.redraw_requested = true;
    }

    #[expect(
        clippy::items_after_statements,
        clippy::too_many_lines,
        reason = "CSS layout/paint geometry and multi-branch spec rules"
    )]
    pub fn new_in(nodes: &mut NodeTree, doc_id: u32, config: DocumentConfig) -> Self {
        init_stylo_prefs();

        static ID_GENERATOR: AtomicUsize = AtomicUsize::new(1);

        let id = ID_GENERATOR.fetch_add(1, Ordering::SeqCst);

        let font_ctx = config.font_ctx.map_or_else(
            || {
                use parley::fontique::{Collection, CollectionOptions, SourceCache};
                let mut font_ctx = FontContext {
                    source_cache: SourceCache::new_shared(),
                    collection: Collection::new(CollectionOptions {
                        shared: false,
                        system_fonts: crate::text::default_system_fonts(),
                    }),
                };
                font_ctx
                    .collection
                    .register_fonts(Blob::new(Arc::new(crate::BULLET_FONT) as _), None);
                font_ctx
            },
            |mut font_ctx| {
                font_ctx.source_cache.make_shared();
                font_ctx
            },
        );
        let font_ctx = Arc::new(Mutex::new(font_ctx));

        let viewport = config.viewport.unwrap_or_default();
        let media_type = config.media_type.unwrap_or_else(MediaType::screen);
        let device = make_device(&viewport, media_type.clone(), font_ctx.clone());
        let quirks_mode = config.quirks_mode.unwrap_or(QuirksMode::NoQuirks);
        let quirks_locked = config.quirks_mode.is_some();
        let stylist = Stylist::new(device, quirks_mode);
        let snapshots = SnapshotMap::new();
        let guard = SharedRwLock::new();
        let nodes_to_id = HashMap::new();

        let base_url = config
            .base_url
            .and_then(|url| DocumentUrl::from_str(&url).ok())
            .unwrap_or_default();

        let html_parser_provider = config
            .html_parser_provider
            .unwrap_or_else(|| Arc::new(DummyHtmlParserProvider));

        let mut doc = Self {
            id,
            doc_id,
            character_set: config.character_set,
            quirks_mode: from_style_quirks_mode(quirks_mode),
            quirks_locked,
            geometry_generation: AtomicU64::new(1),
            viewport_scroll: crate::Point::ZERO,
            is_html_document: true,
            resource_loading_enabled: config.resource_loading_enabled,
            next_resource_request_id: 1,
            pending_resource_requests: Vec::new(),
            in_flight_resources: HashMap::new(),
            pending_image_failures: Vec::new(),
            pending_image_settlements: Vec::new(),
            redraw_requested: false,

            guard,
            styles: StyleTable::new(),
            layout: crate::LayoutTable::new(),
            fragment_tree: std::cell::OnceCell::from(crate::FragmentTree::empty()),
            root_node_id: NodeId::default(),
            stylist,
            animations: DocumentAnimationSet::default(),
            script_animations: ScriptAnimations::default(),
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
            url_extra_data: base_url.url_extra_data(),
            fallback_base_url: (*base_url).clone(),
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

        let root_id = nodes.insert_with_key(|id| {
            let mut node = Node::new_in(id, doc_id, NodeData::Document(Box::default()));
            node.flags.insert(NodeFlags::IS_IN_DOCUMENT);
            node
        });
        doc.root_node_id = root_id;
        doc.has_changes = true;

        for sheet in config.ua_stylesheets {
            doc.add_user_agent_stylesheet(sheet);
        }

        doc.init_root_style();

        doc
    }

    #[must_use]
    pub fn hover_refresh_pending(&self) -> bool {
        self.hover_refresh_pending && self.last_client_pointer_position.is_some()
    }

    #[inline]
    #[must_use]
    pub fn doc_id(&self) -> u32 {
        self.doc_id
    }

    #[inline]
    #[must_use]
    pub fn root_node_id(&self) -> NodeId {
        self.root_node_id
    }

    #[inline]
    #[must_use]
    pub fn geometry_generation(&self) -> u64 {
        self.geometry_generation.load(Ordering::Relaxed)
    }

    #[inline]
    pub fn bump_geometry_generation(&self) {
        self.geometry_generation.fetch_add(1, Ordering::Relaxed);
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

    pub(crate) fn drop_fragment_tree(&mut self) {
        self.fragment_tree = std::cell::OnceCell::from(crate::FragmentTree::empty());
    }

    pub(crate) fn rebuild_fragment_tree_on_next_read(&mut self) {
        self.fragment_tree = std::cell::OnceCell::new();
    }

    pub(crate) fn note_fragment_tree_scrolled(&mut self) {
        if self
            .fragment_tree
            .get()
            .is_some_and(|fragments| !fragments.is_empty())
        {
            self.rebuild_fragment_tree_on_next_read();
        }
    }
}

impl DocRef<'_> {
    // https://html.spec.whatwg.org/multipage/images.html#select-an-image-source
    pub fn select_image_source(
        self,
        src: Option<&str>,
        srcset: Option<&str>,
        resolve: impl Fn(&str) -> Option<Url>,
    ) -> Option<Url> {
        // https://html.spec.whatwg.org/multipage/images.html#creating-a-source-set-from-attributes
        let mut candidates = srcset.map_or_default(dom::srcset::parse_srcset);
        if let Some(src) = src.filter(|src| !src.is_empty())
            && !candidates
                .iter()
                .any(|candidate| candidate.density.total_cmp(&1.0).is_eq())
        {
            candidates.push(dom::srcset::ImageCandidate {
                url: src.to_owned(),
                density: 1.0,
            });
        }
        let (mut urls, densities): (Vec<Url>, Vec<f64>) = candidates
            .iter()
            .filter_map(|candidate| Some((resolve(&candidate.url)?, candidate.density)))
            .unzip();
        let chosen = dom::srcset::choose_density(&densities, self.doc.viewport.scale_f64())?;
        Some(urls.swap_remove(chosen))
    }

    // https://html.spec.whatwg.org/multipage/images.html#list-of-available-images
    #[must_use]
    pub fn holds_image(self, key: &ImageKey) -> bool {
        self.doc.pending_images.contains_key(key)
            || self
                .doc
                .image_cache
                .get(&key.url)
                .is_some_and(|by_mode| by_mode.contains_key(&key.fetch_mode()))
    }
}

impl<'a> DocRef<'a> {
    #[must_use]
    pub fn fragment_tree(self) -> &'a crate::FragmentTree {
        self.doc.fragment_tree.get_or_init(|| {
            crate::FragmentTree::build(
                self.nodes,
                &self.doc.styles,
                &self.doc.layout,
                self.try_root_element().map(|root| root.id),
                self.doc.viewport.scale_f64(),
                self.doc.viewport_scroll,
                self.doc.geometry_generation(),
            )
        })
    }
}

impl BaseDocument {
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
}

impl DocRef<'_> {
    pub fn mark_ancestors_dirty(self, id: NodeId) {
        self.doc.styles.mark_ancestors_dirty(self.nodes, id);
    }

    pub fn mark_damaged(self, id: NodeId) {
        self.doc.styles.mark_damaged(self.nodes, id);
    }
}

impl DocMut<'_> {
    pub fn set_restyle_hint(&mut self, id: NodeId, hint: RestyleHint) {
        self.doc.styles.set_restyle_hint(self.nodes, id, hint);
    }

    pub fn insert_damage(
        &mut self,
        id: NodeId,
        damage: servo_style::selector_parser::RestyleDamage,
    ) {
        self.doc.styles.insert_damage(self.nodes, id, damage);
    }

    pub fn clear_image_data(&mut self, id: NodeId) {
        let mut had_image = self.doc.layout.clear_image_data(id);
        if let Some(el) = self.nodes.get_mut(id).and_then(Node::element_data_mut)
            && matches!(el.special_data, SpecialElementData::ObjectImage)
        {
            el.special_data = SpecialElementData::None;
            had_image = true;
        }
        if had_image {
            self.doc.layout.clear_layout_cache(id);
            self.insert_damage(id, ALL_DAMAGE);
        }
    }
}

impl BaseDocument {
    pub fn set_html_parser_provider(&mut self, html_parser_provider: Arc<dyn HtmlParserProvider>) {
        self.html_parser_provider = html_parser_provider;
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#document-base-url
    pub fn set_base_url(&mut self, url: Url) {
        if *self.url == url {
            return;
        }
        let url = DocumentUrl::from(url);
        self.url_extra_data = url.url_extra_data();
        self.url = url;
    }

    pub const fn character_set(&self) -> &'static encoding_rs::Encoding {
        self.character_set
    }

    pub const fn set_character_set(&mut self, encoding: &'static encoding_rs::Encoding) {
        self.character_set = encoding;
    }

    pub fn base_url(&self) -> &Url {
        &self.url
    }

    pub fn guard(&self) -> &SharedRwLock {
        &self.guard
    }

    pub fn stylist(&self) -> &Stylist {
        &self.stylist
    }

    pub fn id(&self) -> usize {
        self.id
    }

    pub(crate) fn build_request(&self, url: url::Url) -> Request {
        crate::net::stamped_request(url, self.abort_signal.as_ref())
    }

    pub(crate) fn remove_pending_image_waiter(&mut self, node_id: NodeId) {
        let target = (node_id, ImageType::Image);
        for pending in self.pending_images.values_mut() {
            pending.waiters.retain(|entry| *entry != target);
        }
    }

    pub fn has_focus(&self) -> bool {
        self.window_focused
    }

    pub fn get_focussed_node_id(&self) -> Option<NodeId> {
        self.focus_node_id
    }
}

impl<'a> DocRef<'a> {
    #[must_use]
    pub fn favicon_url(self) -> Option<String> {
        self.iter_nodes().find_map(|(_, node)| {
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
            data.attr(local_name!("href"))
                .map(std::string::ToString::to_string)
        })
    }

    #[must_use]
    pub fn label_bound_input_element(self, label_node_id: NodeId) -> Option<&'a Node> {
        let label_element = self.nodes[label_node_id].element_data()?;
        if let Some(target_element_dom_id) = label_element.attr(local_name!("for")) {
            TreeTraverser::new(self).find_map(|id| {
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
        } else {
            TreeTraverser::new_with_root(self, label_node_id).find_map(|child_id| {
                let node = self.get_node(child_id)?;
                let element_data = node.element_data()?;
                if element_data.name.local == local_name!("input") {
                    Some(node)
                } else {
                    None
                }
            })
        }
    }
}

impl BaseDocument {
    pub fn toggle_checkbox(el: &mut ElementData) -> bool {
        let Some(is_checked) = el.checkbox_input_checked() else {
            return false;
        };
        let checked = !is_checked;
        // https://html.spec.whatwg.org/multipage/input.html#concept-input-checked-dirty
        el.store_checkedness(checked, Dirtiness::Set);

        checked
    }
}

impl DocMut<'_> {
    pub fn mutate(&mut self) -> DocumentMutator<'_> {
        DocumentMutator::new(self.reborrow())
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "preserves layout/paint helper signature across callers"
    )]
    pub fn toggle_radio(&mut self, radio_set_name: String, target_radio_id: NodeId) {
        let radio_ids: Vec<NodeId> = self
            .nodes
            .iter_document(self.doc.doc_id)
            .filter_map(|(i, node)| {
                let el = node.data.downcast_element()?;
                (el.attr(local_name!("name")) == Some(&radio_set_name)
                    && el.checkbox_input_checked().is_some())
                .then_some(i)
            })
            .collect();

        for i in radio_ids {
            let checked = i == target_radio_id;
            // https://html.spec.whatwg.org/multipage/input.html#concept-input-checked-dirty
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
}

impl BaseDocument {
    pub fn quirks_mode(&self) -> QuirksMode {
        to_style_quirks_mode(self.quirks_mode)
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#the-noscript-element
    pub fn scripting_enabled(&self) -> bool {
        self.scripting_enabled
    }

    pub fn has_shadow_roots(&self) -> bool {
        !self.shadow_roots.is_empty()
    }

    // https://dom.spec.whatwg.org/#document-allow-declarative-shadow-roots
    pub fn allow_declarative_shadow_roots(&self) -> bool {
        self.allow_declarative_shadow_roots
    }

    // https://dom.spec.whatwg.org/#document-custom-element-registry
    pub fn custom_element_registry(&self) -> CustomElementRegistry {
        self.custom_element_registry
    }

    // https://html.spec.whatwg.org/multipage/custom-elements.html#dom-customelementregistry-initialize
    pub fn set_custom_element_registry(&mut self, registry: CustomElementRegistry) {
        self.custom_element_registry = registry;
    }

    /// <https://html.spec.whatwg.org/multipage/parsing.html#the-initial-insertion-mode>
    pub fn set_quirks_mode(&mut self, mode: QuirksMode) {
        if self.quirks_locked {
            return;
        }
        self.quirks_mode = from_style_quirks_mode(mode);
        self.stylist.set_quirks_mode(mode);
    }

    // https://drafts.csswg.org/selectors-4/#attribute-case
    pub fn is_html_document(&self) -> bool {
        self.is_html_document
    }

    pub fn viewport_scroll(&self) -> crate::Point<f64> {
        self.viewport_scroll
    }
}

impl DocRef<'_> {
    // https://html.spec.whatwg.org/multipage/scripting.html#template-contents
    #[must_use]
    pub fn is_in_template_contents(self, node_id: NodeId) -> bool {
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

    // https://html.spec.whatwg.org/multipage/custom-elements.html#look-up-a-custom-element-registry
    #[must_use]
    pub fn look_up_custom_element_registry(self, node_id: NodeId) -> CustomElementRegistry {
        match self.get_node(node_id).map(|node| &node.data) {
            Some(NodeData::Element(element)) => element.custom_element_registry(),
            Some(NodeData::AnonymousBlock(anon)) => anon.element.custom_element_registry(),
            Some(NodeData::ShadowRoot { init, .. }) => init.custom_element_registry,
            Some(NodeData::Document(_)) => self.doc.custom_element_registry,
            _ => CustomElementRegistry::Null,
        }
    }
}

impl DocMut<'_> {
    pub fn set_style_property(&mut self, node_id: NodeId, name: &str, value: &str) {
        self.set_style_property_with_importance(node_id, name, value, false);
    }

    // https://drafts.csswg.org/cssom/#dom-cssstyledeclaration-setproperty
    pub fn set_style_property_with_importance(
        &mut self,
        node_id: NodeId,
        name: &str,
        value: &str,
        important: bool,
    ) {
        let quirks = self.quirks_mode();
        let url_extra_data = self.url_extra_data.clone();
        let did_change = self.doc.styles.set_style_property_with_importance(
            node_id,
            name,
            value,
            important,
            &self.doc.guard,
            (&url_extra_data, quirks),
        );
        if did_change {
            self.set_restyle_hint(node_id, RestyleHint::RESTYLE_STYLE_ATTRIBUTE);
            self.doc.has_changes = true;
        }
    }

    pub fn remove_style_property(&mut self, node_id: NodeId, name: &str) {
        let quirks = self.quirks_mode();
        let did_change = self.doc.styles.remove_style_property(
            node_id,
            name,
            &self.doc.guard,
            self.doc.url_extra_data.clone(),
            quirks,
        );
        if did_change {
            self.set_restyle_hint(node_id, RestyleHint::RESTYLE_STYLE_ATTRIBUTE);
            self.doc.has_changes = true;
        }
    }
}

impl<'a> DocRef<'a> {
    // https://drafts.csswg.org/cssom/#css-declaration-blocks
    fn inline_style_block(
        self,
        node_id: NodeId,
    ) -> Option<&'a ServoArc<Locked<PropertyDeclarationBlock>>> {
        self.get_node(node_id)?;
        self.doc.styles.style_attribute(node_id)
    }

    // https://drafts.csswg.org/cssom/#serialize-a-css-declaration-block
    #[must_use]
    pub fn inline_style_css_text(self, node_id: NodeId) -> Option<String> {
        let block = self.inline_style_block(node_id)?;
        let guard = self.doc.guard.read();
        let mut css = String::new();
        block.read_with(&guard).to_css(&mut css).ok()?;
        Some(css)
    }

    // https://drafts.csswg.org/cssom/#dom-cssstyledeclaration-length
    #[must_use]
    pub fn inline_style_property_names(self, node_id: NodeId) -> Option<Vec<String>> {
        let block = self.inline_style_block(node_id)?;
        let guard = self.doc.guard.read();
        Some(
            block
                .read_with(&guard)
                .declarations()
                .iter()
                .map(|declaration| declaration.id().name().into_owned())
                .collect(),
        )
    }

    // https://drafts.csswg.org/cssom/#dom-cssstyledeclaration-getpropertyvalue
    #[must_use]
    pub fn inline_style_get_property(
        self,
        node_id: NodeId,
        property: &str,
    ) -> Option<(String, bool)> {
        let block = self.inline_style_block(node_id)?;
        let guard = self.doc.guard.read();
        let block = block.read_with(&guard);
        let Ok(property_id) = PropertyId::parse_enabled_for_all_content(property) else {
            return Some((String::new(), false));
        };
        let mut css = String::new();
        let _ = block.property_value_to_css(&property_id, &mut css);
        Some((css, block.property_priority(&property_id).important()))
    }
}

impl DocMut<'_> {
    // https://drafts.csswg.org/cssom/#dom-cssstyledeclaration-csstext
    /// <https://drafts.csswg.org/css-syntax/#parse-a-list-of-declarations>).
    pub fn set_inline_style_css_text(&mut self, node_id: NodeId, css: &str) {
        let quirks = self.quirks_mode();
        let url = self.url_extra_data.clone();
        if self.nodes[node_id].element_data().is_none() {
            return;
        }
        let block = ServoArc::new(self.guard.wrap(parse_style_attribute(
            css,
            &url,
            None,
            quirks,
            CssRuleType::Style,
        )));
        self.styles.set_style_attribute(node_id, Some(block));
        self.set_restyle_hint(node_id, RestyleHint::RESTYLE_STYLE_ATTRIBUTE);
        self.has_changes = true;
    }

    // https://drafts.csswg.org/selectors-4/#attribute-case
    pub fn set_is_html_document(&mut self, is_html: bool) {
        self.doc.is_html_document = is_html;
        if let crate::node::NodeData::Document(document) = &mut self.root_node_mut().data {
            document.is_html_document = is_html;
        }
    }

    // https://html.spec.whatwg.org/multipage/rendering.html#the-page
    pub fn set_frame_margins(&mut self, width: Option<&str>, height: Option<&str>) {
        let parse = |raw: Option<&str>| {
            raw.and_then(|value| {
                servo_style::servo::attr::parse_unsigned_integer(value.chars()).ok()
            })
        };
        let width = parse(width);
        let height = parse(height);
        let guard = self.guard.clone();
        let frame_margins = self.styles.frame_margins_mut();
        let changed = if frame_margins.width == width && frame_margins.height == height {
            false
        } else {
            frame_margins.width = width;
            frame_margins.height = height;
            frame_margins.horizontal =
                width.map(|pixels| crate::stylo_driver::frame_margin_block(&guard, true, pixels));
            frame_margins.vertical =
                height.map(|pixels| crate::stylo_driver::frame_margin_block(&guard, false, pixels));
            true
        };
        if !changed {
            return;
        }
        let body_id = self
            .try_root_element()
            .and_then(|html| {
                html.children_iter(self.nodes)
                    .filter_map(|id| self.get_node(id))
                    .find(|node| node.data.is_element_with_tag_name(&local_name!("body")))
            })
            .map(|body| body.id);
        if let Some(body_id) = body_id {
            self.set_restyle_hint(body_id, RestyleHint::RESTYLE_SELF);
        }
    }

    pub fn create_node(&mut self, node_data: NodeData) -> NodeId {
        let doc_id = self.doc.doc_id;
        let id = self
            .nodes
            .insert_with_key(|id| Node::new_in(id, doc_id, node_data));

        self.doc.has_changes = true;
        id
    }

    pub(crate) fn remove_node_from_tree(&mut self, node_id: NodeId) -> Option<Node> {
        self.clear_interaction_state_for_removed_node(node_id);
        self.styles.remove(node_id);
        self.layout.remove(node_id);
        self.nodes.remove(node_id)
    }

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

            for anon_id in anon_blocks {
                self.deallocate_anonymous_block(anon_id);
            }

            if let NodeData::Element(element) = &node.data
                && let Some(contents) = element.template_contents()
            {
                self.drop_node_ignoring_parent_with(contents, on_drop);
            }
        }
        node
    }

    pub(crate) fn deallocate_anonymous_block(&mut self, anon_id: NodeId) {
        if !self.nodes.contains_key(anon_id) {
            return;
        }

        let nested = self.layout.take_anonymous_blocks(anon_id);
        for nested_id in nested {
            self.deallocate_anonymous_block(nested_id);
        }

        let Some(Node {
            data: NodeData::AnonymousBlock(anonymous),
            ..
        }) = self.remove_node_from_tree(anon_id)
        else {
            return;
        };
        for &child in &anonymous.children {
            if self.layout.layout_parent(child) == Some(anon_id) {
                self.layout.set_layout_parent(child, None);
            }
        }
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
        self.drop_fragment_tree();
        self.init_root_style();
        let doc_id = self.doc.doc_id;
        for id in self.nodes.document_nodes(doc_id).to_vec() {
            let node = &mut self.nodes[id];
            node.flags.reset_construction_flags();
            if let Some(el) = node.element_data_mut()
                && matches!(el.special_data, SpecialElementData::ObjectImage)
            {
                el.special_data = SpecialElementData::None;
            }
        }
        self.snapshots.clear();
        self.animations = DocumentAnimationSet::default();
        self.script_animations.clear_results();
        self.scroll_animations.clear();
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
}

impl DocRef<'_> {
    // https://dom.spec.whatwg.org/#garbage-collection
    #[expect(
        clippy::match_same_arms,
        reason = "explicit CSS variant arms kept parallel for readability"
    )]
    pub fn mark_live_nodes(self, roots: &[NodeId], live: &mut HashSet<NodeId>) -> bool {
        let mut added = false;
        let mut stack = Vec::new();
        for &root in roots {
            if self.get_node(root).is_none() || live.contains(&root) {
                continue;
            }
            let mut top = root;
            let mut climbed = 0usize;
            while climbed < self.nodes.len() {
                let Some(node) = self.get_node(top) else {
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
                if self.get_node(parent).is_none() {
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
            if self.get_node(id).is_none() || !live.insert(id) {
                continue;
            }
            added = true;
            let node = &self.nodes[id];
            if let Some(before) = self.doc.styles.before(id) {
                stack.push(before);
            }
            if let Some(after) = self.doc.styles.after(id) {
                stack.push(after);
            }
            stack.extend(self.doc.layout.anonymous_blocks(id).iter().copied());
            match &node.data {
                NodeData::AnonymousBlock(anon) => {
                    stack.extend(anon.children.iter().copied());
                }
                NodeData::Element(el) => {
                    stack.extend(node.children_iter(self.nodes));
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
                    stack.extend(node.children_iter(self.nodes));
                }
            }
        }
        added
    }
}

impl DocMut<'_> {
    // https://dom.spec.whatwg.org/#garbage-collection
    pub fn sweep_unreachable(&mut self, live: &HashSet<NodeId>) -> usize {
        if !live.contains(&self.doc.root_node_id) {
            self.drop_rendering_state();
            self.nodes.detach_all_children(self.doc.root_node_id);
        }
        let doc_id = self.doc.doc_id;
        let root_node_id = self.doc.root_node_id;
        let dead: Vec<NodeId> = self
            .nodes
            .iter_document(doc_id)
            .filter_map(|(id, _)| (id != root_node_id && !live.contains(&id)).then_some(id))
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

    // https://dom.spec.whatwg.org/#concept-node-adopt
    pub(crate) fn release_node_rendering(&mut self, node_id: NodeId) {
        self.clear_interaction_state_for_removed_node(node_id);
        let pseudos = [self.styles.before(node_id), self.styles.after(node_id)];
        for pseudo in pseudos.into_iter().flatten() {
            self.drop_node_ignoring_parent(pseudo);
        }
        for anonymous in self.layout.take_anonymous_blocks(node_id) {
            self.deallocate_anonymous_block(anonymous);
        }
        let opaque = self.nodes[node_id].opaque();
        self.snapshots.remove(&opaque);
        self.styles.remove(node_id);
        self.layout.remove(node_id);
    }

    pub(crate) fn prune_dead_node_tables(&mut self) {
        let doc_id = self.doc.doc_id;
        let nodes = &*self.nodes;
        let live = |id: NodeId| nodes.owner_document(id) == Some(doc_id);
        let doc = &mut *self.doc;
        doc.nodes_to_id.retain(|_, ids| {
            ids.retain(|id| live(*id));
            !ids.is_empty()
        });
        doc.shadow_roots.retain(|id| live(*id));
        doc.nodes_to_stylesheet.retain(|id, _| live(*id));
        doc.shadow_nodes_to_stylesheet
            .retain(|id, (shadow_root, _)| live(*id) && live(*shadow_root));
        doc.node_cssom_sheet.retain(|id, _| live(*id));
        doc.controls_to_form
            .retain(|control, form| live(*control) && live(*form));
        doc.pi_stylesheet_requests.retain(|id, _| live(*id));
        doc.image_requests.retain(|id, _| live(*id));
        doc.object_elements.retain(|id, _| live(*id));
        doc.pending_style_image_nodes.retain(|id| live(*id));
        doc.deferred_construction_nodes
            .retain(|task| live(task.node_id));
        doc.pending_critical_resources.retain(|_, id| live(*id));
        for pending in doc.pending_images.values_mut() {
            pending.waiters.retain(|(id, _)| live(*id));
        }
        if doc.url_target.is_some_and(|id| !live(id)) {
            doc.url_target = None;
        }
        doc.active_scroll_nodes.retain(|target| match target {
            ScrollTarget::Viewport => true,
            ScrollTarget::Node(id) => live(*id),
        });
        doc.pending_scrolls.retain(|target| match target {
            crate::scrolling::ScrollEventTarget::Viewport => true,
            crate::scrolling::ScrollEventTarget::Element(id) => live(*id),
        });
        doc.pending_scrollends.retain(|target| match target {
            crate::scrolling::ScrollEventTarget::Viewport => true,
            crate::scrolling::ScrollEventTarget::Element(id) => live(*id),
        });
    }
}

impl BaseDocument {
    // https://dom.spec.whatwg.org/#concept-node-adopt
    pub(crate) fn adopt_style_attribute(&mut self, node_id: NodeId, attrs: &dom::Attributes) {
        let quirks_mode = self.quirks_mode();
        self.styles.flush_style_attribute(
            node_id,
            attrs,
            &self.guard,
            &self.url_extra_data,
            quirks_mode,
        );
    }

    // https://dom.spec.whatwg.org/#concept-node-adopt
    pub(crate) fn adopt_shadow_root(&mut self, shadow_root: NodeId, init: crate::ShadowRootInit) {
        if !init.user_agent {
            self.styles.ensure_shadow_styles(shadow_root);
        }
        self.shadow_roots.push(shadow_root);
    }

    // https://dom.spec.whatwg.org/#concept-node-adopt
    pub(crate) fn forget_nodes(&mut self, ids: &[NodeId]) {
        for id in ids {
            self.nodes_to_stylesheet.remove(id);
            self.shadow_nodes_to_stylesheet.remove(id);
            self.node_cssom_sheet.remove(id);
            self.controls_to_form.remove(id);
            self.pi_stylesheet_requests.remove(id);
            // https://html.spec.whatwg.org/multipage/images.html#abort-the-image-request — the request no longer delays the load event of this document.
            if self.image_requests.remove(id).is_some() {
                self.notify_image_settled(*id, ImageOutcome::Aborted);
            }
            self.object_elements.remove(id);
        }
        let gone: HashSet<NodeId> = ids.iter().copied().collect();
        self.shadow_roots.retain(|id| !gone.contains(id));
        self.pending_style_image_nodes
            .retain(|id| !gone.contains(id));
        self.deferred_construction_nodes
            .retain(|task| !gone.contains(&task.node_id));
        self.pending_critical_resources
            .retain(|_, id| !gone.contains(id));
        for pending in self.pending_images.values_mut() {
            pending.waiters.retain(|(id, _)| !gone.contains(id));
        }
        if self.url_target.is_some_and(|id| gone.contains(&id)) {
            self.url_target = None;
        }
        self.active_scroll_nodes.retain(|target| match target {
            ScrollTarget::Viewport => true,
            ScrollTarget::Node(id) => !gone.contains(id),
        });
        for queue in [&mut self.pending_scrolls, &mut self.pending_scrollends] {
            queue.retain(|target| match target {
                crate::scrolling::ScrollEventTarget::Viewport => true,
                crate::scrolling::ScrollEventTarget::Element(id) => !gone.contains(id),
            });
        }
    }

    pub fn has_changes(&self) -> bool {
        self.has_changes
    }

    pub fn clear_changes(&mut self) {
        self.has_changes = false;
    }
}

impl DocMut<'_> {
    pub fn create_text_node(&mut self, text: &str) -> NodeId {
        let content = text.to_string();
        let data = NodeData::Text(TextNodeData::new(content));
        self.create_node(data)
    }

    pub fn deep_clone_node(&mut self, node_id: NodeId) -> NodeId {
        let node = &self.nodes[node_id];
        let data = node.data.clone();
        let cloned_style_attr = self.styles.style_attribute(node_id).map(|arc| {
            let read_guard = self.guard().read();
            let block = arc.read_with(&read_guard);
            ServoArc::new(self.guard().wrap(block.clone()))
        });

        let children: Vec<NodeId> = node.children_iter(self.nodes).collect();

        let new_node_id = self.create_node(data);
        if let Some(block) = cloned_style_attr {
            self.styles.set_style_attribute(new_node_id, Some(block));
        }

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
                data.set_template_contents(None);
            }
        }

        if let Some(NodeData::Fragment { host }) =
            self.nodes.get_mut(new_node_id).map(|node| &mut node.data)
        {
            *host = None;
        }

        let mut new_children = Vec::with_capacity(children.len());
        for child in children {
            new_children.push(self.deep_clone_node(child));
        }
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

    // https://dom.spec.whatwg.org/#concept-node-clone
    fn clone_shadow_root(&mut self, node_id: NodeId, copy: NodeId) {
        let Some(shadow) = self.nodes[node_id]
            .element_data()
            .and_then(dom::ElementData::shadow_root)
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
        let mut new_children = Vec::with_capacity(children.len());
        for child in children {
            new_children.push(self.deep_clone_node(child));
        }
        let mut mutator = self.mutate();
        let new_shadow = mutator.attach_shadow_root(copy, init);
        mutator.append_children(new_shadow, &new_children);
    }

    pub(crate) fn remove_and_drop_pe(&mut self, node_id: NodeId) -> Option<Node> {
        fn remove_pe_ignoring_parent(doc: &mut DocMut<'_>, node_id: NodeId) -> Option<Node> {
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
}

impl BaseDocument {
    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#encoding-parsing-a-url
    pub fn resolve_url(&self, raw: &str) -> Option<url::Url> {
        self.url.resolve_relative(raw, self.character_set)
    }
}

impl DocRef<'_> {
    pub fn print_tree(self) {
        crate::util::walk_tree(self.nodes, 0, self.root_node());
    }

    pub fn print_subtree(self, node_id: NodeId) {
        crate::util::walk_tree(self.nodes, 0, &self.nodes[node_id]);
    }
}

impl DocMut<'_> {
    // https://html.spec.whatwg.org/multipage/links.html#link-type-stylesheet
    /// <https://www.w3.org/TR/xml-stylesheet/>).
    pub fn fetch_stylesheet(
        &mut self,
        owner: NodeId,
        url: url::Url,
        charset: Option<&str>,
        critical: bool,
    ) -> usize {
        // https://drafts.csswg.org/css-syntax-3/#environment-encoding
        let environment_encoding = charset
            .and_then(|label| encoding_rs::Encoding::for_label(label.as_bytes()))
            .unwrap_or(self.character_set);
        let element = self
            .get_node(owner)
            .is_some_and(|node| node.element_data().is_some())
            .then_some(owner);
        let mut request = crate::net::stylesheet_request(
            self.build_request(url.clone())
                .kind(dom::request::RequestKind::Stylesheet),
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
            // https://html.spec.whatwg.org/multipage/semantics.html#create-a-link-request
            request.integrity = node.attr(local_name!("integrity")).map(str::to_owned);
        }
        let request_id = self.enqueue_resource_request(
            request,
            PendingResourceKind::Stylesheet {
                node_id: owner,
                request_url: url,
                environment_encoding,
            },
        );
        if critical && self.resource_loading_enabled {
            self.pending_critical_resources.insert(request_id, owner);
        }
        request_id
    }

    pub fn process_style_element(&mut self, target_id: NodeId) {
        let css = self.nodes[target_id].text_content(self.nodes);
        let sheet = self.make_stylesheet(&css, Origin::Author);
        self.add_stylesheet_for_node(sheet, target_id);
    }
}

impl BaseDocument {
    pub fn remove_user_agent_stylesheet(&mut self, sheet: &UserAgentStylesheet) {
        if self.useragent_stylesheets().any(|s| *s == sheet.0) {
            self.stylist
                .remove_stylesheet(sheet.0.clone(), &self.guard.read());
        }
    }

    pub fn url(&self) -> &url::Url {
        &self.url
    }

    pub fn useragent_stylesheets(&self) -> impl Iterator<Item = &DocumentStyleSheet> {
        (0..self.stylist.sheet_count(Origin::UserAgent))
            .filter_map(|i| self.stylist.sheet_at(Origin::UserAgent, i))
    }

    pub fn add_user_agent_stylesheet(&mut self, sheet: UserAgentStylesheet) {
        if self.useragent_stylesheets().any(|s| *s == sheet.0) {
            return;
        }
        self.stylist.append_stylesheet(sheet.0, &self.guard.read());
    }

    fn record_sheet_images(&mut self, sheet: &Stylesheet, response_url: Option<&str>) {
        use servo_style::stylesheets::StylesheetInDocument;
        let Some(sheet_url) = response_url.and_then(|raw| url::Url::parse(raw).ok()) else {
            return;
        };
        let guard = self.guard.read();
        style::sheet_images::record_image_referrers(
            sheet.contents(&guard).rules(&guard),
            &guard,
            &sheet_url,
            &mut self.image_referrers,
        );
    }

    pub fn make_stylesheet(&mut self, css: impl AsRef<str>, origin: Origin) -> DocumentStyleSheet {
        let loader = StylesheetLoader::new(0, None, self.character_set);
        let data = Stylesheet::from_str(
            css.as_ref(),
            self.url_extra_data.clone(),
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

    // https://drafts.csswg.org/cssom/#concept-css-style-sheet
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

    pub fn set_cssom_origin_clean(&mut self, node_id: NodeId, origin_clean: bool) {
        let Some(id) = self.node_cssom_sheet.get(&node_id).copied() else {
            return;
        };
        if let Some(record) = self.cssom_sheets.get_mut(&id) {
            record.origin_clean = origin_clean;
        }
    }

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

    // https://drafts.csswg.org/cssom/#remove-a-css-style-sheet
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
}

impl<'a> DocRef<'a> {
    pub fn author_stylesheets(self) -> impl Iterator<Item = &'a DocumentStyleSheet> {
        self.stylesheet_owners_in_tree_order()
            .into_iter()
            .filter_map(move |owner| self.doc.nodes_to_stylesheet.get(&owner))
    }

    pub(crate) fn containing_shadow_root(self, node_id: NodeId) -> Option<NodeId> {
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
}

impl DocMut<'_> {
    pub fn upsert_stylesheet_for_node(&mut self, node_id: NodeId) {
        let raw_styles = self.nodes[node_id].text_content(self.nodes);
        let sheet = self.make_stylesheet(raw_styles, Origin::Author);
        self.add_stylesheet_for_node(sheet, node_id);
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
            .map_or_default(|node| node.children_iter(self.nodes).collect());
        if self.nodes.contains_key(host) {
            self.set_restyle_hint(
                host,
                servo_style::invalidation::element::restyle_hints::RestyleHint::restyle_subtree(),
            );
            self.insert_damage(host, ALL_DAMAGE);
        }
        for child in shadow_children.into_iter().chain(light_children) {
            if self.nodes.contains_key(child) {
                self.set_restyle_hint(
                    child,
                    servo_style::invalidation::element::restyle_hints::RestyleHint::restyle_subtree(
                    ),
                );
                self.insert_damage(child, ALL_DAMAGE);
            }
        }
        self.has_changes = true;
    }
}

impl DocRef<'_> {
    // https://dom.spec.whatwg.org/#concept-tree-order
    #[must_use]
    pub fn precedes_in_tree_order(self, earlier: NodeId, later: NodeId) -> bool {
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
        let Some(earlier_index) = parent_node.index_of_child(self.nodes, earlier_child) else {
            return false;
        };
        let Some(later_index) = parent_node.index_of_child(self.nodes, later_child) else {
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

    #[must_use]
    pub fn is_inclusive_descendant(self, node: NodeId, ancestor: NodeId) -> bool {
        let mut current = Some(node);
        while let Some(id) = current {
            if id == ancestor {
                return true;
            }
            current = self.nodes[id].parent;
        }
        false
    }
}

impl DocMut<'_> {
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
            self.font_faces
                .retain(|pending| pending.node_id != Some(node_id));
            self.load_sheet_font_faces(&stylesheet, Some(node_id), cssom_sheet);
            if self.nodes[node_id].element_data().is_some() {
                self.styles
                    .set_element_stylesheet(node_id, Some(stylesheet.clone()));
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
            if matches!(
                self.nodes.get(shadow_id).map(|node| &node.data),
                Some(NodeData::ShadowRoot { .. })
            ) {
                let slot = self.doc.styles.ensure_shadow_styles(shadow_id);
                let guard = self.doc.guard.read();
                if let Some((_, old_sheet)) = old {
                    slot.author_styles.0.stylesheets.remove_stylesheet(
                        None,
                        slot.author_styles.0.data.custom_media_map(),
                        old_sheet,
                        &guard,
                    );
                }
                if let Some(before) = insertion_point {
                    slot.author_styles
                        .0
                        .stylesheets
                        .insert_stylesheet_before(stylesheet, before, &guard);
                } else if let Some(first_adopted) = slot.adopted_stylesheets.first().cloned() {
                    slot.author_styles.0.stylesheets.insert_stylesheet_before(
                        stylesheet,
                        first_adopted,
                        &guard,
                    );
                } else {
                    slot.author_styles
                        .0
                        .stylesheets
                        .append_stylesheet(stylesheet, &guard);
                }
                slot.author_styles.0.stylesheets.force_dirty();
            }
            self.mark_shadow_tree_dirty(shadow_id);
            return;
        }
        // https://drafts.csswg.org/cssom/#concept-css-style-sheet-origin-clean-flag
        let cssom_sheet = self.retain_cssom_sheet(stylesheet.clone(), node_id, true);
        self.has_changes = true;
        let old = self.nodes_to_stylesheet.insert(node_id, stylesheet.clone());
        self.stylesheet_generation += 1;

        if let Some(old) = old {
            self.doc
                .stylist
                .remove_stylesheet(old, &self.doc.guard.read());
        }

        self.font_faces
            .retain(|pending| pending.node_id != Some(node_id));
        self.load_sheet_font_faces(&stylesheet, Some(node_id), cssom_sheet);

        // https://www.w3.org/TR/xml-stylesheet/#the-xml-stylesheet-processing-instruction
        if self.nodes[node_id].element_data().is_some() {
            self.styles
                .set_element_stylesheet(node_id, Some(stylesheet.clone()));
        }

        self.insert_stylesheet_in_tree_order(node_id, stylesheet);
    }

    // https://dom.spec.whatwg.org/#concept-node-move
    /// <https://drafts.csswg.org/cssom/#concept-document-or-shadow-root-css-style-sheets>).
    fn insert_stylesheet_in_tree_order(&mut self, node_id: NodeId, stylesheet: DocumentStyleSheet) {
        use servo_style::stylesheets::StylesheetInDocument;

        let guard = self.doc.guard.read();
        let origin = stylesheet.contents(&guard).origin;
        // https://drafts.csswg.org/css-cascade-5/#cascade-sort
        let view = DocRef::new(self.nodes, self.doc);
        let insertion_point = self
            .doc
            .nodes_to_stylesheet
            .iter()
            .filter(|(owner, sheet)| {
                **owner != node_id
                    && sheet.contents(&guard).origin == origin
                    && view.precedes_in_tree_order(node_id, **owner)
            })
            .min_by(|(left, _), (right, _)| {
                if view.precedes_in_tree_order(**left, **right) {
                    std::cmp::Ordering::Less
                } else {
                    std::cmp::Ordering::Greater
                }
            })
            .map(|(_, sheet)| sheet.clone());

        if let Some(insertion_point) = insertion_point {
            self.doc
                .stylist
                .insert_stylesheet_before(stylesheet, insertion_point, &guard);
        } else if let Some(first_adopted) = self
            .doc
            .adopted_stylesheets
            .iter()
            .find(|sheet| sheet.contents(&guard).origin == origin)
        {
            // https://drafts.csswg.org/cssom/#extensions-to-the-document-or-shadow-root-interface
            self.doc
                .stylist
                .insert_stylesheet_before(stylesheet, first_adopted.clone(), &guard);
        } else {
            self.doc.stylist.append_stylesheet(stylesheet, &guard);
        }
    }

    pub fn reorder_stylesheets_in_subtree(&mut self, root: NodeId) {
        let mut owners: Vec<NodeId> = self
            .doc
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
            let Some(stylesheet) = self.doc.nodes_to_stylesheet.get(&owner).cloned() else {
                continue;
            };
            self.doc
                .stylist
                .remove_stylesheet(stylesheet.clone(), &self.doc.guard.read());
            self.insert_stylesheet_in_tree_order(owner, stylesheet);
        }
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
}

impl BaseDocument {
    pub fn has_pending_critical_resources(&self) -> bool {
        !self.pending_critical_resources.is_empty()
    }

    pub fn pending_critical_resource_nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        self.pending_critical_resources.values().copied()
    }

    // https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
    pub fn forget_unawaited_image_request(&mut self, key: &ImageKey) -> bool {
        let unawaited = self
            .pending_images
            .get(key)
            .is_some_and(|pending| pending.waiters.is_empty());
        if unawaited {
            self.pending_images.remove(key);
        }
        unawaited
    }

    pub fn has_pending_images(&self) -> bool {
        !self.pending_images.is_empty()
    }

    pub fn take_parse_errors(&mut self) -> Vec<String> {
        std::mem::take(&mut self.parse_errors)
    }

    pub fn push_parse_error(&mut self, msg: String) {
        self.parse_errors.push(msg);
    }

    // https://drafts.csswg.org/css-fonts-4/#font-face-rule-processing
    fn load_sheet_font_faces(
        &mut self,
        sheet: &DocumentStyleSheet,
        node_id: Option<NodeId>,
        cssom_sheet: u64,
    ) {
        let (rules, sheet_url) = {
            let guard = self.guard.read();
            let contents = sheet.contents(&guard);
            (
                crate::font_face_events::font_face_rules(
                    contents.rules(&guard),
                    self.stylist.device(),
                    &guard,
                ),
                contents.url_data.0.as_ref().clone(),
            )
        };
        for rule in rules {
            self.load_font_face_rule(&rule, Some(sheet_url.clone()), node_id, cssom_sheet);
        }
    }

    // https://drafts.csswg.org/css-fonts-4/#font-family-desc
    fn queue_font_face(
        &mut self,
        key: crate::net::FontFaceLoadKey,
        node_id: Option<NodeId>,
        family: Option<String>,
        unicode_range: Option<Vec<cssparser::UnicodeRange>>,
        descriptors: style::font_face_match::FaceDescriptors,
    ) {
        let Some(family) = family else {
            self.record_font_face_settled(
                key.id,
                crate::font_face_events::FontFaceLoadStatus::Error,
                None,
            );
            return;
        };
        self.font_faces.retain(|face| face.key.id != key.id);
        self.font_faces.push(crate::net::FontFaceRecord {
            key,
            node_id,
            family,
            unicode_range,
            descriptors,
            started: false,
            failed: false,
            effective: true,
            loaded: None,
        });
    }

    // https://drafts.csswg.org/css-fonts-4/#font-face-rule-processing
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
                style::font_face_match::FaceDescriptors::from_descriptors(descriptors),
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
}

impl DocMut<'_> {
    // https://drafts.csswg.org/css-fonts-4/#font-face-rule-processing
    #[expect(
        clippy::too_many_lines,
        reason = "multi-branch CSS layout/paint algorithm"
    )]
    pub(crate) fn load_used_font_faces(&mut self) {
        use servo_style::values::computed::font::SingleFontFamily;
        use style::font_face_match::UsedFace;

        self.order_font_faces();

        let mut unstarted_families: HashSet<&str> = HashSet::new();
        for face in &self.font_faces {
            if !face.started && !face.failed {
                unstarted_families.insert(face.family.as_str());
            }
        }
        if unstarted_families.is_empty() {
            return;
        }

        let mut used: HashMap<&str, Vec<(UsedFace, HashSet<char>)>> = HashMap::new();
        for (_, node) in self.nodes.iter_document(self.doc.doc_id) {
            let (style_node_id, content) = match &node.data {
                NodeData::Text(text) => {
                    let Some(parent) = node.parent else {
                        continue;
                    };
                    (parent, text.content.as_lossy_str())
                }
                NodeData::Element(element) => {
                    if self.layout.text_input_data(node.id).is_none() {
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
            // https://drafts.csswg.org/css-display-4/#valdef-display-none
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

        let mut family_faces: HashMap<&str, Vec<usize>> = HashMap::new();
        for (index, face) in self.font_faces.iter().enumerate() {
            if face.effective && !face.failed {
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
                for position in style::font_face_match::matching_faces(&descriptors, *run_face) {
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

    // https://drafts.csswg.org/css-font-loading/#dom-fontface-load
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

    // https://drafts.csswg.org/css-fonts-4/#src-desc
    fn load_font_face_sources(
        &mut self,
        key: crate::net::FontFaceLoadKey,
        node_id: Option<NodeId>,
    ) {
        // https://drafts.csswg.org/css-fonts-4/#src-desc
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
            let overrides = {
                let guard = self.guard.read();
                crate::net::font_face_overrides(&key.rule, &guard)
            };
            let Some(overrides) = overrides else {
                // https://drafts.csswg.org/css-fonts-4/#font-family-desc
                self.record_font_face_settled(
                    key.id,
                    crate::font_face_events::FontFaceLoadStatus::Error,
                    None,
                );
                return;
            };
            let (url, modifiers, format) = match source {
                // https://drafts.csswg.org/css-fonts-4/#local-font-fallback
                crate::net::FontFaceSourceEntry::Local(name) => {
                    let Some(blob) =
                        crate::text::local_fonts::find(&mut self.font_ctx.lock().unwrap(), &name)
                    else {
                        continue;
                    };
                    let font_key = crate::net::FontFaceLoadKey {
                        source_index: index,
                        ..key
                    };
                    self.install_font_face(font_key, node_id, blob, overrides, None);
                    return;
                }
                crate::net::FontFaceSourceEntry::Url {
                    url,
                    modifiers,
                    format,
                } => (url, modifiers, format),
            };
            let font_key = crate::net::FontFaceLoadKey {
                source_index: index,
                ..key
            };
            self.set_font_face_loading(font_key.id);
            let request = style::request_modifiers::apply(
                crate::net::stamped_request(url.clone(), self.abort_signal.as_ref())
                    .kind(dom::request::RequestKind::Font)
                    .style_sheet(font_key.sheet_url.clone()),
                modifiers.as_deref(),
            );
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

    // https://drafts.csswg.org/css-fonts-4/#src-desc
    fn install_font_face(
        &mut self,
        key: crate::net::FontFaceLoadKey,
        node_id: Option<NodeId>,
        blob: Blob<u8>,
        overrides: crate::net::FontFaceOverrides,
        resolved_url: Option<String>,
    ) {
        let loaded = crate::net::LoadedFontFace { blob, overrides };
        if !crate::font_face_events::register_font_face(
            &mut self.font_ctx.lock().unwrap().collection,
            &loaded,
        ) {
            self.load_font_face_sources(
                crate::net::FontFaceLoadKey {
                    source_index: key.source_index + 1,
                    ..key
                },
                node_id,
            );
            return;
        }
        if let Some(position) = self
            .font_faces
            .iter()
            .position(|face| face.key.id == key.id)
        {
            self.font_faces[position].loaded = Some(loaded);
            self.register_font_faces_after(position);
        }
        self.record_font_face_settled(
            key.id,
            crate::font_face_events::FontFaceLoadStatus::Loaded,
            resolved_url,
        );
        self.invalidate_fonts();
    }

    // https://drafts.csswg.org/css-fonts-4/#font-face-rule-processing
    pub fn invalidate_fonts(&mut self) {
        if let Some(root_id) = self.try_root_element().map(|root| root.id) {
            self.set_restyle_hint(root_id, RestyleHint::recascade_subtree());
        }
        self.font_invalidation_pending = true;
    }

    // https://drafts.csswg.org/css-cascade-5/#layer-ordering
    fn order_font_faces(&mut self) {
        if self.doc.order_font_face_records() {
            self.invalidate_fonts();
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "multi-branch CSS layout/paint algorithm"
    )]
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
                let Some(node) = self.nodes.get(node_id) else {
                    return;
                };
                if matches!(node.data, NodeData::ProcessingInstruction { .. })
                    && self.pi_stylesheet_requests.get(&node_id) != Some(&res.request_id)
                {
                    return;
                }
                self.record_sheet_images(&css.0, res.resolved_url.as_deref());
                self.add_stylesheet_for_node(css, node_id);
                let clean = res.resolved_url.as_deref().is_some_and(|resolved| {
                    stylesheet_response_origin_clean(&self.fallback_base_url, resolved)
                });
                self.set_cssom_origin_clean(node_id, clean);
            }
            Resource::ImportedCss(import_rule, sheet) => {
                self.record_sheet_images(&sheet, res.resolved_url.as_deref());
                let mut guard = self.guard.write();
                import_rule.write_with(&mut guard).stylesheet =
                    servo_style::stylesheets::import_rule::ImportSheet::Sheet(sheet.clone());
                drop(guard);
                self.stylist
                    .force_stylesheet_origins_dirty(servo_style::stylesheets::OriginSet::all());
                // https://drafts.csswg.org/css-fonts-4/#font-face-rule-processing
                let clean = res.resolved_url.as_deref().is_some_and(|resolved| {
                    stylesheet_response_origin_clean(&self.fallback_base_url, resolved)
                });
                let imported = DocumentStyleSheet(sheet);
                let cssom_sheet = self.register_imported_cssom_sheet(&imported, clean);
                self.load_sheet_font_faces(&imported, None, cssom_sheet);
            }
            Resource::Image(_kind, width, height, image_data) => {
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
            Resource::Svg(_kind, svg) => {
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
                if let Some(key) = res.font_face {
                    self.install_font_face(
                        key,
                        res.node_id,
                        Blob::new(Arc::new(bytes)),
                        overrides,
                        res.resolved_url,
                    );
                }
            }
            Resource::None => {}
        }
    }

    #[expect(
        clippy::needless_pass_by_value,
        reason = "preserves layout/paint helper signature across callers"
    )]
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
            key.fetch_mode(),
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
                    self.layout.set_image_data(node_id, image.clone());

                    self.layout.clear_layout_cache(node_id);
                    self.insert_damage(node_id, ALL_DAMAGE);
                    if let Some(request) = self.image_requests.get_mut(&node_id) {
                        request.status = ImageRequestStatus::Loaded;
                        request.final_url.clone_from(&final_url);
                        request.origin_clean = origin_clean;
                    }
                    self.notify_image_settled(node_id, ImageOutcome::Loaded);
                }
                ImageType::Background(idx) | ImageType::Mask(idx) | ImageType::Content(idx) => {
                    if !self.nodes.contains_key(node_id) {
                        continue;
                    }
                    let layer_image =
                        self.layout
                            .style_images_mut()
                            .get_mut(node_id)
                            .and_then(|layers| {
                                let images = match image_type {
                                    ImageType::Background(_) => &mut layers.background,
                                    ImageType::Mask(_) => &mut layers.mask,
                                    ImageType::Content(_) => &mut layers.content,
                                    ImageType::Image => unreachable!(),
                                };
                                images.get_mut(idx)
                            });
                    if let Some(Some(layer_image)) = layer_image
                        && layer_image.url.key() == *key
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

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-object-element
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
            element.special_data = SpecialElementData::ObjectImage;
        }
        self.layout.set_image_data(node_id, image);
        self.layout.clear_layout_cache(node_id);
        self.insert_damage(node_id, ALL_DAMAGE);
        if let Some(request) = self.image_requests.get_mut(&node_id) {
            request.status = ImageRequestStatus::Loaded;
            request.final_url = final_url;
            request.origin_clean = origin_clean;
        }
        self.notify_image_settled(node_id, ImageOutcome::Loaded);
    }

    // https://html.spec.whatwg.org/multipage/embedded-content.html#dom-img-currentsrc
    fn fail_image_request(&mut self, node: NodeId, final_url: Option<Url>) {
        if let Some(request) = self.image_requests.get_mut(&node) {
            request.status = ImageRequestStatus::Failed;
            request.final_url = final_url;
            request.origin_clean = false;
        }
    }

    pub fn snapshot_node(&mut self, node_id: NodeId, attr: &LocalName) {
        self.snapshot_node_impl(node_id, Some(attr));
    }

    pub fn snapshot_node_state_only(&mut self, node_id: NodeId) {
        self.snapshot_node_impl(node_id, None);
    }

    fn snapshot_node_impl(&mut self, node_id: NodeId, changed_attr: Option<&LocalName>) {
        if !self.nodes[node_id].flags.is_in_document()
            || !(self.styles.has_primary_styles(node_id)
                || self.on_relative_selector_search_path(node_id))
        {
            return;
        }

        let opaque_node_id = self.nodes[node_id].opaque();
        if let Some(slot) = self.styles.get_mut(node_id) {
            slot.has_snapshot = true;
            slot.snapshot_handled
                .store(false, std::sync::atomic::Ordering::SeqCst);
        }
        self.mark_ancestors_dirty(node_id);
        self.has_changes = true;

        let node = &self.nodes[node_id];
        let snapshot =
            self.doc
                .snapshots
                .entry(opaque_node_id)
                .or_insert_with(|| ServoElementSnapshot {
                    state: Some(*node.element_state()),
                    ..ServoElementSnapshot::default()
                });
        let Some(attr) = changed_attr else {
            return;
        };
        if snapshot.attrs.is_none() {
            snapshot.attrs = node
                .attrs()
                .map(|attrs| attrs.iter().map(snapshot_attribute).collect());
        }
        snapshot.flags.insert(match *attr {
            local_name!("id") => SnapshotFlags::ID_CHANGED,
            local_name!("class") => SnapshotFlags::CLASS_CHANGED,
            _ => SnapshotFlags::OTHER_ATTRIBUTES_CHANGED,
        });
        if !snapshot.changed_attrs.iter().any(|name| name.0 == *attr) {
            snapshot.changed_attrs.push(GenericAtomIdent(attr.clone()));
        }
    }

    #[must_use]
    pub fn style_depends_on_state(&self, state: ElementState) -> bool {
        self.stylist.iter_origins().any(|(data, _)| {
            data.has_state_dependency(state) || data.has_nth_of_state_dependency(state)
        })
    }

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
        self.invalidate_relative_selectors_for_change(node_id);
    }

    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#scroll-to-fragid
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
}

impl DocRef<'_> {
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#scroll-to-fragid
    pub(crate) fn find_url_target(self, fragment: &str) -> Option<NodeId> {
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
            stack.extend(node.children_iter(self.nodes).rev());
        }
        None
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    #[must_use]
    pub fn hit(&self, x: f32, y: f32) -> Option<HitResult> {
        self.root_node().first_element_child(self.nodes)?;
        let scroll = self.viewport_scroll();
        self.fragment_tree().hit(
            self.nodes,
            &self.styles,
            &self.layout,
            x + scroll.x as f32,
            y + scroll.y as f32,
        )
    }

    #[must_use]
    pub fn element_from_point(&self, x: f32, y: f32) -> Option<NodeId> {
        let viewport = self.viewport();
        let (viewport_width, viewport_height) = viewport.logical_size();
        if !(0.0..=viewport_width).contains(&x) || !(0.0..=viewport_height).contains(&y) {
            return None;
        }

        let Some(hit) = self.hit(x, y) else {
            return self.try_root_element().map(|root| root.id);
        };

        self.hit_element(hit.node_id)
    }

    // https://drafts.csswg.org/cssom-view/#dom-document-elementsfrompoint
    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    #[must_use]
    pub fn elements_from_point(&self, x: f32, y: f32) -> Vec<NodeId> {
        let viewport = self.viewport();
        let (viewport_width, viewport_height) = viewport.logical_size();
        if x < 0.0 || y < 0.0 || x > viewport_width || y > viewport_height {
            return Vec::new();
        }
        if self.root_node().first_element_child(self.nodes).is_none() {
            return Vec::new();
        }

        let scroll = self.viewport_scroll();
        let mut collector = crate::node::HitCollector::all();
        let fragments = self.fragment_tree();
        if let Some(root) = fragments.root() {
            fragments.hit_inner(
                self.nodes,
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
            // https://drafts.csswg.org/cssom-view/#dom-document-elementsfrompoint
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
            if !element_ids.contains(&element) {
                element_ids.push(element);
            }
        }
        element_ids
    }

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

    #[must_use]
    pub fn nearest_non_anonymous_ancestor(&self, node_id: NodeId) -> Option<NodeId> {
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
}

impl DocMut<'_> {
    pub fn clear_focus(&mut self) {
        if let Some(id) = self.focus_node_id {
            self.snapshot_node_and(id, ElementState::FOCUS | ElementState::FOCUSRING, |node| {
                if let Some(data) = node.element_data_mut() {
                    data.element_state
                        .remove(ElementState::FOCUS | ElementState::FOCUSRING);
                }
            });
            self.mark_ancestors_dirty(id);
            for &ancestor in &self.node_element_ancestors(id) {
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
            FocusSource::Pointer => self.layout.text_input_data(focus_node_id).is_some(),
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
                apply(self.nodes, id);
                self.mark_ancestors_dirty(id);
                self.invalidate_relative_selectors_for_change(id);
            } else {
                apply(self.nodes, id);
                self.mark_ancestors_dirty(id);
            }
        }
    }

    pub fn active_node(&mut self) -> bool {
        let Some(hover_node_id) = self.get_hover_node_id() else {
            return false;
        };
        self.set_active_node(hover_node_id);
        true
    }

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
        let new_is_text = hit.is_some_and(|hit| hit.is_text);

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

    pub fn refresh_hover(&mut self) -> bool {
        self.hover_refresh_pending = false;
        let Some(pos) = self.last_client_pointer_position else {
            return false;
        };
        self.set_hover_to(pos.x, pos.y)
    }
}

impl BaseDocument {
    pub fn get_hover_node_id(&self) -> Option<NodeId> {
        self.hover_node_id
    }

    pub fn set_viewport(&mut self, viewport: Viewport) {
        let changes = DeviceChanges::from_viewports(&self.viewport, &viewport);
        self.viewport = viewport;
        self.queue_device_changes(changes);
    }

    pub fn media_type(&self) -> &MediaType {
        &self.media_type
    }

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

    pub fn incremental_layout(&self) -> bool {
        self.incremental_layout
    }

    pub fn set_incremental_layout(&mut self, enabled: bool) {
        self.incremental_layout = enabled;
    }

    pub fn frame_time(&self) -> Timestamp {
        self.frame_time
    }

    pub fn set_frame_time(&mut self, now: Timestamp) {
        debug_assert!(
            now >= self.frame_time,
            "set_frame_time called with a time before the current frame"
        );
        self.frame_time = now;
    }

    pub fn time_origin(&self) -> Timestamp {
        self.time_origin
    }

    pub fn rebase_clock(&mut self, now: Timestamp) {
        let elapsed = self.frame_time - self.time_origin;
        self.time_origin = Timestamp::from_duration(now.since_origin().saturating_sub(elapsed));
        self.frame_time = now;
    }

    pub(crate) fn animation_time(&self) -> f64 {
        self.frame_elapsed().as_secs_f64()
    }

    pub(crate) fn frame_elapsed(&self) -> Duration {
        self.frame_time - self.time_origin
    }

    pub fn is_animating(&self) -> bool {
        self.has_canvas | self.has_active_animations | self.scroll_animations.is_animating()
    }

    // https://drafts.csswg.org/css-animations-1/#events
    pub fn has_finishing_css_animations(&self) -> bool {
        if !self.has_active_animations {
            return false;
        }
        let sets = self.animations.sets.read();
        sets.values().any(|set| {
            set.transitions.iter().any(|transition| {
                matches!(
                    transition.state,
                    servo_style::animation::AnimationState::Pending
                        | servo_style::animation::AnimationState::Running
                )
            }) || set.animations.iter().any(|animation| {
                matches!(
                    animation.state,
                    servo_style::animation::AnimationState::Pending
                        | servo_style::animation::AnimationState::Running
                ) && matches!(
                    animation.iteration_state,
                    servo_style::animation::KeyframesIterationState::Finite(_, _)
                )
            })
        })
    }

    pub(crate) fn queue_device_changes(&mut self, changes: DeviceChanges) {
        if changes.is_empty() {
            return;
        }
        self.pending_device_changes |= changes;
        self.request_redraw();
    }

    pub fn device(&self) -> &Device {
        self.stylist.device()
    }

    pub fn with_text_input(
        &mut self,
        node_id: NodeId,
        cb: impl FnOnce(TextEditorDriver<TextBrush>),
    ) {
        if let Some(text_input) = self.layout.text_input_data_mut(node_id) {
            let mut font_ctx = self.font_ctx.lock().unwrap();
            let driver = text_input
                .editor
                .driver(&mut font_ctx, &mut self.layout_ctx);
            cb(driver);
        }
    }

    pub(crate) fn clamp_text_input_scroll(&mut self, node_id: NodeId) {
        let final_layout = self.layout.final_layout(node_id);
        let content_box_width = final_layout.content_box_width();
        let content_box_height = final_layout.content_box_height();

        if let Some(text_input) = self.layout.text_input_data_mut(node_id) {
            text_input.clamp_scroll_offset(content_box_width, content_box_height);
        }
    }
}

impl DocRef<'_> {
    pub fn has_active_animations(self, node_id: NodeId) -> bool {
        let Some(node) = self.get_node(node_id) else {
            return false;
        };
        if !node.flags.is_in_document()
            || !self
                .doc
                .styles
                .get(node_id)
                .is_some_and(|slot| slot.may_have_animations.load(Ordering::Relaxed))
        {
            return false;
        }
        let key = AnimationSetKey::new_for_non_pseudo(node.opaque());
        self.doc
            .animations
            .sets
            .read()
            .get(&key)
            .is_some_and(servo_style::animation::ElementAnimationSet::needs_animation_ticks)
    }
}

impl DocMut<'_> {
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

        if changes.contains(DeviceChanges::SCALE) {
            self.invalidate_inline_contexts();
            self.flags.insert(DocumentFlags::RESOLVE_ALL_TRANSFORMS);
        }

        if changes.contains(DeviceChanges::COLOR_SCHEME)
            && let Some(root_id) = self.try_root_element().map(|el| el.id)
        {
            self.set_restyle_hint(root_id, RestyleHint::recascade_subtree());
        }
    }

    pub fn set_stylist_device(&mut self, device: Device) {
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

        if !origins.is_empty() {
            self.stylist.force_stylesheet_origins_dirty(origins);
        }

        if viewport_units_changed {
            if self
                .stylist
                .get_custom_property_initial_values_flags()
                .intersects(ComputedValueFlags::USES_VIEWPORT_UNITS)
            {
                self.stylist.rebuild_initial_values_for_custom_properties();
            }
            if let Some(root_id) = self.try_root_element().map(|root| root.id) {
                StyleView::enter(
                    self.nodes,
                    Some(&self.doc.styles),
                    &self.doc.guard,
                    self.doc.quirks_mode(),
                    |view| {
                        servo_style::invalidation::viewport_units::invalidate(view.node(root_id));
                    },
                );
            }
        }
    }

    pub fn stylist_device(&mut self) -> &Device {
        self.flush_pending_device_changes();
        self.doc.stylist.device()
    }

    pub fn set_viewport_scroll(&mut self, scroll: crate::Point<f64>) {
        let prev = self.doc.viewport_scroll;
        self.doc.viewport_scroll = scroll;
        if scroll == prev {
            self.doc.bump_geometry_generation();
        } else {
            self.note_scroll_position_changed();
        }
    }
}

impl<'a> DocRef<'a> {
    #[must_use]
    pub fn get_fragment_target(self, fragment: &str) -> Option<NodeId> {
        if let Some(node_id) = self.get_element_by_id(fragment) {
            return Some(node_id);
        }

        self.iter_nodes().find_map(|(id, node)| {
            let el = node.element_data()?;
            (el.name.local == local_name!("a") && el.attr(local_name!("name")) == Some(fragment))
                .then_some(id)
        })
    }

    pub(crate) fn client_scroll_offset(self, node: &Node) -> crate::Point<f64> {
        if node.is_viewport_anchored(self.nodes, &self.doc.styles, &self.doc.layout) {
            crate::Point::ZERO
        } else {
            self.viewport_scroll()
        }
    }

    pub fn inline_fragments_in(
        self,
        root_id: NodeId,
        wanted: impl Fn(NodeId) -> bool,
    ) -> Vec<InlineFragment> {
        let Some(text) = self.layout.inline_layout_data(root_id) else {
            return Vec::new();
        };
        InlineFragments {
            tree: self.nodes,
            styles: &self.styles,
            layout: &self.layout,
            root: &self.nodes[root_id],
            text,
        }
        .of(|inline| wanted(inline.node_id))
    }

    #[must_use]
    pub fn offset_rect(self, node_id: NodeId) -> Option<BoundingRect> {
        let node = self.get_node(node_id)?;

        let Some(fragments) = node.inline_fragments(self.nodes, &self.styles, &self.layout) else {
            let pos = node.offset_top_left(self.nodes, &self.styles, &self.layout);
            if let Some((grid_offset, wrapper_size)) = self.layout.table_wrapper(node_id) {
                return Some(BoundingRect {
                    x: f64::from(pos.x - grid_offset.x),
                    y: f64::from(pos.y - grid_offset.y),
                    width: f64::from(wrapper_size.width),
                    height: f64::from(wrapper_size.height),
                });
            }
            let size = self.layout.unrounded_layout(node_id).size;
            let size = match self.layout.containing_block(node_id) {
                Some(parent) if self.layout.layout_data(parent).writing_mode.is_vertical() => {
                    size.transpose()
                }
                _ => size,
            };
            return Some(BoundingRect {
                x: f64::from(pos.x),
                y: f64::from(pos.y),
                width: f64::from(size.width),
                height: f64::from(size.height),
            });
        };

        // https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsettop
        let bounds = fragments
            .iter()
            .map(|fragment| fragment.border_box)
            .reduce(|bounds, rect| taffy::Rect {
                left: bounds.left.min(rect.left),
                top: bounds.top.min(rect.top),
                right: bounds.right.max(rect.right),
                bottom: bounds.bottom.max(rect.bottom),
            })?;
        let pos = node.offset_top_left(self.nodes, &self.styles, &self.layout);
        Some(BoundingRect {
            x: f64::from(pos.x),
            y: f64::from(pos.y),
            width: snap_to_layout_unit(f64::from(bounds.right - bounds.left)),
            height: snap_to_layout_unit(f64::from(bounds.bottom - bounds.top)),
        })
    }

    #[must_use]
    pub fn find_element_by_tag_name(self, tag: &LocalName) -> Option<&'a Node> {
        let root = self.try_root_element()?;
        if root.data.is_element_with_tag_name(tag) {
            return Some(root);
        }
        root.children_iter(self.nodes)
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

    #[must_use]
    pub fn find_body_node(self) -> Option<&'a Node> {
        self.find_element_by_tag_name(&local_name!("body"))
    }

    #[must_use]
    pub fn find_head_node(self) -> Option<&'a Node> {
        self.find_element_by_tag_name(&local_name!("head"))
    }

    #[must_use]
    pub fn find_title_node(self) -> Option<&'a Node> {
        self.find_element_by_tag_name(&local_name!("title"))
    }

    pub(crate) fn compute_has_canvas(self) -> bool {
        TreeTraverser::new(self).any(|node_id| {
            let node = &self.nodes[node_id];
            let Some(element) = node.element_data() else {
                return false;
            };
            element.name.local == local_name!("canvas") && element.has_attr(local_name!("src"))
        })
    }
}

impl DocMut<'_> {
    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#textFieldSelection
    #[expect(
        clippy::cast_possible_truncation,
        clippy::single_match_else,
        reason = "CSS layout/paint geometry and multi-branch spec rules"
    )]
    pub fn select_text_control_at(
        &mut self,
        node_id: NodeId,
        x: f32,
        y: f32,
        click_count: u16,
    ) -> Option<crate::node::TextControlSelection> {
        let hit = self.hit(x, y).filter(|hit| hit.node_id == node_id);
        let node = self.get_node(node_id)?;
        let input = self.layout.text_input_data(node_id)?;
        let local = match hit {
            Some(hit) => taffy::Point { x: hit.x, y: hit.y },
            None => {
                let point = kurbo::Point::new(x.into(), y.into());
                let local = self.as_ref().client_to_local(node_id, point)?;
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

        let doc = &mut *self.doc;
        let input = doc.layout.text_input_data_mut(node_id)?;
        input.click_at_point(
            &mut doc.font_ctx.lock().unwrap(),
            &mut doc.layout_ctx,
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
    #[must_use]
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
