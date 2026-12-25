// https://html.spec.whatwg.org/multipage/custom-elements.html#custom-elements-api

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use blitz_dom::node::Attribute;
use blitz_dom::{
    BaseDocument, CustomElementRegistry, Node, NodeData, is_valid_custom_element_name,
};
use markup5ever::{LocalName, Prefix, QualName};
use rquickjs::{Array, Ctx, Exception, Function, Object, Persistent, Result, Value};

use super::attributes::attribute_ns_value;
use super::{host, host_node_id, throw_dom, world, wrap_node};
use crate::documents::{DocumentStore, JournalEntry};
use crate::dom::custom_element_registry::{is_global, is_null};
use crate::dom::tree::{
    NodeId, html_namespace, is_connected, is_html_element, shadow_including_inclusive_descendants,
};
use crate::js::world::{RealmRegistry, World};
use crate::task_queue::RealmId;

struct Engine {
    script_world: RealmId,
    hooks: Persistent<Object<'static>>,
}

struct ScopedRegistry {
    object: Persistent<Object<'static>>,
    realm: RealmId,
    script_world: RealmId,
    // https://html.spec.whatwg.org/multipage/custom-elements.html#scoped-document-set
    documents: Vec<u32>,
}

#[derive(Default)]
pub(crate) struct CustomElements {
    engines: HashMap<RealmId, Engine>,
    // https://html.spec.whatwg.org/multipage/custom-elements.html#custom-elements-api — what the windows of one script world share.
    agents: HashMap<RealmId, Persistent<Object<'static>>>,
    defining_realms: HashMap<RealmId, RealmId>,
    global: HashMap<RealmId, Persistent<Object<'static>>>,
    scoped: BTreeMap<u32, ScopedRegistry>,
    last_scoped: u32,
    form_associated: bool,
}

impl CustomElements {
    pub(crate) fn is_active(&self) -> bool {
        !self.defining_realms.is_empty() || !self.scoped.is_empty()
    }

    pub(crate) fn forget_realm(&mut self, realm: RealmId) {
        self.engines.remove(&realm);
        let engines = &self.engines;
        self.agents.retain(|script_world, _| {
            engines
                .values()
                .any(|engine| engine.script_world == *script_world)
        });
        self.defining_realms.remove(&realm);
        self.global.remove(&realm);
        self.scoped.retain(|_, registry| registry.realm != realm);
    }

    pub(crate) fn forget_document(&mut self, id: u32) {
        for registry in self.scoped.values_mut() {
            registry.documents.retain(|document| *document != id);
        }
    }

    fn add_scoped_document(&mut self, registry: CustomElementRegistry, document: u32) {
        if let CustomElementRegistry::Scoped(id) = registry
            && let Some(registry) = self.scoped.get_mut(&id)
            && !registry.documents.contains(&document)
        {
            registry.documents.push(document);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RegistryId {
    Global(RealmId),
    Scoped(u32),
}

impl RegistryId {
    fn encode(self, ctx: &Ctx<'_>) -> Result<i32> {
        let encoded = match self {
            Self::Global(realm) => i32::try_from(realm.0).ok().map(|realm| -realm),
            Self::Scoped(id) => i32::try_from(id).ok(),
        };
        encoded.ok_or_else(|| Exception::throw_internal(ctx, "too many custom element registries"))
    }

    fn decode(id: i32) -> Self {
        if id > 0 {
            Self::Scoped(id.unsigned_abs())
        } else {
            Self::Global(RealmId(u64::from(id.unsigned_abs())))
        }
    }

    fn registry(self) -> CustomElementRegistry {
        match self {
            Self::Global(_) => CustomElementRegistry::Global,
            Self::Scoped(id) => CustomElementRegistry::Scoped(id),
        }
    }
}

type Shared = (Rc<RefCell<RealmRegistry>>, Rc<RefCell<DocumentStore>>);

fn shared(ctx: &Ctx<'_>) -> Result<Shared> {
    let world = world(ctx)?;
    let world = world.borrow();
    Ok((world.registry(), Rc::clone(&world.runtime.documents)))
}

fn node_of<'js>(ctx: &Ctx<'js>, value: &Value<'js>) -> Result<NodeId> {
    host_node_id(ctx, value).ok_or_else(|| Exception::throw_type(ctx, "value is not a Node"))
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld — an isolated world has registries of its own.
fn global_world(ctx: &Ctx<'_>, document: u32) -> Result<Option<Rc<RefCell<World>>>> {
    let world = world(ctx)?;
    if world.borrow().is_isolated() {
        return Ok(Some(world));
    }
    let registry = world.borrow().registry();
    let owner = registry
        .borrow()
        .owner_world(NodeId::from_raw((document, 0)));
    Ok(owner)
}

fn registry_id(
    ctx: &Ctx<'_>,
    document: u32,
    registry: CustomElementRegistry,
) -> Result<Option<RegistryId>> {
    let (_, documents) = shared(ctx)?;
    let null = documents
        .borrow()
        .get(document)
        .is_none_or(|parsed| is_null(&parsed.document, registry));
    if null {
        return Ok(None);
    }
    Ok(match registry {
        CustomElementRegistry::Scoped(id) => Some(RegistryId::Scoped(id)),
        _ => {
            global_world(ctx, document)?.map(|world| RegistryId::Global(world.borrow().realm_id()))
        }
    })
}

fn registry_object<'js>(
    ctx: &Ctx<'js>,
    document: u32,
    registry: CustomElementRegistry,
) -> Result<Option<Object<'js>>> {
    let Some(id) = registry_id(ctx, document, registry)? else {
        return Ok(None);
    };
    if let RegistryId::Global(_) = id
        && let Some(owner) = global_world(ctx, document)?
    {
        super::build_realm(ctx, &owner)?;
    }
    let script_world = world(ctx)?.borrow().script_world();
    let (registry, _) = shared(ctx)?;
    let object = {
        let registry = registry.borrow();
        let elements = &registry.custom_elements;
        match id {
            RegistryId::Global(realm) => elements.global.get(&realm).cloned(),
            RegistryId::Scoped(id) => elements
                .scoped
                .get(&id)
                .filter(|registry| registry.script_world == script_world)
                .map(|registry| registry.object.clone()),
        }
    };
    object.map(|object| object.restore(ctx)).transpose()
}

pub(super) fn document_registry(ctx: &Ctx<'_>, node: NodeId) -> Result<CustomElementRegistry> {
    let (_, documents) = shared(ctx)?;
    let registry = documents
        .borrow()
        .get(node.document)
        .map_or(CustomElementRegistry::Null, |parsed| {
            parsed.document.base.custom_element_registry()
        });
    Ok(registry)
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#look-up-a-custom-element-registry
pub(super) fn look_up(ctx: &Ctx<'_>, node: NodeId) -> Result<CustomElementRegistry> {
    let (_, documents) = shared(ctx)?;
    let registry =
        documents
            .borrow()
            .get(node.document)
            .map_or(CustomElementRegistry::Null, |parsed| {
                parsed
                    .document
                    .base
                    .look_up_custom_element_registry(node.node)
            });
    Ok(registry)
}

// https://dom.spec.whatwg.org/#dom-element-customelementregistry
// https://dom.spec.whatwg.org/#dom-documentorshadowroot-customelementregistry
pub(super) fn registry_value<'js>(ctx: &Ctx<'js>, node: NodeId) -> Result<Value<'js>> {
    let registry = look_up(ctx, node)?;
    Ok(registry_object(ctx, node.document, registry)?.map_or_else(
        || Value::new_null(ctx.clone()),
        rquickjs::Object::into_value,
    ))
}

// https://dom.spec.whatwg.org/#flatten-element-creation-options
// https://dom.spec.whatwg.org/#dom-element-attachshadow
// https://dom.spec.whatwg.org/#dom-document-importnode
pub(super) fn requested_registry(
    ctx: &Ctx<'_>,
    document: NodeId,
    requested: &Persistent<Object<'static>>,
) -> Result<CustomElementRegistry> {
    let object = requested.clone().restore(ctx)?;
    let id: Option<i32> = own_engine(ctx)?
        .get::<_, Function>("identify")?
        .call((object,))?;
    let Some(id) = id.map(RegistryId::decode) else {
        return Err(Exception::throw_type(
            ctx,
            "customElementRegistry is not a CustomElementRegistry",
        ));
    };
    let own = {
        let (_, documents) = shared(ctx)?;
        let documents = documents.borrow();
        documents.get(document.document).map(|parsed| {
            let registry = parsed.document.base.custom_element_registry();
            (registry, is_global(&parsed.document, registry))
        })
    };
    match (id, own) {
        (RegistryId::Scoped(id), _) => Ok(CustomElementRegistry::Scoped(id)),
        (RegistryId::Global(_), Some((registry, true)))
            if registry_id(ctx, document.document, registry)? == Some(id) =>
        {
            Ok(CustomElementRegistry::Global)
        }
        _ => Err(throw_dom(
            ctx,
            "NotSupportedError",
            "a global registry only serves its own document",
        )),
    }
}

// https://dom.spec.whatwg.org/#flatten-element-creation-options
pub(super) fn requested_or_null(
    ctx: &Ctx<'_>,
    document: NodeId,
    requested: &host::NullableObject,
) -> Result<Option<CustomElementRegistry>> {
    match requested {
        host::NullableObject::Missing => Ok(None),
        host::NullableObject::Null => Ok(Some(CustomElementRegistry::Null)),
        host::NullableObject::Object(object) => requested_registry(ctx, document, object).map(Some),
    }
}

fn own_engine<'js>(ctx: &Ctx<'js>) -> Result<Object<'js>> {
    crate::js::bridge::object(ctx)?.get("__tbCustomElementEngine")
}

struct Hooks<'js> {
    home: Ctx<'js>,
    engine: Object<'js>,
}

impl<'js> Hooks<'js> {
    fn new(engine: Object<'js>) -> Result<Self> {
        let home = engine.get::<_, Function>("identify")?.realm()?;
        Ok(Self { home, engine })
    }

    fn call<A: rquickjs::function::IntoArgs<'js>>(&self, name: &str, arguments: A) -> Result<()> {
        self.engine.get::<_, Function>(name)?.call(arguments)
    }

    fn wrap(&self, nodes: &[NodeId]) -> Result<Array<'js>> {
        let array = Array::new(self.home.clone())?;
        for (index, node) in nodes.iter().enumerate() {
            array.set(index, wrap_node(&self.home, *node)?)?;
        }
        Ok(array)
    }
}

// https://chromedevtools.github.io/devtools-protocol/tot/Page/#method-createIsolatedWorld — every script world that defines elements reacts to a change once.
fn engines<'js>(ctx: &Ctx<'js>) -> Result<Vec<Hooks<'js>>> {
    let (own, registry) = {
        let world = world(ctx)?;
        let world = world.borrow();
        (world.realm_id(), world.registry())
    };
    let hooks: Vec<_> = {
        let registry = registry.borrow();
        let elements = &registry.custom_elements;
        let mut script_worlds: Vec<_> = elements.defining_realms.values().copied().collect();
        script_worlds.sort_unstable_by_key(|world| world.0);
        script_worlds.dedup();
        script_worlds
            .into_iter()
            .filter_map(|script_world| {
                elements
                    .engines
                    .iter()
                    .filter(|(_, engine)| engine.script_world == script_world)
                    .min_by_key(|(realm, _)| (**realm != own, realm.0))
                    .map(|(_, engine)| engine.hooks.clone())
            })
            .collect()
    };
    hooks
        .into_iter()
        .map(|hooks| Hooks::new(hooks.restore(ctx)?))
        .collect()
}

fn is_candidate(node: &Node) -> bool {
    node.element_data().is_some_and(|element| {
        element.name.ns == html_namespace() && is_valid_custom_element_name(&element.name.local)
    })
}

// https://dom.spec.whatwg.org/#concept-shadow-including-tree-order
fn candidates(documents: &DocumentStore, root: NodeId) -> Vec<NodeId> {
    let Some(parsed) = documents.get(root.document) else {
        return Vec::new();
    };
    shadow_including_inclusive_descendants(&parsed.document.base, root.node)
        .filter(|node| is_candidate(node))
        .map(|node| NodeId {
            document: root.document,
            node: node.id,
        })
        .collect()
}

enum Change {
    Children {
        removed: Vec<NodeId>,
        added: Vec<NodeId>,
        fieldset: Vec<NodeId>,
    },
    Attribute {
        target: NodeId,
        name: String,
        namespace: Option<String>,
        old: Option<String>,
        new: Option<String>,
        fieldset: Vec<NodeId>,
    },
    Adopted {
        elements: Vec<NodeId>,
        old_document: NodeId,
        new_document: NodeId,
    },
}

impl Change {
    fn deliver(&self, hooks: &Hooks<'_>) -> Result<()> {
        match self {
            Self::Children {
                removed,
                added,
                fieldset,
            } => hooks.call(
                "children",
                (
                    hooks.wrap(removed)?,
                    hooks.wrap(added)?,
                    hooks.wrap(fieldset)?,
                ),
            ),
            Self::Attribute {
                target,
                name,
                namespace,
                old,
                new,
                fieldset,
            } => hooks.call(
                "attribute",
                (
                    wrap_node(&hooks.home, *target)?,
                    name.as_str(),
                    nullable(&hooks.home, old.as_deref())?,
                    nullable(&hooks.home, new.as_deref())?,
                    nullable(&hooks.home, namespace.as_deref())?,
                    hooks.wrap(fieldset)?,
                ),
            ),
            Self::Adopted {
                elements,
                old_document,
                new_document,
            } => hooks.call(
                "adopted",
                (
                    hooks.wrap(elements)?,
                    wrap_node(&hooks.home, *old_document)?,
                    wrap_node(&hooks.home, *new_document)?,
                ),
            ),
        }
    }
}

fn nullable<'js>(ctx: &Ctx<'js>, text: Option<&str>) -> Result<Value<'js>> {
    match text {
        Some(text) => {
            rquickjs::String::from_str(ctx.clone(), text).map(rquickjs::String::into_value)
        }
        None => Ok(Value::new_null(ctx.clone())),
    }
}

struct Attributes<'a> {
    documents: &'a DocumentStore,
    later: HashMap<(NodeId, String, String), Option<String>>,
}

impl Attributes<'_> {
    // https://dom.spec.whatwg.org/#handle-attribute-changes — walking back from the last change, the value a change set is the old value of the next one.
    fn value_set(
        &mut self,
        target: NodeId,
        namespace: String,
        name: String,
        old: Option<String>,
    ) -> Option<String> {
        let current = self.documents.get(target.document).and_then(|parsed| {
            attribute_ns_value(&parsed.document.base, target.node, &namespace, &name)
        });
        self.later
            .insert((target, namespace, name), old)
            .unwrap_or(current)
    }
}

fn is_fieldset(base: &BaseDocument, target: NodeId) -> bool {
    is_html_element(base, target.node, "fieldset")
}

fn attribute_change(
    attributes: &mut Attributes<'_>,
    form_associated: bool,
    target: NodeId,
    (name, namespace, old): (String, String, Option<String>),
) -> Option<Change> {
    let documents = attributes.documents;
    let base = &documents.get(target.document)?.document.base;
    let new = attributes.value_set(target, namespace.clone(), name.clone(), old.clone());
    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#reset-the-form-owner
    let owns_controls = form_associated
        && namespace.is_empty()
        && matches!(name.as_str(), "id" | "form" | "disabled");
    if !owns_controls && !base.get_node(target.node).is_some_and(is_candidate) {
        return None;
    }
    // https://html.spec.whatwg.org/multipage/form-elements.html#concept-fieldset-disabled
    let fieldset = if owns_controls && name == "disabled" && is_fieldset(base, target) {
        candidates(documents, target)
    } else {
        Vec::new()
    };
    Some(Change::Attribute {
        target,
        name,
        namespace: (!namespace.is_empty()).then_some(namespace),
        old,
        new,
        fieldset,
    })
}

// https://html.spec.whatwg.org/multipage/form-elements.html#concept-fieldset-disabled
fn fieldset_of_moved_legend(
    documents: &DocumentStore,
    form_associated: bool,
    target: NodeId,
    removed: &[NodeId],
    added: &[NodeId],
) -> Option<Vec<NodeId>> {
    let is_legend = |node: &NodeId| {
        documents
            .get(node.document)
            .is_some_and(|parsed| is_html_element(&parsed.document.base, node.node, "legend"))
    };
    let affected = form_associated
        && documents
            .get(target.document)
            .is_some_and(|parsed| is_fieldset(&parsed.document.base, target))
        && removed.iter().chain(added).any(is_legend);
    affected.then(|| candidates(documents, target))
}

fn children_change(
    documents: &DocumentStore,
    form_associated: bool,
    target: NodeId,
    [removed, added]: [Vec<NodeId>; 2],
) -> Option<Change> {
    let elements = |roots: &[NodeId]| -> Vec<NodeId> {
        roots
            .iter()
            .flat_map(|root| candidates(documents, *root))
            .collect()
    };
    let fieldset = fieldset_of_moved_legend(documents, form_associated, target, &removed, &added)
        .unwrap_or_default();
    let (removed, added) = (elements(&removed), elements(&added));
    (form_associated || !removed.is_empty() || !added.is_empty()).then_some(Change::Children {
        removed,
        added,
        fieldset,
    })
}

fn adopted_change(documents: &DocumentStore, node: NodeId, old_document: NodeId) -> Option<Change> {
    let elements = candidates(documents, node);
    if elements.is_empty() || !documents.contains_node(old_document) {
        return None;
    }
    let new_document = NodeId {
        document: node.document,
        node: documents.get(node.document)?.document.base.root_node().id,
    };
    Some(Change::Adopted {
        elements,
        old_document,
        new_document,
    })
}

fn live_changes(registry: &mut RealmRegistry, mut changes: Vec<JournalEntry>) -> Vec<JournalEntry> {
    for change in &mut changes {
        match change {
            JournalEntry::ChildList {
                target,
                added,
                removed,
                ..
            } => {
                for node in [target].into_iter().chain(added).chain(removed) {
                    *node = registry.live_node_id(*node);
                }
            }
            JournalEntry::Attributes { target, .. }
            | JournalEntry::CharacterData { target, .. } => {
                *target = registry.live_node_id(*target);
            }
            JournalEntry::Adopted { node, .. } => *node = registry.live_node_id(*node),
        }
    }
    changes
}

// https://dom.spec.whatwg.org/#concept-node-insert
fn note_scoped_documents(
    elements: &mut CustomElements,
    documents: &DocumentStore,
    changes: &[JournalEntry],
) {
    if elements.scoped.is_empty() {
        return;
    }
    for change in changes {
        let JournalEntry::ChildList { added, .. } = change else {
            continue;
        };
        for root in added {
            let Some(parsed) = documents.get(root.document) else {
                continue;
            };
            let base = &parsed.document.base;
            if !is_connected(base, root.node) {
                continue;
            }
            for node in shadow_including_inclusive_descendants(base, root.node) {
                elements.add_scoped_document(
                    base.look_up_custom_element_registry(node.id),
                    root.document,
                );
            }
        }
    }
}

fn take_changes(ctx: &Ctx<'_>) -> Result<Vec<JournalEntry>> {
    let (registry, documents) = shared(ctx)?;
    let mut registry = registry.borrow_mut();
    let changes = registry
        .observers
        .take_custom_element_changes(&mut documents.borrow_mut());
    if changes.is_empty() {
        return Ok(changes);
    }
    let changes = live_changes(&mut registry, changes);
    note_scoped_documents(&mut registry.custom_elements, &documents.borrow(), &changes);
    Ok(changes)
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#enqueue-a-custom-element-callback-reaction
pub(crate) fn collect(ctx: &Ctx<'_>) -> Result<()> {
    let entries = take_changes(ctx)?;
    if entries.is_empty() {
        return Ok(());
    }
    let (registry, documents) = shared(ctx)?;
    let form_associated = registry.borrow().custom_elements.form_associated;
    let mut changes: Vec<Change> = {
        let documents = documents.borrow();
        let mut attributes = Attributes {
            documents: &documents,
            later: HashMap::new(),
        };
        entries
            .into_iter()
            .rev()
            .filter_map(|entry| match entry {
                JournalEntry::ChildList {
                    target,
                    added,
                    removed,
                    ..
                } => children_change(&documents, form_associated, target, [removed, added]),
                JournalEntry::Attributes {
                    target,
                    name,
                    namespace,
                    old_value,
                } => attribute_change(
                    &mut attributes,
                    form_associated,
                    target,
                    (name, namespace, old_value),
                ),
                JournalEntry::Adopted { node, old_document } => {
                    adopted_change(&documents, node, old_document)
                }
                JournalEntry::CharacterData { .. } => None,
            })
            .collect()
    };
    if changes.is_empty() {
        return Ok(());
    }
    changes.reverse();
    for hooks in engines(ctx)? {
        for change in &changes {
            change.deliver(&hooks)?;
        }
    }
    Ok(())
}

// https://dom.spec.whatwg.org/#move
pub(super) fn note_connected_move(ctx: &Ctx<'_>, node: NodeId) -> Result<()> {
    if !crate::js::reactions::any_defined(ctx)? {
        return Ok(());
    }
    let form_associated = {
        let (registry, _) = shared(ctx)?;
        let registry = registry.borrow();
        registry.custom_elements.form_associated
    };
    let changes = take_changes(ctx)?;
    let (elements, fieldset) = {
        let (_, documents) = shared(ctx)?;
        let documents = documents.borrow();
        let fieldset: Vec<NodeId> = changes
            .into_iter()
            .filter_map(|change| match change {
                JournalEntry::ChildList {
                    target,
                    added,
                    removed,
                    ..
                } => {
                    fieldset_of_moved_legend(&documents, form_associated, target, &removed, &added)
                }
                _ => None,
            })
            .flatten()
            .collect();
        (candidates(&documents, node), fieldset)
    };
    if elements.is_empty() && !form_associated {
        return Ok(());
    }
    for hooks in engines(ctx)? {
        hooks.call("moved", (hooks.wrap(&elements)?, hooks.wrap(&fieldset)?))?;
    }
    Ok(())
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#concept-try-upgrade
pub(super) fn upgrade(ctx: &Ctx<'_>, roots: &[NodeId]) -> Result<()> {
    if !crate::js::reactions::any_defined(ctx)? {
        return Ok(());
    }
    // https://dom.spec.whatwg.org/#concept-node-replace-all — the reactions of the nodes a replacement removed come before the upgrades of the nodes it inserted.
    collect(ctx)?;
    let elements: Vec<NodeId> = {
        let (_, documents) = shared(ctx)?;
        let documents = documents.borrow();
        roots
            .iter()
            .flat_map(|root| candidates(&documents, *root))
            .collect()
    };
    if elements.is_empty() {
        return Ok(());
    }
    for hooks in engines(ctx)? {
        hooks.call("upgrade", (hooks.wrap(&elements)?,))?;
    }
    Ok(())
}

// https://dom.spec.whatwg.org/#concept-create-element
pub(super) fn create_element<'js>(
    ctx: &Ctx<'js>,
    document: NodeId,
    name: QualName,
    is: bool,
    registry: Option<CustomElementRegistry>,
) -> Result<Value<'js>> {
    let may_be_defined = name.ns == html_namespace()
        && is_valid_custom_element_name(&name.local)
        && crate::js::reactions::any_defined(ctx)?;
    if may_be_defined {
        let used = match registry {
            Some(registry) => registry,
            None => look_up(ctx, document)?,
        };
        if let Some(object) = registry_object(ctx, document.document, used)? {
            let element: Value = own_engine(ctx)?.get::<_, Function>("create")?.call((
                wrap_node(ctx, document)?,
                name.local.as_str(),
                nullable(ctx, name.prefix.as_deref())?,
                object,
                false,
            ))?;
            if !element.is_undefined() {
                return Ok(element);
            }
        }
    }
    let is = is && name.ns == html_namespace();
    let element = new_element(ctx, document, name, registry)?;
    if may_be_defined {
        upgrade(ctx, &[element])?;
    }
    // https://dom.spec.whatwg.org/#concept-create-element — an element with an is value waits for its definition.
    if is {
        mark_defined(ctx, element, false)?;
    }
    wrap_node(ctx, element)
}

// https://dom.spec.whatwg.org/#concept-element-defined
fn mark_defined(ctx: &Ctx<'_>, element: NodeId, defined: bool) -> Result<()> {
    let (_, documents) = shared(ctx)?;
    if let Some(parsed) = documents.borrow_mut().get_mut(element.document) {
        parsed
            .document
            .base
            .mutate()
            .set_defined(element.node, defined);
    }
    Ok(())
}

// https://dom.spec.whatwg.org/#create-an-element-internal
pub(super) fn new_element(
    ctx: &Ctx<'_>,
    document: NodeId,
    name: QualName,
    registry: Option<CustomElementRegistry>,
) -> Result<NodeId> {
    let (_, documents) = shared(ctx)?;
    let mut documents = documents.borrow_mut();
    let Some(parsed) = documents.get_mut(document.document) else {
        return Err(Exception::throw_type(ctx, "no document"));
    };
    let registry = registry.unwrap_or_else(|| parsed.document.base.custom_element_registry());
    let mut mutator = parsed.document.base.mutate();
    let node = mutator.create_element(name, Vec::new());
    mutator.set_custom_element_registry(node, registry);
    Ok(NodeId {
        document: document.document,
        node,
    })
}

// https://dom.spec.whatwg.org/#concept-attach-a-shadow-root
pub(super) fn disables_shadow(ctx: &Ctx<'_>, host: NodeId) -> Result<bool> {
    if !is_custom_named(ctx, host)? || !crate::js::reactions::any_defined(ctx)? {
        return Ok(false);
    }
    own_engine(ctx)?
        .get::<_, Function>("disablesShadow")?
        .call((wrap_node(ctx, host)?,))
}

// https://dom.spec.whatwg.org/#shadowroot-available-to-element-internals
pub(super) fn note_attached_shadow(ctx: &Ctx<'_>, host: NodeId, shadow: NodeId) -> Result<()> {
    if !is_custom_named(ctx, host)? {
        return Ok(());
    }
    own_engine(ctx)?
        .get::<_, Function>("shadowAttached")?
        .call((wrap_node(ctx, host)?, wrap_node(ctx, shadow)?))
}

fn is_custom_named(ctx: &Ctx<'_>, node: NodeId) -> Result<bool> {
    let (_, documents) = shared(ctx)?;
    let documents = documents.borrow();
    Ok(documents
        .get(node.document)
        .and_then(|parsed| parsed.document.base.get_node(node.node))
        .is_some_and(is_candidate))
}

// https://html.spec.whatwg.org/multipage/parsing.html#insert-an-element-at-the-adjusted-insertion-location
pub(crate) fn react_to_parsed(ctx: &Ctx<'_>) -> Result<()> {
    if crate::js::reactions::any_defined(ctx)? {
        crate::js::reactions::flush(ctx)?;
    }
    Ok(())
}

// https://html.spec.whatwg.org/multipage/parsing.html#create-an-element-for-the-token
pub(crate) fn construct_for_token(
    ctx: &Ctx<'_>,
    document: u32,
    name: &QualName,
    attributes: &[Attribute],
    registry: CustomElementRegistry,
) -> Result<Option<NodeId>> {
    if !crate::js::reactions::any_defined(ctx)? {
        return Ok(None);
    }
    let Some(object) = registry_object(ctx, document, registry)? else {
        return Ok(None);
    };
    let engine = own_engine(ctx)?;
    let defined: bool = engine
        .get::<_, Function>("defines")?
        .call((object.clone(), name.local.as_str()))?;
    let root = {
        let (_, documents) = shared(ctx)?;
        let documents = documents.borrow();
        document_root(&documents, document)
    };
    let Some(root) = root.filter(|_| defined) else {
        return Ok(None);
    };
    let world = world(ctx)?;
    let stack_is_empty = {
        let world = world.borrow();
        let state = &mut world.doc_mut().state;
        state.throw_on_dynamic_markup_insertion += 1;
        state.script_nesting_level == 0
            && state.parser_calling_script == crate::document::parser::CallingScript::None
    };
    if stack_is_empty {
        crate::js::deliver_parser_mutations(ctx);
    }
    let constructed = (|| {
        crate::js::reactions::enter(ctx)?;
        let element = engine.get::<_, Function>("create")?.call((
            wrap_node(ctx, root)?,
            name.local.as_str(),
            nullable(ctx, name.prefix.as_deref())?,
            object,
            stack_is_empty,
        ));
        let element = element.and_then(|element: Value| {
            append_attributes(ctx, node_of(ctx, &element)?, attributes)?;
            Ok(element)
        });
        node_of(ctx, &crate::js::reactions::finish(ctx, element)?)
    })();
    let world = world.borrow();
    let state = &mut world.doc_mut().state;
    state.throw_on_dynamic_markup_insertion =
        state.throw_on_dynamic_markup_insertion.saturating_sub(1);
    constructed.map(Some)
}

// https://dom.spec.whatwg.org/#concept-element-attributes-append
fn append_attributes(ctx: &Ctx<'_>, element: NodeId, attributes: &[Attribute]) -> Result<()> {
    let (_, documents) = shared(ctx)?;
    let mut documents = documents.borrow_mut();
    let Some(parsed) = documents.get_mut(element.document) else {
        return Ok(());
    };
    for attribute in attributes {
        parsed.document.base.mutate().set_attribute_dom(
            element.node,
            attribute.name.clone(),
            attribute.value.clone(),
        );
        parsed.document.record(JournalEntry::Attributes {
            target: element,
            name: attribute.name.local.to_string(),
            namespace: attribute.name.ns.to_string(),
            old_value: None,
        });
    }
    Ok(())
}

pub(super) fn install(ctx: &Ctx<'_>) -> Result<()> {
    let globals = crate::js::bridge::object(ctx)?;
    crate::js::host_fn::register_host_fns!(
        globals,
        ctx,
        [
            ("__tbCustomElementAgent", 0, wrap_agent),
            ("__tbCustomElementRegistryOf", 1, wrap_registry_of),
            ("__tbRegisterCustomElementRegistry", 2, wrap_register),
            ("__tbNoteCustomDefined", 1, wrap_note_defined),
            ("__tbUpgradeCandidates", 3, wrap_upgrade_candidates),
            ("__tbInitializeCustomElementRegistry", 2, wrap_initialize),
            ("__tbCreateCustomElement", 2, wrap_create_custom_element),
            ("__tbCreateFailedElement", 4, wrap_create_failed_element),
            ("__tbAcceptConstructed", 5, wrap_accept_constructed),
            ("__tbCustomElementAttributes", 1, wrap_attributes),
            ("__tbSetDefined", 1, wrap_set_defined),
            (
                "__tbPerformMicrotaskCheckpoint",
                0,
                wrap_microtask_checkpoint
            ),
            (
                "__tbReportConstructorError",
                2,
                wrap_report_constructor_error
            ),
            ("__tbFallbackPrototype", 1, wrap_fallback_prototype),
            ("__tbValidCustomElementName", 1, wrap_valid_name),
        ],
    );
    Ok(())
}

pub(crate) fn capture(ctx: &Ctx<'_>) -> Result<()> {
    let hooks = Persistent::save(ctx, own_engine(ctx)?);
    let world = world(ctx)?;
    let world = world.borrow();
    world
        .registry()
        .borrow_mut()
        .custom_elements
        .engines
        .insert(
            world.realm_id(),
            Engine {
                script_world: world.script_world(),
                hooks,
            },
        );
    Ok(())
}

fn agent(ctx: Ctx<'_>) -> Result<Object<'_>> {
    let script_world = world(&ctx)?.borrow().script_world();
    let (registry, _) = shared(&ctx)?;
    let known = registry
        .borrow()
        .custom_elements
        .agents
        .get(&script_world)
        .cloned();
    if let Some(agent) = known {
        return agent.restore(&ctx);
    }
    let agent = Object::new(ctx.clone())?;
    agent.set_prototype(None)?;
    registry
        .borrow_mut()
        .custom_elements
        .agents
        .insert(script_world, Persistent::save(&ctx, agent.clone()));
    Ok(agent)
}

fn registry_of<'js>(ctx: Ctx<'js>, node: Value<'js>) -> Result<Value<'js>> {
    let node = node_of(&ctx, &node)?;
    registry_value(&ctx, node)
}

fn record_changes(ctx: &Ctx<'_>) -> Result<()> {
    let (registry, documents) = shared(ctx)?;
    registry
        .borrow_mut()
        .observers
        .record_custom_element_changes(true, &mut documents.borrow_mut());
    Ok(())
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#dom-customelementregistry
fn register<'js>(ctx: Ctx<'js>, object: Object<'js>, scoped: bool) -> Result<i32> {
    let (realm, script_world, registry) = {
        let world = world(&ctx)?;
        let world = world.borrow();
        (world.realm_id(), world.script_world(), world.registry())
    };
    let object = Persistent::save(&ctx, object);
    if !scoped {
        registry
            .borrow_mut()
            .custom_elements
            .global
            .insert(realm, object);
        return RegistryId::Global(realm).encode(&ctx);
    }
    let id = {
        let mut registry = registry.borrow_mut();
        let elements = &mut registry.custom_elements;
        elements.last_scoped += 1;
        elements.scoped.insert(
            elements.last_scoped,
            ScopedRegistry {
                object,
                realm,
                script_world,
                documents: Vec::new(),
            },
        );
        elements.last_scoped
    };
    record_changes(&ctx)?;
    RegistryId::Scoped(id).encode(&ctx)
}

fn note_defined(ctx: Ctx<'_>, form_associated: bool) -> Result<()> {
    let (realm, script_world, registry) = {
        let world = world(&ctx)?;
        let world = world.borrow();
        (world.realm_id(), world.script_world(), world.registry())
    };
    {
        let mut registry = registry.borrow_mut();
        let elements = &mut registry.custom_elements;
        elements.defining_realms.insert(realm, script_world);
        elements.form_associated |= form_associated;
    }
    record_changes(&ctx)
}

fn wrap_all<'js>(ctx: &Ctx<'js>, nodes: &[NodeId]) -> Result<Array<'js>> {
    let array = Array::new(ctx.clone())?;
    for (index, node) in nodes.iter().enumerate() {
        array.set(index, wrap_node(ctx, *node)?)?;
    }
    Ok(array)
}

fn with_registry(
    ctx: &Ctx<'_>,
    id: RegistryId,
    elements: Vec<NodeId>,
    local_name: Option<&str>,
) -> Result<Vec<NodeId>> {
    let (_, documents) = shared(ctx)?;
    let mut found = Vec::new();
    for element in elements {
        let registry = {
            let documents = documents.borrow();
            let Some(data) = documents
                .get(element.document)
                .and_then(|parsed| parsed.document.base.get_node(element.node))
                .and_then(Node::element_data)
            else {
                continue;
            };
            if local_name.is_some_and(|name| data.name.local.as_str() != name) {
                continue;
            }
            data.custom_element_registry()
        };
        if registry_id(ctx, element.document, registry)? == Some(id) {
            found.push(element);
        }
    }
    Ok(found)
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#upgrade-particular-elements-within-a-document
// https://html.spec.whatwg.org/multipage/custom-elements.html#dom-customelementregistry-upgrade
fn upgrade_candidates<'js>(
    ctx: Ctx<'js>,
    id: i32,
    root: Value<'js>,
    local_name: Option<String>,
) -> Result<Array<'js>> {
    let id = RegistryId::decode(id);
    let elements = {
        let (registry, documents) = shared(&ctx)?;
        let registry = registry.borrow();
        let documents = documents.borrow();
        let roots = match (root.is_null(), id) {
            (false, _) => vec![node_of(&ctx, &root)?],
            (true, RegistryId::Global(_)) => {
                let world = world(&ctx)?;
                let main = world.borrow().main_document_id();
                main.and_then(|id| document_root(&documents, id))
                    .into_iter()
                    .collect()
            }
            (true, RegistryId::Scoped(id)) => registry
                .custom_elements
                .scoped
                .get(&id)
                .into_iter()
                .flat_map(|registry| &registry.documents)
                .filter_map(|document| document_root(&documents, *document))
                .collect(),
        };
        roots
            .into_iter()
            .flat_map(|root| candidates(&documents, root))
            .collect()
    };
    wrap_all(
        &ctx,
        &with_registry(&ctx, id, elements, local_name.as_deref())?,
    )
}

fn document_root(documents: &DocumentStore, document: u32) -> Option<NodeId> {
    documents.get(document).map(|parsed| NodeId {
        document,
        node: parsed.document.base.root_node().id,
    })
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#dom-customelementregistry-initialize
fn initialize<'js>(ctx: Ctx<'js>, id: i32, root: Value<'js>) -> Result<Array<'js>> {
    let root = node_of(&ctx, &root)?;
    let id = RegistryId::decode(id);
    let (registry, documents) = shared(&ctx)?;
    let (is_document, own) = {
        let documents = documents.borrow();
        let Some(parsed) = documents.get(root.document) else {
            return Err(Exception::throw_type(&ctx, "stale node"));
        };
        let base = &parsed.document.base;
        (
            base.root_node().id == root.node,
            base.custom_element_registry(),
        )
    };
    let scoped = matches!(id, RegistryId::Scoped(_));
    if !scoped && (is_document || registry_id(&ctx, root.document, own)? != Some(id)) {
        return Err(throw_dom(
            &ctx,
            "NotSupportedError",
            "a global registry only initializes nodes of its own document",
        ));
    }
    let descendants = {
        let mut registry = registry.borrow_mut();
        let mut documents = documents.borrow_mut();
        let Some(parsed) = documents.get_mut(root.document) else {
            return Err(Exception::throw_type(&ctx, "stale node"));
        };
        if is_document && is_null(&parsed.document, own) {
            parsed
                .document
                .base
                .set_custom_element_registry(id.registry());
        }
        let mut descendants = Vec::new();
        let mut pending = vec![root.node];
        while let Some(node) = pending.pop() {
            let found = parsed.document.base.look_up_custom_element_registry(node);
            let Some(current) = parsed.document.base.get_node(node) else {
                continue;
            };
            pending.extend(current.children_iter(parsed.document.base.tree()).rev());
            let is_element = matches!(current.data, NodeData::Element(_));
            let is_shadow_root = matches!(current.data, NodeData::ShadowRoot { .. });
            if (is_element || is_shadow_root) && is_null(&parsed.document, found) {
                parsed
                    .document
                    .base
                    .mutate()
                    .set_custom_element_registry(node, id.registry());
                if is_element {
                    registry
                        .custom_elements
                        .add_scoped_document(id.registry(), root.document);
                }
            }
            if is_element {
                descendants.push(NodeId {
                    document: root.document,
                    node,
                });
            }
        }
        descendants
    };
    let elements = {
        let documents = documents.borrow();
        descendants
            .into_iter()
            .filter(|element| {
                documents
                    .get(element.document)
                    .and_then(|parsed| parsed.document.base.get_node(element.node))
                    .is_some_and(is_candidate)
            })
            .collect()
    };
    wrap_all(&ctx, &with_registry(&ctx, id, elements, None)?)
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#html-element-constructors
fn create_custom_element(ctx: Ctx<'_>, name: String, id: i32) -> Result<Value<'_>> {
    let document = world(&ctx)?.borrow().main_document_id();
    let Some(document) = document else {
        return Err(Exception::throw_type(&ctx, "the window has no document"));
    };
    let element = new_element(
        &ctx,
        NodeId::from_raw((document, 0)),
        html_name(None, &name),
        Some(RegistryId::decode(id).registry()),
    )?;
    wrap_node(&ctx, element)
}

fn html_name(prefix: Option<String>, name: &str) -> QualName {
    QualName::new(
        prefix.map(Prefix::from),
        html_namespace(),
        LocalName::from(name),
    )
}

// https://dom.spec.whatwg.org/#concept-create-element
fn create_failed_element<'js>(
    ctx: Ctx<'js>,
    document: Value<'js>,
    name: String,
    prefix: Option<String>,
    id: i32,
) -> Result<Value<'js>> {
    let document = node_of(&ctx, &document)?;
    let element = new_element(
        &ctx,
        document,
        html_name(prefix, &name),
        Some(RegistryId::decode(id).registry()),
    )?;
    let element = wrap_node(&ctx, element)?;
    become_unknown(&ctx, &element)?;
    Ok(element)
}

// https://html.spec.whatwg.org/multipage/dom.html#htmlunknownelement
fn become_unknown<'js>(ctx: &Ctx<'js>, element: &Value<'js>) -> Result<()> {
    let node = node_of(ctx, element)?;
    match element.as_object() {
        Some(element) => element.set_prototype(
            super::node_wrapper_prototype(ctx, node, "HTMLUnknownElement")?.as_ref(),
        ),
        None => Ok(()),
    }
}

// https://dom.spec.whatwg.org/#concept-create-element
fn accept_constructed<'js>(
    ctx: Ctx<'js>,
    result: Value<'js>,
    document: Value<'js>,
    name: String,
    prefix: Option<String>,
    id: i32,
) -> Result<()> {
    let document = node_of(&ctx, &document)?;
    let not_an_element = || {
        Exception::throw_type(
            &ctx,
            "the custom element constructor did not return an HTMLElement",
        )
    };
    let element = host_node_id(&ctx, &result).ok_or_else(not_an_element)?;
    let (_, documents) = shared(&ctx)?;
    let mut documents = documents.borrow_mut();
    let Some(parsed) = documents.get_mut(element.document) else {
        return Err(not_an_element());
    };
    let Some(node) = parsed.document.base.get_node_mut(element.node) else {
        return Err(not_an_element());
    };
    let attached = node.parent.is_some();
    let has_children = node.has_children();
    let Some(data) = node
        .element_data_mut()
        .filter(|data| data.name.ns == html_namespace())
    else {
        return Err(not_an_element());
    };
    let problem = if data.attrs.iter().next().is_some() {
        Some("the custom element constructor added attributes")
    } else if has_children {
        Some("the custom element constructor added children")
    } else if attached {
        Some("the custom element constructor inserted the element")
    } else if element.document != document.document {
        Some("the custom element constructor returned an element of another document")
    } else if data.name.local.as_str() != name {
        Some("the custom element constructor returned an element with another local name")
    } else {
        None
    };
    if let Some(problem) = problem {
        drop(documents);
        return Err(throw_dom(&ctx, "NotSupportedError", problem));
    }
    data.name.prefix = prefix.map(Prefix::from);
    data.set_custom_element_registry(RegistryId::decode(id).registry());
    Ok(())
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#concept-upgrade-an-element
fn attributes<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<Array<'js>> {
    let element = node_of(&ctx, &element)?;
    let found: Vec<_> = {
        let (_, documents) = shared(&ctx)?;
        let documents = documents.borrow();
        documents
            .get(element.document)
            .and_then(|parsed| parsed.document.base.get_node(element.node))
            .and_then(Node::element_data)
            .map_or_default(|data| {
                data.attrs
                    .iter()
                    .map(|attribute| {
                        (
                            attribute.name.local.to_string(),
                            attribute.value.clone(),
                            attribute.name.ns.to_string(),
                        )
                    })
                    .collect()
            })
    };
    let array = Array::new(ctx.clone())?;
    for (index, (name, value, namespace)) in found.into_iter().enumerate() {
        let attribute = Array::new(ctx.clone())?;
        attribute.set(0, name)?;
        attribute.set(
            1,
            rquickjs::String::from_utf16(ctx.clone(), &value.units())?,
        )?;
        attribute.set(
            2,
            nullable(&ctx, (!namespace.is_empty()).then_some(&*namespace))?,
        )?;
        array.set(index, attribute)?;
    }
    Ok(array)
}

// https://dom.spec.whatwg.org/#concept-element-defined
fn set_defined<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<()> {
    mark_defined(&ctx, node_of(&ctx, &element)?, true)
}

// https://html.spec.whatwg.org/multipage/webappapis.html#report-an-exception
fn report_constructor_error<'js>(ctx: Ctx<'js>, constructor: Function<'js>, error: Value<'js>) {
    let home = constructor.realm().unwrap_or(ctx);
    super::report_exception_value(&home, error, 0, "");
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#html-element-constructors
fn fallback_prototype<'js>(ctx: Ctx<'js>, new_target: Function<'js>) -> Result<Object<'js>> {
    let home = world(&new_target.realm()?)?;
    let prototype = home.borrow().brand("HTMLElement");
    prototype
        .ok_or_else(|| Exception::throw_internal(&ctx, "the realm has no HTMLElement prototype"))?
        .restore(&ctx)
}

// https://html.spec.whatwg.org/multipage/webappapis.html#clean-up-after-running-a-callback
fn microtask_checkpoint(ctx: Ctx<'_>) {
    crate::js::perform_microtask_checkpoint(&ctx);
}

fn valid_name(_ctx: Ctx<'_>, name: String) -> bool {
    is_valid_custom_element_name(&name)
}

crate::js::host_fn::host_fn!(wrap_agent = agent(ctx) -> try Object<'js>);
crate::js::host_fn::host_fn!(wrap_registry_of = registry_of(ctx, node: Value<'js>) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_register = register(ctx, object: Object<'js>, scoped: bool) -> try i32);
crate::js::host_fn::host_fn!(wrap_note_defined = note_defined(ctx, form_associated: bool) -> try ());
crate::js::host_fn::host_fn!(wrap_upgrade_candidates = upgrade_candidates(ctx, id: i32, root: Value<'js>, local_name: Option<String>) -> try Array<'js>);
crate::js::host_fn::host_fn!(wrap_initialize = initialize(ctx, id: i32, root: Value<'js>) -> try Array<'js>);
crate::js::host_fn::host_fn!(wrap_create_custom_element = create_custom_element(ctx, name: String, id: i32) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_create_failed_element = create_failed_element(ctx, document: Value<'js>, name: String, prefix: Option<String>, id: i32) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_accept_constructed = accept_constructed(ctx, result: Value<'js>, document: Value<'js>, name: String, prefix: Option<String>, id: i32) -> try ());
crate::js::host_fn::host_fn!(wrap_attributes = attributes(ctx, element: Value<'js>) -> try Array<'js>);
crate::js::host_fn::host_fn!(wrap_set_defined = set_defined(ctx, element: Value<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_report_constructor_error = report_constructor_error(ctx, constructor: Function<'js>, error: Value<'js>) -> ());
crate::js::host_fn::host_fn!(wrap_fallback_prototype = fallback_prototype(ctx, new_target: Function<'js>) -> try Object<'js>);
crate::js::host_fn::host_fn!(wrap_microtask_checkpoint = microtask_checkpoint(ctx) -> ());
crate::js::host_fn::host_fn!(wrap_valid_name = valid_name(ctx, name: String) -> bool);
