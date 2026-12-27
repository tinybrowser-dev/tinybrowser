use super::{
    NodeContext, create_node, throw_dom, validate_and_extract, world, world_for_node,
    wrap_new_document, wrap_new_document_in_world, wrap_node,
};

use super::node::document::DeclarativeShadowRoots;

use crate::dom::tree::NodeId;
use crate::js::world::{Handle, World};
use std::cell::RefCell;
use std::rc::Rc;

use markup5ever::{LocalName, QualName};

use rquickjs::{Ctx, Exception, Result, Value, class::Trace};

// https://dom.spec.whatwg.org/#interface-domimplementation
#[derive(Trace, rquickjs::JsLifetime)]
pub struct JsImplementation {
    pub(crate) document: Handle,
    pub(crate) pin: crate::js::node_wrappers::NodePin,
}

include!(concat!(env!("OUT_DIR"), "/DOMImplementation.rs"));

impl<'js> dom_implementation_generated::DOMImplementation<'js> for JsImplementation {
    // https://dom.spec.whatwg.org/#dom-domimplementation-hasfeature
    fn has_feature(&self, _ctx: Ctx<'js>) -> Result<bool> {
        Ok(true)
    }

    // https://dom.spec.whatwg.org/#dom-domimplementation-createdocumenttype
    fn create_document_type(
        &self,
        ctx: Ctx<'js>,
        name: rquickjs::String<'js>,
        public_id: rquickjs::String<'js>,
        system_id: rquickjs::String<'js>,
    ) -> Result<Value<'js>> {
        let name = name.to_string()?;
        let public_id = public_id.to_string()?;
        let system_id = system_id.to_string()?;
        if !valid_doctype_name(&name) {
            return Err(throw_dom(
                &ctx,
                "InvalidCharacterError",
                "doctype name contains invalid characters",
            ));
        }
        // https://dom.spec.whatwg.org/#dom-domimplementation-createdocumenttype
        create_node(&ctx, self.document.0, |parsed| {
            parsed
                .doc_mut()
                .create_doctype(&name, &public_id, &system_id)
        })
    }

    // https://dom.spec.whatwg.org/#dom-domimplementation-createdocument
    fn create_document(
        &self,
        ctx: Ctx<'js>,
        namespace: Option<rquickjs::String<'js>>,
        qualified: rquickjs::String<'js>,
        doctype: Option<super::host::NodeReference>,
    ) -> Result<Value<'js>> {
        let namespace = namespace
            .map(|value| value.to_string())
            .transpose()?
            .unwrap_or_default();
        let qualified = qualified.to_string()?;
        let content_type = match namespace.as_str() {
            "http://www.w3.org/1999/xhtml" => "application/xhtml+xml",
            "http://www.w3.org/2000/svg" => "image/svg+xml",
            _ => "application/xml",
        };
        // https://dom.spec.whatwg.org/#dom-domimplementation-createdocument
        let root = if qualified.is_empty() {
            None
        } else {
            Some(validate_and_extract(
                &ctx,
                (!namespace.is_empty()).then_some(namespace.as_str()),
                &qualified,
                NodeContext::Element,
            )?)
        };
        let world_rc = world_for_node(&ctx, self.document.0)?;
        let parsed = new_script_document(&world_rc, content_type);
        // https://dom.spec.whatwg.org/#dom-domimplementation-createdocument
        let document_id = parsed.id;
        let document_root = world_rc.borrow_mut().add_document(parsed);
        world_rc
            .borrow()
            .registry()
            .borrow_mut()
            .insert_document(document_id, &world_rc);
        if let Some(super::host::NodeReference::Tree(doctype_id)) = doctype {
            append_adopted_doctype(&ctx, document_root, doctype_id)?;
        }
        if let Some(name) = root {
            let world = world_rc.borrow();
            let Some(mut parsed) = world.document_mut(document_root) else {
                return Err(rquickjs::Exception::throw_type(&ctx, "no document"));
            };
            let element = parsed.mutate().create_element(name, Vec::new());
            parsed.mutate().append_children(document_root, &[element]);
        }
        wrap_node(&ctx, document_root)
    }

    // https://dom.spec.whatwg.org/#dom-domimplementation-createhtmldocument
    fn create_html_document(
        &self,
        ctx: Ctx<'js>,
        title: Option<rquickjs::String<'js>>,
    ) -> Result<Value<'js>> {
        let title = title.map(|title| title.to_string()).transpose()?;
        let owner = world_for_node(&ctx, self.document.0)?;
        let mut parsed = new_script_document(&owner, "text/html");
        {
            let documents = Rc::clone(&owner.borrow().runtime.documents);
            let mut documents = documents.borrow_mut();
            let mut view = documents.view_mut(&mut parsed);
            // https://dom.spec.whatwg.org/#dom-domimplementation-createhtmldocument
            let document_root = view.document.base.root_node_id();
            let doctype = view.doc_mut().create_doctype("html", "", "");
            let mut mutator = view.mutate();
            mutator.append_children(document_root, &[doctype]);
            let html = mutator.create_element(html_element_name("html"), Vec::new());
            mutator.append_children(document_root, &[html]);
            let head = mutator.create_element(html_element_name("head"), Vec::new());
            mutator.append_children(html, &[head]);
            if let Some(title) = title {
                let element = mutator.create_element(html_element_name("title"), Vec::new());
                mutator.append_children(head, &[element]);
                let text = mutator.create_text_node(&title);
                mutator.append_children(element, &[text]);
            }
            let body = mutator.create_element(html_element_name("body"), Vec::new());
            mutator.append_children(html, &[body]);
        }
        wrap_new_document_in_world(&ctx, parsed, &owner)
    }
}

// https://dom.spec.whatwg.org/#concept-node-adopt
fn append_adopted_doctype(ctx: &Ctx<'_>, document: NodeId, doctype: NodeId) -> Result<()> {
    super::clone::adopt_across_documents(ctx, document, doctype)?;
    let world = world_for_node(ctx, document)?;
    let world = world.borrow();
    let Some(mut parsed) = world.document_mut(document) else {
        return Err(rquickjs::Exception::throw_type(ctx, "no document"));
    };
    parsed.mutate().append_children(document, &[doctype]);
    Ok(())
}

pub(super) fn new_script_document(
    world: &Rc<RefCell<World>>,
    content_type: &'static str,
) -> crate::Parsed {
    let world = world.borrow();
    let font_ctx = world.runtime.font_ctx.clone();
    world
        .runtime
        .documents
        .borrow_mut()
        .create_script(content_type, font_ctx)
}

fn html_element_name(local: &str) -> QualName {
    QualName::new(
        None,
        crate::dom::tree::html_namespace(),
        LocalName::from(local),
    )
}

// https://dom.spec.whatwg.org/#valid-doctype-name
fn valid_doctype_name(name: &str) -> bool {
    !name
        .chars()
        .any(|c| matches!(c, '\t' | '\n' | '\u{c}' | '\r' | ' ' | '\0' | '>'))
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-parsing-and-serialization
#[derive(Trace, rquickjs::JsLifetime)]
pub struct JsDomParser {
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-domparser-parsefromstring
    url: String,
}

include!(concat!(env!("OUT_DIR"), "/DOMParser.rs"));

impl<'js> dom_parser_generated::DOMParser<'js> for JsDomParser {
    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-domparser-domparser
    fn constructor(ctx: &Ctx<'js>) -> Result<Self> {
        Ok(Self {
            url: world(ctx)?.borrow().doc().document_url.as_str().to_owned(),
        })
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-domparser-parsefromstring
    fn parse_from_string(
        &self,
        ctx: Ctx<'js>,
        source: rquickjs::String<'js>,
        type_: dom_parser_generated::DOMParserSupportedType,
    ) -> Result<Value<'js>> {
        parse_string_document(
            &ctx,
            &source,
            type_.as_str(),
            &self.url,
            DeclarativeShadowRoots::Ignore,
        )
    }
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-domparser-parsefromstring
// https://xhr.spec.whatwg.org/#document-response
fn parse_string_document<'js>(
    ctx: &Ctx<'js>,
    source: &rquickjs::String<'js>,
    content_type: &'static str,
    url: &str,
    declarative_shadow_roots: DeclarativeShadowRoots,
) -> Result<Value<'js>> {
    // https://crbug.com/40814739
    let source = String::from_utf16_lossy(&source.to_utf16()?);
    let world = world(ctx)?;
    let (font_ctx, documents) = {
        let world = world.borrow();
        (
            world.runtime.font_ctx.clone(),
            Rc::clone(&world.runtime.documents),
        )
    };
    let base = url.parse::<url::Url>().map_or_else(
        |_| crate::render::INVALID_BASE_URL.to_owned(),
        |url| crate::render::layout_base_url(&url),
    );
    let mut parsed = if content_type == "text/html" {
        let mut parsed = documents.borrow_mut().parse_html(
            &source,
            layout::DocumentConfig {
                base_url: Some(base),
                font_ctx: Some(font_ctx),
                ua_stylesheets: Vec::new(),
                allow_declarative_shadow_roots: declarative_shadow_roots
                    == DeclarativeShadowRoots::Allow,
                // https://html.spec.whatwg.org/multipage/webappapis.html#concept-n-noscript
                scripting_enabled: false,
                ..layout::DocumentConfig::default()
            },
        );
        parsed.content_type = content_type;
        parsed.ready_state = crate::ReadyState::Complete;
        parsed
    } else {
        documents
            .borrow_mut()
            .parse_xml_document(&source, content_type, base, font_ctx)
    };
    documents
        .borrow_mut()
        .view_mut(&mut parsed)
        .doc_mut()
        .mark_all_scripts_started();
    parsed.url = Some(url.to_owned());
    wrap_new_document(ctx, parsed)
}

// https://xhr.spec.whatwg.org/#document-response
pub(super) fn install_xhr_parse(ctx: &Ctx<'_>) -> Result<()> {
    crate::js::host_fn::register_host_fns!(
        crate::js::bridge::object(ctx)?,
        ctx,
        [("__tbXhrParseDocument", 3, wrap_xhr_parse_document)]
    );
    Ok(())
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-document-parsehtmlunsafe
pub(super) fn install_document_parse(ctx: &Ctx<'_>) -> Result<()> {
    crate::js::host_fn::register_host_fns!(
        crate::js::bridge::object(ctx)?,
        ctx,
        [("__tbParseHTMLDocument", 1, wrap_parse_html_document)]
    );
    Ok(())
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-parsehtmlunsafe
fn parse_html_document<'js>(ctx: Ctx<'js>, source: Value<'js>) -> Result<Value<'js>> {
    let source = source.get::<rquickjs::String>()?;
    parse_string_document(
        &ctx,
        &source,
        "text/html",
        "about:blank",
        DeclarativeShadowRoots::Allow,
    )
}

fn xhr_parse_document<'js>(
    ctx: Ctx<'js>,
    source: rquickjs::String<'js>,
    content_type: String,
    url: String,
) -> Result<Value<'js>> {
    let content_type: &'static str = match content_type.as_str() {
        "text/html" => "text/html",
        "text/xml" => "text/xml",
        "application/xml" => "application/xml",
        "application/xhtml+xml" => "application/xhtml+xml",
        "image/svg+xml" => "image/svg+xml",
        _ => {
            return Err(Exception::throw_type(
                &ctx,
                "Unknown XML response content type.",
            ));
        }
    };
    parse_string_document(
        &ctx,
        &source,
        content_type,
        &url,
        DeclarativeShadowRoots::Ignore,
    )
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#xmlserializer
#[derive(Trace, rquickjs::JsLifetime)]
pub struct JsXmlSerializer;

include!(concat!(env!("OUT_DIR"), "/XMLSerializer.rs"));

impl<'js> xml_serializer_generated::XMLSerializer<'js> for JsXmlSerializer {
    fn constructor(_ctx: &Ctx<'js>) -> Result<Self> {
        Ok(Self)
    }

    // https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#dom-xmlserializer-serializetostring
    fn serialize_to_string(
        &self,
        ctx: Ctx<'js>,
        root: super::host::NodeReference,
    ) -> Result<rquickjs::String<'js>> {
        // https://w3c.github.io/DOM-Parsing/#dfn-xml-serialization-algorithm
        let Some(id) = root.tree() else {
            return rquickjs::String::from_str(ctx.clone(), "");
        };
        let owner = world_for_node(&ctx, id)?;
        let text = owner.borrow().document(id).map_or_else(
            crate::dom_string::DomString::default,
            |parsed| {
                let mut output = crate::dom::serialization::HtmlOutput::default();
                crate::dom::serialization::serialize_xml_node(parsed.doc(), id, &mut output);
                output.finish()
            },
        );
        crate::js::bindings::dom_string(&ctx, &text)
    }
}
crate::js::host_fn::host_fn!(wrap_xhr_parse_document = xhr_parse_document(ctx, source: rquickjs::String<'js>, content_type: String, url: String) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_parse_html_document = parse_html_document(ctx, source: Value<'js>) -> try Value<'js>);
