#![expect(
    unsafe_code,
    reason = "QuickJS cannot verify bytecode, so embedding it is an unsafe promise about build.rs"
)]

use rquickjs::CompiledScript;

use super::deferred::{DeferredGlobal, DeferredMember, DeferredModule};

pub(super) struct Bundle {
    pub(super) scripts: &'static [&'static CompiledScript],
    pub(super) deferred: &'static [&'static DeferredModule],
}

macro_rules! shims {
    ($($name:ident = $file:literal;)*) => {
        $(
            // SAFETY: `build.rs` wrote this file with `Ctx::compile_script` from the same rquickjs.
            pub(super) static $name: CompiledScript = unsafe {
                CompiledScript::from_static(include_bytes!(concat!(
                    env!("OUT_DIR"),
                    "/js_shims/",
                    $file
                )))
            };
        )*
    };
}

include!(concat!(env!("OUT_DIR"), "/js_shims/shims.rs"));
