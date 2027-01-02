pub const BULLET_FONT: &[u8] = include_bytes!("../assets/moz-bullet-font.otf");

pub mod animation_events;
pub mod config;
pub mod css_font;
pub mod cssom;
pub mod document;
pub mod documents;
pub mod font_face_events;
pub mod form;
pub mod geometry;
pub mod highlight;
pub mod html;
pub mod html_parse;
pub mod html_provider;
pub mod layout;
pub mod layout_node;
pub mod layout_types;
pub mod media;
pub mod mutator;
pub mod net;
pub mod parley_web;
pub mod parsed;
pub mod placeholder;
pub mod preload_scanner;
pub mod query_selector;
pub mod raster_image;
mod relative_selectors;
pub mod resolve;
pub mod resolved_style;
pub mod script_animations;
pub mod scrolling;
pub mod serialize;
pub mod stylo_driver;
pub mod stylo_taffy;
pub mod stylo_to_kurbo;
pub mod svg;
pub mod text;
pub mod text_input;
pub mod traversal;
mod user_agent_shadow;
pub mod util;
pub mod web_dom;
pub mod xml;
pub mod xpath;

pub use config::{DocumentConfig, StyleThreading};
pub use css_font::computed_font;
pub use cssom::{CssRuleInfo, CssomError};
pub use document::{
    BaseDocument, BoundingRect, DocMut, DocRef, FocusSource, ImageKey, ImageOutcome,
    ImageRequestState, ImageRequestStatus, ImageSettlement, StandaloneDocument,
};
pub use documents::{DocumentStore, ParsedMut, ParsedRef, WebDocMut, WebDocRef, WebDocument};
pub use dom::dom_string;
pub use dom::{
    AnonymousBlockData, Atom, Attribute, Attributes, CanvasData, ChildIter, CustomElementRegistry,
    CustomElementState, Dirtiness, DisplayOuter, DocumentData, DocumentUrl, DomString, ElementData,
    ElementRareData, ElementState, ExpandedName, FlatChildren, FormControlState, HitCollector,
    HitResult, INVALID_BASE_URL, LocalName, Namespace, NamespaceStaticSet, Node, NodeData,
    NodeFlags, NodeId, NodeKind, NodeStore, NodeTree, Point, Prefix, PrefixStaticSet, QualName,
    QuirksMode, ReadyState, ShadowRootInit, SpecialElementData, SpecialElementType, TextNodeData,
    ToggleState, TreeError, VerticalLines, is_valid_custom_element_name, is_valid_shadow_host,
    local_name, matches_tag, namespace_prefix, namespace_url, ns, nsname, qual_name,
};
pub use geometry::{BoxArea, ClientQuad};
pub use highlight::{HighlightColors, Highlights};
pub use html_provider::{DummyHtmlParserProvider, HtmlParserProvider};
pub use layout::LayoutPassState;
pub use layout::box_tree::{BoxSlot, LayoutTable};
pub use layout::fragment_tree::{
    Fragment, FragmentHoistedChild, FragmentId, FragmentPaintChild, FragmentTree,
};
pub use layout::inline::InlineFragment;
pub use layout::overflow_clip::OverflowClip;
pub use layout::paint_tree::{
    HoistedClip, HoistedPaintChild, StackingContext, hoisted_child_position,
};
pub use layout::replaced::IntrinsicSizes;
pub use layout_node::LayoutNodeExt;
pub use layout_types::{
    ImageData, ImageResourceData, LayoutData, ListItemLayout, ListItemLayoutPosition, Marker,
    RasterImageData, Status, StyleImageUrl,
};
pub use media::MediaQueryEvalExt;
pub use mutator::DocumentMutator;
pub use net::ResourceRequest;
pub use parley::FontContext;
pub use parley_web::{Affinity, INLINE_BOX_CHAR, full_size_kana, full_width};
pub use parsed::{Parsed, parse_html, parse_html_in};
pub use placeholder::PlaceholderText;
pub use query_selector::QueryNodeExt;
pub use resolved_style::{
    ComputedPseudoElement, css_property_is_supported, parse_computed_pseudo_element,
    parse_transform_matrix, resolved_style_property_names,
};
pub use scrolling::{
    PendingScrollEvent, ScrollBehavior, ScrollEventKind, ScrollEventTarget,
    ScrollIntoViewContainer, ScrollLogicalPosition, ScrollTargetArea, SmoothScroll,
    SmoothScrollState,
};
pub use serialize::SerializeNodeExt;
pub use servo_style::invalidation::element::restyle_hints::RestyleHint;
pub use servo_style::media_queries::MediaType;
pub use servo_style::stylist::RegisterCustomPropertyResult;
pub use style::{
    AnimationEventKind, ComputedStyleRef, CopyStyleGetters, DEFAULT_CSS, FaceDescriptors,
    FontFaceId, FontFaceLoadStatus, FontFaceOverrides, FontFaceRuleStatus, ParsedMediaQuery,
    PendingAnimationEvent, PendingFontFaceEvent, StyleDataRef, StyleQuirksMode, StyleSlot,
    StyleTable, StyledNodeExt, StyloData, UserAgentStylesheet, parse_media_query,
};
pub use stylo_to_kurbo::resolve_2d_transform;
pub use svg::{SvgError, SvgImageData, SvgIntrinsicDimensions};
pub use text::parley::{TextBrush, TextLayout, TextOffsetMap};
pub use text_input::{TextControlSelection, TextInputData};
pub use util::decode_font_bytes;

pub type SelectorList = selectors::SelectorList<servo_style::selector_parser::SelectorImpl>;

#[inline]
#[must_use]
pub fn taffy_node_id(id: NodeId) -> taffy::NodeId {
    taffy::NodeId::from(id.as_u64())
}

#[inline]
#[must_use]
pub fn dom_node_id(id: taffy::NodeId) -> NodeId {
    NodeId::from_u64(u64::from(id))
}

#[must_use]
pub fn build_single_font_ctx(font_data: &[u8]) -> FontContext {
    use std::sync::Arc;

    use parley::fontique::{Blob, Collection, CollectionOptions, GenericFamily, SourceCache};

    let mut ctx = FontContext {
        source_cache: SourceCache::new_shared(),
        collection: Collection::new(CollectionOptions {
            shared: false,
            system_fonts: false,
        }),
    };
    let decoded = decode_font_bytes(font_data).into_owned();
    let registered = ctx
        .collection
        .register_fonts(Blob::new(Arc::new(decoded) as _), None);
    let family_ids: Vec<_> = registered.iter().map(|(id, _)| *id).collect();
    for generic in [
        GenericFamily::SansSerif,
        GenericFamily::Serif,
        GenericFamily::Monospace,
        GenericFamily::SystemUi,
    ] {
        ctx.collection
            .append_generic_families(generic, family_ids.iter().copied());
    }
    ctx
}

pub mod node {
    pub use crate::layout_types::{
        DEFAULT_LAYOUT_DATA, ImageData, ImageResourceData, LayoutData, ListItemLayout,
        ListItemLayoutPosition, Marker, RasterImageData, Status, StyleImageUrl,
    };
    pub use crate::svg::{SvgError, SvgImageData, SvgIntrinsicDimensions};
    pub use crate::text::parley::{
        BoxEdges, ClampedLines, INLINE_BOX_CHAR, TextBrush, TextLayout, TextOffsetMap,
    };
    pub(crate) use crate::text::parley::{
        ContentArea, EmptyInline, InlineElement, InlineLayoutBox, InlineLayoutBoxKind,
        RelativeInline,
    };
    pub use crate::text_input::{TextControlSelection, TextInputData};
    pub use dom::HitCollector;
    pub use dom::node::element::parse_classes;
    pub use dom::node::{
        AnonymousBlockData, Attribute, Attributes, CanvasData, CustomElementRegistry,
        CustomElementState, Dirtiness, DisplayOuter, DocumentData, ElementData, ElementRareData,
        FormControlState, Node, NodeData, NodeFlags, NodeKind, ShadowRootInit, SpecialElementData,
        SpecialElementType, TextNodeData, VerticalLines,
    };
    pub use style::{
        AtomicSelectorFlags, ComputedStyleRef, ShadowStyles, StyleDataRef, StyloData,
        style_is_out_of_flow,
    };
}
