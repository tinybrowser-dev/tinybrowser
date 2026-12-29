use std::sync::atomic::{AtomicUsize, Ordering};

use dom::{Node, NodeData, NodeTree, Point};
use selectors::matching::ElementSelectorFlags;
use servo_style::computed_values::flex_direction::T as FlexDirection;
use servo_style::computed_values::isolation::T as Isolation;
use servo_style::computed_values::white_space_collapse::T as WhiteSpaceCollapse;
use servo_style::dom::OpaqueNode;
use servo_style::properties::ComputedValues;
use servo_style::properties::generated::longhands::position::computed_value::T as Position;
use servo_style::values::computed::{Contain, Perspective, Rotate, ViewTransitionName};
use servo_style::values::generics::transform::{Scale, Translate};
use servo_style::values::specified::box_::{Display, WillChangeBits};

use crate::containment::{BoxKind, used_containment};
use crate::copy_getters::CopyStyleGetters;
use crate::item_layout::{is_flex_container, is_webkit_box, item_order, main_axis};

#[derive(Default)]
pub struct AtomicSelectorFlags(AtomicUsize);

impl AtomicSelectorFlags {
    pub fn get(&self) -> ElementSelectorFlags {
        ElementSelectorFlags::from_bits_retain(self.0.load(Ordering::Relaxed))
    }

    pub fn insert(&self, flags: ElementSelectorFlags) {
        self.0.fetch_or(flags.bits(), Ordering::Relaxed);
    }
}

pub struct ShadowStyles(
    pub Box<servo_style::author_styles::AuthorStyles<servo_style::stylesheets::DocumentStyleSheet>>,
);

impl Default for ShadowStyles {
    fn default() -> Self {
        Self(Box::new(servo_style::author_styles::AuthorStyles::new()))
    }
}

impl std::fmt::Debug for ShadowStyles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ShadowStyles")
    }
}

impl Clone for ShadowStyles {
    fn clone(&self) -> Self {
        Self::default()
    }
}

#[must_use]
pub fn style_is_out_of_flow(style: &ComputedValues) -> bool {
    let box_style = style.get_box();
    matches!(box_style.position, Position::Absolute | Position::Fixed)
        && !box_style.display.is_none()
}

pub trait StyledNodeExt {
    fn is_collapsible_whitespace_node(&self, _tree: &NodeTree, styles: &crate::StyleTable) -> bool;
    fn opaque(&self) -> OpaqueNode;
    fn box_kind(&self) -> BoxKind;
    fn containment(&self, styles: &crate::StyleTable) -> Contain;
    fn is_column_flex_container(&self, styles: &crate::StyleTable) -> bool;
    fn is_webkit_box(&self, styles: &crate::StyleTable) -> bool;
    fn position(&self, styles: &crate::StyleTable) -> Position;
    fn is_out_of_flow(&self, styles: &crate::StyleTable) -> bool;
    fn order_in(&self, container: Display, styles: &crate::StyleTable) -> i32;
    fn z_index(&self, styles: &crate::StyleTable) -> i32;
    fn is_stacking_context_root(
        &self,
        styles: &crate::StyleTable,
        is_flex_or_grid_item: bool,
    ) -> bool;
    fn applies_atomic_paint_effect(&self, styles: &crate::StyleTable) -> bool;
    fn is_statically_positioned(&self, styles: &crate::StyleTable) -> bool;
    fn is_static_body(&self, styles: &crate::StyleTable) -> bool;
    fn is_scroll_container(&self, styles: &crate::StyleTable) -> bool;
    fn contains_overscroll(&self, styles: &crate::StyleTable) -> Point<bool>;
}

impl StyledNodeExt for Node {
    fn is_collapsible_whitespace_node(&self, _tree: &NodeTree, styles: &crate::StyleTable) -> bool {
        let NodeData::Text(data) = &self.data else {
            return false;
        };
        let content = data.content.as_lossy_str();
        if content.is_empty() {
            return true;
        }
        if !content.chars().all(|c| c.is_ascii_whitespace()) {
            return false;
        }
        let white_space_collapse = self
            .parent
            .and_then(|parent_id| styles.primary_styles(parent_id))
            .map(|style| style.clone_white_space_collapse());
        match white_space_collapse {
            Some(
                WhiteSpaceCollapse::Preserve
                | WhiteSpaceCollapse::BreakSpaces
                | WhiteSpaceCollapse::PreserveSpaces,
            ) => false,
            Some(WhiteSpaceCollapse::PreserveBreaks) => !content.contains('\n'),
            Some(WhiteSpaceCollapse::Collapse) | None => true,
        }
    }
    fn opaque(&self) -> OpaqueNode {
        OpaqueNode(self.opaque_id().0)
    }

    fn box_kind(&self) -> BoxKind {
        if self.element_data().is_some_and(dom::ElementData::is_atomic) {
            BoxKind::Atomic
        } else {
            BoxKind::NonAtomic
        }
    }

    fn containment(&self, styles: &crate::StyleTable) -> Contain {
        styles
            .primary_styles(self.id)
            .map_or(Contain::NONE, |style| {
                used_containment(&style, self.box_kind())
            })
    }

    fn is_column_flex_container(&self, styles: &crate::StyleTable) -> bool {
        styles.primary_styles(self.id).is_some_and(|s| {
            is_flex_container(s.clone_display())
                && !self
                    .element_data()
                    .is_some_and(dom::ElementData::is_button_input)
                && matches!(
                    main_axis(&s),
                    FlexDirection::Column | FlexDirection::ColumnReverse
                )
        })
    }

    fn is_webkit_box(&self, styles: &crate::StyleTable) -> bool {
        styles
            .primary_styles(self.id)
            .is_some_and(|s| is_webkit_box(&s))
    }

    fn position(&self, styles: &crate::StyleTable) -> Position {
        styles
            .primary_styles(self.id)
            .map_or(Position::Static, |s| s.get_box().position)
    }

    fn is_out_of_flow(&self, styles: &crate::StyleTable) -> bool {
        styles
            .primary_styles(self.id)
            .is_some_and(|s| style_is_out_of_flow(&s))
    }

    fn order_in(&self, container: Display, styles: &crate::StyleTable) -> i32 {
        styles
            .primary_styles(self.id)
            .filter(|s| !matches!(s.get_box().position, Position::Absolute | Position::Fixed))
            .map_or(0, |s| item_order(&s, container))
    }

    fn z_index(&self, styles: &crate::StyleTable) -> i32 {
        styles
            .primary_styles(self.id)
            .map_or(0, |s| s.clone_z_index().integer_or(0))
    }

    // https://developer.mozilla.org/en-US/docs/Web/CSS/CSS_positioned_layout/Stacking_context#features_creating_stacking_contexts
    fn is_stacking_context_root(
        &self,
        styles: &crate::StyleTable,
        is_flex_or_grid_item: bool,
    ) -> bool {
        let Some(style) = styles.primary_styles(self.id) else {
            return false;
        };

        let position = style.clone_position();
        let has_z_index = !style.clone_z_index().is_auto();

        if style.clone_opacity() < 1.0 {
            return true;
        }

        let position_based = match position {
            Position::Fixed | Position::Sticky => true,
            Position::Relative | Position::Absolute => has_z_index,
            Position::Static => has_z_index && is_flex_or_grid_item,
        };
        if position_based {
            return true;
        }

        let box_style = style.get_box();
        if !box_style.transform.0.is_empty()
            || !matches!(box_style.rotate, Rotate::None)
            || !matches!(box_style.scale, Scale::None)
            || !matches!(box_style.translate, Translate::None)
            || !matches!(box_style.perspective, Perspective::None)
        {
            return true;
        }

        // https://drafts.csswg.org/css-view-transitions-1/#view-transition-name-prop
        if style.get_ui().view_transition_name != ViewTransitionName::none() {
            return true;
        }

        // https://drafts.csswg.org/css-will-change/#will-change
        let wc = box_style.will_change.bits;
        if wc.intersects(
            WillChangeBits::STACKING_CONTEXT_UNCONDITIONAL
                | WillChangeBits::OPACITY
                | WillChangeBits::TRANSFORM
                | WillChangeBits::PERSPECTIVE
                | WillChangeBits::CONTAIN
                | WillChangeBits::VIEW_TRANSITION_NAME
                | WillChangeBits::BACKDROP_ROOT,
        ) || (wc.contains(WillChangeBits::Z_INDEX)
            && (position != Position::Static || is_flex_or_grid_item))
        {
            return true;
        }

        if self.applies_atomic_paint_effect(styles) {
            return true;
        }

        // https://drafts.csswg.org/css-contain-2/#containment-layout
        // https://drafts.csswg.org/css-contain-2/#containment-paint
        self.containment(styles)
            .intersects(Contain::LAYOUT | Contain::PAINT)
    }

    // https://drafts.csswg.org/css-color-4/#transparency
    // https://drafts.fxtf.org/filter-effects-1/#FilterProperty
    // https://drafts.fxtf.org/filter-effects-2/#BackdropFilterProperty
    // https://drafts.fxtf.org/css-masking-1/#the-clip-path
    // https://drafts.fxtf.org/css-masking-1/#the-mask-image
    // https://drafts.fxtf.org/compositing-1/#csscompositingrules_CSS

    fn applies_atomic_paint_effect(&self, styles: &crate::StyleTable) -> bool {
        use servo_style::values::computed::basic_shape::ClipPath;
        use servo_style::values::generics::image::GenericImage;

        let Some(style) = styles.primary_styles(self.id) else {
            return false;
        };

        if style.clone_opacity() < 1.0 {
            return true;
        }

        let effects = style.get_effects();
        if !effects.filter.0.is_empty() || !effects.backdrop_filter.0.is_empty() {
            return true;
        }

        if effects.mix_blend_mode != servo_style::computed_values::mix_blend_mode::T::Normal
            || style.get_box().isolation == Isolation::Isolate
        {
            return true;
        }

        if !matches!(style.get_clip_path(), ClipPath::None) {
            return true;
        }

        style
            .get_svg()
            .mask_image
            .0
            .iter()
            .any(|image| !matches!(image, GenericImage::None))
    }

    // https://drafts.csswg.org/cssom-view/#dom-htmlelement-offsetparent
    fn is_statically_positioned(&self, styles: &crate::StyleTable) -> bool {
        styles
            .primary_styles(self.id)
            .is_none_or(|styles| styles.get_box().position == Position::Static)
    }

    fn is_static_body(&self, styles: &crate::StyleTable) -> bool {
        self.is_html_body()
            && styles
                .primary_styles(self.id)
                .is_some_and(|styles| styles.get_box().position == Position::Static)
    }

    fn is_scroll_container(&self, styles: &crate::StyleTable) -> bool {
        styles.primary_styles(self.id).is_some_and(|styles| {
            let box_style = styles.get_box();
            box_style.overflow_x.is_scrollable() || box_style.overflow_y.is_scrollable()
        })
    }

    fn contains_overscroll(&self, styles: &crate::StyleTable) -> Point<bool> {
        use servo_style::values::computed::OverscrollBehavior;
        let contains = |behavior| {
            matches!(
                behavior,
                OverscrollBehavior::Contain | OverscrollBehavior::None
            )
        };
        match styles.primary_styles(self.id) {
            Some(styles) => Point {
                x: contains(styles.get_box().overscroll_behavior_x),
                y: contains(styles.get_box().overscroll_behavior_y),
            },
            None => Point { x: false, y: false },
        }
    }
}

#[must_use]
pub fn to_style_quirks_mode(mode: dom::QuirksMode) -> selectors::matching::QuirksMode {
    match mode {
        dom::QuirksMode::Quirks => selectors::matching::QuirksMode::Quirks,
        dom::QuirksMode::LimitedQuirks => selectors::matching::QuirksMode::LimitedQuirks,
        dom::QuirksMode::NoQuirks => selectors::matching::QuirksMode::NoQuirks,
    }
}

#[must_use]
pub fn from_style_quirks_mode(mode: selectors::matching::QuirksMode) -> dom::QuirksMode {
    match mode {
        selectors::matching::QuirksMode::Quirks => dom::QuirksMode::Quirks,
        selectors::matching::QuirksMode::LimitedQuirks => dom::QuirksMode::LimitedQuirks,
        selectors::matching::QuirksMode::NoQuirks => dom::QuirksMode::NoQuirks,
    }
}

#[must_use]
pub fn node_for_opaque(tree: &NodeTree, opaque: OpaqueNode) -> Option<dom::NodeId> {
    tree.node_for_opaque_id(dom::OpaqueNodeId(opaque.id()))
}
