// https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#reflecting-content-attributes-in-idl-attributes:element

use rquickjs::{Array, Ctx, Exception, Function, Object, Result, Symbol, Value};

use crate::documents::{ElementReference, ReferenceKey, ReferenceSource};
use crate::dom::tree::{BlitzId, NodeId, attr, in_reflection_scope};
use crate::js::bindings::{
    find_element_by_id, host_node_id, remove_attribute_sync, set_attribute_sync, world_for_node,
    wrap_node,
};
use crate::js::world::ElementReferenceCache;

// https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#reflected-target
#[derive(Clone, PartialEq, Eq, Hash)]
pub(crate) struct ReflectedReference {
    pub(crate) document: u32,
    pub(crate) key: ReferenceKey,
}

impl ReflectedReference {
    pub(crate) fn on_element(element: NodeId, content: &str) -> Self {
        Self::new(element, ReferenceSource::Element, content)
    }

    pub(crate) fn on_internals(element: NodeId, content: &str) -> Self {
        Self::new(element, ReferenceSource::Internals, content)
    }

    fn new(element: NodeId, source: ReferenceSource, content: &str) -> Self {
        Self {
            document: element.document,
            key: ReferenceKey {
                element: element.node,
                source,
                attribute: content.to_owned(),
            },
        }
    }

    fn element(&self) -> NodeId {
        NodeId {
            document: self.document,
            node: self.key.element,
        }
    }

    fn content<'a>(&self, base: &'a blitz_dom::BaseDocument) -> Option<&'a str> {
        match self.key.source {
            ReferenceSource::Element => attr(base, self.key.element, &self.key.attribute),
            ReferenceSource::Internals => None,
        }
    }
}

pub(crate) fn get_element_reference<'js>(
    ctx: &Ctx<'js>,
    reference: &ReflectedReference,
) -> Result<Value<'js>> {
    let element = reference.element();
    let world = world_for_node(ctx, element)?;
    let found = {
        let world = world.borrow();
        let Some(parsed) = world.document(element) else {
            return Ok(Value::new_null(ctx.clone()));
        };
        attr_associated_element(&parsed, reference)
    };
    match found {
        Some(node) => wrap_node(ctx, node),
        None => Ok(Value::new_null(ctx.clone())),
    }
}

// https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#reflecting-content-attributes-in-idl-attributes:element
pub(crate) fn get_element_reference_list<'js>(
    ctx: &Ctx<'js>,
    reference: &ReflectedReference,
) -> Result<Value<'js>> {
    let element = reference.element();
    let world = world_for_node(ctx, element)?;
    let nodes = {
        let world = world.borrow();
        let Some(parsed) = world.document(element) else {
            return Ok(Value::new_null(ctx.clone()));
        };
        attr_associated_elements(&parsed, reference)
    };
    let Some(nodes) = nodes else {
        return Ok(Value::new_null(ctx.clone()));
    };
    let caller = crate::js::bindings::world(ctx)?;
    let cached = caller
        .borrow()
        .handles
        .caches
        .element_reference_cache
        .get(reference)
        .map(|entry| (entry.nodes.clone(), entry.object.clone()));
    if let Some((contents, object)) = cached
        && contents == nodes
    {
        return object.restore(ctx);
    }
    let array = Array::new(ctx.clone())?;
    for (index, node) in nodes.iter().enumerate() {
        array.set(index, wrap_node(ctx, *node)?)?;
    }
    let value = freeze(ctx, array.into_value())?;
    caller
        .borrow_mut()
        .handles
        .caches
        .element_reference_cache
        .insert(
            reference.clone(),
            ElementReferenceCache {
                nodes,
                object: rquickjs::Persistent::save(ctx, value.clone()),
            },
        );
    Ok(value)
}

pub(crate) fn set_element_reference<'js>(
    ctx: &Ctx<'js>,
    reference: &ReflectedReference,
    value: Value<'js>,
) -> Result<()> {
    if value.is_null() || value.is_undefined() {
        return remove_reference(ctx, reference);
    }
    let target = element_argument(ctx, &value)?;
    // https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#reflecting-content-attributes-in-idl-attributes:element
    store_reference(ctx, reference, ElementReference::Element(target))
}

pub(crate) fn set_element_reference_list<'js>(
    ctx: &Ctx<'js>,
    reference: &ReflectedReference,
    value: Value<'js>,
) -> Result<()> {
    if value.is_null() || value.is_undefined() {
        return remove_reference(ctx, reference);
    }
    let elements = element_list_argument(ctx, &value)?;
    store_reference(ctx, reference, ElementReference::Elements(elements))
}

// https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#set-the-content-attribute
fn store_reference(
    ctx: &Ctx<'_>,
    reference: &ReflectedReference,
    value: ElementReference,
) -> Result<()> {
    let element = reference.element();
    if reference.key.source == ReferenceSource::Element {
        set_attribute_sync(ctx, element, &reference.key.attribute, "")?;
    }
    let world = world_for_node(ctx, element)?;
    if let Some(mut parsed) = world.borrow().document_mut(element) {
        parsed
            .document
            .set_element_reference(reference.key.clone(), value);
    }
    Ok(())
}

// https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#delete-the-content-attribute
fn remove_reference(ctx: &Ctx<'_>, reference: &ReflectedReference) -> Result<()> {
    let element = reference.element();
    if reference.key.source == ReferenceSource::Element {
        return remove_attribute_sync(ctx, element, "", &reference.key.attribute, false);
    }
    let world = world_for_node(ctx, element)?;
    if let Some(mut parsed) = world.borrow().document_mut(element) {
        parsed.document.clear_element_reference(&reference.key);
    }
    Ok(())
}

// https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#reflecting-content-attributes-in-idl-attributes:element
fn attr_associated_element(
    parsed: &crate::Parsed,
    reference: &ReflectedReference,
) -> Option<NodeId> {
    let base = &parsed.document.base;
    let element = reference.key.element;
    if let Some(ElementReference::Element(target)) =
        parsed.document.element_reference(&reference.key)
    {
        return in_reflection_scope(base, reference.element(), *target).then_some(*target);
    }
    let value = reference.content(base)?;
    element_with_id(base, parsed.id, element, value)
}

// https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#reflecting-content-attributes-in-idl-attributes:element
fn attr_associated_elements(
    parsed: &crate::Parsed,
    reference: &ReflectedReference,
) -> Option<Vec<NodeId>> {
    let base = &parsed.document.base;
    let element = reference.key.element;
    if let Some(ElementReference::Elements(elements)) =
        parsed.document.element_reference(&reference.key)
    {
        return Some(
            elements
                .iter()
                .copied()
                .filter(|target| in_reflection_scope(base, reference.element(), *target))
                .collect(),
        );
    }
    let value = reference.content(base)?;
    Some(
        value
            .split([' ', '\t', '\n', '\u{c}', '\r'])
            .filter(|token| !token.is_empty())
            .filter_map(|id| element_with_id(base, parsed.id, element, id))
            .collect(),
    )
}

// https://dom.spec.whatwg.org/#concept-id
fn element_with_id(
    base: &blitz_dom::BaseDocument,
    document: u32,
    element: BlitzId,
    id: &str,
) -> Option<NodeId> {
    find_element_by_id(base, document, tree_root(base, element), id)
}

fn tree_root(base: &blitz_dom::BaseDocument, node: BlitzId) -> BlitzId {
    let mut root = node;
    while let Some(parent) = base.get_node(root).and_then(|node| node.parent) {
        root = parent;
    }
    root
}

// https://webidl.spec.whatwg.org/#es-interface
fn element_argument<'js>(ctx: &Ctx<'js>, value: &Value<'js>) -> Result<NodeId> {
    let node = host_node_id(ctx, value)
        .ok_or_else(|| Exception::throw_type(ctx, "value is not an Element"))?;
    let world = world_for_node(ctx, node)?;
    let is_element = world.borrow().document(node).is_some_and(|parsed| {
        parsed
            .document
            .base
            .get_node(node.node)
            .and_then(|node| node.element_data())
            .is_some()
    });
    if !is_element {
        return Err(Exception::throw_type(ctx, "value is not an Element"));
    }
    Ok(node)
}

// https://webidl.spec.whatwg.org/#es-frozen-array
fn element_list_argument<'js>(ctx: &Ctx<'js>, value: &Value<'js>) -> Result<Vec<NodeId>> {
    let not_iterable = || Exception::throw_type(ctx, "value is not iterable");
    let object = value.as_object().ok_or_else(not_iterable)?;
    let method: Value = object.get(Symbol::iterator(ctx.clone()))?;
    let method = method.as_function().ok_or_else(not_iterable)?;
    let mut call = rquickjs::function::Args::new(ctx.clone(), 0);
    call.this(object.clone())?;
    let iterator: Object = method.call_arg(call)?;
    let next: Function = iterator.get("next")?;
    let mut elements = Vec::new();
    loop {
        let mut call = rquickjs::function::Args::new(ctx.clone(), 0);
        call.this(iterator.clone())?;
        let step: Object = next.call_arg(call)?;
        if step.get::<_, bool>("done")? {
            return Ok(elements);
        }
        let item: Value = step.get("value")?;
        elements.push(element_argument(ctx, &item)?);
    }
}

// https://webidl.spec.whatwg.org/#es-frozen-array
fn freeze<'js>(ctx: &Ctx<'js>, value: Value<'js>) -> Result<Value<'js>> {
    let object: Object = ctx.globals().get("Object")?;
    let freeze: Function = object.get("freeze")?;
    freeze.call((value,))
}
