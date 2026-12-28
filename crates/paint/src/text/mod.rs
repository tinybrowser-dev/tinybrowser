mod parley;

pub(crate) use self::parley::{
    DrawTextContext, LineTransforms, RunRecord, TextPaintOptions, draw_glyph_run, glyph_run_rect,
    glyph_runs, stroke_inline_layout, stroke_text, text_selection_rects,
};
