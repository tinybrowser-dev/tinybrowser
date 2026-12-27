use dom::NodeId;
use selectors::SelectorList;
use selectors::matching::QuirksMode;
use servo_style::dom_apis::{
    MayUseInvalidation, QueryAll, QueryFirst, element_closest, element_matches, query_selector,
};
use servo_style::selector_parser::{SelectorImpl, SelectorParser};
use servo_style::shared_lock::SharedRwLock;
use smallvec::SmallVec;
use style::DocumentUrlExt;
use style_traits::ParseError;

use crate::stylo_driver::{StyleNode, StyleView};
use crate::{BaseDocument, DocRef, Node, NodeTree};

impl BaseDocument {
    pub(crate) fn add_to_id_map(&mut self, id: &str, node_id: NodeId) {
        if id.is_empty() {
            return;
        }
        let node_ids = self.nodes_to_id.entry(id.to_string()).or_default();
        if !node_ids.contains(&node_id) {
            node_ids.push(node_id);
        }
    }

    pub(crate) fn remove_from_id_map(&mut self, id: &str, node_id: NodeId) {
        if let Some(node_ids) = self.nodes_to_id.get_mut(id) {
            node_ids.retain(|nid| *nid != node_id);
            if node_ids.is_empty() {
                self.nodes_to_id.remove(id);
            }
        }
    }

    pub fn try_parse_selector_list(
        &self,
        input: &str,
    ) -> Result<SelectorList<SelectorImpl>, ParseError> {
        let url_extra_data = self.url.url_extra_data();
        SelectorParser::parse_author_origin_no_namespace(input, &url_extra_data)
    }

    fn may_use_invalidation_for(&self, scope: NodeId) -> MayUseInvalidation {
        if scope == self.root_node_id {
            MayUseInvalidation::Yes
        } else {
            MayUseInvalidation::No
        }
    }
}

impl DocRef<'_> {
    #[must_use]
    pub fn get_element_by_id(self, id: &str) -> Option<NodeId> {
        match self.doc.nodes_to_id.get(id)?.as_slice() {
            [] => None,
            [node_id] => Some(*node_id),
            candidates => self.first_in_tree_order(candidates),
        }
    }

    fn first_in_tree_order(self, candidates: &[NodeId]) -> Option<NodeId> {
        let mut stack = vec![self.doc.root_node_id];
        while let Some(node_id) = stack.pop() {
            if candidates.contains(&node_id) {
                return Some(node_id);
            }
            stack.extend(self.nodes[node_id].children_iter(self.nodes).rev());
        }
        None
    }

    pub fn query_selector(self, selector: &str) -> Result<Option<NodeId>, ParseError> {
        self.query_selector_in(self.doc.root_node_id, selector)
    }

    pub fn query_selector_in(
        self,
        scope: NodeId,
        selector: &str,
    ) -> Result<Option<NodeId>, ParseError> {
        let selector_list = self.doc.try_parse_selector_list(selector)?;
        Ok(self.query_selector_in_raw(scope, &selector_list))
    }

    #[must_use]
    pub fn query_selector_in_raw(
        self,
        scope: NodeId,
        selector_list: &SelectorList<SelectorImpl>,
    ) -> Option<NodeId> {
        StyleView::enter(
            self.nodes,
            None,
            &self.doc.guard,
            self.doc.quirks_mode(),
            |view| {
                let mut result = None;
                query_selector::<StyleNode, QueryFirst>(
                    view.node(scope),
                    selector_list,
                    &mut result,
                    self.doc.may_use_invalidation_for(scope),
                );
                result.map(|node| node.id)
            },
        )
    }

    pub fn query_selector_all(self, selector: &str) -> Result<SmallVec<[NodeId; 32]>, ParseError> {
        self.query_selector_all_in(self.doc.root_node_id, selector)
    }

    pub fn query_selector_all_in(
        self,
        scope: NodeId,
        selector: &str,
    ) -> Result<SmallVec<[NodeId; 32]>, ParseError> {
        let selector_list = self.doc.try_parse_selector_list(selector)?;
        Ok(self.query_selector_all_in_raw(scope, &selector_list))
    }

    #[must_use]
    pub fn query_selector_all_in_raw(
        self,
        scope: NodeId,
        selector_list: &SelectorList<SelectorImpl>,
    ) -> SmallVec<[NodeId; 32]> {
        StyleView::enter(
            self.nodes,
            None,
            &self.doc.guard,
            self.doc.quirks_mode(),
            |view| {
                let mut results = SmallVec::new();
                query_selector::<StyleNode, QueryAll>(
                    view.node(scope),
                    selector_list,
                    &mut results,
                    self.doc.may_use_invalidation_for(scope),
                );
                results.iter().map(|node| node.id).collect()
            },
        )
    }

    pub fn matches_selector(self, node_id: NodeId, selector: &str) -> Result<bool, ParseError> {
        let selector_list = self.doc.try_parse_selector_list(selector)?;
        Ok(self.matches_selector_raw(node_id, &selector_list))
    }

    fn matches_selector_raw(
        self,
        node_id: NodeId,
        selector_list: &SelectorList<SelectorImpl>,
    ) -> bool {
        self.nodes[node_id].matches_selector_raw(
            self.nodes,
            &self.doc.guard,
            self.doc.quirks_mode(),
            selector_list,
        )
    }

    pub fn closest(self, node_id: NodeId, selector: &str) -> Result<Option<NodeId>, ParseError> {
        let selector_list = self.doc.try_parse_selector_list(selector)?;
        Ok(self.closest_raw(node_id, &selector_list))
    }

    fn closest_raw(
        self,
        node_id: NodeId,
        selector_list: &SelectorList<SelectorImpl>,
    ) -> Option<NodeId> {
        self.nodes[node_id].closest_raw(
            self.nodes,
            &self.doc.guard,
            self.doc.quirks_mode(),
            selector_list,
        )
    }
}

pub trait QueryNodeExt {
    fn query_selector_raw(
        &self,
        tree: &NodeTree,
        guard: &SharedRwLock,
        quirks_mode: QuirksMode,
        selector_list: &SelectorList<SelectorImpl>,
    ) -> Option<NodeId>;
    fn query_selector_all_raw(
        &self,
        tree: &NodeTree,
        guard: &SharedRwLock,
        quirks_mode: QuirksMode,
        selector_list: &SelectorList<SelectorImpl>,
    ) -> SmallVec<[NodeId; 32]>;
    fn matches_selector_raw(
        &self,
        tree: &NodeTree,
        guard: &SharedRwLock,
        quirks_mode: QuirksMode,
        selector_list: &SelectorList<SelectorImpl>,
    ) -> bool;
    fn closest_raw(
        &self,
        tree: &NodeTree,
        guard: &SharedRwLock,
        quirks_mode: QuirksMode,
        selector_list: &SelectorList<SelectorImpl>,
    ) -> Option<NodeId>;
}

impl QueryNodeExt for Node {
    fn query_selector_raw(
        &self,
        tree: &NodeTree,
        guard: &SharedRwLock,
        quirks_mode: QuirksMode,
        selector_list: &SelectorList<SelectorImpl>,
    ) -> Option<NodeId> {
        StyleView::enter(tree, None, guard, quirks_mode, |view| {
            let mut result = None;
            query_selector::<StyleNode, QueryFirst>(
                view.node(self.id),
                selector_list,
                &mut result,
                MayUseInvalidation::No,
            );
            result.map(|node| node.id)
        })
    }

    fn query_selector_all_raw(
        &self,
        tree: &NodeTree,
        guard: &SharedRwLock,
        quirks_mode: QuirksMode,
        selector_list: &SelectorList<SelectorImpl>,
    ) -> SmallVec<[NodeId; 32]> {
        StyleView::enter(tree, None, guard, quirks_mode, |view| {
            let mut results = SmallVec::new();
            query_selector::<StyleNode, QueryAll>(
                view.node(self.id),
                selector_list,
                &mut results,
                MayUseInvalidation::No,
            );
            results.iter().map(|node| node.id).collect()
        })
    }

    fn matches_selector_raw(
        &self,
        tree: &NodeTree,
        guard: &SharedRwLock,
        quirks_mode: QuirksMode,
        selector_list: &SelectorList<SelectorImpl>,
    ) -> bool {
        if !self.is_element() {
            return false;
        }

        StyleView::enter(tree, None, guard, quirks_mode, |view| {
            element_matches(&view.node(self.id), selector_list, quirks_mode)
        })
    }

    fn closest_raw(
        &self,
        tree: &NodeTree,
        guard: &SharedRwLock,
        quirks_mode: QuirksMode,
        selector_list: &SelectorList<SelectorImpl>,
    ) -> Option<NodeId> {
        if !self.is_element() {
            return None;
        }

        StyleView::enter(tree, None, guard, quirks_mode, |view| {
            element_closest(view.node(self.id), selector_list, quirks_mode).map(|node| node.id)
        })
    }
}
