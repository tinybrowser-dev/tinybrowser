mod builder;
mod collapse;
mod editor;
mod offset_map;
mod text_transform;

pub use builder::{InlineBuilder, InlineBuilderScratch};
pub use collapse::TextChange;
pub use editor::{TextEditor, TextEditorDriver};
pub use offset_map::{Affinity, TextOffsetMap};
pub use text_transform::{
    CaseTransform, TextCase, TextTransform, TextTransformer, full_size_kana, full_width,
};

pub const INLINE_BOX_CHAR: char = '\u{FFFC}';
