use std::cell::Cell;
use std::collections::HashMap;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicPtr, Ordering};

use crate::damage::compute_layout_damage;
use crate::styled_node::StyledNodeExt;
use crate::{StyleSlot, StyleTable};
use dom::{FlatChildren, Node, NodeData, NodeId, NodeTree, UserAgentPart};
use markup5ever::{LocalName, LocalNameStaticSet, Namespace, NamespaceStaticSet, local_name, ns};
use selectors::bloom::BLOOM_HASH_MASK;
use selectors::{
    OpaqueElement,
    attr::{AttrSelectorOperation, NamespaceConstraint},
    matching::{ElementSelectorFlags, MatchingContext},
    sink::Push,
};
use servo_style::CaseSensitivityExt;
use servo_style::animation::AnimationSetKey;
use servo_style::applicable_declarations::ApplicableDeclarationBlock;
use servo_style::bloom::each_relevant_element_hash;
use servo_style::data::{ElementDataMut, ElementDataRef};
use servo_style::properties::ComputedValues;
use servo_style::selector_parser::PseudoElement;
use servo_style::selector_parser::RestyleDamage;
use servo_style::stylesheets::scope_rule::ImplicitScopeRoot;
use servo_style::values::AtomString;
use servo_style::{
    context::{QuirksMode, SharedStyleContext},
    dom::{LayoutIterator, NodeInfo, OpaqueNode, TDocument, TElement, TNode, TShadowRoot},
    properties::{Importance, PropertyDeclarationBlock},
    selector_parser::{NonTSPseudoClass, SelectorImpl},
    servo_arc::{Arc, ArcBorrow},
    shared_lock::{Locked, SharedRwLock},
    values::{AtomIdent, GenericAtomIdent},
};
use style_dom::ElementState;

pub struct StyleView<'a> {
    pub tree: &'a NodeTree,
    pub styles: Option<&'a StyleTable>,
    pub fallback_hints: Option<&'a HashMap<NodeId, super::PresentationalHints>>,
    pub guard: &'a SharedRwLock,
    pub quirks_mode: QuirksMode,
}

thread_local! {
    static CURRENT_STYLE_VIEW: Cell<*const StyleView<'static>> = const { Cell::new(std::ptr::null()) };
}

static PARALLEL_STYLE_VIEW: AtomicPtr<StyleView<'static>> = AtomicPtr::new(std::ptr::null_mut());

struct LocalStyleViewGuard {
    previous: *const StyleView<'static>,
}

impl Drop for LocalStyleViewGuard {
    fn drop(&mut self) {
        CURRENT_STYLE_VIEW.with(|slot| slot.set(self.previous));
    }
}

struct ParallelStyleViewGuard;

impl Drop for ParallelStyleViewGuard {
    fn drop(&mut self) {
        PARALLEL_STYLE_VIEW.store(std::ptr::null_mut(), Ordering::Release);
    }
}

impl<'a> StyleView<'a> {
    pub fn enter<R>(
        tree: &NodeTree,
        styles: Option<&StyleTable>,
        guard: &SharedRwLock,
        quirks_mode: QuirksMode,
        f: impl for<'view> FnOnce(&'view StyleView<'view>) -> R,
    ) -> R {
        Self::enter_with_hints(tree, styles, None, guard, quirks_mode, f)
    }

    pub fn enter_with_hints<R>(
        tree: &NodeTree,
        styles: Option<&StyleTable>,
        fallback_hints: Option<&HashMap<NodeId, super::PresentationalHints>>,
        guard: &SharedRwLock,
        quirks_mode: QuirksMode,
        f: impl for<'view> FnOnce(&'view StyleView<'view>) -> R,
    ) -> R {
        let view = StyleView {
            tree,
            styles,
            fallback_hints,
            guard,
            quirks_mode,
        };
        let ptr = (&raw const view).cast::<StyleView<'static>>();
        let previous = CURRENT_STYLE_VIEW.with(|slot| slot.replace(ptr));
        let _reset = LocalStyleViewGuard { previous };
        f(&view)
    }

    pub fn enter_parallel<R>(
        tree: &NodeTree,
        styles: &StyleTable,
        guard: &SharedRwLock,
        quirks_mode: QuirksMode,
        f: impl for<'view> FnOnce(&'view StyleView<'view>) -> R,
    ) -> R {
        let view = StyleView {
            tree,
            styles: Some(styles),
            fallback_hints: None,
            guard,
            quirks_mode,
        };
        let ptr = (&raw const view).cast::<StyleView<'static>>();
        let previous = CURRENT_STYLE_VIEW.with(|slot| slot.replace(ptr));
        let _local_reset = LocalStyleViewGuard { previous };
        PARALLEL_STYLE_VIEW.store(ptr.cast_mut(), Ordering::Release);
        let _parallel_reset = ParallelStyleViewGuard;
        f(&view)
    }

    #[inline]
    #[must_use]
    pub fn node(&'a self, id: NodeId) -> StyleNode<'a> {
        StyleNode {
            node: &self.tree[id],
        }
    }
}

#[derive(Clone, Copy)]
pub struct StyleNode<'a> {
    node: &'a Node,
}

const _: () = assert!(std::mem::size_of::<StyleNode<'_>>() == std::mem::size_of::<usize>());
const _: () = assert!(std::mem::align_of::<StyleNode<'_>>() == std::mem::align_of::<usize>());

impl<'a> StyleNode<'a> {
    #[inline]
    fn view() -> &'a StyleView<'a> {
        let ptr = CURRENT_STYLE_VIEW.with(Cell::get);
        let ptr = if ptr.is_null() {
            PARALLEL_STYLE_VIEW.load(Ordering::Acquire).cast_const()
        } else {
            ptr
        };
        debug_assert!(
            !ptr.is_null(),
            "StyleNode accessed outside StyleView::enter"
        );
        #[expect(
            unsafe_code,
            reason = "StyleView is pinned on the stack for the duration of StyleView::enter"
        )]
        // SAFETY: StyleNode<'a> is only constructed inside StyleView::enter while StyleView<'a> is pinned on the stack.
        unsafe {
            &*ptr.cast::<StyleView<'a>>()
        }
    }

    #[inline]
    #[must_use]
    pub fn node(&self) -> &'a Node {
        self.node
    }

    #[inline]
    #[must_use]
    pub fn with(&self, id: NodeId) -> Self {
        Self {
            node: &Self::view().tree[id],
        }
    }

    #[inline]
    #[must_use]
    pub fn tree(&self) -> &'a NodeTree {
        Self::view().tree
    }

    #[inline]
    #[must_use]
    pub fn styles(&self) -> Option<&'a StyleTable> {
        Self::view().styles
    }

    #[inline]
    #[must_use]
    pub fn style_slot(&self) -> Option<&'a StyleSlot> {
        self.styles().and_then(|styles| styles.get(self.node.id))
    }

    #[inline]
    #[must_use]
    fn script_rule(self) -> Option<&'a super::script_animations::ScriptRule> {
        self.styles()
            .and_then(|styles| styles.script_rule(self.node.id))
    }

    #[inline]
    #[must_use]
    pub fn fallback_hints(&self) -> Option<&'a HashMap<NodeId, super::PresentationalHints>> {
        Self::view().fallback_hints
    }

    #[inline]
    #[must_use]
    pub fn guard(&self) -> &'a SharedRwLock {
        Self::view().guard
    }
}

impl PartialEq for StyleNode<'_> {
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        self.node.id == other.node.id
    }
}

impl Eq for StyleNode<'_> {}

impl std::ops::Deref for StyleNode<'_> {
    type Target = Node;
    #[inline]
    fn deref(&self) -> &Node {
        self.node()
    }
}

impl std::fmt::Debug for StyleNode<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.node().fmt(f)
    }
}

impl<'a> TDocument for StyleNode<'a> {
    type ConcreteNode = StyleNode<'a>;

    fn as_node(&self) -> Self::ConcreteNode {
        *self
    }

    fn is_html_document(&self) -> bool {
        true
    }

    fn quirks_mode(&self) -> QuirksMode {
        Self::view().quirks_mode
    }

    fn shared_lock(&self) -> &SharedRwLock {
        self.guard()
    }
}

impl NodeInfo for StyleNode<'_> {
    fn is_element(&self) -> bool {
        Node::is_element(self)
    }

    fn is_text_node(&self) -> bool {
        Node::is_text_node(self)
    }
}

impl<'a> TShadowRoot for StyleNode<'a> {
    type ConcreteNode = StyleNode<'a>;

    fn as_node(&self) -> Self::ConcreteNode {
        *self
    }

    fn host(&self) -> <Self::ConcreteNode as TNode>::ConcreteElement {
        let NodeData::ShadowRoot { host, .. } = self.node().data else {
            panic!("host() on a node that is not a shadow root");
        };
        self.with(host)
    }

    fn style_data<'b>(&self) -> Option<&'b servo_style::stylist::CascadeData>
    where
        Self: 'b,
    {
        self.styles()
            .and_then(|styles| styles.shadow_styles(self.id))
            .map(|slot| &*slot.author_styles.0.data)
    }
}

impl<'a> TNode for StyleNode<'a> {
    type ConcreteElement = StyleNode<'a>;
    type ConcreteDocument = StyleNode<'a>;
    type ConcreteShadowRoot = StyleNode<'a>;

    fn parent_node(&self) -> Option<Self> {
        self.node().parent.map(|id| self.with(id))
    }

    fn first_child(&self) -> Option<Self> {
        self.node().first_child_id().map(|id| self.with(id))
    }

    fn last_child(&self) -> Option<Self> {
        self.node().last_child_id().map(|id| self.with(id))
    }

    fn prev_sibling(&self) -> Option<Self> {
        self.node().prev_sibling.map(|id| self.with(id))
    }

    fn next_sibling(&self) -> Option<Self> {
        self.node().next_sibling.map(|id| self.with(id))
    }

    fn owner_doc(&self) -> Self::ConcreteDocument {
        self.with(self.node().owner_doc(self.tree()).id)
    }

    fn is_in_document(&self) -> bool {
        true
    }

    fn traversal_parent(&self) -> Option<Self::ConcreteElement> {
        self.node()
            .flat_parent(self.tree())
            .and_then(|id| self.with(id).as_element())
    }

    fn opaque(&self) -> OpaqueNode {
        StyledNodeExt::opaque(self.node)
    }

    fn debug_id(self) -> usize {
        self.node.opaque_id().0
    }

    fn as_element(&self) -> Option<Self::ConcreteElement> {
        match self.data {
            NodeData::Element { .. } => Some(*self),
            _ => None,
        }
    }

    fn as_document(&self) -> Option<Self::ConcreteDocument> {
        match self.data {
            NodeData::Document(_) => Some(*self),
            _ => None,
        }
    }

    fn as_shadow_root(&self) -> Option<Self::ConcreteShadowRoot> {
        match self.data {
            NodeData::ShadowRoot { .. } => Some(*self),
            _ => None,
        }
    }
}

impl selectors::Element for StyleNode<'_> {
    type Impl = SelectorImpl;

    fn opaque(&self) -> selectors::OpaqueElement {
        let non_null = NonNull::new(std::ptr::without_provenance_mut(
            self.node.opaque_id().0.wrapping_add(1),
        ))
        .expect("non-zero opaque id");
        OpaqueElement::from_ptr(non_null)
    }

    fn parent_element(&self) -> Option<Self> {
        self.node().parent.and_then(|id| self.with(id).as_element())
    }

    fn parent_node_is_shadow_root(&self) -> bool {
        self.parent_node()
            .is_some_and(|parent| parent.as_shadow_root().is_some())
    }

    fn containing_shadow_host(&self) -> Option<Self> {
        TElement::containing_shadow(self).map(|root| root.host())
    }

    fn is_pseudo_element(&self) -> bool {
        matches!(self.data, NodeData::AnonymousBlock(_))
            || self.implemented_pseudo_element().is_some()
    }

    // https://drafts.csswg.org/selectors-4/#originating-element
    fn pseudo_element_originating_element(&self) -> Option<Self> {
        if self.implemented_pseudo_element().is_some() {
            return self.containing_shadow_host();
        }
        selectors::Element::parent_element(self)
    }

    fn prev_sibling_element(&self) -> Option<Self> {
        let tree = self.tree();
        let mut sibling = self.node().prev_sibling;
        while let Some(id) = sibling {
            let node = &tree[id];
            if node.is_element() {
                return Some(self.with(id));
            }
            sibling = node.prev_sibling;
        }
        None
    }

    fn next_sibling_element(&self) -> Option<Self> {
        let tree = self.tree();
        let mut sibling = self.node().next_sibling;
        while let Some(id) = sibling {
            let node = &tree[id];
            if node.is_element() {
                return Some(self.with(id));
            }
            sibling = node.next_sibling;
        }
        None
    }

    fn first_element_child(&self) -> Option<Self> {
        self.node()
            .first_element_child(self.tree())
            .map(|n| self.with(n.id))
    }

    fn is_html_element_in_html_document(&self) -> bool {
        // https://drafts.csswg.org/selectors-4/#attribute-case
        self.element_data()
            .is_some_and(|element| element.name.ns == ns!(html) && element.in_html_document)
    }

    fn has_local_name(&self, local_name: &LocalName) -> bool {
        self.data.is_element_with_tag_name(local_name)
    }

    fn has_namespace(&self, ns: &Namespace) -> bool {
        self.element_data().expect("Not an element").name.ns == *ns
    }

    fn is_same_type(&self, other: &Self) -> bool {
        self.local_name() == other.local_name() && self.namespace() == other.namespace()
    }

    fn attr_matches(
        &self,
        ns: &NamespaceConstraint<&GenericAtomIdent<NamespaceStaticSet>>,
        local_name: &GenericAtomIdent<LocalNameStaticSet>,
        operation: &AttrSelectorOperation<&AtomString>,
    ) -> bool {
        let Some(attrs) = self.data.attrs() else {
            return false;
        };
        attrs.iter().any(|attr| {
            attr.name.local == local_name.0
                && match ns {
                    NamespaceConstraint::Any => true,
                    NamespaceConstraint::Specific(ns) => attr.name.ns == ns.0,
                }
                && operation.eval_str(attr.value.as_lossy_str())
        })
    }

    fn match_non_ts_pseudo_class(
        &self,
        pseudo_class: &<Self::Impl as selectors::SelectorImpl>::NonTSPseudoClass,
        _context: &mut MatchingContext<Self::Impl>,
    ) -> bool {
        match *pseudo_class {
            NonTSPseudoClass::Active => self.element_state().contains(ElementState::ACTIVE),
            NonTSPseudoClass::AnyLink => self
                .element_state()
                .intersects(ElementState::VISITED_OR_UNVISITED),
            NonTSPseudoClass::Checked => self.element_state().contains(ElementState::CHECKED),
            NonTSPseudoClass::Valid
            | NonTSPseudoClass::Invalid
            | NonTSPseudoClass::Fullscreen
            | NonTSPseudoClass::MozTableBorderNonzero
            | NonTSPseudoClass::Visited
            | NonTSPseudoClass::Autofill
            | NonTSPseudoClass::Default
            | NonTSPseudoClass::InRange
            | NonTSPseudoClass::Modal
            | NonTSPseudoClass::MozTopmostModal
            | NonTSPseudoClass::OutOfRange
            | NonTSPseudoClass::PopoverOpen
            | NonTSPseudoClass::UserInvalid
            | NonTSPseudoClass::UserValid
            | NonTSPseudoClass::MozMeterOptimum
            | NonTSPseudoClass::MozMeterSubOptimum
            | NonTSPseudoClass::MozMeterSubSubOptimum => false,
            NonTSPseudoClass::Defined => self.element_state().contains(ElementState::DEFINED),
            NonTSPseudoClass::Disabled => self.element_state().contains(ElementState::DISABLED),
            NonTSPseudoClass::Enabled => self.element_state().contains(ElementState::ENABLED),
            NonTSPseudoClass::Focus => self.element_state().contains(ElementState::FOCUS),
            NonTSPseudoClass::FocusWithin => {
                self.element_state().contains(ElementState::FOCUS_WITHIN)
            }
            NonTSPseudoClass::FocusVisible => {
                self.element_state().contains(ElementState::FOCUSRING)
            }
            NonTSPseudoClass::Hover => self.element_state().contains(ElementState::HOVER),
            NonTSPseudoClass::Indeterminate => {
                self.element_state().contains(ElementState::INDETERMINATE)
            }
            // https://drafts.csswg.org/selectors-4/#the-lang-pseudo
            NonTSPseudoClass::Lang(ref lang) => self.match_element_lang(None, lang),
            NonTSPseudoClass::CustomState(ref state) => self.has_custom_state(&state.0),
            NonTSPseudoClass::Link => self.element_state().contains(ElementState::UNVISITED),
            // <https://drafts.csswg.org/selectors/#placeholder-shown-pseudo>
            NonTSPseudoClass::PlaceholderShown => self
                .element_state()
                .contains(ElementState::PLACEHOLDER_SHOWN),
            // <https://html.spec.whatwg.org/multipage/semantics-other.html#selector-read-write>
            NonTSPseudoClass::ReadWrite => self.element_state().contains(ElementState::READWRITE),
            NonTSPseudoClass::ReadOnly => self.element_state().contains(ElementState::READONLY),
            // <https://drafts.csswg.org/selectors-4/#the-target-pseudo>
            NonTSPseudoClass::Target => self.element_state().contains(ElementState::URLTARGET),
            NonTSPseudoClass::MozInert => self.element_state().contains(ElementState::INERT),
            NonTSPseudoClass::Open => self.element_state().contains(ElementState::OPEN),
            // <https://html.spec.whatwg.org/multipage/semantics-other.html#selector-required>
            NonTSPseudoClass::Optional => self.element_state().contains(ElementState::OPTIONAL_),
            NonTSPseudoClass::Required => self.element_state().contains(ElementState::REQUIRED),
        }
    }

    fn match_pseudo_element(
        &self,
        pe: &PseudoElement,
        _context: &mut MatchingContext<Self::Impl>,
    ) -> bool {
        if let Some(part) = self.implemented_pseudo_element() {
            return part == *pe;
        }
        let pseudo = match self.style_slot().and_then(|s| s.stylo_element_data.get()) {
            Some(el) => el
                .styles
                .get_primary()
                .and_then(|s| s.pseudo())
                .or(match &self.data {
                    NodeData::AnonymousBlock(_) => Some(PseudoElement::ServoAnonymousBox),
                    _ => None,
                }),
            None => None,
        };

        pseudo.is_some_and(|psuedo| psuedo == *pe)
    }

    fn apply_selector_flags(&self, flags: ElementSelectorFlags) {
        let Some(styles) = self.styles() else {
            return;
        };
        let self_flags = flags.for_self();
        if !self_flags.is_empty()
            && let Some(slot) = styles.selector_flags(self.node.id)
        {
            slot.insert(self_flags);
        }

        let parent_flags = flags.for_parent();
        if !parent_flags.is_empty()
            && let Some(parent_id) = self.node.parent
            && let Some(slot) = styles.selector_flags(parent_id)
        {
            slot.insert(parent_flags);
        }
    }

    fn is_link(&self) -> bool {
        self.data.is_element_with_tag_name(&local_name!("a"))
    }

    fn is_html_slot_element(&self) -> bool {
        self.node().is_html_slot()
    }

    // https://dom.spec.whatwg.org/#find-a-slot
    fn assigned_slot(&self) -> Option<Self> {
        self.node()
            .assigned_slot_id(self.tree())
            .map(|id| self.with(id))
    }

    fn has_id(
        &self,
        id: &<Self::Impl as selectors::SelectorImpl>::Identifier,
        case_sensitivity: selectors::attr::CaseSensitivity,
    ) -> bool {
        self.element_data()
            .and_then(|data| data.id.as_ref())
            .is_some_and(|id_attr| case_sensitivity.eq_atom(id_attr, id))
    }

    fn has_class(
        &self,
        search_name: &<Self::Impl as selectors::SelectorImpl>::Identifier,
        case_sensitivity: selectors::attr::CaseSensitivity,
    ) -> bool {
        self.element_data().is_some_and(|data| {
            data.classes
                .iter()
                .any(|class| case_sensitivity.eq_atom(class, search_name))
        })
    }

    // https://drafts.csswg.org/css-shadow-parts/#exportparts-attr
    fn imported_part(
        &self,
        name: &<Self::Impl as selectors::SelectorImpl>::Identifier,
    ) -> Option<<Self::Impl as selectors::SelectorImpl>::Identifier> {
        let attr = self.node().attr(local_name!("exportparts"))?;
        let target: &str = name.as_ref();
        parse_exportparts(attr)
            .find(|(_, exported)| *exported == target)
            .map(|(inner, _)| AtomIdent::from(inner))
    }

    fn is_part(&self, name: &<Self::Impl as selectors::SelectorImpl>::Identifier) -> bool {
        let target: &str = name.as_ref();
        self.node()
            .attr(local_name!("part"))
            .is_some_and(|attr| attr.split_ascii_whitespace().any(|token| token == target))
    }

    // https://drafts.csswg.org/selectors-4/#the-empty-pseudo
    fn is_empty(&self) -> bool {
        !self.dom_children().any(|child| match &child.data {
            NodeData::Element(_) | NodeData::AnonymousBlock(_) => true,
            NodeData::Text(text) => !text.content.is_empty(),
            NodeData::CDataSection { contents } => !contents.is_empty(),
            _ => false,
        })
    }

    fn is_root(&self) -> bool {
        // https://drafts.csswg.org/selectors-4/#the-root-pseudo
        self.parent_node()
            .is_some_and(|parent| matches!(parent.data, NodeData::Document(_)))
    }

    fn has_custom_state(&self, name: &<Self::Impl as selectors::SelectorImpl>::Identifier) -> bool {
        self.element_data()
            .and_then(|element| element.custom_element())
            .is_some_and(|custom| custom.states.contains(&name.0))
    }

    fn add_element_unique_hashes(&self, filter: &mut selectors::bloom::BloomFilter) -> bool {
        each_relevant_element_hash(*self, |hash| filter.insert_hash(hash & BLOOM_HASH_MASK));
        true
    }
}

// https://drafts.csswg.org/selectors-4/#the-lang-pseudo
fn inherited_lang(element: StyleNode<'_>) -> Option<servo_style::selector_parser::AttrValue> {
    let mut current = Some(element);
    while let Some(node) = current {
        if let Some(lang) = node.lang_attr() {
            return Some(lang);
        }
        current = TNode::parent_element(&node);
    }
    None
}

// https://drafts.csswg.org/selectors-4/#the-lang-pseudo
fn language_tag_matches(tag: &str, range: &str) -> bool {
    if range == "*" {
        return !tag.is_empty();
    }
    tag.eq_ignore_ascii_case(range)
        || (tag.len() > range.len()
            && tag.is_char_boundary(range.len())
            && tag.as_bytes().get(range.len()) == Some(&b'-')
            && tag[..range.len()].eq_ignore_ascii_case(range))
}

impl<'a> TElement for StyleNode<'a> {
    type ConcreteNode = StyleNode<'a>;

    type TraversalChildrenIterator = Traverser<'a>;

    fn as_node(&self) -> Self::ConcreteNode {
        *self
    }

    fn implicit_scope_for_sheet_in_shadow_root(
        opaque_host: OpaqueElement,
        _sheet_index: usize,
    ) -> Option<ImplicitScopeRoot> {
        Some(ImplicitScopeRoot::InShadowTree(opaque_host))
    }

    fn traversal_children(
        &self,
    ) -> servo_style::dom::LayoutIterator<Self::TraversalChildrenIterator> {
        let tree = self.tree();
        let children =
            if let Some(sr_id) = self.element_data().and_then(dom::ElementData::shadow_root) {
                let unslotted: Vec<_> = self
                    .node()
                    .children_iter(tree)
                    .filter(|&id| tree[id].assigned_slot_id(tree).is_none())
                    .collect();
                if unslotted.is_empty() {
                    FlatChildren::Iter(tree[sr_id].children_iter(tree))
                } else {
                    FlatChildren::Owned(
                        tree[sr_id]
                            .children_iter(tree)
                            .chain(unslotted)
                            .collect::<Vec<_>>()
                            .into_iter(),
                    )
                }
            } else {
                self.node().flat_children(tree)
            };
        LayoutIterator(Traverser {
            parent: *self,
            children,
        })
    }

    fn is_html_element(&self) -> bool {
        self.is_element()
    }

    fn is_mathml_element(&self) -> bool {
        false
    }

    fn is_svg_element(&self) -> bool {
        false
    }

    fn style_attribute(&self) -> Option<ArcBorrow<'_, Locked<PropertyDeclarationBlock>>> {
        self.styles()
            .and_then(|styles| styles.style_attribute(self.id))
            .map(|f| f.borrow_arc())
    }

    fn state(&self) -> ElementState {
        *self.element_state()
    }

    fn has_part_attr(&self) -> bool {
        self.node().attr(local_name!("part")).is_some()
    }

    fn each_part<F>(&self, mut callback: F)
    where
        F: FnMut(&servo_style::values::AtomIdent),
    {
        if let Some(attr) = self.node().attr(local_name!("part")) {
            for token in attr.split_ascii_whitespace() {
                let atom = servo_style::Atom::from(token);
                callback(AtomIdent::cast(&atom));
            }
        }
    }

    // https://drafts.csswg.org/css-shadow-parts/#exportparts-attr
    fn exports_any_part(&self) -> bool {
        self.node().attr(local_name!("exportparts")).is_some()
    }

    // https://drafts.csswg.org/css-shadow-parts/#exportparts-attr
    fn each_exported_part<F>(&self, name: &servo_style::values::AtomIdent, mut callback: F)
    where
        F: FnMut(&servo_style::values::AtomIdent),
    {
        if let Some(attr) = self.node().attr(local_name!("exportparts")) {
            let target: &str = name.as_ref();
            for (inner, exported) in parse_exportparts(attr) {
                if inner == target {
                    let atom = servo_style::Atom::from(exported);
                    callback(AtomIdent::cast(&atom));
                }
            }
        }
    }

    fn id(&self) -> Option<&servo_style::Atom> {
        self.element_data().and_then(|data| data.id.as_ref())
    }

    fn each_class<F>(&self, mut callback: F)
    where
        F: FnMut(&servo_style::values::AtomIdent),
    {
        if let Some(data) = self.element_data() {
            for class in &data.classes {
                callback(AtomIdent::cast(class));
            }
        }
    }

    fn each_attr_name<F>(&self, mut callback: F)
    where
        F: FnMut(&servo_style::LocalName),
    {
        if let Some(attrs) = self.data.attrs() {
            for attr in attrs {
                callback(GenericAtomIdent::cast(&attr.name.local));
            }
        }
    }

    fn has_dirty_descendants(&self) -> bool {
        self.style_slot()
            .is_some_and(|slot| slot.dirty_descendants.load(Ordering::Relaxed))
    }

    fn has_snapshot(&self) -> bool {
        self.style_slot().is_some_and(|slot| slot.has_snapshot)
    }

    fn handled_snapshot(&self) -> bool {
        self.style_slot()
            .is_some_and(|slot| slot.snapshot_handled.load(Ordering::SeqCst))
    }

    #[expect(
        unsafe_code,
        reason = "Stylo TElement trait requires unsafe method signatures"
    )]
    unsafe fn set_handled_snapshot(&self) {
        if let Some(slot) = self.style_slot() {
            slot.snapshot_handled.store(true, Ordering::SeqCst);
        }
    }

    #[expect(
        unsafe_code,
        reason = "Stylo TElement trait requires unsafe method signatures"
    )]
    unsafe fn set_dirty_descendants(&self) {
        if let Some(slot) = self.style_slot() {
            slot.dirty_descendants.store(true, Ordering::Relaxed);
        }
    }

    #[expect(
        unsafe_code,
        reason = "Stylo TElement trait requires unsafe method signatures"
    )]
    unsafe fn unset_dirty_descendants(&self) {
        if let Some(slot) = self.style_slot() {
            slot.dirty_descendants.store(false, Ordering::Relaxed);
        }
    }

    fn store_children_to_process(&self, _n: isize) {
        unreachable!("bottom-up layout traversal is not used")
    }

    fn did_process_child(&self) -> isize {
        unreachable!("bottom-up layout traversal is not used")
    }

    #[expect(
        unsafe_code,
        reason = "Stylo TElement trait requires unsafe method signatures"
    )]
    unsafe fn ensure_data(&self) -> ElementDataMut<'_> {
        self.style_slot()
            .expect("StyleSlot missing for element during style traversal")
            .stylo_element_data
            .ensure_init()
    }

    #[expect(
        unsafe_code,
        reason = "Stylo TElement trait requires unsafe method signatures"
    )]
    unsafe fn clear_data(&self) {
        if let Some(slot) = self.style_slot() {
            slot.stylo_element_data.clear();
        }
    }

    fn has_data(&self) -> bool {
        self.style_slot()
            .is_some_and(|slot| slot.stylo_element_data.has_data())
    }

    fn borrow_data(&self) -> Option<ElementDataRef<'_>> {
        self.style_slot()
            .and_then(|slot| slot.stylo_element_data.get())
    }

    fn mutate_data(&self) -> Option<ElementDataMut<'_>> {
        self.style_slot()
            .and_then(|slot| slot.stylo_element_data.borrow_mut())
    }

    fn skip_item_display_fixup(&self) -> bool {
        false
    }

    fn may_have_animations(&self) -> bool {
        self.style_slot()
            .is_some_and(|slot| slot.may_have_animations.load(Ordering::Relaxed))
    }

    fn set_may_have_animations(&self) {
        if let Some(slot) = self.style_slot() {
            slot.may_have_animations.store(true, Ordering::Relaxed);
        }
    }

    fn has_animations(&self, context: &SharedStyleContext) -> bool {
        if !self.may_have_animations() {
            return false;
        }
        if self.script_rule().is_some() {
            return true;
        }
        let key = AnimationSetKey::new_for_non_pseudo(TNode::opaque(&TElement::as_node(self)));
        context
            .animations
            .has_active_animations_or_transitions(&key)
    }

    fn has_css_animations(
        &self,
        context: &SharedStyleContext,
        pseudo_element: Option<PseudoElement>,
    ) -> bool {
        if !self.may_have_animations() {
            return false;
        }
        let key = AnimationSetKey::new(TNode::opaque(&TElement::as_node(self)), pseudo_element);
        context.animations.has_active_animations(&key)
    }

    fn has_css_transitions(
        &self,
        context: &SharedStyleContext,
        pseudo_element: Option<PseudoElement>,
    ) -> bool {
        if !self.may_have_animations() {
            return false;
        }
        let key = AnimationSetKey::new(TNode::opaque(&TElement::as_node(self)), pseudo_element);
        context.animations.has_active_transitions(&key)
    }

    fn animation_rule(
        &self,
        context: &SharedStyleContext,
    ) -> Option<Arc<Locked<PropertyDeclarationBlock>>> {
        // https://drafts.csswg.org/web-animations-1/#applying-the-composited-result
        if let Some(rule) = self.script_rule() {
            return Some(rule.declarations.clone());
        }
        let opaque = TNode::opaque(&TElement::as_node(self));
        context.animations.get_animation_declarations(
            &AnimationSetKey::new_for_non_pseudo(opaque),
            context.current_time_for_animations,
            self.guard(),
        )
    }

    fn transition_rule(
        &self,
        context: &SharedStyleContext,
    ) -> Option<Arc<Locked<PropertyDeclarationBlock>>> {
        let opaque = TNode::opaque(&TElement::as_node(self));
        let transitions = context.animations.get_transition_declarations(
            &AnimationSetKey::new_for_non_pseudo(opaque),
            context.current_time_for_animations,
            self.guard(),
        )?;
        // https://drafts.csswg.org/web-animations-1/#animation-composite-order — a script animation composes over a transition, although transitions cascade above animations.
        let Some(script) = self.script_rule() else {
            return Some(transitions);
        };
        let mut kept = PropertyDeclarationBlock::new();
        for declaration in transitions.read_with(context.guards.author).declarations() {
            if !script.properties.contains(declaration.id()) {
                kept.push(declaration.clone(), Importance::Normal);
            }
        }
        (!kept.is_empty()).then(|| Arc::new(self.guard().wrap(kept)))
    }

    fn shadow_root(&self) -> Option<<Self::ConcreteNode as TNode>::ConcreteShadowRoot> {
        let id = self.node().data.downcast_element()?.shadow_root()?;
        Some(self.with(id))
    }

    // https://drafts.csswg.org/css-pseudo-4/#element-backed
    fn implemented_pseudo_element(&self) -> Option<PseudoElement> {
        self.element_data()?
            .user_agent_part()
            .map(|part| match part {
                UserAgentPart::FileSelectorButton => PseudoElement::FileSelectorButton,
                UserAgentPart::DetailsContent => PseudoElement::DetailsContent,
            })
    }

    fn containing_shadow(&self) -> Option<<Self::ConcreteNode as TNode>::ConcreteShadowRoot> {
        let mut current = self.parent_node();
        while let Some(node) = current {
            if node.as_shadow_root().is_some() {
                return Some(node);
            }
            current = node.parent_node();
        }
        None
    }

    fn inheritance_parent(&self) -> Option<Self> {
        TElement::traversal_parent(self)
    }

    fn get_attr(
        &self,
        attr: &servo_style::LocalName,
        ns: &servo_style::Namespace,
    ) -> Option<String> {
        self.attrs()?
            .iter()
            .find(|a| a.name.local == attr.0 && a.name.ns == ns.0)
            .map(|a| a.value.as_lossy_str().to_owned())
    }

    fn lang_attr(&self) -> Option<servo_style::selector_parser::AttrValue> {
        // https://html.spec.whatwg.org/multipage/dom.html#the-lang-and-xml:lang-attributes
        let attrs = self.attrs()?;
        attrs
            .iter()
            .find(|attr| attr.name.local == local_name!("lang") && attr.name.ns == ns!(xml))
            .or_else(|| {
                attrs
                    .iter()
                    .find(|attr| attr.name.local == local_name!("lang") && attr.name.ns.is_empty())
            })
            .map(|attr| servo_style::selector_parser::AttrValue::from(attr.value.as_lossy_str()))
    }

    fn match_element_lang(
        &self,
        override_lang: Option<Option<servo_style::selector_parser::AttrValue>>,
        value: &servo_style::selector_parser::Lang,
    ) -> bool {
        // https://drafts.csswg.org/selectors-4/#the-lang-pseudo
        let lang = match override_lang {
            Some(lang) => lang,
            None => inherited_lang(*self),
        };
        lang.is_some_and(|lang| language_tag_matches(lang.as_ref(), value))
    }

    fn is_html_document_body_element(&self) -> bool {
        let is_body_element = self.data.is_element_with_tag_name(&local_name!("body"));

        if !is_body_element {
            return false;
        }

        let tree = self.tree();
        let root_element = self
            .node()
            .owner_doc(tree)
            .first_element_child(tree)
            .unwrap();
        self.node().parent == Some(root_element.id)
    }

    fn synthesize_presentational_hints_for_legacy_attributes<'h, V>(&self, hints: &mut V)
    where
        V: Push<ApplicableDeclarationBlock<'h>>,
        Self: 'h,
    {
        super::presentational_hints::synthesize(
            self.node(),
            self.tree(),
            self.styles(),
            self.fallback_hints(),
            self.guard(),
            hints,
        );
    }

    fn local_name(&self) -> &LocalName {
        &self.element_data().expect("Not an element").name.local
    }

    fn namespace(&self) -> &Namespace {
        &self.element_data().expect("Not an element").name.ns
    }

    fn query_container_size(
        &self,
        _display: &servo_style::values::specified::Display,
    ) -> euclid::default::Size2D<Option<app_units::Au>> {
        euclid::default::Size2D::default()
    }

    fn each_custom_state<F>(&self, mut callback: F)
    where
        F: FnMut(&AtomIdent),
    {
        if let Some(custom) = self
            .element_data()
            .and_then(|element| element.custom_element())
        {
            custom
                .states
                .iter()
                .for_each(|state| callback(AtomIdent::cast(state)));
        }
    }

    fn has_selector_flags(&self, flags: ElementSelectorFlags) -> bool {
        self.style_slot()
            .is_some_and(|slot| slot.selector_flags.get().contains(flags))
    }

    fn relative_selector_search_direction(&self) -> ElementSelectorFlags {
        let Some(slot) = self.style_slot() else {
            return ElementSelectorFlags::empty();
        };
        let flags = slot.selector_flags.get();
        if flags.contains(ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_ANCESTOR_SIBLING)
        {
            ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_ANCESTOR_SIBLING
        } else if flags.contains(ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_ANCESTOR)
        {
            ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_ANCESTOR
        } else if flags.contains(ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_SIBLING) {
            ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_SIBLING
        } else {
            ElementSelectorFlags::empty()
        }
    }

    fn compute_layout_damage(old: &ComputedValues, new: &ComputedValues) -> RestyleDamage {
        compute_layout_damage(old, new)
    }
}

// https://drafts.csswg.org/css-shadow-parts/#parsing-mapping-list
fn parse_exportparts(input: &str) -> impl Iterator<Item = (&str, &str)> {
    input.split(',').filter_map(|raw| {
        let s = raw.trim_start_matches(' ');
        if s.is_empty() {
            return None;
        }
        let split = s
            .char_indices()
            .find(|(_, c)| matches!(c, ' ' | ':'))
            .map_or(s.len(), |(idx, _)| idx);
        let (first, rest) = s.split_at(split);
        if first.is_empty() {
            return None;
        }
        let rest = rest.trim_start_matches(' ');
        if rest.is_empty() {
            return Some((first, first));
        }
        let rest = rest.strip_prefix(':')?.trim_start_matches(' ');
        let split2 = rest
            .char_indices()
            .find(|(_, c)| matches!(c, ' ' | ':'))
            .map_or(rest.len(), |(idx, _)| idx);
        let (second, tail) = rest.split_at(split2);
        if second.is_empty() || !tail.trim_start_matches(' ').is_empty() {
            return None;
        }
        Some((first, second))
    })
}

pub struct Traverser<'a> {
    parent: StyleNode<'a>,
    children: FlatChildren<'a>,
}

impl<'a> Iterator for Traverser<'a> {
    type Item = StyleNode<'a>;

    fn next(&mut self) -> Option<Self::Item> {
        let node_id = self.children.next()?;
        Some(self.parent.with(node_id))
    }
}

impl std::hash::Hash for StyleNode<'_> {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        state.write_u64(self.id.as_u64());
    }
}
