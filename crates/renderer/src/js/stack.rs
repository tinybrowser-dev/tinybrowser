#[cfg(not(target_family = "wasm"))]
pub(super) const MAX_RUNTIME_STACK: usize = 512 * 1024;
// https://tc39.es/ecma262/#sec-agents — on wasm32 each QuickJS frame also uses host engine stack that QuickJS cannot measure, so its own limit must trip first.
#[cfg(target_family = "wasm")]
pub(super) const MAX_RUNTIME_STACK: usize = 192 * 1024;
