use std::cell::Cell;

thread_local! {
    static CONTAINED: Cell<bool> = const { Cell::new(false) };
}

// https://doc.rust-lang.org/std/panic/fn.set_hook.html — the hook asks the panicking thread, before it unwinds, whether the panic ends one renderer or the whole browser.
pub fn contain_panics_on_this_thread() {
    CONTAINED.set(true);
}

#[must_use]
pub fn panics_are_contained() -> bool {
    CONTAINED.try_with(Cell::get).unwrap_or(false)
}
