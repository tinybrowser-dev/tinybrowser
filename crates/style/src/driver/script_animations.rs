// https://drafts.csswg.org/web-animations-1/#animation-effects
// https://drafts.csswg.org/web-animations-1/#combining-effects

use std::collections::{BTreeMap, HashMap, HashSet};

use dom::NodeId;
use servo_style::animation::{AnimationSetKey, AnimationState};
use servo_style::context::{CascadeInputs, StyleContext};
use servo_style::dom::{TElement, TNode};
use servo_style::logical_geometry::WritingMode;
use servo_style::properties::animated_properties::{AnimationValue, AnimationValueMap};
use servo_style::properties::{
    ComputedValues, OwnedPropertyDeclarationId, PropertyDeclarationBlock, PropertyDeclarationIdSet,
};
use servo_style::rule_tree::{
    CascadeLevel, CascadeOrigin, RuleCascadeFlags, StrongRuleNode, StyleSource,
};
use servo_style::selector_parser::PseudoElement;
use servo_style::servo_arc::Arc as ServoArc;
use servo_style::shared_lock::{Locked, SharedRwLockReadGuard};
use servo_style::style_resolver::{
    PrimaryStyle, PseudoElementResolution, ResolvedStyle, StyleResolverForElement,
};
use servo_style::stylesheets::layer_rule::LayerOrder;
use servo_style::stylist::RuleInclusion;
use servo_style::values::animated::{Animate, Procedure};
use servo_style::values::computed::TimingFunction;
use servo_style::values::generics::easing::{BeforeFlag, TimingKeyword};

use super::dom::{StyleNode, StyleView};

const EASING_PRECISION: f64 = 1e-7;

// https://drafts.csswg.org/web-animations-1/#the-compositeoperation-enumeration
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CompositeOperation {
    Replace,
    Add,
    Accumulate,
}

// https://drafts.csswg.org/web-animations-1/#effect-target
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct EffectTarget {
    pub node: NodeId,
    pub pseudo: Option<PseudoElement>,
}

// https://drafts.csswg.org/web-animations-1/#keyframes-section
pub struct EffectKeyframe {
    pub offset: f64,
    pub easing: TimingFunction,
    pub composite: CompositeOperation,
    pub declarations: ServoArc<Locked<PropertyDeclarationBlock>>,
}

// https://drafts.csswg.org/web-animations-1/#transformed-progress
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EffectProgress {
    pub progress: f64,
    pub before: bool,
    // https://drafts.csswg.org/web-animations-2/#the-iterationcompositeoperation-enumeration — how many finished iterations the value builds on.
    pub repeated: u64,
}

// https://drafts.csswg.org/web-animations-1/#animation-composite-order
pub type CompositeOrder = u64;

struct ScriptEffect {
    target: EffectTarget,
    keyframes: Vec<EffectKeyframe>,
    progress: Option<EffectProgress>,
    computed: Option<ComputedKeyframes>,
}

// https://drafts.csswg.org/web-animations-1/#calculating-computed-keyframes
struct ComputedKeyframes {
    base: ServoArc<ComputedValues>,
    properties: Vec<(OwnedPropertyDeclarationId, Vec<PropertyKeyframe>)>,
}

// https://drafts.csswg.org/web-animations-1/#the-effect-value-of-a-keyframe-animation-effect — a keyframe without a value is the neutral keyframe that step 6 adds.
struct PropertyKeyframe {
    offset: f64,
    easing: TimingFunction,
    composite: CompositeOperation,
    value: Option<AnimationValue>,
}

struct BaseStyle {
    rules: StrongRuleNode,
    parent: Option<ServoArc<ComputedValues>>,
    style: ServoArc<ComputedValues>,
}

struct TargetState {
    base: BaseStyle,
    values: AnimationValueMap,
    rule: ScriptRule,
}

// https://drafts.csswg.org/web-animations-1/#applying-the-composited-result
#[derive(Clone)]
pub struct ScriptRule {
    pub declarations: ServoArc<Locked<PropertyDeclarationBlock>>,
    pub properties: PropertyDeclarationIdSet,
}

#[derive(Default)]
pub struct ScriptAnimations {
    effects: BTreeMap<CompositeOrder, ScriptEffect>,
    targets: HashMap<EffectTarget, TargetState>,
}

struct ComposedStack {
    base: BaseStyle,
    current: ServoArc<ComputedValues>,
    values: AnimationValueMap,
    properties: PropertyDeclarationIdSet,
}

impl ScriptAnimations {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.effects.is_empty() && self.targets.is_empty()
    }

    #[must_use]
    pub fn target_count(&self) -> usize {
        self.targets.len()
    }

    pub fn set_effect(
        &mut self,
        order: CompositeOrder,
        target: EffectTarget,
        keyframes: Vec<EffectKeyframe>,
    ) {
        self.effects.insert(
            order,
            ScriptEffect {
                target,
                keyframes,
                progress: None,
                computed: None,
            },
        );
    }

    pub fn set_progress(
        &mut self,
        order: CompositeOrder,
        progress: Option<EffectProgress>,
    ) -> bool {
        let Some(effect) = self.effects.get_mut(&order) else {
            return false;
        };
        let changed = effect.progress != progress;
        effect.progress = progress;
        changed
    }

    pub fn remove_effect(&mut self, order: CompositeOrder) -> bool {
        self.effects.remove(&order).is_some()
    }

    pub fn clear_results(&mut self) {
        self.targets.clear();
    }

    pub fn targets(&self) -> impl Iterator<Item = NodeId> {
        self.effects.values().map(|effect| effect.target.node)
    }

    // https://drafts.csswg.org/web-animations-1/#target-property — an effect that never had a result has no writing mode, so its logical properties map as in horizontal text.
    #[must_use]
    pub fn target_properties(
        &self,
        order: CompositeOrder,
        guard: &SharedRwLockReadGuard<'_>,
    ) -> Vec<OwnedPropertyDeclarationId> {
        let Some(effect) = self.effects.get(&order) else {
            return Vec::new();
        };
        if let Some(computed) = &effect.computed {
            return computed
                .properties
                .iter()
                .map(|(property, _)| property.clone())
                .collect();
        }
        let mut seen = PropertyDeclarationIdSet::default();
        let mut properties = Vec::new();
        for keyframe in &effect.keyframes {
            for declaration in keyframe.declarations.read_with(guard).declarations() {
                let property = declaration.id().to_physical(WritingMode::horizontal_tb());
                if property.is_animatable() && seen.insert(property) {
                    properties.push(property.to_owned());
                }
            }
        }
        properties
    }

    // https://drafts.csswg.org/web-animations-1/#dom-animation-commitstyles
    pub fn committed_values<'a>(
        &mut self,
        order: CompositeOrder,
        context: &mut StyleContext<'_, StyleNode<'a>>,
        view: &'a StyleView<'a>,
    ) -> Vec<AnimationValue> {
        let Some(target) = self.effects.get(&order).map(|effect| effect.target.clone()) else {
            return Vec::new();
        };
        let Some(mut stack) = self.compose_target(&target, Some(order), context, view) else {
            return Vec::new();
        };
        self.target_properties(order, &view.guard.read())
            .into_iter()
            .filter_map(|property| stack.values.remove(&property))
            .collect()
    }

    // https://drafts.csswg.org/web-animations-1/#applying-the-composited-result
    pub fn compose<'a>(
        &mut self,
        context: &mut StyleContext<'_, StyleNode<'a>>,
        view: &'a StyleView<'a>,
    ) -> Vec<(EffectTarget, Option<ScriptRule>)> {
        let guard = view.guard;
        self.effects
            .retain(|_, effect| view.tree.contains_key(effect.target.node));
        let active: HashSet<EffectTarget> = self
            .effects
            .values()
            .filter(|effect| effect.progress.is_some())
            .map(|effect| effect.target.clone())
            .collect();
        let mut updates = Vec::new();
        self.targets.retain(|target, _| {
            let keep = active.contains(target);
            if !keep {
                updates.push((target.clone(), None));
            }
            keep
        });
        for target in active {
            let Some(stack) = self.compose_target(&target, None, context, view) else {
                if self.targets.remove(&target).is_some() {
                    updates.push((target, None));
                }
                continue;
            };
            if let Some(state) = self.targets.get_mut(&target)
                && state.values == stack.values
            {
                state.base = stack.base;
                if !stack.values.is_empty()
                    && !has_rule(&stack.current, state.rule.declarations.clone())
                {
                    updates.push((target, Some(state.rule.clone())));
                }
                continue;
            }
            let block = PropertyDeclarationBlock::from_animation_value_map(&stack.values);
            let rule = ScriptRule {
                declarations: ServoArc::new(guard.wrap(block)),
                properties: stack.properties,
            };
            self.targets.insert(
                target.clone(),
                TargetState {
                    base: stack.base,
                    values: stack.values,
                    rule: rule.clone(),
                },
            );
            updates.push((target, Some(rule)));
        }
        updates
    }

    // https://drafts.csswg.org/web-animations-1/#calculating-the-result-of-an-effect-stack
    fn compose_target<'a>(
        &mut self,
        target: &EffectTarget,
        limit: Option<CompositeOrder>,
        context: &mut StyleContext<'_, StyleNode<'a>>,
        view: &'a StyleView<'a>,
    ) -> Option<ComposedStack> {
        if !view.tree.contains_key(target.node) {
            return None;
        }
        let element = view.node(target.node);
        if !element.node().flags.is_in_document() {
            return None;
        }
        let (primary, current) = {
            let data = element.borrow_data()?;
            let primary = data.styles.primary.clone()?;
            let current = match &target.pseudo {
                None => primary.clone(),
                Some(pseudo) => data.styles.pseudos.get(pseudo)?.clone(),
            };
            (primary, current)
        };
        let mut cascade = TargetCascade {
            element,
            pseudo: target.pseudo.clone(),
            primary,
        };
        let cached = self.targets.get(target).map(|state| &state.base);
        let base = cascade.base_style(&current, cached, context);
        let (transitions, mut values) = declarative_values(element, target.pseudo.clone(), context);
        let mut properties = PropertyDeclarationIdSet::default();
        for (_, effect) in self
            .effects
            .iter_mut()
            .take_while(|(order, _)| limit.is_none_or(|limit| **order <= limit))
        {
            if effect.target != *target {
                continue;
            }
            let Some(progress) = effect.progress else {
                continue;
            };
            let computed = match effect.computed.take() {
                Some(computed) if ServoArc::ptr_eq(&computed.base, &base.style) => computed,
                _ => cascade.computed_keyframes(&base.style, &effect.keyframes, context),
            };
            for (property, keyframes) in &computed.properties {
                let underlying = || {
                    values
                        .get(property)
                        .or_else(|| transitions.get(property))
                        .cloned()
                        .or_else(|| {
                            AnimationValue::from_computed_values(
                                property.as_borrowed(),
                                &base.style,
                            )
                        })
                };
                if let Some(value) = effect_value(keyframes, progress, underlying) {
                    values.insert(property.clone(), value);
                    properties.insert(property.as_borrowed());
                }
            }
            effect.computed = Some(computed);
        }
        Some(ComposedStack {
            base,
            current,
            values,
            properties,
        })
    }
}

fn has_rule(
    style: &ComputedValues,
    declarations: ServoArc<Locked<PropertyDeclarationBlock>>,
) -> bool {
    let source = StyleSource::from_declarations(declarations);
    style
        .rules()
        .self_and_ancestors()
        .any(|node| node.style_source() == Some(&source))
}

// https://drafts.csswg.org/css-transitions-2/#animation-composite-order
// https://drafts.csswg.org/css-animations-2/#animation-composite-order
fn declarative_values(
    element: StyleNode<'_>,
    pseudo: Option<PseudoElement>,
    context: &StyleContext<'_, StyleNode<'_>>,
) -> (AnimationValueMap, AnimationValueMap) {
    let now = context.shared.current_time_for_animations;
    let key = AnimationSetKey::new(element.as_node().opaque(), pseudo);
    let sets = context.shared.animations.sets.read();
    let Some(set) = sets.get(&key) else {
        return (AnimationValueMap::default(), AnimationValueMap::default());
    };
    let transitions = set
        .transitions
        .iter()
        .filter(|transition| {
            matches!(
                transition.state,
                AnimationState::Pending | AnimationState::Running
            )
        })
        .map(|transition| {
            let value = transition.calculate_value(now);
            (value.id().to_owned(), value)
        })
        .collect();
    let animations = set
        .get_value_map_for_active_animations(now)
        .unwrap_or_default();
    (transitions, animations)
}

struct TargetCascade<'a> {
    element: StyleNode<'a>,
    pseudo: Option<PseudoElement>,
    primary: ServoArc<ComputedValues>,
}

impl<'a> TargetCascade<'a> {
    fn parent_style(&self) -> Option<ServoArc<ComputedValues>> {
        if self.pseudo.is_some() {
            return Some(self.primary.clone());
        }
        let parent = self.element.inheritance_parent()?;
        parent.borrow_data()?.styles.primary.clone()
    }

    fn cascade(
        &self,
        rules: StrongRuleNode,
        style: &ComputedValues,
        context: &mut StyleContext<'_, StyleNode<'a>>,
    ) -> ServoArc<ComputedValues> {
        let inputs = CascadeInputs {
            rules: Some(rules),
            visited_rules: style.visited_rules().cloned(),
            flags: style.flags.for_cascade_inputs(),
            included_cascade_flags: RuleCascadeFlags::empty(),
        };
        context.thread_local.current_dom_depth = self.element.as_node().depth();
        let mut resolver = StyleResolverForElement::new(
            self.element,
            context,
            RuleInclusion::All,
            PseudoElementResolution::IfApplicable,
        );
        match &self.pseudo {
            None => {
                resolver
                    .cascade_style_and_visited_with_default_parents(inputs)
                    .0
            }
            Some(pseudo) => {
                let primary = PrimaryStyle {
                    style: ResolvedStyle(self.primary.clone()),
                    reused_via_rule_node: false,
                };
                resolver
                    .cascade_style_and_visited_for_pseudo_with_default_parents(
                        inputs, pseudo, &primary,
                    )
                    .0
            }
        }
    }

    // https://drafts.csswg.org/web-animations-1/#underlying-value
    fn base_style(
        &mut self,
        current: &ServoArc<ComputedValues>,
        cached: Option<&BaseStyle>,
        context: &mut StyleContext<'_, StyleNode<'a>>,
    ) -> BaseStyle {
        let parent = self.parent_style();
        let rules = context
            .shared
            .stylist
            .rule_tree()
            .remove_animation_rules(current.rules());
        let Some(rules) = rules else {
            return BaseStyle {
                rules: current.rules().clone(),
                parent,
                style: current.clone(),
            };
        };
        if let Some(cached) = cached
            && cached.rules == rules
            && same_style(cached.parent.as_ref(), parent.as_ref())
        {
            return BaseStyle {
                rules,
                parent,
                style: cached.style.clone(),
            };
        }
        let style = self.cascade(rules.clone(), current, context);
        BaseStyle {
            rules,
            parent,
            style,
        }
    }

    // https://drafts.csswg.org/web-animations-1/#calculating-computed-keyframes — the transition level keeps an important author declaration from hiding the value of a keyframe.
    fn computed_keyframes(
        &mut self,
        base: &ServoArc<ComputedValues>,
        keyframes: &[EffectKeyframe],
        context: &mut StyleContext<'_, StyleNode<'a>>,
    ) -> ComputedKeyframes {
        let mut properties: Vec<(OwnedPropertyDeclarationId, Vec<PropertyKeyframe>)> = Vec::new();
        for keyframe in keyframes {
            let mut rules = base.rules().clone();
            context
                .shared
                .stylist
                .rule_tree()
                .replace_single_rule_at_level(
                    CascadeLevel::new(CascadeOrigin::Transitions),
                    LayerOrder::root(),
                    Some(keyframe.declarations.borrow_arc()),
                    &mut rules,
                );
            let style = self.cascade(rules, base, context);
            let mut seen = PropertyDeclarationIdSet::default();
            let block = keyframe
                .declarations
                .read_with(context.shared.guards.author);
            for declaration in block.declarations() {
                let property = declaration.id().to_physical(base.writing_mode);
                if !property.is_animatable() || !seen.insert(property) {
                    continue;
                }
                let Some(value) = AnimationValue::from_computed_values(property, &style) else {
                    continue;
                };
                let keyframe = PropertyKeyframe {
                    offset: keyframe.offset,
                    easing: keyframe.easing.clone(),
                    composite: keyframe.composite,
                    value: Some(value),
                };
                let property = property.to_owned();
                match properties.iter_mut().find(|(id, _)| *id == property) {
                    Some((_, keyframes)) => keyframes.push(keyframe),
                    None => properties.push((property, vec![keyframe])),
                }
            }
        }
        for (_, keyframes) in &mut properties {
            if keyframes.first().is_some_and(|first| first.offset > 0.0) {
                keyframes.insert(0, PropertyKeyframe::neutral(0.0));
            }
            if keyframes.last().is_some_and(|last| last.offset < 1.0) {
                keyframes.push(PropertyKeyframe::neutral(1.0));
            }
        }
        ComputedKeyframes {
            base: base.clone(),
            properties,
        }
    }
}

fn same_style(
    left: Option<&ServoArc<ComputedValues>>,
    right: Option<&ServoArc<ComputedValues>>,
) -> bool {
    match (left, right) {
        (None, None) => true,
        (Some(left), Some(right)) => ServoArc::ptr_eq(left, right),
        _ => false,
    }
}

impl PropertyKeyframe {
    fn neutral(offset: f64) -> Self {
        Self {
            offset,
            easing: TimingFunction::Keyword(TimingKeyword::Linear),
            composite: CompositeOperation::Add,
            value: None,
        }
    }

    // https://drafts.csswg.org/web-animations-1/#effect-composition
    fn effect_value(
        &self,
        underlying: &impl Fn() -> Option<AnimationValue>,
    ) -> Option<AnimationValue> {
        let Some(value) = &self.value else {
            return underlying();
        };
        let procedure = match self.composite {
            CompositeOperation::Replace => return Some(value.clone()),
            CompositeOperation::Add => Procedure::Add,
            CompositeOperation::Accumulate => Procedure::Accumulate { count: 1 },
        };
        let composed = underlying().and_then(|under| under.animate(value, procedure).ok());
        Some(composed.unwrap_or_else(|| value.clone()))
    }
}

// https://drafts.csswg.org/web-animations-1/#the-effect-value-of-a-keyframe-animation-effect
fn effect_value(
    keyframes: &[PropertyKeyframe],
    progress: EffectProgress,
    underlying: impl Fn() -> Option<AnimationValue>,
) -> Option<AnimationValue> {
    let at = progress.progress;
    let at_start = keyframes.iter().take_while(|frame| frame.offset <= 0.0);
    let at_end = keyframes
        .iter()
        .rev()
        .take_while(|frame| frame.offset >= 1.0);
    if at < 0.0 && at_start.clone().count() > 1 {
        return keyframes.first()?.effect_value(&underlying);
    }
    if at >= 1.0 && at_end.count() > 1 {
        return keyframes.last()?.effect_value(&underlying);
    }
    let start = keyframes
        .iter()
        .rposition(|frame| frame.offset <= at && frame.offset < 1.0)
        .or_else(|| at_start.count().checked_sub(1))?;
    let from = &keyframes[start];
    // https://drafts.csswg.org/web-animations-2/#the-effect-value-of-a-keyframe-animation-effect
    let accumulated = |value: AnimationValue| {
        let last = keyframes.last().and_then(|frame| frame.value.as_ref());
        match last {
            Some(last) if progress.repeated > 0 => {
                let count = progress.repeated;
                last.animate(&value, Procedure::Accumulate { count })
                    .unwrap_or(value)
            }
            _ => value,
        }
    };
    let from_value = accumulated(from.effect_value(&underlying)?);
    let Some(to) = keyframes.get(start + 1) else {
        return Some(from_value);
    };
    let to_value = accumulated(to.effect_value(&underlying)?);
    let distance = (at - from.offset) / (to.offset - from.offset);
    let flag = if progress.before {
        BeforeFlag::Set
    } else {
        BeforeFlag::Unset
    };
    let progress = from
        .easing
        .calculate_output(distance, flag, EASING_PRECISION);
    let interpolated = from_value.animate(&to_value, Procedure::Interpolate { progress });
    Some(interpolated.unwrap_or(if progress < 0.5 { from_value } else { to_value }))
}

// https://drafts.csswg.org/web-animations-1/#applying-the-composited-result — Stylo reads the rules of an element from `TElement::animation_rule`, but it has no such step for ::before and ::after.
pub fn apply_to_pseudo_elements<'a>(
    element: StyleNode<'a>,
    data: &mut servo_style::data::ElementData,
    context: &mut StyleContext<'_, StyleNode<'a>>,
) {
    let Some(rules) = element
        .styles()
        .and_then(|styles| styles.script_rules(element.node().id))
    else {
        return;
    };
    for (pseudo, rule) in rules {
        let Some(pseudo) = pseudo else {
            continue;
        };
        let (Some(primary), Some(style)) = (
            data.styles.primary.clone(),
            data.styles.pseudos.get(pseudo).cloned(),
        ) else {
            continue;
        };
        let mut node = style.rules().clone();
        context
            .shared
            .stylist
            .rule_tree()
            .replace_single_rule_at_level(
                CascadeLevel::new(CascadeOrigin::Animations),
                LayerOrder::root(),
                Some(rule.declarations.borrow_arc()),
                &mut node,
            );
        if node == *style.rules() {
            continue;
        }
        let cascade = TargetCascade {
            element,
            pseudo: Some(pseudo.clone()),
            primary,
        };
        let animated = cascade.cascade(node, &style, context);
        data.styles.pseudos.set(pseudo, animated);
    }
}
