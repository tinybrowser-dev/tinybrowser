use super::convert;
use super::writing_mode::WritingModeExt;
use bitflags::bitflags;
use convert::stylo;
use servo_style::logical_geometry::WritingMode;
use servo_style::properties::ComputedValues;
use servo_style::values::CustomIdent;
use servo_style::values::computed::ContainIntrinsicSize;
use servo_style::{Atom, OwnedSlice};
use std::ops::Deref;
use style::containment::{BoxKind, used_contain_intrinsic_sizes, used_containment};
use style::line_clamp::line_clamp;
use style::{CopyStyleGetters, item_layout};
use taffy::ResolveOrZero;

use servo_style::values::{
    computed::{GridTemplateAreas, LengthPercentage},
    generics::grid::{TrackListValue, TrackRepeat, TrackSize},
    specified::position::NamedArea,
};

bitflags! {
    #[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
    pub struct StyleFlags: u16 {
        const IS_REPLACED = 1 << 0;
        const SPAN_ABSOLUTE_CB = 1 << 1;
        const SPAN_FIXED_CB = 1 << 2;
        const IS_BUTTON = 1 << 3;
        const IS_BUTTON_INPUT = 1 << 4;
        // https://drafts.csswg.org/css-overflow-4/#invisible-element
        const IS_CLAMPED_AWAY = 1 << 5;
        const HAS_NATURAL_HEIGHT = 1 << 6;
        const IS_FIELDSET = 1 << 7;
        // https://drafts.csswg.org/css-contain-2/#skips-its-contents
        const SKIPS_CONTENTS = 1 << 8;
    }
}

#[derive(Copy, Clone, Debug, Default)]
pub struct ItemContext {
    pub align_axis_is_inline: bool,
    pub in_webkit_box: bool,
}

pub struct TaffyStyloStyle<T: Deref<Target = ComputedValues>> {
    pub style: T,
    pub kind: BoxKind,
    pub flags: StyleFlags,
    pub layout_wm: WritingMode,
    pub item: ItemContext,
    pub percent_basis: Option<f32>,
}

impl<T: Deref<Target = ComputedValues>> TaffyStyloStyle<T> {
    #[inline]
    pub fn effective_display(&self) -> stylo::Display {
        let display = self.style.clone_display();
        if self.flags.contains(StyleFlags::IS_BUTTON_INPUT) {
            convert::button_input_display(display)
        } else if self.flags.contains(StyleFlags::IS_FIELDSET) {
            convert::fieldset_display(display)
        } else {
            display
        }
    }

    pub fn new_in(style: T, kind: BoxKind, flags: StyleFlags, layout_wm: WritingMode) -> Self {
        Self {
            style,
            kind,
            flags,
            layout_wm,
            item: ItemContext::default(),
            percent_basis: None,
        }
    }

    #[inline]
    fn layout_wm(&self) -> WritingMode {
        self.layout_wm
    }

    #[inline]
    fn is_webkit_box(&self) -> bool {
        item_layout::is_webkit_box(&self.style)
    }

    // https://drafts.csswg.org/css-contain-2/#containment-size
    #[must_use]
    pub fn contained_axes(&self) -> taffy::Size<bool> {
        if self.flags.contains(StyleFlags::SKIPS_CONTENTS) {
            return taffy::Size {
                width: true,
                height: true,
            };
        }
        let containment = used_containment(&self.style, self.kind);
        let (inline, block) = (
            containment.contains(stylo::Contain::INLINE_SIZE),
            containment.contains(stylo::Contain::BLOCK_SIZE),
        );
        let is_vertical = self.style.writing_mode.is_vertical();
        self.size(taffy::Size {
            width: if is_vertical { block } else { inline },
            height: if is_vertical { inline } else { block },
        })
    }

    // https://drafts.csswg.org/css-sizing-4/#intrinsic-size-override
    #[must_use]
    pub fn explicit_intrinsic_size(
        &self,
        remembered: taffy::Size<Option<f32>>,
    ) -> taffy::Size<Option<f32>> {
        let [width, height] = used_contain_intrinsic_sizes(&self.style, self.kind);
        let sizes = self.size(taffy::Size { width, height });
        let remembered = if self.flags.contains(StyleFlags::SKIPS_CONTENTS) {
            remembered
        } else {
            taffy::Size::NONE
        };
        sizes.zip_map(remembered, |size, remembered| match size {
            ContainIntrinsicSize::None => None,
            ContainIntrinsicSize::Length(length) => Some(length.px()),
            ContainIntrinsicSize::AutoNone => remembered,
            ContainIntrinsicSize::AutoLength(length) => Some(remembered.unwrap_or(length.px())),
        })
    }

    #[inline]
    fn percent_basis(&self) -> Option<f32> {
        self.percent_basis
    }

    #[inline]
    fn rect<U>(&self, physical: taffy::Rect<U>) -> taffy::Rect<U> {
        self.layout_wm().logical_rect(physical)
    }

    #[inline]
    fn size<U>(&self, physical: taffy::Size<U>) -> taffy::Size<U> {
        self.layout_wm().logical_size(physical)
    }
}

impl<T: Deref<Target = ComputedValues>> From<TaffyStyloStyle<T>> for taffy::Style<Atom> {
    fn from(value: TaffyStyloStyle<T>) -> Self {
        let mut style = convert::to_taffy_style(&value.style);
        value.layout_wm().transpose_style(&mut style);
        style.item_is_replaced = value.flags.contains(StyleFlags::IS_REPLACED);
        style
    }
}

impl<T: Deref<Target = ComputedValues>> taffy::CoreStyle for TaffyStyloStyle<T> {
    type CustomIdent = Atom;

    #[inline]
    fn box_generation_mode(&self) -> taffy::BoxGenerationMode {
        convert::box_generation_mode(self.style.get_box().display)
    }

    #[inline]
    fn is_block(&self) -> bool {
        if self.flags.contains(StyleFlags::IS_CLAMPED_AWAY) {
            return true;
        }
        line_clamp(&self.style).is_none()
            && !self.flags.contains(StyleFlags::IS_BUTTON_INPUT)
            && convert::is_block(self.effective_display())
    }

    #[inline]
    fn is_compressible_replaced(&self) -> bool {
        self.is_replaced()
    }

    #[inline]
    fn is_replaced(&self) -> bool {
        self.flags.contains(StyleFlags::IS_REPLACED)
            && !self.flags.contains(StyleFlags::IS_CLAMPED_AWAY)
    }

    #[inline]
    fn box_sizing(&self) -> taffy::BoxSizing {
        convert::box_sizing(self.style.get_position().box_sizing)
    }

    #[inline]
    fn direction(&self) -> taffy::Direction {
        self.layout_wm().direction_of(self.style.writing_mode)
    }

    #[inline]
    fn overflow(&self) -> taffy::Point<taffy::Overflow> {
        let box_styles = self.style.get_box();
        let overflow = taffy::Point {
            x: convert::overflow(box_styles.overflow_x),
            y: convert::overflow(box_styles.overflow_y),
        };
        self.layout_wm().logical_point(overflow)
    }

    #[inline]
    fn scrollbar_width(&self) -> f32 {
        0.0
    }

    #[inline]
    fn contain(&self) -> taffy::Contain {
        convert::contain(used_containment(&self.style, self.kind))
    }

    #[inline]
    fn position(&self) -> taffy::Position {
        convert::position(self.style.get_box().position)
    }

    #[inline]
    fn is_containing_block(&self) -> taffy::ContainingBlockClaims {
        let mut claims = convert::containing_block_claims(&self.style, self.kind);
        claims.absolute |= self.flags.contains(StyleFlags::SPAN_ABSOLUTE_CB);
        claims.fixed |= self.flags.contains(StyleFlags::SPAN_FIXED_CB);
        claims
    }

    #[inline]
    fn inset(&self) -> taffy::Rect<taffy::LengthPercentageAuto> {
        self.rect(convert::inset_rect(&self.style))
    }

    #[inline]
    fn size(&self) -> taffy::Size<taffy::Dimension> {
        let position_styles = self.style.get_position();
        let size = self.size(taffy::Size {
            width: convert::dimension(&position_styles.width),
            height: convert::dimension(&position_styles.height),
        });
        if self.flags.contains(StyleFlags::HAS_NATURAL_HEIGHT) {
            return taffy::Size {
                height: taffy::Dimension::auto(),
                ..size
            };
        }
        size
    }

    #[inline]
    fn min_size(&self) -> taffy::Size<taffy::LengthPercentageAuto> {
        let position_styles = self.style.get_position();
        let min_size = self.size(taffy::Size {
            width: convert::min_size(&position_styles.min_width),
            height: convert::min_size(&position_styles.min_height),
        });
        // https://www.w3.org/TR/2009/WD-css3-flexbox-20090723/ — has no automatic minimum size
        if self.item.in_webkit_box {
            let specified = self.size(taffy::Size {
                width: &position_styles.min_width,
                height: &position_styles.min_height,
            });
            min_size.zip_map(specified, |size, specified| {
                if matches!(specified, stylo::Size::Auto) {
                    taffy::LengthPercentageAuto::length(0.0)
                } else {
                    size
                }
            })
        } else if self.flags.contains(StyleFlags::HAS_NATURAL_HEIGHT) {
            taffy::Size {
                height: taffy::LengthPercentageAuto::auto(),
                ..min_size
            }
        } else {
            min_size
        }
    }

    #[inline]
    fn max_size(&self) -> taffy::Size<taffy::LengthPercentageAuto> {
        let position_styles = self.style.get_position();
        let max_size = self.size(taffy::Size {
            width: convert::max_size(&position_styles.max_width),
            height: convert::max_size(&position_styles.max_height),
        });
        if self.flags.contains(StyleFlags::HAS_NATURAL_HEIGHT) {
            return taffy::Size {
                height: taffy::LengthPercentageAuto::auto(),
                ..max_size
            };
        }
        max_size
    }

    #[inline]
    fn aspect_ratio(&self) -> Option<f32> {
        let ratio = convert::aspect_ratio(self.style.get_position().aspect_ratio);
        self.layout_wm().logical_aspect_ratio(ratio)
    }

    #[inline]
    fn margin(&self) -> taffy::Rect<taffy::LengthPercentageAuto> {
        if self.flags.contains(StyleFlags::IS_CLAMPED_AWAY) {
            return taffy::Rect::zero();
        }
        let margin_styles = self.style.get_margin();
        self.rect(taffy::Rect {
            left: convert::margin(&margin_styles.margin_left),
            right: convert::margin(&margin_styles.margin_right),
            top: convert::margin(&margin_styles.margin_top),
            bottom: convert::margin(&margin_styles.margin_bottom),
        })
    }

    #[inline]
    fn padding(&self) -> taffy::Rect<taffy::LengthPercentage> {
        let padding_styles = self.style.get_padding();
        if let Some(basis) = self.percent_basis() {
            let resolve = |value: &stylo::LengthPercentage| {
                taffy::LengthPercentage::length(convert::saturating_px(
                    convert::length_percentage(value)
                        .resolve_or_zero(Some(basis), convert::resolve_calc_value),
                ))
            };
            return self.rect(taffy::Rect {
                left: resolve(&padding_styles.padding_left.0),
                right: resolve(&padding_styles.padding_right.0),
                top: resolve(&padding_styles.padding_top.0),
                bottom: resolve(&padding_styles.padding_bottom.0),
            });
        }
        self.rect(taffy::Rect {
            left: convert::length_percentage(&padding_styles.padding_left.0),
            right: convert::length_percentage(&padding_styles.padding_right.0),
            top: convert::length_percentage(&padding_styles.padding_top.0),
            bottom: convert::length_percentage(&padding_styles.padding_bottom.0),
        })
    }

    #[inline]
    fn border(&self) -> taffy::Rect<taffy::LengthPercentage> {
        let border_styles = self.style.get_border();
        self.rect(taffy::Rect {
            left: convert::border(
                &border_styles.border_left_width,
                border_styles.border_left_style,
            ),
            right: convert::border(
                &border_styles.border_right_width,
                border_styles.border_right_style,
            ),
            top: convert::border(
                &border_styles.border_top_width,
                border_styles.border_top_style,
            ),
            bottom: convert::border(
                &border_styles.border_bottom_width,
                border_styles.border_bottom_style,
            ),
        })
    }
}

impl<T: Deref<Target = ComputedValues>> taffy::BlockContainerStyle for TaffyStyloStyle<T> {
    #[inline]
    fn text_align(&self) -> taffy::TextAlign {
        let align = convert::text_align(self.style.clone_text_align());
        self.layout_wm().logical_text_align(align)
    }

    #[inline]
    fn align_content(&self) -> taffy::AlignContent {
        let display = self.effective_display();
        let align_content =
            convert::content_alignment(self.style.get_position().align_content, display);
        if align_content.keyword() == taffy::AlignContentKeyword::Normal
            && self
                .flags
                .intersects(StyleFlags::IS_BUTTON | StyleFlags::IS_BUTTON_INPUT)
            && matches!(
                display.inside(),
                stylo::DisplayInside::Flow | stylo::DisplayInside::FlowRoot
            )
        {
            taffy::AlignContent::SAFE_CENTER
        } else if align_content.keyword() == taffy::AlignContentKeyword::Normal
            && display.inside() == stylo::DisplayInside::TableCell
        {
            convert::table_cell_vertical_align(&self.style).unwrap_or(align_content)
        } else {
            align_content
        }
    }

    #[inline]
    fn justify_items(&self) -> taffy::AlignItems {
        self.inline_item_alignment((self.style.get_position().justify_items.computed.0).0)
            .unwrap_or(taffy::AlignItems::NORMAL)
    }
}

impl<T: Deref<Target = ComputedValues>> TaffyStyloStyle<T> {
    #[inline]
    fn inline_item_alignment(&self, input: stylo::AlignFlags) -> Option<taffy::AlignItems> {
        convert::item_alignment(input, self.layout_wm().inline_left_is_end())
    }

    #[inline]
    fn content_left_is_end(&self, main_is_inline: bool) -> Option<bool> {
        if main_is_inline {
            Some(self.layout_wm().inline_left_is_end())
        } else if self.layout_wm().swaps_axes() {
            Some(self.layout_wm().block_left_is_end())
        } else {
            None
        }
    }

    #[inline]
    fn self_alignment(
        &self,
        input: stylo::AlignFlags,
        block_axis: bool,
    ) -> Option<taffy::AlignItems> {
        if block_axis {
            self.block_item_alignment(input)
        } else {
            self.inline_item_alignment(input)
        }
    }

    #[inline]
    fn oof_self_alignment(
        &self,
        input: stylo::AlignFlags,
        block_axis: bool,
    ) -> Option<taffy::AlignItems> {
        if block_axis {
            self.block_item_alignment(input)
        } else {
            self.oof_inline_item_alignment(input)
        }
    }

    #[inline]
    fn oof_inline_item_alignment(&self, input: stylo::AlignFlags) -> Option<taffy::AlignItems> {
        let layout_wm = self.layout_wm();
        let own_is_rtl = layout_wm.direction_of(self.style.writing_mode) == taffy::Direction::Rtl;
        convert::oof_item_alignment(input, true, own_is_rtl != layout_wm.line_left_is_bottom())
    }

    #[inline]
    pub fn set_percent_basis(&mut self, basis: Option<f32>) {
        {
            self.percent_basis = basis;
        }
    }

    #[inline]
    fn block_item_alignment(&self, input: stylo::AlignFlags) -> Option<taffy::AlignItems> {
        let mut align = if self.layout_wm().swaps_axes() {
            convert::item_alignment(input, self.layout_wm().block_left_is_end())?
        } else {
            convert::oof_item_alignment(input, false, false)?
        };
        if true {
            let reversed = self
                .layout_wm()
                .block_start_is_reversed(self.style.writing_mode);
            align.keyword = match align.keyword {
                taffy::AlignItemsKeyword::SelfStart if reversed => taffy::AlignItemsKeyword::End,
                taffy::AlignItemsKeyword::SelfStart => taffy::AlignItemsKeyword::Start,
                taffy::AlignItemsKeyword::SelfEnd if reversed => taffy::AlignItemsKeyword::Start,
                taffy::AlignItemsKeyword::SelfEnd => taffy::AlignItemsKeyword::End,
                keyword => keyword,
            };
        }
        Some(align)
    }
}

impl<T: Deref<Target = ComputedValues>> taffy::BlockItemStyle for TaffyStyloStyle<T> {
    #[inline]
    fn is_table(&self) -> bool {
        !self.flags.contains(StyleFlags::IS_CLAMPED_AWAY)
            && convert::is_table(self.effective_display())
    }

    #[inline]
    fn align_self(&self) -> Option<taffy::AlignSelf> {
        self.oof_self_alignment(
            self.style.get_position().align_self.0,
            !self.item.align_axis_is_inline,
        )
    }

    #[inline]
    fn justify_self(&self) -> Option<taffy::AlignSelf> {
        self.oof_self_alignment(
            self.style.get_position().justify_self.0,
            self.item.align_axis_is_inline,
        )
    }

    #[inline]
    fn align_content(&self) -> taffy::AlignContent {
        taffy::BlockContainerStyle::align_content(self)
    }

    #[inline]
    fn float(&self) -> taffy::Float {
        let wm = self.layout_wm();
        if self.flags.contains(StyleFlags::IS_CLAMPED_AWAY) {
            return taffy::Float::None;
        }
        let float = convert::float(self.style.clone_float(), wm.is_bidi_ltr());
        wm.logical_float(float)
    }

    #[inline]
    fn clear(&self) -> taffy::Clear {
        let wm = self.layout_wm();
        if self.flags.contains(StyleFlags::IS_CLAMPED_AWAY) {
            return taffy::Clear::None;
        }
        let clear = convert::clear(self.style.clone_clear(), wm.is_bidi_ltr());
        wm.logical_clear(clear)
    }
}

impl<T: Deref<Target = ComputedValues>> taffy::FlexboxContainerStyle for TaffyStyloStyle<T> {
    #[inline]
    fn flex_direction(&self) -> taffy::FlexDirection {
        convert::flex_direction(item_layout::main_axis(&self.style))
    }

    #[inline]
    fn flex_wrap(&self) -> taffy::FlexWrap {
        convert::flex_wrap(item_layout::line_wrapping(&self.style))
    }

    #[inline]
    fn flex_line_count(&self) -> u16 {
        convert::flex_line_count(self.style.get_position().flex_line_count)
    }

    #[inline]
    fn gap(&self) -> taffy::Size<taffy::LengthPercentage> {
        let position_styles = self.style.get_position();
        taffy::Size {
            width: convert::gap(&position_styles.column_gap),
            height: convert::gap(&position_styles.row_gap),
        }
    }

    #[inline]
    fn align_content(&self) -> taffy::AlignContent {
        convert::content_alignment(
            self.style.get_position().align_content,
            self.style.clone_display(),
        )
    }

    #[inline]
    fn align_items(&self) -> taffy::AlignItems {
        if self.is_webkit_box() {
            convert::box_align(self.style.get_xul()._moz_box_align)
        } else {
            convert::default_item_alignment(self.style.get_position().align_items.0, false)
        }
    }

    #[inline]
    fn justify_content(&self) -> taffy::JustifyContent {
        if self.is_webkit_box() {
            return convert::box_pack(self.style.get_xul()._moz_box_pack);
        }
        let position_styles = self.style.get_position();
        {
            let main_is_inline = matches!(
                position_styles.flex_direction,
                stylo::FlexDirection::Row | stylo::FlexDirection::RowReverse
            );
            convert::justify_content_in(
                position_styles.justify_content,
                self.content_left_is_end(main_is_inline),
                self.style.clone_display(),
            )
        }
    }
}

impl<T: Deref<Target = ComputedValues>> taffy::FlexboxItemStyle for TaffyStyloStyle<T> {
    #[inline]
    fn flex_basis(&self) -> taffy::Dimension {
        if self.item.in_webkit_box {
            taffy::Dimension::auto()
        } else {
            convert::flex_basis(&self.style.get_position().flex_basis)
        }
    }

    #[inline]
    fn flex_grow(&self) -> f32 {
        if self.item.in_webkit_box {
            self.style.get_xul()._moz_box_flex.0
        } else {
            self.style.get_position().flex_grow.0
        }
    }

    #[inline]
    fn flex_shrink(&self) -> f32 {
        if self.item.in_webkit_box {
            self.style.get_xul()._moz_box_flex.0
        } else {
            self.style.get_position().flex_shrink.0
        }
    }

    #[inline]
    fn align_self(&self) -> Option<taffy::AlignSelf> {
        if self.item.in_webkit_box {
            return None;
        }
        self.self_alignment(
            self.style.get_position().align_self.0,
            !self.item.align_axis_is_inline,
        )
    }
}

pub struct GridAreaWrapper<'a>(pub &'a [NamedArea]);
impl<'a> IntoIterator for GridAreaWrapper<'a> {
    type Item = taffy::GridTemplateArea<Atom>;

    type IntoIter = std::iter::Map<
        std::slice::Iter<'a, NamedArea>,
        for<'b> fn(&'b NamedArea) -> taffy::GridTemplateArea<Atom>,
    >;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter().map(convert::grid_template_area)
    }
}

type SliceMapIter<'a, Input, Output> =
    core::iter::Map<core::slice::Iter<'a, Input>, for<'c> fn(&'c Input) -> Output>;
type SliceMapRefIter<'a, Input, Output> =
    core::iter::Map<core::slice::Iter<'a, Input>, for<'c> fn(&'c Input) -> &'c Output>;

type LineNameSetIter<'a> = SliceMapRefIter<'a, CustomIdent, Atom>;
type LineNameIter<'a> = core::iter::Map<
    core::slice::Iter<'a, OwnedSlice<CustomIdent>>,
    fn(&OwnedSlice<CustomIdent>) -> LineNameSetIter<'_>,
>;

#[derive(Clone)]
pub struct StyloLineNameIter<'a>(LineNameIter<'a>);
impl<'a> StyloLineNameIter<'a> {
    pub fn new(names: &'a OwnedSlice<OwnedSlice<CustomIdent>>) -> Self {
        Self(names.iter().map(|names| names.iter().map(|ident| &ident.0)))
    }
}
impl<'a> Iterator for StyloLineNameIter<'a> {
    type Item = core::iter::Map<core::slice::Iter<'a, CustomIdent>, fn(&CustomIdent) -> &Atom>;
    fn next(&mut self) -> Option<Self::Item> {
        self.0.next()
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.0.size_hint()
    }
}
impl ExactSizeIterator for StyloLineNameIter<'_> {}
impl<'a> taffy::TemplateLineNames<'a, Atom> for StyloLineNameIter<'a> {
    type LineNameSet<'b>
        = SliceMapRefIter<'b, CustomIdent, Atom>
    where
        Self: 'b;
}
pub struct RepetitionWrapper<'a>(&'a TrackRepeat<LengthPercentage, i32>);
impl taffy::GenericRepetition for RepetitionWrapper<'_> {
    type CustomIdent = Atom;

    type RepetitionTrackList<'a>
        = SliceMapIter<'a, stylo::TrackSize<LengthPercentage>, taffy::TrackSizingFunction>
    where
        Self: 'a;

    type TemplateLineNames<'a>
        = StyloLineNameIter<'a>
    where
        Self: 'a;

    fn count(&self) -> taffy::RepetitionCount {
        convert::track_repeat(self.0.count)
    }

    fn tracks(&self) -> Self::RepetitionTrackList<'_> {
        self.0.track_sizes.iter().map(convert::track_size)
    }

    fn lines_names(&self) -> Self::TemplateLineNames<'_> {
        StyloLineNameIter::new(&self.0.line_names)
    }
}

impl<T: Deref<Target = ComputedValues>> TaffyStyloStyle<T> {
    #[inline]
    fn template_rows_source(&self) -> &stylo::GenericGridTemplateComponent<LengthPercentage, i32> {
        let position_styles = self.style.get_position();
        &position_styles.grid_template_rows
    }

    #[inline]
    fn template_columns_source(
        &self,
    ) -> &stylo::GenericGridTemplateComponent<LengthPercentage, i32> {
        let position_styles = self.style.get_position();
        &position_styles.grid_template_columns
    }

    #[inline]
    fn auto_rows_source(&self) -> &stylo::ImplicitGridTracks {
        let position_styles = self.style.get_position();
        &position_styles.grid_auto_rows
    }

    #[inline]
    fn auto_columns_source(&self) -> &stylo::ImplicitGridTracks {
        let position_styles = self.style.get_position();
        &position_styles.grid_auto_columns
    }

    #[inline]
    fn grid_row_placement(&self) -> taffy::Line<taffy::GridPlacement<Atom>> {
        let position_styles = self.style.get_position();
        taffy::Line {
            start: convert::grid_line(&position_styles.grid_row_start),
            end: convert::grid_line(&position_styles.grid_row_end),
        }
    }

    #[inline]
    fn grid_column_placement(&self) -> taffy::Line<taffy::GridPlacement<Atom>> {
        let position_styles = self.style.get_position();
        taffy::Line {
            start: convert::grid_line(&position_styles.grid_column_start),
            end: convert::grid_line(&position_styles.grid_column_end),
        }
    }
}

impl<T: Deref<Target = ComputedValues>> taffy::GridContainerStyle for TaffyStyloStyle<T> {
    type Repetition<'a>
        = RepetitionWrapper<'a>
    where
        Self: 'a;

    type TemplateTrackList<'a>
        = core::iter::Map<
        core::slice::Iter<'a, TrackListValue<LengthPercentage, i32>>,
        fn(
            &'a TrackListValue<LengthPercentage, i32>,
        ) -> taffy::GenericGridTemplateComponent<Atom, RepetitionWrapper<'a>>,
    >
    where
        Self: 'a;

    type AutoTrackList<'a>
        = SliceMapIter<'a, TrackSize<LengthPercentage>, taffy::TrackSizingFunction>
    where
        Self: 'a;

    type TemplateLineNames<'a>
        = StyloLineNameIter<'a>
    where
        Self: 'a;
    type GridTemplateAreas<'a>
        = SliceMapIter<'a, NamedArea, taffy::GridTemplateArea<Atom>>
    where
        Self: 'a;

    #[expect(
        clippy::match_same_arms,
        reason = "explicit CSS variant arms kept parallel for readability"
    )]
    #[inline]
    fn grid_template_rows(&self) -> Option<Self::TemplateTrackList<'_>> {
        match self.template_rows_source() {
            stylo::GenericGridTemplateComponent::None => None,
            stylo::GenericGridTemplateComponent::TrackList(list) => {
                Some(list.values.iter().map(|track| match track {
                    stylo::TrackListValue::TrackSize(size) => {
                        taffy::GenericGridTemplateComponent::Single(convert::track_size(size))
                    }
                    stylo::TrackListValue::TrackRepeat(repeat) => {
                        taffy::GenericGridTemplateComponent::Repeat(RepetitionWrapper(repeat))
                    }
                }))
            }

            stylo::GenericGridTemplateComponent::Subgrid(_) => None,
        }
    }

    #[expect(
        clippy::match_same_arms,
        reason = "explicit CSS variant arms kept parallel for readability"
    )]
    #[inline]
    fn grid_template_columns(&self) -> Option<Self::TemplateTrackList<'_>> {
        match self.template_columns_source() {
            stylo::GenericGridTemplateComponent::None => None,
            stylo::GenericGridTemplateComponent::TrackList(list) => {
                Some(list.values.iter().map(|track| match track {
                    stylo::TrackListValue::TrackSize(size) => {
                        taffy::GenericGridTemplateComponent::Single(convert::track_size(size))
                    }
                    stylo::TrackListValue::TrackRepeat(repeat) => {
                        taffy::GenericGridTemplateComponent::Repeat(RepetitionWrapper(repeat))
                    }
                }))
            }

            stylo::GenericGridTemplateComponent::Subgrid(_) => None,
        }
    }

    #[inline]
    fn grid_auto_rows(&self) -> Self::AutoTrackList<'_> {
        self.auto_rows_source().0.iter().map(convert::track_size)
    }

    #[inline]
    fn grid_auto_columns(&self) -> Self::AutoTrackList<'_> {
        self.auto_columns_source().0.iter().map(convert::track_size)
    }

    fn grid_template_areas(&self) -> Option<Self::GridTemplateAreas<'_>> {
        match &self.style.get_position().grid_template_areas {
            GridTemplateAreas::Areas(areas) => {
                Some(areas.0.areas.iter().map(convert::grid_template_area))
            }
            GridTemplateAreas::None => None,
        }
    }

    fn grid_template_area_row_count(&self) -> u16 {
        match &self.style.get_position().grid_template_areas {
            GridTemplateAreas::Areas(areas) => convert::saturating_u16(areas.0.strings.len()),
            GridTemplateAreas::None => 0,
        }
    }

    fn grid_template_area_column_count(&self) -> u16 {
        match &self.style.get_position().grid_template_areas {
            GridTemplateAreas::Areas(areas) => convert::saturating_u16(areas.0.width),
            GridTemplateAreas::None => 0,
        }
    }

    #[expect(
        clippy::match_same_arms,
        reason = "explicit CSS variant arms kept parallel for readability"
    )]
    fn grid_template_column_names(&self) -> Option<Self::TemplateLineNames<'_>> {
        match self.template_columns_source() {
            stylo::GenericGridTemplateComponent::None => None,
            stylo::GenericGridTemplateComponent::TrackList(list) => {
                Some(StyloLineNameIter::new(&list.line_names))
            }
            stylo::GenericGridTemplateComponent::Subgrid(_) => None,
        }
    }

    #[expect(
        clippy::match_same_arms,
        reason = "explicit CSS variant arms kept parallel for readability"
    )]
    fn grid_template_row_names(&self) -> Option<Self::TemplateLineNames<'_>> {
        match self.template_rows_source() {
            stylo::GenericGridTemplateComponent::None => None,
            stylo::GenericGridTemplateComponent::TrackList(list) => {
                Some(StyloLineNameIter::new(&list.line_names))
            }
            stylo::GenericGridTemplateComponent::Subgrid(_) => None,
        }
    }

    #[inline]
    fn grid_auto_flow(&self) -> taffy::GridAutoFlow {
        convert::grid_auto_flow(self.style.get_position().grid_auto_flow)
    }

    #[inline]
    fn grid_lanes_direction(&self) -> taffy::GridLanesDirection {
        convert::grid_lanes_direction(self.style.get_position())
    }

    #[inline]
    fn fit_tolerance(&self) -> taffy::FitTolerance {
        let font_size = self.style.get_font().font_size.used_size().px();
        convert::fit_tolerance(&self.style.get_box().fit_tolerance, font_size)
    }

    #[inline]
    fn gap(&self) -> taffy::Size<taffy::LengthPercentage> {
        let position_styles = self.style.get_position();
        taffy::Size {
            width: convert::gap(&position_styles.column_gap),
            height: convert::gap(&position_styles.row_gap),
        }
    }

    #[inline]
    fn align_content(&self) -> taffy::AlignContent {
        convert::content_alignment(
            self.style.get_position().align_content,
            self.style.clone_display(),
        )
    }

    #[inline]
    fn justify_content(&self) -> taffy::JustifyContent {
        let position_styles = self.style.get_position();
        {
            let main_is_inline = matches!(
                position_styles.flex_direction,
                stylo::FlexDirection::Row | stylo::FlexDirection::RowReverse
            );
            convert::justify_content_in(
                position_styles.justify_content,
                self.content_left_is_end(main_is_inline),
                self.style.clone_display(),
            )
        }
    }

    #[inline]
    fn align_items(&self) -> taffy::AlignItems {
        convert::default_item_alignment(self.style.get_position().align_items.0, false)
    }

    #[inline]
    fn justify_items(&self) -> taffy::AlignItems {
        self.inline_item_alignment((self.style.get_position().justify_items.computed.0).0)
            .unwrap_or(taffy::AlignItems::NORMAL)
    }
}

impl<T: Deref<Target = ComputedValues>> taffy::GridItemStyle for TaffyStyloStyle<T> {
    #[inline]
    fn grid_row(&self) -> taffy::Line<taffy::GridPlacement<Atom>> {
        self.grid_row_placement()
    }

    #[inline]
    fn grid_column(&self) -> taffy::Line<taffy::GridPlacement<Atom>> {
        self.grid_column_placement()
    }

    #[inline]
    fn align_self(&self) -> Option<taffy::AlignSelf> {
        self.self_alignment(
            self.style.get_position().align_self.0,
            !self.item.align_axis_is_inline,
        )
    }

    #[inline]
    fn justify_self(&self) -> Option<taffy::AlignSelf> {
        self.self_alignment(
            self.style.get_position().justify_self.0,
            self.item.align_axis_is_inline,
        )
    }
}

impl<T: Deref<Target = ComputedValues>> taffy::OofItemStyle for TaffyStyloStyle<T> {
    #[inline]
    fn align_self(&self) -> Option<taffy::AlignSelf> {
        self.oof_self_alignment(
            self.style.get_position().align_self.0,
            !self.item.align_axis_is_inline,
        )
    }

    #[inline]
    fn justify_self(&self) -> Option<taffy::AlignSelf> {
        self.oof_self_alignment(
            self.style.get_position().justify_self.0,
            self.item.align_axis_is_inline,
        )
    }

    #[inline]
    fn is_table(&self) -> bool {
        !self.flags.contains(StyleFlags::IS_CLAMPED_AWAY)
            && convert::is_table(self.effective_display())
    }

    #[inline]
    fn grid_row(&self) -> taffy::Line<taffy::GridPlacement<Atom>> {
        self.grid_row_placement()
    }

    #[inline]
    fn grid_column(&self) -> taffy::Line<taffy::GridPlacement<Atom>> {
        self.grid_column_placement()
    }
}
