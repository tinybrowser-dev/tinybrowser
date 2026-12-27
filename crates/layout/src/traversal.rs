use dom::NodeId;

use crate::{DocMut, DocRef, Node};

#[derive(Clone)]
pub struct TreeTraverser<'a> {
    doc: DocRef<'a>,
    stack: Vec<NodeId>,
}

impl<'a> TreeTraverser<'a> {
    #[must_use]
    pub fn new(doc: DocRef<'a>) -> Self {
        Self::new_with_root(doc, doc.root_node().id)
    }

    #[must_use]
    pub fn new_with_root(doc: DocRef<'a>, root: NodeId) -> Self {
        let mut stack = Vec::with_capacity(32);
        stack.push(root);
        TreeTraverser { doc, stack }
    }
}
impl Iterator for TreeTraverser<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<Self::Item> {
        let id = self.stack.pop()?;
        let node = self.doc.get_node(id)?;
        self.stack.extend(node.children_iter(self.doc.nodes).rev());
        Some(id)
    }
}

#[derive(Clone)]
pub struct AncestorTraverser<'a> {
    doc: DocRef<'a>,
    current: NodeId,
}
impl<'a> AncestorTraverser<'a> {
    #[must_use]
    pub fn new(doc: DocRef<'a>, node_id: NodeId) -> Self {
        AncestorTraverser {
            doc,
            current: node_id,
        }
    }
}
impl Iterator for AncestorTraverser<'_> {
    type Item = NodeId;

    fn next(&mut self) -> Option<Self::Item> {
        let current_node = self.doc.get_node(self.current)?;
        self.current = current_node.parent?;
        Some(self.current)
    }
}

impl DocRef<'_> {
    #[must_use]
    pub fn node_chain(self, node_id: NodeId) -> Vec<NodeId> {
        let mut chain = Vec::with_capacity(16);
        chain.push(node_id);
        chain.extend(
            AncestorTraverser::new(self, node_id).filter(|id| self.nodes[*id].is_element()),
        );
        chain
    }

    pub fn visit<F>(self, mut visit: F)
    where
        F: FnMut(NodeId, &Node),
    {
        TreeTraverser::new(self).for_each(|node_id| visit(node_id, &self.nodes[node_id]));
    }

    #[must_use]
    pub fn non_anon_ancestor_if_anon(self, mut node_id: NodeId) -> NodeId {
        loop {
            let node = &self.nodes[node_id];

            if !node.is_anonymous() {
                return node.id;
            }

            let Some(parent_id) = self.doc.layout.layout_parent(node_id) else {
                panic!("Node does not exist or does not have a non-anonymous parent");
            };

            node_id = parent_id;
        }
    }

    #[must_use]
    pub fn node_element_ancestors(self, node_id: NodeId) -> Vec<NodeId> {
        let mut ancestors = Vec::with_capacity(12);
        let mut maybe_id = Some(node_id);
        while let Some(id) = maybe_id {
            let node = &self.nodes[id];
            if !node.is_element() {
                break;
            }
            ancestors.push(id);
            maybe_id = node.parent;
        }
        ancestors.reverse();
        ancestors
    }

    #[must_use]
    pub fn maybe_node_element_ancestors(self, node_id: Option<NodeId>) -> Vec<NodeId> {
        node_id.map_or_default(|id| self.node_element_ancestors(id))
    }

    // https://drafts.csswg.org/selectors-4/#the-hover-pseudo
    pub(crate) fn flat_tree_element_ancestors(self, node_id: Option<NodeId>) -> Vec<NodeId> {
        let mut ancestors = Vec::with_capacity(12);
        let mut maybe_id = node_id;
        while let Some(id) = maybe_id {
            let node = &self.nodes[id];
            if !node.is_element() {
                break;
            }
            ancestors.push(id);
            maybe_id = node.flat_parent(self.nodes);
        }
        ancestors.reverse();
        ancestors
    }

    pub(crate) fn tree_path(self, node_id: NodeId) -> Vec<usize> {
        let mut path = Vec::with_capacity(16);
        let mut node = &self.nodes[node_id];
        while let Some(parent_id) = node.parent {
            let parent = &self.nodes[parent_id];
            path.push(
                parent
                    .index_of_child(self.nodes, node.id)
                    .unwrap_or(usize::MAX),
            );
            node = parent;
        }
        path.reverse();
        path
    }
}

impl DocMut<'_> {
    #[must_use]
    pub fn non_anon_ancestor_if_anon(&self, node_id: NodeId) -> NodeId {
        self.as_ref().non_anon_ancestor_if_anon(node_id)
    }

    #[must_use]
    pub fn node_element_ancestors(&self, node_id: NodeId) -> Vec<NodeId> {
        self.as_ref().node_element_ancestors(node_id)
    }

    #[must_use]
    pub fn maybe_node_element_ancestors(&self, node_id: Option<NodeId>) -> Vec<NodeId> {
        self.as_ref().maybe_node_element_ancestors(node_id)
    }

    pub(crate) fn flat_tree_element_ancestors(&self, node_id: Option<NodeId>) -> Vec<NodeId> {
        self.as_ref().flat_tree_element_ancestors(node_id)
    }

    pub fn iter_children_mut(
        &mut self,
        node_id: NodeId,
        mut cb: impl FnMut(NodeId, &mut DocMut<'_>),
    ) {
        if self.nodes[node_id].is_anonymous() {
            let children = std::mem::take(self.nodes[node_id].anon_children_mut());
            for child_id in children.iter().copied() {
                cb(child_id, self);
            }
            if let Some(node) = self.nodes.get_mut(node_id)
                && node.is_anonymous()
            {
                *node.anon_children_mut() = children;
            }
        } else {
            let mut child = self.nodes[node_id].first_child;
            while let Some(child_id) = child {
                let next = self.nodes.get(child_id).and_then(|n| n.next_sibling);
                cb(child_id, self);
                child = next;
            }
        }
    }

    pub fn iter_subtree_mut(
        &mut self,
        node_id: NodeId,
        mut cb: impl FnMut(NodeId, &mut DocMut<'_>),
    ) {
        cb(node_id, self);
        iter_subtree_mut_inner(self, node_id, &mut cb);
        #[expect(
            clippy::items_after_statements,
            reason = "local helper item scoped near its CSS calculation"
        )]
        fn iter_subtree_mut_inner(
            doc: &mut DocMut<'_>,
            node_id: NodeId,
            cb: &mut impl FnMut(NodeId, &mut DocMut<'_>),
        ) {
            if doc.nodes[node_id].is_anonymous() {
                let children = std::mem::take(doc.nodes[node_id].anon_children_mut());
                for child_id in children.iter().copied() {
                    cb(child_id, doc);
                    iter_subtree_mut_inner(doc, child_id, cb);
                }
                if let Some(node) = doc.nodes.get_mut(node_id)
                    && node.is_anonymous()
                {
                    *node.anon_children_mut() = children;
                }
            } else {
                let mut child = doc.nodes[node_id].first_child;
                while let Some(child_id) = child {
                    let next = doc.nodes.get(child_id).and_then(|n| n.next_sibling);
                    cb(child_id, doc);
                    iter_subtree_mut_inner(doc, child_id, cb);
                    child = next;
                }
            }
        }
    }

    pub fn iter_children_and_pseudos_mut(
        &mut self,
        node_id: NodeId,
        mut cb: impl FnMut(NodeId, &mut DocMut<'_>),
    ) {
        let before = self.doc.styles.before(node_id);
        self.doc.styles.set_pe_by_index(node_id, 1, None);
        if let Some(before_node_id) = before {
            cb(before_node_id, self);
        }
        self.doc.styles.set_pe_by_index(node_id, 1, before);

        self.iter_children_mut(node_id, &mut cb);

        let after = self.doc.styles.after(node_id);
        self.doc.styles.set_pe_by_index(node_id, 0, None);
        if let Some(after_node_id) = after {
            cb(after_node_id, self);
        }
        self.doc.styles.set_pe_by_index(node_id, 0, after);
    }
}
