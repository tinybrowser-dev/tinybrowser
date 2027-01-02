use std::path::{Path, PathBuf};

use logging::Level;

struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let dir = std::env::temp_dir().join(format!(
            "tinybrowser-panic-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "the only way to observe the hook is to let it log a panic the test catches, so the harness probe does not abort the test process"
)]
#[test]
fn the_installed_hook_records_a_panic_in_the_log_file() {
    let dir = TempDir::new();
    let path = dir.path().join("log");
    let sink = logging::NativeSink::new(Some(path.clone())).expect("sink");
    logging::install(Level::Error, Box::new(sink), || {
        std::time::SystemTime::UNIX_EPOCH
    })
    .expect("install");
    rt::contain_panics_on_this_thread();
    let caught = std::panic::catch_unwind(|| panic!("hook probe {}", 7));
    assert!(caught.is_err());
    let contents = std::fs::read_to_string(&path).expect("read");
    assert!(
        contents.contains("1970-01-01T00:00:00.000Z ERROR panic "),
        "{contents}"
    );
    assert!(contents.contains("hook probe 7"), "{contents}");
    assert!(contents.contains("panic_hook.rs:"), "{contents}");
}
