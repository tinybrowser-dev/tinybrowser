use std::fmt::Write;

use bitflags::bitflags;
use markup5ever::{LocalName, local_name};
use stylo_dom::ElementState;
use thin_vec::ThinVec;

use crate::node::{
    Attribute, CustomElementRegistry, DocumentData, ElementData, SpecialElementData,
};
use crate::node_id::NodeId;
use crate::tree::OpaqueNodeId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DisplayOuter {
    Block,
    Inline,
    None,
}

bitflags! {
    #[derive(Clone, Copy, PartialEq)]
    pub struct NodeFlags: u32 {
        const IS_INLINE_ROOT = 0b0000_0001;
        const IS_TABLE_ROOT = 0b0000_0010;
        const IS_IN_DOCUMENT = 0b0000_0100;
        const IS_INLINE_WITH_ONLY_BLOCK_CHILDREN = 0b0000_1000;
    }
}

impl NodeFlags {
    #[inline]
    #[must_use]
    pub fn is_inline_root(&self) -> bool {
        self.contains(Self::IS_INLINE_ROOT)
    }

    #[inline]
    #[must_use]
    pub fn is_table_root(&self) -> bool {
        self.contains(Self::IS_TABLE_ROOT)
    }

    #[inline]
    #[must_use]
    pub fn is_in_document(&self) -> bool {
        self.contains(Self::IS_IN_DOCUMENT)
    }

    #[inline]
    pub fn reset_construction_flags(&mut self) {
        self.remove(Self::IS_INLINE_ROOT);
        self.remove(Self::IS_TABLE_ROOT);
        self.remove(Self::IS_INLINE_WITH_ONLY_BLOCK_CHILDREN);
    }
}

pub struct Node {
    pub id: NodeId,
    #[cfg(target_pointer_width = "32")]
    pub stylo_token: u32,
    pub parent: Option<NodeId>,
    pub first_child: Option<NodeId>,
    pub last_child: Option<NodeId>,
    pub prev_sibling: Option<NodeId>,
    pub next_sibling: Option<NodeId>,

    pub flags: NodeFlags,
    pub(crate) owner_document: u32,
    pub(crate) document_index: u32,

    pub data: NodeData,
}

// https://drafts.csswg.org/css-writing-modes-4/#block-flow
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VerticalLines {
    FromLeft,
    FromRight,
}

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
    #[must_use]
    pub fn new(id: NodeId, data: NodeData) -> Self {
        Self::new_in(id, 0, data)
    }

    #[must_use]
    pub fn new_in(id: NodeId, owner_document: u32, data: NodeData) -> Self {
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
            owner_document,
            document_index: 0,
            data,
        }
    }

    #[inline]
    #[must_use]
    pub fn has_children(&self) -> bool {
        match &self.data {
            NodeData::AnonymousBlock(anon) => !anon.children.is_empty(),
            _ => self.first_child.is_some(),
        }
    }

    #[inline]
    #[must_use]
    pub fn first_child_id(&self) -> Option<NodeId> {
        match &self.data {
            NodeData::AnonymousBlock(anon) => anon.children.first().copied(),
            _ => self.first_child,
        }
    }

    #[inline]
    #[must_use]
    pub fn last_child_id(&self) -> Option<NodeId> {
        match &self.data {
            NodeData::AnonymousBlock(anon) => anon.children.last().copied(),
            _ => self.last_child,
        }
    }

    #[inline]
    #[must_use]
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
    #[must_use]
    pub fn child_count(&self, tree: &crate::NodeTree) -> usize {
        match &self.data {
            NodeData::AnonymousBlock(anon) => anon.children.len(),
            _ => self.children_iter(tree).count(),
        }
    }

    #[inline]
    #[must_use]
    pub fn child_at(&self, tree: &crate::NodeTree, index: usize) -> Option<NodeId> {
        match &self.data {
            NodeData::AnonymousBlock(anon) => anon.children.get(index).copied(),
            _ => self.children_iter(tree).nth(index),
        }
    }

    #[inline]
    pub fn anon_children_mut(&mut self) -> &mut ThinVec<NodeId> {
        match &mut self.data {
            NodeData::AnonymousBlock(anon) => &mut anon.children,
            _ => panic!("anon_children_mut() called on non-anonymous node"),
        }
    }

    #[must_use]
    pub fn is_inline_with_only_block_children(&self) -> bool {
        self.flags
            .contains(NodeFlags::IS_INLINE_WITH_ONLY_BLOCK_CHILDREN)
    }

    #[must_use]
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

    #[must_use]
    pub fn is_focussable(&self) -> bool {
        self.data
            .downcast_element()
            .is_some_and(|el| el.is_focussable)
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#the-slot-element
    #[must_use]
    pub fn is_html_slot(&self) -> bool {
        self.element_data().is_some_and(|el| {
            el.name.local == local_name!("slot") && el.name.ns == markup5ever::ns!(html)
        })
    }

    fn first_slot(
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
        tree: &crate::NodeTree,
        shadow_root_id: NodeId,
        desired: &str,
    ) -> Option<NodeId> {
        Self::first_slot(tree, shadow_root_id, |slot| {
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

    fn is_user_agent_shadow_root(&self) -> bool {
        matches!(&self.data, NodeData::ShadowRoot { init, .. } if init.user_agent)
    }

    #[must_use]
    pub fn is_in_user_agent_shadow(&self, tree: &crate::NodeTree) -> bool {
        let mut parent = self.parent;
        while let Some(id) = parent {
            let node = &tree[id];
            if node.is_user_agent_shadow_root() {
                return true;
            }
            parent = node.parent;
        }
        false
    }

    // https://dom.spec.whatwg.org/#concept-element-shadow-root
    #[must_use]
    pub fn author_shadow_root(&self, tree: &crate::NodeTree) -> Option<NodeId> {
        self.element_data()?
            .shadow_root()
            .filter(|&root| !tree[root].is_user_agent_shadow_root())
    }

    fn is_html(&self, local: &LocalName) -> bool {
        self.element_data()
            .is_some_and(|el| el.name.ns == markup5ever::ns!(html) && el.name.local == *local)
    }

    fn first_summary_child(&self, tree: &crate::NodeTree) -> Option<NodeId> {
        self.children_iter(tree)
            .find(|&child| tree[child].is_html(&local_name!("summary")))
    }

    // https://html.spec.whatwg.org/multipage/interactive-elements.html#summary-for-its-parent-details
    #[must_use]
    pub fn summarized_details(&self, tree: &crate::NodeTree) -> Option<NodeId> {
        if !self.is_html(&local_name!("summary")) {
            return None;
        }
        let parent = &tree[self.parent?];
        if parent.is_html(&local_name!("details")) {
            return (parent.first_summary_child(tree) == Some(self.id)).then_some(parent.id);
        }
        // https://html.spec.whatwg.org/multipage/rendering.html#the-details-and-summary-elements
        let NodeData::ShadowRoot { host, init } = &tree[parent.parent?].data else {
            return None;
        };
        let details = &tree[*host];
        (init.user_agent && details.first_summary_child(tree).is_none()).then_some(details.id)
    }

    // https://dom.spec.whatwg.org/#slotable-name
    fn slottable_name(&self, tree: &crate::NodeTree, shadow_root: &Self) -> Option<&str> {
        match &self.data {
            // https://html.spec.whatwg.org/multipage/rendering.html#the-details-and-summary-elements
            NodeData::Element(_) if shadow_root.is_user_agent_shadow_root() => {
                if self.summarized_details(tree).is_some() {
                    Some(MAIN_SUMMARY_SLOT)
                } else {
                    Some("")
                }
            }
            NodeData::Element(el) => Some(el.attr(local_name!("slot")).unwrap_or("")),
            NodeData::Text(_) => Some(""),
            _ => None,
        }
    }

    // https://dom.spec.whatwg.org/#find-a-slot
    #[must_use]
    pub fn assigned_slot_id(&self, tree: &crate::NodeTree) -> Option<NodeId> {
        let parent_id = self.parent?;
        let sr_id = tree[parent_id].element_data()?.shadow_root()?;
        let desired = self.slottable_name(tree, &tree[sr_id])?;
        if tree[sr_id].has_manual_slot_assignment() {
            return Self::first_slot(tree, sr_id, |slot| {
                slot.manually_assigned_nodes().contains(&self.id)
            });
        }
        Self::first_slot_with_name(tree, sr_id, desired)
    }

    // https://dom.spec.whatwg.org/#find-slottables
    #[must_use]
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
        if Self::first_slot_with_name(tree, sr_id, desired) != Some(self.id) {
            return Vec::new();
        }
        tree[host_id]
            .children_iter(tree)
            .filter(|&child_id| tree[child_id].slottable_name(tree, &tree[sr_id]) == Some(desired))
            .collect()
    }

    // https://drafts.csswg.org/css-scoping-1/#flat-tree
    pub fn flat_children<'a>(&'a self, tree: &'a crate::NodeTree) -> crate::FlatChildren<'a> {
        if let Some(sr_id) = self
            .element_data()
            .and_then(super::element::ElementData::shadow_root)
        {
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
    #[must_use]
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

    #[must_use]
    pub fn is_hovered(&self) -> bool {
        self.element_data()
            .is_some_and(|data| data.element_state.contains(ElementState::HOVER))
    }

    #[must_use]
    pub fn contains_focus(&self) -> bool {
        self.element_data()
            .is_some_and(|data| data.element_state.contains(ElementState::FOCUS_WITHIN))
    }

    #[must_use]
    pub fn is_focussed(&self) -> bool {
        self.element_data()
            .is_some_and(|data| data.element_state.contains(ElementState::FOCUS))
    }

    #[must_use]
    pub fn is_active(&self) -> bool {
        self.element_data()
            .is_some_and(|data| data.element_state.contains(ElementState::ACTIVE))
    }
    #[must_use]
    pub fn parent_node<'a>(&self, tree: &'a crate::NodeTree) -> Option<&'a Node> {
        self.parent.map(|id| &tree[id])
    }

    #[must_use]
    pub fn first_element_child<'a>(&self, tree: &'a crate::NodeTree) -> Option<&'a Node> {
        self.children_iter(tree)
            .map(|id| &tree[id])
            .find(|child| child.is_element())
    }

    // https://dom.spec.whatwg.org/#concept-node-document
    #[inline]
    #[must_use]
    pub fn owner_document(&self) -> u32 {
        self.owner_document
    }

    #[must_use]
    pub fn owner_doc<'a>(&'a self, tree: &'a crate::NodeTree) -> &'a Node {
        // https://dom.spec.whatwg.org/#concept-node-document
        let mut node = self;
        while let Some(parent_id) = node.flat_parent(tree) {
            node = &tree[parent_id];
        }
        node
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

    #[must_use]
    pub fn index_of_child(&self, tree: &crate::NodeTree, child_id: NodeId) -> Option<usize> {
        self.children_iter(tree).position(|id| id == child_id)
    }

    #[must_use]
    pub fn child_index(&self, tree: &crate::NodeTree) -> Option<usize> {
        let parent = self.parent?;
        tree[parent].index_of_child(tree, self.id)
    }

    #[must_use]
    pub fn forward<'a>(&self, tree: &'a crate::NodeTree, n: usize) -> Option<&'a Node> {
        let mut id = self.id;
        for _ in 0..n {
            id = tree[id].next_sibling?;
        }
        Some(&tree[id])
    }

    #[must_use]
    pub fn backward<'a>(&self, tree: &'a crate::NodeTree, n: usize) -> Option<&'a Node> {
        let mut id = self.id;
        for _ in 0..n {
            id = tree[id].prev_sibling?;
        }
        Some(&tree[id])
    }

    #[must_use]
    pub fn is_element(&self) -> bool {
        matches!(self.data, NodeData::Element { .. })
    }

    #[must_use]
    pub fn is_root_element(&self, tree: &crate::NodeTree) -> bool {
        self.is_element()
            && self
                .parent
                .is_some_and(|parent| matches!(tree[parent].data, NodeData::Document(_)))
    }

    #[must_use]
    pub fn is_anonymous(&self) -> bool {
        matches!(self.data, NodeData::AnonymousBlock { .. })
    }

    #[must_use]
    pub fn is_text_node(&self) -> bool {
        matches!(self.data, NodeData::Text { .. })
    }

    #[must_use]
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

    #[must_use]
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

    #[must_use]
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
                        write!(s, " class=\"{class}\"").unwrap();
                    } else {
                        write!(s, " .{class}").unwrap();
                    }
                }
                write!(s, ">")
            }
        }
        .unwrap();
        s
    }

    #[must_use]
    pub fn attrs(&self) -> Option<&[Attribute]> {
        Some(&self.element_data()?.attrs)
    }

    #[must_use]
    #[expect(
        clippy::needless_pass_by_value,
        reason = "callers pass local_name!(...) atoms by value"
    )]
    pub fn attr(&self, name: LocalName) -> Option<&str> {
        let attr = self.attrs()?.iter().find(|id| id.name.local == name)?;
        Some(attr.value.as_lossy_str())
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#cors-settings-attributes
    #[must_use]
    pub fn cors_setting(&self) -> Option<crate::request::CorsSetting> {
        self.element_data()?.cors_setting()
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#referrer-policy-attribute
    #[must_use]
    pub fn referrer_policy(&self) -> Option<crate::request::ReferrerPolicy> {
        self.element_data()?.referrer_policy()
    }

    #[must_use]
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
            NodeData::CDataSection { contents } => {
                out.push_str(contents.as_lossy_str());
            }
            NodeData::Fragment { .. }
            | NodeData::ShadowRoot { .. }
            | NodeData::Element(..)
            | NodeData::AnonymousBlock(..) => {
                for child_id in self.children_iter(tree) {
                    tree[child_id].write_text_content(tree, out);
                }
            }
            _ => {}
        }
    }

    // https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsetparent
    pub fn flat_ancestors<'a>(
        &self,
        tree: &'a crate::NodeTree,
    ) -> impl Iterator<Item = &'a Node> + 'a {
        std::iter::successors(self.flat_parent(tree).map(|id| &tree[id]), move |node| {
            node.flat_parent(tree).map(|id| &tree[id])
        })
    }

    #[must_use]
    pub fn is_html_body(&self) -> bool {
        self.data.is_element_with_tag_name(&local_name!("body"))
    }

    #[must_use]
    pub fn opaque_id(&self) -> OpaqueNodeId {
        #[cfg(target_pointer_width = "64")]
        {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "guarded by #[cfg(target_pointer_width = \"64\")]"
            )]
            OpaqueNodeId(self.id.as_u64() as usize)
        }
        #[cfg(target_pointer_width = "32")]
        {
            OpaqueNodeId(self.stylo_token as usize)
        }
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

#[derive(Debug, Clone)]
pub struct AnonymousBlockData {
    pub element: ElementData,
    pub children: ThinVec<NodeId>,
}

impl AnonymousBlockData {
    #[must_use]
    pub fn new(element: ElementData) -> Self {
        Self {
            element,
            children: ThinVec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub enum NodeData {
    Document(Box<DocumentData>),

    Element(Box<ElementData>),

    AnonymousBlock(Box<AnonymousBlockData>),

    Text(TextNodeData),

    Comment {
        contents: crate::dom_string::DomString,
    },
    Doctype {
        name: String,
        public_id: String,
        system_id: String,
    },

    ProcessingInstruction {
        target: String,
        contents: crate::dom_string::DomString,
        // https://www.w3.org/TR/xml-stylesheet/#dt-parsing
        attributes: Vec<(String, String)>,
    },

    // https://dom.spec.whatwg.org/#interface-cdatasection
    CDataSection {
        contents: crate::dom_string::DomString,
    },

    // https://dom.spec.whatwg.org/#interface-documentfragment
    // https://dom.spec.whatwg.org/#concept-tree-host-including-inclusive-ancestor
    Fragment {
        host: Option<NodeId>,
    },

    // https://dom.spec.whatwg.org/#interface-shadowroot
    ShadowRoot {
        host: NodeId,
        init: ShadowRootInit,
    },
}

// https://html.spec.whatwg.org/multipage/rendering.html#the-details-and-summary-elements
pub const MAIN_SUMMARY_SLOT: &str = "internal-main-summary";

// https://dom.spec.whatwg.org/#interface-shadowroot
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "mirrors the ShadowRootInit WebIDL dictionary booleans"
)]
pub struct ShadowRootInit {
    pub closed: bool,
    pub delegates_focus: bool,
    pub serializable: bool,
    pub clonable: bool,
    pub manual_slot_assignment: bool,
    pub declarative: bool,
    // https://html.spec.whatwg.org/multipage/rendering.html#widgets
    pub user_agent: bool,
    // https://dom.spec.whatwg.org/#shadowroot-custom-element-registry
    pub custom_element_registry: CustomElementRegistry,
}

impl NodeData {
    #[must_use]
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

    #[must_use]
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

    #[must_use]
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
    pub content: crate::dom_string::DomString,
}

impl TextNodeData {
    pub fn new(content: impl Into<crate::dom_string::DomString>) -> Self {
        Self {
            content: content.into(),
        }
    }
}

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
            .field("owner_document", &self.owner_document)
            .field("document_index", &self.document_index)
            .field("node", &self.data)
            .finish()
    }
}
