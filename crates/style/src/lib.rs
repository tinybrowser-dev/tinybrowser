pub const DEFAULT_CSS: &str = include_str!("../assets/default.css");

pub mod animation_events;
pub mod containment;
pub mod copy_getters;
pub mod css;
pub mod damage;
pub mod driver;
pub mod font_face_events;
pub mod font_face_match;
pub mod fonts;
pub mod item_layout;
pub mod line_clamp;
pub mod media;
mod present_edges;
pub mod request_modifiers;
pub mod sheet_images;
pub mod style_table;
pub mod styled_node;
pub mod stylo_data;
pub mod url_extra;

pub use animation_events::{AnimationEventKind, PendingAnimationEvent};
pub use copy_getters::CopyStyleGetters;
pub use damage::{
    ALL_DAMAGE, CONSTRUCT_BOX, CONSTRUCT_DESCENDENT, CONSTRUCT_FC, ONLY_RELAYOUT, REORDER_CHILDREN,
    compute_layout_damage,
};
pub use driver::{
    AnimationDriver, PresentationalHints, StyleNode, StyleView, UserAgentStylesheet,
    author_parser_context, frame_margin_block, init_stylo_prefs,
};
pub use font_face_events::{
    FontFaceId, FontFaceLoadStatus, FontFaceRuleRecord, FontFaceRuleStatus, PendingFontFaceEvent,
};
pub use fonts::{FaceDescriptors, FontFaceOverrides};
pub use media::{ParsedMediaQuery, parse_media_list, parse_media_query};
pub use present_edges::PresentEdges;
pub use selectors::matching::QuirksMode as StyleQuirksMode;
pub use servo_style as stylo;
pub use style_table::{FrameMarginHints, ShadowStyleSlot, StyleSlot, StyleTable};
pub use styled_node::{
    AtomicSelectorFlags, ShadowStyles, StyledNodeExt, from_style_quirks_mode, node_for_opaque,
    style_is_out_of_flow, to_style_quirks_mode,
};
pub use stylo_data::{ComputedStyleRef, StyleDataRef, StyloData};
pub use url_extra::DocumentUrlExt;
