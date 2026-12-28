pub use parlance;
pub use style::{FaceDescriptors, FontFaceOverrides};

pub(crate) mod local_fonts;
pub(crate) mod parley;
pub(crate) mod svg_fonts;

pub(crate) const fn default_system_fonts() -> bool {
    cfg!(all(feature = "system-fonts", not(target_arch = "wasm32")))
}
