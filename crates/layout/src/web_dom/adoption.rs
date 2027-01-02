// https://dom.spec.whatwg.org/#concept-node-adopt
// https://dom.spec.whatwg.org/#concept-node-clone

use crate::documents::{DocumentStore, JournalEntry, WebDocMut, WebDocRef, WebDocument};
use crate::web_dom::TreeError;
use crate::web_dom::custom_element_registry::Registries;
use crate::web_dom::tree::{NodeId, shadow_root};
use crate::{BaseDocument, DocMut, DocRef, NodeData, NodeFlags, NodeStore, SpecialElementData};
use markup5ever::QualName;

pub enum ImportSnapshot {
    Element {
        name: QualName,
        attributes: Vec<crate::Attribute>,
        // https://html.spec.whatwg.org/multipage/input.html#input-element-cloning-steps
        form_state: crate::FormControlState,
        // https://dom.spec.whatwg.org/#concept-node-adopt — an adopted element keeps its custom element state, a cloned one does not.
        is_value: Option<crate::Atom>,
        custom_element: Option<Box<crate::CustomElementState>>,
        custom_element_registry: crate::CustomElementRegistry,
        children: Vec<ImportSnapshot>,
        shadow_root: Option<ShadowRootSnapshot>,
    },
    Text(crate::dom_string::DomString),
    Comment(crate::dom_string::DomString),
    DocumentType {
        name: String,
        public_id: String,
        system_id: String,
    },
    ProcessingInstruction {
        target: String,
        data: crate::dom_string::DomString,
        attributes: Vec<(String, String)>,
    },
    CData(crate::dom_string::DomString),
    Fragment(Vec<ImportSnapshot>),
}

pub struct ShadowRootSnapshot {
    init: crate::ShadowRootInit,
    children: Vec<ImportSnapshot>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShadowRoots {
    // https://dom.spec.whatwg.org/#concept-node-clone
    Clonable,
    // https://dom.spec.whatwg.org/#concept-node-adopt
    All,
}

pub fn snapshot_children(
    doc: WebDocRef<'_>,
    children: impl IntoIterator<Item = NodeId>,
    shadow_roots: ShadowRoots,
) -> Vec<ImportSnapshot> {
    children
        .into_iter()
        .filter_map(|child| import_snapshot(doc, child, CloneDepth::Deep, shadow_roots))
        .collect()
}

fn shadow_root_snapshot(
    doc: WebDocRef<'_>,
    host: &crate::ElementData,
    shadow_roots: ShadowRoots,
) -> Option<ShadowRootSnapshot> {
    let shadow = doc.base().get_node(host.shadow_root()?)?;
    let NodeData::ShadowRoot { init, .. } = &shadow.data else {
        return None;
    };
    if init.user_agent || (shadow_roots == ShadowRoots::Clonable && !init.clonable) {
        return None;
    }
    Some(ShadowRootSnapshot {
        init: *init,
        children: snapshot_children(doc, shadow.children_iter(doc.nodes), shadow_roots),
    })
}

// https://dom.spec.whatwg.org/#concept-node-clone
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloneDepth {
    Shallow,
    Deep,
}

impl CloneDepth {
    // https://dom.spec.whatwg.org/#dom-node-clonenode
    #[must_use]
    pub fn from_subtree(subtree: bool) -> Self {
        if subtree { Self::Deep } else { Self::Shallow }
    }
}

pub fn import_snapshot(
    doc: WebDocRef<'_>,
    id: NodeId,
    depth: CloneDepth,
    shadow_roots: ShadowRoots,
) -> Option<ImportSnapshot> {
    let node = doc.base().get_node(id)?;
    match &node.data {
        NodeData::Element(element) => {
            let name = element.name.clone();
            let attributes = element.attrs.iter().cloned().collect();
            // https://html.spec.whatwg.org/multipage/scripting.html#the-template-element
            let children = if depth == CloneDepth::Deep {
                if crate::web_dom::tree::is_template_tag(&name) {
                    doc.base()
                        .get_node(id)
                        .and_then(|node| node.data.downcast_element())
                        .and_then(crate::ElementData::template_contents)
                        .map(|fragment| {
                            doc.base().get_node(fragment).map_or_default(|contents| {
                                contents.children_iter(doc.nodes).collect::<Vec<_>>()
                            })
                        })
                        .map_or_default(|child_ids| snapshot_children(doc, child_ids, shadow_roots))
                } else {
                    snapshot_children(doc, node.children_iter(doc.nodes), shadow_roots)
                }
            } else {
                Vec::new()
            };
            Some(ImportSnapshot::Element {
                name,
                attributes,
                form_state: element.form_state().cloned().unwrap_or_default(),
                is_value: element.is_value().cloned(),
                custom_element: (shadow_roots == ShadowRoots::All)
                    .then(|| element.custom_element().cloned().map(Box::new))
                    .flatten(),
                custom_element_registry: element.custom_element_registry(),
                children,
                shadow_root: shadow_root_snapshot(doc, element, shadow_roots),
            })
        }
        NodeData::Text(_) => Some(ImportSnapshot::Text(doc.character_data(id))),
        NodeData::Comment { .. } => Some(ImportSnapshot::Comment(doc.character_data(id))),
        NodeData::Doctype {
            name,
            public_id,
            system_id,
        } => Some(ImportSnapshot::DocumentType {
            name: name.clone(),
            public_id: public_id.clone(),
            system_id: system_id.clone(),
        }),
        NodeData::ProcessingInstruction {
            target, attributes, ..
        } => Some(ImportSnapshot::ProcessingInstruction {
            target: target.clone(),
            data: doc.character_data(id),
            attributes: attributes.clone(),
        }),
        NodeData::CDataSection { .. } => Some(ImportSnapshot::CData(doc.character_data(id))),
        NodeData::AnonymousBlock(_) | NodeData::Fragment { .. } => {
            let children = if depth == CloneDepth::Deep {
                snapshot_children(doc, node.children_iter(doc.nodes), shadow_roots)
            } else {
                Vec::new()
            };
            Some(ImportSnapshot::Fragment(children))
        }
        // https://dom.spec.whatwg.org/#dom-node-clonenode
        NodeData::ShadowRoot { .. } | NodeData::Document(_) => None,
    }
}

pub fn materialize_import(
    doc: &mut WebDocMut<'_>,
    snapshot: &ImportSnapshot,
    registries: Registries,
) -> std::result::Result<NodeId, TreeError> {
    match snapshot {
        ImportSnapshot::Element {
            name,
            attributes,
            form_state,
            is_value,
            custom_element,
            custom_element_registry,
            children,
            shadow_root,
        } => {
            let registry = registries.of_element(*custom_element_registry);
            let node_id = doc
                .base_mut()
                .mutate()
                .create_element(name.clone(), attributes.clone());
            if let Some(element) = doc
                .base_mut()
                .get_node_mut(node_id)
                .and_then(|node| node.element_data_mut())
            {
                element.adopt_cloned_state(form_state.clone());
                element.set_is_value(is_value.clone());
                element.set_custom_element(custom_element.as_deref().cloned());
                element.set_custom_element_registry(registry);
            }
            // https://html.spec.whatwg.org/multipage/input.html#the-input-element
            crate::web_dom::input::sync_sanitized_value(doc, node_id);
            // https://html.spec.whatwg.org/multipage/scripting.html#template-contents — the contents belong to an inert document, whose registry is null.
            let (parent, child_registries) = if crate::web_dom::tree::is_template_tag(name) {
                (
                    doc.base_mut().mutate().template_contents(node_id),
                    Registries::Copy,
                )
            } else {
                (node_id, registries.of_children(registry))
            };
            for child in children {
                let child_id = materialize_import(doc, child, child_registries)?;
                doc.base_mut().mutate().append_children(parent, &[child_id]);
            }
            if let Some(shadow_root) = shadow_root {
                materialize_shadow_root(doc, node_id, shadow_root, registries)?;
            }
            Ok(node_id)
        }
        ImportSnapshot::Text(data) => {
            let node_id = doc.create_text(data);
            Ok(node_id)
        }
        ImportSnapshot::Comment(data) => {
            let node_id = doc.create_comment(data);
            Ok(node_id)
        }
        ImportSnapshot::DocumentType {
            name,
            public_id,
            system_id,
        } => {
            let node_id = doc.create_doctype(name, public_id, system_id);
            Ok(node_id)
        }
        ImportSnapshot::ProcessingInstruction {
            target,
            data,
            attributes,
        } => {
            let text = data.to_string_lossy().into_owned();
            let node_id = doc.create_processing_instruction_with_attributes(
                target,
                &text,
                attributes.clone(),
            );
            Ok(node_id)
        }
        ImportSnapshot::CData(data) => {
            let text = data.to_string_lossy().into_owned();
            let node_id = doc.create_cdata_section(&text);
            Ok(node_id)
        }
        ImportSnapshot::Fragment(children) => materialize_children(doc, children, registries),
    }
}

// https://dom.spec.whatwg.org/#concept-attach-a-shadow-root
fn materialize_shadow_root(
    doc: &mut WebDocMut<'_>,
    host: NodeId,
    ShadowRootSnapshot { init, children }: &ShadowRootSnapshot,
    registries: Registries,
) -> std::result::Result<(), TreeError> {
    let registry = registries.of_shadow_root(init.custom_element_registry);
    let shadow = doc.base_mut().mutate().attach_shadow_root(
        host,
        crate::ShadowRootInit {
            custom_element_registry: registry,
            ..*init
        },
    );
    let child_registries = registries.of_shadow_children(registry);
    for child in children {
        let child = materialize_import(doc, child, child_registries)?;
        doc.base_mut().mutate().append_children(shadow, &[child]);
    }
    doc.assign_slottables_for_tree(shadow);
    Ok(())
}

pub fn materialize_children(
    doc: &mut WebDocMut<'_>,
    snapshots: &[ImportSnapshot],
    registries: Registries,
) -> std::result::Result<NodeId, TreeError> {
    let fragment = doc.create_fragment();
    for snapshot in snapshots {
        let child = materialize_import(doc, snapshot, registries)?;
        doc.base_mut().mutate().append_children(fragment, &[child]);
    }
    Ok(fragment)
}

// https://html.spec.whatwg.org/multipage/parsing.html#parsing-html-fragments
pub fn materialize_fragment_for(
    doc: &mut WebDocMut<'_>,
    parent: NodeId,
    snapshots: &[ImportSnapshot],
) -> std::result::Result<NodeId, TreeError> {
    let fragment = materialize_children(doc, snapshots, Registries::Copy)?;
    if let Err(error) = crate::web_dom::insertion::ensure_can_contain(doc.base(), parent, fragment)
    {
        doc.base_mut().mutate().remove_and_drop_node(fragment);
        return Err(error);
    }
    Ok(fragment)
}

// https://html.spec.whatwg.org/multipage/scripting.html#the-template-element
#[must_use]
pub fn lockstep_children(
    from_base: DocRef<'_>,
    from: NodeId,
    to_base: DocRef<'_>,
    to: NodeId,
) -> Vec<(NodeId, NodeId)> {
    children_for_walk(from_base, from)
        .into_iter()
        .zip(children_for_walk(to_base, to))
        .collect()
}

fn children_for_walk(base: DocRef<'_>, id: NodeId) -> Vec<NodeId> {
    let template_contents = base
        .get_node(id)
        .and_then(|node| node.data.downcast_element())
        .filter(|element| crate::web_dom::tree::is_template_tag(&element.name))
        .and_then(crate::ElementData::template_contents);
    let mut children: Vec<NodeId> = base
        .get_node(template_contents.unwrap_or(id))
        .map_or_default(|node| node.children_iter(base.tree()).collect());
    children.extend(shadow_root(base, id));
    children
}

fn detach_for_adopt(doc: &mut WebDocMut<'_>, id: NodeId) -> std::result::Result<(), TreeError> {
    let Some(parent) = doc.base().get_node(id).and_then(|node| node.parent) else {
        return Ok(());
    };
    let (previous, next, position) = {
        let base = doc.base();
        let node = base.get_node(id).ok_or(TreeError::Stale)?;
        let parent_node = base.get_node(parent).ok_or(TreeError::Stale)?;
        let position = if doc.ranges.borrow().is_empty() {
            0
        } else {
            parent_node
                .index_of_child(base.tree(), id)
                .ok_or(TreeError::NotFound)?
        };
        let previous = node.prev_sibling;
        let next = node.next_sibling;
        (previous, next, position)
    };
    // https://dom.spec.whatwg.org/#concept-node-adopt
    if !doc.doc.ranges.borrow().is_empty() {
        let index = u32::try_from(position).unwrap_or(u32::MAX);
        let parent_id = parent;
        let base = DocRef::new(doc.nodes, &doc.doc.base);
        crate::web_dom::range::adjust_for_remove(
            base,
            &mut doc.doc.ranges.borrow_mut(),
            parent_id,
            index,
            id,
        );
    }
    crate::web_dom::forms::select_descendants_leaving(doc, id);
    doc.base_mut().mutate().remove_node(id);
    doc.record(JournalEntry::ChildList {
        target: parent,
        added: Vec::new(),
        removed: vec![id],
        previous,
        next,
    });
    Ok(())
}

pub fn clone_within_document(
    doc: &mut WebDocMut<'_>,
    id: NodeId,
    depth: CloneDepth,
) -> std::result::Result<NodeId, TreeError> {
    if depth == CloneDepth::Deep {
        let cloned = doc.base_mut().mutate().deep_clone_node(id);
        doc.copy_script_started(id, cloned);
        return Ok(cloned);
    }
    let snapshot = import_snapshot(doc.as_ref(), id, CloneDepth::Shallow, ShadowRoots::Clonable)
        .ok_or(TreeError::Hierarchy)?;
    let fresh = materialize_import(doc, &snapshot, Registries::Copy)?;
    // https://html.spec.whatwg.org/multipage/scripting.html#script-processing-model:cloning-steps
    doc.copy_script_started(id, fresh);
    Ok(fresh)
}

// https://dom.spec.whatwg.org/#concept-node-adopt
pub fn adopt_across_store(
    store: &mut DocumentStore,
    parent: NodeId,
    node: NodeId,
) -> Result<Vec<NodeId>, TreeError> {
    let from = store.owner_document(node).ok_or(TreeError::Stale)?;
    let to = store.owner_document(parent).ok_or(TreeError::Stale)?;
    if from == to {
        return Ok(Vec::new());
    }
    let source = store.parsed_ref(from).ok_or(TreeError::Stale)?;
    let data = source
        .base()
        .get_node(node)
        .map(|node| &node.data)
        .ok_or(TreeError::Hierarchy)?;
    if matches!(data, NodeData::Document(_) | NodeData::ShadowRoot { .. }) {
        return Err(TreeError::Hierarchy);
    }
    let old_document = source.document.base.root_node_id();
    let registries = Registries::adopt_from(&source.document);
    let mut source = store.web_doc_mut(from).ok_or(TreeError::Stale)?;
    detach_for_adopt(&mut source, node)?;

    let (nodes, source, target) = store.split_two_mut(from, to).ok_or(TreeError::Stale)?;
    let subtree = change_owner(
        nodes,
        &mut source.document.base,
        &mut target.document.base,
        node,
        registries,
    );
    move_node_state(&mut source.document, &mut target.document, &subtree);
    target.document.side.recording |= source.document.side.recording;
    target.document.journal_adoption(node, old_document);

    store.sync_adopted_manual_slots(&subtree);
    if let Some(mut target) = store.web_doc_mut(to) {
        target.base_mut().update_adopted_images(&subtree);
    }
    Ok(subtree)
}

// https://dom.spec.whatwg.org/#concept-node-adopt
// https://dom.spec.whatwg.org/#concept-shadow-including-inclusive-descendant
fn change_owner(
    nodes: &mut NodeStore,
    source: &mut BaseDocument,
    target: &mut BaseDocument,
    root: NodeId,
    registries: Registries,
) -> Vec<NodeId> {
    let mut subtree = Vec::new();
    let mut stack = vec![(root, registries)];
    while let Some((id, registries)) = stack.pop() {
        if nodes.owner_document(id) != Some(source.doc_id()) {
            continue;
        }
        subtree.push(id);
        DocMut::new(nodes, source).release_node_rendering(id);

        let mut descendants = Vec::new();
        nodes.set_owner_document(id, target.doc_id());
        let node = &mut nodes[id];
        node.flags.remove(NodeFlags::IS_IN_DOCUMENT);
        node.flags.reset_construction_flags();
        let child_registries = match &mut node.data {
            NodeData::Element(element) => {
                let registry = registries.of_element(element.custom_element_registry());
                element.set_custom_element_registry(registry);
                element.in_html_document = target.is_html_document();
                if matches!(element.special_data, SpecialElementData::ObjectImage) {
                    element.special_data = SpecialElementData::None;
                }
                target.adopt_style_attribute(id, &element.attrs);
                if let Some(shadow) = element.shadow_root() {
                    descendants.push((shadow, registries));
                }
                // https://html.spec.whatwg.org/multipage/scripting.html#template-contents — the contents belong to an inert document, whose registry is null.
                if let Some(contents) = element.template_contents() {
                    descendants.push((contents, Registries::Copy));
                }
                registries.of_children(registry)
            }
            NodeData::ShadowRoot { init, .. } => {
                init.custom_element_registry =
                    registries.of_shadow_root(init.custom_element_registry);
                target.adopt_shadow_root(id, *init);
                registries.of_shadow_children(init.custom_element_registry)
            }
            _ => registries,
        };
        descendants.extend(
            nodes[id]
                .children_iter(nodes)
                .map(|child| (child, child_registries)),
        );
        stack.extend(descendants.into_iter().rev());
    }
    source.forget_nodes(&subtree);
    subtree
}

// https://dom.spec.whatwg.org/#concept-node-adopt — the state of a node stays with it.
fn move_node_state(source: &mut WebDocument, target: &mut WebDocument, subtree: &[NodeId]) {
    for &id in subtree {
        if source.side.started_scripts.remove(&id) {
            target.mark_script_started(id);
        }
        if let Some(contents) = source.side.template_owners.remove(&id) {
            target.set_template_owner(id, contents);
        }
        if let Some(selectedness) = source.side.settled_selects.remove(&id) {
            target.settle_selectedness(id, selectedness);
        }
        if let Some(selection) = source.side.text_selections.remove(&id) {
            target.side.text_selections.insert(id, selection);
        }
        source.side.tracked_images.remove(&id);
        if source.move_slot_state(target, id) {
            target.signal_slot_change(id);
        }
    }
    source.move_queued_node_work(target, &subtree.iter().copied().collect());
}
