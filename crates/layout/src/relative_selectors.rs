use dom::NodeId;
use selectors::attr::CaseSensitivity;
use selectors::matching::{ElementSelectorFlags, QuirksMode};
use selectors::{Element, OpaqueElement};
use servo_style::dom::TElement;
use servo_style::invalidation::element::element_wrapper::{
    ElementSnapshot, ElementWrapper, Snapshots,
};
use servo_style::invalidation::element::invalidation_map::{Dependency, TSStateForInvalidation};
use servo_style::invalidation::element::invalidator::{InvalidationResult, SiblingTraversalMap};
use servo_style::invalidation::element::relative_selector::{
    DomMutationOperation, RelativeSelectorDependencyCollector, RelativeSelectorInvalidator,
};
use servo_style::invalidation::element::restyle_hints::RestyleHint;
use servo_style::selector_parser::SnapshotMap;
use servo_style::stylist::{CascadeData, Stylist};
use servo_style::thread_state::{self, ThreadState};
use servo_style::values::AtomIdent;
use style::{StyleNode, StyleView};
use style_dom::ElementState;

use crate::document::DocMut;

type Collector<'a, 'b> = RelativeSelectorDependencyCollector<'a, 'b, StyleNode<'a>>;

fn restyle_siblings_for_nth_of(element: StyleNode<'_>) {
    let Some(parent) = element.parent_element() else {
        return;
    };
    if !parent.has_selector_flags(ElementSelectorFlags::HAS_SLOW_SELECTOR_NTH_OF) {
        return;
    }
    let restyle = |sibling: StyleNode<'_>| {
        if let Some(mut data) = sibling.mutate_data() {
            data.hint.insert(RestyleHint::restyle_subtree());
        }
    };
    if parent.has_selector_flags(ElementSelectorFlags::HAS_SLOW_SELECTOR) {
        std::iter::successors(
            element.prev_sibling_element(),
            Element::prev_sibling_element,
        )
        .for_each(restyle);
    }
    if parent.has_selector_flags(ElementSelectorFlags::HAS_SLOW_SELECTOR_LATER_SIBLINGS) {
        std::iter::successors(
            element.next_sibling_element(),
            Element::next_sibling_element,
        )
        .for_each(restyle);
    }
}

fn anchor_invalidated(anchor: StyleNode<'_>, result: &InvalidationResult) {
    let siblings = result.has_invalidated_siblings_or_sibling_descendants();
    let descendants = result.has_invalidated_descendants();
    if !siblings && !descendants && !result.has_invalidated_self() {
        return;
    }
    if let Some(styles) = anchor.styles() {
        styles.mark_ancestors_dirty(anchor.tree(), anchor.node().id);
        if descendants {
            styles.set_dirty_descendants(anchor.node().id);
        }
    }
    if !siblings && !descendants {
        restyle_siblings_for_nth_of(anchor);
    }
}

fn invalidator<'a, 'b>(
    element: StyleNode<'a>,
    stylist: &Stylist,
    snapshots: Option<&'a Snapshots<'b>>,
    sibling_traversal_map: SiblingTraversalMap<StyleNode<'a>>,
) -> RelativeSelectorInvalidator<'a, 'b, StyleNode<'a>> {
    RelativeSelectorInvalidator {
        element,
        quirks_mode: stylist.quirks_mode(),
        snapshots,
        invalidated: anchor_invalidated,
        sibling_traversal_map,
    }
}

fn inherited_search_direction(element: StyleNode<'_>) -> ElementSelectorFlags {
    let parent = element
        .traversal_parent()
        .map_or(ElementSelectorFlags::empty(), |parent| {
            parent.relative_selector_search_direction()
                & ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_ANCESTOR
        });
    let sibling = element
        .prev_sibling_element()
        .map_or(ElementSelectorFlags::empty(), |sibling| {
            sibling.relative_selector_search_direction()
        });
    parent | sibling
}

fn invalidate_adjacent_siblings<'a>(
    element: StyleNode<'a>,
    previous: StyleNode<'a>,
    next: StyleNode<'a>,
    stylist: &'a Stylist,
) {
    debug_assert_eq!(element.prev_sibling_element(), Some(previous));
    invalidator(
        previous,
        stylist,
        None,
        SiblingTraversalMap::new(previous, previous.prev_sibling_element(), Some(next)),
    )
    .invalidate_relative_selectors_for_dom_mutation(
        false,
        stylist,
        ElementSelectorFlags::empty(),
        DomMutationOperation::SideEffectPrevSibling,
    );
    invalidator(
        next,
        stylist,
        None,
        SiblingTraversalMap::new(next, Some(previous), next.next_sibling_element()),
    )
    .invalidate_relative_selectors_for_dom_mutation(
        false,
        stylist,
        ElementSelectorFlags::empty(),
        DomMutationOperation::SideEffectNextSibling,
    );
}

fn collect<'a, 'b>(
    collector: &mut Collector<'a, 'b>,
    dependencies: impl IntoIterator<Item = &'a Dependency>,
    element: StyleNode<'a>,
    scope: Option<OpaqueElement>,
) {
    for dependency in dependencies {
        collector.add_dependency(dependency, element, scope);
    }
}

fn collect_changes<'a>(
    element: StyleNode<'a>,
    scope: Option<OpaqueElement>,
    data: &'a CascadeData,
    quirks_mode: QuirksMode,
    snapshots: &SnapshotMap,
    collector: &mut Collector<'a, '_>,
) {
    let Some(snapshot) = snapshots.get(&element) else {
        return;
    };
    let map = data.relative_selector_invalidation_map();
    if snapshot.id_changed() {
        for id in [element.id(), snapshot.id_attr()].into_iter().flatten() {
            let dependencies = map.id_to_selector.get(id, quirks_mode);
            collect(
                collector,
                dependencies.into_iter().flatten(),
                element,
                scope,
            );
        }
    }
    if snapshot.class_changed() {
        let mut collect_class = |class: &AtomIdent| {
            let dependencies = map.class_to_selector.get(class, quirks_mode);
            collect(
                collector,
                dependencies.into_iter().flatten(),
                element,
                scope,
            );
        };
        snapshot.each_class(|class| {
            if !element.has_class(class, CaseSensitivity::CaseSensitive) {
                collect_class(class);
            }
        });
        element.each_class(|class| {
            if !snapshot.has_class(class, CaseSensitivity::CaseSensitive) {
                collect_class(class);
            }
        });
    }
    snapshot.each_attr_changed(|name| {
        let dependencies = map.other_attribute_affecting_selectors.get(name);
        collect(
            collector,
            dependencies.into_iter().flatten(),
            element,
            scope,
        );
    });
    let states = ElementWrapper::new(element, &Snapshots::new(snapshots)).state_changes();
    map.state_affecting_selectors.lookup_with_additional(
        element,
        quirks_mode,
        None,
        &[],
        states,
        |dependency| {
            if dependency.state.intersects(states) {
                collector.add_dependency(&dependency.dep, element, scope);
            }
            true
        },
    );
}

// https://drafts.csswg.org/selectors/#relational
impl DocMut<'_> {
    pub(crate) fn on_relative_selector_search_path(&self, node_id: NodeId) -> bool {
        self.doc
            .styles
            .selector_flags(node_id)
            .is_some_and(|flags| {
                flags.get().intersects(
                    ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_ANCESTOR_SIBLING,
                )
            })
    }

    fn invalidate_relative_selectors(
        &self,
        node_id: NodeId,
        run: impl for<'view> FnOnce(StyleNode<'view>, &'view Stylist, &'view SnapshotMap),
    ) {
        if !self.nodes[node_id].is_element() {
            return;
        }
        thread_state::enter(ThreadState::LAYOUT);
        StyleView::enter(
            self.nodes,
            Some(&self.doc.styles),
            &self.doc.guard,
            self.doc.quirks_mode(),
            |view| run(view.node(node_id), &self.doc.stylist, &self.doc.snapshots),
        );
        thread_state::exit(ThreadState::LAYOUT);
    }

    pub(crate) fn invalidate_relative_selectors_for_change(&self, node_id: NodeId) {
        let has_snapshot = self
            .doc
            .styles
            .get(node_id)
            .is_some_and(|slot| slot.has_snapshot);
        if !has_snapshot || !self.nodes[node_id].flags.is_in_document() {
            return;
        }
        self.invalidate_relative_selectors(node_id, |element, stylist, snapshots| {
            invalidator(
                element,
                stylist,
                Some(&Snapshots::new(snapshots)),
                SiblingTraversalMap::default(),
            )
            .invalidate_relative_selectors_for_this(
                stylist,
                |&element, scope, data, quirks_mode, collector| {
                    collect_changes(element, scope, data, quirks_mode, snapshots, collector);
                },
            );
        });
    }

    pub(crate) fn invalidate_relative_selectors_for_custom_state(
        &self,
        node_id: NodeId,
        state: &AtomIdent,
    ) {
        self.invalidate_relative_selectors(node_id, |element, stylist, _| {
            invalidator(element, stylist, None, SiblingTraversalMap::default())
                .invalidate_relative_selectors_for_this(
                    stylist,
                    |&element, scope, data, _, collector| {
                        let dependencies = data
                            .relative_selector_invalidation_map()
                            .custom_state_affecting_selectors
                            .get(state);
                        collect(
                            collector,
                            dependencies.into_iter().flatten(),
                            element,
                            scope,
                        );
                    },
                );
        });
    }

    pub(crate) fn invalidate_relative_selectors_for_position(
        &self,
        node_id: NodeId,
        state: TSStateForInvalidation,
    ) {
        self.invalidate_relative_selectors(node_id, |element, stylist, _| {
            invalidator(element, stylist, None, SiblingTraversalMap::default())
                .invalidate_relative_selectors_for_this(
                    stylist,
                    |&element, scope, data, quirks_mode, collector| {
                        data.relative_invalidation_map_attributes()
                            .ts_state_to_selector
                            .lookup_with_additional(
                                element,
                                quirks_mode,
                                None,
                                &[],
                                ElementState::empty(),
                                |dependency| {
                                    if dependency.state.intersects(state) {
                                        collector.add_dependency(&dependency.dep, element, scope);
                                    }
                                    true
                                },
                            );
                    },
                );
        });
    }

    pub(crate) fn invalidate_relative_selectors_for_insertion(&mut self, node_id: NodeId) {
        let mut inherited = ElementSelectorFlags::empty();
        self.invalidate_relative_selectors(node_id, |element, _, _| {
            inherited = inherited_search_direction(element);
        });
        if inherited.is_empty() {
            return;
        }
        let layout = &self.doc.layout;
        self.doc
            .styles
            .ensure_slots_for_tree(self.nodes, node_id, |id| layout.anonymous_blocks(id));
        self.invalidate_relative_selectors(node_id, |element, stylist, _| {
            let next = element.next_sibling_element();
            if let Some(previous) = element.prev_sibling_element()
                && let Some(next) = next
                && !previous.relative_selector_search_direction().is_empty()
            {
                element.apply_selector_flags(
                    ElementSelectorFlags::RELATIVE_SELECTOR_SEARCH_DIRECTION_SIBLING,
                );
                invalidate_adjacent_siblings(element, previous, next, stylist);
            }
            invalidator(element, stylist, None, SiblingTraversalMap::default())
                .invalidate_relative_selectors_for_dom_mutation(
                    true,
                    stylist,
                    inherited,
                    if next.is_some() {
                        DomMutationOperation::Insert
                    } else {
                        DomMutationOperation::Append
                    },
                );
        });
    }

    pub(crate) fn invalidate_relative_selectors_for_removal(&self, node_id: NodeId) {
        if !self.on_relative_selector_search_path(node_id) {
            return;
        }
        self.invalidate_relative_selectors(node_id, |element, stylist, _| {
            let inherited = inherited_search_direction(element);
            if inherited.is_empty() {
                return;
            }
            if let Some(next) = element.next_sibling_element() {
                next.apply_selector_flags(element.relative_selector_search_direction());
                if let Some(previous) = element.prev_sibling_element() {
                    invalidate_adjacent_siblings(element, previous, next, stylist);
                }
            }
            invalidator(element, stylist, None, SiblingTraversalMap::default())
                .invalidate_relative_selectors_for_dom_mutation(
                    true,
                    stylist,
                    inherited,
                    DomMutationOperation::Remove,
                );
        });
    }
}
