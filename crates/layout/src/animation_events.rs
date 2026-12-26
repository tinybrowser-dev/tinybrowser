pub use style::animation_events::{AnimationEventKind, PendingAnimationEvent};

impl crate::document::BaseDocument {
    pub fn has_pending_animation_events(&self) -> bool {
        !self.pending_animation_events.is_empty()
    }

    pub fn take_pending_animation_events(&mut self) -> Vec<PendingAnimationEvent> {
        std::mem::take(&mut self.pending_animation_events)
    }
}
