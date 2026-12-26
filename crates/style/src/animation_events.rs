// https://drafts.csswg.org/css-animations-1/#events
// https://drafts.csswg.org/css-transitions-1/#transition-events

use dom::NodeId;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimationEventKind {
    // https://drafts.csswg.org/css-animations-1/#eventdef-animationevent-animationstart
    AnimationStart,
    // https://drafts.csswg.org/css-animations-1/#eventdef-animationevent-animationiteration
    AnimationIteration,
    // https://drafts.csswg.org/css-animations-1/#eventdef-animationevent-animationend
    AnimationEnd,
    // https://drafts.csswg.org/css-animations-2/#eventdef-animationevent-animationcancel
    AnimationCancel,
    // https://drafts.csswg.org/css-transitions-1/#eventdef-transitionevent-transitionrun
    TransitionRun,
    // https://drafts.csswg.org/css-transitions-1/#eventdef-transitionevent-transitionstart
    TransitionStart,
    // https://drafts.csswg.org/css-transitions-1/#eventdef-transitionevent-transitionend
    TransitionEnd,
    // https://drafts.csswg.org/css-transitions-1/#eventdef-transitionevent-transitioncancel
    TransitionCancel,
}

impl AnimationEventKind {
    #[must_use]
    pub fn event_type(self) -> &'static str {
        match self {
            Self::AnimationStart => "animationstart",
            Self::AnimationIteration => "animationiteration",
            Self::AnimationEnd => "animationend",
            Self::AnimationCancel => "animationcancel",
            Self::TransitionRun => "transitionrun",
            Self::TransitionStart => "transitionstart",
            Self::TransitionEnd => "transitionend",
            Self::TransitionCancel => "transitioncancel",
        }
    }

    #[must_use]
    pub fn is_transition(self) -> bool {
        matches!(
            self,
            Self::TransitionRun
                | Self::TransitionStart
                | Self::TransitionEnd
                | Self::TransitionCancel
        )
    }
}

#[derive(Debug, Clone)]
pub struct PendingAnimationEvent {
    // https://drafts.csswg.org/css-animations-1/#event-animationevent
    pub target: NodeId,
    pub kind: AnimationEventKind,
    pub name: String,
    pub pseudo_element: String,
    // https://drafts.csswg.org/css-animations-1/#dom-animationevent-elapsedtime
    pub elapsed_time: f64,
}
