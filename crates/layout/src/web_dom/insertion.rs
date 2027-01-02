// https://dom.spec.whatwg.org/#concept-node-insert
// https://dom.spec.whatwg.org/#concept-node-replace

use crate::NodeData;

use crate::documents::JournalEntry;
use crate::web_dom::TreeError;
use crate::web_dom::tree::{
    NodeId, Sibling, attr, html_namespace, is_child_navigable_container, is_element,
    is_html_element, mathml_namespace, sibling, svg_namespace,
};

pub enum InsertedNode {
    Fragment { elements: usize, has_text: bool },
    Element,
    Text,
    Doctype,
    CharacterData,
    Other,
}

// https://dom.spec.whatwg.org/#concept-node-ensure-pre-insert-validity
#[must_use]
pub fn classify_inserted(doc: crate::documents::WebDocRef<'_>, id: NodeId) -> InsertedNode {
    // https://dom.spec.whatwg.org/#concept-node-insert
    let base = doc.base();
    if doc.is_fragment(id) {
        let Some(fragment) = base.get_node(id) else {
            return InsertedNode::Other;
        };
        let mut elements = 0;
        let mut has_text = false;
        for child in fragment.children_iter(base.tree()) {
            match base.get_node(child).map(|node| &node.data) {
                Some(NodeData::Element(_)) => elements += 1,
                Some(NodeData::Text(_) | NodeData::CDataSection { .. }) => has_text = true,
                Some(_) | None => {}
            }
        }
        return InsertedNode::Fragment { elements, has_text };
    }
    match base.get_node(id).map(|node| &node.data) {
        Some(NodeData::Element(_)) => InsertedNode::Element,
        Some(NodeData::Text(_) | NodeData::CDataSection { .. }) => InsertedNode::Text,
        Some(NodeData::Doctype { .. }) => InsertedNode::Doctype,
        Some(NodeData::Comment { .. } | NodeData::ProcessingInstruction { .. }) => {
            InsertedNode::CharacterData
        }
        _ => InsertedNode::Other,
    }
}

#[must_use]
pub fn is_doctype(doc: crate::documents::WebDocRef<'_>, id: NodeId) -> bool {
    doc.base()
        .get_node(id)
        .is_some_and(|node| matches!(node.data, NodeData::Doctype { .. }))
}

// https://dom.spec.whatwg.org/#concept-node-ensure-pre-insert-validity
#[must_use]
pub fn parent_has_doctype(
    doc: crate::documents::WebDocRef<'_>,
    parent: NodeId,
    excluded: &[NodeId],
) -> bool {
    let base = doc.base();
    base.get_node(parent).is_some_and(|root| {
        root.children_iter(base.tree())
            .any(|child| !excluded.contains(&child) && is_doctype(doc, child))
    })
}

#[must_use]
pub fn sibling_doctype_follows(
    doc: crate::documents::WebDocRef<'_>,
    parent: NodeId,
    child: NodeId,
) -> bool {
    let base = doc.base();
    let Some(node) = base.get_node(child) else {
        return false;
    };
    if node.parent != Some(parent) {
        return false;
    }
    let mut cursor = node.next_sibling;
    while let Some(kid) = cursor {
        if is_doctype(doc, kid) {
            return true;
        }
        cursor = base.get_node(kid).and_then(|n| n.next_sibling);
    }
    false
}

#[must_use]
pub fn sibling_element_precedes(
    doc: crate::documents::WebDocRef<'_>,
    parent: NodeId,
    child: NodeId,
) -> bool {
    let base = doc.base();
    let Some(node) = base.get_node(child) else {
        return false;
    };
    if node.parent != Some(parent) {
        return false;
    }
    let mut cursor = node.prev_sibling;
    while let Some(kid) = cursor {
        if is_element(base, kid) {
            return true;
        }
        cursor = base.get_node(kid).and_then(|n| n.prev_sibling);
    }
    false
}

// https://dom.spec.whatwg.org/#concept-node-ensure-pre-insert-validity
#[must_use]
pub fn parent_has_element(
    doc: crate::documents::WebDocRef<'_>,
    parent: NodeId,
    excluded: &[NodeId],
) -> bool {
    let base = doc.base();
    base.get_node(parent).is_some_and(|root| {
        root.children_iter(base.tree())
            .any(|child| !excluded.contains(&child) && is_element(base, child))
    })
}

#[must_use]
pub fn siblings_around(
    base: crate::DocRef<'_>,
    parent: NodeId,
    child: NodeId,
) -> (Option<NodeId>, Option<NodeId>) {
    let Some(node) = base.get_node(child) else {
        return (None, None);
    };
    if node.parent != Some(parent) {
        return (None, None);
    }
    (node.prev_sibling, node.next_sibling)
}

#[must_use = "destroy these child navigables after releasing the tree borrow"]
pub fn iframe_containers_in_subtrees(
    parsed: crate::documents::ParsedRef<'_>,
    roots: &[NodeId],
) -> Vec<NodeId> {
    let base = parsed.base();
    let mut containers = Vec::new();
    for &root in roots {
        let mut stack = vec![root];
        while let Some(id) = stack.pop() {
            if is_child_navigable_container(base, id) {
                containers.push(id);
            }
            if let Some(node) = base.get_node(id) {
                stack.extend(node.children_iter(base.tree()).rev());
            }
        }
    }
    containers
}

// https://dom.spec.whatwg.org/#concept-node-remove
pub fn unlink_journaled(parsed: &mut crate::documents::ParsedMut<'_>, target: NodeId) {
    let (parent, previous, next) = {
        let base = parsed.base();
        let parent = base.get_node(target).and_then(|node| node.parent);
        let (previous, next) =
            parent.map_or((None, None), |parent| siblings_around(base, parent, target));
        (parent, previous, next)
    };
    let index = if parsed.parsed.document.ranges.borrow().is_empty() {
        None
    } else {
        parent.and_then(|parent| {
            let base = parsed.base();
            base.get_node(parent)
                .and_then(|node| node.index_of_child(base.tree(), target))
                .and_then(|index| u32::try_from(index).ok())
                .map(|index| (parent, index))
        })
    };
    let Some(parent) = parent else {
        return;
    };
    crate::web_dom::forms::select_descendants_leaving(&mut parsed.doc_mut(), target);
    parsed.base_mut().mutate().remove_node(target);
    if let Some((parent, index)) = index {
        let base = crate::DocRef::new(parsed.nodes, &parsed.parsed.document.base);
        let ranges = &mut parsed.parsed.document.ranges.borrow_mut();
        crate::web_dom::range::adjust_for_remove(base, ranges, parent, index, target);
    }
    parsed.doc_mut().record(JournalEntry::ChildList {
        target: parent,
        added: Vec::new(),
        removed: vec![target],
        previous,
        next,
    });
}

// https://dom.spec.whatwg.org/#concept-node-insert
pub fn adjust_children_leaving(
    parsed: &mut crate::documents::ParsedMut<'_>,
    fragment: NodeId,
    children: &[NodeId],
) {
    if children.is_empty() || parsed.parsed.document.ranges.borrow().is_empty() {
        return;
    }
    let base = crate::DocRef::new(parsed.nodes, &parsed.parsed.document.base);
    let ranges = &mut parsed.parsed.document.ranges.borrow_mut();
    for child in children {
        crate::web_dom::range::adjust_for_remove(base, ranges, fragment, 0, *child);
    }
}

pub fn place_journaled(
    parsed: &mut crate::documents::ParsedMut<'_>,
    parent: NodeId,
    child: NodeId,
    reference: Option<NodeId>,
) {
    place_inner(parsed, parent, child, reference);
    // https://dom.spec.whatwg.org/#concept-node-insert
    if reference.is_none() || parsed.parsed.document.ranges.borrow().is_empty() {
        return;
    }
    let base = parsed.base();
    let index = base
        .get_node(parent)
        .and_then(|node| node.index_of_child(base.tree(), child))
        .and_then(|index| u32::try_from(index).ok());
    if let Some(index) = index {
        let ranges = &mut parsed.parsed.document.ranges.borrow_mut();
        crate::web_dom::range::adjust_for_insert(ranges, parent, index, 1);
    }
}

fn place_inner(
    parsed: &mut crate::documents::ParsedMut<'_>,
    parent: NodeId,
    child: NodeId,
    reference: Option<NodeId>,
) {
    let previous = match reference {
        Some(reference) => siblings_around(parsed.base(), parent, reference).0,
        None => parsed
            .base()
            .get_node(parent)
            .and_then(crate::Node::last_child_id),
    };
    match reference {
        Some(reference) => parsed
            .base_mut()
            .mutate()
            .insert_nodes_before(reference, &[child]),
        None => parsed.base_mut().mutate().append_children(parent, &[child]),
    }
    parsed.doc_mut().record(JournalEntry::ChildList {
        target: parent,
        added: vec![child],
        removed: Vec::new(),
        previous,
        next: reference,
    });
}

// https://dom.spec.whatwg.org/#concept-node-pre-insert
pub fn insert_parsed(
    parsed: &mut crate::documents::ParsedMut<'_>,
    parent: NodeId,
    node: NodeId,
    mut reference: Option<NodeId>,
) {
    if parsed.doc().is_fragment(node) {
        splice_parsed(parsed, parent, node, reference);
        return;
    }
    if reference == Some(node) {
        reference = sibling(parsed.base(), node, Sibling::Next);
    }
    unlink_journaled(parsed, node);
    place_journaled(parsed, parent, node, reference);
}

// https://dom.spec.whatwg.org/#concept-node-insert
pub fn splice_parsed(
    parsed: &mut crate::documents::ParsedMut<'_>,
    parent: NodeId,
    fragment: NodeId,
    reference: Option<NodeId>,
) {
    let base = parsed.base();
    let moved: Vec<NodeId> = base
        .get_node(fragment)
        .map_or_default(|node| node.children_iter(base.tree()).collect());
    if moved.is_empty() {
        return;
    }
    // https://dom.spec.whatwg.org/#concept-node-insert
    adjust_children_leaving(parsed, fragment, &moved);
    parsed.doc_mut().record(JournalEntry::ChildList {
        target: fragment,
        added: Vec::new(),
        removed: moved.clone(),
        previous: None,
        next: None,
    });
    // https://dom.spec.whatwg.org/#concept-node-insert
    let reference_index = reference.and_then(|reference| {
        let base = parsed.base();
        base.get_node(parent)
            .and_then(|node| node.index_of_child(base.tree(), reference))
            .and_then(|index| u32::try_from(index).ok())
    });
    let previous = match reference {
        Some(reference) => siblings_around(parsed.base(), parent, reference).0,
        None => parsed
            .base()
            .get_node(parent)
            .and_then(crate::Node::last_child_id),
    };
    for &child in &moved {
        match reference {
            Some(reference) => parsed
                .base_mut()
                .mutate()
                .insert_nodes_before(reference, &[child]),
            None => parsed.base_mut().mutate().append_children(parent, &[child]),
        }
    }
    if let Some(index) = reference_index {
        let count = u32::try_from(moved.len()).unwrap_or(u32::MAX);
        let ranges = &mut parsed.parsed.document.ranges.borrow_mut();
        crate::web_dom::range::adjust_for_insert(ranges, parent, index, count);
    }
    parsed.doc_mut().record(JournalEntry::ChildList {
        target: parent,
        added: moved,
        removed: Vec::new(),
        previous,
        next: reference,
    });
}

// https://dom.spec.whatwg.org/#concept-node-replace-all
#[must_use = "destroy these child navigables after releasing the tree borrow"]
pub fn replace_all_with_node(
    parsed: &mut crate::documents::ParsedMut<'_>,
    parent: NodeId,
    node: NodeId,
) -> Vec<NodeId> {
    let added = if parsed.doc().is_fragment(node) {
        let moved = fragment_children(parsed.doc(), node);
        // https://dom.spec.whatwg.org/#concept-node-insert
        adjust_children_leaving(parsed, node, &moved);
        for &child in &moved {
            parsed.base_mut().mutate().remove_node(child);
        }
        parsed.doc_mut().record(JournalEntry::ChildList {
            target: node,
            added: Vec::new(),
            removed: moved.clone(),
            previous: None,
            next: None,
        });
        moved
    } else {
        vec![node]
    };
    replace_all_journaled(parsed, parent, added)
}

// https://dom.spec.whatwg.org/#concept-node-replace-all
#[must_use = "destroy these child navigables after releasing the tree borrow"]
pub fn replace_all_journaled(
    parsed: &mut crate::documents::ParsedMut<'_>,
    parent: NodeId,
    added: Vec<NodeId>,
) -> Vec<NodeId> {
    let base = parsed.base();
    let removed: Vec<NodeId> = base
        .get_node(parent)
        .map_or_default(|node| node.children_iter(base.tree()).collect());
    let iframes = iframe_containers_in_subtrees(parsed.as_ref(), &removed);
    replace_children(parsed, parent, &removed, added);
    iframes
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-open-steps — "Replace all with null within document." The next tree scan of the document destroys the child navigables.
pub fn clear_reopened_document(parsed: &mut crate::documents::ParsedMut<'_>) {
    let base = parsed.base();
    let root = base.root_node().id;
    let removed: Vec<NodeId> = base.tree().children(root).collect();
    replace_children(parsed, root, &removed, Vec::new());
    parsed.parsed.document.side.reopen();
}

// https://dom.spec.whatwg.org/#concept-node-replace-all
fn replace_children(
    parsed: &mut crate::documents::ParsedMut<'_>,
    parent: NodeId,
    removed: &[NodeId],
    added: Vec<NodeId>,
) {
    if !removed.is_empty() && !parsed.parsed.document.ranges.borrow().is_empty() {
        let base = crate::DocRef::new(parsed.nodes, &parsed.parsed.document.base);
        let ranges = &mut parsed.parsed.document.ranges.borrow_mut();
        crate::web_dom::range::adjust_for_replace_all(base, ranges, parent);
    }
    for &kid in removed {
        crate::web_dom::forms::select_descendants_leaving(&mut parsed.doc_mut(), kid);
        parsed.base_mut().mutate().remove_node(kid);
    }
    for &child in &added {
        // https://dom.spec.whatwg.org/#concept-node-adopt
        unlink_journaled(parsed, child);
        parsed.base_mut().mutate().append_children(parent, &[child]);
    }
    if !added.is_empty() || !removed.is_empty() {
        parsed.doc_mut().record(JournalEntry::ChildList {
            target: parent,
            added,
            removed: removed.to_vec(),
            previous: None,
            next: None,
        });
    }
}

pub fn collect_nonce_elements(base: crate::DocRef<'_>, id: NodeId, out: &mut Vec<NodeId>) {
    if let Some(element) = base
        .get_node(id)
        .and_then(|node| node.data.downcast_element())
    {
        let html = element.name.ns == html_namespace();
        let svg = element.name.ns == svg_namespace();
        let mathml = element.name.ns == mathml_namespace();
        if (html || svg || mathml) && attr(base, id, "nonce").is_some_and(|value| !value.is_empty())
        {
            out.push(id);
        }
    }
    let children: Vec<NodeId> = base
        .get_node(id)
        .map_or_default(|node| node.children_iter(base.tree()).collect());
    for child in children {
        collect_nonce_elements(base, child, out);
    }
}

pub enum InsertionStep {
    Iframe(NodeId),
    Script(NodeId),
    Meta(NodeId),
    Base(NodeId),
    // https://html.spec.whatwg.org/multipage/form-elements.html#the-option-element
    // https://html.spec.whatwg.org/multipage/form-elements.html#the-selectedcontent-element
    SelectDescendant(NodeId),
}

pub fn collect_html_insertion_steps(
    base: crate::DocRef<'_>,
    id: NodeId,
    out: &mut Vec<InsertionStep>,
) {
    if is_html_element(base, id, "script") {
        out.push(InsertionStep::Script(id));
    } else if is_child_navigable_container(base, id) {
        out.push(InsertionStep::Iframe(id));
    } else if is_html_element(base, id, "meta") {
        out.push(InsertionStep::Meta(id));
    } else if is_html_element(base, id, "base") {
        out.push(InsertionStep::Base(id));
    } else if is_html_element(base, id, "option") || is_html_element(base, id, "selectedcontent") {
        out.push(InsertionStep::SelectDescendant(id));
    }
    let children: Vec<NodeId> = base
        .get_node(id)
        .map_or_default(|node| node.children_iter(base.tree()).collect());
    for child in children {
        collect_html_insertion_steps(base, child, out);
    }
}

// https://dom.spec.whatwg.org/#concept-node-ensure-pre-insert-validity
pub fn ensure_parented(
    base: crate::DocRef<'_>,
    parent: NodeId,
    reference: NodeId,
) -> Result<(), TreeError> {
    let parented = base
        .get_node(reference)
        .is_some_and(|candidate| candidate.parent == Some(parent));
    if parented {
        Ok(())
    } else {
        Err(TreeError::NotFound)
    }
}

// https://dom.spec.whatwg.org/#concept-node-ensure-pre-insert-validity
pub fn ensure_can_contain(
    base: crate::DocRef<'_>,
    parent: NodeId,
    node: NodeId,
) -> Result<(), TreeError> {
    // https://dom.spec.whatwg.org/#concept-tree-host-including-inclusive-ancestor
    let mut depth = 0;
    let mut cursor = Some(parent);
    while let Some(current) = cursor {
        if current == node {
            return Err(TreeError::Hierarchy);
        }
        depth += 1;
        cursor = base.tree().get(current).and_then(|candidate| {
            candidate.parent.or(match &candidate.data {
                NodeData::Fragment { host } => *host,
                NodeData::ShadowRoot { host, .. } => Some(*host),
                _ => None,
            })
        });
    }
    if depth + tree_height(base.tree(), node) > MAX_TREE_DEPTH {
        return Err(TreeError::TooDeep);
    }
    Ok(())
}

// https://infra.spec.whatwg.org/#algorithm-limits — a walk over a tree may recurse once per level; Blink stops an XML document at this depth (kMaxXMLTreeDepth in xml_document_parser.cc).
pub const MAX_TREE_DEPTH: usize = 5000;

// https://dom.spec.whatwg.org/#concept-tree-host-including-inclusive-ancestor
#[must_use]
pub fn tree_height(tree: &dom::tree::NodeTree, root: NodeId) -> usize {
    let mut height = 0;
    let mut pending: smallvec::SmallVec<[(NodeId, usize); 16]> = smallvec::smallvec![(root, 1)];
    while let Some((id, depth)) = pending.pop() {
        let Some(node) = tree.get(id) else {
            continue;
        };
        height = height.max(depth);
        if id != root
            && let Some(next) = node.next_sibling
        {
            pending.push((next, depth));
        }
        let element = node.element_data();
        let below = [
            node.first_child_id(),
            element.and_then(crate::ElementData::shadow_root),
            element.and_then(crate::ElementData::template_contents),
        ];
        pending.extend(below.into_iter().flatten().map(|child| (child, depth + 1)));
    }
    height
}

// https://dom.spec.whatwg.org/#concept-node-ensure-pre-insertion-validity
pub fn ensure_document_content_model(
    doc: crate::documents::WebDocRef<'_>,
    parent: NodeId,
    reference: Option<NodeId>,
    excluded: &[NodeId],
    inserted: &InsertedNode,
) -> Result<(), TreeError> {
    match inserted {
        InsertedNode::Text | InsertedNode::Other => {
            return Err(TreeError::Hierarchy);
        }
        InsertedNode::CharacterData => return Ok(()),
        InsertedNode::Fragment { elements, has_text } => {
            if *elements > 1 || *has_text {
                return Err(TreeError::Hierarchy);
            }
            if *elements == 0 {
                return Ok(());
            }
        }
        InsertedNode::Element => {}
        InsertedNode::Doctype => {
            return ensure_doctype_position(doc, parent, reference, excluded);
        }
    }
    let has_element = parent_has_element(doc, parent, excluded);
    let child_id = reference.filter(|&child| doc.base().get_node(child).is_some());
    let doctype_follows = child_id.is_some_and(|child| sibling_doctype_follows(doc, parent, child));
    let child_is_doctype =
        child_id.is_some_and(|child| !excluded.contains(&child) && is_doctype(doc, child));
    if has_element || doctype_follows || child_is_doctype {
        return Err(TreeError::Hierarchy);
    }
    Ok(())
}

// https://dom.spec.whatwg.org/#concept-node-ensure-pre-insert-validity
pub fn ensure_doctype_position(
    doc: crate::documents::WebDocRef<'_>,
    parent: NodeId,
    reference: Option<NodeId>,
    excluded: &[NodeId],
) -> Result<(), TreeError> {
    let has_doctype = parent_has_doctype(doc, parent, excluded);
    let child_id = reference.filter(|&child| doc.base().get_node(child).is_some());
    let element_precedes =
        child_id.is_some_and(|child| sibling_element_precedes(doc, parent, child));
    let has_element = parent_has_element(doc, parent, excluded);
    if has_doctype || element_precedes || (child_id.is_none() && has_element) {
        return Err(TreeError::Hierarchy);
    }
    Ok(())
}

// https://dom.spec.whatwg.org/#dom-parentnode-movebefore
pub enum MoveTarget {
    End,
    Before(NodeId),
    Unparented,
}

// https://dom.spec.whatwg.org/#move
pub fn ensure_can_move(
    doc: crate::documents::WebDocRef<'_>,
    parent: NodeId,
    node: NodeId,
    target: &MoveTarget,
) -> Result<(), TreeError> {
    let base = doc.base();
    if base.get_node(node).is_none() || base.get_node(parent).is_none() {
        return Err(TreeError::Hierarchy);
    }
    // https://dom.spec.whatwg.org/#move
    if crate::web_dom::tree::shadow_including_root(base, parent)
        != crate::web_dom::tree::shadow_including_root(base, node)
    {
        return Err(TreeError::Hierarchy);
    }
    // https://dom.spec.whatwg.org/#concept-tree-host-including-inclusive-ancestor
    ensure_can_contain(base, parent, node)?;
    match target {
        MoveTarget::Before(child) => {
            ensure_parented(base, parent, *child)?;
        }
        MoveTarget::Unparented => {
            return Err(TreeError::NotFound);
        }
        MoveTarget::End => {}
    }
    let kind = classify_inserted(doc, node);
    let movable = matches!(
        kind,
        InsertedNode::Element | InsertedNode::Text | InsertedNode::CharacterData
    );
    if !movable {
        return Err(TreeError::Hierarchy);
    }
    let parent_is_document = base.root_node().id == parent;
    if parent_is_document && matches!(kind, InsertedNode::Text) {
        return Err(TreeError::Hierarchy);
    }
    if parent_is_document && matches!(kind, InsertedNode::Element) {
        // https://dom.spec.whatwg.org/#concept-node-ensure-pre-insert-validity
        let has_element = base.get_node(parent).is_some_and(|root| {
            root.children_iter(base.tree())
                .any(|child| child != node && is_element(base, child))
        });
        if has_element {
            return Err(TreeError::Hierarchy);
        }
    }
    // https://dom.spec.whatwg.org/#move
    if base
        .get_node(node)
        .and_then(|candidate| candidate.parent)
        .is_none()
    {
        return Err(TreeError::Hierarchy);
    }
    Ok(())
}

// https://dom.spec.whatwg.org/#concept-node-move
pub fn move_parsed(
    parsed: &mut crate::documents::ParsedMut<'_>,
    parent: NodeId,
    node: NodeId,
    target: &MoveTarget,
) {
    let reference = match target {
        MoveTarget::Before(child) => Some(*child),
        MoveTarget::End | MoveTarget::Unparented => None,
    };
    let (old_parent, previous, next, index) = {
        let base = parsed.base();
        let old_parent = base.get_node(node).and_then(|candidate| candidate.parent);
        let (previous, next) = old_parent.map_or((None, None), |old_parent| {
            siblings_around(base, old_parent, node)
        });
        let index = if parsed.parsed.document.ranges.borrow().is_empty() {
            None
        } else {
            old_parent.and_then(|old_parent| {
                base.get_node(old_parent)
                    .and_then(|candidate| candidate.index_of_child(base.tree(), node))
                    .and_then(|index| u32::try_from(index).ok())
                    .map(|index| (old_parent, index))
            })
        };
        (old_parent, previous, next, index)
    };
    let select = crate::web_dom::forms::SelectBeforeMove::of(parsed.doc(), node);
    parsed
        .base_mut()
        .mutate()
        .move_node(node, parent, reference);
    if let Some((old_parent, index)) = index {
        let base = crate::DocRef::new(parsed.nodes, &parsed.parsed.document.base);
        let ranges = &mut parsed.parsed.document.ranges.borrow_mut();
        crate::web_dom::range::adjust_for_remove(base, ranges, old_parent, index, node);
    }
    if let Some(old_parent) = old_parent {
        parsed.doc_mut().record(JournalEntry::ChildList {
            target: old_parent,
            added: Vec::new(),
            removed: vec![node],
            previous,
            next,
        });
    }
    let added_previous = sibling(parsed.base(), node, Sibling::Previous);
    parsed.doc_mut().record(JournalEntry::ChildList {
        target: parent,
        added: vec![node],
        removed: Vec::new(),
        previous: added_previous,
        next: reference,
    });
    if reference.is_some() && !parsed.parsed.document.ranges.borrow().is_empty() {
        let base = parsed.base();
        let index = base
            .get_node(parent)
            .and_then(|candidate| candidate.index_of_child(base.tree(), node))
            .and_then(|index| u32::try_from(index).ok());
        if let Some(index) = index {
            let ranges = &mut parsed.parsed.document.ranges.borrow_mut();
            crate::web_dom::range::adjust_for_insert(ranges, parent, index, 1);
        }
    }
    select.finish(parsed, node);
}

fn child_index(
    parsed: crate::documents::ParsedRef<'_>,
    parent: NodeId,
    child: Option<NodeId>,
) -> Option<u32> {
    let child = child?;
    let base = parsed.base();
    base.get_node(parent)
        .and_then(|node| node.index_of_child(base.tree(), child))
        .and_then(|index| u32::try_from(index).ok())
}

// https://dom.spec.whatwg.org/#concept-node-replace
fn adjust_replace_removal(
    parsed: &mut crate::documents::ParsedMut<'_>,
    parent: NodeId,
    old: NodeId,
) {
    if parsed.parsed.document.ranges.borrow().is_empty() {
        return;
    }
    let index = child_index(parsed.as_ref(), parent, Some(old));
    if let Some(index) = index {
        let base = crate::DocRef::new(parsed.nodes, &parsed.parsed.document.base);
        let ranges = &mut parsed.parsed.document.ranges.borrow_mut();
        crate::web_dom::range::adjust_for_remove(base, ranges, parent, index, old);
    }
}

#[must_use]
pub fn fragment_children(doc: crate::documents::WebDocRef<'_>, fragment: NodeId) -> Vec<NodeId> {
    crate::web_dom::tree::child_ids(doc.base(), fragment)
}

// https://dom.spec.whatwg.org/#concept-node-replace
pub enum Replacement {
    Node(NodeId),
    FragmentContents {
        fragment: NodeId,
        children: Vec<NodeId>,
    },
    Adopted(Vec<NodeId>),
}

// https://dom.spec.whatwg.org/#concept-node-replace
pub fn replace_parsed(
    parsed: &mut crate::documents::ParsedMut<'_>,
    parent: NodeId,
    old: NodeId,
    replacement: Replacement,
) -> Vec<NodeId> {
    if let Replacement::Node(node) = replacement
        && node == old
    {
        let reference = sibling(parsed.base(), old, Sibling::Next);
        unlink_journaled(parsed, node);
        place_journaled(parsed, parent, node, reference);
        return vec![node];
    }
    // https://dom.spec.whatwg.org/#concept-node-replace
    let previous = siblings_around(parsed.base(), parent, old).0;
    let mut reference = sibling(parsed.base(), old, Sibling::Next);
    if let Replacement::Node(node) = replacement
        && reference == Some(node)
    {
        reference = sibling(parsed.base(), node, Sibling::Next);
    }
    let (added, leaving_fragment, unlink) = match replacement {
        Replacement::Node(node) => (vec![node], None, Some(node)),
        Replacement::FragmentContents { fragment, children } => (children, Some(fragment), None),
        Replacement::Adopted(children) => (children, None, None),
    };
    if let Some(fragment) = leaving_fragment {
        // https://dom.spec.whatwg.org/#concept-node-insert
        adjust_children_leaving(parsed, fragment, &added);
        parsed.doc_mut().record(JournalEntry::ChildList {
            target: fragment,
            added: Vec::new(),
            removed: added.clone(),
            previous: None,
            next: None,
        });
    } else if let Some(node) = unlink {
        unlink_journaled(parsed, node);
    }
    adjust_replace_removal(parsed, parent, old);
    crate::web_dom::forms::select_descendants_leaving(&mut parsed.doc_mut(), old);
    parsed.base_mut().mutate().remove_node(old);
    let reference_index = child_index(parsed.as_ref(), parent, reference);
    for &child in &added {
        match reference {
            Some(reference) => parsed
                .base_mut()
                .mutate()
                .insert_nodes_before(reference, &[child]),
            None => parsed.base_mut().mutate().append_children(parent, &[child]),
        }
    }
    if let Some(index) = reference_index {
        let count = u32::try_from(added.len()).unwrap_or(u32::MAX);
        let ranges = &mut parsed.parsed.document.ranges.borrow_mut();
        crate::web_dom::range::adjust_for_insert(ranges, parent, index, count);
    }
    parsed.doc_mut().record(JournalEntry::ChildList {
        target: parent,
        added: added.clone(),
        removed: vec![old],
        previous,
        next: reference,
    });
    added
}
