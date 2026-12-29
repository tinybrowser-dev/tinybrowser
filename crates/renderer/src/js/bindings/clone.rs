use super::{throw_dom, throw_dom_error, world, world_for_node, wrap_new_document};

use crate::dom::adoption::{ShadowRoots, adopt_across_store, import_snapshot, materialize_import};
use crate::dom::custom_element_registry::Registries;
use crate::dom::tree::NodeId;

use crate::dom::adoption::CloneDepth;
use std::cell::RefCell;
use std::rc::Rc;

use crate::js::world::World;
use rquickjs::{Ctx, Exception, Result, Value};

// https://dom.spec.whatwg.org/#concept-node-adopt
pub(crate) fn adopt_across_documents(ctx: &Ctx<'_>, parent: NodeId, node: NodeId) -> Result<()> {
    let source = world_for_node(ctx, node)?;
    let store = world(ctx)?.borrow().runtime.documents.clone();
    let parented = {
        let store = store.borrow();
        if store.owner_document(node) == store.owner_document(parent) {
            return Ok(());
        }
        has_parent(&store, node)
    };
    if parented {
        super::node::core::remove_tree_node(ctx, node)?;
    }
    let adopted = adopt_across_store(&mut store.borrow_mut(), parent, node)
        .map_err(|err| throw_dom_error(ctx, err))?;
    if adopted.is_empty() {
        return Ok(());
    }
    finish_adoption(&source, &adopted);
    // https://html.spec.whatwg.org/multipage/webappapis.html#event-handler-content-attributes
    super::install_parsed_handlers(ctx, node, super::HandlerUpdate::IfAbsent)
}

fn has_parent(store: &crate::documents::DocumentStore, node: NodeId) -> bool {
    store.parsed_of(node).is_some_and(|parsed| {
        parsed
            .base()
            .get_node(node)
            .is_some_and(|node| node.parent.is_some())
    })
}

// https://dom.spec.whatwg.org/#concept-node-adopt — a node keeps its relevant realm and its own state.
pub(crate) fn finish_adoption(source: &Rc<RefCell<World>>, adopted: &[NodeId]) {
    let registry = source.borrow().registry();
    for &node in adopted {
        registry.borrow_mut().stamp_creation_realm(node, source);
        let target = source.borrow().owner_world(node);
        let Some(target) = target else {
            continue;
        };
        if let Some(parsed) = target.borrow().document(node) {
            registry.borrow_mut().attributes.adopt(parsed.base(), node);
        }
        if !Rc::ptr_eq(source, &target) {
            crate::js::events::transfer_node_handlers(source, &target, node);
            source.borrow().transfer_node_state(&target.borrow(), node);
        }
        target.borrow().clear_edit_position(node);
    }
}

// https://dom.spec.whatwg.org/#dom-document-adoptnode
pub(crate) fn adopt_into_document(ctx: &Ctx<'_>, document: NodeId, node: NodeId) -> Result<()> {
    let store = world(ctx)?.borrow().runtime.documents.clone();
    let is_document = store
        .borrow()
        .parsed_of(node)
        .is_some_and(|parsed| parsed.base().root_node().id == node);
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
    let same_document = {
        let store = store.borrow();
        store.owner_document(node) == store.owner_document(document)
    };
    if same_document {
        let parented = has_parent(&store.borrow(), node);
        return if parented {
            super::node::core::remove_tree_node(ctx, node)
        } else {
            Ok(())
        };
    }
    adopt_across_documents(ctx, document, node)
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
        let mut stack = vec![(from, to)];
        while let Some((from_node, to_node)) = stack.pop() {
            pairs.push((from_node, to_node));
            let from_children: Vec<_> = from_parsed
                .base()
                .get_node(from_node)
                .map_or_default(|tree| tree.children_iter(from_parsed.base().tree()).collect());
            let to_children: Vec<_> = to_parsed
                .base()
                .get_node(to_node)
                .map_or_default(|tree| tree.children_iter(to_parsed.base().tree()).collect());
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
            let root = parsed.base().root_node().id;
            parsed.base().get_node(root).map_or_default(|node| {
                node.children_iter(parsed.base().tree())
                    .filter_map(|kid| {
                        import_snapshot(parsed.doc(), kid, CloneDepth::Deep, ShadowRoots::Clonable)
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
    let (font_ctx, documents) = {
        let world = world_rc.borrow();
        (
            world.runtime.font_ctx.clone(),
            std::rc::Rc::clone(&world.runtime.documents),
        )
    };
    let mut documents = documents.borrow_mut();
    let mut parsed = documents.create_script(content_type, font_ctx);
    parsed.xml_document = xml_document;
    parsed.quirks_mode = quirks_mode;
    parsed.document.base.set_custom_element_registry(registry);
    let root = parsed.document.base.root_node_id();
    let mut view = documents.view_mut(&mut parsed);
    for child in &snapshots {
        let child_id = materialize_import(&mut view.doc_mut(), child, Registries::Copy)
            .map_err(|err| throw_dom_error(ctx, err))?;
        view.mutate().append_children(root, &[child_id]);
    }
    drop(documents);
    let clone = wrap_new_document(ctx, parsed)?;
    // https://dom.spec.whatwg.org/#clone-a-single-node
    if let Some(document) = super::host_node_id(ctx, &clone) {
        super::custom_elements::upgrade(ctx, &[document])?;
    }
    Ok(clone)
}
