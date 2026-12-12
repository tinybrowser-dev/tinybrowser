use std::collections::HashSet;
use std::fs::{self, File};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use net::{Cookie, CookieDomain, SameSite, Site};

use super::Profile;
use super::store::ProfileStorage;
use crate::extension::{
    ExtensionSourceKind, ExtensionState, GrantedPermissions, InstallLifetime, PersistentExtension,
    StoredExtension,
};
use crate::private_fs;
use crate::storage::{CookieStore, StorageAreas};

const COOKIES_VERSION: &str = "tinybrowser-cookies-v1";
const LOCAL_STORAGE_VERSION: &str = "tinybrowser-localstorage-v1";
const INDEXED_DB_VERSION: &str = "tinybrowser-indexeddb-v1";
const EXTENSIONS_VERSION: &str = "tinybrowser-extensions-v2";
const EXTENSION_STORAGE_VERSION: &str = "tinybrowser-extension-storage-v1";
const EXTENSION_PREFS_VERSION: &str = "tinybrowser-extension-prefs-v1";
static COOKIE_TMP_SEQ: AtomicU64 = AtomicU64::new(0);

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

    fn load_indexed_db(&self, storage: &StorageAreas) -> io::Result<()> {
        ProfileStore::load_indexed_db(self, storage)
    }

    fn save_indexed_db(&self, storage: &StorageAreas) -> io::Result<()> {
        ProfileStore::save_indexed_db(self, storage)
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
    disk: Mutex<()>,
}

impl ProfileStore {
    pub(crate) fn open_in(data_home: &Path, profile: &Profile) -> io::Result<Self> {
        let root = data_home
            .join("tinybrowser")
            .join("profiles")
            .join(profile.name().as_str());
        private_fs::create_dir(&root)?;
        Ok(Self {
            lock: ProfileLock::acquire(&root)?,
            disk: Mutex::new(()),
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
        let path = self.cookies_path();
        let _disk = self.lock_disk();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        let records = std::str::from_utf8(&bytes)
            .ok()
            .and_then(|text| parse_cookies(text).ok());
        if let Some(records) = records {
            cookies.import(records);
            return Ok(());
        }
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        fs::rename(
            &path,
            path.with_file_name(format!("cookies.corrupt.{stamp}")),
        )?;
        Ok(())
    }

    pub(crate) fn save_cookies(&self, cookies: &CookieStore) -> io::Result<()> {
        let _disk = self.lock_disk();
        let encoded = encode_cookies(&cookies.export());
        let seq = COOKIE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        private_fs::write_atomically(self.root(), "cookies", seq, &encoded)
    }

    fn lock_disk(&self) -> std::sync::MutexGuard<'_, ()> {
        self.disk
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub(crate) fn load_local_storage(&self, storage: &StorageAreas) -> io::Result<()> {
        self.load_areas("localstorage", LOCAL_STORAGE_VERSION, storage)
    }

    pub(crate) fn load_indexed_db(&self, storage: &StorageAreas) -> io::Result<()> {
        self.load_areas("indexeddb", INDEXED_DB_VERSION, storage)
    }

    fn load_areas(&self, file: &str, version: &str, storage: &StorageAreas) -> io::Result<()> {
        let path = self.root().join(file);
        let _disk = self.lock_disk();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        let rows = std::str::from_utf8(&bytes)
            .ok()
            .and_then(|text| parse_areas(text, version).ok());
        if let Some(rows) = rows {
            storage.import(rows);
            return Ok(());
        }
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis();
        fs::rename(
            &path,
            path.with_file_name(format!("{file}.corrupt.{stamp}")),
        )?;
        Ok(())
    }

    pub(crate) fn save_local_storage(&self, storage: &StorageAreas) -> io::Result<()> {
        self.save_areas("localstorage", LOCAL_STORAGE_VERSION, storage)
    }

    pub(crate) fn save_indexed_db(&self, storage: &StorageAreas) -> io::Result<()> {
        self.save_areas("indexeddb", INDEXED_DB_VERSION, storage)
    }

    fn save_areas(&self, file: &str, version: &str, storage: &StorageAreas) -> io::Result<()> {
        let _disk = self.lock_disk();
        if !storage.is_dirty() {
            return Ok(());
        }
        let encoded = encode_areas(&storage.export(), version);
        let seq = COOKIE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        private_fs::write_atomically(self.root(), file, seq, &encoded)?;
        storage.mark_clean();
        Ok(())
    }

    fn cookies_path(&self) -> PathBuf {
        self.root().join("cookies")
    }

    pub(crate) fn load_extensions(&self, state: &ExtensionState) -> io::Result<()> {
        let root = self.root().join("extensions");
        let _disk = self.lock_disk();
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
        let _disk = self.lock_disk();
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
        let seq = COOKIE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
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
        let path = self.root().join("extension_storage");
        let _disk = self.lock_disk();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        let stored: StoredExtensionStorage =
            match serde_json::from_slice::<StoredExtensionStorage>(&bytes) {
                Ok(stored) if stored.version == EXTENSION_STORAGE_VERSION => stored,
                Ok(_) | Err(_) => {
                    let stamp = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis();
                    fs::rename(
                        &path,
                        path.with_file_name(format!("extension_storage.corrupt.{stamp}")),
                    )?;
                    return Ok(());
                }
            };
        storage.persisted = stored.data.persisted;
        Ok(())
    }

    pub(crate) fn save_extension_storage(
        &self,
        storage: &crate::extension::StorageData,
    ) -> io::Result<()> {
        let _disk = self.lock_disk();
        let stored = StoredExtensionStorage {
            version: EXTENSION_STORAGE_VERSION.to_owned(),
            data: storage.clone(),
        };
        let encoded = serde_json::to_string(&stored).map_err(io::Error::other)?;
        let seq = COOKIE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        private_fs::write_atomically(self.root(), "extension_storage", seq, &encoded)
    }

    // https://source.chromium.org/chromium/chromium/src/+/main:extensions/browser/event_router.cc — kRegisteredServiceWorkerEvents outlives the worker, so a profile load knows which events may start it
    pub(crate) fn load_extension_prefs(
        &self,
        prefs: &mut crate::extension::ExtensionPrefs,
    ) -> io::Result<()> {
        let path = self.root().join("extension_prefs");
        let _disk = self.lock_disk();
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        let stored: StoredExtensionPrefs =
            match serde_json::from_slice::<StoredExtensionPrefs>(&bytes) {
                Ok(stored) if stored.version == EXTENSION_PREFS_VERSION => stored,
                Ok(_) | Err(_) => {
                    let stamp = SystemTime::now()
                        .duration_since(UNIX_EPOCH)
                        .unwrap_or_default()
                        .as_millis();
                    fs::rename(
                        &path,
                        path.with_file_name(format!("extension_prefs.corrupt.{stamp}")),
                    )?;
                    return Ok(());
                }
            };
        *prefs = stored.prefs;
        Ok(())
    }

    pub(crate) fn save_extension_prefs(
        &self,
        prefs: &crate::extension::ExtensionPrefs,
    ) -> io::Result<()> {
        let _disk = self.lock_disk();
        let stored = StoredExtensionPrefs {
            version: EXTENSION_PREFS_VERSION.to_owned(),
            prefs: prefs.clone(),
        };
        let encoded = serde_json::to_string(&stored).map_err(io::Error::other)?;
        let seq = COOKIE_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        private_fs::write_atomically(self.root(), "extension_prefs", seq, &encoded)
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
        crate::extension::StaticRulesetLoad::EnabledOnly,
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
    write_private(
        &temporary.join("meta"),
        encode_extension_meta(extension).as_bytes(),
    )?;
    let dnr = serde_json::to_vec(&extension.dnr.persisted())
        .expect("the declarative net request state serializes");
    write_private(&temporary.join("dnr"), &dnr)?;
    let files = temporary.join("files");
    for (path, bytes) in extension.package.files().iter() {
        let target = files.join(path.as_str());
        if let Some(parent) = target.parent() {
            private_fs::create_dir(parent)?;
        }
        write_private(&target, bytes)?;
    }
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
    let dnr = serde_json::to_string(&extension.dnr.persisted())
        .expect("the declarative net request state serializes");
    private_fs::write_atomically(&directory, "dnr", seq, &dnr)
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

fn encode_cookies(records: &[Cookie]) -> String {
    let mut out = String::from(COOKIES_VERSION);
    out.push('\n');
    for record in records {
        push_escaped(&mut out, &record.name);
        out.push('\t');
        push_escaped(&mut out, &record.value);
        out.push('\t');
        out.push_str(&optional_millis(record.expiry));
        out.push('\t');
        push_escaped(&mut out, record.domain.host());
        out.push('\t');
        push_escaped(&mut out, &record.path);
        out.push('\t');
        out.push_str(&unix_millis(record.created).to_string());
        out.push('\t');
        out.push_str(&unix_millis(record.last_access).to_string());
        out.push('\t');
        out.push(if record.domain.is_host_only() {
            '1'
        } else {
            '0'
        });
        out.push('\t');
        out.push(if record.secure { '1' } else { '0' });
        out.push('\t');
        out.push(if record.http_only { '1' } else { '0' });
        out.push('\t');
        out.push_str(same_site_token(record.same_site));
        out.push('\t');
        if let Some(key) = &record.partition_key {
            push_escaped(&mut out, &key.to_string());
        }
        out.push('\n');
    }
    out
}

fn parse_cookies(text: &str) -> io::Result<Vec<Cookie>> {
    let mut lines = text.lines();
    let Some(version) = lines.next() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "empty cookie file",
        ));
    };
    if version != COOKIES_VERSION {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported cookie file",
        ));
    }
    let mut records = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        records.push(parse_cookie_line(line)?);
    }
    Ok(records)
}

fn parse_cookie_line(line: &str) -> io::Result<Cookie> {
    let mut parts = line.split('\t');
    let name = unescape(next_field(&mut parts, "name")?);
    let value = unescape(next_field(&mut parts, "value")?);
    let expiry = parse_optional_millis(next_field(&mut parts, "expiry")?)?;
    let domain = unescape(next_field(&mut parts, "domain")?);
    let path = unescape(next_field(&mut parts, "path")?);
    let created = millis_to_time(parse_i64(next_field(&mut parts, "created")?)?);
    let last_access = millis_to_time(parse_i64(next_field(&mut parts, "last_access")?)?);
    let host_only = parse_flag(next_field(&mut parts, "host_only")?)?;
    let secure = parse_flag(next_field(&mut parts, "secure")?)?;
    let http_only = parse_flag(next_field(&mut parts, "http_only")?)?;
    let same_site = parse_same_site(next_field(&mut parts, "same_site")?)?;
    let partition_key = parts
        .next()
        .map(unescape)
        .filter(|key| !key.is_empty())
        .map(|key| {
            Site::parse(&key)
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "cookie partition key"))
        })
        .transpose()?;
    let domain = if host_only {
        CookieDomain::HostOnly(domain)
    } else {
        CookieDomain::Domain(domain)
    };
    Ok(Cookie {
        name,
        value,
        expiry,
        domain,
        path,
        created,
        last_access,
        secure,
        http_only,
        same_site,
        partition_key,
    })
}

fn next_field<'a>(parts: &mut std::str::Split<'a, char>, name: &str) -> io::Result<&'a str> {
    parts.next().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("missing cookie field {name}"),
        )
    })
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

fn unix_millis(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => i64::try_from(duration.as_millis()).unwrap_or(i64::MAX),
        Err(error) => -i64::try_from(error.duration().as_millis()).unwrap_or(i64::MAX),
    }
}

fn millis_to_time(millis: i64) -> SystemTime {
    let duration = Duration::from_millis(millis.unsigned_abs());
    if millis >= 0 {
        UNIX_EPOCH + duration
    } else {
        UNIX_EPOCH.checked_sub(duration).unwrap_or(UNIX_EPOCH)
    }
}

fn optional_millis(time: Option<SystemTime>) -> String {
    time.map_or_default(|expiry| unix_millis(expiry).to_string())
}

fn parse_optional_millis(raw: &str) -> io::Result<Option<SystemTime>> {
    if raw.is_empty() {
        return Ok(None);
    }
    Ok(Some(millis_to_time(parse_i64(raw)?)))
}

fn parse_i64(raw: &str) -> io::Result<i64> {
    raw.parse()
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "cookie timestamp"))
}

fn parse_flag(raw: &str) -> io::Result<bool> {
    match raw {
        "0" => Ok(false),
        "1" => Ok(true),
        _ => Err(io::Error::new(io::ErrorKind::InvalidData, "cookie flag")),
    }
}

fn same_site_token(value: SameSite) -> &'static str {
    match value {
        SameSite::Strict => "Strict",
        SameSite::Lax => "Lax",
        SameSite::None => "None",
        SameSite::Default => "Default",
    }
}

fn parse_same_site(raw: &str) -> io::Result<SameSite> {
    match raw {
        "Strict" => Ok(SameSite::Strict),
        "Lax" => Ok(SameSite::Lax),
        "None" => Ok(SameSite::None),
        "Default" => Ok(SameSite::Default),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "cookie same-site",
        )),
    }
}

fn encode_areas(rows: &[(String, String, String)], version: &str) -> String {
    let mut out = String::from(version);
    out.push('\n');
    for (origin, key, value) in rows {
        push_escaped(&mut out, origin);
        out.push('\t');
        push_escaped(&mut out, key);
        out.push('\t');
        push_escaped(&mut out, value);
        out.push('\n');
    }
    out
}

fn parse_areas(text: &str, version: &str) -> io::Result<Vec<(String, String, String)>> {
    let mut lines = text.lines();
    let Some(found) = lines.next() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "empty storage area file",
        ));
    };
    if found != version {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unsupported storage area file",
        ));
    }
    let mut rows = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split('\t');
        let mut field = |name: &str| {
            parts.next().map(unescape).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("missing storage area field {name}"),
                )
            })
        };
        let origin = field("origin")?;
        let key = field("key")?;
        let value = field("value")?;
        rows.push((origin, key, value));
    }
    Ok(rows)
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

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
        let root = temp.path().join("profile");
        private_fs::write_atomically(&root, "cookies", 0, "body").expect("cookies");
        assert_eq!(mode(&root), 0o700, "profile directory mode");
        assert_eq!(mode(&root.join("cookies")), 0o600, "saved file mode");
        let lock = private_fs::file_options()
            .create(true)
            .open(root.join("lock"))
            .expect("lock");
        drop(lock);
        assert_eq!(mode(&root.join("lock")), 0o600, "lock file mode");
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
        use std::sync::Arc;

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
}
