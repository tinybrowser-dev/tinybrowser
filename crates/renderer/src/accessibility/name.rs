// https://www.w3.org/TR/accname-1.2/

use layout::web_dom::forms::{self, collapse_whitespace};
use layout::web_dom::input::{self, InputType};
use layout::web_dom::text;
use layout::web_dom::tree::{NodeId, attr, html_namespace, root_of};
use layout::{CopyStyleGetters, DocRef, NodeData};
use servo_style::values::computed::counters::{Content, ContentItem};

use super::{
    AxBuilder, compute_role, element_kind, enclosing_label_for, is_aria_hidden, is_display_none,
    is_html_element, is_labelable, is_pruned, is_visible, semantic_attr,
};

// https://www.w3.org/TR/accname-1.2/#computation-steps
#[derive(Clone, Copy)]
struct Step {
    origin: NodeId,
    referenced: bool,
    embedded: bool,
    include_hidden: bool,
}

fn is_blank(text: &str) -> bool {
    text.trim().is_empty()
}

fn author_text(value: Option<&str>) -> Option<String> {
    value
        .filter(|value| !is_blank(value))
        .map(collapse_whitespace)
}

impl AxBuilder<'_> {
    // https://www.w3.org/TR/accname-1.2/#mapping_additional_nd_te
    pub(super) fn compute_name(&self, node: NodeId) -> Option<String> {
        let step = Step {
            origin: node,
            referenced: false,
            embedded: false,
            include_hidden: false,
        };
        let name = collapse_whitespace(&self.text_alternative(node, step, &mut Vec::new()));
        (!name.is_empty()).then_some(name)
    }

    // https://www.w3.org/TR/accname-1.2/#mapping_additional_nd_description
    pub(super) fn compute_description(&self, node: NodeId) -> Option<String> {
        self.referenced_text(node, "aria-describedby", node)
            .or_else(|| author_text(semantic_attr(self.base(), node, "aria-description")))
    }

    // https://www.w3.org/TR/accname-1.2/#comp_labelledby
    fn referenced_text(&self, node: NodeId, attribute: &str, origin: NodeId) -> Option<String> {
        let parts: Vec<String> = self
            .referenced_elements(node, attribute)
            .into_iter()
            .map(|target| {
                let step = Step {
                    origin,
                    referenced: true,
                    embedded: target != origin,
                    include_hidden: self.is_hidden_from_all(target),
                };
                collapse_whitespace(&self.text_alternative(target, step, &mut Vec::new()))
            })
            .filter(|text| !text.is_empty())
            .collect();
        (!parts.is_empty()).then(|| parts.join(" "))
    }

    fn is_hidden_from_all(&self, node: NodeId) -> bool {
        let base = self.base();
        !is_visible(base, node)
            || std::iter::successors(Some(node), |&id| {
                base.get_node(id)?.flat_parent(base.tree())
            })
            .any(|id| is_subtree_hidden(base, id))
    }

    // https://www.w3.org/TR/accname-1.2/#computation-steps
    fn text_alternative(&self, node: NodeId, step: Step, path: &mut Vec<NodeId>) -> String {
        if path.contains(&node) {
            return String::new();
        }
        let base = self.base();
        let (html, local) = element_kind(base, node);
        let local = local.as_deref().unwrap_or("");
        let (role, _) = compute_role(base, node, html, local);
        // https://www.w3.org/TR/accname-1.2/#comp_labelledby
        if !step.referenced
            && let Some(text) = self.referenced_text(node, "aria-labelledby", step.origin)
        {
            return text;
        }
        // https://www.w3.org/TR/accname-1.2/#comp_embedded_control
        if step.embedded
            && let Some(value) = self.embedded_value(node, html, local, role, step, path)
        {
            return value;
        }
        // https://www.w3.org/TR/accname-1.2/#comp_label
        if let Some(label) = author_text(semantic_attr(base, node, "aria-label")) {
            return label;
        }
        path.push(node);
        let text = self
            .host_language_label(node, html, local, step, path)
            .unwrap_or_else(|| self.content_or_tooltip(node, html, local, role, step, path));
        path.pop();
        text
    }

    fn content_or_tooltip(
        &self,
        node: NodeId,
        html: bool,
        local: &str,
        role: &str,
        step: Step,
        path: &mut Vec<NodeId>,
    ) -> String {
        let base = self.base();
        let tooltip = || author_text(attr(base, node, "title"));
        // https://www.w3.org/TR/html-aam-1.0/#tr-td-th-elements-accessible-name-computation — the title wins, and like Chromium the contents still name a cell without one
        let author_first = html && matches!(local, "tr" | "td" | "th") && !step.embedded;
        if author_first && let Some(title) = tooltip() {
            return title;
        }
        // https://www.w3.org/TR/accname-1.2/#comp_name_from_content
        // https://www.w3.org/TR/html-aam-1.0/#input-type-file-accessible-name-computation — the parts of the control are not its content
        let has_content = !(html && local == "input");
        let text = if has_content
            && (step.referenced || step.embedded || allows_name_from_content(role))
        {
            self.contents(node, step, path)
        } else {
            String::new()
        };
        if !is_blank(&text) {
            return text;
        }
        // https://www.w3.org/TR/accname-1.2/#comp_tooltip
        tooltip()
            .or_else(|| {
                // https://www.w3.org/TR/html-aam-1.0/#input-type-text-input-type-password-input-type-number-input-type-search-input-type-tel-input-type-email-input-type-url-and-textarea-element-accessible-name-computation
                matches!(role, "textbox" | "searchbox" | "spinbutton" | "combobox")
                    .then(|| {
                        author_text(attr(base, node, "placeholder"))
                            .or_else(|| author_text(semantic_attr(base, node, "aria-placeholder")))
                    })
                    .flatten()
            })
            .unwrap_or(text)
    }

    // https://www.w3.org/TR/accname-1.2/#comp_embedded_control
    fn embedded_value(
        &self,
        node: NodeId,
        html: bool,
        local: &str,
        role: &str,
        step: Step,
        path: &mut Vec<NodeId>,
    ) -> Option<String> {
        let base = self.base();
        let native = html && matches!(local, "input" | "textarea" | "select");
        match role {
            "textbox" | "searchbox" if native => Some(self.control_value(node, local)),
            "textbox" | "searchbox" => {
                path.push(node);
                let text = self.contents(node, step, path);
                path.pop();
                Some(text)
            }
            "combobox" | "listbox" if html && local == "select" => {
                Some(selected_option_text(base, node))
            }
            "combobox" if native => Some(self.control_value(node, local)),
            "combobox" | "listbox" => self.selected_options(node, step, path),
            "slider" | "spinbutton" | "scrollbar" | "progressbar" | "meter" => {
                author_text(semantic_attr(base, node, "aria-valuetext"))
                    .or_else(|| author_text(semantic_attr(base, node, "aria-valuenow")))
                    .or_else(|| native.then(|| self.control_value(node, local)))
                    .or_else(|| {
                        (html && matches!(local, "progress" | "meter"))
                            .then(|| author_text(attr(base, node, "value")))
                            .flatten()
                    })
            }
            _ => None,
        }
    }

    fn control_value(&self, node: NodeId, local: &str) -> String {
        let base = self.base();
        if local == "textarea" {
            return forms::textarea_api_value(base, node);
        }
        let value = input::current_value(self.parsed.as_ref(), node);
        if input::input_type(base, node) == Some(InputType::Password) {
            return "\u{2022}".repeat(value.chars().count());
        }
        value
    }

    fn selected_options(&self, node: NodeId, step: Step, path: &mut Vec<NodeId>) -> Option<String> {
        let base = self.base();
        let mut options = Vec::new();
        let mut stack = vec![node];
        while let Some(current) = stack.pop() {
            if super::aria_true(base, current, "aria-selected") {
                options.push(self.text_alternative(current, step, path));
                continue;
            }
            stack.extend(super::flat_children(base, current).into_iter().rev());
        }
        (!options.is_empty()).then(|| options.join(" "))
    }

    // https://www.w3.org/TR/accname-1.2/#comp_host_language_label
    // https://www.w3.org/TR/html-aam-1.0/#accessible-name-and-description-computation
    fn host_language_label(
        &self,
        node: NodeId,
        html: bool,
        local: &str,
        step: Step,
        path: &mut Vec<NodeId>,
    ) -> Option<String> {
        let base = self.base();
        if !html {
            // https://www.w3.org/TR/svg-aam-1.0/#mapping_additional_nd
            let title = base
                .get_node(node)?
                .children_iter(base.tree())
                .find(|&child| element_kind(base, child) == (false, Some("title".to_owned())))
                .and_then(|title| author_text(Some(&super::raw_text(base, title))));
            return title.or_else(|| {
                (local == "a")
                    .then(|| author_text(xlink_title(base, node)))
                    .flatten()
            });
        }
        if (is_labelable(local) || forms::is_form_associated_custom(base, node))
            && let Some(text) = self.labels_text(node, step, path)
        {
            return Some(text);
        }
        match local {
            "table" => self.visible_child_text(node, "caption", step, path),
            "fieldset" => self.visible_child_text(node, "legend", step, path),
            "optgroup" => author_text(attr(base, node, "label")),
            "option" => author_text(attr(base, node, "label")).or_else(|| {
                let text = forms::option_text(base, node);
                (!text.is_empty()).then_some(text)
            }),
            "img" | "area" => author_text(attr(base, node, "alt")),
            "input" => match input::input_type(base, node).unwrap_or(InputType::Text) {
                InputType::Image => author_text(attr(base, node, "alt")),
                InputType::Submit => Some(button_label(base, node, "Submit")),
                InputType::Reset => Some(button_label(base, node, "Reset")),
                InputType::Button => author_text(attr(base, node, "value")),
                InputType::Hidden
                | InputType::Text
                | InputType::Search
                | InputType::Tel
                | InputType::Url
                | InputType::Email
                | InputType::Password
                | InputType::Date
                | InputType::Month
                | InputType::Week
                | InputType::Time
                | InputType::DatetimeLocal
                | InputType::Number
                | InputType::Range
                | InputType::Color
                | InputType::Checkbox
                | InputType::Radio
                | InputType::File => None,
            },
            _ => None,
        }
    }

    // https://html.spec.whatwg.org/multipage/forms.html#dom-lfe-labels
    fn labels_text(&self, node: NodeId, step: Step, path: &mut Vec<NodeId>) -> Option<String> {
        let base = self.base();
        let referring = attr(base, node, "id")
            .and_then(|id| self.label_map.get(&(root_of(base, node), id.to_owned())))
            .into_iter()
            .flatten()
            .copied()
            .filter(|&label| forms::labeled_control(base, label) == Some(node));
        let parts: Vec<String> = referring
            .chain(enclosing_label_for(base, node))
            .filter(|&label| step.include_hidden || !self.is_hidden_from_all(label))
            .map(|label| {
                let step = Step {
                    embedded: true,
                    ..step
                };
                collapse_whitespace(&self.text_alternative(label, step, path))
            })
            .filter(|text| !text.is_empty())
            .collect();
        (!parts.is_empty()).then(|| parts.join(" "))
    }

    fn visible_child_text(
        &self,
        node: NodeId,
        local: &str,
        step: Step,
        path: &mut Vec<NodeId>,
    ) -> Option<String> {
        let base = self.base();
        let child = base
            .get_node(node)?
            .children_iter(base.tree())
            .find(|&child| {
                is_html_element(base, child, local)
                    && (step.include_hidden || !self.is_hidden_from_all(child))
            })?;
        let step = Step {
            embedded: true,
            ..step
        };
        let text = self.text_alternative(child, step, path);
        (!is_blank(&text)).then_some(text)
    }

    // https://www.w3.org/TR/accname-1.2/#comp_name_from_content
    fn contents(&self, node: NodeId, step: Step, path: &mut Vec<NodeId>) -> String {
        let base = self.base();
        let step = Step {
            embedded: true,
            ..step
        };
        let mut out = String::new();
        // https://www.w3.org/TR/accname-1.2/#comp_name_from_content_css_generated_content
        self.push_generated(base.before(node), &mut out);
        // https://www.w3.org/TR/accname-1.2/#comp_name_from_content_for_each_child
        for child in super::flat_children(base, node) {
            self.push_child(node, child, step, path, &mut out);
        }
        for owned in self.referenced_elements(node, "aria-owns") {
            if !step.include_hidden && self.is_hidden_from_all(owned) {
                continue;
            }
            out.push(' ');
            self.push_child(node, owned, step, path, &mut out);
            out.push(' ');
        }
        self.push_generated(base.after(node), &mut out);
        out
    }

    fn push_child(
        &self,
        parent: NodeId,
        child: NodeId,
        step: Step,
        path: &mut Vec<NodeId>,
        out: &mut String,
    ) {
        let base = self.base();
        let Some(tree) = base.get_node(child) else {
            return;
        };
        let element = match &tree.data {
            // https://www.w3.org/TR/accname-1.2/#comp_text_node
            NodeData::Text(text) => {
                if step.include_hidden || is_visible(base, parent) {
                    out.push_str(text.content.as_lossy_str());
                }
                return;
            }
            NodeData::Element(element) => element,
            _ => return,
        };
        if path.contains(&child) || is_pruned(base, child) {
            return;
        }
        // https://www.w3.org/TR/accname-1.2/#comp_hidden_not_referenced
        if !step.include_hidden && is_subtree_hidden(base, child) {
            return;
        }
        if element.name.ns == html_namespace() && element.name.local.as_str() == "br" {
            out.push(' ');
            return;
        }
        let text = if step.include_hidden || is_visible(base, child) {
            self.text_alternative(child, step, path)
        } else {
            path.push(child);
            let text = self.contents(child, step, path);
            path.pop();
            text
        };
        push_spaced(base, child, &text, out);
    }

    fn push_generated(&self, pseudo: Option<NodeId>, out: &mut String) {
        let base = self.base();
        let Some(pseudo) = pseudo else {
            return;
        };
        let Some(style) = base.primary_styles(pseudo) else {
            return;
        };
        let Content::Items(content) = &style.get_counters().content else {
            return;
        };
        // https://drafts.csswg.org/css-content-3/#alt
        let (shown, alternative) = content.items.split_at(content.alt_start);
        let items = if alternative.is_empty() {
            shown
        } else {
            alternative
        };
        let text: String = items
            .iter()
            .filter_map(|item| match item {
                ContentItem::String(text) => Some(&**text),
                _ => None,
            })
            .collect();
        push_spaced(base, pseudo, &text, out);
    }
}

fn push_spaced(base: DocRef<'_>, node: NodeId, text: &str, out: &mut String) {
    let inline = base.primary_styles(node).is_none_or(|style| {
        let display = style.clone_display();
        display.is_inline_flow() || display.is_contents()
    });
    if inline {
        out.push_str(text);
    } else {
        out.push(' ');
        out.push_str(text);
        out.push(' ');
    }
}

fn is_subtree_hidden(base: DocRef<'_>, node: NodeId) -> bool {
    is_aria_hidden(base, node) || text::html_hidden(base, node) || is_display_none(base, node)
}

// https://www.w3.org/TR/SVG2/linking.html#XLinkTitleAttribute
fn xlink_title(base: DocRef<'_>, node: NodeId) -> Option<&str> {
    base.get_node(node)?
        .data
        .downcast_element()?
        .attrs()
        .iter()
        .find(|attr| {
            &*attr.name.ns == "http://www.w3.org/1999/xlink" && &*attr.name.local == "title"
        })
        .map(|attr| attr.value.as_lossy_str())
}

fn button_label(base: DocRef<'_>, node: NodeId, default: &str) -> String {
    attr(base, node, "value").map_or_else(|| default.to_owned(), collapse_whitespace)
}

fn selected_option_text(base: DocRef<'_>, select: NodeId) -> String {
    let selected: Vec<String> = forms::select_options(base, select)
        .into_iter()
        .filter(|option| {
            base.get_node(*option)
                .and_then(|tree| tree.data.downcast_element())
                .is_some_and(layout::ElementData::selectedness)
        })
        .map(|option| forms::option_text(base, option))
        .collect();
    selected.join(" ")
}

// https://www.w3.org/TR/wai-aria-1.2/#namefromcontent
fn allows_name_from_content(role: &str) -> bool {
    matches!(
        role,
        "button"
            | "link"
            | "heading"
            | "option"
            | "listitem"
            | "cell"
            | "columnheader"
            | "rowheader"
            | "row"
            | "gridcell"
            | "tab"
            | "menuitem"
            | "menuitemcheckbox"
            | "menuitemradio"
            | "checkbox"
            | "radio"
            | "switch"
            | "treeitem"
            | "tooltip"
            | "doc-backlink"
            | "doc-biblioref"
            | "doc-glossref"
            | "doc-noteref"
    )
}
