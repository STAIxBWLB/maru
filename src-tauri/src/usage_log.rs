//! Workspace-local surface counts. No provider data or network I/O.

use std::collections::BTreeMap;
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::Path;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::atomic_file::{
    with_path_transactions, write_atomic_checked, write_atomic_create, PathTransactionParent,
    PathTransactionRequest,
};
use crate::vault_list::{assert_document_write_readonly, WorkspaceWriteAction};

const MAX_ENTRIES: usize = 1024;
const MAX_BYTES: u64 = 64 * 1024;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Increment {
    day: String,
    surface: String,
    count: u32,
}

type Days = BTreeMap<String, BTreeMap<String, u32>>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct UsageFile {
    version: u32,
    days: Days,
}

const MODE_SURFACES: &[&str] = &[
    "pkm",
    "scratchpad",
    "files",
    "inbox",
    "comms",
    "meetings",
    "review",
    "today",
    "tasks",
    // Retired in #692. Keep existing monthly usage records readable.
    "dashboard",
    "catalog",
    "studio",
    "e2e",
    "diagram",
    "sites",
    "graph",
    "drafts",
];

fn allowed_surface(surface: &str) -> bool {
    let mode = surface.strip_prefix("right:").unwrap_or(surface);
    MODE_SURFACES.contains(&mode) || matches!(surface, "terminal" | "right:editor" | "panel:graph")
}

fn date_month(day: &str) -> Option<&str> {
    let date = NaiveDate::parse_from_str(day, "%Y-%m-%d").ok()?;
    (day.len() == 10 && date.format("%Y-%m-%d").to_string() == day).then(|| &day[..7])
}

fn validate_batch(increments: &[Increment]) -> Result<Option<&str>, String> {
    let invalid = "usage_batch_invalid: expected a bounded batch of positive counts in one calendar month; reopen the workspace to retry";
    if increments.len() > MAX_ENTRIES {
        return Err(invalid.into());
    }
    let mut known = increments
        .iter()
        .filter(|entry| allowed_surface(&entry.surface));
    let Some(first) = known.next() else {
        return Ok(None);
    };
    let month = date_month(&first.day).ok_or(invalid)?;
    if first.count == 0
        || known.any(|entry| date_month(&entry.day) != Some(month) || entry.count == 0)
    {
        return Err(invalid.into());
    }
    Ok(Some(month))
}

fn reject_unsafe_path(path: &Path, directory: bool) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.file_type().is_symlink() && (if directory { meta.is_dir() } else { meta.is_file() }) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        _ => Err("usage_path_invalid: the usage path is not a regular workspace path; check .maru/usage for links or inaccessible files".into()),
    }
}

fn read_usage(path: &Path, month: &str) -> Result<UsageFile, String> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = match options.open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            return Ok(UsageFile {
                version: 1,
                days: Days::new(),
            });
        }
        Err(error) => {
            return Err(format!(
                "usage_read_failed: {error}; check .maru/usage permissions"
            ))
        }
    };
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return Err("usage_path_invalid: expected a regular usage file; check .maru/usage".into());
    }
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("usage_read_failed: {error}; check .maru/usage permissions"))?;
    let invalid = "usage_file_invalid: expected a bounded version 1 file with dates and counts; inspect the affected file under .maru/usage";
    if bytes.len() as u64 > MAX_BYTES {
        return Err(invalid.into());
    }
    let mut usage: UsageFile = serde_json::from_slice(&bytes).map_err(|_| invalid.to_string())?;
    if usage.version != 1
        || usage.days.iter().any(|(day, entries)| {
            date_month(day) != Some(month) || entries.values().any(|count| *count == 0)
        })
    {
        return Err(invalid.into());
    }
    for entries in usage.days.values_mut() {
        entries.retain(|surface, _| allowed_surface(surface));
    }
    usage.days.retain(|_, entries| !entries.is_empty());
    Ok(usage)
}

fn record_usage(work_path: &str, increments: &[Increment]) -> Result<(), String> {
    let Some(month) = validate_batch(increments)? else {
        return Ok(());
    };
    let work = crate::vault::normalize_existing_dir(work_path)
        .map_err(|error| format!("usage_workspace_invalid: {error}; reopen a workspace folder"))?;
    let maru = work.join(".maru");
    let directory = maru.join("usage");
    let path = directory.join(format!("{month}.json"));
    let ignore = directory.join(".gitignore");
    let request = PathTransactionRequest::new([directory.clone(), path.clone(), ignore.clone()])?
        .require_parent(&work)?;
    with_path_transactions(request, |lease| {
        let validate_paths = || {
            reject_unsafe_path(&maru, true)?;
            reject_unsafe_path(&directory, true)?;
            reject_unsafe_path(&ignore, false)?;
            reject_unsafe_path(&path, false)
        };
        lease.before_effect()?;
        validate_paths()?;
        let action = if path.exists() {
            WorkspaceWriteAction::Modify
        } else {
            WorkspaceWriteAction::Create
        };
        assert_document_write_readonly(&work.to_string_lossy(), &path, action)?;
        if !ignore.exists() {
            assert_document_write_readonly(
                &work.to_string_lossy(),
                &ignore,
                WorkspaceWriteAction::Create,
            )?;
        }
        fs::create_dir_all(&directory).map_err(|error| {
            format!("usage_directory_failed: {error}; check .maru/usage permissions")
        })?;
        let parent = PathTransactionParent::capture(&directory).map_err(|error| {
            format!("usage_directory_failed: {error}; check .maru/usage permissions")
        })?;
        validate_paths()?;
        if !ignore.exists() {
            write_atomic_create(&ignore, b"*\n").map_err(|error| {
                format!("usage_ignore_failed: {error}; check .maru/usage/.gitignore")
            })?;
        }
        let mut usage = read_usage(&path, month)?;
        for entry in increments
            .iter()
            .filter(|entry| allowed_surface(&entry.surface))
        {
            let count = usage
                .days
                .entry(entry.day.clone())
                .or_default()
                .entry(entry.surface.clone())
                .or_default();
            *count = count.saturating_add(entry.count);
        }
        let mut bytes = serde_json::to_vec_pretty(&usage).map_err(|error| {
            format!("usage_encode_failed: {error}; reopen the workspace to retry")
        })?;
        bytes.push(b'\n');
        write_atomic_checked(&path, &bytes, 0o600, || {
            parent.revalidate()?;
            validate_paths()?;
            assert_document_write_readonly(&work.to_string_lossy(), &path, action)
        })
        .map_err(|error: String| {
            format!("usage_write_failed: {error}; check .maru/usage permissions")
        })
    })
}

pub(crate) mod ipc {
    use super::{record_usage, Increment};

    #[tauri::command]
    pub async fn usage_record(work_path: String, increments: Vec<Increment>) -> Result<(), String> {
        tauri::async_runtime::spawn_blocking(move || record_usage(&work_path, &increments))
            .await
            .map_err(|error| {
                format!("usage_record_task_failed: {error}; reopen the workspace to retry")
            })?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(day: &str, surface: &str, count: u32) -> Increment {
        Increment {
            day: day.into(),
            surface: surface.into(),
            count,
        }
    }

    #[test]
    fn usage_log_merges_windows_without_losing_counts() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = tempfile::tempdir().unwrap();
        let path = work.path().to_string_lossy().into_owned();
        std::thread::scope(|scope| {
            let first = scope.spawn(|| {
                crate::atomic_file::phase08_06::run(ipc::usage_record(
                    path.clone(),
                    vec![entry("2026-12-02", "files", 2)],
                ))
            });
            let second = scope.spawn(|| {
                crate::atomic_file::phase08_06::run(ipc::usage_record(
                    path.clone(),
                    vec![
                        entry("2026-12-02", "files", 1),
                        entry("2026-12-02", "right:sites", 1),
                    ],
                ))
            });
            first.join().unwrap().unwrap();
            second.join().unwrap().unwrap();
        });
        let path = work.path().join(".maru/usage/2026-12.json");
        let output: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(
            output,
            serde_json::json!({
                "version": 1, "days": {"2026-12-02": {"files": 3, "right:sites": 1}}
            })
        );
    }

    #[test]
    fn usage_log_refuses_invalid_batches_and_keeps_other_months_separate() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = tempfile::tempdir().unwrap();
        let path = work.path().to_string_lossy();
        record_usage(&path, &[entry("2026-12-02", "/private/path", 1)]).unwrap();
        assert!(record_usage(&path, &[entry("2026-02-30", "terminal", 1)]).is_err());
        assert!(record_usage(
            &path,
            &[
                entry("2026-11-30", "terminal", 1),
                entry("2026-12-01", "terminal", 1)
            ]
        )
        .is_err());
        assert!(!work.path().join(".maru").exists());
        record_usage(&path, &[entry("2026-11-30", "terminal", 2)]).unwrap();
        record_usage(&path, &[entry("2026-12-01", "terminal", 1)]).unwrap();
        let directory = work.path().join(".maru/usage");
        assert_eq!(
            read_usage(&directory.join("2026-11.json"), "2026-11")
                .unwrap()
                .days["2026-11-30"]["terminal"],
            2
        );
        assert_eq!(
            read_usage(&directory.join("2026-12.json"), "2026-12")
                .unwrap()
                .days["2026-12-01"]["terminal"],
            1
        );
    }

    #[test]
    fn usage_log_modes_match_maru_app_mode_and_retained_history() {
        let (_, source) = include_str!("../../src/lib/settings.ts")
            .split_once("export type MaruAppMode =")
            .expect("MaruAppMode declaration");
        let (declaration, _) = source.split_once(';').expect("MaruAppMode terminator");
        let mut modes: std::collections::BTreeSet<_> =
            declaration.split('"').skip(1).step_by(2).collect();
        assert!(
            modes.insert("dashboard"),
            "Dashboard is accepted only for retained history"
        );
        assert_eq!(modes, MODE_SURFACES.iter().copied().collect());
        assert!(modes
            .iter()
            .all(|mode| allowed_surface(mode) && allowed_surface(&format!("right:{mode}"))));
    }

    #[test]
    fn usage_log_keeps_known_entries_in_mixed_batches() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = tempfile::tempdir().unwrap();
        record_usage(
            &work.path().to_string_lossy(),
            &[
                entry("2026-12-02", "files", 2),
                entry("2026-12-02", "future-mode", 1),
                entry("2026-12-02", "panel:graph", 1),
            ],
        )
        .unwrap();
        let usage = read_usage(&work.path().join(".maru/usage/2026-12.json"), "2026-12").unwrap();
        assert_eq!(
            usage.days["2026-12-02"],
            BTreeMap::from([("files".into(), 2), ("panel:graph".into(), 1)])
        );
    }

    #[test]
    fn usage_log_ignores_git_and_drops_obsolete_surface_ids() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = tempfile::tempdir().unwrap();
        let root = work.path().to_string_lossy();
        let dir = work.path().join(".maru/usage");
        record_usage(&root, &[entry("2026-12-02", "right:editor", 1)]).unwrap();
        assert_eq!(fs::read(dir.join(".gitignore")).unwrap(), b"*\n");
        let file = dir.join("2026-12.json");
        fs::write(
            &file,
            r#"{"version":1,"days":{"2026-12-02":{"old-mode":7,"files":2}}}"#,
        )
        .unwrap();
        record_usage(&root, &[entry("2026-12-02", "files", 1)]).unwrap();
        assert_eq!(
            read_usage(&file, "2026-12").unwrap().days,
            serde_json::from_str(r#"{"2026-12-02":{"files":3}}"#).unwrap()
        );
        assert!(!fs::read_to_string(file).unwrap().contains("old-mode"));
    }

    #[cfg(unix)]
    #[test]
    fn usage_log_refuses_a_symlinked_usage_directory() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        fs::create_dir(work.path().join(".maru")).unwrap();
        std::os::unix::fs::symlink(outside.path(), work.path().join(".maru/usage")).unwrap();
        let error = record_usage(
            &work.path().to_string_lossy(),
            &[entry("2026-12-02", "terminal", 1)],
        )
        .unwrap_err();
        assert!(error.starts_with("usage_path_invalid"));
        assert!(fs::read_dir(outside.path()).unwrap().next().is_none());
    }
}
