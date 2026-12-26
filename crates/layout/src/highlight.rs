// https://drafts.csswg.org/css-pseudo-4/#highlight-pseudos

use std::collections::HashMap;
use std::ops::Range;

use dom::NodeId;
use servo_style::color::AbsoluteColor;

use crate::BaseDocument;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HighlightColors {
    pub background: AbsoluteColor,
    pub color: Option<AbsoluteColor>,
}

#[derive(Clone, Debug, Default)]
pub struct Highlights {
    pub text: HashMap<NodeId, Vec<(Range<usize>, HighlightColors)>>,
    pub replaced: HashMap<NodeId, AbsoluteColor>,
    pub text_input: Option<(NodeId, HighlightColors)>,
}

impl BaseDocument {
    pub fn set_highlights(&mut self, highlights: Option<Highlights>) {
        self.highlights = highlights;
    }

    pub fn highlights(&self) -> Option<&Highlights> {
        self.highlights.as_ref()
    }

    pub fn sync_text_input_selection(&mut self, node_id: NodeId, anchor: usize, focus: usize) {
        let Some(text_input) = self.layout.text_input_data_mut(node_id) else {
            return;
        };
        if text_input.editor.selection_anchor() == anchor
            && text_input.editor.selection_focus() == focus
        {
            return;
        }
        {
            let mut font_ctx = self.font_ctx.lock().unwrap();
            let mut driver = text_input
                .editor
                .driver(&mut font_ctx, &mut self.layout_ctx);
            driver.select_byte_range(anchor, focus);
            driver.refresh_layout();
        }
        self.clamp_text_input_scroll(node_id);
    }
}
