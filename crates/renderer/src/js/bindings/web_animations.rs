// https://drafts.csswg.org/web-animations-1/

use std::sync::atomic::{AtomicU64, Ordering};

use layout::script_animations::{
    CompositeOperation, EffectProgress, KeyframeInput, TargetPseudo, css_property_is_animatable,
};
use rquickjs::{Array, Ctx, Exception, Object, Result, Value};

use super::{host_node_id, world, wrap_node};
use crate::dom::tree::NodeId;
use crate::js::deferred::evaluated_host_function;

// https://drafts.csswg.org/web-animations-1/#document-timelines
#[derive(Default)]
pub(crate) struct AnimationClock {
    frame_time: f64,
    update_requested: bool,
}

impl AnimationClock {
    pub(crate) fn update_requested(&self) -> bool {
        self.update_requested
    }
}

// https://drafts.csswg.org/web-animations-1/#animation-composite-order — a page can animate the elements of another document, so every document takes its order from one list.
static NEXT_ORDER: AtomicU64 = AtomicU64::new(1);

// https://drafts.csswg.org/web-animations-1/#update-animations-and-send-events
pub(crate) fn update_animations(ctx: &Ctx<'_>, frame_time: f64) -> Result<()> {
    {
        let world = world(ctx)?;
        let mut world = world.borrow_mut();
        let clock = &mut world.handles.animation_clock;
        clock.frame_time = frame_time;
        clock.update_requested = false;
    }
    match evaluated_host_function(ctx, "__tbUpdateAnimations")? {
        Some(update) => update.call(()),
        None => Ok(()),
    }
}

// https://drafts.csswg.org/web-animations-1/#waiting-for-the-associated-effect
pub(crate) fn start_pending_animations(ctx: &Ctx<'_>) -> Result<()> {
    match evaluated_host_function(ctx, "__tbStartPendingAnimations")? {
        Some(start) => start.call(()),
        None => Ok(()),
    }
}

// https://drafts.csswg.org/web-animations-1/#pending-animation-event-queue
pub(crate) fn send_playback_events(ctx: &Ctx<'_>) -> Result<()> {
    match evaluated_host_function(ctx, "__tbSendAnimationEvents")? {
        Some(send) => send.call(()),
        None => Ok(()),
    }
}

pub(super) fn install(ctx: &Ctx<'_>) -> Result<()> {
    let bridge = crate::js::bridge::object(ctx)?;
    crate::js::host_fn::register_host_fns!(
        bridge,
        ctx,
        [
            ("__tb_associated_document", 0, wrap_associated_document),
            ("__tb_animation_frame_time", 0, wrap_animation_frame_time),
            (
                "__tb_request_animation_update",
                0,
                wrap_request_animation_update
            ),
            ("__tb_next_animation_order", 0, wrap_next_animation_order),
            ("__tb_property_animatable", 1, wrap_property_animatable),
            ("__tb_parse_easing", 1, wrap_parse_easing),
            ("__tb_is_animation_range", 1, wrap_is_animation_range),
            ("__tb_ease", 3, wrap_ease),
            ("__tb_keyframe_value", 2, wrap_keyframe_value),
            (
                "__tb_define_script_animation",
                4,
                wrap_define_script_animation
            ),
            (
                "__tb_set_script_animation_progress",
                5,
                wrap_set_script_animation_progress
            ),
            (
                "__tb_remove_script_animation",
                2,
                wrap_remove_script_animation
            ),
            (
                "__tb_script_animation_properties",
                2,
                wrap_script_animation_properties
            ),
            (
                "__tb_commit_script_animation",
                2,
                wrap_commit_script_animation
            ),
            (
                "__tb_script_animation_targets",
                1,
                wrap_script_animation_targets
            ),
            ("__tb_is_being_rendered", 1, wrap_is_being_rendered),
        ],
    );
    Ok(())
}

// https://html.spec.whatwg.org/multipage/nav-history-apis.html#concept-document-window
fn associated_document(ctx: Ctx<'_>) -> Result<Value<'_>> {
    let document = world(&ctx)?
        .borrow()
        .with_main_document(|parsed| parsed.base().root_node().id);
    match document {
        Some(document) => wrap_node(&ctx, document),
        None => Err(Exception::throw_internal(&ctx, "missing document")),
    }
}

fn animation_frame_time(ctx: Ctx<'_>) -> Result<f64> {
    Ok(world(&ctx)?.borrow().handles.animation_clock.frame_time)
}

fn request_animation_update(ctx: Ctx<'_>) -> Result<()> {
    world(&ctx)?
        .borrow_mut()
        .handles
        .animation_clock
        .update_requested = true;
    Ok(())
}

fn next_animation_order() -> f64 {
    crate::js::bridge::js_number(NEXT_ORDER.fetch_add(1, Ordering::Relaxed))
}

fn property_animatable(property: String) -> bool {
    css_property_is_animatable(&property)
}

fn main_base<T>(ctx: &Ctx<'_>, read: impl FnOnce(&layout::BaseDocument) -> T) -> Result<T> {
    let world = world(ctx)?;
    let world = world.borrow();
    let Some(parsed) = world.main_document() else {
        return Err(Exception::throw_internal(ctx, "missing document"));
    };
    Ok(read(&parsed.document.base))
}

// https://drafts.csswg.org/web-animations-1/#dom-effecttiming-easing
fn parse_easing(ctx: Ctx<'_>, easing: String) -> Result<Option<String>> {
    main_base(&ctx, |base| base.serialize_easing(&easing))
}

fn is_animation_range(ctx: Ctx<'_>, range: String) -> Result<bool> {
    main_base(&ctx, |base| base.is_animation_range(&range))
}

fn ease(ctx: Ctx<'_>, easing: String, progress: f64, before: bool) -> Result<f64> {
    let eased = main_base(&ctx, |base| base.ease(&easing, progress, before))?;
    eased.ok_or_else(|| Exception::throw_internal(&ctx, "invalid easing"))
}

fn keyframe_value(ctx: Ctx<'_>, property: String, value: String) -> Result<Option<String>> {
    main_base(&ctx, |base| {
        base.serialize_keyframe_value(&property, &value)
    })
}

fn target_node<'js>(ctx: &Ctx<'js>, target: &Value<'js>) -> Result<NodeId> {
    host_node_id(ctx, target).ok_or_else(|| Exception::throw_type(ctx, "target is not a node"))
}

fn composite_order(ctx: &Ctx<'_>, order: f64) -> Result<u64> {
    crate::js::bridge::enforce_range_u64(order)
        .ok_or_else(|| Exception::throw_internal(ctx, "invalid composite order"))
}

fn composite_operation(ctx: &Ctx<'_>, composite: &str) -> Result<CompositeOperation> {
    match composite {
        "replace" => Ok(CompositeOperation::Replace),
        "add" => Ok(CompositeOperation::Add),
        "accumulate" => Ok(CompositeOperation::Accumulate),
        _ => Err(Exception::throw_internal(
            ctx,
            "invalid composite operation",
        )),
    }
}

// https://drafts.csswg.org/web-animations-1/#dom-keyframeeffect-setkeyframes
fn keyframe<'js>(ctx: &Ctx<'js>, keyframe: &Object<'js>) -> Result<KeyframeInput> {
    let declarations: Array = keyframe.get("declarations")?;
    let mut pairs = Vec::with_capacity(declarations.len() / 2);
    for index in (0..declarations.len()).step_by(2) {
        pairs.push((declarations.get(index)?, declarations.get(index + 1)?));
    }
    let composite: String = keyframe.get("composite")?;
    Ok(KeyframeInput {
        offset: keyframe.get("offset")?,
        easing: keyframe.get("easing")?,
        composite: composite_operation(ctx, &composite)?,
        declarations: pairs,
    })
}

fn define_script_animation<'js>(
    ctx: Ctx<'js>,
    order: f64,
    target: Value<'js>,
    pseudo: String,
    keyframes: Array<'js>,
) -> Result<()> {
    let order = composite_order(&ctx, order)?;
    let node = target_node(&ctx, &target)?;
    let pseudo = match pseudo.as_str() {
        "" => None,
        "::before" => Some(TargetPseudo::Before),
        "::after" => Some(TargetPseudo::After),
        _ => return Err(Exception::throw_internal(&ctx, "invalid pseudo-element")),
    };
    let mut parsed_keyframes = Vec::with_capacity(keyframes.len());
    for index in 0..keyframes.len() {
        parsed_keyframes.push(keyframe(&ctx, &keyframes.get(index)?)?);
    }
    let world = world(&ctx)?;
    let world = world.borrow();
    if let Some(mut parsed) = world.document_mut(node) {
        parsed
            .base_mut()
            .set_script_animation(order, node, pseudo, &parsed_keyframes);
    }
    Ok(())
}

fn set_script_animation_progress<'js>(
    ctx: Ctx<'js>,
    order: f64,
    target: Value<'js>,
    progress: Option<f64>,
    before: bool,
    repeated: f64,
) -> Result<()> {
    let order = composite_order(&ctx, order)?;
    let repeated = crate::js::bridge::enforce_range_u64(repeated)
        .ok_or_else(|| Exception::throw_internal(&ctx, "invalid iteration"))?;
    let node = target_node(&ctx, &target)?;
    let world = world(&ctx)?;
    let world = world.borrow();
    if let Some(mut parsed) = world.document_mut(node) {
        let progress = progress.map(|progress| EffectProgress {
            progress,
            before,
            repeated,
        });
        parsed
            .base_mut()
            .set_script_animation_progress(order, progress);
    }
    Ok(())
}

fn remove_script_animation<'js>(ctx: Ctx<'js>, order: f64, target: Value<'js>) -> Result<()> {
    let order = composite_order(&ctx, order)?;
    let node = target_node(&ctx, &target)?;
    let world = world(&ctx)?;
    let world = world.borrow();
    if let Some(mut parsed) = world.document_mut(node) {
        parsed.base_mut().remove_script_animation(order);
    }
    Ok(())
}

// https://drafts.csswg.org/web-animations-1/#target-property
fn script_animation_properties<'js>(
    ctx: Ctx<'js>,
    order: f64,
    target: Value<'js>,
) -> Result<Vec<String>> {
    let order = composite_order(&ctx, order)?;
    let node = target_node(&ctx, &target)?;
    let world = world(&ctx)?;
    let world = world.borrow();
    let Some(parsed) = world.document(node) else {
        return Ok(Vec::new());
    };
    Ok(parsed.base().script_animation_properties(order))
}

// https://drafts.csswg.org/web-animations-1/#dom-animation-commitstyles
fn commit_script_animation<'js>(
    ctx: Ctx<'js>,
    order: f64,
    target: Value<'js>,
) -> Result<Vec<String>> {
    let order = composite_order(&ctx, order)?;
    let node = target_node(&ctx, &target)?;
    let world = world(&ctx)?;
    let world = world.borrow();
    let Some(mut parsed) = world.document_mut(node) else {
        return Ok(Vec::new());
    };
    let committed = parsed.base_mut().commit_script_animation(order);
    Ok(committed
        .into_iter()
        .flat_map(|(property, value)| [property, value])
        .collect())
}

// https://drafts.csswg.org/web-animations-1/#dom-documentorshadowroot-getanimations — "Returns the set of relevant animations" after it flushes pending style changes.
fn script_animation_targets<'js>(ctx: Ctx<'js>, root: Value<'js>) -> Result<Array<'js>> {
    let root = target_node(&ctx, &root)?;
    let targets: Vec<NodeId> = {
        let world = world(&ctx)?;
        let world = world.borrow();
        let Some(mut parsed) = world.document_mut(root) else {
            return Array::new(ctx.clone());
        };
        let base = &mut parsed.base_mut();
        base.resolve_if_needed(world.runtime.animation_seconds());
        base.script_animation_targets().collect()
    };
    let array = Array::new(ctx.clone())?;
    for (index, target) in targets.into_iter().enumerate() {
        array.set(index, wrap_node(&ctx, target)?)?;
    }
    Ok(array)
}

// https://html.spec.whatwg.org/multipage/rendering.html#being-rendered
fn is_being_rendered<'js>(ctx: Ctx<'js>, element: Value<'js>) -> Result<bool> {
    let node = target_node(&ctx, &element)?;
    let world = world(&ctx)?;
    let world = world.borrow();
    let Some(mut parsed) = world.document_mut(node) else {
        return Ok(false);
    };
    let base = &mut parsed.base_mut();
    base.resolve_if_needed(world.runtime.animation_seconds());
    Ok(base
        .get_node(node)
        .is_some_and(|node| node.flags.is_in_document())
        && base
            .styles()
            .primary_styles(node)
            .is_some_and(|style| !style.get_box().get_display().is_none()))
}

crate::js::host_fn::host_fn!(wrap_associated_document = associated_document(ctx) -> try Value<'js>);
crate::js::host_fn::host_fn!(wrap_animation_frame_time = animation_frame_time(ctx) -> try f64);
crate::js::host_fn::host_fn!(wrap_request_animation_update = request_animation_update(ctx) -> try ());
crate::js::host_fn::host_fn!(wrap_next_animation_order = next_animation_order() -> f64);
crate::js::host_fn::host_fn!(wrap_property_animatable = property_animatable(property: String) -> bool);
crate::js::host_fn::host_fn!(wrap_parse_easing = parse_easing(ctx, easing: String) -> try Option<String>);
crate::js::host_fn::host_fn!(wrap_is_animation_range = is_animation_range(ctx, range: String) -> try bool);
crate::js::host_fn::host_fn!(wrap_ease = ease(ctx, easing: String, progress: f64, before: bool) -> try f64);
crate::js::host_fn::host_fn!(wrap_keyframe_value = keyframe_value(ctx, property: String, value: String) -> try Option<String>);
crate::js::host_fn::host_fn!(wrap_define_script_animation = define_script_animation(ctx, order: f64, target: Value<'js>, pseudo: String, keyframes: Array<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_set_script_animation_progress = set_script_animation_progress(ctx, order: f64, target: Value<'js>, progress: Option<f64>, before: bool, repeated: f64) -> try ());
crate::js::host_fn::host_fn!(wrap_remove_script_animation = remove_script_animation(ctx, order: f64, target: Value<'js>) -> try ());
crate::js::host_fn::host_fn!(wrap_script_animation_properties = script_animation_properties(ctx, order: f64, target: Value<'js>) -> try Vec<String>);
crate::js::host_fn::host_fn!(wrap_commit_script_animation = commit_script_animation(ctx, order: f64, target: Value<'js>) -> try Vec<String>);
crate::js::host_fn::host_fn!(wrap_script_animation_targets = script_animation_targets(ctx, root: Value<'js>) -> try Array<'js>);
crate::js::host_fn::host_fn!(wrap_is_being_rendered = is_being_rendered(ctx, element: Value<'js>) -> try bool);
