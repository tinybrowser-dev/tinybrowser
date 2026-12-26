use crate::node_id::NodeId;

#[derive(Clone, Debug, Default, Copy, Eq, PartialEq)]
pub struct Point<T> {
    pub x: T,
    pub y: T,
}

impl Point<f64> {
    pub const ZERO: Self = Self { x: 0.0, y: 0.0 };
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct HitResult {
    pub node_id: NodeId,
    pub x: f32,
    pub y: f32,
    pub is_text: bool,
}

// https://drafts.csswg.org/cssom-view/#dom-document-elementsfrompoint
pub struct HitCollector {
    hits: Vec<HitResult>,
    first_only: bool,
}

impl HitCollector {
    #[must_use]
    pub fn first() -> Self {
        Self {
            hits: Vec::new(),
            first_only: true,
        }
    }

    #[must_use]
    pub fn all() -> Self {
        Self {
            hits: Vec::new(),
            first_only: false,
        }
    }

    #[must_use]
    pub fn into_hits(self) -> Vec<HitResult> {
        self.hits
    }

    #[must_use]
    pub fn done(&self) -> bool {
        self.first_only && !self.hits.is_empty()
    }

    pub fn push(&mut self, hit: HitResult) {
        self.hits.push(hit);
    }
}
