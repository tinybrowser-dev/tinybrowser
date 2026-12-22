#![cfg(unix)]

use std::os::unix::fs::PermissionsExt as _;
use std::sync::Arc;

use super::*;
use ::extensions::{
    ExtensionId, ExtensionPackage, ExtensionSource, FileMap, PackagePath, UnpackedRootPath,
};

const ROOT: &str = "/tmp/tinybrowser-extension-fixture";
fn test_id() -> ExtensionId {
    ExtensionId::from_path(std::path::Path::new(ROOT))
}

fn insert(files: &mut FileMap, path: &str, bytes: &[u8]) {
    files
        .insert(
            PackagePath::parse(path).expect("package path"),
            bytes.to_vec(),
        )
        .expect("unique path");
}

fn files() -> FileMap {
    let mut files = FileMap::new();
    insert(
        &mut files,
        "manifest.json",
        br#"{"manifest_version": 3, "name": "Example", "version": "1.2.3",
            "permissions": ["storage", "scripting"],
            "host_permissions": ["https://a.test/*"],
            "web_accessible_resources": [{"resources": ["shared.js"], "matches": ["https://a.test/*"]}]}"#,
    );
    insert(
        &mut files,
        "page.html",
        b"<!doctype html><title>Example</title><script src=\"page.js\"></script>",
    );
    insert(
        &mut files,
        "page.js",
        b"document.body.dataset.loaded = 'yes';",
    );
    insert(&mut files, "shared.js", b"globalThis.shared = true;");
    files
}

fn unpacked() -> UnpackedRootPath {
    UnpackedRootPath::new(ROOT.into()).expect("root")
}

fn source() -> ExtensionSource {
    ExtensionSource::UnpackedFiles {
        root_path_for_id: unpacked(),
        files: files(),
    }
}

fn package() -> ExtensionPackage {
    ExtensionPackage::parse(source()).expect("package")
}

fn dnr(
    package: &ExtensionPackage,
    granted: &crate::extension::GrantedPermissions,
) -> std::sync::Arc<crate::extension::dnr::ExtensionDnr> {
    std::sync::Arc::new(
        crate::extension::dnr::ExtensionDnr::for_package(
            std::sync::Arc::new(package.clone()),
            granted.api(),
            granted.hosts(),
            0,
        )
        .expect("static rulesets"),
    )
}

struct TempDir(PathBuf);

impl TempDir {
    fn new(prefix: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "tinybrowser-{prefix}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).expect("temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn mode(path: &Path) -> u32 {
    fs::metadata(path).expect("metadata").permissions().mode() & 0o777
}

#[test]
fn saved_profile_files_and_directories_are_private() {
    let temp = TempDir::new("profile-private");
    let store = store(&temp);
    assert_eq!(mode(store.root()), 0o700, "profile directory mode");
    assert_eq!(
        mode(&store.root().join("profile.sqlite")),
        0o600,
        "sqlite database file mode"
    );
    assert_eq!(mode(&store.root().join("lock")), 0o600, "lock file mode");
}

fn extensions_root(temp: &TempDir) -> PathBuf {
    temp.path()
        .join("tinybrowser")
        .join("profiles")
        .join("default")
        .join("extensions")
}

fn store(temp: &TempDir) -> ProfileStore {
    ProfileStore::open_in(temp.path(), &Profile::default_named()).expect("profile store")
}

fn stored_extension(lifetime: InstallLifetime) -> StoredExtension {
    use ::extensions::{MatchPattern, Permission};

    use crate::extension::GrantedPermissions;

    let package = package();
    let granted = GrantedPermissions::new(
        [Permission::Scripting, Permission::Storage],
        [MatchPattern::parse("https://a.test/*").expect("pattern")],
    );
    StoredExtension {
        dnr: dnr(&package, &granted),
        package: Arc::new(package),
        granted,
        lifetime,
        source: ExtensionSourceKind::Unpacked,
    }
}

#[test]
fn one_profile_is_open_once_per_process() {
    let temp = TempDir::new("profile-once");
    let first = store(&temp);
    let error = ProfileStore::open_in(temp.path(), &Profile::default_named())
        .err()
        .expect("a second open is refused");
    assert_eq!(error.kind(), io::ErrorKind::WouldBlock);
    drop(first);
    store(&temp);
}

// https://pubs.opengroup.org/onlinepubs/9799919799/functions/fork.html — a child holds a copy of every descriptor until exec closes the close-on-exec ones.
#[test]
fn a_child_holding_the_lock_file_does_not_keep_a_closed_profile_locked() {
    let temp = TempDir::new("profile-child");
    let first = store(&temp);
    let lock_file = first
        .lock
        .file
        .as_ref()
        .expect("an acquired lock holds its file");
    let inherited = rustix::io::dup(lock_file).expect("dup without close-on-exec");
    let mut child = std::process::Command::new("sleep")
        .arg("30")
        .spawn()
        .expect("spawn a child that inherits the lock file");
    drop(inherited);
    drop(first);
    let reopened = ProfileStore::open_in(temp.path(), &Profile::default_named());
    child.kill().expect("kill the child");
    child.wait().expect("reap the child");
    reopened.expect("a closed profile reopens while a child still holds its lock file");
}

#[test]
fn a_persistent_extension_reloads_from_the_profile() {
    let temp = TempDir::new("profile-extensions");
    let store = store(&temp);
    let state = ExtensionState::default();
    let stored = stored_extension(InstallLifetime::Persistent);
    let id = stored.package.id();
    let granted = stored.granted.clone();
    state.insert(stored);
    store.save_extensions(&state).expect("save");
    assert!(!state.is_dirty(), "a completed save clears the dirty mark");

    let reloaded = ExtensionState::default();
    store.load_extensions(&reloaded).expect("load");
    let installed = reloaded.installed();
    assert_eq!(installed.len(), 1);
    assert_eq!(installed[0].package.id(), id);
    assert_eq!(installed[0].package.display_name(), "Example");
    assert_eq!(installed[0].package.manifest().version.as_str(), "1.2.3");
    assert_eq!(installed[0].lifetime, InstallLifetime::Persistent);
    assert_eq!(installed[0].source, ExtensionSourceKind::Unpacked);
    assert_eq!(installed[0].granted, granted);
    assert!(
        !reloaded.is_dirty(),
        "a reload does not rewrite the profile"
    );
}

#[test]
fn a_rule_change_rewrites_only_the_extension_state() {
    let temp = TempDir::new("profile-extensions-rules");
    let store = store(&temp);
    let state = ExtensionState::default();
    let stored = stored_extension(InstallLifetime::Persistent);
    let id = stored.package.id();
    state.insert(stored);
    store.save_extensions(&state).expect("save");
    let page = extensions_root(&temp)
        .join(id.to_string())
        .join("files")
        .join("page.html");
    fs::write(&page, b"sentinel").expect("sentinel");

    state.mark_dirty();
    store.save_extensions(&state).expect("save state");
    assert_eq!(
        fs::read(&page).expect("page"),
        b"sentinel",
        "a rule change leaves the installed package alone"
    );
    assert!(
        !state.packages_changed(),
        "a completed save clears the package mark"
    );

    let reloaded = ExtensionState::default();
    store.load_extensions(&reloaded).expect("load");
    assert_eq!(
        reloaded.installed().len(),
        1,
        "the rewritten state files still load"
    );
}

#[test]
fn a_session_install_is_not_written_to_the_profile() {
    let temp = TempDir::new("profile-extensions-session");
    let store = store(&temp);
    let state = ExtensionState::default();
    state.insert(stored_extension(InstallLifetime::Session));
    store.save_extensions(&state).expect("save");
    assert!(!extensions_root(&temp).exists(), "nothing is persisted");

    let reloaded = ExtensionState::default();
    store.load_extensions(&reloaded).expect("load");
    assert!(reloaded.installed().is_empty());
}

#[test]
fn uninstalling_removes_the_saved_tree() {
    let temp = TempDir::new("profile-extensions-uninstall");
    let store = store(&temp);
    let state = ExtensionState::default();
    let id = test_id();
    state.insert(stored_extension(InstallLifetime::Persistent));
    store.save_extensions(&state).expect("save");
    assert!(extensions_root(&temp).join(id.to_string()).is_dir());

    state.remove(id).expect("installed");
    store.save_extensions(&state).expect("save removal");
    assert!(!extensions_root(&temp).join(id.to_string()).exists());

    let reloaded = ExtensionState::default();
    store.load_extensions(&reloaded).expect("load");
    assert!(reloaded.installed().is_empty());
}

#[test]
fn a_corrupt_tree_is_moved_aside_and_ignored() {
    let temp = TempDir::new("profile-extensions-corrupt");
    let store = store(&temp);
    let id = test_id();
    let directory = extensions_root(&temp).join(id.to_string());
    fs::create_dir_all(&directory).expect("directory");
    fs::write(directory.join("meta"), "not a profile extension\n").expect("meta");

    let state = ExtensionState::default();
    store.load_extensions(&state).expect("load");
    assert!(state.installed().is_empty(), "a broken tree is not loaded");
    assert!(!directory.exists(), "a broken tree is renamed away");
    let mut names: Vec<_> = fs::read_dir(extensions_root(&temp))
        .expect("entries")
        .map(|entry| entry.expect("entry").file_name())
        .collect();
    names.sort();
    assert_eq!(names.len(), 1);
    assert!(
        names[0]
            .to_string_lossy()
            .starts_with(&format!("{id}.corrupt.")),
        "{}",
        names[0].to_string_lossy()
    );
}

#[test]
fn a_reopened_corrupt_sqlite_database_stays_private() {
    let temp = TempDir::new("profile-sqlite-corrupt-mode");
    let root = temp
        .path()
        .join("tinybrowser")
        .join("profiles")
        .join("default");
    fs::create_dir_all(&root).expect("root");
    fs::write(root.join("profile.sqlite"), b"not a sqlite file").expect("corrupt db");

    let reopened = store(&temp);
    assert_eq!(mode(&reopened.root().join("profile.sqlite")), 0o600);
}
