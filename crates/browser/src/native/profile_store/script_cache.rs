use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::{self, Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use renderer::{SCRIPT_BYTECODE_ID, ScriptKey, ScriptKind};
use rt::SyncMutex;
use sha2::Digest as _;

use crate::native::private_fs;
use crate::script_cache::ScriptCache;

const MAX_BYTES: u64 = 64 * 1024 * 1024;
// https://source.chromium.org/chromium/chromium/src/+/main:net/disk_cache/simple/simple_index.cc — evicting below the limit keeps the next stores from evicting again
const BYTES_AFTER_EVICTION: u64 = MAX_BYTES / 4 * 3;

pub(super) struct FileScriptCache {
    root: PathBuf,
    // https://source.chromium.org/chromium/chromium/src/+/main:content/browser/code_cache/generated_code_cache.cc — bytecode of another build is never read
    build: PathBuf,
    used_bytes: SyncMutex<Option<u64>>,
}

struct StoredFile {
    path: PathBuf,
    bytes: u64,
    last_used: SystemTime,
}

impl FileScriptCache {
    pub(super) fn new(profile: &Path) -> Self {
        let root = profile.join("script-cache");
        Self {
            build: root.join(format!("{SCRIPT_BYTECODE_ID:016x}")),
            root,
            used_bytes: SyncMutex::new(None),
        }
    }

    fn partition_dir(&self, partition: &str) -> PathBuf {
        self.build
            .join(hex(&sha2::Sha256::digest(partition.as_bytes())))
    }

    fn read(&self, partition: &str, key: &ScriptKey) -> io::Result<Vec<u8>> {
        let path = self.partition_dir(partition).join(file_name(key));
        let mut file = File::options().read(true).write(true).open(path)?;
        let mut bytecode = Vec::new();
        file.read_to_end(&mut bytecode)?;
        file.set_modified(SystemTime::now())?;
        Ok(bytecode)
    }

    fn write(&self, partition: &str, key: &ScriptKey, bytecode: &[u8]) -> io::Result<()> {
        let bytes = bytecode.len() as u64;
        if bytes > BYTES_AFTER_EVICTION {
            return Ok(());
        }
        let mut used_bytes = self.used_bytes.lock();
        let used = if let Some(used) = *used_bytes {
            used
        } else {
            self.remove_other_builds()?;
            self.stored_files()?.iter().map(|file| file.bytes).sum()
        };
        let dir = self.partition_dir(partition);
        private_fs::create_dir(&dir)?;
        let path = dir.join(file_name(key));
        let replaced = fs::metadata(&path).map_or(0, |metadata| metadata.len());
        let unfinished = dir.join("unfinished");
        private_fs::file_options()
            .create(true)
            .truncate(true)
            .open(&unfinished)?
            .write_all(bytecode)?;
        fs::rename(&unfinished, &path)?;
        let used = used - replaced + bytes;
        *used_bytes = Some(if used > MAX_BYTES {
            self.evict()?
        } else {
            used
        });
        Ok(())
    }

    fn remove_other_builds(&self) -> io::Result<()> {
        for entry in entries_of(&self.root)? {
            let path = entry?.path();
            if path != self.build {
                fs::remove_dir_all(path)?;
            }
        }
        Ok(())
    }

    fn stored_files(&self) -> io::Result<Vec<StoredFile>> {
        let mut files = Vec::new();
        for partition in entries_of(&self.build)? {
            for file in entries_of(&partition?.path())? {
                let file = file?;
                let metadata = file.metadata()?;
                files.push(StoredFile {
                    path: file.path(),
                    bytes: metadata.len(),
                    last_used: metadata.modified()?,
                });
            }
        }
        Ok(files)
    }

    fn evict(&self) -> io::Result<u64> {
        let mut files = self.stored_files()?;
        files.sort_by_key(|file| file.last_used);
        let mut used: u64 = files.iter().map(|file| file.bytes).sum();
        for file in files {
            if used <= BYTES_AFTER_EVICTION {
                break;
            }
            fs::remove_file(file.path)?;
            used -= file.bytes;
        }
        Ok(used)
    }

    fn remove(&self, dir: &Path) {
        let mut used_bytes = self.used_bytes.lock();
        *used_bytes = None;
        match fs::remove_dir_all(dir) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                logging::warn!(target: "browser::profile", "script cache clear failed: {error}");
            }
            Ok(()) | Err(_) => {}
        }
    }
}

impl ScriptCache for FileScriptCache {
    fn load(&self, partition: &str, key: &ScriptKey) -> Option<Vec<u8>> {
        match self.read(partition, key) {
            Ok(bytecode) => Some(bytecode),
            Err(error) => {
                if error.kind() != io::ErrorKind::NotFound {
                    logging::warn!(target: "browser::profile", "script cache read failed: {error}");
                }
                None
            }
        }
    }

    fn store(&self, partition: &str, key: &ScriptKey, bytecode: Vec<u8>) {
        if let Err(error) = self.write(partition, key, &bytecode) {
            logging::warn!(target: "browser::profile", "script cache write failed: {error}");
        }
    }

    fn clear_partition(&self, partition: &str) {
        self.remove(&self.partition_dir(partition));
    }

    fn clear(&self) {
        self.remove(&self.root);
    }
}

fn entries_of(dir: &Path) -> io::Result<impl Iterator<Item = io::Result<fs::DirEntry>>> {
    match fs::read_dir(dir) {
        Ok(entries) => Ok(Some(entries).into_iter().flatten()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None.into_iter().flatten()),
        Err(error) => Err(error),
    }
}

fn file_name(key: &ScriptKey) -> String {
    let kind = match key.kind() {
        ScriptKind::Classic => "classic",
        ScriptKind::Module => "module",
    };
    format!("{kind}-{}", hex(key.source_digest()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _infallible = write!(text, "{byte:02x}");
        text
    })
}
