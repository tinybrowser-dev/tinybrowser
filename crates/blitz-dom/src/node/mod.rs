mod attributes;
mod element;
#[expect(
    clippy::module_inception,
    reason = "transitional blitz-dom module layout (#859)"
)]
mod node;
mod serialize;
mod stylo_data;
#[cfg(feature = "svg")]
mod svg;
mod text;

pub(crate) use crate::text::parley::{
    EmptyInline, InlineLayoutBox, InlineLayoutBoxKind, RelativeInline,
};
pub use crate::text::parley::{INLINE_BOX_CHAR, TextBrush, TextLayout, TextOffsetMap};
pub use attributes::{Attribute, Attributes};
pub(crate) use element::parse_classes;
pub use element::{
    CanvasData, CustomElementRegistry, CustomElementState, Dirtiness, DocumentData, ElementData,
    ElementRareData, FormControlState, ImageData, ImageResourceData, LayoutData, ListItemLayout,
    ListItemLayoutPosition, Marker, RasterImageData, SpecialElementData, SpecialElementType,
    Status,
};
pub use node::*;
pub use parley_web::Affinity;
pub use stylo_data::{ComputedStyleRef, StyleDataRef, StyloData};
#[cfg(feature = "svg")]
pub use svg::{SvgError, SvgImageData, SvgIntrinsicDimensions};
pub use text::{TextControlSelection, TextInputData};
