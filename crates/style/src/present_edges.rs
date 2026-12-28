use app_units::Au;
use servo_style::Zero as _;
use servo_style::properties::ComputedValues;
use servo_style::values::computed::{BorderStyle, Margin, NonNegativeLengthPercentage};

// https://drafts.csswg.org/css-inline-3/#invisible-line-boxes
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PresentEdges {
    pub inline_axis: bool,
    pub block_axis: bool,
}

impl PresentEdges {
    pub const NONE: Self = Self {
        inline_axis: false,
        block_axis: false,
    };

    #[must_use]
    pub fn of(style: &ComputedValues) -> Self {
        let margin = style.get_margin();
        let padding = style.get_padding();
        let border = style.get_border();
        let horizontal = has_edge(
            &margin.margin_left,
            &padding.padding_left,
            border.border_left_width.0,
            border.border_left_style,
        ) || has_edge(
            &margin.margin_right,
            &padding.padding_right,
            border.border_right_width.0,
            border.border_right_style,
        );
        let vertical = has_edge(
            &margin.margin_top,
            &padding.padding_top,
            border.border_top_width.0,
            border.border_top_style,
        ) || has_edge(
            &margin.margin_bottom,
            &padding.padding_bottom,
            border.border_bottom_width.0,
            border.border_bottom_style,
        );
        if style.writing_mode.is_vertical() {
            Self {
                inline_axis: vertical,
                block_axis: horizontal,
            }
        } else {
            Self {
                inline_axis: horizontal,
                block_axis: vertical,
            }
        }
    }

    #[must_use]
    pub const fn any(self) -> bool {
        self.inline_axis || self.block_axis
    }
}

fn has_edge(
    margin: &Margin,
    padding: &NonNegativeLengthPercentage,
    border_width: Au,
    border_style: BorderStyle,
) -> bool {
    let has_margin = match margin {
        Margin::LengthPercentage(length) => !length.is_zero(),
        _ => false,
    };
    has_margin || !padding.0.is_zero() || (border_width != Au(0) && !border_style.none_or_hidden())
}
