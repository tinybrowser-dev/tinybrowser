use super::super::{
    CollectionKind, JsImplementation, LegacyNullString, NodeContext, OptString, WebIdlCodeUnits,
    WebIdlString, attr_wrapper, child_value, deref_weak, destroy_child_navigables,
    document_base_url_string, document_is_html, document_is_html_content, document_url_string,
    element_at_point_ctx, elements_at_point, elements_by_tag, find_element_by_id,
    fixup_focus_after_removal, host, host_node_id, import_attr, is_main_document, live_collection,
    make_weak, new_detached_attr, node_is_shadow_root, realm_window, schedule_mutation_delivery,
    set_attribute_sync, throw_dom, throw_dom_error, valid_attribute_local_name,
    valid_element_local_name, validate_and_extract, with_node_data, world, world_for_node,
    wrap_new_document_in_world, wrap_node,
};
use crate::dom::adoption::{ImportSnapshot, ShadowRoots, import_snapshot, materialize_import};
use rquickjs::function::Rest;

use std::cell::RefCell;
use std::rc::Rc;

use blitz_dom::{CustomElementRegistry, NodeData};
use markup5ever::{LocalName, Namespace, QualName};

use rquickjs::{Ctx, Exception, Function, Persistent, Result, Value, context::EvalOptions};

use crate::js::bindings::focus::retargeted_focus;
use crate::js::events;
use crate::js::world::World;

use crate::dom::insertion::{
    InsertionStep, collect_html_insertion_steps, collect_nonce_elements, insert_parsed,
    place_journaled, replace_all_journaled, replace_parsed,
};
use crate::dom::tree::{
    BlitzId, NodeId, Sibling, html_namespace, is_connected, is_html_element, qualified_name,
    shadow_root_host, sibling, svg_namespace,
};

use super::super::{adopt_into_document, custom_elements};
use crate::dom::custom_element_registry::Registries;
use crate::js::world::{NodeReference, SameObject};

use crate::ReadyState;

use enumerated::Enumerated as _;

use crate::js::bindings::enumerated::{Dir, reflect_enumerated_keywords};

use super::JsNode;
use super::core::{adopt_node, document_value};
use super::element::{content_attr, is_element_data};
use crate::dom::adoption::CloneDepth;

include!(concat!(env!("OUT_DIR"), "/Document.rs"));
include!(concat!(env!("OUT_DIR"), "/DocumentFragment.rs"));
include!(concat!(env!("OUT_DIR"), "/ShadowRoot.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLTemplateElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLIFrameElement.rs"));
include!(concat!(env!("OUT_DIR"), "/HTMLFrameElement.rs"));

impl<'js> document_generated::Document<'js> for JsNode {
    // https://dom.spec.whatwg.org/#dom-documentorshadowroot-customelementregistry
    fn get_custom_element_registry(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        custom_elements::registry_value(ctx, self.handle.get().0)
    }

    // https://dom.spec.whatwg.org/#dom-document-implementation
    fn get_implementation(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.implementation(ctx)
    }

    // https://dom.spec.whatwg.org/#dom-document-documentelement
    fn get_document_element(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.document_element(ctx)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-body
    fn get_body(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.body(ctx)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-embeds
    fn get_embeds(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.get_embeds(ctx)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-plugins
    fn get_plugins(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.get_plugins(ctx)
    }

    // https://drafts.csswg.org/cssom-view/#dom-document-scrollingelement
    fn get_scrolling_element(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.scrolling_element(ctx)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-body
    fn set_body(&self, ctx: &Ctx<'js>, value: Value<'js>) -> Result<()> {
        self.set_body(ctx, value)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-head
    fn get_head(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.head(ctx)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-currentscript
    fn get_current_script(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.current_script(ctx)
    }

    // https://dom.spec.whatwg.org/#dom-document-doctype
    fn get_doctype(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        Ok(self.doctype(ctx))
    }

    // https://dom.spec.whatwg.org/#dom-document-documenturi
    fn get_document_uri(&self, ctx: &Ctx<'js>) -> Result<crate::dom_string::DomString> {
        self.get_url(ctx)
    }

    // https://dom.spec.whatwg.org/#dom-document-url
    fn get_url(&self, ctx: &Ctx<'js>) -> Result<crate::dom_string::DomString> {
        Ok(self.url(ctx))
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#dom-document-domain
    fn get_domain(&self, ctx: &Ctx<'js>) -> Result<crate::dom_string::DomString> {
        Ok(self.domain_string(ctx).into())
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#dom-document-domain
    fn set_domain(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        self.set_document_domain(ctx, value.to_string()?)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-referrer
    fn get_referrer(&self, ctx: &Ctx<'js>) -> Result<crate::dom_string::DomString> {
        Ok(
            crate::js::bindings::document::document_referrer_string(ctx, self.handle.get().0)
                .into(),
        )
    }

    // https://dom.spec.whatwg.org/#dom-document-compatmode
    fn get_compat_mode(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        let mode = self.compat_mode(ctx)?;
        rquickjs::String::from_str(ctx.clone(), &mode)
    }

    // https://encoding.spec.whatwg.org/#dom-document-characterset
    fn get_character_set(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        rquickjs::String::from_str(ctx.clone(), self.character_set(ctx))
    }

    // https://encoding.spec.whatwg.org/#dom-document-charset
    fn get_charset(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        self.get_character_set(ctx)
    }

    // https://encoding.spec.whatwg.org/#dom-document-inputencoding
    fn get_input_encoding(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        self.get_character_set(ctx)
    }

    // https://dom.spec.whatwg.org/#dom-document-contenttype
    fn get_content_type(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        let content_type = self.content_type(ctx)?;
        rquickjs::String::from_str(ctx.clone(), content_type)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-readystate
    fn get_ready_state(&self, ctx: &Ctx<'js>) -> Result<document_generated::DocumentReadyState> {
        Ok(match self.ready_state(ctx)?.as_str() {
            "interactive" => document_generated::DocumentReadyState::Interactive,
            "complete" => document_generated::DocumentReadyState::Complete,
            _ => document_generated::DocumentReadyState::Loading,
        })
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-document-defaultview
    fn get_default_view(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.default_view(ctx)
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-document-location
    fn get_location(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.location(ctx)
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#dom-document-hasfocus
    fn has_focus(&self, ctx: Ctx<'js>) -> Result<bool> {
        Ok(self.has_focus(&ctx))
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#dom-document-hidden
    fn get_hidden(&self, ctx: &Ctx<'js>) -> Result<bool> {
        Ok(page_hidden(ctx))
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#dom-document-visibilitystate
    fn get_visibility_state(
        &self,
        ctx: &Ctx<'js>,
    ) -> Result<document_generated::DocumentVisibilityState> {
        Ok(if page_hidden(ctx) {
            document_generated::DocumentVisibilityState::Hidden
        } else {
            document_generated::DocumentVisibilityState::Visible
        })
    }

    // https://dom.spec.whatwg.org/#dom-document-activeelement
    fn get_active_element(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.active_element(ctx)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-title
    fn get_title(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        self.title(ctx)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-title
    fn set_title(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        self.set_title(
            ctx,
            WebIdlCodeUnits(crate::dom_string::DomString::from_utf16(value.to_utf16()?)),
        )
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-dir
    fn get_dir(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        let owner = world_for_node(ctx, self.handle.get().0)?;
        let value = owner
            .borrow()
            .document(self.handle.get().0)
            .and_then(|parsed| document_first_child(&parsed, is_element_data))
            .and_then(|element| content_attr(ctx, element, "dir"));
        rquickjs::String::from_str(
            ctx.clone(),
            reflect_enumerated_keywords(value.as_deref(), Dir::KEYWORD_STRS, None, None)
                .unwrap_or(""),
        )
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-dir
    fn set_dir(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        let owner = world_for_node(ctx, self.handle.get().0)?;
        let element = owner
            .borrow()
            .document(self.handle.get().0)
            .and_then(|parsed| document_first_child(&parsed, is_element_data));
        if let Some(element) = element {
            set_attribute_sync(ctx, element, "dir", &value.to_string()?)?;
        }
        Ok(())
    }

    // https://html.spec.whatwg.org/multipage/obsolete.html#dom-document-bgcolor
    fn get_fg_color(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        document_body_attr(ctx, self.handle.get().0, "text")
    }

    // https://html.spec.whatwg.org/multipage/obsolete.html#dom-document-bgcolor
    fn set_fg_color(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        set_document_body_attr(ctx, self.handle.get().0, "text", &value.to_string()?)
    }

    // https://html.spec.whatwg.org/multipage/obsolete.html#dom-document-bgcolor
    fn get_link_color(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        document_body_attr(ctx, self.handle.get().0, "link")
    }

    // https://html.spec.whatwg.org/multipage/obsolete.html#dom-document-bgcolor
    fn set_link_color(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        set_document_body_attr(ctx, self.handle.get().0, "link", &value.to_string()?)
    }

    // https://html.spec.whatwg.org/multipage/obsolete.html#dom-document-bgcolor
    fn get_vlink_color(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        document_body_attr(ctx, self.handle.get().0, "vlink")
    }

    // https://html.spec.whatwg.org/multipage/obsolete.html#dom-document-bgcolor
    fn set_vlink_color(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        set_document_body_attr(ctx, self.handle.get().0, "vlink", &value.to_string()?)
    }

    // https://html.spec.whatwg.org/multipage/obsolete.html#dom-document-bgcolor
    fn get_alink_color(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        document_body_attr(ctx, self.handle.get().0, "alink")
    }

    // https://html.spec.whatwg.org/multipage/obsolete.html#dom-document-bgcolor
    fn set_alink_color(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        set_document_body_attr(ctx, self.handle.get().0, "alink", &value.to_string()?)
    }

    // https://html.spec.whatwg.org/multipage/obsolete.html#dom-document-bgcolor
    fn get_bg_color(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        document_body_attr(ctx, self.handle.get().0, "bgcolor")
    }

    // https://html.spec.whatwg.org/multipage/obsolete.html#dom-document-bgcolor
    fn set_bg_color(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        set_document_body_attr(ctx, self.handle.get().0, "bgcolor", &value.to_string()?)
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-document-write
    fn write(&self, ctx: Ctx<'js>, arg_0: Vec<rquickjs::String<'js>>) -> Result<()> {
        let mut text = Vec::with_capacity(arg_0.len());
        for part in arg_0 {
            text.push(WebIdlString(part.to_string()?));
        }
        self.write(ctx, text)
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-document-writeln
    fn writeln(&self, ctx: Ctx<'js>, arg_0: Vec<rquickjs::String<'js>>) -> Result<()> {
        let mut text = Vec::with_capacity(arg_0.len());
        for part in arg_0 {
            text.push(WebIdlString(part.to_string()?));
        }
        self.writeln(ctx, text)
    }

    // https://dom.spec.whatwg.org/#dom-document-getelementsbyclassname
    fn get_elements_by_class_name(
        &self,
        ctx: Ctx<'js>,
        arg_0: rquickjs::String<'js>,
    ) -> Result<Value<'js>> {
        self.get_elements_by_class_name(ctx, WebIdlString(arg_0.to_string()?))
    }

    // https://dom.spec.whatwg.org/#dom-document-createevent
    fn create_event(&self, ctx: Ctx<'js>, arg_0: rquickjs::String<'js>) -> Result<Value<'js>> {
        let interface = arg_0.to_string()?;
        events::create_event(&ctx, &interface)
    }

    // https://dom.spec.whatwg.org/#dom-document-createelement
    fn create_element(
        &self,
        ctx: Ctx<'js>,
        arg_0: rquickjs::String<'js>,
        options: document_generated::DOMStringOrElementCreationOptions,
    ) -> Result<Value<'js>> {
        let document = self.handle.get().0;
        let name = html_element_name(&ctx, document, &arg_0.to_string()?)?;
        let (is, registry) = flatten_creation_options(&ctx, document, options)?;
        custom_elements::create_element(&ctx, document, name, is, registry)
    }

    // https://dom.spec.whatwg.org/#dom-document-createelementns
    fn create_element_ns(
        &self,
        ctx: Ctx<'js>,
        arg_0: Option<rquickjs::String<'js>>,
        arg_1: rquickjs::String<'js>,
        options: document_generated::DOMStringOrElementCreationOptions,
    ) -> Result<Value<'js>> {
        let document = self.handle.get().0;
        // https://dom.spec.whatwg.org/#internal-createelementns-steps
        let name = validate_and_extract(
            &ctx,
            arg_0.map(|name| name.to_string()).transpose()?.as_deref(),
            &arg_1.to_string()?,
            NodeContext::Element,
        )?;
        let (is, registry) = flatten_creation_options(&ctx, document, options)?;
        custom_elements::create_element(&ctx, document, name, is, registry)
    }

    // https://dom.spec.whatwg.org/#dom-document-createtextnode
    fn create_text_node(&self, ctx: Ctx<'js>, arg_0: rquickjs::String<'js>) -> Result<Value<'js>> {
        self.create_text_node(
            ctx,
            WebIdlCodeUnits(crate::dom_string::DomString::from_utf16(arg_0.to_utf16()?)),
        )
    }

    // https://dom.spec.whatwg.org/#dom-document-createcomment
    fn create_comment(&self, ctx: Ctx<'js>, arg_0: rquickjs::String<'js>) -> Result<Value<'js>> {
        self.create_comment(
            ctx,
            WebIdlCodeUnits(crate::dom_string::DomString::from_utf16(arg_0.to_utf16()?)),
        )
    }

    // https://dom.spec.whatwg.org/#dom-document-createprocessinginstruction
    fn create_processing_instruction(
        &self,
        ctx: Ctx<'js>,
        arg_0: rquickjs::String<'js>,
        arg_1: rquickjs::String<'js>,
    ) -> Result<Value<'js>> {
        self.create_processing_instruction(
            ctx,
            WebIdlString(arg_0.to_string()?),
            WebIdlCodeUnits(crate::dom_string::DomString::from_utf16(arg_1.to_utf16()?)),
        )
    }

    // https://dom.spec.whatwg.org/#dom-document-createcdatasection
    fn create_cdata_section(
        &self,
        ctx: Ctx<'js>,
        arg_0: rquickjs::String<'js>,
    ) -> Result<Value<'js>> {
        self.create_cdata_section(
            ctx,
            WebIdlCodeUnits(crate::dom_string::DomString::from_utf16(arg_0.to_utf16()?)),
        )
    }

    // https://dom.spec.whatwg.org/#dom-document-createattribute
    fn create_attribute(&self, ctx: Ctx<'js>, arg_0: rquickjs::String<'js>) -> Result<Value<'js>> {
        self.create_attribute(ctx, WebIdlString(arg_0.to_string()?))
    }

    // https://dom.spec.whatwg.org/#dom-document-createattributens
    fn create_attribute_ns(
        &self,
        ctx: Ctx<'js>,
        arg_0: Option<rquickjs::String<'js>>,
        arg_1: rquickjs::String<'js>,
    ) -> Result<Value<'js>> {
        self.create_attribute_ns(
            ctx,
            OptString(arg_0.map(|name| name.to_string()).transpose()?),
            WebIdlString(arg_1.to_string()?),
        )
    }

    // https://dom.spec.whatwg.org/#dom-document-createdocumentfragment
    fn create_document_fragment(&self, ctx: Ctx<'js>) -> Result<Value<'js>> {
        self.create_document_fragment(ctx)
    }

    // https://dom.spec.whatwg.org/#dom-document-createrange
    fn create_range(&self, ctx: Ctx<'js>) -> Result<Value<'js>> {
        super::super::range::create_range_value(&ctx, self.handle.get().0)
    }

    // https://dom.spec.whatwg.org/#dom-document-importnode
    fn import_node(
        &self,
        ctx: Ctx<'js>,
        arg_0: NodeReference,
        arg_1: document_generated::BooleanOrImportNodeOptions,
    ) -> Result<Value<'js>> {
        let (deep, registry) = match arg_1 {
            document_generated::BooleanOrImportNodeOptions::Boolean(deep) => (deep, None),
            document_generated::BooleanOrImportNodeOptions::ImportNodeOptions(options) => {
                let registry = options
                    .custom_element_registry
                    .map(|registry| {
                        custom_elements::requested_registry(&ctx, self.handle.get().0, &registry)
                    })
                    .transpose()?;
                (!options.self_only, registry)
            }
        };
        match arg_0 {
            NodeReference::Tree(id) => self.import_node(ctx, id, deep, registry),
            NodeReference::Attribute { scope, id } => {
                import_attr(&ctx, self.handle.get().0, scope, id)
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-document-open
    fn open(
        &self,
        ctx: Ctx<'js>,
        _arg_0: Option<rquickjs::String<'js>>,
        _arg_1: Option<rquickjs::String<'js>>,
    ) -> Result<Value<'js>> {
        self.open_document(ctx)
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-document-close
    fn close(&self, ctx: Ctx<'js>) -> Result<()> {
        self.close_document(ctx)
    }

    // https://dom.spec.whatwg.org/#dom-nonelementparentnode-getelementbyid
    fn get_element_by_id(&self, ctx: Ctx<'js>, arg_0: rquickjs::String<'js>) -> Result<Value<'js>> {
        self.get_element_by_id(ctx, WebIdlString(arg_0.to_string()?))
    }

    // https://dom.spec.whatwg.org/#dom-document-getelementsbytagname
    fn get_elements_by_tag_name(
        &self,
        ctx: Ctx<'js>,
        arg_0: rquickjs::String<'js>,
    ) -> Result<Value<'js>> {
        self.get_elements_by_tag_name(ctx, WebIdlString(arg_0.to_string()?))
    }

    // https://dom.spec.whatwg.org/#dom-document-getelementsbytagnamens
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

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-getelementsbyname
    fn get_elements_by_name(
        &self,
        ctx: Ctx<'js>,
        arg_0: rquickjs::String<'js>,
    ) -> Result<Value<'js>> {
        self.get_elements_by_name(ctx, WebIdlString(arg_0.to_string()?))
    }

    // https://drafts.csswg.org/cssom-view/#dom-document-elementfrompoint
    fn element_from_point(&self, ctx: Ctx<'js>, arg_0: f64, arg_1: f64) -> Result<Value<'js>> {
        self.element_from_point(ctx, arg_0, arg_1)
    }

    // https://drafts.csswg.org/cssom-view/#dom-document-elementsfrompoint
    fn elements_from_point(
        &self,
        ctx: Ctx<'js>,
        arg_0: f64,
        arg_1: f64,
    ) -> Result<Vec<Value<'js>>> {
        self.elements_from_point(ctx, arg_0, arg_1)
    }

    // https://dom.spec.whatwg.org/#dom-document-adoptnode
    fn adopt_node(&self, ctx: Ctx<'js>, arg_0: host::NodeReference) -> Result<Value<'js>> {
        self.adopt_node(ctx, arg_0)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-scripts
    fn get_scripts(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.get_scripts(ctx)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-links
    fn get_links(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.get_links(ctx)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-images
    fn get_images(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.get_images(ctx)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-forms
    fn get_forms(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.get_forms(ctx)
    }

    // https://dom.spec.whatwg.org/#dom-xpathevaluatorbase-createexpression
    fn create_expression(
        &self,
        ctx: Ctx<'js>,
        expression: rquickjs::String<'js>,
        resolver: Value<'js>,
    ) -> Result<Value<'js>> {
        crate::js::bindings::xpath::create_expression(&ctx, expression, resolver)
    }

    // https://dom.spec.whatwg.org/#dom-xpathevaluatorbase-creatensresolver
    fn create_ns_resolver(
        &self,
        ctx: Ctx<'js>,
        node: crate::js::bindings::host::NodeReference,
    ) -> Result<Value<'js>> {
        crate::js::bindings::xpath::create_ns_resolver(&ctx, node)
    }

    // https://dom.spec.whatwg.org/#dom-xpathevaluatorbase-evaluate
    fn evaluate(
        &self,
        ctx: Ctx<'js>,
        expression: rquickjs::String<'js>,
        context_node: crate::js::bindings::host::NodeReference,
        resolver: Value<'js>,
        result_type: u16,
        result: Value<'js>,
    ) -> Result<Value<'js>> {
        crate::js::bindings::xpath::evaluate_expression(
            &ctx,
            expression,
            context_node,
            resolver,
            result_type,
            result,
        )
    }
}

impl<'js> document_fragment_generated::DocumentFragment<'js> for JsNode {
    // https://dom.spec.whatwg.org/#dom-nonelementparentnode-getelementbyid
    fn get_element_by_id(&self, ctx: Ctx<'js>, id: rquickjs::String<'js>) -> Result<Value<'js>> {
        element_by_id(&ctx, self.handle.get().0, &id.to_string()?)
    }
}

impl<'js> shadow_root_generated::ShadowRoot<'js> for JsNode {
    // https://dom.spec.whatwg.org/#dom-shadowroot-host
    fn get_host(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.host(ctx)
    }

    // https://dom.spec.whatwg.org/#dom-documentorshadowroot-customelementregistry
    fn get_custom_element_registry(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        custom_elements::registry_value(ctx, self.handle.get().0)
    }

    // https://dom.spec.whatwg.org/#dom-shadowroot-mode
    fn get_mode(&self, ctx: &Ctx<'js>) -> Result<shadow_root_generated::ShadowRootMode> {
        Ok(if self.shadow_root_init(ctx)?.closed {
            shadow_root_generated::ShadowRootMode::Closed
        } else {
            shadow_root_generated::ShadowRootMode::Open
        })
    }

    // https://dom.spec.whatwg.org/#dom-shadowroot-delegatesfocus
    fn get_delegates_focus(&self, ctx: &Ctx<'js>) -> Result<bool> {
        Ok(self.shadow_root_init(ctx)?.delegates_focus)
    }

    // https://dom.spec.whatwg.org/#dom-shadowroot-serializable
    fn get_serializable(&self, ctx: &Ctx<'js>) -> Result<bool> {
        Ok(self.shadow_root_init(ctx)?.serializable)
    }

    // https://dom.spec.whatwg.org/#dom-shadowroot-slotassignment
    fn get_slot_assignment(
        &self,
        ctx: &Ctx<'js>,
    ) -> Result<shadow_root_generated::SlotAssignmentMode> {
        Ok(if self.shadow_root_init(ctx)?.manual_slot_assignment {
            shadow_root_generated::SlotAssignmentMode::Manual
        } else {
            shadow_root_generated::SlotAssignmentMode::Named
        })
    }

    // https://dom.spec.whatwg.org/#dom-shadowroot-clonable
    fn get_clonable(&self, ctx: &Ctx<'js>) -> Result<bool> {
        Ok(self.shadow_root_init(ctx)?.clonable)
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-innerhtml
    fn get_inner_html(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        self.inner_html(ctx)
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-innerhtml
    fn set_inner_html(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        self.set_inner_html(ctx, LegacyNullString(value.to_string()?))
    }

    // https://dom.spec.whatwg.org/#dom-documentorshadowroot-activeelement
    fn get_active_element(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.active_element(ctx)
    }
}

impl<'js> html_template_element_generated::HTMLTemplateElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/scripting.html#dom-template-contents
    fn get_content(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        let owner = world_for_node(ctx, self.handle.get().0)?;
        if let Some((document, fragment)) = owner
            .borrow()
            .document(self.handle.get().0)
            .and_then(|parsed| parsed.document.template_owner(self.handle.get().0.node))
        {
            let fragment = NodeId {
                document,
                node: fragment,
            };
            let fragment = owner
                .borrow()
                .registry()
                .borrow_mut()
                .live_node_id(fragment);
            return wrap_node(ctx, fragment);
        }
        let (snapshots, host_children) = {
            let borrowed = owner.borrow();
            let Some(mut parsed) = borrowed.document_mut(self.handle.get().0) else {
                return Err(Exception::throw_type(ctx, "no document"));
            };
            let fragment = parsed
                .document
                .base
                .mutate()
                .template_contents(self.handle.get().0.node);
            let children = parsed
                .document
                .base
                .get_node(fragment)
                .map_or_default(|node| node.children.iter().copied().collect::<Vec<_>>());
            let snapshots = crate::dom::adoption::snapshot_children(
                &parsed.document,
                self.handle.get().0.document,
                children.iter().copied(),
                ShadowRoots::All,
            );
            (snapshots, children)
        };
        let font = owner.borrow().runtime.font_ctx.clone();
        let mut inert = crate::Parsed::script("text/html", font);
        let fragment = crate::dom::adoption::materialize_children(
            &mut inert.document,
            0,
            &snapshots,
            Registries::Copy,
        )
        .map_err(|err| throw_dom_error(ctx, err))?;
        let root = owner.borrow_mut().add_document(inert);
        // https://dom.spec.whatwg.org/#concept-node-adopt
        owner
            .borrow()
            .registry()
            .borrow_mut()
            .insert_document(root.document_id(), &owner);
        let fragment = NodeId {
            document: root.document,
            node: fragment.node,
        };
        {
            let borrowed = owner.borrow();
            let Some(mut parsed) = borrowed.document_mut(self.handle.get().0) else {
                return Err(Exception::throw_type(ctx, "no document"));
            };
            parsed.document.set_template_owner(
                self.handle.get().0.node,
                fragment.document,
                fragment.node,
            );
            let mut mutator = parsed.document.base.mutate();
            for child in host_children {
                mutator.remove_node(child);
            }
        }
        // https://html.spec.whatwg.org/multipage/scripting.html#template-contents
        if let Some(mut inert) = owner.borrow_mut().document_mut(fragment) {
            inert
                .document
                .set_template_host(self.handle.get().0.document, self.handle.get().0.node);
        }
        wrap_node(ctx, fragment)
    }
}

impl<'js> htmli_frame_element_generated::HTMLIFrameElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#dom-iframe-contentdocument
    fn get_content_document(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.content_document(ctx.clone())
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#dom-iframe-sandbox
    fn get_sandbox(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.sandbox(ctx)
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#dom-iframe-contentwindow
    fn get_content_window(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.content_window(ctx.clone())
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#dom-iframe-srcdoc
    fn get_srcdoc(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        host::reflect_string(ctx, self.handle.get().0, "srcdoc")
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#dom-iframe-srcdoc
    fn set_srcdoc(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        set_attribute_sync(ctx, self.handle.get().0, "srcdoc", &value.to_string()?)
    }

    // https://w3c.github.io/webappsec-cspee/#dom-htmliframeelement-csp
    fn get_csp(&self, ctx: &Ctx<'js>) -> Result<rquickjs::String<'js>> {
        host::reflect_string(ctx, self.handle.get().0, "csp")
    }

    // https://w3c.github.io/webappsec-cspee/#dom-htmliframeelement-csp
    fn set_csp(&self, ctx: &Ctx<'js>, value: rquickjs::String<'js>) -> Result<()> {
        set_attribute_sync(ctx, self.handle.get().0, "csp", &value.to_string()?)
    }
}

impl<'js> html_frame_element_generated::HTMLFrameElement<'js> for JsNode {
    // https://html.spec.whatwg.org/multipage/obsolete.html#dom-frame-contentdocument
    fn get_content_document(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.content_document(ctx.clone())
    }

    // https://html.spec.whatwg.org/multipage/obsolete.html#dom-frame-contentwindow
    fn get_content_window(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.content_window(ctx.clone())
    }
}

impl JsNode {
    // https://html.spec.whatwg.org/multipage/browsers.html#dom-document-domain
    pub(super) fn domain_string(&self, ctx: &Ctx<'_>) -> String {
        let id = self.handle.get().0;
        let Ok(owner) = world_for_node(ctx, id) else {
            return String::new();
        };
        owner.borrow().effective_domain().unwrap_or_default()
    }

    // https://html.spec.whatwg.org/multipage/browsers.html#dom-document-domain
    pub(super) fn set_document_domain(&self, ctx: &Ctx<'_>, value: String) -> Result<()> {
        let id = self.handle.get().0;
        let owner = world_for_node(ctx, id)?;
        let rejection = {
            let world = owner.borrow();
            if !world.is_main_document(id) || !world.has_browsing_context() {
                Some("document.domain is not available on a document without a browsing context.")
            } else if world
                .doc()
                .sandbox
                .contains(crate::protocol::SandboxFlag::DocumentDomain)
            {
                Some("document.domain is not available in a sandboxed document.")
            } else {
                match world.effective_domain() {
                    None => Some("An opaque origin has no domain."),
                    Some(effective) => match registrable_domain_suffix(&value, &effective) {
                        None => Some(
                            "The value is not a registrable domain suffix of the document's domain.",
                        ),
                        Some(domain) => {
                            *world.doc().domain.borrow_mut() = Some(domain);
                            None
                        }
                    },
                }
            }
        };
        match rejection {
            Some(message) => Err(throw_dom(ctx, "SecurityError", message)),
            None => Ok(()),
        }
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#dom-documentorshadowroot-activeelement
    pub(super) fn active_element<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        let tree = self.handle.get().0;
        let world = world(ctx)?;
        let active = world.borrow().active_element(tree.document_id());
        let (candidate, in_shadow_tree) = {
            let world = world.borrow();
            let Some(parsed) = world.document(tree) else {
                return Ok(Value::new_null(ctx.clone()));
            };
            let base = &parsed.document.base;
            let focused = active.filter(|node| is_connected(base, node.node));
            (
                focused.map(|node| retargeted_focus(base, node.node, tree.node)),
                shadow_root_host(base, tree.node).is_some(),
            )
        };
        match candidate {
            Some(Some(node)) => wrap_node(
                ctx,
                NodeId {
                    document: tree.document,
                    node,
                },
            ),
            None if !in_shadow_tree => body_or_document_element(ctx, tree),
            Some(None) | None => Ok(Value::new_null(ctx.clone())),
        }
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-document-defaultview
    pub(super) fn default_view<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-document-defaultview
        let Ok(owner) = world_for_node(ctx, self.handle.get().0) else {
            return Ok(Value::new_null(ctx.clone()));
        };
        if !owner.borrow().is_main_document(self.handle.get().0) {
            return Ok(Value::new_null(ctx.clone()));
        }
        Ok(realm_window(ctx, &owner)?.map_or_else(
            || Value::new_null(ctx.clone()),
            rquickjs::Object::into_value,
        ))
    }

    // https://html.spec.whatwg.org/multipage/interaction.html#dom-document-hasfocus
    pub(super) fn has_focus(&self, ctx: &Ctx<'_>) -> bool {
        world_for_node(ctx, self.handle.get().0).is_ok_and(|world| {
            let world = world.borrow();
            world.is_main_document(self.handle.get().0) && world.has_focus()
        })
    }

    // https://drafts.csswg.org/cssom-view/#dom-document-elementfrompoint
    pub(super) fn element_from_point<'js>(
        &self,
        ctx: Ctx<'js>,
        x: f64,
        y: f64,
    ) -> Result<Value<'js>> {
        // https://drafts.csswg.org/cssom-view/#dom-document-elementfrompoint
        let id = self.handle.get().0;
        if !world_for_node(&ctx, id)?.borrow().is_main_document(id) {
            return Ok(Value::new_null(ctx));
        }
        let Some(node) = element_at_point_ctx(&ctx, id, x, y)? else {
            return Ok(Value::new_null(ctx));
        };
        wrap_node(&ctx, node)
    }

    // https://drafts.csswg.org/cssom-view/#dom-document-elementsfrompoint
    pub(super) fn elements_from_point<'js>(
        &self,
        ctx: Ctx<'js>,
        x: f64,
        y: f64,
    ) -> Result<Vec<Value<'js>>> {
        let id = self.handle.get().0;
        let world = world_for_node(&ctx, id)?;
        if !world.borrow().is_main_document(id) {
            return Ok(Vec::new());
        }
        let nodes = elements_at_point(&world.borrow(), id, x, y);
        nodes
            .into_iter()
            .map(|node| wrap_node(&ctx, node))
            .collect()
    }

    // https://dom.spec.whatwg.org/#dom-document-createelement
    pub(super) fn create_text_node<'js>(
        &self,
        ctx: Ctx<'js>,
        data: WebIdlCodeUnits,
    ) -> Result<Value<'js>> {
        create_node(&ctx, self.handle.get().0, |parsed| {
            parsed.document.create_text(&data.0)
        })
    }

    // https://dom.spec.whatwg.org/#dom-document-createcomment
    pub(super) fn create_comment<'js>(
        &self,
        ctx: Ctx<'js>,
        data: WebIdlCodeUnits,
    ) -> Result<Value<'js>> {
        create_node(&ctx, self.handle.get().0, |parsed| {
            parsed.document.create_comment(&data.0)
        })
    }

    // https://dom.spec.whatwg.org/#dom-document-createprocessinginstruction
    pub(super) fn create_processing_instruction<'js>(
        &self,
        ctx: Ctx<'js>,
        target: WebIdlString,
        data: WebIdlCodeUnits,
    ) -> Result<Value<'js>> {
        if !xml5ever::names::is_name(&target.0) {
            return Err(throw_dom(
                &ctx,
                "InvalidCharacterError",
                "target does not match the XML Name production",
            ));
        }
        if data.0.to_string_lossy().contains("?>") {
            return Err(throw_dom(&ctx, "InvalidCharacterError", "data contains ?>"));
        }
        // https://dom.spec.whatwg.org/#processinginstruction-initialize
        let text = data.0.to_string_lossy().into_owned();
        let target = target.0;
        create_node(&ctx, self.handle.get().0, |parsed| {
            parsed
                .document
                .create_processing_instruction(&target, &text)
        })
    }

    // https://dom.spec.whatwg.org/#dom-document-createcdatasection
    pub(super) fn create_cdata_section<'js>(
        &self,
        ctx: Ctx<'js>,
        data: WebIdlCodeUnits,
    ) -> Result<Value<'js>> {
        // https://dom.spec.whatwg.org/#html-document
        // https://dom.spec.whatwg.org/#dom-document-createcdatasection
        if document_is_html_content(&ctx, self.handle.get().0) {
            return Err(throw_dom(
                &ctx,
                "NotSupportedError",
                "CDATA sections are not supported in HTML documents",
            ));
        }
        if data.0.to_string_lossy().contains("]]>") {
            return Err(throw_dom(
                &ctx,
                "InvalidCharacterError",
                "data contains ]]>",
            ));
        }
        let text = data.0.to_string_lossy().into_owned();
        create_node(&ctx, self.handle.get().0, |parsed| {
            parsed.document.create_cdata_section(&text)
        })
    }

    // https://dom.spec.whatwg.org/#dom-document-createattribute
    pub(super) fn create_attribute<'js>(
        &self,
        ctx: Ctx<'js>,
        name: WebIdlString,
    ) -> Result<Value<'js>> {
        // https://dom.spec.whatwg.org/#dom-document-createattribute
        let name = if document_is_html_content(&ctx, self.handle.get().0) {
            name.0.to_ascii_lowercase()
        } else {
            name.0
        };
        if !valid_attribute_local_name(&name) {
            return Err(throw_dom(
                &ctx,
                "InvalidCharacterError",
                "attribute name is not a valid attribute local name",
            ));
        }
        let id = new_detached_attr(
            &ctx,
            self.handle.get().0,
            String::new(),
            None,
            name.clone(),
            name,
        )?;
        attr_wrapper(&ctx, id)
    }

    // https://dom.spec.whatwg.org/#dom-document-createattributens
    pub(super) fn create_attribute_ns<'js>(
        &self,
        ctx: Ctx<'js>,
        namespace: OptString,
        qualified: WebIdlString,
    ) -> Result<Value<'js>> {
        let name = validate_and_extract(
            &ctx,
            namespace.0.as_deref(),
            &qualified.0,
            NodeContext::Attribute,
        )?;
        let prefix = name
            .prefix
            .as_ref()
            .filter(|prefix| !prefix.is_empty())
            .map(ToString::to_string);
        let id = new_detached_attr(
            &ctx,
            self.handle.get().0,
            name.ns.to_string(),
            prefix,
            name.local.to_string(),
            qualified_name(&name),
        )?;
        attr_wrapper(&ctx, id)
    }

    // https://dom.spec.whatwg.org/#dom-document-createdocumentfragment
    pub(super) fn create_document_fragment<'js>(&self, ctx: Ctx<'js>) -> Result<Value<'js>> {
        create_node(&ctx, self.handle.get().0, |parsed| {
            parsed.document.create_fragment()
        })
    }

    // https://dom.spec.whatwg.org/#dom-document-importnode
    pub(super) fn import_node<'js>(
        &self,
        ctx: Ctx<'js>,
        source_id: NodeId,
        deep: bool,
        registry: Option<CustomElementRegistry>,
    ) -> Result<Value<'js>> {
        let depth = CloneDepth::from_subtree(deep);
        let world_rc = world_for_node(&ctx, self.handle.get().0)?;
        let is_document = {
            let world = world_rc.borrow();
            let Some(source) = world.document(source_id) else {
                return Err(Exception::throw_type(&ctx, "stale node"));
            };
            source.document.base.root_node().id == source_id.node
        };
        if is_document {
            return Err(throw_dom(
                &ctx,
                "NotSupportedError",
                "cannot import a document",
            ));
        }
        if node_is_shadow_root(&ctx, source_id)? {
            // https://dom.spec.whatwg.org/#dom-document-importnode
            return Err(throw_dom(
                &ctx,
                "NotSupportedError",
                "cannot import a shadow root",
            ));
        }
        let registry = match registry {
            Some(registry) => registry,
            None => custom_elements::look_up(&ctx, self.handle.get().0)?,
        };
        let (tree, registries) = world_rc
            .borrow()
            .store()
            .get(source_id.document)
            .and_then(|parsed| {
                let tree = crate::dom::adoption::import_snapshot(
                    &parsed.document,
                    source_id,
                    depth,
                    ShadowRoots::Clonable,
                )?;
                Some((tree, Registries::clone_from(&parsed.document, registry)))
            })
            .ok_or_else(|| Exception::throw_type(&ctx, "stale node"))?;
        let world = world_rc.borrow();
        let Some(mut target) = world.document_mut(self.handle.get().0) else {
            return Err(Exception::throw_type(&ctx, "no document"));
        };
        let id = materialize_import(
            &mut target.document,
            self.handle.get().0.document,
            &tree,
            registries,
        )
        .map_err(|err| throw_dom_error(&ctx, err))?;
        drop(target);
        drop(world);
        schedule_mutation_delivery(&ctx)?;
        // https://html.spec.whatwg.org/multipage/webappapis.html#event-handler-content-attributes
        super::super::install_parsed_handlers(&ctx, id, super::super::HandlerUpdate::IfAbsent)?;
        // https://dom.spec.whatwg.org/#clone-a-single-node
        custom_elements::upgrade(&ctx, &[id])?;
        wrap_node(&ctx, id)
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-document-open
    pub(super) fn open_document<'js>(&self, ctx: Ctx<'js>) -> Result<Value<'js>> {
        let id = self.handle.get().0;
        let world = world_for_node(&ctx, id)?;
        if document_is_xml(&world, id.document) {
            return Err(throw_dom(
                &ctx,
                "InvalidStateError",
                "document.open is not allowed on an XML document",
            ));
        }
        // https://html.spec.whatwg.org/multipage/webappapis.html#entry-global-object
        let entry = match crate::js::entry_world() {
            Some(entry) => entry,
            None => super::super::world(&ctx)?,
        };
        crate::document::parser::open(&world, &entry, id.document).map_err(
            |error| match error {
                crate::document::parser::WriteError::InvalidState => throw_dom(
                    &ctx,
                    "InvalidStateError",
                    "document.open is not allowed while a custom element constructor runs",
                ),
                crate::document::parser::WriteError::CrossOrigin => throw_dom(
                    &ctx,
                    "SecurityError",
                    "document.open is not allowed on a document from another origin",
                ),
                crate::document::parser::WriteError::Overflow => Exception::throw_range(
                    &ctx,
                    "document.open buffered more markup than the parser can hold",
                ),
            },
        )?;
        wrap_node(&ctx, id)
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#document-write-steps
    pub(super) fn write(&self, ctx: Ctx<'_>, text: Vec<WebIdlString>) -> Result<()> {
        // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-document-write
        let html: String = text.iter().map(|part| part.0.as_str()).collect();
        let id = self.handle.get().0;
        let world = world_for_node(&ctx, id)?;
        if document_is_xml(&world, id.document) {
            return Err(throw_dom(
                &ctx,
                "InvalidStateError",
                "document.write is not allowed on an XML document",
            ));
        }
        // https://html.spec.whatwg.org/multipage/webappapis.html#entry-global-object
        let entry = match crate::js::entry_world() {
            Some(entry) => entry,
            None => super::super::world(&ctx)?,
        };
        crate::document::parser::write(&world, &entry, id.document, &html).map_err(|error| {
            match error {
                crate::document::parser::WriteError::InvalidState => throw_dom(
                    &ctx,
                    "InvalidStateError",
                    "document.write is not allowed from an XML document",
                ),
                crate::document::parser::WriteError::CrossOrigin => throw_dom(
                    &ctx,
                    "SecurityError",
                    "document.write is not allowed on a document from another origin",
                ),
                crate::document::parser::WriteError::Overflow => Exception::throw_range(
                    &ctx,
                    "document.write buffered more markup than the parser can hold",
                ),
            }
        })?;
        schedule_mutation_delivery(&ctx)
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-document-writeln
    pub(super) fn writeln(&self, ctx: Ctx<'_>, text: Vec<WebIdlString>) -> Result<()> {
        // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-document-writeln
        let mut html: String = text.iter().map(|part| part.0.as_str()).collect();
        html.push('\n');
        let id = self.handle.get().0;
        let world = world_for_node(&ctx, id)?;
        if document_is_xml(&world, id.document) {
            return Err(throw_dom(
                &ctx,
                "InvalidStateError",
                "document.writeln is not allowed on an XML document",
            ));
        }
        // https://html.spec.whatwg.org/multipage/webappapis.html#entry-global-object
        let entry = match crate::js::entry_world() {
            Some(entry) => entry,
            None => super::super::world(&ctx)?,
        };
        crate::document::parser::write(&world, &entry, id.document, &html).map_err(|error| {
            match error {
                crate::document::parser::WriteError::InvalidState => throw_dom(
                    &ctx,
                    "InvalidStateError",
                    "document.writeln is not allowed from an XML document",
                ),
                crate::document::parser::WriteError::CrossOrigin => throw_dom(
                    &ctx,
                    "SecurityError",
                    "document.writeln is not allowed on a document from another origin",
                ),
                crate::document::parser::WriteError::Overflow => Exception::throw_range(
                    &ctx,
                    "document.write buffered more markup than the parser can hold",
                ),
            }
        })?;
        schedule_mutation_delivery(&ctx)
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-document-close
    pub(super) fn close_document(&self, ctx: Ctx<'_>) -> Result<()> {
        let id = self.handle.get().0;
        let world = world_for_node(&ctx, id)?;
        if document_is_xml(&world, id.document) {
            return Err(throw_dom(
                &ctx,
                "InvalidStateError",
                "document.close is not allowed on an XML document",
            ));
        }
        crate::document::parser::close(&world, id.document).map_err(|_| {
            throw_dom(
                &ctx,
                "InvalidStateError",
                "document.close is not allowed while a custom element constructor runs",
            )
        })?;
        Ok(())
    }

    pub(super) fn get_element_by_id<'js>(
        &self,
        ctx: Ctx<'js>,
        id: WebIdlString,
    ) -> Result<Value<'js>> {
        element_by_id(&ctx, self.handle.get().0, &id.0)
    }

    // https://dom.spec.whatwg.org/#dom-document-implementation
    pub(super) fn implementation<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        let world_rc = world(ctx)?;
        if let Some(saved) = world_rc.borrow().implementation(self.handle.get().0)
            && let Some(value) = deref_weak(ctx, saved)?
        {
            return Ok(value);
        }
        let value = host::instance(
            ctx,
            JsImplementation {
                document: self.handle.get(),
            },
        )?
        .into_value();
        let weak = make_weak(ctx, value.clone())?;
        world_rc
            .borrow_mut()
            .intern_implementation(self.handle.get().0, Persistent::save(ctx, weak));
        Ok(value)
    }

    pub(super) fn get_elements_by_tag_name<'js>(
        &self,
        ctx: Ctx<'js>,
        name: WebIdlString,
    ) -> Result<Value<'js>> {
        elements_by_tag(&ctx, self.handle.get().0, &name.0)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#the-body-element-2
    pub(super) fn body<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        document_value(ctx, self.handle.get().0, |parsed| {
            let root = document_first_child(parsed, |data| matches!(data, NodeData::Element(_)))?;
            // https://html.spec.whatwg.org/multipage/dom.html#the-body-element
            let html_root = parsed
                .document
                .base
                .get_node(root.node)
                .and_then(|node| node.data.downcast_element())
                .is_some_and(|element| {
                    element.name.ns == html_namespace() && element.name.local.as_str() == "html"
                });
            html_root.then(|| body_child(parsed, root)).flatten()
        })
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-body
    pub(super) fn set_body<'js>(&self, ctx: &Ctx<'js>, value: Value<'js>) -> Result<()> {
        let Some(id) = host_node_id(ctx, &value) else {
            return Err(Exception::throw_type(ctx, "body must be an element"));
        };
        let is_body = with_node_data(ctx, id, |data| match data {
            Some(NodeData::Element(element)) => {
                element.name.ns == html_namespace()
                    && (element.name.local.as_str() == "body"
                        || element.name.local.as_str() == "frameset")
            }
            _ => false,
        })?;
        if !is_body {
            return Err(throw_dom(
                ctx,
                "HierarchyRequestError",
                "body must be a body or frameset element",
            ));
        }
        let world_rc = world(ctx)?;
        let root_element = {
            let world = world_rc.borrow();
            let Some(parsed) = world.document(self.handle.get().0) else {
                return Err(Exception::throw_type(ctx, "stale node"));
            };
            document_first_child(&parsed, |data| matches!(data, NodeData::Element(_)))
        };
        let Some(root_element) = root_element else {
            return Err(throw_dom(
                ctx,
                "HierarchyRequestError",
                "document has no document element",
            ));
        };
        let current = current_body_child(ctx, &world_rc, root_element)?;
        if current == Some(id) {
            return Ok(());
        }
        let node = adopt_node(ctx, self.handle.get().0, id)?;
        {
            let world = world_rc.borrow();
            let Some(parsed) = world.document(self.handle.get().0) else {
                return Err(Exception::throw_type(ctx, "no document"));
            };
            if node.document == self.handle.get().0.document {
                let base = &parsed.document.base;
                let mut cursor = Some(root_element.node);
                while let Some(current) = cursor {
                    if current == node.node {
                        return Err(throw_dom(
                            ctx,
                            "HierarchyRequestError",
                            "node cannot contain itself",
                        ));
                    }
                    cursor = base
                        .get_node(current)
                        .and_then(|candidate| candidate.parent);
                }
            }
        }
        {
            let world = world_rc.borrow();
            let Some(mut parsed) = world.document_mut(self.handle.get().0) else {
                return Err(Exception::throw_type(ctx, "no document"));
            };
            if let Some(current) = current {
                drop(parsed);
                drop(world);
                let replacement = super::core::replace_target(ctx, root_element, node)?;
                let world = world_rc.borrow();
                let Some(mut parsed) = world.document_mut(self.handle.get().0) else {
                    return Err(Exception::throw_type(ctx, "no document"));
                };
                replace_parsed(&mut parsed, root_element, current, replacement);
                drop(parsed);
                drop(world);
                fixup_focus_after_removal(ctx, current)?;
            } else {
                insert_parsed(&mut parsed, root_element, node, None);
                drop(parsed);
                drop(world);
            }
        }
        schedule_mutation_delivery(ctx)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-head
    pub(super) fn head<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        document_value(ctx, self.handle.get().0, |parsed| {
            let root = document_first_child(parsed, |data| matches!(data, NodeData::Element(_)))?;
            head_child(parsed, root)
        })
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-currentscript
    pub(super) fn current_script<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        let world = world(ctx)?;
        let current = world.borrow().doc().state.current_script;
        match current {
            Some(id) if id.document_id() == self.handle.get().0.document_id() => wrap_node(ctx, id),
            _ => Ok(Value::new_null(ctx.clone())),
        }
    }

    pub(super) fn document_element<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        document_value(ctx, self.handle.get().0, |parsed| {
            document_first_child(parsed, |data| matches!(data, NodeData::Element(_)))
        })
    }

    // https://drafts.csswg.org/cssom-view/#dom-document-scrollingelement
    pub(super) fn scrolling_element<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        let world = world(ctx)?;
        let world = world.borrow();
        let found = world
            .document_mut(self.handle.get().0)
            .and_then(|mut parsed| {
                super::scrolling::scrolling_element(&mut parsed, world.runtime.animation_seconds())
            });
        child_value(ctx, found)
    }

    // https://dom.spec.whatwg.org/#dom-document-doctype
    pub(super) fn doctype<'js>(&self, ctx: &Ctx<'js>) -> Value<'js> {
        let found =
            world(ctx).ok().and_then(|world| {
                world
                    .borrow()
                    .document(self.handle.get().0)
                    .and_then(|parsed| {
                        let root = parsed.document.base.root_node().id;
                        let children: Vec<BlitzId> = parsed
                            .document
                            .base
                            .get_node(root)
                            .map_or_default(|root| root.children.iter().copied().collect());
                        children
                            .into_iter()
                            .find(|child| {
                                parsed.document.base.get_node(*child).is_some_and(|node| {
                                    matches!(node.data, NodeData::Doctype { .. })
                                })
                            })
                            .map(|node| NodeId {
                                document: parsed.id,
                                node,
                            })
                    })
            });
        child_value(ctx, found).unwrap_or_else(|_| Value::new_null(ctx.clone()))
    }

    // https://dom.spec.whatwg.org/#dom-document-readyState
    pub(super) fn ready_state(&self, ctx: &Ctx<'_>) -> Result<String> {
        let world = world(ctx)?;
        let world = world.borrow();
        let Some(parsed) = world.document(self.handle.get().0) else {
            return Ok(String::new());
        };
        if parsed.document.base.root_node().id != self.handle.get().0.node {
            return Ok(String::new());
        }
        Ok(match parsed.ready_state {
            ReadyState::Loading => "loading".into(),
            ReadyState::Interactive => "interactive".into(),
            ReadyState::Complete => "complete".into(),
        })
    }

    // https://dom.spec.whatwg.org/#dom-document-url
    pub(super) fn url(&self, ctx: &Ctx<'_>) -> crate::dom_string::DomString {
        document_url_string(ctx, self.handle.get().0).into()
    }

    // https://html.spec.whatwg.org/multipage/urls-and-fetching.html#dom-document-baseuri
    pub(super) fn base_uri(&self, ctx: &Ctx<'_>) -> crate::dom_string::DomString {
        document_base_url_string(ctx, self.handle.get().0).into()
    }

    // https://html.spec.whatwg.org/multipage/nav-history-apis.html#dom-document-location
    pub(super) fn location<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        if is_main_document(ctx, self.handle.get().0) {
            return ctx.globals().get("location");
        }
        Ok(Value::new_null(ctx.clone()))
    }

    // https://encoding.spec.whatwg.org/#dom-document-characterset
    pub(super) fn character_set(&self, ctx: &Ctx<'_>) -> &'static str {
        document_character_set(ctx, self.handle.get().0)
    }

    // https://dom.spec.whatwg.org/#dom-document-contenttype
    pub(super) fn content_type(&self, ctx: &Ctx<'_>) -> Result<&'static str> {
        let world_rc = world(ctx)?;
        let parsed = world_rc.borrow();
        Ok(parsed
            .document(self.handle.get().0)
            .map_or("text/html", |parsed| parsed.content_type))
    }

    // https://dom.spec.whatwg.org/#dom-document-compatmode
    pub(super) fn compat_mode(&self, ctx: &Ctx<'_>) -> Result<String> {
        let world = world(ctx)?;
        let parsed = world.borrow();
        let quirks = parsed
            .document(self.handle.get().0)
            .is_some_and(|parsed| parsed.quirks_mode == markup5ever::interface::QuirksMode::Quirks);
        Ok(if quirks { "BackCompat" } else { "CSS1Compat" }.into())
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-getelementsbyname
    pub(super) fn get_elements_by_name<'js>(
        &self,
        ctx: Ctx<'js>,
        name: WebIdlString,
    ) -> Result<Value<'js>> {
        live_collection(
            &ctx,
            self.handle.get().0,
            CollectionKind::ElementsByName(name.0),
            None,
        )
    }

    // https://dom.spec.whatwg.org/#dom-element-attachshadow
    pub(super) fn attach_shadow<'js>(
        &self,
        ctx: Ctx<'js>,
        init: super::element::element_generated::ShadowRootInit,
    ) -> Result<Value<'js>> {
        let id = self.handle.get().0;
        let registry =
            match custom_elements::requested_or_null(&ctx, id, &init.custom_element_registry)? {
                Some(registry) => registry,
                None => custom_elements::document_registry(&ctx, id)?,
            };
        if custom_elements::disables_shadow(&ctx, id)? {
            return Err(throw_dom(
                &ctx,
                "NotSupportedError",
                "the custom element definition disables shadow roots",
            ));
        }
        let init = blitz_dom::ShadowRootInit {
            closed: matches!(
                init.mode,
                super::element::element_generated::ShadowRootMode::Closed
            ),
            delegates_focus: init.delegates_focus,
            serializable: init.serializable,
            clonable: init.clonable,
            manual_slot_assignment: matches!(
                init.slot_assignment,
                super::element::element_generated::SlotAssignmentMode::Manual
            ),
            declarative: false,
            custom_element_registry: registry,
        };
        let owner = world(&ctx)?;
        let world = owner.borrow();
        let mut iframes = Vec::new();
        let (shadow, attached) = {
            let Some(mut parsed) = world.document_mut(id) else {
                return Err(Exception::throw_type(&ctx, "stale node"));
            };
            let base = &mut parsed.document.base;
            let element = base.get_node(id.node).and_then(|node| node.element_data());
            let valid_host =
                element.is_some_and(|element| blitz_dom::is_valid_shadow_host(&element.name));
            let current = element.and_then(|element| element.shadow_root);
            // https://dom.spec.whatwg.org/#concept-attach-a-shadow-root
            if !valid_host || !current.is_none_or(|shadow| claim_declarative(base, shadow, init)) {
                return Err(throw_dom(
                    &ctx,
                    "NotSupportedError",
                    "element cannot host a shadow root",
                ));
            }
            match current {
                Some(shadow) => {
                    let shadow_id = NodeId {
                        document: id.document,
                        node: shadow,
                    };
                    iframes = replace_all_journaled(&mut parsed, shadow_id, Vec::new());
                    (shadow, false)
                }
                None => (base.mutate().attach_shadow_root(id.node, init), true),
            }
        };
        drop(world);
        destroy_child_navigables(&ctx, &iframes)?;
        let shadow = NodeId {
            document: id.document,
            node: shadow,
        };
        if attached {
            custom_elements::note_attached_shadow(&ctx, id, shadow)?;
        }
        wrap_node(&ctx, shadow)
    }

    // https://dom.spec.whatwg.org/#dom-element-shadowroot
    pub(super) fn shadow_root<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        let id = self.handle.get().0;
        let found = world(ctx).ok().and_then(|world| {
            let world = world.borrow();
            let parsed = world.document(id)?;
            let node = parsed.document.base.get_node(id.node)?;
            let element = node.element_data()?;
            let shadow = element.shadow_root?;
            let closed = matches!(
                parsed.document.base.get_node(shadow).map(|node| &node.data),
                Some(NodeData::ShadowRoot { init, .. }) if init.closed
            );
            if closed { None } else { Some(shadow) }
        });
        match found {
            Some(shadow) => wrap_node(
                ctx,
                NodeId {
                    document: id.document,
                    node: shadow,
                },
            ),
            None => Ok(Value::new_null(ctx.clone())),
        }
    }

    // https://dom.spec.whatwg.org/#dom-shadowroot-host
    pub(super) fn host<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        let id = self.handle.get().0;
        let host = with_node_data(ctx, id, |data| match data {
            Some(NodeData::ShadowRoot { host, .. }) => Some(*host),
            _ => None,
        })?;
        let Some(host) = host else {
            return Err(Exception::throw_type(ctx, "not a shadow root"));
        };
        wrap_node(
            ctx,
            NodeId {
                document: id.document,
                node: host,
            },
        )
    }

    fn shadow_root_init(&self, ctx: &Ctx<'_>) -> Result<blitz_dom::ShadowRootInit> {
        with_node_data(ctx, self.handle.get().0, |data| match data {
            Some(NodeData::ShadowRoot { init, .. }) => Some(*init),
            _ => None,
        })?
        .ok_or_else(|| Exception::throw_type(ctx, "not a shadow root"))
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#dom-iframe-contentdocument
    pub(super) fn content_document<'js>(&self, ctx: Ctx<'js>) -> Result<Value<'js>> {
        if !iframe_frame(&ctx, self.handle.get().0)? {
            return Ok(Value::new_null(ctx));
        }
        let world = world(&ctx)?;
        let root = world.borrow().frame_document(self.handle.get().0);
        match root {
            Some(root) => {
                // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#dom-iframe-contentdocument
                let same_origin = world
                    .borrow()
                    .owner_world(root)
                    .is_some_and(|child| child.borrow().same_origin_domain_with(&world.borrow()));
                if same_origin {
                    wrap_node(&ctx, root)
                } else {
                    Ok(Value::new_null(ctx))
                }
            }
            None => Ok(Value::new_null(ctx)),
        }
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#dom-iframe-contentwindow
    pub(super) fn content_window<'js>(&self, ctx: Ctx<'js>) -> Result<Value<'js>> {
        if !iframe_frame(&ctx, self.handle.get().0)? {
            return Ok(Value::new_null(ctx));
        }
        let frame = world(&ctx)?
            .borrow()
            .frame_for_container(self.handle.get().0);
        match frame {
            Some(frame) => {
                let proxy: Function = crate::js::bridge::object(&ctx)?.get("__tbFrameProxy")?;
                proxy.call((crate::js::js_number(frame.get()),))
            }
            None => Ok(Value::new_null(ctx)),
        }
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#dom-iframe-sandbox
    pub(super) fn sandbox<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        let world_rc = world(ctx)?;
        if let Some(saved) = world_rc
            .borrow()
            .same_object(self.handle.get().0, SameObject::Sandbox)
            && let Some(value) = deref_weak(ctx, saved)?
        {
            return Ok(value);
        }
        let list = host::instance_in_world(
            ctx,
            crate::js::bindings::JsTokenList {
                element: self.handle.get(),
                attribute: markup5ever::local_name!("sandbox"),
            },
        )?;
        let value = rquickjs::Class::into_value(list);
        let weak = make_weak(ctx, value.clone())?;
        world_rc.borrow_mut().intern_same_object(
            self.handle.get().0,
            SameObject::Sandbox,
            Persistent::save(ctx, weak),
        );
        Ok(value)
    }
}

pub(in crate::js::bindings) fn construct_node<'js>(
    ctx: Ctx<'js>,
    name: WebIdlString,
    args: Rest<Value<'js>>,
) -> Result<Value<'js>> {
    let owner = world(&ctx)?;
    construct_node_in_owner(&ctx, &owner, &name, args)
}

pub(in crate::js::bindings) fn construct_node_in_frame<'js>(
    ctx: Ctx<'js>,
    frame: f64,
    name: WebIdlString,
    args: Rest<Value<'js>>,
) -> Result<Value<'js>> {
    let Some(frame) = crate::js::bridge::frame_id(frame) else {
        return Err(Exception::throw_type(&ctx, "no document"));
    };
    let current = world(&ctx)?;
    let Some(owner) = current.borrow().frame_world(frame) else {
        return Err(Exception::throw_type(&ctx, "no document"));
    };
    construct_node_in_owner(&ctx, &owner, &name, args)
}

pub(super) fn construct_node_in_owner<'js>(
    ctx: &Ctx<'js>,
    owner: &Rc<RefCell<World>>,
    name: &WebIdlString,
    args: Rest<Value<'js>>,
) -> Result<Value<'js>> {
    let mut arguments = args.0.into_iter();
    let first = arguments.next();
    let document = || {
        owner
            .borrow()
            .main_document_root()
            .ok_or_else(|| Exception::throw_type(ctx, "no document"))
    };
    match name.0.as_str() {
        "Text" => {
            let data = constructor_units(ctx, first)?;
            create_node(ctx, document()?, |parsed| {
                parsed.document.create_text(&data)
            })
        }
        "Comment" => {
            let data = constructor_units(ctx, first)?;
            create_node(ctx, document()?, |parsed| {
                parsed.document.create_comment(&data)
            })
        }
        "DocumentFragment" => {
            create_node(ctx, document()?, |parsed| parsed.document.create_fragment())
        }
        "Range" => crate::js::bindings::range::new_range(ctx, document()?),
        "StaticRange" => crate::js::bindings::range::new_static_range(ctx, first),
        "Document" => {
            // https://dom.spec.whatwg.org/#dom-document-document
            let font_ctx = owner.borrow().runtime.font_ctx.clone();
            let mut parsed = crate::Parsed::script("application/xml", font_ctx);
            parsed.xml_document = false;
            wrap_new_document_in_world(ctx, parsed, owner)
        }
        "XMLDocument" => {
            // https://dom.spec.whatwg.org/#dom-xmldocument-xmldocument
            let font_ctx = owner.borrow().runtime.font_ctx.clone();
            wrap_new_document_in_world(
                ctx,
                crate::Parsed::script("application/xml", font_ctx),
                owner,
            )
        }
        other => Err(Exception::throw_type(
            ctx,
            &format!("{other} is not a constructor"),
        )),
    }
}

pub(super) fn constructor_units<'js>(
    ctx: &Ctx<'js>,
    value: Option<Value<'js>>,
) -> Result<crate::dom_string::DomString> {
    match value {
        None => Ok(crate::dom_string::DomString::default()),
        Some(value) if value.is_undefined() => Ok(crate::dom_string::DomString::default()),
        Some(value) => Ok(crate::dom_string::DomString::from_utf16(
            super::super::webidl_to_units(ctx, value)?,
        )),
    }
}

pub(in crate::js::bindings) fn create_node<'js>(
    ctx: &Ctx<'js>,
    document: NodeId,
    make: impl FnOnce(&mut crate::Parsed) -> BlitzId,
) -> Result<Value<'js>> {
    let id = create_node_id(ctx, document, make)?;
    wrap_node(ctx, id)
}

pub(super) fn create_node_id(
    ctx: &Ctx<'_>,
    document: NodeId,
    make: impl FnOnce(&mut crate::Parsed) -> BlitzId,
) -> Result<NodeId> {
    let world = world(ctx)?;
    let world = world.borrow();
    let Some(mut parsed) = world.document_mut(document) else {
        return Err(Exception::throw_type(ctx, "no document"));
    };
    let store = parsed.id;
    let blitz = make(&mut parsed);
    Ok(NodeId {
        document: store,
        node: blitz,
    })
}

// https://dom.spec.whatwg.org/#flatten-element-creation-options
fn flatten_creation_options(
    ctx: &Ctx<'_>,
    document: NodeId,
    options: document_generated::DOMStringOrElementCreationOptions,
) -> Result<(bool, Option<CustomElementRegistry>)> {
    let document_generated::DOMStringOrElementCreationOptions::ElementCreationOptions(options) =
        options
    else {
        return Ok((false, None));
    };
    let registry =
        custom_elements::requested_or_null(ctx, document, &options.custom_element_registry)?;
    if registry.is_some() && options.is.is_some() {
        return Err(throw_dom(
            ctx,
            "NotSupportedError",
            "is and customElementRegistry cannot be combined",
        ));
    }
    Ok((options.is.is_some(), registry))
}

fn html_element_name(ctx: &Ctx<'_>, document: NodeId, tag: &str) -> Result<QualName> {
    // https://dom.spec.whatwg.org/#dom-document-createelement
    if !valid_element_local_name(tag) {
        return Err(throw_dom(
            ctx,
            "InvalidCharacterError",
            "tag name is not a valid element local name",
        ));
    }
    // https://dom.spec.whatwg.org/#internal-createelementns-steps
    let namespace = if document_is_html(ctx, document) {
        html_namespace()
    } else {
        Namespace::from("")
    };
    let local = if document_is_html_content(ctx, document) {
        tag.to_ascii_lowercase()
    } else {
        tag.to_owned()
    };
    Ok(QualName::new(None, namespace, LocalName::from(local)))
}

// https://html.spec.whatwg.org/multipage/parsing.html#html-fragment-parsing-algorithm
pub(in crate::js::bindings) fn html_fragment_context(name: &QualName) -> String {
    if name.ns == svg_namespace() {
        format!("svg {}", name.local)
    } else if name.ns.as_str() == "http://www.w3.org/1998/Math/MathML" {
        format!("math {}", name.local)
    } else if name.ns == html_namespace() {
        name.local.to_string()
    } else {
        // https://html.spec.whatwg.org/multipage/parsing.html#html-fragment-parsing-algorithm
        format!("ns:{}|{}", name.ns, name.local)
    }
}

pub(super) fn place_adjacent_rest(
    ctx: &Ctx<'_>,
    parsed: &mut crate::Parsed,
    position: &str,
    target: NodeId,
    moved: Vec<NodeId>,
) -> Result<()> {
    match position {
        "afterbegin" => {
            let reference = parsed
                .document
                .base
                .get_node(target.node)
                .and_then(|node| node.children.first().copied())
                .map(|node| NodeId {
                    document: target.document,
                    node,
                });
            for child in moved {
                place_journaled(parsed, target, child, reference);
            }
        }
        "afterend" => {
            let parent = parsed
                .document
                .base
                .get_node(target.node)
                .and_then(|node| node.parent)
                .map(|node| NodeId {
                    document: target.document,
                    node,
                })
                .ok_or_else(|| {
                    throw_dom(ctx, "NoModificationAllowedError", "element has no parent")
                })?;
            let mut reference =
                sibling(&parsed.document.base, target.node, Sibling::Next).map(|next| NodeId {
                    document: target.document,
                    node: next,
                });
            for child in moved {
                place_journaled(parsed, parent, child, reference);
                reference = Some(child);
            }
        }
        _ => {
            for child in moved {
                place_journaled(parsed, target, child, None);
            }
        }
    }
    Ok(())
}

fn fragment_base_url(ctx: &Ctx<'_>, id: NodeId) -> (String, parley::FontContext) {
    world(ctx)
        .ok()
        .and_then(|world| {
            let world = world.borrow();
            world.document(id).map(|parsed| {
                (
                    parsed.document.base.base_url().as_str().to_owned(),
                    world.runtime.font_ctx.clone(),
                )
            })
        })
        .unwrap_or_else(|| {
            (
                crate::render::INVALID_BASE_URL.to_owned(),
                crate::Fonts::system().into_font_context(),
            )
        })
}

// https://html.spec.whatwg.org/multipage/parsing.html#scripting-flag
fn fragment_scripting_enabled(ctx: &Ctx<'_>, context: NodeId) -> bool {
    world(ctx).is_ok_and(|world| world.borrow().scripting_enabled_in(context.document_id()))
}

// https://html.spec.whatwg.org/multipage/parsing.html#html-fragment-parsing-algorithm
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::js::bindings) enum DeclarativeShadowRoots {
    Allow,
    Ignore,
}

// https://dom.spec.whatwg.org/#concept-node-document
pub(super) fn document_node(ctx: &Ctx<'_>, node: NodeId) -> Result<NodeId> {
    world(ctx)?
        .borrow()
        .with_document(node, |parsed| NodeId {
            document: node.document,
            node: parsed.document.base.root_node().id,
        })
        .ok_or_else(|| Exception::throw_type(ctx, "no document"))
}

pub(in crate::js::bindings) fn parse_html_fragment_snapshots(
    ctx: &Ctx<'_>,
    context: NodeId,
    context_name: &str,
    markup: &str,
    declarative_shadow_roots: DeclarativeShadowRoots,
) -> Result<Vec<ImportSnapshot>> {
    // https://html.spec.whatwg.org/multipage/parsing.html#html-fragment-parsing-algorithm
    let context_name = fragment_context_name(context_name);
    let (base_url, font_ctx) = fragment_base_url(ctx, context);
    // https://html.spec.whatwg.org/multipage/scripting.html#template-contents
    let context_registry = if crate::dom::tree::is_template_tag(&context_name) {
        CustomElementRegistry::Null
    } else {
        custom_elements::look_up(ctx, context)?
    };
    let mut base = blitz_dom::BaseDocument::new(blitz_dom::DocumentConfig {
        base_url: Some(base_url),
        font_ctx: Some(font_ctx),
        ua_stylesheets: Vec::new(),
        scripting_enabled: fragment_scripting_enabled(ctx, context),
        allow_declarative_shadow_roots: declarative_shadow_roots == DeclarativeShadowRoots::Allow,
        ..blitz_dom::DocumentConfig::default()
    });
    base.set_custom_element_registry(custom_elements::document_registry(ctx, context)?);
    let context_id = {
        let mut mutator = base.mutate();
        let context_id = mutator.create_element(context_name, Vec::new());
        mutator.set_custom_element_registry(context_id, context_registry);
        blitz_html::DocumentHtmlParser::parse_inner_html_into_mutator(
            &mut mutator,
            context_id,
            markup,
        );
        context_id
    };
    let scratch = crate::documents::BlitzDocument::from_base(base);
    let children: Vec<BlitzId> =
        scratch
            .base
            .get_node(context_id)
            .map_or_default(|node| match &node.data {
                blitz_dom::NodeData::Element(element)
                    if crate::dom::tree::is_template_tag(&element.name) =>
                {
                    element
                        .template_contents
                        .and_then(|fragment| {
                            scratch
                                .base
                                .get_node(fragment)
                                .map(|node| node.children.iter().copied().collect())
                        })
                        .unwrap_or_default()
                }
                _ => node.children.iter().copied().collect(),
            });
    Ok(children
        .into_iter()
        .filter_map(|child| {
            import_snapshot(
                &scratch,
                NodeId {
                    document: 0,
                    node: child,
                },
                CloneDepth::Deep,
                ShadowRoots::All,
            )
        })
        .collect())
}

pub(in crate::js::bindings) fn fragment_context_name(spec: &str) -> QualName {
    const SVG: &str = "http://www.w3.org/2000/svg";
    const MATHML: &str = "http://www.w3.org/1998/Math/MathML";
    if let Some(rest) = spec.strip_prefix("ns:")
        && let Some((namespace, local)) = rest.split_once('|')
    {
        return QualName::new(None, Namespace::from(namespace), LocalName::from(local));
    }
    if let Some(local) = spec.strip_prefix("svg ") {
        QualName::new(None, Namespace::from(SVG), LocalName::from(local))
    } else if let Some(local) = spec.strip_prefix("math ") {
        QualName::new(None, Namespace::from(MATHML), LocalName::from(local))
    } else {
        QualName::new(None, html_namespace(), LocalName::from(spec))
    }
}

// https://html.spec.whatwg.org/multipage/dom.html#the-body-element-2
// https://html.spec.whatwg.org/multipage/dom.html#the-head-element-2
pub(super) fn head_child(parsed: &crate::Parsed, root: NodeId) -> Option<NodeId> {
    let base = &parsed.document.base;
    let html_root = base
        .get_node(root.node)
        .and_then(|node| node.data.downcast_element())
        .is_some_and(|element| {
            element.name.ns == html_namespace() && element.name.local.as_str() == "html"
        });
    if !html_root {
        return None;
    }
    base.get_node(root.node).and_then(|candidate| {
        candidate.children.iter().find_map(|child| {
            let node = base.get_node(*child)?;
            let element = node.data.downcast_element()?;
            (element.name.ns == html_namespace() && element.name.local.as_str() == "head")
                .then_some(NodeId {
                    document: parsed.id,
                    node: *child,
                })
        })
    })
}

pub(super) fn body_child(parsed: &crate::Parsed, root: NodeId) -> Option<NodeId> {
    let base = &parsed.document.base;
    base.get_node(root.node).and_then(|candidate| {
        candidate.children.iter().find_map(|child| {
            let node = base.get_node(*child)?;
            match &node.data {
                NodeData::Element(element) => (element.name.ns == html_namespace()
                    && (element.name.local.as_str() == "body"
                        || element.name.local.as_str() == "frameset"))
                    .then_some(NodeId {
                        document: parsed.id,
                        node: *child,
                    }),
                _ => None,
            }
        })
    })
}

pub(super) fn current_body_child(
    ctx: &Ctx<'_>,
    world_rc: &Rc<RefCell<World>>,
    root: NodeId,
) -> Result<Option<NodeId>> {
    let world = world_rc.borrow();
    let Some(parsed) = world.document(root) else {
        return Err(Exception::throw_type(ctx, "stale node"));
    };
    Ok(body_child(&parsed, root))
}

pub(super) fn document_first(parsed: &crate::Parsed, selector: &str) -> Option<NodeId> {
    let root = parsed.document.base.root_node().id;
    parsed
        .document
        .base
        .query_selector_in(root, selector)
        .ok()
        .flatten()
        .map(|node| NodeId {
            document: parsed.id,
            node,
        })
}

pub(super) fn document_first_child(
    parsed: &crate::Parsed,
    want: fn(&NodeData) -> bool,
) -> Option<NodeId> {
    let base = &parsed.document.base;
    base.get_node(base.root_node().id).and_then(|root| {
        root.children.iter().find_map(|child| {
            let node = base.get_node(*child)?;
            want(&node.data).then_some(NodeId {
                document: parsed.id,
                node: *child,
            })
        })
    })
}

pub(super) fn document_character_set(ctx: &Ctx<'_>, id: NodeId) -> &'static str {
    world(ctx)
        .ok()
        .and_then(|world| {
            world
                .borrow()
                .document(id)
                .map(|parsed| parsed.character_set.name())
        })
        .unwrap_or(encoding_rs::UTF_8.name())
}

pub(super) fn element_by_id<'js>(ctx: &Ctx<'js>, root: NodeId, id: &str) -> Result<Value<'js>> {
    let owner = world_for_node(ctx, root)?;
    let found = {
        let owner = owner.borrow();
        let Some(parsed) = owner.document(root) else {
            return Ok(Value::new_null(ctx.clone()));
        };
        find_element_by_id(&parsed.document.base, parsed.id, root.node, id)
    };
    match found {
        Some(node) => wrap_node(ctx, node),
        None => Ok(Value::new_null(ctx.clone())),
    }
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element:html-element-insertion-steps
pub(super) fn register_inserted_iframes(ctx: &Ctx<'_>, inserted: &[NodeId]) -> Result<()> {
    let mut steps = Vec::new();
    {
        let world = world(ctx)?;
        let world = world.borrow();
        for root in inserted {
            let Some(parsed) = world.document(*root) else {
                continue;
            };
            if !is_connected(&parsed.document.base, root.node) {
                continue;
            }
            collect_html_insertion_steps(&parsed.document.base, *root, &mut steps);
        }
    }
    for step in steps {
        match step {
            InsertionStep::Iframe(id) => {
                World::materialize_iframe(&world(ctx)?, id);
                // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element:html-element-insertion-steps
            }
            // https://w3c.github.io/webappsec-csp/#is-base-allowed-for-document
            InsertionStep::Base(id) => {
                world(ctx)?.borrow_mut().apply_base_element(id);
            }
            InsertionStep::SelectDescendant(id) => super::core::perform_select_update(ctx, id)?,
            InsertionStep::Script(_) | InsertionStep::Meta(_) => {}
        }
    }
    Ok(())
}

// https://html.spec.whatwg.org/multipage/semantics.html#meta-referrer
// https://w3c.github.io/webappsec-referrer-policy/#parse-referrer-policy-from-meta
pub(crate) fn apply_meta_referrer(ctx: &Ctx<'_>, id: NodeId) {
    let Ok(world) = world(ctx) else {
        return;
    };
    world.borrow_mut().apply_meta_referrer(id);
}

// https://html.spec.whatwg.org/multipage/semantics.html#attr-meta-http-equiv-refresh
pub(crate) fn apply_meta_refresh(ctx: &Ctx<'_>, id: NodeId) {
    let Ok(world) = world(ctx) else {
        return;
    };
    let value = {
        let world = world.borrow();
        let Some(parsed) = world.document(id) else {
            return;
        };
        let base = &parsed.document.base;
        let Some(equiv) = crate::dom::tree::attr(base, id.node, "http-equiv") else {
            return;
        };
        if !equiv.eq_ignore_ascii_case("refresh") {
            return;
        }
        let Some(content) = crate::dom::tree::attr(base, id.node, "content") else {
            return;
        };
        if content.is_empty() {
            return;
        }
        content.to_owned()
    };
    world.borrow_mut().queue_declarative_refresh(value);
}

// https://html.spec.whatwg.org/multipage/semantics.html#attr-meta-http-equiv-content-security-policy
pub(super) fn apply_meta_csp(ctx: &Ctx<'_>, id: NodeId) {
    let Ok(world) = world(ctx) else {
        return;
    };
    world.borrow_mut().apply_meta_policy(id);
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-document-write
fn document_is_xml(world: &Rc<RefCell<World>>, document: u32) -> bool {
    world
        .borrow()
        .document(NodeId {
            document,
            node: blitz_traits::node_id::NodeId::default(),
        })
        .is_some_and(|parsed| parsed.xml_document)
}

// https://html.spec.whatwg.org/multipage/webappapis.html#script-fetch-options
fn record_script_fetch_options(ctx: &Ctx<'_>, id: NodeId, name: &str) -> Result<()> {
    let world = world(ctx)?;
    let options = world.borrow().script_fetch_options(Some(id), name);
    world
        .borrow()
        .doc_mut()
        .state
        .classic_script_options
        .insert(name.to_owned(), options);
    Ok(())
}

// https://html.spec.whatwg.org/multipage/webappapis.html#prepare-the-script-element
pub(crate) fn prepare_classic_script(ctx: &Ctx<'_>, id: NodeId) -> Result<()> {
    prepare_classic_script_inner(ctx, id, false)
}

pub(crate) fn prepare_parked_classic_script(ctx: &Ctx<'_>, id: NodeId) -> Result<()> {
    prepare_classic_script_inner(ctx, id, true)
}

fn prepare_classic_script_inner(
    ctx: &Ctx<'_>,
    id: NodeId,
    already_started_by_parser: bool,
) -> Result<()> {
    enum Kind {
        Inline(String, u32),
        External,
        Module,
    }
    let kind = {
        let world = world(ctx)?;
        let world = world.borrow();
        let Some(parsed) = world.document(id) else {
            return Ok(());
        };
        if !already_started_by_parser && parsed.document.script_already_started(id.node) {
            return Ok(());
        }
        if !crate::dom::tree::is_connected(&parsed.document.base, id.node) {
            return Ok(());
        }
        match crate::js::script_at(&world, id) {
            Some(crate::js::Script::Classic(crate::js::ScriptElementSource::Inline {
                source,
                line,
            })) => Kind::Inline(source, line),
            Some(crate::js::Script::Classic(crate::js::ScriptElementSource::Src(..))) => {
                Kind::External
            }
            // https://html.spec.whatwg.org/multipage/scripting.html#attr-script-type-module
            Some(crate::js::Script::Module(_) | crate::js::Script::ImportMap(_)) => Kind::Module,
            _ => return Ok(()),
        }
    };
    // https://html.spec.whatwg.org/multipage/scripting.html#parser-inserted
    world(ctx)?.borrow_mut().clear_parser_inserted(id);
    if matches!(&kind, Kind::Inline(source, _) if source.is_empty()) {
        return Ok(());
    }
    let owner = world_for_node(ctx, id)?;
    // https://html.spec.whatwg.org/multipage/webappapis.html#concept-n-noscript
    if !owner.borrow().scripting_enabled_in(id.document) {
        if let Some(mut parsed) = owner.borrow().document_mut(id) {
            parsed.document.mark_script_started(id.node);
        }
        return Ok(());
    }
    let (source, base_line) = match kind {
        Kind::Inline(source, line) => {
            let caller = world(ctx)?;
            if !Rc::ptr_eq(&caller, &owner) {
                let owner_context = World::realm(&owner)
                    .map_err(|error| Exception::throw_internal(ctx, &error.to_string()))?;
                return owner_context.map_or(Ok(()), |owner_context| {
                    owner_context.with(|owner_ctx| prepare_classic_script(&owner_ctx, id))
                });
            }
            (source, line)
        }
        Kind::External | Kind::Module => {
            // https://html.spec.whatwg.org/multipage/scripting.html#prepare-the-script-element
            let world = world(ctx)?;
            let run = crate::js::dynamic_script_run_mode(&world.borrow(), id);
            world.borrow_mut().queue_script(id, run);
            return Ok(());
        }
    };
    {
        let world = world(ctx)?;
        let world = world.borrow();
        if let Some(mut parsed) = world.document_mut(id) {
            parsed.document.mark_script_started(id.node);
        }
    }
    let violations = check_inline_script_csp(ctx, id, &source)?;
    if !violations.is_empty() {
        super::super::fire_csp_violations(ctx, id, &violations)?;
    }
    if net::csp::blocks(&violations) {
        return Ok(());
    }
    execute_inline_script(ctx, id, source, base_line)
}

// https://html.spec.whatwg.org/multipage/scripting.html#execute-the-script-element
fn execute_inline_script(ctx: &Ctx<'_>, id: NodeId, source: String, base_line: u32) -> Result<()> {
    let previous = {
        let world = world(ctx)?;
        let world_ref = world.borrow();
        let mut doc = world_ref.doc_mut();
        let previous = doc.state.current_script;
        // https://html.spec.whatwg.org/multipage/parsing.html#script-nesting-level
        doc.state.script_nesting_level += 1;
        doc.state.current_script = Some(id);
        previous
    };
    let document_url = world_for_node(ctx, id)?
        .borrow()
        .doc()
        .document_url
        .to_string();
    // https://html.spec.whatwg.org/multipage/webappapis.html#script-fetch-options
    let eval_name = crate::js::stack_trace::inline_script_name(
        &world(ctx)?.borrow(),
        &document_url,
        id,
        base_line,
    );
    record_script_fetch_options(ctx, id, &eval_name)?;
    let mut options = EvalOptions::default();
    options.strict = false;
    options.filename = Some(eval_name);
    if let Err(error) = ctx.eval_with_options::<Value, _>(source, options) {
        // https://html.spec.whatwg.org/multipage/webappapis.html#run-a-classic-script
        crate::js::report_script_error(ctx, &error, base_line, &document_url);
    }
    clean_up_after_classic_script(ctx, previous)
}

// https://html.spec.whatwg.org/multipage/webappapis.html#clean-up-after-running-a-script
fn clean_up_after_classic_script(ctx: &Ctx<'_>, previous: Option<NodeId>) -> Result<()> {
    let checkpoint = {
        let world = world(ctx)?;
        let world_ref = world.borrow();
        let mut doc = world_ref.doc_mut();
        doc.state.script_nesting_level = doc.state.script_nesting_level.saturating_sub(1);
        doc.state.throw_on_dynamic_markup_insertion = 0;
        doc.state.script_nesting_level == 0
    };
    // https://html.spec.whatwg.org/multipage/webappapis.html#perform-a-microtask-checkpoint
    if checkpoint {
        crate::js::perform_microtask_checkpoint(ctx);
    }
    let world = world(ctx)?;
    world.borrow().doc_mut().state.current_script = previous;
    Ok(())
}

fn check_inline_script_csp(
    ctx: &Ctx<'_>,
    id: NodeId,
    source: &str,
) -> Result<Vec<net::csp::Violation>> {
    let world = world(ctx)?;
    let world = world.borrow();
    let doc = world.doc();
    let slot = doc.state.nonce_slots.get(&id).map(String::as_str);
    let (nonce, nonceable) = world.document(id).map_or_else(
        || (String::new(), false),
        |parsed| crate::csp::element_nonce(&parsed.document.base, id.node, slot),
    );
    Ok(doc.policy.csp.check_inline(
        &doc.document_url,
        &net::csp::InlineScript {
            source,
            nonce: &nonce,
            nonceable,
            parser_inserted: false,
            kind: net::csp::InlineKind::Script,
        },
    ))
}

pub(super) fn clear_nonce_on_connect(ctx: &Ctx<'_>, inserted: &[NodeId]) -> Result<()> {
    let mut ids = Vec::new();
    {
        let world = world(ctx)?;
        let world = world.borrow();
        for root in inserted {
            let Some(parsed) = world.document(*root) else {
                continue;
            };
            collect_nonce_elements(&parsed.document.base, *root, &mut ids);
        }
    }
    for id in ids {
        let owner = world_for_node(ctx, id)?;
        let saved = owner
            .borrow()
            .doc()
            .state
            .nonce_slots
            .get(&id)
            .cloned()
            .or_else(|| {
                owner.borrow().document(id).and_then(|parsed| {
                    crate::dom::tree::attr(&parsed.document.base, id.node, "nonce")
                        .map(str::to_owned)
                })
            });
        set_attribute_sync(ctx, id, "nonce", "")?;
        if let Some(slot) = saved {
            owner.borrow().doc_mut().state.nonce_slots.insert(id, slot);
        }
    }
    Ok(())
}

// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#dom-iframe-contentwindow
// https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-iframe-element:html-element-insertion-steps
pub(super) fn iframe_frame(ctx: &Ctx<'_>, id: NodeId) -> Result<bool> {
    let owner = world_for_node(ctx, id)?;
    Ok(owner.borrow().document(id).is_some_and(|parsed| {
        is_html_element(&parsed.document.base, id.node, "iframe")
            || is_html_element(&parsed.document.base, id.node, "frame")
    }))
}

pub(super) fn document_body_attr<'js>(
    ctx: &Ctx<'js>,
    document: NodeId,
    name: &str,
) -> Result<rquickjs::String<'js>> {
    let owner = world_for_node(ctx, document)?;
    let value = owner
        .borrow()
        .document(document)
        .and_then(|parsed| document_first(&parsed, "body"))
        .and_then(|body| content_attr(ctx, body, name))
        .unwrap_or_default();
    rquickjs::String::from_str(ctx.clone(), &value)
}

pub(super) fn set_document_body_attr(
    ctx: &Ctx<'_>,
    document: NodeId,
    name: &str,
    value: &str,
) -> Result<()> {
    let owner = world_for_node(ctx, document)?;
    let body = owner
        .borrow()
        .document(document)
        .and_then(|parsed| document_first(&parsed, "body"));
    if let Some(body) = body {
        set_attribute_sync(ctx, body, name, value)?;
    }
    Ok(())
}

pub(super) fn install(ctx: &Ctx<'_>) -> Result<()> {
    document_generated::install(ctx)?;
    document_fragment_generated::install(ctx)?;
    shadow_root_generated::install(ctx)?;
    html_template_element_generated::install(ctx)?;
    htmli_frame_element_generated::install(ctx)?;
    html_frame_element_generated::install(ctx)?;
    Ok(())
}

impl JsNode {
    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-scripts
    pub(super) fn get_scripts<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        let world_rc = world(ctx)?;
        if let Some(saved) = world_rc
            .borrow()
            .same_object(self.handle.get().0, SameObject::Scripts)
            && let Some(value) = deref_weak(ctx, saved)?
        {
            return Ok(value);
        }
        let value = live_collection(
            ctx,
            self.handle.get().0,
            CollectionKind::HtmlScripts,
            Some("HTMLCollection"),
        )?;
        let weak = make_weak(ctx, value.clone())?;
        world_rc.borrow_mut().intern_same_object(
            self.handle.get().0,
            SameObject::Scripts,
            Persistent::save(ctx, weak),
        );
        Ok(value)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-links
    pub(super) fn get_links<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        let world_rc = world(ctx)?;
        if let Some(saved) = world_rc
            .borrow()
            .same_object(self.handle.get().0, SameObject::Links)
            && let Some(value) = deref_weak(ctx, saved)?
        {
            return Ok(value);
        }
        let value = live_collection(
            ctx,
            self.handle.get().0,
            CollectionKind::HtmlLinks,
            Some("HTMLCollection"),
        )?;
        let weak = make_weak(ctx, value.clone())?;
        world_rc.borrow_mut().intern_same_object(
            self.handle.get().0,
            SameObject::Links,
            Persistent::save(ctx, weak),
        );
        Ok(value)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-images
    pub(super) fn get_images<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.same_object_collection(ctx, SameObject::Images, CollectionKind::HtmlImages)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-forms
    pub(super) fn get_forms<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.same_object_collection(ctx, SameObject::Forms, CollectionKind::HtmlForms)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-embeds
    pub(super) fn get_embeds<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.same_object_collection(ctx, SameObject::Embeds, CollectionKind::HtmlEmbeds)
    }

    // https://html.spec.whatwg.org/multipage/dom.html#dom-document-plugins
    pub(super) fn get_plugins<'js>(&self, ctx: &Ctx<'js>) -> Result<Value<'js>> {
        self.get_embeds(ctx)
    }

    fn same_object_collection<'js>(
        &self,
        ctx: &Ctx<'js>,
        slot: SameObject,
        kind: CollectionKind,
    ) -> Result<Value<'js>> {
        let world_rc = world(ctx)?;
        if let Some(saved) = world_rc.borrow().same_object(self.handle.get().0, slot)
            && let Some(value) = deref_weak(ctx, saved)?
        {
            return Ok(value);
        }
        let value = live_collection(ctx, self.handle.get().0, kind, Some("HTMLCollection"))?;
        let weak = make_weak(ctx, value.clone())?;
        world_rc.borrow_mut().intern_same_object(
            self.handle.get().0,
            slot,
            Persistent::save(ctx, weak),
        );
        Ok(value)
    }

    // https://dom.spec.whatwg.org/#dom-document-adoptnode
    pub(super) fn adopt_node<'js>(
        &self,
        ctx: Ctx<'js>,
        node: host::NodeReference,
    ) -> Result<Value<'js>> {
        match node {
            NodeReference::Tree(id) => {
                let adopted = adopt_into_document(&ctx, self.handle.get().0, id)?;
                schedule_mutation_delivery(&ctx)?;
                wrap_node(&ctx, adopted)
            }
            NodeReference::Attribute { scope, id } => {
                import_attr(&ctx, self.handle.get().0, scope, id)
            }
        }
    }
}

// https://dom.spec.whatwg.org/#concept-attach-a-shadow-root
fn claim_declarative(
    base: &mut blitz_dom::BaseDocument,
    shadow: BlitzId,
    requested: blitz_dom::ShadowRootInit,
) -> bool {
    let Some(NodeData::ShadowRoot { init, .. }) =
        base.get_node_mut(shadow).map(|node| &mut node.data)
    else {
        return false;
    };
    if !init.declarative || init.closed != requested.closed {
        return false;
    }
    init.declarative = false;
    true
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-shadowroot-innerhtml
pub(super) fn inner_html_fragment_context(ctx: &Ctx<'_>, id: NodeId) -> Result<String> {
    let owner = world_for_node(ctx, id)?;
    let parsed = owner.borrow();
    let Some(parsed) = parsed.document(id) else {
        return Err(Exception::throw_type(ctx, "no document"));
    };
    let Some(node) = parsed.document.base.get_node(id.node) else {
        return Err(Exception::throw_type(ctx, "stale node"));
    };
    let name = match &node.data {
        NodeData::Element(element) => element.name.clone(),
        NodeData::ShadowRoot { host, .. } => parsed
            .document
            .base
            .get_node(*host)
            .and_then(|host| host.data.downcast_element())
            .map(|element| element.name.clone())
            .ok_or_else(|| Exception::throw_type(ctx, "shadow root has no host"))?,
        _ => {
            return Err(Exception::throw_type(
                ctx,
                "innerHTML requires an element or shadow root",
            ));
        }
    };
    Ok(html_fragment_context(&name))
}

// https://html.spec.whatwg.org/multipage/urls-and-fetching.html#is-a-registrable-domain-suffix-of-or-is-equal-to
fn registrable_domain_suffix(value: &str, original: &str) -> Option<String> {
    let host = url::Host::parse(value).ok()?;
    let url::Host::Domain(host) = &host else {
        return None;
    };
    let parsed_original = url::Host::parse(original).ok()?;
    let url::Host::Domain(parsed_original) = &parsed_original else {
        return None;
    };
    if host == parsed_original {
        return Some(host.clone());
    }
    if !parsed_original.ends_with(&format!(".{host}")) {
        return None;
    }
    if net::is_public_suffix(host) {
        return None;
    }
    let suffix = public_suffix(parsed_original)?;
    if suffix.ends_with(&format!(".{host}")) {
        return None;
    }
    Some(host.clone())
}

// https://url.spec.whatwg.org/#host-public-suffix
fn public_suffix(host: &str) -> Option<&str> {
    let mut candidate = host;
    loop {
        if net::is_public_suffix(candidate) {
            return Some(candidate);
        }
        let (_, rest) = candidate.split_once('.')?;
        candidate = rest;
    }
}

// https://html.spec.whatwg.org/multipage/interaction.html#visibility-state
fn page_hidden(ctx: &Ctx<'_>) -> bool {
    world(ctx).is_ok_and(|world| world.borrow().runtime.page_state.borrow().hidden)
}

// https://html.spec.whatwg.org/multipage/interaction.html#dom-documentorshadowroot-activeelement
pub(crate) fn body_or_document_element<'js>(
    ctx: &Ctx<'js>,
    document: NodeId,
) -> Result<Value<'js>> {
    let world = world(ctx)?;
    let fallback = {
        let world = world.borrow();
        let Some(parsed) = world.document(document) else {
            return Ok(Value::new_null(ctx.clone()));
        };
        document_first(&parsed, "body")
            .or_else(|| document_first_child(&parsed, |data| matches!(data, NodeData::Element(_))))
    };
    match fallback {
        Some(node) => wrap_node(ctx, node),
        None => Ok(Value::new_null(ctx.clone())),
    }
}
