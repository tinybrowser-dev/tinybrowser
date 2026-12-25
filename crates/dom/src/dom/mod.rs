// https://dom.spec.whatwg.org/#concept-node-adopt

pub mod accessibility;
pub mod adoption;
pub mod caret;
pub mod custom_element_registry;
pub mod equality;
pub mod forms;
pub mod grapheme;
pub mod highlight;
pub mod input;
pub mod insertion;
pub mod microsyntaxes;
pub mod namespaces;
pub mod parse;
pub mod range;
pub mod range_geometry;
pub mod serialization;
pub mod slots;
pub mod text;
pub mod tree;

// https://html.spec.whatwg.org/multipage/interactive-elements.html#queue-a-details-toggle-event-task
// https://html.spec.whatwg.org/multipage/interactive-elements.html#queue-a-dialog-toggle-event-task
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToggleState {
    Open,
    Closed,
}

impl ToggleState {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Open => "open",
            Self::Closed => "closed",
        }
    }

    #[must_use]
    pub const fn is_open(self) -> bool {
        matches!(self, Self::Open)
    }
}
// https://dom.spec.whatwg.org/#dom-domerror
#[derive(Clone, Copy, Debug)]
pub enum TreeError {
    Stale,
    Hierarchy,
    NotFound,
}

impl std::fmt::Display for TreeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stale => f.write_str("stale node handle"),
            Self::Hierarchy => f.write_str("hierarchy or content model forbids this operation"),
            Self::NotFound => f.write_str("target has no parent to insert beside"),
        }
    }
}
