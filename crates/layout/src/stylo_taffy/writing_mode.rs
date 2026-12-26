use servo_style::logical_geometry::{PhysicalSide, WritingMode};

pub trait WritingModeExt: Copy {
    fn swaps_axes(self) -> bool;

    fn line_left_is_bottom(self) -> bool;

    fn direction_of(self, own: WritingMode) -> taffy::Direction;

    fn direction(self) -> taffy::Direction;

    fn inline_left_is_end(self) -> bool;

    fn block_left_is_end(self) -> bool;

    fn block_start_is_reversed(self, own: WritingMode) -> bool;

    fn logical_rect<T>(self, physical: taffy::Rect<T>) -> taffy::Rect<T>;

    fn physical_rect<T>(self, logical: taffy::Rect<T>) -> taffy::Rect<T>;

    fn logical_size<T>(self, physical: taffy::Size<T>) -> taffy::Size<T>;

    fn logical_point<T>(self, physical: taffy::Point<T>) -> taffy::Point<T>;

    fn logical_aspect_ratio(self, physical: Option<f32>) -> Option<f32>;

    fn logical_float(self, float: taffy::Float) -> taffy::Float;

    fn logical_clear(self, clear: taffy::Clear) -> taffy::Clear;

    fn logical_text_align(self, align: taffy::TextAlign) -> taffy::TextAlign;

    fn transpose_style<S: taffy::CheapCloneStr>(self, style: &mut taffy::Style<S>);
}

#[inline]
fn taffy_left_side(wm: WritingMode) -> PhysicalSide {
    if wm.swaps_axes() {
        PhysicalSide::Top
    } else {
        PhysicalSide::Left
    }
}

impl WritingModeExt for WritingMode {
    #[inline]
    fn swaps_axes(self) -> bool {
        self.is_vertical()
    }

    #[inline]
    fn line_left_is_bottom(self) -> bool {
        self.contains(WritingMode::WRITING_MODE_SIDEWAYS_LR)
    }

    #[inline]
    fn direction_of(self, own: WritingMode) -> taffy::Direction {
        let ltr = if true {
            let own_start = if own.is_vertical() == self.is_vertical() {
                own.inline_start_physical_side()
            } else {
                own.block_start_physical_side()
            };
            own_start == taffy_left_side(self)
        } else {
            own.is_bidi_ltr()
        };
        if ltr {
            taffy::Direction::Ltr
        } else {
            taffy::Direction::Rtl
        }
    }

    #[inline]
    fn direction(self) -> taffy::Direction {
        self.direction_of(self)
    }

    #[inline]
    fn inline_left_is_end(self) -> bool {
        (self.direction() == taffy::Direction::Rtl) != self.line_left_is_bottom()
    }

    #[inline]
    fn block_left_is_end(self) -> bool {
        self.swaps_axes() && self.block_start_physical_side() == PhysicalSide::Right
    }

    #[inline]
    fn block_start_is_reversed(self, own: WritingMode) -> bool {
        let own_start = if own.is_vertical() == self.is_vertical() {
            own.block_start_physical_side()
        } else {
            own.inline_start_physical_side()
        };
        own_start != self.block_start_physical_side()
    }

    #[inline]
    fn logical_rect<T>(self, physical: taffy::Rect<T>) -> taffy::Rect<T> {
        if !self.swaps_axes() {
            return physical;
        }
        let (block_start, block_end) = if self.is_vertical_lr() {
            (physical.left, physical.right)
        } else {
            (physical.right, physical.left)
        };
        taffy::Rect {
            left: physical.top,
            right: physical.bottom,
            top: block_start,
            bottom: block_end,
        }
    }

    #[inline]
    fn physical_rect<T>(self, logical: taffy::Rect<T>) -> taffy::Rect<T> {
        if !self.swaps_axes() {
            return logical;
        }
        let (left, right) = if self.is_vertical_lr() {
            (logical.top, logical.bottom)
        } else {
            (logical.bottom, logical.top)
        };
        taffy::Rect {
            left,
            right,
            top: logical.left,
            bottom: logical.right,
        }
    }

    #[inline]
    fn logical_size<T>(self, physical: taffy::Size<T>) -> taffy::Size<T> {
        if self.swaps_axes() {
            physical.transpose()
        } else {
            physical
        }
    }

    #[inline]
    fn logical_point<T>(self, physical: taffy::Point<T>) -> taffy::Point<T> {
        if self.swaps_axes() {
            physical.transpose()
        } else {
            physical
        }
    }

    #[inline]
    fn logical_aspect_ratio(self, physical: Option<f32>) -> Option<f32> {
        if self.swaps_axes() {
            physical.map(|ratio| 1.0 / ratio)
        } else {
            physical
        }
    }

    #[inline]
    fn logical_float(self, float: taffy::Float) -> taffy::Float {
        if self.line_left_is_bottom() {
            match float {
                taffy::Float::Left => taffy::Float::Right,
                taffy::Float::Right => taffy::Float::Left,
                taffy::Float::None => taffy::Float::None,
            }
        } else {
            float
        }
    }

    #[inline]
    fn logical_clear(self, clear: taffy::Clear) -> taffy::Clear {
        if self.line_left_is_bottom() {
            match clear {
                taffy::Clear::Left => taffy::Clear::Right,
                taffy::Clear::Right => taffy::Clear::Left,
                other => other,
            }
        } else {
            clear
        }
    }

    #[inline]
    fn logical_text_align(self, align: taffy::TextAlign) -> taffy::TextAlign {
        if self.line_left_is_bottom() {
            match align {
                taffy::TextAlign::LegacyLeft => taffy::TextAlign::LegacyRight,
                taffy::TextAlign::LegacyRight => taffy::TextAlign::LegacyLeft,
                other => other,
            }
        } else {
            align
        }
    }

    fn transpose_style<S: taffy::CheapCloneStr>(self, style: &mut taffy::Style<S>) {
        if !self.swaps_axes() {
            return;
        }
        style.direction = self.direction();
        style.overflow = style.overflow.transpose();
        {
            style.float = self.logical_float(style.float);
            style.clear = self.logical_clear(style.clear);
        }
        {
            style.text_align = self.logical_text_align(style.text_align);
        }
        style.size = style.size.transpose();
        style.min_size = style.min_size.transpose();
        style.max_size = style.max_size.transpose();
        style.aspect_ratio = self.logical_aspect_ratio(style.aspect_ratio);
        style.inset = self.logical_rect(style.inset);
        style.margin = self.logical_rect(style.margin);
        style.padding = self.logical_rect(style.padding);
        style.border = self.logical_rect(style.border);
    }
}
