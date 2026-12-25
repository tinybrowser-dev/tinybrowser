use blitz_traits::node_id::NodeId;
use markup5ever::{LocalName, local_name};

use crate::{
    BaseDocument, ElementData,
    traversal::{AncestorTraverser, TreeTraverser},
};
use blitz_traits::net::{Entry, EntryValue, FormData};
use core::str::FromStr;
use std::fmt::Display;
use style_dom::ElementState;

#[cfg(feature = "file-input")]
pub(crate) const EMPTY_FILE_INPUT_LABEL: &str = "No File Selected";

impl BaseDocument {
    /// Resets the form owner for a given node by either using an explicit form attribute
    /// or finding the nearest ancestor form element
    ///
    /// # Arguments
    /// * `node_id` - The ID of the node whose form owner needs to be reset
    ///
    /// <https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#reset-the-form-owner>
    pub fn reset_form_owner(&mut self, node_id: NodeId) {
        let node = &self.nodes[node_id];
        let Some(element) = node.element_data() else {
            return;
        };

        // First try explicit form attribute
        let final_owner_id = element
            .attr(local_name!("form"))
            .and_then(|owner| self.get_element_by_id(owner))
            .filter(|owner_id| {
                self.get_node(*owner_id)
                    .is_some_and(|node| node.data.is_element_with_tag_name(&local_name!("form")))
            })
            .or_else(|| {
                AncestorTraverser::new(self, node_id).find(|ancestor_id| {
                    self.nodes[*ancestor_id]
                        .data
                        .is_element_with_tag_name(&local_name!("form"))
                })
            });

        if let Some(final_owner_id) = final_owner_id {
            self.controls_to_form.insert(node_id, final_owner_id);
        } else {
            // A removed `form` attribute or a detached ancestor must not leave
            // the node pointing at the previous owner.
            self.controls_to_form.remove(&node_id);
        }
    }

    /// The form owner of a form-associated element, as last resolved by
    /// [`Self::reset_form_owner`]
    /// (<https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#form-owner>).
    pub fn form_owner(&self, node_id: NodeId) -> Option<NodeId> {
        self.controls_to_form.get(&node_id).copied()
    }

    /// Restore the default values of the controls owned by this form.
    pub fn reset_form(&mut self, form_id: NodeId) {
        if !self
            .get_node(form_id)
            .is_some_and(|node| node.data.is_element_with_tag_name(&local_name!("form")))
        {
            return;
        }

        let controls: Vec<_> = self
            .controls_to_form
            .iter()
            .filter_map(|(&id, &owner)| (owner == form_id).then_some(id))
            .collect();
        let mut changed = false;
        for id in controls {
            let Some(node) = self.get_node(id).filter(|node| node.flags.is_in_document()) else {
                continue;
            };
            let Some(element) = node.element_data() else {
                continue;
            };
            if let Some(input) = element.text_input_data() {
                let value = if element.name.local == local_name!("textarea") {
                    node.text_content(&self.nodes)
                } else {
                    element.attr(local_name!("value")).unwrap_or("").to_string()
                };
                if input.editor.raw_text() != value {
                    let input = self.nodes[id]
                        .element_data_mut()
                        .unwrap()
                        .text_input_data_mut()
                        .unwrap();
                    input.set_text(
                        &mut self.font_ctx.lock().unwrap(),
                        &mut self.layout_ctx,
                        &value,
                    );
                    self.clamp_text_input_scroll(id);
                    changed = true;
                }
            } else if let Some(checked) = element.checkbox_input_checked() {
                let default_checked = element.has_attr(local_name!("checked"));
                if checked != default_checked {
                    self.snapshot_node_and(id, ElementState::CHECKED, |node| {
                        node.element_data_mut()
                            .unwrap()
                            .store_checkedness(default_checked, crate::node::Dirtiness::Keep);
                    });
                    self.nodes.mark_ancestors_dirty(id);
                    changed = true;
                }
            }

            #[cfg(feature = "file-input")]
            if self.nodes[id]
                .element_data()
                .is_some_and(|element| element.file_data().is_some())
            {
                let label_text = self.nodes[id]
                    .children
                    .get(1)
                    .and_then(|&label_id| self.nodes[label_id].children.first())
                    .copied();
                self.nodes[id].element_data_mut().unwrap().special_data =
                    crate::node::SpecialElementData::None;
                let mut mutator = self.mutate();
                mutator.clear_attribute(id, crate::qual_name!("value", html));
                if let Some(text_id) = label_text {
                    mutator.set_node_text(text_id, EMPTY_FILE_INPUT_LABEL);
                }
                changed = true;
            }
        }
        if changed {
            self.shell_provider.request_redraw();
        }
    }

    /// Construct the form data entry list for `form_id`.
    pub fn construct_form_entry_list(
        &self,
        form_id: NodeId,
        submitter_id: Option<NodeId>,
    ) -> FormData {
        self.form_data_from_entries(self.form_entry_list(form_id, submitter_id))
    }

    /// Resolves the form's submission attributes, using the submitter's
    /// `form*` overrides when it has them
    /// (<https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#form-submission-algorithm>).
    ///
    /// Returns `None` when the form is not a form element, the action does not
    /// resolve, or the method has no navigation form (`dialog`).
    pub fn plan_form_submission(
        &self,
        node_id: NodeId,
        submitter_id: Option<NodeId>,
    ) -> Option<FormPlan> {
        let node = self.get_node(node_id)?;
        node.data
            .is_element_with_tag_name(&local_name!("form"))
            .then_some(())?;
        let element = node.element_data()?;
        let method = get_form_attr(
            self,
            element,
            local_name!("method"),
            submitter_id,
            local_name!("formmethod"),
        )
        .and_then(|method| method.parse::<FormMethod>().ok())
        .unwrap_or(FormMethod::Get);
        if method == FormMethod::Dialog {
            return None;
        }
        let action = get_form_attr(
            self,
            element,
            local_name!("action"),
            submitter_id,
            local_name!("formaction"),
        )
        .unwrap_or_default();
        let action = self.resolve_url(action)?;
        let enctype = get_form_attr(
            self,
            element,
            local_name!("enctype"),
            submitter_id,
            local_name!("formenctype"),
        )
        .and_then(|enctype| enctype.parse::<RequestContentType>().ok())
        .unwrap_or(RequestContentType::FormUrlEncoded);
        let target = get_form_attr(
            self,
            element,
            local_name!("target"),
            submitter_id,
            local_name!("formtarget"),
        )
        .filter(|target| !target.is_empty())
        .map(str::to_owned);
        Some(FormPlan {
            action,
            method,
            enctype,
            target,
        })
    }

    /// A form's entry list, in tree order
    /// (<https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#constructing-the-form-data-set>).
    ///
    /// File controls are reported by node id rather than by path: the renderer
    /// resolves the JS `File` objects the page assigned, while the fork's own
    /// navigation reads `ElementData::file_data`.
    pub(crate) fn form_entry_list(
        &self,
        form_id: NodeId,
        submitter_id: Option<NodeId>,
    ) -> Vec<FormEntry> {
        let mut entry_list = Vec::new();
        // A missing form (a stale node id) has no controls.
        if self
            .get_node(form_id)
            .and_then(|node| node.element_data())
            .is_none()
        {
            return entry_list;
        }

        fn datalist_ancestor(doc: &BaseDocument, node_id: NodeId) -> bool {
            AncestorTraverser::new(doc, node_id).any(|node_id| {
                doc.nodes[node_id]
                    .data
                    .is_element_with_tag_name(&local_name!("datalist"))
            })
        }

        // For each element field in controls, in tree order:
        for control_id in TreeTraverser::new(self) {
            let Some(node) = self.get_node(control_id) else {
                continue;
            };
            let Some(element) = node.element_data() else {
                continue;
            };

            if self.form_owner(control_id) != Some(form_id) {
                continue;
            }

            let element_type = element.attr(local_name!("type"));
            let type_is =
                |name: &str| element_type.is_some_and(|value| value.eq_ignore_ascii_case(name));

            // A datalist descendant, a disabled field, a non-submitter button,
            // or an unchecked checkbox/radio contributes nothing.
            if datalist_ancestor(self, node.id)
                || element.attr(local_name!("disabled")).is_some()
                || self.disabled_by_fieldset(node.id)
                || (element.name.local == local_name!("button") && Some(node.id) != submitter_id)
                || (element.name.local == local_name!("input")
                    && (((type_is("checkbox") || type_is("radio"))
                        && !element.checkbox_input_checked().unwrap_or(false))
                        || (type_is("submit") && Some(node.id) != submitter_id)
                        || type_is("button")
                        || type_is("reset")))
            {
                continue;
            }

            // An image button contributes its selected coordinates. With no
            // name the entries are bare `x` / `y`; otherwise they are
            // `<name>.x` / `<name>.y`. No activation point is carried on the
            // element, so the selected coordinate is (0, 0).
            if element.name.local == local_name!("input") && type_is("image") {
                if Some(node.id) != submitter_id {
                    continue;
                }
                let name = element.attr(local_name!("name")).unwrap_or_default();
                let prefix = if name.is_empty() {
                    String::new()
                } else {
                    format!("{name}.")
                };
                entry_list.push(FormEntry {
                    name: format!("{prefix}x"),
                    value: FormEntryValue::Text("0".to_owned()),
                });
                entry_list.push(FormEntry {
                    name: format!("{prefix}y"),
                    value: FormEntryValue::Text("0".to_owned()),
                });
                continue;
            }

            let Some(name) = element
                .attr(local_name!("name"))
                .filter(|name| !name.is_empty())
            else {
                continue;
            };

            if element.name.local == local_name!("input")
                && (type_is("checkbox") || type_is("radio"))
            {
                let value = element.attr(local_name!("value")).unwrap_or("on");
                entry_list.push(FormEntry {
                    name: name.to_owned(),
                    value: FormEntryValue::Text(value.to_owned()),
                });
                continue;
            }

            #[cfg(feature = "file-input")]
            if element.name.local == local_name!("input") && type_is("file") {
                entry_list.push(FormEntry {
                    name: name.to_owned(),
                    value: FormEntryValue::File(node.id),
                });
                continue;
            }

            if element.name.local == local_name!("input")
                && type_is("hidden")
                && name.eq_ignore_ascii_case("_charset_")
            {
                entry_list.push(FormEntry {
                    name: name.to_owned(),
                    value: FormEntryValue::Text("UTF-8".to_owned()),
                });
            } else if let Some(text) = element.text_input_data() {
                entry_list.push(FormEntry {
                    name: name.to_owned(),
                    value: FormEntryValue::Text(text.editor.text().to_string()),
                });
            } else if let Some(value) = element.attr(local_name!("value")) {
                entry_list.push(FormEntry {
                    name: name.to_owned(),
                    value: FormEntryValue::Text(value.to_owned()),
                });
            }
        }
        entry_list
    }

    /// Whether `node` is disabled because a `fieldset` ancestor is disabled
    /// and `node` is not inside that fieldset's first `legend`
    /// (<https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#concept-fe-disabled>).
    pub fn disabled_by_fieldset(&self, node_id: NodeId) -> bool {
        let mut node = node_id;
        while let Some(parent) = self.get_node(node).and_then(|current| current.parent) {
            let is_fieldset = self.get_node(parent).is_some_and(|current| {
                current
                    .data
                    .is_element_with_tag_name(&local_name!("fieldset"))
                    && current.data.has_attr(local_name!("disabled"))
            });
            if is_fieldset && !self.inside_first_legend(node, parent) {
                return true;
            }
            node = parent;
        }
        false
    }

    /// Whether `node_id` is "actually disabled", the condition `:disabled`
    /// matches and `:enabled` negates
    /// (<https://html.spec.whatwg.org/multipage/semantics-other.html#concept-element-disabled>).
    pub fn actually_disabled(&self, node_id: NodeId) -> bool {
        let Some(element) = self.get_node(node_id).and_then(|node| node.element_data()) else {
            return false;
        };
        // Only an HTML element that can be disabled has a disabled state. The
        // `disabled` attribute on any other element, such as `<div disabled>`,
        // has no effect, and a non-control inside a disabled `fieldset` is not
        // itself disabled
        // (<https://html.spec.whatwg.org/multipage/semantics-other.html#concept-element-disabled>).
        if !element.can_be_disabled() {
            return false;
        }
        let local = &element.name.local;
        if local == &local_name!("fieldset") {
            // A disabled fieldset is one with the attribute, or one inside another
            // disabled fieldset's group (outside its first `legend`)
            // (<https://html.spec.whatwg.org/multipage/form-elements.html#concept-fieldset-disabled>).
            return element.has_attr(local_name!("disabled")) || self.disabled_by_fieldset(node_id);
        }
        if local == &local_name!("optgroup") {
            return element.has_attr(local_name!("disabled"))
                || self
                    .nearest_ancestor_select(node_id, true)
                    .is_some_and(|select| self.disabled_form_control(select));
        }
        if local == &local_name!("option") {
            return self.option_disabled(node_id)
                || self
                    .nearest_ancestor_select(node_id, false)
                    .is_some_and(|select| self.disabled_form_control(select));
        }
        self.disabled_form_control(node_id)
    }

    /// A button, input, select, or textarea is disabled by its own attribute
    /// or by a disabled `fieldset` ancestor
    /// (<https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#concept-fe-disabled>).
    fn disabled_form_control(&self, node_id: NodeId) -> bool {
        self.get_node(node_id)
            .is_some_and(|node| node.data.has_attr(local_name!("disabled")))
            || self.disabled_by_fieldset(node_id)
    }

    /// An option is disabled through its own attribute or its nearest
    /// `optgroup` ancestor. The search stops at a `select`, `hr`, `datalist`,
    /// or `option` ancestor, which is why invalidly nested options do not
    /// inherit disabledness
    /// (<https://html.spec.whatwg.org/multipage/form-elements.html#concept-option-disabled>).
    pub fn option_disabled(&self, node_id: NodeId) -> bool {
        let Some(element) = self.get_node(node_id).and_then(|node| node.element_data()) else {
            return false;
        };
        if element.has_attr(local_name!("disabled")) {
            return true;
        }
        let mut current = node_id;
        while let Some(parent) = self.get_node(current).and_then(|node| node.parent) {
            let Some(element) = self.get_node(parent).and_then(|node| node.element_data()) else {
                current = parent;
                continue;
            };
            let local = &element.name.local;
            if local == &local_name!("select")
                || local == &local_name!("hr")
                || local == &local_name!("datalist")
                || local == &local_name!("option")
            {
                return false;
            }
            if local == &local_name!("optgroup") {
                return element.has_attr(local_name!("disabled"));
            }
            current = parent;
        }
        false
    }

    /// The nearest `select` ancestor, `optgroup` and `option` inherit
    /// disabledness from it. The walk stops at a `datalist`, `hr`, or `option`
    /// ancestor, and at a second `optgroup`: an `optgroup` counts itself, so a
    /// nested `optgroup` has none, and an `option` may have one
    /// (<https://html.spec.whatwg.org/multipage/form-elements.html#option-element-nearest-ancestor-select>).
    pub(crate) fn nearest_ancestor_select(
        &self,
        node_id: NodeId,
        self_is_optgroup: bool,
    ) -> Option<NodeId> {
        let mut seen_optgroup = self_is_optgroup;
        let mut current = node_id;
        while let Some(parent) = self.get_node(current).and_then(|node| node.parent) {
            let Some(element) = self.get_node(parent).and_then(|node| node.element_data()) else {
                current = parent;
                continue;
            };
            let local = &element.name.local;
            if local == &local_name!("datalist")
                || local == &local_name!("hr")
                || local == &local_name!("option")
            {
                return None;
            }
            if local == &local_name!("optgroup") {
                if seen_optgroup {
                    return None;
                }
                seen_optgroup = true;
            }
            if local == &local_name!("select") {
                return Some(parent);
            }
            current = parent;
        }
        None
    }

    /// Recompute [`ElementState::DISABLED`] and [`ElementState::ENABLED`] for
    /// `node_id` and every descendant.
    ///
    /// The bits cannot follow the `disabled` attribute alone: `fieldset`,
    /// `select`, and `optgroup` ancestors disable their descendants, so a
    /// change anywhere above a control has to resync the subtree below it.
    pub fn sync_disabled_subtree(&mut self, node_id: NodeId) {
        let mut stack = vec![node_id];
        while let Some(id) = stack.pop() {
            let Some(node) = self.get_node(id) else {
                continue;
            };
            stack.extend(node.children.iter().copied());
            if !node
                .element_data()
                .is_some_and(ElementData::can_be_disabled)
            {
                continue;
            }
            let disabled = self.actually_disabled(id);
            let Some(element) = self.nodes[id].element_data_mut() else {
                continue;
            };
            element.element_state.set(ElementState::DISABLED, disabled);
            element.element_state.set(ElementState::ENABLED, !disabled);
            // Focusability is cached from the disabled state, so it follows the
            // bit the ancestor walk just computed
            // (<https://html.spec.whatwg.org/multipage/interaction.html#focusable-area>).
            element.flush_is_focussable();
            // A disabled control is not mutable, so `:read-write` and
            // `:read-only` follow the bits
            // (<https://html.spec.whatwg.org/multipage/semantics-other.html#selector-read-write>).
            element.sync_form_selector_state();
        }
    }

    /// Whether `node_id` is inside the first `legend` child of `fieldset`.
    fn inside_first_legend(&self, node_id: NodeId, fieldset: NodeId) -> bool {
        let legend = self.get_node(fieldset).and_then(|current| {
            current.children.iter().copied().find(|child| {
                self.get_node(*child)
                    .is_some_and(|node| node.data.is_element_with_tag_name(&local_name!("legend")))
            })
        });
        let Some(legend) = legend else {
            return false;
        };
        // Walk from `node` to the fieldset; the legend is on the path when the
        // node is the legend itself or one of its descendants.
        let mut current = Some(node_id);
        while let Some(id) = current {
            if id == legend {
                return true;
            }
            if id == fieldset {
                return false;
            }
            current = self.get_node(id).and_then(|node| node.parent);
        }
        false
    }

    fn form_data_from_entries(&self, entries: Vec<FormEntry>) -> FormData {
        let mut form_data = FormData::new();
        for entry in entries {
            match entry.value {
                FormEntryValue::Text(value) => form_data.0.push(Entry {
                    name: entry.name,
                    value: EntryValue::String(value),
                }),
                #[cfg(feature = "file-input")]
                FormEntryValue::File(node_id) => {
                    let files = self
                        .get_node(node_id)
                        .and_then(|node| node.element_data())
                        .and_then(|element| element.file_data());
                    if let Some(files) = files {
                        if files.is_empty() {
                            form_data.0.push(Entry {
                                name: entry.name,
                                value: EntryValue::EmptyFile,
                            });
                        } else {
                            for path in files.iter() {
                                form_data.0.push(Entry {
                                    name: entry.name.clone(),
                                    value: EntryValue::File(path.clone()),
                                });
                            }
                        }
                    } else {
                        form_data.0.push(Entry {
                            name: entry.name,
                            value: EntryValue::EmptyFile,
                        });
                    }
                }
            }
        }
        form_data
    }
}

/// One control's contribution to a form's entry list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum FormEntryValue {
    /// A text-like value (a normal control, a checkbox value, or `_charset_`).
    Text(String),
    /// A file control; `submit_form` reads its `ElementData::file_data`.
    #[cfg(feature = "file-input")]
    File(NodeId),
}

/// One form entry, with the source control a file value came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FormEntry {
    pub(crate) name: String,
    pub(crate) value: FormEntryValue,
}

/// The resolved method, action, enctype, and target of one submission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FormPlan {
    pub action: url::Url,
    pub method: FormMethod,
    pub enctype: RequestContentType,
    /// The `target`/`formtarget` value, absent when the attribute is missing or
    /// empty.
    pub target: Option<String>,
}

fn get_form_attr<'a>(
    doc: &'a BaseDocument,
    form: &'a ElementData,
    form_local: impl PartialEq<LocalName>,
    submitter_id: Option<NodeId>,
    submitter_local: impl PartialEq<LocalName>,
) -> Option<&'a str> {
    submitter_id
        .and_then(|submitter_id| get_submitter_attr(doc, submitter_id, submitter_local))
        .or_else(|| form.attr(form_local))
}

fn get_submitter_attr(
    doc: &BaseDocument,
    submitter_id: NodeId,
    local_name: impl PartialEq<LocalName>,
) -> Option<&str> {
    doc.get_node(submitter_id)
        .and_then(|node| node.element_data())
        .filter(|element_data| element_data.is_submit_button())
        .and_then(|element_data| element_data.attr(local_name))
}

#[derive(Debug, Copy, Clone, PartialEq, Eq)]
pub enum FormMethod {
    Get,
    Post,
    Dialog,
}

impl FormMethod {
    /// The canonical keyword the `method`/`formmethod` getters return.
    pub fn as_str(self) -> &'static str {
        match self {
            FormMethod::Get => "get",
            FormMethod::Post => "post",
            FormMethod::Dialog => "dialog",
        }
    }
}

impl FromStr for FormMethod {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        // Enumerated matching is ASCII case-insensitive and untrimmed
        // (<https://html.spec.whatwg.org/multipage/common-microsyntaxes.html#keywords-and-enumerated-attributes>).
        Ok(match () {
            _ if s.eq_ignore_ascii_case("get") => FormMethod::Get,
            _ if s.eq_ignore_ascii_case("post") => FormMethod::Post,
            _ if s.eq_ignore_ascii_case("dialog") => FormMethod::Dialog,
            _ => return Err(()),
        })
    }
}

impl Display for FormMethod {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}
/// Supported content types for HTTP requests
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestContentType {
    /// application/x-www-form-urlencoded
    FormUrlEncoded,
    /// multipart/form-data
    MultipartFormData,
    /// text/plain
    TextPlain,
}

impl RequestContentType {
    /// The canonical keyword the `enctype`/`formenctype` getters return.
    pub fn as_str(self) -> &'static str {
        match self {
            RequestContentType::FormUrlEncoded => "application/x-www-form-urlencoded",
            RequestContentType::MultipartFormData => "multipart/form-data",
            RequestContentType::TextPlain => "text/plain",
        }
    }
}

impl FromStr for RequestContentType {
    type Err = ();
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        // Enumerated matching is ASCII case-insensitive and untrimmed
        // (<https://html.spec.whatwg.org/multipage/common-microsyntaxes.html#keywords-and-enumerated-attributes>).
        Ok(match () {
            _ if s.eq_ignore_ascii_case("application/x-www-form-urlencoded") => {
                RequestContentType::FormUrlEncoded
            }
            _ if s.eq_ignore_ascii_case("multipart/form-data") => {
                RequestContentType::MultipartFormData
            }
            _ if s.eq_ignore_ascii_case("text/plain") => RequestContentType::TextPlain,
            _ => return Err(()),
        })
    }
}

impl Display for RequestContentType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Attribute, DocumentConfig, qual_name};
    use blitz_traits::shell::{ColorScheme, Viewport};

    fn attribute(name: markup5ever::QualName, value: &str) -> Attribute {
        Attribute {
            name,
            value: value.into(),
        }
    }

    /// `disabled` only has an effect on HTML form controls: a `div` carrying it
    /// is not disabled, and a `div` inside a disabled `fieldset` is not
    /// disabled either, while a `button` in that fieldset is
    /// (<https://html.spec.whatwg.org/multipage/semantics-other.html#concept-element-disabled>).
    #[test]
    fn only_html_form_controls_are_actually_disabled() {
        let mut doc = BaseDocument::new(DocumentConfig {
            viewport: Some(Viewport::new(400, 300, 1.0, ColorScheme::Light)),
            ..Default::default()
        });
        let root = doc.root_node().id;
        let (disabled_div, grouped_div, grouped_button) = {
            let mut mutator = doc.mutate();
            let html = mutator.create_element(qual_name!("html", html), vec![]);
            let body = mutator.create_element(qual_name!("body", html), vec![]);
            let disabled_div = mutator.create_element(
                qual_name!("div", html),
                vec![
                    attribute(qual_name!("tabindex"), "0"),
                    attribute(qual_name!("disabled"), "true"),
                ],
            );
            let fieldset = mutator.create_element(
                qual_name!("fieldset", html),
                vec![attribute(qual_name!("disabled"), "")],
            );
            let grouped_div = mutator.create_element(
                qual_name!("div", html),
                vec![attribute(qual_name!("tabindex"), "0")],
            );
            let grouped_button = mutator.create_element(qual_name!("button", html), vec![]);
            mutator.append_children(fieldset, &[grouped_div, grouped_button]);
            mutator.append_children(body, &[disabled_div, fieldset]);
            mutator.append_children(html, &[body]);
            mutator.append_children(root, &[html]);
            (disabled_div, grouped_div, grouped_button)
        };

        doc.sync_disabled_subtree(root);

        for (name, id) in [
            ("div[disabled]", disabled_div),
            ("fieldset div", grouped_div),
        ] {
            assert!(
                !doc.actually_disabled(id),
                "{name} is not an actually disabled form control"
            );
            assert!(
                doc.get_node(id).unwrap().is_focussable(),
                "{name} stays focusable"
            );
        }
        assert!(
            doc.actually_disabled(grouped_button),
            "a button in a disabled fieldset is disabled"
        );
        assert!(
            !doc.get_node(grouped_button).unwrap().is_focussable(),
            "a genuinely disabled button is not focusable"
        );
    }
}
