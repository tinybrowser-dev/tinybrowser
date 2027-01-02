#![expect(
    unsafe_code,
    reason = "QuickJS cannot verify bytecode, so loading it is an unsafe promise about who saved it"
)]

use rquickjs::{Ctx, Module, Result, Script, module::Declared};

use crate::protocol::{ScriptCacheHost, ScriptKey, ScriptKind, ScriptLookup};

// https://source.chromium.org/chromium/chromium/src/+/main:third_party/blink/renderer/bindings/core/v8/v8_code_cache.cc — a small script compiles faster than its cache entry loads
const MIN_SOURCE_BYTES: usize = 4096;

// https://html.spec.whatwg.org/multipage/webappapis.html#creating-a-classic-script
pub(super) fn compile_classic<'js>(
    ctx: &Ctx<'js>,
    cache: &(impl ScriptCacheHost + ?Sized),
    source: &str,
    filename: &str,
) -> Result<Script<'js>> {
    compile_cached(
        ctx,
        cache,
        ScriptKind::Classic,
        source,
        // SAFETY: the key names this source and the browser returns only what a renderer of this build, locked to the same site, saved under it; QuickJS checks the checksum against damage on disk.
        |bytecode| unsafe { Script::from_bytecode(ctx, bytecode, source, filename) },
        || Script::compile(ctx, source, filename),
        Script::to_bytecode,
    )
}

// https://html.spec.whatwg.org/multipage/webappapis.html#creating-a-javascript-module-script
pub(super) fn compile_module<'js>(
    ctx: &Ctx<'js>,
    cache: &(impl ScriptCacheHost + ?Sized),
    source: &str,
    name: &str,
) -> Result<Module<'js, Declared>> {
    compile_cached(
        ctx,
        cache,
        ScriptKind::Module,
        source,
        // SAFETY: the key names this source and the browser returns only what a renderer of this build, locked to the same site, saved under it; QuickJS checks the checksum against damage on disk.
        |bytecode| unsafe { Module::from_bytecode(ctx.clone(), bytecode, source, name) },
        || Module::declare(ctx.clone(), name, source),
        Module::to_bytecode,
    )
}

// https://v8.dev/blog/code-caching-for-devs
fn compile_cached<T>(
    ctx: &Ctx<'_>,
    cache: &(impl ScriptCacheHost + ?Sized),
    kind: ScriptKind,
    source: &str,
    load: impl FnOnce(&[u8]) -> Result<T>,
    compile: impl FnOnce() -> Result<T>,
    save: impl FnOnce(&T) -> Result<Vec<u8>>,
) -> Result<T> {
    if source.len() < MIN_SOURCE_BYTES {
        return compile();
    }
    let key = ScriptKey::new(kind, source);
    match cache.cached_script(&key) {
        ScriptLookup::Hit(bytecode) => match load(&bytecode) {
            Ok(script) => return Ok(script),
            Err(error) => {
                logging::warn!(
                    target: "renderer::script_cache",
                    "damaged cache entry: {error}: {:?}",
                    ctx.catch()
                );
            }
        },
        ScriptLookup::Miss => {}
        ScriptLookup::Unavailable => return compile(),
    }
    let script = compile()?;
    match save(&script) {
        Ok(bytecode) => cache.cache_script(&key, bytecode),
        Err(error) => logging::warn!(
            target: "renderer::script_cache",
            "a compiled script could not be saved: {error}: {:?}",
            ctx.catch()
        ),
    }
    Ok(script)
}
