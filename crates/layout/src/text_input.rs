use crate::parley_web::TextEditor;
use parley::{FontContext, LayoutContext};
use std::range::Range;

use crate::text::parley::TextBrush;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextControlSelection {
    pub utf16_range: Range<usize>,
}

pub struct TextInputData {
    pub editor: Box<TextEditor<TextBrush>>,
    wrap_width: Option<f32>,
    pub is_multiline: bool,
    pub scroll_offset: f32,
    pub content_box_subpixel_offset: taffy::Point<f32>,
}

impl Clone for TextInputData {
    fn clone(&self) -> Self {
        TextInputData::new(self.is_multiline)
    }
}

impl TextInputData {
    #[must_use]
    pub fn new(is_multiline: bool) -> Self {
        let editor = Box::new(TextEditor::new(16.0));
        Self {
            editor,
            wrap_width: None,
            is_multiline,
            scroll_offset: 0.0,
            content_box_subpixel_offset: taffy::Point::ZERO,
        }
    }

    #[must_use]
    pub fn selection_data(&self) -> TextControlSelection {
        let anchor = self.editor.selection_anchor();
        let focus = self.editor.selection_focus();
        let (start, end) = (anchor.min(focus), anchor.max(focus));
        let text = self.editor.raw_text();
        let start_utf16 = text[..start].encode_utf16().count();
        let end_utf16 = start_utf16 + text[start..end].encode_utf16().count();
        TextControlSelection {
            utf16_range: Range::from(start_utf16..end_utf16),
        }
    }

    pub(crate) fn set_scale(&mut self, scale: f32) {
        self.editor.set_scale(scale);
        if let Some(width) = self.wrap_width {
            self.editor.set_width(Some(width * scale));
        }
    }

    pub(crate) fn set_wrap_width(&mut self, width: Option<f32>) {
        self.wrap_width = width;
        self.editor
            .set_width(width.map(|width| width * self.editor.scale()));
    }

    pub(crate) fn vertical_centering_offset(&self, content_box_height: f32) -> f32 {
        if self.is_multiline {
            return 0.0;
        }
        self.editor.try_layout().map_or(0.0, |layout| {
            ((content_box_height - layout.height() / layout.scale()) / 2.0).max(0.0)
        })
    }

    pub(crate) fn click_at_point(
        &mut self,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        point: taffy::Point<f32>,
        click_count: u16,
        shift: bool,
    ) {
        let scale = self.editor.scale();
        let (x, y) = (point.x * scale, point.y * scale);
        let mut driver = self.editor.driver(font_ctx, layout_ctx);
        match click_count {
            1 if shift => driver.shift_click_extension(x, y),
            1 => driver.move_to_point(x, y),
            2 => driver.select_word_at_point(x, y),
            _ => driver.select_hard_line_at_point(x, y),
        }
    }

    pub fn set_text(
        &mut self,
        font_ctx: &mut FontContext,
        layout_ctx: &mut LayoutContext<TextBrush>,
        text: &str,
    ) {
        if self.editor.text() != text {
            self.editor.set_text(text);
            let mut driver = self.editor.driver(font_ctx, layout_ctx);
            driver.refresh_layout();
            driver.move_to_text_end();
        }
    }

    #[must_use]
    pub fn metrics(&self) -> Option<taffy::Size<f32>> {
        let layout = self.editor.try_layout()?;
        let width = if self.is_multiline {
            layout.width()
        } else {
            layout.full_width()
        };
        Some(taffy::Size {
            width: width / layout.scale(),
            height: layout.height() / layout.scale(),
        })
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "CSS layout/paint coordinates convert between f64, f32, and bounded integer units"
    )]
    pub fn clamp_scroll_offset(&mut self, content_box_width: f32, content_box_height: f32) {
        let Some(size) = self.metrics() else {
            return;
        };
        let scale = self.editor.scale();
        let Some(caret) = self.editor.cursor_geometry(1.5) else {
            return;
        };
        let (caret_start, caret_end, content, viewport) = if self.is_multiline {
            (
                caret.y0 as f32 / scale,
                caret.y1 as f32 / scale,
                size.height,
                content_box_height,
            )
        } else {
            (
                caret.x0 as f32 / scale,
                caret.x1 as f32 / scale,
                size.width,
                content_box_width,
            )
        };

        let mut offset = self.scroll_offset;
        if caret_end > offset + viewport {
            offset = caret_end - viewport;
        }
        if caret_start < offset {
            offset = caret_start;
        }
        let max_offset = (content.max(caret_end) - viewport).max(0.0);
        self.scroll_offset = offset.clamp(0.0, max_offset);
    }

    #[must_use]
    pub fn max_scroll_offset(&self, content_box_width: f32, content_box_height: f32) -> f32 {
        let Some(size) = self.metrics() else {
            return 0.0;
        };
        let (content, viewport) = if self.is_multiline {
            (size.height, content_box_height)
        } else {
            (size.width, content_box_width)
        };
        (content - viewport).max(0.0)
    }

    pub fn scroll_by(
        &mut self,
        delta: f32,
        content_box_width: f32,
        content_box_height: f32,
    ) -> f32 {
        let max_offset = self.max_scroll_offset(content_box_width, content_box_height);
        if max_offset <= 0.0 {
            return delta;
        }
        let new_offset = (self.scroll_offset - delta).clamp(0.0, max_offset);
        let consumed = self.scroll_offset - new_offset;
        self.scroll_offset = new_offset;
        delta - consumed
    }
}
