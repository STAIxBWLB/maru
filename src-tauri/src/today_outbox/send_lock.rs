//! One operating-system lock per workspace that tells whether any Maru process
//! is sending a Google request (#790). A process that sends holds it shared; only
//! a process that gets it exclusively may treat a `syncing` row as interrupted.
//! The system frees it when a process ends.
//!
//! A sender holds it while it waits for the workspace lock, so nothing here waits:
//! a recovery that did would block both. Take it only under the workspace lock.

use super::{OutboxRecord, OutboxStatus};
use crate::atomic_file::{PathTransactionLease, PathTransactionRequest};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};

#[derive(Debug)]
pub(super) struct SendLock {
    file: File,
}

/// Closing the file is not enough: a child process that starts at this moment
/// has a copy of it until it runs its own program, and the copy keeps the lock.
impl Drop for SendLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

#[cfg(test)]
impl SendLock {
    /// What a child process has between its start and its own program.
    pub(super) fn copy(&self) -> File {
        self.file.try_clone().unwrap()
    }
}

#[cfg(not(test))]
fn lock_dir() -> Result<PathBuf, String> {
    Ok(crate::maru_dir::maru_home_dir()?.join("send-locks"))
}

/// Not the home folder of the person, and not `MARU_TEST_HOME`, which other
/// tests change while a request is being sent.
#[cfg(test)]
fn lock_dir() -> Result<PathBuf, String> {
    static DIR: LazyLock<PathBuf> = LazyLock::new(|| {
        // ponytail: Windows keeps the folder; the C library there needs its own import.
        #[cfg(unix)]
        {
            extern "C" fn remove() {
                let _ = fs::remove_dir_all(&*DIR);
            }
            // SAFETY: `remove` is a plain function that cannot unwind.
            unsafe { libc::atexit(remove) };
        }
        tempfile::tempdir().expect("send lock dir").keep()
    });
    Ok(DIR.join("send-locks"))
}

/// What a recovery said, and each interrupted row that it could not check: its ID
/// and time.
type Unchecked = (String, Vec<Row>);
type Row = (String, String);

/// The last recovery of this process that could not check its rows, by workspace.
static UNCHECKED: LazyLock<Mutex<HashMap<PathBuf, Unchecked>>> = LazyLock::new(Mutex::default);

fn in_flight(records: &[OutboxRecord]) -> impl Iterator<Item = Row> + '_ {
    records
        .iter()
        .filter(|row| row.status == OutboxStatus::Syncing)
        .map(|row| (row.id.clone(), row.updated_at.clone()))
}

pub(super) fn remember(work: &Path, text: &str, records: &[OutboxRecord]) {
    let found = (text.to_string(), in_flight(records).collect());
    let mut all = UNCHECKED.lock().unwrap_or_else(PoisonError::into_inner);
    all.insert(real_path(work), found);
}

/// The lock works, so the next recovery can check.
pub(super) fn forget(work: &Path) {
    let mut all = UNCHECKED.lock().unwrap_or_else(PoisonError::into_inner);
    all.remove(&real_path(work));
}

/// What that recovery said, while one of its rows is still as it was. Another row
/// that is being sent was not its subject. This takes no lock and creates no file.
pub(super) fn left_unchecked(work: &Path, records: &[OutboxRecord]) -> Option<String> {
    let all = UNCHECKED.lock().unwrap_or_else(PoisonError::into_inner);
    let (text, rows) = all.get(&real_path(work))?;
    let still = in_flight(records).any(|row| rows.contains(&row));
    still.then(|| text.clone())
}

fn real_path(work: &Path) -> PathBuf {
    work.canonicalize().unwrap_or_else(|_| work.to_path_buf())
}

/// The lock file for the path set of a transaction that can take the lock. `None`
/// when no transaction can name it: a request that needs no lock goes on then.
pub(crate) fn announced(work: &Path) -> Option<PathBuf> {
    let path = path(work).ok()?;
    PathTransactionRequest::new([path.clone()]).ok()?;
    Some(path)
}

/// Named after the real path, so every link to a workspace leads to one file.
/// The file stays: a process could still hold the lock of a removed one.
pub(super) fn path(work: &Path) -> Result<PathBuf, String> {
    let work = work
        .canonicalize()
        .map_err(|err| format!("Cannot find the workspace folder: {err}. Open it again"))?;
    let name = Sha256::digest(work.as_os_str().as_encoded_bytes());
    Ok(lock_dir()?.join(format!("{name:x}.lock")))
}

/// `None` when another process holds the lock in the other way.
fn lock(
    lease: &PathTransactionLease,
    work: &Path,
    try_lock: fn(&File) -> Result<(), TryLockError>,
) -> Result<Option<SendLock>, String> {
    let path = path(work)?;
    let open = || {
        fs::create_dir_all(path.parent().unwrap_or(&path))?;
        File::options()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(&path)
    };
    // A path that could not be announced can still be one that opens. Creating the
    // file then would not be ordered with the other transactions.
    lease
        .ensure_covered([path.clone()])
        .map_err(|_| match PathTransactionRequest::new([path.clone()]) {
            Ok(_) => "its path changed meanwhile".to_string(),
            Err(err) => err,
        })
        .and_then(|()| open().map_err(|err| err.to_string()))
        .and_then(|file| match try_lock(&file) {
            Ok(()) => Ok(Some(SendLock { file })),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(err)) => Err(err.to_string()),
        })
        .map_err(|err| unusable(&path, err))
}

fn unusable(path: &Path, err: String) -> String {
    format!(
        "Cannot use the send lock {}: {err}. Check that you can read and write this file and its folder, on a disk that supports file locks",
        path.display()
    )
}

/// Held from before the note is marked until the row is no longer `syncing`.
pub(super) fn sending(lease: &PathTransactionLease, work: &Path) -> Result<SendLock, String> {
    let lock = lock(lease, work, File::try_lock_shared)?;
    forget(work);
    lock.ok_or_else(|| {
        "Another Maru process is checking the interrupted requests of this workspace".into()
    })
}

/// `None` while any process, also this one, is sending.
pub(super) fn nobody_sends(
    lease: &PathTransactionLease,
    work: &Path,
) -> Result<Option<SendLock>, String> {
    lock(lease, work, File::try_lock)
}

/// What a person reads when the `syncing` rows could not be checked.
pub(super) fn unchecked(error: &str) -> String {
    format!("Cannot tell whether another Maru process is still sending a request, so an interrupted one was left as it is. {error}, then open Today again or sync the calendar again")
}
