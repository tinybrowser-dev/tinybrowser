// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html

use crate::{Dirtiness, DocRef, NodeData};

use crate::documents::{BlitzDocMut, BlitzDocRef, ParsedMut, ParsedRef, Selectedness};
use crate::web_dom::tree::{
    NodeId, attr, form_owner_of, html_namespace, is_connected, is_html_element, root_of,
};

pub enum PendingEntry {
    Text(String, String),
    Files(String, NodeId),
    // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#face-entry-construction
    Custom(String, NodeId),
}

// https://html.spec.whatwg.org/multipage/form-elements.html#the-select-element
#[must_use]
pub fn descendant_controls(base: DocRef<'_>, root: NodeId) -> Vec<NodeId> {
    let mut controls = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        let Some(target) = base.get_node(node) else {
            continue;
        };
        stack.extend(target.children_iter(base.tree()).rev());
        let Some(element) = target.data.downcast_element() else {
            continue;
        };
        if element.name.ns == html_namespace()
            && matches!(
                element.name.local.as_str(),
                "option" | "input" | "selectedcontent"
            )
        {
            controls.push(node);
        }
    }
    controls
}

// https://html.spec.whatwg.org/multipage/input.html#the-input-element
// https://html.spec.whatwg.org/multipage/form-elements.html#selectedness-setting-algorithm
pub fn initialize_controls(parsed: &mut ParsedMut<'_>) {
    for select in initialize_control_state(parsed) {
        // https://html.spec.whatwg.org/multipage/form-elements.html#the-selectedcontent-element
        update_selectedcontent(parsed, select);
    }
}

// https://html.spec.whatwg.org/multipage/input.html#the-input-element
// https://html.spec.whatwg.org/multipage/form-elements.html#selectedness-setting-algorithm
pub fn initialize_control_state(parsed: &mut ParsedMut<'_>) -> Vec<NodeId> {
    let Some(root) = parsed.base().try_root_element() else {
        return Vec::new();
    };
    let mut inputs = Vec::new();
    let mut selects = Vec::new();
    let mut stack = vec![root.id];
    while let Some(node) = stack.pop() {
        let base = parsed.base();
        let Some(target) = base.get_node(node) else {
            continue;
        };
        stack.extend(target.children_iter(base.tree()).rev());
        let Some(element) = target.data.downcast_element() else {
            continue;
        };
        // https://html.spec.whatwg.org/multipage/scripting.html#template-contents
        if let Some(contents) = element.template_contents() {
            stack.push(contents);
        }
        if element.name.ns != html_namespace() {
            continue;
        }
        match element.name.local.as_str() {
            "input" => inputs.push(node),
            "select" => selects.push(node),
            _ => {}
        }
    }
    for node in inputs {
        let mut doc = parsed.doc_mut();
        crate::web_dom::input::sync_sanitized_value(&mut doc, node);
    }
    for select in &selects {
        parsed.parsed.document.invalidate_selectedness(*select);
        run_selectedness_setting(parsed, *select);
    }
    selects
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#constructing-form-data-set
pub fn collect_pending_entries(
    parsed: &mut ParsedMut<'_>,
    form: NodeId,
    submitter: Option<NodeId>,
) -> Vec<PendingEntry> {
    let base = parsed.base();
    let mut root = form;
    while let Some(parent) = base.get_node(root).and_then(|node| node.parent) {
        root = parent;
    }
    let mut pending = Vec::new();
    let mut controls = Vec::new();
    let mut stack = vec![root];
    while let Some(current) = stack.pop() {
        let Some(node) = base.get_node(current) else {
            continue;
        };
        stack.extend(node.children_iter(base.tree()).rev());
        let Some(element) = node.data.downcast_element() else {
            continue;
        };
        if element.name.ns != html_namespace() {
            continue;
        }
        let local = element.name.local.as_str();
        let is_custom = element.is_form_associated_custom();
        if !is_custom && !matches!(local, "input" | "textarea" | "select" | "button") {
            continue;
        }
        if form_owner_of(base, current) != Some(form) {
            continue;
        }
        let control_name = attr(base, current, "name").unwrap_or("");
        let is_submitter = submitter == Some(current);
        // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#constructing-form-data-set
        let is_image_submitter = is_submitter
            && local == "input"
            && crate::web_dom::input::input_type(base, current)
                == Some(crate::web_dom::input::InputType::Image);
        if (control_name.is_empty() && !is_image_submitter && !is_custom)
            || is_disabled(base, current)
            || has_datalist_ancestor(base, current)
        {
            continue;
        }
        // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#attr-fe-name-charset
        if local == "input"
            && crate::web_dom::input::input_type(base, current)
                == Some(crate::web_dom::input::InputType::Hidden)
            && control_name.eq_ignore_ascii_case("_charset_")
        {
            pending.push(PendingEntry::Text(
                control_name.to_owned(),
                "UTF-8".to_owned(),
            ));
            continue;
        }
        controls.push((current, local.to_owned(), control_name.to_owned()));
    }
    for (current, local, control_name) in controls {
        let is_submitter = submitter == Some(current);
        pending.extend(pending_entry(
            parsed,
            current,
            &local,
            &control_name,
            is_submitter,
        ));
    }
    pending
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#concept-fe-disabled
#[must_use]
pub fn is_disabled(base: DocRef<'_>, node: NodeId) -> bool {
    base.actually_disabled(node)
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#constructing-form-data-set
#[must_use]
pub fn has_datalist_ancestor(base: DocRef<'_>, node: NodeId) -> bool {
    let mut cursor = base.get_node(node).and_then(|target| target.parent);
    while let Some(current) = cursor {
        if is_html_element(base, current, "datalist") {
            return true;
        }
        cursor = base.get_node(current).and_then(|target| target.parent);
    }
    false
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#constructing-form-data-set
pub fn pending_entry(
    parsed: &mut ParsedMut<'_>,
    node: NodeId,
    local: &str,
    control_name: &str,
    is_submitter: bool,
) -> Vec<PendingEntry> {
    let id = node;
    let base = parsed.base();
    let value_attr = || attr(base, node, "value").unwrap_or_default().to_owned();
    if is_form_associated_custom(base, node) {
        return vec![PendingEntry::Custom(control_name.to_owned(), id)];
    }
    let mut entries = match local {
        "textarea" => {
            let mut value = textarea_api_value(base, node);
            if wrap_is_hard(attr(base, node, "wrap")) {
                let cols = parse_positive(attr(base, node, "cols")).unwrap_or(20);
                value = hard_wrap(&value, cols);
            }
            vec![PendingEntry::Text(control_name.to_owned(), value)]
        }
        "button" => {
            // https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#constructing-form-data-set
            if !is_submitter {
                return Vec::new();
            }
            vec![PendingEntry::Text(control_name.to_owned(), value_attr())]
        }
        "input" => {
            use crate::web_dom::input::{InputType, current_value, input_type};
            let kind = input_type(base, node).unwrap_or(InputType::Text);
            match kind {
                InputType::Reset | InputType::Button => Vec::new(),
                InputType::Submit if !is_submitter => Vec::new(),
                InputType::Image => {
                    if !is_submitter {
                        return Vec::new();
                    }
                    let prefix = if control_name.is_empty() {
                        String::new()
                    } else {
                        format!("{control_name}.")
                    };
                    vec![
                        PendingEntry::Text(format!("{prefix}x"), "0".to_owned()),
                        PendingEntry::Text(format!("{prefix}y"), "0".to_owned()),
                    ]
                }
                InputType::File => vec![PendingEntry::Files(control_name.to_owned(), id)],
                InputType::Checkbox | InputType::Radio => {
                    // https://html.spec.whatwg.org/multipage/input.html#dom-input-value-default-on
                    let checked = base
                        .get_node(node)
                        .and_then(|target| target.data.downcast_element())
                        .is_some_and(crate::ElementData::checkedness);
                    if checked {
                        vec![PendingEntry::Text(
                            control_name.to_owned(),
                            current_value(parsed.as_ref(), node),
                        )]
                    } else {
                        Vec::new()
                    }
                }
                _ => vec![PendingEntry::Text(
                    control_name.to_owned(),
                    current_value(parsed.as_ref(), node),
                )],
            }
        }
        "select" => {
            let multiple = attr(base, node, "multiple").is_some();
            if multiple {
                let selected = effective_selected_options(parsed, node);
                let base = parsed.base();
                selected
                    .into_iter()
                    .filter(|&option| !is_disabled(base, option))
                    .map(|option| {
                        PendingEntry::Text(control_name.to_owned(), option_value(base, option))
                    })
                    .collect()
            } else {
                let value = select_value(parsed, node);
                vec![PendingEntry::Text(control_name.to_owned(), value)]
            }
        }
        _ => Vec::new(),
    };
    if entries.is_empty() {
        return entries;
    }
    if let Some(entry) = dirname_entry(parsed.as_ref(), node, local) {
        entries.push(entry);
    }
    entries
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#submitting-element-directionality:-the-dirname-attribute
fn dirname_entry(parsed: ParsedRef<'_>, node: NodeId, local: &str) -> Option<PendingEntry> {
    use crate::web_dom::input::InputType;
    let base = parsed.base();
    let dirname = attr(base, node, "dirname")?;
    if dirname.is_empty() {
        return None;
    }
    let value = match local {
        "textarea" => textarea_api_value(base, node),
        "input" => match crate::web_dom::input::input_type(base, node).unwrap_or(InputType::Text) {
            InputType::Hidden
            | InputType::Text
            | InputType::Search
            | InputType::Tel
            | InputType::Url
            | InputType::Email
            | InputType::Password
            | InputType::Submit => crate::web_dom::input::current_value(parsed, node),
            _ => return None,
        },
        _ => return None,
    };
    Some(PendingEntry::Text(
        dirname.to_owned(),
        directionality(base, node, &value),
    ))
}

// https://html.spec.whatwg.org/multipage/dom.html#the-dir-attribute
fn directionality(base: DocRef<'_>, node: NodeId, value: &str) -> String {
    let mut cursor = Some(node);
    while let Some(current) = cursor {
        if let Some(dir) = attr(base, current, "dir") {
            let dir = dir.trim().to_ascii_lowercase();
            if dir == "rtl" || dir == "ltr" {
                return dir;
            }
            if dir == "auto" {
                return if first_strong_is_rtl(value) {
                    "rtl".to_owned()
                } else {
                    "ltr".to_owned()
                };
            }
        }
        cursor = base.get_node(current).and_then(|target| target.parent);
    }
    "ltr".to_owned()
}

fn first_strong_is_rtl(value: &str) -> bool {
    for character in value.chars() {
        if character.is_ascii_alphabetic() {
            return false;
        }
        let code = character as u32;
        if (0x0590..=0x08FF).contains(&code)
            || (0xFB1D..=0xFDFF).contains(&code)
            || (0xFE70..=0xFEFF).contains(&code)
        {
            return true;
        }
        if character.is_alphabetic() {
            return false;
        }
    }
    false
}

// https://html.spec.whatwg.org/multipage/form-elements.html#concept-select-option-list
#[must_use]
pub fn select_options(base: DocRef<'_>, select: NodeId) -> Vec<NodeId> {
    let mut options = Vec::new();
    let mut stack: Vec<NodeId> = base
        .get_node(select)
        .map_or_default(|node| node.children_iter(base.tree()).rev().collect());
    while let Some(current) = stack.pop() {
        let Some(node) = base.get_node(current) else {
            continue;
        };
        let Some(element) = node.data.downcast_element() else {
            stack.extend(node.children_iter(base.tree()).rev());
            continue;
        };
        if element.name.ns != html_namespace() {
            stack.extend(node.children_iter(base.tree()).rev());
            continue;
        }
        match element.name.local.as_str() {
            // https://html.spec.whatwg.org/multipage/form-elements.html#concept-select-option-list
            "select" | "hr" | "datalist" | "selectedcontent" => continue,
            "option" => {
                options.push(current);
                continue;
            }
            "optgroup" if has_optgroup_ancestor(base, current) => continue,
            _ => {}
        }
        stack.extend(node.children_iter(base.tree()).rev());
    }
    options
}

fn has_optgroup_ancestor(base: DocRef<'_>, node: NodeId) -> bool {
    let mut cursor = base.get_node(node).and_then(|target| target.parent);
    while let Some(current) = cursor {
        if is_html_element(base, current, "select") {
            return false;
        }
        if is_html_element(base, current, "optgroup") {
            return true;
        }
        cursor = base.get_node(current).and_then(|target| target.parent);
    }
    false
}

// https://html.spec.whatwg.org/multipage/form-elements.html#get-the-nearest-ancestor-select
#[must_use]
pub fn option_select_owner(base: DocRef<'_>, node: NodeId) -> Option<NodeId> {
    let mut ancestor_optgroup = false;
    let mut cursor = base.get_node(node).and_then(|target| target.parent);
    while let Some(current) = cursor {
        if ["datalist", "hr", "option", "selectedcontent"]
            .iter()
            .any(|local| is_html_element(base, current, local))
        {
            return None;
        }
        if is_html_element(base, current, "optgroup") {
            if ancestor_optgroup {
                return None;
            }
            ancestor_optgroup = true;
        }
        if is_html_element(base, current, "select") {
            return Some(current);
        }
        cursor = base.get_node(current).and_then(|target| target.parent);
    }
    None
}

// https://html.spec.whatwg.org/multipage/custom-elements.html#form-associated-custom-element
#[must_use]
pub fn is_form_associated_custom(base: DocRef<'_>, node: NodeId) -> bool {
    base.get_node(node)
        .and_then(|tree| tree.data.downcast_element())
        .is_some_and(crate::ElementData::is_form_associated_custom)
}

// https://html.spec.whatwg.org/multipage/forms.html#dom-form-elements
#[must_use]
pub fn form_listed_elements(base: DocRef<'_>, form: NodeId) -> Vec<NodeId> {
    let mut elements = listed_elements(base, root_of(base, form));
    elements.retain(|&element| form_owner_of(base, element) == Some(form));
    elements
}

// https://html.spec.whatwg.org/multipage/forms.html#category-listed — image inputs are left out, as `form.elements` and `fieldset.elements` ask.
#[must_use]
pub fn listed_elements(base: DocRef<'_>, root: NodeId) -> Vec<NodeId> {
    let mut listed = Vec::new();
    let mut stack: Vec<NodeId> = base.get_node(root).map_or_else(Vec::new, |tree| {
        tree.children_iter(base.tree()).rev().collect()
    });
    while let Some(node) = stack.pop() {
        let Some(tree) = base.get_node(node) else {
            continue;
        };
        stack.extend(tree.children_iter(base.tree()).rev());
        let Some(element) = tree.data.downcast_element() else {
            continue;
        };
        if element.name.ns != html_namespace() {
            continue;
        }
        let is_listed = match element.name.local.as_str() {
            "button" | "fieldset" | "object" | "output" | "select" | "textarea" => true,
            "input" => {
                crate::web_dom::input::input_type(base, node)
                    != Some(crate::web_dom::input::InputType::Image)
            }
            _ => element.is_form_associated_custom(),
        };
        if is_listed {
            listed.push(node);
        }
    }
    listed
}

// https://html.spec.whatwg.org/multipage/forms.html#category-label
fn is_labelable(base: DocRef<'_>, node: NodeId) -> bool {
    let Some(element) = base
        .get_node(node)
        .and_then(|tree| tree.data.downcast_element())
    else {
        return false;
    };
    if element.name.ns != html_namespace() {
        return false;
    }
    match element.name.local.as_str() {
        // https://html.spec.whatwg.org/multipage/input.html#hidden-state-(type=hidden
        "input" => {
            !attr(base, node, "type").is_some_and(|kind| kind.eq_ignore_ascii_case("hidden"))
        }
        "button" | "meter" | "output" | "progress" | "select" | "textarea" => true,
        _ => element.is_form_associated_custom(),
    }
}

// https://html.spec.whatwg.org/multipage/forms.html#labeled-control
pub fn labeled_control(base: DocRef<'_>, label: NodeId) -> Option<NodeId> {
    if let Some(target) = attr(base, label, "for") {
        let found = crate::web_dom::tree::first_element_with_id(
            base,
            crate::web_dom::tree::root_of(base, label),
            target,
        )?;
        return is_labelable(base, found).then_some(found);
    }
    let mut stack: Vec<NodeId> = base.get_node(label).map_or_else(Vec::new, |tree| {
        tree.children_iter(base.tree()).rev().collect()
    });
    while let Some(current) = stack.pop() {
        if is_labelable(base, current) {
            return Some(current);
        }
        if let Some(tree) = base.get_node(current) {
            stack.extend(tree.children_iter(base.tree()).rev());
        }
    }
    None
}

// https://html.spec.whatwg.org/multipage/form-elements.html#concept-select-size
fn select_display_size(base: DocRef<'_>, select: NodeId) -> u32 {
    if let Some(size) =
        attr(base, select, "size").and_then(crate::web_dom::parse::parse_non_negative_integer)
    {
        return size;
    }
    if attr(base, select, "multiple").is_some() {
        4
    } else {
        1
    }
}

// https://html.spec.whatwg.org/multipage/form-elements.html#concept-option-selectedness
fn option_selectedness(base: DocRef<'_>, option: NodeId) -> bool {
    base.get_node(option)
        .and_then(|node| node.data.downcast_element())
        .is_some_and(crate::ElementData::selectedness)
}

// https://html.spec.whatwg.org/multipage/form-elements.html#selectedness-setting-algorithm
pub fn set_option_selectedness(parsed: &mut ParsedMut<'_>, option: NodeId, selected: bool) {
    parsed
        .base_mut()
        .mutate()
        .set_selectedness(option, selected, Dirtiness::Keep);
}

// https://html.spec.whatwg.org/multipage/form-elements.html#concept-option-selectedness
fn clear_other_options(parsed: &mut ParsedMut<'_>, select: NodeId, keep: NodeId) {
    for option in select_options(parsed.base(), select) {
        if option != keep && option_selectedness(parsed.base(), option) {
            set_option_selectedness(parsed, option, false);
        }
    }
}

// https://html.spec.whatwg.org/multipage/form-elements.html#the-option-element
// https://html.spec.whatwg.org/multipage/form-elements.html#the-selectedcontent-element
pub fn select_descendants_inserted(parsed: &mut ParsedMut<'_>, nodes: &[NodeId]) {
    let selectedness: Vec<bool> = nodes
        .iter()
        .map(|&node| option_selectedness(parsed.base(), node))
        .collect();
    for (&node, selected) in nodes.iter().zip(selectedness) {
        let base = parsed.base();
        if is_html_element(base, node, "option") {
            option_inserted(parsed, node, selected);
        } else if is_html_element(base, node, "selectedcontent")
            && is_connected(base, node)
            && let Some(select) = selectedcontent_select(base, node)
        {
            queue_selectedcontent_update(&mut parsed.doc_mut(), select);
        }
    }
}

// https://html.spec.whatwg.org/multipage/form-elements.html#update-an-option's-nearest-ancestor-select — an inserted selected option wins over a later one that was already there, matching Chromium, Firefox and WPT
fn option_inserted(parsed: &mut ParsedMut<'_>, option: NodeId, selected: bool) {
    let base = parsed.base();
    let Some(select) = option_select_owner(base, option) else {
        return;
    };
    if attr(base, select, "multiple").is_some() {
        return;
    }
    let changed = if selected {
        set_option_selectedness(parsed, option, true);
        clear_other_options(parsed, select, option);
        parsed
            .parsed
            .document
            .settle_selectedness(select, Selectedness::SomeSelected);
        true
    } else {
        let settled = match parsed.parsed.document.settled_selectedness(select) {
            Some(Selectedness::SomeSelected) => true,
            Some(Selectedness::NoneSelected) => select_display_size(base, select) != 1,
            None => false,
        };
        if settled {
            return;
        }
        parsed.parsed.document.invalidate_selectedness(select);
        run_selectedness_setting(parsed, select)
    };
    if changed && is_connected(parsed.base(), select) {
        queue_selectedcontent_update(&mut parsed.doc_mut(), select);
    }
}

// https://html.spec.whatwg.org/multipage/form-elements.html#queue-an-update-of-a-select's-descendant-selectedcontent-elements
fn queue_selectedcontent_update(doc: &mut BlitzDocMut<'_>, select: NodeId) {
    if doc.selectedcontent_update_pending(select)
        || attr(doc.base(), select, "multiple").is_some()
        || enabled_selectedcontents(doc.base(), select).is_empty()
    {
        return;
    }
    doc.set_selectedcontent_update_pending(select, true);
}

// https://html.spec.whatwg.org/multipage/form-elements.html#perform-a-select's-pending-selectedcontent-update
pub fn perform_selectedcontent_update(parsed: &mut ParsedMut<'_>, select: NodeId) {
    if parsed
        .parsed
        .document
        .selectedcontent_update_pending(select)
    {
        update_selectedcontent(parsed, select);
    }
}

// https://html.spec.whatwg.org/multipage/form-elements.html#the-option-element
// https://html.spec.whatwg.org/multipage/form-elements.html#the-selectedcontent-element
pub fn select_descendant_connected(parsed: &mut ParsedMut<'_>, node: NodeId) {
    let base = parsed.base();
    let select = if is_html_element(base, node, "option") {
        option_select_owner(base, node)
    } else {
        selectedcontent_select(base, node)
    };
    if let Some(select) = select {
        perform_selectedcontent_update(parsed, select);
    }
}

// https://html.spec.whatwg.org/multipage/form-elements.html#the-option-element
pub fn option_children_parsed(parsed: &mut ParsedMut<'_>, option: NodeId) {
    let base = parsed.base();
    if let Some(select) = option_select_owner(base, option)
        && option_selectedness(base, option)
        && is_connected(base, select)
    {
        update_selectedcontent(parsed, select);
    }
}

// https://html.spec.whatwg.org/multipage/form-elements.html#the-option-element
pub fn select_descendants_leaving(doc: &mut BlitzDocMut<'_>, root: NodeId) {
    if let Some(select) = select_unsettled_by_removal(doc.as_ref(), root) {
        doc.invalidate_selectedness(select);
        queue_selectedcontent_update(doc, select);
    }
}

// https://html.spec.whatwg.org/multipage/form-elements.html#selectedness-setting-algorithm
fn select_unsettled_by_removal(doc: BlitzDocRef<'_>, root: NodeId) -> Option<NodeId> {
    let base = doc.base();
    let select = option_select_owner(base, root)?;
    let some_selected = doc.settled_selectedness(select)? == Selectedness::SomeSelected;
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if is_html_element(base, node, "option")
            && (!some_selected || option_selectedness(base, node))
            && option_select_owner(base, node) == Some(select)
        {
            return Some(select);
        }
        if let Some(tree) = base.get_node(node) {
            stack.extend(tree.children_iter(base.tree()));
        }
    }
    None
}

// https://html.spec.whatwg.org/multipage/form-elements.html#the-option-element
// https://html.spec.whatwg.org/multipage/form-elements.html#the-selectedcontent-element
pub struct SelectBeforeMove {
    owner: Option<NodeId>,
    unsettled: Option<NodeId>,
}

impl SelectBeforeMove {
    #[must_use]
    pub fn of(doc: BlitzDocRef<'_>, root: NodeId) -> Self {
        Self {
            owner: option_select_owner(doc.base(), root),
            unsettled: select_unsettled_by_removal(doc, root),
        }
    }

    pub fn finish(self, parsed: &mut ParsedMut<'_>, root: NodeId) {
        if option_select_owner(parsed.base(), root) == self.owner {
            return;
        }
        if let Some(select) = self.unsettled {
            parsed.parsed.document.invalidate_selectedness(select);
            queue_selectedcontent_update(&mut parsed.doc_mut(), select);
        }
        let moved = descendant_controls(parsed.base(), root);
        select_descendants_inserted(parsed, &moved);
    }
}

// https://html.spec.whatwg.org/multipage/form-elements.html#selectedness-setting-algorithm
pub fn run_selectedness_setting(parsed: &mut ParsedMut<'_>, select: NodeId) -> bool {
    if parsed
        .parsed
        .document
        .settled_selectedness(select)
        .is_some()
    {
        return false;
    }
    let options = select_options(parsed.base(), select);
    if attr(parsed.base(), select, "multiple").is_some() {
        return false;
    }
    let current: Vec<bool> = options
        .iter()
        .map(|&option| option_selectedness(parsed.base(), option))
        .collect();
    let last_selected = current.iter().rposition(|selected| *selected);
    let first_enabled = options
        .iter()
        .position(|&option| !parsed.base().option_disabled(option));
    let mut desired = vec![false; options.len()];
    if let Some(index) = last_selected {
        desired[index] = true;
    } else if select_display_size(parsed.base(), select) == 1
        && let Some(index) = first_enabled
    {
        desired[index] = true;
    }
    let changed = desired
        .iter()
        .zip(&current)
        .any(|(desired, current)| desired != current);
    let selectedness = if desired.contains(&true) {
        Selectedness::SomeSelected
    } else {
        Selectedness::NoneSelected
    };
    for (&option, selected) in options.iter().zip(desired) {
        set_option_selectedness(parsed, option, selected);
    }
    parsed
        .parsed
        .document
        .settle_selectedness(select, selectedness);
    changed
}

pub fn effective_selected_options(parsed: &mut ParsedMut<'_>, select: NodeId) -> Vec<NodeId> {
    run_selectedness_setting(parsed, select);
    let base = parsed.base();
    select_options(base, select)
        .into_iter()
        .filter(|&option| option_selectedness(base, option))
        .collect()
}

// https://html.spec.whatwg.org/multipage/form-elements.html#ask-for-a-reset
pub fn option_effective_selected(parsed: &mut ParsedMut<'_>, option: NodeId) -> bool {
    let Some(select) = option_select_owner(parsed.base(), option) else {
        return option_selectedness(parsed.base(), option);
    };
    run_selectedness_setting(parsed, select);
    option_selectedness(parsed.base(), option)
}

// https://html.spec.whatwg.org/multipage/form-elements.html#dom-option-value
pub fn option_value(base: DocRef<'_>, option: NodeId) -> String {
    crate::web_dom::tree::attr(base, option, "value")
        .map_or_else(|| option_text(base, option), str::to_owned)
}

// https://html.spec.whatwg.org/multipage/form-elements.html#dom-option-text
#[must_use]
pub fn option_text(base: DocRef<'_>, option: NodeId) -> String {
    let mut text = String::new();
    let mut stack: Vec<NodeId> = base
        .get_node(option)
        .map_or_default(|node| node.children_iter(base.tree()).rev().collect());
    while let Some(current) = stack.pop() {
        let Some(node) = base.get_node(current) else {
            continue;
        };
        match &node.data {
            NodeData::Text(data) => text.push_str(data.content.as_lossy_str()),
            NodeData::CDataSection { contents } => text.push_str(contents.as_lossy_str()),
            NodeData::Element(element) => {
                let is_script = element.name.local.as_str().eq_ignore_ascii_case("script")
                    && (element.name.ns == html_namespace()
                        || element.name.ns.as_str() == "http://www.w3.org/2000/svg");
                if !is_script {
                    stack.extend(node.children_iter(base.tree()).rev());
                }
            }
            _ => {}
        }
    }
    collapse_whitespace(&text)
}

// https://html.spec.whatwg.org/multipage/form-elements.html#dom-select-value
pub fn select_value(parsed: &mut ParsedMut<'_>, select: NodeId) -> String {
    effective_selected_options(parsed, select)
        .first()
        .map_or_else(String::new, |&option| option_value(parsed.base(), option))
}

// https://html.spec.whatwg.org/multipage/form-elements.html#dom-select-selectedindex
pub fn selected_index_of(parsed: &mut ParsedMut<'_>, select: NodeId) -> i32 {
    let Some(selected) = effective_selected_options(parsed, select)
        .into_iter()
        .next()
    else {
        return -1;
    };
    select_options(parsed.base(), select)
        .iter()
        .position(|option| *option == selected)
        .map_or(-1, |index| i32::try_from(index).unwrap_or(-1))
}

// https://html.spec.whatwg.org/multipage/form-elements.html#the-select-element
pub fn reset_select_selectedness(parsed: &mut ParsedMut<'_>, select: NodeId) {
    for option in select_options(parsed.base(), select) {
        let selected = attr(parsed.base(), option, "selected").is_some();
        parsed
            .base_mut()
            .mutate()
            .set_selectedness(option, selected, Dirtiness::Clear);
    }
    parsed.parsed.document.invalidate_selectedness(select);
    run_selectedness_setting(parsed, select);
    update_selectedcontent(parsed, select);
}

#[must_use]
pub fn collapse_whitespace(text: &str) -> String {
    let mut result = String::new();
    let mut pending_space = false;
    for character in text.chars() {
        if character.is_ascii_whitespace() {
            pending_space = !result.is_empty();
        } else {
            if pending_space {
                result.push(' ');
                pending_space = false;
            }
            result.push(character);
        }
    }
    result
}

#[must_use]
pub fn submission_encoding(label: &str) -> &'static encoding_rs::Encoding {
    encoding_rs::Encoding::for_label(trim_label(label).as_bytes())
        .filter(|encoding| *encoding != encoding_rs::REPLACEMENT)
        .unwrap_or(encoding_rs::UTF_8)
}

// https://encoding.spec.whatwg.org/#encode
#[must_use]
pub fn encode_form_bytes(text: &str, label: &str) -> Vec<u8> {
    submission_encoding(label).encode(text).0.into_owned()
}

// https://url.spec.whatwg.org/#concept-urlencoded-byte-serializer
#[must_use]
pub fn urlencode_form(text: &str, label: &str) -> String {
    let (bytes, _, _) = submission_encoding(label).encode(text);
    url::form_urlencoded::byte_serialize(bytes.as_ref()).collect()
}

// https://html.spec.whatwg.org/multipage/form-elements.html#attr-textarea-wrap
#[must_use]
pub fn wrap_is_hard(wrap: Option<&str>) -> bool {
    wrap.is_some_and(|wrap| wrap.trim().eq_ignore_ascii_case("hard"))
}

// https://html.spec.whatwg.org/multipage/common-microsyntaxes.html#rules-for-parsing-non-negative-integers
#[must_use]
pub fn parse_positive(value: Option<&str>) -> Option<usize> {
    let parsed = crate::web_dom::parse::parse_non_negative_integer(value?)?;
    if parsed == 0 {
        return None;
    }
    Some(usize::try_from(parsed).unwrap_or(usize::MAX))
}

// https://html.spec.whatwg.org/multipage/form-elements.html#textarea-wrapping-transformation
#[must_use]
pub fn hard_wrap(value: &str, cols: usize) -> String {
    let cols = cols.max(1);
    let mut out = String::with_capacity(value.len());
    for (index, line) in value.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        let characters: Vec<char> = line.chars().collect();
        let mut start = 0;
        while start < characters.len() {
            if start > 0 {
                out.push('\n');
            }
            let end = (start + cols).min(characters.len());
            out.extend(&characters[start..end]);
            start = end;
        }
    }
    out
}

// https://encoding.spec.whatwg.org/#concept-encoding-get
#[must_use]
pub fn trim_label(label: &str) -> &str {
    label.trim_matches(['\t', '\n', '\x0C', '\r', ' '])
}

// https://html.spec.whatwg.org/multipage/input.html#radio-button-group
#[must_use]
pub fn radio_group_members(base: crate::DocRef<'_>, name: &str, except: NodeId) -> Vec<NodeId> {
    // https://html.spec.whatwg.org/multipage/input.html#radio-button-group
    if name.is_empty() || attr(base, except, "name").is_none() {
        return Vec::new();
    }
    // https://html.spec.whatwg.org/multipage/input.html#radio-button-group
    let mut root = except;
    while let Some(parent) = base.get_node(root).and_then(|node| node.parent) {
        root = parent;
    }
    let owner = form_owner_of(base, except);
    let mut group = Vec::new();
    let mut stack = vec![root];
    while let Some(id) = stack.pop() {
        let Some(node) = base.get_node(id) else {
            continue;
        };
        if id != except
            && node.data.downcast_element().is_some_and(|element| {
                element.name.ns == html_namespace()
                    && element.name.local.as_str() == "input"
                    && attr(base, id, "type")
                        .unwrap_or("text")
                        .trim()
                        .eq_ignore_ascii_case("radio")
                    && attr(base, id, "name").is_some_and(|candidate| candidate == name)
                    && form_owner_of(base, id) == owner
            })
        {
            group.push(id);
        }
        stack.extend(node.children_iter(base.tree()).rev());
    }
    group
}

#[must_use]
pub fn control_value_len(parsed: ParsedRef<'_>, node: NodeId) -> usize {
    let base = parsed.base();
    let Some(element) = base
        .get_node(node)
        .and_then(|target| target.data.downcast_element())
    else {
        return 0;
    };
    if element.name.ns != html_namespace() {
        return 0;
    }
    match element.name.local.as_str() {
        "textarea" => textarea_api_value(base, node).encode_utf16().count(),
        "input" => crate::web_dom::input::current_value(parsed, node)
            .encode_utf16()
            .count(),
        _ => 0,
    }
}

// https://html.spec.whatwg.org/multipage/form-elements.html#concept-textarea-api-value
pub fn textarea_api_value(base: crate::DocRef<'_>, node: NodeId) -> String {
    let raw = base
        .get_node(node)
        .and_then(|target| target.data.downcast_element())
        .and_then(crate::ElementData::form_state)
        .filter(|state| state.dirty_value())
        .map_or_else(
            || crate::web_dom::text::child_text_content(base, node),
            |state| state.value().to_owned(),
        );
    crate::web_dom::text::normalize_newlines(&raw)
}

pub fn selection_applies(base: crate::DocRef<'_>, node: NodeId) -> bool {
    let Some(element) = base
        .get_node(node)
        .and_then(|target| target.data.downcast_element())
    else {
        return false;
    };
    if element.name.ns != html_namespace() {
        return false;
    }
    match element.name.local.as_str() {
        "textarea" => true,
        "input" => crate::web_dom::input::input_type(base, node)
            .is_some_and(crate::web_dom::input::InputType::selection_applies),
        _ => false,
    }
}

#[must_use]
pub fn radios_to_uncheck(base: DocRef<'_>, input: NodeId) -> Vec<NodeId> {
    let Some(element) = base
        .get_node(input)
        .and_then(|node| node.data.downcast_element())
    else {
        return Vec::new();
    };
    if element.name.ns != html_namespace() || element.name.local.as_str() != "input" {
        return Vec::new();
    }
    if attr(base, input, "type")
        .unwrap_or("text")
        .trim()
        .eq_ignore_ascii_case("radio")
        && element.checkedness()
        && (is_connected(base, input) || form_owner_of(base, input).is_some())
    {
        let name = attr(base, input, "name").unwrap_or_default().to_owned();
        radio_group_members(base, &name, input)
    } else {
        Vec::new()
    }
}

// https://html.spec.whatwg.org/multipage/form-elements.html#dom-option-selected
pub fn set_option_selected(parsed: &mut ParsedMut<'_>, option: NodeId, selected: bool) {
    if let Some(select) = option_select_owner(parsed.base(), option)
        && selected
        && attr(parsed.base(), select, "multiple").is_none()
    {
        clear_other_options(parsed, select, option);
    }
    parsed
        .base_mut()
        .mutate()
        .set_selectedness(option, selected, Dirtiness::Set);
    if let Some(select) = option_select_owner(parsed.base(), option) {
        parsed.parsed.document.invalidate_selectedness(select);
        run_selectedness_setting(parsed, select);
        // https://html.spec.whatwg.org/multipage/form-elements.html#dom-option-selected
        update_selectedcontent(parsed, select);
    }
}

// https://html.spec.whatwg.org/multipage/form-elements.html#dom-select-selectedindex
pub fn set_select_selected_index_value(parsed: &mut ParsedMut<'_>, select: NodeId, value: i32) {
    let wanted = usize::try_from(value)
        .ok()
        .and_then(|index| select_options(parsed.base(), select).get(index).copied());
    select_only_option(parsed, select, wanted);
}

// https://html.spec.whatwg.org/multipage/form-elements.html#dom-select-value
pub fn set_select_value_selectedness(parsed: &mut ParsedMut<'_>, select: NodeId, value: &str) {
    let options = select_options(parsed.base(), select);
    let mut first_matching = None;
    for &option in &options {
        if first_matching.is_none() && option_value(parsed.base(), option) == value {
            first_matching = Some(option);
        }
    }
    select_only_option(parsed, select, first_matching);
}

// https://html.spec.whatwg.org/multipage/form-elements.html#dom-select-selectedindex
// https://html.spec.whatwg.org/multipage/form-elements.html#dom-select-value
fn select_only_option(parsed: &mut ParsedMut<'_>, select: NodeId, keep: Option<NodeId>) {
    let options = select_options(parsed.base(), select);
    {
        let mut base = parsed.base_mut();
        let mut mutator = base.mutate();
        for option in options {
            let selected = Some(option) == keep;
            mutator.set_selectedness(
                option,
                selected,
                if selected {
                    Dirtiness::Set
                } else {
                    Dirtiness::Keep
                },
            );
        }
    }
    parsed.parsed.document.settle_selectedness(
        select,
        if keep.is_some() {
            Selectedness::SomeSelected
        } else {
            Selectedness::NoneSelected
        },
    );
    // https://html.spec.whatwg.org/multipage/form-elements.html#dom-select-value
    update_selectedcontent(parsed, select);
}

// https://html.spec.whatwg.org/multipage/form-elements.html#attr-option-selected
pub fn option_selected_attribute_changed(parsed: &mut ParsedMut<'_>, option: NodeId) {
    let Some(select) = option_select_owner(parsed.base(), option) else {
        return;
    };
    // https://html.spec.whatwg.org/multipage/form-elements.html#the-option-element
    let selected = parsed
        .base()
        .get_node(option)
        .and_then(|node| node.data.downcast_element())
        .is_some_and(|element| {
            !element
                .form_state()
                .is_some_and(crate::FormControlState::dirty_selectedness)
                && element.selectedness()
        });
    if selected && attr(parsed.base(), select, "multiple").is_none() {
        clear_other_options(parsed, select, option);
    }
    parsed.parsed.document.invalidate_selectedness(select);
    run_selectedness_setting(parsed, select);
    // https://html.spec.whatwg.org/multipage/form-elements.html#the-select-element
    update_selectedcontent(parsed, select);
}

// https://html.spec.whatwg.org/multipage/form-elements.html#the-select-element
pub fn select_attribute_changed(parsed: &mut ParsedMut<'_>, select: NodeId, attribute: &str) {
    if attribute == "multiple" && attr(parsed.base(), select, "multiple").is_none() {
        let mut seen = false;
        for option in select_options(parsed.base(), select) {
            if option_selectedness(parsed.base(), option) {
                if seen {
                    set_option_selectedness(parsed, option, false);
                } else {
                    seen = true;
                }
            }
        }
    }
    parsed.parsed.document.invalidate_selectedness(select);
    let changed = run_selectedness_setting(parsed, select);
    // https://html.spec.whatwg.org/multipage/form-elements.html#the-select-element
    if changed || attribute == "multiple" {
        update_selectedcontent(parsed, select);
    }
}

// https://html.spec.whatwg.org/multipage/form-elements.html#the-selectedcontent-element
fn selectedcontent_select(base: DocRef<'_>, node: NodeId) -> Option<NodeId> {
    let mut nearest = None;
    let mut cursor = base.get_node(node).and_then(|tree| tree.parent);
    while let Some(current) = cursor {
        if is_html_element(base, current, "select") {
            if nearest.is_some() {
                return None;
            }
            nearest = Some(current);
        } else if is_html_element(base, current, "option")
            || is_html_element(base, current, "selectedcontent")
        {
            return None;
        }
        cursor = base.get_node(current).and_then(|tree| tree.parent);
    }
    nearest
}

// https://html.spec.whatwg.org/multipage/form-elements.html#the-selectedcontent-element
fn enabled_selectedcontents(base: DocRef<'_>, select: NodeId) -> Vec<NodeId> {
    let mut found = Vec::new();
    let mut stack: Vec<NodeId> = base.get_node(select).map_or_else(Vec::new, |tree| {
        tree.children_iter(base.tree()).rev().collect()
    });
    while let Some(current) = stack.pop() {
        if is_html_element(base, current, "selectedcontent")
            && selectedcontent_select(base, current) == Some(select)
        {
            found.push(current);
        }
        if let Some(tree) = base.get_node(current) {
            stack.extend(tree.children_iter(base.tree()).rev());
        }
    }
    found
}

// https://html.spec.whatwg.org/multipage/form-elements.html#the-selectedcontent-element
pub fn update_selectedcontent(parsed: &mut ParsedMut<'_>, select: NodeId) {
    parsed
        .parsed
        .document
        .set_selectedcontent_update_pending(select, false);
    if attr(parsed.base(), select, "multiple").is_some() {
        return;
    }
    let targets = enabled_selectedcontents(parsed.base(), select);
    if targets.is_empty() {
        return;
    }
    run_selectedness_setting(parsed, select);
    let option = select_options(parsed.base(), select)
        .into_iter()
        .find(|&option| option_selectedness(parsed.base(), option));
    for selectedcontent in targets {
        // https://dom.spec.whatwg.org/#concept-node-replace-all
        let children =
            option.map_or_else(Vec::new, |option| cloned_option_contents(parsed, option));
        let iframes =
            crate::web_dom::insertion::replace_all_journaled(parsed, selectedcontent, children);
        debug_assert_eq!(iframes.len(), 0);
    }
}

// https://html.spec.whatwg.org/multipage/form-elements.html#the-selectedcontent-element
fn cloned_option_contents(parsed: &mut ParsedMut<'_>, option: NodeId) -> Vec<NodeId> {
    let base = parsed.base();
    let children: Vec<NodeId> = base
        .get_node(option)
        .map_or_else(Vec::new, |tree| tree.children_iter(base.tree()).collect());
    let mut clones = Vec::new();
    for child in children {
        if let Ok(cloned) = crate::web_dom::adoption::clone_within_document(
            &mut parsed.doc_mut(),
            child,
            crate::web_dom::adoption::CloneDepth::Deep,
        ) {
            clones.push(cloned);
        }
    }
    remove_unclonable(&mut parsed.doc_mut(), &clones);
    clones
}

// https://dom.spec.whatwg.org/#concept-node-remove
fn remove_unclonable(doc: &mut crate::documents::BlitzDocMut<'_>, roots: &[NodeId]) {
    let mut doomed = Vec::new();
    let mut stack: Vec<NodeId> = roots.iter().rev().copied().collect();
    while let Some(current) = stack.pop() {
        let base = doc.base();
        let Some(tree) = base.get_node(current) else {
            continue;
        };
        if let Some(element) = tree.data.downcast_element() {
            let local = element.name.local.as_str();
            let html = element.name.ns == html_namespace();
            let svg = element.name.ns.as_str() == "http://www.w3.org/2000/svg";
            if (html && matches!(local, "script" | "frame" | "iframe" | "embed" | "object"))
                || (svg && local == "script")
            {
                doomed.push(current);
            }
        }
        stack.extend(tree.children_iter(base.tree()).rev());
    }
    for doomed in doomed {
        doc.base_mut().mutate().remove_node(doomed);
    }
}
