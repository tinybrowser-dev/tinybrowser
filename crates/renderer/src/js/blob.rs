use std::cell::RefCell;
use std::rc::Rc;
use std::sync::OnceLock;

use rquickjs::{CompiledScript, Ctx, Exception, Result, context::EvalOptions};

static SHIMS: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/js_blobs/shims.br"));

enum ScopeState {
    Inactive,
    Empty,
    Loaded(Rc<[u8]>),
}

thread_local! {
    static ACTIVE_SHIMS: RefCell<ScopeState> = const { RefCell::new(ScopeState::Inactive) };
}

pub(crate) struct DecompressionScope {
    owns_slot: bool,
}

impl DecompressionScope {
    pub(crate) fn enter() -> Self {
        let owns_slot = ACTIVE_SHIMS.with(|slot| {
            let mut slot = slot.borrow_mut();
            match *slot {
                ScopeState::Inactive => {
                    *slot = ScopeState::Empty;
                    true
                }
                ScopeState::Empty | ScopeState::Loaded(_) => false,
            }
        });
        Self { owns_slot }
    }
}

impl Drop for DecompressionScope {
    fn drop(&mut self) {
        if self.owns_slot {
            ACTIVE_SHIMS.with(|slot| {
                *slot.borrow_mut() = ScopeState::Inactive;
            });
        }
    }
}

fn decompress_raw(ctx: &Ctx<'_>) -> Result<Rc<[u8]>> {
    let mut bytes = Vec::new();
    brotli_decompressor::BrotliDecompress(&mut &SHIMS[..], &mut bytes)
        .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))?;
    Ok(Rc::from(bytes))
}

fn load_shims_with<E>(
    decompress: impl FnOnce() -> std::result::Result<Rc<[u8]>, E>,
) -> std::result::Result<Rc<[u8]>, E> {
    if let Some(cached) = ACTIVE_SHIMS.with(|slot| match &*slot.borrow() {
        ScopeState::Loaded(bytes) => Some(Rc::clone(bytes)),
        ScopeState::Inactive | ScopeState::Empty => None,
    }) {
        return Ok(cached);
    }
    let bytes = decompress()?;
    ACTIVE_SHIMS.with(|slot| {
        let mut slot = slot.borrow_mut();
        match *slot {
            ScopeState::Empty => *slot = ScopeState::Loaded(Rc::clone(&bytes)),
            ScopeState::Inactive | ScopeState::Loaded(_) => {}
        }
    });
    Ok(bytes)
}

pub(crate) struct ShimBlob {
    offset: usize,
    len: usize,
    compiled: OnceLock<CompiledScript>,
}

impl ShimBlob {
    pub(crate) const fn new(descriptor: &'static [u8]) -> Self {
        let offset =
            u32::from_le_bytes([descriptor[0], descriptor[1], descriptor[2], descriptor[3]])
                as usize;
        let len = u32::from_le_bytes([descriptor[4], descriptor[5], descriptor[6], descriptor[7]])
            as usize;
        Self {
            offset,
            len,
            compiled: OnceLock::new(),
        }
    }

    pub(crate) fn compiled(
        &'static self,
        ctx: &Ctx<'_>,
        wrap: impl FnOnce(&str) -> String,
        filename: &str,
    ) -> Result<&'static CompiledScript> {
        if let Some(cached) = self.compiled.get() {
            return Ok(cached);
        }
        let bytes = load_shims_with(|| decompress_raw(ctx))?;
        let source = std::str::from_utf8(&bytes[self.offset..self.offset + self.len])
            .map_err(|err| Exception::throw_internal(ctx, &err.to_string()))?;
        let mut options = EvalOptions::default();
        options.filename = Some(filename.to_owned());
        let compiled = ctx.compile_script(wrap(source), options)?;
        drop(bytes);
        Ok(self.compiled.get_or_init(|| compiled))
    }
}
