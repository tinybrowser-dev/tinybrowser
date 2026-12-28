mod bidi;
mod builder;
mod collapse;
mod editor;
mod line_breaks;
mod offset_map;
mod text_transform;

pub use builder::{BuiltText, InlineBuilder, InlineBuilderScratch, TextAnchor};
pub use collapse::{TextChange, is_segment_break};
pub use editor::{TextEditor, TextEditorDriver};
pub use line_breaks::{InlineSide, PhysicalSide};
pub use offset_map::{Affinity, TextOffsetMap};
pub use text_transform::{
    CaseTransform, TextCase, TextTransform, TextTransformer, full_size_kana, full_width,
};

pub const INLINE_BOX_CHAR: char = '\u{FFFC}';

pub(crate) use bidi::is_formatting_code;

pub(crate) fn is_inline_edge_char(c: char) -> bool {
    c == INLINE_BOX_CHAR || is_formatting_code(c)
}
