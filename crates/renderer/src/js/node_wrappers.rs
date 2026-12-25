use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use blitz_dom::NodeData;
use rquickjs::class::{Trace, Tracer};
use rquickjs::{Persistent, Value};
use rustc_hash::FxHashMap;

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
    entries: RefCell<FxHashMap<NodeId, Entry>>,
    pins: RefCell<FxHashMap<NodeId, usize>>,
    next_serial: Cell<u64>,
    released_since_sweep: Cell<usize>,
}

impl NodeWrappers {
    pub(crate) fn new(documents: &Rc<RefCell<DocumentStore>>) -> Rc<Self> {
        Rc::new(Self {
            documents: Rc::clone(documents),
            entries: RefCell::new(FxHashMap::default()),
            pins: RefCell::new(FxHashMap::default()),
            next_serial: Cell::new(0),
            released_since_sweep: Cell::new(0),
        })
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub(crate) fn pin(self: &Rc<Self>, node: NodeId) -> NodePin {
        self.add_pin(node);
        NodePin {
            cache: Rc::downgrade(self),
            node,
        }
    }

    fn add_pin(&self, node: NodeId) {
        *self.pins.borrow_mut().entry(node).or_insert(0) += 1;
    }

    fn release_pin(&self, node: NodeId) {
        let Ok(mut pins) = self.pins.try_borrow_mut() else {
            return;
        };
        if let Some(count) = pins.get_mut(&node) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                pins.remove(&node);
                self.released_since_sweep
                    .set(self.released_since_sweep.get().saturating_add(1));
            }
        }
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    pub(crate) fn live_nodes(&self, out: &mut Vec<NodeId>) {
        out.extend(self.entries.borrow().keys().copied());
        out.extend(self.pins.borrow().keys().copied());
    }

    pub(crate) fn released_since_sweep(&self) -> usize {
        self.released_since_sweep.get()
    }

    pub(crate) fn reset_released_since_sweep(&self) {
        self.released_since_sweep.set(0);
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

    // https://dom.spec.whatwg.org/#garbage-collection — each wrapper of a tree outside a browsing context owns the cache's reference to the next one, so a reference to any of them keeps all of them, and without one the collector frees the whole ring.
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
        let trees = HostingTrees {
            documents: &documents,
        };
        if let Some(next) = trees.next_wrapped(&entries, node)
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
        if released.is_some() {
            self.released_since_sweep
                .set(self.released_since_sweep.get().saturating_add(1));
        }
        drop(released);
    }
}

// https://dom.spec.whatwg.org/#garbage-collection
#[derive(rquickjs::JsLifetime)]
pub(crate) struct NodePin {
    cache: Weak<NodeWrappers>,
    node: NodeId,
}

impl Clone for NodePin {
    fn clone(&self) -> Self {
        if let Some(cache) = self.cache.upgrade() {
            cache.add_pin(self.node);
        }
        Self {
            cache: Weak::clone(&self.cache),
            node: self.node,
        }
    }
}

impl Drop for NodePin {
    fn drop(&mut self) {
        if let Some(cache) = self.cache.upgrade() {
            cache.release_pin(self.node);
        }
    }
}

impl<'js> Trace<'js> for NodePin {
    fn trace<'a>(&self, _tracer: Tracer<'a, 'js>) {}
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

// https://dom.spec.whatwg.org/#concept-tree-host-including-inclusive-ancestor
struct HostingTrees<'a> {
    documents: &'a DocumentStore,
}

impl HostingTrees<'_> {
    fn base(&self, id: NodeId) -> Option<&blitz_dom::BaseDocument> {
        let parsed = self.documents.get(id.document)?;
        Some(&parsed.document.base)
    }

    fn node(&self, id: NodeId) -> Option<&blitz_dom::Node> {
        self.base(id)?.get_node(id.node)
    }

    fn first_child(&self, id: NodeId) -> Option<NodeId> {
        self.node(id)?
            .first_child_id()
            .map(|child| same_document(id, child))
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#template-contents
    fn linked_contents(&self, template: NodeId) -> Option<NodeId> {
        let parsed = self.documents.get(template.document)?;
        parsed.document.template_owner(template.node).map_or_else(
            || {
                template_contents(&parsed.document.base, template.node)
                    .map(|contents| same_document(template, contents))
            },
            |(document, node)| Some(NodeId { document, node }),
        )
    }

    // https://dom.spec.whatwg.org/#concept-documentfragment-host
    fn linked_host(&self, fragment: NodeId) -> Option<NodeId> {
        let NodeData::Fragment { host } = self.node(fragment)?.data else {
            return None;
        };
        if let Some(host) = host {
            return Some(same_document(fragment, host));
        }
        let parsed = self.documents.get(fragment.document)?;
        let (document, node) = parsed.document.template_host()?;
        Some(NodeId { document, node })
    }

    fn contents(&self, template: NodeId) -> Option<NodeId> {
        self.linked_contents(template)
            .filter(|&contents| self.linked_host(contents) == Some(template))
    }

    fn host(&self, fragment: NodeId) -> Option<NodeId> {
        self.linked_host(fragment)
            .filter(|&host| self.linked_contents(host) == Some(fragment))
    }

    fn root(&self, node: NodeId) -> NodeId {
        let mut root = node;
        while let Some(base) = self.base(root) {
            root = same_document(root, shadow_including_root(base, root.node));
            let Some(host) = self.host(root) else {
                break;
            };
            root = host;
        }
        root
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#concept-document-bc
    fn has_browsing_context(&self, root: NodeId) -> bool {
        matches!(
            self.node(root),
            Some(blitz_dom::Node {
                data: NodeData::Document(_),
                ..
            })
        ) && self
            .documents
            .get(root.document)
            .is_some_and(|parsed| !parsed.document.is_without_browsing_context())
    }

    // https://dom.spec.whatwg.org/#concept-shadow-including-tree-order — shadow root, then template contents, then children; the last node leads back to the root.
    fn next(&self, root: NodeId, node: NodeId) -> NodeId {
        if let Some(next) = self
            .base(node)
            .and_then(|base| shadow_root(base, node.node))
            .map(|shadow| same_document(node, shadow))
            .or_else(|| self.contents(node))
            .or_else(|| self.first_child(node))
        {
            return next;
        }
        let mut current = node;
        while current != root {
            let Some(tree) = self.node(current) else {
                break;
            };
            let (parent, inside) = if let NodeData::ShadowRoot { host, .. } = tree.data {
                let host = same_document(current, host);
                (host, self.contents(host).or_else(|| self.first_child(host)))
            } else if let Some(host) = self.host(current) {
                (host, self.first_child(host))
            } else if let Some(parent) = tree.parent {
                let next_sibling = self
                    .base(current)
                    .and_then(|base| tree.forward(base.tree(), 1))
                    .map(|sibling| same_document(current, sibling.id));
                (same_document(current, parent), next_sibling)
            } else {
                break;
            };
            if let Some(next) = inside {
                return next;
            }
            current = parent;
        }
        root
    }

    // https://dom.spec.whatwg.org/#garbage-collection
    fn next_wrapped(&self, entries: &FxHashMap<NodeId, Entry>, node: NodeId) -> Option<NodeId> {
        if self.node(node).is_none() {
            return Some(node);
        }
        let root = self.root(node);
        if self.has_browsing_context(root) {
            return None;
        }
        let mut current = node;
        loop {
            current = self.next(root, current);
            if entries.contains_key(&current) {
                return Some(current);
            }
            if current == node {
                return None;
            }
        }
    }
}

fn same_document(id: NodeId, node: blitz_traits::node_id::NodeId) -> NodeId {
    NodeId {
        document: id.document,
        node,
    }
}
