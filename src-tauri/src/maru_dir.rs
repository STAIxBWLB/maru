// `.maru/` is maru's per-workspace home inside a vault root. It
// already housed `versions` (snapshots created by `create_version`);
// this module owns workspace-local state and catalogs. User/global
// preferences live outside workspaces at `~/.maru/settings.json`.
//
use crate::atomic_file::{
    with_path_transactions, write_atomic, write_atomic_checked, write_atomic_create,
    PathTransactionLease, PathTransactionRequest,
};
use crate::paths::{ensure_within, native_e2e_dir_override, require_absolute, NATIVE_E2E_HOME_VAR};
use crate::vault::{parse_frontmatter, title_from_content};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value as JsonValue};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

pub(crate) mod layout_maintenance;

const MARU_DIR: &str = ".maru";
const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MaruRoot {
    Workspace,
    Home,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum MaruClass {
    Config,
    Record,
    Cache,
    Safety,
    Runtime,
    Legacy,
}

#[derive(Clone, Copy, Debug)]
pub struct MaruCap {
    pub files: usize,
    pub bytes_per_file: usize,
    pub total_bytes: Option<u64>,
}

#[derive(Clone, Copy, Debug)]
pub struct MaruLayoutEntry {
    pub name: &'static str,
    pub root: MaruRoot,
    pub class: MaruClass,
    #[allow(dead_code)] // Layout ownership metadata.
    pub owner: &'static str,
    pub cap: Option<MaruCap>,
    #[allow(dead_code)] // Layout ownership metadata.
    pub person_edited: bool,
}

macro_rules! layout {
    ($name:literal, $root:ident, $class:ident, $owner:literal, $person:literal $(, $cap:expr)?) => {
        MaruLayoutEntry {
            name: $name,
            root: MaruRoot::$root,
            class: MaruClass::$class,
            owner: $owner,
            cap: layout!(@cap $($cap)?),
            person_edited: $person,
        }
    };
    (@cap) => { None };
    (@cap $cap:expr) => { Some($cap) };
}

/// Storage ownership and classification. Nested rows refine their parent's class.
/// A trailing wildcard denotes a generated entry-name prefix.
pub const MARU_LAYOUT: &[MaruLayoutEntry] = &[
    layout!("bu-config.yaml", Workspace, Config, "ops_catalog", true),
    layout!("diagram-patterns", Workspace, Config, "diagram", true),
    layout!("inbox.json", Workspace, Config, "inbox_settings", true),
    layout!("jobs.json", Workspace, Config, "jobs", true),
    layout!("mcp.json", Workspace, Config, "maru_dir", true),
    layout!("projects.json", Workspace, Config, "maru_dir", true),
    layout!("rules", Workspace, Config, "maru_dir", true),
    layout!("templates", Workspace, Config, "maru_dir", true),
    layout!(".gitignore", Workspace, Config, "maru_dir", true),
    layout!("binder", Workspace, Record, "evidence_binder", false),
    layout!("drafts", Workspace, Record, "drafts", false),
    layout!("gap-log.jsonl", Workspace, Record, "gap", false),
    layout!("jobs-state", Workspace, Record, "jobs", false),
    layout!("meetings", Workspace, Record, "meeting_sources", false),
    layout!("meetings-log.md", Workspace, Record, "meetings", false),
    layout!("runs", Workspace, Record, "agent_host", false),
    layout!("studio", Workspace, Record, "studio", false),
    layout!(
        "task-completion",
        Workspace,
        Record,
        "task_completion",
        false
    ),
    layout!(
        "task-execution",
        Workspace,
        Record,
        "task_execution_claims",
        false
    ),
    layout!("tasks-log.md", Workspace, Record, "tasks", false),
    layout!("today", Workspace, Record, "today_store", false),
    layout!("usage", Workspace, Record, "usage_log", false),
    layout!("workspace-state.json", Workspace, Record, "maru_dir", false),
    layout!("workspace.json", Workspace, Record, "maru_dir", false),
    layout!("cache", Workspace, Cache, "vault", false),
    layout!(
        "cache/kakao-relay-cursor.json",
        Workspace,
        Record,
        "kakao_relay",
        false
    ),
    layout!("e2e-runs", Workspace, Cache, "e2e_flow", false),
    layout!("kg-cache", Workspace, Cache, "kg_refs", false),
    layout!("studio/filled", Workspace, Cache, "studio", false),
    layout!("backups", Workspace, Safety, "maru_dir", false),
    layout!("diagrams", Workspace, Safety, "diagram", false),
    layout!(
        "recovery",
        Workspace,
        Safety,
        "maru_dir",
        false,
        MaruCap {
            files: RECOVERY_MAX_FILES,
            bytes_per_file: RECOVERY_MAX_BYTES,
            total_bytes: None
        }
    ),
    layout!("rename-txn", Workspace, Safety, "workspace_files", false),
    layout!("stash", Workspace, Safety, "shelf", false),
    layout!(
        "trash",
        Workspace,
        Safety,
        "today_lifecycle",
        false,
        MaruCap {
            files: 500,
            bytes_per_file: 512 * 1024 * 1024,
            total_bytes: Some(512 * 1024 * 1024)
        }
    ),
    layout!(
        "versions",
        Workspace,
        Safety,
        "document",
        false,
        MaruCap {
            files: 1_000,
            bytes_per_file: 1024 * 1024 * 1024,
            total_bytes: Some(1024 * 1024 * 1024)
        }
    ),
    layout!(
        "scratchpad-migration-staging-*",
        Workspace,
        Safety,
        "scratchpad",
        false
    ),
    layout!("atask.lock", Workspace, Runtime, "atask_lock", false),
    layout!(
        "today/outbox/send.lock",
        Workspace,
        Runtime,
        "today_outbox",
        false
    ),
    layout!(
        "task-execution/locks",
        Workspace,
        Runtime,
        "task_execution_claims",
        false
    ),
    layout!(
        "cache/workspace-index-v2.json",
        Workspace,
        Legacy,
        "vault",
        false
    ),
    layout!(
        "cache/workspace-index-v3.json",
        Workspace,
        Legacy,
        "vault",
        false
    ),
    layout!("memos", Workspace, Legacy, "scratchpad", true),
    layout!("schedules.json", Workspace, Legacy, "scheduler", true),
    layout!(
        "schedules.json.migrated",
        Workspace,
        Legacy,
        "scheduler",
        false
    ),
    layout!(
        "scratchpad-migration-v1.json",
        Workspace,
        Legacy,
        "scratchpad",
        false
    ),
    layout!("secrets", Workspace, Record, "secrets", true),
    layout!("settings.json", Workspace, Legacy, "maru_dir", true),
    layout!("skills.json", Workspace, Legacy, "maru_dir", false),
    layout!("agents.json", Home, Config, "agents", true),
    layout!("settings.json", Home, Config, "maru_dir", true),
    layout!("sites.json", Home, Config, "sites", true),
    layout!("approvals", Home, Record, "approval", false),
    layout!("state", Home, Record, "mission_state", false),
    layout!("telegram", Home, Record, "telegram_io", false),
    layout!("sample-workspace", Home, Cache, "vault", false),
    layout!("runtime", Home, Runtime, "terminal_hooks", false),
    layout!(
        "runtime/terminal",
        Home,
        Runtime,
        "terminal_hooks",
        false,
        MaruCap {
            files: 500,
            bytes_per_file: 64 * 1024 * 1024,
            total_bytes: Some(64 * 1024 * 1024)
        }
    ),
    layout!("env", Home, Legacy, "skill_host", false),
    layout!("skills", Home, Legacy, "maru_dir", true),
    layout!(
        "duplicate-admission",
        Workspace,
        Runtime,
        "workspace_files",
        false
    ),
    layout!(
        "trash-admission",
        Workspace,
        Runtime,
        "workspace_files",
        false
    ),
    layout!("queue", Workspace, Legacy, "ops_catalog", false),
];

const GLOBAL_SETTINGS_PATHS: &[&[&str]] = &[
    &["ui", "activeAppMode"],
    &["ui", "workspaceLastUsedModes"],
    &["ui", "draftsTab"],
    &["ui", "activeWorkspaceVisibility"],
    &["ui", "editorViewMode"],
    &["ui", "editorPaneViewModes"],
    &["ui", "rightPaneTab"],
    &["ui", "explorerPaneMode"],
    &["ui", "documentBrowserMode"],
    &["ui", "documentLabelMode"],
    &["ui", "workspaceFileFilter"],
    &["ui", "filesBrowserMode"],
    &["ui", "filesSortKey"],
    &["ui", "documentSortKey"],
    &["ui", "documentSubmoduleScope"],
    &["ui", "scratchpadSortKey"],
    &["ui", "filesListAttributes"],
    &["ui", "fileQueueDefaultOperation"],
    &["ui", "themeMode"],
    &["ui", "accentColor"],
    &["ui", "layout"],
    &["terminal"],
    &["ai"],
    &["connectors"],
    &["comms"],
    &["meetings"],
    &["tasks"],
];

const WORKSPACE_STATE_PATHS: &[&[&str]] = &[
    &["ui", "binaryFileIncludePatterns"],
    &["ui", "documentViews"],
    &["ui", "favorites"],
    &["ui", "collapsedTreeFolders"],
    &["ui", "collapsedFileFolders"],
    &["ui", "inboxCollapsedSections"],
    &["ui", "documentTreeStateInitialized"],
    &["ui", "fileTreeStateInitialized"],
    &["scan"],
    &["inboxChannels"],
    &["composer"],
    &["diagram"],
    &["graph"],
];

const MARUIGNORE_DEFAULTS: &[&str] = &[
    "node_modules",
    ".venv",
    "dist",
    "build",
    "target",
    ".next",
    ".turbo",
    ".cache",
    ".maru/secrets",
    ".secrets",
    ".maru/cache",
    ".maru/studio",
    "_sys/env",
];

// ---------------------------------------------------------------------------
// Path helpers
// ---------------------------------------------------------------------------

fn normalize_work_path(input: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(input);
    if !path.exists() {
        return Err(format!("Work path does not exist: {input}"));
    }
    let canonical = path
        .canonicalize()
        .map_err(|err| format!("Cannot resolve work path: {err}"))?;
    if !canonical.is_dir() {
        return Err("Work path is not a directory".to_string());
    }
    Ok(canonical)
}

fn maru_path(work: &Path) -> PathBuf {
    work.join(MARU_DIR)
}

fn rules_dir(work: &Path) -> PathBuf {
    maru_path(work).join("rules")
}

fn templates_dir(work: &Path) -> PathBuf {
    maru_path(work).join("templates")
}

fn versions_dir(work: &Path) -> PathBuf {
    maru_path(work).join("versions")
}

fn workspace_json_path(work: &Path) -> PathBuf {
    maru_path(work).join("workspace.json")
}

fn mcp_json_path(work: &Path) -> PathBuf {
    maru_path(work).join("mcp.json")
}

fn projects_json_path(work: &Path) -> PathBuf {
    maru_path(work).join("projects.json")
}

fn legacy_settings_json_path(work: &Path) -> PathBuf {
    maru_path(work).join("settings.json")
}

fn workspace_state_json_path(work: &Path) -> PathBuf {
    maru_path(work).join("workspace-state.json")
}

fn maruignore_path(work: &Path) -> PathBuf {
    work.join(".maruignore")
}

/// Shared admission for `.maru/` mutations. The `.maru` directory covers
/// workspace.json plus every skeleton file `ensure_maru_dir` may create and
/// `.maruignore` covers the `ensure_maruignore` write; the workspace-root
/// parent is pinned so remove/recreate while waiting fails revalidation.
fn maru_mutation_admission(
    work: &Path,
    extra: impl IntoIterator<Item = PathBuf>,
) -> Result<PathTransactionRequest, String> {
    let mut paths = vec![maru_path(work), maruignore_path(work)];
    paths.extend(extra);
    PathTransactionRequest::new(paths)?
        .require_parent(work)?
        .with_workspace_registry()
}

pub fn maru_home_dir() -> Result<PathBuf, String> {
    // Validate the final path even when a test provides a relative base.
    #[cfg(test)]
    let test_base = std::env::var_os("MARU_TEST_HOME").map(PathBuf::from);
    #[cfg(not(test))]
    let test_base: Option<PathBuf> = None;
    let base = match native_e2e_dir_override(NATIVE_E2E_HOME_VAR)? {
        Some(override_base) => override_base,
        None => test_base
            .or_else(dirs::home_dir)
            .ok_or_else(|| "Could not determine home directory for ~/.maru".to_string())?,
    };
    require_absolute(base.join(".maru"))
}

#[cfg(test)]
fn global_settings_json_path_for_home(home: &Path) -> PathBuf {
    home.join(".maru").join("settings.json")
}

fn global_settings_json_path() -> Result<PathBuf, String> {
    Ok(maru_home_dir()?.join("settings.json"))
}

/// Reject `name` values that try to escape `.maru/<sub>/`. We accept
/// only a leaf file name (no slashes, no `..`). Callers append `.md` so
/// the input is the bare stem.
fn validate_leaf_name(name: &str) -> Result<(), String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Err("Name is required".to_string());
    }
    if trimmed.contains('/')
        || trimmed.contains('\\')
        || trimmed.contains("..")
        || trimmed.starts_with('.')
    {
        return Err(format!("Invalid name: {name}"));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Bootstrap
// ---------------------------------------------------------------------------

/// Idempotently set up `<work>/.maru/` with skeleton files. Re-running
/// on an already-bootstrapped workspace is a no-op except for any
/// missing files (which are created with their defaults). Existing user
/// content is never overwritten.
pub fn ensure_maru_dir(work: &Path) -> Result<PathBuf, String> {
    // M0 rename: adopt a pre-existing `.anchor/` (rename + compat symlink)
    // before creating a fresh `.maru/` skeleton — otherwise the legacy dir
    // with the user's versions/secrets would be silently orphaned.
    crate::maru_migration::migrate_workspace(work);
    let dir = maru_path(work);
    fs::create_dir_all(&dir).map_err(|err| format!("Cannot create .maru: {err}"))?;
    fs::create_dir_all(rules_dir(work))
        .map_err(|err| format!("Cannot create .maru/rules: {err}"))?;
    fs::create_dir_all(templates_dir(work))
        .map_err(|err| format!("Cannot create .maru/templates: {err}"))?;
    fs::create_dir_all(versions_dir(work))
        .map_err(|err| format!("Cannot create .maru/versions: {err}"))?;

    if !workspace_json_path(work).exists() {
        let now = Utc::now().to_rfc3339();
        let initial = MaruWorkspaceMeta {
            version: SCHEMA_VERSION,
            work_path: work.to_string_lossy().to_string(),
            paired_vault_path: None,
            owner_name: None,
            locale: None,
            last_active_mode: None,
            created_at: now.clone(),
            updated_at: now,
        };
        write_workspace(work, &initial)?;
    } else {
        // Touch read+write to verify file is parseable; if not, leave it
        // alone — surfaces a clear error to the caller next time they ask
        // for it rather than silently overwriting potential user edits.
        let _ = read_workspace_internal(work)?;
    }

    if !mcp_json_path(work).exists() {
        write_json_pretty(
            &mcp_json_path(work),
            &json!({ "version": SCHEMA_VERSION, "servers": {} }),
        )?;
    }
    if !projects_json_path(work).exists() {
        write_json_pretty(
            &projects_json_path(work),
            &json!({ "version": SCHEMA_VERSION, "categories": [] }),
        )?;
    }
    ensure_maruignore(work)?;
    if let Err(error) = ensure_gitignore(work, &dir) {
        eprintln!("[maru-dir] {}", error.replace(['\r', '\n'], " "));
    }
    Ok(dir)
}

const GITIGNORE_START: &str = "# BEGIN MARU MANAGED IGNORE";
const GITIGNORE_END: &str = "# END MARU MANAGED IGNORE";

fn gitignore_content(existing: &str) -> Result<String, String> {
    let mut block = format!("{GITIGNORE_START}\n/*\n");
    for entry in MARU_LAYOUT {
        if entry.root == MaruRoot::Workspace
            && (entry.class == MaruClass::Config
                || matches!(entry.name, "tasks-log.md" | "meetings-log.md"))
        {
            block.push_str(&format!("!/{}\n", entry.name));
        }
    }
    block.push_str(GITIGNORE_END);
    block.push('\n');

    let mut offset = 0;
    let mut start = None;
    let mut end = None;
    for line in existing.split_inclusive('\n') {
        let marker = line.trim_end_matches(['\r', '\n']);
        match marker {
            GITIGNORE_START if start.is_none() && end.is_none() => start = Some(offset),
            GITIGNORE_END if start.is_some() && end.is_none() => end = Some(offset + line.len()),
            GITIGNORE_START | GITIGNORE_END => return Err(
                "maru_gitignore_markers_invalid: repair the managed markers in .maru/.gitignore and reopen the workspace".into()
            ),
            _ => {}
        }
        offset += line.len();
    }
    match (start, end) {
        (Some(start), Some(end)) => Ok(format!("{}{block}{}", &existing[..start], &existing[end..])),
        (None, None) => {
            let separator = if existing.is_empty() || existing.ends_with('\n') { "" } else { "\n" };
            Ok(format!("{existing}{separator}{block}"))
        }
        _ => Err("maru_gitignore_markers_invalid: restore the closing managed marker in .maru/.gitignore and reopen the workspace".into()),
    }
}

fn read_gitignore(path: &Path) -> Result<Option<String>, String> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_file() => fs::read_to_string(path).map(Some)
            .map_err(|error| format!("maru_gitignore_read_failed: {error}; check .maru/.gitignore and reopen the workspace")),
        Ok(_) => Err("maru_gitignore_not_regular: replace .maru/.gitignore with a regular file and reopen the workspace".into()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("maru_gitignore_inspect_failed: {error}; check .maru/.gitignore permissions")),
    }
}

fn ensure_gitignore(work: &Path, dir: &Path) -> Result<(), String> {
    let physical_work = work
        .canonicalize()
        .map_err(|error| format!("maru_gitignore_root_failed: {error}; reopen the workspace"))?;
    let physical_dir = dir
        .canonicalize()
        .map_err(|error| format!("maru_gitignore_root_failed: {error}; reopen the workspace"))?;
    if physical_dir == physical_work || !physical_dir.starts_with(&physical_work) {
        return Err("maru_gitignore_root_outside_workspace: move the .maru directory inside the workspace before reopening it".into());
    }
    let parent = crate::atomic_file::PathTransactionParent::capture(&physical_dir)?;
    let path = physical_dir.join(".gitignore");
    let existing = read_gitignore(&path)?;
    let content = gitignore_content(existing.as_deref().unwrap_or_default())?;
    if existing.as_deref() == Some(content.as_str()) {
        return Ok(());
    }
    write_atomic_checked(&path, content.as_bytes(), 0o666, || {
        parent.revalidate()?;
        if dir.canonicalize().ok().as_ref() != Some(&physical_dir) {
            return Err("maru_gitignore_root_changed: reopen the workspace and retry".to_string());
        }
        if read_gitignore(&path)? == existing {
            Ok(())
        } else {
            Err(
                "maru_gitignore_changed: .maru/.gitignore was edited during setup; reopen to retry"
                    .to_string(),
            )
        }
    })
}

/// Append the recommended ignore patterns to `<work>/.maruignore`,
/// creating the file if absent. Patterns already present are left as-is
/// — the function is idempotent and never reorders existing lines.
fn ensure_maruignore(work: &Path) -> Result<(), String> {
    let path = maruignore_path(work);
    let existing = if path.exists() {
        fs::read_to_string(&path).map_err(|err| format!("Cannot read .maruignore: {err}"))?
    } else {
        String::new()
    };
    let mut lines: Vec<String> = existing.lines().map(|l| l.to_string()).collect();
    let already: std::collections::HashSet<String> = lines
        .iter()
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect();
    let missing: Vec<&&str> = MARUIGNORE_DEFAULTS
        .iter()
        .filter(|pattern| !already.contains(**pattern))
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    if !lines.is_empty() && !lines.last().map(|l| l.is_empty()).unwrap_or(false) {
        lines.push(String::new());
    }
    if existing.is_empty() {
        lines.push("# maru: recommended ignore patterns (auto-added by maru)".to_string());
    } else {
        lines.push("# maru: added by maru".to_string());
    }
    for pattern in missing {
        lines.push((*pattern).to_string());
    }
    let mut content = lines.join("\n");
    if !content.ends_with('\n') {
        content.push('\n');
    }
    fs::write(&path, content).map_err(|err| format!("Cannot write .maruignore: {err}"))?;
    Ok(())
}

fn write_json_pretty(path: &Path, value: &JsonValue) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Cannot create {}: {err}", parent.display()))?;
    }
    let serialized =
        serde_json::to_string_pretty(value).map_err(|err| format!("Cannot serialize: {err}"))?;
    let mut content = serialized;
    content.push('\n');
    write_atomic(path, content.as_bytes())
}

fn read_json(path: &Path) -> Result<JsonValue, String> {
    let mut file =
        fs::File::open(path).map_err(|err| format!("Cannot open {}: {err}", path.display()))?;
    let mut buf = String::new();
    file.read_to_string(&mut buf)
        .map_err(|err| format!("Cannot read {}: {err}", path.display()))?;
    if buf.trim().is_empty() {
        return Ok(JsonValue::Null);
    }
    serde_json::from_str(&buf).map_err(|err| format!("Cannot parse {}: {err}", path.display()))
}

fn default_settings_json() -> JsonValue {
    // Keep the layout object separate so serde_json's recursive json! macro
    // stays below the compiler recursion limit as this schema grows.
    let layout = json!({
        "documentTypesPaneOpen": true,
        "documentsPaneOpen": true,
        "documentsPaneWidth": 340,
        "filesTreeOpen": true,
        "filesTreeWidth": 260,
        "filesPreviewOpen": true,
        "filesPreviewWidth": 440,
        "scratchpadListHeight": 218,
        "draftsListWidth": 340,
        "outlineOpen": true,
        "outlinePaneWidth": 280,
        "terminalOpen": false,
        "terminalHeight": 260,
        "terminalDock": "bottom",
        "terminalWidth": 640,
        "terminalMaximized": false,
        "toolPanelSurface": "terminal",
        "editorSplitOpen": false,
        "editorSplitRatio": 0.5,
        "terminalSplitOpen": false,
        "terminalSplitRatio": 0.5,
        "windowBounds": null,
        "windowMaximized": null
    });
    json!({
        "version": SCHEMA_VERSION,
        "ui": {
            "activeAppMode": "pkm",
            "workspaceLastUsedModes": {},
            "activeWorkspaceVisibility": "private",
            "editorViewMode": "source",
            "editorPaneViewModes": {
                "left": "source",
                "right": "source"
            },
            "rightPaneTab": "outline",
            "explorerPaneMode": "documents",
            "documentBrowserMode": "tree",
            "documentLabelMode": "title",
            "workspaceFileFilter": "all",
            "filesBrowserMode": "list",
            "filesSortKey": "name",
            "documentSortKey": "modifiedDesc",
            "scratchpadSortKey": "name",
            "filesListAttributes": ["parent", "kind", "modified", "size"],
            "binaryFileIncludePatterns": [
                "*.tgz",
                "*.gz",
                "*.zst",
                "*.ogg",
                "*.mp3",
                "*.wav",
                "*.flac",
                "*.mp4",
                "*.avi",
                "*.mov",
                "*.mkv",
                "*.srt",
                "*.png",
                "*.jpg",
                "*.jpeg",
                "*.heic",
                "*.ai",
                "*.key",
                "*.pdf",
                "*.hwp*",
                "*.doc",
                "*.docx",
                "*.ppt",
                "*.pptx",
                "*.ppsx",
                "*.pps",
                "*.xls*",
                "*.xlsx",
                "*.xlsm",
                "*.tsv",
                "*.html"
            ],
            "documentViews": [],
            "documentSubmoduleScope": {},
            "collapsedTreeFolders": [],
            "collapsedFileFolders": [],
            "documentTreeStateInitialized": false,
            "fileTreeStateInitialized": false,
            "fileQueueDefaultOperation": "copy",
            "themeMode": "system",
            "accentColor": "#2f5a3c",
            "layout": layout
        },
        "terminal": {
            "defaultPanelOpen": false,
            "lastHeight": 260,
            "theme": "dark",
            "autoLaunch": "shell",
            "launchers": {
                "claude": {
                    "enabled": true,
                    "label": "Claude Code"
                },
                "codex": {
                    "enabled": true,
                    "label": "Codex"
                },
                "kimi": {
                    "enabled": true,
                    "label": "Kimi"
                },
                "kiro": {
                    "enabled": true,
                    "label": "Kiro"
                },
                "shell": {
                    "enabled": true,
                    "label": "Shell"
                }
            },
            "injectActiveContext": true,
            "attachMentionStyle": "mention"
        },
        "ai": {
            "providers": {},
            "defaults": {}
        },
        "meetings": {
            "enabled": true,
            "root": "meetings",
            "filenameTemplate": "MM-DD {type} - {topic} - {detail}.md",
            "guides": {
                "quickStart": null,
                "glossary": null,
                "people": null,
                "tagStandards": null,
                "notesGuidelines": null
            },
            "hooks": {
                "autoTaskExtract": true,
                "autoVaultExtract": true,
                "autoVaultConnect": true,
                "appendVaultLog": true
            },
            "defaultTypes": ["회의", "상담", "강의", "워크숍", "발표"],
            "calendarStartHour": 8
        },
        "inboxChannels": {},
        "composer": {
            "lintDismissals": {}
        },
        "connectors": {}
    })
}

fn read_json_if_exists(path: &Path) -> Result<Option<JsonValue>, String> {
    if !path.exists() {
        return Ok(None);
    }
    read_json(path).map(Some)
}

fn merge_json(base: &mut JsonValue, overlay: &JsonValue) {
    match (base, overlay) {
        (JsonValue::Object(base_map), JsonValue::Object(overlay_map)) => {
            for (key, value) in overlay_map {
                match base_map.get_mut(key) {
                    Some(existing) => merge_json(existing, value),
                    None => {
                        base_map.insert(key.clone(), value.clone());
                    }
                }
            }
        }
        (base_slot, overlay_value) => {
            *base_slot = overlay_value.clone();
        }
    }
}

fn copy_path(source: &JsonValue, target: &mut JsonValue, path: &[&str]) {
    let pointer = format!("/{}", path.join("/"));
    if let Some(value) = source.pointer(&pointer) {
        insert_path(target, path, value.clone());
    }
}

fn insert_path(target: &mut JsonValue, path: &[&str], value: JsonValue) {
    if path.is_empty() {
        *target = value;
        return;
    }
    if !target.is_object() {
        *target = json!({});
    }
    if path.len() == 1 {
        if let Some(map) = target.as_object_mut() {
            map.insert(path[0].to_string(), value);
        }
        return;
    }
    let child = target
        .as_object_mut()
        .expect("target is object")
        .entry(path[0].to_string())
        .or_insert_with(|| json!({}));
    insert_path(child, &path[1..], value);
}

fn split_settings_json(value: &JsonValue) -> (JsonValue, JsonValue) {
    let mut global = json!({ "version": SCHEMA_VERSION });
    for path in GLOBAL_SETTINGS_PATHS {
        copy_path(value, &mut global, path);
    }

    let mut workspace_state = json!({ "version": SCHEMA_VERSION });
    for path in WORKSPACE_STATE_PATHS {
        copy_path(value, &mut workspace_state, path);
    }

    (global, workspace_state)
}

fn apply_changed_value(target: &mut JsonValue, incoming: &JsonValue, base: &JsonValue) -> bool {
    if let (JsonValue::Object(incoming_map), JsonValue::Object(base_map)) = (incoming, base) {
        if !target.is_object() {
            *target = json!({});
        }
        let target_map = target.as_object_mut().expect("target is object");
        let mut changed = false;

        for (key, incoming_value) in incoming_map {
            if let Some(base_value) = base_map.get(key) {
                if incoming_value == base_value {
                    continue;
                }
                let target_value = target_map
                    .entry(key.clone())
                    .or_insert_with(|| JsonValue::Null);
                changed |= apply_changed_value(target_value, incoming_value, base_value);
            } else if target_map.get(key) != Some(incoming_value) {
                target_map.insert(key.clone(), incoming_value.clone());
                changed = true;
            }
        }

        for key in base_map.keys() {
            if !incoming_map.contains_key(key) && target_map.remove(key).is_some() {
                changed = true;
            }
        }

        changed
    } else if target != incoming {
        *target = incoming.clone();
        true
    } else {
        false
    }
}

fn ensure_path<'a>(target: &'a mut JsonValue, path: &[&str]) -> &'a mut JsonValue {
    let mut current = target;
    for key in path {
        if !current.is_object() {
            *current = json!({});
        }
        current = current
            .as_object_mut()
            .expect("current is object")
            .entry((*key).to_string())
            .or_insert_with(|| json!({}));
    }
    current
}

fn apply_changed_paths(
    target: &mut JsonValue,
    incoming: &JsonValue,
    base: &JsonValue,
    paths: &[&[&str]],
) -> bool {
    let mut changed = false;
    for path in paths {
        let pointer = format!("/{}", path.join("/"));
        let incoming_value = incoming.pointer(&pointer);
        if incoming_value == base.pointer(&pointer) {
            continue;
        }
        if let Some(value) = incoming_value {
            let target_value = ensure_path(target, path);
            let base_value = base.pointer(&pointer);
            changed |= base_value
                .map(|base_value| apply_changed_value(target_value, value, base_value))
                .unwrap_or_else(|| {
                    if target_value != value {
                        *target_value = value.clone();
                        true
                    } else {
                        false
                    }
                });
        }
    }
    changed
}

/// Match applyWorkspaceTasksOverrides before acquiring any path leases.
/// read_maru_settings can initialize .maru and migrate preferences, so it
/// cannot be used to decide whether a write needs the outer atask lock.
pub(crate) fn configured_tasks_root(work: &Path) -> Option<String> {
    let nonempty = |raw: &str| {
        let root = raw.trim();
        (!root.is_empty()).then(|| root.to_owned())
    };
    // As in Settings, only a loaded workspace override replaces the preference.
    let config = crate::inbox_settings::workspace_config_path(work);
    let yaml = if config.is_file() {
        fs::read_to_string(config)
            .ok()
            .and_then(|raw| serde_yaml::from_str::<serde_yaml::Value>(&raw).ok())
    } else {
        None
    };
    let section = yaml.as_ref().and_then(|value| {
        value
            .get("task_management")
            .filter(|v| v.is_mapping())
            .or_else(|| value.get("tasks"))
    });
    if let Some(root) = section.and_then(|s| s.get("root").or_else(|| s.get("path"))) {
        return nonempty(root.as_str()?);
    }

    // Before migration, legacy settings supply global preferences only if
    // the global file is absent.
    let global = global_settings_json_path().ok()?;
    let path = if global.exists() {
        global
    } else {
        legacy_settings_json_path(work)
    };
    if !path.is_file() {
        return None;
    }
    let settings = read_json(&path).ok()?;
    nonempty(settings.pointer("/tasks/root")?.as_str()?)
}

fn migrate_legacy_settings_if_needed(work: &Path, global_path: &Path) -> Result<(), String> {
    let legacy_path = legacy_settings_json_path(work);
    if !legacy_path.exists() {
        return Ok(());
    }

    let state_path = workspace_state_json_path(work);
    if global_path.exists() && state_path.exists() {
        return Ok(());
    }

    let legacy = read_json(&legacy_path)?;
    let (legacy_global, legacy_workspace_state) = split_settings_json(&legacy);
    if !global_path.exists() {
        write_json_pretty(global_path, &legacy_global)?;
    }
    if !state_path.exists() {
        write_json_pretty(&state_path, &legacy_workspace_state)?;
    }
    Ok(())
}

fn read_maru_settings_internal(work: &Path, global_path: &Path) -> Result<JsonValue, String> {
    ensure_maru_dir(work)?;
    migrate_legacy_settings_if_needed(work, global_path)?;

    let mut settings = default_settings_json();
    if let Some(global) = read_json_if_exists(global_path)? {
        merge_json(&mut settings, &global);
    }
    if let Some(workspace_state) = read_json_if_exists(&workspace_state_json_path(work))? {
        merge_json(&mut settings, &workspace_state);
    }
    Ok(settings)
}

#[cfg(test)]
fn save_maru_settings_internal(
    work: &Path,
    global_path: &Path,
    value: JsonValue,
) -> Result<MaruSettingsSaveOutcome, String> {
    save_maru_settings_internal_with_base(work, global_path, value, None)
}

fn save_maru_settings_internal_with_base(
    work: &Path,
    global_path: &Path,
    value: JsonValue,
    base_value: Option<JsonValue>,
) -> Result<MaruSettingsSaveOutcome, String> {
    ensure_maru_dir(work)?;
    migrate_legacy_settings_if_needed(work, global_path)?;
    let (global, workspace_state) = split_settings_json(&value);
    let state_path = workspace_state_json_path(work);
    let Some(base) = base_value else {
        write_json_pretty(global_path, &global)?;
        write_json_pretty(&state_path, &workspace_state)?;
        return Ok(MaruSettingsSaveOutcome {
            global_changed: true,
            workspace_changed: true,
        });
    };

    let mut current_global =
        read_json_if_exists(global_path)?.unwrap_or_else(|| json!({ "version": SCHEMA_VERSION }));
    let mut current_workspace_state =
        read_json_if_exists(&state_path)?.unwrap_or_else(|| json!({ "version": SCHEMA_VERSION }));
    let global_changed =
        apply_changed_paths(&mut current_global, &global, &base, GLOBAL_SETTINGS_PATHS);
    let workspace_changed = apply_changed_paths(
        &mut current_workspace_state,
        &workspace_state,
        &base,
        WORKSPACE_STATE_PATHS,
    );
    if global_changed {
        write_json_pretty(global_path, &current_global)?;
    }
    if workspace_changed {
        write_json_pretty(&state_path, &current_workspace_state)?;
    }
    Ok(MaruSettingsSaveOutcome {
        global_changed,
        workspace_changed,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaruSettingsSaveOutcome {
    pub global_changed: bool,
    pub workspace_changed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProjectPickerEntry {
    pub id: String,
    pub name: String,
    pub path: String,
    pub status: String,
    pub vault_note: Option<String>,
}

// ---------------------------------------------------------------------------
// Workspace meta
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaruWorkspaceMeta {
    pub version: u32,
    pub work_path: String,
    pub paired_vault_path: Option<String>,
    pub owner_name: Option<String>,
    pub locale: Option<String>,
    /// "pkm" | "inbox" | "system".
    pub last_active_mode: Option<String>,
    pub created_at: String,
    pub updated_at: String,
}

/// Patch envelope for `update_maru_workspace`.
///
/// Each field is `Option<String>` with v1 semantics: `Some(value)` sets
/// the field, omitting / sending `null` leaves the existing value
/// unchanged. We don't yet support "clear to None" via the patch — none
/// of the v1 callers need it. Adding nested-Option support is a future
/// extension when a real use case appears.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaruWorkspaceMetaPatch {
    #[serde(default)]
    pub paired_vault_path: Option<String>,
    #[serde(default)]
    pub owner_name: Option<String>,
    #[serde(default)]
    pub locale: Option<String>,
    #[serde(default)]
    pub last_active_mode: Option<String>,
}

fn read_workspace_internal(work: &Path) -> Result<MaruWorkspaceMeta, String> {
    let path = workspace_json_path(work);
    let content =
        fs::read_to_string(&path).map_err(|err| format!("Cannot read workspace.json: {err}"))?;
    let meta: MaruWorkspaceMeta = serde_json::from_str(&content)
        .map_err(|err| format!("Cannot parse workspace.json: {err}"))?;
    if meta.version > SCHEMA_VERSION {
        return Err(format!(
            "Maru workspace schema is newer than this client (got v{}, supports v{})",
            meta.version, SCHEMA_VERSION
        ));
    }
    Ok(meta)
}

fn write_workspace(work: &Path, meta: &MaruWorkspaceMeta) -> Result<(), String> {
    let mut value = serde_json::to_value(meta)
        .map_err(|err| format!("Cannot serialize workspace meta: {err}"))?;
    if let JsonValue::Object(ref mut map) = value {
        // Stable key order via BTreeMap re-serialize.
        let mut sorted: BTreeMap<String, JsonValue> = BTreeMap::new();
        for (k, v) in map.iter() {
            sorted.insert(k.clone(), v.clone());
        }
        let stable = serde_json::to_value(&sorted)
            .map_err(|err| format!("Cannot stabilize workspace meta: {err}"))?;
        write_json_pretty(&workspace_json_path(work), &stable)
    } else {
        Err("workspace meta did not serialize to an object".to_string())
    }
}

pub fn read_maru_workspace(work_path: String) -> Result<MaruWorkspaceMeta, String> {
    let work = normalize_work_path(&work_path)?;
    ensure_maru_dir(&work)?;
    read_workspace_internal(&work)
}

pub fn update_maru_workspace(
    work_path: String,
    patch: MaruWorkspaceMetaPatch,
) -> Result<MaruWorkspaceMeta, String> {
    let work = normalize_work_path(&work_path)?;
    let admission = maru_mutation_admission(&work, [])?;
    with_path_transactions(admission, |lease| {
        lease.ensure_workspace_registry()?;
        lease.ensure_covered([workspace_json_path(&work)])?;
        lease.before_effect()?;
        update_maru_workspace_in_transaction(&work, patch, lease)
    })
}

fn update_maru_workspace_in_transaction(
    work: &Path,
    patch: MaruWorkspaceMetaPatch,
    lease: &PathTransactionLease,
) -> Result<MaruWorkspaceMeta, String> {
    lease.ensure_covered([workspace_json_path(work)])?;
    ensure_maru_dir(work)?;
    let mut meta = read_workspace_internal(work)?;
    if let Some(value) = patch.paired_vault_path {
        meta.paired_vault_path = Some(value);
    }
    if let Some(value) = patch.owner_name {
        meta.owner_name = Some(value);
    }
    if let Some(value) = patch.locale {
        meta.locale = Some(value);
    }
    if let Some(value) = patch.last_active_mode {
        meta.last_active_mode = Some(value);
    }
    meta.updated_at = Utc::now().to_rfc3339();
    write_workspace(work, &meta)?;
    Ok(meta)
}

/// Direct write used by `workspace::register_workspace_pair` so the
/// pairing can stamp the meta atomically with vault registration. Goes
/// through the same `ensure_maru_dir → read → patch → write` pipeline
/// as the command but without a `patch` envelope.
pub fn set_paired_vault_path(work: &Path, paired: Option<String>) -> Result<(), String> {
    ensure_maru_dir(work)?;
    let mut meta = read_workspace_internal(work)?;
    meta.paired_vault_path = paired;
    meta.updated_at = Utc::now().to_rfc3339();
    write_workspace(work, &meta)
}

pub fn set_owner_name(work: &Path, owner: Option<String>) -> Result<(), String> {
    ensure_maru_dir(work)?;
    let mut meta = read_workspace_internal(work)?;
    meta.owner_name = owner;
    meta.updated_at = Utc::now().to_rfc3339();
    write_workspace(work, &meta)
}

pub fn bootstrap_maru_dir(work_path: String) -> Result<MaruWorkspaceMeta, String> {
    let work = normalize_work_path(&work_path)?;
    let admission = maru_mutation_admission(&work, [])?;
    with_path_transactions(admission, |lease| {
        lease.ensure_workspace_registry()?;
        lease.ensure_covered([workspace_json_path(&work), maruignore_path(&work)])?;
        lease.before_effect()?;
        ensure_maru_dir(&work)?;
        read_workspace_internal(&work)
    })
}

// ---------------------------------------------------------------------------
// Rules
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleEntry {
    pub name: String,
    pub title: String,
    pub enabled: bool,
    pub scope: Option<String>,
    pub origin: Option<String>,
    pub updated_at: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RuleDocument {
    pub name: String,
    pub rel_path: String,
    pub content: String,
    pub title: String,
    pub enabled: bool,
}

fn rule_path(work: &Path, name: &str) -> Result<PathBuf, String> {
    validate_leaf_name(name)?;
    let path = rules_dir(work).join(format!("{name}.md"));
    ensure_within(&rules_dir(work), &path)?;
    Ok(path)
}

fn rule_entry_from_path(path: &Path, name: String) -> RuleEntry {
    let content = fs::read_to_string(path).unwrap_or_default();
    let parts = parse_frontmatter(&content);
    let title = title_from_content(&content, &name);
    let enabled = parts
        .meta
        .get("enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let scope = parts
        .meta
        .get("scope")
        .and_then(|v| v.as_str().map(str::to_string));
    let origin = parts
        .meta
        .get("origin")
        .and_then(|v| v.as_str().map(str::to_string));
    let updated_at = fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .map(chrono::DateTime::<Utc>::from)
        .map(|dt| dt.to_rfc3339());
    RuleEntry {
        name,
        title,
        enabled,
        scope,
        origin,
        updated_at,
    }
}

/// `.maruignore` as the settings UI sees it: the user's own lines, the
/// built-ins they cannot delete, and any comment lines we round-trip.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MaruIgnoreDocument {
    pub rel_path: String,
    pub patterns: Vec<String>,
    pub builtin: Vec<String>,
}

fn read_ignore_patterns(work: &Path) -> Result<Vec<String>, String> {
    // Resolve the same file the scanner reads: a legacy workspace with only
    // `.anchorignore` must show its patterns here, or the first save writes a
    // `.maruignore` that takes precedence and silently drops them.
    let Some(path) = crate::vault::maruignore_source(work) else {
        return Ok(Vec::new());
    };
    let content =
        fs::read_to_string(&path).map_err(|err| format!("Cannot read .maruignore: {err}"))?;
    Ok(content
        .lines()
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .collect())
}

/// Patterns the app re-adds on every `ensure_maru_dir`, plus the ones the
/// scanner hardcodes. Deleting them from the UI would only have them come
/// back on the next launch, so they are presented as read-only.
fn builtin_ignore_patterns() -> Vec<String> {
    crate::vault::DEFAULT_MARU_IGNORE
        .iter()
        .chain(MARUIGNORE_DEFAULTS.iter())
        .map(|p| (*p).to_string())
        .collect()
}

fn ignore_document(work: &Path) -> Result<MaruIgnoreDocument, String> {
    let builtin = builtin_ignore_patterns();
    Ok(MaruIgnoreDocument {
        // Whichever file the scanner resolved: a legacy workspace reports
        // `.anchorignore` until the first save migrates it.
        rel_path: crate::vault::maruignore_source(work)
            .and_then(|path| {
                path.file_name()
                    .map(|name| name.to_string_lossy().to_string())
            })
            .unwrap_or_else(|| ".maruignore".to_string()),
        patterns: read_ignore_patterns(work)?
            .into_iter()
            .filter(|pattern| !builtin.contains(pattern))
            .collect(),
        builtin,
    })
}

pub fn read_maru_ignore(work_path: String) -> Result<MaruIgnoreDocument, String> {
    let work = normalize_work_path(&work_path)?;
    ignore_document(&work)
}

/// Rewrite `.maruignore` from the list the settings UI holds. Comments are
/// replaced by a single header: the file is a managed list now, and keeping
/// stale comments attached to deleted patterns is worse than losing them.
pub fn save_maru_ignore(
    work_path: String,
    patterns: Vec<String>,
) -> Result<MaruIgnoreDocument, String> {
    let work = normalize_work_path(&work_path)?;
    let admission = PathTransactionRequest::new([maruignore_path(&work)])?
        .require_parent(&work)?
        .with_workspace_registry()?;
    with_path_transactions(admission, |lease| {
        lease.ensure_workspace_registry()?;
        lease.ensure_covered([maruignore_path(&work)])?;
        lease.before_effect()?;
        save_maru_ignore_in_transaction(&work, patterns)
    })
}

fn save_maru_ignore_in_transaction(
    work: &Path,
    patterns: Vec<String>,
) -> Result<MaruIgnoreDocument, String> {
    let mut seen = BTreeSet::new();
    let mut lines = vec!["# maru: files hidden from the document list".to_string()];
    for pattern in patterns {
        // A relPath captured on Windows carries backslashes; the scanner
        // compares forward-slash paths, so store the pattern that way.
        let trimmed = pattern.trim().replace('\\', "/");
        if trimmed.is_empty() || trimmed.starts_with('#') || !seen.insert(trimmed.clone()) {
            continue;
        }
        lines.push(trimmed);
    }
    let mut content = lines.join("\n");
    content.push('\n');
    write_atomic(&maruignore_path(work), content.as_bytes())
        .map_err(|err| format!("Cannot write .maruignore: {err}"))?;
    // Put the app-managed defaults back: the UI never offers them for
    // deletion, and losing them here would silently unhide node_modules.
    ensure_maruignore(work)?;
    ignore_document(work)
}

pub fn list_maru_rules(work_path: String) -> Result<Vec<RuleEntry>, String> {
    let work = normalize_work_path(&work_path)?;
    ensure_maru_dir(&work)?;
    let dir = rules_dir(&work);
    let mut entries = Vec::new();
    for entry in fs::read_dir(&dir)
        .map_err(|err| format!("Cannot read rules directory: {err}"))?
        .filter_map(Result::ok)
    {
        let path = entry.path();
        let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if path.extension().and_then(|e| e.to_str()) != Some("md") {
            continue;
        }
        entries.push(rule_entry_from_path(&path, name.to_string()));
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(entries)
}

pub fn read_maru_rule(work_path: String, name: String) -> Result<RuleDocument, String> {
    let work = normalize_work_path(&work_path)?;
    ensure_maru_dir(&work)?;
    let path = rule_path(&work, &name)?;
    let content =
        fs::read_to_string(&path).map_err(|err| format!("Cannot read rule {name}: {err}"))?;
    let parts = parse_frontmatter(&content);
    let title = title_from_content(&content, &name);
    let enabled = parts
        .meta
        .get("enabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let rel_path = path
        .strip_prefix(&work)
        .unwrap_or(&path)
        .to_string_lossy()
        .to_string();
    Ok(RuleDocument {
        name,
        rel_path,
        content,
        title,
        enabled,
    })
}

pub fn save_maru_rule(
    work_path: String,
    name: String,
    content: String,
) -> Result<RuleEntry, String> {
    let work = normalize_work_path(&work_path)?;
    let admission = maru_mutation_admission(&work, [])?;
    with_path_transactions(admission, |lease| {
        lease.ensure_workspace_registry()?;
        lease.before_effect()?;
        ensure_maru_dir(&work)?;
        let path = rule_path(&work, &name)?;
        lease.ensure_covered([path.clone()])?;
        write_atomic(&path, content.as_bytes()).map_err(|err| {
            format!("Cannot save rule {name}: {err}; check file permissions and retry")
        })?;
        Ok(rule_entry_from_path(&path, name))
    })
}

pub fn delete_maru_rule(work_path: String, name: String) -> Result<(), String> {
    let work = normalize_work_path(&work_path)?;
    let admission = maru_mutation_admission(&work, [])?;
    with_path_transactions(admission, |lease| {
        lease.ensure_workspace_registry()?;
        lease.before_effect()?;
        ensure_maru_dir(&work)?;
        let path = rule_path(&work, &name)?;
        lease.ensure_covered([path.clone()])?;
        if path.exists() {
            fs::remove_file(&path).map_err(|err| format!("Cannot delete rule: {err}"))?;
        }
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Templates
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateEntry {
    pub name: String,
    pub title: String,
    pub doc_type: Option<String>,
    pub origin: Option<String>,
    pub updated_at: Option<String>,
}

fn template_path(work: &Path, name: &str) -> Result<PathBuf, String> {
    validate_leaf_name(name)?;
    let path = templates_dir(work).join(format!("{name}.md"));
    ensure_within(&templates_dir(work), &path)?;
    Ok(path)
}

fn template_entry_from_path(path: &Path, name: String) -> TemplateEntry {
    let content = fs::read_to_string(path).unwrap_or_default();
    let parts = parse_frontmatter(&content);
    let title = title_from_content(&content, &name);
    let doc_type = parts
        .meta
        .get("type")
        .and_then(|v| v.as_str().map(str::to_string));
    let origin = parts
        .meta
        .get("origin")
        .and_then(|v| v.as_str().map(str::to_string));
    let updated_at = fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .map(chrono::DateTime::<Utc>::from)
        .map(|dt| dt.to_rfc3339());
    TemplateEntry {
        name,
        title,
        doc_type,
        origin,
        updated_at,
    }
}

pub fn list_maru_templates(work_path: String) -> Result<Vec<TemplateEntry>, String> {
    let work = normalize_work_path(&work_path)?;
    ensure_maru_dir(&work)?;
    let dir = templates_dir(&work);
    let mut entries = Vec::new();
    for entry in fs::read_dir(&dir)
        .map_err(|err| format!("Cannot read templates directory: {err}"))?
        .filter_map(Result::ok)
    {
        let path = entry.path();
        let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if path.extension().and_then(|e| e.to_str()) != Some("md") {
            continue;
        }
        entries.push(template_entry_from_path(&path, name.to_string()));
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(entries)
}

pub fn read_maru_template(work_path: String, name: String) -> Result<String, String> {
    let work = normalize_work_path(&work_path)?;
    ensure_maru_dir(&work)?;
    let path = template_path(&work, &name)?;
    fs::read_to_string(&path).map_err(|err| format!("Cannot read template {name}: {err}"))
}

pub fn save_maru_template(
    work_path: String,
    name: String,
    content: String,
) -> Result<TemplateEntry, String> {
    let work = normalize_work_path(&work_path)?;
    let admission = maru_mutation_admission(&work, [])?;
    with_path_transactions(admission, |lease| {
        lease.ensure_workspace_registry()?;
        lease.before_effect()?;
        ensure_maru_dir(&work)?;
        let path = template_path(&work, &name)?;
        lease.ensure_covered([path.clone()])?;
        write_atomic(&path, content.as_bytes()).map_err(|err| {
            format!("Cannot save template {name}: {err}; check file permissions and retry")
        })?;
        Ok(template_entry_from_path(&path, name))
    })
}

pub fn delete_maru_template(work_path: String, name: String) -> Result<(), String> {
    let work = normalize_work_path(&work_path)?;
    let admission = maru_mutation_admission(&work, [])?;
    with_path_transactions(admission, |lease| {
        lease.ensure_workspace_registry()?;
        lease.before_effect()?;
        ensure_maru_dir(&work)?;
        let path = template_path(&work, &name)?;
        lease.ensure_covered([path.clone()])?;
        if path.exists() {
            fs::remove_file(&path).map_err(|err| format!("Cannot delete template: {err}"))?;
        }
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// MCP / Projects / Skills (raw JSON documents)
// ---------------------------------------------------------------------------

pub fn read_maru_mcp(work_path: String) -> Result<JsonValue, String> {
    let work = normalize_work_path(&work_path)?;
    ensure_maru_dir(&work)?;
    read_json(&mcp_json_path(&work))
}

pub fn save_maru_mcp(work_path: String, value: JsonValue) -> Result<(), String> {
    let work = normalize_work_path(&work_path)?;
    let admission = maru_mutation_admission(&work, [])?;
    with_path_transactions(admission, |lease| {
        lease.ensure_workspace_registry()?;
        lease.ensure_covered([mcp_json_path(&work)])?;
        lease.before_effect()?;
        ensure_maru_dir(&work)?;
        write_json_pretty(&mcp_json_path(&work), &value)
    })
}

pub fn read_maru_projects(work_path: String) -> Result<JsonValue, String> {
    let work = normalize_work_path(&work_path)?;
    ensure_maru_dir(&work)?;
    read_json(&projects_json_path(&work))
}

pub fn list_workspace_projects(
    work_path: String,
    include_inactive: Option<bool>,
) -> Result<Vec<ProjectPickerEntry>, String> {
    let work = normalize_work_path(&work_path)?;
    workspace_project_entries(&work, include_inactive.unwrap_or(false))
}

/// 프로젝트 피커와 동일한 소스(.maru/projects.json → project-registry.yaml 폴백)에서
/// 프로젝트 목록을 읽는다. `scan_project_activity` 가 같은 id 집합을 쓰도록 공유한다.
pub(crate) fn workspace_project_entries(
    work: &Path,
    include_inactive: bool,
) -> Result<Vec<ProjectPickerEntry>, String> {
    let mut entries = Vec::new();
    let mut seen = BTreeSet::new();
    let projects_path = projects_json_path(work);
    if projects_path.is_file() {
        if let Ok(value) = read_json(&projects_path) {
            collect_project_picker_entries_json(&value, include_inactive, &mut seen, &mut entries);
        }
    }
    if entries.is_empty() {
        let registry_path = work.join("project-registry.yaml");
        if registry_path.is_file() {
            let raw = fs::read_to_string(&registry_path)
                .map_err(|err| format!("Cannot read project-registry.yaml: {err}"))?;
            let value: serde_yaml::Value = serde_yaml::from_str(&raw)
                .map_err(|err| format!("Cannot parse project-registry.yaml: {err}"))?;
            collect_project_picker_entries_yaml(&value, include_inactive, &mut seen, &mut entries);
        }
    }
    entries.sort_by(|a, b| {
        a.name
            .cmp(&b.name)
            .then_with(|| a.id.cmp(&b.id))
            .then_with(|| a.path.cmp(&b.path))
    });
    Ok(entries)
}

pub fn save_maru_projects(work_path: String, value: JsonValue) -> Result<(), String> {
    let work = normalize_work_path(&work_path)?;
    let admission = maru_mutation_admission(&work, [])?;
    with_path_transactions(admission, |lease| {
        lease.ensure_workspace_registry()?;
        lease.ensure_covered([projects_json_path(&work)])?;
        lease.before_effect()?;
        ensure_maru_dir(&work)?;
        write_json_pretty(&projects_json_path(&work), &value)
    })
}

fn collect_project_picker_entries_json(
    value: &JsonValue,
    include_inactive: bool,
    seen: &mut BTreeSet<String>,
    entries: &mut Vec<ProjectPickerEntry>,
) {
    match value {
        JsonValue::Object(map) => {
            let id = map
                .get("id")
                .or_else(|| map.get("key"))
                .and_then(JsonValue::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty());
            let path = map
                .get("path")
                .and_then(JsonValue::as_str)
                .map(str::trim)
                .filter(|value| !value.is_empty());
            if let (Some(id), Some(path)) = (id, path) {
                let status = map
                    .get("status")
                    .and_then(JsonValue::as_str)
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .unwrap_or("active");
                if include_inactive || status == "active" {
                    let key = format!("{id}\n{path}");
                    if seen.insert(key) {
                        let name = map
                            .get("name")
                            .or_else(|| map.get("label"))
                            .or_else(|| map.get("name_en"))
                            .and_then(JsonValue::as_str)
                            .map(str::trim)
                            .filter(|value| !value.is_empty())
                            .unwrap_or(id);
                        entries.push(ProjectPickerEntry {
                            id: id.to_string(),
                            name: name.to_string(),
                            path: path.to_string(),
                            status: status.to_string(),
                            vault_note: map
                                .get("vaultNote")
                                .or_else(|| map.get("vault_note"))
                                .and_then(JsonValue::as_str)
                                .map(str::trim)
                                .filter(|value| !value.is_empty())
                                .map(str::to_string),
                        });
                    }
                }
            }
            for value in map.values() {
                collect_project_picker_entries_json(value, include_inactive, seen, entries);
            }
        }
        JsonValue::Array(items) => {
            for item in items {
                collect_project_picker_entries_json(item, include_inactive, seen, entries);
            }
        }
        _ => {}
    }
}

fn collect_project_picker_entries_yaml(
    value: &serde_yaml::Value,
    include_inactive: bool,
    seen: &mut BTreeSet<String>,
    entries: &mut Vec<ProjectPickerEntry>,
) {
    match value {
        serde_yaml::Value::Mapping(map) => {
            let id = yaml_key_string(map, "id")
                .or_else(|| yaml_key_string(map, "key"))
                .map(str::trim)
                .filter(|value| !value.is_empty());
            let path = yaml_key_string(map, "path")
                .map(str::trim)
                .filter(|value| !value.is_empty());
            if let (Some(id), Some(path)) = (id, path) {
                let status = yaml_key_string(map, "status")
                    .map(str::trim)
                    .filter(|value| !value.is_empty())
                    .unwrap_or("active");
                if include_inactive || status == "active" {
                    let key = format!("{id}\n{path}");
                    if seen.insert(key) {
                        let name = yaml_key_string(map, "name")
                            .or_else(|| yaml_key_string(map, "label"))
                            .or_else(|| yaml_key_string(map, "name_en"))
                            .map(str::trim)
                            .filter(|value| !value.is_empty())
                            .unwrap_or(id);
                        entries.push(ProjectPickerEntry {
                            id: id.to_string(),
                            name: name.to_string(),
                            path: path.to_string(),
                            status: status.to_string(),
                            vault_note: yaml_key_string(map, "vault_note")
                                .or_else(|| yaml_key_string(map, "vaultNote"))
                                .map(str::trim)
                                .filter(|value| !value.is_empty())
                                .map(str::to_string),
                        });
                    }
                }
            }
            for value in map.values() {
                collect_project_picker_entries_yaml(value, include_inactive, seen, entries);
            }
        }
        serde_yaml::Value::Sequence(items) => {
            for item in items {
                collect_project_picker_entries_yaml(item, include_inactive, seen, entries);
            }
        }
        _ => {}
    }
}

fn yaml_key_string<'a>(map: &'a serde_yaml::Mapping, key: &str) -> Option<&'a str> {
    map.get(serde_yaml::Value::String(key.to_string()))
        .and_then(serde_yaml::Value::as_str)
}

pub fn read_maru_settings(work_path: String) -> Result<JsonValue, String> {
    let work = normalize_work_path(&work_path)?;
    let global_path = global_settings_json_path()?;
    // The read can run the one-shot legacy migration, which writes the
    // global and workspace-state settings files, so it admits the same set
    // as save_maru_settings before any effect.
    let admission = maru_mutation_admission(&work, [global_path.clone()])?;
    with_path_transactions(admission, |lease| {
        lease.ensure_workspace_registry()?;
        lease.ensure_covered([global_path.clone(), workspace_state_json_path(&work)])?;
        lease.before_effect()?;
        read_maru_settings_internal(&work, &global_path)
    })
}

pub fn save_maru_settings(
    work_path: String,
    value: JsonValue,
    base_value: Option<JsonValue>,
) -> Result<MaruSettingsSaveOutcome, String> {
    let work = normalize_work_path(&work_path)?;
    let global_path = global_settings_json_path()?;
    let admission = maru_mutation_admission(&work, [global_path.clone()])?;
    with_path_transactions(admission, |lease| {
        lease.ensure_workspace_registry()?;
        lease.ensure_covered([global_path.clone(), workspace_state_json_path(&work)])?;
        lease.before_effect()?;
        save_maru_settings_in_transaction(&work, &global_path, value, base_value, lease)
    })
}

fn save_maru_settings_in_transaction(
    work: &Path,
    global_path: &Path,
    value: JsonValue,
    base_value: Option<JsonValue>,
    lease: &PathTransactionLease,
) -> Result<MaruSettingsSaveOutcome, String> {
    lease.ensure_covered([global_path.to_path_buf(), workspace_state_json_path(work)])?;
    save_maru_settings_internal_with_base(work, global_path, value, base_value)
}

// ---------------------------------------------------------------------------
// Recovery copies (Phase 9 D-08)
// ---------------------------------------------------------------------------

/// Recovery copies never accumulate without bound; the oldest are pruned once
/// this many pattern-matching files exist.
const RECOVERY_MAX_FILES: usize = 100;
/// A single recovery write larger than this is refused before anything is
/// admitted or written.
const RECOVERY_MAX_BYTES: usize = 16 * 1024 * 1024;

fn recovery_dir(work: &Path) -> PathBuf {
    maru_path(work).join("recovery")
}

/// `<YYYYMMDD-HHMMSS>-<sanitized stem>-<8 hex>.<ext>`. Only the leaf
/// `file_stem`/`extension` of `file_path` are used — its directory
/// components (including any `..` traversal or an absolute prefix) never
/// reach the output name.
fn recovery_file_name(file_path: &str, now: chrono::DateTime<chrono::Local>) -> String {
    let leaf = Path::new(file_path);
    let stem = leaf
        .file_stem()
        .map(|value| value.to_string_lossy().into_owned())
        .unwrap_or_default();
    let sanitized: String = stem
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .take(64)
        .collect();
    let sanitized = if sanitized.is_empty() {
        "unsaved".to_string()
    } else {
        sanitized
    };
    let ext = leaf
        .extension()
        .map(|value| value.to_string_lossy().to_lowercase())
        .filter(|value| {
            matches!(
                value.as_str(),
                "md" | "markdown" | "txt" | "json" | "html" | "htm" | "yaml" | "yml"
            )
        })
        .unwrap_or_else(|| "txt".to_string());
    let suffix = &uuid::Uuid::new_v4().simple().to_string()[..8];
    format!("{}-{sanitized}-{suffix}.{ext}", now.format("%Y%m%d-%H%M%S"))
}

/// True when `name` starts with the `recovery_file_name` timestamp prefix
/// (`^\d{8}-\d{6}-`). Anything else — including a pre-existing `notes.txt` —
/// is never a pruning candidate.
fn is_recovery_file_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    bytes.len() >= 16
        && bytes[..8].iter().all(u8::is_ascii_digit)
        && bytes[8] == b'-'
        && bytes[9..15].iter().all(u8::is_ascii_digit)
        && bytes[15] == b'-'
}

/// Keep only the newest `keep` recovery-pattern regular files in `dir`,
/// always counting `just_written` among them: names carry local time, so
/// after a DST fall-back the new file can sort older than the rest (#373).
/// `DirEntry::file_type` does not follow symlinks, so a symlinked entry is
/// never treated as a regular file here. Read/remove errors are ignored —
/// retention is best-effort and must never turn a successful recovery write
/// into a failure.
fn prune_recovery_dir(dir: &Path, keep: usize, just_written: &str) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    let mut names: Vec<String> = read_dir
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().map(|ft| ft.is_file()).unwrap_or(false))
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| is_recovery_file_name(name) && name != just_written)
        .collect();
    let keep_others = keep.saturating_sub(1);
    if names.len() <= keep_others {
        return;
    }
    names.sort_unstable_by(|a, b| b.cmp(a));
    for stale in names.into_iter().skip(keep_others) {
        let _ = fs::remove_file(dir.join(stale));
    }
}

/// Control characters replaced with a space before interpolation into the
/// `[recovery]` log line — the line never carries raw content, only the file
/// label and reason, and never lets an embedded control character (e.g. a
/// newline) forge extra log lines.
fn strip_control_chars(input: &str) -> String {
    input
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// Writes `content` byte-for-byte to a new, uniquely named file under
/// `<work>/.maru/recovery/` and returns its workspace-relative path. Implements
/// D-08's write half and D-07's log line: the frontend calls this when a
/// teardown save fails, so the edit survives as a real file even though the
/// original save did not land.
pub fn write_recovery_copy(
    work_path: String,
    file_path: String,
    content: String,
    reason: String,
) -> Result<String, String> {
    if content.len() > RECOVERY_MAX_BYTES {
        return Err("recovery_copy_too_large".to_string());
    }
    let work = normalize_work_path(&work_path)?;
    let admission = maru_mutation_admission(&work, [])?;
    with_path_transactions(admission, |lease| {
        lease.ensure_workspace_registry()?;
        lease.before_effect()?;
        // Not ensure_maru_dir: it refuses a workspace.json this build cannot
        // read, and the recovery copy is the last resort for an edit whose
        // save already failed. A symlinked `.maru` or `recovery` would send
        // this write, and the retention prune below, outside the workspace.
        let dir = recovery_dir(&work);
        for candidate in [maru_path(&work), dir.clone()] {
            if fs::symlink_metadata(&candidate)
                .map(|meta| meta.file_type().is_symlink())
                .unwrap_or(false)
            {
                return Err("recovery_dir_is_symlink".to_string());
            }
        }
        fs::create_dir_all(&dir).map_err(|err| format!("Cannot create .maru/recovery: {err}"))?;
        let name = recovery_file_name(&file_path, chrono::Local::now());
        let path = dir.join(&name);
        ensure_within(&dir, &path)?;
        lease.ensure_covered([path.clone()])?;
        write_atomic_create(&path, content.as_bytes())?;
        prune_recovery_dir(&dir, RECOVERY_MAX_FILES, &name);
        let rel = format!(".maru/recovery/{name}");
        eprintln!(
            "[recovery] save failed for {}: {}; kept {rel}",
            strip_control_chars(&file_path),
            strip_control_chars(&reason),
        );
        Ok(rel)
    })
}

// ---------------------------------------------------------------------------
// Owned IPC boundaries
// ---------------------------------------------------------------------------

/// Owned IPC boundaries; the synchronous entry points remain available to
/// Rust callers.
pub mod ipc {
    use super::*;

    #[tauri::command]
    pub async fn read_maru_workspace(work_path: String) -> Result<MaruWorkspaceMeta, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&work_path)],
                "worker:read_maru_workspace",
            );
            super::read_maru_workspace(work_path)
        })
        .await
        .map_err(|err| format!("read_maru_workspace_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn update_maru_workspace(
        work_path: String,
        patch: MaruWorkspaceMetaPatch,
    ) -> Result<MaruWorkspaceMeta, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&work_path)],
                "worker:update_maru_workspace",
            );
            super::update_maru_workspace(work_path, patch)
        })
        .await
        .map_err(|err| format!("update_maru_workspace_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn bootstrap_maru_dir(work_path: String) -> Result<MaruWorkspaceMeta, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&work_path)],
                "worker:bootstrap_maru_dir",
            );
            super::bootstrap_maru_dir(work_path)
        })
        .await
        .map_err(|err| format!("bootstrap_maru_dir_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn read_maru_ignore(work_path: String) -> Result<MaruIgnoreDocument, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&work_path)],
                "worker:read_maru_ignore",
            );
            super::read_maru_ignore(work_path)
        })
        .await
        .map_err(|err| format!("read_maru_ignore_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn save_maru_ignore(
        work_path: String,
        patterns: Vec<String>,
    ) -> Result<MaruIgnoreDocument, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&work_path)],
                "worker:save_maru_ignore",
            );
            super::save_maru_ignore(work_path, patterns)
        })
        .await
        .map_err(|err| format!("save_maru_ignore_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn list_maru_rules(work_path: String) -> Result<Vec<RuleEntry>, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&work_path)],
                "worker:list_maru_rules",
            );
            super::list_maru_rules(work_path)
        })
        .await
        .map_err(|err| format!("list_maru_rules_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn read_maru_rule(work_path: String, name: String) -> Result<RuleDocument, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(&[PathBuf::from(&work_path)], "worker:read_maru_rule");
            super::read_maru_rule(work_path, name)
        })
        .await
        .map_err(|err| format!("read_maru_rule_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn save_maru_rule(
        work_path: String,
        name: String,
        content: String,
    ) -> Result<RuleEntry, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(&[PathBuf::from(&work_path)], "worker:save_maru_rule");
            super::save_maru_rule(work_path, name, content)
        })
        .await
        .map_err(|err| format!("save_maru_rule_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn delete_maru_rule(work_path: String, name: String) -> Result<(), String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&work_path)],
                "worker:delete_maru_rule",
            );
            super::delete_maru_rule(work_path, name)
        })
        .await
        .map_err(|err| format!("delete_maru_rule_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn list_maru_templates(work_path: String) -> Result<Vec<TemplateEntry>, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&work_path)],
                "worker:list_maru_templates",
            );
            super::list_maru_templates(work_path)
        })
        .await
        .map_err(|err| format!("list_maru_templates_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn read_maru_template(work_path: String, name: String) -> Result<String, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&work_path)],
                "worker:read_maru_template",
            );
            super::read_maru_template(work_path, name)
        })
        .await
        .map_err(|err| format!("read_maru_template_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn save_maru_template(
        work_path: String,
        name: String,
        content: String,
    ) -> Result<TemplateEntry, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&work_path)],
                "worker:save_maru_template",
            );
            super::save_maru_template(work_path, name, content)
        })
        .await
        .map_err(|err| format!("save_maru_template_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn delete_maru_template(work_path: String, name: String) -> Result<(), String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&work_path)],
                "worker:delete_maru_template",
            );
            super::delete_maru_template(work_path, name)
        })
        .await
        .map_err(|err| format!("delete_maru_template_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn read_maru_mcp(work_path: String) -> Result<JsonValue, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(&[PathBuf::from(&work_path)], "worker:read_maru_mcp");
            super::read_maru_mcp(work_path)
        })
        .await
        .map_err(|err| format!("read_maru_mcp_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn save_maru_mcp(work_path: String, value: JsonValue) -> Result<(), String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(&[PathBuf::from(&work_path)], "worker:save_maru_mcp");
            super::save_maru_mcp(work_path, value)
        })
        .await
        .map_err(|err| format!("save_maru_mcp_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn read_maru_projects(work_path: String) -> Result<JsonValue, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&work_path)],
                "worker:read_maru_projects",
            );
            super::read_maru_projects(work_path)
        })
        .await
        .map_err(|err| format!("read_maru_projects_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn list_workspace_projects(
        work_path: String,
        include_inactive: Option<bool>,
    ) -> Result<Vec<ProjectPickerEntry>, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&work_path)],
                "worker:list_workspace_projects",
            );
            super::list_workspace_projects(work_path, include_inactive)
        })
        .await
        .map_err(|err| format!("list_workspace_projects_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn save_maru_projects(work_path: String, value: JsonValue) -> Result<(), String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&work_path)],
                "worker:save_maru_projects",
            );
            super::save_maru_projects(work_path, value)
        })
        .await
        .map_err(|err| format!("save_maru_projects_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn read_maru_settings(work_path: String) -> Result<JsonValue, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&work_path)],
                "worker:read_maru_settings",
            );
            super::read_maru_settings(work_path)
        })
        .await
        .map_err(|err| format!("read_maru_settings_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn save_maru_settings(
        work_path: String,
        value: JsonValue,
        base_value: Option<JsonValue>,
    ) -> Result<MaruSettingsSaveOutcome, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&work_path)],
                "worker:save_maru_settings",
            );
            super::save_maru_settings(work_path, value, base_value)
        })
        .await
        .map_err(|err| format!("save_maru_settings_task_failed: {err}"))?
    }

    #[tauri::command]
    pub async fn write_recovery_copy(
        work_path: String,
        file_path: String,
        content: String,
        reason: String,
    ) -> Result<String, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&work_path)],
                "worker:write_recovery_copy",
            );
            super::write_recovery_copy(work_path, file_path, content, reason)
        })
        .await
        .map_err(|err| format!("write_recovery_copy_task_failed: {err}"))?
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::{load_maruignore, matches_maruignore};
    use tempfile::TempDir;

    fn fresh_work() -> TempDir {
        TempDir::new().unwrap()
    }

    #[test]
    fn managed_gitignore_tracks_config_and_preserves_surrounding_text() {
        let tmp = TempDir::new().unwrap();
        let work = tmp.path();
        let git = |args: &[&str]| {
            let output = std::process::Command::new("git")
                .current_dir(work)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .args(args)
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout).unwrap()
        };
        git(&["init", "-q", "--template="]);
        let dir = ensure_maru_dir(work).unwrap();
        let policy = dir.join(".gitignore");
        let before = "# first user line\r\n";
        let after = "# last user line without newline";
        fs::write(
            &policy,
            format!("{before}{GITIGNORE_START}\n/stale-rule\n{GITIGNORE_END}\n{after}"),
        )
        .unwrap();

        for file in [
            "rules/fixture.md",
            "templates/fixture.md",
            "diagram-patterns/fixture.json",
            "jobs.json",
            "inbox.json",
            "bu-config.yaml",
            "tasks-log.md",
            "meetings-log.md",
            "cache/fixture",
            "recovery/fixture",
            "task-execution/locks/fixture",
            "today/outbox/send.lock",
            "workspace-state.json",
            "secrets/fixture",
            "settings.json",
            "external-tool/fixture",
        ] {
            let path = dir.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "fixture").unwrap();
        }
        // Nested ignore rules are owned by Usage, and survive the workspace refresh.
        fs::create_dir_all(dir.join("usage")).unwrap();
        fs::write(dir.join("usage/.gitignore"), "fixture usage policy\n").unwrap();
        ensure_maru_dir(work).unwrap();
        let first = fs::read_to_string(&policy).unwrap();
        assert!(first.starts_with(before));
        assert!(first.ends_with(after));
        assert!(!first.contains("/stale-rule"));
        ensure_maru_dir(work).unwrap();
        assert_eq!(fs::read_to_string(&policy).unwrap(), first);
        assert_eq!(
            fs::read_to_string(dir.join("usage/.gitignore")).unwrap(),
            "fixture usage policy\n"
        );

        let ignores = work.join("empty-global-ignore");
        fs::write(&ignores, "").unwrap();
        let no_global_ignores = format!("core.excludesFile={}", ignores.display());
        let status = git(&[
            "-c",
            &no_global_ignores,
            "status",
            "--porcelain",
            "--untracked-files=all",
            "--",
            ".maru",
        ]);
        let files: BTreeSet<_> = status
            .lines()
            .map(|line| line.strip_prefix("?? ").unwrap())
            .collect();
        assert_eq!(
            files,
            BTreeSet::from([
                ".maru/.gitignore",
                ".maru/bu-config.yaml",
                ".maru/diagram-patterns/fixture.json",
                ".maru/inbox.json",
                ".maru/jobs.json",
                ".maru/mcp.json",
                ".maru/projects.json",
                ".maru/rules/fixture.md",
                ".maru/templates/fixture.md",
                ".maru/tasks-log.md",
                ".maru/meetings-log.md",
            ])
        );
    }

    #[test]
    fn managed_gitignore_leaves_incomplete_block_untouched() {
        let tmp = TempDir::new().unwrap();
        let dir = ensure_maru_dir(tmp.path()).unwrap();
        let policy = dir.join(".gitignore");
        let original = format!("# user content\n{GITIGNORE_START}\n");
        fs::write(&policy, &original).unwrap();
        assert_eq!(ensure_maru_dir(tmp.path()).unwrap(), dir);
        assert_eq!(fs::read_to_string(policy).unwrap(), original);
    }

    #[test]
    fn managed_gitignore_leaves_nonregular_path_untouched() {
        let tmp = TempDir::new().unwrap();
        let policy = tmp.path().join(".maru").join(".gitignore");
        fs::create_dir_all(&policy).unwrap();
        let child = policy.join("user-content");
        let original = b"existing user content\r\n";
        fs::write(&child, original).unwrap();

        let dir = ensure_maru_dir(tmp.path()).unwrap();

        assert!(dir.join("workspace.json").is_file());
        assert!(policy.is_dir());
        assert_eq!(fs::read_dir(&policy).unwrap().count(), 1);
        assert_eq!(fs::read(child).unwrap(), original);
    }

    #[test]
    fn interrupted_rule_save_preserves_previous_bytes() {
        let tmp = fresh_work();
        let work = tmp.path().to_string_lossy().into_owned();
        save_maru_rule(work.clone(), "fixture".into(), "previous rule".into()).unwrap();
        let path = rule_path(tmp.path(), "fixture")
            .unwrap()
            .canonicalize()
            .unwrap();
        let before = fs::read(&path).unwrap();
        let _interruption = crate::atomic_file::AtomicWriteTestFailure::new(path.clone(), "rename");
        assert!(save_maru_rule(work, "fixture".into(), "replacement".into()).is_err());
        assert_eq!(fs::read(path).unwrap(), before);
    }

    #[test]
    fn interrupted_template_save_preserves_previous_bytes() {
        let tmp = fresh_work();
        let work = tmp.path().to_string_lossy().into_owned();
        save_maru_template(work.clone(), "fixture".into(), "previous template".into()).unwrap();
        let path = template_path(tmp.path(), "fixture")
            .unwrap()
            .canonicalize()
            .unwrap();
        let before = fs::read(&path).unwrap();
        let _interruption = crate::atomic_file::AtomicWriteTestFailure::new(path.clone(), "rename");
        assert!(save_maru_template(work, "fixture".into(), "replacement".into()).is_err());
        assert_eq!(fs::read(path).unwrap(), before);
    }

    #[test]
    fn ensure_maru_dir_creates_skeleton() {
        let tmp = fresh_work();
        ensure_maru_dir(tmp.path()).unwrap();
        assert!(tmp.path().join(".maru/workspace.json").exists());
        assert!(tmp.path().join(".maru/rules").is_dir());
        assert!(tmp.path().join(".maru/templates").is_dir());
        assert!(tmp.path().join(".maru/versions").is_dir());
        assert!(tmp.path().join(".maru/mcp.json").exists());
        assert!(tmp.path().join(".maru/projects.json").exists());
        assert!(!tmp.path().join(".maru/skills.json").exists());
        assert!(!tmp.path().join(".maru/settings.json").exists());
        assert!(tmp.path().join(".maruignore").exists());
    }

    #[test]
    fn ensure_maru_dir_is_idempotent() {
        let tmp = fresh_work();
        ensure_maru_dir(tmp.path()).unwrap();
        // Edit a known file the second call should not clobber.
        let mcp = tmp.path().join(".maru/mcp.json");
        fs::write(&mcp, "{\"version\": 1, \"servers\": {\"x\": {}}}").unwrap();
        let before = fs::read_to_string(&mcp).unwrap();
        ensure_maru_dir(tmp.path()).unwrap();
        let after = fs::read_to_string(&mcp).unwrap();
        assert_eq!(
            before, after,
            "second ensure must not overwrite existing JSON"
        );
    }

    #[test]
    fn settings_paths_are_split_between_home_and_workspace() {
        let home = fresh_work();
        let work = fresh_work();
        assert_eq!(
            global_settings_json_path_for_home(home.path()),
            home.path().join(".maru/settings.json")
        );
        assert_eq!(
            workspace_state_json_path(work.path()),
            work.path().join(".maru/workspace-state.json")
        );
        assert_eq!(
            legacy_settings_json_path(work.path()),
            work.path().join(".maru/settings.json")
        );
    }

    #[test]
    fn ensure_maruignore_appends_without_dup() {
        let tmp = fresh_work();
        fs::write(
            tmp.path().join(".maruignore"),
            "# pre-existing\nnode_modules\n.venv\n",
        )
        .unwrap();
        ensure_maru_dir(tmp.path()).unwrap();
        let content = fs::read_to_string(tmp.path().join(".maruignore")).unwrap();
        // node_modules and .venv must not duplicate.
        assert_eq!(content.matches("node_modules").count(), 1);
        assert_eq!(content.matches(".venv").count(), 1);
        // Newly-required patterns are appended.
        assert!(content.contains("_sys/env"));
        assert!(content.contains(".maru/secrets"));
        assert!(content.contains(".secrets"));
        // Idempotent on a second run.
        ensure_maru_dir(tmp.path()).unwrap();
        let again = fs::read_to_string(tmp.path().join(".maruignore")).unwrap();
        assert_eq!(content, again, "second ensure_maruignore must be a no-op");
    }

    #[test]
    fn save_maru_ignore_round_trips_without_comments_or_dups() {
        let tmp = fresh_work();
        let work = tmp.path().to_string_lossy().to_string();
        fs::write(
            tmp.path().join(".maruignore"),
            "# header\nnode_modules\narchive\n\n",
        )
        .unwrap();
        let read = read_maru_ignore(work.clone()).unwrap();
        // node_modules is app-managed, so it belongs to `builtin`, not the
        // editable list.
        assert_eq!(read.patterns, vec!["archive".to_string()]);
        assert!(read.builtin.contains(&".DS_Store".to_string()));
        assert!(read.builtin.contains(&"node_modules".to_string()));

        let saved = save_maru_ignore(
            work.clone(),
            vec![
                "  *.png  ".to_string(),
                "archive".to_string(),
                "archive".to_string(),
                "# a comment".to_string(),
                "   ".to_string(),
            ],
        )
        .unwrap();
        assert_eq!(
            saved.patterns,
            vec!["*.png".to_string(), "archive".to_string()]
        );
        assert_eq!(read_maru_ignore(work).unwrap().patterns, saved.patterns);
        // Saving a list that omits them must not drop the app-managed defaults.
        let content = fs::read_to_string(tmp.path().join(".maruignore")).unwrap();
        assert!(content.contains("node_modules"), "{content}");
    }

    #[test]
    fn read_maru_ignore_falls_back_to_anchorignore_and_save_migrates_it() {
        let tmp = fresh_work();
        let work = tmp.path().to_string_lossy().to_string();
        fs::remove_file(tmp.path().join(".maruignore")).ok();
        fs::write(tmp.path().join(".anchorignore"), "legacy-dir\n").unwrap();

        let read = read_maru_ignore(work.clone()).unwrap();
        assert_eq!(read.patterns, vec!["legacy-dir".to_string()]);
        assert_eq!(read.rel_path, ".anchorignore");

        // Saving writes .maruignore, which then wins over .anchorignore — the
        // legacy pattern has to survive that migration.
        let saved = save_maru_ignore(work, read.patterns.clone()).unwrap();
        assert!(saved.patterns.contains(&"legacy-dir".to_string()));
        assert_eq!(saved.rel_path, ".maruignore");
        assert!(matches_maruignore(
            Path::new("legacy-dir/a.md"),
            &load_maruignore(tmp.path())
        ));
    }

    #[test]
    fn save_maru_ignore_normalizes_windows_separators() {
        let tmp = fresh_work();
        let work = tmp.path().to_string_lossy().to_string();
        let saved = save_maru_ignore(work, vec!["drafts\\note.md".to_string()]).unwrap();
        assert_eq!(saved.patterns, vec!["drafts/note.md".to_string()]);
        assert!(matches_maruignore(
            Path::new("drafts/note.md"),
            &load_maruignore(tmp.path())
        ));
    }

    /// `split_settings_json` only persists paths named in the two lists, so a new
    /// `ui.*` key that nobody claims is silently dropped on save. Assert every
    /// default key is claimed exactly once rather than re-learning this per key.
    #[test]
    fn every_default_ui_key_is_claimed_by_exactly_one_path_list() {
        let defaults = default_settings_json();
        let ui = defaults.get("ui").and_then(JsonValue::as_object).unwrap();
        for key in ui.keys() {
            let claims = [GLOBAL_SETTINGS_PATHS, WORKSPACE_STATE_PATHS]
                .iter()
                .flat_map(|list| list.iter())
                .filter(|path| path.len() == 2 && path[0] == "ui" && path[1] == key.as_str())
                .count();
            assert_eq!(
                claims, 1,
                "ui.{key} is claimed by {claims} path lists; it must be in exactly one \
                 of GLOBAL_SETTINGS_PATHS / WORKSPACE_STATE_PATHS or it will not persist"
            );
        }
    }

    #[test]
    fn default_layout_includes_drafts_list_width() {
        assert_eq!(
            default_settings_json()
                .pointer("/ui/layout/draftsListWidth")
                .and_then(JsonValue::as_i64),
            Some(340)
        );
    }

    #[test]
    fn settings_split_round_trips_pretty() {
        let tmp = fresh_work();
        let home = fresh_work();
        let global = home.path().join(".maru/settings.json");
        let initial = read_maru_settings_internal(tmp.path(), &global).unwrap();
        assert_eq!(
            initial
                .pointer("/ui/documentBrowserMode")
                .and_then(JsonValue::as_str),
            Some("tree")
        );
        assert_eq!(
            initial
                .pointer("/terminal/defaultPanelOpen")
                .and_then(JsonValue::as_bool),
            Some(false)
        );
        assert_eq!(
            initial
                .pointer("/terminal/autoLaunch")
                .and_then(JsonValue::as_str),
            Some("shell")
        );
        assert_eq!(
            initial
                .pointer("/ui/layout/terminalOpen")
                .and_then(JsonValue::as_bool),
            Some(false)
        );
        assert_eq!(
            initial
                .pointer("/ui/layout/draftsListWidth")
                .and_then(JsonValue::as_i64),
            Some(340)
        );

        let next = json!({
            "version": 1,
            "ui": {
                "documentBrowserMode": "tree",
                "collapsedTreeFolders": ["projects/rise"],
                "documentViews": [
                    {
                        "id": "rise-active",
                        "label": "RISE Active",
                        "color": "#884477",
                        "type": "project",
                        "status": "active"
                    }
                ],
                "favorites": [
                    {
                        "kind": "directory",
                        "relPath": "projects/rise",
                        "label": "RISE",
                        "addedAt": "2026-07-08T00:00:00Z"
                    }
                ]
            },
            "terminal": {
                "defaultPanelOpen": false,
                "lastHeight": 320,
                "launchers": {}
            },
            "inboxChannels": {},
            "connectors": {}
        });
        save_maru_settings_internal(tmp.path(), &global, next).unwrap();
        let reloaded = read_maru_settings_internal(tmp.path(), &global).unwrap();
        assert_eq!(
            reloaded
                .pointer("/ui/documentBrowserMode")
                .and_then(JsonValue::as_str),
            Some("tree")
        );
        assert_eq!(
            reloaded
                .pointer("/ui/collapsedTreeFolders/0")
                .and_then(JsonValue::as_str),
            Some("projects/rise")
        );
        assert_eq!(
            reloaded
                .pointer("/ui/documentViews/0/label")
                .and_then(JsonValue::as_str),
            Some("RISE Active")
        );
        let raw = fs::read_to_string(&global).unwrap();
        assert!(
            raw.contains('\n') && raw.ends_with('\n'),
            "global settings should be pretty JSON with trailing newline"
        );
        let state_raw = fs::read_to_string(tmp.path().join(".maru/workspace-state.json")).unwrap();
        assert!(
            state_raw.contains('\n') && state_raw.ends_with('\n'),
            "workspace state should be pretty JSON with trailing newline"
        );
        assert!(!tmp.path().join(".maru/settings.json").exists());
        let global_value = read_json(&global).unwrap();
        assert_eq!(
            global_value
                .pointer("/ui/documentBrowserMode")
                .and_then(JsonValue::as_str),
            Some("tree")
        );
        assert!(global_value.pointer("/ui/collapsedTreeFolders").is_none());
        assert!(global_value.pointer("/ui/documentViews").is_none());
        assert!(global_value.pointer("/ui/favorites").is_none());
        let state_value = read_json(&tmp.path().join(".maru/workspace-state.json")).unwrap();
        assert_eq!(
            state_value
                .pointer("/ui/collapsedTreeFolders/0")
                .and_then(JsonValue::as_str),
            Some("projects/rise")
        );
        assert_eq!(
            state_value
                .pointer("/ui/documentViews/0/id")
                .and_then(JsonValue::as_str),
            Some("rise-active")
        );
        assert_eq!(
            state_value
                .pointer("/ui/favorites/0/relPath")
                .and_then(JsonValue::as_str),
            Some("projects/rise")
        );
        assert!(state_value.pointer("/terminal").is_none());
        assert!(state_value.pointer("/connectors").is_none());
    }

    #[test]
    fn settings_save_with_base_preserves_newer_global_values() {
        let work_a = fresh_work();
        let work_b = fresh_work();
        let home = fresh_work();
        let global = home.path().join(".maru/settings.json");

        let base_a = read_maru_settings_internal(work_a.path(), &global).unwrap();
        let stale_base_b = read_maru_settings_internal(work_b.path(), &global).unwrap();
        let mut next_a = base_a.clone();
        insert_path(
            &mut next_a,
            &["ui", "themeMode"],
            JsonValue::String("dark".to_string()),
        );
        save_maru_settings_internal_with_base(work_a.path(), &global, next_a, Some(base_a))
            .unwrap();

        let mut next_b = stale_base_b.clone();
        insert_path(
            &mut next_b,
            &["ui", "collapsedTreeFolders"],
            json!(["workspace-b-only"]),
        );
        save_maru_settings_internal_with_base(work_b.path(), &global, next_b, Some(stale_base_b))
            .unwrap();

        let effective_a = read_maru_settings_internal(work_a.path(), &global).unwrap();
        let effective_b = read_maru_settings_internal(work_b.path(), &global).unwrap();
        assert_eq!(
            effective_a
                .pointer("/ui/themeMode")
                .and_then(JsonValue::as_str),
            Some("dark")
        );
        assert_eq!(
            effective_b
                .pointer("/ui/themeMode")
                .and_then(JsonValue::as_str),
            Some("dark")
        );
        assert_eq!(
            effective_b
                .pointer("/ui/collapsedTreeFolders/0")
                .and_then(JsonValue::as_str),
            Some("workspace-b-only")
        );
    }

    #[test]
    fn stale_drafts_width_save_preserves_concurrent_documents_width() {
        let work_a = fresh_work();
        let work_b = fresh_work();
        let home = fresh_work();
        let global = home.path().join(".maru/settings.json");

        let base_a = read_maru_settings_internal(work_a.path(), &global).unwrap();
        let stale_base_b = read_maru_settings_internal(work_b.path(), &global).unwrap();
        let mut documents_save = base_a.clone();
        insert_path(
            &mut documents_save,
            &["ui", "layout", "documentsPaneWidth"],
            json!(520),
        );
        save_maru_settings_internal_with_base(work_a.path(), &global, documents_save, Some(base_a))
            .unwrap();

        let mut stale_drafts_save = stale_base_b.clone();
        insert_path(
            &mut stale_drafts_save,
            &["ui", "layout", "draftsListWidth"],
            json!(460),
        );
        save_maru_settings_internal_with_base(
            work_b.path(),
            &global,
            stale_drafts_save,
            Some(stale_base_b),
        )
        .unwrap();

        let effective = read_maru_settings_internal(work_b.path(), &global).unwrap();
        assert_eq!(
            effective.pointer("/ui/layout/documentsPaneWidth"),
            Some(&json!(520))
        );
        assert_eq!(
            effective.pointer("/ui/layout/draftsListWidth"),
            Some(&json!(460))
        );
    }

    #[test]
    fn stale_documents_width_save_preserves_concurrent_drafts_width() {
        let work_a = fresh_work();
        let work_b = fresh_work();
        let home = fresh_work();
        let global = home.path().join(".maru/settings.json");

        let base_a = read_maru_settings_internal(work_a.path(), &global).unwrap();
        let stale_base_b = read_maru_settings_internal(work_b.path(), &global).unwrap();
        let mut drafts_save = base_a.clone();
        insert_path(
            &mut drafts_save,
            &["ui", "layout", "draftsListWidth"],
            json!(460),
        );
        save_maru_settings_internal_with_base(work_a.path(), &global, drafts_save, Some(base_a))
            .unwrap();

        let mut stale_documents_save = stale_base_b.clone();
        insert_path(
            &mut stale_documents_save,
            &["ui", "layout", "documentsPaneWidth"],
            json!(520),
        );
        save_maru_settings_internal_with_base(
            work_b.path(),
            &global,
            stale_documents_save,
            Some(stale_base_b),
        )
        .unwrap();

        let effective = read_maru_settings_internal(work_b.path(), &global).unwrap();
        assert_eq!(
            effective.pointer("/ui/layout/documentsPaneWidth"),
            Some(&json!(520))
        );
        assert_eq!(
            effective.pointer("/ui/layout/draftsListWidth"),
            Some(&json!(460))
        );
    }

    #[test]
    fn workspace_mode_history_merges_picks_from_stale_settings_reads() {
        let work_a = fresh_work();
        let work_b = fresh_work();
        let home = fresh_work();
        let global = home.path().join(".maru/settings.json");

        let base_a = read_maru_settings_internal(work_a.path(), &global).unwrap();
        let stale_base_b = read_maru_settings_internal(work_b.path(), &global).unwrap();
        let mut next_a = base_a.clone();
        insert_path(
            &mut next_a,
            &["ui", "workspaceLastUsedModes", "documents"],
            json!("drafts"),
        );
        save_maru_settings_internal_with_base(work_a.path(), &global, next_a, Some(base_a))
            .unwrap();

        let mut next_b = stale_base_b.clone();
        insert_path(
            &mut next_b,
            &["ui", "workspaceLastUsedModes", "intake"],
            json!("comms"),
        );
        save_maru_settings_internal_with_base(work_b.path(), &global, next_b, Some(stale_base_b))
            .unwrap();

        let effective = read_maru_settings_internal(work_b.path(), &global).unwrap();
        assert_eq!(
            effective.pointer("/ui/workspaceLastUsedModes"),
            Some(&json!({ "documents": "drafts", "intake": "comms" }))
        );
        assert!(!workspace_state_json_path(work_b.path()).exists());
    }

    #[test]
    fn later_save_wins_for_the_same_layout_field() {
        let work_a = fresh_work();
        let work_b = fresh_work();
        let home = fresh_work();
        let global = home.path().join(".maru/settings.json");

        let base_a = read_maru_settings_internal(work_a.path(), &global).unwrap();
        let stale_base_b = read_maru_settings_internal(work_b.path(), &global).unwrap();
        let mut first_save = base_a.clone();
        insert_path(
            &mut first_save,
            &["ui", "layout", "draftsListWidth"],
            json!(460),
        );
        save_maru_settings_internal_with_base(work_a.path(), &global, first_save, Some(base_a))
            .unwrap();

        let mut later_save = stale_base_b.clone();
        insert_path(
            &mut later_save,
            &["ui", "layout", "draftsListWidth"],
            json!(500),
        );
        save_maru_settings_internal_with_base(
            work_b.path(),
            &global,
            later_save,
            Some(stale_base_b),
        )
        .unwrap();

        let effective = read_maru_settings_internal(work_b.path(), &global).unwrap();
        assert_eq!(
            effective.pointer("/ui/layout/draftsListWidth"),
            Some(&json!(500))
        );
    }

    #[test]
    fn connectors_save_to_global_defaults_not_workspace_state() {
        let tmp = fresh_work();
        let home = fresh_work();
        let global = home.path().join(".maru/settings.json");
        let base = read_maru_settings_internal(tmp.path(), &global).unwrap();
        let mut next = base.clone();
        insert_path(
            &mut next,
            &["connectors"],
            json!({
                "hub": {
                    "endpoint": "http://localhost:9710"
                }
            }),
        );

        let outcome =
            save_maru_settings_internal_with_base(tmp.path(), &global, next, Some(base)).unwrap();

        assert!(outcome.global_changed);
        assert!(!outcome.workspace_changed);
        let global_value = read_json(&global).unwrap();
        assert_eq!(
            global_value
                .pointer("/connectors/hub/endpoint")
                .and_then(JsonValue::as_str),
            Some("http://localhost:9710")
        );
        let state_value = read_json_if_exists(&tmp.path().join(".maru/workspace-state.json"))
            .unwrap()
            .unwrap_or_else(|| json!({}));
        assert!(state_value.pointer("/connectors").is_none());
    }

    #[test]
    fn graph_is_workspace_scoped_while_comms_and_tasks_are_global() {
        let work = fresh_work();
        let home = fresh_work();
        let global = home.path().join(".maru/settings.json");
        let base = read_maru_settings_internal(work.path(), &global).unwrap();
        let mut next = base.clone();
        insert_path(
            &mut next,
            &["graph"],
            json!({ "source": "workspace", "scope": "all" }),
        );
        insert_path(
            &mut next,
            &["comms"],
            json!({ "telegram": { "enabled": false } }),
        );
        insert_path(&mut next, &["tasks"], json!({ "enabled": false }));

        save_maru_settings_internal_with_base(work.path(), &global, next, Some(base)).unwrap();

        let global_value = read_json(&global).unwrap();
        let workspace_value = read_json(&workspace_state_json_path(work.path())).unwrap();
        assert!(global_value.pointer("/graph").is_none());
        assert_eq!(
            workspace_value
                .pointer("/graph/source")
                .and_then(JsonValue::as_str),
            Some("workspace")
        );
        assert_eq!(
            global_value
                .pointer("/comms/telegram/enabled")
                .and_then(JsonValue::as_bool),
            Some(false)
        );
        assert_eq!(
            global_value
                .pointer("/tasks/enabled")
                .and_then(JsonValue::as_bool),
            Some(false)
        );
        assert!(workspace_value.pointer("/comms").is_none());
        assert!(workspace_value.pointer("/tasks").is_none());
    }

    #[test]
    fn legacy_workspace_settings_migrate_without_deleting_source() {
        let tmp = fresh_work();
        let home = fresh_work();
        let global = home.path().join(".maru/settings.json");
        ensure_maru_dir(tmp.path()).unwrap();
        fs::write(
            tmp.path().join(".maru/settings.json"),
            r##"{
  "version": 1,
  "ui": {
    "documentBrowserMode": "list",
    "themeMode": "dark",
    "collapsedTreeFolders": ["projects/rise"],
    "binaryFileIncludePatterns": ["*.pdf"]
  },
  "terminal": {
    "defaultPanelOpen": true,
    "lastHeight": 420,
    "autoLaunch": "codex",
    "launchers": {}
  },
  "connectors": {
    "hub": {
      "endpoint": "http://localhost:9710"
    }
  }
}"##,
        )
        .unwrap();

        let effective = read_maru_settings_internal(tmp.path(), &global).unwrap();
        assert_eq!(
            effective
                .pointer("/ui/documentBrowserMode")
                .and_then(JsonValue::as_str),
            Some("list")
        );
        assert_eq!(
            effective
                .pointer("/ui/themeMode")
                .and_then(JsonValue::as_str),
            Some("dark")
        );
        assert_eq!(
            effective
                .pointer("/ui/collapsedTreeFolders/0")
                .and_then(JsonValue::as_str),
            Some("projects/rise")
        );
        assert_eq!(
            effective
                .pointer("/connectors/hub/endpoint")
                .and_then(JsonValue::as_str),
            Some("http://localhost:9710")
        );
        assert_eq!(
            read_json(&global)
                .unwrap()
                .pointer("/connectors/hub/endpoint")
                .and_then(JsonValue::as_str),
            Some("http://localhost:9710")
        );
        assert!(read_json(&tmp.path().join(".maru/workspace-state.json"))
            .unwrap()
            .pointer("/connectors")
            .is_none());
        assert!(tmp.path().join(".maru/settings.json").exists());
        assert!(tmp.path().join(".maru/workspace-state.json").exists());
        assert!(global.exists());
    }

    #[test]
    fn settings_path_rejects_missing_or_file_work_path() {
        let tmp = fresh_work();
        let file = tmp.path().join("not-a-dir");
        fs::write(&file, "x").unwrap();
        let result = read_maru_settings(file.to_string_lossy().to_string());
        assert!(result.is_err());
    }

    #[test]
    fn workspace_meta_round_trips() {
        let tmp = fresh_work();
        let work = tmp.path().to_string_lossy().to_string();
        let meta = read_maru_workspace(work.clone()).unwrap();
        assert_eq!(meta.version, SCHEMA_VERSION);
        assert!(meta.paired_vault_path.is_none());
        let patch = MaruWorkspaceMetaPatch {
            paired_vault_path: Some("/vault/path".to_string()),
            owner_name: Some("이영준".to_string()),
            locale: None,
            last_active_mode: Some("system".to_string()),
        };
        let updated = update_maru_workspace(work.clone(), patch).unwrap();
        assert_eq!(updated.paired_vault_path.as_deref(), Some("/vault/path"));
        assert_eq!(updated.owner_name.as_deref(), Some("이영준"));
        assert_eq!(updated.last_active_mode.as_deref(), Some("system"));
        let reloaded = read_maru_workspace(work).unwrap();
        assert_eq!(reloaded.paired_vault_path.as_deref(), Some("/vault/path"));
    }

    #[test]
    fn rule_crud_round_trips() {
        let tmp = fresh_work();
        let work = tmp.path().to_string_lossy().to_string();
        let body = "---\nenabled: true\nscope: meetings\n---\n# Demo Rule\n\nbody.\n";
        let entry = save_maru_rule(work.clone(), "demo".to_string(), body.to_string()).unwrap();
        assert_eq!(entry.name, "demo");
        assert!(entry.enabled);
        assert_eq!(entry.scope.as_deref(), Some("meetings"));

        let listed = list_maru_rules(work.clone()).unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].title, "Demo Rule");

        let doc = read_maru_rule(work.clone(), "demo".to_string()).unwrap();
        assert_eq!(doc.content, body);

        delete_maru_rule(work.clone(), "demo".to_string()).unwrap();
        let listed = list_maru_rules(work).unwrap();
        assert!(listed.is_empty());
    }

    #[test]
    fn rule_name_rejects_path_traversal() {
        let tmp = fresh_work();
        let work = tmp.path().to_string_lossy().to_string();
        let result = save_maru_rule(work, "../escape".to_string(), "x".to_string());
        assert!(result.is_err());
    }
}

#[cfg(test)]
mod phase08_22 {
    use super::*;
    use crate::atomic_file::phase08_06::{boundary, run, Held, Home};
    use std::sync::mpsc::Receiver;
    use std::time::Duration;

    pub(super) fn work_fixture(home: &Home, name: &str) -> PathBuf {
        let root = home.root.path().join(name);
        fs::create_dir_all(&root).unwrap();
        root
    }

    pub(super) fn text(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }

    pub(super) fn start<F, T>(future: F) -> Receiver<T>
    where
        F: std::future::Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        let (tx, rx) = std::sync::mpsc::channel();
        tauri::async_runtime::spawn(async move {
            let _ = tx.send(future.await);
        });
        rx
    }

    pub(super) fn done<T>(rx: Receiver<T>) -> T {
        rx.recv_timeout(Duration::from_secs(10))
            .expect("fixture completion")
    }

    #[test]
    fn phase08_22_each_wrapper_yields_same_poll_and_maps_join_failure() {
        let home = Home::new();
        let work_path = work_fixture(&home, "boundary");
        let work = text(&work_path);
        boundary(
            work_path.clone().into(),
            "read_maru_workspace",
            ipc::read_maru_workspace(work.clone()),
        );
        boundary(
            work_path.clone().into(),
            "update_maru_workspace",
            ipc::update_maru_workspace(work.clone(), MaruWorkspaceMetaPatch::default()),
        );
        boundary(
            work_path.clone().into(),
            "bootstrap_maru_dir",
            ipc::bootstrap_maru_dir(work.clone()),
        );
        boundary(
            work_path.clone().into(),
            "read_maru_ignore",
            ipc::read_maru_ignore(work.clone()),
        );
        boundary(
            work_path.clone().into(),
            "save_maru_ignore",
            ipc::save_maru_ignore(work.clone(), vec!["*.tmp".to_string()]),
        );
        boundary(
            work_path.clone().into(),
            "list_maru_rules",
            ipc::list_maru_rules(work.clone()),
        );
        boundary(
            work_path.clone().into(),
            "read_maru_rule",
            ipc::read_maru_rule(work.clone(), "demo".to_string()),
        );
        boundary(
            work_path.clone().into(),
            "save_maru_rule",
            ipc::save_maru_rule(work.clone(), "demo".to_string(), "body".to_string()),
        );
        boundary(
            work_path.clone().into(),
            "delete_maru_rule",
            ipc::delete_maru_rule(work.clone(), "demo".to_string()),
        );
        boundary(
            work_path.clone().into(),
            "list_maru_templates",
            ipc::list_maru_templates(work.clone()),
        );
        boundary(
            work_path.clone().into(),
            "read_maru_template",
            ipc::read_maru_template(work.clone(), "demo".to_string()),
        );
        boundary(
            work_path.clone().into(),
            "save_maru_template",
            ipc::save_maru_template(work.clone(), "demo".to_string(), "body".to_string()),
        );
        boundary(
            work_path.clone().into(),
            "delete_maru_template",
            ipc::delete_maru_template(work.clone(), "demo".to_string()),
        );
        boundary(
            work_path.clone().into(),
            "read_maru_mcp",
            ipc::read_maru_mcp(work.clone()),
        );
        boundary(
            work_path.clone().into(),
            "save_maru_mcp",
            ipc::save_maru_mcp(work.clone(), json!({ "version": 1, "servers": {} })),
        );
        boundary(
            work_path.clone().into(),
            "read_maru_projects",
            ipc::read_maru_projects(work.clone()),
        );
        boundary(
            work_path.clone().into(),
            "list_workspace_projects",
            ipc::list_workspace_projects(work.clone(), None),
        );
        boundary(
            work_path.clone().into(),
            "save_maru_projects",
            ipc::save_maru_projects(work.clone(), json!({ "version": 1, "categories": [] })),
        );
        boundary(
            work_path.clone().into(),
            "read_maru_settings",
            ipc::read_maru_settings(work.clone()),
        );
        boundary(
            work_path.clone().into(),
            "save_maru_settings",
            ipc::save_maru_settings(work.clone(), json!({ "version": 1 }), None),
        );
        boundary(
            work_path.clone().into(),
            "write_recovery_copy",
            ipc::write_recovery_copy(
                work.clone(),
                "demo.md".to_string(),
                "body".to_string(),
                "flush failed".to_string(),
            ),
        );
    }

    #[test]
    fn phase08_22_real_fixture_results_and_legacy_rejections() {
        let home = Home::new();
        let work_path = work_fixture(&home, "fixture");
        let work = text(&work_path);

        let bootstrapped = run(ipc::bootstrap_maru_dir(work.clone())).unwrap();
        assert_eq!(bootstrapped.version, SCHEMA_VERSION);

        let updated = run(ipc::update_maru_workspace(
            work.clone(),
            MaruWorkspaceMetaPatch {
                owner_name: Some("이영준".to_string()),
                last_active_mode: Some("system".to_string()),
                ..Default::default()
            },
        ))
        .unwrap();
        assert_eq!(updated.owner_name.as_deref(), Some("이영준"));
        let meta = run(ipc::read_maru_workspace(work.clone())).unwrap();
        assert_eq!(meta.last_active_mode.as_deref(), Some("system"));

        let saved_rule = run(ipc::save_maru_rule(
            work.clone(),
            "demo".to_string(),
            "---\nenabled: true\n---\n# Fixture Rule\n".to_string(),
        ))
        .unwrap();
        assert_eq!(saved_rule.name, "demo");
        assert_eq!(saved_rule.title, "Fixture Rule");
        let rules = run(ipc::list_maru_rules(work.clone())).unwrap();
        assert_eq!(rules.len(), 1);
        let rule_doc = run(ipc::read_maru_rule(work.clone(), "demo".to_string())).unwrap();
        assert!(rule_doc.content.contains("Fixture Rule"));
        run(ipc::delete_maru_rule(work.clone(), "demo".to_string())).unwrap();
        assert!(run(ipc::list_maru_rules(work.clone())).unwrap().is_empty());

        let ignored = run(ipc::read_maru_ignore(work.clone())).unwrap();
        assert!(ignored.builtin.contains(&"node_modules".to_string()));
        let saved_ignore = run(ipc::save_maru_ignore(
            work.clone(),
            vec!["drafts".to_string()],
        ))
        .unwrap();
        assert_eq!(saved_ignore.patterns, vec!["drafts".to_string()]);

        let saved_template = run(ipc::save_maru_template(
            work.clone(),
            "memo".to_string(),
            "# Memo Template\n".to_string(),
        ))
        .unwrap();
        assert_eq!(saved_template.title, "Memo Template");
        assert_eq!(
            run(ipc::list_maru_templates(work.clone())).unwrap().len(),
            1
        );
        let template_body = run(ipc::read_maru_template(work.clone(), "memo".to_string())).unwrap();
        assert_eq!(template_body, "# Memo Template\n");
        run(ipc::delete_maru_template(work.clone(), "memo".to_string())).unwrap();

        run(ipc::save_maru_mcp(
            work.clone(),
            json!({ "version": 1, "servers": { "fixture": { "command": "node" } } }),
        ))
        .unwrap();
        let mcp = run(ipc::read_maru_mcp(work.clone())).unwrap();
        assert!(mcp.pointer("/servers/fixture").is_some());

        run(ipc::save_maru_projects(
            work.clone(),
            json!({
                "version": 1,
                "categories": [{
                    "id": "p1",
                    "name": "Fixture Project",
                    "path": "projects/p1",
                    "status": "active"
                }]
            }),
        ))
        .unwrap();
        let projects = run(ipc::read_maru_projects(work.clone())).unwrap();
        assert!(projects.pointer("/categories/0/id").is_some());
        let picker = run(ipc::list_workspace_projects(work.clone(), None)).unwrap();
        assert_eq!(picker.len(), 1);
        assert_eq!(picker[0].name, "Fixture Project");

        let settings = run(ipc::read_maru_settings(work.clone())).unwrap();
        assert_eq!(
            settings
                .pointer("/ui/documentBrowserMode")
                .and_then(JsonValue::as_str),
            Some("tree")
        );
        let outcome = run(ipc::save_maru_settings(
            work.clone(),
            json!({ "version": 1, "ui": { "themeMode": "dark" } }),
            None,
        ))
        .unwrap();
        assert!(outcome.global_changed);
        let reloaded = run(ipc::read_maru_settings(work.clone())).unwrap();
        assert_eq!(
            reloaded
                .pointer("/ui/themeMode")
                .and_then(JsonValue::as_str),
            Some("dark")
        );

        // Unchanged rejections: missing work path, path-traversal names and
        // missing documents surface the same legacy error strings.
        let missing = text(&home.root.path().join("missing"));
        assert!(run(ipc::read_maru_workspace(missing.clone()))
            .unwrap_err()
            .contains("Work path does not exist"));
        assert!(run(ipc::update_maru_workspace(
            missing,
            MaruWorkspaceMetaPatch::default()
        ))
        .unwrap_err()
        .contains("Work path does not exist"));
        assert!(run(ipc::save_maru_rule(
            work.clone(),
            "../escape".to_string(),
            "x".to_string()
        ))
        .unwrap_err()
        .contains("Invalid name"));
        assert!(run(ipc::save_maru_template(
            work.clone(),
            "../escape".to_string(),
            "x".to_string()
        ))
        .unwrap_err()
        .contains("Invalid name"));
        assert!(
            run(ipc::read_maru_template(work.clone(), "missing".to_string()))
                .unwrap_err()
                .contains("Cannot read template missing")
        );
    }

    #[test]
    fn phase08_22_save_maru_rule_serializes_same_target_both_orders() {
        let home = Home::new();
        for swap in [false, true] {
            let work_path = work_fixture(&home, &format!("rules-{swap}"));
            let work = text(&work_path);
            let first_marker = if swap { "second" } else { "first" };
            let second_marker = if swap { "first" } else { "second" };
            let admitted = Held::new(work_path.join(".maru"), "admitted");
            let first = start(ipc::save_maru_rule(
                work.clone(),
                "demo".to_string(),
                first_marker.to_string(),
            ));
            admitted.wait();
            let waiting = Held::new(work_path.join(".maru"), "before-admission");
            let second = start(ipc::save_maru_rule(
                work.clone(),
                "demo".to_string(),
                second_marker.to_string(),
            ));
            waiting.wait();
            waiting.release();
            assert!(
                second.recv_timeout(Duration::from_millis(30)).is_err(),
                "second writer must wait while the first holds admission"
            );
            admitted.release();
            done(first).unwrap();
            done(second).unwrap();
            let body = fs::read_to_string(work_path.join(".maru/rules/demo.md")).unwrap();
            assert_eq!(
                body, second_marker,
                "second admitted writer must own the final bytes"
            );
        }
    }

    #[test]
    fn phase08_22_workspace_meta_and_settings_serialize_both_orders() {
        let home = Home::new();
        for swap in [false, true] {
            let work_path = work_fixture(&home, &format!("meta-settings-{swap}"));
            ensure_maru_dir(&work_path).unwrap();
            let work = text(&work_path);
            let first_marker = if swap { "second" } else { "first" };
            let second_marker = if swap { "first" } else { "second" };

            let patch = |marker: &str| MaruWorkspaceMetaPatch {
                owner_name: Some(marker.to_string()),
                ..Default::default()
            };
            let settings_value =
                |marker: &str| json!({ "version": 1, "ui": { "themeMode": marker } });

            let held = Held::new(work_path.join(".maru"), "admitted");
            let first_work = work.clone();
            let first: Receiver<Result<(), String>> = if swap {
                start(async move {
                    ipc::save_maru_settings(first_work, settings_value(first_marker), None)
                        .await
                        .map(|_| ())
                })
            } else {
                start(async move {
                    ipc::update_maru_workspace(first_work, patch(first_marker))
                        .await
                        .map(|_| ())
                })
            };
            held.wait();
            let waiting = Held::new(work_path.join(".maru"), "before-admission");
            let second: Receiver<Result<(), String>> = if swap {
                start(async move {
                    ipc::update_maru_workspace(work, patch(second_marker))
                        .await
                        .map(|_| ())
                })
            } else {
                start(async move {
                    ipc::save_maru_settings(work, settings_value(second_marker), None)
                        .await
                        .map(|_| ())
                })
            };
            waiting.wait();
            waiting.release();
            assert!(
                second.recv_timeout(Duration::from_millis(30)).is_err(),
                "cross-command writer on the admitted .maru set must wait"
            );
            held.release();
            done(first).unwrap();
            done(second).unwrap();

            // The two writers touch different files (workspace.json vs the
            // global settings store), so both effects survive regardless of
            // order; only the admission is serialized.
            let update_marker = if swap { second_marker } else { first_marker };
            let settings_marker = if swap { first_marker } else { second_marker };
            let meta = read_workspace_internal(&work_path).unwrap();
            assert_eq!(meta.owner_name.as_deref(), Some(update_marker));
            let effective =
                read_maru_settings_internal(&work_path, &global_settings_json_path().unwrap())
                    .unwrap();
            assert_eq!(
                effective
                    .pointer("/ui/themeMode")
                    .and_then(JsonValue::as_str),
                Some(settings_marker)
            );
        }
    }

    #[test]
    fn phase08_22_settings_read_serializes_with_save_both_orders() {
        let home = Home::new();
        for swap in [false, true] {
            let work_path = work_fixture(&home, &format!("settings-read-{swap}"));
            let work = text(&work_path);
            let marker = format!("theme-{swap}");
            let saved = json!({ "version": 1, "ui": { "themeMode": marker.clone() } });

            // The read admits the same set as the save because it can run
            // the one-shot legacy migration, so the two serialize on
            // <work>/.maru in either launch order.
            let read_first = swap;
            let held = Held::new(work_path.join(".maru"), "admitted");
            let first_work = work.clone();
            let first_saved = saved.clone();
            let first: Receiver<Result<JsonValue, String>> = if read_first {
                start(async move { ipc::read_maru_settings(first_work).await })
            } else {
                start(async move {
                    ipc::save_maru_settings(first_work, first_saved, None)
                        .await
                        .map(|_| JsonValue::Null)
                })
            };
            held.wait();
            let waiting = Held::new(work_path.join(".maru"), "before-admission");
            let second: Receiver<Result<JsonValue, String>> = if read_first {
                start(async move {
                    ipc::save_maru_settings(work, saved, None)
                        .await
                        .map(|_| JsonValue::Null)
                })
            } else {
                start(async move { ipc::read_maru_settings(work).await })
            };
            waiting.wait();
            waiting.release();
            assert!(
                second.recv_timeout(Duration::from_millis(30)).is_err(),
                "settings read/save on the admitted .maru set must wait for the holder"
            );
            held.release();
            done(first).unwrap();
            done(second).unwrap();
            let final_value = run(ipc::read_maru_settings(text(&work_path))).unwrap();
            assert_eq!(
                final_value
                    .pointer("/ui/themeMode")
                    .and_then(JsonValue::as_str),
                Some(marker.as_str()),
                "the save lands and the post-serialization read observes it"
            );
        }
    }

    #[test]
    fn phase08_22_error_releases_admission_and_retry_recovers() {
        let home = Home::new();
        let work_path = work_fixture(&home, "error-release");
        let work = text(&work_path);
        fs::write(work_path.join(".maru"), "not a directory").unwrap();
        let err = run(ipc::save_maru_rule(
            work.clone(),
            "demo".to_string(),
            "x".to_string(),
        ))
        .unwrap_err();
        assert!(err.contains("Cannot create .maru"), "{err}");
        assert!(!work_path.join(".maru/rules/demo.md").exists());
        fs::remove_file(work_path.join(".maru")).unwrap();
        run(ipc::save_maru_rule(
            work,
            "demo".to_string(),
            "recovered".to_string(),
        ))
        .unwrap();
        assert_eq!(
            fs::read_to_string(work_path.join(".maru/rules/demo.md")).unwrap(),
            "recovered",
            "retry after the error must succeed once admission is released"
        );
    }

    #[test]
    fn phase08_22_maru_dir_and_registry_writers_do_not_block_each_other() {
        let home = Home::new();
        let work_path = work_fixture(&home, "cross-domain");
        let work = text(&work_path);
        let other_root = work_fixture(&home, "other-root");
        let admitted = Held::new(work_path.join(".maru"), "admitted");
        let rule_write = start(ipc::save_maru_rule(
            work,
            "demo".to_string(),
            "held".to_string(),
        ));
        admitted.wait();
        // The registry targets disjoint keys and must progress while the
        // .maru writer stays blocked.
        let added = run(crate::vault_list::ipc::add_workspace_root(
            crate::vault_list::WorkspaceRootEntry {
                label: "Cross".to_string(),
                path: text(&other_root),
                visibility: "private".to_string(),
                provider: "local".to_string(),
                provider_id: None,
                external_writer: None,
                write_policy: "direct".to_string(),
                permission_summary: None,
            },
        ))
        .unwrap();
        assert_eq!(added.workspaces.len(), 1);
        admitted.release();
        done(rule_write).unwrap();
        assert!(work_path.join(".maru/rules/demo.md").exists());
    }
}

#[cfg(test)]
mod phase09_04 {
    use super::*;
    use crate::atomic_file::phase08_06::{run, Home};
    use phase08_22::{text, work_fixture};

    #[test]
    fn phase09_04_write_recovery_copy_writes_byte_exact_content_and_returns_relative_path() {
        let home = Home::new();
        let work_path = work_fixture(&home, "byte-exact");
        let work = text(&work_path);
        let content = "unsaved edit\nwith a final line\n".to_string();
        let rel = run(ipc::write_recovery_copy(
            work,
            "notes/draft.md".to_string(),
            content.clone(),
            "flush timed out".to_string(),
        ))
        .unwrap();
        assert!(rel.starts_with(".maru/recovery/"), "{rel}");
        assert_eq!(fs::read_to_string(work_path.join(&rel)).unwrap(), content);
    }

    #[test]
    fn phase09_04_recovery_file_name_matches_naming_truth() {
        use chrono::TimeZone;
        let now = chrono::Local
            .with_ymd_and_hms(2026, 1, 2, 3, 4, 5)
            .single()
            .unwrap();

        let name = recovery_file_name("draft.md", now);
        assert!(name.starts_with("20260102-030405-"), "{name}");
        assert!(name.ends_with(".md"), "{name}");
        let stem_and_suffix = name
            .strip_prefix("20260102-030405-")
            .and_then(|rest| rest.strip_suffix(".md"))
            .unwrap();
        let (stem, suffix) = stem_and_suffix.rsplit_once('-').unwrap();
        assert_eq!(stem, "draft");
        assert_eq!(suffix.len(), 8);
        assert!(suffix.chars().all(|c| c.is_ascii_hexdigit()), "{suffix}");

        // A Korean stem is kept, not replaced with dashes.
        let korean = recovery_file_name("회의록.md", now);
        assert!(korean.contains("회의록"), "{korean}");

        // An empty stem becomes "unsaved".
        let empty = recovery_file_name("", now);
        assert!(empty.contains("-unsaved-"), "{empty}");

        // A disallowed extension falls back to txt.
        let rust_source = recovery_file_name("main.rs", now);
        assert!(rust_source.ends_with(".txt"), "{rust_source}");

        // Non-alphanumeric characters in the stem become dashes.
        let spaced = recovery_file_name("my notes (draft).md", now);
        assert!(spaced.contains("my-notes"), "{spaced}");
    }

    #[test]
    fn phase09_04_traversal_and_absolute_file_path_land_inside_recovery_dir() {
        let home = Home::new();
        let work_path = work_fixture(&home, "traversal");
        let work = text(&work_path);

        let traversal_rel = run(ipc::write_recovery_copy(
            work.clone(),
            "../../etc/passwd.md".to_string(),
            "a".to_string(),
            "r".to_string(),
        ))
        .unwrap();
        assert!(
            traversal_rel.starts_with(".maru/recovery/"),
            "{traversal_rel}"
        );
        assert!(work_path.join(&traversal_rel).exists());

        let absolute_rel = run(ipc::write_recovery_copy(
            work,
            "/etc/shadow.md".to_string(),
            "b".to_string(),
            "r".to_string(),
        ))
        .unwrap();
        assert!(
            absolute_rel.starts_with(".maru/recovery/"),
            "{absolute_rel}"
        );
        assert!(work_path.join(&absolute_rel).exists());
    }

    #[test]
    fn phase09_04_two_writes_same_second_produce_distinct_files() {
        let home = Home::new();
        let work_path = work_fixture(&home, "same-second");
        let work = text(&work_path);
        let now = chrono::Local::now();
        assert_ne!(
            recovery_file_name("draft.md", now),
            recovery_file_name("draft.md", now),
            "the random suffix must differ even for the same second"
        );

        let first_rel = run(ipc::write_recovery_copy(
            work.clone(),
            "draft.md".to_string(),
            "first".to_string(),
            "r".to_string(),
        ))
        .unwrap();
        let second_rel = run(ipc::write_recovery_copy(
            work,
            "draft.md".to_string(),
            "second".to_string(),
            "r".to_string(),
        ))
        .unwrap();
        assert_ne!(first_rel, second_rel);
        assert_eq!(
            fs::read_to_string(work_path.join(&first_rel)).unwrap(),
            "first"
        );
        assert_eq!(
            fs::read_to_string(work_path.join(&second_rel)).unwrap(),
            "second"
        );
    }

    #[test]
    fn phase09_04_retention_keeps_newest_100_and_leaves_non_pattern_file_alone() {
        let home = Home::new();
        let work_path = work_fixture(&home, "retention");
        ensure_maru_dir(&work_path).unwrap();
        let dir = recovery_dir(&work_path);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("notes.txt"), "not a recovery file").unwrap();
        for index in 0..105u32 {
            fs::write(dir.join(format!("20260101-{index:06}-fixture.txt")), "x").unwrap();
        }
        prune_recovery_dir(&dir, RECOVERY_MAX_FILES, "20260101-000104-fixture.txt");
        let remaining: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.file_name().into_string().unwrap())
            .collect();
        assert!(remaining.contains(&"notes.txt".to_string()));
        let pattern_count = remaining
            .iter()
            .filter(|name| is_recovery_file_name(name))
            .count();
        assert_eq!(pattern_count, RECOVERY_MAX_FILES);
        // Newest first: the five oldest go, the newest (just written) stays.
        for index in 0..5u32 {
            assert!(!remaining.contains(&format!("20260101-{index:06}-fixture.txt")));
        }
        assert!(remaining.contains(&"20260101-000104-fixture.txt".to_string()));
        assert!(remaining.contains(&"20260101-000005-fixture.txt".to_string()));
    }

    // #373: names carry local time, so after a DST fall-back the file just
    // written can sort older than the 100 kept ones; it must survive anyway.
    #[test]
    fn phase09_04_retention_never_prunes_the_file_just_written() {
        let home = Home::new();
        let work_path = work_fixture(&home, "retention-new");
        let dir = recovery_dir(&work_path);
        fs::create_dir_all(&dir).unwrap();
        for index in 0..RECOVERY_MAX_FILES as u32 {
            fs::write(dir.join(format!("20260101-{index:06}-fixture.txt")), "x").unwrap();
        }
        let just_written = "20251231-235959-fixture.txt";
        fs::write(dir.join(just_written), "new").unwrap();
        prune_recovery_dir(&dir, RECOVERY_MAX_FILES, just_written);
        assert!(dir.join(just_written).exists());
        let count = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|entry| is_recovery_file_name(&entry.file_name().to_string_lossy()))
            .count();
        assert_eq!(count, RECOVERY_MAX_FILES);
    }

    #[test]
    fn phase09_04_oversized_content_is_refused_and_nothing_is_written() {
        let home = Home::new();
        let work_path = work_fixture(&home, "oversized");
        let work = text(&work_path);
        let content = "x".repeat(RECOVERY_MAX_BYTES + 1);
        let err = run(ipc::write_recovery_copy(
            work,
            "draft.md".to_string(),
            content,
            "r".to_string(),
        ))
        .unwrap_err();
        assert!(err.contains("recovery_copy_too_large"), "{err}");
        assert!(!recovery_dir(&work_path).exists());
    }

    #[test]
    fn phase09_04_symlinked_recovery_dir_is_refused() {
        let home = Home::new();
        let work_path = work_fixture(&home, "symlink");
        let work = text(&work_path);
        ensure_maru_dir(&work_path).unwrap();
        let real_target = work_path.join("elsewhere-recovery");
        fs::create_dir_all(&real_target).unwrap();
        crate::test_support::symlink_dir(&real_target, recovery_dir(&work_path)).unwrap();

        let err = run(ipc::write_recovery_copy(
            work,
            "draft.md".to_string(),
            "x".to_string(),
            "r".to_string(),
        ))
        .unwrap_err();
        assert!(err.contains("recovery_dir_is_symlink"), "{err}");
    }

    // PR #361 review: a symlinked `.maru` would send the write, and the
    // retention prune after it, outside the workspace.
    #[test]
    fn phase09_04_symlinked_maru_dir_is_refused() {
        let home = Home::new();
        let work_path = work_fixture(&home, "maru-symlink");
        let work = text(&work_path);
        let outside = home.root.path().join("outside-maru");
        fs::create_dir_all(&outside).unwrap();
        crate::test_support::symlink_dir(&outside, work_path.join(MARU_DIR)).unwrap();

        let err = run(ipc::write_recovery_copy(
            work,
            "draft.md".to_string(),
            "x".to_string(),
            "r".to_string(),
        ))
        .unwrap_err();
        assert!(err.contains("recovery_dir_is_symlink"), "{err}");
        assert!(!outside.join("recovery").exists());
    }

    // PR #361 review: the recovery copy is the last resort for an edit whose
    // save already failed, so a workspace.json this build cannot read must
    // not refuse it too.
    #[test]
    fn phase09_04_recovery_copy_survives_an_unreadable_workspace_json() {
        let home = Home::new();
        let work_path = work_fixture(&home, "bad-workspace-json");
        let work = text(&work_path);
        ensure_maru_dir(&work_path).unwrap();
        fs::write(
            work_path.join(MARU_DIR).join("workspace.json"),
            "{ not json",
        )
        .unwrap();

        let rel = run(ipc::write_recovery_copy(
            work,
            "draft.md".to_string(),
            "kept".to_string(),
            "r".to_string(),
        ))
        .unwrap();
        assert_eq!(fs::read_to_string(work_path.join(&rel)).unwrap(), "kept");
    }

    #[test]
    fn phase09_04_scan_vault_excludes_recovery_copy() {
        let home = Home::new();
        let work_path = work_fixture(&home, "scan-exclude");
        let work = text(&work_path);
        fs::write(work_path.join("visible.md"), "# Visible\n").unwrap();

        run(ipc::write_recovery_copy(
            work.clone(),
            "draft.md".to_string(),
            "unsaved".to_string(),
            "r".to_string(),
        ))
        .unwrap();

        let entries = crate::vault::scan_vault(work, None).unwrap();
        assert!(entries.iter().any(|entry| entry.rel_path == "visible.md"));
        assert!(!entries
            .iter()
            .any(|entry| entry.rel_path.contains(".maru/recovery")));
    }
}
