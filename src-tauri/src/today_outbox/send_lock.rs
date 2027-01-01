//! One operating-system lock per workspace that tells whether any Maru process
//! is sending a Google request (#790). A process that sends holds it shared; only
//! a process that gets it exclusively may treat a `syncing` row as interrupted.
//! The system frees it when a process ends.
//!
//! A sender holds it while it waits for the workspace lock, so nothing here waits:
//! a recovery that did would block both. Take it only under the workspace lock.

use sha2::{Digest, Sha256};
use std::fs::{self, File, TryLockError};
use std::path::{Path, PathBuf};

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
    static DIR: std::sync::LazyLock<tempfile::TempDir> =
        std::sync::LazyLock::new(|| tempfile::tempdir().expect("send lock dir"));
    Ok(DIR.path().join("send-locks"))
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

fn open(work: &Path) -> Result<(PathBuf, File), String> {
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
    let file = open().map_err(|err| unusable(&path, err))?;
    Ok((path, file))
}

fn unusable(path: &Path, err: std::io::Error) -> String {
    format!(
        "Cannot use the send lock {}: {err}. Check that this is a file you can write, on a disk that supports file locks",
        path.display()
    )
}

/// Held from before the note is marked until the row is no longer `syncing`.
pub(super) fn sending(work: &Path) -> Result<SendLock, String> {
    let (path, file) = open(work)?;
    match file.try_lock_shared() {
        Ok(()) => Ok(SendLock { file }),
        Err(TryLockError::WouldBlock) => Err(
            "Another Maru process is checking the interrupted requests of this workspace".into(),
        ),
        Err(TryLockError::Error(err)) => Err(unusable(&path, err)),
    }
}

/// `None` while any process, also this one, is sending.
pub(super) fn nobody_sends(work: &Path) -> Result<Option<SendLock>, String> {
    let (path, file) = open(work)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(SendLock { file })),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(err)) => Err(unusable(&path, err)),
    }
}

/// Whether a recovery could check the `syncing` rows. It changes none, and a
/// process that is sending is no error.
pub(super) fn usable(work: &Path) -> Result<(), String> {
    let (path, file) = open(work)?;
    match file.try_lock_shared() {
        Ok(()) => {
            drop(SendLock { file });
            Ok(())
        }
        Err(TryLockError::WouldBlock) => Ok(()),
        Err(TryLockError::Error(err)) => Err(unusable(&path, err)),
    }
}

/// What a person reads when the `syncing` rows could not be checked.
pub(super) fn unchecked(error: String) -> String {
    format!("Cannot tell whether another Maru process is still sending a request, so an interrupted one was left as it is. {error}, then open Today again or sync the calendar again")
}
