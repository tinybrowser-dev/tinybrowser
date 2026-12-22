use std::path::PathBuf;
use std::sync::Arc;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as platform;

#[cfg(not(target_os = "linux"))]
mod default;
#[cfg(not(target_os = "linux"))]
use default as platform;

static BUILTIN_FALLBACK_FONT: &[u8] = include_bytes!("../../assets/fallback-sans.woff2");

const FALLBACK_GENERICS: [parley::fontique::GenericFamily; 4] = [
    parley::fontique::GenericFamily::SansSerif,
    parley::fontique::GenericFamily::Serif,
    parley::fontique::GenericFamily::Monospace,
    parley::fontique::GenericFamily::SystemUi,
];

fn install_builtin_fallback(
    font_ctx: &mut parley::FontContext,
) -> Option<parley::fontique::FamilyId> {
    let decoded = crate::js::fonts::decode_font(BUILTIN_FALLBACK_FONT.to_vec());
    if decoded.is_empty() {
        return None;
    }
    let registered = font_ctx
        .collection
        .register_fonts(parley::fontique::Blob::new(Arc::new(decoded)), None);
    let id = registered.first().map(|(id, _)| *id)?;
    for generic in FALLBACK_GENERICS {
        font_ctx
            .collection
            .set_generic_families(generic, std::iter::once(id));
    }
    Some(id)
}

#[derive(Clone)]
pub struct Fonts {
    ctx: parley::FontContext,
    builtin_fallback: Option<parley::fontique::FamilyId>,
}

impl Fonts {
    #[must_use]
    pub fn system() -> Self {
        platform::system()
    }

    pub(crate) fn font_context(&self) -> parley::FontContext {
        self.ctx.clone()
    }

    pub(crate) fn into_font_context(self) -> parley::FontContext {
        self.ctx
    }

    #[must_use]
    pub fn has_families(&mut self) -> bool {
        self.ctx
            .collection
            .family_ids()
            .any(|id| Some(id) != self.builtin_fallback)
    }

    pub fn register_font(&mut self, data: Arc<dyn AsRef<[u8]> + Send + Sync>) -> usize {
        self.ctx
            .collection
            .register_fonts(parley::fontique::Blob::new(data), None)
            .len()
    }

    pub fn register_fallback_font(&mut self, data: Vec<u8>) -> usize {
        use parley::fontique::Blob;

        let decoded = crate::js::fonts::decode_font(data);
        if decoded.is_empty() {
            return 0;
        }
        let registered = self
            .ctx
            .collection
            .register_fonts(Blob::new(Arc::new(decoded)), None);
        let families: Vec<_> = registered.iter().map(|(id, _)| *id).collect();
        if !families.is_empty() {
            for generic in FALLBACK_GENERICS {
                if let Some(builtin) = self.builtin_fallback {
                    let mut ordered: Vec<_> = self
                        .ctx
                        .collection
                        .generic_families(generic)
                        .filter(|&id| id != builtin)
                        .collect();
                    for &id in &families {
                        if !ordered.contains(&id) {
                            ordered.push(id);
                        }
                    }
                    ordered.push(builtin);
                    self.ctx
                        .collection
                        .set_generic_families(generic, ordered.into_iter());
                } else {
                    self.ctx
                        .collection
                        .append_generic_families(generic, families.iter().copied());
                }
            }
        }
        families.len()
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FontConfig {
    pub config_file: Option<PathBuf>,
    pub dirs: Option<Vec<PathBuf>>,
    pub user_dirs: Vec<PathBuf>,
}

pub fn install_font_config(config: FontConfig) {
    platform::install_font_config(config);
}

#[must_use]
pub fn font_config() -> &'static FontConfig {
    platform::font_config()
}

#[must_use]
pub fn preload_system_fonts() -> Vec<PathBuf> {
    platform::preload_system_fonts()
}
