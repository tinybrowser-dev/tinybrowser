mod sqlite;

use std::collections::HashSet;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use super::Profile;
use super::store::ProfileStorage;
use crate::extension::{
    ExtensionSourceKind, ExtensionState, GrantedPermissions, InstallLifetime, PersistentExtension,
    StoredExtension,
};
use crate::private_fs;
use crate::storage::{CookieStore, StorageAreas};

const EXTENSIONS_VERSION: &str = "tinybrowser-extensions-v2";
const EXTENSION_STORAGE_VERSION: &str = "tinybrowser-extension-storage-v1";
const EXTENSION_PREFS_VERSION: &str = "tinybrowser-extension-prefs-v1";
static EXTENSION_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

// https://pubs.opengroup.org/onlinepubs/9799919799/functions/fcntl.html — record locks never conflict within one process, so this registry refuses a second open of a profile.
static OPEN_PROFILES: LazyLock<Mutex<HashSet<PathBuf>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

fn open_profiles() -> MutexGuard<'static, HashSet<PathBuf>> {
    OPEN_PROFILES.lock().unwrap_or_else(PoisonError::into_inner)
}

struct ProfileLock {
    root: PathBuf,
    file: Option<File>,
}

impl ProfileLock {
    fn acquire(root: &Path) -> io::Result<Self> {
        let root = fs::canonicalize(root)?;
        if !open_profiles().insert(root.clone()) {
            return Err(io::Error::from(io::ErrorKind::WouldBlock));
        }
        let mut claim = Self { root, file: None };
        let file = private_fs::file_options()
            .create(true)
            .open(claim.root.join("lock"))?;
        lock_exclusive(&file)?;
        claim.file = Some(file);
        Ok(claim)
    }

    #[cfg(all(test, unix))]
    fn file(&self) -> &File {
        self.file.as_ref().expect("an acquired lock holds its file")
    }
}

impl Drop for ProfileLock {
    // https://pubs.opengroup.org/onlinepubs/9799919799/functions/close.html — closing any descriptor of the file drops this process's record locks on it, so the file closes before another open in this process may begin.
    fn drop(&mut self) {
        drop(self.file.take());
        open_profiles().remove(&self.root);
    }
}

// https://pubs.opengroup.org/onlinepubs/9799919799/functions/fcntl.html — a record lock belongs to the process, so a renderer forked before its exec never keeps the profile locked.
#[cfg(unix)]
fn lock_exclusive(file: &File) -> io::Result<()> {
    match rustix::fs::fcntl_lock(file, rustix::fs::FlockOperation::NonBlockingLockExclusive) {
        Ok(()) => Ok(()),
        Err(rustix::io::Errno::AGAIN | rustix::io::Errno::ACCESS) => {
            Err(io::Error::from(io::ErrorKind::WouldBlock))
        }
        Err(error) => Err(error.into()),
    }
}

// https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-lockfileex — the lock belongs to the handle, and std opens handles that children do not inherit.
#[cfg(not(unix))]
fn lock_exclusive(file: &File) -> io::Result<()> {
    file.try_lock().map_err(io::Error::from)
}

impl ProfileStorage for ProfileStore {
    fn load_cookies(&self, cookies: &CookieStore) -> io::Result<()> {
        ProfileStore::load_cookies(self, cookies)
    }

    fn save_cookies(&self, cookies: &CookieStore) -> io::Result<()> {
        ProfileStore::save_cookies(self, cookies)
    }

    fn load_local_storage(&self, storage: &StorageAreas) -> io::Result<()> {
        ProfileStore::load_local_storage(self, storage)
    }

    fn save_local_storage(&self, storage: &StorageAreas) -> io::Result<()> {
        ProfileStore::save_local_storage(self, storage)
    }

    fn put_local_storage(&self, origin: &str, key: &str, value: &str) -> io::Result<()> {
        self.db.put_local_storage(origin, key, value)
    }

    fn remove_local_storage(&self, origin: &str, key: &str) -> io::Result<()> {
        self.db.remove_local_storage(origin, key)
    }

    fn clear_local_storage_origin(&self, origin: &str) -> io::Result<()> {
        self.db.clear_local_storage_origin(origin)
    }

    fn clear_local_storage_all(&self) -> io::Result<()> {
        self.db.clear_local_storage_all()
    }

    fn replace_local_storage(&self, rows: &[(String, String, String)]) -> io::Result<()> {
        self.db.replace_local_storage(rows)
    }

    fn load_indexed_db(&self, storage: &StorageAreas) -> io::Result<()> {
        ProfileStore::load_indexed_db(self, storage)
    }

    fn save_indexed_db(&self, storage: &StorageAreas) -> io::Result<()> {
        ProfileStore::save_indexed_db(self, storage)
    }

    fn put_indexed_db(&self, origin: &str, key: &str, value: &str) -> io::Result<()> {
        self.db.put_indexed_db(origin, key, value)
    }

    fn remove_indexed_db(&self, origin: &str, key: &str) -> io::Result<()> {
        self.db.remove_indexed_db(origin, key)
    }

    fn clear_indexed_db_origin(&self, origin: &str) -> io::Result<()> {
        self.db.clear_indexed_db_origin(origin)
    }

    fn clear_indexed_db_all(&self) -> io::Result<()> {
        self.db.clear_indexed_db_all()
    }

    fn replace_indexed_db(&self, rows: &[(String, String, String)]) -> io::Result<()> {
        self.db.replace_indexed_db(rows)
    }

    fn load_extensions(&self, extensions: &ExtensionState) -> io::Result<()> {
        ProfileStore::load_extensions(self, extensions)
    }

    fn save_extensions(&self, extensions: &ExtensionState) -> io::Result<()> {
        ProfileStore::save_extensions(self, extensions)
    }

    fn load_extension_storage(
        &self,
        storage: &mut crate::extension::StorageData,
    ) -> io::Result<()> {
        ProfileStore::load_extension_storage(self, storage)
    }

    fn save_extension_storage(&self, storage: &crate::extension::StorageData) -> io::Result<()> {
        ProfileStore::save_extension_storage(self, storage)
    }

    fn load_extension_prefs(&self, prefs: &mut crate::extension::ExtensionPrefs) -> io::Result<()> {
        ProfileStore::load_extension_prefs(self, prefs)
    }

    fn save_extension_prefs(&self, prefs: &crate::extension::ExtensionPrefs) -> io::Result<()> {
        ProfileStore::save_extension_prefs(self, prefs)
    }
}

pub(crate) struct ProfileStore {
    lock: ProfileLock,
    db: sqlite::SqliteProfileDb,
    cookies_write: Mutex<()>,
    extensions_lock: Mutex<()>,
}

impl ProfileStore {
    pub(crate) fn open_in(data_home: &Path, profile: &Profile) -> io::Result<Self> {
        let root = data_home
            .join("tinybrowser")
            .join("profiles")
            .join(profile.name().as_str());
        private_fs::create_dir(&root)?;
        let lock = ProfileLock::acquire(&root)?;
        let db = sqlite::SqliteProfileDb::open(&lock.root)?;
        Ok(Self {
            lock,
            db,
            cookies_write: Mutex::new(()),
            extensions_lock: Mutex::new(()),
        })
    }

    fn root(&self) -> &Path {
        &self.lock.root
    }

    #[cfg(all(test, unix))]
    fn lock_file(&self) -> &File {
        self.lock.file()
    }

    pub(crate) fn load_cookies(&self, cookies: &CookieStore) -> io::Result<()> {
        let records = self.db.load_cookies()?;
        cookies.import_loaded(records);
        Ok(())
    }

    pub(crate) fn save_cookies(&self, cookies: &CookieStore) -> io::Result<()> {
        let _write = self
            .cookies_write
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let Some((records, revision)) = cookies.export_dirty() else {
            return Ok(());
        };
        self.db.replace_cookies(&records)?;
        cookies.mark_clean_at(revision);
        Ok(())
    }

    fn lock_extensions(&self) -> MutexGuard<'_, ()> {
        self.extensions_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn load_local_storage(&self, storage: &StorageAreas) -> io::Result<()> {
        let rows = self.db.load_local_storage()?;
        storage.import_loaded(rows);
        Ok(())
    }

    pub(crate) fn load_indexed_db(&self, storage: &StorageAreas) -> io::Result<()> {
        let rows = self.db.load_indexed_db()?;
        storage.import_loaded(rows);
        Ok(())
    }

    pub(crate) fn save_local_storage(&self, storage: &StorageAreas) -> io::Result<()> {
        if !storage.is_dirty() {
            return Ok(());
        }
        self.db.replace_local_storage(&storage.export())?;
        storage.mark_clean();
        Ok(())
    }

    pub(crate) fn save_indexed_db(&self, storage: &StorageAreas) -> io::Result<()> {
        if !storage.is_dirty() {
            return Ok(());
        }
        self.db.replace_indexed_db(&storage.export())?;
        storage.mark_clean();
        Ok(())
    }

    pub(crate) fn load_extensions(&self, state: &ExtensionState) -> io::Result<()> {
        let root = self.root().join("extensions");
        let _extensions = self.lock_extensions();
        let entries = match fs::read_dir(&root) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        for entry in entries {
            let entry = entry?;
            let Some(name) = entry.file_name().to_str().map(ToOwned::to_owned) else {
                continue;
            };
            let path = entry.path();
            if name.starts_with('.') || !path.is_dir() {
                continue;
            }
            if ::extensions::ExtensionId::parse(&name).is_err() {
                continue;
            }
            let stored = match load_extension(&path) {
                Ok(stored) => stored,
                Err(error) => {
                    logging::warn!(
                        target: "browser::profile",
                        "ignoring unreadable extension tree {}: {error}",
                        path.display()
                    );
                    let stamp = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis();
                    fs::rename(
                        &path,
                        path.with_file_name(format!("{name}.corrupt.{stamp}")),
                    )?;
                    continue;
                }
            };
            state.insert_loaded(stored);
        }
        Ok(())
    }

    pub(crate) fn save_extensions(&self, state: &ExtensionState) -> io::Result<()> {
        if !state.is_dirty() {
            return Ok(());
        }
        let root = self.root().join("extensions");
        let _extensions = self.lock_extensions();
        let persistent = state.persistent();
        let live: std::collections::HashSet<_> =
            persistent.iter().map(|extension| extension.id).collect();
        if let Ok(entries) = fs::read_dir(&root) {
            for entry in entries {
                let entry = entry?;
                let Some(name) = entry.file_name().to_str().map(ToOwned::to_owned) else {
                    continue;
                };
                let Ok(id) = ::extensions::ExtensionId::parse(&name) else {
                    continue;
                };
                if !live.contains(&id) {
                    fs::remove_dir_all(entry.path())?;
                }
            }
        }
        let seq = EXTENSION_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let packages = state.packages_changed();
        for extension in &persistent {
            if packages {
                write_extension(&root, extension, seq)?;
            } else {
                write_extension_state(&root, extension, seq)?;
            }
        }
        state.mark_clean();
        Ok(())
    }

    // https://developer.chrome.com/docs/extensions/reference/api/storage — the profile keeps the persisted areas next to the installed packages.
    pub(crate) fn load_extension_storage(
        &self,
        storage: &mut crate::extension::StorageData,
    ) -> io::Result<()> {
        let Some(payload) = self.db.load_extension_storage()? else {
            return Ok(());
        };
        match serde_json::from_str::<StoredExtensionStorage>(&payload) {
            Ok(stored) if stored.version == EXTENSION_STORAGE_VERSION => {
                storage.persisted = stored.data.persisted;
            }
            Ok(_) | Err(_) => {
                logging::warn!(
                    target: "browser::profile",
                    "ignoring unreadable extension storage payload in profile database"
                );
            }
        }
        Ok(())
    }

    pub(crate) fn save_extension_storage(
        &self,
        storage: &crate::extension::StorageData,
    ) -> io::Result<()> {
        let stored = StoredExtensionStorage {
            version: EXTENSION_STORAGE_VERSION.to_owned(),
            data: storage.clone(),
        };
        let encoded = serde_json::to_string(&stored).map_err(io::Error::other)?;
        self.db.save_extension_storage(&encoded)
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/event_router.cc — kRegisteredServiceWorkerEvents outlives the worker, so a profile load knows which events may start it
    pub(crate) fn load_extension_prefs(
        &self,
        prefs: &mut crate::extension::ExtensionPrefs,
    ) -> io::Result<()> {
        let Some(payload) = self.db.load_extension_prefs()? else {
            return Ok(());
        };
        match serde_json::from_str::<StoredExtensionPrefs>(&payload) {
            Ok(stored) if stored.version == EXTENSION_PREFS_VERSION => {
                *prefs = stored.prefs;
            }
            Ok(_) | Err(_) => {
                logging::warn!(
                    target: "browser::profile",
                    "ignoring unreadable extension prefs payload in profile database"
                );
            }
        }
        Ok(())
    }

    pub(crate) fn save_extension_prefs(
        &self,
        prefs: &crate::extension::ExtensionPrefs,
    ) -> io::Result<()> {
        let stored = StoredExtensionPrefs {
            version: EXTENSION_PREFS_VERSION.to_owned(),
            prefs: prefs.clone(),
        };
        let encoded = serde_json::to_string(&stored).map_err(io::Error::other)?;
        self.db.save_extension_prefs(&encoded)
    }
}

#[derive(serde::Serialize, serde::Deserialize)]
struct StoredExtensionPrefs {
    version: String,
    prefs: crate::extension::ExtensionPrefs,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct StoredExtensionStorage {
    version: String,
    data: crate::extension::StorageData,
}

// https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/extension_prefs.cc — an installed package is a private profile file tree; the browser reads it back instead of the original install source
fn load_extension(directory: &std::path::Path) -> io::Result<StoredExtension> {
    let metadata = parse_extension_meta(&fs::read_to_string(directory.join("meta"))?)?;
    let files = read_extension_files(&directory.join("files"))?;
    let package = std::sync::Arc::new(
        ::extensions::ExtensionPackage::from_installed_files(metadata.id, files)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?,
    );
    let dnr = crate::extension::ExtensionDnr::for_package(
        std::sync::Arc::clone(&package),
        metadata.granted.api(),
        metadata.granted.hosts(),
        0,
    )
    .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    match fs::read(directory.join("dnr")) {
        Ok(bytes) => {
            let persisted = serde_json::from_slice(&bytes)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            dnr.restore(&persisted);
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    Ok(StoredExtension {
        dnr: std::sync::Arc::new(dnr),
        package,
        granted: metadata.granted,
        lifetime: InstallLifetime::Persistent,
        source: metadata.source,
    })
}

struct ExtensionMeta {
    id: ::extensions::ExtensionId,
    granted: GrantedPermissions,
    source: ExtensionSourceKind,
}

fn parse_extension_meta(text: &str) -> io::Result<ExtensionMeta> {
    let invalid = |reason: &str| io::Error::new(io::ErrorKind::InvalidData, reason.to_owned());
    let mut lines = text.lines();
    if lines.next() != Some(EXTENSIONS_VERSION) {
        return Err(invalid("unsupported extension metadata"));
    }
    let source = lines
        .next()
        .and_then(ExtensionSourceKind::parse)
        .ok_or_else(|| invalid("extension source"))?;
    let id = lines
        .next()
        .and_then(|line| ::extensions::ExtensionId::parse(line).ok())
        .ok_or_else(|| invalid("extension id"))?;
    let mut api = Vec::new();
    for name in lines.next().unwrap_or_default().split(',') {
        if name.is_empty() {
            continue;
        }
        api.push(
            ::extensions::Permission::from_name(name)
                .ok_or_else(|| invalid("extension api permission"))?,
        );
    }
    let mut hosts = Vec::new();
    for host in lines.next().unwrap_or_default().split('\t') {
        if host.is_empty() {
            continue;
        }
        hosts.push(
            ::extensions::MatchPattern::parse(&unescape(host))
                .map_err(|_| invalid("extension host permission"))?,
        );
    }
    if lines.next().is_some() {
        return Err(invalid("extension metadata has extra lines"));
    }
    Ok(ExtensionMeta {
        id,
        granted: GrantedPermissions::new(api, hosts),
        source,
    })
}

fn encode_extension_meta(extension: &PersistentExtension) -> String {
    let mut out = String::from(EXTENSIONS_VERSION);
    out.push('\n');
    out.push_str(extension.source.as_str());
    out.push('\n');
    out.push_str(&extension.id.to_string());
    out.push('\n');
    let api: Vec<&str> = extension
        .granted
        .api()
        .map(::extensions::Permission::name)
        .collect();
    out.push_str(&api.join(","));
    out.push('\n');
    for (index, host) in extension.granted.hosts().iter().enumerate() {
        if index > 0 {
            out.push('\t');
        }
        push_escaped(&mut out, host.as_str());
    }
    out.push('\n');
    out
}

fn write_dnr(
    directory: &std::path::Path,
    extension: &PersistentExtension,
    seq: u64,
) -> io::Result<()> {
    let encoded = serde_json::to_string(&extension.dnr.persisted()).map_err(io::Error::other)?;
    private_fs::write_atomically(directory, "dnr", seq, &encoded)
}

fn write_extension(
    root: &std::path::Path,
    extension: &PersistentExtension,
    seq: u64,
) -> io::Result<()> {
    let directory = root.join(extension.id.to_string());
    let temporary = root.join(format!(
        ".{}.{}.{seq}.tmp",
        extension.id,
        std::process::id()
    ));
    let _removed = fs::remove_dir_all(&temporary);
    private_fs::create_dir(&temporary)?;
    let files = temporary.join("files");
    for (path, bytes) in extension.package.files().iter() {
        let target = files.join(path.as_str());
        if let Some(parent) = target.parent() {
            private_fs::create_dir(parent)?;
        }
        write_package_file(&target, bytes)?;
    }
    write_dnr(&temporary, extension, seq)?;
    write_private(
        &temporary.join("meta"),
        encode_extension_meta(extension).as_bytes(),
    )?;
    match fs::remove_dir_all(&directory) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    fs::rename(&temporary, &directory)
}

fn write_private(path: &std::path::Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write as _;
    let mut file = private_fs::file_options()
        .create(true)
        .truncate(true)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

// https://pubs.opengroup.org/onlinepubs/9799919799/functions/fsync.html — package files defer to the synced meta commit in write_extension
fn write_package_file(path: &std::path::Path, bytes: &[u8]) -> io::Result<()> {
    use std::io::Write as _;
    let mut file = private_fs::file_options()
        .create(true)
        .truncate(true)
        .open(path)?;
    file.write_all(bytes)
}

fn write_extension_state(
    root: &std::path::Path,
    extension: &PersistentExtension,
    seq: u64,
) -> io::Result<()> {
    let directory = root.join(extension.id.to_string());
    if !directory.is_dir() {
        return write_extension(root, extension, seq);
    }
    let meta = encode_extension_meta(extension);
    private_fs::write_atomically(&directory, "meta", seq, &meta)?;
    write_dnr(&directory, extension, seq)
}

fn read_extension_files(root: &std::path::Path) -> io::Result<::extensions::FileMap> {
    let mut files = ::extensions::FileMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(directory) = pending.pop() {
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error),
        };
        for entry in entries {
            let path = entry?.path();
            let metadata = fs::symlink_metadata(&path)?;
            if metadata.is_dir() {
                pending.push(path);
                continue;
            }
            if !metadata.is_file() {
                continue;
            }
            let relative = path
                .strip_prefix(root)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "extension path"))?;
            let relative = relative
                .to_str()
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "extension file name"))?;
            let relative = relative.replace(std::path::MAIN_SEPARATOR, "/");
            let package_path = ::extensions::PackagePath::parse(&relative)
                .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
            let bytes = fs::read(&path)?;
            files.insert(package_path, bytes).map_err(|duplicate| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("duplicate extension path {duplicate}"),
                )
            })?;
        }
    }
    Ok(files)
}

fn push_escaped(out: &mut String, value: &str) {
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            other => out.push(other),
        }
    }
}

fn unescape(value: &str) -> String {
    let mut out = String::new();
    let mut chars = value.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('t') => out.push('\t'),
            Some('n') => out.push('\n'),
            Some('r') => out.push('\r'),
            Some('\\') | None => out.push('\\'),
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
        }
    }
    out
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;
    use std::sync::Arc;

    use super::*;
    use crate::extension::test_support;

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

        let package = test_support::package();
        let granted = GrantedPermissions::new(
            [Permission::Scripting, Permission::Storage],
            [MatchPattern::parse("https://a.test/*").expect("pattern")],
        );
        StoredExtension {
            dnr: test_support::dnr(&package, &granted),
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
        let inherited = rustix::io::dup(first.lock_file()).expect("dup without close-on-exec");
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
        let id = test_support::test_id();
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
        let id = test_support::test_id();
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
}

#[cfg(test)]
mod sqlite_tests {
    use std::sync::Arc;

    use webstorage::StorageKey;

    use super::*;
    use crate::profile::store::{indexed_db_persistence, local_storage_persistence};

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

    fn store(temp: &TempDir) -> ProfileStore {
        ProfileStore::open_in(temp.path(), &Profile::default_named()).expect("profile store")
    }

    #[test]
    fn clean_cookie_store_skips_disk_write_until_mutated() {
        let temp = TempDir::new("profile-cookies-dirty");
        let store = store(&temp);
        let cookies = CookieStore::new(rt::Clock::default());

        store.save_cookies(&cookies).expect("clean save");
        assert_eq!(store.db.query_count("cookies"), 0);

        let page = url::Url::parse("https://example.com/").expect("url");
        assert!(cookies.add_cookie("persist=1; Max-Age=60", &page));
        store.save_cookies(&cookies).expect("dirty save");
        assert_eq!(store.db.query_count("cookies"), 1);

        let reloaded = CookieStore::new(rt::Clock::default());
        store.load_cookies(&reloaded).expect("load");
        store.db.replace_cookies(&[]).expect("clear table");
        store
            .save_cookies(&reloaded)
            .expect("clean save after load");
        assert_eq!(store.db.query_count("cookies"), 0);

        assert!(reloaded.add_cookie("second=2; Max-Age=60", &page));
        store
            .save_cookies(&reloaded)
            .expect("dirty save after edit");
        assert_eq!(store.db.query_count("cookies"), 2);
    }

    #[test]
    fn incremental_writes_survive_reopen_without_shutdown_flush() {
        let temp = TempDir::new("profile-durable");
        let origin = StorageKey::parse("https://app.test").expect("origin");
        let page = url::Url::parse("https://app.test/").expect("url");
        {
            let profile: Arc<dyn ProfileStorage> = Arc::new(store(&temp));
            let cookies = CookieStore::with_persistence(rt::Clock::default(), Arc::clone(&profile));
            let local_storage =
                StorageAreas::with_persistence(local_storage_persistence(Arc::clone(&profile)));
            let indexed_db = StorageAreas::with_persistence(indexed_db_persistence(profile));

            assert!(cookies.add_cookie("sid=abc; Max-Age=300", &page));
            assert!(local_storage.set(&origin, "theme", "dark").is_ok());
            assert!(local_storage.set(&origin, "dropme", "x").is_ok());
            assert!(local_storage.remove(&origin, "dropme").is_some());
            assert!(indexed_db.set(&origin, "m\0notes", r#"{"v":1}"#).is_ok());
            assert!(
                indexed_db
                    .set(&origin, "r\0notes\0items\0k1", r#"{"text":"hi"}"#)
                    .is_ok()
            );
        }

        let reopened = store(&temp);
        assert_eq!(reopened.db.query_count("cookies"), 1);
        assert_eq!(reopened.db.query_count("local_storage"), 1);
        assert_eq!(reopened.db.query_count("indexed_db_databases"), 1);
        assert_eq!(reopened.db.query_count("indexed_db_records"), 1);
        assert_eq!(reopened.db.query_count("indexed_db_entries"), 0);

        let cookies = CookieStore::new(rt::Clock::default());
        reopened.load_cookies(&cookies).expect("load cookies");
        assert_eq!(cookies.cookies_for(&page, None), "sid=abc");

        let local_storage = StorageAreas::default();
        reopened
            .load_local_storage(&local_storage)
            .expect("load localStorage");
        assert_eq!(local_storage.get(&origin, "theme").as_deref(), Some("dark"));
        assert_eq!(local_storage.get(&origin, "dropme"), None);

        let indexed_db = StorageAreas::default();
        reopened
            .load_indexed_db(&indexed_db)
            .expect("load indexedDB");
        assert_eq!(
            indexed_db.get(&origin, "m\0notes").as_deref(),
            Some(r#"{"v":1}"#)
        );
        assert_eq!(
            indexed_db.get(&origin, "r\0notes\0items\0k1").as_deref(),
            Some(r#"{"text":"hi"}"#)
        );
    }

    #[test]
    fn a_corrupt_sqlite_database_is_quarantined_and_reopened() {
        let temp = TempDir::new("profile-sqlite-corrupt");
        let root = temp
            .path()
            .join("tinybrowser")
            .join("profiles")
            .join("default");
        fs::create_dir_all(&root).expect("root");
        fs::write(root.join("profile.sqlite"), b"not a sqlite file").expect("corrupt db");

        let reopened = store(&temp);
        assert_eq!(reopened.db.query_count("cookies"), 0);

        let quarantined: Vec<_> = fs::read_dir(&root)
            .expect("entries")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .filter(|name| name.starts_with("profile.sqlite.corrupt."))
            .collect();
        assert_eq!(quarantined.len(), 1);
    }
}
