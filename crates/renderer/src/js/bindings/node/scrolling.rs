use layout::LayoutNodeExt;
// https://drafts.csswg.org/cssom-view/#scrolling

use layout::stylo_taffy::CopyStyleGetters;
use layout::{NodeData, SmoothScroll, SmoothScrollState};
use markup5ever::interface::QuirksMode;
use rquickjs::object::Property;
use rquickjs::{Ctx, Function, Object, Persistent, Promise, Result, Value};
use servo_style::values::computed::Overflow;

use crate::dom::tree::{NodeId, html_namespace};

use super::super::{active_world, host_node_id, world};
use super::document::document_first_child;

// https://drafts.csswg.org/cssom-view/#scrolling
pub(crate) struct ScrollPromise {
    scrolls: Vec<SmoothScroll>,
    resolve: Persistent<Function<'static>>,
}

impl<'js> rquickjs::class::Trace<'js> for ScrollPromise {
    fn trace<'a>(&self, tracer: rquickjs::class::Tracer<'a, 'js>) {
        self.resolve.trace(tracer);
    }
}

impl ScrollPromise {
    fn has_state(&self, state: SmoothScrollState) -> bool {
        self.scrolls.iter().any(|scroll| scroll.state() == state)
    }

    pub(crate) fn can_settle(&self) -> bool {
        !self.has_state(SmoothScrollState::Ongoing)
    }
}

// https://drafts.csswg.org/cssom-view/#dictdef-scrollresult
fn scroll_result<'js>(ctx: &Ctx<'js>, interrupted: bool) -> Result<Object<'js>> {
    let result = Object::new(ctx.clone())?;
    result.prop(
        "interrupted",
        Property::from(interrupted)
            .writable()
            .enumerable()
            .configurable(),
    )?;
    Ok(result)
}

// https://drafts.csswg.org/cssom-view/#scrolling
pub(crate) fn scroll_promise<'js>(
    ctx: &Ctx<'js>,
    scrolls: Vec<SmoothScroll>,
) -> Result<Promise<'js>> {
    settle_scroll_promises(ctx)?;
    let (promise, resolve, _) = ctx.promise()?;
    if scrolls.is_empty() {
        resolve.call::<_, ()>((scroll_result(ctx, false)?,))?;
    } else {
        world(ctx)?
            .borrow_mut()
            .handles
            .scroll_promises
            .push(ScrollPromise {
                scrolls,
                resolve: Persistent::save(ctx, resolve),
            });
    }
    Ok(promise)
}

// https://drafts.csswg.org/cssom-view/#scrolling
pub(crate) fn settle_scroll_promises(ctx: &Ctx<'_>) -> Result<()> {
    let settled: Vec<ScrollPromise> = world(ctx)?
        .borrow_mut()
        .handles
        .scroll_promises
        .extract_if(.., |promise| promise.can_settle())
        .collect();
    for promise in settled {
        let interrupted = promise.has_state(SmoothScrollState::Interrupted);
        let resolve = promise.resolve.restore(ctx)?;
        resolve.call::<_, ()>((scroll_result(ctx, interrupted)?,))?;
    }
    Ok(())
}

// https://drafts.csswg.org/cssom-view/#scrolling-box
fn scrollable_overflow(overflow: Overflow) -> bool {
    !matches!(overflow, Overflow::Visible | Overflow::Clip)
}

fn overflow(base: layout::DocRef<'_>, id: layout::NodeId, vertical: bool) -> Option<Overflow> {
    let styles = base.primary_styles(id)?;
    Some(if vertical {
        styles.clone_overflow_y()
    } else {
        styles.clone_overflow_x()
    })
}

// https://drafts.csswg.org/css-overflow-3/#overflow-propagation
fn overflow_propagates_to_viewport(
    parsed: crate::documents::ParsedRef<'_>,
    element: NodeId,
) -> bool {
    parsed.base().overflow_propagates_to_viewport(element)
}

// https://drafts.csswg.org/css-overflow-3/#overflow-propagation
fn used_overflow(
    parsed: crate::documents::ParsedRef<'_>,
    element: NodeId,
    vertical: bool,
) -> Option<Overflow> {
    if overflow_propagates_to_viewport(parsed, element) {
        return Some(Overflow::Visible);
    }
    overflow(parsed.base(), element, vertical)
}

// https://dom.spec.whatwg.org/#document-element
pub(crate) fn root_element(parsed: crate::documents::ParsedRef<'_>) -> Option<NodeId> {
    document_first_child(parsed, |data| matches!(data, NodeData::Element(_)))
}

// https://html.spec.whatwg.org/multipage/dom.html#the-body-element-2
pub(super) fn body_element(parsed: crate::documents::ParsedRef<'_>) -> Option<NodeId> {
    let base = parsed.base();
    let html = base.get_node(root_element(parsed)?)?;
    let element = html.data.downcast_element()?;
    if element.name.ns != html_namespace() || element.name.local.as_str() != "html" {
        return None;
    }
    html.children_iter(base.tree()).find_map(|child| {
        let node = base.get_node(child)?;
        let element = node.data.downcast_element()?;
        (element.name.ns == html_namespace() && element.name.local.as_str() == "body")
            .then_some(child)
    })
}

// https://drafts.csswg.org/cssom-view/#potentially-scrollable
// https://drafts.csswg.org/cssom-view/#dom-document-scrollingelement
fn potentially_scrollable_in(
    parsed: crate::documents::ParsedRef<'_>,
    element: NodeId,
    vertical: bool,
    parent_clip_counts_as_hidden: bool,
) -> bool {
    let base = parsed.base();
    let Some(node) = base.get_node(element) else {
        return false;
    };
    if !node.has_boxes(base.tree(), base.styles()) {
        return false;
    }
    if !used_overflow(parsed, element, vertical).is_some_and(scrollable_overflow) {
        return false;
    }
    let Some(parent) = node.parent else {
        return false;
    };
    match overflow(base, parent, vertical) {
        Some(Overflow::Visible) | None => false,
        Some(Overflow::Clip) => parent_clip_counts_as_hidden,
        Some(_) => true,
    }
}

fn potentially_scrollable(parsed: crate::documents::ParsedRef<'_>, element: NodeId) -> bool {
    potentially_scrollable_in(parsed, element, false, false)
        || potentially_scrollable_in(parsed, element, true, false)
}

fn potentially_scrollable_for_scrolling_element(
    parsed: crate::documents::ParsedRef<'_>,
    element: NodeId,
) -> bool {
    potentially_scrollable_in(parsed, element, false, true)
        || potentially_scrollable_in(parsed, element, true, true)
}

// https://drafts.csswg.org/cssom-view/#dom-element-scrollheight
pub(super) fn viewport_scroll_area(
    parsed: crate::documents::ParsedRef<'_>,
    vertical: bool,
    viewport: f64,
) -> f64 {
    let base = parsed.base();
    let content = root_element(parsed)
        .and_then(|root| base.get_node(root))
        .map_or(0.0, |node| {
            f64::from(if vertical {
                node.scroll_height(base.styles(), base.layout())
            } else {
                node.scroll_width(base.styles(), base.layout())
            })
        });
    content.max(viewport)
}

// https://drafts.csswg.org/cssom-view/#dom-element-scrollheight
pub(super) fn scroll_area_is_viewport(
    parsed: crate::documents::ParsedRef<'_>,
    element: NodeId,
    vertical: bool,
) -> bool {
    let quirks = parsed.quirks_mode == QuirksMode::Quirks;
    if root_element(parsed) == Some(element) {
        return !quirks;
    }
    quirks
        && body_element(parsed) == Some(element)
        && !potentially_scrollable_in(parsed, element, vertical, false)
}

// https://drafts.csswg.org/cssom-view/#dom-element-clientwidth
pub(super) fn client_area_is_viewport(
    parsed: crate::documents::ParsedRef<'_>,
    element: NodeId,
) -> bool {
    if root_element(parsed) == Some(element) {
        return parsed.quirks_mode != QuirksMode::Quirks;
    }
    parsed.quirks_mode == QuirksMode::Quirks && body_element(parsed) == Some(element)
}

// https://drafts.csswg.org/cssom-view/#dom-document-scrollingelement
pub(super) fn scrolling_element(
    parsed: &mut crate::documents::ParsedMut<'_>,
    animation_seconds: f64,
) -> Option<NodeId> {
    parsed.base_mut().resolve_if_needed(animation_seconds);
    if parsed.quirks_mode == QuirksMode::Quirks {
        let body = body_element(parsed.as_ref())?;
        return (!potentially_scrollable_for_scrolling_element(parsed.as_ref(), body))
            .then_some(body);
    }
    root_element(parsed.as_ref())
}

fn viewport_offset(parsed: crate::documents::ParsedRef<'_>, vertical: bool) -> f64 {
    let scroll = parsed.document.base.viewport_scroll();
    if vertical { scroll.y } else { scroll.x }
}

// https://drafts.csswg.org/cssom-view/#dom-element-scrolltop
// https://drafts.csswg.org/css-viewport/#zoom-dom-cssom — root Element.scroll() applies both x and y coordinates, matching Chrome and WPT over CSSOM View's scrollX discard
fn scroll_position(
    parsed: crate::documents::ParsedRef<'_>,
    element: NodeId,
    vertical: bool,
) -> f64 {
    let offset = scroll_position_scaled(parsed, element, vertical);
    let base = parsed.base();
    let zoom = base.get_node(element).map_or(1.0, |node| {
        super::zoom::effective_zoom(base.tree(), base.styles(), node)
    });
    offset / zoom
}

fn scroll_position_scaled(
    parsed: crate::documents::ParsedRef<'_>,
    element: NodeId,
    vertical: bool,
) -> f64 {
    let quirks = parsed.quirks_mode == QuirksMode::Quirks;
    if root_element(parsed) == Some(element) {
        return if quirks {
            0.0
        } else {
            viewport_offset(parsed, vertical)
        };
    }
    if quirks && body_element(parsed) == Some(element) && !potentially_scrollable(parsed, element) {
        return viewport_offset(parsed, vertical);
    }
    let base = parsed.base();
    let Some(node) = base.get_node(element) else {
        return 0.0;
    };
    if !node.has_boxes(base.tree(), base.styles())
        || !used_overflow(parsed, element, vertical).is_some_and(scrollable_overflow)
    {
        return 0.0;
    }
    let offset = base.layout().scroll_offset(element);
    if vertical { offset.y } else { offset.x }
}

// https://drafts.csswg.org/cssom-view/#dom-element-scrolltop
fn scroll_to(
    parsed: &mut crate::documents::ParsedMut<'_>,
    element: NodeId,
    x: f64,
    y: f64,
    behavior: layout::ScrollBehavior,
    animation_seconds: f64,
) -> Option<SmoothScroll> {
    // https://drafts.csswg.org/cssom-view/#normalize-non-finite-values
    let x = if x.is_finite() { x } else { 0.0 };
    let y = if y.is_finite() { y } else { 0.0 };
    let quirks = parsed.quirks_mode == QuirksMode::Quirks;
    parsed.base_mut().resolve_if_needed(animation_seconds);
    let root = root_element(parsed.as_ref());
    let target = if root == Some(element) {
        if quirks {
            return None;
        }
        root
    } else if quirks
        && body_element(parsed.as_ref()) == Some(element)
        && !potentially_scrollable(parsed.as_ref(), element)
    {
        root
    } else {
        Some(element)
    };
    let target = target?;
    if Some(target) != root
        && !used_overflow(parsed.as_ref(), target, false).is_some_and(scrollable_overflow)
        && !used_overflow(parsed.as_ref(), target, true).is_some_and(scrollable_overflow)
    {
        return None;
    }
    // https://drafts.csswg.org/css-viewport/#zoom-dom-cssom — root Element.scroll() applies both x and y coordinates, matching Chrome and WPT over CSSOM View's scrollX discard
    let (x, y) = match parsed.base().get_node(target) {
        Some(node) => {
            let tree = parsed.base().tree();
            let styles = parsed.document.base.styles();
            (
                super::zoom::scaled(tree, styles, node, x),
                super::zoom::scaled(tree, styles, node, y),
            )
        }
        None => (x, y),
    };
    parsed.base_mut().scroll_to(target, x, y, behavior)
}

// https://drafts.csswg.org/cssom-view/#dom-element-scrolltop
pub(crate) fn element_scroll_position(ctx: &Ctx<'_>, id: NodeId, vertical: bool) -> f64 {
    let Some(world) = active_world(ctx, id) else {
        return 0.0;
    };
    let world = world.borrow();
    let Some(mut parsed) = world.document_mut(id) else {
        return 0.0;
    };
    parsed
        .base_mut()
        .resolve_if_needed(world.runtime.animation_seconds());
    scroll_position(parsed.view(), id, vertical)
}

// https://drafts.csswg.org/cssom-view/#dom-element-scroll
pub(crate) fn element_scroll(
    ctx: &Ctx<'_>,
    id: NodeId,
    x: f64,
    y: f64,
    behavior: layout::ScrollBehavior,
) -> Option<SmoothScroll> {
    let world = active_world(ctx, id)?;
    let world = world.borrow();
    let mut parsed = world.document_mut(id)?;
    scroll_to(
        &mut parsed.view_mut(),
        id,
        x,
        y,
        behavior,
        world.runtime.animation_seconds(),
    )
}

// https://webidl.spec.whatwg.org/#es-enumeration
fn scroll_behavior<'js>(ctx: &Ctx<'js>, value: Value<'js>) -> Result<layout::ScrollBehavior> {
    Ok(super::element::element_generated::ScrollBehavior::from_value(ctx, value)?.into())
}

// https://drafts.csswg.org/cssom-view/#dictdef-scrolloptions
fn convert_scroll_behavior<'js>(ctx: Ctx<'js>, value: Value<'js>) -> Result<&'static str> {
    Ok(super::element::element_generated::ScrollBehavior::from_value(&ctx, value)?.as_str())
}

crate::js::host_fn::host_fn!(wrap_convert_scroll_behavior = convert_scroll_behavior(ctx, value: Value<'js>) -> try &'static str);

pub(crate) fn install(ctx: &Ctx<'_>) -> Result<()> {
    let bridge = crate::js::bridge::object(ctx)?;
    crate::js::host_fn::register_host_fns!(
        bridge,
        bridge.ctx(),
        [
            ("__tb_scroll_behavior", 1, wrap_convert_scroll_behavior),
            ("__tb_viewport_scroll", 0, wrap_viewport_scroll_offset),
            ("__tb_scroll_viewport", 3, wrap_scroll_viewport),
            (
                "__tb_element_scroll_position",
                2,
                wrap_host_element_scroll_position
            ),
            ("__tb_scroll_element", 4, wrap_host_scroll_element),
            ("__tbScrollByUser", 3, wrap_scroll_by_user),
        ],
    );
    Ok(())
}

// https://drafts.csswg.org/cssom-view/#dom-window-scrollx
fn viewport_scroll_offset(ctx: Ctx<'_>) -> Vec<f64> {
    let Ok(world) = world(&ctx) else {
        return vec![0.0, 0.0];
    };
    let world = world.borrow();
    let Some(document) = world.main_document_id() else {
        return vec![0.0, 0.0];
    };
    let Some(mut parsed) = world.document_mut_by_id(document) else {
        return vec![0.0, 0.0];
    };
    parsed
        .base_mut()
        .resolve_if_needed(world.runtime.animation_seconds());
    let scroll = parsed.document.base.viewport_scroll();
    vec![scroll.x, scroll.y]
}

// https://drafts.csswg.org/cssom-view/#dom-window-scroll
fn scroll_viewport<'js>(
    ctx: Ctx<'js>,
    x: f64,
    y: f64,
    behavior: Value<'js>,
) -> Result<Promise<'js>> {
    let behavior = scroll_behavior(&ctx, behavior)?;
    let started = start_viewport_scroll(&ctx, x, y, behavior);
    scroll_promise(&ctx, started.into_iter().collect())
}

// https://drafts.csswg.org/cssom-view/#dom-window-scroll
fn start_viewport_scroll(
    ctx: &Ctx<'_>,
    x: f64,
    y: f64,
    behavior: layout::ScrollBehavior,
) -> Option<SmoothScroll> {
    let world = world(ctx).ok()?;
    let world = world.borrow();
    let mut parsed = world.document_mut_by_id(world.main_document_id()?)?;
    parsed
        .base_mut()
        .resolve_if_needed(world.runtime.animation_seconds());
    let root = root_element(parsed.view())?;
    let started = parsed.base_mut().scroll_to(root, x, y, behavior);
    // https://html.spec.whatwg.org/multipage/browsing-the-web.html#restore-scroll-position-data — a script that scrolls while the document loads ends the restoration, even if it scrolls to where the document is.
    world.doc_mut().scroll_restore = None;
    started
}

fn host_element_scroll_position<'js>(ctx: Ctx<'js>, element: Value<'js>, vertical: bool) -> f64 {
    let Some(id) = host_node_id(&ctx, &element) else {
        return 0.0;
    };
    element_scroll_position(&ctx, id, vertical)
}

fn host_scroll_element<'js>(
    ctx: Ctx<'js>,
    element: Value<'js>,
    x: f64,
    y: f64,
    behavior: Value<'js>,
) -> Result<Promise<'js>> {
    let behavior = scroll_behavior(&ctx, behavior)?;
    let started =
        host_node_id(&ctx, &element).and_then(|id| element_scroll(&ctx, id, x, y, behavior));
    scroll_promise(&ctx, started.into_iter().collect())
}

// https://drafts.csswg.org/css-overflow-3/#smooth-scrolling — scroll-behavior does not apply to scrolling by the user
fn scroll_by_user<'js>(ctx: Ctx<'js>, element: Value<'js>, x: f64, y: f64) -> bool {
    let Some(id) = host_node_id(&ctx, &element) else {
        return false;
    };
    let Some(world) = active_world(&ctx, id) else {
        return false;
    };
    let world = world.borrow();
    let scrolled = {
        let Some(mut parsed) = world.document_mut(id) else {
            return false;
        };
        let mut document = parsed.base_mut();
        document.resolve_if_needed(world.runtime.animation_seconds());
        document.scroll_by_user(id, x, y)
    };
    if scrolled {
        // https://html.spec.whatwg.org/multipage/browsing-the-web.html#restore-scroll-position-data
        world.doc_mut().scroll_restore = None;
    }
    scrolled
}

crate::js::host_fn::host_fn!(wrap_scroll_by_user = scroll_by_user(ctx, element: Value<'js>, x: f64, y: f64) -> bool);
crate::js::host_fn::host_fn!(wrap_viewport_scroll_offset = viewport_scroll_offset(ctx, ) -> Vec<f64>);
crate::js::host_fn::host_fn!(wrap_scroll_viewport = scroll_viewport(ctx, x: f64, y: f64, behavior: Value<'js>) -> try Promise<'js>);
crate::js::host_fn::host_fn!(wrap_host_element_scroll_position = host_element_scroll_position(ctx, element: Value<'js>, vertical: bool) -> f64);
crate::js::host_fn::host_fn!(wrap_host_scroll_element = host_scroll_element(ctx, element: Value<'js>, x: f64, y: f64, behavior: Value<'js>) -> try Promise<'js>);
