// https://dom.spec.whatwg.org/#concept-node-adopt
// https://dom.spec.whatwg.org/#concept-node-clone

use blitz_dom::NodeData;
use markup5ever::QualName;

use crate::documents::{BlitzDocument, DocumentStore, JournalEntry};
use crate::dom::TreeError;
use crate::dom::custom_element_registry::Registries;
use crate::dom::tree::{NodeId, shadow_root};

pub enum ImportSnapshot {
    Element {
        name: QualName,
        attributes: Vec<blitz_dom::Attribute>,
        // https://html.spec.whatwg.org/multipage/input.html#input-element-cloning-steps
        form_state: blitz_dom::FormControlState,
        // https://dom.spec.whatwg.org/#concept-node-adopt — an adopted element keeps its custom element state, a cloned one does not.
        custom_element: Option<Box<blitz_dom::CustomElementState>>,
        custom_element_registry: blitz_dom::CustomElementRegistry,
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
    init: blitz_dom::ShadowRootInit,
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
    doc: &BlitzDocument,
    document: u32,
    children: impl IntoIterator<Item = blitz_traits::node_id::NodeId>,
    shadow_roots: ShadowRoots,
) -> Vec<ImportSnapshot> {
    children
        .into_iter()
        .filter_map(|child| {
            import_snapshot(
                doc,
                NodeId {
                    document,
                    node: child,
                },
                CloneDepth::Deep,
                shadow_roots,
            )
        })
        .collect()
}

fn shadow_root_snapshot(
    doc: &BlitzDocument,
    document: u32,
    host: &blitz_dom::ElementData,
    shadow_roots: ShadowRoots,
) -> Option<ShadowRootSnapshot> {
    let shadow = doc.base.get_node(host.shadow_root()?)?;
    let NodeData::ShadowRoot { init, .. } = &shadow.data else {
        return None;
    };
    if shadow_roots == ShadowRoots::Clonable && !init.clonable {
        return None;
    }
    Some(ShadowRootSnapshot {
        init: *init,
        children: snapshot_children(
            doc,
            document,
            shadow.children_iter(doc.base.tree()),
            shadow_roots,
        ),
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
    doc: &BlitzDocument,
    id: NodeId,
    depth: CloneDepth,
    shadow_roots: ShadowRoots,
) -> Option<ImportSnapshot> {
    let node = doc.base.get_node(id.node)?;
    match &node.data {
        NodeData::Element(element) => {
            let name = element.name.clone();
            let attributes = element.attrs.iter().cloned().collect();
            // https://html.spec.whatwg.org/multipage/scripting.html#the-template-element
            let children = if depth == CloneDepth::Deep {
                if crate::dom::tree::is_template_tag(&name) {
                    doc.base
                        .get_node(id.node)
                        .and_then(|node| node.data.downcast_element())
                        .and_then(blitz_dom::ElementData::template_contents)
                        .map(|fragment| {
                            doc.base.get_node(fragment).map_or_default(|contents| {
                                contents.children_iter(doc.base.tree()).collect::<Vec<_>>()
                            })
                        })
                        .map_or_default(|child_ids| {
                            snapshot_children(doc, id.document, child_ids, shadow_roots)
                        })
                } else {
                    snapshot_children(
                        doc,
                        id.document,
                        node.children_iter(doc.base.tree()),
                        shadow_roots,
                    )
                }
            } else {
                Vec::new()
            };
            Some(ImportSnapshot::Element {
                name,
                attributes,
                form_state: element.form_state().cloned().unwrap_or_default(),
                custom_element: (shadow_roots == ShadowRoots::All)
                    .then(|| element.custom_element().cloned().map(Box::new))
                    .flatten(),
                custom_element_registry: element.custom_element_registry(),
                children,
                shadow_root: shadow_root_snapshot(doc, id.document, element, shadow_roots),
            })
        }
        NodeData::Text(_) => Some(ImportSnapshot::Text(doc.character_data(id.node))),
        NodeData::Comment { .. } => Some(ImportSnapshot::Comment(doc.character_data(id.node))),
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
            data: doc.character_data(id.node),
            attributes: attributes.clone(),
        }),
        NodeData::CDataSection { .. } => Some(ImportSnapshot::CData(doc.character_data(id.node))),
        NodeData::AnonymousBlock(_) | NodeData::Fragment { .. } => {
            let children = if depth == CloneDepth::Deep {
                snapshot_children(
                    doc,
                    id.document,
                    node.children_iter(doc.base.tree()),
                    shadow_roots,
                )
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
    doc: &mut BlitzDocument,
    document: u32,
    snapshot: &ImportSnapshot,
    registries: Registries,
) -> std::result::Result<NodeId, TreeError> {
    match snapshot {
        ImportSnapshot::Element {
            name,
            attributes,
            form_state,
            custom_element,
            custom_element_registry,
            children,
            shadow_root,
        } => {
            let registry = registries.of_element(*custom_element_registry);
            let blitz_id = doc
                .base
                .mutate()
                .create_element(name.clone(), attributes.clone());
            if let Some(element) = doc
                .base
                .get_node_mut(blitz_id)
                .and_then(|node| node.element_data_mut())
            {
                element.adopt_cloned_state(form_state.clone());
                element.set_custom_element(custom_element.as_deref().cloned());
                element.set_custom_element_registry(registry);
            }
            // https://html.spec.whatwg.org/multipage/input.html#the-input-element
            crate::dom::input::sync_sanitized_value(doc, blitz_id);
            // https://html.spec.whatwg.org/multipage/scripting.html#template-contents — the contents belong to an inert document, whose registry is null.
            let (parent, child_registries) = if crate::dom::tree::is_template_tag(name) {
                (
                    doc.base.mutate().template_contents(blitz_id),
                    Registries::Copy,
                )
            } else {
                (blitz_id, registries.of_children(registry))
            };
            for child in children {
                let child_id = materialize_import(doc, document, child, child_registries)?;
                doc.base.mutate().append_children(parent, &[child_id.node]);
            }
            if let Some(shadow_root) = shadow_root {
                materialize_shadow_root(doc, document, blitz_id, shadow_root, registries)?;
            }
            Ok(NodeId {
                document,
                node: blitz_id,
            })
        }
        ImportSnapshot::Text(data) => {
            let blitz_id = doc.create_text(data);
            Ok(NodeId {
                document,
                node: blitz_id,
            })
        }
        ImportSnapshot::Comment(data) => {
            let blitz_id = doc.create_comment(data);
            Ok(NodeId {
                document,
                node: blitz_id,
            })
        }
        ImportSnapshot::DocumentType {
            name,
            public_id,
            system_id,
        } => {
            let blitz_id = doc.create_doctype(name, public_id, system_id);
            Ok(NodeId {
                document,
                node: blitz_id,
            })
        }
        ImportSnapshot::ProcessingInstruction {
            target,
            data,
            attributes,
        } => {
            let text = data.to_string_lossy().into_owned();
            let blitz_id = doc.create_processing_instruction_with_attributes(
                target,
                &text,
                attributes.clone(),
            );
            Ok(NodeId {
                document,
                node: blitz_id,
            })
        }
        ImportSnapshot::CData(data) => {
            let text = data.to_string_lossy().into_owned();
            let blitz_id = doc.create_cdata_section(&text);
            Ok(NodeId {
                document,
                node: blitz_id,
            })
        }
        ImportSnapshot::Fragment(children) => {
            materialize_children(doc, document, children, registries)
        }
    }
}

// https://dom.spec.whatwg.org/#concept-attach-a-shadow-root
fn materialize_shadow_root(
    doc: &mut BlitzDocument,
    document: u32,
    host: blitz_traits::node_id::NodeId,
    ShadowRootSnapshot { init, children }: &ShadowRootSnapshot,
    registries: Registries,
) -> std::result::Result<(), TreeError> {
    let registry = registries.of_shadow_root(init.custom_element_registry);
    let shadow = doc.base.mutate().attach_shadow_root(
        host,
        blitz_dom::ShadowRootInit {
            custom_element_registry: registry,
            ..*init
        },
    );
    let child_registries = registries.of_shadow_children(registry);
    for child in children {
        let child = materialize_import(doc, document, child, child_registries)?;
        doc.base.mutate().append_children(shadow, &[child.node]);
    }
    doc.assign_slottables_for_tree(shadow);
    Ok(())
}

pub fn materialize_children(
    doc: &mut BlitzDocument,
    document: u32,
    snapshots: &[ImportSnapshot],
    registries: Registries,
) -> std::result::Result<NodeId, TreeError> {
    let fragment = doc.create_fragment();
    for snapshot in snapshots {
        let child = materialize_import(doc, document, snapshot, registries)?;
        doc.base.mutate().append_children(fragment, &[child.node]);
    }
    Ok(NodeId {
        document,
        node: fragment,
    })
}

// https://html.spec.whatwg.org/multipage/scripting.html#the-template-element
pub fn lockstep_children(
    from_base: &blitz_dom::BaseDocument,
    from: blitz_traits::node_id::NodeId,
    to_base: &blitz_dom::BaseDocument,
    to: blitz_traits::node_id::NodeId,
) -> Vec<(blitz_traits::node_id::NodeId, blitz_traits::node_id::NodeId)> {
    children_for_walk(from_base, from)
        .into_iter()
        .zip(children_for_walk(to_base, to))
        .collect()
}

fn children_for_walk(
    base: &blitz_dom::BaseDocument,
    id: blitz_traits::node_id::NodeId,
) -> Vec<blitz_traits::node_id::NodeId> {
    let template_contents = base
        .get_node(id)
        .and_then(|node| node.data.downcast_element())
        .filter(|element| crate::dom::tree::is_template_tag(&element.name))
        .and_then(blitz_dom::ElementData::template_contents);
    let mut children: Vec<blitz_traits::node_id::NodeId> = base
        .get_node(template_contents.unwrap_or(id))
        .map_or_default(|node| node.children_iter(base.tree()).collect());
    children.extend(shadow_root(base, id));
    children
}

pub fn detach_for_adopt(doc: &mut BlitzDocument, id: NodeId) -> std::result::Result<(), TreeError> {
    let Some(parent) = doc.base.get_node(id.node).and_then(|node| node.parent) else {
        return Ok(());
    };
    let (previous, next, position) = {
        let node = doc.base.get_node(id.node).ok_or(TreeError::Stale)?;
        let parent_node = doc.base.get_node(parent).ok_or(TreeError::Stale)?;
        let position = if doc.side.ranges.is_empty() {
            0
        } else {
            parent_node
                .index_of_child(doc.base.tree(), id.node)
                .ok_or(TreeError::NotFound)?
        };
        let previous = node.prev_sibling.map(|node| NodeId {
            document: id.document,
            node,
        });
        let next = node.next_sibling.map(|node| NodeId {
            document: id.document,
            node,
        });
        (previous, next, position)
    };
    // https://dom.spec.whatwg.org/#concept-node-adopt
    if !doc.side.ranges.is_empty() {
        let index = u32::try_from(position).unwrap_or(u32::MAX);
        let parent_id = NodeId {
            document: id.document,
            node: parent,
        };
        crate::dom::range::adjust_for_remove(&doc.base, &mut doc.side.ranges, parent_id, index, id);
    }
    crate::dom::forms::select_descendants_leaving(doc, id.node);
    doc.base.mutate().remove_node(id.node);
    doc.record(JournalEntry::ChildList {
        target: NodeId {
            document: id.document,
            node: parent,
        },
        added: Vec::new(),
        removed: vec![id],
        previous,
        next,
    });
    Ok(())
}

pub fn clone_within_document(
    doc: &mut BlitzDocument,
    doc_id: u32,
    id: NodeId,
    depth: CloneDepth,
) -> std::result::Result<NodeId, TreeError> {
    if depth == CloneDepth::Deep {
        let cloned = doc.base.mutate().deep_clone_node(id.node);
        doc.copy_script_started(id.node, cloned);
        return Ok(NodeId {
            document: doc_id,
            node: cloned,
        });
    }
    let snapshot = import_snapshot(doc, id, CloneDepth::Shallow, ShadowRoots::Clonable)
        .ok_or(TreeError::Hierarchy)?;
    let fresh = materialize_import(doc, doc_id, &snapshot, Registries::Copy)?;
    // https://html.spec.whatwg.org/multipage/scripting.html#script-processing-model:cloning-steps
    doc.copy_script_started(id.node, fresh.node);
    Ok(fresh)
}

pub fn adopt_across_store(
    store: &mut DocumentStore,
    parent: NodeId,
    node: NodeId,
) -> Result<NodeId, TreeError> {
    if node.document == parent.document {
        return Ok(node);
    }
    let (snapshot, registries, old_document) = store
        .get(node.document)
        .and_then(|parsed| {
            let snapshot =
                import_snapshot(&parsed.document, node, CloneDepth::Deep, ShadowRoots::All)?;
            let old_document = NodeId {
                document: node.document,
                node: parsed.document.base.root_node().id,
            };
            let registries = Registries::adopt_from(&parsed.document);
            Some((snapshot, registries, old_document))
        })
        .ok_or(TreeError::Hierarchy)?;
    store
        .get_mut(node.document)
        .ok_or(TreeError::Stale)
        .and_then(|parsed| detach_for_adopt(&mut parsed.document, node))?;
    let fresh = {
        let target = store.get_mut(parent.document).ok_or(TreeError::Stale)?;
        let fresh =
            materialize_import(&mut target.document, parent.document, &snapshot, registries)?;
        target.document.journal_adoption(fresh, old_document);
        fresh
    };
    let to_mark = {
        let source = store.get(node.document).ok_or(TreeError::Stale)?;
        let target = store.get(parent.document).ok_or(TreeError::Stale)?;
        let mut to_mark = Vec::new();
        let mut stack = vec![(node.node, fresh.node)];
        while let Some((from, to)) = stack.pop() {
            if source.document.script_already_started(from) {
                to_mark.push(to);
            }
            // https://html.spec.whatwg.org/multipage/scripting.html#the-template-element
            stack.extend(lockstep_children(
                &source.document.base,
                from,
                &target.document.base,
                to,
            ));
        }
        to_mark
    };
    if !to_mark.is_empty() {
        let target = store.get_mut(parent.document).ok_or(TreeError::Stale)?;
        for id in to_mark {
            target.document.mark_script_started(id);
        }
    }
    Ok(fresh)
}
