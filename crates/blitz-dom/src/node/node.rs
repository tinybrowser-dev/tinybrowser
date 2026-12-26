use super::{CustomElementRegistry, SpecialElementData};
use bitflags::bitflags;
use blitz_traits::HitResult;
use blitz_traits::node_id::NodeId;
use kurbo::Affine;
use markup5ever::{LocalName, local_name};
use parley::{BreakReason, Cluster, ClusterSide};
use selectors::matching::ElementSelectorFlags;
use std::fmt::Write;
use std::ops::Range;
use std::sync::atomic::{AtomicUsize, Ordering};
use style::computed_values::flex_direction::T as FlexDirection;
use style::computed_values::isolation::T as Isolation;
use style::computed_values::white_space_collapse::T as WhiteSpaceCollapse;
use style::dom::OpaqueNode;
use style::properties::ComputedValues;
use style::properties::generated::longhands::position::computed_value::T as Position;
use style::shared_lock::SharedRwLock;
use style::stylesheets::UrlExtraData;
use style::values::computed::Display as StyloDisplay;
use style::values::computed::Rotate;
use style::values::generics::transform::{Scale, Translate};
use style::values::specified::box_::{DisplayInside, DisplayOutside};
use style_dom::ElementState;
use stylo_taffy::CopyStyleGetters;
use stylo_taffy::WritingModeExt;
use thin_vec::ThinVec;

use super::stylo_data::ComputedStyleRef;
use super::{Attribute, DocumentData, ElementData};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayOuter {
    Block,
    Inline,
    None,
}

bitflags! {
    #[derive(Clone, Copy, PartialEq)]
    pub struct NodeFlags: u32 {
        /// Whether the node is the root node of an Inline Formatting Context
        const IS_INLINE_ROOT = 0b00000001;
        /// Whether the node is the root node of an Table formatting context
        const IS_TABLE_ROOT = 0b00000010;
        /// Whether the node is "in the document" (~= has a parent and isn't a template node)
        const IS_IN_DOCUMENT = 0b00000100;
        /// Whether the node is an inline box whose in-flow content is block-level only
        const IS_INLINE_WITH_ONLY_BLOCK_CHILDREN = 0b00001000;
    }
}

impl NodeFlags {
    #[inline(always)]
    pub fn is_inline_root(&self) -> bool {
        self.contains(Self::IS_INLINE_ROOT)
    }

    #[inline(always)]
    pub fn is_table_root(&self) -> bool {
        self.contains(Self::IS_TABLE_ROOT)
    }

    #[inline(always)]
    pub fn is_in_document(&self) -> bool {
        self.contains(Self::IS_IN_DOCUMENT)
    }

    #[inline(always)]
    pub fn reset_construction_flags(&mut self) {
        self.remove(Self::IS_INLINE_ROOT);
        self.remove(Self::IS_TABLE_ROOT);
        self.remove(Self::IS_INLINE_WITH_ONLY_BLOCK_CHILDREN);
    }
}

pub struct Node {
    /// Our Id
    pub id: NodeId,
    /// The token Stylo's `OpaqueNode` carries on 32-bit targets. Assigned by
    /// [`crate::NodeTree::insert_with_key`]; see [`crate::tree`].
    #[cfg(target_pointer_width = "32")]
    pub(crate) stylo_token: u32,
    /// Our parent's ID
    pub parent: Option<NodeId>,
    pub first_child: Option<NodeId>,
    pub last_child: Option<NodeId>,
    pub prev_sibling: Option<NodeId>,
    pub next_sibling: Option<NodeId>,

    // Flags
    pub flags: NodeFlags,

    /// Node type (Element, TextNode, etc) specific data.
    pub data: NodeData,
}

/// The side of the content box that lines running down the page stack from
/// (<https://drafts.csswg.org/css-writing-modes-4/#block-flow>).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerticalLines {
    FromLeft,
    FromRight,
}

/// Selector matching on different Stylo workers can set bits on the same node.
#[derive(Default)]
pub struct AtomicSelectorFlags(AtomicUsize);

impl AtomicSelectorFlags {
    pub fn get(&self) -> ElementSelectorFlags {
        ElementSelectorFlags::from_bits_retain(self.0.load(Ordering::Relaxed))
    }

    pub fn insert(&self, flags: ElementSelectorFlags) {
        self.0.fetch_or(flags.bits(), Ordering::Relaxed);
    }
}

/// Generates forwarding accessors for fields that live on both [`ElementData`]
/// (element / anonymous block nodes) and [`DocumentData`] (the document node).
macro_rules! universal_accessors {
    ($($(#[$meta:meta])* $field:ident / $field_mut:ident : $ty:ty),* $(,)?) => {
        impl Node {
            $(
                $(#[$meta])*
                #[inline]
                pub fn $field(&self) -> &$ty {
                    match &self.data {
                        NodeData::Element(data) => &data.$field,
                        NodeData::AnonymousBlock(data) => &data.element.$field,
                        NodeData::Document(data) => &data.$field,
                        _ => panic!(concat!("`", stringify!($field), "` is not available on this node kind")),
                    }
                }

                $(#[$meta])*
                #[inline]
                pub fn $field_mut(&mut self) -> &mut $ty {
                    match &mut self.data {
                        NodeData::Element(data) => &mut data.$field,
                        NodeData::AnonymousBlock(data) => &mut data.element.$field,
                        NodeData::Document(data) => &mut data.$field,
                        _ => panic!(concat!("`", stringify!($field), "` is not available on this node kind")),
                    }
                }
            )*
        }
    };
}

universal_accessors! {
    element_state / element_state_mut: ElementState,
}

impl Node {
    pub(crate) fn new(id: NodeId, data: NodeData) -> Self {
        Self {
            id,
            #[cfg(target_pointer_width = "32")]
            stylo_token: 0,
            parent: None,
            first_child: None,
            last_child: None,
            prev_sibling: None,
            next_sibling: None,
            flags: NodeFlags::empty(),
            data,
        }
    }

    pub fn compute_transform(
        &self,
        styles: &crate::StyleTable,
        layout: &crate::LayoutTable,
        scale: f32,
    ) -> Option<Affine> {
        styles.primary_styles(self.id).and_then(|s| {
            let box_styles = s.get_box();
            let reference_box = crate::stylo_to_kurbo::css_transform_reference_box(
                layout.final_layout(self.id),
                box_styles.transform_box,
            );
            // Resolve the transform in CSS pixels, then convert it to device-pixel space
            // (S * T * S^-1): translation components are scaled, linear components are not.
            crate::resolve_2d_transform(box_styles, reference_box).map(|t| {
                let scale = scale as f64;
                let [m11, m12, m21, m22, m41, m42] = t.as_coeffs();
                Affine::new([m11, m12, m21, m22, m41 * scale, m42 * scale])
            })
        })
    }

    /// The `display` the node is laid out with. Buttons follow button layout
    /// (<https://html.spec.whatwg.org/multipage/rendering.html#button-layout>),
    /// so a button input acts as an inline-block or flow root. Any other
    /// replaced box whose computed value is layout-internal is laid out as
    /// inline (<https://drafts.csswg.org/css-display/#layout-specific-display>).
    /// Neither changes the computed value.
    pub fn display_style(&self, styles: &crate::StyleTable) -> Option<StyloDisplay> {
        let display = styles.primary_styles(self.id).as_ref()?.clone_display();
        let Some(element) = self.element_data() else {
            return Some(display);
        };
        Some(if element.is_button_input() {
            stylo_taffy::convert::button_input_display(display)
        } else if !element.is_button() && crate::layout::replaced::is_replaced_box(element) {
            crate::layout::replaced::replaced_used_display(display)
        } else {
            display
        })
    }

    pub fn is_or_contains_block(&self, tree: &crate::NodeTree, styles: &crate::StyleTable) -> bool {
        let display = self.display_style(styles).unwrap_or(StyloDisplay::inline());

        // display: contents generates no box (so its own position and float don't apply):
        // its children participate in the parent's formatting context in its place
        if display.inside() == DisplayInside::Contents {
            return self.any_child_is_or_contains_block(tree, styles);
        }

        let style = styles.primary_styles(self.id);
        let style = style.as_ref();

        // Ignore out-of-flow items
        let position = style
            .map(|s| s.clone_position())
            .unwrap_or(Position::Relative);
        let is_in_flow = matches!(
            position,
            Position::Static | Position::Relative | Position::Sticky
        );
        if !is_in_flow {
            return false;
        }
        // Floated boxes do not break up the inline flow: they participate in the
        // inline formatting context as out-of-flow inline boxes
        let is_floating = style
            .map(|s| s.clone_float().is_floating())
            .unwrap_or(false);
        if is_floating {
            return false;
        }
        match display.outside() {
            DisplayOutside::None => false,
            DisplayOutside::Block => true,
            _ => {
                display.inside() == DisplayInside::Flow
                    && self.any_child_is_or_contains_block(tree, styles)
            }
        }
    }

    #[inline]
    pub fn has_children(&self) -> bool {
        match &self.data {
            NodeData::AnonymousBlock(anon) => !anon.children.is_empty(),
            _ => self.first_child.is_some(),
        }
    }

    #[inline]
    pub fn first_child_id(&self) -> Option<NodeId> {
        match &self.data {
            NodeData::AnonymousBlock(anon) => anon.children.first().copied(),
            _ => self.first_child,
        }
    }

    #[inline]
    pub fn last_child_id(&self) -> Option<NodeId> {
        match &self.data {
            NodeData::AnonymousBlock(anon) => anon.children.last().copied(),
            _ => self.last_child,
        }
    }

    #[inline]
    pub fn children_iter<'a>(&'a self, tree: &'a crate::NodeTree) -> crate::ChildIter<'a> {
        match &self.data {
            NodeData::AnonymousBlock(anon) => crate::ChildIter::Slice(anon.children.iter()),
            _ => crate::ChildIter::Intrusive {
                tree,
                front: self.first_child,
                back: self.last_child,
            },
        }
    }

    #[inline]
    pub fn child_count(&self, tree: &crate::NodeTree) -> usize {
        match &self.data {
            NodeData::AnonymousBlock(anon) => anon.children.len(),
            _ => self.children_iter(tree).count(),
        }
    }

    #[inline]
    pub fn child_at(&self, tree: &crate::NodeTree, index: usize) -> Option<NodeId> {
        match &self.data {
            NodeData::AnonymousBlock(anon) => anon.children.get(index).copied(),
            _ => self.children_iter(tree).nth(index),
        }
    }

    #[inline]
    pub(crate) fn anon_children_mut(&mut self) -> &mut ThinVec<NodeId> {
        match &mut self.data {
            NodeData::AnonymousBlock(anon) => &mut anon.children,
            _ => panic!("anon_children_mut() called on non-anonymous node"),
        }
    }

    fn any_child_is_or_contains_block(
        &self,
        tree: &crate::NodeTree,
        styles: &crate::StyleTable,
    ) -> bool {
        self.flat_children(tree)
            .any(|child_id| tree[child_id].is_or_contains_block(tree, styles))
    }

    /// Whether box-tree construction found this to be an inline box with block-level in-flow content only.
    /// It is laid out as a block box, so its own background and borders must not be painted
    /// over that content. Inline text or inline children keep the painting.
    pub fn is_inline_with_only_block_children(&self) -> bool {
        self.flags
            .contains(NodeFlags::IS_INLINE_WITH_ONLY_BLOCK_CHILDREN)
    }

    pub fn is_whitespace_node(&self) -> bool {
        match &self.data {
            NodeData::Text(data) => data
                .content
                .as_lossy_str()
                .chars()
                .all(|c| c.is_ascii_whitespace()),
            _ => false,
        }
    }

    /// Whether this is an empty or whitespace-only text node whose whitespace may be collapsed
    /// away under the `white-space-collapse` it inherits from its parent.
    pub fn is_collapsible_whitespace_node(
        &self,
        _tree: &crate::NodeTree,
        styles: &crate::StyleTable,
    ) -> bool {
        let NodeData::Text(data) = &self.data else {
            return false;
        };
        let content = data.content.as_lossy_str();
        if content.is_empty() {
            return true;
        }
        if !content.chars().all(|c| c.is_ascii_whitespace()) {
            return false;
        }
        let white_space_collapse = self
            .parent
            .and_then(|parent_id| styles.primary_styles(parent_id))
            .map(|style| style.clone_white_space_collapse());
        match white_space_collapse {
            Some(
                WhiteSpaceCollapse::Preserve
                | WhiteSpaceCollapse::BreakSpaces
                | WhiteSpaceCollapse::PreserveSpaces,
            ) => false,
            Some(WhiteSpaceCollapse::PreserveBreaks) => !content.contains('\n'),
            Some(WhiteSpaceCollapse::Collapse) | None => true,
        }
    }

    pub fn is_focussable(&self) -> bool {
        self.data
            .downcast_element()
            .map(|el| el.is_focussable)
            .unwrap_or(false)
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#the-slot-element
    pub fn is_html_slot(&self) -> bool {
        self.element_data().is_some_and(|el| {
            el.name.local == local_name!("slot") && el.name.ns == markup5ever::ns!(html)
        })
    }

    fn first_slot(
        &self,
        tree: &crate::NodeTree,
        shadow_root_id: NodeId,
        matches: impl Fn(&Node) -> bool,
    ) -> Option<NodeId> {
        let mut stack: Vec<NodeId> = tree[shadow_root_id].children_iter(tree).rev().collect();
        while let Some(id) = stack.pop() {
            let node = &tree[id];
            if node.is_html_slot() && matches(node) {
                return Some(id);
            }
            stack.extend(node.children_iter(tree).rev());
        }
        None
    }

    fn first_slot_with_name(
        &self,
        tree: &crate::NodeTree,
        shadow_root_id: NodeId,
        desired: &str,
    ) -> Option<NodeId> {
        self.first_slot(tree, shadow_root_id, |slot| {
            slot.attr(local_name!("name")).unwrap_or("") == desired
        })
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#manually-assigned-nodes
    fn manually_assigned_nodes(&self) -> &[NodeId] {
        match self.element_data().map(|element| &element.special_data) {
            Some(SpecialElementData::Slot(nodes)) => nodes,
            _ => &[],
        }
    }

    // https://dom.spec.whatwg.org/#shadowroot-slot-assignment
    fn has_manual_slot_assignment(&self) -> bool {
        matches!(&self.data, NodeData::ShadowRoot { init, .. } if init.manual_slot_assignment)
    }

    // https://dom.spec.whatwg.org/#find-a-slot
    pub fn assigned_slot_id(&self, tree: &crate::NodeTree) -> Option<NodeId> {
        let parent_id = self.parent?;
        let sr_id = tree[parent_id].element_data()?.shadow_root()?;
        let desired = match &self.data {
            NodeData::Element(el) => el.attr(local_name!("slot")).unwrap_or(""),
            NodeData::Text(_) => "",
            _ => return None,
        };
        if tree[sr_id].has_manual_slot_assignment() {
            return self.first_slot(tree, sr_id, |slot| {
                slot.manually_assigned_nodes().contains(&self.id)
            });
        }
        self.first_slot_with_name(tree, sr_id, desired)
    }

    // https://dom.spec.whatwg.org/#find-slottables
    pub fn assigned_slottables(&self, tree: &crate::NodeTree) -> Vec<NodeId> {
        if !self.is_html_slot() {
            return Vec::new();
        }
        let mut root_id = self.parent;
        let (sr_id, host_id) = loop {
            let Some(id) = root_id else {
                return Vec::new();
            };
            let node = &tree[id];
            if let NodeData::ShadowRoot { host, .. } = node.data {
                break (id, host);
            }
            root_id = node.parent;
        };
        if tree[sr_id].has_manual_slot_assignment() {
            return self
                .manually_assigned_nodes()
                .iter()
                .copied()
                .filter(|&id| {
                    tree.get(id)
                        .is_some_and(|node| node.parent == Some(host_id))
                })
                .collect();
        }
        let desired = self.attr(local_name!("name")).unwrap_or("");
        if self.first_slot_with_name(tree, sr_id, desired) != Some(self.id) {
            return Vec::new();
        }
        tree[host_id]
            .children_iter(tree)
            .filter(|&child_id| match &tree[child_id].data {
                NodeData::Element(el) => el.attr(local_name!("slot")).unwrap_or("") == desired,
                NodeData::Text(_) => desired.is_empty(),
                _ => false,
            })
            .collect()
    }

    // https://drafts.csswg.org/css-scoping-1/#flat-tree
    pub fn flat_children<'a>(&'a self, tree: &'a crate::NodeTree) -> crate::FlatChildren<'a> {
        if let Some(sr_id) = self.element_data().and_then(|el| el.shadow_root()) {
            return crate::FlatChildren::Iter(tree[sr_id].children_iter(tree));
        }
        if self.is_html_slot() {
            let assigned = self.assigned_slottables(tree);
            if !assigned.is_empty() {
                return crate::FlatChildren::Owned(assigned.into_iter());
            }
        }
        crate::FlatChildren::Iter(self.children_iter(tree))
    }

    // https://drafts.csswg.org/css-scoping-1/#flat-tree
    pub fn flat_parent(&self, tree: &crate::NodeTree) -> Option<NodeId> {
        if let NodeData::ShadowRoot { host, .. } = self.data {
            return Some(host);
        }
        if let Some(slot_id) = self.assigned_slot_id(tree) {
            return Some(slot_id);
        }
        let parent_id = self.parent?;
        if let NodeData::ShadowRoot { host, .. } = tree[parent_id].data {
            return Some(host);
        }
        Some(parent_id)
    }

    pub fn is_hovered(&self) -> bool {
        self.element_data()
            .is_some_and(|data| data.element_state.contains(ElementState::HOVER))
    }

    /// Whether this node is the focused node or one of its DOM ancestors (`:focus-within`).
    pub fn contains_focus(&self) -> bool {
        self.element_data()
            .is_some_and(|data| data.element_state.contains(ElementState::FOCUS_WITHIN))
    }

    pub fn is_focussed(&self) -> bool {
        self.element_data()
            .is_some_and(|data| data.element_state.contains(ElementState::FOCUS))
    }

    pub fn is_active(&self) -> bool {
        self.element_data()
            .is_some_and(|data| data.element_state.contains(ElementState::ACTIVE))
    }

    pub fn text_input_v_centering_offset(&self, layout: &crate::LayoutTable) -> f64 {
        self.element_data()
            .and_then(|el| el.text_input_data())
            .map_or(0.0, |input| {
                f64::from(
                    input.vertical_centering_offset(
                        layout.final_layout(self.id).content_box_height(),
                    ),
                )
            })
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum NodeKind {
    Document,
    Element,
    AnonymousBlock,
    Text,
    Comment,
    Doctype,
    ProcessingInstruction,
    CDataSection,
    Fragment,
    ShadowRoot,
}

/// Shadow-root-scoped author stylesheets and cascade data
/// (<https://drafts.csswg.org/css-scoping/#shadow-trees>).
pub struct ShadowStyles(
    pub Box<style::author_styles::AuthorStyles<style::stylesheets::DocumentStyleSheet>>,
);

impl Default for ShadowStyles {
    fn default() -> Self {
        Self(Box::new(style::author_styles::AuthorStyles::new()))
    }
}

impl std::fmt::Debug for ShadowStyles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ShadowStyles")
    }
}

impl Clone for ShadowStyles {
    fn clone(&self) -> Self {
        Self::default()
    }
}

#[derive(Debug, Clone)]
pub struct AnonymousBlockData {
    pub element: ElementData,
    pub children: ThinVec<NodeId>,
}

impl AnonymousBlockData {
    pub fn new(element: ElementData) -> Self {
        Self {
            element,
            children: ThinVec::new(),
        }
    }
}

/// The different kinds of nodes in the DOM.
#[derive(Debug, Clone)]
pub enum NodeData {
    /// The `Document` itself - the root node of a HTML document.
    Document(Box<DocumentData>),

    /// An element with attributes.
    Element(Box<ElementData>),

    /// An anonymous block box
    AnonymousBlock(Box<AnonymousBlockData>),

    /// A text node.
    Text(TextNodeData),

    /// A comment.
    Comment {
        /// The textual content of the comment
        contents: blitz_traits::dom_string::DomString,
    },
    /// A `DOCTYPE` with name, public id, and system id. See
    /// [document type declaration on wikipedia][https://en.wikipedia.org/wiki/Document_type_declaration]
    Doctype {
        /// The doctype name (usually `html`).
        name: String,
        /// The public identifier, if any.
        public_id: String,
        /// The system identifier, if any.
        system_id: String,
    },

    /// A processing instruction with target and data.
    ProcessingInstruction {
        /// The PI target.
        target: String,
        /// The PI data (contents).
        contents: blitz_traits::dom_string::DomString,
        /// The pseudo-attributes parsed from `contents`. A DOM attribute
        /// mutation keeps them and rewrites `contents`; a data write
        /// re-derives them, so the style-sheet loader and the attribute
        /// accessors read one list
        /// (<https://www.w3.org/TR/xml-stylesheet/#dt-parsing>).
        attributes: Vec<(String, String)>,
    },

    /// A CDATA section. Like text it holds character data, but it is its
    /// own node kind
    /// (<https://dom.spec.whatwg.org/#interface-cdatasection>).
    CDataSection {
        /// The textual content of the section.
        contents: blitz_traits::dom_string::DomString,
    },

    /// A document fragment: a container whose children are its content.
    /// Template contents fragments live here, detached from the document
    /// tree and referenced by their host element's `template_contents`
    /// slot (<https://dom.spec.whatwg.org/#interface-documentfragment>).
    /// `host` is the template element for template contents, if any.
    /// Cycle checks treating the fragment as a child of its host are
    /// enforced tinybrowser-side (see `ensure_no_cycle` in
    /// `crates/renderer/src/js/bindings/node.rs`), not in this crate; the
    /// link here is the host-including ancestry input
    /// (<https://dom.spec.whatwg.org/#concept-tree-host-including-inclusive-ancestor>).
    Fragment {
        /// The template element hosting these contents, if any.
        host: Option<NodeId>,
    },

    /// A shadow root. It is a document fragment whose host element is
    /// `host`, and it is not a child of that host
    /// (<https://dom.spec.whatwg.org/#interface-shadowroot>).
    ShadowRoot {
        /// The element that hosts this shadow tree.
        host: NodeId,
        /// The flags the root was attached with.
        init: ShadowRootInit,
        /// Shadow-scoped `<style>` and adopted stylesheets plus their compiled cascade data.
        author_styles: ShadowStyles,
        /// Adopted stylesheets for this shadow root, in cascade order.
        adopted_stylesheets: Vec<style::stylesheets::DocumentStyleSheet>,
    },
}

/// A shadow root's own state
/// (<https://dom.spec.whatwg.org/#interface-shadowroot>).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ShadowRootInit {
    /// `true` when the mode is `"closed"`.
    pub closed: bool,
    pub delegates_focus: bool,
    pub serializable: bool,
    pub clonable: bool,
    /// `true` when the slot assignment is `"manual"`.
    pub manual_slot_assignment: bool,
    /// The parser attached the root from a `<template shadowrootmode>`, so
    /// `attachShadow` may still claim it.
    pub declarative: bool,
    /// (<https://dom.spec.whatwg.org/#shadowroot-custom-element-registry>)
    pub custom_element_registry: CustomElementRegistry,
}

impl NodeData {
    pub fn downcast_element(&self) -> Option<&ElementData> {
        match self {
            Self::Element(data) => Some(data),
            Self::AnonymousBlock(data) => Some(&data.element),
            _ => None,
        }
    }

    pub fn downcast_element_mut(&mut self) -> Option<&mut ElementData> {
        match self {
            Self::Element(data) => Some(data),
            Self::AnonymousBlock(data) => Some(&mut data.element),
            _ => None,
        }
    }

    pub fn is_element_with_tag_name(&self, name: &impl PartialEq<LocalName>) -> bool {
        let Some(elem) = self.downcast_element() else {
            return false;
        };
        *name == elem.name.local
    }

    pub fn attrs(&self) -> Option<&[Attribute]> {
        Some(&self.downcast_element()?.attrs)
    }

    pub fn attr(&self, name: impl PartialEq<LocalName>) -> Option<&str> {
        self.downcast_element()?.attr(name)
    }

    pub fn has_attr(&self, name: impl PartialEq<LocalName>) -> bool {
        self.downcast_element()
            .is_some_and(|elem| elem.has_attr(name))
    }

    pub fn kind(&self) -> NodeKind {
        match self {
            NodeData::Document(_) => NodeKind::Document,
            NodeData::Element(_) => NodeKind::Element,
            NodeData::AnonymousBlock(_) => NodeKind::AnonymousBlock,
            NodeData::Text(_) => NodeKind::Text,
            NodeData::Comment { .. } => NodeKind::Comment,
            NodeData::Doctype { .. } => NodeKind::Doctype,
            NodeData::ProcessingInstruction { .. } => NodeKind::ProcessingInstruction,
            NodeData::CDataSection { .. } => NodeKind::CDataSection,
            NodeData::Fragment { .. } => NodeKind::Fragment,
            NodeData::ShadowRoot { .. } => NodeKind::ShadowRoot,
        }
    }
}

#[derive(Debug, Clone)]
pub struct TextNodeData {
    /// The textual content of the text node
    pub content: blitz_traits::dom_string::DomString,
}

impl TextNodeData {
    pub fn new(content: impl Into<blitz_traits::dom_string::DomString>) -> Self {
        Self {
            content: content.into(),
        }
    }
}

/*
-> Computed styles
-> Layout
-----> Needs to happen only when styles are computed
*/

// type DomRefCell<T> = RefCell<T>;

// pub struct DomData {
//     // ... we can probs just get away with using the html5ever types directly. basically just using the servo dom, but without the bindings
//     local_name: html5ever::LocalName,
//     tag_name: html5ever::QualName,
//     namespace: html5ever::Namespace,
//     prefix: DomRefCell<Option<html5ever::Prefix>>,
//     attrs: DomRefCell<Vec<Attr>>,
//     // attrs: DomRefCell<Vec<Dom<Attr>>>,
//     id_attribute: DomRefCell<Option<Atom>>,
//     is: DomRefCell<Option<LocalName>>,
//     // style_attribute: DomRefCell<Option<Arc<Locked<PropertyDeclarationBlock>>>>,
//     // attr_list: MutNullableDom<NamedNodeMap>,
//     // class_list: MutNullableDom<DOMTokenList>,
//     state: Cell<ElementState>,
// }

/// Where a hit test's results go.
///
/// The pointer-target query wants the topmost box under the point;
/// `elementsFromPoint` wants every painted box under it, topmost first.
/// Both are the same paint-order descent, so the collector decides when the
/// walk has enough
/// (<https://drafts.csswg.org/cssom-view/#dom-document-elementsfrompoint>).
pub(crate) struct HitCollector {
    hits: Vec<HitResult>,
    first_only: bool,
}

impl HitCollector {
    pub(crate) fn first() -> Self {
        Self {
            hits: Vec::new(),
            first_only: true,
        }
    }

    pub(crate) fn all() -> Self {
        Self {
            hits: Vec::new(),
            first_only: false,
        }
    }

    pub(crate) fn into_hits(self) -> Vec<HitResult> {
        self.hits
    }

    pub(crate) fn done(&self) -> bool {
        self.first_only && !self.hits.is_empty()
    }

    pub(crate) fn push(&mut self, hit: HitResult) {
        self.hits.push(hit);
    }
}

impl Node {
    /// The node's DOM parent.
    pub fn parent_node<'a>(&self, tree: &'a crate::NodeTree) -> Option<&'a Node> {
        self.parent.map(|id| &tree[id])
    }

    /// The node's first DOM child that is an element.
    pub fn first_element_child<'a>(&self, tree: &'a crate::NodeTree) -> Option<&'a Node> {
        self.children_iter(tree)
            .map(|id| &tree[id])
            .find(|child| child.is_element())
    }

    /// The root of the tree containing the node: the document node, for a node in the document.
    pub fn owner_doc<'a>(&'a self, tree: &'a crate::NodeTree) -> &'a Node {
        // Walk up the (layout-)parent chain to the root Document node. A
        // shadow root is not a child of its host, so `flat_parent` is what
        // reaches the host and then the document
        // (<https://dom.spec.whatwg.org/#concept-node-document>).
        let mut node = self;
        while let Some(parent_id) = node.flat_parent(tree) {
            node = &tree[parent_id];
        }
        node
    }

    /// The node's identity in Stylo (the key of its snapshot).
    pub(crate) fn opaque(&self) -> OpaqueNode {
        #[cfg(target_pointer_width = "64")]
        {
            OpaqueNode(self.id.as_u64() as usize)
        }
        #[cfg(target_pointer_width = "32")]
        {
            OpaqueNode(self.stylo_token as usize)
        }
    }

    pub fn print_tree(&self, tree: &crate::NodeTree, level: usize) {
        let children: Vec<NodeId> = self.children_iter(tree).collect();
        println!(
            "{} {} {:?} {} {:?}",
            "  ".repeat(level),
            self.id,
            self.parent,
            self.node_debug_str().replace('\n', ""),
            children
        );
        for child_id in children {
            tree[child_id].print_tree(tree, level + 1);
        }
    }

    pub fn index_of_child(&self, tree: &crate::NodeTree, child_id: NodeId) -> Option<usize> {
        self.children_iter(tree).position(|id| id == child_id)
    }

    pub fn child_index(&self, tree: &crate::NodeTree) -> Option<usize> {
        let parent = self.parent?;
        tree[parent].index_of_child(tree, self.id)
    }

    pub fn forward<'a>(&self, tree: &'a crate::NodeTree, n: usize) -> Option<&'a Node> {
        let mut id = self.id;
        for _ in 0..n {
            id = tree[id].next_sibling?;
        }
        Some(&tree[id])
    }

    pub fn backward<'a>(&self, tree: &'a crate::NodeTree, n: usize) -> Option<&'a Node> {
        let mut id = self.id;
        for _ in 0..n {
            id = tree[id].prev_sibling?;
        }
        Some(&tree[id])
    }

    pub fn is_element(&self) -> bool {
        matches!(self.data, NodeData::Element { .. })
    }

    /// Whether this is the document's root element (`<html>`). Its containing block is the
    /// document node, so `containing_block().is_none()` does not tell it apart.
    pub fn is_root_element(&self, tree: &crate::NodeTree) -> bool {
        self.is_element()
            && self
                .parent
                .is_some_and(|parent| matches!(tree[parent].data, NodeData::Document(_)))
    }

    /// Whether the viewport positions this box rather than the page: a fixed box whose
    /// containing block is the root element, or a box inside one. Such a box does not move
    /// when the page scrolls.
    pub fn is_viewport_anchored(
        &self,
        tree: &crate::NodeTree,
        styles: &crate::StyleTable,
        layout: &crate::LayoutTable,
    ) -> bool {
        let Some(containing_block) = layout.containing_block(self.id).map(|id| &tree[id]) else {
            return false;
        };
        (self.position(styles) == Position::Fixed && containing_block.is_root_element(tree))
            || containing_block.is_viewport_anchored(tree, styles, layout)
    }

    pub fn is_anonymous(&self) -> bool {
        matches!(self.data, NodeData::AnonymousBlock { .. })
    }

    pub fn is_text_node(&self) -> bool {
        matches!(self.data, NodeData::Text { .. })
    }

    pub fn element_data(&self) -> Option<&ElementData> {
        match self.data {
            NodeData::Element(ref data) => Some(data),
            NodeData::AnonymousBlock(ref data) => Some(&data.element),
            _ => None,
        }
    }

    pub fn element_data_mut(&mut self) -> Option<&mut ElementData> {
        match self.data {
            NodeData::Element(ref mut data) => Some(data),
            NodeData::AnonymousBlock(ref mut data) => Some(&mut data.element),
            _ => None,
        }
    }

    pub fn text_data(&self) -> Option<&TextNodeData> {
        match self.data {
            NodeData::Text(ref data) => Some(data),
            _ => None,
        }
    }

    pub fn text_data_mut(&mut self) -> Option<&mut TextNodeData> {
        match self.data {
            NodeData::Text(ref mut data) => Some(data),
            _ => None,
        }
    }

    pub fn node_debug_str(&self) -> String {
        let mut s = String::new();

        match &self.data {
            NodeData::Document(_) => write!(s, "DOCUMENT"),
            NodeData::Doctype { name, .. } => write!(s, "DOCTYPE {name}"),
            NodeData::ProcessingInstruction { target, .. } => write!(s, "PI {target}"),
            NodeData::CDataSection { .. } => write!(s, "CDATA"),
            NodeData::Fragment { .. } => write!(s, "FRAGMENT"),
            NodeData::ShadowRoot { .. } => write!(s, "SHADOW-ROOT"),
            NodeData::Text(data) => {
                let bytes = data.content.as_lossy_str().as_bytes();
                write!(
                    s,
                    "TEXT {}",
                    std::str::from_utf8(bytes.split_at(10.min(bytes.len())).0)
                        .unwrap_or("INVALID UTF8")
                )
            }
            NodeData::Comment { .. } => write!(s, "COMMENT"),
            NodeData::AnonymousBlock(_) => write!(s, "AnonymousBlock"),
            NodeData::Element(data) => {
                let name = &data.name;
                let class = self.attr(local_name!("class")).unwrap_or("");
                let id = self.attr(local_name!("id")).unwrap_or("");
                write!(s, "<{}", name.local).unwrap();
                if !id.is_empty() {
                    write!(s, " #{id}").unwrap();
                }
                if !class.is_empty() {
                    if class.contains(' ') {
                        write!(s, " class=\"{class}\"").unwrap()
                    } else {
                        write!(s, " .{class}").unwrap()
                    }
                }
                write!(s, ">")
            }
        }
        .unwrap();
        s
    }

    pub fn attrs(&self) -> Option<&[Attribute]> {
        Some(&self.element_data()?.attrs)
    }

    pub fn attr(&self, name: LocalName) -> Option<&str> {
        let attr = self.attrs()?.iter().find(|id| id.name.local == name)?;
        Some(attr.value.as_lossy_str())
    }

    /// The element's `crossorigin` CORS settings state, or `None` for a
    /// non-element or an absent attribute
    /// (<https://html.spec.whatwg.org/multipage/urls-and-fetching.html#cors-settings-attributes>).
    pub fn cors_setting(&self) -> Option<blitz_traits::net::CorsSetting> {
        self.element_data()?.cors_setting()
    }

    /// The element's `referrerpolicy` state
    /// (<https://html.spec.whatwg.org/multipage/urls-and-fetching.html#referrer-policy-attribute>).
    pub fn referrer_policy(&self) -> Option<blitz_traits::net::ReferrerPolicy> {
        self.element_data()?.referrer_policy()
    }

    /// A lazy Taffy style backed by this node's primary stylo style.
    ///
    /// Panics if the node has no computed styles: layout always runs after
    /// styling, and the only unstyled nodes (text, comments, descendants of
    /// `display: none`) are never queried by Taffy.
    pub fn layout_style<'a>(
        &self,
        styles: &'a crate::StyleTable,
        layout: &crate::LayoutTable,
    ) -> stylo_taffy::TaffyStyloStyle<ComputedStyleRef<'a>> {
        let styles = styles
            .computed_styles(self.id)
            .expect("layout_style() called on a node without computed styles");

        let mut flags = stylo_taffy::StyleFlags::empty();
        if let Some(el) = self.data.downcast_element() {
            if crate::layout::replaced::is_replaced_element(el) {
                flags |= stylo_taffy::StyleFlags::IS_REPLACED;
            }
            if el.name.local == local_name!("button") {
                flags |= stylo_taffy::StyleFlags::IS_BUTTON;
            }
            if el.is_button_input() {
                flags |= stylo_taffy::StyleFlags::IS_BUTTON_INPUT;
            }
            if let Some(inline_layout) = layout.inline_layout_data(self.id) {
                flags |= inline_layout.span_cb_flags;
            }
        }

        #[cfg(feature = "writing-mode")]
        {
            // Own-layout_wm by default: the node's own algorithm reads its style in its own axes
            let layout_wm = styles.writing_mode;
            stylo_taffy::TaffyStyloStyle::new_in(styles, flags, layout_wm)
        }
        #[cfg(not(feature = "writing-mode"))]
        {
            stylo_taffy::TaffyStyloStyle::new(styles, flags)
        }
    }

    /// The node's style for Taffy, expressed in the axes of the writing mode `layout_wm` (the writing
    /// mode of the box laying this node out). Used for the child-style getters.
    #[cfg(feature = "writing-mode")]
    pub fn layout_style_in<'a>(
        &self,
        styles: &'a crate::StyleTable,
        layout: &crate::LayoutTable,
        layout_wm: stylo_taffy::WritingMode,
    ) -> stylo_taffy::TaffyStyloStyle<ComputedStyleRef<'a>> {
        let mut style = self.layout_style(styles, layout);
        style.layout_wm = layout_wm;
        style
    }

    /// Whether the node has any `contain` value, which blocks `writing-mode` propagation from
    /// `<body>` to the root (css-writing-modes-3 §8).
    #[cfg(feature = "writing-mode")]
    pub(crate) fn has_containment(&self, styles: &crate::StyleTable) -> bool {
        styles
            .primary_styles(self.id)
            .is_some_and(|style| !style.clone_contain().is_empty())
    }

    /// Whether the node is a flex container with a column `flex-direction`, i.e. aligns its
    /// children's `align-self` in its inline axis.
    #[cfg(feature = "writing-mode")]
    pub(crate) fn is_column_flex_container(&self, styles: &crate::StyleTable) -> bool {
        styles.primary_styles(self.id).is_some_and(|s| {
            s.clone_display().inside() == DisplayInside::Flex
                && !self.element_data().is_some_and(|el| el.is_button_input())
                && matches!(
                    s.get_position().flex_direction,
                    FlexDirection::Column | FlexDirection::ColumnReverse
                )
        })
    }

    /// The node's computed `writing-mode` (horizontal-tb for nodes without styles)
    #[cfg(feature = "writing-mode")]
    pub fn writing_mode(&self, styles: &crate::StyleTable) -> stylo_taffy::WritingMode {
        styles
            .primary_styles(self.id)
            .map(|s| s.writing_mode)
            .unwrap_or(stylo_taffy::WritingMode::empty())
    }

    /// The node's `display` as a [`taffy::Display`]. Returns [`taffy::Display::Block`]
    /// for nodes without computed styles (e.g. text nodes).
    pub fn taffy_display(&self, styles: &crate::StyleTable) -> taffy::Display {
        styles
            .primary_styles(self.id)
            .map(|style| {
                let display = style.clone_display();
                if self.element_data().is_some_and(|el| el.is_button_input())
                    && !matches!(
                        display.inside(),
                        DisplayInside::None | DisplayInside::Contents
                    )
                {
                    taffy::Display::FlowRoot
                } else {
                    stylo_taffy::convert::display(display)
                }
            })
            .unwrap_or(taffy::Display::Block)
    }

    /// The node's computed `position` (`static` for nodes without styles).
    pub fn position(&self, styles: &crate::StyleTable) -> Position {
        styles
            .primary_styles(self.id)
            .map(|s| s.get_box().position)
            .unwrap_or(Position::Static)
    }

    /// Whether the node is an out-of-flow box that Taffy positions from its containing
    /// block's hoisted child list rather than from its parent (`display: none` boxes
    /// generate no box and are never hoisted).
    pub fn is_out_of_flow(&self, styles: &crate::StyleTable) -> bool {
        styles
            .primary_styles(self.id)
            .is_some_and(|s| style_is_out_of_flow(&s))
    }

    pub fn text_content(&self, tree: &crate::NodeTree) -> String {
        let mut out = String::new();
        self.write_text_content(tree, &mut out);
        out
    }

    fn write_text_content(&self, tree: &crate::NodeTree, out: &mut String) {
        match &self.data {
            NodeData::Text(data) => {
                out.push_str(data.content.as_lossy_str());
            }
            // A CDATA section is character data: it contributes to the
            // text content of its ancestors exactly like text.
            NodeData::CDataSection { contents } => {
                out.push_str(contents.as_lossy_str());
            }
            // A fragment contributes its children's text.
            NodeData::Fragment { .. } | NodeData::ShadowRoot { .. } => {
                for child_id in self.children_iter(tree) {
                    tree[child_id].write_text_content(tree, out);
                }
            }
            NodeData::Element(..) | NodeData::AnonymousBlock(..) => {
                for child_id in self.children_iter(tree) {
                    tree[child_id].write_text_content(tree, out);
                }
            }
            _ => {}
        }
    }

    pub fn flush_style_attribute(
        &mut self,
        guard: &SharedRwLock,
        url_extra_data: &UrlExtraData,
        quirks: selectors::matching::QuirksMode,
    ) {
        if let NodeData::Element(ref mut elem_data) = self.data {
            elem_data.flush_style_attribute(guard, url_extra_data, quirks);
        }
    }

    /// The `order` sort key of this node within a flex/grid container's
    /// `layout_children`. The list is stable-sorted by this key when the
    /// container's children are constructed (`collect_layout_children`) and
    /// re-collected when a child's `order` changes (`REORDER_CHILDREN` damage).
    ///
    /// ::before/::after pseudos are flex/grid items and honor `order`. They
    /// sit first/last in the constructed list, and the sort is stable, so
    /// ties keep ::before first and ::after last. Out-of-flow children are
    /// not flex/grid items, so they key as 0 and keep source order.
    pub fn order(&self, styles: &crate::StyleTable) -> i32 {
        styles
            .primary_styles(self.id)
            .filter(|s| !matches!(s.get_box().position, Position::Absolute | Position::Fixed))
            .map(|s| s.clone_order())
            .unwrap_or(0)
    }

    pub fn z_index(&self, styles: &crate::StyleTable) -> i32 {
        styles
            .primary_styles(self.id)
            .map(|s| s.clone_z_index().integer_or(0))
            .unwrap_or(0)
    }

    // https://developer.mozilla.org/en-US/docs/Web/CSS/CSS_positioned_layout/Stacking_context#features_creating_stacking_contexts
    pub fn is_stacking_context_root(
        &self,
        styles: &crate::StyleTable,
        is_flex_or_grid_item: bool,
    ) -> bool {
        let Some(style) = styles.primary_styles(self.id) else {
            return false;
        };

        let position = style.clone_position();
        let has_z_index = !style.clone_z_index().is_auto();

        if style.clone_opacity() != 1.0 {
            return true;
        }

        let position_based = match position {
            Position::Fixed | Position::Sticky => true,
            Position::Relative | Position::Absolute => has_z_index,
            Position::Static => has_z_index && is_flex_or_grid_item,
        };
        if position_based {
            return true;
        }

        let box_style = style.get_box();
        if !box_style.transform.0.is_empty()
            || !matches!(box_style.rotate, Rotate::None)
            || !matches!(box_style.scale, Scale::None)
            || !matches!(box_style.translate, Translate::None)
        {
            return true;
        }

        if self.applies_atomic_paint_effect(styles) {
            return true;
        }

        if style.get_box().isolation == Isolation::Isolate {
            return true;
        }

        if style.get_effects().mix_blend_mode != style::computed_values::mix_blend_mode::T::Normal {
            return true;
        }
        // TODO: contain

        false
    }

    /// Whether this node's styles apply an atomic paint effect (opacity, filter,
    /// clip-path, mask) to its subtree.
    pub(crate) fn applies_atomic_paint_effect(&self, styles: &crate::StyleTable) -> bool {
        use style::values::computed::basic_shape::ClipPath;
        use style::values::generics::image::GenericImage;

        let Some(style) = styles.primary_styles(self.id) else {
            return false;
        };

        if style.clone_opacity() != 1.0 {
            return true;
        }

        let effects = style.get_effects();
        if !effects.filter.0.is_empty() {
            return true;
        }

        if !matches!(style.get_clip_path(), ClipPath::None) {
            return true;
        }

        style
            .get_svg()
            .mask_image
            .0
            .iter()
            .any(|image| !matches!(image, GenericImage::None))
    }

    /// The inline box whose text is at `point`, in the axes of the lines of this inline root,
    /// and how far relative positioning moved it there. A relatively positioned box is painted
    /// over the text it is moved onto.
    pub(crate) fn inline_box_at(
        &self,
        tree: &crate::NodeTree,
        text_layout: &super::TextLayout,
        point: taffy::Point<f32>,
    ) -> Option<(NodeId, taffy::Point<f32>)> {
        let layout = &text_layout.layout;
        let scale = layout.scale();
        text_layout
            .relative_inlines
            .iter()
            .rev()
            .map(|inline| inline.offset)
            .chain([taffy::Point::ZERO])
            .find_map(|offset| {
                let x = (point.x - offset.x) * scale;
                let y = (point.y - offset.y - text_layout.block_offset) * scale;
                if !(0.0..=layout.height()).contains(&y) {
                    return None;
                }
                let (cluster, _side) = Cluster::from_point_exact(layout, x, y)?;
                let node_id = cluster.style().brush.id;
                let node = tree.get(node_id)?;
                (text_layout.relative_offset(tree, node) == offset).then_some((node_id, offset))
            })
    }

    /// Find the inline root ancestor of this node (or self if this is an inline root).
    /// Returns None if no inline root ancestor exists. A node whose box is gone keeps the
    /// key of the anonymous block that held it, which resolves to nothing once freed.
    pub fn inline_root_ancestor<'a>(
        &'a self,
        tree: &'a crate::NodeTree,
        layout: &crate::LayoutTable,
    ) -> Option<&'a Node> {
        let mut node = self;
        loop {
            if node.flags.is_inline_root() {
                return Some(node);
            }
            let id = layout.layout_parent(node.id)?;
            node = tree.get(id)?;
        }
    }

    /// Get the text byte offset at a given point, using coordinates already transformed
    /// to be relative to this inline root's content box.
    /// Returns Some(byte_offset) if the point hits text, None otherwise.
    pub fn text_offset_at_point(
        &self,
        tree: &crate::NodeTree,
        layout_table: &crate::LayoutTable,
        x: f32,
        y: f32,
    ) -> Option<usize> {
        if !self.flags.is_inline_root() {
            return None;
        }

        let inline_layout = layout_table.inline_layout_data(self.id)?;
        let layout = &inline_layout.layout;
        let scale = layout.scale();
        let point = self.content_box_point_to_line(layout_table, x, y);
        let moved = self
            .inline_box_at(tree, inline_layout, point)
            .map_or(taffy::Point::ZERO, |(_, offset)| offset);
        let (x, y) = (
            point.x - moved.x,
            point.y - moved.y - inline_layout.block_offset,
        );

        // Use Parley's cluster hit testing (from_point is more forgiving than from_point_exact)
        let (cluster, side) = Cluster::from_point(layout, x * scale, y * scale)?;

        // Determine byte offset based on which side of the cluster was clicked
        // For LTR text: left side = start of cluster, right side = end of cluster
        // For RTL text: left side = end of cluster, right side = start of cluster
        // Also, explicit line breaks should always use start to avoid cursor appearing on next line
        let is_leading = side == ClusterSide::Left;
        let offset = if cluster.is_rtl() {
            if is_leading {
                cluster.text_range().end
            } else {
                cluster.text_range().start
            }
        } else {
            // LTR text
            if is_leading || cluster.is_line_break() == Some(BreakReason::Explicit) {
                cluster.text_range().start
            } else {
                cluster.text_range().end
            }
        };

        Some(offset)
    }

    /// Whether this node is a non-atomic inline element: one that has no layout box of its
    /// own because it is flattened into the containing inline root's text layout as a style
    /// span.
    pub fn is_non_atomic_inline(&self, styles: &crate::StyleTable) -> bool {
        let Some(element) = self.element_data() else {
            return false;
        };
        if self.flags.is_inline_root() || crate::layout::replaced::is_replaced_box(element) {
            return false;
        }
        styles.primary_styles(self.id).is_some_and(|styles| {
            let display = styles.clone_display();
            display.outside() == DisplayOutside::Inline && display.inside() == DisplayInside::Flow
        })
    }

    /// Computes the Document-relative coordinates of the `Node`
    pub fn absolute_position(
        &self,
        tree: &crate::NodeTree,
        layout: &crate::LayoutTable,
        x: f32,
        y: f32,
    ) -> crate::util::Point<f32> {
        let loc = layout.final_layout(self.id).location;
        let scroll = layout.scroll_offset(self.id);
        let x = x + loc.x - scroll.x as f32;
        let y = y + loc.y - scroll.y as f32;

        // Recurse up the positioning hierarchy
        layout
            .containing_block(self.id)
            .map(|i| tree[i].absolute_position(tree, layout, x, y))
            .unwrap_or(crate::util::Point { x, y })
    }

    /// Whether this node can act as an [`offset_parent`](Self::offset_parent)
    /// (<https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsetparent>): a
    /// containing block for absolutely-positioned descendants, the body
    /// element, or, for an element whose own `position` is static, a `td`,
    /// `th`, or `table` ancestor.
    ///
    /// `static_element` is the queried element's computed `position`, which the
    /// last rule depends on. `in_fixed_containing_block` restricts the answer
    /// to ancestors that establish a containing block for `position: fixed`.
    pub(crate) fn is_offset_parent(
        &self,
        styles: &crate::StyleTable,
        static_element: bool,
        in_fixed_containing_block: bool,
    ) -> bool {
        let claims = self.containing_block_claims(styles);
        if in_fixed_containing_block {
            return claims.fixed;
        }
        claims.absolute
            || self.is_html_body()
            || (static_element
                && (self.data.is_element_with_tag_name(&local_name!("td"))
                    || self.data.is_element_with_tag_name(&local_name!("th"))
                    || self.data.is_element_with_tag_name(&local_name!("table"))))
    }

    /// Which out-of-flow descendants this node's computed style contains.
    ///
    /// Transforms and containment do not apply to non-atomic inline boxes, so
    /// those use [`stylo_taffy::convert::inline_containing_block_claims`]
    /// (<https://drafts.csswg.org/css-transforms-1/#transformable-element>).
    fn containing_block_claims(&self, styles: &crate::StyleTable) -> taffy::ContainingBlockClaims {
        let Some(computed) = styles.primary_styles(self.id) else {
            return taffy::ContainingBlockClaims {
                absolute: false,
                fixed: false,
            };
        };
        if self.is_non_atomic_inline(styles) {
            stylo_taffy::convert::inline_containing_block_claims(&computed)
        } else {
            stylo_taffy::convert::containing_block_claims(&computed)
        }
    }

    /// The ancestors of this node in the flat tree, nearest first.
    ///
    /// `offsetParent` walks flat-tree ancestors rather than DOM or layout
    /// ancestors, so it crosses shadow-root and slot boundaries
    /// (<https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsetparent>).
    fn flat_ancestors<'a>(&self, tree: &'a crate::NodeTree) -> impl Iterator<Item = &'a Node> + 'a {
        std::iter::successors(self.flat_parent(tree).map(|id| &tree[id]), move |node| {
            node.flat_parent(tree).map(|id| &tree[id])
        })
    }

    /// Whether this node's computed `position` is `static`. A `td`, `th`, or
    /// `table` ancestor is an offset parent only for such an element
    /// (<https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsetparent>).
    pub(crate) fn is_statically_positioned(&self, styles: &crate::StyleTable) -> bool {
        styles
            .primary_styles(self.id)
            .is_none_or(|styles| styles.get_box().position == Position::Static)
    }

    /// Whether this node is a non-positioned `body` element. When such an element is the
    /// `offsetParent`, `offsetLeft`/`offsetTop` are measured from the initial containing
    /// block origin rather than from the `body`'s padding edge.
    pub(crate) fn is_static_body(&self, styles: &crate::StyleTable) -> bool {
        self.is_html_body()
            && styles
                .primary_styles(self.id)
                .is_some_and(|styles| styles.get_box().position == Position::Static)
    }

    fn is_html_body(&self) -> bool {
        self.data.is_element_with_tag_name(&local_name!("body"))
    }

    /// The nearest ancestor that is an offset parent, as in CSSOM View's
    /// `offsetParent`
    /// (<https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsetparent>).
    pub fn offset_parent<'a>(
        &self,
        tree: &'a crate::NodeTree,
        styles: &crate::StyleTable,
    ) -> Option<&'a Node> {
        if !self.has_boxes(tree, styles) || self.is_root_element(tree) || self.is_html_body() {
            return None;
        }
        let position = styles.primary_styles(self.id)?.get_box().position;
        let in_fixed_containing_block = position == Position::Fixed
            && self
                .flat_ancestors(tree)
                .any(|ancestor| ancestor.containing_block_claims(styles).fixed);
        if position == Position::Fixed && !in_fixed_containing_block {
            return None;
        }
        let static_element = position == Position::Static;
        self.flat_ancestors(tree).find(|ancestor| {
            ancestor.is_offset_parent(styles, static_element, in_fixed_containing_block)
        })
    }

    /// The per-line-box fragment boxes of a non-atomic inline element, in CSS pixels relative
    /// to the border box of its inline root.
    ///
    /// Returns `None` for nodes that have their own layout box.
    pub fn inline_fragment_boxes<'a>(
        &'a self,
        tree: &'a crate::NodeTree,
        styles: &crate::StyleTable,
        layout_table: &'a crate::LayoutTable,
    ) -> Option<impl Iterator<Item = taffy::Rect<f32>> + 'a> {
        use parley::PositionedLayoutItem;

        if !self.is_non_atomic_inline(styles) {
            return None;
        }

        let inline_root = self.inline_root_ancestor(tree, layout_table)?;
        let inline_layout = layout_table.inline_layout_data(inline_root.id)?;
        let layout = &inline_layout.layout;

        // Walk up the flat tree from `id` to check whether it is (or is inside) the
        // target node, stopping at the inline root. A shadow host's boxes come from its
        // shadow tree, which has no DOM parent link to the host
        // (<https://drafts.csswg.org/css-scoping-1/#flat-tree>).
        let inline_root_id = inline_root.id;
        let target_id = self.id;
        let is_in_target = move |mut id: NodeId| -> bool {
            loop {
                if id == target_id {
                    return true;
                }
                if id == inline_root_id {
                    return false;
                }
                match tree[id].flat_parent(tree) {
                    Some(parent) => id = parent,
                    None => return false,
                }
            }
        };

        let to_border_box =
            self.line_rect_to_border_box(tree, layout_table, inline_root, inline_layout);

        fn union(acc: &mut Option<taffy::Rect<f32>>, left: f32, top: f32, right: f32, bottom: f32) {
            *acc = Some(match *acc {
                Some(rect) => taffy::Rect {
                    left: rect.left.min(left),
                    top: rect.top.min(top),
                    right: rect.right.max(right),
                    bottom: rect.bottom.max(bottom),
                },
                None => taffy::Rect {
                    left,
                    top,
                    right,
                    bottom,
                },
            });
        }

        // One rect per line box: the union of all of the target's fragments on that line
        let line_fragment = move |line: parley::Line<'_, super::TextBrush>| {
            let line_metrics = line.metrics();
            let mut line_rect: Option<taffy::Rect<f32>> = None;

            for item in line.items() {
                match item {
                    PositionedLayoutItem::GlyphRun(glyph_run) => {
                        if !is_in_target(glyph_run.style().brush.id) {
                            continue;
                        }
                        let x0 = glyph_run.offset();
                        let x1 = x0 + glyph_run.advance();
                        // Use the line box's block extent rather than the
                        // run's font ascent/descent: fonts with small
                        // typographic metrics would otherwise produce rects
                        // that clip the rendered glyphs. This matches the
                        // geometry used for text selection highlights.
                        let y0 = line_metrics.block_min_coord;
                        let y1 = line_metrics.block_max_coord;
                        union(&mut line_rect, x0, y0, x1, y1);
                    }
                    PositionedLayoutItem::InlineBox(inline_box) => {
                        if !is_in_target(NodeId::from_u64(inline_box.id)) {
                            continue;
                        }
                        let x0 = inline_box.x;
                        // An inline box's fragment covers the line box's block
                        // extent, not the atomic child's own box: an
                        // `inline-block` taller than the line does not make
                        // its wrapping inline's client rect that tall
                        // (<https://drafts.csswg.org/css2/#inline-box-height>,
                        // <https://drafts.csswg.org/cssom-view/#dom-element-getclientrects>).
                        let y0 = line_metrics.block_min_coord;
                        let y1 = line_metrics.block_max_coord;
                        union(&mut line_rect, x0, y0, x0 + inline_box.width, y1);
                    }
                }
            }

            line_rect.map(to_border_box)
        };
        let mut fragments = layout.lines().filter_map(line_fragment).peekable();

        // A box with no content still has one fragment, with no advance.
        let empty = match fragments.peek() {
            Some(_) => None,
            None => inline_layout.empty_inline_position(is_in_target),
        }
        .map(|(x, top, bottom)| {
            to_border_box(taffy::Rect {
                left: x,
                top,
                right: x,
                bottom,
            })
        });
        Some(fragments.chain(empty))
    }

    /// Maps a rect in the layout units of `inline_layout`, which is `inline_root`'s, to where
    /// this node is drawn, in CSS px from the root's border box.
    fn line_rect_to_border_box<'a>(
        &'a self,
        tree: &'a crate::NodeTree,
        layout_table: &'a crate::LayoutTable,
        inline_root: &'a Node,
        inline_layout: &'a super::TextLayout,
    ) -> impl Fn(taffy::Rect<f32>) -> taffy::Rect<f32> + Copy + 'a {
        let root_layout = self.physical_unrounded_layout(layout_table, inline_root);
        let content_box_inset = root_layout.padding + root_layout.border;
        let content_box_width = root_layout.content_box_width();
        let scale = inline_layout.layout.scale();
        let block_offset = inline_layout.block_offset;
        let relative = inline_layout.relative_offset(tree, self);
        move |line_relative: taffy::Rect<f32>| {
            let rect = inline_root.line_rect_to_content_box(
                layout_table,
                taffy::Rect {
                    left: relative.x + line_relative.left / scale,
                    top: relative.y + block_offset + line_relative.top / scale,
                    right: relative.x + line_relative.right / scale,
                    bottom: relative.y + block_offset + line_relative.bottom / scale,
                },
                content_box_width,
            );
            taffy::Rect {
                left: content_box_inset.left + rect.left,
                top: content_box_inset.top + rect.top,
                right: content_box_inset.left + rect.right,
                bottom: content_box_inset.top + rect.bottom,
            }
        }
    }

    /// The inline root whose layout holds the text of this text node.
    pub fn text_inline_root<'a>(
        &self,
        tree: &'a crate::NodeTree,
        layout: &crate::LayoutTable,
    ) -> Option<&'a Node> {
        tree[layout.layout_parent(self.id)?].inline_root_ancestor(tree, layout)
    }

    /// The boxes of the part of this text node between the byte offsets `source` of its text,
    /// one for each run of it that is contiguous on a line, in CSS px from the border box of
    /// [`text_inline_root`](Self::text_inline_root). An empty `source` gives the box of the
    /// caret at that offset.
    /// <https://drafts.csswg.org/cssom-view/#dom-range-getclientrects>
    pub fn text_fragment_boxes(
        &self,
        tree: &crate::NodeTree,
        layout_table: &crate::LayoutTable,
        source: Range<usize>,
    ) -> Vec<taffy::Rect<f32>> {
        let Some(inline_root) = self.text_inline_root(tree, layout_table) else {
            return Vec::new();
        };
        let Some(inline_layout) = layout_table.inline_layout_data(inline_root.id) else {
            return Vec::new();
        };
        let map = &inline_layout.offset_map;
        let node = self.id.as_u64();
        let (Some(whole), Some(start), Some(end)) = (
            map.layout_range(node),
            map.layout_offset(node, source.start),
            map.layout_offset(node, source.end),
        ) else {
            return Vec::new();
        };
        let collapsed = source.is_empty();
        if whole.start == whole.end || (!collapsed && start >= end) {
            return Vec::new();
        }
        let to_border_box =
            self.line_rect_to_border_box(tree, layout_table, inline_root, inline_layout);
        let mut boxes = Vec::new();
        for line in inline_layout.layout.lines() {
            let baseline = line.metrics().baseline;
            let line_text = line.text_range();
            let visible_end = inline_layout.end_without_hanging_spaces(line_text.clone());
            // A caret sits after the character before it, not before the one after it, at the
            // end of the node's text and in the spaces that hang at the end of a line.
            let (caret, caret_after) = if start >= whole.end {
                (whole.end, true)
            } else if line_text.contains(&start) && start >= visible_end {
                (visible_end, true)
            } else {
                (start, false)
            };
            let holds_selection = |cluster: Range<usize>| {
                if !collapsed {
                    cluster.start < end.min(visible_end) && cluster.end > start
                } else if caret_after {
                    cluster.start < caret && cluster.end >= caret
                } else {
                    cluster.contains(&caret)
                }
            };
            let mut current: Option<(taffy::Rect<f32>, bool)> = None;
            let mut previous_run = None;
            for item in line.items() {
                let parley::PositionedLayoutItem::GlyphRun(glyph_run) = item else {
                    continue;
                };
                let run = glyph_run.run();
                if previous_run.replace(run.index()) == Some(run.index()) {
                    continue;
                }
                let metrics = run.font_metrics();
                let is_rtl = run.is_rtl();
                let mut x = glyph_run.offset();
                for cluster in run.visual_clusters() {
                    let left = x;
                    x += cluster.advance();
                    if !holds_selection(cluster.text_range()) {
                        continue;
                    }
                    let (left, right) = match (collapsed, caret_after != is_rtl) {
                        (false, _) => (left, x),
                        (true, false) => (left, left),
                        (true, true) => (x, x),
                    };
                    let rect = taffy::Rect {
                        left,
                        right,
                        top: baseline - metrics.ascent,
                        bottom: baseline + metrics.descent,
                    };
                    match &mut current {
                        Some((open, open_rtl))
                            if *open_rtl == is_rtl && (open.right - rect.left).abs() < 0.5 =>
                        {
                            open.right = rect.right;
                            open.top = open.top.min(rect.top);
                            open.bottom = open.bottom.max(rect.bottom);
                        }
                        _ => {
                            boxes.extend(current.replace((rect, is_rtl)).map(|(open, _)| open));
                        }
                    }
                }
            }
            boxes.extend(current.map(|(open, _)| open));
        }
        boxes.into_iter().map(to_border_box).collect()
    }

    /// Whether the lines of this inline root run down the page, and if so
    /// whether they stack from its right edge
    /// (<https://drafts.csswg.org/css-writing-modes-4/#block-flow>).
    pub fn vertical_lines(&self, layout: &crate::LayoutTable) -> Option<VerticalLines> {
        #[cfg(feature = "writing-mode")]
        {
            let wm = layout.layout_data(self.id).writing_mode;
            wm.swaps_axes().then(|| {
                if wm.block_left_is_end() {
                    VerticalLines::FromRight
                } else {
                    VerticalLines::FromLeft
                }
            })
        }
        #[cfg(not(feature = "writing-mode"))]
        {
            let _ = layout;
            None
        }
    }

    /// Maps a rect in the axes of this inline root's lines (x along a line, y
    /// across the lines) to its content box, `content_box_width` wide.
    fn line_rect_to_content_box(
        &self,
        layout: &crate::LayoutTable,
        rect: taffy::Rect<f32>,
        content_box_width: f32,
    ) -> taffy::Rect<f32> {
        let (left, right) = match self.vertical_lines(layout) {
            None => return rect,
            Some(VerticalLines::FromLeft) => (rect.top, rect.bottom),
            Some(VerticalLines::FromRight) => (
                content_box_width - rect.bottom,
                content_box_width - rect.top,
            ),
        };
        taffy::Rect {
            left,
            right,
            top: rect.left,
            bottom: rect.right,
        }
    }

    /// Maps a point in this inline root's content box to the axes of its lines.
    pub(crate) fn content_box_point_to_line(
        &self,
        layout: &crate::LayoutTable,
        x: f32,
        y: f32,
    ) -> taffy::Point<f32> {
        match self.vertical_lines(layout) {
            None => taffy::Point { x, y },
            Some(VerticalLines::FromLeft) => taffy::Point { x: y, y: x },
            Some(VerticalLines::FromRight) => taffy::Point {
                x: y,
                y: layout.final_layout(self.id).content_box_width() - x,
            },
        }
    }

    /// This node's layout in physical coordinates before pixel rounding.
    ///
    /// `unrounded_layout` is written in the writing mode of the box that placed
    /// the node, so a vertical placer's coordinates are transposed and mirrored
    /// (see `physicalise_and_round_layout`). Those nodes use the rounded
    /// physical layout, which is already in physical coordinates.
    fn physical_unrounded_layout(&self, layout: &crate::LayoutTable, node: &Node) -> taffy::Layout {
        #[cfg(feature = "writing-mode")]
        let vertical_placer = layout
            .containing_block(node.id)
            .is_some_and(|parent| layout.layout_data(parent).writing_mode.is_vertical());
        #[cfg(not(feature = "writing-mode"))]
        let vertical_placer = false;
        if vertical_placer {
            *layout.final_layout(node.id)
        } else {
            *layout.unrounded_layout(node.id)
        }
    }

    /// CSSOM View's `offsetLeft`/`offsetTop`: the offset of this node's border box from the
    /// padding edge of its [`offset_parent`](Self::offset_parent).
    pub fn offset_top_left(
        &self,
        tree: &crate::NodeTree,
        styles: &crate::StyleTable,
        layout_table: &crate::LayoutTable,
    ) -> crate::util::Point<f32> {
        let mut x = 0.0;
        let mut y = 0.0;
        let mut current = self;
        let static_element = self.is_statically_positioned(styles);

        // Non-atomic inlines have no layout box of their own: start from the first
        // fragment box (relative to the inline root's border box) and continue the
        // walk from the inline root.
        if let Some(mut fragments) = self.inline_fragment_boxes(tree, styles, layout_table) {
            if let Some(first) = fragments.next() {
                x += first.left;
                y += first.top;
            }
            let Some(inline_root) = self.inline_root_ancestor(tree, layout_table) else {
                return crate::util::Point { x, y };
            };
            if inline_root.is_offset_parent(styles, static_element, false)
                && !inline_root.is_static_body(styles)
            {
                let border = self
                    .physical_unrounded_layout(layout_table, inline_root)
                    .border;
                return crate::util::Point {
                    x: x - border.left,
                    y: y - border.top,
                };
            }
            current = inline_root;
        }

        // The walk is unrounded: CSSOM View rounds the final offset, so a
        // fractional position must survive until then (a `zoom: 0.5` box at
        // y = 5.5 reports 11, not 12).
        loop {
            let layout = self.physical_unrounded_layout(layout_table, current);
            x += layout.location.x;
            y += layout.location.y;

            let Some(parent_id) = layout_table.containing_block(current.id) else {
                break;
            };
            let parent = &tree[parent_id];
            if parent.is_offset_parent(styles, static_element, false)
                && !parent.is_static_body(styles)
            {
                let border = self.physical_unrounded_layout(layout_table, parent).border;
                let (mut border_x, mut border_y) = (border.left, border.top);
                // A table with captions is the wrapper box, whose content starts
                // at the first caption; the element's own layout is the grid
                // inside it. Measure from the wrapper's padding edge, which has
                // no border of its own.
                if let Some((grid_offset, _)) = layout_table.table_wrapper(parent.id) {
                    x += grid_offset.x;
                    y += grid_offset.y;
                    border_x = 0.0;
                    border_y = 0.0;
                }
                x -= border_x;
                y -= border_y;
                break;
            }
            current = parent;
        }
        crate::util::Point { x, y }
    }

    /// CSSOM View's `clientWidth`: the width of the padding box (border box minus
    /// borders and scrollbar)
    pub fn client_width(&self, layout_table: &crate::LayoutTable) -> f32 {
        let layout = layout_table.final_layout(self.id);
        layout.size.width - layout.border.left - layout.border.right - layout.scrollbar_size.width
    }

    /// CSSOM View's `clientHeight`: the height of the padding box (border box minus
    /// borders and scrollbar)
    pub fn client_height(&self, layout_table: &crate::LayoutTable) -> f32 {
        let layout = layout_table.final_layout(self.id);
        layout.size.height - layout.border.top - layout.border.bottom - layout.scrollbar_size.height
    }

    /// CSSOM View's `scrollWidth`: the width of the node's content, including
    /// content not visible due to overflow
    pub fn scroll_width(
        &self,
        styles: &crate::StyleTable,
        layout_table: &crate::LayoutTable,
    ) -> f32 {
        self.cssom_scroll_size(styles, layout_table).width
    }

    /// CSSOM View's `scrollHeight`: the height of the node's content, including
    /// content not visible due to overflow
    pub fn scroll_height(
        &self,
        styles: &crate::StyleTable,
        layout_table: &crate::LayoutTable,
    ) -> f32 {
        self.cssom_scroll_size(styles, layout_table).height
    }

    fn cssom_scroll_size(
        &self,
        styles: &crate::StyleTable,
        layout_table: &crate::LayoutTable,
    ) -> taffy::Size<f32> {
        let layout = layout_table.final_layout(self.id);
        if !styles.has_primary_styles(self.id) {
            return taffy::Size {
                width: self.client_width(layout_table) + layout.scroll_width(),
                height: self.client_height(layout_table) + layout.scroll_height(),
            };
        }
        let overflow = taffy::CoreStyle::overflow(&self.layout_style(styles, layout_table));
        if overflow.x.is_scroll_container() || overflow.y.is_scroll_container() {
            return taffy::Size {
                width: self.client_width(layout_table) + layout.scroll_width(),
                height: self.client_height(layout_table) + layout.scroll_height(),
            };
        }

        // Non-scroll containers retain both sides for propagation and hit testing, but do not
        // carry scroll-origin flags. CSSOM still measures their scrolling area from its origin.
        let mut inline = false;
        let mut block = false;
        let mut vertical = false;
        if let Some(style) = styles.primary_styles(self.id) {
            let wm = style.writing_mode;
            inline = wm.direction().is_rtl();
            block = wm.block_left_is_end();
            vertical = wm.swaps_axes();
            if self.display_style(styles).is_some_and(|display| {
                matches!(
                    display.inside(),
                    DisplayInside::Flex | DisplayInside::WebkitBox
                )
            }) {
                let position = style.get_position();
                let row = matches!(
                    position.flex_direction,
                    FlexDirection::Row | FlexDirection::RowReverse
                );
                let reverse = matches!(
                    position.flex_direction,
                    FlexDirection::RowReverse | FlexDirection::ColumnReverse
                );
                let wrap_reverse = position
                    .flex_wrap
                    .contains(style::values::computed::FlexWrap::WRAP_REVERSE);
                inline ^= if row { reverse } else { wrap_reverse };
                block ^= if row { wrap_reverse } else { reverse };
            }
        }
        let (reverse_x, reverse_y) = if vertical {
            (block, inline)
        } else {
            (inline, block)
        };
        let overflow = layout.scrollable_overflow_rect;
        taffy::Size {
            width: if reverse_x {
                self.client_width(layout_table) - overflow.left()
            } else {
                self.client_width(layout_table).max(overflow.right())
            },
            height: if reverse_y {
                self.client_height(layout_table) - overflow.top()
            } else {
                self.client_height(layout_table).max(overflow.bottom())
            },
        }
    }

    /// Signed CSSOM scroll offsets, with zero at the initial scroll position.
    pub(crate) fn scroll_range(
        &self,
        layout_table: &crate::LayoutTable,
    ) -> (crate::Point<f64>, crate::Point<f64>) {
        let layout = layout_table.final_layout(self.id);
        let reversed = layout.scrollable_overflow_rect.is_reversed();
        let width = layout.scroll_width() as f64;
        let height = layout.scroll_height() as f64;
        (
            crate::Point {
                x: if reversed.x { -width } else { 0.0 },
                y: if reversed.y { -height } else { 0.0 },
            },
            crate::Point {
                x: if reversed.x { 0.0 } else { width },
                y: if reversed.y { 0.0 } else { height },
            },
        )
    }

    /// Whether the node is a scroll container: its `overflow` is not `visible` or `clip` on
    /// at least one axis.
    pub fn is_scroll_container(&self, styles: &crate::StyleTable) -> bool {
        styles.primary_styles(self.id).is_some_and(|styles| {
            let box_style = styles.get_box();
            box_style.overflow_x.is_scrollable() || box_style.overflow_y.is_scrollable()
        })
    }

    /// Whether the node's `overscroll-behavior` stops scroll chaining on each axis.
    /// `contain` and `none` both do, as Blitz draws no overscroll effect.
    pub(crate) fn contains_overscroll(&self, styles: &crate::StyleTable) -> crate::Point<bool> {
        use style::values::computed::OverscrollBehavior;
        let contains = |behavior| {
            matches!(
                behavior,
                OverscrollBehavior::Contain | OverscrollBehavior::None
            )
        };
        match styles.primary_styles(self.id) {
            Some(styles) => crate::Point {
                x: contains(styles.get_box().overscroll_behavior_x),
                y: contains(styles.get_box().overscroll_behavior_y),
            },
            None => crate::Point { x: false, y: false },
        }
    }

    /// Does the node generate any boxes? (e.g. `getClientRects()` returns an empty
    /// list for boxless nodes, such as `display: none`, `display: contents`, or
    /// detached elements)
    ///
    /// A node moved into a `display: none` subtree keeps the style it had, so every
    /// flat tree ancestor is checked and not only the nearest styled one.
    pub fn has_boxes(&self, tree: &crate::NodeTree, styles: &crate::StyleTable) -> bool {
        if !self.flags.is_in_document() {
            return false;
        }
        // https://drafts.csswg.org/css-scoping-1/#flat-tree — light-DOM nodes not assigned to a slot of a shadow host are not in the flat tree and generate no boxes.
        // https://html.spec.whatwg.org/multipage/rendering.html#replaced-elements — fallback descendants of <canvas> generate no CSS boxes.
        let mut ancestor = self;
        while let Some(dom_parent_id) = ancestor.parent {
            let dom_parent = &tree[dom_parent_id];
            if let Some(elem) = dom_parent.element_data() {
                if elem.shadow_root().is_some() && ancestor.assigned_slot_id(tree).is_none() {
                    return false;
                }
                if elem.name.local == local_name!("canvas") {
                    return false;
                }
            }
            let Some(flat_parent_id) = ancestor.flat_parent(tree) else {
                return false;
            };
            ancestor = &tree[flat_parent_id];
            // https://drafts.csswg.org/css-display-4/#valdef-display-none
            if ancestor
                .display_style(styles)
                .is_some_and(|display| display.is_none())
            {
                return false;
            }
        }
        let mut node = self;
        loop {
            if let Some(display) = node.display_style(styles) {
                return !matches!(
                    display.inside(),
                    style::values::specified::box_::DisplayInside::None
                        | style::values::specified::box_::DisplayInside::Contents
                );
            }
            let Some(parent) = node.flat_parent(tree) else {
                return false;
            };
            node = &tree[parent];
        }
    }
}

/// It might be wrong to expose this since what does *equality* mean outside the dom?
impl PartialEq for Node {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for Node {}

impl std::fmt::Debug for Node {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NodeData")
            .field("parent", &self.parent)
            .field("id", &self.id)
            .field("is_inline_root", &self.flags.is_inline_root())
            .field("first_child", &self.first_child)
            .field("last_child", &self.last_child)
            .field("prev_sibling", &self.prev_sibling)
            .field("next_sibling", &self.next_sibling)
            .field("node", &self.data)
            .finish()
    }
}

/// Whether a box with `style` is out of flow: Taffy positions it from its containing
/// block's hoisted child list rather than from its parent (`display: none` boxes generate
/// no box and are never hoisted).
pub(crate) fn style_is_out_of_flow(style: &ComputedValues) -> bool {
    let box_style = style.get_box();
    matches!(box_style.position, Position::Absolute | Position::Fixed)
        && !box_style.display.is_none()
}

#[cfg(test)]
mod test {
    use style_dom::ElementState;

    use crate::{Attribute, BaseDocument, DocumentConfig, ElementData, NodeData, qual_name};

    #[test]
    fn create_node_with_disabled_attr() {
        let mut document = BaseDocument::new(DocumentConfig::default());
        let node = document.create_node(NodeData::Element(Box::new(ElementData::new(
            qual_name!("button", html),
            vec![Attribute {
                name: qual_name!("disabled"),
                value: "".into(),
            }],
        ))));
        let node = document.get_node(node).unwrap();

        assert!(
            node.element_state().contains(ElementState::DISABLED),
            "form node is disabled"
        );
        assert!(
            !node.element_state().contains(ElementState::ENABLED),
            "form node is not enabled"
        );
    }

    #[test]
    fn ignore_disabled_attr_content() {
        let mut document = BaseDocument::new(DocumentConfig::default());
        let node = document.create_node(NodeData::Element(Box::new(ElementData::new(
            qual_name!("button", html),
            vec![Attribute {
                name: qual_name!("disabled"),
                value: "false".into(),
            }],
        ))));
        let node = document.get_node(node).unwrap();

        assert!(
            node.element_state().contains(ElementState::DISABLED),
            "form node is disabled"
        );
        assert!(
            !node.element_state().contains(ElementState::ENABLED),
            "form node is not enabled"
        );
    }

    #[test]
    fn create_node_with_ignored_disable() {
        let mut document = BaseDocument::new(DocumentConfig::default());
        let node = document.create_node(NodeData::Element(Box::new(ElementData::new(
            qual_name!("a"),
            vec![Attribute {
                name: qual_name!("disabled"),
                value: "".into(),
            }],
        ))));
        let node = document.get_node(node).unwrap();

        assert!(
            !node.element_state().contains(ElementState::DISABLED),
            "Non form node cannot be disabled"
        );
        assert!(
            !node.element_state().contains(ElementState::ENABLED),
            "Non form node cannot be enabled"
        );
    }

    #[test]
    fn create_empty_enabled_node() {
        let mut document = BaseDocument::new(DocumentConfig::default());
        let node = document.create_node(NodeData::Element(Box::new(ElementData::new(
            qual_name!("button", html),
            vec![],
        ))));
        let node = document.get_node(node).unwrap();

        assert!(
            node.element_state().contains(ElementState::ENABLED),
            "Button should be enabled by default"
        );
    }
}
