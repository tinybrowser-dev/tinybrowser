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

#[cfg(test)]
mod shared_font_tests {
    use super::{FALLBACK_GENERICS, Fonts, install_builtin_fallback};
    use std::sync::Arc;

    static REGISTERED: &[u8] = include_bytes!("../../testdata/tiny.ttf");
    static FALLBACK: &[u8] = include_bytes!("../../testdata/tiny-fallback.ttf");

    fn empty_fonts_with_builtin_fallback() -> Fonts {
        let mut font_ctx = parley::FontContext {
            collection: parley::fontique::Collection::new(parley::fontique::CollectionOptions {
                shared: true,
                system_fonts: false,
            }),
            source_cache: parley::fontique::SourceCache::default(),
        };
        let builtin_fallback = install_builtin_fallback(&mut font_ctx);
        Fonts {
            ctx: font_ctx,
            builtin_fallback,
        }
    }

    #[test]
    fn a_clone_sees_fonts_registered_after_system() {
        let mut fonts = Fonts::system();
        let mut clone = fonts.clone();
        assert!(
            clone
                .ctx
                .collection
                .family_by_name("Tinybrowser Test")
                .is_none(),
            "the fixture family starts unregistered"
        );
        assert!(
            clone
                .ctx
                .collection
                .family_by_name("Tinybrowser Fallback")
                .is_none(),
            "the fixture family starts unregistered"
        );
        let data: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(REGISTERED);
        assert_eq!(fonts.register_font(data), 1);
        assert_eq!(fonts.register_fallback_font(FALLBACK.to_vec()), 1);
        assert!(
            clone
                .ctx
                .collection
                .family_by_name("Tinybrowser Test")
                .is_some()
        );
        assert!(
            clone
                .ctx
                .collection
                .family_by_name("Tinybrowser Fallback")
                .is_some()
        );
        assert!(clone.has_families());
    }

    #[test]
    fn builtin_fallback_yields_priority_to_user_registered_fonts() {
        let mut fonts = empty_fonts_with_builtin_fallback();
        let mut clone = fonts.clone();
        let builtin_id = fonts
            .builtin_fallback
            .expect("embedded fallback font decodes");
        assert!(!fonts.has_families());
        assert_eq!(
            fonts.ctx.collection.family_name(builtin_id),
            Some("TinyBrowser Sans")
        );
        for generic in FALLBACK_GENERICS {
            let list: Vec<_> = clone.ctx.collection.generic_families(generic).collect();
            assert_eq!(list, vec![builtin_id]);
        }

        assert_eq!(fonts.register_fallback_font(FALLBACK.to_vec()), 1);
        assert!(clone.has_families());
        let user_id = clone
            .ctx
            .collection
            .family_id("Tinybrowser Fallback")
            .expect("user fallback family registered");
        for generic in FALLBACK_GENERICS {
            let list: Vec<_> = clone.ctx.collection.generic_families(generic).collect();
            assert_eq!(list, vec![user_id, builtin_id]);
        }
    }
}
