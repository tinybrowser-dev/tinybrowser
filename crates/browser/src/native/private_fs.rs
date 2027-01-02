use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

pub fn create_dir(path: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt as _;
        builder.mode(0o700);
    }
    builder.create(path)
}

#[must_use]
pub fn file_options() -> OpenOptions {
    let mut options = OpenOptions::new();
    options.write(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options
}

// https://pubs.opengroup.org/onlinepubs/9799919799/functions/fsync.html — a rename is durable once its directory is synced.
#[cfg(unix)]
fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

// https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-flushfilebuffers — Windows has no flush for a directory, and NTFS journals the rename itself.
#[cfg(not(unix))]
fn sync_dir(_dir: &Path) -> io::Result<()> {
    Ok(())
}

pub fn write_atomically(dir: &Path, name: &str, seq: u64, body: &str) -> io::Result<()> {
    create_dir(dir)?;
    let path = dir.join(name);
    let tmp = dir.join(format!("{name}.{}.{seq}.tmp", std::process::id()));
    let write_result = (|| {
        let mut file = file_options().create_new(true).open(&tmp)?;
        file.write_all(body.as_bytes())?;
        file.sync_all()?;
        fs::rename(&tmp, &path)?;
        sync_dir(dir)
    })();
    if let Err(error) = write_result {
        let _remove_result = fs::remove_file(&tmp);
        return Err(error);
    }
    Ok(())
}

// https://pubs.opengroup.org/onlinepubs/9799919799/functions/fcntl.html — a record lock belongs to the process, so a renderer forked before its exec never keeps the profile locked.
#[cfg(unix)]
pub(crate) fn lock_exclusive(file: &File) -> io::Result<()> {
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
pub(crate) fn lock_exclusive(file: &File) -> io::Result<()> {
    file.try_lock().map_err(io::Error::from)
}
