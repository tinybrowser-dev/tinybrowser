use servo_style::properties::ComputedValues;
use servo_style::properties::generated::longhands::position::computed_value::T as Position;
use servo_style::selector_parser::RestyleDamage;
use servo_style::values::generics::image::Image as StyloImage;
use servo_style::values::specified::align::AlignFlags;
use servo_style::values::specified::box_::{DisplayInside, DisplayOutside};

use crate::copy_getters::CopyStyleGetters;
use crate::present_edges::PresentEdges;

pub const ONLY_RELAYOUT: RestyleDamage = RestyleDamage::from_bits_retain(0b_0000_0000_0000_1000);
pub const REORDER_CHILDREN: RestyleDamage = RestyleDamage::from_bits_retain(0b_0000_0000_0001_0000);
pub const CONSTRUCT_BOX: RestyleDamage = RestyleDamage::from_bits_retain(0b_0000_0000_0010_0000);
pub const CONSTRUCT_FC: RestyleDamage = RestyleDamage::from_bits_retain(0b_0000_0000_0100_0000);
pub const CONSTRUCT_DESCENDENT: RestyleDamage =
    RestyleDamage::from_bits_retain(0b_0000_0000_1000_0000);
pub const ALL_DAMAGE: RestyleDamage = RestyleDamage::from_bits_retain(0b_0000_0000_1110_1111);

#[must_use]
pub fn compute_layout_damage(old: &ComputedValues, new: &ComputedValues) -> RestyleDamage {
    let box_tree_needs_rebuild = || {
        let old_box = old.get_box();
        let new_box = new.get_box();

        if old_box.display != new_box.display
            || old_box.float != new_box.float
            || old_box.position != new_box.position
            || old_box.contain != new_box.contain
            || old.clone_visibility() != new.clone_visibility()
        {
            return true;
        }

        if old.get_font() != new.get_font() {
            return true;
        }

        if new_box.display.outside() == DisplayOutside::Block
            && new_box.display.inside() == DisplayInside::Flow
        {
            let alignment_establishes_new_block_formatting_context = |style: &ComputedValues| {
                style.get_position().align_content.primary() != AlignFlags::NORMAL
            };

            let old_column = old.get_column();
            let new_column = new.get_column();
            if old_box.overflow_x.is_scrollable() != new_box.overflow_x.is_scrollable()
                || old_column.is_multicol() != new_column.is_multicol()
                || old_column.column_span != new_column.column_span
                || alignment_establishes_new_block_formatting_context(old)
                    != alignment_establishes_new_block_formatting_context(new)
            {
                return true;
            }
        }

        if old_box.display.is_list_item() {
            let old_list = old.get_list();
            let new_list = new.get_list();
            if old_list.list_style_position != new_list.list_style_position
                || old_list.list_style_image != new_list.list_style_image
                || (new_list.list_style_image == StyloImage::None
                    && old_list.list_style_type != new_list.list_style_type)
            {
                return true;
            }
        }

        new.is_pseudo_style() && old.get_counters().content != new.get_counters().content
    };

    let text_shaping_needs_recollect = || {
        if old.clone_direction() != new.clone_direction()
            || old.clone_unicode_bidi() != new.clone_unicode_bidi()
        {
            return true;
        }

        let old_text = old.get_inherited_text();
        let new_text = new.get_inherited_text();
        !std::ptr::eq(old_text, new_text)
            && (old_text.white_space_collapse != new_text.white_space_collapse
                || old_text.text_transform != new_text.text_transform
                || old_text.word_break != new_text.word_break
                || old_text.line_break != new_text.line_break
                || old_text.overflow_wrap != new_text.overflow_wrap
                || old_text.letter_spacing != new_text.letter_spacing
                || old_text.word_spacing != new_text.word_spacing
                || old_text.text_rendering != new_text.text_rendering)
    };

    let inline_edges_need_recollect =
        || new.get_box().display.is_inline_flow() && PresentEdges::of(old) != PresentEdges::of(new);

    let table_needs_rebuild = || {
        matches!(
            new.get_box().display.inside(),
            DisplayInside::Table
                | DisplayInside::TableRowGroup
                | DisplayInside::TableColumn
                | DisplayInside::TableColumnGroup
                | DisplayInside::TableHeaderGroup
                | DisplayInside::TableFooterGroup
                | DisplayInside::TableRow
                | DisplayInside::TableCell
        ) && (old.get_position() != new.get_position()
            || old.get_padding() != new.get_padding()
            || old.get_border() != new.get_border())
    };

    if box_tree_needs_rebuild()
        || text_shaping_needs_recollect()
        || inline_edges_need_recollect()
        || table_needs_rebuild()
    {
        ALL_DAMAGE
    } else if (old.get_position().order != new.get_position().order
        || old.get_xul()._moz_box_ordinal_group != new.get_xul()._moz_box_ordinal_group)
        && !matches!(new.get_box().position, Position::Absolute | Position::Fixed)
    {
        RestyleDamage::RELAYOUT | REORDER_CHILDREN
    } else {
        RestyleDamage::RELAYOUT
    }
}
