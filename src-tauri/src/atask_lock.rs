//! Outermost lock for local task transactions, shared with atask.
//! Acquire before claim locks, path admission, Today and event locks. Pass the
//! guard down: opening and locking the same object twice can deadlock. Drop it
//! before a provider call and validate the selected record again on return.
use crate::atomic_file::{write_atomic_checked, PathTransactionParent};
use crate::document::revision_for;
use crate::ipc_error::{IpcError, TASK_CONFLICT};
use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

const ATASK_VERSION: &str = "0.2.0";

pub(crate) struct AtaskWorkspaceLock {
    work: PathBuf,
    state: PathTransactionParent,
    _file: File,
}

pub(crate) fn conflict(reason: &str) -> String {
    format!("{TASK_CONFLICT}: {reason}. Refresh Tasks and make a new edit")
}

/// Keep the typed IPC contract at the boundary of String-based path leases.
pub(crate) fn ipc_error(message: String) -> IpcError {
    match message
        .strip_prefix(TASK_CONFLICT)
        .and_then(|s| s.strip_prefix(": "))
    {
        Some(reason) => IpcError {
            code: TASK_CONFLICT.into(),
            message: reason.into(),
        },
        None => message.into(),
    }
}

fn check_state(dir: &Path) -> Result<(), String> {
    let meta = fs::symlink_metadata(dir).map_err(|e| match e.kind() {
        ErrorKind::NotFound => {
            "Missing .maru/ state directory. Open an initialized workspace before editing tasks"
                .into()
        }
        _ => format!("Cannot inspect .maru/: {e}. Check workspace permissions and reopen it"),
    })?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes()
            & windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT
            != 0
        {
            return Err(
                "Unsafe .maru/ reparse point. Select a workspace with a real state directory"
                    .into(),
            );
        }
    }
    if !meta.is_dir() {
        return Err("Unsafe .maru/ state directory. Replace the symlink or non-directory with the real workspace state directory".into());
    }
    Ok(())
}

#[cfg(unix)]
fn open_lock(dir: &Path) -> Result<File, String> {
    use std::os::unix::fs::OpenOptionsExt;
    File::options().read(true).custom_flags(libc::O_NOFOLLOW | libc::O_DIRECTORY).open(dir)
        .map_err(|e| format!("Cannot open .maru/ for locking: {e}. Check the state directory and its permissions"))
}

#[cfg(not(unix))]
fn open_lock(dir: &Path) -> Result<File, String> {
    let path = dir.join("atask.lock");
    match fs::symlink_metadata(&path) {
        Ok(meta) if !meta.is_file() => {
            return Err(
                "The .maru/atask.lock path is unsafe. Restore a regular lock file while both apps are closed"
                    .into(),
            )
        }
        Err(e) if e.kind() != ErrorKind::NotFound => {
            return Err(format!(
                "Cannot inspect .maru/atask.lock: {e}. Check workspace permissions"
            ))
        }
        _ => {}
    }
    let mut options = File::options();
    options.create(true).truncate(false).read(true).write(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, FILE_SHARE_WRITE,
        };
        options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE);
    }
    let file = options.open(path).map_err(|e| {
        format!("Cannot open .maru/atask.lock: {e}. Check read and write permissions on .maru/")
    })?;
    if !file
        .metadata()
        .map_err(|e| format!("Cannot inspect the open atask lock: {e}. Check .maru/ permissions"))?
        .is_file()
    {
        return Err(
            "The .maru/atask.lock path is unsafe. Restore a regular file while both apps are closed".into(),
        );
    }
    Ok(file)
}

impl AtaskWorkspaceLock {
    pub(crate) fn for_paths(work: &Path, paths: &[PathBuf]) -> Result<Option<Self>, String> {
        if crate::task_completion::touches_tasks(work, paths).map_err(|e| e.message)? {
            Self::acquire(work).map(Some)
        } else {
            Ok(None)
        }
    }

    pub(crate) fn acquire(work: &Path) -> Result<Self, String> {
        let work = crate::vault::normalize_existing_dir(&work.to_string_lossy())?;
        let dir = work.join(".maru");
        check_state(&dir)?;
        let state = PathTransactionParent::capture(&dir).map_err(|e| {
            format!("Cannot pin .maru/: {e}. Check the workspace directory and reopen it")
        })?;
        let file = open_lock(&dir)?;
        #[cfg(test)]
        crate::atomic_file::PathTransactionLease::test_stage(
            std::slice::from_ref(&dir),
            "before-atask-lock",
        );
        file.lock().map_err(|e| format!("Cannot lock the task workspace for atask {ATASK_VERSION}: {e}. Check .maru/ permissions and filesystem lock support"))?;
        #[cfg(unix)]
        state.matches_handle(&file)?;
        check_state(&dir)?;
        state.revalidate()?;
        Ok(Self {
            work,
            state,
            _file: file,
        })
    }

    pub(crate) fn ensure_workspace(&self, work: &Path) -> Result<(), String> {
        if work != self.work {
            return Err(conflict("Task workspace changed"));
        }
        self.state.revalidate()
    }

    pub(crate) fn read_checked(&self, path: &Path, expected: &str) -> Result<String, String> {
        self.state.revalidate()?;
        if !path.starts_with(&self.work) {
            return Err(conflict("Task moved outside its workspace"));
        }
        let raw = fs::read_to_string(path).map_err(|e| match e.kind() {
            ErrorKind::NotFound | ErrorKind::NotADirectory => conflict("Task moved or was removed"),
            ErrorKind::InvalidData | ErrorKind::IsADirectory => conflict("Task contents changed"),
            _ => format!("Cannot read the task revision: {e}. Check the note and its permissions before retrying"),
        })?;
        let actual = revision_for(&raw);
        if actual != expected {
            return Err(conflict(&format!(
                "expected hash {expected}, found {actual}"
            )));
        }
        Ok(raw)
    }

    pub(crate) fn check_revision(&self, path: &Path, expected: &str) -> Result<(), String> {
        self.read_checked(path, expected).map(drop)
    }

    pub(crate) fn replace(&self, path: &Path, original: &str, updated: &str) -> Result<(), String> {
        write_atomic_checked(path, updated.as_bytes(), 0o644, || {
            #[cfg(test)]
            crate::atomic_file::PathTransactionLease::test_stage(
                &[path.to_path_buf()],
                "task-before-replace",
            );
            self.check_revision(path, &revision_for(original))
        })
    }

    pub(crate) fn check_target(&self, target: &Path) -> Result<(), String> {
        self.state.revalidate()?;
        match fs::symlink_metadata(target) {
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Ok(_) => Err(conflict("Task destination is occupied")),
            Err(e) => Err(format!("Cannot create task target: {e}. Check the destination directory and its permissions")),
        }
    }
}

#[cfg(test)]
pub(crate) fn fixture_revision(work: impl AsRef<Path>, relative: &str) -> String {
    revision_for(&fs::read_to_string(work.as_ref().join(relative)).unwrap())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::atomic_file::phase08_06::{Held, Home};
    use crate::document::save_document;
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};

    const NOTE: &str = "tasks/active/task.md";
    const MOVED: &str = "tasks/backlog/task.md";
    const BASE: &str =
        "---\ntaskId: task-1\ntitle: Ship\nstatus: active\ngoogleTaskId: g-1\n---\n# Body\n";
    const OTHER: &str = "tasks/active/other.md";
    const LOG: &str = ".maru/tasks-log.md";

    fn fixture(home: &Home) -> tempfile::TempDir {
        let root = tempfile::tempdir_in(home.root.path()).unwrap();
        fs::create_dir(root.path().join(".maru")).unwrap();
        fs::create_dir_all(root.path().join("tasks/active")).unwrap();
        fs::create_dir_all(root.path().join("tasks/backlog")).unwrap();
        fs::write(root.path().join(NOTE), BASE).unwrap();
        fs::write(root.path().join(OTHER), "# Other\n").unwrap();
        fs::write(root.path().join(LOG), "prior entry\n").unwrap();
        fs::write(root.path().join(".maru/atask.lock"), b"unchanged").unwrap();
        root
    }

    fn assert_unrelated(root: &Path) {
        assert_eq!(fs::read(root.join(OTHER)).unwrap(), b"# Other\n");
        assert_eq!(fs::read(root.join(LOG)).unwrap(), b"prior entry\n");
        assert_eq!(
            fs::read(root.join(".maru/atask.lock")).unwrap(),
            b"unchanged"
        );
        for path in ["tasks/archive", ".maru/today", ".maru/versions"] {
            assert!(!root.join(path).exists(), "{path}");
        }
    }

    fn save(root: &Path) -> Result<crate::document::DocumentPayload, IpcError> {
        save_document(
            root.to_string_lossy().into_owned(),
            NOTE.into(),
            format!("{BASE}Desktop edit\n"),
            Some(revision_for(BASE)),
        )
    }

    // Independent of the production code. A change of lock object must fail
    // even when both desktop entry points accidentally agree on the wrong one.
    pub(crate) fn peer_handle(root: &Path) -> File {
        #[cfg(unix)]
        let file = File::open(root.join(".maru"));
        #[cfg(not(unix))]
        let file = File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join(".maru/atask.lock"));
        file.unwrap()
    }

    #[test]
    fn child_peer() {
        let Some(root) = std::env::var_os("MARU_ATASK_TEST_ROOT") else {
            return;
        };
        let root = PathBuf::from(root);
        let peer = peer_handle(&root);
        let first = std::env::var_os("MARU_ATASK_TEST_FIRST").is_some();
        if first {
            peer.lock().unwrap();
        } else {
            assert!(matches!(peer.try_lock(), Err(fs::TryLockError::WouldBlock)));
        }
        println!("peer-ready");
        std::io::stdout().flush().unwrap();
        if first {
            let mut go = String::new();
            std::io::stdin().read_line(&mut go).unwrap();
            assert_eq!(go.trim(), "move");
            assert_eq!(fixture_revision(&root, NOTE), revision_for(BASE));
            fs::rename(root.join(NOTE), root.join(MOVED)).unwrap();
        } else {
            peer.lock().unwrap();
            assert_ne!(fixture_revision(&root, NOTE), revision_for(BASE));
            println!("task conflict: revision changed");
        }
    }

    fn peer(root: &Path, first: bool) -> std::process::Child {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", "atask_lock::tests::child_peer", "--nocapture"])
            .env("MARU_ATASK_TEST_ROOT", root)
            .env_remove("MARU_ATASK_TEST_FIRST")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        if first {
            command.env("MARU_ATASK_TEST_FIRST", "yes");
        }
        let mut child = command.spawn().unwrap();
        let mut reader = BufReader::with_capacity(1, child.stdout.take().unwrap());
        let mut line = String::new();
        while !line.contains("peer-ready") {
            assert_ne!(
                reader.read_line(&mut line).unwrap(),
                0,
                "lock peer exited before the handshake: {line}"
            );
        }
        child.stdout = Some(reader.into_inner());
        child
    }

    fn cli(bin: &Path, root: &Path, first: bool) -> Command {
        let mut command = Command::new(bin);
        command
            .current_dir(root)
            .env("HOME", root)
            .env("USERPROFILE", root)
            .arg("--workspace")
            .arg(root)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if first {
            command.args(["move", NOTE, "backlog"]);
        } else {
            command.args(["complete", NOTE, "--day=2026-07-21"]);
        }
        command.arg("--expected-revision").arg(revision_for(BASE));
        command
    }

    fn pair(bin: Option<&Path>) {
        let home = Home::new();
        let tmp = fixture(&home);
        let root = tmp.path();
        std::thread::scope(|threads| {
            let held = Held::new(root.join(NOTE), "admitted");
            let desktop = threads.spawn(|| save(root));
            held.wait();
            assert!(matches!(
                peer_handle(root).try_lock(),
                Err(fs::TryLockError::WouldBlock)
            ));
            let mut child = match bin {
                Some(bin) => cli(bin, root, false).spawn().unwrap(),
                None => peer(root, false),
            };
            assert!(child.try_wait().unwrap().is_none());
            held.release();
            desktop.join().unwrap().unwrap();
            let out = child.wait_with_output().unwrap();
            assert_eq!(out.status.success(), bin.is_none(), "{out:?}");
            let detail = if bin.is_some() {
                &out.stderr
            } else {
                &out.stdout
            };
            assert!(
                String::from_utf8_lossy(detail).contains("task conflict: revision changed"),
                "{out:?}"
            );
        });
        assert_eq!(
            fs::read_to_string(root.join(NOTE)).unwrap(),
            format!("{BASE}Desktop edit\n")
        );
        assert!(!root.join(MOVED).exists());
        assert_unrelated(root);

        let tmp = fixture(&home);
        let root = tmp.path();
        std::thread::scope(|threads| {
            let held = Held::new(root.join(".maru"), "before-atask-lock");
            let desktop = threads.spawn(|| save(root));
            held.wait();
            if let Some(bin) = bin {
                let out = cli(bin, root, true).output().unwrap();
                assert!(out.status.success(), "{out:?}");
                held.release();
            } else {
                let mut child = peer(root, true);
                held.release();
                assert!(matches!(
                    peer_handle(root).try_lock(),
                    Err(fs::TryLockError::WouldBlock)
                ));
                writeln!(child.stdin.take().unwrap(), "move").unwrap();
                assert!(child.wait().unwrap().success());
            }
            let err = desktop.join().unwrap().unwrap_err();
            assert_eq!(err.code, TASK_CONFLICT);
            assert!(err.message.contains("new edit"));
        });
        assert_eq!(fs::read_to_string(root.join(MOVED)).unwrap(), BASE);
        assert!(!root.join(NOTE).exists());
        assert_unrelated(root);
    }

    fn nested_fixture(home: &Home) -> tempfile::TempDir {
        let tmp = fixture(home);
        let work = tmp.path();
        fs::create_dir(work.join("project")).unwrap();
        fs::rename(work.join("tasks"), work.join("project/work-items")).unwrap();
        tmp
    }

    #[test]
    fn files_lock_before_moving_or_trashing_a_task_root_ancestor() {
        use crate::atomic_file::PathTransactionTestHook;
        use crate::workspace_files::{
            paste_workspace_entries, phase08_06::TrashFixture, rename_workspace_entry,
            trash_workspace_entries, FileQueueOperation, WorkspaceMutationStatus,
        };
        let home = Home::new();
        for action in ["rename", "move", "trash"] {
            let tmp = nested_fixture(&home);
            let work = tmp.path().canonicalize().unwrap();
            let tasks = work.join("project/work-items");
            let index = work.join(".maru/task-completion");
            fs::create_dir(&index).unwrap();
            fs::write(
                index.join("known-scopes.json"),
                serde_json::json!({
                    "schemaVersion": "maru_task_completion_scopes_v1",
                    "scopes": [{"lexicalRoot": tasks, "physicalRoot": tasks}]
                })
                .to_string(),
            )
            .unwrap();
            fs::create_dir(work.join("dest")).unwrap();
            let source = work.join("project");
            let _trash = TrashFixture::new(source.clone(), work.join("mock-trash"));
            let peer = peer_handle(&work);
            let (tx, rx) = std::sync::mpsc::channel();
            let _hook = PathTransactionTestHook::new(source, "admitted", move || {
                tx.send(matches!(peer.try_lock(), Err(fs::TryLockError::WouldBlock)))
                    .unwrap();
            });
            let vault = work.to_string_lossy().into_owned();
            let result = match action {
                "rename" => {
                    rename_workspace_entry(vault, "project".into(), "renamed".into()).unwrap()
                }
                "move" => paste_workspace_entries(
                    vault,
                    vec!["project".into()],
                    "dest".into(),
                    FileQueueOperation::Move,
                )
                .unwrap()
                .remove(0),
                "trash" => trash_workspace_entries(vault, vec!["project".into()])
                    .unwrap()
                    .remove(0),
                _ => unreachable!(),
            };
            assert_eq!(result.status, WorkspaceMutationStatus::Done, "{result:?}");
            assert_eq!(rx.try_recv(), Ok(true), "{action}");
        }
    }

    #[test]
    fn configured_root_checks_document_revisions_before_any_completion_scope() {
        use crate::document::{move_document, update_frontmatter_field, FieldInput};
        let home = Home::new();
        let tmp = nested_fixture(&home);
        let work = tmp.path();
        fs::write(
            work.join("workspace.config.yaml"),
            "version: 1\npaths: {}\ntask_management:\n  root: project/work-items\n",
        )
        .unwrap();
        let vault = work.to_string_lossy().into_owned();
        let rel = "project/work-items/active/task.md";
        let stale = revision_for("older");
        let save = save_document(vault.clone(), rel.into(), "new".into(), Some(stale.clone()))
            .unwrap_err();
        assert_eq!(save.code, TASK_CONFLICT);
        let edit = update_frontmatter_field(
            vault.clone(),
            rel.into(),
            "title".into(),
            Some(FieldInput::Str("new".into())),
            Some(stale.clone()),
        )
        .unwrap_err();
        assert_eq!(edit.code, TASK_CONFLICT);
        let target = "project/work-items/active/renamed.md";
        let err = move_document(stale, vault, rel.into(), target.into()).unwrap_err();
        assert_eq!(ipc_error(err).code, TASK_CONFLICT);
        assert_eq!(fs::read_to_string(work.join(rel)).unwrap(), BASE);
        assert!(!work.join(target).exists());
        assert!(!work.join(".maru/task-completion").exists());
    }

    #[test]
    fn lock_discovery_respects_settings_precedence_without_migration() {
        let home = Home::new();
        let tmp = nested_fixture(&home);
        let work = tmp.path();
        let locked = |rel: &str| {
            AtaskWorkspaceLock::for_paths(work, &[work.join(rel)])
                .unwrap()
                .is_some()
        };
        let global = home.root.path().join(".maru/settings.json");
        let legacy = work.join(".maru/settings.json");
        fs::write(&legacy, r#"{"tasks":{"root":"old"}}"#).unwrap();
        assert!(locked("old/active/task.md"));
        assert!(!global.exists());
        assert!(!work.join(".maru/workspace-state.json").exists());

        fs::create_dir_all(global.parent().unwrap()).unwrap();
        fs::write(&global, r#"{"tasks":{"root":"project/work-items"}}"#).unwrap();
        assert!(locked("project/work-items/active/task.md"));
        assert!(locked("project"));
        assert!(!locked("old/active/task.md"));
        assert!(!locked("project/notes/active/task.md"));
        assert!(!locked(""));

        fs::write(
            work.join("workspace.config.yaml"),
            "tasks:\n  path: local\n",
        )
        .unwrap();
        assert!(locked("local/archive/task.md"));
        assert!(!locked("project/work-items/active/task.md"));
        assert!(locked("tasks/active/task.md"));
        assert!(!work.join(".maru/task-completion").exists());
    }

    #[test]
    fn documented_atask_version_matches_the_lock_contract() {
        let (version, _) = include_str!("../../README.md")
            .split_once("**atask ")
            .and_then(|(_, tail)| tail.split_once("**"))
            .expect("Document the paired atask release in README.md");
        assert_eq!(version, ATASK_VERSION);
    }

    #[test]
    fn both_orders_share_one_lock_and_one_starting_revision() {
        pair(None);
    }

    fn check_manifest(manifest: &serde_json::Value) -> Result<(), String> {
        if manifest["name"] == "atask" && manifest["version"] == ATASK_VERSION {
            Ok(())
        } else {
            Err(format!(
                "Incompatible atask manifest. Point ATASK_BIN at atask {ATASK_VERSION}"
            ))
        }
    }

    #[test]
    fn manifest_must_match_name_and_exact_release() {
        use serde_json::json;
        check_manifest(&json!({"name":"atask", "version":ATASK_VERSION})).unwrap();
        for manifest in [
            json!({"name":"other", "version":ATASK_VERSION}),
            json!({"name":"atask", "version":format!("{ATASK_VERSION}-rc.1")}),
            json!({"name":"atask", "version":"0.1.0"}),
            json!({}),
        ] {
            assert!(check_manifest(&manifest).is_err());
        }
    }

    #[test]
    fn released_atask_manifest_and_paired_race() {
        let Some(path) = std::env::var_os("ATASK_BIN") else {
            eprintln!("Skipping released atask pair: set ATASK_BIN to atask {ATASK_VERSION}");
            return;
        };
        let bin = fs::canonicalize(path).expect("ATASK_BIN must identify a real atask executable");
        let out = Command::new(&bin)
            .args(["manifest", "--json"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "atask manifest --json failed: {out:?}"
        );
        check_manifest(&serde_json::from_slice(&out.stdout).unwrap()).unwrap();
        pair(Some(&bin));
    }

    #[test]
    fn unsafe_or_missing_state_is_never_bootstrapped_by_a_write() {
        let home = Home::new();
        let tmp = fixture(&home);
        let root = tmp.path();
        fs::rename(root.join(".maru"), root.join("state")).unwrap();
        assert!(save(root).unwrap_err().message.contains("Missing .maru/"));
        assert!(!root.join(".maru").exists());
        #[cfg(unix)]
        std::os::unix::fs::symlink(root.join("state"), root.join(".maru")).unwrap();
        #[cfg(not(unix))]
        fs::write(root.join(".maru"), "not a directory").unwrap();
        assert!(save(root).unwrap_err().message.contains("Unsafe .maru/"));
        assert_eq!(fs::read_to_string(root.join(NOTE)).unwrap(), BASE);
    }
    #[test]
    fn lock_object_cannot_be_renamed_or_replaced_by_a_workspace_edit() {
        let home = Home::new();
        let tmp = fixture(&home);
        let root = tmp.path();
        for relative in [".maru", ".maru/atask.lock"] {
            let path = root.join(relative);
            assert!(crate::task_completion::guard_managed_task_move(
                root,
                &path,
                &root.join("renamed"),
            )
            .is_err());
            assert!(crate::task_completion::guard_managed_task_write(
                root,
                &path,
                None,
                Some("replace"),
            )
            .is_err());
        }
        assert_unrelated(root);
    }

    #[test]
    fn stale_row_and_occupied_destination_have_no_side_effects() {
        use crate::atomic_file::phase08_06::run;
        use crate::tasks::{self, TaskBucket, TaskStatus};
        let home = Home::new();
        let tmp = fixture(&home);
        let root = tmp.path();
        let work = root.to_string_lossy().into_owned();
        let row = tasks::scan_task_notes(work.clone(), None)
            .unwrap()
            .into_iter()
            .find(|r| r.rel_path == NOTE)
            .unwrap();
        let metadata = tasks::read_task_metadata(work.clone(), NOTE.into()).unwrap();
        assert_eq!(row.revision, revision_for(BASE));
        assert_eq!(metadata.revision, row.revision);
        let edited = format!("{BASE}Changed body");
        fs::write(root.join(NOTE), &edited).unwrap();
        let err = run(tasks::ipc::update_task_status(
            row.revision.clone(),
            work.clone(),
            NOTE.into(),
            TaskStatus::Done,
            None,
            None,
        ))
        .unwrap_err();
        assert_eq!(err.code, TASK_CONFLICT);
        assert_eq!(fs::read_to_string(root.join(NOTE)).unwrap(), edited);
        assert_eq!(save(root).unwrap_err().code, TASK_CONFLICT);
        fs::remove_file(root.join(NOTE)).unwrap();
        assert_eq!(save(root).unwrap_err().code, TASK_CONFLICT);
        assert!(!root.join(NOTE).exists());
        fs::write(root.join(NOTE), BASE).unwrap();
        fs::write(root.join(MOVED), "occupied").unwrap();
        let err = run(tasks::ipc::move_task_note(
            row.revision.clone(),
            work.clone(),
            NOTE.into(),
            TaskBucket::Backlog,
            None,
            None,
        ))
        .unwrap_err();
        assert_eq!(err.code, TASK_CONFLICT);
        let err = run(tasks::ipc::update_task_status(
            row.revision,
            work,
            NOTE.into(),
            TaskStatus::Backlog,
            None,
            None,
        ))
        .unwrap_err();
        assert_eq!(err.code, TASK_CONFLICT);
        assert_eq!(fs::read_to_string(root.join(NOTE)).unwrap(), BASE);
        assert_eq!(fs::read_to_string(root.join(MOVED)).unwrap(), "occupied");
        assert_eq!(fs::read_dir(root.join("tasks/backlog")).unwrap().count(), 1);
        assert_unrelated(root);
    }
}
