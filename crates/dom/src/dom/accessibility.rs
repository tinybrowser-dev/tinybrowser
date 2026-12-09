// https://www.w3.org/TR/html-aam-1.0/
// https://www.w3.org/TR/accname-1.2/
// https://www.w3.org/TR/wai-aria-1.2/
// https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/

use std::collections::{HashMap, HashSet};

use blitz_dom::{BaseDocument, CopyStyleGetters, NodeData};
use style::properties::generated::longhands::visibility::computed_value::T as StyloVisibility;

use crate::Parsed;
use crate::dom::forms;
use crate::dom::input::{self, InputType};
use crate::dom::text;
use crate::dom::tree::{BlitzId, NodeId, attr, html_namespace};
use crate::protocol::{AxNode, AxProperty, AxPropertyValue, AxTreeOptions};

const MAX_AX_NODES: usize = 16_384;

#[derive(Debug)]
pub struct BuiltAxTree {
    pub nodes: Vec<(NodeId, AxNode)>,
    pub truncated: bool,
}

// https://www.w3.org/TR/html-aam-1.0/#accessible-name-and-description-computation
pub fn build_ax_tree(
    parsed: &mut Parsed,
    root: NodeId,
    focused: Option<NodeId>,
    base_url: Option<&url::Url>,
    options: &AxTreeOptions,
) -> BuiltAxTree {
    let max_nodes = options.max_nodes.map_or(MAX_AX_NODES, |limit| {
        usize::try_from(limit).unwrap_or(usize::MAX)
    });
    let id_map = index_element_ids(&parsed.document.base, root.node);
    let label_map = index_for_labels(&parsed.document.base, root.node);
    let mut builder = AxBuilder {
        parsed,
        document: root.document,
        focused,
        base_url,
        include_ignored: options.include_ignored,
        include_text: options.include_text,
        max_nodes,
        id_map,
        label_map,
        nodes: Vec::new(),
        truncated: false,
    };
    let mut roots = Vec::new();
    builder.visit(root.node, None, Hidden::default(), &mut roots);
    BuiltAxTree {
        nodes: builder.nodes,
        truncated: builder.truncated,
    }
}

#[derive(Clone, Copy, Default)]
struct Hidden {
    suppressed: bool,
    visibility: bool,
}

enum Kind {
    Document,
    Text(String),
    Container { html: bool, local: String },
}

struct AxBuilder<'a> {
    parsed: &'a mut Parsed,
    document: u32,
    focused: Option<NodeId>,
    base_url: Option<&'a url::Url>,
    include_ignored: bool,
    include_text: bool,
    max_nodes: usize,
    id_map: HashMap<String, BlitzId>,
    label_map: HashMap<String, Vec<BlitzId>>,
    nodes: Vec<(NodeId, AxNode)>,
    truncated: bool,
}

impl AxBuilder<'_> {
    fn base(&self) -> &BaseDocument {
        &self.parsed.document.base
    }

    fn reserve(&mut self) -> bool {
        if self.nodes.len() >= self.max_nodes {
            self.truncated = true;
            return false;
        }
        true
    }

    fn kind(&self, node: BlitzId) -> Option<Kind> {
        let tree = self.base().get_node(node)?;
        match &tree.data {
            NodeData::Document(_) => Some(Kind::Document),
            NodeData::ShadowRoot { .. } => Some(Kind::Container {
                html: false,
                local: String::new(),
            }),
            NodeData::Text(text) => Some(Kind::Text(text.content.clone())),
            NodeData::Element(element) => Some(Kind::Container {
                html: element.name.ns == html_namespace(),
                local: element.name.local.to_string(),
            }),
            NodeData::Comment { .. }
            | NodeData::ProcessingInstruction { .. }
            | NodeData::CDataSection { .. }
            | NodeData::Doctype { .. }
            | NodeData::Fragment { .. }
            | NodeData::AnonymousBlock(_) => None,
        }
    }

    fn node_id(&self, node: BlitzId) -> NodeId {
        NodeId {
            document: self.document,
            node,
        }
    }

    // https://www.w3.org/TR/core-aam-1.2/#tree_exclusion
    fn visit(
        &mut self,
        node: BlitzId,
        parent_ax: Option<&str>,
        hidden: Hidden,
        out: &mut Vec<String>,
    ) {
        if is_pruned(self.base(), node) {
            return;
        }
        let Some(kind) = self.kind(node) else {
            return;
        };
        match kind {
            Kind::Document => {
                let title = self.parsed.title().to_string_lossy().into_owned();
                let name = (!title.is_empty()).then_some(title);
                if !self.reserve() {
                    return;
                }
                let ax_id = (self.nodes.len() + 1).to_string();
                self.nodes.push((
                    self.node_id(node),
                    AxNode {
                        node_id: ax_id.clone(),
                        ignored: hidden.suppressed,
                        role: "RootWebArea".to_owned(),
                        name,
                        description: None,
                        value: None,
                        properties: Vec::new(),
                        parent_id: parent_ax.map(str::to_owned),
                        child_ids: Vec::new(),
                        backend_dom_node_id: None,
                    },
                ));
                let index = self.nodes.len() - 1;
                let mut children = Vec::new();
                self.visit_children(node, Some(&ax_id), hidden, &mut children);
                self.nodes[index].1.child_ids = children;
                out.push(ax_id);
            }
            Kind::Text(content) => {
                let collapsed = collapse_ws(&content);
                if collapsed.is_empty() || !self.include_text {
                    return;
                }
                let ignored = hidden.suppressed || hidden.visibility;
                if ignored && !self.include_ignored {
                    return;
                }
                if !self.reserve() {
                    return;
                }
                let ax_id = (self.nodes.len() + 1).to_string();
                self.nodes.push((
                    self.node_id(node),
                    AxNode {
                        node_id: ax_id.clone(),
                        ignored,
                        role: "StaticText".to_owned(),
                        name: Some(collapsed),
                        description: None,
                        value: None,
                        properties: Vec::new(),
                        parent_id: parent_ax.map(str::to_owned),
                        child_ids: Vec::new(),
                        backend_dom_node_id: None,
                    },
                ));
                out.push(ax_id);
            }
            Kind::Container { html, local } => {
                self.visit_container(node, parent_ax, hidden, html, &local, out);
            }
        }
    }

    fn visit_container(
        &mut self,
        node: BlitzId,
        parent_ax: Option<&str>,
        hidden: Hidden,
        html: bool,
        local: &str,
        out: &mut Vec<String>,
    ) {
        let base = self.base();
        let display_none = is_display_none(base, node);
        let aria_hidden = is_aria_hidden(base, node);
        let hidden_attr = text::html_hidden(base, node);
        let visible = is_visible(base, node);
        let visibility_ignored = !visible && !has_visible_descendant(base, node);
        let suppressed = hidden.suppressed || display_none || aria_hidden || hidden_attr;
        let (role, level) = compute_role(base, node, html, local);
        let presentational = role == "none" || role == "presentation";
        let ignored = suppressed || visibility_ignored || presentational;
        let name = if ignored {
            None
        } else {
            self.compute_name(node, html, local, role)
        };
        let description = if ignored {
            None
        } else {
            self.compute_description(node)
        };
        let value = live_value_impl(self.parsed, node, html, local);
        let properties = self.compute_properties(node, html, local, role, level);
        let child_hidden = Hidden {
            suppressed,
            visibility: !visible,
        };
        if ignored && !self.include_ignored {
            self.visit_children(node, parent_ax, child_hidden, out);
            return;
        }
        if !self.reserve() {
            return;
        }
        let ax_id = (self.nodes.len() + 1).to_string();
        self.nodes.push((
            self.node_id(node),
            AxNode {
                node_id: ax_id.clone(),
                ignored,
                role: role.to_owned(),
                name,
                description,
                value,
                properties,
                parent_id: parent_ax.map(str::to_owned),
                child_ids: Vec::new(),
                backend_dom_node_id: None,
            },
        ));
        let index = self.nodes.len() - 1;
        let mut children = Vec::new();
        self.visit_children(node, Some(&ax_id), child_hidden, &mut children);
        self.nodes[index].1.child_ids = children;
        out.push(ax_id);
    }

    fn visit_children(
        &mut self,
        node: BlitzId,
        parent_ax: Option<&str>,
        hidden: Hidden,
        out: &mut Vec<String>,
    ) {
        let children = flat_children(self.base(), node);
        for child in children {
            self.visit(child, parent_ax, hidden, out);
        }
    }

    // https://www.w3.org/TR/accname-1.2/#mapping_additional_nd_te
    fn compute_name(&self, node: BlitzId, html: bool, local: &str, role: &str) -> Option<String> {
        let base = self.base();
        if let Some(ids) = attr(base, node, "aria-labelledby") {
            let mut visited = HashSet::new();
            let mut parts = Vec::new();
            for token in ids.split_ascii_whitespace() {
                if let Some(&target) = self.id_map.get(token)
                    && let Some(text) = self.referenced_name(target, &mut visited)
                    && !text.is_empty()
                {
                    parts.push(text);
                }
            }
            if !parts.is_empty() {
                return Some(parts.join(" "));
            }
        }
        if let Some(label) = attr(base, node, "aria-label") {
            let label = collapse_ws(label);
            if !label.is_empty() {
                return Some(label);
            }
        }
        if let Some(name) = self.native_name(node, html, local) {
            return Some(name);
        }
        if name_from_content(role) {
            let text = self.content_text(node, None, false);
            if !text.is_empty() {
                return Some(text);
            }
        }
        if let Some(title) = attr(base, node, "title") {
            let title = collapse_ws(title);
            if !title.is_empty() {
                return Some(title);
            }
        }
        if matches!(role, "textbox" | "searchbox")
            && let Some(placeholder) = attr(base, node, "placeholder")
        {
            let placeholder = collapse_ws(placeholder);
            if !placeholder.is_empty() {
                return Some(placeholder);
            }
        }
        None
    }

    // https://www.w3.org/TR/accname-1.2/#step-2b
    fn referenced_name(&self, target: BlitzId, visited: &mut HashSet<BlitzId>) -> Option<String> {
        if !visited.insert(target) {
            return None;
        }
        let base = self.base();
        if let Some(ids) = attr(base, target, "aria-labelledby") {
            let mut parts = Vec::new();
            for token in ids.split_ascii_whitespace() {
                if let Some(&next) = self.id_map.get(token)
                    && let Some(text) = self.referenced_name(next, visited)
                    && !text.is_empty()
                {
                    parts.push(text);
                }
            }
            if !parts.is_empty() {
                return Some(parts.join(" "));
            }
        }
        if let Some(label) = attr(base, target, "aria-label") {
            let label = collapse_ws(label);
            if !label.is_empty() {
                return Some(label);
            }
        }
        let (html, local) = element_kind(base, target);
        if let Some(name) = self.native_name(target, html, local.as_deref().unwrap_or("")) {
            return Some(name);
        }
        let text = self.content_text(target, None, true);
        if !text.is_empty() {
            return Some(text);
        }
        attr(base, target, "title")
            .map(collapse_ws)
            .filter(|title| !title.is_empty())
    }

    fn compute_description(&self, node: BlitzId) -> Option<String> {
        let base = self.base();
        if let Some(ids) = attr(base, node, "aria-describedby") {
            let mut visited = HashSet::new();
            let mut parts = Vec::new();
            for token in ids.split_ascii_whitespace() {
                if let Some(&target) = self.id_map.get(token)
                    && let Some(text) = self.referenced_name(target, &mut visited)
                    && !text.is_empty()
                {
                    parts.push(text);
                }
            }
            if !parts.is_empty() {
                return Some(parts.join(" "));
            }
        }
        attr(base, node, "aria-description")
            .map(collapse_ws)
            .filter(|description| !description.is_empty())
    }

    // https://www.w3.org/TR/html-aam-1.0/#accessible-name-and-description-computation
    fn native_name(&self, node: BlitzId, html: bool, local: &str) -> Option<String> {
        let base = self.base();
        if !html {
            return None;
        }
        if is_labelable(local) {
            let target = self.node_id(node);
            let mut parts = Vec::new();
            if let Some(id) = attr(base, node, "id")
                && let Some(labels) = self.label_map.get(id)
            {
                for &label in labels {
                    if forms::labeled_control(base, self.document, label) == Some(target) {
                        let text = self.content_text(label, Some(node), false);
                        if !text.is_empty() {
                            parts.push(text);
                        }
                    }
                }
            }
            if let Some(label) = enclosing_label_for(base, self.document, node)
                && let Some(text) = self.label_text(label, node)
            {
                parts.push(text);
            }
            if let Some(text) = self.fieldset_legend_name(node) {
                parts.push(text);
            }
            if !parts.is_empty() {
                return Some(parts.join(" "));
            }
        }
        match local {
            "figure" => first_child_text(self, base, node, "figcaption"),
            "table" => first_child_text(self, base, node, "caption"),
            "option" => {
                if let Some(label) = attr(base, node, "label")
                    && !collapse_ws(label).is_empty()
                {
                    return Some(collapse_ws(label));
                }
                let text = forms::option_text(base, node);
                (!text.is_empty()).then_some(text)
            }
            "img" | "area" => attr(base, node, "alt")
                .map(collapse_ws)
                .filter(|alt| !alt.is_empty()),
            "input" => {
                let kind = input::input_type(base, node).unwrap_or(InputType::Text);
                match kind {
                    InputType::Image => attr(base, node, "alt")
                        .map(collapse_ws)
                        .filter(|alt| !alt.is_empty()),
                    InputType::Submit => Some(input_label(base, node, "Submit")),
                    InputType::Reset => Some(input_label(base, node, "Reset")),
                    InputType::Button => attr(base, node, "value")
                        .map(collapse_ws)
                        .filter(|value| !value.is_empty()),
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
                }
            }
            _ => None,
        }
    }

    fn label_text(&self, label: BlitzId, skip: BlitzId) -> Option<String> {
        let text = self.content_text(label, Some(skip), false);
        (!text.is_empty()).then_some(text)
    }

    fn fieldset_legend_name(&self, node: BlitzId) -> Option<String> {
        let base = self.base();
        let mut cursor = base.get_node(node).and_then(blitz_dom::Node::flat_parent);
        while let Some(current) = cursor {
            if is_html_element(base, current, "fieldset") {
                let legend = base
                    .get_node(current)?
                    .children
                    .iter()
                    .copied()
                    .find(|&child| is_html_element(base, child, "legend"))?;
                if contains_node(base, legend, node) {
                    return None;
                }
                return self.label_text(legend, node);
            }
            cursor = base
                .get_node(current)
                .and_then(blitz_dom::Node::flat_parent);
        }
        None
    }

    fn content_text(&self, root: BlitzId, skip: Option<BlitzId>, include_hidden: bool) -> String {
        let base = self.base();
        let mut out = String::new();
        let mut stack = vec![(root, true)];
        while let Some((current, is_root)) = stack.pop() {
            if Some(current) == skip && !is_root {
                continue;
            }
            let Some(tree) = base.get_node(current) else {
                continue;
            };
            match &tree.data {
                NodeData::Text(text) => {
                    if is_root {
                        continue;
                    }
                    out.push_str(&text.content);
                    out.push(' ');
                }
                NodeData::Element(element) => {
                    if !is_root && is_pruned(base, current) {
                        continue;
                    }
                    if !include_hidden
                        && !is_root
                        && (is_aria_hidden(base, current)
                            || text::html_hidden(base, current)
                            || is_display_none(base, current))
                    {
                        continue;
                    }
                    if !include_hidden
                        && !is_root
                        && !is_visible(base, current)
                        && !has_visible_descendant(base, current)
                    {
                        continue;
                    }
                    let html = element.name.ns == html_namespace();
                    let local = element.name.local.as_str();
                    if html {
                        match local {
                            "input" => {
                                let value = input::current_value(self.parsed, current);
                                if input::input_type(base, current) == Some(InputType::Password) {
                                    out.push_str(&"\u{2022}".repeat(value.chars().count()));
                                } else {
                                    out.push_str(&value);
                                }
                                out.push(' ');
                                continue;
                            }
                            "textarea" => {
                                out.push_str(&forms::textarea_api_value(base, current));
                                out.push(' ');
                                continue;
                            }
                            "select" => {
                                out.push_str(&selected_option_text(base, self.document, current));
                                out.push(' ');
                                continue;
                            }
                            "img" | "area" => {
                                if let Some(alt) = attr(base, current, "alt") {
                                    out.push_str(alt);
                                    out.push(' ');
                                }
                                continue;
                            }
                            _ => {}
                        }
                    }
                    for child in tree.flat_children().iter().rev() {
                        stack.push((*child, false));
                    }
                }
                NodeData::ShadowRoot { .. } | NodeData::Fragment { .. } => {
                    for child in tree.flat_children().iter().rev() {
                        stack.push((*child, false));
                    }
                }
                _ => {}
            }
        }
        collapse_ws(&out)
    }

    // https://www.w3.org/TR/core-aam-1.2/#state_prop_def
    fn compute_properties(
        &self,
        node: BlitzId,
        html: bool,
        local: &str,
        role: &str,
        level: Option<i64>,
    ) -> Vec<AxProperty> {
        let base = self.base();
        let mut props = Vec::new();
        if role == "heading"
            && let Some(level) = level
        {
            push_int(&mut props, "level", level);
        }
        if self.focused == Some(self.node_id(node)) {
            push_bool(&mut props, "focused", true);
        }
        push_control_properties(base, node, html, local, role, &mut props);
        self.push_widget_properties(base, node, html, local, &mut props);
        props
    }

    fn push_widget_properties(
        &self,
        base: &BaseDocument,
        node: BlitzId,
        html: bool,
        local: &str,
        props: &mut Vec<AxProperty>,
    ) {
        if let Some(autocomplete) = attr(base, node, "aria-autocomplete")
            .map(str::to_owned)
            .or_else(|| attr(base, node, "autocomplete").map(collapse_ws))
            && !autocomplete.is_empty()
        {
            push_string(props, "autocomplete", autocomplete);
        }
        if let Some(popup) = attr(base, node, "aria-haspopup")
            .map(collapse_ws)
            .filter(|popup| !popup.is_empty())
        {
            push_string(props, "haspopup", popup);
        }
        if html
            && local == "select"
            && (attr(base, node, "multiple").is_some()
                || aria_true(base, node, "aria-multiselectable"))
        {
            push_bool(props, "multiselectable", true);
        }
        if let Some(orientation) = attr(base, node, "aria-orientation")
            .map(collapse_ws)
            .filter(|orientation| !orientation.is_empty())
        {
            push_string(props, "orientation", orientation);
        }
        if aria_true(base, node, "aria-modal") {
            push_bool(props, "modal", true);
        }
        if let Some(live) = attr(base, node, "aria-live")
            .map(collapse_ws)
            .filter(|live| !live.is_empty())
        {
            push_string(props, "live", live);
        }
        if let Some(invalid) = attr(base, node, "aria-invalid")
            .map(collapse_ws)
            .filter(|invalid| !invalid.eq_ignore_ascii_case("false") && !invalid.is_empty())
        {
            push_bool(props, "invalid", !invalid.is_empty());
        }
        if html
            && matches!(local, "a" | "area")
            && let Some(href) = attr(base, node, "href")
        {
            let url = self
                .base_url
                .and_then(|base_url| base_url.join(href).ok())
                .map_or_else(|| href.to_owned(), |url| url.to_string());
            push_string(props, "url", url);
        }
    }
}

fn push_control_properties(
    base: &BaseDocument,
    node: BlitzId,
    html: bool,
    local: &str,
    role: &str,
    props: &mut Vec<AxProperty>,
) {
    if node_disabled(base, node) {
        push_bool(props, "disabled", true);
    }
    if attr(base, node, "required").is_some() || aria_true(base, node, "aria-required") {
        push_bool(props, "required", true);
    }
    if attr(base, node, "readonly").is_some() || aria_true(base, node, "aria-readonly") {
        push_bool(props, "readonly", true);
    }
    if let Some(checked) = checked_state(base, node, html, local) {
        push_string(props, "checked", checked);
    }
    if let Some(selected) = selected_state(base, node) {
        push_bool(props, "selected", selected);
    }
    if let Some(pressed) = aria_tristate(base, node, "aria-pressed") {
        push_string(props, "pressed", pressed);
    }
    if let Some(expanded) = expanded_state(base, node, local) {
        push_bool(props, "expanded", expanded);
    }
    if let Some(value) = attr(base, node, "aria-valuemin").or_else(|| attr(base, node, "min"))
        && let Some(value) = parse_f64(value)
    {
        push_float(props, "valuemin", value);
    }
    if let Some(value) = attr(base, node, "aria-valuemax").or_else(|| attr(base, node, "max"))
        && let Some(value) = parse_f64(value)
    {
        push_float(props, "valuemax", value);
    }
    if is_editing_host(base, node) {
        push_bool(props, "editable", true);
    }
    if local == "textarea" || (is_editing_host(base, node) && role == "textbox") {
        push_bool(props, "multiline", true);
    }
    if is_focusable(base, node) {
        push_bool(props, "focusable", true);
    }
}

pub fn live_value(parsed: &mut Parsed, node: BlitzId) -> Option<String> {
    let (html, local) = element_kind(&parsed.document.base, node);
    live_value_impl(parsed, node, html, local.as_deref().unwrap_or(""))
}

// https://www.w3.org/TR/wai-aria-1.2/#aria-valuetext
fn live_value_impl(parsed: &mut Parsed, node: BlitzId, html: bool, local: &str) -> Option<String> {
    if let Some(value) = attr(&parsed.document.base, node, "aria-valuetext")
        .or_else(|| attr(&parsed.document.base, node, "aria-valuenow"))
    {
        return Some(value.to_owned());
    }
    if !html {
        return None;
    }
    if local == "select" {
        return Some(forms::select_value(parsed, node));
    }
    let base = &parsed.document.base;
    match local {
        "input" => {
            let kind = input::input_type(base, node).unwrap_or(InputType::Text);
            match kind {
                InputType::Password => {
                    let value = input::current_value(parsed, node);
                    Some("\u{2022}".repeat(value.chars().count()))
                }
                InputType::Hidden
                | InputType::Checkbox
                | InputType::Radio
                | InputType::File
                | InputType::Submit
                | InputType::Image
                | InputType::Reset
                | InputType::Button => None,
                InputType::Text
                | InputType::Search
                | InputType::Tel
                | InputType::Url
                | InputType::Email
                | InputType::Date
                | InputType::Month
                | InputType::Week
                | InputType::Time
                | InputType::DatetimeLocal
                | InputType::Number
                | InputType::Range
                | InputType::Color => Some(input::current_value(parsed, node)),
            }
        }
        "textarea" => Some(forms::textarea_api_value(base, node)),
        "option" => {
            let value = forms::option_value(base, node);
            (!value.is_empty()).then_some(value)
        }
        "progress" | "meter" => attr(base, node, "value").map(str::to_owned),
        _ => {
            if is_editing_host(base, node) {
                let text = crate::dom::text::rendered_text(
                    base,
                    NodeId {
                        document: parsed.id,
                        node,
                    },
                );
                let text = collapse_ws(&text);
                return (!text.is_empty()).then_some(text);
            }
            None
        }
    }
}

pub fn is_editing_host(base: &BaseDocument, node: BlitzId) -> bool {
    let mut cursor = Some(node);
    while let Some(current) = cursor {
        if let Some(raw) = attr(base, current, "contenteditable") {
            let raw = raw.trim();
            if raw.eq_ignore_ascii_case("false") {
                return false;
            }
            return raw.is_empty()
                || raw.eq_ignore_ascii_case("true")
                || raw.eq_ignore_ascii_case("plaintext-only");
        }
        cursor = base
            .get_node(current)
            .and_then(blitz_dom::Node::flat_parent);
    }
    false
}

pub fn node_disabled(base: &BaseDocument, node: BlitzId) -> bool {
    if aria_true(base, node, "aria-disabled") {
        return true;
    }
    let Some(element) = base
        .get_node(node)
        .and_then(|tree| tree.data.downcast_element())
    else {
        return false;
    };
    if element.name.ns != html_namespace()
        || !matches!(
            element.name.local.as_str(),
            "button" | "input" | "select" | "textarea" | "option" | "optgroup" | "fieldset"
        )
    {
        return false;
    }
    forms::is_disabled(base, node)
}

fn is_pruned(base: &BaseDocument, node: BlitzId) -> bool {
    let Some(element) = base
        .get_node(node)
        .and_then(|tree| tree.data.downcast_element())
    else {
        return false;
    };
    if element.name.ns == html_namespace() {
        matches!(
            element.name.local.as_str(),
            "head"
                | "meta"
                | "link"
                | "base"
                | "title"
                | "script"
                | "style"
                | "template"
                | "noscript"
        )
    } else {
        matches!(
            element.name.local.as_str(),
            "defs"
                | "desc"
                | "metadata"
                | "title"
                | "mask"
                | "clipPath"
                | "pattern"
                | "symbol"
                | "use"
                | "script"
                | "style"
        )
    }
}

fn is_display_none(base: &BaseDocument, node: BlitzId) -> bool {
    base.get_node(node).is_some_and(|tree| {
        tree.primary_styles()
            .is_some_and(|styles| styles.clone_display().is_none())
    })
}

fn is_visible(base: &BaseDocument, node: BlitzId) -> bool {
    base.get_node(node)
        .and_then(|tree| tree.primary_styles())
        .is_none_or(|styles| {
            matches!(
                styles.get_inherited_box().visibility,
                StyloVisibility::Visible
            )
        })
}

fn has_visible_descendant(base: &BaseDocument, node: BlitzId) -> bool {
    for child in flat_children(base, node) {
        if base
            .get_node(child)
            .is_some_and(|tree| tree.data.downcast_element().is_some())
        {
            if is_visible(base, child) {
                return true;
            }
            if has_visible_descendant(base, child) {
                return true;
            }
        }
    }
    false
}

fn is_aria_hidden(base: &BaseDocument, node: BlitzId) -> bool {
    aria_true(base, node, "aria-hidden")
}

fn aria_true(base: &BaseDocument, node: BlitzId, name: &str) -> bool {
    attr(base, node, name).is_some_and(|value| value.trim().eq_ignore_ascii_case("true"))
}

fn aria_tristate(base: &BaseDocument, node: BlitzId, name: &str) -> Option<String> {
    let raw = attr(base, node, name)?.trim();
    if raw.eq_ignore_ascii_case("true") {
        Some("true".to_owned())
    } else if raw.eq_ignore_ascii_case("false") {
        Some("false".to_owned())
    } else if raw.eq_ignore_ascii_case("mixed") {
        Some("mixed".to_owned())
    } else {
        None
    }
}

fn flat_children(base: &BaseDocument, node: BlitzId) -> Vec<BlitzId> {
    base.get_node(node)
        .map_or_else(Vec::new, |tree| tree.flat_children().to_vec())
}

// https://www.w3.org/TR/html-aam-1.0/#html-element-role-mappings
fn compute_role(
    base: &BaseDocument,
    node: BlitzId,
    html: bool,
    local: &str,
) -> (&'static str, Option<i64>) {
    let aria_level = attr(base, node, "aria-level")
        .and_then(|raw| raw.trim().parse::<i64>().ok())
        .filter(|level| *level >= 1);
    if let Some(raw) = attr(base, node, "role") {
        for token in raw.split_ascii_whitespace() {
            if let Some(role) = concrete_role(token) {
                if role == "none" || role == "presentation" {
                    if presentational_conflict(base, node) {
                        return native_role(base, node, html, local, aria_level);
                    }
                    return (role, None);
                }
                if role == "heading" {
                    return (role, Some(aria_level.unwrap_or(2)));
                }
                return (role, None);
            }
        }
    }
    let (role, level) = native_role(base, node, html, local, aria_level);
    if matches!(role, "none" | "presentation") && presentational_conflict(base, node) {
        let fallback = if matches!(local, "img" | "area") {
            "image"
        } else {
            "generic"
        };
        return (fallback, None);
    }
    if role == "generic" && is_editing_host(base, node) {
        return ("textbox", None);
    }
    (role, level)
}

fn native_role(
    base: &BaseDocument,
    node: BlitzId,
    html: bool,
    local: &str,
    aria_level: Option<i64>,
) -> (&'static str, Option<i64>) {
    if !html {
        return if local == "svg" {
            ("graphics-document", None)
        } else {
            ("generic", None)
        };
    }
    native_html_role(base, node, local, aria_level)
}

fn native_html_role(
    base: &BaseDocument,
    node: BlitzId,
    local: &str,
    aria_level: Option<i64>,
) -> (&'static str, Option<i64>) {
    let heading = |level: i64| ("heading", Some(aria_level.unwrap_or(level)));
    match local {
        "a" | "area" => {
            if attr(base, node, "href").is_some() {
                ("link", None)
            } else {
                ("generic", None)
            }
        }
        "button" => ("button", None),
        "summary" => {
            if first_summary_child(base, node) {
                ("button", None)
            } else {
                ("generic", None)
            }
        }
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => heading(i64::from(local.as_bytes()[1] - b'0')),
        "img" => {
            if attr(base, node, "alt").is_some_and(str::is_empty) {
                ("none", None)
            } else {
                ("image", None)
            }
        }
        "input" => (input_role(base, node), None),
        "textarea" => ("textbox", None),
        "select" => {
            let multiple = attr(base, node, "multiple").is_some()
                || attr(base, node, "size")
                    .and_then(|value| value.parse::<u32>().ok())
                    .is_some_and(|size| size > 1);
            (if multiple { "listbox" } else { "combobox" }, None)
        }
        "option" => ("option", None),
        "nav" => ("navigation", None),
        "main" => ("main", None),
        "header" => {
            if inside_sectioning(base, node) {
                ("generic", None)
            } else {
                ("banner", None)
            }
        }
        "footer" => {
            if inside_sectioning(base, node) {
                ("generic", None)
            } else {
                ("contentinfo", None)
            }
        }
        "aside" => ("complementary", None),
        "form" => {
            if named(base, node) {
                ("form", None)
            } else {
                ("generic", None)
            }
        }
        "article" => ("article", None),
        "section" => {
            if named(base, node) {
                ("region", None)
            } else {
                ("generic", None)
            }
        }
        "ul" | "ol" | "menu" | "dl" => ("list", None),
        "li" => {
            if inside_list(base, node) {
                ("listitem", None)
            } else {
                ("generic", None)
            }
        }
        "table" => ("table", None),
        "tr" => ("row", None),
        "th" => ("columnheader", None),
        "td" => ("cell", None),
        "thead" | "tbody" | "tfoot" => ("rowgroup", None),
        "caption" | "figcaption" => ("caption", None),
        "figure" => ("figure", None),
        "fieldset" | "details" => ("group", None),
        "dialog" => ("dialog", None),
        "progress" => ("progressbar", None),
        "meter" => ("meter", None),
        "output" => ("status", None),
        "search" => ("search", None),
        "blockquote" => ("blockquote", None),
        "dt" => ("term", None),
        "dd" => ("definition", None),
        "iframe" => ("Iframe", None),
        "hr" => ("separator", None),
        "p" => ("paragraph", None),
        _ => ("generic", None),
    }
}

fn input_role(base: &BaseDocument, node: BlitzId) -> &'static str {
    match input::input_type(base, node).unwrap_or(InputType::Text) {
        InputType::Hidden => "none",
        InputType::Checkbox => "checkbox",
        InputType::Radio => "radio",
        InputType::Button
        | InputType::Submit
        | InputType::Reset
        | InputType::Image
        | InputType::File
        | InputType::Color => "button",
        InputType::Range => "slider",
        InputType::Number => "spinbutton",
        InputType::Search => "searchbox",
        InputType::Text
        | InputType::Tel
        | InputType::Url
        | InputType::Email
        | InputType::Password
        | InputType::Date
        | InputType::Month
        | InputType::Week
        | InputType::Time
        | InputType::DatetimeLocal => "textbox",
    }
}

// https://www.w3.org/TR/wai-aria-1.2/#role_definitions
fn concrete_role(token: &str) -> Option<&'static str> {
    let role = token.to_ascii_lowercase();
    Some(match role.as_str() {
        "alert" => "alert",
        "alertdialog" => "alertdialog",
        "application" => "application",
        "article" => "article",
        "banner" => "banner",
        "blockquote" => "blockquote",
        "button" => "button",
        "caption" => "caption",
        "cell" => "cell",
        "checkbox" => "checkbox",
        "code" => "code",
        "columnheader" => "columnheader",
        "combobox" => "combobox",
        "complementary" => "complementary",
        "contentinfo" => "contentinfo",
        "definition" => "definition",
        "deletion" => "deletion",
        "dialog" => "dialog",
        "directory" => "directory",
        "document" => "document",
        "emphasis" => "emphasis",
        "feed" => "feed",
        "figure" => "figure",
        "form" => "form",
        "generic" => "generic",
        "grid" => "grid",
        "gridcell" => "gridcell",
        "group" => "group",
        "heading" => "heading",
        "img" | "image" => "image",
        "insertion" => "insertion",
        "link" => "link",
        "list" => "list",
        "listbox" => "listbox",
        "listitem" => "listitem",
        "log" => "log",
        "main" => "main",
        "marquee" => "marquee",
        "math" => "math",
        "menu" => "menu",
        "menubar" => "menubar",
        "menuitem" => "menuitem",
        "menuitemcheckbox" => "menuitemcheckbox",
        "menuitemradio" => "menuitemradio",
        "meter" => "meter",
        "navigation" => "navigation",
        "none" => "none",
        "note" => "note",
        "option" => "option",
        "paragraph" => "paragraph",
        "presentation" => "presentation",
        "progressbar" => "progressbar",
        "radio" => "radio",
        "radiogroup" => "radiogroup",
        "region" => "region",
        "row" => "row",
        "rowgroup" => "rowgroup",
        "rowheader" => "rowheader",
        "scrollbar" => "scrollbar",
        "search" => "search",
        "searchbox" => "searchbox",
        "separator" => "separator",
        "slider" => "slider",
        "spinbutton" => "spinbutton",
        "status" => "status",
        "strong" => "strong",
        "subscript" => "subscript",
        "superscript" => "superscript",
        "switch" => "switch",
        "tab" => "tab",
        "table" => "table",
        "tablist" => "tablist",
        "tabpanel" => "tabpanel",
        "term" => "term",
        "textbox" => "textbox",
        "time" => "time",
        "timer" => "timer",
        "toolbar" => "toolbar",
        "tooltip" => "tooltip",
        "tree" => "tree",
        "treegrid" => "treegrid",
        "treeitem" => "treeitem",
        "graphics-document" => "graphics-document",
        "graphics-object" => "graphics-object",
        "graphics-symbol" => "graphics-symbol",
        _ => return None,
    })
}

// https://www.w3.org/TR/wai-aria-1.2/#presentation
fn presentational_conflict(base: &BaseDocument, node: BlitzId) -> bool {
    is_focusable(base, node) || has_global_aria(base, node)
}

fn is_focusable(base: &BaseDocument, node: BlitzId) -> bool {
    base.get_node(node)
        .is_some_and(blitz_dom::Node::is_focussable)
        || is_editing_host(base, node)
}

// https://www.w3.org/TR/wai-aria-1.2/#global_states
fn has_global_aria(base: &BaseDocument, node: BlitzId) -> bool {
    const GLOBAL: &[&str] = &[
        "aria-atomic",
        "aria-busy",
        "aria-controls",
        "aria-current",
        "aria-describedby",
        "aria-description",
        "aria-details",
        "aria-disabled",
        "aria-dropeffect",
        "aria-errormessage",
        "aria-flowto",
        "aria-grabbed",
        "aria-haspopup",
        "aria-hidden",
        "aria-invalid",
        "aria-keyshortcuts",
        "aria-label",
        "aria-labelledby",
        "aria-live",
        "aria-owns",
        "aria-relevant",
        "aria-roledescription",
    ];
    GLOBAL.iter().any(|name| attr(base, node, name).is_some())
}

fn named(base: &BaseDocument, node: BlitzId) -> bool {
    attr(base, node, "aria-label").is_some_and(|value| !collapse_ws(value).is_empty())
        || attr(base, node, "aria-labelledby").is_some_and(|value| !value.trim().is_empty())
        || attr(base, node, "title").is_some_and(|value| !collapse_ws(value).is_empty())
}

// https://html.spec.whatwg.org/multipage/sections.html#sectioning-content
fn inside_sectioning(base: &BaseDocument, node: BlitzId) -> bool {
    let mut cursor = base.get_node(node).and_then(blitz_dom::Node::flat_parent);
    while let Some(current) = cursor {
        if is_html_element_any(
            base,
            current,
            &["article", "aside", "main", "nav", "section"],
        ) {
            return true;
        }
        cursor = base
            .get_node(current)
            .and_then(blitz_dom::Node::flat_parent);
    }
    false
}

// https://html.spec.whatwg.org/multipage/grouping-content.html#the-li-element
fn inside_list(base: &BaseDocument, node: BlitzId) -> bool {
    let mut cursor = base.get_node(node).and_then(blitz_dom::Node::flat_parent);
    while let Some(current) = cursor {
        if is_html_element_any(base, current, &["ul", "ol", "menu"]) {
            return true;
        }
        cursor = base
            .get_node(current)
            .and_then(blitz_dom::Node::flat_parent);
    }
    false
}

// https://html.spec.whatwg.org/multipage/interactive-elements.html#the-details-element
fn first_summary_child(base: &BaseDocument, node: BlitzId) -> bool {
    let Some(parent) = base.get_node(node).and_then(blitz_dom::Node::flat_parent) else {
        return false;
    };
    if !is_html_element(base, parent, "details") {
        return false;
    }
    base.get_node(parent).and_then(|tree| {
        tree.children
            .iter()
            .copied()
            .find(|&child| is_html_element(base, child, "summary"))
    }) == Some(node)
}

fn checked_state(base: &BaseDocument, node: BlitzId, html: bool, local: &str) -> Option<String> {
    if let Some(state) = aria_tristate(base, node, "aria-checked") {
        return Some(state);
    }
    if html && local == "input" {
        let kind = input::input_type(base, node).unwrap_or(InputType::Text);
        if matches!(kind, InputType::Checkbox | InputType::Radio) {
            let element = base
                .get_node(node)
                .and_then(|tree| tree.data.downcast_element())?;
            if element.form_state.indeterminate() {
                return Some("mixed".to_owned());
            }
            return Some(
                if element.checkedness() {
                    "true"
                } else {
                    "false"
                }
                .to_owned(),
            );
        }
    }
    None
}

fn selected_state(base: &BaseDocument, node: BlitzId) -> Option<bool> {
    if let Some(raw) = attr(base, node, "aria-selected") {
        if raw.trim().eq_ignore_ascii_case("true") {
            return Some(true);
        }
        if raw.trim().eq_ignore_ascii_case("false") {
            return Some(false);
        }
    }
    if is_html_element(base, node, "option") {
        let element = base
            .get_node(node)
            .and_then(|tree| tree.data.downcast_element())?;
        return Some(element.selectedness());
    }
    None
}

fn expanded_state(base: &BaseDocument, node: BlitzId, local: &str) -> Option<bool> {
    if let Some(value) = attr(base, node, "aria-expanded") {
        if value.trim().eq_ignore_ascii_case("true") {
            return Some(true);
        }
        if value.trim().eq_ignore_ascii_case("false") {
            return Some(false);
        }
    }
    if local == "details" {
        return Some(attr(base, node, "open").is_some());
    }
    if local == "summary"
        && let Some(parent) = base.get_node(node).and_then(blitz_dom::Node::flat_parent)
        && is_html_element(base, parent, "details")
    {
        return Some(attr(base, parent, "open").is_some());
    }
    None
}

fn parse_f64(value: &str) -> Option<f64> {
    value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

fn push_bool(props: &mut Vec<AxProperty>, name: &str, value: bool) {
    props.push(AxProperty {
        name: name.to_owned(),
        value: AxPropertyValue::Bool(value),
    });
}

fn push_int(props: &mut Vec<AxProperty>, name: &str, value: i64) {
    props.push(AxProperty {
        name: name.to_owned(),
        value: AxPropertyValue::Int(value),
    });
}

fn push_float(props: &mut Vec<AxProperty>, name: &str, value: f64) {
    props.push(AxProperty {
        name: name.to_owned(),
        value: AxPropertyValue::Float(value),
    });
}

fn push_string(props: &mut Vec<AxProperty>, name: &str, value: String) {
    props.push(AxProperty {
        name: name.to_owned(),
        value: AxPropertyValue::String(value),
    });
}

fn input_label(base: &BaseDocument, node: BlitzId, default: &str) -> String {
    attr(base, node, "value").map_or_else(|| default.to_owned(), collapse_ws)
}

fn first_child_text(
    builder: &AxBuilder<'_>,
    base: &BaseDocument,
    node: BlitzId,
    local: &str,
) -> Option<String> {
    let child = base
        .get_node(node)?
        .children
        .iter()
        .copied()
        .find(|&child| is_html_element(base, child, local))?;
    let text = builder.content_text(child, None, false);
    (!text.is_empty()).then_some(text)
}

fn selected_option_text(base: &BaseDocument, document: u32, select: BlitzId) -> String {
    forms::select_options(base, document, select)
        .into_iter()
        .find(|option| {
            base.get_node(option.node)
                .and_then(|tree| tree.data.downcast_element())
                .is_some_and(blitz_dom::ElementData::selectedness)
        })
        .map_or_else(String::new, |option| forms::option_text(base, option.node))
}

fn element_kind(base: &BaseDocument, node: BlitzId) -> (bool, Option<String>) {
    base.get_node(node)
        .and_then(|tree| tree.data.downcast_element())
        .map_or((false, None), |element| {
            (
                element.name.ns == html_namespace(),
                Some(element.name.local.to_string()),
            )
        })
}

fn is_html_element(base: &BaseDocument, node: BlitzId, local: &str) -> bool {
    base.get_node(node)
        .and_then(|tree| tree.data.downcast_element())
        .is_some_and(|element| {
            element.name.ns == html_namespace() && element.name.local.as_str() == local
        })
}

fn is_html_element_any(base: &BaseDocument, node: BlitzId, locals: &[&str]) -> bool {
    base.get_node(node)
        .and_then(|tree| tree.data.downcast_element())
        .is_some_and(|element| {
            element.name.ns == html_namespace() && locals.contains(&element.name.local.as_str())
        })
}

fn contains_node(base: &BaseDocument, root: BlitzId, node: BlitzId) -> bool {
    let mut stack = vec![root];
    while let Some(current) = stack.pop() {
        if current == node {
            return true;
        }
        if let Some(tree) = base.get_node(current) {
            stack.extend(tree.children.iter().copied());
        }
    }
    false
}

fn enclosing_label_for(base: &BaseDocument, document: u32, node: BlitzId) -> Option<BlitzId> {
    let mut cursor = base.get_node(node).and_then(blitz_dom::Node::flat_parent);
    while let Some(current) = cursor {
        if is_html_element(base, current, "label")
            && (attr(base, current, "for").is_none()
                || forms::labeled_control(base, document, current)
                    == Some(NodeId { document, node }))
        {
            return Some(current);
        }
        cursor = base
            .get_node(current)
            .and_then(blitz_dom::Node::flat_parent);
    }
    None
}

fn is_labelable(local: &str) -> bool {
    matches!(
        local,
        "button" | "input" | "meter" | "output" | "progress" | "select" | "textarea"
    )
}

fn name_from_content(role: &str) -> bool {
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
    )
}

fn index_element_ids(base: &BaseDocument, root: BlitzId) -> HashMap<String, BlitzId> {
    let mut map = HashMap::new();
    let mut stack = vec![root];
    while let Some(current) = stack.pop() {
        if is_pruned(base, current) {
            continue;
        }
        if let Some(id) = attr(base, current, "id")
            && !id.is_empty()
        {
            map.entry(id.to_owned()).or_insert(current);
        }
        if let Some(tree) = base.get_node(current) {
            stack.extend(tree.flat_children().iter().rev().copied());
        }
    }
    map
}

fn index_for_labels(base: &BaseDocument, root: BlitzId) -> HashMap<String, Vec<BlitzId>> {
    let mut map: HashMap<String, Vec<BlitzId>> = HashMap::new();
    let mut stack = vec![root];
    while let Some(current) = stack.pop() {
        if is_pruned(base, current) {
            continue;
        }
        if is_html_element(base, current, "label")
            && let Some(target) = attr(base, current, "for")
            && !target.is_empty()
        {
            map.entry(target.to_owned()).or_default().push(current);
        }
        if let Some(tree) = base.get_node(current) {
            stack.extend(tree.flat_children().iter().rev().copied());
        }
    }
    map
}

fn collapse_ws(input: &str) -> String {
    let mut out = String::new();
    let mut pending_space = false;
    for character in input.chars() {
        if matches!(character, ' ' | '\t' | '\n' | '\r' | '\u{c}') {
            pending_space = !out.is_empty();
        } else {
            if pending_space {
                out.push(' ');
                pending_space = false;
            }
            out.push(character);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{AxTreeOptions, BuiltAxTree, NodeId, build_ax_tree, collapse_ws};
    use crate::Parsed;
    use crate::protocol::{AxNode, AxPropertyValue};

    fn document(html: &str) -> Parsed {
        let mut parsed = crate::parse_html(html, blitz_dom::DocumentConfig::default());
        parsed.document.base.resolve(0.0);
        parsed
    }

    fn tree(parsed: &mut Parsed, options: &AxTreeOptions) -> BuiltAxTree {
        let root = NodeId {
            document: parsed.id,
            node: parsed.document.base.root_node().id,
        };
        build_ax_tree(parsed, root, None, None, options)
    }

    fn ax_nodes(parsed: &mut Parsed) -> Vec<AxNode> {
        tree(parsed, &AxTreeOptions::default())
            .nodes
            .into_iter()
            .map(|(_, node)| node)
            .collect()
    }

    fn find_role<'a>(nodes: &'a [AxNode], role: &str) -> Vec<&'a AxNode> {
        nodes.iter().filter(|node| node.role == role).collect()
    }

    fn prop<'a>(node: &'a AxNode, name: &str) -> Option<&'a AxPropertyValue> {
        node.properties
            .iter()
            .find(|property| property.name == name)
            .map(|property| &property.value)
    }

    fn element(parsed: &Parsed, local: &str) -> super::BlitzId {
        let mut stack = vec![parsed.document.base.root_node().id];
        while let Some(current) = stack.pop() {
            let Some(tree) = parsed.document.base.get_node(current) else {
                continue;
            };
            if let Some(element) = tree.data.downcast_element()
                && element.name.local.as_str() == local
            {
                return current;
            }
            stack.extend(tree.children.iter().copied());
        }
        panic!("missing element {local}");
    }

    #[test]
    fn live_form_control_state_is_read_from_the_slots() {
        let mut parsed = document(
            "<input value='hello'><input type='password' value='secret'><textarea>hi there</textarea>\
             <select><option>a</option><option selected>b</option></select>\
             <input type='checkbox' checked>",
        );
        let nodes = ax_nodes(&mut parsed);
        let textboxes = find_role(&nodes, "textbox");
        let values: Vec<Option<&str>> =
            textboxes.iter().map(|node| node.value.as_deref()).collect();
        assert!(values.contains(&Some("hello")), "{values:?}");
        assert!(values.contains(&Some("\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}")));
        let combobox = find_role(&nodes, "combobox");
        assert_eq!(combobox[0].value.as_deref(), Some("b"));
        let options = find_role(&nodes, "option");
        let selected: Vec<bool> = options
            .iter()
            .map(|node| prop(node, "selected") == Some(&AxPropertyValue::Bool(true)))
            .collect();
        assert_eq!(selected, vec![false, true]);
        let checkbox = find_role(&nodes, "checkbox");
        assert_eq!(
            prop(checkbox[0], "checked"),
            Some(&AxPropertyValue::String("true".to_owned()))
        );
    }

    #[test]
    fn indeterminate_checkbox_reports_mixed() {
        let mut parsed = document("<input type='checkbox' checked>");
        let checkbox = element(&parsed, "input");
        parsed
            .document
            .base
            .mutate()
            .set_indeterminate(checkbox, true);
        let nodes = ax_nodes(&mut parsed);
        let checkbox = find_role(&nodes, "checkbox");
        assert_eq!(
            prop(checkbox[0], "checked"),
            Some(&AxPropertyValue::String("mixed".to_owned()))
        );
    }

    #[test]
    fn disabled_fieldset_exempts_its_first_legend() {
        let mut parsed = document(
            "<fieldset disabled><legend><input id='in-legend'></legend>\
             <input id='control'><div disabled></div></fieldset>",
        );
        let nodes = ax_nodes(&mut parsed);
        let textboxes = find_role(&nodes, "textbox");
        assert_eq!(textboxes.len(), 2);
        let disabled: Vec<bool> = textboxes
            .iter()
            .map(|node| prop(node, "disabled") == Some(&AxPropertyValue::Bool(true)))
            .collect();
        assert_eq!(disabled, vec![false, true]);
        let generic = find_role(&nodes, "generic");
        assert!(
            generic
                .iter()
                .all(|node| prop(node, "disabled") != Some(&AxPropertyValue::Bool(true))),
            "a plain div is never disabled"
        );
    }

    #[test]
    fn header_and_footer_are_landmarks_only_outside_sectioning_content() {
        let mut parsed = document(
            "<header>top</header><article><header>inner</header></article>\
             <footer>bottom</footer><section><footer>inner</footer></section>",
        );
        let nodes = ax_nodes(&mut parsed);
        assert_eq!(find_role(&nodes, "banner").len(), 1);
        assert_eq!(find_role(&nodes, "contentinfo").len(), 1);
    }

    #[test]
    fn section_and_form_need_a_name_to_be_landmarks() {
        let mut parsed = document(
            "<section></section><section aria-label='named'></section>\
             <form></form><form title='form name'></form>",
        );
        let nodes = ax_nodes(&mut parsed);
        assert_eq!(find_role(&nodes, "region").len(), 1);
        assert_eq!(find_role(&nodes, "form").len(), 1);
    }

    #[test]
    fn title_precedes_placeholder_and_placeholder_needs_a_textbox() {
        let mut parsed = document(
            "<input title='tip' placeholder='hint'>\
             <input placeholder='second'>\
             <div placeholder='never'></div>",
        );
        let nodes = ax_nodes(&mut parsed);
        let textboxes = find_role(&nodes, "textbox");
        assert_eq!(textboxes[0].name.as_deref(), Some("tip"));
        assert_eq!(textboxes[1].name.as_deref(), Some("second"));
        assert!(
            nodes
                .iter()
                .all(|node| node.name.as_deref() != Some("never"))
        );
    }

    #[test]
    fn labelledby_resolves_hidden_targets_and_survives_cycles() {
        let mut parsed = document(
            "<div id='x' aria-labelledby='y'></div>\
             <span id='y' style='display:none'>Hidden Label</span>",
        );
        let nodes = ax_nodes(&mut parsed);
        assert!(
            nodes
                .iter()
                .any(|node| node.name.as_deref() == Some("Hidden Label"))
        );

        let mut parsed = document(
            "<div id='x' aria-labelledby='y'></div>\
             <div id='y' aria-labelledby='x'>YText</div>",
        );
        let nodes = ax_nodes(&mut parsed);
        assert!(
            nodes
                .iter()
                .any(|node| node.name.as_deref() == Some("YText"))
        );
    }

    #[test]
    fn describedby_fills_the_description() {
        let mut parsed =
            document("<button aria-describedby='d'>B</button><span id='d'>details</span>");
        let nodes = ax_nodes(&mut parsed);
        let button = find_role(&nodes, "button");
        assert_eq!(button[0].description.as_deref(), Some("details"));
    }

    #[test]
    fn contenteditable_becomes_a_multiline_textbox_with_its_text_as_value() {
        let mut parsed = document("<div contenteditable>hello</div>");
        let nodes = ax_nodes(&mut parsed);
        let textbox = find_role(&nodes, "textbox");
        assert_eq!(textbox.len(), 1);
        assert_eq!(textbox[0].value.as_deref(), Some("hello"));
        assert_eq!(
            prop(textbox[0], "editable"),
            Some(&AxPropertyValue::Bool(true))
        );
        assert_eq!(
            prop(textbox[0], "multiline"),
            Some(&AxPropertyValue::Bool(true))
        );
    }

    #[test]
    fn flat_tree_walk_enters_an_open_shadow_root() {
        let mut parsed = document("<div id='host'><span>light</span></div>");
        let host = element(&parsed, "div");
        {
            let mut mutator = parsed.document.base.mutate();
            let shadow = mutator.attach_shadow_root(host, false);
            let span = mutator.create_element(
                markup5ever::QualName::new(
                    None,
                    markup5ever::ns!(html),
                    markup5ever::LocalName::from("span"),
                ),
                Vec::new(),
            );
            let text = mutator.create_text_node("shadow text");
            mutator.append_children(span, &[text]);
            mutator.append_children(shadow, &[span]);
        }
        parsed.document.base.resolve(0.0);
        let nodes = ax_nodes(&mut parsed);
        let texts: Vec<&str> = nodes
            .iter()
            .filter(|node| node.role == "StaticText")
            .filter_map(|node| node.name.as_deref())
            .collect();
        assert!(texts.contains(&"shadow text"), "{texts:?}");
        assert!(!texts.contains(&"light"), "{texts:?}");
    }

    #[test]
    fn presentational_role_falls_back_when_the_element_is_focusable() {
        let mut parsed =
            document("<div role='none'>plain</div><div role='none' tabindex='0'>focus</div>");
        let nodes = ax_nodes(&mut parsed);
        let ignored = nodes.iter().filter(|node| node.ignored).count();
        assert_eq!(ignored, 1);
        assert!(
            nodes
                .iter()
                .any(|node| node.role == "generic" && !node.ignored)
        );
    }

    #[test]
    fn ignored_nodes_are_skipped_and_their_children_are_reparented() {
        let mut parsed = document(
            "<main><div role='none'><button>First</button><span role='presentation'><a href='/x'>Second</a></span></div></main>",
        );
        let built = tree(
            &mut parsed,
            &AxTreeOptions {
                include_ignored: false,
                ..AxTreeOptions::default()
            },
        );
        let nodes: Vec<AxNode> = built.nodes.into_iter().map(|(_, node)| node).collect();
        assert!(nodes.iter().all(|node| !node.ignored));
        let main = find_role(&nodes, "main")[0];
        let button = find_role(&nodes, "button")[0];
        let link = find_role(&nodes, "link")[0];
        assert_eq!(button.parent_id.as_deref(), Some(main.node_id.as_str()));
        assert_eq!(link.parent_id.as_deref(), Some(main.node_id.as_str()));
        assert_eq!(
            main.child_ids,
            vec![button.node_id.clone(), link.node_id.clone()]
        );
        for node in &nodes {
            let expected_children: Vec<&str> = nodes
                .iter()
                .filter(|child| child.parent_id.as_deref() == Some(node.node_id.as_str()))
                .map(|child| child.node_id.as_str())
                .collect();
            let actual_children: Vec<&str> = node.child_ids.iter().map(String::as_str).collect();
            assert_eq!(actual_children, expected_children);
        }
    }

    #[test]
    fn the_node_limit_sets_the_truncated_flag() {
        let mut parsed = document("<main><h1>title</h1><p>body</p></main>");
        let built = tree(
            &mut parsed,
            &AxTreeOptions {
                max_nodes: Some(1),
                ..AxTreeOptions::default()
            },
        );
        assert!(built.truncated);
        assert_eq!(built.nodes.len(), 1);
    }

    #[test]
    fn a_referenced_password_value_is_masked() {
        let mut parsed = document(
            "<div id='d'>pw <input type='password' value='secret'></div>\
             <button aria-labelledby='d'>x</button>",
        );
        let nodes = ax_nodes(&mut parsed);
        let button = find_role(&nodes, "button");
        assert_eq!(
            button[0].name.as_deref(),
            Some("pw \u{2022}\u{2022}\u{2022}\u{2022}\u{2022}\u{2022}")
        );
    }

    #[test]
    fn whitespace_collapsing_keeps_no_break_spaces() {
        assert_eq!(collapse_ws("  a\t b\n c  "), "a b c");
        assert_eq!(collapse_ws("a\u{a0}b"), "a\u{a0}b");
    }
}
