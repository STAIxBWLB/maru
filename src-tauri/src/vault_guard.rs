//! vault_guard — schema gate for managed vault writes (Wave 7 V2).
//!
//! maru-vault-graph-spec §2.4/§3 F1: when a workspace root has
//! `write_policy: "managed"`, every Maru write to `notes/**/*.md` must pass
//! the frontmatter schema below. The rules are the V2 contract, hardcoded:
//!   - description: ≤ 200 chars (required)
//!   - type ∈ {insight, decision, observation, person, project, method, moc, reference}
//!   - domain ∈ {research, projects, teaching, operations, people, ai-practice}
//!   - topics: non-empty array, every item containing a `[[wikilink]]`
//!
//! Unknown fields pass through untouched — a frontmatter field carrying a
//! wikilink IS a relation (vault README principle); validation must not strip
//! or reject it. Files outside `notes/` (the vault log, reports/, templates/)
//! are not schema-validated (the extensionless `log` is a plain logfile
//! appended via fs, the sole exception to MCP-only vault writes).

use serde::Serialize;
use std::path::{Path, PathBuf};

use crate::vault::parse_frontmatter;
use crate::vault_list::{load_registry, load_registry_readonly};

pub const VAULT_NOTE_TYPES: [&str; 8] = [
    "insight",
    "decision",
    "observation",
    "person",
    "project",
    "method",
    "moc",
    "reference",
];
pub const VAULT_NOTE_DOMAINS: [&str; 6] = [
    "research",
    "projects",
    "teaching",
    "operations",
    "people",
    "ai-practice",
];
const DESCRIPTION_MAX: usize = 200;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultSchemaIssue {
    pub field: String,
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VaultSchemaReport {
    pub valid: bool,
    pub issues: Vec<VaultSchemaIssue>,
}

fn is_vault_note(rel_path: &str) -> bool {
    let normalized = rel_path.trim_start_matches("./").to_lowercase();
    normalized.starts_with("notes/") && normalized.ends_with(".md")
}

/// Normalize a caller-supplied document path to a vault-relative form so the
/// `notes/` gate cannot be bypassed by absolute paths, `Notes/` casing, or
/// dot segments (`docs/../notes/x.md` resolves to `notes/x.md`). Absolute
/// paths are relativized against the vault root (canonicalized and lexical
/// forms, since callers may hold either); paths that do not resolve under
/// the vault are returned unchanged and will not match `notes/`. A relative
/// `..` that climbs above the vault root survives lexical normalization as a
/// leading `..`, so it fails closed and is never treated as a vault note.
fn note_rel_path(vault_path: &str, document_path: &str) -> String {
    let trimmed = document_path.trim_start_matches("./");
    let raw = Path::new(trimmed);
    let normalized = crate::vault::lexical_normalize(raw);
    if !raw.is_absolute() {
        return normalized.to_string_lossy().replace('\\', "/");
    }
    let mut roots: Vec<std::path::PathBuf> = Vec::new();
    if let Ok(vault) = crate::vault::normalize_existing_dir(vault_path) {
        roots.push(vault);
    }
    roots.push(crate::vault::lexical_normalize(Path::new(vault_path)));
    for root in roots {
        if let Ok(rel) = normalized.strip_prefix(&root) {
            return rel.to_string_lossy().replace('\\', "/");
        }
    }
    trimmed.replace('\\', "/")
}

fn issue(field: &str, code: &str, message: String) -> VaultSchemaIssue {
    VaultSchemaIssue {
        field: field.to_string(),
        code: code.to_string(),
        message,
    }
}

fn validate_note_content(content: &str) -> VaultSchemaReport {
    use serde_yaml::Value;
    let parts = parse_frontmatter(content);
    let meta = &parts.meta;
    let mut issues: Vec<VaultSchemaIssue> = Vec::new();

    match meta.get("description") {
        Some(Value::String(s)) if !s.trim().is_empty() => {
            // A block text (`|`) ends in one line break that nobody typed. The
            // counter in the properties panel leaves out the same one.
            let length = s.strip_suffix('\n').unwrap_or(s).chars().count();
            if length > DESCRIPTION_MAX {
                issues.push(issue(
                    "description",
                    "too_long",
                    format!("description is {length} chars (max {DESCRIPTION_MAX})"),
                ));
            }
        }
        _ => issues.push(issue(
            "description",
            "missing",
            "description is required (≤200 chars prose)".to_string(),
        )),
    }

    match meta.get("type") {
        Some(Value::String(s)) if VAULT_NOTE_TYPES.contains(&s.as_str()) => {}
        Some(Value::String(s)) => issues.push(issue(
            "type",
            "invalid_enum",
            format!("type '{s}' is not one of {VAULT_NOTE_TYPES:?}"),
        )),
        _ => issues.push(issue(
            "type",
            "missing",
            format!("type is required, one of {VAULT_NOTE_TYPES:?}"),
        )),
    }

    match meta.get("domain") {
        Some(Value::String(s)) if VAULT_NOTE_DOMAINS.contains(&s.as_str()) => {}
        Some(Value::String(s)) => issues.push(issue(
            "domain",
            "invalid_enum",
            format!("domain '{s}' is not one of {VAULT_NOTE_DOMAINS:?}"),
        )),
        _ => issues.push(issue(
            "domain",
            "missing",
            format!("domain is required, one of {VAULT_NOTE_DOMAINS:?}"),
        )),
    }

    match meta.get("topics") {
        Some(Value::Sequence(items)) if !items.is_empty() => {
            let all_wikilinks = items.iter().all(
                |item| matches!(item, Value::String(s) if s.contains("[[") && s.contains("]]")),
            );
            if !all_wikilinks {
                issues.push(issue(
                    "topics",
                    "not_wikilink",
                    "every topics item must contain a [[MOC]] wikilink".to_string(),
                ));
            }
        }
        _ => issues.push(issue(
            "topics",
            "missing",
            "topics is required: a non-empty array of [[MOC]] wikilinks".to_string(),
        )),
    }

    VaultSchemaReport {
        valid: issues.is_empty(),
        issues,
    }
}

/// Stateless schema check for the editor validation strip (500ms debounce).
/// Paths outside `notes/**/*.md` always report valid (no schema there).
pub fn vault_validate_note(content: String, rel_path: String) -> Result<VaultSchemaReport, String> {
    if !is_vault_note(&rel_path) {
        return Ok(VaultSchemaReport {
            valid: true,
            issues: Vec::new(),
        });
    }
    Ok(validate_note_content(&content))
}

pub mod ipc {
    use super::VaultSchemaReport;

    #[tauri::command]
    pub async fn vault_validate_note(
        content: String,
        rel_path: String,
    ) -> Result<VaultSchemaReport, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            crate::atomic_file::PathTransactionLease::test_stage(
                &[std::path::PathBuf::from(&rel_path)],
                "worker:vault_validate_note",
            );
            super::vault_validate_note(content, rel_path)
        })
        .await
        .map_err(|err| format!("vault_validate_note_task_failed: {err}"))?
    }
}

/// Whether a workspace root is registered with `write_policy: "managed"`.
/// Drives the snapshot-before-overwrite behavior in document.rs.
pub fn is_managed_root(vault_path: &str) -> bool {
    load_registry()
        .map(|registry| {
            registry
                .workspaces
                .iter()
                .any(|w| w.path == vault_path && w.write_policy == "managed")
        })
        .unwrap_or(false)
}

/// Central managed-write gate — called from document.rs write commands at the
/// existing assert_maru_can_write sites. No-op unless the workspace root is
/// registered with `write_policy: "managed"` AND the target is a vault note.
pub fn validate_managed_write(
    vault_path: &str,
    document_path: &str,
    content: &str,
) -> Result<(), String> {
    let registry = load_registry()?;
    let is_managed = registry
        .workspaces
        .iter()
        .any(|workspace| workspace.path == vault_path && workspace.write_policy == "managed");
    if !is_managed || !is_vault_note(&note_rel_path(vault_path, document_path)) {
        return Ok(());
    }
    let report = validate_note_content(content);
    if report.valid {
        return Ok(());
    }
    let detail = report
        .issues
        .iter()
        .map(|i| format!("{}: {}", i.field, i.message))
        .collect::<Vec<_>>()
        .join("; ");
    Err(format!("Managed vault schema check failed — {detail}"))
}

/// The managed workspaces that have one of `paths`, as registered, each with its real
/// path and the path in it that led there. A path can lead there through a link. A
/// workspace in another one has its own policy, so the innermost one counts. The same
/// folder can be registered by several names; it is managed when one of them says so.
fn managed_homes(paths: &[PathBuf]) -> Result<Vec<(String, PathBuf, String)>, String> {
    let roots: Vec<_> = load_registry_readonly()?
        .workspaces
        .into_iter()
        .filter_map(|root| Some((Path::new(&root.path).canonicalize().ok()?, root)))
        .collect();
    let is_managed = |policy: &str| policy == "managed";
    if !roots.iter().any(|(_, root)| is_managed(&root.write_policy)) {
        return Ok(Vec::new());
    }
    Ok(paths
        .iter()
        .filter_map(|path| path.canonicalize().ok())
        .filter_map(|real| {
            let (home, root) = roots
                .iter()
                .filter(|(home, _)| real.starts_with(home))
                .max_by_key(|(home, root)| {
                    (home.components().count(), is_managed(&root.write_policy))
                })?;
            let rel = real.strip_prefix(home).ok()?.to_string_lossy();
            is_managed(&root.write_policy)
                .then(|| (root.path.clone(), home.clone(), rel.replace('\\', "/")))
        })
        .collect())
}

/// The managed note behind `path`: its workspace and its path there.
pub(crate) fn managed_note(path: &Path) -> Result<Option<(String, String)>, String> {
    let homes = managed_homes(&[path.to_path_buf()])?;
    let mut notes = homes.into_iter().filter(|(_, _, rel)| is_vault_note(rel));
    Ok(notes.next().map(|(root, _, rel)| (root, rel)))
}

/// Where the versions of the managed notes behind `paths` are stored. A write to
/// such a note needs this folder in its transaction.
pub(crate) fn managed_versions(paths: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    // A linked folder leads to the notes in it.
    let of_notes = |rel: &str| format!("{}/", rel.to_lowercase()).starts_with("notes/");
    let mut folders: Vec<_> = managed_homes(paths)?
        .into_iter()
        .filter(|(_, _, rel)| of_notes(rel))
        .map(|(_, home, _)| home.join(".maru/versions"))
        .collect();
    folders.sort();
    folders.dedup();
    Ok(folders)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VALID_NOTE: &str = "---\ndescription: 관리형 저장 경로가 스키마를 검증하는지 확인하는 노트\ntype: insight\ndomain: operations\ntopics:\n  - \"[[operations]]\"\nextra_field: \"[[free-relation]]\"\n---\n\n# 본문\n";

    #[test]
    fn valid_korean_note_passes() {
        let report = vault_validate_note(VALID_NOTE.to_string(), "notes/a.md".to_string()).unwrap();
        assert!(report.valid, "issues: {:?}", report.issues);
    }

    #[test]
    fn missing_domain_reports_structured_issue() {
        let content = VALID_NOTE.replace("domain: operations\n", "");
        let report = vault_validate_note(content, "notes/a.md".to_string()).unwrap();
        assert!(!report.valid);
        let domain = report.issues.iter().find(|i| i.field == "domain").unwrap();
        assert_eq!(domain.code, "missing");
    }

    #[test]
    fn only_the_line_break_that_ends_a_block_text_is_left_out() {
        let long = "가".repeat(DESCRIPTION_MAX);
        for (text, fits) in [
            (format!("description: |\n  {long}\n"), true),
            (format!("description: \"{long}\\n\"\n"), true),
            (format!("description: \"{long}\\n\\n\"\n"), false),
            (format!("description: |+\n  {long}\n\n"), false),
        ] {
            let from = VALID_NOTE.find("description:").unwrap();
            let to = VALID_NOTE.find("type:").unwrap();
            let content = [&VALID_NOTE[..from], &text, &VALID_NOTE[to..]].concat();
            let report = vault_validate_note(content, "notes/a.md".to_string()).unwrap();
            assert_eq!(report.valid, fits, "{text}: {:?}", report.issues);
        }
    }

    #[test]
    fn a_second_name_of_a_managed_folder_does_not_hide_its_policy() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let work = tempfile::tempdir().unwrap();
        let note = work.path().join("vault/notes/a.md");
        let report = work.path().join("vault/reports/b.md");
        for path in [&note, &report] {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, VALID_NOTE).unwrap();
        }
        let registry = crate::vault_list::workspace_registry_path().unwrap();
        std::fs::create_dir_all(registry.parent().unwrap()).unwrap();
        let root = |name: &str, policy: &str| {
            serde_json::json!({"label": name, "path": work.path().join(name), "visibility": "private",
                "provider": "local", "writePolicy": policy})
        };
        let managed = root("vault", "managed");
        let alias = root("vault/.", "direct");
        for roots in [[&managed, &alias], [&alias, &managed]] {
            let list = serde_json::json!({"workspaces": roots, "activeByVisibility": {}});
            // Tests without a home of their own read the same file meanwhile.
            crate::atomic_file::write_atomic(&registry, list.to_string().as_bytes()).unwrap();
            let (vault, rel) = managed_note(&note).unwrap().unwrap();
            assert_eq!(
                (Path::new(&vault), rel.as_str()),
                (&*work.path().join("vault"), "notes/a.md")
            );
            assert!(validate_managed_write(&vault, &rel, "# No header\n").is_err());
            let versions = work
                .path()
                .canonicalize()
                .unwrap()
                .join("vault/.maru/versions");
            assert_eq!(managed_versions(&[note.clone()]).unwrap(), [versions]);
            // Maru stores no version of a file outside notes/.
            assert_eq!(
                managed_versions(&[report.clone()]).unwrap(),
                [PathBuf::new(); 0]
            );
        }
    }

    #[test]
    fn invalid_type_enum_rejected() {
        let content = VALID_NOTE.replace("type: insight", "type: meeting");
        let report = vault_validate_note(content, "notes/a.md".to_string()).unwrap();
        assert!(report
            .issues
            .iter()
            .any(|i| i.field == "type" && i.code == "invalid_enum"));
    }

    #[test]
    fn overlong_description_rejected() {
        let long = "가".repeat(201);
        let content = VALID_NOTE.replace(
            "관리형 저장 경로가 스키마를 검증하는지 확인하는 노트",
            &long,
        );
        let report = vault_validate_note(content, "notes/a.md".to_string()).unwrap();
        assert!(report
            .issues
            .iter()
            .any(|i| i.field == "description" && i.code == "too_long"));
    }

    #[test]
    fn a_description_of_two_lines_is_saved_up_to_the_limit_wherever_it_stands() {
        use crate::frontmatter::{update_frontmatter_content, FrontmatterValue};
        let home = crate::atomic_file::phase08_06::Home::new();
        let root = home.root.path().join("vault");
        std::fs::create_dir_all(root.join("notes")).unwrap();
        crate::scratchpad::phase08_08::registry(&root, "managed");
        let save = |content: &str, text: &str| {
            let value = Some(FrontmatterValue::String(text.to_string()));
            let updated = update_frontmatter_content(content, "description", value).unwrap();
            validate_managed_write(&root.to_string_lossy(), "notes/a.md", &updated)?;
            Ok::<_, String>(updated)
        };
        let last = update_frontmatter_content(VALID_NOTE, "description", None).unwrap();
        let fits = format!("{}\n{}", "a".repeat(99), "b".repeat(100));
        for content in [VALID_NOTE, &last] {
            // The second time as a note that is on the disk already.
            let saved = save(&save(content, &fits).unwrap(), &fits).unwrap();
            let meta = parse_frontmatter(&saved).meta;
            let read = meta["description"].as_str().unwrap();
            assert_eq!(read.trim_end_matches('\n'), fits);
            let err = save(content, &format!("{fits}c")).unwrap_err();
            assert!(err.contains("description is 201 chars"), "{err}");
        }
    }

    #[test]
    fn empty_topics_rejected() {
        let content = VALID_NOTE.replace("topics:\n  - \"[[operations]]\"\n", "topics: []\n");
        let report = vault_validate_note(content, "notes/a.md".to_string()).unwrap();
        assert!(report.issues.iter().any(|i| i.field == "topics"));
    }

    #[test]
    fn non_wikilink_topics_rejected() {
        let content = VALID_NOTE.replace("[[operations]]", "operations");
        let report = vault_validate_note(content, "notes/a.md".to_string()).unwrap();
        assert!(report
            .issues
            .iter()
            .any(|i| i.field == "topics" && i.code == "not_wikilink"));
    }

    #[test]
    fn paths_outside_notes_skip_validation() {
        let report = vault_validate_note("no frontmatter".to_string(), "log".to_string()).unwrap();
        assert!(report.valid);
        let report =
            vault_validate_note("junk".to_string(), "templates/decision-note.md".to_string())
                .unwrap();
        assert!(report.valid);
    }

    #[test]
    fn unmanaged_workspace_is_noop() {
        // A path that is not in the registry (temp dirs never are) → Ok even
        // with invalid content — the gate only arms for managed roots.
        let result = validate_managed_write("/tmp/not-registered", "notes/a.md", "junk");
        assert!(result.is_ok());
    }

    #[test]
    fn managed_gate_covers_absolute_and_case_variant_paths() {
        let home = crate::atomic_file::phase08_06::Home::new();
        let root = home.root.path().join("vault");
        std::fs::create_dir_all(root.join("notes")).unwrap();
        crate::scratchpad::phase08_08::registry(&root, "managed");
        let root_str = root.to_string_lossy().to_string();

        let invalid = "no frontmatter";
        // Relative target (existing behavior).
        let err = validate_managed_write(&root_str, "notes/x.md", invalid).unwrap_err();
        assert!(err.contains("Managed vault schema check failed"), "{err}");
        // Absolute path must relativize against the vault root.
        let absolute = root.join("notes/x.md").to_string_lossy().to_string();
        assert!(validate_managed_write(&root_str, &absolute, invalid).is_err());
        // Case-variant Notes/ prefix must not bypass the gate.
        assert!(validate_managed_write(&root_str, "Notes/x.md", invalid).is_err());
        // Valid content passes in both relative and absolute form.
        assert!(validate_managed_write(&root_str, "notes/x.md", VALID_NOTE).is_ok());
        assert!(validate_managed_write(&root_str, &absolute, VALID_NOTE).is_ok());
        // Non-note paths stay ungated even in a managed vault.
        assert!(validate_managed_write(&root_str, "inbox/x.md", invalid).is_ok());
        assert!(validate_managed_write(&root_str, "notes/x.txt", invalid).is_ok());
    }

    #[test]
    fn managed_gate_normalizes_dot_segments_in_relative_paths() {
        let home = crate::atomic_file::phase08_06::Home::new();
        let root = home.root.path().join("vault");
        std::fs::create_dir_all(root.join("notes")).unwrap();
        crate::scratchpad::phase08_08::registry(&root, "managed");
        let root_str = root.to_string_lossy().to_string();

        let invalid = "no frontmatter";
        // A relative path whose dot segments resolve under notes/ must not
        // bypass the schema gate (it resolves through resolve_inside_vault
        // to a real managed note).
        let err =
            validate_managed_write(&root_str, "docs/../notes/report.md", invalid).unwrap_err();
        assert!(err.contains("Managed vault schema check failed"), "{err}");
        // `./` segments inside notes/ still validate.
        assert!(validate_managed_write(&root_str, "notes/./a.md", invalid).is_err());
        assert!(validate_managed_write(&root_str, "notes/./a.md", VALID_NOTE).is_ok());
        // A path that escapes the vault root via `..` is not a vault note.
        assert!(validate_managed_write(&root_str, "../outside.md", invalid).is_ok());
        assert!(validate_managed_write(&root_str, "notes/../../outside.md", invalid).is_ok());
    }
}

#[cfg(test)]
mod phase08_07_tests {
    use super::*;
    use crate::atomic_file::phase08_06::{boundary, run};

    #[test]
    fn phase08_07_vault_validation_actual_wrapper_preserves_nonempty_reports() {
        let valid = "---\ndescription: Actual worker fixture\ntype: insight\ndomain: operations\ntopics: ['[[operations]]']\n---\nNonempty body\n".to_string();
        run(async move {
            for (content, path) in [
                (valid.clone(), "notes/fixture.md"),
                (
                    valid.replace("domain: operations\n", ""),
                    "notes/missing-domain.md",
                ),
                (
                    valid.replace("type: insight", "type: invalid"),
                    "notes/invalid-type.md",
                ),
                ("invalid content".to_string(), "templates/fixture.md"),
            ] {
                let expected = vault_validate_note(content.clone(), path.to_string()).unwrap();
                let actual = ipc::vault_validate_note(content, path.to_string())
                    .await
                    .unwrap();
                assert_eq!(
                    serde_json::to_value(&actual).unwrap(),
                    serde_json::to_value(expected).unwrap()
                );
                if path.contains("missing-domain") {
                    assert!(!actual.valid);
                    assert!(actual
                        .issues
                        .iter()
                        .any(|issue| issue.field == "domain" && issue.code == "missing"));
                }
                if path.contains("invalid-type") {
                    assert!(!actual.valid);
                    assert!(actual
                        .issues
                        .iter()
                        .any(|issue| issue.field == "type" && issue.code == "invalid_enum"));
                }
            }
        });
    }

    #[test]
    fn phase08_07_vault_validation_actual_wrapper_yields_on_same_polling_task() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("notes/fixture.md");
        boundary(
            path.clone(),
            "vault_validate_note",
            ipc::vault_validate_note(
                "nonempty validation content".to_string(),
                path.to_string_lossy().into_owned(),
            ),
        );
    }
}
