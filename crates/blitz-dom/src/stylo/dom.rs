//! Stylo's DOM traits, implemented for Blitz's nodes.

use std::cell::Cell;
use std::collections::HashMap;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicPtr, Ordering};

use crate::layout::damage::compute_layout_damage;
use crate::node::Node;
use crate::node::NodeData;
use crate::{NodeTree, StyleSlot, StyleTable};
use blitz_traits::node_id::NodeId;
use markup5ever::{LocalName, LocalNameStaticSet, Namespace, NamespaceStaticSet, local_name, ns};
use selectors::bloom::BLOOM_HASH_MASK;
use selectors::{
    OpaqueElement,
    attr::{AttrSelectorOperation, NamespaceConstraint},
    matching::{ElementSelectorFlags, MatchingContext},
    sink::Push,
};
use style::CaseSensitivityExt;
use style::animation::AnimationSetKey;
use style::applicable_declarations::ApplicableDeclarationBlock;
use style::bloom::each_relevant_element_hash;
use style::data::{ElementDataMut, ElementDataRef};
use style::properties::ComputedValues;
use style::selector_parser::PseudoElement;
use style::selector_parser::RestyleDamage;
use style::stylesheets::scope_rule::ImplicitScopeRoot;
use style::values::AtomString;
use style::{
    context::{QuirksMode, SharedStyleContext},
    dom::{LayoutIterator, NodeInfo, OpaqueNode, TDocument, TElement, TNode, TShadowRoot},
    properties::PropertyDeclarationBlock,
    selector_parser::{NonTSPseudoClass, SelectorImpl},
    servo_arc::{Arc, ArcBorrow},
    shared_lock::{Locked, SharedRwLock},
    values::{AtomIdent, GenericAtomIdent},
};
use style_dom::ElementState;

pub(crate) struct StyleView<'a> {
    pub(crate) tree: &'a NodeTree,
    pub(crate) styles: Option<&'a StyleTable>,
    pub(crate) fallback_hints: Option<&'a HashMap<NodeId, super::PresentationalHints>>,
    pub(crate) guard: &'a SharedRwLock,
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
    pub(crate) fn enter<R>(
        tree: &NodeTree,
        styles: Option<&StyleTable>,
        guard: &SharedRwLock,
        f: impl for<'view> FnOnce(&'view StyleView<'view>) -> R,
    ) -> R {
        Self::enter_with_hints(tree, styles, None, guard, f)
    }

    pub(crate) fn enter_with_hints<R>(
        tree: &NodeTree,
        styles: Option<&StyleTable>,
        fallback_hints: Option<&HashMap<NodeId, super::PresentationalHints>>,
        guard: &SharedRwLock,
        f: impl for<'view> FnOnce(&'view StyleView<'view>) -> R,
    ) -> R {
        let view = StyleView {
            tree,
            styles,
            fallback_hints,
            guard,
        };
        let ptr = (&raw const view).cast::<StyleView<'static>>();
        let previous = CURRENT_STYLE_VIEW.with(|slot| slot.replace(ptr));
        let _reset = LocalStyleViewGuard { previous };
        f(&view)
    }

    pub(crate) fn enter_parallel<R>(
        tree: &NodeTree,
        styles: &StyleTable,
        guard: &SharedRwLock,
        f: impl for<'view> FnOnce(&'view StyleView<'view>) -> R,
    ) -> R {
        let view = StyleView {
            tree,
            styles: Some(styles),
            fallback_hints: None,
            guard,
        };
        let ptr = (&raw const view).cast::<StyleView<'static>>();
        let previous = CURRENT_STYLE_VIEW.with(|slot| slot.replace(ptr));
        let _local_reset = LocalStyleViewGuard { previous };
        PARALLEL_STYLE_VIEW.store(ptr.cast_mut(), Ordering::Release);
        let _parallel_reset = ParallelStyleViewGuard;
        f(&view)
    }

    #[inline]
    pub(crate) fn node(&'a self, id: NodeId) -> StyleNode<'a> {
        StyleNode {
            node: &self.tree[id],
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct StyleNode<'a> {
    node: &'a Node,
}

const _: () = assert!(std::mem::size_of::<StyleNode<'_>>() == std::mem::size_of::<usize>());
const _: () = assert!(std::mem::align_of::<StyleNode<'_>>() == std::mem::align_of::<usize>());

impl<'a> StyleNode<'a> {
    #[inline]
    fn view(&self) -> &'a StyleView<'a> {
        let ptr = CURRENT_STYLE_VIEW.with(Cell::get);
        let ptr = if !ptr.is_null() {
            ptr
        } else {
            PARALLEL_STYLE_VIEW.load(Ordering::Acquire).cast_const()
        };
        debug_assert!(
            !ptr.is_null(),
            "StyleNode accessed outside StyleView::enter"
        );
        // SAFETY: `StyleNode<'a>` is only constructed inside `StyleView::enter`
        // or `StyleView::enter_parallel` with the higher-ranked lifetime `'a`
        // bound to the stack-pinned `StyleView`, whose RAII drop guard keeps
        // the pointer valid for the entire closure (including joined rayon
        // worker threads in `enter_parallel`).
        unsafe { &*ptr.cast::<StyleView<'a>>() }
    }

    #[inline]
    pub(crate) fn node(&self) -> &'a Node {
        self.node
    }

    #[inline]
    pub(crate) fn with(&self, id: NodeId) -> Self {
        Self {
            node: &self.view().tree[id],
        }
    }

    #[inline]
    pub(crate) fn tree(&self) -> &'a NodeTree {
        self.view().tree
    }

    #[inline]
    pub(crate) fn styles(&self) -> Option<&'a StyleTable> {
        self.view().styles
    }

    #[inline]
    pub(crate) fn style_slot(&self) -> Option<&'a StyleSlot> {
        self.styles().and_then(|styles| styles.get(self.node.id))
    }

    #[inline]
    pub(crate) fn fallback_hints(&self) -> Option<&'a HashMap<NodeId, super::PresentationalHints>> {
        self.view().fallback_hints
    }

    #[inline]
    pub(crate) fn guard(&self) -> &'a SharedRwLock {
        self.view().guard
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
        self.tree().quirks_mode()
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

    fn style_data<'b>(&self) -> Option<&'b style::stylist::CascadeData>
    where
        Self: 'b,
    {
        let NodeData::ShadowRoot { author_styles, .. } = &self.node().data else {
            return None;
        };
        Some(&author_styles.0.data)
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
        Node::opaque(self)
    }

    fn debug_id(self) -> usize {
        self.id.as_u64() as usize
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
        let non_null =
            NonNull::new((self.id.as_u64() as usize).wrapping_add(1) as *mut ()).unwrap();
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
        // Attribute-name case sensitivity depends on both the element's
        // namespace and the document's mode: an XHTML document's elements are
        // in the HTML namespace, but their attribute names stay case-sensitive.
        // The mode is stamped on each element so a detached element still
        // knows it
        // (<https://drafts.csswg.org/selectors-4/#attribute-case>).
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
            NonTSPseudoClass::Valid => false,
            NonTSPseudoClass::Invalid => false,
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
            NonTSPseudoClass::Fullscreen => false,
            NonTSPseudoClass::Hover => self.element_state().contains(ElementState::HOVER),
            NonTSPseudoClass::Indeterminate => {
                self.element_state().contains(ElementState::INDETERMINATE)
            }
            // The element's language comes from the nearest `lang`/`xml:lang`
            // ancestor (<https://drafts.csswg.org/selectors-4/#the-lang-pseudo>).
            NonTSPseudoClass::Lang(ref lang) => self.match_element_lang(None, lang),
            NonTSPseudoClass::CustomState(ref state) => self.has_custom_state(&state.0),
            NonTSPseudoClass::Link => self.element_state().contains(ElementState::UNVISITED),
            // The bit is maintained by `ElementData::sync_placeholder_shown`.
            // Stylo shares styles by `ElementState`, so matching has to read
            // the bit rather than recompute from attributes.
            // <https://drafts.csswg.org/selectors/#placeholder-shown-pseudo>
            NonTSPseudoClass::PlaceholderShown => self
                .element_state()
                .contains(ElementState::PLACEHOLDER_SHOWN),
            // The bits are maintained by `ElementData::sync_form_selector_state`
            // <https://html.spec.whatwg.org/multipage/semantics-other.html#selector-read-write>
            NonTSPseudoClass::ReadWrite => self.element_state().contains(ElementState::READWRITE),
            NonTSPseudoClass::ReadOnly => self.element_state().contains(ElementState::READONLY),
            NonTSPseudoClass::MozTableBorderNonzero => false,
            // The document sets the bit on the element its URL fragment names
            // (`BaseDocument::set_url_target`)
            // <https://drafts.csswg.org/selectors-4/#the-target-pseudo>
            NonTSPseudoClass::Target => self.element_state().contains(ElementState::URLTARGET),
            NonTSPseudoClass::Visited => false,
            NonTSPseudoClass::Autofill => false,
            NonTSPseudoClass::Default => false,

            NonTSPseudoClass::InRange => false,
            NonTSPseudoClass::Modal => false,
            NonTSPseudoClass::MozTopmostModal => false,
            NonTSPseudoClass::MozInert => self.element_state().contains(ElementState::INERT),
            NonTSPseudoClass::Open => self.element_state().contains(ElementState::OPEN),
            // The bits are maintained by `ElementData::sync_form_selector_state`
            // <https://html.spec.whatwg.org/multipage/semantics-other.html#selector-required>
            NonTSPseudoClass::Optional => self.element_state().contains(ElementState::OPTIONAL_),
            NonTSPseudoClass::OutOfRange => false,
            NonTSPseudoClass::PopoverOpen => false,
            NonTSPseudoClass::Required => self.element_state().contains(ElementState::REQUIRED),
            NonTSPseudoClass::UserInvalid => false,
            NonTSPseudoClass::UserValid => false,
            NonTSPseudoClass::MozMeterOptimum => false,
            NonTSPseudoClass::MozMeterSubOptimum => false,
            NonTSPseudoClass::MozMeterSubSubOptimum => false,
        }
    }

    fn match_pseudo_element(
        &self,
        pe: &PseudoElement,
        _context: &mut MatchingContext<Self::Impl>,
    ) -> bool {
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
        // Handle flags that apply to the element.
        let self_flags = flags.for_self();
        if !self_flags.is_empty()
            && let Some(slot) = styles.selector_flags(self.node.id)
        {
            slot.insert(self_flags);
        }

        // Handle flags that apply to the parent.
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
            .map(|id_attr| case_sensitivity.eq_atom(id_attr, id))
            .unwrap_or(false)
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
        // `:root` matches the document element only: the top of a detached
        // tree or a shadow tree is not the root of a document
        // (<https://drafts.csswg.org/selectors-4/#the-root-pseudo>).
        self.parent_node()
            .is_some_and(|parent| matches!(parent.data, NodeData::Document(_)))
    }

    fn has_custom_state(&self, name: &<Self::Impl as selectors::SelectorImpl>::Identifier) -> bool {
        self.element_data()
            .and_then(|element| element.custom_element())
            .is_some_and(|custom| custom.states.contains(name))
    }

    fn add_element_unique_hashes(&self, filter: &mut selectors::bloom::BloomFilter) -> bool {
        each_relevant_element_hash(*self, |hash| filter.insert_hash(hash & BLOOM_HASH_MASK));
        true
    }
}

/// The language of `element`, inherited from the nearest ancestor with a
/// `lang` or `xml:lang` attribute. An inherited empty value means the language
/// is unknown
/// (<https://drafts.csswg.org/selectors-4/#the-lang-pseudo>).
fn inherited_lang(element: &StyleNode<'_>) -> Option<style::selector_parser::AttrValue> {
    let mut current = Some(*element);
    while let Some(node) = current {
        if let Some(lang) = node.lang_attr() {
            return Some(lang);
        }
        current = TNode::parent_element(&node);
    }
    None
}

/// Whether `tag` matches the language range `range`: a case-insensitive exact
/// match, a prefix that ends on a subtag boundary, or the `*` wildcard
/// (<https://drafts.csswg.org/selectors-4/#the-lang-pseudo>).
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

    fn traversal_children(&self) -> style::dom::LayoutIterator<Self::TraversalChildrenIterator> {
        let tree = self.tree();
        let children = if let Some(sr_id) = self.element_data().and_then(|el| el.shadow_root()) {
            let unslotted: Vec<_> = self
                .node()
                .children_iter(tree)
                .filter(|&id| tree[id].assigned_slot_id(tree).is_none())
                .collect();
            if unslotted.is_empty() {
                crate::FlatChildren::Iter(tree[sr_id].children_iter(tree))
            } else {
                let mut combined: Vec<NodeId> = tree[sr_id].children_iter(tree).collect();
                combined.extend(unslotted);
                crate::FlatChildren::Owned(combined.into_iter())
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

    // not implemented.....
    fn is_mathml_element(&self) -> bool {
        false
    }

    // need to check the namespace
    fn is_svg_element(&self) -> bool {
        false
    }

    fn style_attribute(&self) -> Option<ArcBorrow<'_, Locked<PropertyDeclarationBlock>>> {
        self.element_data()
            .expect("Not an element")
            .style_attribute
            .as_ref()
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
        F: FnMut(&style::values::AtomIdent),
    {
        if let Some(attr) = self.node().attr(local_name!("part")) {
            for token in attr.split_ascii_whitespace() {
                let atom = style::Atom::from(token);
                callback(AtomIdent::cast(&atom));
            }
        }
    }

    // https://drafts.csswg.org/css-shadow-parts/#exportparts-attr
    fn exports_any_part(&self) -> bool {
        self.node().attr(local_name!("exportparts")).is_some()
    }

    // https://drafts.csswg.org/css-shadow-parts/#exportparts-attr
    fn each_exported_part<F>(&self, name: &style::values::AtomIdent, mut callback: F)
    where
        F: FnMut(&style::values::AtomIdent),
    {
        if let Some(attr) = self.node().attr(local_name!("exportparts")) {
            let target: &str = name.as_ref();
            for (inner, exported) in parse_exportparts(attr) {
                if inner == target {
                    let atom = style::Atom::from(exported);
                    callback(AtomIdent::cast(&atom));
                }
            }
        }
    }

    fn id(&self) -> Option<&style::Atom> {
        self.element_data().and_then(|data| data.id.as_ref())
    }

    fn each_class<F>(&self, mut callback: F)
    where
        F: FnMut(&style::values::AtomIdent),
    {
        if let Some(data) = self.element_data() {
            for class in &data.classes {
                callback(AtomIdent::cast(class));
            }
        }
    }

    fn each_attr_name<F>(&self, mut callback: F)
    where
        F: FnMut(&style::LocalName),
    {
        if let Some(attrs) = self.data.attrs() {
            for attr in attrs.iter() {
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

    unsafe fn set_handled_snapshot(&self) {
        if let Some(slot) = self.style_slot() {
            slot.snapshot_handled.store(true, Ordering::SeqCst);
        }
    }

    // Stylo calls this on elements it is already traversing (or has already
    // reached via invalidation), so the ancestor chain must not be re-marked:
    // ancestors visited earlier in the preorder traversal have had their bits
    // cleared, and re-flagging them leaves stale `dirty_descendants` bits that
    // break the early-out invariant of `StyleTable::mark_ancestors_dirty` (a set
    // bit implies all ancestors are set).
    unsafe fn set_dirty_descendants(&self) {
        if let Some(slot) = self.style_slot() {
            slot.dirty_descendants.store(true, Ordering::Relaxed);
        }
    }

    unsafe fn unset_dirty_descendants(&self) {
        if let Some(slot) = self.style_slot() {
            slot.dirty_descendants.store(false, Ordering::Relaxed);
        }
    }

    fn store_children_to_process(&self, _n: isize) {
        unimplemented!()
    }

    fn did_process_child(&self) -> isize {
        unimplemented!()
    }

    unsafe fn ensure_data(&self) -> ElementDataMut<'_> {
        self.style_slot()
            .expect("StyleSlot missing for element during style traversal")
            .stylo_element_data
            .ensure_init()
    }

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
        context.animations.get_transition_declarations(
            &AnimationSetKey::new_for_non_pseudo(opaque),
            context.current_time_for_animations,
            self.guard(),
        )
    }

    fn shadow_root(&self) -> Option<<Self::ConcreteNode as TNode>::ConcreteShadowRoot> {
        let id = self.node().data.downcast_element()?.shadow_root()?;
        Some(self.with(id))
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

    fn get_attr(&self, attr: &style::LocalName, ns: &style::Namespace) -> Option<String> {
        // TODO: case-insensitive matching for HTML-ns attrs
        self.attrs()?
            .iter()
            .find(|a| a.name.local == attr.0 && a.name.ns == ns.0)
            .map(|a| a.value.as_lossy_str().to_owned())
    }

    fn lang_attr(&self) -> Option<style::selector_parser::AttrValue> {
        // `xml:lang` wins over `lang`, and in HTML the `lang` attribute is in
        // the null namespace
        // (<https://html.spec.whatwg.org/multipage/dom.html#the-lang-and-xml:lang-attributes>).
        let attrs = self.attrs()?;
        attrs
            .iter()
            .find(|attr| attr.name.local == local_name!("lang") && attr.name.ns == ns!(xml))
            .or_else(|| {
                attrs
                    .iter()
                    .find(|attr| attr.name.local == local_name!("lang") && attr.name.ns.is_empty())
            })
            .map(|attr| style::selector_parser::AttrValue::from(attr.value.as_lossy_str()))
    }

    fn match_element_lang(
        &self,
        override_lang: Option<Option<style::selector_parser::AttrValue>>,
        value: &style::selector_parser::Lang,
    ) -> bool {
        // The element's language is its nearest `lang`/`xml:lang` ancestor
        // value; an inherited empty value means the language is unknown and
        // stops the walk
        // (<https://drafts.csswg.org/selectors-4/#the-lang-pseudo>).
        let lang = match override_lang {
            Some(lang) => lang,
            None => inherited_lang(self),
        };
        lang.is_some_and(|lang| language_tag_matches(lang.as_ref(), value))
    }

    fn is_html_document_body_element(&self) -> bool {
        // Check node is a <body> element
        let is_body_element = self.data.is_element_with_tag_name(&local_name!("body"));

        // If it isn't then return early
        if !is_body_element {
            return false;
        }

        // If it is then check if it is a child of the root (<html>) element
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
        _display: &style::values::specified::Display,
    ) -> euclid::default::Size2D<Option<app_units::Au>> {
        // FIXME: Implement container queries. For now this effectively disables them without panicking.
        Default::default()
    }

    fn each_custom_state<F>(&self, callback: F)
    where
        F: FnMut(&AtomIdent),
    {
        if let Some(custom) = self
            .element_data()
            .and_then(|element| element.custom_element())
        {
            custom.states.iter().for_each(callback);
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
        // ALL_DAMAGE
    }

    // fn update_animations(
    //     &self,
    //     before_change_style: Option<Arc<ComputedValues>>,
    //     tasks: style::context::UpdateAnimationsTasks,
    // ) {
    //     todo!()
    // }

    // fn process_post_animation(&self, tasks: style::context::PostAnimationTasks) {
    //     todo!()
    // }

    // fn needs_transitions_update(
    //     &self,
    //     before_change_style: &ComputedValues,
    //     after_change_style: &ComputedValues,
    // ) -> bool {
    //     todo!()
    // }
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

pub(crate) struct Traverser<'a> {
    parent: StyleNode<'a>,
    children: crate::FlatChildren<'a>,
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
        state.write_u64(self.id.as_u64())
    }
}
