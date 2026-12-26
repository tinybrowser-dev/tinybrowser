pub(crate) mod document;
pub(crate) mod inline;
pub(crate) mod stylo_to_parley;

use dom::NodeId;

pub(crate) use inline::{EmptyInline, InlineLayoutBox, InlineLayoutBoxKind, RelativeInline};
pub use inline::{INLINE_BOX_CHAR, TextLayout, TextOffsetMap};

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TextBrush {
    pub id: NodeId,
}

impl TextBrush {
    pub(crate) fn from_id(id: NodeId) -> Self {
        Self { id }
    }
}
