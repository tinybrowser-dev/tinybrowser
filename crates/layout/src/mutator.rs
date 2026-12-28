use dom::NodeId;
use markup5ever::{LocalName, ns};
use std::collections::HashSet;
use std::mem;
use std::ops::{Deref, DerefMut};
use style::StyledNodeExt;

use crate::document::{ImageKey, ImageOutcome, ImageRequestState, ImageRequestStatus};
use crate::layout::damage::ALL_DAMAGE;
use crate::net::PendingResourceKind;
use crate::node::{
    CanvasData, CustomElementRegistry, Dirtiness, NodeFlags, ShadowRootInit, SpecialElementData,
};
use crate::stylo_driver::DeviceChanges;
use crate::stylo_taffy::CopyStyleGetters;
use crate::util::ImageType;
use crate::{
    Attribute, BaseDocument, DocMut, DocRef, ElementData, FormControlState, Node, NodeData,
    QualName, local_name, nsname,
};
use dom::shadow_host::is_valid_shadow_host;
use dom::shell::Viewport;
use selectors::matching::ElementSelectorFlags;
use servo_style::Atom;
use servo_style::invalidation::element::invalidation_map::TSStateForInvalidation;
use servo_style::invalidation::element::restyle_hints::RestyleHint;
use servo_style::stylesheets::OriginSet;
use servo_style::values::AtomIdent;
use style_dom::ElementState;
use thin_vec::ThinVec;

macro_rules! tag_and_attr {
    ($tag:tt, $attr:tt) => {
        (&local_name!($tag), &local_name!($attr))
    };
}

macro_rules! devtools {
    ($mutr:expr, $record:expr) => {};
}

#[derive(Debug, Clone)]
pub enum AppendTextErr {
    NotTextNode,
}

fn node_inside_shadow(doc: DocRef<'_>, node_id: NodeId) -> bool {
    let mut current = doc.nodes[node_id].parent;
    while let Some(id) = current {
        if matches!(doc.nodes[id].data, NodeData::ShadowRoot { .. }) {
            return true;
        }
        current = doc.nodes[id].parent;
    }
    false
}

enum SpecialOp {
    LoadImage(NodeId),
    LoadObject(NodeId),
    LoadStylesheet(NodeId),
    LoadStylesheetPi(NodeId),
    UnloadStylesheet(NodeId),
    UnloadStylesheetPi(NodeId),
    LoadCustomPaintSource(NodeId),
    ProcessControl(NodeId),
}

pub struct DocumentMutator<'doc> {
    pub doc: DocMut<'doc>,

    eager_op_queue: Vec<SpecialOp>,

    title_node: Option<NodeId>,
    style_nodes: HashSet<NodeId>,
    form_nodes: HashSet<NodeId>,

    // https://html.spec.whatwg.org/multipage/semantics.html#the-style-element — while the HTML parser streams text into a `<style>` element, its sheet is processed only when the element is popped, so `style` recording is deferred for the duration of one parser callback.
    defer_style_processing: bool,

    recompute_is_animating: bool,

    mutations_occurred: bool,
}

impl Drop for DocumentMutator<'_> {
    fn drop(&mut self) {
        self.flush(); // Defined at bottom of file
        if self.mutations_occurred {
            self.doc.request_redraw();
        }
    }
}

impl<'doc> DocumentMutator<'doc> {
    #[must_use]
    pub fn new(doc: DocMut<'doc>) -> DocumentMutator<'doc> {
        DocumentMutator {
            doc,
            eager_op_queue: Vec::new(),
            title_node: None,
            style_nodes: HashSet::new(),
            form_nodes: HashSet::new(),
            defer_style_processing: false,
            recompute_is_animating: false,
            mutations_occurred: false,
        }
    }

    #[must_use]
    pub fn node_has_parent(&self, node_id: NodeId) -> bool {
        self.doc.nodes[node_id].parent.is_some()
    }

    #[must_use]
    pub fn previous_sibling_id(&self, node_id: NodeId) -> Option<NodeId> {
        self.doc.nodes[node_id].prev_sibling
    }

    #[must_use]
    pub fn next_sibling_id(&self, node_id: NodeId) -> Option<NodeId> {
        self.doc.nodes[node_id].next_sibling
    }

    #[must_use]
    pub fn parent_id(&self, node_id: NodeId) -> Option<NodeId> {
        self.doc.nodes[node_id].parent
    }

    #[must_use]
    pub fn last_child_id(&self, node_id: NodeId) -> Option<NodeId> {
        self.doc.nodes[node_id].last_child_id()
    }

    #[must_use]
    pub fn child_ids(&self, node_id: NodeId) -> ThinVec<NodeId> {
        self.doc.nodes[node_id]
            .children_iter(self.doc.nodes)
            .collect()
    }

    #[must_use]
    pub fn element_name(&self, node_id: NodeId) -> Option<&QualName> {
        self.doc.nodes[node_id].element_data().map(|el| &el.name)
    }

    #[must_use]
    pub fn node_at_path(&self, start_node_id: NodeId, path: &[u8]) -> NodeId {
        let mut current = &self.doc.nodes[start_node_id];
        for i in path {
            let new_id = current
                .child_at(self.doc.nodes, *i as usize)
                .expect("valid child index in path");
            current = &self.doc.nodes[new_id];
        }
        current.id
    }

    pub fn create_comment_node(&mut self, contents: &str) -> NodeId {
        self.create_comment_node_dom(crate::DomString::from(contents))
    }

    pub fn create_comment_node_dom(&mut self, contents: crate::DomString) -> NodeId {
        self.doc.create_node(NodeData::Comment { contents })
    }

    pub fn create_doctype_node(&mut self, name: &str, public_id: &str, system_id: &str) -> NodeId {
        self.doc.create_node(NodeData::Doctype {
            name: name.to_string(),
            public_id: public_id.to_string(),
            system_id: system_id.to_string(),
        })
    }

    pub fn create_processing_instruction_node(&mut self, target: &str, contents: &str) -> NodeId {
        let attributes = dom::pseudo_attributes::parse(contents).unwrap_or_default();
        self.create_processing_instruction_node_with_attributes(target, contents, attributes)
    }

    pub fn create_processing_instruction_node_with_attributes(
        &mut self,
        target: &str,
        contents: &str,
        attributes: Vec<(String, String)>,
    ) -> NodeId {
        self.doc.create_node(NodeData::ProcessingInstruction {
            target: target.to_string(),
            contents: crate::DomString::from(contents),
            attributes,
        })
    }

    pub fn set_processing_instruction_data(&mut self, node_id: NodeId, data: &str) {
        self.set_processing_instruction_data_dom(node_id, crate::DomString::from(data));
    }

    pub fn set_processing_instruction_data_dom(&mut self, node_id: NodeId, data: crate::DomString) {
        let Some(node) = self.doc.nodes.get_mut(node_id) else {
            return;
        };
        let NodeData::ProcessingInstruction {
            contents,
            attributes,
            ..
        } = &mut node.data
        else {
            return;
        };
        *attributes = dom::pseudo_attributes::parse(data.as_lossy_str()).unwrap_or_default();
        *contents = data;
        self.refresh_pi_stylesheet(node_id);
    }

    // https://dom.spec.whatwg.org/#update-data-from-attributes
    #[must_use]
    pub fn set_processing_instruction_attributes(
        &mut self,
        node_id: NodeId,
        attributes: Vec<(String, String)>,
    ) -> String {
        let data = dom::pseudo_attributes::serialize(&attributes);
        let Some(node) = self.doc.nodes.get_mut(node_id) else {
            return data;
        };
        let NodeData::ProcessingInstruction {
            contents,
            attributes: stored,
            ..
        } = &mut node.data
        else {
            return data;
        };
        contents.clear();
        contents.push_str(&data);
        *stored = attributes;
        self.refresh_pi_stylesheet(node_id);
        data
    }

    // https://www.w3.org/TR/xml-stylesheet/
    fn refresh_pi_stylesheet(&mut self, node_id: NodeId) {
        let Some(node) = self.doc.nodes.get(node_id) else {
            return;
        };
        if !node.flags.is_in_document() {
            return;
        }
        let NodeData::ProcessingInstruction { target, .. } = &node.data else {
            return;
        };
        if !target.eq_ignore_ascii_case("xml-stylesheet") {
            return;
        }
        self.doc.pi_stylesheet_requests.remove(&node_id);
        self.unload_pi_stylesheet(node_id);
        self.load_pi_stylesheet(node_id);
    }

    pub fn create_cdata_section_node(&mut self, contents: &str) -> NodeId {
        self.doc.create_node(NodeData::CDataSection {
            contents: crate::DomString::from(contents),
        })
    }

    pub fn create_fragment_node(&mut self) -> NodeId {
        self.doc.create_node(NodeData::Fragment { host: None })
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#the-template-element
    #[must_use]
    pub fn is_template_element(&self, id: NodeId) -> bool {
        self.doc.get_node(id).is_some_and(|node| {
            node.data.downcast_element().is_some_and(|element| {
                element.name.ns == markup5ever::ns!(html)
                    && element.name.local == markup5ever::local_name!("template")
            })
        })
    }

    pub fn create_text_node(&mut self, text: &str) -> NodeId {
        self.create_text_node_dom(crate::DomString::from(text))
    }

    pub fn create_text_node_dom(&mut self, text: crate::DomString) -> NodeId {
        self.doc
            .create_node(NodeData::Text(crate::TextNodeData::new(text)))
    }

    pub fn create_element(&mut self, name: QualName, attrs: Vec<Attribute>) -> NodeId {
        let mut data = ElementData::new(name, attrs);
        // https://drafts.csswg.org/selectors-4/#attribute-case
        data.in_html_document = self.doc.is_html_document();
        let is_template = data.name.ns == markup5ever::ns!(html)
            && data.name.local == markup5ever::local_name!("template");

        let id = self.doc.create_node(NodeData::Element(Box::new(data)));
        if let Some(element) = self.doc.nodes[id].element_data() {
            let base = &mut *self.doc.doc;
            let url_extra_data = base.url_extra_data.clone();
            let quirks = base.quirks_mode();
            base.styles.flush_style_attribute(
                id,
                &element.attrs,
                &base.guard,
                &url_extra_data,
                quirks,
            );
        }

        if is_template {
            self.template_contents(id);
        }

        id
    }

    // https://dom.spec.whatwg.org/#element-custom-element-registry
    pub fn set_custom_element_registry(
        &mut self,
        node_id: NodeId,
        registry: CustomElementRegistry,
    ) {
        match self.doc.nodes.get_mut(node_id).map(|node| &mut node.data) {
            Some(NodeData::Element(element)) => element.set_custom_element_registry(registry),
            Some(NodeData::ShadowRoot { init, .. }) => init.custom_element_registry = registry,
            _ => {}
        }
    }

    pub fn deep_clone_node(&mut self, node_id: NodeId) -> NodeId {
        self.doc.deep_clone_node(node_id)
    }

    pub fn template_contents(&mut self, template: NodeId) -> NodeId {
        debug_assert!(
            self.is_template_element(template),
            "template contents belong on <template> only"
        );
        if let Some(contents) = self.try_template_contents(template) {
            if let Some(node) = self.doc.get_node_mut(contents)
                && let NodeData::Fragment { host } = &mut node.data
                && host.is_none()
            {
                *host = Some(template);
            }
            return contents;
        }
        let fragment = self.create_fragment_node();
        if let Some(node) = self.doc.get_node_mut(fragment)
            && let NodeData::Fragment { host } = &mut node.data
        {
            *host = Some(template);
        }
        if let Some(node) = self.doc.get_node_mut(template)
            && let Some(element) = node.data.downcast_element_mut()
        {
            element.set_template_contents(Some(fragment));
        }
        fragment
    }

    #[must_use]
    pub fn try_template_contents(&self, template_id: NodeId) -> Option<NodeId> {
        self.doc
            .get_node(template_id)
            .and_then(|node| node.element_data())
            .and_then(dom::ElementData::template_contents)
    }

    pub fn set_node_text(&mut self, node_id: NodeId, value: &str) {
        self.set_node_text_dom(node_id, crate::DomString::from(value));
    }

    pub fn set_node_text_dom(&mut self, node_id: NodeId, value: crate::DomString) {
        let node_is_in_document = self.doc.nodes[node_id].flags.is_in_document();
        let node = &mut self.doc.nodes[node_id];

        let text = match node.data {
            NodeData::Text(ref mut text) => text,
            NodeData::Comment { ref mut contents } => {
                if *contents != value {
                    *contents = value;
                }
                return;
            }
            _ => return,
        };

        let changed = text.content != value;
        if changed {
            self.mutations_occurred |= node_is_in_document;
            text.content = value;
            let parent_id = node.parent;
            self.doc.insert_damage(node_id, ALL_DAMAGE);
            self.doc.mark_ancestors_dirty(node_id);

            if let Some(parent_id) = parent_id {
                self.doc.insert_damage(parent_id, ALL_DAMAGE);
            }

            self.maybe_record_node(parent_id);
            if let Some(parent_id) = parent_id {
                self.note_placeholder_shown(parent_id);
            }
        }
    }

    pub fn append_text_to_node(
        &mut self,
        node_id: NodeId,
        text: &str,
    ) -> Result<(), AppendTextErr> {
        let node_is_in_document = self.doc.nodes[node_id].flags.is_in_document();
        self.doc.insert_damage(node_id, ALL_DAMAGE);
        self.doc.mark_ancestors_dirty(node_id);
        let node = &mut self.doc.nodes[node_id];
        let parent_id = node.parent;
        match node.text_data_mut() {
            Some(data) => {
                data.content.push_str(text);
                self.mutations_occurred |= node_is_in_document;
                if node_is_in_document {
                    devtools!(
                        self,
                        MutationRecord::CharacterDataChanged(CharacterDataChanged { node_id })
                    );
                }
                if let Some(parent_id) = parent_id {
                    self.note_placeholder_shown(parent_id);
                    self.doc.insert_damage(parent_id, ALL_DAMAGE);
                }
                // https://html.spec.whatwg.org/multipage/semantics.html#the-style-element
                self.maybe_record_node(parent_id);
                Ok(())
            }
            None => Err(AppendTextErr::NotTextNode),
        }
    }

    fn with_deferred_style_processing<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let was_deferring = self.defer_style_processing;
        self.defer_style_processing = true;
        let result = f(self);
        self.defer_style_processing = was_deferring;
        result
    }

    /// <https://html.spec.whatwg.org/multipage/semantics.html#the-style-element>
    pub fn append_text_to_node_parsing(
        &mut self,
        node_id: NodeId,
        text: &str,
    ) -> Result<(), AppendTextErr> {
        self.with_deferred_style_processing(|mutr| mutr.append_text_to_node(node_id, text))
    }

    /// <https://html.spec.whatwg.org/multipage/semantics.html#the-style-element>
    pub fn record_style_node(&mut self, node_id: NodeId) {
        let is_style = self.doc.get_node(node_id).is_some_and(|node| {
            node.flags.is_in_document()
                && node
                    .data
                    .downcast_element()
                    .is_some_and(|elem| elem.name.local == local_name!("style"))
        });
        if is_style {
            self.style_nodes.insert(node_id);
        }
    }

    pub fn add_attrs_if_missing(&mut self, node_id: NodeId, attrs: Vec<Attribute>) {
        self.doc.insert_damage(node_id, ALL_DAMAGE);
        let node = &mut self.doc.nodes[node_id];
        let element_data = node.element_data_mut().expect("Not an element");

        let existing_names = element_data
            .attrs
            .iter()
            .map(|e| e.name.clone())
            .collect::<HashSet<_>>();

        for attr in attrs
            .into_iter()
            .filter(|attr| !existing_names.contains(&attr.name))
        {
            self.set_attribute_dom(node_id, attr.name, attr.value);
        }
    }

    pub fn set_attribute(&mut self, node_id: NodeId, name: QualName, value: &str) {
        self.set_attribute_dom(node_id, name, crate::DomString::from(value));
    }

    pub fn set_attribute_dom(&mut self, node_id: NodeId, name: QualName, value: crate::DomString) {
        let changed = Self::is_control_attribute(&name).then(|| name.clone());
        self.write_attribute(node_id, name, value);
        self.doc.invalidate_relative_selectors_for_change(node_id);
        if let Some(changed) = changed {
            self.update_user_agent_shadow(node_id, &changed);
        }
    }

    #[expect(
        clippy::needless_pass_by_value,
        clippy::nonminimal_bool,
        clippy::too_many_lines,
        reason = "CSS layout/paint geometry and multi-branch spec rules"
    )]
    fn write_attribute(&mut self, node_id: NodeId, name: QualName, value: crate::DomString) {
        let quirks = self.doc.quirks_mode();
        let no_namespace = name.ns == markup5ever::ns!();
        let node_is_in_document = self.doc.nodes[node_id].flags.is_in_document();
        if node_is_in_document {
            self.doc.snapshot_node(node_id, &name.local);

            self.restyle_for_attribute_change(node_id, &name.local);
        }

        if name.expanded() == nsname!("id")
            && node_is_in_document
            && let Some(old_id) = self.doc.nodes[node_id]
                .element_data()
                .map(|element| element.id.clone())
        {
            if let Some(old_id) = old_id {
                self.doc.remove_from_id_map(&old_id, node_id);
            }
            self.doc.add_to_id_map(value.as_lossy_str(), node_id);
        }

        let refresh_placeholder = no_namespace
            && matches!(
                name.local,
                ref local
                    if local == &local_name!("value")
                        || local == &local_name!("placeholder")
                        || local == &local_name!("type")
            );
        let textarea_text_empty = refresh_placeholder
            && self.doc.nodes[node_id]
                .element_data()
                .is_some_and(|element| element.name.local == local_name!("textarea"))
            && self.doc.nodes[node_id]
                .text_content(self.doc.nodes)
                .is_empty();

        let node = &mut self.doc.nodes[node_id];

        let NodeData::Element(ref mut element) = node.data else {
            return;
        };

        self.mutations_occurred |= node_is_in_document;

        let value_changed = element
            .attrs
            .get(&name)
            .is_none_or(|existing| existing.value != value);
        let lossy_owned = if no_namespace {
            Some(value.as_lossy_str().to_owned())
        } else {
            None
        };
        element.attrs.set_dom(name.clone(), value);
        if name.ns == ns!() && crate::matches_tag!(&name.local, "required" | "type") {
            element.flush_required_state();
        }
        self.doc.styles.clear_presentational_hints(node_id);
        let node = &mut self.doc.nodes[node_id];
        let NodeData::Element(ref mut element) = node.data else {
            return;
        };
        if no_namespace && refresh_placeholder && name.local != local_name!("value") {
            element.sync_placeholder_shown(textarea_text_empty);
        }
        if no_namespace
            && matches!(
                name.local,
                ref local
                    if local == &local_name!("required")
                        || local == &local_name!("readonly")
                        || local == &local_name!("type")
                        || local == &local_name!("contenteditable")
            )
        {
            element.sync_form_selector_state();
        }

        if !no_namespace {
            return;
        }
        let value = lossy_owned.as_deref().unwrap_or("");

        if name.local == local_name!("tabindex")
            || name.local == local_name!("href")
            || name.local == local_name!("disabled")
        {
            element.flush_is_focussable();
        }

        if name.local == local_name!("href") {
            element.flush_link_state();
        }

        if name.local == local_name!("open") {
            element.flush_open_state();
        }

        let attr = &name.local;
        let checked_attribute =
            *attr == local_name!("checked") && element.name.local == local_name!("input");
        let selected_attribute =
            *attr == local_name!("selected") && element.name.local == local_name!("option");

        if name.expanded() == nsname!("media")
            && matches!(element.name.local.as_ref(), "style" | "link")
        {
            self.doc.update_stylesheet_media(node_id, value);
            return;
        }

        if name.expanded() == nsname!("id") {
            element.id = Some(Atom::from(value));
        }

        if name.expanded() == nsname!("class") {
            element.classes = crate::node::parse_classes(value);
        }

        if *attr == local_name!("value") {
            // https://html.spec.whatwg.org/multipage/input.html#concept-fe-value
            if !element
                .form_state()
                .is_some_and(FormControlState::dirty_value)
                && element.name.local == local_name!("input")
            {
                element.store_value(value.to_owned(), Dirtiness::Keep);
                let base = &mut *self.doc.doc;
                if let Some(input_data) = base.layout.text_input_data_mut(node_id)
                    && input_data.editor.raw_text() != value
                {
                    input_data.set_text(
                        &mut base.font_ctx.lock().unwrap(),
                        &mut base.layout_ctx,
                        value,
                    );
                    if refresh_placeholder {
                        element.sync_placeholder_shown(textarea_text_empty);
                    }
                } else if refresh_placeholder {
                    element.sync_placeholder_shown(textarea_text_empty);
                }
            } else if refresh_placeholder {
                element.sync_placeholder_shown(textarea_text_empty);
            }
            return;
        }

        // https://drafts.csswg.org/selectors/#checked-pseudo
        if *attr == local_name!("type") && element.name.local == local_name!("input") {
            element.sync_checked_state();
        }

        if checked_attribute
            && !element
                .form_state()
                .is_some_and(FormControlState::dirty_checkedness)
        {
            element.store_checkedness(true, Dirtiness::Keep);
        } else if selected_attribute
            && !element
                .form_state()
                .is_some_and(FormControlState::dirty_selectedness)
        {
            element.store_selectedness(true, Dirtiness::Keep);
        }

        if name.expanded() == nsname!("style") {
            let attrs = &self.doc.nodes[node_id].element_data().unwrap().attrs;
            let base = &mut *self.doc.doc;
            let url_extra_data = base.url_extra_data.clone();
            base.styles
                .flush_style_attribute(node_id, attrs, &base.guard, &url_extra_data, quirks);
            self.doc
                .set_restyle_hint(node_id, RestyleHint::RESTYLE_STYLE_ATTRIBUTE);
            return;
        }

        if *attr == local_name!("disabled") && element.can_be_disabled() {
            let disables_descendants = element.name.local == local_name!("fieldset")
                || element.name.local == local_name!("select")
                || element.name.local == local_name!("optgroup");
            self.doc.nodes.disable(node_id);
            self.doc.mark_ancestors_dirty(node_id);
            self.doc.sync_disabled_subtree(node_id);
            if disables_descendants {
                self.doc
                    .set_restyle_hint(node_id, RestyleHint::RESTYLE_DESCENDANTS);
            }
            return;
        }

        let tag = &element.name.local;

        if (tag, attr) == tag_and_attr!("img", "src") {
            self.load_image(node_id, ImageMutation::Src);
            return;
        }
        // https://html.spec.whatwg.org/multipage/images.html#reacting-to-dom-mutations
        if (tag, attr) == tag_and_attr!("img", "srcset")
            || (tag, attr) == tag_and_attr!("img", "sizes")
        {
            self.load_image(node_id, ImageMutation::SourceSet);
            return;
        }
        if (tag, attr) == tag_and_attr!("img", "crossorigin") {
            self.load_image(node_id, ImageMutation::CrossOrigin);
            return;
        }
        if (tag, attr) == tag_and_attr!("img", "referrerpolicy") {
            self.load_image(node_id, ImageMutation::ReferrerPolicy);
            return;
        }

        if !node.flags.is_in_document() {
            return;
        }

        if (tag, attr) == tag_and_attr!("img", "src")
            || (true
                && matches!(
                    element.name.expanded(),
                    crate::ExpandedName {
                        ns: &ns!(svg),
                        local: &local_name!("image") | &local_name!("feImage")
                    }
                )
                && *attr == local_name!("href"))
        {
            self.load_image(node_id, ImageMutation::Src);
        } else if (tag, attr) == tag_and_attr!("object", "data") {
            self.load_object(node_id);
        } else if (tag, attr) == tag_and_attr!("canvas", "src") {
            self.load_custom_paint_src(node_id);
        } else if (tag, attr) == tag_and_attr!("link", "href")
            || (tag, attr) == tag_and_attr!("link", "rel")
            || (tag, attr) == tag_and_attr!("link", "crossorigin")
        {
            // https://html.spec.whatwg.org/multipage/links.html#link-type-stylesheet
            if value_changed {
                self.load_linked_stylesheet(node_id);
            }
        }
    }

    pub fn clear_attribute(&mut self, node_id: NodeId, name: QualName) {
        let changed = Self::is_control_attribute(&name).then(|| name.clone());
        self.erase_attribute(node_id, name);
        self.doc.invalidate_relative_selectors_for_change(node_id);
        if let Some(changed) = changed {
            self.update_user_agent_shadow(node_id, &changed);
        }
    }

    #[expect(
        clippy::needless_pass_by_value,
        clippy::too_many_lines,
        reason = "CSS layout/paint geometry and multi-branch spec rules"
    )]
    fn erase_attribute(&mut self, node_id: NodeId, name: QualName) {
        let quirks = self.doc.quirks_mode();
        let no_namespace = name.ns == markup5ever::ns!();
        let node_is_in_document = self.doc.nodes[node_id].flags.is_in_document();
        if node_is_in_document {
            self.doc.snapshot_node(node_id, &name.local);

            self.restyle_for_attribute_change(node_id, &name.local);
        }

        if name.expanded() == nsname!("id")
            && node_is_in_document
            && let Some(old_id) = self.doc.nodes[node_id]
                .element_data()
                .and_then(|element| element.id.clone())
        {
            self.doc.remove_from_id_map(&old_id, node_id);
        }

        let refresh_placeholder = no_namespace
            && matches!(
                name.local,
                ref local
                    if local == &local_name!("value")
                        || local == &local_name!("placeholder")
                        || local == &local_name!("type")
            );
        let textarea_text_empty = refresh_placeholder
            && self.doc.nodes[node_id]
                .element_data()
                .is_some_and(|element| element.name.local == local_name!("textarea"))
            && self.doc.nodes[node_id]
                .text_content(self.doc.nodes)
                .is_empty();

        let node = &mut self.doc.nodes[node_id];

        let Some(element) = node.element_data_mut() else {
            return;
        };

        let removed_attr = element.attrs.remove(&name);
        let had_attr = removed_attr.is_some();
        if !had_attr {
            return;
        }
        if name.ns == ns!() && crate::matches_tag!(&name.local, "required" | "type") {
            element.flush_required_state();
        }
        self.doc.styles.clear_presentational_hints(node_id);
        let node = &mut self.doc.nodes[node_id];
        let Some(element) = node.element_data_mut() else {
            return;
        };
        self.mutations_occurred |= node_is_in_document;
        if node_is_in_document {
            devtools!(
                self,
                MutationRecord::AttributeChanged(AttributeChanged {
                    node_id,
                    name: dom::SmolStr::new(&*name.local),
                })
            );
        }

        // https://dom.spec.whatwg.org/#concept-attribute-list
        if name.ns != ns!() {
            return;
        }

        if name.expanded() == nsname!("id") {
            element.id = None;
        }

        if name.expanded() == nsname!("class") {
            element.classes.clear();
        }

        // https://html.spec.whatwg.org/multipage/semantics-other.html#selector-required
        if matches!(
            name.local,
            ref local
                if local == &local_name!("required")
                    || local == &local_name!("readonly")
                    || local == &local_name!("type")
                    || local == &local_name!("contenteditable")
        ) {
            element.sync_form_selector_state();
        }

        if name.local == local_name!("tabindex")
            || name.local == local_name!("href")
            || name.local == local_name!("disabled")
        {
            element.flush_is_focussable();
        }

        if name.local == local_name!("href") {
            element.flush_link_state();
        }

        if name.local == local_name!("open") {
            element.flush_open_state();
        }

        if name.local == local_name!("value") {
            let dirty_value = element
                .form_state()
                .is_some_and(FormControlState::dirty_value);
            if !dirty_value && element.name.local == local_name!("input") {
                element.store_value(String::new(), Dirtiness::Keep);
            }
            let base = &mut *self.doc.doc;
            if !dirty_value
                && let Some(input_data) = base.layout.text_input_data_mut(node_id)
                && input_data.editor.raw_text() != ""
            {
                input_data.set_text(&mut base.font_ctx.lock().unwrap(), &mut base.layout_ctx, "");
            }
        }
        if refresh_placeholder {
            element.sync_placeholder_shown(textarea_text_empty);
        }

        let tag = &element.name.local;
        let attr = &name.local;

        if name.expanded() == nsname!("media") && matches!(tag.as_ref(), "style" | "link") {
            self.doc.update_stylesheet_media(node_id, "");
            return;
        }

        if *attr == local_name!("disabled") && element.can_be_disabled() {
            let disables_descendants = element.name.local == local_name!("fieldset")
                || element.name.local == local_name!("select")
                || element.name.local == local_name!("optgroup");
            self.doc.nodes.enable(node_id);
            self.doc.mark_ancestors_dirty(node_id);
            self.doc.sync_disabled_subtree(node_id);
            if disables_descendants {
                self.doc
                    .set_restyle_hint(node_id, RestyleHint::RESTYLE_DESCENDANTS);
            }
            return;
        }

        if name.expanded() == nsname!("style") {
            let attrs = &self.doc.nodes[node_id].element_data().unwrap().attrs;
            let base = &mut *self.doc.doc;
            let url_extra_data = base.url_extra_data.clone();
            base.styles
                .flush_style_attribute(node_id, attrs, &base.guard, &url_extra_data, quirks);
            self.doc
                .set_restyle_hint(node_id, RestyleHint::RESTYLE_STYLE_ATTRIBUTE);
        } else if (tag, attr) == tag_and_attr!("input", "checked") {
            if !element
                .form_state()
                .is_some_and(FormControlState::dirty_checkedness)
            {
                element.store_checkedness(false, Dirtiness::Keep);
            }
        } else if (tag, attr) == tag_and_attr!("option", "selected") {
            if !element
                .form_state()
                .is_some_and(FormControlState::dirty_selectedness)
            {
                element.store_selectedness(false, Dirtiness::Keep);
            }
        } else if (tag, attr) == tag_and_attr!("input", "type") {
            element.sync_checked_state();
        } else if (tag, attr) == tag_and_attr!("object", "data") {
            self.load_object(node_id);
        } else if (tag, attr) == tag_and_attr!("canvas", "src") {
            self.recompute_is_animating = true;
        } else if (tag, attr) == tag_and_attr!("img", "crossorigin") {
            self.load_image(node_id, ImageMutation::CrossOrigin);
        } else if (tag, attr) == tag_and_attr!("img", "referrerpolicy") {
            self.load_image(node_id, ImageMutation::ReferrerPolicy);
        } else if (tag, attr) == tag_and_attr!("link", "href") {
            self.unload_stylesheet(node_id);
        } else if (tag, attr) == tag_and_attr!("link", "crossorigin") {
            self.load_linked_stylesheet(node_id);
        } else if (tag, attr) == tag_and_attr!("img", "src") && node_is_in_document {
            self.doc.remove_pending_image_waiter(node_id);
            self.doc.clear_image_data(node_id);
        }
    }

    // https://html.spec.whatwg.org/multipage/input.html#concept-fe-value
    #[expect(
        clippy::needless_pass_by_value,
        reason = "preserves layout/paint helper signature across callers"
    )]
    pub fn set_value(&mut self, node_id: NodeId, value: String, dirtiness: Dirtiness) {
        // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#set-the-selection-range
        let base = &mut *self.doc.doc;
        if let Some(input_data) = base.layout.text_input_data_mut(node_id) {
            input_data.set_text(
                &mut base.font_ctx.lock().unwrap(),
                &mut base.layout_ctx,
                &value,
            );
        }
        self.doc
            .snapshot_node_and(node_id, ElementState::PLACEHOLDER_SHOWN, |node| {
                if let Some(element) = node.element_data_mut() {
                    element.store_value(value.clone(), dirtiness);
                }
            });
        self.doc.mark_ancestors_dirty(node_id);
    }

    // https://dom.spec.whatwg.org/#concept-element-is-value
    pub fn set_is_value(&mut self, node_id: NodeId, is_value: Atom) {
        self.doc
            .snapshot_node_and(node_id, ElementState::DEFINED, |node| {
                if let Some(element) = node.element_data_mut() {
                    element.set_is_value(Some(is_value));
                }
            });
    }

    // https://dom.spec.whatwg.org/#concept-element-defined
    pub fn set_defined(&mut self, node_id: NodeId, defined: bool) {
        self.doc
            .snapshot_node_and(node_id, ElementState::DEFINED, |node| {
                if let Some(element) = node.element_data_mut() {
                    element.element_state.set(ElementState::DEFINED, defined);
                }
            });
    }

    // https://html.spec.whatwg.org/multipage/custom-elements.html#form-associated-custom-element
    pub fn set_form_associated_custom(&mut self, node_id: NodeId) {
        let states = ElementState::DISABLED | ElementState::ENABLED;
        self.doc.snapshot_node_and(node_id, states, |node| {
            if let Some(element) = node.element_data_mut() {
                element.ensure_custom_element().form_associated = true;
            }
        });
        self.doc.sync_disabled_subtree(node_id);
    }

    // https://html.spec.whatwg.org/multipage/custom-elements.html#states-set
    pub fn set_custom_state(&mut self, node_id: NodeId, state: &str, present: bool) {
        let state = dom::Atom::from(state);
        let Some(element) = self.doc.nodes[node_id].element_data_mut() else {
            return;
        };
        let states = &mut element.ensure_custom_element().states;
        if states.contains(&state) == present {
            return;
        }
        if present {
            states.push(state.clone());
        } else {
            states.retain(|existing| *existing != state);
        }
        let parent = self.doc.nodes[node_id].parent.filter(|&parent| {
            self.doc.nodes[parent].element_data().is_some()
                && self
                    .doc
                    .styles
                    .selector_flags(parent)
                    .is_some_and(|flags| !flags.get().is_empty())
        });
        let target = parent.unwrap_or(node_id);
        self.doc
            .set_restyle_hint(target, RestyleHint::restyle_subtree());
        self.doc
            .invalidate_relative_selectors_for_custom_state(node_id, AtomIdent::cast(&state));
        self.doc.has_changes = true;
    }

    // https://html.spec.whatwg.org/multipage/input.html#dom-input-checked
    pub fn set_checkedness(&mut self, node_id: NodeId, checked: bool, dirtiness: Dirtiness) {
        self.doc
            .snapshot_node_and(node_id, ElementState::CHECKED, |node| {
                if let Some(element) = node.element_data_mut() {
                    element.store_checkedness(checked, dirtiness);
                }
            });
    }

    // https://html.spec.whatwg.org/multipage/form-elements.html#dom-option-selected
    pub fn set_selectedness(&mut self, node_id: NodeId, selected: bool, dirtiness: Dirtiness) {
        self.doc
            .snapshot_node_and(node_id, ElementState::CHECKED, |node| {
                if let Some(element) = node.element_data_mut() {
                    element.store_selectedness(selected, dirtiness);
                }
            });
        // https://html.spec.whatwg.org/multipage/rendering.html#the-select-element-2
        if selected {
            self.rebuild_select_of(node_id);
        }
    }

    fn rebuild_select_of(&mut self, node_id: NodeId) {
        let is_optgroup = self.doc.nodes[node_id]
            .data
            .is_element_with_tag_name(&local_name!("optgroup"));
        if let Some(select) = self.doc.nearest_ancestor_select(node_id, is_optgroup) {
            self.doc.insert_damage(select, ALL_DAMAGE);
            self.doc.mark_ancestors_dirty(select);
        }
    }

    // https://html.spec.whatwg.org/multipage/input.html#dom-input-indeterminate
    pub fn set_indeterminate(&mut self, node_id: NodeId, indeterminate: bool) {
        self.doc
            .snapshot_node_and(node_id, ElementState::INDETERMINATE, |node| {
                if let Some(element) = node.element_data_mut() {
                    element.store_indeterminate(indeterminate);
                }
            });
    }

    pub fn reset_control(&mut self, node_id: NodeId) {
        let text_empty = self.doc.nodes[node_id]
            .text_content(self.doc.nodes)
            .is_empty();
        self.doc.snapshot_node_and(
            node_id,
            ElementState::CHECKED | ElementState::INDETERMINATE | ElementState::PLACEHOLDER_SHOWN,
            |node| {
                if let Some(element) = node.element_data_mut() {
                    element.reset_control_state(text_empty);
                }
            },
        );
    }

    pub fn set_style_property(&mut self, node_id: NodeId, name: &str, value: &str) {
        let node_is_in_document = self.doc.nodes[node_id].flags.is_in_document();
        self.doc.set_style_property(node_id, name, value);
        self.mutations_occurred |= node_is_in_document;
    }

    pub fn remove_style_property(&mut self, node_id: NodeId, name: &str) {
        let node_is_in_document = self.doc.nodes[node_id].flags.is_in_document();
        self.doc.remove_style_property(node_id, name);
        self.mutations_occurred |= node_is_in_document;
    }

    pub fn remove_node(&mut self, node_id: NodeId) {
        let node_is_in_document = self.doc.nodes[node_id].flags.is_in_document();
        if node_is_in_document {
            self.doc.invalidate_relative_selectors_for_removal(node_id);
        }
        self.process_removed_subtree(node_id);

        if let Some((parent_id, prev, next)) = self.doc.nodes.unlink_child(node_id) {
            self.mutations_occurred |= node_is_in_document;
            self.doc.insert_damage(parent_id, ALL_DAMAGE);
            if node_is_in_document {
                self.restyle_for_child_list_change(parent_id, prev, next);
                devtools!(
                    self,
                    MutationRecord::NodeRemoved(NodeRemoved { parent_id, node_id })
                );
            }
            // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#concept-fe-disabled
            self.doc.sync_disabled_subtree(node_id);
            self.sync_disabled_children_of_fieldset(parent_id, node_is_in_document);
            self.maybe_record_node(parent_id);
            self.note_placeholder_shown(parent_id);
        }
    }

    pub fn remove_and_drop_node(&mut self, node_id: NodeId) -> Option<Node> {
        self.remove_and_drop_node_with(node_id, &mut |_| {})
    }

    pub fn remove_and_drop_node_with(
        &mut self,
        node_id: NodeId,
        on_drop: &mut dyn FnMut(NodeId),
    ) -> Option<Node> {
        let node_is_in_document = self.doc.nodes[node_id].flags.is_in_document();
        if node_is_in_document {
            self.doc.invalidate_relative_selectors_for_removal(node_id);
        }
        self.process_removed_subtree(node_id);

        let unlinked = self.doc.nodes.unlink_child(node_id);
        let node = self.doc.drop_node_ignoring_parent_with(node_id, on_drop);
        self.mutations_occurred |= node_is_in_document;

        if let Some((parent_id, prev, next)) = unlinked {
            self.doc.insert_damage(parent_id, ALL_DAMAGE);
            let parent_is_in_doc = self.doc.nodes[parent_id].flags.is_in_document();

            if parent_is_in_doc {
                self.restyle_for_child_list_change(parent_id, prev, next);
                devtools!(
                    self,
                    MutationRecord::NodeRemoved(NodeRemoved { parent_id, node_id })
                );
            }

            self.sync_disabled_children_of_fieldset(parent_id, parent_is_in_doc);
            self.maybe_record_node(parent_id);
            self.note_placeholder_shown(parent_id);
        }

        node
    }

    pub fn remove_and_drop_all_children(&mut self, node_id: NodeId) {
        let parent_is_in_doc = self.doc.nodes[node_id].flags.is_in_document();
        let children: Vec<NodeId> = self.doc.nodes.children(node_id).collect();
        for &child_id in &children {
            if parent_is_in_doc {
                self.doc.invalidate_relative_selectors_for_removal(child_id);
            }
            self.doc.nodes.unlink_child(child_id);
        }
        if !children.is_empty() {
            self.doc.insert_damage(node_id, ALL_DAMAGE);
        }
        self.mutations_occurred |= parent_is_in_doc && !children.is_empty();

        if parent_is_in_doc {
            self.restyle_for_child_list_change(node_id, None, None);
        }

        for child_id in children {
            self.process_removed_subtree(child_id);
            let _ = self.doc.drop_node_ignoring_parent(child_id);
            if parent_is_in_doc {
                devtools!(
                    self,
                    MutationRecord::NodeRemoved(NodeRemoved {
                        parent_id: node_id,
                        node_id: child_id,
                    })
                );
            }
        }
        self.maybe_record_node(node_id);
    }

    fn restyle_for_attribute_change(&mut self, node_id: NodeId, attr: &LocalName) {
        let node = &mut self.doc.nodes[node_id];
        let is_style = *attr == local_name!("style");
        let is_svg = node
            .element_data()
            .is_some_and(|element| element.name.ns == markup5ever::ns!(svg));
        let read_by_layout = is_svg
            || matches!(
                *attr,
                local_name!("type")
                    | local_name!("value")
                    | local_name!("checked")
                    | local_name!("width")
                    | local_name!("height")
                    | local_name!("colspan")
                    | local_name!("rowspan")
                    | local_name!("rows")
                    | local_name!("cols")
                    | local_name!("size")
                    | local_name!("start")
                    | local_name!("reversed")
                    | local_name!("src")
                    | local_name!("srcdoc")
                    | local_name!("span")
            );
        let restyles_cells = *attr == local_name!("cellpadding")
            && node.data.is_element_with_tag_name(&local_name!("table"));
        let labels_a_select = *attr == local_name!("label")
            && (node.data.is_element_with_tag_name(&local_name!("option"))
                || node.data.is_element_with_tag_name(&local_name!("optgroup")));
        if let Some(mut data) = self
            .doc
            .styles
            .stylo_data_mut(node_id)
            .and_then(style::StyloData::get_mut)
        {
            data.hint |= if is_style {
                RestyleHint::RESTYLE_STYLE_ATTRIBUTE
            } else {
                RestyleHint::RESTYLE_SELF
            };
            if restyles_cells {
                data.hint |= RestyleHint::RESTYLE_DESCENDANTS;
            }
            if read_by_layout {
                data.damage.insert(ALL_DAMAGE);
            }
        }
        if read_by_layout {
            self.doc.mark_damaged(node_id);
        }
        self.doc.mark_ancestors_dirty(node_id);
        if labels_a_select {
            self.rebuild_select_of(node_id);
        }
    }

    fn restyle_for_child_list_change(
        &mut self,
        parent_id: NodeId,
        before: Option<NodeId>,
        after: Option<NodeId>,
    ) {
        fn first_element_at_or_before(
            tree: &crate::NodeTree,
            mut cursor: Option<NodeId>,
        ) -> Option<NodeId> {
            while let Some(id) = cursor {
                let node = &tree[id];
                if node.is_element() {
                    return Some(id);
                }
                cursor = node.prev_sibling;
            }
            None
        }

        fn first_element_at_or_after(
            tree: &crate::NodeTree,
            mut cursor: Option<NodeId>,
        ) -> Option<NodeId> {
            while let Some(id) = cursor {
                let node = &tree[id];
                if node.is_element() {
                    return Some(id);
                }
                cursor = node.next_sibling;
            }
            None
        }

        let flags = self
            .doc
            .styles
            .selector_flags(parent_id)
            .map_or_else(ElementSelectorFlags::empty, style::AtomicSelectorFlags::get);
        let mut hint = RestyleHint::empty();
        if flags.contains(ElementSelectorFlags::HAS_EMPTY_SELECTOR) {
            hint |= RestyleHint::RESTYLE_SELF;
            self.doc.invalidate_relative_selectors_for_position(
                parent_id,
                TSStateForInvalidation::EMPTY,
            );
        }
        let counts_positions = flags.intersects(
            ElementSelectorFlags::HAS_SLOW_SELECTOR_NTH
                | ElementSelectorFlags::HAS_SLOW_SELECTOR_NTH_OF,
        );
        let earlier_element = if flags.intersects(
            ElementSelectorFlags::HAS_SLOW_SELECTOR_LATER_SIBLINGS
                | ElementSelectorFlags::HAS_EDGE_CHILD_SELECTOR,
        ) {
            first_element_at_or_before(self.doc.nodes, before)
        } else {
            None
        };
        let front_change = flags.contains(ElementSelectorFlags::HAS_SLOW_SELECTOR_LATER_SIBLINGS)
            && earlier_element.is_none();
        if front_change
            || flags.intersects(
                ElementSelectorFlags::HAS_SLOW_SELECTOR
                    | ElementSelectorFlags::HAS_SLOW_SELECTOR_NTH_OF
                    | ElementSelectorFlags::MAY_HAVE_TREE_COUNTING_FUNCTION,
            )
        {
            hint |= RestyleHint::RESTYLE_DESCENDANTS;
            if counts_positions {
                self.invalidate_positions_from(self.doc.nodes[parent_id].first_child);
            }
        } else if flags.contains(ElementSelectorFlags::HAS_SLOW_SELECTOR_LATER_SIBLINGS) {
            let mut sibling = after;
            while let Some(id) = sibling {
                self.doc
                    .set_restyle_hint(id, RestyleHint::restyle_subtree());
                sibling = self.doc.nodes[id].next_sibling;
            }
            if counts_positions {
                self.invalidate_positions_from(after);
            }
        }
        if flags.contains(ElementSelectorFlags::HAS_EDGE_CHILD_SELECTOR) {
            let later_element = first_element_at_or_after(self.doc.nodes, after);
            let moved_edge = match (earlier_element, later_element) {
                (None, Some(id)) => Some((id, TSStateForInvalidation::NTH_EDGE_FIRST)),
                (Some(id), None) => Some((id, TSStateForInvalidation::NTH_EDGE_LAST)),
                _ => None,
            };
            if let Some((id, edge)) = moved_edge {
                self.doc
                    .set_restyle_hint(id, RestyleHint::restyle_subtree());
                self.doc
                    .invalidate_relative_selectors_for_position(id, edge);
            }
        }

        if !hint.is_empty()
            && let Some(mut data) = self
                .doc
                .styles
                .stylo_data_mut(parent_id)
                .and_then(style::StyloData::get_mut)
        {
            data.hint |= hint;
        }
        self.doc.styles.set_dirty_descendants(parent_id);
        self.doc.mark_ancestors_dirty(parent_id);
    }

    // https://drafts.csswg.org/selectors/#relational
    fn invalidate_positions_from(&self, first: Option<NodeId>) {
        for id in std::iter::successors(first, |&id| self.doc.nodes[id].next_sibling) {
            self.doc
                .invalidate_relative_selectors_for_position(id, TSStateForInvalidation::NTH);
        }
    }

    pub fn remove_node_if_unparented(&mut self, node_id: NodeId) {
        self.remove_node_if_unparented_with(node_id, &mut |_| {});
    }

    pub fn remove_node_if_unparented_with(
        &mut self,
        node_id: NodeId,
        on_drop: &mut dyn FnMut(NodeId),
    ) {
        if let Some(node) = self.doc.get_node(node_id)
            && node.parent.is_none()
        {
            self.remove_and_drop_node_with(node_id, on_drop);
        }
    }

    pub fn append_children(&mut self, parent_id: NodeId, child_ids: &[NodeId]) {
        self.add_children_to_parent(parent_id, child_ids, None);
    }

    /// <https://html.spec.whatwg.org/multipage/semantics.html#the-style-element>
    pub fn append_children_parsing(&mut self, parent_id: NodeId, child_ids: &[NodeId]) {
        self.with_deferred_style_processing(|mutr| mutr.append_children(parent_id, child_ids));
    }

    pub fn insert_nodes_before(&mut self, anchor_node_id: NodeId, new_node_ids: &[NodeId]) {
        let parent_id = self.doc.nodes[anchor_node_id].parent.unwrap();
        self.add_children_to_parent(parent_id, new_node_ids, Some(anchor_node_id));
    }

    #[expect(
        clippy::semicolon_if_nothing_returned,
        reason = "existing block formatting"
    )]
    /// <https://html.spec.whatwg.org/multipage/semantics.html#the-style-element>
    pub fn insert_nodes_before_parsing(&mut self, anchor_node_id: NodeId, new_node_ids: &[NodeId]) {
        self.with_deferred_style_processing(|mutr| {
            mutr.insert_nodes_before(anchor_node_id, new_node_ids)
        });
    }

    #[expect(
        clippy::too_many_lines,
        reason = "multi-branch CSS layout/paint algorithm"
    )]
    fn add_children_to_parent(
        &mut self,
        parent_id: NodeId,
        child_ids: &[NodeId],
        before_anchor: Option<NodeId>,
    ) {
        let new_parent_is_in_document = self.doc.nodes[parent_id].flags.is_in_document();
        self.mutations_occurred |= new_parent_is_in_document && !child_ids.is_empty();

        let mut focus_within_old_chain: Option<Vec<NodeId>> = None;

        for child_id in child_ids.iter().copied() {
            let child = &self.doc.nodes[child_id];
            if child.contains_focus() {
                focus_within_old_chain = Some(self.doc.maybe_node_element_ancestors(child.parent));
            }

            let child_was_in_doc = child.flags.is_in_document();
            self.mutations_occurred |= child_was_in_doc;
            if child_was_in_doc {
                self.doc.invalidate_relative_selectors_for_removal(child_id);
            }
            let Some((old_parent_id, old_prev, old_next)) = self.doc.nodes.unlink_child(child_id)
            else {
                continue;
            };

            self.doc.insert_damage(old_parent_id, ALL_DAMAGE);

            if child_was_in_doc {
                self.restyle_for_child_list_change(old_parent_id, old_prev, old_next);
                self.sync_disabled_children_of_fieldset(old_parent_id, true);
                devtools!(
                    self,
                    MutationRecord::NodeRemoved(NodeRemoved {
                        parent_id: old_parent_id,
                        node_id: child_id,
                    })
                );
            }

            self.maybe_record_node(old_parent_id);
            self.note_placeholder_shown(old_parent_id);
        }

        let (before_sib, after_sib) = match before_anchor {
            Some(anchor_id) => (self.doc.nodes[anchor_id].prev_sibling, Some(anchor_id)),
            None => (self.doc.nodes[parent_id].last_child, None),
        };
        self.doc.insert_damage(parent_id, ALL_DAMAGE);
        for &child_id in child_ids {
            match before_anchor {
                Some(anchor_id) => self
                    .doc
                    .nodes
                    .insert_child_before(parent_id, anchor_id, child_id),
                None => self.doc.nodes.append_child(parent_id, child_id),
            }
            if new_parent_is_in_document {
                self.doc
                    .invalidate_relative_selectors_for_insertion(child_id);
            }
        }

        if new_parent_is_in_document {
            self.restyle_for_child_list_change(parent_id, before_sib, after_sib);
        }

        for child_id in child_ids.iter().copied() {
            let child = &self.doc.nodes[child_id];
            let child_was_in_doc = child.flags.is_in_document();
            let needs_restyle =
                new_parent_is_in_document && self.doc.styles.has_primary_styles(child_id);
            if needs_restyle {
                self.doc
                    .set_restyle_hint(child_id, RestyleHint::restyle_subtree());
            }

            if new_parent_is_in_document {
                devtools!(
                    self,
                    MutationRecord::NodeInserted(NodeInserted {
                        parent_id,
                        node_id: child_id,
                        previous_sibling_id: self.devtools_previous_sibling(parent_id, child_id),
                    })
                );
            }

            if new_parent_is_in_document && !child_was_in_doc {
                self.process_added_subtree(child_id);
            } else if !new_parent_is_in_document && child_was_in_doc {
                self.process_removed_subtree(child_id);
            }
        }

        if self.is_disabled_fieldset(parent_id) {
            let in_document = new_parent_is_in_document;
            self.sync_disabled_children_of_fieldset(parent_id, in_document);
        } else {
            for child_id in child_ids.iter().copied() {
                self.doc.sync_disabled_subtree(child_id);
            }
        }

        if let Some(old_chain) = focus_within_old_chain {
            let new_chain = match self.doc.focus_node_id {
                Some(_) => self.doc.node_element_ancestors(parent_id),
                None => Vec::new(),
            };
            let same_count = old_chain
                .iter()
                .zip(&new_chain)
                .take_while(|(o, n)| o == n)
                .count();
            for &id in old_chain.iter().skip(same_count) {
                self.doc
                    .snapshot_node_and(id, ElementState::FOCUS_WITHIN, |node| {
                        if let Some(data) = node.element_data_mut() {
                            data.element_state.remove(ElementState::FOCUS_WITHIN);
                        }
                    });
                self.doc.mark_ancestors_dirty(id);
            }
            for &id in new_chain.iter().skip(same_count) {
                self.doc
                    .snapshot_node_and(id, ElementState::FOCUS_WITHIN, |node| {
                        if let Some(data) = node.element_data_mut() {
                            data.element_state.insert(ElementState::FOCUS_WITHIN);
                        }
                    });
                self.doc.mark_ancestors_dirty(id);
            }
        }

        self.maybe_record_node(parent_id);
        self.note_placeholder_shown(parent_id);
    }

    fn sync_disabled_children_of_fieldset(&mut self, node_id: NodeId, in_document: bool) {
        if !self.is_disabled_fieldset(node_id) {
            return;
        }
        self.doc.sync_disabled_subtree(node_id);
        if in_document {
            self.doc
                .set_restyle_hint(node_id, RestyleHint::RESTYLE_DESCENDANTS);
        }
    }

    fn is_disabled_fieldset(&self, node_id: NodeId) -> bool {
        self.doc.nodes[node_id]
            .element_data()
            .is_some_and(|element| {
                element.name.local == local_name!("fieldset")
                    && element.has_attr(local_name!("disabled"))
            })
    }

    fn note_placeholder_shown(&mut self, node_id: NodeId) {
        let is_control = self.doc.nodes[node_id]
            .element_data()
            .is_some_and(|element| matches!(element.name.local.as_ref(), "input" | "textarea"));
        if !is_control {
            return;
        }
        let text_empty = self.doc.nodes[node_id]
            .text_content(self.doc.nodes)
            .is_empty();
        self.doc
            .snapshot_node_and(node_id, ElementState::PLACEHOLDER_SHOWN, |node| {
                if let Some(element) = node.element_data_mut() {
                    element.sync_placeholder_shown(text_empty);
                }
            });
        self.doc.mark_ancestors_dirty(node_id);
    }

    #[expect(
        clippy::single_match_else,
        reason = "explicit match structure for CSS case handling"
    )]
    pub fn insert_nodes_after(&mut self, anchor_node_id: NodeId, new_node_ids: &[NodeId]) {
        match self.next_sibling_id(anchor_node_id) {
            Some(id) => self.insert_nodes_before(id, new_node_ids),
            None => {
                let parent_id = self.parent_id(anchor_node_id).unwrap();
                self.append_children(parent_id, new_node_ids);
            }
        }
    }

    pub fn reparent_children(&mut self, old_parent_id: NodeId, new_parent_id: NodeId) {
        let child_ids: Vec<NodeId> = self.doc.nodes.children(old_parent_id).collect();
        self.append_children(new_parent_id, &child_ids);
        self.maybe_record_node(old_parent_id);
    }

    pub fn replace_node_with(&mut self, anchor_node_id: NodeId, new_node_ids: &[NodeId]) {
        self.insert_nodes_before(anchor_node_id, new_node_ids);
        self.remove_node(anchor_node_id);
    }

    fn detach_all(&mut self, node_ids: &[NodeId]) {
        for node_id in node_ids {
            if self.node_has_parent(*node_id) {
                self.remove_node(*node_id);
            }
        }
    }

    fn viable_sibling(
        &self,
        anchor_id: NodeId,
        offset: isize,
        excluded: &[NodeId],
    ) -> Option<NodeId> {
        let mut cursor = Some(anchor_id);
        loop {
            let node = self.doc.get_node(cursor?)?;
            let sibling_id = if offset > 0 {
                node.next_sibling?
            } else {
                node.prev_sibling?
            };
            if !excluded.contains(&sibling_id) {
                return Some(sibling_id);
            }
            cursor = Some(sibling_id);
        }
    }

    pub fn prepend_nodes(&mut self, parent_id: NodeId, node_ids: &[NodeId]) {
        self.detach_all(node_ids);
        match self.doc.nodes[parent_id].first_child_id() {
            Some(first_child_id) => self.insert_nodes_before(first_child_id, node_ids),
            None => self.append_children(parent_id, node_ids),
        }
    }

    pub fn replace_children(&mut self, parent_id: NodeId, node_ids: &[NodeId]) {
        self.detach_all(node_ids);
        for child_id in self.child_ids(parent_id) {
            self.remove_node(child_id);
        }
        self.append_children(parent_id, node_ids);
    }

    pub fn before_node(&mut self, anchor_id: NodeId, node_ids: &[NodeId]) {
        let Some(parent_id) = self.parent_id(anchor_id) else {
            return;
        };
        let viable_prev = self.viable_sibling(anchor_id, -1, node_ids);
        self.detach_all(node_ids);
        match viable_prev {
            Some(prev_id) => self.insert_nodes_after(prev_id, node_ids),
            None => match self.child_ids(parent_id).first().copied() {
                Some(first_child_id) => self.insert_nodes_before(first_child_id, node_ids),
                None => self.append_children(parent_id, node_ids),
            },
        }
    }

    pub fn after_node(&mut self, anchor_id: NodeId, node_ids: &[NodeId]) {
        let Some(parent_id) = self.parent_id(anchor_id) else {
            return;
        };
        let viable_next = self.viable_sibling(anchor_id, 1, node_ids);
        self.detach_all(node_ids);
        match viable_next {
            Some(next_id) => self.insert_nodes_before(next_id, node_ids),
            None => self.append_children(parent_id, node_ids),
        }
    }

    pub fn replace_with_nodes(&mut self, anchor_id: NodeId, node_ids: &[NodeId]) {
        let Some(parent_id) = self.parent_id(anchor_id) else {
            return;
        };
        let viable_next = self.viable_sibling(anchor_id, 1, node_ids);
        self.detach_all(node_ids);
        if self.node_has_parent(anchor_id) {
            self.replace_node_with(anchor_id, node_ids);
        } else {
            match viable_next {
                Some(next_id) => self.insert_nodes_before(next_id, node_ids),
                None => self.append_children(parent_id, node_ids),
            }
        }
    }
}

// https://html.spec.whatwg.org/multipage/images.html#reacting-to-dom-mutations
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ImageMutation {
    Src,
    Insert,
    // https://html.spec.whatwg.org/multipage/images.html#reacting-to-dom-mutations — the element is adopted before it is inserted, so a lazy image waits for its new document.
    Adopt,
    // https://html.spec.whatwg.org/multipage/images.html#reacting-to-dom-mutations
    SourceSet,
    CrossOrigin,
    ReferrerPolicy,
    // https://html.spec.whatwg.org/multipage/images.html#lazy-loading
    LazyTrigger,
}

impl DocMut<'_> {
    // https://html.spec.whatwg.org/multipage/images.html#lazy-loading
    pub(crate) fn load_deferred_images(&mut self) {
        let deferred: Vec<NodeId> = self
            .image_requests
            .iter()
            .filter(|(_, request)| request.deferred)
            .map(|(node, _)| *node)
            .collect();
        if deferred.is_empty() {
            return;
        }

        let mut mutator = DocumentMutator::new(self.reborrow());
        for node_id in deferred {
            let Some(node) = mutator.doc.nodes.get(node_id) else {
                mutator.doc.image_requests.remove(&node_id);
                continue;
            };
            // https://html.spec.whatwg.org/multipage/images.html#lazy-loading
            if !node.flags.is_in_document() {
                continue;
            }
            let lazy = node
                .attr(local_name!("loading"))
                .is_some_and(|value| value.eq_ignore_ascii_case("lazy"));
            if !lazy || mutator.doc.lazy_image_in_viewport(node_id) {
                mutator.load_image(node_id, ImageMutation::LazyTrigger);
            }
        }
    }
}

impl DocMut<'_> {
    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-object-element
    pub(crate) fn determine_objects(&mut self) {
        loop {
            let doc_id = self.doc.doc_id;
            let nodes = &*self.nodes;
            self.doc
                .object_elements
                .retain(|node, _| nodes.owner_document(*node) == Some(doc_id));
            let stale: Vec<NodeId> = self
                .doc
                .object_elements
                .iter()
                .filter(|(node, determined)| **determined != Some(self.is_being_rendered(**node)))
                .map(|(node, _)| *node)
                .collect();
            if stale.is_empty() {
                return;
            }
            let mut mutator = DocumentMutator::new(self.reborrow());
            for node_id in stale {
                match mutator.doc.object_elements.get(&node_id) {
                    Some(None) => {
                        let being_rendered = mutator.doc.is_being_rendered(node_id);
                        mutator.determine_object_representation(node_id, being_rendered);
                    }
                    Some(Some(_)) => mutator.load_object(node_id),
                    None => {}
                }
            }
        }
    }

    // https://html.spec.whatwg.org/multipage/rendering.html#being-rendered
    fn is_being_rendered(&self, node_id: NodeId) -> bool {
        let Some(node) = self.nodes.get(node_id) else {
            return false;
        };
        if !node.flags.is_in_document()
            || self
                .styles
                .primary_styles(node_id)
                .is_none_or(|styles| styles.clone_display().is_contents())
        {
            return false;
        }
        let mut current = Some(node);
        while let Some(node) = current {
            if node.is_element()
                && self
                    .styles
                    .primary_styles(node.id)
                    .is_none_or(|styles| styles.clone_display().is_none())
            {
                return false;
            }
            current = node
                .flat_parent(self.nodes)
                .map(|parent| &self.nodes[parent]);
        }
        true
    }
}

impl DocumentMutator<'_> {
    pub fn flush(&mut self) {
        if self.recompute_is_animating {
            self.doc.has_canvas = self.doc.compute_has_canvas();
        }

        for id in self.style_nodes.drain() {
            self.doc.process_style_element(id);
        }

        for id in self.form_nodes.drain() {
            self.doc.reset_form_owner(id);
        }
    }

    pub fn set_inner_html(&mut self, node_id: NodeId, html: &str) {
        self.remove_and_drop_all_children(node_id);
        self.doc
            .html_parser_provider
            .clone()
            .parse_inner_html(self, node_id, html);
    }

    fn flush_eager_ops(&mut self) {
        let mut ops = mem::take(&mut self.eager_op_queue);
        for op in ops.drain(0..) {
            match op {
                SpecialOp::LoadObject(node_id) => self.load_object(node_id),
                SpecialOp::LoadImage(node_id) => {
                    self.load_image(node_id, ImageMutation::Insert);
                }
                SpecialOp::LoadStylesheet(node_id) => self.load_linked_stylesheet(node_id),
                SpecialOp::LoadStylesheetPi(node_id) => self.load_pi_stylesheet(node_id),
                SpecialOp::UnloadStylesheet(node_id) => self.unload_stylesheet(node_id),
                SpecialOp::UnloadStylesheetPi(node_id) => self.unload_pi_stylesheet(node_id),
                SpecialOp::LoadCustomPaintSource(node_id) => self.load_custom_paint_src(node_id),
                SpecialOp::ProcessControl(node_id) => self.process_control(node_id),
            }
        }

        self.eager_op_queue = ops;
    }

    fn process_added_subtree(&mut self, node_id: NodeId) {
        let subtree_root = node_id;
        self.doc.iter_subtree_mut(node_id, |node_id, doc| {
            doc.nodes[node_id]
                .flags
                .set(NodeFlags::IS_IN_DOCUMENT, true);
            doc.insert_damage(node_id, ALL_DAMAGE);
            let node = &mut doc.nodes[node_id];

            if let Some(id_attr) = node.attr(local_name!("id")).map(ToString::to_string) {
                doc.add_to_id_map(&id_attr, node_id);
            }

            let in_shadow = node_inside_shadow(doc.as_ref(), node_id);
            let node = &mut doc.nodes[node_id];
            // https://www.w3.org/TR/xml-stylesheet/
            if let NodeData::ProcessingInstruction { target, .. } = &node.data
                && target.eq_ignore_ascii_case("xml-stylesheet")
            {
                self.eager_op_queue
                    .push(SpecialOp::LoadStylesheetPi(node_id));
                return;
            }
            let NodeData::Element(ref mut element) = node.data else {
                return;
            };

            let tag = element.name.local.as_ref();
            match tag {
                "title" if !in_shadow => self.title_node = Some(node_id),
                // https://html.spec.whatwg.org/multipage/semantics.html#the-style-element — the sheet of a `<style>` the parser inserts is recorded on pop instead (see `record_style_node`). The parser never pops one that came along inside the inserted node, such as in the shadow tree of a custom element constructed before its insertion.
                "style" if !(self.defer_style_processing && node_id == subtree_root) => {
                    self.style_nodes.insert(node_id);
                }
                "link" => self.eager_op_queue.push(SpecialOp::LoadStylesheet(node_id)),
                "img" => self.eager_op_queue.push(SpecialOp::LoadImage(node_id)),
                "image" | "feImage" if element.name.ns == ns!(svg) => {
                    self.eager_op_queue.push(SpecialOp::LoadImage(node_id));
                }
                "canvas" => self
                    .eager_op_queue
                    .push(SpecialOp::LoadCustomPaintSource(node_id)),
                "button" | "fieldset" | "input" | "select" | "textarea" | "object" | "output" => {
                    if element.name.expanded() == nsname!(html:"object") {
                        self.eager_op_queue.push(SpecialOp::LoadObject(node_id));
                    }
                    self.eager_op_queue.push(SpecialOp::ProcessControl(node_id));
                    self.form_nodes.insert(node_id);
                }
                "details" => self.eager_op_queue.push(SpecialOp::ProcessControl(node_id)),
                _ => {}
            }
        });

        let shadows = self.shadow_roots_under(node_id);
        for shadow in shadows {
            self.process_added_subtree(shadow);
        }

        self.flush_eager_ops();
    }

    #[expect(
        clippy::match_same_arms,
        reason = "explicit CSS variant arms kept parallel for readability"
    )]
    fn process_removed_subtree(&mut self, node_id: NodeId) {
        self.doc.iter_subtree_mut(node_id, |node_id, doc| {
            doc.reset_node_scroll_state(node_id);
            doc.nodes[node_id]
                .flags
                .set(NodeFlags::IS_IN_DOCUMENT, false);

            doc.clear_interaction_state_for_removed_node(node_id);

            if doc.styles.has_snapshot(node_id) {
                let opaque_id = doc.nodes[node_id].opaque();
                doc.snapshots.remove(&opaque_id);
                doc.styles.set_has_snapshot(node_id, false);
            }

            let node = &mut doc.nodes[node_id];

            if let Some(id_attr) = node.attr(local_name!("id")).map(ToString::to_string) {
                doc.remove_from_id_map(&id_attr, node_id);
            }

            let node = &mut doc.nodes[node_id];
            let NodeData::Element(ref mut element) = node.data else {
                if matches!(&node.data, NodeData::ProcessingInstruction { .. })
                    && doc.nodes_to_stylesheet.contains_key(&node_id)
                {
                    self.eager_op_queue
                        .push(SpecialOp::UnloadStylesheetPi(node_id));
                }
                return;
            };

            if element.name.expanded() == nsname!(html:"object") {
                self.eager_op_queue.push(SpecialOp::LoadObject(node_id));
            }

            if doc.doc.styles.element_stylesheet(node_id).is_some() {
                self.eager_op_queue
                    .push(SpecialOp::UnloadStylesheet(node_id));
            }
            match &element.special_data {
                SpecialElementData::ObjectImage => {}
                SpecialElementData::Canvas(_) => {
                    self.recompute_is_animating = true;
                }
                SpecialElementData::CheckboxInput => {}
                SpecialElementData::Slot(_) => {}
                SpecialElementData::None => {}
            }
        });

        let shadows = self.shadow_roots_under(node_id);
        for shadow in shadows {
            self.process_removed_subtree(shadow);
        }

        self.flush_eager_ops();
    }

    fn shadow_roots_under(&self, node_id: NodeId) -> Vec<NodeId> {
        let mut found = Vec::new();
        let mut stack = vec![node_id];
        while let Some(id) = stack.pop() {
            if let Some(shadow) = self.doc.nodes[id]
                .element_data()
                .and_then(dom::ElementData::shadow_root)
            {
                found.push(shadow);
            }
            stack.extend(self.doc.nodes[id].children_iter(self.doc.nodes));
        }
        found
    }

    fn inside_shadow(&self, node_id: NodeId) -> bool {
        let mut current = self.doc.nodes[node_id].parent;
        while let Some(id) = current {
            if matches!(self.doc.nodes[id].data, NodeData::ShadowRoot { .. }) {
                return true;
            }
            current = self.doc.nodes[id].parent;
        }
        false
    }

    // https://dom.spec.whatwg.org/#concept-attach-a-shadow-root
    pub fn attach_shadow_root(&mut self, host: NodeId, init: ShadowRootInit) -> NodeId {
        let id = self.doc.create_node(NodeData::ShadowRoot { host, init });
        if !init.user_agent {
            self.doc.styles.ensure_shadow_styles(id);
        }
        self.doc.shadow_roots.push(id);
        if let Some(element) = self.doc.nodes[host].element_data_mut() {
            element.set_shadow_root(Some(id));
        }
        if self.doc.nodes[host].flags.is_in_document() {
            self.doc.nodes[id]
                .flags
                .set(NodeFlags::IS_IN_DOCUMENT, true);
        }
        self.doc.insert_damage(host, ALL_DAMAGE);
        self.doc.mark_ancestors_dirty(host);
        id
    }

    // https://html.spec.whatwg.org/multipage/scripting.html#manually-assigned-nodes
    pub fn set_manually_assigned_nodes(&mut self, slot: NodeId, nodes: Vec<NodeId>) {
        if let Some(element) = self.doc.nodes[slot].element_data_mut() {
            element.special_data = SpecialElementData::Slot(nodes);
        }
    }

    // https://drafts.csswg.org/css-scoping-1/#flat-tree
    pub fn slot_assignment_changed(&mut self, slot: NodeId, nodes: &[NodeId]) {
        self.mutations_occurred |= self
            .doc
            .nodes
            .get(slot)
            .is_some_and(|node| node.flags.is_in_document());
        for &id in nodes {
            if !self.doc.nodes.contains_key(id) {
                continue;
            }
            self.doc.insert_damage(id, ALL_DAMAGE);
            self.doc
                .set_restyle_hint(id, RestyleHint::restyle_subtree());
        }
        if self.doc.nodes.contains_key(slot) {
            self.doc.insert_damage(slot, ALL_DAMAGE);
            self.doc.mark_ancestors_dirty(slot);
        }
    }

    // https://html.spec.whatwg.org/multipage/parsing.html#parsing-main-inhead
    pub fn attach_declarative_shadow_root(
        &mut self,
        host: NodeId,
        template: NodeId,
        init: ShadowRootInit,
    ) -> bool {
        let eligible = self.doc.nodes[host].element_data().is_some_and(|element| {
            is_valid_shadow_host(&element.name) && element.shadow_root().is_none()
        });
        if !eligible {
            return false;
        }
        let shadow = self.attach_shadow_root(
            host,
            ShadowRootInit {
                declarative: true,
                ..init
            },
        );
        if let Some(element) = self.doc.nodes[template].element_data_mut() {
            element.set_template_contents(Some(shadow));
        }
        true
    }

    // https://dom.spec.whatwg.org/#concept-node-move
    #[expect(
        clippy::single_match_else,
        reason = "explicit match structure for CSS case handling"
    )]
    pub fn move_node(&mut self, node_id: NodeId, parent_id: NodeId, before: Option<NodeId>) {
        let new_parent_in_document = self.doc.nodes[parent_id].flags.is_in_document();
        if self.doc.nodes[node_id].flags.is_in_document() {
            self.doc.invalidate_relative_selectors_for_removal(node_id);
        }
        let unlinked = self.doc.nodes.unlink_child(node_id);
        let old_parent = unlinked.map(|(old_parent, _, _)| old_parent);
        let old_parent_in_document =
            old_parent.is_some_and(|id| self.doc.nodes[id].flags.is_in_document());
        if let Some((old_parent, old_prev, old_next)) = unlinked {
            self.doc.insert_damage(old_parent, ALL_DAMAGE);
            if old_parent_in_document {
                self.restyle_for_child_list_change(old_parent, old_prev, old_next);
            }
        }
        let (new_prev, new_next) = match before {
            Some(before_id) => {
                debug_assert_eq!(
                    self.doc.nodes[before_id].parent,
                    Some(parent_id),
                    "move reference is a child of the new parent"
                );
                let prev = self.doc.nodes[before_id].prev_sibling;
                self.doc
                    .nodes
                    .insert_child_before(parent_id, before_id, node_id);
                (prev, Some(before_id))
            }
            None => {
                let prev = self.doc.nodes[parent_id].last_child;
                self.doc.nodes.append_child(parent_id, node_id);
                (prev, None)
            }
        };
        self.doc.insert_damage(parent_id, ALL_DAMAGE);
        self.doc.insert_damage(node_id, ALL_DAMAGE);
        self.doc.mark_ancestors_dirty(node_id);
        self.doc.reorder_stylesheets_in_subtree(node_id);
        self.mutations_occurred = true;

        if new_parent_in_document {
            self.doc
                .invalidate_relative_selectors_for_insertion(node_id);
            self.restyle_for_child_list_change(parent_id, new_prev, new_next);
            if self.doc.styles.has_primary_styles(node_id) {
                self.doc
                    .set_restyle_hint(node_id, RestyleHint::restyle_subtree());
            }
        }

        self.doc.sync_disabled_subtree(node_id);
        if let Some(old_parent) = old_parent {
            self.sync_disabled_children_of_fieldset(old_parent, old_parent_in_document);
        }
        self.sync_disabled_children_of_fieldset(parent_id, new_parent_in_document);
    }

    fn maybe_record_node(&mut self, node_id: impl Into<Option<NodeId>>) {
        let Some(node_id) = node_id.into() else {
            return;
        };

        let Some(tag_name) = self.doc.nodes[node_id]
            .data
            .downcast_element()
            .map(|elem| &elem.name.local)
        else {
            return;
        };

        match tag_name.as_ref() {
            "title" if !self.inside_shadow(node_id) => self.title_node = Some(node_id),
            // https://html.spec.whatwg.org/multipage/semantics.html#the-style-element
            "style"
                if !self.defer_style_processing
                    && self.doc.nodes[node_id].flags.is_in_document() =>
            {
                self.style_nodes.insert(node_id);
            }
            _ => {}
        }
    }

    fn load_linked_stylesheet(&mut self, target_id: NodeId) {
        let node = &self.doc.nodes[target_id];

        let mut is_in_head = false;
        let mut parent_id = node.parent;
        while let Some(id) = parent_id
            && !is_in_head
        {
            let parent = &self.doc.nodes[id];
            is_in_head |= parent.data.is_element_with_tag_name(&local_name!("head"));
            parent_id = parent.parent;
        }

        let rel_attr = node.attr(local_name!("rel"));
        let href_attr = node.attr(local_name!("href"));
        let media_attr = node.attr(local_name!("media")).map(str::to_owned);
        let charset_attr = node.attr(local_name!("charset")).map(str::to_owned);

        let (Some(rels), Some(href)) = (rel_attr, href_attr) else {
            return;
        };
        if !rels
            .split_ascii_whitespace()
            .any(|rel| rel.eq_ignore_ascii_case("stylesheet"))
        {
            return;
        }

        let Some(url) = self.doc.resolve_url(href) else {
            // <https://html.spec.whatwg.org/multipage/semantics.html#the-link-element>
            return;
        };
        let critical = is_in_head
            && media_attr
                .as_deref()
                .is_none_or(|media| self.doc.media_matches(media));
        self.doc
            .fetch_stylesheet(target_id, url, charset_attr.as_deref(), critical);
    }

    // https://www.w3.org/TR/xml-stylesheet/
    fn load_pi_stylesheet(&mut self, node_id: NodeId) {
        let Some((target, contents)) = self.doc.nodes.get(node_id).and_then(|node| {
            let NodeData::ProcessingInstruction {
                target, contents, ..
            } = &node.data
            else {
                return None;
            };
            Some((target.clone(), contents.clone()))
        }) else {
            return;
        };
        if !target.eq_ignore_ascii_case("xml-stylesheet") {
            return;
        }
        // https://www.w3.org/TR/xml-stylesheet/#dt-parsing
        let Some(attributes) = dom::pseudo_attributes::parse(contents.as_lossy_str()) else {
            return;
        };
        let value = |name: &str| {
            attributes
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        let Some(href) = value("href") else {
            return;
        };
        if let Some(typ) = value("type")
            && !typ.trim().is_empty()
            && !typ.trim().eq_ignore_ascii_case("text/css")
        {
            return;
        }
        let Some(url) = self.doc.resolve_url(href) else {
            return;
        };
        let request_id = self
            .doc
            .fetch_stylesheet(node_id, url, value("charset"), false);
        self.doc.pi_stylesheet_requests.insert(node_id, request_id);
    }

    fn unload_stylesheet(&mut self, node_id: NodeId) {
        let Some(stylesheet) = self.doc.styles.element_stylesheet(node_id).cloned() else {
            return;
        };
        self.doc.styles.set_element_stylesheet(node_id, None);

        if let Some((shadow_id, old_sheet)) = self.doc.shadow_nodes_to_stylesheet.remove(&node_id) {
            let base = &mut *self.doc.doc;
            if let Some(slot) = base.styles.shadow_styles_mut(shadow_id) {
                let guard = base.guard.read();
                slot.author_styles.0.stylesheets.remove_stylesheet(
                    None,
                    slot.author_styles.0.data.custom_media_map(),
                    old_sheet,
                    &guard,
                );
                slot.author_styles.0.stylesheets.force_dirty();
            }
            self.doc.mark_shadow_tree_dirty(shadow_id);
            self.doc.detach_cssom_sheet(node_id);
            self.doc.stylesheet_generation += 1;
            return;
        }

        let base = &mut *self.doc.doc;
        let guard = base.guard.read();
        base.stylist.remove_stylesheet(stylesheet, &guard);
        base.stylist
            .force_stylesheet_origins_dirty(OriginSet::all());
        drop(guard);
        base.has_changes = true;

        self.doc.nodes_to_stylesheet.remove(&node_id);
        // https://drafts.csswg.org/cssom/#remove-a-css-style-sheet
        self.doc.detach_cssom_sheet(node_id);
        self.doc.stylesheet_generation += 1;
    }

    // https://www.w3.org/TR/xml-stylesheet/
    fn unload_pi_stylesheet(&mut self, node_id: NodeId) {
        self.doc.pi_stylesheet_requests.remove(&node_id);
        let Some(stylesheet) = self.doc.nodes_to_stylesheet.remove(&node_id) else {
            return;
        };

        if let Some((shadow_id, old_sheet)) = self.doc.shadow_nodes_to_stylesheet.remove(&node_id) {
            let base = &mut *self.doc.doc;
            if let Some(slot) = base.styles.shadow_styles_mut(shadow_id) {
                let guard = base.guard.read();
                slot.author_styles.0.stylesheets.remove_stylesheet(
                    None,
                    slot.author_styles.0.data.custom_media_map(),
                    old_sheet,
                    &guard,
                );
                slot.author_styles.0.stylesheets.force_dirty();
            }
            self.doc.mark_shadow_tree_dirty(shadow_id);
            self.doc.detach_cssom_sheet(node_id);
            self.doc.stylesheet_generation += 1;
            return;
        }

        let base = &mut *self.doc.doc;
        let guard = base.guard.read();
        base.stylist.remove_stylesheet(stylesheet, &guard);
        base.stylist
            .force_stylesheet_origins_dirty(OriginSet::all());
        drop(guard);
        base.has_changes = true;

        self.doc.detach_cssom_sheet(node_id);
        self.doc.stylesheet_generation += 1;
    }

    #[expect(
        clippy::float_cmp,
        clippy::too_many_lines,
        reason = "CSS layout/paint geometry and multi-branch spec rules"
    )]
    pub(crate) fn load_image(&mut self, target_id: NodeId, mutation: ImageMutation) {
        let node = &self.doc.nodes[target_id];
        let svg_href = node.element_data().and_then(|element| {
            if element.name.ns != ns!(svg) {
                return None;
            }
            element
                .svg_href()
                .filter(|href| !href.starts_with('#') && !is_data_url(href))
        });
        let raw_src = svg_href.or_else(|| node.attr(local_name!("src")));
        let raw_srcset = node.attr(local_name!("srcset"));
        let has_source_set = raw_srcset.is_some_and(|set| !set.trim().is_empty())
            || node.parent.is_some_and(|parent| {
                self.doc.get_node(parent).is_some_and(|parent| {
                    parent.element_data().is_some_and(|element| {
                        element.name.local == local_name!("picture")
                            && parent.children_iter(self.doc.nodes).any(|child| {
                                self.doc.get_node(child).is_some_and(|child| {
                                    child.element_data().is_some_and(|element| {
                                        element.name.local == local_name!("source")
                                            && element
                                                .attr(local_name!("srcset"))
                                                .is_some_and(|set| !set.trim().is_empty())
                                    })
                                })
                            })
                    })
                })
            });
        // https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
        if raw_src.is_none() && !has_source_set {
            let previous = self.doc.image_requests.remove(&target_id);
            if let Some(previous) = previous {
                if let Some(previous_key) = previous.key
                    && let Some(pending) = self.doc.pending_images.get_mut(&previous_key)
                {
                    pending.waiters.retain(|(node, _)| *node != target_id);
                }
                self.doc.layout.clear_image_data(target_id);
                let node = &mut self.doc.nodes[target_id];
                if let Some(element) = node.element_data_mut()
                    && matches!(element.special_data, SpecialElementData::ObjectImage)
                {
                    element.special_data = SpecialElementData::None;
                }
                self.doc.layout.clear_layout_cache(target_id);
                self.doc.insert_damage(target_id, ALL_DAMAGE);
                self.doc
                    .notify_image_settled(target_id, ImageOutcome::Aborted);
            }
            return;
        }
        // https://html.spec.whatwg.org/multipage/images.html#creating-a-source-set-from-attributes
        let mut candidates = raw_srcset.map_or_default(dom::srcset::parse_srcset);
        if let Some(raw) = raw_src.filter(|src| !src.is_empty())
            && !candidates.iter().any(|candidate| candidate.density == 1.0)
        {
            candidates.push(dom::srcset::ImageCandidate {
                url: raw.to_owned(),
                density: 1.0,
            });
        }
        let resolved: Vec<(url::Url, f64)> = candidates
            .iter()
            .filter_map(|candidate| {
                self.doc
                    .resolve_url(&candidate.url)
                    .map(|url| (url, candidate.density))
            })
            .collect();
        let densities: Vec<f64> = resolved.iter().map(|(_, density)| *density).collect();
        let src = dom::srcset::choose_density(&densities, self.doc.viewport.scale_f64())
            .map(|index| resolved[index].0.clone());
        let crossorigin = node.cors_setting();
        let referrer_policy = node.referrer_policy();
        let lazy = node
            .attr(local_name!("loading"))
            .is_some_and(|value| value.eq_ignore_ascii_case("lazy"));
        // https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
        let delays_load_event = !lazy && mutation != ImageMutation::LazyTrigger;
        let key = src.as_ref().map(|url| ImageKey {
            url: url.clone(),
            crossorigin,
            integrity: None,
            referrer_policy,
        });
        // https://html.spec.whatwg.org/multipage/images.html#reacting-to-dom-mutations
        self.doc.image_request_generation = self.doc.image_request_generation.wrapping_add(1);
        let state = ImageRequestState {
            key: key.clone(),
            status: ImageRequestStatus::Pending,
            final_url: None,
            origin_clean: false,
            generation: self.doc.image_request_generation,
            deferred: false,
        };
        if mutation != ImageMutation::Src
            && mutation != ImageMutation::LazyTrigger
            && self
                .doc
                .image_requests
                .get(&target_id)
                .is_some_and(|previous| previous.key == state.key)
        {
            return;
        }
        // https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
        let previous = self.doc.image_requests.insert(target_id, state);
        if let Some(previous) = previous.as_ref()
            && previous.key != key
            && let Some(previous_key) = &previous.key
            && let Some(pending) = self.doc.pending_images.get_mut(previous_key)
        {
            pending.waiters.retain(|(node, _)| *node != target_id);
        }
        self.doc.layout.clear_image_data(target_id);
        let node = &mut self.doc.nodes[target_id];
        if let Some(element) = node.element_data_mut()
            && matches!(element.special_data, SpecialElementData::ObjectImage)
        {
            element.special_data = SpecialElementData::None;
        }
        self.doc.layout.clear_layout_cache(target_id);
        self.doc.insert_damage(target_id, ALL_DAMAGE);

        // https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
        let Some(key) = key else {
            let generation = self.doc.image_request_generation;
            self.doc
                .pending_image_failures
                .push((target_id, generation));
            return;
        };
        if let Some(cached) = self
            .doc
            .image_cache
            .get(&key.url)
            .and_then(|by_mode| by_mode.get(&key.fetch_mode()))
            .cloned()
        {
            self.doc.layout.set_image_data(target_id, cached.image);
            self.doc.layout.clear_layout_cache(target_id);
            self.doc.insert_damage(target_id, ALL_DAMAGE);
            if let Some(request) = self.doc.image_requests.get_mut(&target_id) {
                request.status = ImageRequestStatus::Loaded;
                request.final_url = cached.final_url;
                request.origin_clean = cached.origin_clean;
            }
            self.doc
                .notify_image_settled(target_id, ImageOutcome::Loaded);
            return;
        }

        // https://html.spec.whatwg.org/multipage/images.html#updating-the-image-data
        let waiter = (target_id, ImageType::Image);
        if let Some(pending) = self.doc.pending_images.get_mut(&key) {
            if !pending.waiters.contains(&waiter) {
                pending.waiters.push(waiter);
            }
            self.doc
                .notify_image_settled(target_id, ImageOutcome::Started { delays_load_event });
            return;
        }

        // https://html.spec.whatwg.org/multipage/images.html#lazy-loading
        if mutation != ImageMutation::LazyTrigger
            && lazy
            && (mutation == ImageMutation::Adopt
                || self
                    .doc
                    .nodes
                    .get(target_id)
                    .is_some_and(|node| node.flags.is_in_document()))
        {
            if let Some(request) = self.doc.image_requests.get_mut(&target_id) {
                request.deferred = true;
            }
            if previous.is_some() {
                self.doc
                    .notify_image_settled(target_id, ImageOutcome::Aborted);
            }
            return;
        }

        let mut request = self
            .doc
            .build_request(key.url.clone())
            .kind(dom::request::RequestKind::Image)
            .node(target_id);
        request.headers.insert(
            dom::request::http::header::ACCEPT,
            dom::request::http::HeaderValue::from_static("image/*, */*;q=0.8"),
        );
        if let Some(crossorigin) = crossorigin {
            request = request.crossorigin(crossorigin);
        }
        if let Some(referrer_policy) = referrer_policy {
            request = request.referrer_policy(referrer_policy);
        }
        let request_id = self.doc.enqueue_resource_request(
            request,
            PendingResourceKind::Image {
                request_url: key.url.clone(),
                kind: ImageType::Image,
                key: key.clone(),
            },
        );
        self.doc.pending_images.insert(
            key,
            crate::document::PendingImage {
                request_id,
                waiters: vec![waiter],
            },
        );

        // https://html.spec.whatwg.org/multipage/images.html#lazy-loading
        self.doc
            .notify_image_settled(target_id, ImageOutcome::Started { delays_load_event });
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-object-element
    pub(crate) fn load_object(&mut self, target_id: NodeId) {
        let withheld = self.object_withholds_descendants(target_id);
        self.queue_object_determination(target_id);
        if self.object_withholds_descendants(target_id) != withheld {
            self.reload_descendant_objects(target_id);
        }
    }

    fn object_withholds_descendants(&self, node_id: NodeId) -> bool {
        self.doc
            .nodes
            .get(node_id)
            .and_then(|node| node.element_data())
            .is_some_and(|element| {
                element.name.expanded() == nsname!(html:"object")
                    && (element.represents_object_image()
                        || self
                            .doc
                            .image_requests
                            .get(&node_id)
                            .is_some_and(|request| {
                                matches!(request.status, ImageRequestStatus::Pending)
                            }))
            })
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-object-element
    fn queue_object_determination(&mut self, target_id: NodeId) {
        let Some(node) = self.doc.nodes.get(target_id) else {
            return;
        };
        let has_image_data = node
            .attr(local_name!("data"))
            .is_some_and(|data| !data.is_empty())
            && node.flags.is_in_document()
            && node.attr(local_name!("type")).is_none_or(|type_| {
                let type_ = type_.trim_ascii();
                type_.is_empty()
                    || type_
                        .get(..6)
                        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("image/"))
            })
            && !self.has_ancestor_without_object_fallback(target_id);

        self.reset_object(target_id);
        if !has_image_data {
            self.doc.object_elements.remove(&target_id);
            return;
        }

        self.doc.image_request_generation = self.doc.image_request_generation.wrapping_add(1);
        let generation = self.doc.image_request_generation;
        self.doc.image_requests.insert(
            target_id,
            ImageRequestState {
                key: None,
                status: ImageRequestStatus::Pending,
                final_url: None,
                origin_clean: false,
                generation,
                deferred: false,
            },
        );
        self.doc.notify_image_settled(
            target_id,
            ImageOutcome::Started {
                delays_load_event: true,
            },
        );
        self.doc.object_elements.insert(target_id, None);
        self.doc.has_changes = true;
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-object-element
    fn determine_object_representation(&mut self, target_id: NodeId, being_rendered: bool) {
        self.doc
            .object_elements
            .insert(target_id, Some(being_rendered));
        if !being_rendered {
            let withheld = self.object_withholds_descendants(target_id);
            self.reset_object(target_id);
            if self.object_withholds_descendants(target_id) != withheld {
                self.reload_descendant_objects(target_id);
            }
            return;
        }
        let Some(generation) = self
            .doc
            .image_requests
            .get(&target_id)
            .map(|request| request.generation)
        else {
            return;
        };
        let url = self.doc.nodes[target_id]
            .attr(local_name!("data"))
            .and_then(|data| self.doc.resolve_url(data));
        let Some(url) = url else {
            self.doc
                .pending_image_failures
                .push((target_id, generation));
            return;
        };
        let request = self
            .doc
            .build_request(url.clone())
            .kind(dom::request::RequestKind::Object)
            .node(target_id);
        self.doc.enqueue_resource_request(
            request,
            PendingResourceKind::ObjectImage {
                node_id: target_id,
                request_url: url,
                generation,
            },
        );
    }

    fn has_ancestor_without_object_fallback(&self, target_id: NodeId) -> bool {
        let mut parent = self.doc.nodes[target_id].parent;
        while let Some(id) = parent {
            let node = &self.doc.nodes[id];
            if node.element_data().is_some_and(|element| {
                element.name.expanded() == nsname!(html:"audio")
                    || element.name.expanded() == nsname!(html:"video")
            }) || self.object_withholds_descendants(id)
            {
                return true;
            }
            parent = node.parent;
        }
        false
    }

    fn reset_object(&mut self, target_id: NodeId) {
        if self.doc.image_requests.remove(&target_id).is_none() {
            return;
        }
        let node = &mut self.doc.nodes[target_id];
        let had_image = node
            .element_data()
            .is_some_and(dom::ElementData::represents_object_image);
        if let Some(element) = node.element_data_mut()
            && matches!(element.special_data, SpecialElementData::ObjectImage)
        {
            element.special_data = SpecialElementData::None;
        }
        self.doc.layout.clear_image_data(target_id);
        self.doc.layout.clear_layout_cache(target_id);
        self.doc.insert_damage(target_id, ALL_DAMAGE);
        self.doc
            .notify_image_settled(target_id, ImageOutcome::Aborted);
        if had_image {
            self.doc.iter_subtree_mut(target_id, |id, doc| {
                doc.insert_damage(id, ALL_DAMAGE);
            });
        }
    }

    // https://html.spec.whatwg.org/multipage/iframe-embed-object.html#the-object-element
    pub(crate) fn reload_descendant_objects(&mut self, ancestor_id: NodeId) {
        let mut stack: Vec<NodeId> = self.doc.nodes.children(ancestor_id).collect();
        while let Some(id) = stack.pop() {
            let node = &self.doc.nodes[id];
            stack.extend(node.children_iter(self.doc.nodes));
            if node
                .element_data()
                .is_some_and(|element| element.name.expanded() == nsname!(html:"object"))
            {
                self.load_object(id);
            }
        }
    }

    fn load_custom_paint_src(&mut self, target_id: NodeId) {
        let node = &mut self.doc.nodes[target_id];
        if let Some(raw_src) = node.attr(local_name!("src"))
            && let Ok(custom_paint_source_id) = raw_src.parse::<u64>()
        {
            self.recompute_is_animating = true;
            let canvas_data = SpecialElementData::Canvas(CanvasData {
                custom_paint_source_id,
            });
            node.element_data_mut().unwrap().special_data = canvas_data;
        }
    }

    fn process_control(&mut self, target_id: NodeId) {
        let node = &self.doc.nodes[target_id];
        let Some(data) = node.element_data() else {
            return;
        };
        // https://html.spec.whatwg.org/multipage/input.html#the-input-element — only an HTML element is a control
        if data.name.ns != markup5ever::ns!(html) {
            return;
        }

        let tagname = data.name.local.as_ref();
        let type_attr = data.attr(local_name!("type"));

        if let ("input", Some("checkbox" | "radio")) = (tagname, type_attr) {
            let element = self.doc.nodes[target_id].element_data_mut().unwrap();
            if !matches!(element.special_data, SpecialElementData::CheckboxInput) {
                element.special_data = SpecialElementData::CheckboxInput;
                element.sync_checked_state();
            }
            return;
        }

        self.build_user_agent_shadow(target_id);
    }
}

pub(crate) fn is_data_url(url: &str) -> bool {
    url.trim_start()
        .get(..5)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:"))
}

pub struct ViewportMut<'doc> {
    doc: &'doc mut BaseDocument,
    initial_viewport: Viewport,
}
impl ViewportMut<'_> {
    pub fn new(doc: &mut BaseDocument) -> ViewportMut<'_> {
        let initial_viewport = doc.viewport.clone();
        ViewportMut {
            doc,
            initial_viewport,
        }
    }
}
impl Deref for ViewportMut<'_> {
    type Target = Viewport;

    fn deref(&self) -> &Self::Target {
        &self.doc.viewport
    }
}
impl DerefMut for ViewportMut<'_> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.doc.viewport
    }
}
impl Drop for ViewportMut<'_> {
    fn drop(&mut self) {
        if self.doc.viewport == self.initial_viewport {
            return;
        }

        let changes = DeviceChanges::from_viewports(&self.initial_viewport, &self.doc.viewport);
        self.doc.queue_device_changes(changes);
    }
}
