use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use walkdir::WalkDir;

use super::{MaruCap, MaruClass, MaruLayoutEntry, MaruRoot, MARU_LAYOUT};
use crate::atomic_file::{with_path_transactions, PathTransactionParent, PathTransactionRequest};

const DEAD_INDEXES: &[&str] = &[
    "cache/workspace-index-v2.json",
    "cache/workspace-index-v3.json",
];

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LayoutReport {
    pub undeclared: Vec<PathBuf>,
    pub bytes_by_class: BTreeMap<&'static str, u64>,
    pub runs_bytes: u64,
    pub over_cap: Vec<PathBuf>,
    pub migrated_legacy: Vec<PathBuf>,
    pub ignore_problem: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LayoutPruneReport {
    pub applied: bool,
    pub paths: Vec<PathBuf>,
}

#[derive(Debug, Eq, PartialEq)]
struct Item {
    path: PathBuf,
    bytes: u64,
    modified: SystemTime,
    kind: ItemKind,
}

#[derive(Debug, Eq, PartialEq)]
enum ItemKind {
    File,
    TerminalSession,
    EmptyDirectory,
}

fn inspect_error(path: &Path, error: impl std::fmt::Display) -> String {
    format!(
        "maru_layout_inspect_failed: {}: {error}. Check permissions and retry doctor",
        path.display()
    )
}

fn classify(root: MaruRoot, relative: &str) -> Option<&'static MaruLayoutEntry> {
    MARU_LAYOUT
        .iter()
        .filter(|entry| {
            entry.root == root && {
                if let Some(prefix) = entry.name.strip_suffix('*') {
                    relative.starts_with(prefix)
                } else {
                    relative == entry.name
                        || relative
                            .strip_prefix(entry.name)
                            .is_some_and(|suffix| suffix.starts_with('/'))
                }
            }
        })
        .max_by_key(|entry| entry.name.len())
}

fn class_name(class: MaruClass) -> &'static str {
    match class {
        MaruClass::Config => "config",
        MaruClass::Record => "record",
        MaruClass::Cache => "cache",
        MaruClass::Safety => "safety",
        MaruClass::Runtime => "runtime",
        MaruClass::Legacy => "legacy",
    }
}

fn plain_dir(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => Ok(true),
        Ok(_) => Err(inspect_error(path, "expected a regular directory")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(inspect_error(path, error)),
    }
}

fn layout_roots(workspace: &Path, home: &Path) -> Result<Vec<(MaruRoot, PathBuf)>, String> {
    let mut result = Vec::new();
    for (root, path) in [
        (MaruRoot::Workspace, workspace.join(".maru")),
        (MaruRoot::Home, home.to_path_buf()),
    ] {
        if plain_dir(&path)? {
            result.push((
                root,
                path.canonicalize()
                    .map_err(|error| inspect_error(&path, error))?,
            ));
        }
    }
    if result.len() == 2 && result[0].1 == result[1].1 {
        // Doctor can run from home without treating it as a second workspace.
        result.remove(0);
    }
    if result.len() == 2
        && (result[0].1.starts_with(&result[1].1) || result[1].1.starts_with(&result[0].1))
    {
        return Err(
            "maru_layout_roots_overlap: choose a workspace outside Maru home and retry doctor"
                .into(),
        );
    }
    Ok(result)
}

pub(crate) fn lock_terminal_runtime(maru: &Path) -> Result<fs::File, String> {
    let mut dir = maru.to_path_buf();
    for component in [None, Some("runtime"), Some("terminal")] {
        if let Some(component) = component {
            dir.push(component);
        }
        if !plain_dir(&dir)? {
            match fs::create_dir(&dir) {
                Ok(()) => {}
                Err(error)
                    if error.kind() == std::io::ErrorKind::AlreadyExists && plain_dir(&dir)? => {}
                Err(error) => return Err(inspect_error(&dir, error)),
            }
        }
    }
    let path = dir.join(".retention.lock");
    if fs::symlink_metadata(&path).is_ok_and(|metadata| !metadata.is_file()) {
        return Err(inspect_error(
            &path,
            "expected a regular terminal retention lock",
        ));
    }
    let lock = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|error| inspect_error(&path, error))?;
    lock.lock().map_err(|error| inspect_error(&path, error))?;
    Ok(lock)
}

fn file_item(path: &Path) -> Result<Option<Item>, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(Some(Item {
            path: path.to_path_buf(),
            bytes: meta.len(),
            modified: meta.modified().unwrap_or(UNIX_EPOCH),
            kind: ItemKind::File,
        })),
        Ok(_) => Ok(None),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(inspect_error(path, error)),
    }
}

fn terminal_item(path: &Path) -> Result<Option<Item>, String> {
    // A managed terminal session contains one event stream. Leave unknown
    // session directories and linked data for the person to inspect.
    if !path
        .file_name()
        .and_then(|name| name.to_str())
        .is_some_and(crate::terminal_hooks::is_runtime_session_name)
    {
        return Ok(None);
    }
    if !plain_dir(path)? {
        return Ok(None);
    }
    let mut entries = fs::read_dir(path).map_err(|error| inspect_error(path, error))?;
    let Some(entry) = entries
        .next()
        .transpose()
        .map_err(|error| inspect_error(path, error))?
    else {
        return Ok(None);
    };
    if entry.file_name() != "events.jsonl" || entries.next().is_some() {
        return Ok(None);
    }
    Ok(file_item(&entry.path())?.map(|file| Item {
        path: path.to_path_buf(),
        kind: ItemKind::TerminalSession,
        ..file
    }))
}

fn cap_items(dir: &Path, name: &str) -> Result<Vec<Item>, String> {
    let sessions = name == "runtime/terminal";
    if !plain_dir(dir)? {
        return Ok(Vec::new());
    }
    let mut items = Vec::new();
    let depth = if sessions || name == "recovery" {
        1
    } else {
        usize::MAX
    };
    for entry in WalkDir::new(dir)
        .follow_root_links(false)
        .follow_links(false)
        .min_depth(1)
        .max_depth(depth)
    {
        let entry = entry.map_err(|error| inspect_error(dir, error))?;
        let candidate = if sessions && entry.depth() == 1 && entry.file_type().is_dir() {
            terminal_item(entry.path())?
        } else if !sessions
            && entry.file_type().is_file()
            && (name != "recovery"
                || entry
                    .file_name()
                    .to_str()
                    .is_some_and(super::is_recovery_file_name))
        {
            file_item(entry.path())?
        } else {
            None
        };
        items.extend(candidate);
    }
    let task_trash = dir.join("tasks");
    let timestamp = |item: &Item| {
        if name == "trash" && item.path.parent() == Some(task_trash.as_path()) {
            crate::today_lifecycle::task_trash_time(&item.path).unwrap_or(item.modified)
        } else {
            item.modified
        }
    };
    if name == "recovery" {
        items.sort_by(|a, b| a.path.cmp(&b.path));
    } else {
        items.sort_by_cached_key(|item| (timestamp(item), item.path.clone()));
    }
    Ok(items)
}

fn excess_items(items: Vec<Item>, cap: MaruCap, protected: Option<&Path>) -> Vec<Item> {
    let is_protected = |item: &Item| protected.is_some_and(|path| path.starts_with(&item.path));
    let (mut excess, remaining): (Vec<_>, Vec<_>) = items
        .into_iter()
        .partition(|item| item.bytes > cap.bytes_per_file as u64 && !is_protected(item));
    let mut count = remaining.len();
    let mut bytes = remaining
        .iter()
        .fold(0_u64, |sum, item| sum.saturating_add(item.bytes));
    for item in remaining {
        let over = count > cap.files || cap.total_bytes.is_some_and(|limit| bytes > limit);
        if over && !is_protected(&item) {
            count -= 1;
            bytes = bytes.saturating_sub(item.bytes);
            excess.push(item);
        }
    }
    excess
}

fn remove_item(item: &Item) -> Result<bool, String> {
    let parent = item
        .path
        .parent()
        .ok_or("maru_layout_invalid_target: inspect the prune plan and retry")?;
    let pin = PathTransactionParent::capture(parent)?;
    let current = match item.kind {
        ItemKind::File => file_item(&item.path)?,
        ItemKind::TerminalSession => terminal_item(&item.path)?,
        ItemKind::EmptyDirectory => empty_directory_item(&item.path)?,
    };
    if current.as_ref() != Some(item) {
        return Ok(false);
    }
    pin.revalidate()?;
    match item.kind {
        ItemKind::File => {
            fs::remove_file(&item.path).map_err(|error| inspect_error(&item.path, error))?
        }
        ItemKind::TerminalSession => {
            let session = PathTransactionParent::capture(&item.path)?;
            if terminal_item(&item.path)?.as_ref() != Some(item) {
                return Ok(false);
            }
            session.revalidate()?;
            // The known stream is the only removable content. Never recurse
            // into a session that could contain user-created data.
            fs::remove_file(item.path.join("events.jsonl"))
                .map_err(|error| inspect_error(&item.path, error))?;
            remove_empty(&item.path)?;
        }
        ItemKind::EmptyDirectory => return remove_empty(&item.path),
    }
    Ok(true)
}

fn remove_empty(path: &Path) -> Result<bool, String> {
    match fs::remove_dir(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::DirectoryNotEmpty => Ok(false),
        Err(error) => Err(inspect_error(path, error)),
    }
}

fn empty_directory_item(path: &Path) -> Result<Option<Item>, String> {
    if !plain_dir(path)? {
        return Ok(None);
    }
    if fs::read_dir(path)
        .map_err(|error| inspect_error(path, error))?
        .next()
        .is_some()
    {
        return Ok(None);
    }
    let metadata = fs::symlink_metadata(path).map_err(|error| inspect_error(path, error))?;
    Ok(metadata.is_dir().then(|| Item {
        path: path.to_path_buf(),
        bytes: 0,
        modified: metadata.modified().unwrap_or(UNIX_EPOCH),
        kind: ItemKind::EmptyDirectory,
    }))
}

fn cap_for(root: MaruRoot, name: &str) -> Option<MaruCap> {
    MARU_LAYOUT
        .iter()
        .find(|entry| entry.root == root && entry.name == name)?
        .cap
}

pub(crate) fn check_cap_write(root: MaruRoot, name: &str, bytes: u64) -> Result<(), String> {
    let cap = cap_for(root, name).ok_or("maru_layout_cap_missing: update Maru before retrying")?;
    if bytes > cap.bytes_per_file as u64 || cap.total_bytes.is_some_and(|limit| bytes > limit) {
        return Err(format!("maru_layout_item_too_large: {name} item exceeds its retention budget. Reduce its size and retry"));
    }
    Ok(())
}

/// Existing writers call this while holding their storage admission.
pub(crate) fn maintain_layout_cap(maru: &Path, root: MaruRoot, name: &str, protected: &Path) {
    let result = (|| -> Result<(), String> {
        let cap =
            cap_for(root, name).ok_or("maru_layout_cap_missing: update Maru before retrying")?;
        let dir = contained_directory(maru, name)?;
        for item in excess_items(cap_items(&dir, name)?, cap, Some(protected)) {
            remove_item(&item)?;
        }
        Ok(())
    })();
    if let Err(error) = result {
        eprintln!(
            "[maru-layout] {}. Inspect with maru doctor",
            error.replace(['\r', '\n'], " ")
        );
    }
}

// Reject aliases at any managed component before considering deletion targets.
fn contained_directory(maru: &Path, name: &str) -> Result<PathBuf, String> {
    plain_dir(maru)?;
    let mut path = maru.to_path_buf();
    for component in name.split('/') {
        path.push(component);
        plain_dir(&path)?;
    }
    Ok(path)
}

fn migrated_schedules(maru: &Path) -> Result<Option<Item>, String> {
    let Some(source) = file_item(&maru.join("schedules.json"))? else {
        return Ok(None);
    };
    let Some(archive) = file_item(&maru.join("schedules.json.migrated"))? else {
        return Ok(None);
    };
    if source.bytes != archive.bytes || source.bytes > 8 * 1024 * 1024 {
        return Ok(None);
    }
    let read = |path: &Path| fs::read(path).map_err(|error| inspect_error(path, error));
    Ok((read(&source.path)? == read(&archive.path)?).then_some(source))
}

fn inspect(workspace: &Path, home: &Path) -> Result<(LayoutReport, Vec<Item>), String> {
    let mut report = LayoutReport::default();
    for class in [
        MaruClass::Config,
        MaruClass::Record,
        MaruClass::Cache,
        MaruClass::Safety,
        MaruClass::Runtime,
        MaruClass::Legacy,
    ] {
        report.bytes_by_class.insert(class_name(class), 0);
    }
    let mut candidates = Vec::new();
    for (root, maru) in layout_roots(workspace, home)? {
        let mut entries = WalkDir::new(&maru)
            .follow_root_links(false)
            .follow_links(false)
            .min_depth(1)
            .into_iter();
        while let Some(entry) = entries.next() {
            let entry = entry.map_err(|error| inspect_error(&maru, error))?;
            let relative = entry
                .path()
                .strip_prefix(&maru)
                .map_err(|error| inspect_error(&maru, error))?;
            let label = relative.to_string_lossy().replace('\\', "/");
            let Some(classification) = classify(root, &label) else {
                if entry.depth() == 1 {
                    report.undeclared.push(entry.path().to_path_buf());
                    if entry.file_type().is_dir() {
                        entries.skip_current_dir();
                    }
                }
                continue;
            };
            if entry.file_type().is_file() {
                let bytes = entry
                    .metadata()
                    .map_err(|error| inspect_error(entry.path(), error))?
                    .len();
                let sum = report
                    .bytes_by_class
                    .entry(class_name(classification.class))
                    .or_default();
                *sum = sum.saturating_add(bytes);
                if root == MaruRoot::Workspace && classification.name == "runs" {
                    report.runs_bytes = report.runs_bytes.saturating_add(bytes);
                }
            }
        }
        for entry in MARU_LAYOUT.iter().filter(|entry| entry.root == root) {
            if let Some(cap) = entry.cap {
                let dir = contained_directory(&maru, entry.name)?;
                let extra = excess_items(cap_items(&dir, entry.name)?, cap, None);
                if !extra.is_empty() {
                    report.over_cap.push(dir);
                    if matches!(entry.class, MaruClass::Safety | MaruClass::Runtime) {
                        candidates.extend(extra);
                    }
                }
            }
        }
        if root == MaruRoot::Workspace {
            report.ignore_problem = match super::read_gitignore(&maru.join(".gitignore")) {
                Ok(existing) => match super::gitignore_content(existing.as_deref().unwrap_or_default()) {
                    Ok(expected) if existing.as_deref() == Some(expected.as_str()) => None,
                    Ok(_) => Some("Managed .maru/.gitignore needs refresh. Check its permissions and reopen the workspace".into()),
                    Err(error) => Some(error),
                },
                Err(error) => Some(error),
            };
            if file_item(&maru.join("scratchpad-migration-v1.json"))?.is_some() {
                if let Some(memos) = empty_directory_item(&maru.join("memos"))? {
                    report.migrated_legacy.push(memos.path.clone());
                    candidates.push(memos);
                }
            }
            if let Some(legacy) = migrated_schedules(&maru)? {
                report.migrated_legacy.push(legacy.path.clone());
                candidates.push(legacy);
            }
            let cache = contained_directory(&maru, "cache")?;
            if plain_dir(&cache)? {
                for name in DEAD_INDEXES {
                    if let Some(item) = file_item(&maru.join(name))? {
                        report.migrated_legacy.push(item.path.clone());
                        candidates.push(item);
                    }
                }
            }
        }
    }
    report.undeclared.sort();
    report.over_cap.sort();
    report.migrated_legacy.sort();
    candidates.sort_by(|a, b| a.path.cmp(&b.path));
    Ok((report, candidates))
}

pub(crate) fn layout_report(workspace: &Path, home: &Path) -> Result<LayoutReport, String> {
    inspect(workspace, home).map(|(report, _)| report)
}

pub(crate) fn prune_layout(
    workspace: &Path,
    home: &Path,
    apply: bool,
) -> Result<LayoutPruneReport, String> {
    let (_, preview) = inspect(workspace, home)?;
    if !apply || preview.is_empty() {
        return Ok(LayoutPruneReport {
            applied: apply,
            paths: preview.into_iter().map(|item| item.path).collect(),
        });
    }
    let roots = layout_roots(workspace, home)?;
    let admission = PathTransactionRequest::new(roots.iter().map(|(_, path)| path.clone()))?
        .with_workspace_registry()?;
    with_path_transactions(admission, |lease| {
        lease.ensure_workspace_registry()?;
        lease.before_effect()?;
        if roots.iter().any(|(root, dir)| {
            *root == MaruRoot::Workspace && preview.iter().any(|item| item.path.starts_with(dir))
        }) {
            crate::vault_list::assert_maru_can_write(
                &workspace.to_string_lossy(),
                crate::vault_list::WorkspaceWriteAction::Delete,
            )?;
        }
        let _terminal_lock = roots
            .iter()
            .find(|(root, dir)| {
                *root == MaruRoot::Home
                    && preview
                        .iter()
                        .any(|item| item.path.starts_with(dir.join("runtime/terminal")))
            })
            .map(|(_, dir)| lock_terminal_runtime(dir))
            .transpose()?;
        if layout_roots(workspace, home)? != roots {
            return Err(
                "maru_layout_roots_changed: inspect the workspace and retry doctor --prune".into(),
            );
        }
        let (_, current) = inspect(workspace, home)?;
        let mut paths = Vec::new();
        for item in preview {
            if current.iter().any(|latest| latest == &item) {
                lease.ensure_covered([item.path.clone()])?;
                if remove_item(&item)? {
                    paths.push(item.path);
                }
            }
        }
        Ok(LayoutPruneReport {
            applied: true,
            paths,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_file(root: &Path, name: &str, content: &[u8]) -> PathBuf {
        let path = root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, content).unwrap();
        path
    }

    #[test]
    fn maru_layout_prune_reports_then_removes_only_eligible_items() {
        let _sandbox = crate::atomic_file::phase08_06::Home::new();
        let fixture = tempfile::tempdir().unwrap();
        let base = fixture.path().canonicalize().unwrap();
        let workspace = base.join("workspace");
        let maru = workspace.join(".maru");
        let home = base.join("home").join(".maru");
        let config = fixture_file(&maru, "jobs.json", b"person config");
        let run = fixture_file(&maru, "runs/keep.json", b"run history");
        let cursor = fixture_file(&maru, "cache/kakao-relay-cursor.json", b"relay cursor");
        let current = fixture_file(&maru, "cache/workspace-index-v4.json", b"live cache");
        let unknown = fixture_file(&maru, "unregistered/keep", b"unknown");
        let legacy = fixture_file(&maru, "schedules.json", b"archived source");
        let archive = fixture_file(&maru, "schedules.json.migrated", b"archived source");
        let dead = fixture_file(&maru, DEAD_INDEXES[0], b"old cache");
        let old_memos = maru.join("memos");
        fs::create_dir_all(&old_memos).unwrap();
        fixture_file(
            &maru,
            "scratchpad-migration-v1.json",
            b"{\"migrated\":[],\"skipped\":[]}",
        );
        fixture_file(&home, "state/keep", b"user state");

        let cap = cap_for(MaruRoot::Workspace, "versions").unwrap();
        for index in 0..=cap.files {
            fixture_file(&maru, &format!("versions/{index:04}.md"), b"snapshot");
        }
        let report = layout_report(&workspace, &home).unwrap();
        assert_eq!(report.undeclared, [unknown.parent().unwrap().to_path_buf()]);
        assert_eq!(report.over_cap, [maru.join("versions")]);
        assert_eq!(
            report.migrated_legacy,
            [dead.clone(), old_memos.clone(), legacy.clone()]
        );
        assert!(report.bytes_by_class["record"] >= 22);
        assert_eq!(report.runs_bytes, b"run history".len() as u64);
        assert!(report.bytes_by_class["config"] > 0);

        let preview = prune_layout(&workspace, &home, false).unwrap();
        assert!(!preview.applied);
        assert!(preview.paths.contains(&old_memos));
        assert!(preview.paths.contains(&dead));
        assert!(preview.paths.contains(&legacy));
        assert_eq!(preview.paths.len(), 4);
        assert!(preview.paths.iter().all(|path| path.exists()));

        let apply = prune_layout(&workspace, &home, true).unwrap();
        assert!(apply.applied);
        assert_eq!(apply.paths, preview.paths);
        assert!(apply.paths.iter().all(|path| !path.exists()));
        for path in [config, run, cursor, current, unknown, archive] {
            assert!(path.is_file(), "pruned {}", path.display());
        }
    }

    #[test]
    fn maru_layout_writer_caps_keep_the_newest_workspace_files_and_terminal_session() {
        let fixture = tempfile::tempdir().unwrap();
        let maru = fixture.path();
        for (root, name) in [
            (MaruRoot::Workspace, "versions"),
            (MaruRoot::Workspace, "trash"),
            (MaruRoot::Home, "runtime/terminal"),
        ] {
            let sessions = root == MaruRoot::Home;
            let cap = cap_for(root, name).unwrap();
            let dir = maru.join(name);
            let filename = |index| {
                if sessions {
                    format!("term-{index:04}/events.jsonl")
                } else {
                    format!("{index:04}.md")
                }
            };
            for index in 0..cap.files {
                fixture_file(&dir, &filename(index), b"old");
            }
            let newest = fixture_file(&dir, &filename(cap.files), b"new");
            maintain_layout_cap(maru, root, name, &newest);
            assert_eq!(cap_items(&dir, name).unwrap().len(), cap.files);
            assert_eq!(fs::read(&newest).unwrap(), b"new");
            assert!(check_cap_write(root, name, cap.total_bytes.unwrap() + 1).is_err());
        }
    }

    #[test]
    fn maru_layout_recovery_uses_the_writer_filename_allowlist() {
        let fixture = tempfile::tempdir().unwrap();
        let recovery = fixture.path();
        fixture_file(recovery, "notes.txt", b"person content");
        let generated = fixture_file(recovery, "20261204-123000-draft-a.txt", b"recovery");
        let items = cap_items(recovery, "recovery").unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].path, generated);
    }

    #[test]
    fn maru_layout_byte_budget_expires_the_oldest_item() {
        let item = |name: &str, bytes: u64, seconds: u64| Item {
            path: PathBuf::from(name),
            bytes,
            modified: UNIX_EPOCH + std::time::Duration::from_secs(seconds),
            kind: ItemKind::File,
        };
        let items = vec![
            item("oldest", 4, 1),
            item("recent", 4, 2),
            item("newest", 4, 3),
        ];
        let limit = MaruCap {
            files: 10,
            bytes_per_file: 8,
            total_bytes: Some(8),
        };
        let removed = excess_items(items, limit, Some(Path::new("newest")));
        assert_eq!(removed, [item("oldest", 4, 1)]);
    }

    #[test]
    fn maru_layout_does_not_prune_unmigrated_or_unrelated_legacy_content() {
        let fixture = tempfile::tempdir().unwrap();
        let workspace = fixture.path();
        let maru = workspace.join(".maru");
        let memo = fixture_file(&maru, "memos/retained.md", b"not migrated");
        let settings = fixture_file(&maru, "settings.json", b"legacy settings");
        fixture_file(
            &maru,
            "scratchpad-migration-v1.json",
            b"{\"skipped\":[\"retained.md\"]}",
        );
        fixture_file(&maru, "schedules.json", b"source");
        fixture_file(&maru, "schedules.json.migrated", b"other archived source");
        assert!(
            prune_layout(workspace, &workspace.join("unused-home"), false)
                .unwrap()
                .paths
                .is_empty()
        );
        assert!(memo.exists() && settings.exists());
    }
}
