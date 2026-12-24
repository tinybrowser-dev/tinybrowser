#![expect(
    unsafe_code,
    reason = "QuickJS cannot verify bytecode, so embedding it is an unsafe promise about build.rs"
)]

use rquickjs::{CompiledScript, Ctx, Exception};

use super::deferred::{DeferredGlobal, DeferredMember, DeferredModule};

pub(super) struct Bundle {
    pub(super) scripts: &'static [&'static CompiledScript],
    pub(super) deferred: &'static [&'static DeferredModule],
}

pub(crate) struct CompressedScript(&'static [u8]);

impl CompressedScript {
    pub(super) fn decompress(&self, ctx: &Ctx<'_>) -> rquickjs::Result<CompiledScript> {
        let mut bytecode = Vec::new();
        brotli_decompressor::BrotliDecompress(&mut &self.0[..], &mut bytecode)
            .map_err(|error| Exception::throw_internal(ctx, &error.to_string()))?;
        // SAFETY: `build.rs` compressed the output of `Ctx::compile_script` from the same rquickjs.
        Ok(unsafe { CompiledScript::from_vec(bytecode) })
    }
}

macro_rules! compressed_shims {
    ($($name:ident = $file:literal;)*) => {
        $(
            pub(super) static $name: CompressedScript = CompressedScript(include_bytes!(concat!(
                env!("OUT_DIR"),
                "/js_shims/",
                $file
            )));
        )*
    };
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
