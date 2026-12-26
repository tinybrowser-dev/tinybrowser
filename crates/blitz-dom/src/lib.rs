pub const DEFAULT_CSS: &str = include_str!("../assets/default.css");
pub const BULLET_FONT: &[u8] = include_bytes!("../assets/moz-bullet-font.otf");

pub mod animation_events;
mod config;
mod cssom;
mod document;
pub mod font_face_events;
mod font_face_match;
pub mod form;
mod geometry;
mod highlight;
mod html;
mod layout;
mod media;
mod mutator;
pub mod node;
mod placeholder;
pub mod pseudo_attributes;
mod query_selector;
mod resolve;
mod resolved_style;
mod scrolling;
mod shadow_host;
mod sheet_images;
pub mod srcset;
mod style_table;
mod stylo;
mod stylo_to_kurbo;
pub mod text;
pub mod traversal;
mod tree;
mod url;

pub use cssom::{CssRuleInfo, CssomError};
pub use geometry::{BoxArea, ClientQuad};
pub use resolved_style::{
    ComputedPseudoElement, css_property_is_supported, parse_computed_pseudo_element,
    parse_transform_matrix, resolved_style_property_names,
};
pub use stylo_taffy::CopyStyleGetters;
pub use stylo_to_kurbo::resolve_2d_transform;

pub mod net;
pub mod util;

pub use crate::layout::LayoutPassState;
pub use crate::layout::box_tree::{BoxSlot, FcConstraintKey, FcSubtreeCache, LayoutTable};
pub use crate::layout::fragment_tree::{
    Fragment, FragmentHoistedChild, FragmentId, FragmentPaintChild, FragmentTree,
};
pub use crate::layout::paint_tree::{HoistedPaintChild, StackingContext, hoisted_child_position};
pub use crate::layout::replaced::IntrinsicSizes;
pub use parley_web::{full_size_kana, full_width};

pub use blitz_traits::dom_string::DomString;
pub use blitz_traits::node_id::NodeId;
pub use config::{DocumentConfig, StyleThreading};
pub use document::{
    BaseDocument, BoundingRect, FocusSource, ImageKey, ImageOutcome, ImageRequestState,
    ImageRequestStatus, ImageSettlement,
};
pub use markup5ever::{
    ExpandedName, LocalName, Namespace, NamespaceStaticSet, Prefix, PrefixStaticSet, QualName,
    local_name, namespace_prefix, namespace_url, ns,
};
pub use media::{ParsedMediaQuery, parse_media_query};
pub use mutator::DocumentMutator;
pub use net::ResourceRequest;
pub use node::{
    Attribute, CustomElementRegistry, CustomElementState, Dirtiness, DocumentData, ElementData,
    ElementRareData, FormControlState, Node, NodeData, ShadowRootInit, TextNodeData,
};
pub use parley::FontContext;
pub use placeholder::PlaceholderText;
pub use scrolling::{
    PendingScrollEvent, ScrollBehavior, ScrollEventKind, ScrollEventTarget,
    ScrollIntoViewContainer, ScrollLogicalPosition,
};
pub use selectors::matching::QuirksMode as StyleQuirksMode;
pub use shadow_host::{is_valid_custom_element_name, is_valid_shadow_host};
pub use style_table::{StyleSlot, StyleTable};
pub use stylo::UserAgentStylesheet;
pub use tree::{ChildIter, FlatChildren, NodeTree};

#[inline]
pub fn taffy_node_id(id: NodeId) -> taffy::NodeId {
    taffy::NodeId::from(id.as_u64())
}

#[inline]
pub fn dom_node_id(id: taffy::NodeId) -> NodeId {
    NodeId::from_u64(u64::from(id))
}
pub use style::Atom;
pub use style::invalidation::element::restyle_hints::RestyleHint;
pub use style::media_queries::MediaType;
pub use style::stylist::RegisterCustomPropertyResult;
pub type SelectorList = selectors::SelectorList<style::selector_parser::SelectorImpl>;
pub use highlight::{HighlightColors, Highlights};
pub use html::{DummyHtmlParserProvider, HtmlParserProvider};
pub use util::{Point, decode_font_bytes};

pub fn build_single_font_ctx(font_data: &[u8]) -> FontContext {
    use parley::fontique::{Blob, Collection, CollectionOptions, GenericFamily, SourceCache};
    use std::sync::Arc;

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
