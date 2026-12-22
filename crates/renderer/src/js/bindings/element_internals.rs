// https://html.spec.whatwg.org/multipage/custom-elements.html#the-elementinternals-interface

use super::element_reference::{
    ReflectedReference, get_element_reference, get_element_reference_list, set_element_reference,
    set_element_reference_list,
};
use super::{host_node_id, owning_world, wrap_node};
use crate::dom::forms;
use crate::dom::tree::{NodeId, form_owner_of};
use rquickjs::{Array, Ctx, Exception, Object, Result, Value};

pub(super) fn install(globals: &Object<'_>) -> Result<()> {
    crate::js::host_fn::register_host_fns!(
        globals,
        globals.ctx(),
        [
            ("__tbSetFormAssociated", 1, wrap_set_form_associated),
            ("__tbIsFormAssociated", 1, wrap_is_form_associated),
            ("__tbSetCustomState", 3, wrap_set_custom_state),
            ("__tbSetInternalsSemantic", 3, wrap_set_internals_semantic),
            ("__tbInternalsElement", 2, wrap_internals_element),
            ("__tbSetInternalsElement", 3, wrap_set_internals_element),
            ("__tbInternalsElements", 2, wrap_internals_elements),
            ("__tbSetInternalsElements", 3, wrap_set_internals_elements),
            ("__tbFormOwner", 1, wrap_form_owner),
            ("__tbFormElements", 1, wrap_form_elements),
            ("__tbFieldSetElements", 1, wrap_fieldset_elements),
        ],
    );
    Ok(())
}

fn node_of<'js>(ctx: &Ctx<'js>, element: &Value<'js>) -> Result<NodeId> {
    host_node_id(ctx, element).ok_or_else(|| Exception::throw_type(ctx, "value is not an Element"))
}

fn read<'js, R>(
    ctx: &Ctx<'js>,
    element: &Value<'js>,
    f: impl FnOnce(&crate::Parsed, NodeId) -> R,
) -> Result<Option<R>> {
    let node = node_of(ctx, element)?;
    let Some(world) = owning_world(ctx, node) else {
        return Ok(None);
    };
    let world = world.borrow();
    Ok(world.document(node).map(|parsed| f(&parsed, node)))
}

fn write<'js>(
    ctx: &Ctx<'js>,
    element: &Value<'js>,
    f: impl FnOnce(&mut crate::Parsed, NodeId),
) -> Result<()> {
    let node = node_of(ctx, element)?;
    if let Some(world) = owning_world(ctx, node)
        && let Some(mut parsed) = world.borrow().document_mut(node)
    {
        f(&mut parsed, node);
    }
    Ok(())
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#form-associated-custom-element
fn set_form_associated<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<()> {
    write(&ctx, &element, |parsed, node| {
        parsed
            .document
            .base
            .mutate()
            .set_form_associated_custom(node.node);
    })
}

fn is_form_associated<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<bool> {
    let found = read(&ctx, &element, |parsed, node| {
        forms::is_form_associated_custom(&parsed.document.base, node.node)
    })?;
    Ok(found.unwrap_or(false))
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#states-set
fn set_custom_state<'js>(
    ctx: Ctx<'js>,
    element: Value<'js>,
    state: String,
    present: bool,
) -> Result<()> {
    write(&ctx, &element, |parsed, node| {
        parsed
            .document
            .base
            .mutate()
            .set_custom_state(node.node, &state, present);
    })
}

// https://html.spec.whatwg.org/multipage/dom.html#internal-content-attribute-map
fn set_internals_semantic<'js>(
    ctx: Ctx<'js>,
    element: Value<'js>,
    attribute: String,
    value: Option<String>,
) -> Result<()> {
    write(&ctx, &element, |parsed, node| {
        let Some(element) = parsed
            .document
            .base
            .get_node_mut(node.node)
            .and_then(blitz_dom::Node::element_data_mut)
        else {
            return;
        };
        let semantics = &mut element.custom_element.get_or_insert_default().semantics;
        semantics.retain(|(name, _)| *name != attribute);
        if let Some(value) = value {
            semantics.push((attribute, value));
        }
    })
}

fn internals_element<'js>(
    ctx: Ctx<'js>,
    element: Value<'js>,
    attribute: String,
) -> Result<Value<'js>> {
    let node = node_of(&ctx, &element)?;
    get_element_reference(&ctx, &ReflectedReference::on_internals(node, &attribute))
}

fn set_internals_element<'js>(
    ctx: Ctx<'js>,
    element: Value<'js>,
    attribute: String,
    value: Value<'js>,
) -> Result<()> {
    let node = node_of(&ctx, &element)?;
    set_element_reference(
        &ctx,
        &ReflectedReference::on_internals(node, &attribute),
        value,
    )
}

fn internals_elements<'js>(
    ctx: Ctx<'js>,
    element: Value<'js>,
    attribute: String,
) -> Result<Value<'js>> {
    let node = node_of(&ctx, &element)?;
    get_element_reference_list(&ctx, &ReflectedReference::on_internals(node, &attribute))
}

fn set_internals_elements<'js>(
    ctx: Ctx<'js>,
    element: Value<'js>,
    attribute: String,
    value: Value<'js>,
) -> Result<()> {
    let node = node_of(&ctx, &element)?;
    set_element_reference_list(
        &ctx,
        &ReflectedReference::on_internals(node, &attribute),
        value,
    )
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#form-owner
fn form_owner<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<Value<'js>> {
    let owner = read(&ctx, &element, |parsed, node| {
        form_owner_of(&parsed.document.base, node.document, node.node)
    })?;
    match owner.flatten() {
        Some(owner) => wrap_node(&ctx, owner),
        None => Ok(Value::new_null(ctx)),
    }
}

// https://html.spec.whatwg.org/multipage/forms.html#dom-form-elements
fn form_elements<'js>(ctx: Ctx<'js>, form: Value<'js>) -> Result<Array<'js>> {
    let elements = read(&ctx, &form, |parsed, form| {
        forms::form_listed_elements(&parsed.document.base, form)
    })?;
    wrap_nodes(&ctx, elements)
}

// https://html.spec.whatwg.org/multipage/form-elements.html#dom-fieldset-elements
fn fieldset_elements<'js>(ctx: Ctx<'js>, fieldset: Value<'js>) -> Result<Array<'js>> {
    let elements = read(&ctx, &fieldset, |parsed, fieldset| {
        forms::listed_elements(&parsed.document.base, fieldset.document, fieldset.node)
    })?;
    wrap_nodes(&ctx, elements)
}

fn wrap_nodes<'js>(ctx: &Ctx<'js>, nodes: Option<Vec<NodeId>>) -> Result<Array<'js>> {
    let array = Array::new(ctx.clone())?;
    for (index, node) in nodes.into_iter().flatten().enumerate() {
        array.set(index, wrap_node(ctx, node)?)?;
    }
    Ok(array)
}

crate::js::host_fn::host_fn!(wrap_set_form_associated = set_form_associated(ctx, element: Value<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_is_form_associated = is_form_associated(ctx, element: Value<'js>) -> try bool);
crate::js::host_fn::host_fn!(wrap_set_custom_state = set_custom_state(ctx, element: Value<'js>, state: String, present: bool) -> try ());
crate::js::host_fn::host_fn!(wrap_set_internals_semantic = set_internals_semantic(ctx, element: Value<'js>, attribute: String, value: Option<String>) -> try ());
crate::js::host_fn::host_fn!(wrap_internals_element = internals_element(ctx, element: Value<'js>, attribute: String) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_set_internals_element = set_internals_element(ctx, element: Value<'js>, attribute: String, value: Value<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_internals_elements = internals_elements(ctx, element: Value<'js>, attribute: String) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_set_internals_elements = set_internals_elements(ctx, element: Value<'js>, attribute: String, value: Value<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_form_owner = form_owner(ctx, element: Value<'js>) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_form_elements = form_elements(ctx, form: Value<'js>) -> try Array<'js>);
crate::js::host_fn::host_fn!(wrap_fieldset_elements = fieldset_elements(ctx, fieldset: Value<'js>) -> try Array<'js>);
