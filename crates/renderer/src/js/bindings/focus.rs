use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use super::node::element::is_first_summary_child;
use super::{
    LegacyNullString, commit_user_change, events, host_node_id, owning_world, webdriver_element,
    webdriver_node, webdriver_node_reference, world, world_for_node, wrap_node,
};
use enumerated::Enumerated;

use blitz_dom::Dirtiness;
use markup5ever::{LocalName, Namespace, QualName};
use rquickjs::{Ctx, Exception, Function, Result, Value, prelude::This};

use crate::documents::{JournalEntry, SelectionDirection};
use crate::dom::input::InputType;
use crate::dom::range::{BoundaryPoint, RangeState};
use crate::dom::tree::{
    BlitzId, NodeId, attr, form_owner_of, html_namespace, is_connected, shadow_root_host,
};
use crate::js::World;
use crate::js::world::EventTargetKey;
use crate::protocol::FrameId;

// https://html.spec.whatwg.org/multipage/dom.html#node-remove-focus-fixup
pub(crate) fn fixup_focus_after_removal(ctx: &Ctx<'_>, removed: NodeId) -> Result<()> {
    let world = world_for_node(ctx, removed)?;
    let document = removed.document_id();
    let Some(active) = world.borrow().active_element(document) else {
        return Ok(());
    };
    let inside = world.borrow().document(removed).is_some_and(|parsed| {
        is_shadow_including_inclusive_ancestor(&parsed.document.base, removed.node, active.node)
    });
    if inside {
        world.borrow_mut().set_active_element(document, None);
    }
    Ok(())
}

// https://dom.spec.whatwg.org/#concept-shadow-including-inclusive-ancestor
fn is_shadow_including_inclusive_ancestor(
    base: &blitz_dom::BaseDocument,
    ancestor: BlitzId,
    node: BlitzId,
) -> bool {
    let mut cursor = Some(node);
    while let Some(current) = cursor {
        if current == ancestor {
            return true;
        }
        cursor = shadow_root_host(base, current)
            .or_else(|| base.get_node(current).and_then(|node| node.parent));
    }
    false
}

// https://dom.spec.whatwg.org/#concept-tree-root
fn tree_root(base: &blitz_dom::BaseDocument, node: BlitzId) -> BlitzId {
    let mut root = node;
    while let Some(parent) = base.get_node(root).and_then(|node| node.parent) {
        root = parent;
    }
    root
}

// https://dom.spec.whatwg.org/#retarget
fn retarget(base: &blitz_dom::BaseDocument, node: BlitzId, against: BlitzId) -> BlitzId {
    let mut current = node;
    loop {
        let root = tree_root(base, current);
        match shadow_root_host(base, root) {
            Some(host) if !is_shadow_including_inclusive_ancestor(base, root, against) => {
                current = host;
            }
            _ => return current,
        }
    }
}

// https://html.spec.whatwg.org/multipage/interaction.html#dom-documentorshadowroot-activeelement
pub(crate) fn retargeted_focus(
    base: &blitz_dom::BaseDocument,
    focused: BlitzId,
    tree: BlitzId,
) -> Option<BlitzId> {
    let candidate = retarget(base, focused, tree);
    (tree_root(base, candidate) == tree).then_some(candidate)
}

// https://html.spec.whatwg.org/multipage/form-control-infrastructure.html#concept-fe-disabled — a disabled fieldset, optgroup or option is no form control
pub(crate) fn is_disabled_form_control(base: &blitz_dom::BaseDocument, node: BlitzId) -> bool {
    base.actually_disabled(node)
        && !matches!(
            node_local_name(base, node).as_deref(),
            Some("fieldset" | "optgroup" | "option")
        )
}

// https://html.spec.whatwg.org/multipage/interaction.html#focusable-area
pub(crate) fn is_focusable(ctx: &Ctx<'_>, node: NodeId) -> Result<bool> {
    let world = world_for_node(ctx, node)?;
    let world = world.borrow();
    let Some(parsed) = world.document(node) else {
        return Ok(false);
    };
    Ok(is_focusable_in(&parsed.document.base, node.node))
}

pub(crate) fn is_focusable_in(base: &blitz_dom::BaseDocument, node: BlitzId) -> bool {
    let Some(tree) = base.get_node(node) else {
        return false;
    };
    let Some(element) = tree.data.downcast_element() else {
        return false;
    };
    if !is_connected(base, node)
        || base.actually_disabled(node)
        || delegating_shadow_root(base, node).is_some()
    {
        return false;
    }
    // https://html.spec.whatwg.org/multipage/interaction.html#focusable-area
    if !is_rendered(base, node) {
        return false;
    }
    // https://html.spec.whatwg.org/multipage/interaction.html#attr-tabindex
    if attr(base, node, "tabindex")
        .is_some_and(|value| crate::dom::parse::parse_integer(value).is_some())
    {
        return true;
    }
    if element.name.ns != html_namespace() {
        return false;
    }
    // https://html.spec.whatwg.org/multipage/interaction.html#contenteditable
    if attr(base, node, "contenteditable").is_some_and(|value| {
        value.is_empty()
            || value.eq_ignore_ascii_case("true")
            || value.eq_ignore_ascii_case("plaintext-only")
    }) {
        return true;
    }
    match element.name.local.as_str() {
        "input" => !is_hidden_input(base, node),
        "a" => attr(base, node, "href").is_some(),
        "button" | "select" | "textarea" => true,
        "summary" => tree
            .parent
            .is_some_and(|parent| is_first_summary_child(base, parent, node)),
        _ => false,
    }
}

// https://drafts.csswg.org/css-display-3/#valdef-display-none
fn is_rendered(base: &blitz_dom::BaseDocument, node: BlitzId) -> bool {
    let mut cursor = Some(node);
    while let Some(current) = cursor {
        let display = base.resolved_style_value(current, "display");
        if display.eq_ignore_ascii_case("none") {
            return false;
        }
        cursor = base.get_node(current).and_then(|tree| tree.parent);
    }
    true
}

fn is_hidden_input(base: &blitz_dom::BaseDocument, node: BlitzId) -> bool {
    attr(base, node, "type").is_some_and(|kind| kind.eq_ignore_ascii_case("hidden"))
}

fn node_local_name(base: &blitz_dom::BaseDocument, node: BlitzId) -> Option<String> {
    base.get_node(node)
        .and_then(|tree| tree.data.downcast_element())
        .and_then(|element| {
            (element.name.ns == html_namespace()).then(|| element.name.local.to_string())
        })
}

fn write_attr(parsed: &mut crate::Parsed, node: NodeId, local: &str, value: Option<&str>) {
    let (name, old_value) = {
        let base = &parsed.document.base;
        let Some(tree) = base.get_node(node.node) else {
            return;
        };
        let Some(element) = tree.data.downcast_element() else {
            return;
        };
        let name = element
            .attrs
            .iter()
            .find(|attribute| attribute.name.local.as_str() == local)
            .map_or_else(
                || QualName::new(None, Namespace::from(""), LocalName::from(local)),
                |attribute| attribute.name.clone(),
            );
        (name, attr(base, node.node, local).map(str::to_owned))
    };
    if old_value.as_deref() == value {
        return;
    }
    match value {
        Some(value) => {
            parsed
                .document
                .base
                .mutate()
                .set_attribute(node.node, name, value);
        }
        None => {
            parsed
                .document
                .base
                .mutate()
                .clear_attribute(node.node, name);
        }
    }
    parsed.document.record(JournalEntry::Attributes {
        target: node,
        name: local.to_owned(),
        namespace: String::new(),
        old_value,
    });
}

// https://html.spec.whatwg.org/multipage/input.html#radio-button-group
fn radio_group_checked(
    base: &blitz_dom::BaseDocument,
    document: u32,
    node: BlitzId,
) -> Option<NodeId> {
    if checkedness(base, node) {
        return Some(NodeId { document, node });
    }
    let name = attr(base, node, "name").unwrap_or_default();
    crate::dom::forms::radio_group_members(base, document, name, node)
        .into_iter()
        .find(|member| checkedness(base, member.node))
}

// https://html.spec.whatwg.org/multipage/input.html#concept-input-checked
fn checkedness(base: &blitz_dom::BaseDocument, node: BlitzId) -> bool {
    base.get_node(node)
        .and_then(|target| target.data.downcast_element())
        .is_some_and(blitz_dom::ElementData::checkedness)
}

// https://html.spec.whatwg.org/multipage/input.html#dom-input-indeterminate
fn indeterminate(base: &blitz_dom::BaseDocument, node: BlitzId) -> bool {
    base.get_node(node)
        .and_then(|target| target.data.downcast_element())
        .is_some_and(|element| {
            element
                .form_state()
                .is_some_and(blitz_dom::FormControlState::indeterminate)
        })
}

// https://dom.spec.whatwg.org/#concept-event-dispatch
pub(crate) fn activation_target(
    ctx: &Ctx<'_>,
    target: NodeId,
    bubbles: bool,
) -> Result<Option<NodeId>> {
    let world = world_for_node(ctx, target)?;
    let world = world.borrow();
    let Some(parsed) = world.document(target) else {
        return Ok(None);
    };
    let base = &parsed.document.base;
    let mut cursor = Some(target.node);
    while let Some(current) = cursor {
        if has_activation(base, current) {
            return Ok(Some(NodeId {
                document: target.document,
                node: current,
            }));
        }
        if !bubbles {
            break;
        }
        cursor = base.get_node(current).and_then(|node| node.parent);
    }
    Ok(None)
}

fn has_activation(base: &blitz_dom::BaseDocument, node: BlitzId) -> bool {
    let Some(tree) = base.get_node(node) else {
        return false;
    };
    let Some(element) = tree.data.downcast_element() else {
        return false;
    };
    // https://svgwg.org/svg2-draft/interact.html#SVGLinkElementEventHandling
    let svg_anchor =
        element.name.ns == crate::dom::tree::svg_namespace() && element.name.local.as_str() == "a";
    if element.name.ns != html_namespace() && !svg_anchor {
        return false;
    }
    match element.name.local.as_str() {
        "input" => matches!(
            crate::dom::input::input_type(base, node),
            Some(
                InputType::Submit
                    | InputType::Image
                    | InputType::Reset
                    | InputType::Checkbox
                    | InputType::Radio
                    | InputType::Color
                    | InputType::Date
                    | InputType::DatetimeLocal
                    | InputType::File
                    | InputType::Month
                    | InputType::Time
                    | InputType::Week
            )
        ),
        "button" | "label" => true,
        "a" | "area" => attr(base, node, "href").is_some(),
        // https://html.spec.whatwg.org/multipage/interactive-elements.html#the-summary-element:activation-behavior
        "summary" => base
            .get_node(node)
            .and_then(|tree| tree.parent)
            .is_some_and(|parent| is_first_summary_child(base, parent, node)),
        _ => false,
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SelectionOnFocus {
    StartOfEditingHost,
    Unchanged,
}

pub(crate) fn focus_node(ctx: &Ctx<'_>, target: NodeId) -> Result<()> {
    update_focus(ctx, target, SelectionOnFocus::StartOfEditingHost)
}

// https://html.spec.whatwg.org/multipage/interaction.html#focus-update-steps
fn update_focus(ctx: &Ctx<'_>, target: NodeId, selection: SelectionOnFocus) -> Result<()> {
    let node = focusable_area_of(ctx, target)?.unwrap_or(target);
    if is_focusable(ctx, node)? {
        focus_frame_of(ctx, node)?;
    }
    let world = world_for_node(ctx, node)?;
    let document = node.document_id();
    let previous = world.borrow().active_element(document);
    if previous == Some(node) {
        return Ok(());
    }
    // https://html.spec.whatwg.org/multipage/interaction.html#focus-update-steps
    world.borrow_mut().set_active_element(document, None);
    if let Some(previous) = previous {
        commit_user_change(ctx, previous)?;
        events::fire_trusted_focus(
            ctx,
            EventTargetKey::Node(previous),
            "blur",
            false,
            Some(node),
        )?;
        if world.borrow().active_element(document).is_some() {
            events::fire_trusted_focus(
                ctx,
                EventTargetKey::Node(previous),
                "focusout",
                true,
                Some(node),
            )?;
            return Ok(());
        }
        events::fire_trusted_focus(
            ctx,
            EventTargetKey::Node(previous),
            "focusout",
            true,
            Some(node),
        )?;
    }
    if !is_focusable(ctx, node)? {
        return Ok(());
    }
    world.borrow_mut().set_active_element(document, Some(node));
    world
        .borrow()
        .with_control_mut(node, |control| control.value_before_user_edit = None);
    // https://w3c.github.io/uievents/#event-type-focus — as in Chromium, the selection is in place when the event runs
    if selection == SelectionOnFocus::StartOfEditingHost {
        select_start_of_editing_host(ctx, node)?;
    }
    events::fire_trusted_focus(ctx, EventTargetKey::Node(node), "focus", false, previous)?;
    events::fire_trusted_focus(ctx, EventTargetKey::Node(node), "focusin", true, previous)?;
    Ok(())
}

// https://html.spec.whatwg.org/multipage/interaction.html#dom-blur
pub(crate) fn blur_node(ctx: &Ctx<'_>, target: NodeId) -> Result<()> {
    let world = world_for_node(ctx, target)?;
    // https://html.spec.whatwg.org/multipage/interaction.html#unfocusing-steps — a navigable container gives the focus back to its own document
    let holding = {
        let world = world.borrow();
        world
            .frame_for_container(target)
            .filter(|child| world.focus_chain_includes(*child))
            .and(world.frame())
    };
    if let Some(parent) = holding {
        return focus_frame(ctx, &world, parent);
    }
    let document = target.document_id();
    let Some(node) = world.borrow().active_element(document) else {
        return Ok(());
    };
    let delegated = world.borrow().document(target).is_some_and(|parsed| {
        let base = &parsed.document.base;
        delegating_shadow_root(base, target.node)
            .is_some_and(|shadow| is_shadow_including_inclusive_ancestor(base, shadow, node.node))
    });
    if node != target && !delegated {
        return Ok(());
    }
    world.borrow_mut().set_active_element(document, None);
    commit_user_change(ctx, node)?;
    events::fire_trusted_focus(ctx, EventTargetKey::Node(node), "blur", false, None)?;
    events::fire_trusted_focus(ctx, EventTargetKey::Node(node), "focusout", true, None)?;
    Ok(())
}

enum MouseFocus {
    Area(BlitzId),
    NavigableContainer(BlitzId),
    Viewport,
}

// https://html.spec.whatwg.org/multipage/interaction.html#dom-focus — as in Chromium, focusing an editing host that does not hold the selection puts the caret at its start
fn select_start_of_editing_host(ctx: &Ctx<'_>, node: NodeId) -> Result<()> {
    let world = world_for_node(ctx, node)?;
    {
        let world = world.borrow();
        let Some(mut parsed) = world.document_mut(node) else {
            return Ok(());
        };
        let base = &parsed.document.base;
        if attr(base, node.node, "contenteditable").is_none()
            || !crate::dom::accessibility::is_editing_host(base, node.node)
        {
            return Ok(());
        }
        let held = parsed
            .document
            .document_selection()
            .and_then(|selection| parsed.document.side.ranges.get(selection.range_slot))
            .is_some_and(|range| {
                is_shadow_including_inclusive_ancestor(base, node.node, range.start.node.node)
            });
        if held {
            return Ok(());
        }
        let start = BoundaryPoint {
            node: NodeId {
                document: node.document,
                node: first_caret_container(base, node.node),
            },
            offset: 0,
        };
        parsed.document.set_document_selection_range(
            RangeState {
                start,
                end: start,
                attr: None,
            },
            SelectionDirection::Directionless,
        );
    }
    world
        .borrow_mut()
        .handles
        .caches
        .selection_range
        .remove(&node.document);
    Ok(())
}

// https://w3c.github.io/editing/docs/execCommand/#editing-host — the first position that shows a caret: the leading text, else inside the leading element that can hold one
fn first_caret_container(base: &blitz_dom::BaseDocument, host: BlitzId) -> BlitzId {
    let mut container = host;
    loop {
        let first = base.get_node(container).and_then(|node| {
            node.children_iter(base.tree()).find(|child| {
                base.get_node(*child)
                    .is_some_and(|child| match &child.data {
                        blitz_dom::NodeData::Text(text) => {
                            !text.content.as_lossy_str().trim_ascii().is_empty()
                        }
                        blitz_dom::NodeData::Element(_) => true,
                        _ => false,
                    })
            })
        });
        let Some(first) = first else {
            return container;
        };
        let Some(element) = base.get_node(first).and_then(|node| node.element_data()) else {
            return first;
        };
        // https://html.spec.whatwg.org/multipage/syntax.html#void-elements
        let holds_no_caret = matches!(
            element.name.local.as_str(),
            "br" | "img" | "input" | "hr" | "textarea" | "select" | "button" | "iframe" | "video"
        ) || attr(base, first, "contenteditable") == Some("false");
        if holds_no_caret {
            return container;
        }
        container = first;
    }
}

// https://w3c.github.io/uievents/#event-type-mousedown
// https://html.spec.whatwg.org/multipage/interaction.html#focusable-area
fn mouse_focus_of(
    base: &blitz_dom::BaseDocument,
    target: BlitzId,
    focused: Option<BlitzId>,
) -> MouseFocus {
    let mut cursor = Some(target);
    while let Some(current) = cursor {
        if delegating_shadow_root(base, current).is_some() {
            return focusable_area(base, current, focused)
                .map_or(MouseFocus::Viewport, MouseFocus::Area);
        }
        if matches!(
            node_local_name(base, current).as_deref(),
            Some("iframe" | "frame")
        ) {
            return MouseFocus::NavigableContainer(current);
        }
        if is_focusable_in(base, current) {
            return MouseFocus::Area(current);
        }
        cursor = base
            .get_node(current)
            .and_then(|node| node.flat_parent(base.tree()));
    }
    MouseFocus::Viewport
}

fn delegating_shadow_root(base: &blitz_dom::BaseDocument, node: BlitzId) -> Option<BlitzId> {
    let shadow = base.get_node(node)?.element_data()?.shadow_root()?;
    matches!(
        &base.get_node(shadow)?.data,
        blitz_dom::NodeData::ShadowRoot { init, .. } if init.delegates_focus
    )
    .then_some(shadow)
}

// https://html.spec.whatwg.org/multipage/interaction.html#get-the-focusable-area
pub(crate) fn focusable_area(
    base: &blitz_dom::BaseDocument,
    target: BlitzId,
    focused: Option<BlitzId>,
) -> Option<BlitzId> {
    if delegating_shadow_root(base, target).is_none() {
        return is_focusable_in(base, target).then_some(target);
    }
    focused
        .filter(|focused| is_shadow_including_inclusive_ancestor(base, target, *focused))
        .or_else(|| focus_delegate(base, target))
}

pub(crate) fn focusable_area_of(ctx: &Ctx<'_>, target: NodeId) -> Result<Option<NodeId>> {
    let world = world_for_node(ctx, target)?;
    let world = world.borrow();
    let focused = world.active_element(target.document_id());
    let Some(parsed) = world.document(target) else {
        return Ok(None);
    };
    Ok(focusable_area(
        &parsed.document.base,
        target.node,
        focused.map(|focused| focused.node),
    )
    .map(|node| NodeId {
        document: target.document,
        node,
    }))
}

// https://html.spec.whatwg.org/multipage/interaction.html#focus-delegate
fn focus_delegate(base: &blitz_dom::BaseDocument, target: BlitzId) -> Option<BlitzId> {
    let root = delegating_shadow_root(base, target)?;
    let mut descendants = Vec::new();
    let mut stack = vec![root];
    while let Some(current) = stack.pop() {
        if current != root {
            descendants.push(current);
        }
        if let Some(node) = base.get_node(current) {
            stack.extend(node.children_iter(base.tree()).rev());
        }
    }
    let area = |node: BlitzId| focusable_area(base, node, None);
    // https://html.spec.whatwg.org/multipage/interaction.html#autofocus-delegate
    descendants
        .iter()
        .filter(|node| attr(base, **node, "autofocus").is_some())
        .find_map(|node| area(*node))
        .or_else(|| descendants.iter().find_map(|node| area(*node)))
}

// https://html.spec.whatwg.org/multipage/interaction.html#focus-update-steps — the focused area chain runs through the navigable containers, so moving it between frames unfocuses the old chain
pub(crate) fn focus_frame(ctx: &Ctx<'_>, world: &Rc<RefCell<World>>, frame: FrameId) -> Result<()> {
    let (current, old_chain, new_chain) = {
        let world = world.borrow();
        let current = world.focused_frame_from(FrameId::MAIN);
        (
            current,
            world.frame_chain(current),
            world.frame_chain(frame),
        )
    };
    if current == frame {
        return Ok(());
    }
    let world_of = |frame| world.borrow().frame_world(frame);
    let area_of = |frame| world_of(frame).and_then(|world| world.borrow().focused_area());
    let set_area = |frame, area| {
        if let Some(world) = world_of(frame) {
            let document = world.borrow().main_document_id();
            if let Some(document) = document {
                world.borrow_mut().set_active_element(document, area);
            }
        }
    };
    if !new_chain.contains(&current)
        && let Some(area) = area_of(current)
    {
        blur_node(ctx, area)?;
    }
    if let Some(window) = world_of(current) {
        events::fire_trusted_window_focus(ctx, &window, "blur")?;
    }
    for left in old_chain.iter().rev() {
        if !new_chain.contains(left) {
            set_area(*left, None);
        }
    }
    for pair in new_chain.windows(2) {
        let container = world.borrow().frame_container(pair[1]);
        let previous = area_of(pair[0]);
        if previous == container {
            continue;
        }
        if let Some(previous) = previous
            && world.borrow().frame_for_container(previous).is_none()
        {
            blur_node(ctx, previous)?;
        }
        set_area(pair[0], container);
    }
    if area_of(frame).is_some_and(|area| world.borrow().frame_for_container(area).is_some()) {
        set_area(frame, None);
    }
    if let Some(window) = world_of(frame) {
        events::fire_trusted_window_focus(ctx, &window, "focus")?;
    }
    Ok(())
}

// https://html.spec.whatwg.org/multipage/interaction.html#get-the-focusable-area — a navigable container stands for its content navigable's document
pub(crate) fn focus_container(ctx: &Ctx<'_>, container: NodeId) -> Result<bool> {
    let world = world_for_node(ctx, container)?;
    let child = {
        let world = world.borrow();
        let rendered = world
            .document(container)
            .is_some_and(|parsed| is_rendered(&parsed.document.base, container.node));
        world.frame_for_container(container).filter(|_| rendered)
    };
    let Some(child) = child else {
        return Ok(false);
    };
    focus_frame(ctx, &world, child)?;
    Ok(true)
}

// https://html.spec.whatwg.org/multipage/interaction.html#focus-update-steps
fn focus_frame_of(ctx: &Ctx<'_>, node: NodeId) -> Result<()> {
    let world = world_for_node(ctx, node)?;
    let frame = {
        let world = world.borrow();
        if world.main_document_id() != Some(node.document) {
            return Ok(());
        }
        world.frame()
    };
    match frame {
        Some(frame) => focus_frame(ctx, &world, frame),
        None => Ok(()),
    }
}

// https://w3c.github.io/uievents/#event-type-mousedown
fn mouse_focus<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<()> {
    let Some(node) = host_node_id(&ctx, &element) else {
        return Ok(());
    };
    focus_frame_of(&ctx, node)?;
    let world = world_for_node(&ctx, node)?;
    let document = node.document_id();
    let active = world.borrow().active_element(document);
    let focus = {
        let world = world.borrow();
        let Some(parsed) = world.document(node) else {
            return Ok(());
        };
        mouse_focus_of(
            &parsed.document.base,
            node.node,
            active.map(|active| active.node),
        )
    };
    match focus {
        MouseFocus::Area(area) => update_focus(
            &ctx,
            NodeId {
                document,
                node: area,
            },
            SelectionOnFocus::Unchanged,
        ),
        MouseFocus::NavigableContainer(container) => {
            let container = NodeId {
                document,
                node: container,
            };
            let child = world.borrow().frame_for_container(container);
            if let Some(child) = child {
                return focus_frame(&ctx, &world, child);
            }
            if active == Some(container) {
                return Ok(());
            }
            if let Some(active) = active {
                blur_node(&ctx, active)?;
            }
            world
                .borrow_mut()
                .set_active_element(document, Some(container));
            Ok(())
        }
        MouseFocus::Viewport => match active {
            Some(active) => blur_node(&ctx, active),
            None => Ok(()),
        },
    }
}

// https://html.spec.whatwg.org/multipage/interaction.html#focusing-steps
fn focus_if_focusable<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<bool> {
    let Some(node) = host_node_id(&ctx, &element) else {
        return Ok(false);
    };
    if focusable_area_of(&ctx, node)?.is_none() {
        return Ok(false);
    }
    focus_node(&ctx, node)?;
    Ok(true)
}

// https://html.spec.whatwg.org/multipage/interaction.html#focused-area-of-the-document
fn focused_element<'js>(ctx: Ctx<'js>, document: Value<'js>) -> Result<Value<'js>> {
    let Some(document) = host_node_id(&ctx, &document) else {
        return Ok(Value::new_null(ctx));
    };
    let world = world(&ctx)?;
    let focused = world.borrow().active_element(document.document_id());
    if let Some(node) = focused
        && world
            .borrow()
            .document(node)
            .is_some_and(|parsed| is_connected(&parsed.document.base, node.node))
    {
        return wrap_node(&ctx, node);
    }
    super::node::document::body_or_document_element(&ctx, document)
}

// https://html.spec.whatwg.org/multipage/interaction.html#activation
fn arm_key_press<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<()> {
    let Some(node) = host_node_id(&ctx, &element) else {
        return Ok(());
    };
    let world = world_for_node(&ctx, node)?;
    if let Some(mut parsed) = world.borrow().document_mut(node) {
        parsed.document.arm_key_press(node.node);
    }
    Ok(())
}

// https://html.spec.whatwg.org/multipage/interaction.html#activation
fn take_key_press<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<bool> {
    let Some(node) = host_node_id(&ctx, &element) else {
        return Ok(false);
    };
    let world = world_for_node(&ctx, node)?;
    let world = world.borrow();
    Ok(world
        .document_mut(node)
        .is_some_and(|mut parsed| parsed.document.take_key_press() == Some(node.node)))
}

// https://dom.spec.whatwg.org/#connected
fn node_is_connected<'js>(ctx: Ctx<'js>, element: Value<'js>) -> bool {
    let Some(node) = host_node_id(&ctx, &element) else {
        return false;
    };
    owning_world(&ctx, node).is_some_and(|world| {
        world
            .borrow()
            .document(node)
            .is_some_and(|parsed| is_connected(&parsed.document.base, node.node))
    })
}

// https://drafts.csswg.org/css-scoping-1/#flat-tree
fn flat_parent<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<Value<'js>> {
    let Some(node) = host_node_id(&ctx, &element) else {
        return Ok(Value::new_null(ctx));
    };
    let world = world_for_node(&ctx, node)?;
    let parent = world.borrow().document(node).and_then(|parsed| {
        let base = &parsed.document.base;
        base.get_node(node.node)
            .and_then(|n| n.flat_parent(base.tree()))
    });
    match parent {
        Some(parent) => wrap_node(
            &ctx,
            NodeId {
                document: node.document,
                node: parent,
            },
        ),
        None => Ok(Value::new_null(ctx)),
    }
}

// https://html.spec.whatwg.org/multipage/interaction.html#dom-click
pub(crate) fn element_click(ctx: &Ctx<'_>, node: NodeId) -> Result<()> {
    let world = world_for_node(ctx, node)?;
    {
        let world = world.borrow();
        let Some(parsed) = world.document(node) else {
            return Ok(());
        };
        if is_disabled_form_control(&parsed.document.base, node.node)
            || world.click_in_progress(node)
        {
            return Ok(());
        }
    }
    world.borrow_mut().set_click_in_progress(node, true);
    let result = (|| {
        // https://html.spec.whatwg.org/multipage/input.html#the-input-element:legacy-pre-activation-behavior
        let previous = legacy_pre_activation(ctx, node)?;
        let event = events::synthetic_click_event(ctx)?;
        let not_canceled = events::dispatch_event(ctx, EventTargetKey::Node(node), &event)?;
        if not_canceled {
            complete_activation(ctx, node, &previous, node)?;
        } else {
            legacy_canceled_activation(ctx, node, &previous)?;
        }
        Ok(())
    })();
    world.borrow_mut().set_click_in_progress(node, false);
    result
}

pub(crate) enum PreActivation {
    None,
    Checkbox { checked: bool, indeterminate: bool },
    Radio(Option<NodeId>),
}

// https://html.spec.whatwg.org/multipage/input.html#concept-input-checked-dirty
pub(crate) fn legacy_pre_activation(ctx: &Ctx<'_>, node: NodeId) -> Result<PreActivation> {
    let world = world_for_node(ctx, node)?;
    let world = world.borrow();
    let Some(mut parsed) = world.document_mut(node) else {
        return Ok(PreActivation::None);
    };
    let type_attr = {
        let base = &parsed.document.base;
        let Some(tree) = base.get_node(node.node) else {
            return Ok(PreActivation::None);
        };
        let Some(element) = tree.data.downcast_element() else {
            return Ok(PreActivation::None);
        };
        if element.name.ns != html_namespace() || element.name.local.as_str() != "input" {
            return Ok(PreActivation::None);
        }
        crate::dom::input::input_type(base, node.node).unwrap_or(InputType::Text)
    };
    Ok(match type_attr {
        InputType::Checkbox => {
            let checked = checkedness(&parsed.document.base, node.node);
            let indeterminate = indeterminate(&parsed.document.base, node.node);
            let previous = PreActivation::Checkbox {
                checked,
                indeterminate,
            };
            let mut mutator = parsed.document.base.mutate();
            mutator.set_checkedness(node.node, !checked, Dirtiness::Set);
            // https://html.spec.whatwg.org/multipage/input.html#checkbox-state-(type=checkbox
            mutator.set_indeterminate(node.node, false);
            previous
        }
        InputType::Radio => {
            // https://html.spec.whatwg.org/multipage/input.html#radio-button-state-(type=radio
            if checkedness(&parsed.document.base, node.node) {
                PreActivation::None
            } else {
                let previous = radio_group_checked(&parsed.document.base, node.document, node.node);
                let name = attr(&parsed.document.base, node.node, "name").unwrap_or_default();
                let members = crate::dom::forms::radio_group_members(
                    &parsed.document.base,
                    node.document,
                    name,
                    node.node,
                );
                let mut mutator = parsed.document.base.mutate();
                for member in members {
                    mutator.set_checkedness(member.node, false, Dirtiness::Keep);
                }
                mutator.set_checkedness(node.node, true, Dirtiness::Set);
                mutator.set_indeterminate(node.node, false);
                PreActivation::Radio(previous)
            }
        }
        _ => PreActivation::None,
    })
}

pub(crate) fn legacy_canceled_activation(
    ctx: &Ctx<'_>,
    node: NodeId,
    previous: &PreActivation,
) -> Result<()> {
    let world = world_for_node(ctx, node)?;
    let world = world.borrow();
    let Some(mut parsed) = world.document_mut(node) else {
        return Ok(());
    };
    match previous {
        PreActivation::Checkbox {
            checked,
            indeterminate,
        } => {
            let mut mutator = parsed.document.base.mutate();
            mutator.set_checkedness(node.node, *checked, Dirtiness::Set);
            // https://html.spec.whatwg.org/multipage/input.html#canceled-activation-steps
            mutator.set_indeterminate(node.node, *indeterminate);
        }
        PreActivation::Radio(Some(other)) => {
            let mut mutator = parsed.document.base.mutate();
            mutator.set_checkedness(node.node, false, Dirtiness::Set);
            mutator.set_checkedness(other.node, true, Dirtiness::Keep);
        }
        PreActivation::Radio(None) => {
            parsed
                .document
                .base
                .mutate()
                .set_checkedness(node.node, false, Dirtiness::Set);
        }
        PreActivation::None => {}
    }
    Ok(())
}

pub(crate) fn complete_activation(
    ctx: &Ctx<'_>,
    node: NodeId,
    previous: &PreActivation,
    event_target: NodeId,
) -> Result<()> {
    // https://html.spec.whatwg.org/multipage/input.html#the-input-element:activation-behavior
    let still_checkable = {
        let world = world_for_node(ctx, node)?;
        let world = world.borrow();
        world.document(node).is_some_and(|parsed| {
            matches!(
                crate::dom::input::input_type(&parsed.document.base, node.node),
                Some(InputType::Checkbox | InputType::Radio)
            )
        })
    };
    if still_checkable
        && matches!(
            previous,
            PreActivation::Checkbox { .. } | PreActivation::Radio(_)
        )
    {
        fire_checkable_events(ctx, node)
    } else {
        run_activation(ctx, node, event_target)
    }
}

fn fire_checkable_events(ctx: &Ctx<'_>, node: NodeId) -> Result<()> {
    // https://html.spec.whatwg.org/multipage/input.html#checkbox-state-(type=checkbox
    let connected = world_for_node(ctx, node)?
        .borrow()
        .document(node)
        .is_some_and(|parsed| crate::dom::tree::is_connected(&parsed.document.base, node.node));
    if !connected {
        return Ok(());
    }
    events::fire_trusted_composed(ctx, EventTargetKey::Node(node), "input", true, false)?;
    events::fire_trusted(ctx, EventTargetKey::Node(node), "change", true, false)?;
    Ok(())
}

enum Activation {
    None,
    Submit,
    Reset,
    ToggleCheckedness,
    // https://html.spec.whatwg.org/multipage/text-level-semantics.html#the-a-element:activation-behaviour
    Link,
    // https://html.spec.whatwg.org/multipage/forms.html#the-label-element:activation-behavior
    Label,
    // https://html.spec.whatwg.org/multipage/interactive-elements.html#the-summary-element:activation-behavior
    Summary,
    // https://html.spec.whatwg.org/multipage/input.html#file-upload-state-(type=file)
    FilePicker,
}

// https://html.spec.whatwg.org/multipage/input.html#checkbox-state-(type=checkbox
fn toggle_checkedness(ctx: &Ctx<'_>, node: NodeId) -> Result<()> {
    let world = world_for_node(ctx, node)?;
    let changed = {
        let world = world.borrow();
        let Some(mut parsed) = world.document_mut(node) else {
            return Ok(());
        };
        let type_attr = {
            let base = &parsed.document.base;
            let Some(tree) = base.get_node(node.node) else {
                return Ok(());
            };
            let Some(element) = tree.data.downcast_element() else {
                return Ok(());
            };
            if element.name.ns != html_namespace() || element.name.local.as_str() != "input" {
                return Ok(());
            }
            crate::dom::input::input_type(base, node.node).unwrap_or(InputType::Text)
        };
        match type_attr {
            InputType::Checkbox => {
                let checked = checkedness(&parsed.document.base, node.node);
                let mut mutator = parsed.document.base.mutate();
                mutator.set_checkedness(node.node, !checked, Dirtiness::Set);
                mutator.set_indeterminate(node.node, false);
                true
            }
            InputType::Radio => {
                if checkedness(&parsed.document.base, node.node) {
                    false
                } else {
                    // https://html.spec.whatwg.org/multipage/input.html#radio-button-state
                    let name = attr(&parsed.document.base, node.node, "name")
                        .unwrap_or_default()
                        .to_owned();
                    let members = crate::dom::forms::radio_group_members(
                        &parsed.document.base,
                        node.document,
                        &name,
                        node.node,
                    );
                    let mut mutator = parsed.document.base.mutate();
                    for member in members {
                        mutator.set_checkedness(member.node, false, Dirtiness::Keep);
                    }
                    mutator.set_checkedness(node.node, true, Dirtiness::Set);
                    mutator.set_indeterminate(node.node, false);
                    true
                }
            }
            _ => false,
        }
    };
    if changed {
        fire_checkable_events(ctx, node)?;
    }
    Ok(())
}

// https://html.spec.whatwg.org/multipage/links.html#cannot-navigate
pub(super) fn cannot_navigate(world: &World, node: NodeId) -> bool {
    if !world.is_main_document(node) {
        return true;
    }
    let Some(parsed) = world.document(node) else {
        return true;
    };
    let base = &parsed.document.base;
    let anchor = node_local_name(base, node.node).as_deref() == Some("a");
    !anchor && !is_connected(base, node.node)
}

// https://html.spec.whatwg.org/multipage/links.html#hyperlink-referrer-policy
fn hyperlink_referrer_policy(
    base: &blitz_dom::BaseDocument,
    node: BlitzId,
) -> Option<net::ReferrerPolicy> {
    if attr(base, node, "rel")
        .unwrap_or_default()
        .split_ascii_whitespace()
        .any(|token| token.eq_ignore_ascii_case("noreferrer"))
    {
        return Some(net::ReferrerPolicy::NoReferrer);
    }
    attr(base, node, "referrerpolicy").and_then(net::ReferrerPolicy::parse)
}

// https://html.spec.whatwg.org/multipage/forms.html#the-label-element:activation-behavior
fn run_label_activation(ctx: &Ctx<'_>, label: NodeId, event_target: NodeId) -> Result<()> {
    let world = world_for_node(ctx, label)?;
    {
        let world = world.borrow();
        let Some(parsed) = world.document(label) else {
            return Ok(());
        };
        let base = &parsed.document.base;
        let mut cursor = Some(event_target.node);
        while let Some(current) = cursor {
            if current == label.node {
                break;
            }
            if is_interactive_content(base, current) {
                return Ok(());
            }
            cursor = base.get_node(current).and_then(|target| target.parent);
        }
    }
    // https://html.spec.whatwg.org/multipage/forms.html#dom-label-control
    let label_value = wrap_node(ctx, label)?;
    let Some(label_object) = label_value.as_object() else {
        return Ok(());
    };
    let control: Value<'_> = label_object.get("control")?;
    if let Some(control) = host_node_id(ctx, &control) {
        let inside_control = {
            let world = world_for_node(ctx, label)?;
            let world = world.borrow();
            let Some(parsed) = world.document(label) else {
                return Ok(());
            };
            let base = &parsed.document.base;
            let mut cursor = Some(event_target.node);
            let mut inside = false;
            while let Some(current) = cursor {
                if current == control.node {
                    inside = true;
                    break;
                }
                if current == label.node {
                    break;
                }
                cursor = base.get_node(current).and_then(|target| target.parent);
            }
            inside
        };
        if !inside_control {
            // https://html.spec.whatwg.org/multipage/forms.html#the-label-element:activation-behavior — UA-defined: Chromium and Firefox focus the control before they click it
            if is_focusable(ctx, control)? {
                focus_node(ctx, control)?;
            }
            element_click(ctx, control)?;
        }
    }
    Ok(())
}

// https://html.spec.whatwg.org/multipage/interactive-elements.html#the-summary-element:activation-behavior
fn toggle_details(ctx: &Ctx<'_>, summary: NodeId) -> Result<()> {
    let world = world_for_node(ctx, summary)?;
    let details = {
        let world = world.borrow();
        let Some(parsed) = world.document(summary) else {
            return Ok(());
        };
        let base = &parsed.document.base;
        let Some(parent) = base.get_node(summary.node).and_then(|tree| tree.parent) else {
            return Ok(());
        };
        if !is_first_summary_child(base, parent, summary.node) {
            return Ok(());
        }
        NodeId {
            document: summary.document,
            node: parent,
        }
    };
    let open = world
        .borrow()
        .document(details)
        .is_some_and(|parsed| attr(&parsed.document.base, details.node, "open").is_some());
    if open {
        super::remove_attribute_sync(ctx, details, "", "open", false)?;
    } else {
        super::set_attribute_sync(ctx, details, "open", "")?;
    }
    Ok(())
}

// https://html.spec.whatwg.org/multipage/dom.html#interactive-content
fn is_interactive_content(base: &blitz_dom::BaseDocument, node: BlitzId) -> bool {
    let Some(target) = base.get_node(node) else {
        return false;
    };
    let Some(element) = target.data.downcast_element() else {
        return false;
    };
    if element.name.ns != html_namespace() {
        return false;
    }
    match element.name.local.as_str() {
        "a" => attr(base, node, "href").is_some(),
        "audio" | "video" => attr(base, node, "controls").is_some(),
        "button" | "details" | "iframe" | "embed" | "select" | "textarea" => true,
        "input" => {
            crate::dom::input::input_type(base, node) != Some(crate::dom::input::InputType::Hidden)
        }
        "img" => attr(base, node, "usemap").is_some(),
        _ => false,
    }
}

// https://html.spec.whatwg.org/multipage/form-elements.html#the-button-element:activation-behavior
fn activation_behavior(world: &World, node: NodeId) -> Option<(Activation, Option<NodeId>, bool)> {
    let parsed = world.document(node)?;
    let base = &parsed.document.base;
    let tree = base.get_node(node.node)?;
    let element = tree.data.downcast_element()?;
    // https://svgwg.org/svg2-draft/interact.html#SVGLinkElementEventHandling
    let svg_anchor =
        element.name.ns == crate::dom::tree::svg_namespace() && element.name.local.as_str() == "a";
    if element.name.ns != html_namespace() && !svg_anchor {
        return None;
    }
    let mut consumes_activation = false;
    let activation = match element.name.local.as_str() {
        "input" => {
            let kind = crate::dom::input::input_type(base, node.node).unwrap_or(InputType::Text);
            // https://html.spec.whatwg.org/multipage/input.html#input-activation-behavior
            consumes_activation = matches!(
                kind,
                InputType::Color
                    | InputType::Date
                    | InputType::DatetimeLocal
                    | InputType::File
                    | InputType::Month
                    | InputType::Time
                    | InputType::Week
            );
            match kind {
                // https://html.spec.whatwg.org/multipage/input.html#image-button-state-(type=image
                InputType::Submit | InputType::Image => Activation::Submit,
                InputType::Reset => Activation::Reset,
                InputType::Checkbox | InputType::Radio => Activation::ToggleCheckedness,
                // https://html.spec.whatwg.org/multipage/input.html#show-the-picker,-if-applicable
                InputType::File if !base.actually_disabled(node.node) => Activation::FilePicker,
                _ => Activation::None,
            }
        }
        "button" => {
            // https://html.spec.whatwg.org/multipage/form-elements.html#the-button-element:activation-behavior
            let explicit = attr(base, node.node, "type");
            let has_command = attr(base, node.node, "command").is_some()
                || attr(base, node.node, "commandfor").is_some();
            if explicit.is_none() && has_command {
                Activation::None
            } else {
                // https://html.spec.whatwg.org/multipage/form-elements.html#attr-button-type
                match explicit {
                    Some(value) if value.eq_ignore_ascii_case("reset") => Activation::Reset,
                    Some(value) if value.eq_ignore_ascii_case("button") => Activation::None,
                    _ => Activation::Submit,
                }
            }
        }
        // https://html.spec.whatwg.org/multipage/links.html#links-created-by-a-and-area-elements — editable links are unspecified; Chromium's IsLiveLink does not follow them.
        "a" | "area"
            if attr(base, node.node, "href").is_some()
                && !crate::dom::accessibility::is_editing_host(base, node.node) =>
        {
            Activation::Link
        }
        // https://html.spec.whatwg.org/multipage/forms.html#the-label-element:activation-behavior
        "label" => Activation::Label,
        "summary" => Activation::Summary,
        _ => Activation::None,
    };
    let form = form_owner_of(base, node.document, node.node);
    Some((activation, form, consumes_activation))
}

// https://html.spec.whatwg.org/multipage/form-elements.html#the-button-element:activation-behavior
fn run_activation(ctx: &Ctx<'_>, node: NodeId, event_target: NodeId) -> Result<()> {
    let world = world_for_node(ctx, node)?;
    let Some((activation, form, consumes_activation)) = activation_behavior(&world.borrow(), node)
    else {
        return Ok(());
    };
    // https://html.spec.whatwg.org/multipage/input.html#show-the-picker,-if-applicable
    let activated = consumes_activation && world.borrow_mut().consume_user_activation();
    match activation {
        Activation::None => Ok(()),
        Activation::FilePicker => {
            if activated {
                show_file_picker(ctx, node)?;
            }
            Ok(())
        }
        Activation::ToggleCheckedness => toggle_checkedness(ctx, node),
        Activation::Link => follow_link(ctx, node),
        Activation::Label => run_label_activation(ctx, node, event_target),
        Activation::Summary => toggle_details(ctx, node),
        Activation::Submit | Activation::Reset => {
            // https://html.spec.whatwg.org/multipage/input.html#the-input-element:activation-behaviour
            // https://html.spec.whatwg.org/multipage/form-elements.html#the-button-element:activation-behavior
            let disabled = world
                .borrow()
                .document(node)
                .is_some_and(|parsed| parsed.document.base.actually_disabled(node.node));
            if disabled {
                return Ok(());
            }
            let Some(form) = form else {
                return Ok(());
            };
            let form_value = wrap_node(ctx, form)?;
            let button_value = wrap_node(ctx, node)?;
            // https://html.spec.whatwg.org/multipage/input.html#submit-button-state-(type=submit
            // https://html.spec.whatwg.org/multipage/input.html#reset-button-state-(type=reset
            let host = crate::js::bridge::object(ctx)?;
            match activation {
                Activation::Submit => {
                    if let Ok(function) = host.get::<_, Function>("__tbRequestSubmit")
                        && function
                            .call::<_, ()>((This(host.clone()), form_value, button_value))
                            .is_err()
                    {
                        let _ = ctx.catch();
                    }
                }
                Activation::Reset => {
                    if let Ok(function) = host.get::<_, Function>("__tbResetForm")
                        && function.call::<_, ()>((This(host), form_value)).is_err()
                    {
                        let _ = ctx.catch();
                    }
                }
                Activation::None
                | Activation::FilePicker
                | Activation::ToggleCheckedness
                | Activation::Link
                | Activation::Label
                | Activation::Summary => {}
            }
            Ok(())
        }
    }
}

// https://html.spec.whatwg.org/multipage/input.html#show-the-picker,-if-applicable
// https://w3c.github.io/webdriver-bidi/#webdriver-bidi-file-dialog-opened
fn show_file_picker(ctx: &Ctx<'_>, node: NodeId) -> Result<()> {
    let world = world_for_node(ctx, node)?;
    let multiple = world
        .borrow()
        .document(node)
        .is_some_and(|parsed| attr(&parsed.document.base, node.node, "multiple").is_some());
    let picker = world.borrow_mut().track_file_picker(node);
    let outbox = std::rc::Rc::clone(&world.borrow().outbox);
    outbox
        .borrow_mut()
        .push_back(crate::js::world::RealmRequest::Browser(
            crate::protocol::BrowserEvent::FileDialogOpened { picker, multiple },
        ));
    Ok(())
}

// https://w3c.github.io/webdriver-bidi/#webdriver-bidi-file-dialog-opened
fn file_picker_element(ctx: Ctx<'_>, picker: u64) -> Result<Value<'_>> {
    let world = crate::js::bindings::world(&ctx)?;
    let node = world.borrow().file_picker_node(picker);
    match node {
        Some(node) => wrap_node(&ctx, node),
        None => Ok(Value::new_null(ctx)),
    }
}

// https://html.spec.whatwg.org/multipage/input.html#dom-input-showpicker
fn show_file_picker_for<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<()> {
    let Some(node) = host_node_id(&ctx, &element) else {
        return Err(Exception::throw_type(&ctx, "argument is not an element"));
    };
    show_file_picker(&ctx, node)
}

// https://html.spec.whatwg.org/multipage/links.html#following-hyperlinks-2
fn follow_link(ctx: &Ctx<'_>, node: NodeId) -> Result<()> {
    let world = world_for_node(ctx, node)?;
    if cannot_navigate(&world.borrow(), node) {
        return Ok(());
    }
    let (spec, target, rel, referrer_policy, download, url) = {
        let world = world.borrow();
        let Some(parsed) = world.document(node) else {
            return Ok(());
        };
        let base = &parsed.document.base;
        let spec = crate::dom::tree::attr(base, node.node, "href").map(str::to_owned);
        let target = crate::links::resolve_target(
            crate::dom::tree::attr(base, node.node, "target"),
            crate::links::document_base_target(base).as_deref(),
        );
        let rel = crate::dom::tree::attr(base, node.node, "rel")
            .unwrap_or_default()
            .to_owned();
        let referrer_policy = hyperlink_referrer_policy(base, node.node);
        let download = crate::dom::tree::attr(base, node.node, "download").map(str::to_owned);
        let url = spec
            .as_deref()
            .and_then(|spec| world.resolve_relative(spec));
        (spec, target, rel, referrer_policy, download, url)
    };
    let Some(spec) = spec else {
        return Ok(());
    };
    let Some(url) = url else {
        return Ok(());
    };
    if let Some(filename) = download
        && download_hyperlink(&world.borrow(), &spec, filename)
    {
        return Ok(());
    }
    let blob_severs = {
        let world = world.borrow();
        crate::links::blob_severs(&world, &url)
    };
    let opener = if rel
        .split_ascii_whitespace()
        .any(|token| token.eq_ignore_ascii_case("noreferrer"))
    {
        crate::protocol::OpenerPolicy::NoReferrer
    } else if crate::links::element_noopener(&rel, &target, blob_severs) {
        crate::protocol::OpenerPolicy::NoOpener
    } else {
        crate::protocol::OpenerPolicy::Keep
    };
    let payload = crate::protocol::NavigationPayload::get();
    let _ = crate::js::world::World::open_navigable(
        &world,
        crate::js::world::NavigationIntent {
            url: Some(&url),
            target: &crate::protocol::TargetName::parse(&target),
            opener,
            payload: &payload,
            referrer_policy,
            form: None,
            replaces: None,
        },
    );
    Ok(())
}

// https://html.spec.whatwg.org/multipage/links.html#downloading-hyperlinks
fn download_hyperlink(world: &World, spec: &str, filename: String) -> bool {
    let doc = world.doc();
    if doc
        .sandbox
        .contains(crate::protocol::SandboxFlag::Downloads)
    {
        return true;
    }
    let Ok(url) = world.main_base_url().join(spec) else {
        return true;
    };
    if !crate::protocol::HyperlinkDownload::allows(&doc.origin, &url) {
        return false;
    }
    let filename = Some(filename).filter(|name| !name.trim().is_empty());
    world
        .outbox
        .borrow_mut()
        .push_back(crate::js::world::RealmRequest::Browser(
            crate::protocol::BrowserEvent::Download(crate::protocol::HyperlinkDownload {
                url: url.to_string(),
                filename,
            }),
        ));
    true
}

pub(crate) fn install_webdriver_bridge(ctx: &Ctx<'_>) -> Result<()> {
    let globals = crate::js::bridge::object(ctx)?;
    crate::js::host_fn::register_host_fns!(
        globals,
        globals.ctx(),
        [
            ("__tb_webdriver_element", 1, wrap_webdriver_element),
            (
                "__tb_webdriver_node_reference",
                1,
                wrap_webdriver_node_reference
            ),
            ("__tb_webdriver_node", 1, wrap_webdriver_node),
            ("__tbFrameContainer", 1, wrap_frame_container),
            ("__tbShadowRootOf", 1, wrap_webdriver_shadow_root),
            ("__tbFrameOwner", 1, wrap_frame_owner),
            ("__tbSetNativeValue", 2, wrap_set_native_value),
            ("__tbUserActivationActive", 0, wrap_user_activation_active),
            ("__tbUserActivationSticky", 0, wrap_user_activation_sticky),
            ("__tbConsumeUserActivation", 0, wrap_consume_user_activation),
            ("__tbWebDriverActivateUser", 0, wrap_webdriver_activate_user),
            ("__tbShowFilePicker", 1, wrap_show_file_picker),
            ("__tbFilePickerElement", 1, wrap_file_picker_element),
            ("__tbSetActive", 1, wrap_set_active),
            ("__tbClearActive", 1, wrap_clear_active),
            ("__tbSetHover", 3, wrap_set_hover),
            ("__tbFlatParent", 1, wrap_flat_parent),
            ("__tbIsConnected", 1, wrap_node_is_connected),
            ("__tbMouseFocus", 1, wrap_mouse_focus),
            ("__tbFocusedElement", 1, wrap_focused_element),
            ("__tbArmKeyPress", 1, wrap_arm_key_press),
            ("__tbTakeKeyPress", 1, wrap_take_key_press),
            (
                "__tbWebDriverSetActiveElement",
                1,
                wrap_webdriver_set_active_element
            ),
            ("__tbFocusNext", 1, wrap_focus_next),
            ("__tbFocusIfFocusable", 1, wrap_focus_if_focusable),
        ],
    );
    super::held_keys::install(ctx)
}

// https://html.spec.whatwg.org/multipage/document-sequences.html#nav-container
fn frame_owner<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<f64> {
    let Some(node) = host_node_id(&ctx, &element) else {
        return Ok(-1.0);
    };
    let world = world_for_node(&ctx, node)?;
    let owner = world
        .borrow()
        .shared()
        .lock()
        .tree
        .frame_for_container(node);
    let Some(frame) = owner else {
        return Ok(-3.0);
    };
    #[expect(
        clippy::cast_precision_loss,
        reason = "frame ids are small counters below 2^53"
    )]
    Ok(frame.get() as f64)
}

// https://html.spec.whatwg.org/multipage/document-sequences.html#nav-container
fn frame_container(ctx: Ctx<'_>, frame: f64) -> Result<Value<'_>> {
    let Some(raw) = crate::js::bridge::enforce_range_u64(frame) else {
        return Ok(Value::new_null(ctx));
    };
    let world = world(&ctx)?;
    let Some(node) = world
        .borrow()
        .shared()
        .lock()
        .tree
        .container(crate::protocol::FrameId::new(raw))
    else {
        return Ok(Value::new_null(ctx));
    };
    let connected = world.borrow().document(node).is_some_and(|parsed| {
        let base = &parsed.document.base;
        is_connected(base, node.node) && base.get_node(node.node).is_some()
    });
    if !connected {
        return Ok(Value::new_null(ctx));
    }
    wrap_node(&ctx, node)
}

// https://dom.spec.whatwg.org/#concept-element-shadow-root
fn webdriver_shadow_root<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<Value<'js>> {
    let Some(node) = host_node_id(&ctx, &element) else {
        return Ok(Value::new_null(ctx));
    };
    let world = world_for_node(&ctx, node)?;
    let shadow = world.borrow().document(node).and_then(|parsed| {
        parsed
            .document
            .base
            .get_node(node.node)?
            .element_data()?
            .shadow_root()
    });
    match shadow {
        Some(shadow) => wrap_node(
            &ctx,
            NodeId {
                document: node.document,
                node: shadow,
            },
        ),
        None => Ok(Value::new_null(ctx)),
    }
}

// https://w3c.github.io/webdriver/#element-send-keys
fn webdriver_set_active_element<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<()> {
    let Some(node) = host_node_id(&ctx, &element) else {
        return Ok(());
    };
    let world = world_for_node(&ctx, node)?;
    world
        .borrow_mut()
        .set_active_element(node.document_id(), Some(node));
    Ok(())
}

// https://html.spec.whatwg.org/multipage/interaction.html#the-tabindex-attribute
// https://html.spec.whatwg.org/multipage/interaction.html#sequential-focus-navigation-order — as in Chromium and Firefox, a slot takes focus() but is never a stop of its own
fn sequential_tabindex(base: &blitz_dom::BaseDocument, node: BlitzId) -> Option<i64> {
    if !is_focusable_in(base, node) || node_local_name(base, node).as_deref() == Some("slot") {
        return None;
    }
    let Some(raw) = attr(base, node, "tabindex") else {
        return Some(0);
    };
    let value = raw.trim_ascii().parse::<i64>().ok()?;
    (value >= 0).then_some(value)
}

// https://html.spec.whatwg.org/multipage/interaction.html#sequential-focus-navigation-order
struct Position {
    node: NodeId,
    tabbable: bool,
}

struct NavigationOrder<'a> {
    world: &'a World,
    base: &'a blitz_dom::BaseDocument,
    document: u32,
    tree_positions: HashMap<BlitzId, usize>,
    representative_of: &'a mut HashMap<NodeId, NodeId>,
}

fn sequential_order(
    world: &World,
    representative_of: &mut HashMap<NodeId, NodeId>,
) -> Vec<Position> {
    let Some(parsed) = world.main_document() else {
        return Vec::new();
    };
    let base = &parsed.document.base;
    let mut tree_positions = HashMap::new();
    let mut stack = vec![base.root_node().id];
    while let Some(id) = stack.pop() {
        tree_positions.insert(id, tree_positions.len());
        if let Some(node) = base.get_node(id) {
            stack.extend(node.children_iter(base.tree()).rev());
            stack.extend(
                node.element_data()
                    .and_then(blitz_dom::ElementData::shadow_root),
            );
        }
    }
    let mut order = NavigationOrder {
        world,
        base,
        document: parsed.id,
        tree_positions,
        representative_of,
    };
    order.scope(&[base.root_node().id])
}

impl NavigationOrder<'_> {
    // https://html.spec.whatwg.org/multipage/interaction.html#tabindex-ordered-focus-navigation-scope — a shadow tree, a slot and a child navigable each order their own contents, and stand where their owner does
    fn scope(&mut self, roots: &[BlitzId]) -> Vec<Position> {
        let base = self.base;
        let mut entries: Vec<((bool, i64), Vec<Position>)> = Vec::new();
        let mut stack: Vec<BlitzId> = roots.iter().rev().copied().collect();
        while let Some(id) = stack.pop() {
            let Some(tree) = base.get_node(id) else {
                continue;
            };
            let Some(element) = tree.element_data() else {
                stack.extend(tree.children_iter(base.tree()).rev());
                continue;
            };
            let node = NodeId {
                document: self.document,
                node: id,
            };
            let child = self.world.frame_for_container(node);
            let slot = element.name.ns == html_namespace()
                && element.name.local.as_str() == "slot"
                && shadow_root_host(base, tree_root(base, id)).is_some();
            let tabindex = attr(base, id, "tabindex")
                .and_then(crate::dom::parse::parse_integer)
                .map(i64::from);
            let tabbable = sequential_tabindex(base, id).is_some() && self.represents_group(node);
            let position = Position { node, tabbable };
            if element.shadow_root().is_none() && child.is_none() && !slot {
                let key = tab_order_key(tabindex.filter(|_| tabbable).unwrap_or(0));
                entries.push((key, vec![position]));
                stack.extend(tree.children_iter(base.tree()).rev());
                continue;
            }
            let mut contents = vec![position];
            if let Some(child) = child {
                if let Some(world) = self.world.frame_world(child) {
                    contents.extend(sequential_order(&world.borrow(), self.representative_of));
                }
            } else if let Some(shadow) = element.shadow_root() {
                contents.extend(self.scope(&[shadow]));
            } else {
                let assigned = tree.assigned_slottables(self.base.tree());
                let roots = if assigned.is_empty() {
                    tree.children_iter(self.base.tree()).collect()
                } else {
                    assigned
                };
                contents.extend(self.scope(&roots));
            }
            // https://html.spec.whatwg.org/multipage/interaction.html#attr-tabindex — a negative scope is skipped, but navigation still continues from a focused element inside it
            let tabindex = tabindex.unwrap_or(0);
            if tabindex < 0 {
                for position in &mut contents {
                    position.tabbable = false;
                }
            }
            entries.push((tab_order_key(tabindex.max(0)), contents));
        }
        entries.sort_by_key(|(key, _)| *key);
        entries
            .into_iter()
            .flat_map(|(_, positions)| positions)
            .collect()
    }

    // https://html.spec.whatwg.org/multipage/input.html#radio-button-group — the group has one stop, the checked button or its first focusable one
    fn represents_group(&mut self, node: NodeId) -> bool {
        let base = self.base;
        if crate::dom::input::input_type(base, node.node) != Some(InputType::Radio) {
            return true;
        }
        let name = attr(base, node.node, "name").unwrap_or_default();
        let mut group =
            crate::dom::forms::radio_group_members(base, self.document, name, node.node);
        group.push(node);
        group.sort_by_key(|member| self.tree_positions.get(&member.node).copied());
        let focusable = |member: &NodeId| sequential_tabindex(base, member.node).is_some();
        let representative = group
            .iter()
            .find(|member| checkedness(base, member.node))
            .copied()
            .filter(focusable)
            .or_else(|| group.iter().copied().find(focusable));
        let Some(representative) = representative else {
            return false;
        };
        for member in group {
            self.representative_of.insert(member, representative);
        }
        representative == node
    }
}

fn tab_order_key(tabindex: i64) -> (bool, i64) {
    (tabindex <= 0, tabindex.max(0))
}

// https://html.spec.whatwg.org/multipage/interaction.html#sequential-focus-navigation
fn focus_next(ctx: Ctx<'_>, backward: bool) -> Result<()> {
    let world_rc = super::world(&ctx)?;
    let mut representative_of = HashMap::new();
    let (positions, current) = {
        let world = world_rc.borrow();
        let Some(main) = world.frame_world(FrameId::MAIN) else {
            return Ok(());
        };
        let positions = sequential_order(&main.borrow(), &mut representative_of);
        let frame = world.focused_frame_from(FrameId::MAIN);
        // https://html.spec.whatwg.org/multipage/interaction.html#sequential-focus-navigation-starting-point — a frame with nothing focused starts where its container stands
        let current = world
            .frame_world(frame)
            .and_then(|focused| focused.borrow().focused_area())
            .or_else(|| world.frame_container(frame));
        (positions, current)
    };
    let tabbable = |position: &&Position| position.tabbable;
    let at = current.and_then(|current| {
        positions
            .iter()
            .position(|position| position.node == current)
    });
    if !backward
        && let Some(representative) = current.and_then(|node| representative_of.get(&node))
        && Some(*representative) != current
    {
        return focus_node(&ctx, *representative);
    }
    let next = match at {
        Some(at) if backward => {
            let (before, after) = positions.split_at(at);
            before
                .iter()
                .rev()
                .find(tabbable)
                .or_else(|| after.iter().rev().find(tabbable))
        }
        Some(at) => {
            let (before, after) = positions.split_at(at + 1);
            after
                .iter()
                .find(tabbable)
                .or_else(|| before.iter().find(tabbable))
        }
        None if backward => positions.iter().rev().find(tabbable),
        None => positions.iter().find(tabbable),
    };
    match next {
        Some(next) => focus_node(&ctx, next.node),
        None => Ok(()),
    }
}

// https://drafts.csswg.org/selectors/#the-active-pseudo
fn set_active<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<()> {
    with_document_of(&ctx, &element, |base, node| {
        if base.get_node(node).is_some() {
            base.set_active_node(node);
        }
    })
}

// https://drafts.csswg.org/selectors/#the-active-pseudo
fn clear_active<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<()> {
    with_document_of(&ctx, &element, |base, _| {
        base.unactive_node();
    })
}

// https://drafts.csswg.org/selectors/#the-hover-pseudo
#[expect(
    clippy::cast_possible_truncation,
    reason = "Blitz layout is f32; a point inside the viewport is exactly representable"
)]
fn set_hover<'js>(ctx: Ctx<'js>, document: Value<'js>, x: f64, y: f64) -> Result<()> {
    with_document_of(&ctx, &document, |base, _| {
        base.set_hover_to(x as f32, y as f32);
    })
}

fn with_document_of<'js>(
    ctx: &Ctx<'js>,
    value: &Value<'js>,
    update: impl FnOnce(&mut blitz_dom::BaseDocument, BlitzId),
) -> Result<()> {
    let Some(node) = host_node_id(ctx, value) else {
        return Ok(());
    };
    let world_rc = world_for_node(ctx, node)?;
    let world = world_rc.borrow_mut();
    if let Some(mut parsed) = world.document_mut(node) {
        update(&mut parsed.document.base, node.node);
    }
    Ok(())
}

// https://html.spec.whatwg.org/multipage/interaction.html#dom-useractivation-isactive
fn user_activation_active(ctx: Ctx<'_>) -> Result<bool> {
    Ok(super::world(&ctx)?.borrow().user_activation_active())
}

// https://html.spec.whatwg.org/multipage/interaction.html#dom-useractivation-hasbeenactive
fn user_activation_sticky(ctx: Ctx<'_>) -> Result<bool> {
    Ok(super::world(&ctx)?.borrow().user_activation_sticky())
}

// https://w3c.github.io/webdriver-bidi/#command-script-evaluate
// https://html.spec.whatwg.org/multipage/interaction.html#activation-notification
fn webdriver_activate_user(ctx: Ctx<'_>) -> Result<()> {
    super::world(&ctx)?.borrow_mut().activate_user();
    Ok(())
}

// https://html.spec.whatwg.org/multipage/interaction.html#consume-user-activation
fn consume_user_activation(ctx: Ctx<'_>) -> Result<bool> {
    Ok(super::world(&ctx)?.borrow_mut().consume_user_activation())
}

// https://html.spec.whatwg.org/multipage/interaction.html#input-events
fn set_native_value<'a>(ctx: Ctx<'a>, element: Value<'a>, value: LegacyNullString) -> Result<()> {
    let Some(node) = host_node_id(&ctx, &element) else {
        return Err(Exception::throw_type(&ctx, "argument is not an element"));
    };
    let world = world_for_node(&ctx, node)?;
    let world = world.borrow();
    let Some(mut parsed) = world.document_mut(node) else {
        return Err(Exception::throw_type(&ctx, "no document"));
    };
    if parsed
        .document
        .base
        .get_node(node.node)
        .is_none_or(|tree| tree.data.downcast_element().is_none())
    {
        return Err(Exception::throw_type(&ctx, "argument is not an element"));
    }
    let local = parsed
        .document
        .base
        .get_node(node.node)
        .and_then(|tree| tree.data.downcast_element())
        .filter(|element| element.name.ns == crate::dom::tree::html_namespace())
        .map(|element| element.name.local.to_string());
    match local.as_deref() {
        Some("input") => {
            let Some(kind) = crate::dom::input::input_type(&parsed.document.base, node.node) else {
                return Ok(());
            };
            if kind.value_mode() == crate::dom::input::ValueMode::Current {
                let sanitized = crate::dom::input::sanitize_with_device(
                    &mut parsed.document.base,
                    node.node,
                    kind,
                    &value.0,
                );
                parsed
                    .document
                    .base
                    .mutate()
                    .set_value(node.node, sanitized, Dirtiness::Set);
            } else {
                write_attr(&mut parsed, node, "value", Some(&value.0));
            }
        }
        Some("textarea") => {
            parsed
                .document
                .base
                .mutate()
                .set_value(node.node, value.0, Dirtiness::Set);
        }
        _ => write_attr(&mut parsed, node, "value", Some(&value.0)),
    }
    Ok(())
}

crate::js::host_fn::host_fn!(wrap_set_native_value = set_native_value(ctx, element: Value<'js>, value: LegacyNullString) -> try ());
crate::js::host_fn::host_fn!(wrap_user_activation_active = user_activation_active(ctx, ) -> try bool);
crate::js::host_fn::host_fn!(wrap_user_activation_sticky = user_activation_sticky(ctx, ) -> try bool);
crate::js::host_fn::host_fn!(wrap_consume_user_activation = consume_user_activation(ctx, ) -> try bool);
crate::js::host_fn::host_fn!(wrap_webdriver_activate_user = webdriver_activate_user(ctx, ) -> try ());
crate::js::host_fn::host_fn!(wrap_show_file_picker = show_file_picker_for(ctx, element: Value<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_file_picker_element = file_picker_element(ctx, picker: u64) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_set_active = set_active(ctx, element: Value<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_clear_active = clear_active(ctx, element: Value<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_set_hover = set_hover(ctx, document: Value<'js>, x: f64, y: f64) -> try ());
crate::js::host_fn::host_fn!(wrap_flat_parent = flat_parent(ctx, element: Value<'js>) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_node_is_connected = node_is_connected(ctx, element: Value<'js>) -> bool);
crate::js::host_fn::host_fn!(wrap_mouse_focus = mouse_focus(ctx, element: Value<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_focused_element = focused_element(ctx, document: Value<'js>) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_arm_key_press = arm_key_press(ctx, element: Value<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_take_key_press = take_key_press(ctx, element: Value<'js>) -> try bool);
crate::js::host_fn::host_fn!(wrap_webdriver_set_active_element = webdriver_set_active_element(ctx, element: Value<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_focus_next = focus_next(ctx, backward: bool) -> try ());
crate::js::host_fn::host_fn!(wrap_focus_if_focusable = focus_if_focusable(ctx, element: Value<'js>) -> try bool);
crate::js::host_fn::host_fn!(wrap_webdriver_element = webdriver_element(ctx, remote_id: f64) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_webdriver_node_reference = webdriver_node_reference(ctx, value: Value<'js>) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_webdriver_node = webdriver_node(ctx, remote_id: f64) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_frame_container = frame_container(ctx, frame: f64) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_webdriver_shadow_root = webdriver_shadow_root(ctx, element: Value<'js>) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_frame_owner = frame_owner(ctx, element: Value<'js>) -> try f64);
