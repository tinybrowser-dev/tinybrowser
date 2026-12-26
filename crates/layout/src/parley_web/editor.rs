use std::borrow::Cow;
use std::fmt::Debug;
use std::range::Range;

use icu_segmenter::GraphemeClusterSegmenter;
use parley::{
    Affinity, Alignment, BaseDirection, BoundingBox, Brush, Cursor, FontContext, Layout,
    LayoutContext, PlainEditor, Selection, StyleSet,
};

const MASK_CHAR: char = '\u{2022}';
const MASK_CHAR_LEN: usize = MASK_CHAR.len_utf8();

#[derive(Clone)]
struct Mask {
    value: String,
    boundaries: Vec<usize>,
}

impl Debug for Mask {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mask").finish_non_exhaustive()
    }
}

fn grapheme_boundaries(text: &str) -> Vec<usize> {
    let mut boundaries: Vec<usize> = GraphemeClusterSegmenter::new().segment_str(text).collect();
    if boundaries.is_empty() {
        boundaries.push(0);
    }
    boundaries
}

fn mask_chars(count: usize) -> String {
    std::iter::repeat_n(MASK_CHAR, count).collect()
}

impl Mask {
    fn new(value: String) -> Self {
        let boundaries = grapheme_boundaries(&value);
        Self { value, boundaries }
    }

    fn displayed(&self) -> String {
        mask_chars(self.boundaries.len() - 1)
    }

    fn value_offset(&self, displayed: usize, compose: Option<Range<usize>>) -> usize {
        let displayed = match compose {
            Some(compose) if displayed >= compose.end => {
                displayed - compose.end.saturating_sub(compose.start)
            }
            Some(compose) if displayed > compose.start => compose.start,
            _ => displayed,
        };
        let cluster = (displayed / MASK_CHAR_LEN).min(self.boundaries.len() - 1);
        self.boundaries[cluster]
    }

    fn displayed_offset(&self, value: usize) -> usize {
        let cluster = self
            .boundaries
            .partition_point(|&boundary| boundary < value);
        cluster.min(self.boundaries.len() - 1) * MASK_CHAR_LEN
    }

    fn previous_boundary(&self, value: usize) -> usize {
        let cluster = self
            .boundaries
            .partition_point(|&boundary| boundary < value);
        self.boundaries[cluster.saturating_sub(1)]
    }

    fn next_boundary(&self, value: usize) -> usize {
        let cluster = self
            .boundaries
            .partition_point(|&boundary| boundary <= value);
        self.boundaries[cluster.min(self.boundaries.len() - 1)]
    }
}

#[derive(Clone, Debug)]
pub struct TextEditor<T>
where
    T: Brush + Clone + Debug + PartialEq + Default,
{
    editor: PlainEditor<T>,
    mask: Option<Mask>,
}

impl<T> TextEditor<T>
where
    T: Brush + Clone + Debug + PartialEq + Default,
{
    #[must_use]
    pub fn new(font_size: f32) -> Self {
        Self {
            editor: PlainEditor::new(font_size),
            mask: None,
        }
    }

    pub fn driver<'a>(
        &'a mut self,
        font_cx: &'a mut FontContext,
        layout_cx: &'a mut LayoutContext<T>,
    ) -> TextEditorDriver<'a, T> {
        TextEditorDriver {
            editor: self,
            font_cx,
            layout_cx,
        }
    }

    #[must_use]
    pub fn text(&self) -> Cow<'_, str> {
        match &self.mask {
            Some(mask) => Cow::Borrowed(&mask.value),
            None if self.editor.is_composing() => Cow::Owned(self.editor.text().to_string()),
            None => Cow::Borrowed(self.editor.raw_text()),
        }
    }

    #[must_use]
    pub fn raw_text(&self) -> &str {
        match &self.mask {
            Some(mask) => &mask.value,
            None => self.editor.raw_text(),
        }
    }

    #[must_use]
    pub fn displayed_text(&self) -> &str {
        self.editor.raw_text()
    }

    pub fn set_text(&mut self, text: &str) {
        match &mut self.mask {
            Some(mask) => {
                *mask = Mask::new(text.to_string());
                self.editor.set_text(&mask.displayed());
            }
            None => self.editor.set_text(text),
        }
    }

    #[must_use]
    pub fn is_composing(&self) -> bool {
        self.editor.is_composing()
    }

    #[must_use]
    pub fn is_masked(&self) -> bool {
        self.mask.is_some()
    }

    fn value_offset(&self, displayed: usize) -> usize {
        match &self.mask {
            Some(mask) => mask.value_offset(
                displayed,
                self.editor.raw_compose().clone().map(Range::from),
            ),
            None => displayed,
        }
    }

    #[must_use]
    pub fn selection_range(&self) -> Range<usize> {
        let range = self.editor.raw_selection().text_range();
        Range::from(self.value_offset(range.start)..self.value_offset(range.end))
    }

    #[must_use]
    pub fn selection_anchor(&self) -> usize {
        self.value_offset(self.editor.raw_selection().anchor().index())
    }

    #[must_use]
    pub fn selection_focus(&self) -> usize {
        self.value_offset(self.editor.raw_selection().focus().index())
    }

    #[must_use]
    pub fn selection_is_collapsed(&self) -> bool {
        self.editor.raw_selection().is_collapsed()
    }

    #[must_use]
    pub fn selected_text(&self) -> Option<&str> {
        if self.is_masked() {
            return None;
        }
        self.editor.selected_text()
    }

    pub fn edit_styles(&mut self) -> &mut StyleSet<T> {
        self.editor.edit_styles()
    }

    pub fn set_width(&mut self, width: Option<f32>) {
        self.editor.set_width(width);
    }

    pub fn set_scale(&mut self, scale: f32) {
        self.editor.set_scale(scale);
    }

    #[must_use]
    pub fn scale(&self) -> f32 {
        self.editor.get_scale()
    }

    pub fn set_alignment(&mut self, alignment: Alignment) {
        self.editor.set_alignment(alignment);
    }

    pub fn set_base_direction(&mut self, base_direction: BaseDirection) {
        self.editor.set_base_direction(base_direction);
    }

    pub fn refresh_layout(&mut self, font_cx: &mut FontContext, layout_cx: &mut LayoutContext<T>) {
        self.editor.refresh_layout(font_cx, layout_cx);
    }

    #[must_use]
    pub fn try_layout(&self) -> Option<&Layout<T>> {
        self.editor.try_layout()
    }

    #[must_use]
    pub fn selection_geometry(&self) -> Vec<(BoundingBox, usize)> {
        self.editor.selection_geometry()
    }

    #[must_use]
    pub fn cursor_geometry(&self, size: f32) -> Option<BoundingBox> {
        self.editor.cursor_geometry(size)
    }
}

pub struct TextEditorDriver<'a, T>
where
    T: Brush + Clone + Debug + PartialEq + Default,
{
    editor: &'a mut TextEditor<T>,
    font_cx: &'a mut FontContext,
    layout_cx: &'a mut LayoutContext<T>,
}

macro_rules! forward {
    ($($(#[$doc:meta])* $name:ident($($arg:ident: $ty:ty),*);)+) => {
        $(
            $(#[$doc])*
            pub fn $name(&mut self, $($arg: $ty),*) {
                self.plain().$name($($arg),*);
            }
        )+
    };
}

macro_rules! forward_unless_masked {
    ($($(#[$doc:meta])* $name:ident($($arg:ident: $ty:ty),*) else $masked:ident();)+) => {
        $(
            $(#[$doc])*
            pub fn $name(&mut self, $($arg: $ty),*) {
                if self.editor.mask.is_some() {
                    $(let _ = $arg;)*
                    self.plain().$masked();
                } else {
                    self.plain().$name($($arg),*);
                }
            }
        )+
    };
}

impl<T> TextEditorDriver<'_, T>
where
    T: Brush + Clone + Debug + PartialEq + Default,
{
    #[must_use]
    pub fn editor(&self) -> &TextEditor<T> {
        self.editor
    }

    fn plain(&mut self) -> parley::PlainEditorDriver<'_, T> {
        self.editor.editor.driver(self.font_cx, self.layout_cx)
    }

    fn select_displayed(&mut self, anchor: usize, focus: usize) {
        let mut plain = self.plain();
        let layout = plain.layout();
        let selection = Selection::new(
            Cursor::from_byte_index(layout, anchor, Affinity::Downstream),
            Cursor::from_byte_index(layout, focus, Affinity::Downstream),
        );
        plain.set_selection(selection);
    }

    fn replace_masked(&mut self, range: Range<usize>, text: &str) {
        let Some(mask) = &mut self.editor.mask else {
            return;
        };
        if range.is_empty() && text.is_empty() && !self.editor.editor.is_composing() {
            return;
        }
        let mut value = std::mem::take(&mut mask.value);
        value.replace_range(range, text);
        *mask = Mask::new(value);
        let caret = mask.displayed_offset(range.start + text.len());
        self.editor.editor.set_text(&mask.displayed());
        self.select_displayed(caret, caret);
    }

    fn edit_masked(
        &mut self,
        text: &str,
        collapsed: impl FnOnce(&Mask, usize) -> Range<usize>,
    ) -> bool {
        let range = self.editor.selection_range();
        let Some(mask) = &self.editor.mask else {
            return false;
        };
        let range = if range.is_empty() {
            collapsed(mask, range.start)
        } else {
            range
        };
        self.replace_masked(range, text);
        true
    }

    pub fn set_masked(&mut self, masked: bool) {
        if masked == self.editor.is_masked() {
            return;
        }
        self.plain().clear_compose();
        let anchor = self.editor.selection_anchor();
        let focus = self.editor.selection_focus();
        let (anchor, focus) = if masked {
            let mask = Mask::new(self.editor.editor.raw_text().to_string());
            self.editor.editor.set_text(&mask.displayed());
            let offsets = (mask.displayed_offset(anchor), mask.displayed_offset(focus));
            self.editor.mask = Some(mask);
            offsets
        } else {
            let mask = self.editor.mask.take().unwrap();
            self.editor.editor.set_text(&mask.value);
            (anchor, focus)
        };
        self.select_displayed(anchor, focus);
    }

    pub fn insert_or_replace_selection(&mut self, text: &str) {
        if !self.edit_masked(text, |_, caret| Range::from(caret..caret)) {
            self.plain().insert_or_replace_selection(text);
        }
    }

    pub fn delete_selection(&mut self) {
        self.insert_or_replace_selection("");
    }

    pub fn delete(&mut self) {
        if !self.edit_masked("", |mask, caret| {
            Range::from(caret..mask.next_boundary(caret))
        }) {
            self.plain().delete();
        }
    }

    pub fn delete_word(&mut self) {
        if !self.edit_masked("", |mask, caret| Range::from(caret..mask.value.len())) {
            self.plain().delete_word();
        }
    }

    pub fn backdelete(&mut self) {
        if !self.edit_masked("", |mask, caret| {
            Range::from(mask.previous_boundary(caret)..caret)
        }) {
            self.plain().backdelete();
        }
    }

    pub fn backdelete_word(&mut self) {
        if !self.edit_masked("", |_, caret| Range::from(0..caret)) {
            self.plain().backdelete_word();
        }
    }

    pub fn set_compose(&mut self, text: &str, cursor: Option<(usize, usize)>) {
        if !self.editor.is_masked() {
            self.plain().set_compose(text, cursor);
            return;
        }
        if !self.editor.is_composing() {
            self.edit_masked("", |_, caret| Range::from(caret..caret));
        }
        let preedit = Mask::new(text.to_string());
        let cursor = cursor.map(|(start, end)| {
            (
                preedit.displayed_offset(start),
                preedit.displayed_offset(end),
            )
        });
        self.plain().set_compose(&preedit.displayed(), cursor);
    }

    forward! {
        clear_compose();
    }

    forward! {
        move_to_point(x: f32, y: f32);
        move_to_text_start();
        move_to_hard_line_start();
        move_to_line_start();
        move_to_text_end();
        move_to_hard_line_end();
        move_to_line_end();
        move_up();
        move_down();
        move_left();
        move_right();
    }
    forward_unless_masked! {
        move_word_left() else move_to_hard_line_start();
        move_word_right() else move_to_hard_line_end();
    }

    forward! {
        select_all();
        collapse_selection();
        select_to_text_start();
        select_to_hard_line_start();
        select_to_line_start();
        select_to_text_end();
        select_to_hard_line_end();
        select_to_line_end();
        select_up();
        select_down();
        select_left();
        select_right();
        select_hard_line_at_point(x: f32, y: f32);
        extend_selection_to_point(x: f32, y: f32);
        shift_click_extension(x: f32, y: f32);
    }
    forward_unless_masked! {
        select_word_left() else select_to_hard_line_start();
        select_word_right() else select_to_hard_line_end();
        select_word_at_point(x: f32, y: f32) else select_all();
    }

    pub fn select_byte_range(&mut self, start: usize, end: usize) {
        let Some(mask) = &self.editor.mask else {
            self.plain().select_byte_range(start, end);
            return;
        };
        if mask.value.is_char_boundary(start) && mask.value.is_char_boundary(end) {
            let (start, end) = (mask.displayed_offset(start), mask.displayed_offset(end));
            let mut plain = self.plain();
            plain.clear_compose();
            plain.select_byte_range(start, end);
        }
    }

    pub fn refresh_layout(&mut self) {
        self.editor
            .editor
            .refresh_layout(self.font_cx, self.layout_cx);
    }
}
