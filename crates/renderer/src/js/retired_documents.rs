// https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-document — destroying a document keeps its node tree, and https://dom.spec.whatwg.org/#garbage-collection lets the tree go when no script can reach it

use std::cell::RefCell;
use std::collections::HashSet;
use std::rc::Rc;

use crate::js::bindings::forget_dropped_worlds;
use crate::js::node_wrappers::NodeWrappers;

use super::world::{DocumentEnvironment, RealmRegistry, World};

// https://dom.spec.whatwg.org/#garbage-collection — UA-defined: a collection walks the whole script heap, so many small documents share one
const RETIRED_NODES_PER_COLLECTION: usize = 16 * 1024;
// https://dom.spec.whatwg.org/#garbage-collection — UA-defined: the global object, the prototypes and the scripts of a closed window weigh as much as this many nodes
const NODES_PER_WINDOW: usize = 512;

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#window
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum WindowFate {
    Closes,
    Stays,
}

struct RetiredDocuments {
    world: Rc<RefCell<World>>,
    documents: Vec<u32>,
    nodes: usize,
}

#[derive(Default)]
pub(crate) struct Retired {
    entries: Vec<RetiredDocuments>,
    nodes_after_collection: usize,
}

impl Retired {
    fn nodes(&self) -> usize {
        self.entries
            .iter()
            .map(|entry| entry.nodes + NODES_PER_WINDOW)
            .sum()
    }

    pub(crate) fn needs_collection(&self) -> bool {
        self.nodes() >= RETIRED_NODES_PER_COLLECTION.max(self.nodes_after_collection * 2)
    }
}

impl World {
    // https://html.spec.whatwg.org/multipage/webappapis.html#realms-settings-objects-global-objects — only a realm that is still in use can hold a node of another document
    fn script_can_hold_nodes(&self) -> bool {
        self.realm_context.is_some()
            || self
                .runtime
                .registry
                .borrow()
                .all_live_worlds()
                .iter()
                .any(|world| {
                    world
                        .try_borrow()
                        .is_ok_and(|world| world.realm_context.is_some())
                })
    }

    // https://html.spec.whatwg.org/multipage/document-lifecycle.html#destroy-a-document — returns the world of the documents that stay because script holds one of them, or can hold a function of the window that closes
    pub(crate) fn release_documents(
        &mut self,
        released: Vec<u32>,
        window: WindowFate,
    ) -> Option<Rc<RefCell<Self>>> {
        let left = self.doc.borrow_mut().left.take();
        if released.is_empty() {
            return None;
        }
        let held = self.script_can_hold_nodes()
            && (window == WindowFate::Closes || {
                let documents: HashSet<u32> = released.iter().copied().collect();
                let live = documents_with_wrappers(&self.runtime.registry, &self.runtime.wrappers);
                !live.is_disjoint(&documents)
            });
        if !held {
            for document in released {
                self.remove_document(document);
            }
            return None;
        }
        let left = left.unwrap_or_else(|| self.doc().environment());
        let world = Rc::new(RefCell::new(self.windowless(left)));
        let mut nodes = 0;
        for document in &released {
            nodes += self.move_document(*document, &world);
        }
        let mut registry = self.runtime.registry.borrow_mut();
        registry.expect_collection();
        registry.retired.entries.push(RetiredDocuments {
            world: Rc::clone(&world),
            documents: released,
            nodes,
        });
        Some(world)
    }

    // https://html.spec.whatwg.org/multipage/document-sequences.html#concept-document-bc — the frame of this world is in no tree, so nothing its scripts do reaches the page that took the window over
    fn windowless(&self, left: DocumentEnvironment) -> Self {
        let frame = self.runtime.shared.lock().allocate_frame();
        let (init_scripts, bindings) = {
            let win = self.win();
            (Rc::clone(&win.init_scripts), Rc::clone(&win.bindings))
        };
        let world = Self::new(
            left.url.clone(),
            frame,
            &self.runtime,
            init_scripts,
            bindings,
        );
        world.doc_mut().enter(left);
        world
    }

    fn move_document(&self, document: u32, world: &Rc<RefCell<Self>>) -> usize {
        let active = self.doc().document == Some(document);
        let nodes = {
            let mut documents = self.runtime.documents.borrow_mut();
            let nodes = documents.document_nodes(document);
            let Some(mut parsed) = documents.parsed_mut(document) else {
                return 0;
            };
            if active {
                parsed.parsed.url = Some(world.borrow().doc().document_url.to_string());
            }
            parsed.parsed.document.mark_without_browsing_context();
            parsed.doc_mut().drop_rendering_state();
            nodes
        };
        {
            let world = world.borrow();
            let mut target = world.doc_mut();
            target.owned.insert(document);
            let mut source = self.doc_mut();
            for node in &nodes {
                source.state.transfer_node(&mut target.state, *node);
            }
        }
        let mut registry = self.runtime.registry.borrow_mut();
        registry.insert_document(document, world);
        registry.forget_frame_document(&self.runtime.documents.borrow(), document);
        nodes.len()
    }
}

fn documents_with_wrappers(
    registry: &Rc<RefCell<RealmRegistry>>,
    wrappers: &NodeWrappers,
) -> HashSet<u32> {
    let mut nodes = Vec::new();
    wrappers.live_nodes(&mut nodes);
    for isolated in registry.borrow_mut().isolated_wrappers() {
        isolated.live_nodes(&mut nodes);
    }
    let documents = wrappers.documents().borrow();
    nodes
        .into_iter()
        .filter_map(|node| documents.owner_document(node))
        .collect()
}

// https://dom.spec.whatwg.org/#garbage-collection — runs after the script heap was collected, which released the wrappers no script can reach
pub(crate) fn reclaim_retired_documents(
    registry: &Rc<RefCell<RealmRegistry>>,
    wrappers: &NodeWrappers,
) {
    let entries = std::mem::take(&mut registry.borrow_mut().retired.entries);
    if entries.is_empty() {
        return;
    }
    let live = documents_with_wrappers(registry, wrappers);
    let (kept, dead): (Vec<_>, Vec<_>) = entries.into_iter().partition(|entry| {
        entry.world.borrow().closed_window.strong_count() > 0
            || entry.documents.iter().any(|id| live.contains(id))
    });
    remove_documents(dead);
    let mut borrowed = registry.borrow_mut();
    borrowed.retired.entries.extend(kept);
    let nodes = borrowed.retired.nodes();
    borrowed.retired.nodes_after_collection = nodes;
}

// https://dom.spec.whatwg.org/#garbage-collection — a world owns a handle of the registry, so the registry gives up the worlds it holds when nothing else uses them
pub(crate) fn forget_retired_documents(registry: &Rc<RefCell<RealmRegistry>>) {
    let retired = std::mem::take(&mut registry.borrow_mut().retired);
    remove_documents(retired.entries);
}

fn remove_documents(entries: Vec<RetiredDocuments>) {
    for entry in entries {
        let mut world = entry.world.borrow_mut();
        for document in &entry.documents {
            world.remove_document(*document);
        }
    }
    forget_dropped_worlds();
}

pub(crate) fn retired_worlds_are_the_last(registry: &RealmRegistry) -> bool {
    let retired: HashSet<usize> = registry
        .retired
        .entries
        .iter()
        .map(|entry| Rc::as_ptr(&entry.world) as usize)
        .collect();
    registry
        .all_live_worlds()
        .iter()
        .all(|world| retired.contains(&(Rc::as_ptr(world) as usize)))
}
