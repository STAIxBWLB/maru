//! The lock that every program takes before it changes an inbox item or a receipt
//! row (#814). The contract is `docs/filing-lock.md` in agent-channels.
//!
//! Take it inside the path transaction that reserves [`path`]. Two operations of
//! Maru then wait for each other at admission, and nothing that holds the lock waits
//! for a transaction. Read again under the lock what a decision uses.

use crate::atomic_file::PathTransactionLease;
use crate::inbox_settings;
use crate::vault_list::{assert_maru_can_write, WorkspaceWriteAction};
use std::fs::{self, File, TryLockError};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use walkdir::WalkDir;

/// How long one command waits for the lock, all its items together.
pub(super) const WAIT: Duration = if cfg!(test) {
    Duration::from_millis(200)
} else {
    Duration::from_secs(5)
};
const NAME: &str = "achan.lock";
const POLL: Duration = Duration::from_millis(50);

#[derive(Debug)]
pub(super) struct FilingLock(File);

/// Closing the file is not enough: a child process that starts at this moment has a
/// copy of it until it runs its own program, and the copy keeps the lock.
impl Drop for FilingLock {
    fn drop(&mut self) {
        let _ = self.0.unlock();
    }
}

#[cfg(test)]
impl FilingLock {
    /// What a child process has between its start and its own program.
    pub(super) fn copy(&self) -> File {
        self.0.try_clone().unwrap()
    }
}

/// The lock is no item, also when the state folder is inside a drop folder.
pub(super) fn refuse(item: &Path) -> Result<(), String> {
    match item.file_name() {
        Some(name) if name.eq_ignore_ascii_case(NAME) => Err(format!(
            "{} is the lock of the inbox and not an item. Nothing was changed. Leave it in place, because programs that change the inbox use it",
            item.display()
        )),
        _ => Ok(()),
    }
}

/// `None` without an `inbox` section: the contract cannot name a lock there.
pub(super) fn path(work: &Path) -> Result<Option<PathBuf>, String> {
    let Some(config) = inbox_settings::load_runtime_config(work)? else {
        return Ok(None);
    };
    let root = inbox_settings::resolve_runtime_root(work, &config)?;
    let state = inbox_settings::lexical_normalize_path(&root.join(&config.paths.state));
    Ok(Some(state.join(NAME)))
}

/// `wait` is what is left of [`WAIT`]. With nothing left this still tries once.
pub(super) fn take(
    lease: &PathTransactionLease,
    work: &Path,
    reserved: Option<&Path>,
    wait: &mut Duration,
) -> Result<Option<FilingLock>, String> {
    let unchanged = || match path(work)?.as_deref() == reserved {
        true => Ok(()),
        false => Err("Inbox configuration changed; retry the operation".to_string()),
    };
    unchanged()?;
    let Some(path) = reserved else {
        return Ok(None);
    };
    lease.ensure_covered([path.to_path_buf()])?;
    lease.before_effect()?;
    let create = !path.exists();
    if create {
        assert_maru_can_write(&work.to_string_lossy(), WorkspaceWriteAction::Create)?;
    }
    let file = open(path, create).map_err(|err| unusable(path, &err))?;
    let started = Instant::now();
    let lock = loop {
        match file.try_lock() {
            Ok(()) => break FilingLock(file),
            Err(TryLockError::Error(err)) => return Err(unusable(path, &err)),
            Err(TryLockError::WouldBlock) => {}
        }
        #[cfg(test)]
        PathTransactionLease::test_stage(&[path.to_path_buf()], "filing-lock-busy");
        let left = wait.saturating_sub(started.elapsed());
        if left.is_zero() {
            *wait = Duration::ZERO;
            return Err("inbox_busy: Another program is changing the inbox, so nothing was changed here. Wait a moment, then try again".into());
        }
        std::thread::sleep(left.min(POLL));
    };
    *wait = wait.saturating_sub(started.elapsed());
    unchanged()?;
    Ok(Some(lock))
}

/// Never replaces or empties the file, and never follows a link in its place.
fn open(path: &Path, create: bool) -> io::Result<File> {
    if create {
        fs::create_dir_all(path.parent().unwrap_or(path))?;
    }
    let not_a_file = || io::Error::new(ErrorKind::InvalidInput, "it is not a regular file");
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() => return Err(not_a_file()),
        Err(err) if err.kind() != ErrorKind::NotFound => return Err(err),
        _ => {}
    }
    let mut options = File::options();
    options
        .read(true)
        .write(true)
        .create(create)
        .truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(path)?;
    if !file.metadata()?.is_file() {
        return Err(not_a_file());
    }
    Ok(file)
}

fn unusable(path: &Path, err: &io::Error) -> String {
    format!(
        "Cannot use the inbox lock {}: {err}. Nothing was changed. Check that this is a regular file, not a link, that you can read and write it, and that its disk supports file locks, then try again",
        path.display()
    )
}

/// Everything below `path`, and the folder that names it, before the lock is free.
pub(super) fn sync(path: &Path) -> io::Result<()> {
    for entry in WalkDir::new(path) {
        let entry = entry.map_err(io::Error::from)?;
        // Opening a pipe would wait for its writer.
        let kind = entry.file_type();
        if kind.is_file() || kind.is_dir() {
            sync_one(entry.path(), kind.is_dir())?;
        }
    }
    path.parent().map_or(Ok(()), |dir| sync_one(dir, true))
}

#[cfg(unix)]
fn sync_one(path: &Path, _dir: bool) -> io::Result<()> {
    File::open(path)?.sync_all()
}

/// Windows syncs only a file that is open for writing, and no folder.
#[cfg(not(unix))]
fn sync_one(path: &Path, dir: bool) -> io::Result<()> {
    if dir || fs::metadata(path)?.permissions().readonly() {
        return Ok(());
    }
    File::options().write(true).open(path)?.sync_all()
}
