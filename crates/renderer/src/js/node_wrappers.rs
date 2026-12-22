use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use blitz_dom::NodeData;
use rquickjs::class::{Trace, Tracer};
use rquickjs::{Persistent, Value};

use crate::documents::DocumentStore;
use crate::dom::tree::{NodeId, shadow_including_root, shadow_root, template_contents};

type SavedWrapper = Persistent<Value<'static>>;

struct Entry {
    serial: u64,
    wrapper: SavedWrapper,
}

// https://webidl.spec.whatwg.org/#js-platform-objects — a platform object keeps its identity while its node can be reached, so the cache owns every wrapper.
pub(crate) struct NodeWrappers {
    documents: Rc<RefCell<DocumentStore>>,
    entries: RefCell<HashMap<NodeId, Entry>>,
    next_serial: Cell<u64>,
}

impl NodeWrappers {
    pub(crate) fn new(documents: &Rc<RefCell<DocumentStore>>) -> Rc<Self> {
        Rc::new(Self {
            documents: Rc::clone(documents),
            entries: RefCell::new(HashMap::new()),
            next_serial: Cell::new(0),
        })
    }

    pub(crate) fn issue_slot(self: &Rc<Self>) -> WrapperSlot {
        let serial = self.next_serial.get();
        self.next_serial.set(serial.wrapping_add(1));
        WrapperSlot {
            cache: Rc::downgrade(self),
            serial,
        }
    }

    pub(crate) fn get(&self, node: NodeId) -> Option<SavedWrapper> {
        self.entries
            .borrow()
            .get(&node)
            .map(|entry| entry.wrapper.clone())
    }

    pub(crate) fn insert(&self, node: NodeId, serial: u64, wrapper: SavedWrapper) {
        let replaced = self
            .entries
            .borrow_mut()
            .insert(node, Entry { serial, wrapper });
        drop(replaced);
    }

    // https://dom.spec.whatwg.org/#concept-node-adopt
    pub(crate) fn rekey(&self, from: NodeId, to: NodeId) {
        let replaced = {
            let mut entries = self.entries.borrow_mut();
            entries
                .remove(&from)
                .and_then(|entry| entries.insert(to, entry))
        };
        drop(replaced);
    }

    pub(crate) fn retain(&self, mut keep: impl FnMut(NodeId) -> bool) {
        let released: Vec<Entry> = self
            .entries
            .borrow_mut()
            .extract_if(|&node, _| !keep(node))
            .map(|(_, entry)| entry)
            .collect();
        drop(released);
    }

    pub(crate) fn clear(&self) {
        let released = std::mem::take(&mut *self.entries.borrow_mut());
        drop(released);
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.borrow().len()
    }

    // https://dom.spec.whatwg.org/#garbage-collection — each wrapper of a detached tree owns the cache's reference to the next one, so a reference to any of them keeps all of them, and without one the collector frees the whole ring.
    fn trace(&self, node: NodeId, serial: u64, tracer: Tracer<'_, '_>) {
        let (Ok(documents), Ok(entries)) =
            (self.documents.try_borrow(), self.entries.try_borrow_mut())
        else {
            return;
        };
        if entries
            .get(&node)
            .is_none_or(|entry| entry.serial != serial)
        {
            return;
        }
        if let Some(next) = next_wrapped_in_detached_tree(&documents, &entries, node)
            && let Some(entry) = entries.get(&next)
        {
            entry.wrapper.trace(tracer);
        }
    }

    fn release(&self, node: NodeId, serial: u64) {
        let released = self.entries.try_borrow_mut().ok().and_then(|mut entries| {
            entries
                .get(&node)
                .is_some_and(|entry| entry.serial == serial)
                .then(|| entries.remove(&node))
                .flatten()
        });
        drop(released);
    }
}

#[derive(rquickjs::JsLifetime)]
pub(crate) struct WrapperSlot {
    cache: Weak<NodeWrappers>,
    serial: u64,
}

impl WrapperSlot {
    pub(crate) fn serial(&self) -> u64 {
        self.serial
    }

    pub(crate) fn trace(&self, node: NodeId, tracer: Tracer<'_, '_>) {
        if let Some(cache) = self.cache.upgrade() {
            cache.trace(node, self.serial, tracer);
        }
    }

    pub(crate) fn release(&self, node: NodeId) {
        if let Some(cache) = self.cache.upgrade() {
            cache.release(node, self.serial);
        }
    }
}

fn next_wrapped_in_detached_tree(
    documents: &DocumentStore,
    entries: &HashMap<NodeId, Entry>,
    node: NodeId,
) -> Option<NodeId> {
    let Some(parsed) = documents
        .get(node.document)
        .filter(|parsed| parsed.document.base.get_node(node.node).is_some())
    else {
        return Some(node);
    };
    // https://html.spec.whatwg.org/multipage/scripting.html#template-contents — a template in another document reaches these nodes.
    if parsed.document.template_host().is_some() {
        return None;
    }
    let base = &parsed.document.base;
    let root = hosting_root(base, node.node);
    if matches!(base.get_node(root)?.data, NodeData::Document(_)) {
        return None;
    }
    let mut current = node.node;
    loop {
        current = next_in_tree(base, root, current);
        let candidate = NodeId {
            document: node.document,
            node: current,
        };
        if entries.contains_key(&candidate) {
            return Some(candidate);
        }
        if current == node.node {
            return None;
        }
    }
}

type BlitzId = blitz_traits::node_id::NodeId;

// https://dom.spec.whatwg.org/#concept-tree-host-including-inclusive-ancestor
fn hosting_root(base: &blitz_dom::BaseDocument, node: BlitzId) -> BlitzId {
    let mut root = shadow_including_root(base, node);
    while let Some(host) = fragment_host(base, root) {
        root = shadow_including_root(base, host);
    }
    root
}

// https://html.spec.whatwg.org/multipage/scripting.html#template-contents
fn fragment_host(base: &blitz_dom::BaseDocument, node: BlitzId) -> Option<BlitzId> {
    match base.get_node(node)?.data {
        NodeData::Fragment { host } => {
            host.filter(|&host| template_contents(base, host) == Some(node))
        }
        _ => None,
    }
}

// https://dom.spec.whatwg.org/#concept-shadow-including-tree-order — shadow root, then template contents, then children; the last node leads back to the root.
fn next_in_tree(base: &blitz_dom::BaseDocument, root: BlitzId, node: BlitzId) -> BlitzId {
    let first_child = |id: BlitzId| {
        base.get_node(id)
            .and_then(|node| node.children.first().copied())
    };
    if let Some(next) = shadow_root(base, node)
        .or_else(|| template_contents(base, node))
        .or_else(|| first_child(node))
    {
        return next;
    }
    let mut current = node;
    while current != root {
        let Some(tree) = base.get_node(current) else {
            break;
        };
        let (host, inside) = if let NodeData::ShadowRoot { host, .. } = tree.data {
            (
                host,
                template_contents(base, host).or_else(|| first_child(host)),
            )
        } else if let Some(host) = fragment_host(base, current) {
            (host, first_child(host))
        } else if let Some(parent) = tree.parent {
            (parent, tree.forward(1).map(|sibling| sibling.id))
        } else {
            break;
        };
        if let Some(next) = inside {
            return next;
        }
        current = host;
    }
    root
}
