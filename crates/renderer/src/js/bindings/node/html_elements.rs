use super::super::{
    WebIdlCodeUnits, destroy_child_navigables, document_base_url_string, dom_string, host,
    schedule_mutation_delivery, set_attribute_sync, world, world_for_node, wrap_node,
};

use markup5ever::{LocalName, QualName};

use rquickjs::{Ctx, Result, Value};

use crate::dom::insertion::{insert_parsed, replace_all_journaled};
use crate::dom::tree::{NodeId, attr, html_namespace};
use crate::js::world::SameObject;

use super::JsNode;
use super::element::{content_attr, reflect_cross_origin, reflect_ulong, set_cross_origin};

include!(concat!(env!("OUT_DIR"), "/HTMLAnchorElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLAreaElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLBaseElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLLinkElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLMetaElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLTitleElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLStyleElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLScriptElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLSelectedContentElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLSlotElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLMapElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLObjectElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLEmbedElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLSourceElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLTrackElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLParamElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLBRElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLBodyElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLDataElement.rs"));

include!(concat!(env!("OUT_DIR"), "/HTMLDetailsElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLDialogElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLDirectoryElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLDivElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLDListElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLFontElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLFrameSetElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLHeadElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLHeadingElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLHRElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLHtmlElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLLIElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLMenuElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLModElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLOListElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLParagraphElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLPictureElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLPreElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLQuoteElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLSpanElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLTimeElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLUListElement.rs"));

impl<'js> htmlli_element_generated::HTMLLIElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/grouping-content.html#dom-li-value
    fn get_value(&self, ctx: &Ctx<'js>) -> Result<i32> {
        Ok(content_attr(ctx, self.handle.get().0, "value")
            .as_deref()
            .and_then(crate::dom::parse::parse_integer)
            .unwrap_or(0))
    }

    // https://html.spec.whatwg.org/multipage/grouping-content.html#dom-li-value
    fn set_value(&self, ctx: &Ctx<'js>, value: i32) -> Result<()> {
        set_attribute_sync(ctx, self.handle.get().0, "value", &value.to_string())
    }
}

impl<'js> htmlo_list_element_generated::HTMLOListElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/grouping-content.html#dom-ol-start
    fn get_start(&self, ctx: &Ctx<'js>) -> Result<i32> {
        Ok(content_attr(ctx, self.handle.get().0, "start")
            .as_deref()
            .and_then(crate::dom::parse::parse_integer)
            .unwrap_or(1))
    }

    // https://html.spec.whatwg.org/multipage/grouping-content.html#dom-ol-start
    fn set_start(&self, ctx: &Ctx<'js>, value: i32) -> Result<()> {
        set_attribute_sync(ctx, self.handle.get().0, "start", &value.to_string())
    }
}

fn assigned_nodes(
    ctx: &Ctx<'_>,
    slot: NodeId,
    options: &html_slot_element_generated::AssignedNodesOptions,
) -> Result<Vec<NodeId>> {
    let owner = world_for_node(ctx, slot)?;
    let owner = owner.borrow();
    let nodes = owner.document(slot).map_or_default(|parsed| {
        let base = &parsed.document.base;
        if options.flatten {
            crate::dom::slots::flattened_slottables(base, slot.node)
        } else {
            base.get_node(slot.node)
                .map_or_default(|node| node.assigned_slottables(base.tree()))
        }
    });
    Ok(nodes
        .into_iter()
        .map(|node| NodeId {
            document: slot.document,
            node,
        })
        .collect())
}

impl<'js> html_slot_element_generated::HTMLSlotElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/scripting.html#dom-slot-assignednodes
    fn assigned_nodes(
        &self,
        ctx: Ctx<'js>,
        options: html_slot_element_generated::AssignedNodesOptions,
    ) -> Result<Vec<Value<'js>>> {
        assigned_nodes(&ctx, self.handle.get().0, &options)?
            .into_iter()
            .map(|node| wrap_node(&ctx, node))
            .collect()
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#dom-slot-assignedelements
    fn assigned_elements(
        &self,
        ctx: Ctx<'js>,
        options: html_slot_element_generated::AssignedNodesOptions,
    ) -> Result<Vec<Value<'js>>> {
        let slot = self.handle.get().0;
        let nodes = assigned_nodes(&ctx, slot, &options)?;
        let owner = world_for_node(&ctx, slot)?;
        nodes
            .into_iter()
            .filter(|node| {
                owner.borrow().document(*node).is_some_and(|parsed| {
                    parsed
                        .document
                        .base
                        .get_node(node.node)
                        .is_some_and(blitz_dom::Node::is_element)
                })
            })
            .map(|node| wrap_node(&ctx, node))
            .collect()
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#dom-slot-assign
    fn assign(
        &self,
        ctx: Ctx<'js>,
        nodes: Vec<html_slot_element_generated::ElementOrText>,
    ) -> Result<()> {
        use html_slot_element_generated::ElementOrText;
        let nodes: Vec<_> = nodes
            .into_iter()
            .filter_map(|node| match node {
                ElementOrText::Element(host::NodeReference::Tree(id))
                | ElementOrText::Text(host::NodeReference::Tree(id)) => Some(id),
                ElementOrText::Element(host::NodeReference::Attribute { .. })
                | ElementOrText::Text(host::NodeReference::Attribute { .. }) => None,
            })
            .collect();
        world(&ctx)?
            .borrow()
            .runtime
            .documents
            .borrow_mut()
            .assign_slot_nodes(self.handle.get().0, &nodes);
        schedule_mutation_delivery(&ctx)
    }
}

impl<'js> html_pre_element_generated::HTMLPreElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/obsolete.html#dom-pre-width
    fn get_width(&self, ctx: &Ctx<'js>) -> Result<i32> {
        Ok(content_attr(ctx, self.handle.get().0, "width")
            .as_deref()
            .and_then(crate::dom::parse::parse_integer)
            .unwrap_or(0))
    }

    // https://html.spec.whatwg.org/multipage/obsolete.html#dom-pre-width
    fn set_width(&self, ctx: &Ctx<'js>, value: i32) -> Result<()> {
        set_attribute_sync(ctx, self.handle.get().0, "width", &value.to_string())
    }
}

impl<'js> html_base_element_generated::HTMLBaseElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/semantics.html#dom-base-href
    fn get_href(&self, ctx: &Ctx<'js>) -> Result<crate::dom_string::DomString> {
        let present = world_for_node(ctx, self.handle.get().0)
            .ok()
            .and_then(|owner| {
                owner.borrow().with_document(self.handle.get().0, |parsed| {
                    attr(&parsed.document.base, self.handle.get().0.node, "href").is_some()
                })
            })
            .unwrap_or(false);
        if present {
            host::reflect_url_string(ctx, self.handle.get().0, "href")
        } else {
            Ok(document_base_url_string(ctx, self.handle.get().0).into())
        }
    }
}

// https://html.spec.whatwg.org/multipage/text-level-semantics.html#the-a-element
impl<'js> html_anchor_element_generated::HTMLAnchorElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/text-level-semantics.html#dom-a-rellist
    fn get_rel_list(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.token_list(ctx, SameObject::RelList, markup5ever::local_name!("rel"))
    }

    // https://html.spec.whatwg.org/multipage/text-level-semantics.html#dom-a-text
    fn get_text(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        match self.text_content(ctx)? {
            Some(text) => Ok(text),
            None => rquickjs::String::from_str(ctx.clone(), ""),
        }
    }

    // https://html.spec.whatwg.org/multipage/text-level-semantics.html#dom-a-text
    fn set_text(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        self.set_text_content(ctx, Some(value))
    }
}

impl<'js> html_area_element_generated::HTMLAreaElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/image-maps.html#dom-area-rellist
    fn get_rel_list(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.token_list(ctx, SameObject::RelList, markup5ever::local_name!("rel"))
    }
}

impl<'js> html_source_element_generated::HTMLSourceElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/embedded-content.html#dom-source-width
    fn get_width(&self, ctx: &Ctx<'js>) -> Result<usize> {
        Ok(usize::try_from(reflect_ulong(
            content_attr(ctx, self.handle.get().0, "width").as_deref(),
            0,
        ))
        .unwrap_or(usize::MAX))
    }

    // https://html.spec.whatwg.org/multipage/embedded-content.html#dom-source-width
    fn set_width(&self, ctx: &Ctx<'js>, value: u32) -> Result<()> {
        host::reflect_set_ulong_defaulting(ctx, self.handle.get().0, "width", value, 0)
    }

    // https://html.spec.whatwg.org/multipage/embedded-content.html#dom-source-height
    fn get_height(&self, ctx: &Ctx<'js>) -> Result<usize> {
        Ok(usize::try_from(reflect_ulong(
            content_attr(ctx, self.handle.get().0, "height").as_deref(),
            0,
        ))
        .unwrap_or(usize::MAX))
    }

    // https://html.spec.whatwg.org/multipage/embedded-content.html#dom-source-height
    fn set_height(&self, ctx: &Ctx<'js>, value: u32) -> Result<()> {
        host::reflect_set_ulong_defaulting(ctx, self.handle.get().0, "height", value, 0)
    }
}

impl<'js> html_link_element_generated::HTMLLinkElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/semantics.html#dom-link-rellist
    fn get_rel_list(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.token_list(ctx, SameObject::RelList, markup5ever::local_name!("rel"))
    }

    // https://html.spec.whatwg.org/multipage/semantics.html#dom-link-sizes
    fn get_sizes(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.token_list(ctx, SameObject::Sizes, markup5ever::local_name!("sizes"))
    }

    // https://html.spec.whatwg.org/multipage/semantics.html#dom-link-crossorigin
    fn get_cross_origin(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        reflect_cross_origin(ctx, self.handle.get().0)
    }

    // https://html.spec.whatwg.org/multipage/semantics.html#dom-link-crossorigin
    fn set_cross_origin(&self, ctx: &Ctx<'js>, value: Option<rquickjs::String<'js>>) -> Result<()> {
        set_cross_origin(ctx, self.handle.get().0, value)
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#blocking-attributes
    fn get_blocking(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.token_list(
            ctx,
            SameObject::Blocking,
            markup5ever::local_name!("blocking"),
        )
    }
}

impl<'js> html_style_element_generated::HTMLStyleElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#blocking-attributes
    fn get_blocking(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.token_list(
            ctx,
            SameObject::Blocking,
            markup5ever::local_name!("blocking"),
        )
    }
}

impl<'js> html_dialog_element_generated::HTMLDialogElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/interactive-elements.html#the-dialog-element:dom-dialog-returnvalue
    fn get_return_value(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        let value = super::dialog::return_value(ctx, self.handle.get().0)?;
        rquickjs::String::from_str(ctx.clone(), &value.to_string_lossy())
    }

    // https://html.spec.whatwg.org/multipage/interactive-elements.html#the-dialog-element:dom-dialog-returnvalue
    fn set_return_value(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        super::dialog::set_return_value(
            ctx,
            self.handle.get().0,
            crate::dom_string::DomString::from_utf16(value.to_utf16()?),
        )
    }

    // https://html.spec.whatwg.org/multipage/interactive-elements.html#the-dialog-element:dom-dialog-closedby
    fn get_closed_by(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        let state = super::dialog::closed_by(ctx, self.handle.get().0);
        rquickjs::String::from_str(ctx.clone(), state)
    }

    // https://html.spec.whatwg.org/multipage/interactive-elements.html#the-dialog-element:dom-dialog-show
    fn show(&self, ctx: Ctx<'js>) -> Result<()> {
        super::dialog::show(&ctx, self.handle.get().0)
    }

    // https://html.spec.whatwg.org/multipage/interactive-elements.html#the-dialog-element:dom-dialog-close
    fn close(&self, ctx: Ctx<'js>, arg_0: Option<rquickjs::String<'js>>) -> Result<()> {
        let result = arg_0
            .map(|value| {
                value
                    .to_utf16()
                    .map(crate::dom_string::DomString::from_utf16)
            })
            .transpose()?;
        super::dialog::close(&ctx, self.handle.get().0, result)
    }

    // https://html.spec.whatwg.org/multipage/interactive-elements.html#the-dialog-element:dom-dialog-requestclose
    fn request_close(&self, ctx: Ctx<'js>, arg_0: Option<rquickjs::String<'js>>) -> Result<()> {
        let result = arg_0
            .map(|value| {
                value
                    .to_utf16()
                    .map(crate::dom_string::DomString::from_utf16)
            })
            .transpose()?;
        super::dialog::request_close(&ctx, self.handle.get().0, result)
    }
}

impl<'js> html_script_element_generated::HTMLScriptElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/scripting.html#dom-script-async
    fn get_async(&self, ctx: &Ctx<'js>) -> Result<bool> {
        let id = self.handle.get().0;
        if content_attr(ctx, id, "async").is_some() {
            return Ok(true);
        }
        Ok(world_for_node(ctx, id)?.borrow().script_force_async(id))
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#dom-script-async
    fn set_async(&self, ctx: &Ctx<'js>, value: bool) -> Result<()> {
        let id = self.handle.get().0;
        world_for_node(ctx, id)?
            .borrow_mut()
            .clear_script_force_async(id);
        if value {
            set_attribute_sync(ctx, id, "async", "")
        } else {
            host::reflect_set_bool(ctx, id, "async", false)
        }
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#dom-script-crossorigin
    fn get_cross_origin(&self, ctx: &Ctx<'js>) -> Result<Option<rquickjs::String<'js>>> {
        reflect_cross_origin(ctx, self.handle.get().0)
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#dom-script-crossorigin
    fn set_cross_origin(&self, ctx: &Ctx<'js>, value: Option<rquickjs::String<'js>>) -> Result<()> {
        set_cross_origin(ctx, self.handle.get().0, value)
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#blocking-attributes
    fn get_blocking(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.token_list(
            ctx,
            SameObject::Blocking,
            markup5ever::local_name!("blocking"),
        )
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#dom-script-text
    fn get_text(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        // https://html.spec.whatwg.org/multipage/scripting.html#dom-script-text
        let world_rc = world(ctx)?;
        let parsed = world_rc.borrow();
        let text = match parsed.document(self.handle.get().0) {
            Some(parsed) => crate::dom::text::child_text_content(
                &parsed.document.base,
                self.handle.get().0.node,
            ),
            None => String::new(),
        };
        rquickjs::String::from_str(ctx.clone(), &text)
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#dom-script-text
    fn set_text(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        // https://html.spec.whatwg.org/multipage/scripting.html#dom-script-text
        self.set_text_content(ctx, Some(value))
    }
}

impl<'js> html_object_element_generated::HTMLObjectElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/forms.html#dom-fae-form
    fn get_form(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.form(ctx.clone())
    }

    // https://html.spec.whatwg.org/multipage/obsolete.html#dom-object-hspace
    fn get_hspace(&self, ctx: &Ctx<'js>) -> Result<usize> {
        Ok(usize::try_from(reflect_ulong(
            content_attr(ctx, self.handle.get().0, "hspace").as_deref(),
            0,
        ))
        .unwrap_or(usize::MAX))
    }

    // https://html.spec.whatwg.org/multipage/obsolete.html#dom-object-hspace
    fn set_hspace(&self, ctx: &Ctx<'js>, value: u32) -> Result<()> {
        host::reflect_set_ulong_defaulting(ctx, self.handle.get().0, "hspace", value, 0)
    }

    // https://html.spec.whatwg.org/multipage/obsolete.html#dom-object-vspace
    fn get_vspace(&self, ctx: &Ctx<'js>) -> Result<usize> {
        Ok(usize::try_from(reflect_ulong(
            content_attr(ctx, self.handle.get().0, "vspace").as_deref(),
            0,
        ))
        .unwrap_or(usize::MAX))
    }

    // https://html.spec.whatwg.org/multipage/obsolete.html#dom-object-vspace
    fn set_vspace(&self, ctx: &Ctx<'js>, value: u32) -> Result<()> {
        host::reflect_set_ulong_defaulting(ctx, self.handle.get().0, "vspace", value, 0)
    }

    // https://html.spec.whatwg.org/multipage/obsolete.html#dom-object-codebase
    fn get_code_base(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        let resolved: crate::dom_string::DomString =
            host::reflect_url_string(ctx, self.handle.get().0, "codebase")?;
        rquickjs::String::from_utf16(ctx.clone(), &resolved.units())
    }

    // https://html.spec.whatwg.org/multipage/obsolete.html#dom-object-codebase
    fn set_code_base(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        set_attribute_sync(ctx, self.handle.get().0, "codebase", &value.to_string()?)
    }
}

impl JsNode {
    // https://dom.spec.whatwg.org/#dom-document-title
    pub(super) fn title<'js>(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        let world = world(ctx)?;
        let parsed = world.borrow();
        let Some(parsed) = parsed.document(self.handle.get().0) else {
            return rquickjs::String::from_str(ctx.clone(), "");
        };
        match document_title_element(&parsed) {
            // https://html.spec.whatwg.org/multipage/dom.html#dom-document-title
            Some(title) => dom_string(
                ctx,
                &parsed
                    .document
                    .descendant_dom_text(title.node)
                    .strip_and_collapse_ascii_whitespace(),
            ),
            None => rquickjs::String::from_str(ctx.clone(), ""),
        }
    }

    pub(super) fn set_title(&self, ctx: &Ctx<'_>, value: WebIdlCodeUnits) -> Result<()> {
        let exact = value.0;
        let text = exact.to_string_lossy().into_owned();
        let world = world(ctx)?;
        let world = world.borrow();
        let Some(mut parsed) = world.document_mut(self.handle.get().0) else {
            return Ok(());
        };
        let document = parsed.id;
        let Some(element) =
            crate::dom::namespaces::document_element_of(&parsed.document, self.handle.get().0)
        else {
            return Ok(());
        };
        let svg_root = element_is_svg_svg(&parsed.document, element.node);
        let html_document = matches!(parsed.content_type, "text/html" | "application/xhtml+xml");
        // https://html.spec.whatwg.org/multipage/dom.html#dom-document-title
        if !html_document && !svg_root {
            return Ok(());
        }
        let title = match document_title_element(&parsed) {
            Some(title) => title,
            None if svg_root => {
                let name = QualName::new(None, markup5ever::ns!(svg), LocalName::from("title"));
                let title = parsed
                    .document
                    .base
                    .mutate()
                    .create_element(name, Vec::new());
                let title = NodeId {
                    document,
                    node: title,
                };
                let reference = parsed
                    .document
                    .base
                    .get_node(element.node)
                    .and_then(|node| node.children.first().copied())
                    .map(|node| NodeId { document, node });
                insert_parsed(&mut parsed, element, title, reference);
                title
            }
            None if html_document => {
                let Some(head) = document_head_element(&parsed, element) else {
                    return Ok(());
                };
                let name = QualName::new(None, html_namespace(), LocalName::from("title"));
                let title = parsed
                    .document
                    .base
                    .mutate()
                    .create_element(name, Vec::new());
                let title = NodeId {
                    document,
                    node: title,
                };
                insert_parsed(&mut parsed, head, title, None);
                title
            }
            None => return Ok(()),
        };
        let added = if text.is_empty() {
            Vec::new()
        } else {
            let text = parsed.document.create_text(&exact);
            vec![NodeId {
                document: parsed.id,
                node: text,
            }]
        };
        let iframes = replace_all_journaled(&mut parsed, title, added);
        drop(parsed);
        drop(world);
        destroy_child_navigables(ctx, &iframes)?;
        schedule_mutation_delivery(ctx)
    }
}

// https://html.spec.whatwg.org/multipage/dom.html#the-title-element
fn document_title_element(parsed: &crate::Parsed) -> Option<NodeId> {
    let base = &parsed.document.base;
    let root = base.root_node().id;
    let document_element = base.get_node(root).and_then(|node| {
        node.children
            .iter()
            .copied()
            .find(|child| base.get_node(*child).is_some_and(is_element_node))
    });
    if document_element.is_some_and(|id| element_is_svg_svg(&parsed.document, id)) {
        return base
            .get_node(document_element?)
            .and_then(|node| {
                node.children.iter().copied().find(|child| {
                    base.get_node(*child)
                        .and_then(|node| node.data.downcast_element())
                        .is_some_and(|data| {
                            data.name.ns == markup5ever::ns!(svg)
                                && data.name.local.as_str() == "title"
                        })
                })
            })
            .map(|node| NodeId {
                document: parsed.id,
                node,
            });
    }
    let mut stack: Vec<_> = base
        .get_node(root)
        .map_or_default(|node| node.children.iter().rev().copied().collect());
    while let Some(id) = stack.pop() {
        let Some(node) = base.get_node(id) else {
            continue;
        };
        if let Some(data) = node.data.downcast_element()
            && data.name.ns == markup5ever::ns!(html)
            && data.name.local.as_str() == "title"
        {
            return Some(NodeId {
                document: parsed.id,
                node: id,
            });
        }
        stack.extend(node.children.iter().rev().copied());
    }
    None
}

fn is_element_node(node: &blitz_dom::Node) -> bool {
    node.data.downcast_element().is_some()
}

fn element_is_svg_svg(
    document: &crate::documents::BlitzDocument,
    node: blitz_traits::node_id::NodeId,
) -> bool {
    document
        .base
        .get_node(node)
        .and_then(|node| node.data.downcast_element())
        .is_some_and(|data| {
            data.name.ns == markup5ever::ns!(svg) && data.name.local.as_str() == "svg"
        })
}

fn document_head_element(parsed: &crate::Parsed, document_element: NodeId) -> Option<NodeId> {
    let base = &parsed.document.base;
    base.get_node(document_element.node)
        .and_then(|node| {
            node.children.iter().copied().find(|child| {
                base.get_node(*child)
                    .and_then(|node| node.data.downcast_element())
                    .is_some_and(|data| {
                        data.name.ns == markup5ever::ns!(html) && data.name.local.as_str() == "head"
                    })
            })
        })
        .map(|node| NodeId {
            document: parsed.id,
            node,
        })
}
pub(super) fn install(ctx: &Ctx<'_>) -> Result<()> {
    html_anchor_element_generated::install(ctx)?;
    html_area_element_generated::install(ctx)?;
    html_base_element_generated::install(ctx)?;
    html_body_element_generated::install(ctx)?;
    htmlbr_element_generated::install(ctx)?;
    html_data_element_generated::install(ctx)?;
    html_details_element_generated::install(ctx)?;
    html_dialog_element_generated::install(ctx)?;
    html_directory_element_generated::install(ctx)?;
    html_div_element_generated::install(ctx)?;
    htmld_list_element_generated::install(ctx)?;
    html_embed_element_generated::install(ctx)?;
    html_font_element_generated::install(ctx)?;
    html_frame_set_element_generated::install(ctx)?;
    html_head_element_generated::install(ctx)?;
    html_heading_element_generated::install(ctx)?;
    htmlhr_element_generated::install(ctx)?;
    html_html_element_generated::install(ctx)?;
    htmlli_element_generated::install(ctx)?;
    html_link_element_generated::install(ctx)?;
    html_map_element_generated::install(ctx)?;
    html_menu_element_generated::install(ctx)?;
    html_meta_element_generated::install(ctx)?;
    html_mod_element_generated::install(ctx)?;
    html_object_element_generated::install(ctx)?;
    htmlo_list_element_generated::install(ctx)?;
    html_paragraph_element_generated::install(ctx)?;
    html_param_element_generated::install(ctx)?;
    html_picture_element_generated::install(ctx)?;
    html_pre_element_generated::install(ctx)?;
    html_quote_element_generated::install(ctx)?;
    html_script_element_generated::install(ctx)?;
    html_selected_content_element_generated::install(ctx)?;
    html_slot_element_generated::install(ctx)?;
    html_source_element_generated::install(ctx)?;
    html_span_element_generated::install(ctx)?;
    html_style_element_generated::install(ctx)?;
    html_time_element_generated::install(ctx)?;
    html_title_element_generated::install(ctx)?;
    html_track_element_generated::install(ctx)?;
    htmlu_list_element_generated::install(ctx)?;
    Ok(())
}
