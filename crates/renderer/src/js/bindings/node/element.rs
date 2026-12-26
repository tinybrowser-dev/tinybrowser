use super::super::{
    AttrArgument, CollectionKind, JsNamedNodeMap, JsTokenList, LegacyNullString, NodeContext,
    NodeOrString, OptString, ReflectedReference, WebIdlString, active_world,
    after_attribute_change, attached_attr_id, attr_owner, attr_state, attr_wrapper,
    attribute_local_name, attribute_value, blur_node, deref_weak, destroy_child_navigables,
    document_name_case, dom_string, element_click, fixup_focus_after_removal, focus_node,
    focusable_area_of, get_element_reference, get_element_reference_list, host, host_node_id,
    js_string_to_utf8, live_collection, make_weak, node_is_shadow_root, rect_object,
    remove_attribute_sync, schedule_mutation_delivery, set_attribute_node, set_attribute_sync,
    set_element_reference, set_element_reference_list, string_value, throw_dom, throw_dom_error,
    touch_attr, valid_attribute_local_name, validate_and_extract, with_node_data, world,
    world_for_node, wrap_node,
};
use super::forms::fixup_controls_on_insert;
use super::offset::cssom_round;
use crate::dom::adoption::materialize_children;
use crate::dom::custom_element_registry::Registries;
use crate::js::bindings::focus::focus_container;
use std::collections::HashSet;

use blitz_dom::NodeData;
use style::computed_values::visibility::T as Visibility;
use stylo_taffy::CopyStyleGetters;

use rquickjs::{Array, Class, Ctx, Exception, Function, Persistent, Result, Value};

use crate::dom::insertion::{
    fragment_children, iframe_containers_in_subtrees, place_journaled, replace_all_journaled,
    replace_parsed, unlink_journaled,
};
use crate::dom::serialization;
use crate::dom::tree::{
    BlitzId, NodeId, Sibling, element_node_name, html_namespace, qualified_name,
    shadow_including_ancestors, sibling,
};
use crate::dom_string::DomString;

use crate::Parsed;
use crate::documents::JournalEntry;
use crate::js::world::{NodeReference, SameObject, World};

use super::super::custom_elements;
use super::JsNode;
use super::core::{adopt_node, insert_tree_node, insertion_tree_nodes};
use super::document::{
    DeclarativeShadowRoots, html_fragment_context, parse_html_fragment_snapshots,
    place_adjacent_rest, register_inserted_iframes,
};

include!(concat!(env!("OUT_DIR"), "/Element.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLElement.rs"));
include!(concat!(env!("OUT_DIR"), "/SVGElement.rs"));
include!(concat!(env!("OUT_DIR"), "/MathMLElement.rs"));
include!(concat!(env!("OUT_DIR"), "/ARIAMixin.rs"));
include!(concat!(env!("OUT_DIR"), "/ElementCSSInlineStyle.rs"));
include!(concat!(env!("OUT_DIR"), "/ElementContentEditable.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLHyperlinkElementUtils.rs"));

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-element-sethtmlunsafe
// https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
fn run_inserted_scripts(ctx: &Ctx<'_>, roots: &[NodeId]) -> Result<()> {
    let mut scripts = Vec::new();
    for root in roots {
        collect_scripts(ctx, *root, &mut scripts)?;
    }
    for script in scripts {
        super::document::prepare_classic_script(ctx, script)?;
    }
    Ok(())
}

fn collect_scripts(ctx: &Ctx<'_>, id: NodeId, out: &mut Vec<NodeId>) -> Result<()> {
    let children: Vec<BlitzId> = {
        let world = world_for_node(ctx, id)?;
        let world = world.borrow();
        let Some(parsed) = world.document(id) else {
            return Ok(());
        };
        let base = &parsed.document.base;
        if crate::dom::tree::is_html_element(base, id.node, "script") {
            out.push(id);
        }
        base.get_node(id.node)
            .map_or_default(|node| node.children_iter(base.tree()).collect())
    };
    for child in children {
        collect_scripts(
            ctx,
            NodeId {
                document: id.document,
                node: child,
            },
            out,
        )?;
    }
    Ok(())
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-element-insertadjacenthtml — only insertAdjacentHTML parses inside a body when the context is an html element.
#[derive(Clone, Copy, PartialEq, Eq)]
enum HtmlContext {
    Keep,
    Body,
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-element-outerhtml
// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-element-insertadjacenthtml — the body made for a ShadowRoot parent takes the registry of that root, as WPT custom-elements/registries/Element-innerHTML.html expects.
fn legacy_fragment_context(
    ctx: &Ctx<'_>,
    context: NodeId,
    html_context: HtmlContext,
) -> Result<(NodeId, String)> {
    let (name, shadow_root) = with_node_data(ctx, context, |data| match data {
        Some(NodeData::Element(element))
            if html_context == HtmlContext::Keep
                || element.name.ns != html_namespace()
                || element.name.local.as_str() != "html" =>
        {
            (Some(html_fragment_context(&element.name)), false)
        }
        data => (None, matches!(data, Some(NodeData::ShadowRoot { .. }))),
    })?;
    match name {
        Some(name) => Ok((context, name)),
        None if shadow_root => Ok((context, "body".to_owned())),
        None => Ok((
            super::document::document_node(ctx, context)?,
            "body".to_owned(),
        )),
    }
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#fragment-parsing-algorithm-steps
pub(super) fn replace_with_markup(
    ctx: &Ctx<'_>,
    target: NodeId,
    markup: &str,
    declarative_shadow_roots: DeclarativeShadowRoots,
    run_scripts: bool,
) -> Result<()> {
    // https://dom.spec.whatwg.org/#concept-node-adopt
    let element = super::super::realm_registry(ctx)?
        .borrow_mut()
        .live_node_id(target);
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-shadowroot-innerhtml
    let context = super::document::inner_html_fragment_context(ctx, element)?;

    let snapshots =
        parse_html_fragment_snapshots(ctx, element, &context, markup, declarative_shadow_roots)?;

    let container = element;
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-element-innerhtml
    let container = world_for_node(ctx, container)?
        .borrow()
        .document(container)
        .map_or(container, |parsed| {
            template_contents_target(&parsed.document, container)
        });
    let owner = world_for_node(ctx, container)?;
    let world = owner.borrow();
    let Some(mut parsed) = world.document_mut(container) else {
        return Err(Exception::throw_type(ctx, "no document"));
    };
    let replacement = materialize_children(
        &mut parsed.document,
        container.document,
        &snapshots,
        Registries::Copy,
    )
    .map_err(|err| throw_dom_error(ctx, err))?;
    let added = fragment_children(&parsed.document, replacement);
    let iframes = replace_all_journaled(&mut parsed, container, added.clone());
    drop(parsed);
    drop(world);
    destroy_child_navigables(ctx, &iframes)?;
    fixup_controls_on_insert(ctx, container.document, &added)?;
    register_inserted_iframes(ctx, &added)?;
    // https://html.spec.whatwg.org/multipage/webappapis.html#event-handler-content-attributes
    for root in &added {
        super::super::install_parsed_handlers(ctx, *root, super::super::HandlerUpdate::IfAbsent)?;
    }
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-element-sethtmlunsafe
    if run_scripts {
        run_inserted_scripts(ctx, &added)?;
    }
    custom_elements::upgrade(ctx, &added)?;
    schedule_mutation_delivery(ctx)
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-element-sethtmlunsafe
pub(crate) fn set_html_unsafe_host<'js>(
    ctx: Ctx<'js>,
    value: Value<'js>,
    html: String,
    run_scripts: bool,
) -> Result<()> {
    let Some(id) = host_node_id(&ctx, &value) else {
        return Err(Exception::throw_type(
            &ctx,
            "setHTMLUnsafe requires an element or shadow root",
        ));
    };
    let target = super::super::realm_registry(&ctx)?
        .borrow_mut()
        .live_node_id(id);
    let is_target = with_node_data(&ctx, target, |data| {
        matches!(
            data,
            Some(NodeData::Element(_) | NodeData::ShadowRoot { .. })
        )
    })?;
    if !is_target {
        return Err(Exception::throw_type(
            &ctx,
            "setHTMLUnsafe requires an element or shadow root",
        ));
    }
    crate::js::reactions::scoped(&ctx, || {
        replace_with_markup(
            &ctx,
            target,
            &html,
            DeclarativeShadowRoots::Allow,
            run_scripts,
        )
    })
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-element-gethtml
// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-shadowroot-gethtml
pub(crate) fn get_html_host<'js>(
    ctx: Ctx<'js>,
    value: Value<'js>,
    serializable: bool,
    shadow_roots: Vec<Value<'js>>,
) -> Result<rquickjs::String<'js>> {
    let target = host_node_id(&ctx, &value)
        .ok_or_else(|| Exception::throw_type(&ctx, "Illegal invocation"))?;
    let is_target = with_node_data(&ctx, target, |data| {
        matches!(
            data,
            Some(NodeData::Element(_) | NodeData::ShadowRoot { .. })
        )
    })?;
    if !is_target {
        return Err(Exception::throw_type(&ctx, "Illegal invocation"));
    }
    let mut listed = Vec::new();
    for root in shadow_roots {
        let id = host_node_id(&ctx, &root)
            .filter(|id| node_is_shadow_root(&ctx, *id).unwrap_or(false))
            .ok_or_else(|| {
                Exception::throw_type(&ctx, "shadowRoots must contain ShadowRoot objects")
            })?;
        if id.document == target.document {
            listed.push(id.node);
        }
    }
    let markup = world(&ctx)?
        .borrow()
        .with_document(target, |parsed| {
            serialization::serialize_html_children(
                &parsed.document,
                target.node,
                serialization::SerializedShadowRoots {
                    serializable,
                    listed: &listed,
                },
            )
        })
        .unwrap_or_default();
    dom_string(&ctx, &markup)
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-element-appendhtmlunsafe
#[derive(Clone, Copy)]
pub(crate) enum InsertPosition {
    Append,
    Prepend,
    Before,
    After,
    ReplaceWith,
}

impl InsertPosition {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "append" => Some(Self::Append),
            "prepend" => Some(Self::Prepend),
            "before" => Some(Self::Before),
            "after" => Some(Self::After),
            "replaceWith" => Some(Self::ReplaceWith),
            _ => None,
        }
    }
}

struct InsertionPoint {
    container: NodeId,
    reference: Option<NodeId>,
    context_node: NodeId,
    context: String,
    replaced: Option<NodeId>,
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#target-for-html-insertion
// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#parent-for-html-insertion
fn insertion_point(
    ctx: &Ctx<'_>,
    target: NodeId,
    position: InsertPosition,
) -> Result<Option<InsertionPoint>> {
    let owner = world_for_node(ctx, target)?;
    let owner = owner.borrow();
    let Some(parsed) = owner.document(target) else {
        return Err(Exception::throw_type(ctx, "no document"));
    };
    let base = &parsed.document.base;
    let Some(node) = base.get_node(target.node) else {
        return Err(Exception::throw_type(ctx, "stale node"));
    };
    match position {
        InsertPosition::Append | InsertPosition::Prepend => {
            let (container, context) = match &node.data {
                NodeData::Element(element) => (
                    template_contents_target(&parsed.document, target),
                    html_fragment_context(&element.name),
                ),
                NodeData::ShadowRoot { host, .. } => (
                    target,
                    html_fragment_context(
                        &base
                            .get_node(*host)
                            .and_then(|host| host.data.downcast_element())
                            .ok_or_else(|| Exception::throw_type(ctx, "shadow root has no host"))?
                            .name,
                    ),
                ),
                _ => return Err(insertion_receiver_error(ctx)),
            };
            let container_base = owner
                .document(container)
                .ok_or_else(|| Exception::throw_type(ctx, "no document"))?;
            let reference = if matches!(position, InsertPosition::Prepend) {
                container_base
                    .document
                    .base
                    .get_node(container.node)
                    .and_then(blitz_dom::Node::first_child_id)
                    .map(|node| NodeId {
                        document: container.document,
                        node,
                    })
            } else {
                None
            };
            Ok(Some(InsertionPoint {
                container,
                reference,
                context_node: target,
                context,
                replaced: None,
            }))
        }
        InsertPosition::Before | InsertPosition::After | InsertPosition::ReplaceWith => {
            match &node.data {
                NodeData::Element(_)
                | NodeData::Text(_)
                | NodeData::CDataSection { .. }
                | NodeData::Comment { .. }
                | NodeData::ProcessingInstruction { .. } => {}
                _ => return Err(insertion_receiver_error(ctx)),
            }
            let Some(parent) = node.parent.map(|node| NodeId {
                document: target.document,
                node,
            }) else {
                return Ok(None);
            };
            let Some(parent_node) = base.get_node(parent.node) else {
                return Err(Exception::throw_type(ctx, "stale node"));
            };
            let context = parent_context(ctx, &owner, &parsed, &parent_node.data)?;
            // https://dom.spec.whatwg.org/#concept-node-replace
            let reference = match position {
                InsertPosition::Before => Some(target),
                _ => sibling(base, target.node, Sibling::Next).map(|node| NodeId {
                    document: target.document,
                    node,
                }),
            };
            let replaced = if matches!(position, InsertPosition::ReplaceWith) {
                Some(target)
            } else {
                None
            };
            Ok(Some(InsertionPoint {
                container: parent,
                reference,
                context_node: parent,
                context,
                replaced,
            }))
        }
    }
}

// https://dom.spec.whatwg.org/#interface-parentnode
// https://dom.spec.whatwg.org/#interface-childnode
fn insertion_receiver_error(ctx: &Ctx<'_>) -> rquickjs::Error {
    Exception::throw_type(ctx, "the method requires an element or character data")
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#parent-for-html-insertion
fn parent_context(
    ctx: &Ctx<'_>,
    world: &World,
    parsed: &Parsed,
    data: &NodeData,
) -> Result<String> {
    let base = &parsed.document.base;
    match data {
        NodeData::Element(element) => {
            // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#filter-and-pre-insert-html
            if element.name.ns == html_namespace()
                && element.name.local == markup5ever::local_name!("html")
            {
                return Err(throw_dom(
                    ctx,
                    "HierarchyRequestError",
                    "the parent is an html element",
                ));
            }
            Ok(html_fragment_context(&element.name))
        }
        NodeData::Fragment { host: Some(host) } | NodeData::ShadowRoot { host, .. } => {
            let host = base
                .get_node(*host)
                .and_then(|node| node.data.downcast_element())
                .ok_or_else(|| Exception::throw_type(ctx, "fragment has no host"))?;
            Ok(html_fragment_context(&host.name))
        }
        // https://html.spec.whatwg.org/multipage/scripting.html#template-contents
        NodeData::Fragment { host: None } => {
            let (document, host) = parsed
                .document
                .template_host()
                .ok_or_else(|| no_html_parent(ctx))?;
            let host_document = world
                .document(NodeId {
                    document,
                    node: host,
                })
                .ok_or_else(|| no_html_parent(ctx))?;
            let host = host_document
                .document
                .base
                .get_node(host)
                .and_then(|node| node.data.downcast_element())
                .ok_or_else(|| Exception::throw_type(ctx, "fragment has no host"))?;
            Ok(html_fragment_context(&host.name))
        }
        _ => Err(no_html_parent(ctx)),
    }
}

fn no_html_parent(ctx: &Ctx<'_>) -> rquickjs::Error {
    throw_dom(
        ctx,
        "HierarchyRequestError",
        "the parent cannot receive HTML",
    )
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#html-insertion-methods
pub(crate) fn insert_html_unsafe_host<'js>(
    ctx: Ctx<'js>,
    value: Value<'js>,
    html: String,
    position: String,
    run_scripts: bool,
) -> Result<()> {
    let Some(id) = host_node_id(&ctx, &value) else {
        return Err(Exception::throw_type(
            &ctx,
            "the method requires a Node receiver",
        ));
    };
    let Some(position) = InsertPosition::parse(&position) else {
        return Err(Exception::throw_type(&ctx, "invalid insertion position"));
    };
    let target = super::super::realm_registry(&ctx)?
        .borrow_mut()
        .live_node_id(id);
    let Some(point) = insertion_point(&ctx, target, position)? else {
        return Ok(());
    };
    crate::js::reactions::scoped(&ctx, || insert_html_unsafe(&ctx, &html, point, run_scripts))
}

fn insert_html_unsafe(
    ctx: &Ctx<'_>,
    markup: &str,
    point: InsertionPoint,
    run_scripts: bool,
) -> Result<()> {
    let snapshots = parse_html_fragment_snapshots(
        ctx,
        point.context_node,
        &point.context,
        markup,
        DeclarativeShadowRoots::Allow,
    )?;
    let owner = world_for_node(ctx, point.container)?;
    let world = owner.borrow();
    let Some(mut parsed) = world.document_mut(point.container) else {
        return Err(Exception::throw_type(ctx, "no document"));
    };
    let replacement = materialize_children(
        &mut parsed.document,
        point.container.document,
        &snapshots,
        Registries::Copy,
    )
    .map_err(|err| throw_dom_error(ctx, err))?;
    let added = fragment_children(&parsed.document, replacement);
    // https://html.spec.whatwg.org/multipage/document-sequences.html#destroy-a-child-navigable
    let mut iframes = Vec::new();
    // https://dom.spec.whatwg.org/#concept-node-replace
    let reference = match point.replaced {
        Some(replaced) => {
            iframes = iframe_containers_in_subtrees(&parsed, &[replaced]);
            let reference = point.reference;
            unlink_journaled(&mut parsed, replaced);
            reference
        }
        None => point.reference,
    };
    for child in &added {
        place_journaled(&mut parsed, point.container, *child, reference);
    }
    drop(parsed);
    drop(world);
    destroy_child_navigables(ctx, &iframes)?;
    fixup_controls_on_insert(ctx, point.container.document, &added)?;
    register_inserted_iframes(ctx, &added)?;
    // https://html.spec.whatwg.org/multipage/webappapis.html#event-handler-content-attributes
    for root in &added {
        super::super::install_parsed_handlers(ctx, *root, super::super::HandlerUpdate::IfAbsent)?;
    }
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-element-appendhtmlunsafe
    if run_scripts {
        run_inserted_scripts(ctx, &added)?;
    }
    custom_elements::upgrade(ctx, &added)?;
    schedule_mutation_delivery(ctx)
}

impl<'js> element_generated::Element<'js> for JsNode {
    // https://w3c.github.io/pointerevents/#dom-element-setpointercapture
    fn set_pointer_capture(&self, ctx: Ctx<'js>, arg_0: i32) -> Result<()> {
        super::super::pointer::capture(&ctx, self.node_id(), arg_0)
    }

    // https://w3c.github.io/pointerevents/#dom-element-releasepointercapture
    fn release_pointer_capture(&self, ctx: Ctx<'js>, arg_0: i32) -> Result<()> {
        super::super::pointer::release(&ctx, self.node_id(), arg_0)
    }

    // https://w3c.github.io/pointerevents/#dom-element-haspointercapture
    fn has_pointer_capture(&self, ctx: Ctx<'js>, arg_0: i32) -> Result<bool> {
        super::super::pointer::has_capture(&ctx, self.node_id(), arg_0)
    }

    // https://dom.spec.whatwg.org/#dom-element-getelementsbytagname
    fn get_elements_by_tag_name(
        &self,
        ctx: Ctx<'js>,
        arg_0: rquickjs::String<'js>,
    ) -> Result<Value<'js>> {
        self.get_elements_by_tag_name(ctx, WebIdlString(arg_0.to_string()?))
    }

    // https://dom.spec.whatwg.org/#dom-element-getelementsbytagnamens
    fn get_elements_by_tag_name_ns(
        &self,
        ctx: Ctx<'js>,
        arg_0: Option<rquickjs::String<'js>>,
        arg_1: rquickjs::String<'js>,
    ) -> Result<Value<'js>> {
        self.get_elements_by_tag_name_ns(
            ctx,
            OptString(arg_0.map(|name| name.to_string()).transpose()?),
            WebIdlString(arg_1.to_string()?),
        )
    }

    // https://dom.spec.whatwg.org/#dom-element-getelementsbyclassname
    fn get_elements_by_class_name(
        &self,
        ctx: Ctx<'js>,
        arg_0: rquickjs::String<'js>,
    ) -> Result<Value<'js>> {
        self.get_elements_by_class_name(ctx, WebIdlString(arg_0.to_string()?))
    }

    // https://dom.spec.whatwg.org/#dom-element-matches
    fn matches(&self, ctx: Ctx<'js>, arg_0: rquickjs::String<'js>) -> Result<bool> {
        self.matches(ctx, WebIdlString(arg_0.to_string()?))
    }

    // https://dom.spec.whatwg.org/#dom-element-webkitmatchesselector
    fn webkit_matches_selector(&self, ctx: Ctx<'js>, arg_0: rquickjs::String<'js>) -> Result<bool> {
        self.matches(ctx, WebIdlString(arg_0.to_string()?))
    }

    // https://dom.spec.whatwg.org/#dom-element-closest
    fn closest(&self, ctx: Ctx<'js>, arg_0: rquickjs::String<'js>) -> Result<Value<'js>> {
        self.closest(ctx, WebIdlString(arg_0.to_string()?))
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-innerhtml
    fn get_inner_html(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        self.inner_html(ctx)
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-innerhtml
    fn set_inner_html(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        self.set_inner_html(ctx, LegacyNullString(value.to_string()?))
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-outerhtml
    fn get_outer_html(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        self.outer_html(ctx)
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-outerhtml
    fn set_outer_html(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        self.set_outer_html(ctx, LegacyNullString(value.to_string()?))
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-insertadjacenthtml
    fn insert_adjacent_html(
        &self,
        ctx: Ctx<'js>,
        arg_0: rquickjs::String<'js>,
        arg_1: rquickjs::String<'js>,
    ) -> Result<()> {
        self.insert_adjacent_html(
            ctx,
            WebIdlString(arg_0.to_string()?),
            WebIdlString(arg_1.to_string()?),
        )
    }

    // https://dom.spec.whatwg.org/#dom-element-insertadjacentelement
    fn insert_adjacent_element(
        &self,
        ctx: Ctx<'js>,
        arg_0: rquickjs::String<'js>,
        arg_1: Value<'js>,
    ) -> Result<Value<'js>> {
        let element = require_context_element(&ctx, self.handle.get().0)?;
        let node = require_element_argument(&ctx, &arg_1)?;
        match insert_adjacent(&ctx, element, &arg_0.to_string()?, node)? {
            Some(node) => wrap_node(&ctx, node),
            None => Ok(Value::new_null(ctx)),
        }
    }

    // https://dom.spec.whatwg.org/#dom-element-insertadjacenttext
    fn insert_adjacent_text(
        &self,
        ctx: Ctx<'js>,
        arg_0: rquickjs::String<'js>,
        arg_1: rquickjs::String<'js>,
    ) -> Result<()> {
        let element = require_context_element(&ctx, self.handle.get().0)?;
        let text = {
            let world = world(&ctx)?;
            let world = world.borrow();
            let Some(mut parsed) = world.document_mut(element) else {
                return Err(Exception::throw_type(&ctx, "no document"));
            };
            let node = parsed
                .document
                .base
                .mutate()
                .create_text_node(&arg_1.to_string()?);
            NodeId {
                document: element.document,
                node,
            }
        };
        insert_adjacent(&ctx, element, &arg_0.to_string()?, text)?;
        Ok(())
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-getboundingclientrect
    fn get_bounding_client_rect(&self, ctx: Ctx<'js>) -> Result<Value<'js>> {
        self.get_bounding_client_rect(ctx)
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-getclientrects
    fn get_client_rects(&self, ctx: Ctx<'js>) -> Result<Value<'js>> {
        self.get_client_rects(ctx)
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-checkvisibility
    fn check_visibility(
        &self,
        ctx: Ctx<'js>,
        arg_0: element_generated::CheckVisibilityOptions,
    ) -> Result<bool> {
        Ok(self.check_visibility(ctx, arg_0))
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-scrollintoview
    fn scroll_into_view(
        &self,
        ctx: Ctx<'js>,
        arg_0: element_generated::BooleanOrScrollIntoViewOptions,
    ) -> Result<()> {
        let (behavior, block, inline, container) = match arg_0 {
            // https://drafts.csswg.org/cssom-view/#dom-element-scrollintoview
            element_generated::BooleanOrScrollIntoViewOptions::Boolean(false) => (
                element_generated::ScrollBehavior::Auto,
                element_generated::ScrollLogicalPosition::End,
                element_generated::ScrollLogicalPosition::Nearest,
                element_generated::ScrollIntoViewContainer::All,
            ),
            element_generated::BooleanOrScrollIntoViewOptions::Boolean(true) => (
                element_generated::ScrollBehavior::Auto,
                element_generated::ScrollLogicalPosition::Start,
                element_generated::ScrollLogicalPosition::Nearest,
                element_generated::ScrollIntoViewContainer::All,
            ),
            element_generated::BooleanOrScrollIntoViewOptions::ScrollIntoViewOptions(options) => (
                options.behavior,
                options.block,
                options.inline,
                options.container,
            ),
        };
        self.scroll_into_view(
            ctx,
            behavior.into(),
            block.into(),
            inline.into(),
            container.into(),
        )
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-scrollleft
    fn get_scroll_left(&self, ctx: &Ctx<'js>) -> Result<f64> {
        Ok(self.scroll_left(ctx))
    }

    // https://drafts.csswg.org/#dom-element-scrollleft
    fn set_scroll_left(&self, ctx: &Ctx<'js>, value: f64) -> Result<()> {
        self.set_scroll_left(ctx, value);
        Ok(())
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-scrolltop
    fn get_scroll_top(&self, ctx: &Ctx<'js>) -> Result<f64> {
        Ok(self.scroll_top(ctx))
    }

    // https://drafts.csswg.org/#dom-element-scrolltop
    fn set_scroll_top(&self, ctx: &Ctx<'js>, value: f64) -> Result<()> {
        self.set_scroll_top(ctx, value);
        Ok(())
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-currentcsszoom
    fn get_current_css_zoom(&self, ctx: &Ctx<'js>) -> Result<f64> {
        self.current_css_zoom(ctx)
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-clientwidth
    fn get_client_width(&self, ctx: &Ctx<'js>) -> Result<i32> {
        self.client_width(ctx)
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-clientheight
    fn get_client_height(&self, ctx: &Ctx<'js>) -> Result<i32> {
        self.client_height(ctx)
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-clientleft
    fn get_client_left(&self, ctx: &Ctx<'js>) -> Result<i32> {
        self.client_left(ctx)
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-clienttop
    fn get_client_top(&self, ctx: &Ctx<'js>) -> Result<i32> {
        self.client_top(ctx)
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-scrollwidth
    fn get_scroll_width(&self, ctx: &Ctx<'js>) -> Result<i32> {
        self.scroll_width(ctx)
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-scrollheight
    fn get_scroll_height(&self, ctx: &Ctx<'js>) -> Result<i32> {
        self.scroll_height(ctx)
    }

    // https://dom.spec.whatwg.org/#dom-element-attachshadow
    fn attach_shadow(
        &self,
        ctx: Ctx<'js>,
        arg_0: element_generated::ShadowRootInit,
    ) -> Result<Value<'js>> {
        self.attach_shadow(ctx, arg_0)
    }

    // https://dom.spec.whatwg.org/#dom-element-customelementregistry
    fn get_custom_element_registry(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        custom_elements::registry_value(ctx, self.handle.get().0)
    }

    // https://dom.spec.whatwg.org/#dom-element-shadowroot
    fn get_shadow_root(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.shadow_root(ctx)
    }

    // https://dom.spec.whatwg.org/#dom-element-tagname
    fn get_tag_name(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        let name = self.tag_name(ctx)?;
        rquickjs::String::from_str(ctx.clone(), &name)
    }

    // https://dom.spec.whatwg.org/#dom-element-localname
    fn get_local_name(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        let name = self.local_name(ctx)?;
        rquickjs::String::from_str(ctx.clone(), &name)
    }

    // https://dom.spec.whatwg.org/#dom-element-prefix
    fn get_prefix(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        let value = self.prefix(ctx)?;
        if value.is_null() || value.is_undefined() {
            Ok(None)
        } else {
            rquickjs::FromJs::from_js(ctx, value).map(Some)
        }
    }

    // https://dom.spec.whatwg.org/#dom-element-namespaceuri
    fn get_namespace_uri(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        let value = self.namespace_uri(ctx)?;
        if value.is_null() || value.is_undefined() {
            Ok(None)
        } else {
            rquickjs::FromJs::from_js(ctx, value).map(Some)
        }
    }

    // https://dom.spec.whatwg.org/#dom-element-id
    fn get_id(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        let id = self.id(ctx)?;
        rquickjs::String::from_str(ctx.clone(), &id)
    }

    // https://dom.spec.whatwg.org/#dom-element-id
    fn set_id(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        self.set_id(ctx, WebIdlString(js_string_to_utf8(&value)?))
    }

    // https://dom.spec.whatwg.org/#dom-element-slot
    fn get_slot(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        let slot = self.slot(ctx)?;
        rquickjs::String::from_str(ctx.clone(), &slot)
    }

    // https://dom.spec.whatwg.org/#dom-element-slot
    fn set_slot(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        self.set_slot(ctx, WebIdlString(js_string_to_utf8(&value)?))
    }

    // https://dom.spec.whatwg.org/#dom-element-classname
    fn get_class_name(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        let name = self.class_name(ctx)?;
        rquickjs::String::from_str(ctx.clone(), &name)
    }

    // https://dom.spec.whatwg.org/#dom-element-classname
    fn set_class_name(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        self.set_class_name(ctx, WebIdlString(value.to_string()?))
    }

    // https://dom.spec.whatwg.org/#dom-element-classlist
    fn get_class_list(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.class_list(ctx)
    }

    // https://dom.spec.whatwg.org/#dom-element-getattribute
    fn get_attribute(
        &self,
        ctx: Ctx<'js>,
        arg_0: rquickjs::String<'js>,
    ) -> Result<Option<rquickjs::String<'js>>> {
        let value = self.get_attribute(ctx.clone(), WebIdlString(arg_0.to_string()?))?;
        if value.is_null() || value.is_undefined() {
            Ok(None)
        } else {
            rquickjs::FromJs::from_js(&ctx, value).map(Some)
        }
    }

    // https://dom.spec.whatwg.org/#dom-element-setattribute
    fn set_attribute(
        &self,
        ctx: Ctx<'js>,
        arg_0: rquickjs::String<'js>,
        arg_1: rquickjs::String<'js>,
    ) -> Result<()> {
        let units = crate::dom_string::DomString::from_utf16(arg_1.to_utf16()?);
        let name = arg_0.to_string()?;
        self.set_attribute(
            ctx.clone(),
            WebIdlString(name.clone()),
            WebIdlString(js_string_to_utf8(&arg_1)?),
        )?;
        if units.has_unpaired_surrogate() {
            let local = attribute_local_name(&ctx, self.handle.get().0, &name);
            let world = world(&ctx)?;
            if let Some(mut parsed) = world.borrow().document_mut(self.handle.get().0)
                && let Some(attr) = parsed
                    .document
                    .base
                    .get_node_mut(self.handle.get().0.node)
                    .and_then(|node| node.data.downcast_element_mut())
                    .and_then(|el| {
                        el.attrs.iter_mut().find(|attr| {
                            attr.name.ns.is_empty() && attr.name.local.as_str() == local
                        })
                    })
            {
                attr.value = units;
            }
        }
        Ok(())
    }

    // https://dom.spec.whatwg.org/#dom-element-hasattribute
    fn has_attribute(&self, ctx: Ctx<'js>, arg_0: rquickjs::String<'js>) -> Result<bool> {
        self.has_attribute(ctx, WebIdlString(arg_0.to_string()?))
    }

    // https://dom.spec.whatwg.org/#dom-element-removeattribute
    fn remove_attribute(&self, ctx: Ctx<'js>, arg_0: rquickjs::String<'js>) -> Result<()> {
        self.remove_attribute(ctx, WebIdlString(arg_0.to_string()?))
    }

    // https://dom.spec.whatwg.org/#dom-element-toggleattribute
    fn toggle_attribute(
        &self,
        ctx: Ctx<'js>,
        arg_0: rquickjs::String<'js>,
        arg_1: Option<bool>,
    ) -> Result<bool> {
        self.toggle_attribute(ctx, WebIdlString(arg_0.to_string()?), arg_1)
    }

    // https://dom.spec.whatwg.org/#dom-element-getattributens
    fn get_attribute_ns(
        &self,
        ctx: Ctx<'js>,
        arg_0: Option<rquickjs::String<'js>>,
        arg_1: rquickjs::String<'js>,
    ) -> Result<Option<rquickjs::String<'js>>> {
        let value = self.get_attribute_ns(
            ctx.clone(),
            OptString(arg_0.map(|name| name.to_string()).transpose()?),
            WebIdlString(arg_1.to_string()?),
        )?;
        if value.is_null() || value.is_undefined() {
            Ok(None)
        } else {
            rquickjs::FromJs::from_js(&ctx, value).map(Some)
        }
    }

    // https://dom.spec.whatwg.org/#dom-element-setattributens
    fn set_attribute_ns(
        &self,
        ctx: Ctx<'js>,
        arg_0: Option<rquickjs::String<'js>>,
        arg_1: rquickjs::String<'js>,
        arg_2: rquickjs::String<'js>,
    ) -> Result<()> {
        self.set_attribute_ns(
            ctx,
            OptString(arg_0.map(|name| name.to_string()).transpose()?),
            WebIdlString(arg_1.to_string()?),
            WebIdlString(arg_2.to_string()?),
        )
    }

    // https://dom.spec.whatwg.org/#dom-element-hasattributens
    fn has_attribute_ns(
        &self,
        ctx: Ctx<'js>,
        arg_0: Option<rquickjs::String<'js>>,
        arg_1: rquickjs::String<'js>,
    ) -> Result<bool> {
        self.has_attribute_ns(
            ctx,
            OptString(arg_0.map(|name| name.to_string()).transpose()?),
            WebIdlString(arg_1.to_string()?),
        )
    }

    // https://dom.spec.whatwg.org/#dom-element-removeattributens
    fn remove_attribute_ns(
        &self,
        ctx: Ctx<'js>,
        arg_0: Option<rquickjs::String<'js>>,
        arg_1: rquickjs::String<'js>,
    ) -> Result<()> {
        self.remove_attribute_ns(
            ctx,
            OptString(arg_0.map(|name| name.to_string()).transpose()?),
            WebIdlString(arg_1.to_string()?),
        )
    }

    // https://dom.spec.whatwg.org/#dom-element-getattributenames
    fn get_attribute_names(&self, ctx: Ctx<'js>) -> Result<Vec<String>> {
        self.get_attribute_names(ctx)
    }

    // https://dom.spec.whatwg.org/#dom-element-attributes
    fn get_attributes(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.attributes(ctx)
    }

    // https://dom.spec.whatwg.org/#dom-element-hasattributes
    fn has_attributes(&self, ctx: Ctx<'js>) -> Result<bool> {
        self.has_attributes(ctx)
    }

    // https://dom.spec.whatwg.org/#dom-element-getattributenode
    fn get_attribute_node(
        &self,
        ctx: Ctx<'js>,
        arg_0: rquickjs::String<'js>,
    ) -> Result<Value<'js>> {
        self.get_attribute_node(ctx, WebIdlString(arg_0.to_string()?))
    }

    // https://dom.spec.whatwg.org/#dom-element-getattributenodens
    fn get_attribute_node_ns(
        &self,
        ctx: Ctx<'js>,
        arg_0: Option<rquickjs::String<'js>>,
        arg_1: rquickjs::String<'js>,
    ) -> Result<Value<'js>> {
        self.get_attribute_node_ns(
            ctx,
            OptString(arg_0.map(|name| name.to_string()).transpose()?),
            WebIdlString(arg_1.to_string()?),
        )
    }

    // https://dom.spec.whatwg.org/#dom-element-setattributenode
    fn set_attribute_node(&self, ctx: Ctx<'js>, arg_0: Value<'js>) -> Result<Value<'js>> {
        let attr = AttrArgument::from_value(&arg_0)?;
        self.set_attribute_node(ctx, attr)
    }

    // https://dom.spec.whatwg.org/#dom-element-setattributenodens
    fn set_attribute_node_ns(&self, ctx: Ctx<'js>, arg_0: Value<'js>) -> Result<Value<'js>> {
        let attr = AttrArgument::from_value(&arg_0)?;
        self.set_attribute_node_ns(ctx, attr)
    }

    // https://dom.spec.whatwg.org/#dom-element-removeattributenode
    fn remove_attribute_node(&self, ctx: Ctx<'js>, arg_0: Value<'js>) -> Result<Value<'js>> {
        let attr = AttrArgument::from_value(&arg_0)?;
        self.remove_attribute_node(ctx, attr)
    }
}

impl<'js> html_element_generated::HTMLElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/dom.html#dom-dataset
    fn get_dataset(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.dataset(ctx)
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#dom-nonce
    fn get_nonce(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        let value = nonce_of(ctx, self.handle.get().0)?;
        rquickjs::String::from_str(ctx.clone(), &value)
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#dom-nonce
    fn set_nonce(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        set_nonce_slot(ctx, self.handle.get().0, &value.to_string()?)
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#dom-accesskeylabel
    fn get_access_key_label(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        let value = content_attr(ctx, self.handle.get().0, "accesskey");
        let label = access_key_label(value.as_deref().unwrap_or_default());
        rquickjs::String::from_str(ctx.clone(), &label)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#the-translate-attribute
    fn get_translate(&self, ctx: &Ctx<'js>) -> Result<bool> {
        let owner = world_for_node(ctx, self.handle.get().0)?;
        let borrowed = owner.borrow();
        let Some(parsed) = borrowed.document(self.handle.get().0) else {
            return Ok(true);
        };
        let base = &parsed.document.base;
        let mut cursor = Some(self.handle.get().0.node);
        while let Some(current) = cursor {
            let Some(node) = base.get_node(current) else {
                break;
            };
            if let Some(element) = node.data.downcast_element()
                && element.name.ns == html_namespace()
            {
                match crate::dom::tree::attr(base, current, "translate") {
                    Some(value) if value.is_empty() || value.eq_ignore_ascii_case("yes") => {
                        return Ok(true);
                    }
                    Some(value) if value.eq_ignore_ascii_case("no") => return Ok(false),
                    _ => {}
                }
            }
            cursor = node.parent;
        }
        Ok(true)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#the-translate-attribute
    fn set_translate(&self, ctx: &Ctx<'js>, value: bool) -> Result<()> {
        set_attribute_sync(
            ctx,
            self.handle.get().0,
            "translate",
            if value { "yes" } else { "no" },
        )
    }

    // https://html.spec.whatwg.org/multipage/editing.html#dom-writingsuggestions
    fn get_writing_suggestions(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        let owner = world_for_node(ctx, self.handle.get().0)?;
        let borrowed = owner.borrow();
        let Some(parsed) = borrowed.document(self.handle.get().0) else {
            return rquickjs::String::from_str(ctx.clone(), "true");
        };
        let base = &parsed.document.base;
        rquickjs::String::from_str(
            ctx.clone(),
            writing_suggestions_value(base, self.handle.get().0.node),
        )
    }

    // https://html.spec.whatwg.org/multipage/editing.html#dom-autocapitalize
    fn get_autocapitalize(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        let raw = content_attr(ctx, self.handle.get().0, "autocapitalize");
        rquickjs::String::from_str(ctx.clone(), autocapitalize_keyword(raw.as_deref()))
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#dom-tabindex — follows Chromium's default focusable set (a[href], non-hidden input, audio/video[controls]) rather than the spec's bare local-name list
    fn get_tab_index(&self, ctx: &Ctx<'js>) -> Result<i32> {
        let owner = world_for_node(ctx, self.handle.get().0)?;
        let borrowed = owner.borrow();
        let Some(parsed) = borrowed.document(self.handle.get().0) else {
            return Ok(-1);
        };
        let base = &parsed.document.base;
        Ok(
            crate::dom::tree::attr(base, self.handle.get().0.node, "tabindex")
                .and_then(crate::dom::parse::parse_integer)
                .unwrap_or_else(|| tab_index_default(base, self.handle.get().0.node)),
        )
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#dom-click
    fn click(&self, ctx: Ctx<'js>) -> Result<()> {
        element_click(&ctx, self.handle.get().0)
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#dom-focus
    fn focus(&self, ctx: Ctx<'js>, _options: html_element_generated::FocusOptions) -> Result<()> {
        focus_element(&ctx, self.handle.get().0)
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#dom-blur
    fn blur(&self, ctx: Ctx<'js>) -> Result<()> {
        blur_node(&ctx, self.handle.get().0)
    }

    // https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsetparent
    fn get_offset_parent(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        super::offset::offset_parent(ctx, self.handle.get().0)
    }

    // https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsetleft
    fn get_offset_left(&self, ctx: &Ctx<'js>) -> Result<i32> {
        Ok(super::offset::offset_left(ctx, self.handle.get().0))
    }

    // https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsettop
    fn get_offset_top(&self, ctx: &Ctx<'js>) -> Result<i32> {
        Ok(super::offset::offset_top(ctx, self.handle.get().0))
    }

    // https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsetwidth
    fn get_offset_width(&self, ctx: &Ctx<'js>) -> Result<i32> {
        Ok(super::offset::offset_width(ctx, self.handle.get().0))
    }

    // https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsetheight
    fn get_offset_height(&self, ctx: &Ctx<'js>) -> Result<i32> {
        Ok(super::offset::offset_height(ctx, self.handle.get().0))
    }

    // https://html.spec.whatwg.org/multipage/dom.html#the-innertext-idl-attribute
    fn get_inner_text(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        self.get_inner_text(ctx)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#the-innertext-idl-attribute
    fn set_inner_text(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        self.set_inner_text(ctx, LegacyNullString(value.to_string()?))
    }

    // https://html.spec.whatwg.org/multipage/dom.html#the-innertext-idl-attribute
    fn get_outer_text(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        self.get_outer_text(ctx)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#the-innertext-idl-attribute
    fn set_outer_text(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        self.set_outer_text(ctx, LegacyNullString(value.to_string()?))
    }
}

impl<'js> svg_element_generated::SVGElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/dom.html#dom-dataset
    fn get_dataset(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.dataset(ctx)
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#dom-nonce
    fn get_nonce(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        let value = nonce_of(ctx, self.handle.get().0)?;
        rquickjs::String::from_str(ctx.clone(), &value)
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#dom-nonce
    fn set_nonce(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        set_nonce_slot(ctx, self.handle.get().0, &value.to_string()?)
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#dom-focus
    fn focus(&self, ctx: Ctx<'js>, _options: svg_element_generated::FocusOptions) -> Result<()> {
        focus_element(&ctx, self.handle.get().0)
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#dom-blur
    fn blur(&self, ctx: Ctx<'js>) -> Result<()> {
        blur_node(&ctx, self.handle.get().0)
    }
}

impl<'js> math_ml_element_generated::MathMLElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/dom.html#dom-dataset
    fn get_dataset(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.dataset(ctx)
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#dom-nonce
    fn get_nonce(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        let value = nonce_of(ctx, self.handle.get().0)?;
        rquickjs::String::from_str(ctx.clone(), &value)
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#dom-nonce
    fn set_nonce(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        set_nonce_slot(ctx, self.handle.get().0, &value.to_string()?)
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#dom-focus
    fn focus(
        &self,
        ctx: Ctx<'js>,
        _options: math_ml_element_generated::FocusOptions,
    ) -> Result<()> {
        focus_element(&ctx, self.handle.get().0)
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#dom-blur
    fn blur(&self, ctx: Ctx<'js>) -> Result<()> {
        blur_node(&ctx, self.handle.get().0)
    }
}

// https://w3c.github.io/aria/#introstates
impl<'js> aria_mixin_generated::ARIAMixin<'js> for JsNode {
    // https://w3c.github.io/aria/#aria-activedescendant
    fn get_aria_active_descendant_element(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        get_element_reference(
            ctx,
            &ReflectedReference::on_element(self.handle.get().0, "aria-activedescendant"),
        )
    }

    // https://w3c.github.io/aria/#aria-activedescendant
    fn set_aria_active_descendant_element(&self, ctx: &Ctx<'js>, value: Value<'js>) -> Result<()> {
        set_element_reference(
            ctx,
            &ReflectedReference::on_element(self.handle.get().0, "aria-activedescendant"),
            value,
        )
    }

    // https://w3c.github.io/aria/#aria-controls
    fn get_aria_controls_elements(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        get_element_reference_list(
            ctx,
            &ReflectedReference::on_element(self.handle.get().0, "aria-controls"),
        )
    }

    // https://w3c.github.io/aria/#aria-controls
    fn set_aria_controls_elements(&self, ctx: &Ctx<'js>, value: Value<'js>) -> Result<()> {
        set_element_reference_list(
            ctx,
            &ReflectedReference::on_element(self.handle.get().0, "aria-controls"),
            value,
        )
    }

    // https://w3c.github.io/aria/#aria-describedby
    fn get_aria_described_by_elements(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        get_element_reference_list(
            ctx,
            &ReflectedReference::on_element(self.handle.get().0, "aria-describedby"),
        )
    }

    // https://w3c.github.io/aria/#aria-describedby
    fn set_aria_described_by_elements(&self, ctx: &Ctx<'js>, value: Value<'js>) -> Result<()> {
        set_element_reference_list(
            ctx,
            &ReflectedReference::on_element(self.handle.get().0, "aria-describedby"),
            value,
        )
    }

    // https://w3c.github.io/aria/#aria-details
    fn get_aria_details_elements(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        get_element_reference_list(
            ctx,
            &ReflectedReference::on_element(self.handle.get().0, "aria-details"),
        )
    }

    // https://w3c.github.io/aria/#aria-details
    fn set_aria_details_elements(&self, ctx: &Ctx<'js>, value: Value<'js>) -> Result<()> {
        set_element_reference_list(
            ctx,
            &ReflectedReference::on_element(self.handle.get().0, "aria-details"),
            value,
        )
    }

    // https://w3c.github.io/aria/#aria-errormessage
    fn get_aria_error_message_elements(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        get_element_reference_list(
            ctx,
            &ReflectedReference::on_element(self.handle.get().0, "aria-errormessage"),
        )
    }

    // https://w3c.github.io/aria/#aria-errormessage
    fn set_aria_error_message_elements(&self, ctx: &Ctx<'js>, value: Value<'js>) -> Result<()> {
        set_element_reference_list(
            ctx,
            &ReflectedReference::on_element(self.handle.get().0, "aria-errormessage"),
            value,
        )
    }

    // https://w3c.github.io/aria/#aria-flowto
    fn get_aria_flow_to_elements(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        get_element_reference_list(
            ctx,
            &ReflectedReference::on_element(self.handle.get().0, "aria-flowto"),
        )
    }

    // https://w3c.github.io/aria/#aria-flowto
    fn set_aria_flow_to_elements(&self, ctx: &Ctx<'js>, value: Value<'js>) -> Result<()> {
        set_element_reference_list(
            ctx,
            &ReflectedReference::on_element(self.handle.get().0, "aria-flowto"),
            value,
        )
    }

    // https://w3c.github.io/aria/#aria-labelledby
    fn get_aria_labelled_by_elements(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        get_element_reference_list(
            ctx,
            &ReflectedReference::on_element(self.handle.get().0, "aria-labelledby"),
        )
    }

    // https://w3c.github.io/aria/#aria-labelledby
    fn set_aria_labelled_by_elements(&self, ctx: &Ctx<'js>, value: Value<'js>) -> Result<()> {
        set_element_reference_list(
            ctx,
            &ReflectedReference::on_element(self.handle.get().0, "aria-labelledby"),
            value,
        )
    }

    // https://w3c.github.io/aria/#aria-owns
    fn get_aria_owns_elements(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        get_element_reference_list(
            ctx,
            &ReflectedReference::on_element(self.handle.get().0, "aria-owns"),
        )
    }

    // https://w3c.github.io/aria/#aria-owns
    fn set_aria_owns_elements(&self, ctx: &Ctx<'js>, value: Value<'js>) -> Result<()> {
        set_element_reference_list(
            ctx,
            &ReflectedReference::on_element(self.handle.get().0, "aria-owns"),
            value,
        )
    }

    // https://w3c.github.io/aria/#role
    fn get_role(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "role")
    }

    // https://w3c.github.io/aria/#role
    fn set_role(&self, ctx: &Ctx<'js>, value: Option<rquickjs::String<'js>>) -> Result<()> {
        aria_set(ctx, self.handle.get().0, "role", value)
    }

    // https://w3c.github.io/aria/#aria-braillelabel
    fn get_aria_braille_label(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "aria-braillelabel")
    }

    // https://w3c.github.io/aria/#aria-braillelabel
    fn set_aria_braille_label(
        &self,
        ctx: &Ctx<'js>,
        value: Option<rquickjs::String<'js>>,
    ) -> Result<()> {
        aria_set(ctx, self.handle.get().0, "aria-braillelabel", value)
    }

    // https://w3c.github.io/aria/#aria-brailleroledescription
    fn get_aria_braille_role_description(
        &self,
        ctx: &Ctx<'js>,
    ) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "aria-brailleroledescription")
    }

    // https://w3c.github.io/aria/#aria-brailleroledescription
    fn set_aria_braille_role_description(
        &self,
        ctx: &Ctx<'js>,
        value: Option<rquickjs::String<'js>>,
    ) -> Result<()> {
        aria_set(
            ctx,
            self.handle.get().0,
            "aria-brailleroledescription",
            value,
        )
    }

    // https://w3c.github.io/aria/#aria-colcount
    fn get_aria_col_count(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "aria-colcount")
    }

    // https://w3c.github.io/aria/#aria-colcount
    fn set_aria_col_count(
        &self,
        ctx: &Ctx<'js>,
        value: Option<rquickjs::String<'js>>,
    ) -> Result<()> {
        aria_set(ctx, self.handle.get().0, "aria-colcount", value)
    }

    // https://w3c.github.io/aria/#aria-colindex
    fn get_aria_col_index(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "aria-colindex")
    }

    // https://w3c.github.io/aria/#aria-colindex
    fn set_aria_col_index(
        &self,
        ctx: &Ctx<'js>,
        value: Option<rquickjs::String<'js>>,
    ) -> Result<()> {
        aria_set(ctx, self.handle.get().0, "aria-colindex", value)
    }

    // https://w3c.github.io/aria/#aria-colindextext
    fn get_aria_col_index_text(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "aria-colindextext")
    }

    // https://w3c.github.io/aria/#aria-colindextext
    fn set_aria_col_index_text(
        &self,
        ctx: &Ctx<'js>,
        value: Option<rquickjs::String<'js>>,
    ) -> Result<()> {
        aria_set(ctx, self.handle.get().0, "aria-colindextext", value)
    }

    // https://w3c.github.io/aria/#aria-colspan
    fn get_aria_col_span(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "aria-colspan")
    }

    // https://w3c.github.io/aria/#aria-colspan
    fn set_aria_col_span(
        &self,
        ctx: &Ctx<'js>,
        value: Option<rquickjs::String<'js>>,
    ) -> Result<()> {
        aria_set(ctx, self.handle.get().0, "aria-colspan", value)
    }

    // https://w3c.github.io/aria/#aria-description
    fn get_aria_description(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "aria-description")
    }

    // https://w3c.github.io/aria/#aria-description
    fn set_aria_description(
        &self,
        ctx: &Ctx<'js>,
        value: Option<rquickjs::String<'js>>,
    ) -> Result<()> {
        aria_set(ctx, self.handle.get().0, "aria-description", value)
    }

    // https://w3c.github.io/aria/#aria-keyshortcuts
    fn get_aria_key_shortcuts(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "aria-keyshortcuts")
    }

    // https://w3c.github.io/aria/#aria-keyshortcuts
    fn set_aria_key_shortcuts(
        &self,
        ctx: &Ctx<'js>,
        value: Option<rquickjs::String<'js>>,
    ) -> Result<()> {
        aria_set(ctx, self.handle.get().0, "aria-keyshortcuts", value)
    }

    // https://w3c.github.io/aria/#aria-label
    fn get_aria_label(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "aria-label")
    }

    // https://w3c.github.io/aria/#aria-label
    fn set_aria_label(&self, ctx: &Ctx<'js>, value: Option<rquickjs::String<'js>>) -> Result<()> {
        aria_set(ctx, self.handle.get().0, "aria-label", value)
    }

    // https://w3c.github.io/aria/#aria-level
    fn get_aria_level(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "aria-level")
    }

    // https://w3c.github.io/aria/#aria-level
    fn set_aria_level(&self, ctx: &Ctx<'js>, value: Option<rquickjs::String<'js>>) -> Result<()> {
        aria_set(ctx, self.handle.get().0, "aria-level", value)
    }

    // https://w3c.github.io/aria/#aria-placeholder
    fn get_aria_placeholder(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "aria-placeholder")
    }

    // https://w3c.github.io/aria/#aria-placeholder
    fn set_aria_placeholder(
        &self,
        ctx: &Ctx<'js>,
        value: Option<rquickjs::String<'js>>,
    ) -> Result<()> {
        aria_set(ctx, self.handle.get().0, "aria-placeholder", value)
    }

    // https://w3c.github.io/aria/#aria-posinset
    fn get_aria_pos_in_set(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "aria-posinset")
    }

    // https://w3c.github.io/aria/#aria-posinset
    fn set_aria_pos_in_set(
        &self,
        ctx: &Ctx<'js>,
        value: Option<rquickjs::String<'js>>,
    ) -> Result<()> {
        aria_set(ctx, self.handle.get().0, "aria-posinset", value)
    }

    // https://w3c.github.io/aria/#aria-relevant
    fn get_aria_relevant(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "aria-relevant")
    }

    // https://w3c.github.io/aria/#aria-relevant
    fn set_aria_relevant(
        &self,
        ctx: &Ctx<'js>,
        value: Option<rquickjs::String<'js>>,
    ) -> Result<()> {
        aria_set(ctx, self.handle.get().0, "aria-relevant", value)
    }

    // https://w3c.github.io/aria/#aria-roledescription
    fn get_aria_role_description(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "aria-roledescription")
    }

    // https://w3c.github.io/aria/#aria-roledescription
    fn set_aria_role_description(
        &self,
        ctx: &Ctx<'js>,
        value: Option<rquickjs::String<'js>>,
    ) -> Result<()> {
        aria_set(ctx, self.handle.get().0, "aria-roledescription", value)
    }

    // https://w3c.github.io/aria/#aria-rowcount
    fn get_aria_row_count(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "aria-rowcount")
    }

    // https://w3c.github.io/aria/#aria-rowcount
    fn set_aria_row_count(
        &self,
        ctx: &Ctx<'js>,
        value: Option<rquickjs::String<'js>>,
    ) -> Result<()> {
        aria_set(ctx, self.handle.get().0, "aria-rowcount", value)
    }

    // https://w3c.github.io/aria/#aria-rowindex
    fn get_aria_row_index(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "aria-rowindex")
    }

    // https://w3c.github.io/aria/#aria-rowindex
    fn set_aria_row_index(
        &self,
        ctx: &Ctx<'js>,
        value: Option<rquickjs::String<'js>>,
    ) -> Result<()> {
        aria_set(ctx, self.handle.get().0, "aria-rowindex", value)
    }

    // https://w3c.github.io/aria/#aria-rowindextext
    fn get_aria_row_index_text(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "aria-rowindextext")
    }

    // https://w3c.github.io/aria/#aria-rowindextext
    fn set_aria_row_index_text(
        &self,
        ctx: &Ctx<'js>,
        value: Option<rquickjs::String<'js>>,
    ) -> Result<()> {
        aria_set(ctx, self.handle.get().0, "aria-rowindextext", value)
    }

    // https://w3c.github.io/aria/#aria-rowspan
    fn get_aria_row_span(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "aria-rowspan")
    }

    // https://w3c.github.io/aria/#aria-rowspan
    fn set_aria_row_span(
        &self,
        ctx: &Ctx<'js>,
        value: Option<rquickjs::String<'js>>,
    ) -> Result<()> {
        aria_set(ctx, self.handle.get().0, "aria-rowspan", value)
    }

    // https://w3c.github.io/aria/#aria-setsize
    fn get_aria_set_size(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "aria-setsize")
    }

    // https://w3c.github.io/aria/#aria-setsize
    fn set_aria_set_size(
        &self,
        ctx: &Ctx<'js>,
        value: Option<rquickjs::String<'js>>,
    ) -> Result<()> {
        aria_set(ctx, self.handle.get().0, "aria-setsize", value)
    }

    // https://w3c.github.io/aria/#aria-valuemax
    fn get_aria_value_max(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "aria-valuemax")
    }

    // https://w3c.github.io/aria/#aria-valuemax
    fn set_aria_value_max(
        &self,
        ctx: &Ctx<'js>,
        value: Option<rquickjs::String<'js>>,
    ) -> Result<()> {
        aria_set(ctx, self.handle.get().0, "aria-valuemax", value)
    }

    // https://w3c.github.io/aria/#aria-valuemin
    fn get_aria_value_min(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "aria-valuemin")
    }

    // https://w3c.github.io/aria/#aria-valuemin
    fn set_aria_value_min(
        &self,
        ctx: &Ctx<'js>,
        value: Option<rquickjs::String<'js>>,
    ) -> Result<()> {
        aria_set(ctx, self.handle.get().0, "aria-valuemin", value)
    }

    // https://w3c.github.io/aria/#aria-valuenow
    fn get_aria_value_now(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "aria-valuenow")
    }

    // https://w3c.github.io/aria/#aria-valuenow
    fn set_aria_value_now(
        &self,
        ctx: &Ctx<'js>,
        value: Option<rquickjs::String<'js>>,
    ) -> Result<()> {
        aria_set(ctx, self.handle.get().0, "aria-valuenow", value)
    }

    // https://w3c.github.io/aria/#aria-valuetext
    fn get_aria_value_text(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        aria_get(ctx, self.handle.get().0, "aria-valuetext")
    }

    // https://w3c.github.io/aria/#aria-valuetext
    fn set_aria_value_text(
        &self,
        ctx: &Ctx<'js>,
        value: Option<rquickjs::String<'js>>,
    ) -> Result<()> {
        aria_set(ctx, self.handle.get().0, "aria-valuetext", value)
    }
}

// https://drafts.csswg.org/cssom/#the-elementcssinlinestyle-mixin
impl<'js> element_css_inline_style_generated::ElementCSSInlineStyle<'js> for JsNode {
    // https://drafts.csswg.org/cssom/#dom-elementcssinlinestyle-style
    fn get_style(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.style(ctx)
    }
}

// https://html.spec.whatwg.org/multipage/interaction.html#attr-enterkeyhint

// https://html.spec.whatwg.org/multipage/links.html#htmlhyperlinked
impl<'js> html_hyperlink_element_utils_generated::HTMLHyperlinkElementUtils<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/links.html#dom-hyperlink-href
    fn get_href(&self, ctx: &Ctx<'js>) -> Result<crate::dom_string::DomString> {
        host::reflect_url_string(ctx, self.handle.get().0, "href")
    }
}

impl JsNode {
    pub(super) fn get_bounding_client_rect<'js>(&self, ctx: Ctx<'js>) -> Result<Value<'js>> {
        match self.client_rects(&ctx, true).into_iter().next() {
            Some((left, top, width, height)) => {
                Ok(rect_object(&ctx, left, top, width, height)?.into_value())
            }
            None => Ok(rect_object(&ctx, 0.0, 0.0, 0.0, 0.0)?.into_value()),
        }
    }

    pub(super) fn get_client_rects<'js>(&self, ctx: Ctx<'js>) -> Result<Value<'js>> {
        let rects = self.client_rects(&ctx, false);
        rect_array(&ctx, &rects)
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-getclientrects
    fn client_rects(&self, ctx: &Ctx<'_>, bounding: bool) -> Vec<(f64, f64, f64, f64)> {
        let id = self.handle.get().0;
        let Some(world) = active_world(ctx, id) else {
            return Vec::new();
        };
        let world = world.borrow();
        let rects = element_client_rects(&world, id);
        if bounding {
            return bounding_rect(&rects).into_iter().collect();
        }
        rects
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-checkvisibility
    pub(super) fn check_visibility(
        &self,
        ctx: Ctx<'_>,
        options: element_generated::CheckVisibilityOptions,
    ) -> bool {
        let id = self.handle.get().0;
        let Some(world) = active_world(&ctx, id) else {
            return false;
        };
        let world = world.borrow();
        let Some(mut parsed) = world.document_mut(id) else {
            return false;
        };
        let base = &mut parsed.document.base;
        base.resolve_if_needed(world.runtime.animation_seconds());
        let Some(node) = base.get_node(id.node) else {
            return false;
        };
        if !node.has_boxes(base.tree(), base.styles()) {
            return false;
        }

        // https://drafts.csswg.org/cssom-view/#dictdef-checkvisibilityoptions
        let opacity_requested = options.opacity_property || options.check_opacity;
        let visibility_requested = options.visibility_property || options.check_visibility_css;
        if visibility_requested
            && base
                .primary_styles(id.node)
                .is_some_and(|styles| styles.clone_visibility() != Visibility::Visible)
        {
            return false;
        }
        if opacity_requested
            && shadow_including_ancestors(base, Some(id.node)).any(|node| {
                base.primary_styles(node.id)
                    .is_some_and(|styles| styles.clone_opacity() == 0.0)
            })
        {
            return false;
        }
        true
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-scrollintoview
    pub(super) fn scroll_into_view(
        &self,
        ctx: Ctx<'_>,
        behavior: blitz_dom::ScrollBehavior,
        block: blitz_dom::ScrollLogicalPosition,
        inline: blitz_dom::ScrollLogicalPosition,
        container: blitz_dom::ScrollIntoViewContainer,
    ) -> Result<()> {
        let world = world_for_node(&ctx, self.handle.get().0)?;
        let world = world.borrow();
        let Some(mut parsed) = world.document_mut(self.handle.get().0) else {
            return Ok(());
        };
        let id = self.handle.get().0;
        parsed
            .document
            .base
            .resolve_if_needed(world.runtime.animation_seconds());
        // https://drafts.csswg.org/cssom-view/#dom-element-scrollintoview
        if !parsed.document.base.get_node(id.node).is_some_and(|node| {
            node.has_boxes(parsed.document.base.tree(), parsed.document.base.styles())
        }) {
            return Ok(());
        }
        parsed
            .document
            .base
            .scroll_into_view(id.node, behavior, block, inline, container);
        Ok(())
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-scrollleft
    pub(super) fn scroll_left(&self, ctx: &Ctx<'_>) -> f64 {
        self.scroll_axis(ctx, false)
    }

    pub(super) fn set_scroll_left(&self, ctx: &Ctx<'_>, value: f64) {
        self.set_scroll_axis(ctx, value, false);
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-scrolltop
    pub(super) fn scroll_top(&self, ctx: &Ctx<'_>) -> f64 {
        self.scroll_axis(ctx, true)
    }

    pub(super) fn set_scroll_top(&self, ctx: &Ctx<'_>, value: f64) {
        self.set_scroll_axis(ctx, value, true);
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-scrolltop
    fn scroll_axis(&self, ctx: &Ctx<'_>, vertical: bool) -> f64 {
        super::scrolling::element_scroll_position(ctx, self.handle.get().0, vertical)
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-scrolltop
    fn set_scroll_axis(&self, ctx: &Ctx<'_>, value: f64, vertical: bool) {
        let id = self.handle.get().0;
        let current = super::scrolling::element_scroll_position(ctx, id, !vertical);
        let (x, y) = if vertical {
            (current, value)
        } else {
            (value, current)
        };
        super::scrolling::element_scroll(ctx, id, x, y, blitz_dom::ScrollBehavior::Auto);
    }

    // https://drafts.csswg.org/cssom-view/#extension-to-the-element-interface
    pub(super) fn layout_metric(
        &self,
        ctx: &Ctx<'_>,
        read: impl FnOnce(
            &blitz_dom::NodeTree,
            &blitz_dom::StyleTable,
            &blitz_dom::LayoutTable,
            &blitz_dom::Node,
        ) -> f64,
    ) -> Result<f64> {
        let world = world(ctx)?;
        let world = world.borrow();
        let Some(mut parsed) = world.document_mut(self.handle.get().0) else {
            return Ok(0.0);
        };
        let base = &mut parsed.document.base;
        base.resolve_if_needed(world.runtime.animation_seconds());
        let Some(node) = base.get_node(self.handle.get().0.node) else {
            return Ok(0.0);
        };
        Ok(read(base.tree(), base.styles(), base.layout(), node))
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-clientwidth
    // https://drafts.csswg.org/cssom-view/#dom-element-clientheight
    fn client_size(&self, ctx: &Ctx<'_>, vertical: bool) -> Result<i32> {
        let id = self.handle.get().0;
        let world = world(ctx)?;
        let world = world.borrow();
        let Some(mut parsed) = world.document_mut(id) else {
            return Ok(0);
        };
        parsed
            .document
            .base
            .resolve_if_needed(world.runtime.animation_seconds());
        let viewport_client = super::scrolling::client_area_is_viewport(&parsed, id);
        let base = &parsed.document.base;
        let Some(node) = base.get_node(id.node) else {
            return Ok(0);
        };
        if !node.has_boxes(base.tree(), base.styles()) {
            return Ok(0);
        }
        let edge = if viewport_client {
            let viewport = world.win().viewport.get();
            f64::from(if vertical {
                viewport.height
            } else {
                viewport.width
            })
        } else if let Some(table) = table_offset_edge(base, id, vertical) {
            table
        } else {
            f64::from(if vertical {
                node.client_height(base.layout())
            } else {
                node.client_width(base.layout())
            })
        };
        Ok(cssom_round(super::zoom::unscaled(
            base.tree(),
            base.styles(),
            node,
            edge,
        )))
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-clientwidth
    pub(super) fn client_width(&self, ctx: &Ctx<'_>) -> Result<i32> {
        self.client_size(ctx, false)
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-clientheight
    pub(super) fn client_height(&self, ctx: &Ctx<'_>) -> Result<i32> {
        self.client_size(ctx, true)
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-currentcsszoom
    pub(super) fn current_css_zoom(&self, ctx: &Ctx<'_>) -> Result<f64> {
        self.layout_metric(ctx, |tree, styles, _, node| {
            super::zoom::effective_zoom(tree, styles, node)
        })
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-clientleft
    pub(super) fn client_left(&self, ctx: &Ctx<'_>) -> Result<i32> {
        Ok(cssom_round(self.layout_metric(
            ctx,
            |tree, styles, layout, node| {
                // https://drafts.csswg.org/cssom-view/#dom-element-clientleft
                if crate::dom::tree::is_html_tag(Some(&node.data), "table") {
                    return 0.0;
                }
                super::zoom::unscaled(
                    tree,
                    styles,
                    node,
                    f64::from(client_border(tree, styles, layout, node, false)),
                )
            },
        )?))
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-clienttop
    pub(super) fn client_top(&self, ctx: &Ctx<'_>) -> Result<i32> {
        Ok(cssom_round(self.layout_metric(
            ctx,
            |tree, styles, layout, node| {
                if crate::dom::tree::is_html_tag(Some(&node.data), "table") {
                    return 0.0;
                }
                super::zoom::unscaled(
                    tree,
                    styles,
                    node,
                    f64::from(client_border(tree, styles, layout, node, true)),
                )
            },
        )?))
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-scrollwidth
    // https://drafts.csswg.org/cssom-view/#dom-element-scrollheight
    fn scroll_size(&self, ctx: &Ctx<'_>, vertical: bool) -> Result<i32> {
        let id = self.handle.get().0;
        let world = world(ctx)?;
        let world = world.borrow();
        let Some(mut parsed) = world.document_mut(id) else {
            return Ok(0);
        };
        parsed
            .document
            .base
            .resolve_if_needed(world.runtime.animation_seconds());
        let Some(node) = parsed.document.base.get_node(id.node) else {
            return Ok(0);
        };
        let tree = parsed.document.base.tree();
        let styles = parsed.document.base.styles();
        let layout = parsed.document.base.layout();
        if super::scrolling::scroll_area_is_viewport(&parsed, id, vertical) {
            let viewport = world.win().viewport.get();
            let viewport = f64::from(if vertical {
                viewport.height
            } else {
                viewport.width
            });
            return Ok(cssom_round(super::zoom::unscaled(
                tree,
                styles,
                node,
                super::scrolling::viewport_scroll_area(&parsed, vertical, viewport),
            )));
        }
        // https://drafts.csswg.org/cssom-view/#dom-element-scrollwidth
        // https://drafts.csswg.org/css-tables-3/#table-wrapper-box
        if let Some(table) = table_offset_edge(&parsed.document.base, id, vertical) {
            let scroll = f64::from(if vertical {
                node.scroll_height(styles, layout)
            } else {
                node.scroll_width(styles, layout)
            });
            return Ok(cssom_round(super::zoom::unscaled(
                tree,
                styles,
                node,
                table.max(scroll),
            )));
        }
        Ok(cssom_round(super::zoom::unscaled(
            tree,
            styles,
            node,
            f64::from(if vertical {
                node.scroll_height(styles, layout)
            } else {
                node.scroll_width(styles, layout)
            }),
        )))
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-scrollwidth
    pub(super) fn scroll_width(&self, ctx: &Ctx<'_>) -> Result<i32> {
        self.scroll_size(ctx, false)
    }

    // https://drafts.csswg.org/cssom-view/#dom-element-scrollheight
    pub(super) fn scroll_height(&self, ctx: &Ctx<'_>) -> Result<i32> {
        self.scroll_size(ctx, true)
    }

    pub(super) fn get_attribute<'js>(
        &self,
        ctx: Ctx<'js>,
        name: WebIdlString,
    ) -> Result<Value<'js>> {
        if !valid_attribute_local_name(&name.0) {
            return Ok(Value::new_null(ctx));
        }
        // https://dom.spec.whatwg.org/#concept-element-attributes-get-by-name
        let local = attribute_local_name(&ctx, self.handle.get().0, &name.0);
        let world = world(&ctx)?;
        let found = {
            let borrowed = world.borrow();
            let Some(parsed) = borrowed.document(self.handle.get().0) else {
                return Ok(Value::new_null(ctx));
            };
            parsed
                .document
                .base
                .get_node(self.handle.get().0.node)
                .and_then(|node| node.data.downcast_element())
                .and_then(|el| {
                    el.attrs
                        .iter()
                        .find(|attr| crate::names::qualified_name_eq(&attr.name, &local))
                })
                .map(|attr| attr.value.units().into_owned())
        };
        match found {
            Some(units) => Ok(rquickjs::String::from_utf16(ctx, &units)?.into_value()),
            None => Ok(Value::new_null(ctx)),
        }
    }

    pub(super) fn set_attribute(
        &self,
        ctx: Ctx<'_>,
        name: WebIdlString,
        value: WebIdlString,
    ) -> Result<()> {
        if !valid_attribute_local_name(&name.0) {
            return Err(throw_dom(
                &ctx,
                "InvalidCharacterError",
                "attribute name is not a valid attribute local name",
            ));
        }
        let local = attribute_local_name(&ctx, self.handle.get().0, &name.0);
        set_attribute_sync(&ctx, self.handle.get().0, &local, &value.0)
    }

    pub(super) fn id(&self, ctx: &Ctx<'_>) -> Result<String> {
        attribute_value(ctx, self.handle.get().0, "id")
    }

    pub(super) fn set_id(&self, ctx: &Ctx<'_>, value: WebIdlString) -> Result<()> {
        self.set_attribute(ctx.clone(), WebIdlString("id".into()), value)
    }

    pub(super) fn slot(&self, ctx: &Ctx<'_>) -> Result<String> {
        attribute_value(ctx, self.handle.get().0, "slot")
    }

    pub(super) fn set_slot(&self, ctx: &Ctx<'_>, value: WebIdlString) -> Result<()> {
        self.set_attribute(ctx.clone(), WebIdlString("slot".into()), value)
    }

    // https://dom.spec.whatwg.org/#dom-element-tagname
    pub(super) fn tag_name(&self, ctx: &Ctx<'_>) -> Result<String> {
        let case = document_name_case(ctx, self.handle.get().0);
        with_node_data(ctx, self.handle.get().0, |data| match data {
            Some(NodeData::Element(element)) => element_node_name(&element.name, case),
            _ => String::new(),
        })
    }

    // https://dom.spec.whatwg.org/#dom-element-localname
    pub(super) fn local_name(&self, ctx: &Ctx<'_>) -> Result<String> {
        with_node_data(ctx, self.handle.get().0, |data| match data {
            Some(NodeData::Element(element)) => element.name.local.to_string(),
            _ => String::new(),
        })
    }

    // https://dom.spec.whatwg.org/#dom-element-prefix
    pub(super) fn prefix<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        let prefix = with_node_data(ctx, self.handle.get().0, |data| match data {
            Some(NodeData::Element(element)) => element
                .name
                .prefix
                .as_ref()
                .filter(|prefix| !prefix.is_empty())
                .map(ToString::to_string),
            _ => None,
        })?;
        match prefix {
            Some(prefix) => string_value(ctx, &prefix),
            None => Ok(Value::new_null(ctx.clone())),
        }
    }

    // https://dom.spec.whatwg.org/#dom-element-namespaceuri
    pub(super) fn namespace_uri<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        let namespace = with_node_data(ctx, self.handle.get().0, |data| match data {
            Some(NodeData::Element(element)) => {
                (!element.name.ns.as_str().is_empty()).then(|| element.name.ns.to_string())
            }
            _ => None,
        })?;
        match namespace {
            Some(namespace) => string_value(ctx, &namespace),
            None => Ok(Value::new_null(ctx.clone())),
        }
    }

    // https://dom.spec.whatwg.org/#dom-element-classname
    pub(super) fn class_name(&self, ctx: &Ctx<'_>) -> Result<String> {
        attribute_value(ctx, self.handle.get().0, "class")
    }

    pub(super) fn set_class_name(&self, ctx: &Ctx<'_>, value: WebIdlString) -> Result<()> {
        set_attribute_sync(ctx, self.handle.get().0, "class", &value.0)
    }

    // https://dom.spec.whatwg.org/#dom-element-classlist
    pub(super) fn class_list<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.token_list(
            ctx,
            SameObject::ClassList,
            markup5ever::local_name!("class"),
        )
    }

    // https://dom.spec.whatwg.org/#interface-domtokenlist
    pub(super) fn token_list<'js>(
        &self,
        ctx: &Ctx<'js>,
        member: SameObject,
        attribute: markup5ever::LocalName,
    ) -> Result<Value<'js>> {
        let world_rc = world(ctx)?;
        if let Some(saved) = world_rc.borrow().same_object(self.handle.get().0, member)
            && let Some(value) = deref_weak(ctx, saved)?
        {
            return Ok(value);
        }
        let pin = world_rc.borrow().wrappers.pin(self.handle.get().0);
        let list = host::instance_in_world(
            ctx,
            JsTokenList {
                element: self.handle.get(),
                attribute,
                pin,
            },
        )?;
        let value = Class::into_value(list);
        let weak = make_weak(ctx, value.clone())?;
        world_rc.borrow_mut().intern_same_object(
            self.handle.get().0,
            member,
            Persistent::save(ctx, weak),
        );
        Ok(value)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#concept-domstringmap-pairs
    pub(super) fn dataset<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        let world_rc = world(ctx)?;
        if let Some(saved) = world_rc
            .borrow()
            .same_object(self.handle.get().0, SameObject::Dataset)
            && let Some(value) = deref_weak(ctx, saved)?
        {
            return Ok(value);
        }
        let factory: Function = crate::js::bridge::object(ctx)?.get("__tbMakeDataset")?;
        let element = wrap_node(ctx, self.handle.get().0)?;
        let value: Value = factory.call((element,))?;
        let weak = make_weak(ctx, value.clone())?;
        world_rc.borrow_mut().intern_same_object(
            self.handle.get().0,
            SameObject::Dataset,
            Persistent::save(ctx, weak),
        );
        Ok(value)
    }

    // https://dom.spec.whatwg.org/#dom-element-hasattribute
    pub(super) fn has_attribute(&self, ctx: Ctx<'_>, name: WebIdlString) -> Result<bool> {
        if !valid_attribute_local_name(&name.0) {
            return Ok(false);
        }
        let local = attribute_local_name(&ctx, self.handle.get().0, &name.0);
        let world = world(&ctx)?;
        let parsed = world.borrow();
        let Some(parsed) = parsed.document(self.handle.get().0) else {
            return Ok(false);
        };
        Ok(crate::dom::tree::attr_by_qualified_name(
            &parsed.document.base,
            self.handle.get().0.node,
            &local,
        )
        .is_some())
    }

    // https://dom.spec.whatwg.org/#dom-element-getattributens
    pub(super) fn get_attribute_ns<'js>(
        &self,
        ctx: Ctx<'js>,
        namespace: OptString,
        local: WebIdlString,
    ) -> Result<Value<'js>> {
        let namespace = namespace.0.unwrap_or_default();
        let world = world(&ctx)?;
        let found = world
            .borrow()
            .document(self.handle.get().0)
            .and_then(|parsed| {
                attr_ns_value(
                    &parsed.document.base,
                    self.handle.get().0.node,
                    &namespace,
                    &local.0,
                )
            });
        match found {
            Some(value) => string_value(&ctx, &value),
            None => Ok(Value::new_null(ctx)),
        }
    }

    // https://dom.spec.whatwg.org/#dom-element-hasattributens
    pub(super) fn has_attribute_ns(
        &self,
        ctx: Ctx<'_>,
        namespace: OptString,
        local: WebIdlString,
    ) -> Result<bool> {
        let namespace = namespace.0.unwrap_or_default();
        let world = world(&ctx)?;
        let parsed = world.borrow();
        let Some(parsed) = parsed.document(self.handle.get().0) else {
            return Ok(false);
        };
        Ok(attr_ns_value(
            &parsed.document.base,
            self.handle.get().0.node,
            &namespace,
            &local.0,
        )
        .is_some())
    }

    // https://dom.spec.whatwg.org/#dom-element-setattributens
    pub(super) fn set_attribute_ns(
        &self,
        ctx: Ctx<'_>,
        namespace: OptString,
        qualified: WebIdlString,
        value: WebIdlString,
    ) -> Result<()> {
        // https://dom.spec.whatwg.org/#dom-element-setattributens
        let name = validate_and_extract(
            &ctx,
            namespace.0.as_deref(),
            &qualified.0,
            NodeContext::Attribute,
        )?;
        let namespace = name.ns.to_string();
        let local = name.local.to_string();
        let previous_value;
        {
            let world = world(&ctx)?;
            let world = world.borrow();
            let Some(mut parsed) = world.document_mut(self.handle.get().0) else {
                return Err(Exception::throw_type(&ctx, "no document"));
            };
            let old_value = attr_ns_value(
                &parsed.document.base,
                self.handle.get().0.node,
                &namespace,
                &local,
            );
            previous_value = old_value.clone();
            let stored = parsed
                .document
                .base
                .get_node(self.handle.get().0.node)
                .and_then(|node| node.data.downcast_element())
                .and_then(|element| {
                    element
                        .attrs
                        .iter()
                        .find(|attribute| {
                            attribute.name.ns.as_str() == namespace
                                && attribute.name.local.as_str() == local
                        })
                        .map(|attribute| attribute.name.clone())
                })
                .unwrap_or(name);
            parsed
                .document
                .base
                .mutate()
                .set_attribute(self.handle.get().0.node, stored, &value.0);
            parsed.document.record(JournalEntry::Attributes {
                target: self.handle.get().0,
                // https://dom.spec.whatwg.org/#handle-attribute-changes
                name: local.clone(),
                namespace: namespace.clone(),
                old_value,
            });
        }
        touch_attr(&ctx, self.handle.get().0, &namespace, &local, &value.0)?;
        if namespace.is_empty() {
            after_attribute_change(&ctx, self.handle.get().0, &local, previous_value.as_deref())?;
        }
        schedule_mutation_delivery(&ctx)
    }

    // https://dom.spec.whatwg.org/#dom-element-removeattribute
    pub(super) fn remove_attribute(&self, ctx: Ctx<'_>, name: WebIdlString) -> Result<()> {
        if !valid_attribute_local_name(&name.0) {
            return Ok(());
        }
        let local = attribute_local_name(&ctx, self.handle.get().0, &name.0);
        remove_attribute_sync(&ctx, self.handle.get().0, "", &local, false)
    }

    // https://dom.spec.whatwg.org/#dom-element-removeattributens
    pub(super) fn remove_attribute_ns(
        &self,
        ctx: Ctx<'_>,
        namespace: OptString,
        local: WebIdlString,
    ) -> Result<()> {
        let namespace = namespace.0.unwrap_or_default();
        remove_attribute_sync(&ctx, self.handle.get().0, &namespace, &local.0, true)
    }

    // https://dom.spec.whatwg.org/#dom-element-getattributenames
    pub(super) fn get_attribute_names(&self, ctx: Ctx<'_>) -> Result<Vec<String>> {
        let world = world(&ctx)?;
        Ok(world
            .borrow()
            .document(self.handle.get().0)
            .and_then(|parsed| {
                parsed
                    .document
                    .base
                    .get_node(self.handle.get().0.node)
                    .and_then(|node| node.data.downcast_element())
                    .map(|element| {
                        element
                            .attrs
                            .iter()
                            .map(|attribute| qualified_name(&attribute.name))
                            .collect::<Vec<String>>()
                    })
            })
            .unwrap_or_default())
    }

    // https://dom.spec.whatwg.org/#dom-element-attributes
    pub(super) fn attributes<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        let world_rc = world(ctx)?;
        if let Some(saved) = world_rc
            .borrow()
            .same_object(self.handle.get().0, SameObject::Attributes)
            && let Some(value) = deref_weak(ctx, saved)?
        {
            return Ok(value);
        }
        let pin = world_rc.borrow().wrappers.pin(self.handle.get().0);
        let class = host::instance_in_world(
            ctx,
            JsNamedNodeMap {
                element: self.handle.get(),
                pin,
            },
        )?;
        let value = Class::into_value(class);
        let weak = make_weak(ctx, value.clone())?;
        world_rc.borrow_mut().intern_same_object(
            self.handle.get().0,
            SameObject::Attributes,
            Persistent::save(ctx, weak),
        );
        Ok(value)
    }

    // https://dom.spec.whatwg.org/#dom-element-hasattributes
    pub(super) fn has_attributes(&self, ctx: Ctx<'_>) -> Result<bool> {
        let world = world(&ctx)?;
        let parsed = world.borrow();
        let Some(parsed) = parsed.document(self.handle.get().0) else {
            return Ok(false);
        };
        Ok(parsed
            .document
            .base
            .get_node(self.handle.get().0.node)
            .and_then(|node| node.data.downcast_element())
            .is_some_and(|element| !element.attrs.is_empty()))
    }

    // https://dom.spec.whatwg.org/#dom-element-getattributenode
    pub(super) fn get_attribute_node<'js>(
        &self,
        ctx: Ctx<'js>,
        name: WebIdlString,
    ) -> Result<Value<'js>> {
        if !valid_attribute_local_name(&name.0) {
            return Ok(Value::new_null(ctx));
        }
        let name = attribute_local_name(&ctx, self.handle.get().0, &name.0);
        match attached_attr_id(&ctx, self.handle.get().0, "", &name)? {
            Some(id) => attr_wrapper(&ctx, id),
            None => Ok(Value::new_null(ctx)),
        }
    }

    // https://dom.spec.whatwg.org/#dom-element-getattributenodens
    pub(super) fn get_attribute_node_ns<'js>(
        &self,
        ctx: Ctx<'js>,
        namespace: OptString,
        local: WebIdlString,
    ) -> Result<Value<'js>> {
        let namespace = namespace.0.unwrap_or_default();
        match attached_attr_id(&ctx, self.handle.get().0, &namespace, &local.0)? {
            Some(id) => attr_wrapper(&ctx, id),
            None => Ok(Value::new_null(ctx)),
        }
    }

    // https://dom.spec.whatwg.org/#dom-element-setattributenode
    pub(super) fn set_attribute_node<'js>(
        &self,
        ctx: Ctx<'js>,
        attr: AttrArgument<'js>,
    ) -> Result<Value<'js>> {
        set_attribute_node(&ctx, self.handle.get().0, &attr.into_value())
    }

    // https://dom.spec.whatwg.org/#dom-element-setattributenodens
    pub(super) fn set_attribute_node_ns<'js>(
        &self,
        ctx: Ctx<'js>,
        attr: AttrArgument<'js>,
    ) -> Result<Value<'js>> {
        set_attribute_node(&ctx, self.handle.get().0, &attr.into_value())
    }

    // https://dom.spec.whatwg.org/#dom-element-removeattributenode
    pub(super) fn remove_attribute_node<'js>(
        &self,
        ctx: Ctx<'js>,
        attr: AttrArgument<'js>,
    ) -> Result<Value<'js>> {
        let (id, scope) = {
            let attr = attr.borrow();
            (attr.id, attr.scope.0)
        };
        let state = attr_state(&ctx, scope, id)?;
        let attached_here = attr_owner(&ctx, scope, id) == Some(self.handle.get().0) && {
            let registry = world(&ctx)?.borrow().registry();
            registry.borrow().attributes.attached(
                self.handle.get().0,
                &state.namespace,
                &state.local,
            ) == Some(id)
        };
        if !attached_here {
            return Err(throw_dom(
                &ctx,
                "NotFoundError",
                "attribute is not attached to this element",
            ));
        }
        remove_attribute_sync(
            &ctx,
            self.handle.get().0,
            &state.namespace,
            &state.local,
            true,
        )?;
        Ok(attr.into_value())
    }

    // https://dom.spec.whatwg.org/#dom-element-toggleattribute
    pub(super) fn toggle_attribute(
        &self,
        ctx: Ctx<'_>,
        name: WebIdlString,
        force: Option<bool>,
    ) -> Result<bool> {
        if !valid_attribute_local_name(&name.0) {
            return Err(throw_dom(
                &ctx,
                "InvalidCharacterError",
                "attribute name is not a valid attribute local name",
            ));
        }
        let local = attribute_local_name(&ctx, self.handle.get().0, &name.0);
        let exists = {
            let world = world(&ctx)?;
            let world = world.borrow();
            let Some(parsed) = world.document(self.handle.get().0) else {
                return Err(Exception::throw_type(&ctx, "no document"));
            };
            crate::dom::tree::attr_by_qualified_name(
                &parsed.document.base,
                self.handle.get().0.node,
                &local,
            )
            .is_some()
        };
        let should_exist = force.unwrap_or(!exists);
        if should_exist == exists {
            return Ok(should_exist);
        }
        if should_exist {
            set_attribute_sync(&ctx, self.handle.get().0, &local, "")?;
        } else {
            remove_attribute_sync(&ctx, self.handle.get().0, "", &local, false)?;
        }
        Ok(should_exist)
    }

    // https://dom.spec.whatwg.org/#dom-element-getelementsbytagnamens
    pub(super) fn get_elements_by_tag_name_ns<'js>(
        &self,
        ctx: Ctx<'js>,
        namespace: OptString,
        local: WebIdlString,
    ) -> Result<Value<'js>> {
        // https://dom.spec.whatwg.org/#concept-getelementsbytagnamens
        live_collection(
            &ctx,
            self.handle.get().0,
            CollectionKind::ElementsByTagNs {
                namespace: namespace.0.unwrap_or_default(),
                local: local.0,
            },
            Some("HTMLCollection"),
        )
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-element-innerhtml
    pub(super) fn inner_html<'js>(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        let container = self.handle.get().0;
        let owner = world_for_node(ctx, container)?;
        let (container, html) = {
            let world = owner.borrow();
            let Some(parsed) = world.document(container) else {
                return Err(Exception::throw_type(ctx, "no document"));
            };
            let base = &parsed.document.base;
            let Some(node) = base.get_node(container.node) else {
                return Err(Exception::throw_type(ctx, "stale node"));
            };
            // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-element-innerhtml
            if node.data.downcast_element().is_none()
                && !matches!(node.data, NodeData::ShadowRoot { .. })
            {
                return Err(Exception::throw_type(ctx, "innerHTML requires an element"));
            }
            // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-element-innerhtml
            // https://html.spec.whatwg.org/multipage/scripting.html#template-contents
            (
                template_contents_target(&parsed.document, container),
                parsed.content_type == "text/html",
            )
        };
        drop(owner);
        let markup = world(ctx)?
            .borrow()
            .with_document(container, |parsed| {
                if html {
                    serialization::serialize_html_children(
                        &parsed.document,
                        container.node,
                        serialization::SerializedShadowRoots::default(),
                    )
                } else {
                    serialization::serialize_xml_children(&parsed.document, container.node)
                }
            })
            .unwrap_or_default();
        dom_string(ctx, &markup)
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-element-outerhtml
    pub(super) fn outer_html<'js>(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        let world = world(ctx)?;
        if world.borrow().document(self.handle.get().0).is_none() {
            return Err(Exception::throw_type(ctx, "no document"));
        }
        let markup = crate::document::dom::element_outer_html(&world.borrow(), self.handle.get().0)
            .ok_or_else(|| Exception::throw_type(ctx, "outerHTML requires an element"))?;
        dom_string(ctx, &markup)
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-element-innerhtml
    pub(super) fn set_inner_html(&self, ctx: &Ctx<'_>, value: LegacyNullString) -> Result<()> {
        self.replace_with_markup(ctx, &value.0, false)
    }

    fn replace_with_markup(&self, ctx: &Ctx<'_>, markup: &str, run_scripts: bool) -> Result<()> {
        replace_with_markup(
            ctx,
            self.handle.get().0,
            markup,
            DeclarativeShadowRoots::Ignore,
            run_scripts,
        )
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-element-insertadjacenthtml
    pub(super) fn insert_adjacent_html(
        &self,
        ctx: Ctx<'_>,
        position: WebIdlString,
        text: WebIdlString,
    ) -> Result<()> {
        let position = position.0.to_ascii_lowercase();
        if !matches!(
            position.as_str(),
            "beforebegin" | "afterbegin" | "beforeend" | "afterend"
        ) {
            return Err(throw_dom(&ctx, "SyntaxError", "invalid position"));
        }
        // https://dom.spec.whatwg.org/#concept-node-adopt
        let element = self.handle.get().0;
        let parent = tree_parent(&ctx, element)?;
        let context_node = if matches!(position.as_str(), "beforebegin" | "afterend") {
            parent.ok_or_else(|| {
                throw_dom(&ctx, "NoModificationAllowedError", "element has no parent")
            })?
        } else {
            element
        };
        if with_node_data(&ctx, context_node, |data| {
            matches!(data, Some(NodeData::Document(_)))
        })? {
            return Err(throw_dom(
                &ctx,
                "NoModificationAllowedError",
                "the parent of the element is a Document",
            ));
        }
        let (context_node, context) =
            legacy_fragment_context(&ctx, context_node, HtmlContext::Body)?;
        let snapshots = parse_html_fragment_snapshots(
            &ctx,
            context_node,
            &context,
            &text.0,
            DeclarativeShadowRoots::Ignore,
        )?;
        let world = world(&ctx)?;
        let world = world.borrow();
        let Some(mut parsed) = world.document_mut(element) else {
            return Err(Exception::throw_type(&ctx, "no document"));
        };
        let fragment = materialize_children(
            &mut parsed.document,
            element.document,
            &snapshots,
            Registries::Copy,
        )
        .map_err(|err| throw_dom_error(&ctx, err))?;
        let moved = fragment_children(&parsed.document, fragment);
        match position.as_str() {
            "beforebegin" => {
                let parent = parent.ok_or_else(|| {
                    throw_dom(&ctx, "NoModificationAllowedError", "element has no parent")
                })?;
                for child in &moved {
                    place_journaled(&mut parsed, parent, *child, Some(element));
                }
            }
            _ => place_adjacent_rest(&ctx, &mut parsed, position.as_str(), element, moved.clone())?,
        }
        drop(parsed);
        drop(world);
        fixup_controls_on_insert(&ctx, element.document, &moved)?;
        register_inserted_iframes(&ctx, &moved)?;
        // https://html.spec.whatwg.org/multipage/webappapis.html#event-handler-content-attributes
        for root in &moved {
            super::super::install_parsed_handlers(
                &ctx,
                *root,
                super::super::HandlerUpdate::IfAbsent,
            )?;
        }
        custom_elements::upgrade(&ctx, &moved)?;
        schedule_mutation_delivery(&ctx)
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-element-outerhtml
    pub(super) fn set_outer_html(&self, ctx: &Ctx<'_>, value: LegacyNullString) -> Result<()> {
        // https://dom.spec.whatwg.org/#concept-node-adopt
        let element = self.handle.get().0;
        let world_rc = world(ctx)?;
        let parent = {
            let world = world_rc.borrow();
            let Some(parsed) = world.document(element) else {
                return Err(Exception::throw_type(ctx, "no document"));
            };
            let base = &parsed.document.base;
            let Some(parent) = base
                .get_node(element.node)
                .and_then(|node| node.parent)
                .map(|node| NodeId {
                    document: element.document,
                    node,
                })
            else {
                return Ok(());
            };
            if base.root_node().id == parent.node {
                return Err(throw_dom(
                    ctx,
                    "NoModificationAllowedError",
                    "the parent of the element is a Document",
                ));
            }
            parent
        };
        let (context_node, context) = legacy_fragment_context(ctx, parent, HtmlContext::Keep)?;
        let snapshots = parse_html_fragment_snapshots(
            ctx,
            context_node,
            &context,
            &value.0,
            DeclarativeShadowRoots::Ignore,
        )?;

        let world = world_rc.borrow();
        let Some(mut parsed) = world.document_mut(element) else {
            return Err(Exception::throw_type(ctx, "no document"));
        };
        let replacement = materialize_children(
            &mut parsed.document,
            element.document,
            &snapshots,
            Registries::Copy,
        )
        .map_err(|err| throw_dom_error(ctx, err))?;
        drop(parsed);
        drop(world);
        let replacement = super::core::replace_target(ctx, parent, replacement)?;
        let world = world_rc.borrow();
        let Some(mut parsed) = world.document_mut(element) else {
            return Err(Exception::throw_type(ctx, "no document"));
        };
        let target = element;
        let added = replace_parsed(&mut parsed, parent, target, replacement);
        drop(parsed);
        drop(world);
        fixup_controls_on_insert(ctx, parent.document, &added)?;
        register_inserted_iframes(ctx, &added)?;
        // https://html.spec.whatwg.org/multipage/webappapis.html#event-handler-content-attributes
        for root in &added {
            super::super::install_parsed_handlers(
                ctx,
                *root,
                super::super::HandlerUpdate::IfAbsent,
            )?;
        }
        custom_elements::upgrade(ctx, &added)?;
        schedule_mutation_delivery(ctx)
    }

    pub(super) fn style<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        let world_rc = world(ctx)?;
        if let Some(saved) = world_rc
            .borrow()
            .same_object(self.handle.get().0, SameObject::Style)
            && let Some(value) = deref_weak(ctx, saved)?
        {
            return Ok(value);
        }
        let factory: Function = crate::js::bridge::object(ctx)?.get("__tbMakeStyle")?;
        let element = wrap_node(ctx, self.handle.get().0)?;
        let value: Value = factory.call((element,))?;
        let weak = make_weak(ctx, value.clone())?;
        world_rc.borrow_mut().intern_same_object(
            self.handle.get().0,
            SameObject::Style,
            Persistent::save(ctx, weak),
        );
        Ok(value)
    }
}
pub(super) fn attr_ns_value(
    base: &blitz_dom::BaseDocument,
    id: BlitzId,
    namespace: &str,
    local: &str,
) -> Option<String> {
    base.get_node(id)
        .and_then(|node| node.data.downcast_element())
        .and_then(|element| {
            element
                .attrs
                .iter()
                .find(|attribute| {
                    attribute.name.ns.as_str() == namespace
                        && attribute.name.local.as_str() == local
                })
                .map(|attribute| attribute.value.as_lossy_str().to_owned())
        })
}

// https://dom.spec.whatwg.org/#concept-element-insert-adjacent
pub(super) fn insert_adjacent(
    ctx: &Ctx<'_>,
    element: NodeId,
    where_: &str,
    node: NodeId,
) -> Result<Option<NodeId>> {
    let position = where_.to_ascii_lowercase();
    let (parent, reference) = match position.as_str() {
        "beforebegin" => {
            let Some(parent) = tree_parent(ctx, element)? else {
                return Ok(None);
            };
            (parent, Some(element))
        }
        "afterbegin" => {
            let world = world(ctx)?;
            let world = world.borrow();
            let Some(parsed) = world.document(element) else {
                return Err(Exception::throw_type(ctx, "no document"));
            };
            let first = parsed
                .document
                .base
                .get_node(element.node)
                .and_then(blitz_dom::Node::first_child_id)
                .map(|node| NodeId {
                    document: element.document,
                    node,
                });
            (element, first)
        }
        "beforeend" => (element, None),
        "afterend" => {
            let Some(parent) = tree_parent(ctx, element)? else {
                return Ok(None);
            };
            let world = world(ctx)?;
            let world = world.borrow();
            let Some(parsed) = world.document(element) else {
                return Err(Exception::throw_type(ctx, "no document"));
            };
            let next =
                sibling(&parsed.document.base, element.node, Sibling::Next).map(|node| NodeId {
                    document: element.document,
                    node,
                });
            (parent, next)
        }
        _ => {
            return Err(throw_dom(ctx, "SyntaxError", "invalid position"));
        }
    };
    let (node, reference) = insertion_tree_nodes(
        ctx,
        parent,
        NodeReference::Tree(node),
        reference.map(NodeReference::Tree),
    )?;
    let node = adopt_node(ctx, parent, node)?;
    insert_tree_node(ctx, parent, node, reference)?;
    Ok(Some(node))
}

pub(super) fn require_context_element(ctx: &Ctx<'_>, id: NodeId) -> Result<NodeId> {
    let element = {
        let world = world(ctx)?;
        let world = world.borrow();
        world.document(id).is_some_and(|parsed| {
            parsed
                .document
                .base
                .get_node(id.node)
                .is_some_and(|node| node.data.downcast_element().is_some())
        })
    };
    if element {
        Ok(id)
    } else {
        Err(Exception::throw_type(ctx, "argument is not an Element"))
    }
}

// https://webidl.spec.whatwg.org/#es-interface
pub(super) fn require_element_argument<'js>(ctx: &Ctx<'js>, value: &Value<'js>) -> Result<NodeId> {
    let Some(id) = host_node_id(ctx, value) else {
        return Err(Exception::throw_type(ctx, "argument is not an Element"));
    };
    require_context_element(ctx, id)
}

pub(super) fn tree_parent(ctx: &Ctx<'_>, id: NodeId) -> Result<Option<NodeId>> {
    let world = world(ctx)?;
    let world = world.borrow();
    let Some(parsed) = world.document(id) else {
        return Err(Exception::throw_type(ctx, "no document"));
    };
    Ok(parsed
        .document
        .base
        .get_node(id.node)
        .and_then(|node| node.parent)
        .map(|node| NodeId {
            document: id.document,
            node,
        }))
}

// https://dom.spec.whatwg.org/#dom-childnode-before
pub(super) fn argument_node_ids(nodes: &[NodeOrString<'_>]) -> HashSet<BlitzId> {
    nodes
        .iter()
        .filter_map(|node| match node {
            NodeOrString::Node(reference) => reference.tree().map(|id| id.node),
            NodeOrString::String(_) => None,
        })
        .collect()
}

pub(super) fn sibling_not_in(
    base: &blitz_dom::BaseDocument,
    id: BlitzId,
    forward: bool,
    excluded: &HashSet<BlitzId>,
) -> Option<BlitzId> {
    let mut cursor = base.get_node(id).and_then(|node| {
        if forward {
            node.next_sibling
        } else {
            node.prev_sibling
        }
    });
    while let Some(sib) = cursor {
        if !excluded.contains(&sib) {
            return Some(sib);
        }
        cursor = base.get_node(sib).and_then(|node| {
            if forward {
                node.next_sibling
            } else {
                node.prev_sibling
            }
        });
    }
    None
}

// https://html.spec.whatwg.org/multipage/interaction.html#dom-focus
// https://html.spec.whatwg.org/multipage/forms.html#the-label-element
pub(super) fn focus_element(ctx: &Ctx<'_>, id: NodeId) -> Result<()> {
    if focus_container(ctx, id)? {
        return Ok(());
    }
    if focusable_area_of(ctx, id)?.is_some() {
        return focus_node(ctx, id);
    }
    let control = {
        let owner = world_for_node(ctx, id)?;
        let owner = owner.borrow();
        let Some(parsed) = owner.document(id) else {
            return Ok(());
        };
        let base = &parsed.document.base;
        if !crate::dom::tree::is_html_element(base, id.node, "label") {
            return Ok(());
        }
        crate::dom::forms::labeled_control(base, id.document, id.node)
    };
    if let Some(control) = control
        && focusable_area_of(ctx, control)?.is_some()
    {
        focus_node(ctx, control)?;
    }
    Ok(())
}

pub(super) fn content_attr(ctx: &Ctx<'_>, id: NodeId, name: &str) -> Option<String> {
    let owner = world_for_node(ctx, id).ok()?;
    let borrowed = owner.borrow();
    borrowed.document(id).and_then(|parsed| {
        crate::dom::tree::attr(&parsed.document.base, id.node, name).map(str::to_owned)
    })
}

// https://html.spec.whatwg.org/multipage/interaction.html#dom-accesskeylabel
fn access_key_label(value: &str) -> String {
    let mut tokens = value.split_ascii_whitespace();
    let Some(token) = tokens.next() else {
        return String::new();
    };
    if tokens.next().is_some() {
        return String::new();
    }
    let Some(key) = token.chars().next() else {
        return String::new();
    };
    format!("Alt+Shift+{}", key.to_ascii_uppercase())
}

// https://drafts.csswg.org/cssom-view/#dom-element-clientleft
fn client_border(
    tree: &blitz_dom::NodeTree,
    styles: &blitz_dom::StyleTable,
    layout: &blitz_dom::LayoutTable,
    node: &blitz_dom::Node,
    vertical: bool,
) -> f32 {
    if !node.has_boxes(tree, styles) || node.is_non_atomic_inline(styles) {
        return 0.0;
    }
    let border = layout.final_layout(node.id).border;
    if vertical { border.top } else { border.left }
}

pub(super) fn is_element_data(data: &NodeData) -> bool {
    matches!(data, NodeData::Element(_))
}

// https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#reflecting-content-attributes-in-idl-attributes
pub(super) fn reflect_ulong(raw: Option<&str>, default: u32) -> u32 {
    raw.and_then(crate::dom::parse::parse_integer)
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or(default)
}

// https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#reflecting-content-attributes-in-idl-attributes
pub(super) fn reflect_clamped_ulong(raw: Option<&str>, default: u32, min: u32, max: u32) -> u32 {
    let Some(text) = raw else {
        return default;
    };
    let mut chars = text.chars().peekable();
    while crate::dom::parse::is_html_whitespace(chars.peek()) {
        chars.next();
    }
    let mut negative = false;
    if chars.peek() == Some(&'+') {
        chars.next();
    } else if chars.peek() == Some(&'-') {
        negative = true;
        chars.next();
    }
    let mut digits = 0_u32;
    let mut result: u64 = 0;
    while let Some(digit) = chars.peek().and_then(|c| c.to_digit(10)) {
        result = result.saturating_mul(10).saturating_add(u64::from(digit));
        digits += 1;
        chars.next();
    }
    if digits == 0 {
        return default;
    }
    if result == 0 {
        return 0_u32.clamp(min, max);
    }
    if negative {
        return default;
    }
    u32::try_from(result).map_or(max, |value| value.clamp(min, max))
}

// https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#reflecting-content-attributes-in-idl-attributes
pub(super) fn reflect_double(raw: Option<&str>, default: f64) -> f64 {
    raw.and_then(crate::dom::parse::parse_double)
        .unwrap_or(default)
}

// https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#reflecting-content-attributes-in-idl-attributes
pub(super) fn reflect_limited_double(raw: Option<&str>, default: f64) -> f64 {
    match raw.and_then(crate::dom::parse::parse_double) {
        Some(value) if value > 0.0 => value,
        _ => default,
    }
}

// https://html.spec.whatwg.org/multipage/interaction.html#focusable-area
pub(crate) fn is_first_summary_child(
    base: &blitz_dom::BaseDocument,
    parent: BlitzId,
    node: BlitzId,
) -> bool {
    if !crate::dom::tree::is_html_tag(base.get_node(parent).map(|tree| &tree.data), "details") {
        return false;
    }
    base.get_node(parent).is_some_and(|parent| {
        parent.children_iter(base.tree()).find_map(|child| {
            base.get_node(child).and_then(|tree| {
                tree.data.downcast_element().and_then(|element| {
                    (element.name.ns == html_namespace()
                        && element.name.local.as_str() == "summary")
                        .then_some(child)
                })
            })
        }) == Some(node)
    })
}

// https://html.spec.whatwg.org/multipage/editing.html#writing-suggestions
pub(super) fn writing_suggestions_value(
    base: &blitz_dom::BaseDocument,
    node: BlitzId,
) -> &'static str {
    let mut cursor = Some(node);
    while let Some(current) = cursor {
        if let Some(value) = crate::dom::tree::attr(base, current, "writingsuggestions") {
            return if value.eq_ignore_ascii_case("false") {
                "false"
            } else {
                "true"
            };
        }
        cursor = base.get_node(current).and_then(|tree| tree.parent);
    }
    "true"
}

// https://html.spec.whatwg.org/multipage/editing.html#autocapitalization
pub(super) fn autocapitalize_keyword(raw: Option<&str>) -> &'static str {
    let Some(value) = raw else {
        return "";
    };
    match value.to_ascii_lowercase().as_str() {
        "none" | "off" => "none",
        "words" => "words",
        "characters" => "characters",
        "" => "",
        _ => "sentences",
    }
}

// https://html.spec.whatwg.org/multipage/interaction.html#dom-tabindex — follows Chromium's default focusable set (a[href], non-hidden input, audio/video[controls]) rather than the spec's bare local-name list
// https://html.spec.whatwg.org/multipage/interaction.html#focusable-area
pub(super) fn tab_index_default(base: &blitz_dom::BaseDocument, node: BlitzId) -> i32 {
    let Some(tree) = base.get_node(node) else {
        return -1;
    };
    let Some(element) = tree.data.downcast_element() else {
        return -1;
    };
    if element.name.ns != html_namespace() {
        return -1;
    }
    if crate::dom::tree::attr(base, node, "contenteditable").is_some_and(|state| {
        matches!(
            state.to_ascii_lowercase().as_str(),
            "" | "true" | "plaintext-only"
        )
    }) {
        return 0;
    }
    if element.name.local.as_str() == "summary"
        && let Some(parent) = tree.parent
        && is_first_summary_child(base, parent, node)
    {
        return 0;
    }
    match element.name.local.as_str() {
        "input" => {
            if crate::dom::tree::attr(base, node, "type")
                .is_some_and(|kind| kind.eq_ignore_ascii_case("hidden"))
            {
                -1
            } else {
                0
            }
        }
        "a" => {
            if crate::dom::tree::attr(base, node, "href").is_some() {
                0
            } else {
                -1
            }
        }
        "button" | "select" | "textarea" | "iframe" => 0,
        "audio" | "video" if crate::dom::tree::attr(base, node, "controls").is_some() => 0,
        _ => -1,
    }
}

// https://html.spec.whatwg.org/multipage/urls-and-fetching.html#nonce-attributes
pub(in crate::js::bindings) fn nonce_of(ctx: &Ctx<'_>, id: NodeId) -> Result<String> {
    let owner = world_for_node(ctx, id)?;
    if let Some(slot) = owner.borrow().doc().state.nonce_slots.get(&id) {
        return Ok(slot.clone());
    }
    Ok(content_attr(ctx, id, "nonce").unwrap_or_default())
}

// https://html.spec.whatwg.org/multipage/urls-and-fetching.html#dom-nonce
pub(super) fn set_nonce_slot(ctx: &Ctx<'_>, id: NodeId, value: &str) -> Result<()> {
    let owner = world_for_node(ctx, id)?;
    owner
        .borrow()
        .doc_mut()
        .state
        .nonce_slots
        .insert(id, value.to_owned());
    Ok(())
}

pub(super) fn aria_get<'js>(
    ctx: &Ctx<'js>,
    id: NodeId,
    name: &str,
) -> Result<Option<rquickjs::String<'js>>> {
    match content_attr(ctx, id, name) {
        Some(value) => Ok(Some(rquickjs::String::from_str(ctx.clone(), &value)?)),
        None => Ok(None),
    }
}

pub(super) fn aria_set(
    ctx: &Ctx<'_>,
    id: NodeId,
    name: &str,
    value: Option<rquickjs::String<'_>>,
) -> Result<()> {
    match value {
        Some(value) => set_attribute_sync(ctx, id, name, &value.to_string()?),
        None => remove_attribute_sync(ctx, id, "", name, false),
    }
}

// https://html.spec.whatwg.org/multipage/urls-and-fetching.html#dom-crossorigin
pub(super) fn reflect_cross_origin<'js>(
    ctx: &Ctx<'js>,
    id: NodeId,
) -> Result<Option<rquickjs::String<'js>>> {
    let Some(setting) = content_attr(ctx, id, "crossorigin")
        .as_deref()
        .map(blitz_traits::net::CorsSetting::parse)
    else {
        return Ok(None);
    };
    Ok(Some(rquickjs::String::from_str(
        ctx.clone(),
        setting.keyword(),
    )?))
}

pub(super) fn set_cross_origin(
    ctx: &Ctx<'_>,
    id: NodeId,
    value: Option<rquickjs::String<'_>>,
) -> Result<()> {
    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#dom-crossorigin
    match value {
        Some(value) => set_attribute_sync(ctx, id, "crossorigin", &value.to_string()?),
        None => remove_attribute_sync(ctx, id, "", "crossorigin", false),
    }
}

// https://html.spec.whatwg.org/multipage/scripting.html#template-contents
fn template_contents_target(doc: &crate::documents::BlitzDocument, id: NodeId) -> NodeId {
    if let Some((document, node)) = doc.template_owner(id.node) {
        return NodeId { document, node };
    }
    crate::dom::tree::template_contents(&doc.base, id.node).map_or(id, |node| NodeId {
        document: id.document,
        node,
    })
}

pub(super) fn install(ctx: &Ctx<'_>) -> Result<()> {
    element_generated::install(ctx)?;
    html_element_generated::install(ctx)?;
    svg_element_generated::install(ctx)?;
    math_ml_element_generated::install(ctx)?;
    aria_mixin_generated::install(ctx)?;
    element_css_inline_style_generated::install(ctx)?;
    element_content_editable_generated::install(ctx)?;
    html_hyperlink_element_utils_generated::install(ctx)?;
    Ok(())
}

impl JsNode {
    // https://html.spec.whatwg.org/multipage/dom.html#the-innertext-idl-attribute
    pub(super) fn get_inner_text<'js>(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        let text = super::super::inner_text::rendered_text(ctx, self.handle.get().0)?;
        rquickjs::String::from_str(ctx.clone(), &text)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#the-innertext-idl-attribute
    pub(super) fn get_outer_text<'js>(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        let text = super::super::inner_text::rendered_text(ctx, self.handle.get().0)?;
        rquickjs::String::from_str(ctx.clone(), &text)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#the-innertext-idl-attribute
    #[expect(
        clippy::too_many_lines,
        reason = "outerText setter steps in spec order; splitting them is a refactor, not a lint fix"
    )]
    pub(super) fn set_outer_text(&self, ctx: &Ctx<'_>, value: LegacyNullString) -> Result<()> {
        let value = value.0;
        let parent = {
            let world = world(ctx)?;
            let world = world.borrow();
            world.document(self.handle.get().0).and_then(|parsed| {
                parsed
                    .document
                    .base
                    .get_node(self.handle.get().0.node)
                    .and_then(|node| node.parent)
                    .map(|parent| NodeId {
                        document: self.handle.get().0.document,
                        node: parent,
                    })
            })
        };
        let Some(parent) = parent else {
            return Err(throw_dom(
                ctx,
                "NoModificationAllowedError",
                "outerText needs a parent",
            ));
        };
        let is_document_parent = {
            let world = world(ctx)?;
            let world = world.borrow();
            world.document(self.handle.get().0).is_some_and(|parsed| {
                parsed
                    .document
                    .base
                    .get_node(parent.node)
                    .is_some_and(|node| matches!(node.data, NodeData::Document(_)))
            })
        };
        if is_document_parent {
            return Err(throw_dom(
                ctx,
                "HierarchyRequestError",
                "outerText cannot replace the document element",
            ));
        }
        let world = world(ctx)?;
        let world = world.borrow();
        let Some(mut parsed) = world.document_mut(self.handle.get().0) else {
            return Ok(());
        };
        let iframes = iframe_containers_in_subtrees(&parsed, &[self.handle.get().0]);
        let mut added = crate::dom::text::rendered_text_fragment(&mut parsed, &value, true);
        for child in &added {
            place_journaled(&mut parsed, parent, *child, Some(self.handle.get().0));
        }
        unlink_journaled(&mut parsed, self.handle.get().0);
        if let Some(first) = added.first().copied() {
            let previous =
                sibling(&parsed.document.base, first.node, Sibling::Previous).map(|node| NodeId {
                    document: first.document,
                    node,
                });
            if let Some(previous) = previous
                && crate::dom::text::is_mergeable_text_node(&parsed.document.base, previous.node)
                && crate::dom::text::is_mergeable_text_node(&parsed.document.base, first.node)
            {
                let previous_text = String::from(parsed.document.character_data(previous.node));
                let old_value = DomString::from(previous_text.clone());
                let mut data = previous_text;
                data.push_str(&String::from(parsed.document.character_data(first.node)));
                parsed
                    .document
                    .base
                    .mutate()
                    .set_node_text(previous.node, &data);
                parsed.document.record(JournalEntry::CharacterData {
                    target: previous,
                    old_value,
                });
                unlink_journaled(&mut parsed, first);
                if added.last() == Some(&first) {
                    added[0] = previous;
                } else {
                    added.remove(0);
                }
            }
        }
        if let Some(last) = added.last().copied() {
            let next =
                sibling(&parsed.document.base, last.node, Sibling::Next).map(|node| NodeId {
                    document: last.document,
                    node,
                });
            if let Some(next) = next
                && crate::dom::text::is_mergeable_text_node(&parsed.document.base, next.node)
                && crate::dom::text::is_mergeable_text_node(&parsed.document.base, last.node)
            {
                let last_text = String::from(parsed.document.character_data(last.node));
                let old_value = DomString::from(last_text.clone());
                let mut data = last_text;
                data.push_str(&String::from(parsed.document.character_data(next.node)));
                parsed
                    .document
                    .base
                    .mutate()
                    .set_node_text(last.node, &data);
                parsed.document.record(JournalEntry::CharacterData {
                    target: last,
                    old_value,
                });
                unlink_journaled(&mut parsed, next);
            }
        }
        drop(parsed);
        drop(world);
        destroy_child_navigables(ctx, &iframes)?;
        fixup_focus_after_removal(ctx, self.handle.get().0)?;
        schedule_mutation_delivery(ctx)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#set-the-inner-text-steps
    pub(super) fn set_inner_text(&self, ctx: &Ctx<'_>, value: LegacyNullString) -> Result<()> {
        let value = value.0;
        let html = world(ctx)?
            .borrow()
            .document(self.handle.get().0)
            .is_some_and(|parsed| {
                parsed
                    .document
                    .base
                    .get_node(self.handle.get().0.node)
                    .is_some_and(|node| {
                        node.data
                            .downcast_element()
                            .is_some_and(|element| element.name.ns == html_namespace())
                    })
            });
        if !html {
            return Ok(());
        }
        let world = world(ctx)?;
        let world = world.borrow();
        let Some(mut parsed) = world.document_mut(self.handle.get().0) else {
            return Ok(());
        };
        let added = crate::dom::text::rendered_text_fragment(&mut parsed, &value, false);
        let iframes = replace_all_journaled(&mut parsed, self.handle.get().0, added);
        drop(parsed);
        drop(world);
        destroy_child_navigables(ctx, &iframes)?;
        schedule_mutation_delivery(ctx)
    }
}

impl From<element_generated::ScrollBehavior> for blitz_dom::ScrollBehavior {
    fn from(value: element_generated::ScrollBehavior) -> Self {
        match value {
            element_generated::ScrollBehavior::Auto => Self::Auto,
            element_generated::ScrollBehavior::Instant => Self::Instant,
            element_generated::ScrollBehavior::Smooth => Self::Smooth,
        }
    }
}

impl From<element_generated::ScrollIntoViewContainer> for blitz_dom::ScrollIntoViewContainer {
    fn from(value: element_generated::ScrollIntoViewContainer) -> Self {
        match value {
            element_generated::ScrollIntoViewContainer::All => Self::All,
            element_generated::ScrollIntoViewContainer::Nearest => Self::Nearest,
        }
    }
}

// https://drafts.csswg.org/cssom-view/#dom-element-getclientrects
pub(crate) fn element_client_rects(world: &World, id: NodeId) -> Vec<(f64, f64, f64, f64)> {
    with_boxes(world, id, |base| {
        base.node_client_rects(id.node)
            .into_iter()
            .map(|rect| (rect.x, rect.y, rect.width, rect.height))
            .collect()
    })
    .unwrap_or_default()
}

// https://drafts.csswg.org/cssom-view/#dom-geometryutils-getboxquads
pub(crate) fn element_client_quads(
    world: &World,
    id: NodeId,
    area: blitz_dom::BoxArea,
) -> Vec<[f64; 8]> {
    with_boxes(world, id, |base| {
        base.node_client_quads(id.node, area)
            .into_iter()
            .map(|quad| {
                let [a, b, c, d] = quad.0;
                [a.x, a.y, b.x, b.y, c.x, c.y, d.x, d.y]
            })
            .collect()
    })
    .unwrap_or_default()
}

// https://drafts.fxtf.org/geometry/#dom-domquad-getbounds — as `[left, top, right, bottom]` over all the quads
pub(crate) fn quads_bounds(quads: &[[f64; 8]]) -> Option<[f64; 4]> {
    let rects: Vec<_> = quads
        .iter()
        .map(|&[ax, ay, bx, by, cx, cy, dx, dy]| {
            let left = ax.min(bx).min(cx).min(dx);
            let top = ay.min(by).min(cy).min(dy);
            let right = ax.max(bx).max(cx).max(dx);
            let bottom = ay.max(by).max(cy).max(dy);
            (left, top, right - left, bottom - top)
        })
        .collect();
    let (left, top, width, height) = bounding_rect(&rects)?;
    Some([left, top, left + width, top + height])
}

pub(crate) fn with_boxes<T>(
    world: &World,
    id: NodeId,
    read: impl FnOnce(&blitz_dom::BaseDocument) -> T,
) -> Option<T> {
    let mut parsed = world.document_mut(id)?;
    let base = &mut parsed.document.base;
    base.resolve_if_needed(world.runtime.animation_seconds());
    base.get_node(id.node)?
        .has_boxes(base.tree(), base.styles())
        .then(|| read(base))
}

// https://drafts.csswg.org/cssom-view/#element-get-the-bounding-box — Chromium also leaves a rect with one zero side out of the union
pub(crate) fn bounding_rect(rects: &[(f64, f64, f64, f64)]) -> Option<(f64, f64, f64, f64)> {
    let first = *rects.first()?;
    if rects.iter().all(|rect| rect.2 == 0.0 || rect.3 == 0.0) {
        return Some(first);
    }
    rects
        .iter()
        .filter(|rect| rect.2 != 0.0 || rect.3 != 0.0)
        .map(|&(x, y, width, height)| (x, y, x + width, y + height))
        .reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3)))
        .map(|(left, top, right, bottom)| (left, top, right - left, bottom - top))
}

pub(in crate::js::bindings) fn rect_array<'js>(
    ctx: &Ctx<'js>,
    rects: &[(f64, f64, f64, f64)],
) -> Result<Value<'js>> {
    let array = Array::new(ctx.clone())?;
    for (index, &(left, top, width, height)) in rects.iter().enumerate() {
        array.set(index, rect_object(ctx, left, top, width, height)?)?;
    }
    Ok(array.into_value())
}

impl From<element_generated::ScrollLogicalPosition> for blitz_dom::ScrollLogicalPosition {
    fn from(value: element_generated::ScrollLogicalPosition) -> Self {
        match value {
            element_generated::ScrollLogicalPosition::Start => Self::Start,
            element_generated::ScrollLogicalPosition::Center => Self::Center,
            element_generated::ScrollLogicalPosition::End => Self::End,
            element_generated::ScrollLogicalPosition::Nearest => Self::Nearest,
        }
    }
}

// https://drafts.csswg.org/cssom-view/#dom-element-clientwidth
// https://drafts.csswg.org/css-tables-3/#table-wrapper-box
fn table_offset_edge(
    base: &blitz_dom::BaseDocument,
    id: crate::dom::tree::NodeId,
    vertical: bool,
) -> Option<f64> {
    let node = base.get_node(id.node)?;
    if !crate::dom::tree::is_html_tag(Some(&node.data), "table") {
        return None;
    }
    base.offset_rect(id.node)
        .map(|rect| if vertical { rect.height } else { rect.width })
}
