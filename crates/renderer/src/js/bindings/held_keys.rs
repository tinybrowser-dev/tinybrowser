use rquickjs::{Ctx, Result};

use super::world;

// https://w3c.github.io/webdriver/#dfn-input-state-map — one keyboard for the whole traversable, whichever frame has the focus
fn key_down(ctx: Ctx<'_>, value: String, source: String) -> Result<()> {
    let world = world(&ctx)?;
    let shared = world.borrow().runtime.shared.clone();
    let pressed = &mut shared.lock().pressed_keys;
    if !pressed.iter().any(|(held, _)| *held == value) {
        pressed.push((value, source));
    }
    Ok(())
}

// https://w3c.github.io/webdriver/#dfn-dispatch-a-keyup-action
fn key_up(ctx: Ctx<'_>, value: String) -> Result<bool> {
    let world = world(&ctx)?;
    let shared = world.borrow().runtime.shared.clone();
    let pressed = &mut shared.lock().pressed_keys;
    let before = pressed.len();
    pressed.retain(|(held, _)| *held != value);
    Ok(pressed.len() != before)
}

fn pressed_keys(ctx: Ctx<'_>) -> Result<Vec<Vec<String>>> {
    let world = world(&ctx)?;
    let shared = world.borrow().runtime.shared.clone();
    let pressed = &shared.lock().pressed_keys;
    Ok(pressed
        .iter()
        .map(|(value, source)| vec![value.clone(), source.clone()])
        .collect())
}

fn forget_keys(ctx: Ctx<'_>) -> Result<()> {
    let world = world(&ctx)?;
    let shared = world.borrow().runtime.shared.clone();
    shared.lock().pressed_keys.clear();
    Ok(())
}

// https://w3c.github.io/webdriver/#dfn-normalized-key-value
fn held_modifiers(ctx: Ctx<'_>) -> Result<u32> {
    let world = world(&ctx)?;
    let shared = world.borrow().runtime.shared.clone();
    let pressed = &shared.lock().pressed_keys;
    Ok(pressed.iter().fold(0, |mask, (value, _)| {
        mask | match value.as_str() {
            "\u{e00a}" | "\u{e052}" => 1,
            "\u{e009}" | "\u{e051}" => 2,
            "\u{e03d}" | "\u{e053}" => 4,
            "\u{e008}" | "\u{e050}" => 8,
            _ => 0,
        }
    }))
}

crate::js::host_fn::host_fn!(wrap_key_down = key_down(ctx, value: String, source: String) -> try ());
crate::js::host_fn::host_fn!(wrap_key_up = key_up(ctx, value: String) -> try bool);
crate::js::host_fn::host_fn!(wrap_pressed_keys = pressed_keys(ctx, ) -> try Vec<Vec<String>>);
crate::js::host_fn::host_fn!(wrap_forget_keys = forget_keys(ctx, ) -> try ());
crate::js::host_fn::host_fn!(wrap_held_modifiers = held_modifiers(ctx, ) -> try u32);

pub(super) fn install(ctx: &Ctx<'_>) -> Result<()> {
    let globals = crate::js::bridge::object(ctx)?;
    crate::js::host_fn::register_host_fns!(
        globals,
        globals.ctx(),
        [
            ("__tbKeyDown", 2, wrap_key_down),
            ("__tbKeyUp", 1, wrap_key_up),
            ("__tbPressedKeys", 0, wrap_pressed_keys),
            ("__tbForgetKeys", 0, wrap_forget_keys),
            ("__tbHeldModifiers", 0, wrap_held_modifiers),
        ],
    );
    Ok(())
}
