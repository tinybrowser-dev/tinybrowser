// https://html.spec.whatwg.org/multipage/parsing.html#serialising-html-fragments
// https://w3c.github.io/DOM-Parsing/#xml-serialization

use crate::{CustomElementRegistry, NodeData};
use dom::NodeId;
use markup5ever::QualName;

use crate::documents::WebDocRef;
use crate::dom_string::DomString;
use crate::web_dom::custom_element_registry::{is_global, is_null};
use crate::web_dom::tree::{html_namespace, qualified_name, svg_namespace};

#[derive(Default)]
pub struct HtmlOutput(Vec<u16>);

impl HtmlOutput {
    fn push_str(&mut self, text: &str) {
        self.0.extend(text.encode_utf16());
    }

    fn push_units(&mut self, units: &[u16]) {
        self.0.extend_from_slice(units);
    }

    fn push_dom(&mut self, text: &DomString) {
        self.push_units(&text.units());
    }

    #[must_use]
    pub fn finish(self) -> DomString {
        DomString::from_utf16(self.0)
    }
}

// https://html.spec.whatwg.org/multipage/dynamic-markup-insertion.html#gethtmloptions
#[derive(Clone, Copy, Default)]
pub struct SerializedShadowRoots<'a> {
    pub serializable: bool,
    pub listed: &'a [NodeId],
}

// https://html.spec.whatwg.org/multipage/parsing.html#serialises-as-void
fn serializes_as_void(name: &QualName) -> bool {
    name.ns == html_namespace()
        && matches!(
            name.local.as_str(),
            "area"
                | "base"
                | "basefont"
                | "bgsound"
                | "br"
                | "col"
                | "embed"
                | "frame"
                | "hr"
                | "img"
                | "input"
                | "keygen"
                | "link"
                | "menuitem"
                | "meta"
                | "param"
                | "source"
                | "track"
                | "wbr"
        )
}

// https://html.spec.whatwg.org/multipage/parsing.html#serialising-html-fragments
fn push_html_element_name(output: &mut HtmlOutput, name: &QualName) {
    if name.ns == html_namespace()
        || name.ns == svg_namespace()
        || name.ns.as_str() == "http://www.w3.org/1998/Math/MathML"
    {
        output.push_str(name.local.as_str());
    } else if let Some(prefix) = name.prefix.as_ref().filter(|prefix| !prefix.is_empty()) {
        output.push_str(prefix.as_str());
        output.push_str(":");
        output.push_str(name.local.as_str());
    } else {
        output.push_str(name.local.as_str());
    }
}

// https://html.spec.whatwg.org/multipage/parsing.html#attribute-s-serialized-name
fn push_html_attribute_name(output: &mut HtmlOutput, name: &QualName) {
    if name.ns.as_str().is_empty() {
        output.push_str(name.local.as_str());
    } else if name.ns.as_str() == "http://www.w3.org/XML/1998/namespace" {
        output.push_str("xml:");
        output.push_str(name.local.as_str());
    } else if name.ns.as_str() == "http://www.w3.org/2000/xmlns/" {
        if name.local.as_str() == "xmlns" {
            output.push_str("xmlns");
        } else {
            output.push_str("xmlns:");
            output.push_str(name.local.as_str());
        }
    } else if name.ns.as_str() == "http://www.w3.org/1999/xlink" {
        output.push_str("xlink:");
        output.push_str(name.local.as_str());
    } else if let Some(prefix) = name.prefix.as_ref().filter(|prefix| !prefix.is_empty()) {
        output.push_str(prefix.as_str());
        output.push_str(":");
        output.push_str(name.local.as_str());
    } else {
        output.push_str(name.local.as_str());
    }
}

fn push_escaped_html_text(output: &mut HtmlOutput, text: &DomString) {
    for &unit in text.units().iter() {
        match unit {
            0x26 => output.push_str("&amp;"),
            0x00a0 => output.push_str("&nbsp;"),
            0x3c => output.push_str("&lt;"),
            0x3e => output.push_str("&gt;"),
            _ => output.push_units(&[unit]),
        }
    }
}

fn push_escaped_html_attribute(output: &mut HtmlOutput, value: &DomString) {
    for &unit in value.units().iter() {
        match unit {
            0x26 => output.push_str("&amp;"),
            0x00a0 => output.push_str("&nbsp;"),
            0x22 => output.push_str("&quot;"),
            _ => output.push_units(&[unit]),
        }
    }
}

// https://html.spec.whatwg.org/multipage/parsing.html#get-the-inherited-custom-element-registry
fn inherited_registry(doc: WebDocRef<'_>, id: NodeId) -> CustomElementRegistry {
    let parent = doc
        .base()
        .get_node(id)
        .and_then(|node| node.parent)
        .and_then(|parent| doc.base().get_node(parent));
    match parent.map(|parent| (parent.id, &parent.data)) {
        // https://html.spec.whatwg.org/multipage/scripting.html#template-contents — the contents belong to an inert document, whose registry is null.
        Some((_, NodeData::Fragment { host: Some(_) })) => CustomElementRegistry::Null,
        None | Some((_, NodeData::Fragment { host: None })) => doc.base().custom_element_registry(),
        Some((parent, _)) => doc.base().look_up_custom_element_registry(parent),
    }
}

// https://html.spec.whatwg.org/multipage/parsing.html#html-fragment-serialisation-algorithm
fn serializes_registry(
    doc: WebDocRef<'_>,
    id: NodeId,
    name: &QualName,
    attributes: &[crate::Attribute],
) -> bool {
    let registry = doc.base().look_up_custom_element_registry(id);
    if name.ns != html_namespace() || is_global(doc.doc, registry) {
        return false;
    }
    let inherited = inherited_registry(doc, id);
    let is_inherited =
        registry == inherited || (is_null(doc.doc, registry) && is_null(doc.doc, inherited));
    !is_inherited
        && !attributes.iter().any(|attribute| {
            attribute.name.ns.as_str().is_empty()
                && attribute.name.local.as_str() == "customelementregistry"
        })
}

// https://html.spec.whatwg.org/multipage/parsing.html#serialising-html-fragments
fn serialize_html_element(
    doc: WebDocRef<'_>,
    id: NodeId,
    name: &QualName,
    attributes: &[crate::Attribute],
    shadow_roots: SerializedShadowRoots<'_>,
    output: &mut HtmlOutput,
) {
    output.push_str("<");
    push_html_element_name(output, name);
    let is_value = doc
        .base()
        .get_node(id)
        .and_then(crate::Node::element_data)
        .and_then(crate::ElementData::is_value);
    if let Some(is_value) = is_value
        && !attributes.iter().any(|attribute| {
            attribute.name.ns.as_str().is_empty() && attribute.name.local.as_str() == "is"
        })
    {
        output.push_str(" is=\"");
        push_escaped_html_attribute(output, &crate::DomString::from(&**is_value));
        output.push_str("\"");
    }
    if serializes_registry(doc, id, name, attributes) {
        output.push_str(" customelementregistry=\"\"");
    }
    for attribute in attributes {
        output.push_str(" ");
        push_html_attribute_name(output, &attribute.name);
        output.push_str("=\"");
        push_escaped_html_attribute(output, &attribute.value);
        output.push_str("\"");
    }
    output.push_str(">");
    if serializes_as_void(name) {
        return;
    }
    serialize_html_contents(doc, id, shadow_roots, output);
    output.push_str("</");
    push_html_element_name(output, name);
    output.push_str(">");
}

// https://html.spec.whatwg.org/multipage/parsing.html#serialising-html-fragments
fn serialize_html_contents(
    doc: WebDocRef<'_>,
    id: NodeId,
    shadow_roots: SerializedShadowRoots<'_>,
    output: &mut HtmlOutput,
) {
    let base = doc.base();
    let container = crate::web_dom::tree::template_contents(base, id).unwrap_or(id);
    if let Some(shadow) = crate::web_dom::tree::shadow_root(base, id) {
        serialize_shadow_root(doc, shadow, shadow_roots, output);
    }
    let Some(node) = base.get_node(container) else {
        return;
    };
    let parent = node.element_data().map(|element| &element.name);
    for child in node.children_iter(base.tree()) {
        serialize_html_node(doc, child, parent, shadow_roots, output);
    }
}

// https://html.spec.whatwg.org/multipage/parsing.html#serialising-html-fragments
fn serialize_shadow_root(
    doc: WebDocRef<'_>,
    shadow: NodeId,
    shadow_roots: SerializedShadowRoots<'_>,
    output: &mut HtmlOutput,
) {
    let Some(NodeData::ShadowRoot { init, .. }) =
        doc.base().get_node(shadow).map(|node| &node.data)
    else {
        return;
    };
    let serialized =
        (shadow_roots.serializable && init.serializable) || shadow_roots.listed.contains(&shadow);
    if !serialized {
        return;
    }
    output.push_str("<template shadowrootmode=\"");
    output.push_str(if init.closed { "closed" } else { "open" });
    output.push_str("\"");
    if init.delegates_focus {
        output.push_str(" shadowrootdelegatesfocus=\"\"");
    }
    if init.serializable {
        output.push_str(" shadowrootserializable=\"\"");
    }
    if init.manual_slot_assignment {
        output.push_str(" shadowrootslotassignment=\"manual\"");
    }
    if init.clonable {
        output.push_str(" shadowrootclonable=\"\"");
    }
    // https://html.spec.whatwg.org/multipage/parsing.html#html-fragment-serialisation-algorithm
    let document_registry = doc.base().custom_element_registry();
    let same_registry = (is_null(doc.doc, document_registry)
        && is_null(doc.doc, init.custom_element_registry))
        || (is_global(doc.doc, document_registry)
            && is_global(doc.doc, init.custom_element_registry));
    if !same_registry {
        output.push_str(" shadowrootcustomelementregistry=\"\"");
    }
    output.push_str(">");
    serialize_html_contents(doc, shadow, shadow_roots, output);
    output.push_str("</template>");
}

// https://html.spec.whatwg.org/multipage/parsing.html#serialising-html-fragments
fn serializes_as_raw_text(parent: &QualName, scripting_enabled: bool) -> bool {
    parent.ns == html_namespace()
        && match parent.local.as_str() {
            "style" | "script" | "xmp" | "iframe" | "noembed" | "noframes" | "plaintext" => true,
            "noscript" => scripting_enabled,
            _ => false,
        }
}

fn serialize_html_node(
    doc: WebDocRef<'_>,
    id: NodeId,
    parent: Option<&QualName>,
    shadow_roots: SerializedShadowRoots<'_>,
    output: &mut HtmlOutput,
) {
    let base = doc.base();
    let Some(node) = base.get_node(id) else {
        return;
    };
    match &node.data {
        NodeData::Element(element) => {
            let name = element.name.clone();
            let attributes = element.attrs.iter().cloned().collect::<Vec<_>>();
            serialize_html_element(doc, id, &name, &attributes, shadow_roots, output);
        }
        NodeData::AnonymousBlock(_) | NodeData::Fragment { .. } | NodeData::ShadowRoot { .. } => {
            for child in node.children_iter(base.tree()) {
                serialize_html_node(doc, child, parent, shadow_roots, output);
            }
        }
        NodeData::Text(data) => {
            if parent.is_some_and(|name| serializes_as_raw_text(name, base.scripting_enabled())) {
                output.push_dom(&data.content);
            } else {
                push_escaped_html_text(output, &data.content);
            }
        }
        NodeData::Comment { contents } => {
            output.push_str("<!--");
            output.push_dom(contents);
            output.push_str("-->");
        }
        // https://html.spec.whatwg.org/multipage/parsing.html#serialising-html-fragments
        NodeData::CDataSection { contents } => {
            if parent.is_some_and(|name| serializes_as_raw_text(name, base.scripting_enabled())) {
                output.push_dom(contents);
            } else {
                push_escaped_html_text(output, contents);
            }
        }
        NodeData::Doctype { name, .. } => {
            output.push_str("<!DOCTYPE ");
            output.push_str(name);
            output.push_str(">");
        }
        NodeData::ProcessingInstruction {
            target, contents, ..
        } => {
            output.push_str("<?");
            output.push_str(target);
            output.push_str(" ");
            output.push_dom(contents);
            output.push_str("?>");
        }
        NodeData::Document(_) => {}
    }
}

#[must_use]
pub fn serialize_html_children(
    doc: WebDocRef<'_>,
    parent: NodeId,
    shadow_roots: SerializedShadowRoots<'_>,
) -> DomString {
    let mut output = HtmlOutput(Vec::new());
    let serializes = doc
        .base()
        .get_node(parent)
        .and_then(|node| node.element_data())
        .is_none_or(|element| !serializes_as_void(&element.name));
    if serializes {
        serialize_html_contents(doc, parent, shadow_roots, &mut output);
    }
    output.finish()
}

#[must_use]
pub fn serialize_html_outer(
    doc: WebDocRef<'_>,
    id: NodeId,
    name: &QualName,
    attributes: &[crate::Attribute],
) -> DomString {
    let mut output = HtmlOutput(Vec::new());
    serialize_html_element(
        doc,
        id,
        name,
        attributes,
        SerializedShadowRoots::default(),
        &mut output,
    );
    output.finish()
}

// https://html.spec.whatwg.org/multipage/parsing.html#serialising-html-fragments
#[must_use]
pub fn splice_before_close_tag(shell: DomString, children: &DomString) -> DomString {
    let units = shell.units();
    let Some(end) = units.iter().rposition(|unit| *unit == u16::from(b'<')) else {
        return shell;
    };
    let mut merged = units[..end].to_vec();
    merged.extend(children.units().iter().copied());
    merged.extend_from_slice(&units[end..]);
    DomString::from_utf16(merged)
}

fn push_escaped_xml_text(output: &mut HtmlOutput, text: &DomString) {
    for &unit in text.units().iter() {
        match unit {
            0x26 => output.push_str("&amp;"),
            0x3c => output.push_str("&lt;"),
            0x3e => output.push_str("&gt;"),
            _ => output.push_units(&[unit]),
        }
    }
}

fn push_escaped_xml_attribute(output: &mut HtmlOutput, value: &DomString) {
    for &unit in value.units().iter() {
        match unit {
            0x26 => output.push_str("&amp;"),
            0x22 => output.push_str("&quot;"),
            0x3c => output.push_str("&lt;"),
            0x3e => output.push_str("&gt;"),
            0x09 => output.push_str("&#x9;"),
            0x0a => output.push_str("&#xA;"),
            0x0d => output.push_str("&#xD;"),
            _ => output.push_units(&[unit]),
        }
    }
}

// https://w3c.github.io/DOM-Parsing/#xml-serialization
pub fn serialize_xml_element(
    doc: WebDocRef<'_>,
    id: NodeId,
    name: &QualName,
    attributes: &[crate::Attribute],
    output: &mut HtmlOutput,
) {
    let base = doc.base();
    output.push_str("<");
    output.push_str(&qualified_name(name));
    for attribute in attributes {
        output.push_str(" ");
        output.push_str(&qualified_name(&attribute.name));
        output.push_str("=\"");
        push_escaped_xml_attribute(output, &attribute.value);
        output.push_str("\"");
    }
    let children: Vec<NodeId> = base.get_node(id).map_or_default(|node| {
        if crate::web_dom::tree::is_template_tag(name) {
            crate::web_dom::tree::template_contents(base, id)
                .and_then(|fragment| {
                    base.get_node(fragment)
                        .map(|node| node.children_iter(base.tree()).collect())
                })
                .unwrap_or_default()
        } else {
            node.children_iter(base.tree()).collect()
        }
    });
    if children.is_empty() {
        output.push_str("/>");
        return;
    }
    output.push_str(">");
    for child in children {
        serialize_xml_node(doc, child, output);
    }
    output.push_str("</");
    output.push_str(&qualified_name(name));
    output.push_str(">");
}

pub fn serialize_xml_node(doc: WebDocRef<'_>, id: NodeId, output: &mut HtmlOutput) {
    let base = doc.base();
    let Some(node) = base.get_node(id) else {
        return;
    };
    match &node.data {
        NodeData::Document(_)
        | NodeData::AnonymousBlock(_)
        | NodeData::Fragment { .. }
        | NodeData::ShadowRoot { .. } => {
            for child in node.children_iter(base.tree()) {
                serialize_xml_node(doc, child, output);
            }
        }
        NodeData::Element(element) => {
            let name = element.name.clone();
            let attributes = element.attrs.iter().cloned().collect::<Vec<_>>();
            serialize_xml_element(doc, id, &name, &attributes, output);
        }
        NodeData::Text(data) => push_escaped_xml_text(output, &data.content),
        NodeData::Comment { contents } => {
            output.push_str("<!--");
            output.push_dom(contents);
            output.push_str("-->");
        }
        // https://w3c.github.io/DOM-Parsing/#xml-serializing-a-documenttype-node
        // https://w3c.github.io/DOM-Parsing/#xml-serializing-a-processinginstruction-node
        // https://w3c.github.io/DOM-Parsing/#xml-serializing-a-cdatasection-node
        NodeData::Doctype {
            name,
            public_id,
            system_id,
        } => {
            output.push_str("<!DOCTYPE ");
            output.push_str(name);
            if !public_id.is_empty() {
                output.push_str(" PUBLIC \"");
                output.push_str(public_id);
                output.push_str("\"");
                if !system_id.is_empty() {
                    output.push_str(" \"");
                    output.push_str(system_id);
                    output.push_str("\"");
                }
            } else if !system_id.is_empty() {
                output.push_str(" SYSTEM \"");
                output.push_str(system_id);
                output.push_str("\"");
            }
            output.push_str(">");
        }
        NodeData::ProcessingInstruction {
            target, contents, ..
        } => {
            output.push_str("<?");
            output.push_str(target);
            output.push_str(" ");
            output.push_dom(contents);
            output.push_str("?>");
        }
        NodeData::CDataSection { contents } => {
            output.push_str("<![CDATA[");
            output.push_dom(contents);
            output.push_str("]]>");
        }
    }
}

#[must_use]
pub fn serialize_xml_children(doc: WebDocRef<'_>, parent: NodeId) -> DomString {
    let base = doc.base();
    let mut output = HtmlOutput(Vec::new());
    if let Some(node) = base.get_node(parent) {
        for child in node.children_iter(base.tree()) {
            serialize_xml_node(doc, child, &mut output);
        }
    }
    output.finish()
}
