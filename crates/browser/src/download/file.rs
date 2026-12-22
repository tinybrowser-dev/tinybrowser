#[cfg(not(target_family = "wasm"))]
mod native;
#[cfg(target_family = "wasm")]
mod unsupported;

#[cfg(not(target_family = "wasm"))]
pub(super) use native::{CAN_SAVE_FILES, DownloadFile, default_folder};
#[cfg(target_family = "wasm")]
pub(super) use unsupported::{CAN_SAVE_FILES, DownloadFile, default_folder};
