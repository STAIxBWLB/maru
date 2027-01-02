//! One operating-system lock per workspace that tells whether any Maru process
//! is sending a Google request (#790). A process that sends holds it shared; only
//! a process that gets it exclusively may treat a `syncing` row as interrupted.
//! The system frees it when a process ends.
//!
//! A sender holds it while it waits for the workspace lock, so nothing here waits:
//! a recovery that did would block both. Take it only under the workspace lock.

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

/// Why this process could not use the lock of a workspace the last time it tried.
/// Named by the workspace, because the path of the lock can be the problem.
static PROBLEMS: LazyLock<Mutex<HashMap<PathBuf, String>>> = LazyLock::new(Mutex::default);

/// The problem of the last use of the lock in this process. Reading it takes no
/// lock and creates no file.
pub(super) fn last_problem(work: &Path) -> Option<String> {
    let problems = PROBLEMS.lock().unwrap_or_else(PoisonError::into_inner);
    problems.get(&real_path(work)).cloned()
}

fn remember(work: &Path, problem: Option<&String>) {
    let mut problems = PROBLEMS.lock().unwrap_or_else(PoisonError::into_inner);
    match problem {
        Some(problem) => problems.insert(real_path(work), problem.clone()),
        None => problems.remove(&real_path(work)),
    };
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
    let locked = lock_file(lease, work, try_lock);
    remember(work, locked.as_ref().err());
    locked
}

fn lock_file(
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
    lock(lease, work, File::try_lock_shared)?.ok_or_else(|| {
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
