// https://chromium.googlesource.com/chromium/src/+/main/docs/design/sandbox.md

#[cfg(any(target_os = "linux", target_os = "android"))]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(windows)]
pub(crate) use windows::ProcessJob;

use std::io;
use std::path::PathBuf;

pub(super) fn engage(font_dirs: &[PathBuf]) -> io::Result<()> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        linux::engage(font_dirs)
    }
    #[cfg(target_os = "macos")]
    {
        let _ = font_dirs;
        macos::engage()
    }
    #[cfg(target_os = "windows")]
    {
        let _ = font_dirs;
        windows::engage()
    }
    #[cfg(not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "windows"
    )))]
    {
        let _ = font_dirs;
        Ok(())
    }
}

#[cfg(test)]
const TEST_CHILD_ENV: &str = "TINYBROWSER_SANDBOX_TEST_CHILD";

#[cfg(test)]
fn in_test_child() -> bool {
    std::env::var_os(TEST_CHILD_ENV).is_some()
}

#[cfg(test)]
fn run_in_test_child<Guard>(
    module: &str,
    test: &str,
    contain: impl FnOnce(&std::process::Child) -> Guard,
) {
    let module = module.split_once("::").map_or(module, |(_, path)| path);
    let name = format!("{module}::{test}");
    // https://github.com/google/sanitizers/wiki/AddressSanitizerLeakSanitizer
    let sanitizer = std::env::var("ASAN_OPTIONS").map_or_else(
        |_| "detect_leaks=0".to_owned(),
        |options| format!("{options}:detect_leaks=0"),
    );
    let child = std::process::Command::new(std::env::current_exe().expect("test exe"))
        .args(["--exact", &name])
        .env(TEST_CHILD_ENV, "1")
        .env("ASAN_OPTIONS", sanitizer)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .expect("spawn sandbox child");
    let guard = contain(&child);
    let output = child.wait_with_output().expect("wait sandbox child");
    drop(guard);
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "sandbox child {name} failed: {}\n{stdout}\n{stderr}",
        output.status
    );
    assert!(
        stdout.contains("test result: ok. 1 passed;"),
        "sandbox child ran no test named {name}:\n{stdout}"
    );
}
