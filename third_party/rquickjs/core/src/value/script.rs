//! Classic scripts that are compiled once and can be saved as bytecode.

use alloc::{ffi::CString, vec::Vec};
use core::{ffi::CStr, mem::MaybeUninit, slice};

use crate::{qjs, Ctx, FromJs, Result, Value};

/// A compiled classic script that has not run yet.
#[derive(Clone, Debug)]
pub struct Script<'js>(Value<'js>);

impl<'js> Script<'js> {
    /// Compile a script without running it. It is strict only if it says so itself.
    pub fn compile(ctx: &Ctx<'js>, source: &str, filename: &str) -> Result<Self> {
        let filename = CString::new(filename)?;
        let flags = (qjs::JS_EVAL_TYPE_GLOBAL | qjs::JS_EVAL_FLAG_COMPILE_ONLY) as i32;
        // SAFETY: `eval_raw` returns an owned value of `ctx`.
        let script = unsafe {
            let value = ctx.eval_raw(source, &filename, flags)?;
            Value::from_js_value(ctx.clone(), value)
        };
        Ok(Self(script))
    }

    /// The bytecode of the script, without its source and file name.
    pub fn to_bytecode(&self) -> Result<Vec<u8>> {
        // SAFETY: the value is a compiled script, which is what `JS_WriteScript` takes.
        unsafe { write_bytecode(self.0.ctx(), self.0.as_js_value()) }
    }

    /// Load a script that was saved with [`Script::to_bytecode`].
    ///
    /// # Safety
    ///
    /// `bytecode` must be unmodified output of [`Script::to_bytecode`] from a build with the
    /// same [`qjs::BYTECODE_ID`], for a script compiled from the same `source`. QuickJS does not
    /// verify bytecode before running it.
    pub unsafe fn from_bytecode(
        ctx: &Ctx<'js>,
        bytecode: &[u8],
        source: &str,
        filename: &str,
    ) -> Result<Self> {
        let filename = CString::new(filename)?;
        let value = unsafe { read_bytecode(ctx, bytecode, source, &filename)? };
        Ok(Self(unsafe { Value::from_js_value(ctx.clone(), value) }))
    }

    /// Run the script.
    pub fn eval<V: FromJs<'js>>(self) -> Result<V> {
        let ctx = self.0.ctx().clone();
        // SAFETY: `JS_EvalFunction` takes ownership of the compiled script.
        let value = unsafe {
            #[cfg(feature = "parallel")]
            qjs::JS_UpdateStackTop(qjs::JS_GetRuntime(ctx.as_ptr()));
            let value = qjs::JS_EvalFunction(ctx.as_ptr(), self.0.into_js_value());
            let value = ctx.handle_exception(value)?;
            Value::from_js_value(ctx.clone(), value)
        };
        V::from_js(&ctx, value)
    }
}

/// # Safety
///
/// `compiled` must be a compiled script or module of `ctx`.
pub(crate) unsafe fn write_bytecode(ctx: &Ctx<'_>, compiled: qjs::JSValue) -> Result<Vec<u8>> {
    let mut len = MaybeUninit::uninit();
    let buf = unsafe { qjs::JS_WriteScript(ctx.as_ptr(), len.as_mut_ptr(), compiled) };
    if buf.is_null() {
        return Err(ctx.raise_exception());
    }
    let bytecode = unsafe { slice::from_raw_parts(buf, len.assume_init() as usize) }.to_vec();
    unsafe { qjs::js_free(ctx.as_ptr(), buf.cast()) };
    Ok(bytecode)
}

/// # Safety
///
/// The same as for [`Script::from_bytecode`].
pub(crate) unsafe fn read_bytecode(
    ctx: &Ctx<'_>,
    bytecode: &[u8],
    source: &str,
    filename: &CStr,
) -> Result<qjs::JSValue> {
    let value = unsafe {
        qjs::JS_ReadScript(
            ctx.as_ptr(),
            bytecode.as_ptr(),
            bytecode.len() as _,
            source.as_ptr().cast(),
            source.len() as _,
            filename.as_ptr(),
        )
    };
    unsafe { ctx.handle_exception(value) }
}

#[cfg(test)]
mod test {
    use crate::{CatchResultExt, Context, Function, Module, Runtime, Script};

    const SOURCE: &str = "/* π */ globalThis.f = function (x) { return x * 2 + 1 };\n\
                          globalThis.g = () => { throw new Error('g') };\n\
                          f.toString() + 1";

    fn saved_script() -> alloc::vec::Vec<u8> {
        let context = Context::full(&Runtime::new().unwrap()).unwrap();
        context.with(|ctx| {
            Script::compile(&ctx, SOURCE, "first.js")
                .unwrap()
                .to_bytecode()
                .unwrap()
        })
    }

    #[test]
    fn saved_script_runs_in_another_runtime_under_another_name() {
        let bytecode = saved_script();
        assert!(!bytecode.windows(8).any(|window| window == b"first.js"));
        let context = Context::full(&Runtime::new().unwrap()).unwrap();
        context.with(|ctx| {
            let script =
                unsafe { Script::from_bytecode(&ctx, &bytecode, SOURCE, "second.js") }.unwrap();
            let result: alloc::string::String = script.eval().unwrap();
            assert_eq!(result, "function (x) { return x * 2 + 1 }1");
            let f: Function = ctx.globals().get("f").unwrap();
            assert_eq!(f.call::<_, i32>((20,)).unwrap(), 41);
            let g: Function = ctx.globals().get("g").unwrap();
            let error = g.call::<_, ()>(()).catch(&ctx).unwrap_err();
            let stack = alloc::format!("{error}");
            assert!(stack.contains("second.js:2:"), "{stack}");
        });
    }

    #[test]
    fn damaged_or_foreign_bytecode_is_an_error() {
        let bytecode = saved_script();
        let context = Context::full(&Runtime::new().unwrap()).unwrap();
        context.with(|ctx| {
            let read = |bytecode: &[u8], source: &str| {
                unsafe { Script::from_bytecode(&ctx, bytecode, source, "a.js") }
                    .catch(&ctx)
                    .is_err()
            };
            let mut flipped = bytecode.clone();
            *flipped.last_mut().unwrap() ^= 1;
            assert!(read(&flipped, SOURCE));
            assert!(read(&bytecode[..bytecode.len() / 2], SOURCE));
            assert!(read(&[], SOURCE));
            assert!(read(&bytecode, "f"));
        });
    }

    #[test]
    fn saved_module_keeps_its_requests_and_attributes() {
        const MODULE: &str = "import a from './a.json' with { type: 'json' };\n\
                              import * as b from './b.js';\n\
                              export const c = [a, b, import.meta.url];";
        let context = Context::full(&Runtime::new().unwrap()).unwrap();
        let bytecode = context.with(|ctx| {
            Module::declare(ctx.clone(), "one.js", MODULE)
                .unwrap()
                .to_bytecode()
                .unwrap()
        });
        let context = Context::full(&Runtime::new().unwrap()).unwrap();
        context.with(|ctx| {
            let module =
                unsafe { Module::from_bytecode(ctx.clone(), &bytecode, MODULE, "two.js") }.unwrap();
            assert_eq!(module.name::<alloc::string::String>().unwrap(), "two.js");
            assert_eq!(module.requests().unwrap(), ["./a.json", "./b.js"]);
            #[cfg(feature = "loader")]
            {
                let attributes = module.request_attributes(0).unwrap().unwrap();
                assert_eq!(attributes.get_type().unwrap().as_deref(), Some("json"));
                assert!(module.request_attributes(1).unwrap().is_none());
            }
        });
    }
}
