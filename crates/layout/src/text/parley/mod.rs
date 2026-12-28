pub(crate) mod document;
pub(crate) mod inline;
pub(crate) mod stylo_to_parley;

use dom::NodeId;

pub use inline::{BoxEdges, ClampedLines, INLINE_BOX_CHAR, TextLayout, TextOffsetMap};
pub(crate) use inline::{
    ContentArea, EmptyInline, InlineElement, InlineLayoutBox, InlineLayoutBoxKind, RelativeInline,
};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TextBrush {
    pub id: NodeId,
}

impl TextBrush {
    pub(crate) fn from_id(id: NodeId) -> Self {
        Self { id }
    }
}
