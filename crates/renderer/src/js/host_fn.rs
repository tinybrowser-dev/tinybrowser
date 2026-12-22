use rquickjs::function::{NativeFunc, Params};
use rquickjs::{Ctx, Function, IntoJs, Result, Value};

pub(crate) type Hook = for<'a, 'js> fn(Params<'a, 'js>) -> Result<Value<'js>>;

#[derive(Clone, Copy)]
struct Uniform(Hook);

impl NativeFunc for Uniform {
    fn call<'js>(&self, params: Params<'_, 'js>) -> Result<Value<'js>> {
        (self.0)(params)
    }
}

pub(crate) fn function<'js>(ctx: &Ctx<'js>, length: usize, hook: Hook) -> Result<Function<'js>> {
    Function::new_native(ctx.clone(), Uniform(hook))?.with_length(length)
}

pub(crate) fn finish<'js, T: IntoJs<'js>>(value: T, ctx: &Ctx<'js>) -> Result<Value<'js>> {
    value.into_js(ctx)
}

macro_rules! host_fn {
    ($wrapper:ident = $handler:ident () -> $ret:ty) => {
        fn $wrapper<'js>(params: rquickjs::function::Params<'_, 'js>) -> rquickjs::Result<rquickjs::Value<'js>> {
            crate::js::host_fn::finish($handler(), params.ctx())
        }
    };
    ($wrapper:ident = $handler:ident (ctx $(,)?) -> try $ret:ty) => {
        fn $wrapper<'js>(params: rquickjs::function::Params<'_, 'js>) -> rquickjs::Result<rquickjs::Value<'js>> {
            let ctx = params.ctx().clone();
            crate::js::host_fn::finish($handler(ctx.clone())?, &ctx)
        }
    };
    ($wrapper:ident = $handler:ident (ctx $(,)?) -> $ret:ty) => {
        fn $wrapper<'js>(params: rquickjs::function::Params<'_, 'js>) -> rquickjs::Result<rquickjs::Value<'js>> {
            let ctx = params.ctx().clone();
            crate::js::host_fn::finish($handler(ctx.clone()), &ctx)
        }
    };
    ($wrapper:ident = $handler:ident (ctx $(, $arg:ident : $ty:ty)* $(,)?) -> try $ret:ty) => {
        fn $wrapper<'js>(params: rquickjs::function::Params<'_, 'js>) -> rquickjs::Result<rquickjs::Value<'js>> {
            let ctx = params.ctx().clone();
            let mut requirement = rquickjs::function::ParamRequirement::none();
            $(requirement = requirement.combine(<$ty as rquickjs::function::FromParam>::param_requirement());)*
            params.check_params(requirement)?;
            let mut access = params.access();
            $(let $arg: $ty = rquickjs::function::FromParam::from_param(&mut access)?;)*
            crate::js::host_fn::finish($handler(ctx.clone(), $($arg),*)?, &ctx)
        }
    };
    ($wrapper:ident = $handler:ident (ctx $(, $arg:ident : $ty:ty)* $(,)?) -> $ret:ty) => {
        fn $wrapper<'js>(params: rquickjs::function::Params<'_, 'js>) -> rquickjs::Result<rquickjs::Value<'js>> {
            let ctx = params.ctx().clone();
            let mut requirement = rquickjs::function::ParamRequirement::none();
            $(requirement = requirement.combine(<$ty as rquickjs::function::FromParam>::param_requirement());)*
            params.check_params(requirement)?;
            let mut access = params.access();
            $(let $arg: $ty = rquickjs::function::FromParam::from_param(&mut access)?;)*
            crate::js::host_fn::finish($handler(ctx.clone(), $($arg),*), &ctx)
        }
    };
    ($wrapper:ident = $handler:ident ($($arg:ident : $ty:ty),* $(,)?) -> try $ret:ty) => {
        fn $wrapper<'js>(params: rquickjs::function::Params<'_, 'js>) -> rquickjs::Result<rquickjs::Value<'js>> {
            let ctx = params.ctx().clone();
            let mut requirement = rquickjs::function::ParamRequirement::none();
            $(requirement = requirement.combine(<$ty as rquickjs::function::FromParam>::param_requirement());)*
            params.check_params(requirement)?;
            let mut access = params.access();
            $(let $arg: $ty = rquickjs::function::FromParam::from_param(&mut access)?;)*
            crate::js::host_fn::finish($handler($($arg),*)?, &ctx)
        }
    };
    ($wrapper:ident = $handler:ident ($($arg:ident : $ty:ty),* $(,)?) -> $ret:ty) => {
        fn $wrapper<'js>(params: rquickjs::function::Params<'_, 'js>) -> rquickjs::Result<rquickjs::Value<'js>> {
            let ctx = params.ctx().clone();
            let mut requirement = rquickjs::function::ParamRequirement::none();
            $(requirement = requirement.combine(<$ty as rquickjs::function::FromParam>::param_requirement());)*
            params.check_params(requirement)?;
            let mut access = params.access();
            $(let $arg: $ty = rquickjs::function::FromParam::from_param(&mut access)?;)*
            crate::js::host_fn::finish($handler($($arg),*), &ctx)
        }
    };
}

pub(crate) use host_fn;

macro_rules! register_host_fns {
    ($target:expr, $ctx:expr, [$(($name:expr, $arity:expr, $hook:path)),* $(,)?] $(,)?) => {
        $(
            $target.set(
                $name,
                crate::js::host_fn::function($ctx, $arity, $hook)?,
            )?;
        )*
    };
}

pub(crate) use register_host_fns;
