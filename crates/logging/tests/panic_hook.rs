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

const SHARED_WRITE_CHILD: &str = "TINYBROWSER_TEST_SHARED_WRITE_LOG";

fn install(path: &Path) {
    let sink = logging::NativeSink::new(Some(path.to_path_buf())).expect("sink");
    logging::install(Level::Error, Box::new(sink), || {
        std::time::SystemTime::UNIX_EPOCH
    })
    .expect("install");
}

#[test]
fn a_panic_that_holds_shared_data_ends_the_process() {
    if let Some(path) = std::env::var_os(SHARED_WRITE_CHILD) {
        install(Path::new(&path));
        rt::contain_panics_on_this_thread();
        let shared = rt::SyncMutex::new(0_u32);
        let mut value = shared.lock();
        *value = 1;
        panic!("half a write");
    }
    let dir = TempDir::new();
    let path = dir.path().join("log");
    let child = std::process::Command::new(std::env::current_exe().expect("this test binary"))
        .args(["--exact", "a_panic_that_holds_shared_data_ends_the_process"])
        .env(SHARED_WRITE_CHILD, &path)
        .output()
        .expect("the child runs");
    let contents = std::fs::read_to_string(&path).expect("read");
    assert!(contents.contains("half a write"), "{contents}");
    // https://doc.rust-lang.org/rustc/tests/index.html — a test that merely fails ends the harness with a summary, and an abort prints none.
    assert!(!child.status.success());
    let stdout = String::from_utf8_lossy(&child.stdout);
    assert!(!stdout.contains("test result"), "{stdout}");
}

#[expect(
    clippy::disallowed_methods,
    reason = "the only way to observe the hook is to let it log a panic the test catches, so the harness probe does not abort the test process"
)]
#[test]
fn the_installed_hook_records_a_panic_in_the_log_file() {
    let dir = TempDir::new();
    let path = dir.path().join("log");
    install(&path);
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
