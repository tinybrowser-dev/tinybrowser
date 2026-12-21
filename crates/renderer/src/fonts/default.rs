use std::path::PathBuf;

use super::{FontConfig, Fonts, install_builtin_fallback};

pub(super) fn system() -> Fonts {
    let mut font_ctx = parley::FontContext::default();
    font_ctx.collection.make_shared();
    let builtin_fallback = if font_ctx.collection.family_ids().next().is_none() {
        install_builtin_fallback(&mut font_ctx)
    } else {
        None
    };
    Fonts {
        ctx: font_ctx,
        builtin_fallback,
    }
}

pub(super) fn install_font_config(_config: FontConfig) {}

pub(super) fn font_config() -> &'static FontConfig {
    static DEFAULT: FontConfig = FontConfig {
        config_file: None,
        dirs: None,
        user_dirs: Vec::new(),
    };
    &DEFAULT
}

pub(super) fn preload_system_fonts() -> Vec<PathBuf> {
    let _ = Fonts::system();
    Vec::new()
}
