// https://www.w3.org/TR/html-aam-1.0/
// https://www.w3.org/TR/accname-1.2/
// https://www.w3.org/TR/wai-aria-1.2/
// https://chromedevtools.github.io/devtools-protocol/tot/Accessibility/

mod name;

use std::collections::HashMap;

use layout::{CopyStyleGetters, NodeData};
use servo_style::properties::generated::longhands::visibility::computed_value::T as StyloVisibility;

use crate::protocol::{AxNode, AxProperty, AxPropertyValue, AxTreeOptions};
use layout::documents::{ElementReference, ReferenceKey, ReferenceSource};
use layout::web_dom::forms::{self, collapse_whitespace};
use layout::web_dom::input::{self, InputType};
use layout::web_dom::text;
use layout::web_dom::tree::{
    NodeId, attr, first_element_with_id, html_namespace, in_reflection_scope, root_of,
    shadow_including_inclusive_descendants, shadow_including_root,
};

const MAX_AX_NODES: usize = 16_384;

#[derive(Debug)]
pub struct BuiltAxTree {
    pub nodes: Vec<(NodeId, AxNode)>,
    pub truncated: bool,
}

// https://www.w3.org/TR/html-aam-1.0/#accessible-name-and-description-computation
pub fn build_ax_tree(
    parsed: &mut crate::documents::ParsedMut<'_>,
    root: NodeId,
    focused: Option<NodeId>,
    base_url: Option<&url::Url>,
    options: &AxTreeOptions,
) -> BuiltAxTree {
    let max_nodes = options.max_nodes.map_or(MAX_AX_NODES, |limit| {
        usize::try_from(limit).unwrap_or(usize::MAX)
    });
    let mut builder = AxBuilder::new(parsed, root, focused, base_url);
    builder.include_ignored = options.include_ignored;
    builder.include_text = options.include_text;
    builder.max_nodes = max_nodes;
    let mut roots = Vec::new();
    builder.visit(root, None, Hidden::default(), &mut roots);
    BuiltAxTree {
        nodes: builder.nodes,
        truncated: builder.truncated,
    }
}

// https://w3c.github.io/webdriver/#get-computed-label — an ignored node has a role and a name too when it is asked for by itself.
pub fn build_ax_node(
    parsed: &mut crate::documents::ParsedMut<'_>,
    node: NodeId,
    focused: Option<NodeId>,
    base_url: Option<&url::Url>,
) -> Option<AxNode> {
    let mut builder = AxBuilder::new(parsed, node, focused, base_url);
    if let Some(Kind::Container { html, local }) = builder.kind(node) {
        let (mut ax, _) = builder.container(node, Hidden::default(), html, &local);
        ax.name = builder.compute_name(node);
        return Some(ax);
    }
    builder.max_nodes = 1;
    builder.visit(node, None, Hidden::default(), &mut Vec::new());
    builder.nodes.into_iter().next().map(|(_, ax)| ax)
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
    parsed: crate::documents::ParsedMut<'a>,
    focused: Option<NodeId>,
    base_url: Option<&'a url::Url>,
    include_ignored: bool,
    include_text: bool,
    max_nodes: usize,
    id_map: HashMap<(NodeId, String), NodeId>,
    label_map: HashMap<(NodeId, String), Vec<NodeId>>,
    nodes: Vec<(NodeId, AxNode)>,
    truncated: bool,
}

impl<'a> AxBuilder<'a> {
    fn new(
        parsed: &'a mut crate::documents::ParsedMut<'_>,
        root: NodeId,
        focused: Option<NodeId>,
        base_url: Option<&'a url::Url>,
    ) -> Self {
        // https://www.w3.org/TR/accname-1.2/#comp_labelledby — a name can come from an element outside the requested subtree.
        let scope = shadow_including_root(parsed.base(), root);
        let id_map = index_element_ids(parsed.base(), scope);
        let label_map = index_for_labels(parsed.base(), scope);
        Self {
            parsed: parsed.reborrow(),
            focused,
            base_url,
            include_ignored: true,
            include_text: true,
            max_nodes: MAX_AX_NODES,
            id_map,
            label_map,
            nodes: Vec::new(),
            truncated: false,
        }
    }
}

impl AxBuilder<'_> {
    fn base(&self) -> layout::DocRef<'_> {
        self.parsed.base()
    }

    fn reserve(&mut self) -> bool {
        if self.nodes.len() >= self.max_nodes {
            self.truncated = true;
            return false;
        }
        true
    }

    fn kind(&self, node: NodeId) -> Option<Kind> {
        let tree = self.base().get_node(node)?;
        match &tree.data {
            NodeData::Document(_) => Some(Kind::Document),
            NodeData::ShadowRoot { .. } => Some(Kind::Container {
                html: false,
                local: String::new(),
            }),
            NodeData::Text(text) => Some(Kind::Text(text.content.as_lossy_str().to_owned())),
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

    // https://www.w3.org/TR/core-aam-1.2/#tree_exclusion
    fn visit(
        &mut self,
        node: NodeId,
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
                let name = document_title(self.base(), node);
                if !self.reserve() {
                    return;
                }
                let ax_id = (self.nodes.len() + 1).to_string();
                self.nodes.push((
                    node,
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
                let collapsed = collapse_whitespace(&content);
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
                    node,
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
        node: NodeId,
        parent_ax: Option<&str>,
        hidden: Hidden,
        html: bool,
        local: &str,
        out: &mut Vec<String>,
    ) {
        let (ax, child_hidden) = self.container(node, hidden, html, local);
        if ax.ignored && !self.include_ignored {
            self.visit_children(node, parent_ax, child_hidden, out);
            return;
        }
        if !self.reserve() {
            return;
        }
        let ax_id = (self.nodes.len() + 1).to_string();
        self.nodes.push((
            node,
            AxNode {
                node_id: ax_id.clone(),
                parent_id: parent_ax.map(str::to_owned),
                ..ax
            },
        ));
        let index = self.nodes.len() - 1;
        let mut children = Vec::new();
        self.visit_children(node, Some(&ax_id), child_hidden, &mut children);
        self.nodes[index].1.child_ids = children;
        out.push(ax_id);
    }

    fn container(
        &mut self,
        node: NodeId,
        hidden: Hidden,
        html: bool,
        local: &str,
    ) -> (AxNode, Hidden) {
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
            self.compute_name(node)
        };
        let description = if ignored {
            None
        } else {
            self.compute_description(node)
        };
        let value = live_value_impl(&mut self.parsed, node, html, local);
        let properties = self.compute_properties(node, html, local, role, level);
        let child_hidden = Hidden {
            suppressed,
            visibility: !visible,
        };
        let ax = AxNode {
            node_id: "1".to_owned(),
            ignored,
            role: role.to_owned(),
            name,
            description,
            value,
            properties,
            parent_id: None,
            child_ids: Vec::new(),
            backend_dom_node_id: None,
        };
        (ax, child_hidden)
    }

    fn visit_children(
        &mut self,
        node: NodeId,
        parent_ax: Option<&str>,
        hidden: Hidden,
        out: &mut Vec<String>,
    ) {
        let children = flat_children(self.base(), node);
        for child in children {
            self.visit(child, parent_ax, hidden, out);
        }
    }

    // https://html.spec.whatwg.org/multipage/common-dom-interfaces.html#attr-associated-elements — the author's content attribute wins over the default from `ElementInternals`.
    fn referenced_elements(&self, node: NodeId, attribute: &str) -> Vec<NodeId> {
        let base = self.base();
        let ids = attr(base, node, attribute);
        let source = if ids.is_some() {
            ReferenceSource::Element
        } else {
            ReferenceSource::Internals
        };
        let reference = self.parsed.document.element_reference(&ReferenceKey {
            element: node,
            source,
            attribute: attribute.to_owned(),
        });
        if let Some(ElementReference::Elements(elements)) = reference {
            return elements
                .iter()
                .filter(|element| in_reflection_scope(base, node, **element))
                .copied()
                .collect();
        }
        let scope = root_of(base, node);
        ids.unwrap_or_default()
            .split_ascii_whitespace()
            .filter_map(|id| self.id_map.get(&(scope, id.to_owned())).copied())
            .collect()
    }

    // https://www.w3.org/TR/core-aam-1.2/#state_prop_def
    fn compute_properties(
        &self,
        node: NodeId,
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
        if self.focused == Some(node) {
            push_bool(&mut props, "focused", true);
        }
        push_control_properties(base, node, html, local, role, &mut props);
        self.push_widget_properties(base, node, html, local, &mut props);
        props
    }

    fn push_widget_properties(
        &self,
        base: layout::DocRef<'_>,
        node: NodeId,
        html: bool,
        local: &str,
        props: &mut Vec<AxProperty>,
    ) {
        if let Some(autocomplete) = semantic_attr(base, node, "aria-autocomplete")
            .map(str::to_owned)
            .or_else(|| attr(base, node, "autocomplete").map(collapse_whitespace))
            && !autocomplete.is_empty()
        {
            push_string(props, "autocomplete", autocomplete);
        }
        if let Some(popup) = semantic_attr(base, node, "aria-haspopup")
            .map(collapse_whitespace)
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
        if let Some(orientation) = semantic_attr(base, node, "aria-orientation")
            .map(collapse_whitespace)
            .filter(|orientation| !orientation.is_empty())
        {
            push_string(props, "orientation", orientation);
        }
        if aria_true(base, node, "aria-modal") {
            push_bool(props, "modal", true);
        }
        if let Some(live) = semantic_attr(base, node, "aria-live")
            .map(collapse_whitespace)
            .filter(|live| !live.is_empty())
        {
            push_string(props, "live", live);
        }
        if let Some(invalid) = semantic_attr(base, node, "aria-invalid")
            .map(collapse_whitespace)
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
    base: layout::DocRef<'_>,
    node: NodeId,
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
    if let Some(value) =
        semantic_attr(base, node, "aria-valuemin").or_else(|| attr(base, node, "min"))
        && let Some(value) = parse_f64(value)
    {
        push_float(props, "valuemin", value);
    }
    if let Some(value) =
        semantic_attr(base, node, "aria-valuemax").or_else(|| attr(base, node, "max"))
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

pub fn live_value(parsed: &mut crate::documents::ParsedMut<'_>, node: NodeId) -> Option<String> {
    let (html, local) = element_kind(parsed.base(), node);
    live_value_impl(parsed, node, html, local.as_deref().unwrap_or(""))
}

// https://www.w3.org/TR/wai-aria-1.2/#aria-valuetext
fn live_value_impl(
    parsed: &mut crate::documents::ParsedMut<'_>,
    node: NodeId,
    html: bool,
    local: &str,
) -> Option<String> {
    if let Some(value) = semantic_attr(parsed.base(), node, "aria-valuetext")
        .or_else(|| semantic_attr(parsed.base(), node, "aria-valuenow"))
    {
        return Some(value.to_owned());
    }
    if !html {
        return None;
    }
    if local == "select" {
        return Some(forms::select_value(parsed, node));
    }
    let base = parsed.base();
    match local {
        "input" => {
            let kind = input::input_type(base, node).unwrap_or(InputType::Text);
            match kind {
                InputType::Password => {
                    let value = input::current_value(parsed.as_ref(), node);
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
                | InputType::Color => Some(input::current_value(parsed.as_ref(), node)),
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
                let text = layout::web_dom::text::rendered_text(base, node);
                let text = collapse_whitespace(&text);
                return (!text.is_empty()).then_some(text);
            }
            None
        }
    }
}

#[must_use]
pub fn is_editing_host(base: layout::DocRef<'_>, node: NodeId) -> bool {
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
            .and_then(|node| node.flat_parent(base.tree()));
    }
    false
}

#[must_use]
pub fn node_disabled(base: layout::DocRef<'_>, node: NodeId) -> bool {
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

fn is_pruned(base: layout::DocRef<'_>, node: NodeId) -> bool {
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

fn is_display_none(base: layout::DocRef<'_>, node: NodeId) -> bool {
    base.primary_styles(node)
        .is_some_and(|styles| styles.clone_display().is_none())
}

fn is_visible(base: layout::DocRef<'_>, node: NodeId) -> bool {
    base.primary_styles(node).is_none_or(|styles| {
        matches!(
            styles.get_inherited_box().visibility,
            StyloVisibility::Visible
        )
    })
}

fn has_visible_descendant(base: layout::DocRef<'_>, node: NodeId) -> bool {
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

fn is_aria_hidden(base: layout::DocRef<'_>, node: NodeId) -> bool {
    aria_true(base, node, "aria-hidden")
}

// https://html.spec.whatwg.org/multipage/dom.html#internal-content-attribute-map — the author's content attribute wins over the default from `ElementInternals`.
fn semantic_attr<'a>(base: layout::DocRef<'a>, node: NodeId, name: &str) -> Option<&'a str> {
    attr(base, node, name).or_else(|| {
        base.get_node(node)?
            .data
            .downcast_element()?
            .custom_element()?
            .semantics
            .iter()
            .find(|(semantic, _)| semantic == name)
            .map(|(_, value)| value.as_str())
    })
}

fn aria_true(base: layout::DocRef<'_>, node: NodeId, name: &str) -> bool {
    semantic_attr(base, node, name).is_some_and(|value| value.trim().eq_ignore_ascii_case("true"))
}

fn aria_tristate(base: layout::DocRef<'_>, node: NodeId, name: &str) -> Option<String> {
    let raw = semantic_attr(base, node, name)?.trim();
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

fn flat_children(base: layout::DocRef<'_>, node: NodeId) -> Vec<NodeId> {
    base.get_node(node)
        .map_or_else(Vec::new, |tree| tree.flat_children(base.tree()).into_vec())
}

// https://www.w3.org/TR/html-aam-1.0/#html-element-role-mappings
fn compute_role(
    base: layout::DocRef<'_>,
    node: NodeId,
    html: bool,
    local: &str,
) -> (&'static str, Option<i64>) {
    let aria_level = semantic_attr(base, node, "aria-level")
        .and_then(|raw| raw.trim().parse::<i64>().ok())
        .filter(|level| *level >= 1);
    if let Some(raw) = semantic_attr(base, node, "role") {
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
    base: layout::DocRef<'_>,
    node: NodeId,
    html: bool,
    local: &str,
    aria_level: Option<i64>,
) -> (&'static str, Option<i64>) {
    if !html {
        return (svg_role(base, node, local), None);
    }
    if matches!(local, "h1" | "h2" | "h3" | "h4" | "h5" | "h6") {
        let level = i64::from(local.as_bytes()[1] - b'0');
        return ("heading", Some(aria_level.unwrap_or(level)));
    }
    (native_html_role(base, node, local), None)
}

// https://w3c.github.io/svg-aam/#mapping_role_table
fn svg_role(base: layout::DocRef<'_>, node: NodeId, local: &str) -> &'static str {
    match local {
        "svg" => "graphics-document",
        "a" if svg_link(base, node) => "link",
        "a" | "g" | "foreignObject" if svg_included(base, node) => "group",
        "image" if svg_included(base, node) => "image",
        "circle" | "ellipse" | "line" | "path" | "polygon" | "polyline" | "rect"
            if svg_included(base, node) =>
        {
            "graphics-symbol"
        }
        _ => "generic",
    }
}

fn svg_link(base: layout::DocRef<'_>, node: NodeId) -> bool {
    base.get_node(node)
        .and_then(|tree| tree.data.downcast_element())
        .is_some_and(|element| element.svg_href().is_some())
}

// https://w3c.github.io/svg-aam/#include_elements
fn svg_included(base: layout::DocRef<'_>, node: NodeId) -> bool {
    named(base, node)
        || base.get_node(node).is_some_and(|tree| {
            tree.children_iter(base.tree()).any(|child| {
                let (html, local) = element_kind(base, child);
                !html
                    && matches!(local.as_deref(), Some("title" | "desc"))
                    && !collapse_whitespace(&raw_text(base, child)).is_empty()
            })
        })
}

fn native_html_role(base: layout::DocRef<'_>, node: NodeId, local: &str) -> &'static str {
    match local {
        "a" | "area" => {
            if attr(base, node, "href").is_some() {
                "link"
            } else {
                "generic"
            }
        }
        "button" => "button",
        "summary" => {
            if first_summary_child(base, node) {
                "button"
            } else {
                "generic"
            }
        }
        "img" => {
            if attr(base, node, "alt").is_some_and(str::is_empty) {
                "none"
            } else {
                "image"
            }
        }
        "input" => input_role(base, node),
        "textarea" => "textbox",
        "select" => {
            let multiple = attr(base, node, "multiple").is_some()
                || attr(base, node, "size")
                    .and_then(|value| value.parse::<u32>().ok())
                    .is_some_and(|size| size > 1);
            if multiple { "listbox" } else { "combobox" }
        }
        "option" => "option",
        "nav" => "navigation",
        "main" => "main",
        "header" | "footer"
            if is_inside(base, node, &["article", "aside", "main", "nav", "section"]) =>
        {
            "generic"
        }
        "header" => "banner",
        "footer" => "contentinfo",
        // https://www.w3.org/TR/html-aam-1.0/#el-aside
        "aside" => {
            if is_inside(base, node, &["article", "aside", "nav", "section"]) && !named(base, node)
            {
                "generic"
            } else {
                "complementary"
            }
        }
        "form" => {
            if named(base, node) {
                "form"
            } else {
                "generic"
            }
        }
        "article" => "article",
        "section" => {
            if named(base, node) {
                "region"
            } else {
                "generic"
            }
        }
        "ul" | "ol" | "menu" | "dir" | "dl" => "list",
        "li" => {
            if is_list_item(base, node) {
                "listitem"
            } else {
                "generic"
            }
        }
        "table" => "table",
        "tr" => "row",
        "th" => header_cell_role(base, node),
        "td" => "cell",
        "thead" | "tbody" | "tfoot" => "rowgroup",
        "caption" | "figcaption" => "caption",
        "figure" => "figure",
        "fieldset" | "details" | "optgroup" => "group",
        "dialog" => "dialog",
        "progress" => "progressbar",
        "meter" => "meter",
        "output" => "status",
        "search" => "search",
        "blockquote" => "blockquote",
        "dt" => "term",
        "dd" => "definition",
        "iframe" => "Iframe",
        "hr" => "separator",
        "p" => "paragraph",
        _ => "generic",
    }
}

fn input_role(base: layout::DocRef<'_>, node: NodeId) -> &'static str {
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

// https://w3c.github.io/aria/#role_definitions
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
        "sectionfooter" => "sectionfooter",
        "sectionheader" => "sectionheader",
        "slider" => "slider",
        "spinbutton" => "spinbutton",
        "status" => "status",
        "strong" => "strong",
        "subscript" => "subscript",
        "suggestion" => "suggestion",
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
        _ => return dpub_role(&role),
    })
}

// https://www.w3.org/TR/dpub-aria-1.1/#role_definitions
fn dpub_role(token: &str) -> Option<&'static str> {
    const ROLES: [&str; 41] = [
        "doc-abstract",
        "doc-acknowledgments",
        "doc-afterword",
        "doc-appendix",
        "doc-backlink",
        "doc-biblioentry",
        "doc-bibliography",
        "doc-biblioref",
        "doc-chapter",
        "doc-colophon",
        "doc-conclusion",
        "doc-cover",
        "doc-credit",
        "doc-credits",
        "doc-dedication",
        "doc-endnote",
        "doc-endnotes",
        "doc-epigraph",
        "doc-epilogue",
        "doc-errata",
        "doc-example",
        "doc-footnote",
        "doc-foreword",
        "doc-glossary",
        "doc-glossref",
        "doc-index",
        "doc-introduction",
        "doc-noteref",
        "doc-notice",
        "doc-pagebreak",
        "doc-pagefooter",
        "doc-pageheader",
        "doc-pagelist",
        "doc-part",
        "doc-preface",
        "doc-prologue",
        "doc-pullquote",
        "doc-qna",
        "doc-subtitle",
        "doc-tip",
        "doc-toc",
    ];
    ROLES.into_iter().find(|role| *role == token)
}

// https://www.w3.org/TR/wai-aria-1.2/#presentation
fn presentational_conflict(base: layout::DocRef<'_>, node: NodeId) -> bool {
    is_focusable(base, node) || has_global_aria(base, node)
}

fn is_focusable(base: layout::DocRef<'_>, node: NodeId) -> bool {
    base.get_node(node).is_some_and(layout::Node::is_focussable) || is_editing_host(base, node)
}

// https://www.w3.org/TR/wai-aria-1.2/#global_states
fn has_global_aria(base: layout::DocRef<'_>, node: NodeId) -> bool {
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
    GLOBAL
        .iter()
        .any(|name| semantic_attr(base, node, name).is_some())
}

fn named(base: layout::DocRef<'_>, node: NodeId) -> bool {
    let references = || {
        let scope = root_of(base, node);
        semantic_attr(base, node, "aria-labelledby").is_some_and(|ids| {
            ids.split_ascii_whitespace()
                .any(|id| first_element_with_id(base, scope, id).is_some())
        })
    };
    semantic_attr(base, node, "aria-label")
        .is_some_and(|value| !collapse_whitespace(value).is_empty())
        || references()
        || attr(base, node, "title").is_some_and(|value| !collapse_whitespace(value).is_empty())
}

fn is_inside(base: layout::DocRef<'_>, node: NodeId, locals: &[&str]) -> bool {
    flat_ancestors(base, node).any(|ancestor| is_html_element_any(base, ancestor, locals))
}

fn flat_ancestors(base: layout::DocRef<'_>, node: NodeId) -> impl Iterator<Item = NodeId> + '_ {
    let parent = move |id| base.get_node(id)?.flat_parent(base.tree());
    std::iter::successors(parent(node), move |&id| parent(id))
}

// https://www.w3.org/TR/html-aam-1.0/#el-li
fn is_list_item(base: layout::DocRef<'_>, node: NodeId) -> bool {
    let explicit = |id| {
        semantic_attr(base, id, "role")?
            .split_ascii_whitespace()
            .find_map(concrete_role)
    };
    let list = flat_ancestors(base, node).find(|&ancestor| {
        explicit(ancestor) == Some("list")
            || is_html_element_any(base, ancestor, &["ul", "ol", "menu"])
    });
    if let Some(list) = list {
        return !matches!(explicit(list), Some("none" | "presentation"));
    }
    // https://www.w3.org/TR/wai-aria-1.2/#aria-owns
    let Some(id) = attr(base, node, "id") else {
        return false;
    };
    let owner = shadow_including_inclusive_descendants(base, root_of(base, node)).find(|owner| {
        attr(base, owner.id, "aria-owns")
            .is_some_and(|owned| owned.split_ascii_whitespace().any(|owned| owned == id))
    });
    owner.is_some_and(|owner| {
        explicit(owner.id) == Some("list")
            || is_html_element_any(base, owner.id, &["ul", "ol", "menu"])
    })
}

// https://www.w3.org/TR/html-aam-1.0/#el-th
// https://html.spec.whatwg.org/multipage/tables.html#column-header
fn header_cell_role(base: layout::DocRef<'_>, node: NodeId) -> &'static str {
    let scope = attr(base, node, "scope").map(str::to_ascii_lowercase);
    match scope.as_deref() {
        Some("row" | "rowgroup") => return "rowheader",
        Some("col" | "colgroup") => return "columnheader",
        _ => {}
    }
    let in_data_row = base
        .get_node(node)
        .and_then(|tree| tree.parent)
        .is_some_and(|row| {
            base.tree()
                .children(row)
                .any(|cell| is_html_element(base, cell, "td"))
        });
    if in_data_row {
        "rowheader"
    } else {
        "columnheader"
    }
}

// https://html.spec.whatwg.org/multipage/interactive-elements.html#the-details-element
fn first_summary_child(base: layout::DocRef<'_>, node: NodeId) -> bool {
    base.get_node(node)
        .is_some_and(|node| node.summarized_details(base.tree()).is_some())
}

fn checked_state(
    base: layout::DocRef<'_>,
    node: NodeId,
    html: bool,
    local: &str,
) -> Option<String> {
    if let Some(state) = aria_tristate(base, node, "aria-checked") {
        return Some(state);
    }
    if html && local == "input" {
        let kind = input::input_type(base, node).unwrap_or(InputType::Text);
        if matches!(kind, InputType::Checkbox | InputType::Radio) {
            let element = base
                .get_node(node)
                .and_then(|tree| tree.data.downcast_element())?;
            if element
                .form_state()
                .is_some_and(layout::FormControlState::indeterminate)
            {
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

fn selected_state(base: layout::DocRef<'_>, node: NodeId) -> Option<bool> {
    if let Some(raw) = semantic_attr(base, node, "aria-selected") {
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

fn expanded_state(base: layout::DocRef<'_>, node: NodeId, local: &str) -> Option<bool> {
    if let Some(value) = semantic_attr(base, node, "aria-expanded") {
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
    if let Some(details) = base
        .get_node(node)
        .and_then(|node| node.summarized_details(base.tree()))
    {
        return Some(attr(base, details, "open").is_some());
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

fn element_kind(base: layout::DocRef<'_>, node: NodeId) -> (bool, Option<String>) {
    base.get_node(node)
        .and_then(|tree| tree.data.downcast_element())
        .map_or((false, None), |element| {
            (
                element.name.ns == html_namespace(),
                Some(element.name.local.to_string()),
            )
        })
}

fn is_html_element(base: layout::DocRef<'_>, node: NodeId, local: &str) -> bool {
    base.get_node(node)
        .and_then(|tree| tree.data.downcast_element())
        .is_some_and(|element| {
            element.name.ns == html_namespace() && element.name.local.as_str() == local
        })
}

fn is_html_element_any(base: layout::DocRef<'_>, node: NodeId, locals: &[&str]) -> bool {
    base.get_node(node)
        .and_then(|tree| tree.data.downcast_element())
        .is_some_and(|element| {
            element.name.ns == html_namespace() && locals.contains(&element.name.local.as_str())
        })
}

fn enclosing_label_for(base: layout::DocRef<'_>, node: NodeId) -> Option<NodeId> {
    let mut cursor = base
        .get_node(node)
        .and_then(|node| node.flat_parent(base.tree()));
    while let Some(current) = cursor {
        if is_html_element(base, current, "label")
            && (attr(base, current, "for").is_none()
                || forms::labeled_control(base, current) == Some(node))
        {
            return Some(current);
        }
        cursor = base
            .get_node(current)
            .and_then(|node| node.flat_parent(base.tree()));
    }
    None
}

fn is_labelable(local: &str) -> bool {
    matches!(
        local,
        "button" | "input" | "meter" | "output" | "progress" | "select" | "textarea"
    )
}

fn index_element_ids(base: layout::DocRef<'_>, root: NodeId) -> HashMap<(NodeId, String), NodeId> {
    let mut map = HashMap::new();
    for node in shadow_including_inclusive_descendants(base, root) {
        if let Some(id) = attr(base, node.id, "id")
            && !id.is_empty()
        {
            map.entry((root_of(base, node.id), id.to_owned()))
                .or_insert(node.id);
        }
    }
    map
}

fn index_for_labels(
    base: layout::DocRef<'_>,
    root: NodeId,
) -> HashMap<(NodeId, String), Vec<NodeId>> {
    let mut map: HashMap<(NodeId, String), Vec<NodeId>> = HashMap::new();
    for node in shadow_including_inclusive_descendants(base, root) {
        if is_html_element(base, node.id, "label")
            && let Some(target) = attr(base, node.id, "for")
            && !target.is_empty()
        {
            map.entry((root_of(base, node.id), target.to_owned()))
                .or_default()
                .push(node.id);
        }
    }
    map
}

fn document_title(base: layout::DocRef<'_>, root: NodeId) -> Option<String> {
    let mut stack = vec![root];
    while let Some(current) = stack.pop() {
        let Some(tree) = base.get_node(current) else {
            continue;
        };
        if let Some(element) = tree.data.downcast_element()
            && element.name.ns == html_namespace()
        {
            match element.name.local.as_str() {
                "template" => continue,
                "title" => {
                    let text = collapse_whitespace(&raw_text(base, current));
                    return (!text.is_empty()).then_some(text);
                }
                _ => {}
            }
        }
        stack.extend(tree.children_iter(base.tree()).rev());
    }
    None
}

fn raw_text(base: layout::DocRef<'_>, root: NodeId) -> String {
    let mut text = String::new();
    let mut stack = vec![root];
    while let Some(current) = stack.pop() {
        let Some(tree) = base.get_node(current) else {
            continue;
        };
        match &tree.data {
            NodeData::Text(data) => text.push_str(data.content.as_lossy_str()),
            NodeData::Element(_) => {
                if current != root && is_pruned(base, current) {
                    continue;
                }
                stack.extend(tree.flat_children(base.tree()).rev());
            }
            _ => {}
        }
    }
    text
}
