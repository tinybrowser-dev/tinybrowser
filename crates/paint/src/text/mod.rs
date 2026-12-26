mod parley;

pub(crate) use self::parley::{
    DrawTextContext, LineTransforms, RunRecord, TextPaintOptions, draw_glyph_run,
    draw_inline_backgrounds, glyph_run_rect, glyph_runs, stroke_text, text_selection_rects,
};
