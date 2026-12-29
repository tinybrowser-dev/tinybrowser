use super::host::NodeReference;
use super::node::core::{
    apply_inserted, insert_tree_node, insertion_tree_nodes, remove_tree_node, replace_tree_node,
};
use super::{live_collection, world, world_for_node, wrap_node};

use rquickjs::{
    Atom, Class, Ctx, Exception, Function, Object, Result, Value,
    class::{ExoticSetResult, Trace},
    object::Property,
};

use crate::dom::forms::{effective_selected_options, select_options};
use crate::dom::insertion::place_journaled;
use crate::dom::tree::{NodeId, attr, html_namespace, is_element};
use crate::js::world::Handle;
use crate::names::qualified_name_eq;
use layout::NodeData;
use markup5ever::{LocalName, QualName};
use std::collections::HashSet;

#[derive(Trace, rquickjs::JsLifetime)]
pub(crate) enum CollectionKind {
    Children,
    ElementChildren,
    // https://dom.spec.whatwg.org/#concept-getelementsbytagname
    ElementsByTag { name: String, html_document: bool },
    ElementsByTagNs { namespace: String, local: String },
    ElementsByClass(String),
    ElementsByName(String),
    SelectOptions,
    // https://html.spec.whatwg.org/multipage/form-elements.html#dom-datalist-options
    DataListOptions,
    SelectedOptions,
    WindowNamed(String),
    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-nameditem
    DocumentNamed(String),
    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-scripts
    HtmlScripts,
    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-links
    HtmlLinks,
    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-images
    HtmlImages,
    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-forms
    HtmlForms,
    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-embeds
    HtmlEmbeds,
    // https://html.spec.whatwg.org/multipage/tables.html#dom-table-tbodies
    TableBodies,
    // https://html.spec.whatwg.org/multipage/tables.html#dom-table-rows
    TableRows,
    // https://html.spec.whatwg.org/multipage/tables.html#dom-tbody-rows
    TableSectionRows,
    // https://html.spec.whatwg.org/multipage/tables.html#dom-tr-cells
    TableRowCells,
    Static(Vec<Handle>),
}

#[derive(Trace, rquickjs::JsLifetime)]
pub(crate) struct CollectionQuery {
    pub(crate) scope: Handle,
    pub(crate) kind: CollectionKind,
    _scope_pin: crate::js::node_wrappers::NodePin,
    // https://dom.spec.whatwg.org/#concept-collection
    #[qjs(skip_trace)]
    cache: std::cell::RefCell<Option<CollectionCache>>,
}

struct CollectionCache {
    document: u32,
    node: NodeId,
    generation: u64,
    nodes: usize,
    ids: std::rc::Rc<Vec<NodeId>>,
}

impl CollectionQuery {
    pub(crate) fn new(
        scope: Handle,
        kind: CollectionKind,
        scope_pin: crate::js::node_wrappers::NodePin,
    ) -> Self {
        Self {
            scope,
            kind,
            _scope_pin: scope_pin,
            cache: std::cell::RefCell::new(None),
        }
    }

    fn ids(&self, ctx: &Ctx<'_>) -> std::rc::Rc<Vec<NodeId>> {
        // https://dom.spec.whatwg.org/#concept-collection
        // https://html.spec.whatwg.org/multipage/nav-history-apis.html#named-access-on-the-window-object
        if matches!(
            &self.kind,
            CollectionKind::Static(_)
                | CollectionKind::SelectedOptions
                | CollectionKind::WindowNamed(_)
        ) {
            return std::rc::Rc::new(query_ids(ctx, self.scope.0, &self.kind));
        }
        let scope = self.scope.0;
        let Some(owner) = super::owning_world(ctx, scope) else {
            return std::rc::Rc::new(Vec::new());
        };
        let owner = owner.borrow();
        let Some(parsed) = owner.document(scope) else {
            return std::rc::Rc::new(Vec::new());
        };
        let generation = parsed.document.side.mutation_generation;
        let nodes = parsed.base().tree().document_node_count(parsed.id);
        let document = parsed.id;
        if let Some(cache) = self.cache.borrow().as_ref()
            && cache.document == document
            && cache.node == scope
            && cache.generation == generation
            && cache.nodes == nodes
        {
            return std::rc::Rc::clone(&cache.ids);
        }
        drop(parsed);
        drop(owner);
        let ids = std::rc::Rc::new(query_ids(ctx, scope, &self.kind));
        *self.cache.borrow_mut() = Some(CollectionCache {
            document,
            node: scope,
            generation,
            nodes,
            ids: std::rc::Rc::clone(&ids),
        });
        ids
    }

    fn item<'js>(&self, ctx: &Ctx<'js>, index: usize) -> Result<Value<'js>> {
        let id = match &self.kind {
            CollectionKind::Static(handles) => {
                if super::owning_world(ctx, self.scope.0).is_none() {
                    return Ok(Value::new_null(ctx.clone()));
                }
                handles.get(index).map(|handle| handle.0)
            }
            CollectionKind::Children
            | CollectionKind::ElementChildren
            | CollectionKind::ElementsByTag { .. }
            | CollectionKind::ElementsByTagNs { .. }
            | CollectionKind::ElementsByClass(_)
            | CollectionKind::ElementsByName(_)
            | CollectionKind::SelectOptions
            | CollectionKind::DataListOptions
            | CollectionKind::SelectedOptions
            | CollectionKind::WindowNamed(_)
            | CollectionKind::DocumentNamed(_)
            | CollectionKind::HtmlScripts
            | CollectionKind::HtmlLinks
            | CollectionKind::HtmlImages
            | CollectionKind::HtmlForms
            | CollectionKind::HtmlEmbeds
            | CollectionKind::TableBodies
            | CollectionKind::TableRows
            | CollectionKind::TableSectionRows
            | CollectionKind::TableRowCells => self.ids(ctx).get(index).copied(),
        };
        match id {
            Some(id) => wrap_node(ctx, id),
            None => Ok(Value::new_null(ctx.clone())),
        }
    }
}

pub(crate) fn collection_ids(ctx: &Ctx<'_>, scope: NodeId, kind: &CollectionKind) -> Vec<NodeId> {
    query_ids(ctx, scope, kind)
}

fn query_ids(ctx: &Ctx<'_>, scope: NodeId, kind: &CollectionKind) -> Vec<NodeId> {
    let Some(owner) = super::owning_world(ctx, scope) else {
        return Vec::new();
    };
    let owner = owner.borrow();
    if matches!(kind, CollectionKind::SelectedOptions) {
        let Some(mut parsed) = owner.document_mut(scope) else {
            return Vec::new();
        };
        return effective_selected_options(&mut parsed.view_mut(), scope);
    }
    let Some(parsed) = owner.document(scope) else {
        return Vec::new();
    };
    let base = parsed.base();
    match kind {
        CollectionKind::Children => crate::dom::tree::child_ids(base, scope),
        CollectionKind::ElementChildren => crate::dom::tree::child_ids(base, scope)
            .into_iter()
            .filter(|kid| is_element(base, *kid))
            .collect(),
        CollectionKind::ElementsByTag {
            name,
            html_document,
        } => collect_by_tag(base, scope, name, *html_document),
        CollectionKind::ElementsByTagNs { namespace, local } => {
            collect_by_tag_ns(base, scope, namespace, local)
        }
        CollectionKind::ElementsByClass(names) => collect_by_class(
            base,
            scope,
            names,
            parsed.quirks_mode == markup5ever::interface::QuirksMode::Quirks,
        ),
        CollectionKind::ElementsByName(name) => collect_by_name(base, scope, name),
        CollectionKind::SelectOptions => select_options(base, scope),
        CollectionKind::DataListOptions => collect_html_descendants(parsed.doc(), scope, "option"),
        CollectionKind::SelectedOptions => Vec::new(),
        CollectionKind::WindowNamed(name) => collect_window_named(&owner, base, scope, name),
        CollectionKind::DocumentNamed(name) => collect_document_named(base, scope, name),
        CollectionKind::HtmlScripts => collect_html_scripts(parsed.doc(), scope),
        CollectionKind::HtmlLinks => collect_html_links(parsed.doc(), scope),
        CollectionKind::HtmlImages => collect_html_descendants(parsed.doc(), scope, "img"),
        CollectionKind::HtmlForms => collect_html_descendants(parsed.doc(), scope, "form"),
        CollectionKind::HtmlEmbeds => collect_html_descendants(parsed.doc(), scope, "embed"),
        CollectionKind::TableBodies => table_bodies(base, scope),
        CollectionKind::TableRows => table_rows(base, scope),
        CollectionKind::TableSectionRows => table_section_rows(base, scope),
        CollectionKind::TableRowCells => table_row_cells(base, scope),
        CollectionKind::Static(handles) => handles.iter().map(|handle| handle.0).collect(),
    }
}

// https://html.spec.whatwg.org/multipage/dom.html#dom-document-scripts
fn collect_html_scripts(doc: crate::documents::WebDocRef<'_>, scope: NodeId) -> Vec<NodeId> {
    let mut order = Vec::new();
    let mut stack: Vec<NodeId> = doc
        .base()
        .get_node(scope)
        .map_or_default(|node| node.children_iter(doc.base().tree()).rev().collect());
    while let Some(id) = stack.pop() {
        if crate::dom::tree::is_html_element(doc.base(), id, "script")
            && script_is_in_document(doc, id)
        {
            order.push(id);
        }
        if let Some(node) = doc.base().get_node(id) {
            stack.extend(node.children_iter(doc.base().tree()).rev());
        }
    }
    order
}

// https://html.spec.whatwg.org/multipage/dom.html#dom-document-links
fn collect_html_links(doc: crate::documents::WebDocRef<'_>, scope: NodeId) -> Vec<NodeId> {
    let mut order = Vec::new();
    let mut stack: Vec<NodeId> = doc
        .base()
        .get_node(scope)
        .map_or_default(|node| node.children_iter(doc.base().tree()).rev().collect());
    while let Some(id) = stack.pop() {
        let is_link = crate::dom::tree::is_html_element(doc.base(), id, "a")
            || crate::dom::tree::is_html_element(doc.base(), id, "area");
        if is_link && crate::dom::tree::attr(doc.base(), id, "href").is_some() {
            order.push(id);
        }
        if let Some(node) = doc.base().get_node(id) {
            stack.extend(node.children_iter(doc.base().tree()).rev());
        }
    }
    order
}

// https://html.spec.whatwg.org/multipage/dom.html#dom-document-images
// https://html.spec.whatwg.org/multipage/dom.html#dom-document-forms
fn collect_html_descendants(
    doc: crate::documents::WebDocRef<'_>,
    scope: NodeId,
    local: &str,
) -> Vec<NodeId> {
    let mut order = Vec::new();
    let mut stack: Vec<NodeId> = doc
        .base()
        .get_node(scope)
        .map_or_default(|node| node.children_iter(doc.base().tree()).rev().collect());
    while let Some(id) = stack.pop() {
        if crate::dom::tree::is_html_element(doc.base(), id, local) {
            order.push(id);
        }
        if let Some(node) = doc.base().get_node(id) {
            stack.extend(node.children_iter(doc.base().tree()).rev());
        }
    }
    order
}

// https://html.spec.whatwg.org/multipage/dom.html#dom-document-scripts
// https://dom.spec.whatwg.org/#connected
fn script_is_in_document(doc: crate::documents::WebDocRef<'_>, mut id: NodeId) -> bool {
    if !doc
        .base()
        .get_node(id)
        .is_some_and(|node| node.flags.is_in_document())
    {
        return false;
    }
    let root = doc.base().root_node().id;
    loop {
        if id == root {
            return true;
        }
        match doc.base().get_node(id).and_then(|node| node.parent) {
            Some(parent) => id = parent,
            None => return false,
        }
    }
}

fn each_descendant(base: layout::DocRef<'_>, scope: NodeId, mut visit: impl FnMut(NodeId) -> bool) {
    let mut stack: Vec<NodeId> = base
        .get_node(scope)
        .map_or_default(|node| node.children_iter(base.tree()).rev().collect());
    while let Some(id) = stack.pop() {
        if !visit(id) {
            return;
        }
        if let Some(node) = base.get_node(id) {
            stack.extend(node.children_iter(base.tree()).rev());
        }
    }
}

fn collect_descendants(
    base: layout::DocRef<'_>,
    scope: NodeId,
    mut keep: impl FnMut(NodeId) -> bool,
) -> Vec<NodeId> {
    let mut order = Vec::new();
    each_descendant(base, scope, |id| {
        if keep(id) {
            order.push(id);
        }
        true
    });
    order
}

fn any_descendant(
    base: layout::DocRef<'_>,
    scope: NodeId,
    mut visit: impl FnMut(NodeId) -> bool,
) -> bool {
    let mut found = false;
    each_descendant(base, scope, |id| {
        if visit(id) {
            found = true;
            false
        } else {
            true
        }
    });
    found
}

fn element_name(base: layout::DocRef<'_>, id: NodeId) -> Option<&QualName> {
    base.get_node(id)
        .and_then(|node| node.data.downcast_element())
        .map(|element| &element.name)
}

fn is_option_element(base: layout::DocRef<'_>, id: NodeId) -> bool {
    element_name(base, id)
        .is_some_and(|name| name.ns == html_namespace() && name.local.as_str() == "option")
}

fn collect_by_tag(
    base: layout::DocRef<'_>,
    scope: NodeId,
    name: &str,
    html_document: bool,
) -> Vec<NodeId> {
    // https://dom.spec.whatwg.org/#concept-getelementsbytagname
    let lowered = name.to_ascii_lowercase();
    collect_descendants(base, scope, |id| {
        let Some(qual) = element_name(base, id) else {
            return false;
        };
        name == "*"
            || if html_document && qual.ns == html_namespace() {
                qualified_name_eq(qual, &lowered)
            } else {
                qualified_name_eq(qual, name)
            }
    })
}

fn collect_by_name(base: layout::DocRef<'_>, scope: NodeId, name: &str) -> Vec<NodeId> {
    collect_descendants(base, scope, |id| {
        // https://html.spec.whatwg.org/multipage/dom.html#dom-document-getelementsbyname
        is_html_element(base, id) && attr(base, id, "name").is_some_and(|value| value == name)
    })
}

fn is_html_element(base: layout::DocRef<'_>, id: NodeId) -> bool {
    base.get_node(id)
        .and_then(|node| node.data.downcast_element())
        .is_some_and(|element| element.name.ns == html_namespace())
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#named-access-on-the-window-object
fn collect_window_named(
    world: &crate::js::world::World,
    base: layout::DocRef<'_>,
    scope: NodeId,
    name: &str,
) -> Vec<NodeId> {
    if name.is_empty() {
        return Vec::new();
    }
    collect_descendants(base, scope, |id| {
        is_window_named_object(world, base, id, name)
    })
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#named-access-on-the-window-object
fn is_window_named_object(
    world: &crate::js::world::World,
    base: layout::DocRef<'_>,
    id: NodeId,
    name: &str,
) -> bool {
    if attr(base, id, "id").is_some_and(|value| value == name) {
        return true;
    }
    let Some(qual) = element_name(base, id) else {
        return false;
    };
    if qual.ns != html_namespace() {
        return false;
    }
    match qual.local.as_str() {
        "embed" | "form" | "img" | "object" => {
            attr(base, id, "name").is_some_and(|value| value == name)
        }
        "iframe" | "frame" => navigable_target_name(world, id).is_some_and(|target| target == name),
        _ => false,
    }
}

// https://html.spec.whatwg.org/multipage/document-sequences.html#nav-target
fn navigable_target_name(world: &crate::js::world::World, id: NodeId) -> Option<String> {
    let frame = world.frame_for_container(id)?;
    if !is_same_origin_navigable(world, frame) {
        return None;
    }
    let shared = world.shared();
    let name = shared.lock().tree.name(frame).to_owned();
    (!name.is_empty()).then_some(name)
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#named-access-on-the-window-object
fn is_same_origin_navigable(
    world: &crate::js::world::World,
    frame: crate::protocol::FrameId,
) -> bool {
    match world.frame_world(frame) {
        Some(child) => child.borrow().doc().origin == world.doc().origin,
        None => true,
    }
}

#[derive(Eq, PartialEq)]
struct WindowFrameState {
    frame: u64,
    container: Option<NodeId>,
    name: String,
    same_origin: bool,
}

struct WindowNamedIndex {
    base: usize,
    document: u32,
    generation: u64,
    nodes: usize,
    frames: Vec<WindowFrameState>,
    names: HashSet<String>,
}

impl WindowNamedIndex {
    fn matches(
        &self,
        base: usize,
        document: u32,
        generation: u64,
        nodes: usize,
        frames: &[WindowFrameState],
    ) -> bool {
        self.base == base
            && self.document == document
            && self.generation == generation
            && self.nodes == nodes
            && self.frames == frames
    }
}

thread_local! {
    static WINDOW_NAMED_INDEX: std::cell::RefCell<Option<WindowNamedIndex>> =
        const { std::cell::RefCell::new(None) };
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#named-access-on-the-window-object
// https://dom.spec.whatwg.org/#concept-id
fn window_named_exists(
    world: &crate::js::world::World,
    parsed: crate::documents::ParsedRef<'_>,
    name: &str,
) -> bool {
    if name.is_empty() {
        return false;
    }
    let base = parsed.base();
    if window_id_exists(base, name) {
        return true;
    }
    let frames = window_frame_signature(world);
    let generation = parsed.document.side.mutation_generation;
    let nodes = base.tree().document_node_count(parsed.id);
    let cached = WINDOW_NAMED_INDEX.with(|cache| {
        let cache = cache.borrow();
        cache
            .as_ref()
            .filter(|entry| entry.matches(base.id(), parsed.id, generation, nodes, &frames))
            .map(|entry| entry.names.contains(name))
    });
    if let Some(found) = cached {
        return found;
    }
    let names = window_named_non_id_names(world, base);
    let found = names.contains(name);
    WINDOW_NAMED_INDEX.with(|cache| {
        *cache.borrow_mut() = Some(WindowNamedIndex {
            base: base.id(),
            document: parsed.id,
            generation,
            nodes,
            frames,
            names,
        });
    });
    found
}

// https://dom.spec.whatwg.org/#concept-id
fn window_id_exists(base: layout::DocRef<'_>, name: &str) -> bool {
    let Some(node) = base.get_element_by_id(name) else {
        return false;
    };
    let mut current = Some(node);
    while let Some(id) = current {
        let Some(tree) = base.get_node(id) else {
            return false;
        };
        if matches!(tree.data, NodeData::ShadowRoot { .. }) {
            return false;
        }
        current = tree.parent;
    }
    true
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#named-access-on-the-window-object
fn window_named_non_id_names(
    world: &crate::js::world::World,
    base: layout::DocRef<'_>,
) -> HashSet<String> {
    let mut names = HashSet::new();
    each_descendant(base, base.root_node().id, |id| {
        let Some(qual) = element_name(base, id) else {
            return true;
        };
        if qual.ns != html_namespace() {
            return true;
        }
        match qual.local.as_str() {
            "embed" | "form" | "img" | "object" => {
                if let Some(value) = attr(base, id, "name")
                    && !value.is_empty()
                {
                    names.insert(value.to_owned());
                }
            }
            "iframe" | "frame" => {
                if let Some(target) = navigable_target_name(world, id) {
                    names.insert(target);
                }
            }
            _ => {}
        }
        true
    });
    names
}

fn window_frame_signature(world: &crate::js::world::World) -> Vec<WindowFrameState> {
    let Some(root) = world.frame() else {
        return Vec::new();
    };
    let initial_children = {
        let shared = world.shared();
        let shared = shared.lock();
        let children = shared.tree.children(root);
        if children.is_empty() {
            return Vec::new();
        }
        children.to_vec()
    };
    let mut signature = Vec::with_capacity(initial_children.len());
    let mut stack = initial_children;
    stack.reverse();
    while let Some(frame) = stack.pop() {
        let same_origin = is_same_origin_navigable(world, frame);
        let (container, name, children) = {
            let shared = world.shared();
            let shared = shared.lock();
            (
                shared.tree.container(frame),
                shared.tree.name(frame).to_owned(),
                shared.tree.children(frame).to_vec(),
            )
        };
        signature.push(WindowFrameState {
            frame: frame.get(),
            container,
            name,
            same_origin,
        });
        stack.extend(children.iter().rev().copied());
    }
    signature
}

// https://html.spec.whatwg.org/multipage/dom.html#dom-document-nameditem
pub(crate) fn collect_document_named(
    base: layout::DocRef<'_>,
    scope: NodeId,
    name: &str,
) -> Vec<NodeId> {
    if name.is_empty() {
        return Vec::new();
    }
    collect_descendants(base, scope, |id| is_named_element(base, id, name))
}

// https://html.spec.whatwg.org/multipage/dom.html#dom-document-nameditem
fn is_named_element(base: layout::DocRef<'_>, id: NodeId, name: &str) -> bool {
    if name.is_empty() {
        return false;
    }
    let Some(qual) = element_name(base, id) else {
        return false;
    };
    if qual.ns != html_namespace() {
        return false;
    }
    let carries = |local: &str| attr(base, id, local).is_some_and(|value| value == name);
    match qual.local.as_str() {
        "embed" | "form" | "iframe" => carries("name"),
        "object" => carries("name") || carries("id"),
        "img" => {
            carries("name")
                || (carries("id") && attr(base, id, "name").is_some_and(|value| !value.is_empty()))
        }
        _ => false,
    }
}

// https://html.spec.whatwg.org/multipage/dom.html#dom-document-nameditem
pub(crate) fn document_supported_names(base: layout::DocRef<'_>, scope: NodeId) -> Vec<String> {
    let mut names = Vec::new();
    let mut seen = HashSet::new();
    each_descendant(base, scope, |id| {
        if let Some(value) = attr(base, id, "id")
            && is_named_element(base, id, value)
            && seen.insert(value.to_owned())
        {
            names.push(value.to_owned());
        }
        if let Some(value) = attr(base, id, "name")
            && is_named_element(base, id, value)
            && seen.insert(value.to_owned())
        {
            names.push(value.to_owned());
        }
        true
    });
    names
}

pub(crate) fn document_has_named_property(
    base: layout::DocRef<'_>,
    scope: NodeId,
    name: &str,
) -> bool {
    !name.is_empty() && any_descendant(base, scope, |id| is_named_element(base, id, name))
}

fn collect_by_tag_ns(
    base: layout::DocRef<'_>,
    scope: NodeId,
    namespace: &str,
    local: &str,
) -> Vec<NodeId> {
    collect_descendants(base, scope, |id| {
        element_name(base, id).is_some_and(|name| {
            (namespace == "*" || name.ns.as_str() == namespace)
                && (local == "*" || name.local.as_str() == local)
        })
    })
}

fn collect_by_class(
    base: layout::DocRef<'_>,
    scope: NodeId,
    names: &str,
    quirks: bool,
) -> Vec<NodeId> {
    let wanted: Vec<&str> = names.split_ascii_whitespace().collect();
    // https://dom.spec.whatwg.org/#concept-getelementsbyclassname
    if wanted.is_empty() {
        return Vec::new();
    }
    collect_descendants(base, scope, |id| {
        if !is_element(base, id) {
            return false;
        }
        // https://dom.spec.whatwg.org/#concept-getelementsbyclassname
        let Some(classes) = class_attribute(base, id) else {
            return false;
        };
        wanted.iter().all(|want| {
            classes.split_ascii_whitespace().any(|token| {
                if quirks {
                    token.eq_ignore_ascii_case(want)
                } else {
                    token == *want
                }
            })
        })
    })
}

fn class_attribute(base: layout::DocRef<'_>, id: NodeId) -> Option<&str> {
    base.get_node(id)?
        .data
        .downcast_element()?
        .attrs
        .iter()
        .find(|attribute| {
            attribute.name.ns.as_str().is_empty() && attribute.name.local.as_str() == "class"
        })
        .map(|attribute| attribute.value.as_lossy_str())
}

fn html_named(base: layout::DocRef<'_>, id: NodeId, local: &str) -> bool {
    element_name(base, id)
        .is_some_and(|name| name.ns == html_namespace() && name.local.as_str() == local)
}

fn html_child_elements(base: layout::DocRef<'_>, parent: NodeId, locals: &[&str]) -> Vec<NodeId> {
    crate::dom::tree::child_ids(base, parent)
        .into_iter()
        .filter(|kid| locals.iter().any(|local| html_named(base, *kid, local)))
        .collect()
}

// https://html.spec.whatwg.org/multipage/tables.html#dom-table-tbodies
fn table_bodies(base: layout::DocRef<'_>, table: NodeId) -> Vec<NodeId> {
    html_child_elements(base, table, &["tbody"])
}

fn table_section_rows(base: layout::DocRef<'_>, section: NodeId) -> Vec<NodeId> {
    html_child_elements(base, section, &["tr"])
}

// https://html.spec.whatwg.org/multipage/tables.html#dom-tr-cells
fn table_row_cells(base: layout::DocRef<'_>, row: NodeId) -> Vec<NodeId> {
    html_child_elements(base, row, &["td", "th"])
}

// https://html.spec.whatwg.org/multipage/tables.html#dom-table-rows
fn table_rows(base: layout::DocRef<'_>, table: NodeId) -> Vec<NodeId> {
    let mut head = Vec::new();
    let mut body = Vec::new();
    let mut foot = Vec::new();
    for kid in crate::dom::tree::child_ids(base, table) {
        if html_named(base, kid, "thead") {
            head.extend(table_section_rows(base, kid));
        } else if html_named(base, kid, "tfoot") {
            foot.extend(table_section_rows(base, kid));
        } else if html_named(base, kid, "tbody") {
            body.extend(table_section_rows(base, kid));
        } else if html_named(base, kid, "tr") {
            body.push(kid);
        }
    }
    head.extend(body);
    head.extend(foot);
    head
}

fn create_option_element(parsed: &mut crate::documents::ParsedMut<'_>) -> NodeId {
    let name = QualName::new(None, html_namespace(), LocalName::from("option"));
    parsed.mutate().create_element(name, Vec::new())
}

// https://webidl.spec.whatwg.org/#is-an-array-index
pub(super) fn array_index(name: &str) -> Option<u32> {
    let index = name
        .parse::<u32>()
        .ok()
        .filter(|index| *index != u32::MAX)?;
    (index.to_string() == name).then_some(index)
}

pub(super) fn atom_name<'js>(ctx: &Ctx<'js>, atom: &Atom<'js>) -> Option<String> {
    let name = atom.to_string().ok()?;
    if let Ok(string_atom) = Atom::from_str(ctx.clone(), &name)
        && string_atom == *atom
    {
        return Some(name);
    }
    if let Some(index) = array_index(&name)
        && let Ok(number_atom) = Atom::from_u32(ctx.clone(), index)
        && number_atom == *atom
    {
        return Some(name);
    }
    None
}

pub(super) fn reject_indexed_write<'js>(
    name: &str,
    object: &Value<'js>,
    receiver: &Value<'js>,
) -> ExoticSetResult {
    // https://webidl.spec.whatwg.org/#legacy-platform-object-set
    if object == receiver && array_index(name).is_some() {
        ExoticSetResult::Handled(false)
    } else {
        ExoticSetResult::Fallthrough
    }
}

#[derive(Trace, rquickjs::JsLifetime)]
pub(crate) struct JsNodeList {
    pub(crate) query: CollectionQuery,
}

include!(concat!(env!("OUT_DIR"), "/NodeList.rs"));

impl<'js> node_list_generated::NodeList<'js> for JsNodeList {
    // https://dom.spec.whatwg.org/#dom-nodelist-length
    fn get_length(&self, ctx: &Ctx<'js>) -> Result<usize> {
        let scope = self.query.scope.0;
        let Some(world) = super::owning_world(ctx, scope) else {
            return Ok(0);
        };
        let world = world.borrow();
        let Some(parsed) = world.document(scope) else {
            return Ok(0);
        };
        Ok(match &self.query.kind {
            CollectionKind::Static(handles) => handles.len(),
            CollectionKind::Children => parsed
                .base()
                .get_node(scope)
                .map_or(0, |node| node.child_count(parsed.base().tree())),
            CollectionKind::ElementChildren
            | CollectionKind::ElementsByTag { .. }
            | CollectionKind::ElementsByTagNs { .. }
            | CollectionKind::ElementsByClass(_)
            | CollectionKind::ElementsByName(_)
            | CollectionKind::SelectOptions
            | CollectionKind::DataListOptions
            | CollectionKind::SelectedOptions
            | CollectionKind::WindowNamed(_)
            | CollectionKind::DocumentNamed(_)
            | CollectionKind::HtmlScripts
            | CollectionKind::HtmlLinks
            | CollectionKind::HtmlImages
            | CollectionKind::HtmlForms
            | CollectionKind::HtmlEmbeds
            | CollectionKind::TableBodies
            | CollectionKind::TableRows
            | CollectionKind::TableSectionRows
            | CollectionKind::TableRowCells => self.query.ids(ctx).len(),
        })
    }

    // https://dom.spec.whatwg.org/#dom-nodelist-item
    fn item(&self, ctx: Ctx<'js>, index: u32) -> Result<Value<'js>> {
        self.query.item(&ctx, index as usize)
    }
}

#[derive(Trace, rquickjs::JsLifetime)]
pub(crate) struct JsHtmlCollection {
    pub(crate) query: CollectionQuery,
}

include!(concat!(env!("OUT_DIR"), "/HTMLCollection.rs"));

impl<'js> html_collection_generated::HTMLCollection<'js> for JsHtmlCollection {
    // https://dom.spec.whatwg.org/#dom-htmlcollection-length
    fn get_length(&self, ctx: &Ctx<'js>) -> Result<usize> {
        Ok(self.query.ids(ctx).len())
    }

    // https://dom.spec.whatwg.org/#dom-htmlcollection-item
    fn item(&self, ctx: Ctx<'js>, index: u32) -> Result<Value<'js>> {
        self.query.item(&ctx, index as usize)
    }

    fn named_item(&self, ctx: Ctx<'js>, name: rquickjs::String<'js>) -> Result<Value<'js>> {
        named_item(&ctx, &self.query, &name.to_string()?)
    }

    fn supported_names(&self, ctx: &Ctx<'js>) -> Result<Vec<String>> {
        Ok(named_keys(ctx, &self.query.ids(ctx)))
    }
}

#[derive(Trace, rquickjs::JsLifetime)]
pub(crate) struct JsOptionsCollection {
    pub(crate) query: CollectionQuery,
}

include!(concat!(env!("OUT_DIR"), "/HTMLOptionsCollection.rs"));

impl JsOptionsCollection {
    // https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#dom-htmloptionscollection-length
    fn set_length(&self, ctx: &Ctx<'_>, value: u32) -> Result<()> {
        let select = self.query.scope.0;
        let Some(owner) = super::owning_world(ctx, select) else {
            return Ok(());
        };
        let length = value as usize;
        let owner = owner.borrow();
        let Some(parsed) = owner.document(select) else {
            return Ok(());
        };
        let current = {
            let base = parsed.base();
            select_options(base, select).len()
        };
        if length == current {
            return Ok(());
        }
        if length > current {
            if length > 100_000 {
                return Ok(());
            }
            drop(parsed);
            drop(owner);
            return append_blank_options(ctx, select, length - current);
        }
        let removed: Vec<NodeId> = {
            let base = parsed.base();
            select_options(base, select)[length..].to_vec()
        };
        drop(parsed);
        drop(owner);
        for option in removed {
            remove_tree_node(ctx, option)?;
        }
        Ok(())
    }

    // https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#dom-htmloptionscollection-add
    fn add(
        &self,
        ctx: Ctx<'_>,
        element: html_options_collection_generated::HTMLOptGroupElementOrHTMLOptionElement,
        before: Option<html_options_collection_generated::HTMLElementOrLong>,
    ) -> Result<()> {
        use html_options_collection_generated::{
            HTMLElementOrLong, HTMLOptGroupElementOrHTMLOptionElement,
        };
        let select = self.query.scope.0;
        let element = match element {
            HTMLOptGroupElementOrHTMLOptionElement::HTMLOptGroupElement(reference)
            | HTMLOptGroupElementOrHTMLOptionElement::HTMLOptionElement(reference) => reference,
        };
        let NodeReference::Tree(element) = element else {
            return Err(Exception::throw_type(
                &ctx,
                "add requires an option or optgroup element",
            ));
        };
        match before {
            None => insert_select_child(&ctx, select, element, None),
            Some(HTMLElementOrLong::HTMLElement(NodeReference::Tree(before))) => {
                if before == element {
                    return Ok(());
                }
                insert_before_element(&ctx, select, element, before)
            }
            Some(HTMLElementOrLong::HTMLElement(_)) => Err(Exception::throw_type(
                &ctx,
                "add requires an option or optgroup element",
            )),
            Some(HTMLElementOrLong::Long(index)) => {
                insert_before_index(&ctx, select, element, index)
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#dom-htmloptionscollection-remove
    fn remove(&self, ctx: Ctx<'_>, index: i32) -> Result<()> {
        self.remove_option(&ctx, index)
    }

    fn remove_option(&self, ctx: &Ctx<'_>, index: i32) -> Result<()> {
        let select = self.query.scope.0;
        let Ok(index) = usize::try_from(index) else {
            return Ok(());
        };
        let Some(owner) = super::owning_world(ctx, select) else {
            return Ok(());
        };
        let target = {
            let owner = owner.borrow();
            let Some(parsed) = owner.document(select) else {
                return Ok(());
            };
            let base = parsed.base();
            select_options(base, select).get(index).copied()
        };
        target.map_or(Ok(()), |target| remove_tree_node(ctx, target))
    }

    // https://html.spec.whatwg.org/multipage/form-elements.html#dom-select-selectedindex
    fn selected_index(&self, ctx: &Ctx<'_>) -> i32 {
        let select = self.query.scope.0;
        let Some(owner) = super::owning_world(ctx, select) else {
            return -1;
        };
        let owner = owner.borrow();
        let Some(mut parsed) = owner.document_mut(select) else {
            return -1;
        };
        crate::dom::forms::selected_index_of(&mut parsed.view_mut(), select)
    }

    fn set_selected_index(&self, ctx: &Ctx<'_>, value: i32) {
        let select = self.query.scope.0;
        let Some(owner) = super::owning_world(ctx, select) else {
            return;
        };
        let owner = owner.borrow();
        let Some(mut parsed) = owner.document_mut(select) else {
            return;
        };
        crate::dom::forms::set_select_selected_index_value(&mut parsed.view_mut(), select, value);
    }
}
impl<'js> html_options_collection_generated::HTMLOptionsCollection<'js> for JsOptionsCollection {
    // https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#dom-htmloptionscollection-length
    fn get_length(&self, ctx: &Ctx<'js>) -> Result<usize> {
        Ok(self.query.ids(ctx).len())
    }

    // https://dom.spec.whatwg.org/#dom-htmlcollection-item
    fn item(&self, ctx: Ctx<'js>, arg_0: u32) -> Result<Value<'js>> {
        self.query.item(&ctx, arg_0 as usize)
    }

    // https://dom.spec.whatwg.org/#dom-htmlcollection-nameditem
    fn named_item(&self, ctx: Ctx<'js>, arg_0: rquickjs::String<'js>) -> Result<Value<'js>> {
        named_item(&ctx, &self.query, &arg_0.to_string()?)
    }

    // https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#dom-htmloptionscollection-length
    fn set_length(&self, ctx: &Ctx<'js>, value: u32) -> Result<()> {
        self.set_length(ctx, value)
    }

    fn supported_names(&self, ctx: &Ctx<'js>) -> Result<Vec<String>> {
        Ok(named_keys(ctx, &self.query.ids(ctx)))
    }

    // https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#dom-htmloptionscollection-add
    fn add(
        &self,
        ctx: Ctx<'js>,
        arg_0: html_options_collection_generated::HTMLOptGroupElementOrHTMLOptionElement,
        arg_1: Option<html_options_collection_generated::HTMLElementOrLong>,
    ) -> Result<()> {
        self.add(ctx, arg_0, arg_1)
    }

    // https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#htmloptionscollection-set-indexed
    fn set_indexed(&self, ctx: Ctx<'js>, index: u32, value: Value<'js>) -> Result<()> {
        let select = self.query.scope.0;
        if value.is_null() || value.is_undefined() {
            let index = i32::try_from(index).unwrap_or(i32::MAX);
            return self.remove_option(&ctx, index);
        }
        let option = require_option_element(&ctx, &value)?;
        let index_usize = index as usize;
        let Some(owner) = super::owning_world(&ctx, select) else {
            return Ok(());
        };
        let current = {
            let owner = owner.borrow();
            let Some(parsed) = owner.document(select) else {
                return Ok(());
            };
            let base = parsed.base();
            select_options(base, select).len()
        };
        if index_usize > current && index_usize >= 100_000 {
            return Ok(());
        }
        if index_usize < current {
            return replace_collection_option(&ctx, select, index_usize, option);
        }
        if index_usize > current {
            append_blank_options(&ctx, select, index_usize - current)?;
        }
        insert_select_child(&ctx, select, option, None)
    }

    // https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#dom-htmloptionscollection-remove
    fn remove(&self, ctx: Ctx<'js>, arg_0: i32) -> Result<()> {
        self.remove(ctx, arg_0)
    }

    // https://html.spec.whatwg.org/multipage/form-elements.html#dom-select-selectedindex
    fn get_selected_index(&self, ctx: &Ctx<'js>) -> Result<i32> {
        Ok(self.selected_index(ctx))
    }

    // https://html.spec.whatwg.org/multipage/form-elements.html#dom-select-selectedindex
    fn set_selected_index(&self, ctx: &Ctx<'js>, value: i32) -> Result<()> {
        self.set_selected_index(ctx, value);
        Ok(())
    }
}

fn require_option_element<'js>(ctx: &Ctx<'js>, value: &Value<'js>) -> Result<NodeId> {
    let Some(option) = super::host_node_id(ctx, value) else {
        return Err(Exception::throw_type(
            ctx,
            "option must be an HTMLOptionElement",
        ));
    };
    let Some(owner) = super::owning_world(ctx, option) else {
        return Err(Exception::throw_type(
            ctx,
            "option must be an HTMLOptionElement",
        ));
    };
    let owner = owner.borrow();
    let Some(parsed) = owner.document(option) else {
        return Err(Exception::throw_type(
            ctx,
            "option must be an HTMLOptionElement",
        ));
    };
    if is_option_element(parsed.base(), option) {
        Ok(option)
    } else {
        Err(Exception::throw_type(
            ctx,
            "option must be an HTMLOptionElement",
        ))
    }
}

// https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#dom-htmloptionscollection-add
fn insert_select_child(
    ctx: &Ctx<'_>,
    parent: NodeId,
    element: NodeId,
    before: Option<NodeId>,
) -> Result<()> {
    let (element, before) = insertion_tree_nodes(
        ctx,
        parent,
        NodeReference::Tree(element),
        before.map(NodeReference::Tree),
    )?;
    insert_tree_node(ctx, parent, element, before)
}

fn insert_before_element(
    ctx: &Ctx<'_>,
    select: NodeId,
    element: NodeId,
    before_id: NodeId,
) -> Result<()> {
    let Some(select_owner) = super::owning_world(ctx, select) else {
        return Ok(());
    };
    if !is_select_descendant(&select_owner, select, before_id) {
        return Err(super::throw_dom(
            ctx,
            "NotFoundError",
            "reference is not a child of this select",
        ));
    }
    if before_id == select {
        return Err(super::throw_dom(
            ctx,
            "NotFoundError",
            "reference is not a child of this select",
        ));
    }
    let parent = {
        let select_owner = select_owner.borrow();
        let Some(parsed) = select_owner.document(select) else {
            return Ok(());
        };
        parsed
            .base()
            .get_node(before_id)
            .and_then(|node| node.parent)
    };
    let Some(parent) = parent else {
        return Err(super::throw_dom(
            ctx,
            "NotFoundError",
            "reference is not a child of this select",
        ));
    };
    insert_select_child(ctx, parent, element, Some(before_id))
}

fn insert_before_index(ctx: &Ctx<'_>, select: NodeId, element: NodeId, index: i32) -> Result<()> {
    let reference = select_option_at(ctx, select, index);
    let Some(reference) = reference else {
        return insert_select_child(ctx, select, element, None);
    };
    let parent = {
        let Some(owner) = super::owning_world(ctx, select) else {
            return Ok(());
        };
        let owner = owner.borrow();
        let Some(parsed) = owner.document(select) else {
            return Ok(());
        };
        parsed
            .base()
            .get_node(reference)
            .and_then(|node| node.parent)
    };
    let Some(parent) = parent else {
        return Ok(());
    };
    insert_select_child(ctx, parent, element, Some(reference))
}

fn select_option_at(ctx: &Ctx<'_>, select: NodeId, before_index: i32) -> Option<NodeId> {
    let owner = super::owning_world(ctx, select)?;
    let owner = owner.borrow();
    let parsed = owner.document(select)?;
    let base = parsed.base();
    let options = select_options(base, select);
    let index = usize::try_from(before_index).ok()?;
    options.get(index).copied()
}

fn is_select_descendant(
    select_owner: &std::rc::Rc<std::cell::RefCell<crate::js::world::World>>,
    select: NodeId,
    descendant: NodeId,
) -> bool {
    let select_owner = select_owner.borrow();
    let Some(parsed) = select_owner.document(select) else {
        return false;
    };
    let base = parsed.base();
    let mut current = Some(descendant);
    while let Some(id) = current {
        if id == select {
            return true;
        }
        current = base.get_node(id).and_then(|node| node.parent);
    }
    false
}

fn replace_collection_option(
    ctx: &Ctx<'_>,
    select: NodeId,
    index: usize,
    option: NodeId,
) -> Result<()> {
    let existing = {
        let Some(owner) = super::owning_world(ctx, select) else {
            return Ok(());
        };
        let owner = owner.borrow();
        let Some(parsed) = owner.document(select) else {
            return Ok(());
        };
        let base = parsed.base();
        let options = select_options(base, select);
        let Some(&existing) = options.get(index) else {
            return Ok(());
        };
        let parent = base.get_node(existing).and_then(|node| node.parent);
        parent.map(|parent| (existing, parent))
    };
    let Some((existing, parent)) = existing else {
        return Ok(());
    };
    replace_tree_node(
        ctx,
        parent,
        NodeReference::Tree(option),
        NodeReference::Tree(existing),
    )?;
    Ok(())
}

// https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#dom-htmloptionscollection-length
fn append_blank_options(ctx: &Ctx<'_>, select: NodeId, count: usize) -> Result<()> {
    let options: Vec<NodeId> = {
        let owner = world_for_node(ctx, select)?;
        let owner = owner.borrow();
        let Some(mut parsed) = owner.document_mut(select) else {
            return Ok(());
        };
        (0..count)
            .map(|_| {
                let option = create_option_element(&mut parsed.view_mut());
                place_journaled(&mut parsed.view_mut(), select, option, None);
                option
            })
            .collect()
    };
    apply_inserted(ctx, select, &options, true)
}

#[derive(Trace, rquickjs::JsLifetime)]
pub(crate) struct JsStaticNodeList {
    length: u32,
}

impl rquickjs::class::ClassU32Getter for JsStaticNodeList {
    fn get_u32(&self) -> u32 {
        self.length
    }
}

impl<'js> rquickjs::class::JsClass<'js> for JsStaticNodeList {
    const NAME: &'static str = "NodeList";
    type Mutable = rquickjs::class::Readable;

    fn prototype(ctx: &Ctx<'js>) -> Result<Option<Object<'js>>> {
        world(ctx)?
            .borrow()
            .brand("NodeList")
            .map(|proto| proto.restore(ctx))
            .transpose()
    }

    fn constructor(_ctx: &Ctx<'js>) -> Result<Option<rquickjs::function::Constructor<'js>>> {
        Ok(None)
    }
}

// https://webidl.spec.whatwg.org/#legacy-platform-object-getownproperty
pub(super) fn static_node_list<'js>(ctx: &Ctx<'js>, handles: &[Handle]) -> Result<Value<'js>> {
    let length = u32::try_from(handles.len())
        .map_err(|_| Exception::throw_range(ctx, "NodeList length too large"))?;
    let list = Class::instance(ctx.clone(), JsStaticNodeList { length })?;
    let object = list
        .as_object()
        .ok_or_else(|| Exception::throw_internal(ctx, "NodeList is not an object"))?;
    for (index, handle) in handles.iter().enumerate() {
        let key = Atom::from_u32(
            ctx.clone(),
            u32::try_from(index)
                .map_err(|_| Exception::throw_range(ctx, "NodeList index too large"))?,
        )?;
        object.prop(
            key,
            Property::from(wrap_node(ctx, handle.0)?)
                .enumerable()
                .configurable(),
        )?;
    }
    Ok(list.into_value())
}

// https://dom.spec.whatwg.org/#dom-nodelist-item
fn node_list_item<'js>(
    ctx: Ctx<'js>,
    this: rquickjs::function::This<Value<'js>>,
    index: super::webidl::WebIdlUnsignedLong,
) -> Result<Value<'js>> {
    let Some(object) = this.0.as_object() else {
        return Err(Exception::throw_type(&ctx, "Illegal invocation"));
    };
    let index = index.0;
    if Class::<JsStaticNodeList>::from_object(object).is_some() {
        let key = Atom::from_u32(ctx.clone(), index)?;
        let value: Value<'js> = object.get(key)?;
        return Ok(if value.is_undefined() {
            Value::new_null(ctx)
        } else {
            value
        });
    }
    if let Some(list) = Class::<JsNodeList>::from_object(object) {
        return node_list_generated::NodeList::item(&*list.borrow(), ctx, index);
    }
    Err(Exception::throw_type(&ctx, "Illegal invocation"))
}

pub(crate) fn install_collection_brand(ctx: &Ctx<'_>) -> Result<()> {
    let prototype = world(ctx)?
        .borrow()
        .brand("NodeList")
        .ok_or_else(|| Exception::throw_internal(ctx, "NodeList prototype missing"))?
        .restore(ctx)?;
    let object_ctor: Object = ctx.globals().get("Object")?;
    let get_own_desc: Function = object_ctor.get("getOwnPropertyDescriptor")?;
    let length_desc: Object = get_own_desc.call((prototype.clone(), "length"))?;
    let fallback_length: Function = length_desc.get("get")?;
    let length_get = Class::<JsStaticNodeList>::getter_u32_or(ctx.clone(), fallback_length)?
        .with_name("get length")?
        .with_length(0)?;
    prototype.prop(
        "length",
        super::host::Attribute {
            getter: length_get,
            setter: None,
        },
    )?;
    let item_fn = Function::new(ctx.clone(), node_list_item)?
        .with_name("item")?
        .with_length(1)?;
    prototype.prop(
        "item",
        Property::from(item_fn)
            .writable()
            .enumerable()
            .configurable(),
    )?;
    let bridge = crate::js::bridge::object(ctx)?;
    crate::js::host_fn::register_host_fns!(
        bridge,
        ctx,
        [
            ("__tbWindowNamedValue", 1, wrap_window_named_value),
            ("__tbWindowNamedHas", 1, wrap_window_named_has),
        ],
    );
    crate::js::bridge::evaluate_shim(ctx, &crate::js::shims::COLLECTIONS)?;
    Ok(())
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#named-access-on-the-window-object
fn window_named_value(ctx: Ctx<'_>, name: String) -> Result<Value<'_>> {
    if name.is_empty() {
        return Ok(Value::new_undefined(ctx.clone()));
    }
    let world = world(&ctx)?;
    let document = world.borrow().main_document_root();
    let Some(document) = document else {
        return Ok(Value::new_undefined(ctx.clone()));
    };
    {
        let owner = world.borrow();
        let Some(parsed) = owner.main_document() else {
            return Ok(Value::new_undefined(ctx.clone()));
        };
        if !window_named_exists(&owner, parsed.view(), &name) {
            return Ok(Value::new_undefined(ctx.clone()));
        }
    }
    let ids = query_ids(&ctx, document, &CollectionKind::WindowNamed(name.clone()));
    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-window-nameditem
    {
        let owner = world.borrow();
        for id in &*ids {
            if navigable_target_name(&owner, *id).is_some_and(|target| target == name)
                && let Some(window) = frame_window(&ctx, *id)?
            {
                return Ok(window);
            }
        }
    }
    match ids.as_slice() {
        [] => Ok(Value::new_undefined(ctx)),
        [id] => wrap_node(&ctx, *id),
        _ => live_collection(
            &ctx,
            document,
            CollectionKind::WindowNamed(name),
            Some("HTMLCollection"),
        ),
    }
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-window-nameditem
fn frame_window<'js>(ctx: &Ctx<'js>, id: NodeId) -> Result<Option<Value<'js>>> {
    let world = world_for_node(ctx, id)?;
    let frame = world.borrow().frame_for_container(id);
    let Some(frame) = frame else {
        return Ok(None);
    };
    let proxy: Function = crate::js::bridge::object(ctx)?.get("__tbFrameProxy")?;
    let value: Value = proxy.call((crate::js::js_number(frame.get()),))?;
    Ok(Some(value))
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#named-access-on-the-window-object
fn window_named_has(ctx: Ctx<'_>, name: String) -> Result<bool> {
    if name.is_empty() {
        return Ok(false);
    }
    let world = world(&ctx)?;
    let world = world.borrow();
    let Some(parsed) = world.main_document() else {
        return Ok(false);
    };
    Ok(window_named_exists(&world, parsed.view(), &name))
}

fn named_item<'js>(ctx: &Ctx<'js>, query: &CollectionQuery, name: &str) -> Result<Value<'js>> {
    // https://dom.spec.whatwg.org/#dom-htmlcollection-nameditem
    if name.is_empty() {
        return Ok(Value::new_null(ctx.clone()));
    }
    let ids = query.ids(ctx);
    for id in &*ids {
        let owner = super::owning_world(ctx, *id);
        let Some(owner) = owner else {
            continue;
        };
        let matches = {
            let owner = owner.borrow();
            let Some(parsed) = owner.document(*id) else {
                continue;
            };
            attr(parsed.base(), *id, "id").is_some_and(|value| value == name)
        };
        if matches {
            return wrap_node(ctx, *id);
        }
    }
    for id in &*ids {
        let owner = super::owning_world(ctx, *id);
        let Some(owner) = owner else {
            continue;
        };
        let matches = {
            let owner = owner.borrow();
            let Some(parsed) = owner.document(*id) else {
                continue;
            };
            let base = parsed.base();
            element_name(base, *id).is_some_and(|qual| qual.ns == html_namespace())
                && attr(base, *id, "name").is_some_and(|value| value == name)
        };
        if matches {
            return wrap_node(ctx, *id);
        }
    }
    Ok(Value::new_null(ctx.clone()))
}

// https://dom.spec.whatwg.org/#interface-htmlcollection
fn named_keys(ctx: &Ctx<'_>, ids: &[NodeId]) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    {
        for &id in ids {
            let owner = super::owning_world(ctx, id);
            let Some(owner) = owner else {
                continue;
            };
            let owner = owner.borrow();
            let Some(parsed) = owner.document(id) else {
                continue;
            };
            let base = parsed.base();
            if let Some(element_id) = attr(base, id, "id")
                && !element_id.is_empty()
                && seen.insert(element_id.to_owned())
            {
                keys.push(element_id.to_owned());
            }
            let exposes_name =
                element_name(base, id).is_some_and(|qual| qual.ns == html_namespace());
            if exposes_name
                && let Some(element_name) = attr(base, id, "name")
                && !element_name.is_empty()
                && seen.insert(element_name.to_owned())
            {
                keys.push(element_name.to_owned());
            }
        }
    }
    keys
}

// https://webidl.spec.whatwg.org/#dfn-named-property-visibility
pub(super) fn named_key_visible(object: &Value<'_>, name: &str) -> Result<bool> {
    let mut prototype = object.as_object().and_then(Object::get_prototype);
    while let Some(current) = prototype {
        if current.contains_own_key(name)? {
            return Ok(false);
        }
        prototype = current.get_prototype();
    }
    Ok(true)
}
crate::js::host_fn::host_fn!(wrap_window_named_value = window_named_value(ctx, name: String) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_window_named_has = window_named_has(ctx, name: String) -> try bool);
