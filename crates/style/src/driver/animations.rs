// https://drafts.csswg.org/css-animations/#events
// https://drafts.csswg.org/css-transitions/#transition-events

use std::collections::HashMap;
use std::sync::atomic::Ordering;

use servo_style::animation::{
    Animation, AnimationSetKey, AnimationState, DocumentAnimationSet, ElementAnimationSet,
    KeyframesIterationState, Transition,
};
use servo_style::invalidation::element::restyle_hints::RestyleHint;

use crate::animation_events::{AnimationEventKind, PendingAnimationEvent};
use crate::{StyleTable, node_for_opaque};
use dom::{NodeId, NodeTree};

pub struct AnimationDriver {
    now: f64,
    events: Vec<PendingAnimationEvent>,
    animation_counts: HashMap<AnimationSetKey, usize>,
}

impl AnimationDriver {
    #[must_use]
    pub fn new(now: f64) -> Self {
        Self {
            now,
            events: Vec::new(),
            animation_counts: HashMap::new(),
        }
    }

    pub fn advance(
        &mut self,
        animations: &DocumentAnimationSet,
        nodes: &mut NodeTree,
        styles: &mut StyleTable,
    ) {
        let Self {
            now,
            events,
            animation_counts,
        } = self;
        let now = *now;
        let mut sets = animations.sets.write();
        for (key, set) in sets.iter_mut() {
            let Some(node_id) = node_for_opaque(nodes, key.node) else {
                set.animations.clear();
                set.transitions.clear();
                continue;
            };

            let in_document = nodes
                .get(node_id)
                .is_some_and(|node| node.flags.is_in_document());
            if !in_document {
                let animation_count = set.animations.len();
                SetEvents::new(node_id, key, events).cancel_all(set, animation_count, now);
                set.animations.clear();
                set.transitions.clear();
                continue;
            }

            if set.needs_animation_ticks() {
                styles.set_restyle_hint(nodes, node_id, RestyleHint::RESTYLE_SELF);
            }

            if !set.animations.is_empty() {
                animation_counts.insert(key.clone(), set.animations.len());
            }

            let mut set_events = SetEvents::new(node_id, key, events);

            for animation in &mut set.animations {
                if let AnimationState::Paused(progress) = animation.state {
                    animation.started_at = now - progress * animation.duration;
                }

                if animation.state == AnimationState::Pending && animation.started_at <= now {
                    animation.state = AnimationState::Running;
                    set_events.animation_start(animation);
                }

                let mut iterated = false;
                while animation.iterate_if_necessary(now) {
                    iterated = true;
                }

                if animation.state == AnimationState::Running && animation.has_ended(now) {
                    animation.state = AnimationState::Finished;
                    set_events.animation_end(animation);
                } else if iterated {
                    set_events.animation_iteration(animation);
                }
            }

            for transition in &mut set.transitions {
                if transition.state == AnimationState::Pending && transition.start_time <= now {
                    transition.state = AnimationState::Running;
                    set_events.transition_start(transition);
                }
                if transition.state == AnimationState::Running && transition.has_ended(now) {
                    transition.state = AnimationState::Finished;
                    set_events.transition_end(transition);
                }
            }
        }
    }

    pub fn finish(
        self,
        animations: &DocumentAnimationSet,
        nodes: &NodeTree,
        styles: &StyleTable,
        tree_path: impl Fn(NodeId) -> Vec<usize>,
    ) -> Vec<PendingAnimationEvent> {
        let Self {
            now,
            mut events,
            animation_counts,
        } = self;
        let mut sets = animations.sets.write();
        for (key, set) in sets.iter_mut() {
            let Some(node_id) = node_for_opaque(nodes, key.node) else {
                set.animations.clear();
                set.transitions.clear();
                continue;
            };
            let mut set_events = SetEvents::new(node_id, key, &mut events);
            let old_animation_count = animation_counts.get(key).copied().unwrap_or(0);

            if !is_rendered(nodes, styles, node_id) {
                set_events.cancel_all(set, old_animation_count, now);
                set.animations.clear();
                set.transitions.clear();
                continue;
            }

            for (idx, animation) in set.animations.iter_mut().enumerate() {
                match animation.state {
                    AnimationState::Canceled => {
                        if !animation_had_finished(animation, now) {
                            set_events.animation_cancel(animation, now);
                        }
                    }
                    AnimationState::Pending if animation.is_new && animation.started_at <= now => {
                        animation.state = AnimationState::Running;
                        set_events.animation_start(animation);
                    }
                    AnimationState::Paused(progress)
                        if idx >= old_animation_count && progress >= 0.0 =>
                    {
                        set_events.animation_start(animation);
                    }
                    _ => {}
                }
                animation.is_new = false;
            }

            for transition in &mut set.transitions {
                if transition.state == AnimationState::Canceled {
                    if !transition.is_new && !transition.has_ended(now) {
                        set_events.transition_cancel(transition, now);
                    }
                } else if transition.is_new {
                    set_events.transition_run(transition);
                    if transition.state == AnimationState::Pending && transition.start_time <= now {
                        transition.state = AnimationState::Running;
                        set_events.transition_start(transition);
                    }
                }
                transition.is_new = false;
            }

            set.clear_canceled_animations();
        }
        let mut finished = Vec::new();
        sets.retain(|key, state| {
            let keep = !state.is_empty();
            if !keep {
                finished.push(key.node);
            }
            keep
        });
        for node in finished {
            if sets.keys().any(|key| key.node == node) {
                continue;
            }
            let Some(node_id) = node_for_opaque(nodes, node) else {
                continue;
            };
            if styles.script_rules(node_id).is_some() {
                continue;
            }
            if let Some(slot) = styles.get(node_id) {
                slot.may_have_animations.store(false, Ordering::Relaxed);
            }
        }
        drop(sets);

        if events.len() > 1 {
            let mut targets: Vec<NodeId> = events.iter().map(|event| event.target).collect();
            targets.sort_unstable();
            targets.dedup();
            targets.retain(|&node_id| {
                let node = nodes.get(node_id);
                node.is_some_and(|node| node.flags.is_in_document())
            });
            targets.sort_by_cached_key(|&node_id| tree_path(node_id));
            let tree_order: HashMap<NodeId, usize> = targets.into_iter().zip(0..).collect();
            events.sort_by_key(|event| {
                let tree_order = tree_order.get(&event.target).copied();
                (
                    tree_order.unwrap_or(usize::MAX),
                    pseudo_element_order(&event.pseudo_element),
                )
            });
        }

        events
    }
}

fn is_rendered(nodes: &NodeTree, styles: &StyleTable, node_id: NodeId) -> bool {
    nodes.get(node_id).is_some_and(|node| {
        node.flags.is_in_document()
            && styles
                .primary_styles(node_id)
                .is_some_and(|style| !style.get_box().display.is_none())
    })
}

fn pseudo_element_order(pseudo_element: &str) -> u8 {
    match pseudo_element {
        "" => 0,
        "::marker" => 1,
        "::before" => 2,
        "::after" => 3,
        _ => 4,
    }
}

struct SetEvents<'a> {
    node_id: NodeId,
    pseudo_element: String,
    events: &'a mut Vec<PendingAnimationEvent>,
}

impl<'a> SetEvents<'a> {
    fn new(
        node_id: NodeId,
        key: &AnimationSetKey,
        events: &'a mut Vec<PendingAnimationEvent>,
    ) -> Self {
        let pseudo_element = key
            .pseudo_element
            .as_ref()
            .map_or_default(cssparser::ToCss::to_css_string);
        Self {
            node_id,
            pseudo_element,
            events,
        }
    }

    fn push(&mut self, kind: AnimationEventKind, name: String, elapsed: f64) {
        self.events.push(PendingAnimationEvent {
            target: self.node_id,
            kind,
            name,
            pseudo_element: self.pseudo_element.clone(),
            #[expect(
                clippy::cast_possible_truncation,
                reason = "CSS AnimationEvent.elapsedTime rounds to single-precision float"
            )]
            elapsed_time: f64::from(elapsed as f32),
        });
    }

    fn animation_start(&mut self, animation: &Animation) {
        let elapsed = (-animation.delay).clamp(0.0, active_duration(animation));
        self.push(
            AnimationEventKind::AnimationStart,
            animation.name.to_string(),
            elapsed,
        );
    }

    fn animation_iteration(&mut self, animation: &Animation) {
        let elapsed = completed_iterations(animation) * animation.duration;
        self.push(
            AnimationEventKind::AnimationIteration,
            animation.name.to_string(),
            elapsed,
        );
    }

    fn animation_end(&mut self, animation: &Animation) {
        self.push(
            AnimationEventKind::AnimationEnd,
            animation.name.to_string(),
            active_duration(animation),
        );
    }

    fn cancel_all(&mut self, set: &ElementAnimationSet, old_animation_count: usize, now: f64) {
        for animation in &set.animations[..old_animation_count.min(set.animations.len())] {
            let canceled = match animation.state {
                AnimationState::Finished => false,
                AnimationState::Canceled => !animation_had_finished(animation, now),
                _ => true,
            };
            if canceled {
                self.animation_cancel(animation, now);
            }
        }
        for transition in &set.transitions {
            let canceled = match transition.state {
                _ if transition.is_new => false,
                AnimationState::Finished => false,
                AnimationState::Canceled => !transition.has_ended(now),
                _ => true,
            };
            if canceled {
                self.transition_cancel(transition, now);
            }
        }
    }

    fn animation_cancel(&mut self, animation: &Animation, now: f64) {
        let elapsed =
            completed_iterations(animation) * animation.duration + (now - animation.started_at);
        let elapsed = elapsed.clamp(0.0, active_duration(animation));
        self.push(
            AnimationEventKind::AnimationCancel,
            animation.name.to_string(),
            elapsed,
        );
    }

    fn transition_run(&mut self, transition: &Transition) {
        let name = transition
            .property_animation
            .property_id()
            .name()
            .into_owned();
        self.push(AnimationEventKind::TransitionRun, name, 0.0);
    }

    fn transition_start(&mut self, transition: &Transition) {
        let duration = transition.property_animation.duration;
        let name = transition
            .property_animation
            .property_id()
            .name()
            .into_owned();
        self.push(
            AnimationEventKind::TransitionStart,
            name,
            (-transition.delay).clamp(0.0, duration),
        );
    }

    fn transition_end(&mut self, transition: &Transition) {
        let name = transition
            .property_animation
            .property_id()
            .name()
            .into_owned();
        self.push(
            AnimationEventKind::TransitionEnd,
            name,
            transition.property_animation.duration,
        );
    }

    fn transition_cancel(&mut self, transition: &Transition, now: f64) {
        let duration = transition.property_animation.duration;
        let elapsed = (now - transition.start_time).clamp(0.0, duration);
        let name = transition
            .property_animation
            .property_id()
            .name()
            .into_owned();
        self.push(AnimationEventKind::TransitionCancel, name, elapsed);
    }
}

fn completed_iterations(animation: &Animation) -> f64 {
    match animation.iteration_state {
        KeyframesIterationState::Finite(current, _)
        | KeyframesIterationState::Infinite(current) => current,
    }
}

fn active_duration(animation: &Animation) -> f64 {
    match animation.iteration_state {
        KeyframesIterationState::Finite(_, max) => max * animation.duration,
        KeyframesIterationState::Infinite(_) => f64::INFINITY,
    }
}

fn animation_had_finished(animation: &Animation, now: f64) -> bool {
    match animation.iteration_state {
        KeyframesIterationState::Finite(current, max) => {
            let remaining = max - current;
            remaining <= 1.0 && (now - animation.started_at) / animation.duration >= remaining
        }
        KeyframesIterationState::Infinite(_) => false,
    }
}
