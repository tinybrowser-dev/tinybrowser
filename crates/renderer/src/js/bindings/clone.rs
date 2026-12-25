use super::{throw_dom, throw_dom_error, world, world_for_node, wrap_new_document};

use crate::dom::adoption::{ShadowRoots, adopt_across_store, import_snapshot, materialize_import};
use crate::dom::custom_element_registry::Registries;
use crate::dom::tree::NodeId;

use crate::dom::adoption::CloneDepth;
use rquickjs::{Ctx, Exception, Result, Value};

// https://dom.spec.whatwg.org/#concept-node-adopt
pub(crate) fn adopt_across_documents(
    ctx: &Ctx<'_>,
    parent: NodeId,
    node: NodeId,
) -> Result<NodeId> {
    if node.document == parent.document {
        return Ok(node);
    }
    // https://dom.spec.whatwg.org/#concept-node-adopt
    let store = world(ctx)?.borrow().runtime.documents.clone();
    let fresh = adopt_across_store(&mut store.borrow_mut(), parent, node)
        .map_err(|err| throw_dom_error(ctx, err))?;
    retarget_adopted_subtree(ctx, node, fresh)?;
    // https://html.spec.whatwg.org/multipage/webappapis.html#event-handler-content-attributes
    super::install_parsed_handlers(ctx, fresh, super::HandlerUpdate::IfAbsent)?;
    Ok(fresh)
}

// https://dom.spec.whatwg.org/#dom-document-adoptnode
pub(crate) fn adopt_into_document(ctx: &Ctx<'_>, document: NodeId, node: NodeId) -> Result<NodeId> {
    let store = world(ctx)?.borrow().runtime.documents.clone();
    let is_document = store
        .borrow()
        .get(node.document)
        .is_some_and(|parsed| parsed.document.base.root_node().id == node.node);
    if is_document {
        return Err(throw_dom(
            ctx,
            "NotSupportedError",
            "cannot adopt a document",
        ));
    }
    if super::node_is_shadow_root(ctx, node)? {
        // https://dom.spec.whatwg.org/#dom-document-adoptnode
        return Err(throw_dom(
            ctx,
            "HierarchyRequestError",
            "cannot adopt a shadow root",
        ));
    }
    if node.document == document.document {
        store
            .borrow_mut()
            .get_mut(node.document)
            .ok_or_else(|| Exception::throw_type(ctx, "no document"))
            .and_then(|parsed| {
                crate::dom::adoption::detach_for_adopt(&mut parsed.document, node)
                    .map_err(|err| throw_dom_error(ctx, err))
            })?;
        return Ok(node);
    }
    adopt_across_documents(ctx, document, node)
}

fn retarget_adopted_subtree(ctx: &Ctx<'_>, from: NodeId, to: NodeId) -> Result<()> {
    let mut stack = vec![(from, to)];
    let mut adopted = Vec::new();
    while let Some((from, to)) = stack.pop() {
        adopted.push((from, to));
        super::retarget_wrapper(ctx, from, to)?;
        // https://dom.spec.whatwg.org/#concept-node-adopt
        if let (Ok(from_owner), Ok(to_owner)) = (world_for_node(ctx, from), world_for_node(ctx, to))
        {
            crate::js::events::transfer_node_handlers(&from_owner, from, &to_owner, to);
        }
        if let (Ok(from_owner), Ok(to_owner)) = (world_for_node(ctx, from), world_for_node(ctx, to))
        {
            if std::rc::Rc::ptr_eq(&from_owner, &to_owner) {
                let world = from_owner.borrow();
                let mut doc = world.doc_mut();
                if let Some(slot) = doc.state.nonce_slots.remove(&from) {
                    doc.state.nonce_slots.insert(to, slot);
                }
                if let Some(control) = doc.state.controls.remove(&from) {
                    doc.state.controls.insert(to, control);
                    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#the-constraint-validation-api
                    if let Some(control) = doc.state.controls.get_mut(&to) {
                        control.clear_edit_position();
                    }
                }
            } else {
                let slot = from_owner
                    .borrow()
                    .doc_mut()
                    .state
                    .nonce_slots
                    .remove(&from);
                if let Some(slot) = slot {
                    to_owner
                        .borrow()
                        .doc_mut()
                        .state
                        .nonce_slots
                        .insert(to, slot);
                }
                let control = from_owner.borrow().doc_mut().state.controls.remove(&from);
                if let Some(control) = control {
                    let target = to_owner.borrow();
                    let mut doc = target.doc_mut();
                    doc.state.controls.insert(to, control);
                    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#the-constraint-validation-api
                    if let Some(control) = doc.state.controls.get_mut(&to) {
                        control.clear_edit_position();
                    }
                }
            }
        }
        let contents = |id: NodeId| {
            world_for_node(ctx, id).ok().and_then(|owner| {
                let owner = owner.borrow();
                owner.document(id).and_then(|parsed| {
                    crate::dom::tree::template_contents(&parsed.document.base, id.node).map(
                        |fragment| NodeId {
                            document: id.document,
                            node: fragment,
                        },
                    )
                })
            })
        };
        if let Some(from_contents) = contents(from)
            && let Some(to_contents) = contents(to)
        {
            super::retarget_wrapper(ctx, from_contents, to_contents)?;
        }
        let from_children = adopted_children(ctx, from)?;
        let to_children = adopted_children(ctx, to)?;
        if from_children.len() == to_children.len() {
            stack.extend(from_children.into_iter().zip(to_children));
        }
    }
    // https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#reflecting-content-attributes-in-idl-attributes:element
    if let Ok(owner) = world(ctx) {
        let store = owner.borrow().runtime.documents.clone();
        if let Ok(mut documents) = store.try_borrow_mut() {
            documents.retarget_element_references(&adopted);
            // https://dom.spec.whatwg.org/#shadow-tree-slots
            documents.retarget_slots(&adopted);
        }
    }
    Ok(())
}

fn adopted_children(ctx: &Ctx<'_>, id: NodeId) -> Result<Vec<NodeId>> {
    let owner = world_for_node(ctx, id)?;
    let owner = owner.borrow();
    let Some(parsed) = owner.document(id) else {
        return Err(Exception::throw_type(ctx, "no document"));
    };
    let Some(node) = parsed.document.base.get_node(id.node) else {
        return Ok(Vec::new());
    };
    let base = &parsed.document.base;
    let container = crate::dom::tree::template_contents(base, id.node).unwrap_or(node.id);
    let mut children = crate::dom::tree::child_ids(base, id.document, container);
    // https://dom.spec.whatwg.org/#concept-shadow-including-inclusive-descendant
    children.extend(
        crate::dom::tree::shadow_root(base, id.node).map(|shadow| NodeId {
            document: id.document,
            node: shadow,
        }),
    );
    Ok(children)
}

// https://html.spec.whatwg.org/multipage/urls-and-fetching.html#nonce-attributes
pub(crate) fn copy_nonce_subtree(
    owner: &std::rc::Rc<std::cell::RefCell<crate::js::world::World>>,
    from: NodeId,
    to: NodeId,
) {
    let pairs: Vec<(NodeId, NodeId)> = {
        let world = owner.borrow();
        let (Some(from_parsed), Some(to_parsed)) = (world.document(from), world.document(to))
        else {
            return;
        };
        let mut pairs = Vec::new();
        let mut stack = vec![(from.node, to.node)];
        while let Some((from_node, to_node)) = stack.pop() {
            pairs.push((
                NodeId {
                    document: from.document,
                    node: from_node,
                },
                NodeId {
                    document: to.document,
                    node: to_node,
                },
            ));
            let from_children: Vec<_> = from_parsed
                .document
                .base
                .get_node(from_node)
                .map_or_default(|tree| {
                    tree.children_iter(from_parsed.document.base.tree())
                        .collect()
                });
            let to_children: Vec<_> =
                to_parsed
                    .document
                    .base
                    .get_node(to_node)
                    .map_or_default(|tree| {
                        tree.children_iter(to_parsed.document.base.tree()).collect()
                    });
            if from_children.len() == to_children.len() {
                stack.extend(from_children.into_iter().zip(to_children));
            }
        }
        pairs
    };
    let world = owner.borrow();
    let mut doc = world.doc_mut();
    for (from_id, to_id) in pairs {
        if let Some(slot) = doc.state.nonce_slots.get(&from_id).cloned() {
            doc.state.nonce_slots.insert(to_id, slot);
        }
    }
}

// https://dom.spec.whatwg.org/#concept-node-clone
pub(crate) fn clone_document<'js>(
    ctx: &Ctx<'js>,
    id: NodeId,
    depth: CloneDepth,
) -> Result<Value<'js>> {
    let world_rc = world(ctx)?;
    let (content_type, xml_document, quirks_mode, registry, snapshots) = {
        let world = world_rc.borrow();
        let Some(parsed) = world.document(id) else {
            return Err(Exception::throw_type(ctx, "no document"));
        };
        let snapshots = if depth == CloneDepth::Deep {
            let root = parsed.document.base.root_node().id;
            parsed.document.base.get_node(root).map_or_default(|node| {
                node.children_iter(parsed.document.base.tree())
                    .filter_map(|kid| {
                        import_snapshot(
                            &parsed.document,
                            NodeId {
                                document: id.document,
                                node: kid,
                            },
                            CloneDepth::Deep,
                            ShadowRoots::Clonable,
                        )
                    })
                    .collect::<Vec<_>>()
            })
        } else {
            Vec::new()
        };
        (
            parsed.content_type,
            parsed.xml_document,
            parsed.quirks_mode,
            parsed.document.base.custom_element_registry(),
            snapshots,
        )
    };
    let font_ctx = world(ctx)?.borrow().runtime.font_ctx.clone();
    let mut parsed = crate::Parsed::script(content_type, font_ctx);
    parsed.xml_document = xml_document;
    parsed.quirks_mode = quirks_mode;
    parsed.document.base.set_custom_element_registry(registry);
    let root = parsed.document.base.root_node().id;
    for child in &snapshots {
        let child_id = materialize_import(&mut parsed.document, 0, child, Registries::Copy)
            .map_err(|err| throw_dom_error(ctx, err))?;
        parsed
            .document
            .base
            .mutate()
            .append_children(root, &[child_id.node]);
    }
    let clone = wrap_new_document(ctx, parsed)?;
    // https://dom.spec.whatwg.org/#clone-a-single-node
    if let Some(document) = super::host_node_id(ctx, &clone) {
        super::custom_elements::upgrade(ctx, &[document])?;
    }
    Ok(clone)
}
