use crate::filename_rules::{validate_filename_stem, validate_folder_name};
use crate::frontmatter::{build_frontmatter, update_frontmatter_content, FrontmatterValue};
use crate::ipc_error::{
    IpcError, DOCUMENT_CONFLICT, DOCUMENT_DELETE_REFUSED, DOCUMENT_DELETE_STALE,
};
use crate::vault::{
    is_document_extension, parse_frontmatter, resolve_inside_vault, semantic_title_from_parts,
    slugify,
};
use crate::vault_guard::{is_managed_root, validate_managed_write};
use crate::vault_list::{assert_document_owner, assert_maru_can_write, WorkspaceWriteAction};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_yaml::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use uuid::Uuid;

use crate::atask_lock::{ipc_error, AtaskWorkspaceLock};
use crate::atomic_file::{
    with_path_transactions, write_atomic, PathTransactionLease, PathTransactionRequest,
};
use crate::evidence_binder::rekey_document_states;

/// Frontend-supplied value for a single frontmatter field. Untagged so React
/// can send a bare string / array / number / boolean and we figure it out.
/// Sending `null` (Option::None) deletes the key.
#[derive(Debug, Clone, Deserialize)]
#[serde(untagged)]
pub enum FieldInput {
    Bool(bool),
    Number(f64),
    Str(String),
    List(Vec<String>),
}

impl From<FieldInput> for FrontmatterValue {
    fn from(input: FieldInput) -> Self {
        match input {
            FieldInput::Bool(value) => FrontmatterValue::Bool(value),
            FieldInput::Number(value) => FrontmatterValue::Number(value),
            FieldInput::Str(value) => FrontmatterValue::String(value),
            FieldInput::List(values) => FrontmatterValue::List(values),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentPayload {
    pub path: String,
    pub rel_path: String,
    pub title: String,
    pub content: String,
    pub body: String,
    pub meta: BTreeMap<String, Value>,
    pub file_kind: String,
    pub revision: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreatedDocument {
    pub path: String,
    pub rel_path: String,
    pub title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionSnapshot {
    pub path: String,
    pub rel_path: String,
    pub title: String,
    pub created_at: String,
}

/// What qualified a file for a document delete plan (#441).
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum DocumentDeleteKind {
    Source,
    ExportManifest,
    ExportOutput,
    Version,
    StudioOutput,
    BinderState,
    StudioState,
    KgCache,
    ExportUnlisted,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DocumentDeleteItem {
    pub rel_path: String,
    pub kind: DocumentDeleteKind,
    pub size_bytes: u64,
    pub is_dir: bool,
    /// The recorded link to the source that qualified this item.
    pub evidence: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentDeletePlan {
    pub source: DocumentDeleteItem,
    pub derived: Vec<DocumentDeleteItem>,
    pub metadata: Vec<DocumentDeleteItem>,
    /// Found next to listed items but not linked to the source; never deleted.
    pub kept: Vec<DocumentDeleteItem>,
    pub fingerprint: String,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum DocumentDeleteStatus {
    Trashed,
    Missing,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentDeleteItemOutcome {
    pub rel_path: String,
    pub kind: DocumentDeleteKind,
    pub status: DocumentDeleteStatus,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocumentDeleteOutcome {
    pub source_rel_path: String,
    pub items: Vec<DocumentDeleteItemOutcome>,
}

pub fn read_document(vault_path: String, document_path: String) -> Result<DocumentPayload, String> {
    let path = resolve_inside_vault(&vault_path, &document_path)?;
    let vault = resolve_inside_vault(&vault_path, ".")?;
    let content =
        fs::read_to_string(&path).map_err(|err| format!("Cannot read document: {err}"))?;
    let parts = parse_frontmatter(&content);
    let fallback = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Untitled");
    let title = semantic_title_from_parts(&parts, fallback);
    let rel_path = crate::vault::relative_slash_path(&path, &vault);
    let file_kind = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("md")
        .to_string();
    let revision = revision_for(&content);

    Ok(DocumentPayload {
        path: path.to_string_lossy().to_string(),
        rel_path,
        title,
        content,
        body: parts.body,
        meta: parts.meta,
        file_kind,
        revision,
    })
}

pub(crate) fn revision_for(content: &str) -> String {
    format!("{:x}", Sha256::digest(content.as_bytes()))
}

pub(crate) fn assert_expected_revision(
    current: &str,
    expected: Option<&str>,
) -> Result<(), IpcError> {
    if let Some(expected) = expected {
        let actual = revision_for(current);
        if actual != expected {
            return Err(IpcError {
                code: DOCUMENT_CONFLICT.to_string(),
                message: format!("expected revision {expected}, found {actual}"),
            });
        }
    }
    Ok(())
}

fn task_edit_lock(
    vault: &Path,
    path: &Path,
    expected: Option<&str>,
) -> Result<Option<AtaskWorkspaceLock>, IpcError> {
    let guard = AtaskWorkspaceLock::for_paths(vault, &[path.to_path_buf()])?;
    if let Some(workspace) = &guard {
        workspace
            .check_revision(path, expected.unwrap_or_default())
            .map_err(ipc_error)?;
    }
    Ok(guard)
}

pub fn save_document(
    vault_path: String,
    document_path: String,
    content: String,
    expected_revision: Option<String>,
) -> Result<DocumentPayload, IpcError> {
    let vault = resolve_inside_vault(&vault_path, ".")?;
    let path = resolve_inside_vault(&vault_path, &document_path)?;
    // Lock order is workspace, claim, then path lease: an opted-in task's claim must
    // not change between the provider's source check and this write. Ordinary
    // notes get `None` and keep their previous behaviour.
    let workspace = task_edit_lock(&vault, &path, expected_revision.as_deref())?;
    let mut claim = crate::task_execution_claims::guard_task_mutation(&vault, &path)?;
    let mut paths = vec![path, vault.join(".maru/versions")];
    if let Some(guard) = &claim {
        paths.extend(guard.paths());
    }
    let request = PathTransactionRequest::new(paths)?
        .with_workspace_registry()?
        .require_parent(&vault)?;
    // Keep structured inner conflicts; admission failures remain display-only.
    with_path_transactions(request, |lease| {
        Ok(save_document_in_transaction(
            workspace.as_ref(),
            lease,
            vault_path,
            document_path,
            content,
            expected_revision,
            claim.as_mut(),
        ))
    })?
}

pub(crate) fn save_document_in_transaction(
    workspace: Option<&AtaskWorkspaceLock>,
    lease: &PathTransactionLease,
    vault_path: String,
    document_path: String,
    content: String,
    expected_revision: Option<String>,
    claim: Option<&mut crate::task_execution_claims::TaskMutationGuard>,
) -> Result<DocumentPayload, IpcError> {
    save_document_in_transaction_with_completion_permit(
        workspace,
        lease,
        vault_path,
        document_path,
        content,
        expected_revision,
        claim,
        None,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn save_document_in_transaction_with_completion_permit(
    workspace: Option<&AtaskWorkspaceLock>,
    lease: &PathTransactionLease,
    vault_path: String,
    document_path: String,
    content: String,
    expected_revision: Option<String>,
    mut claim: Option<&mut crate::task_execution_claims::TaskMutationGuard>,
    completion_permit: Option<&crate::task_completion::CompletionWritePermit>,
) -> Result<DocumentPayload, IpcError> {
    lease.ensure_workspace_registry()?;
    let path = resolve_inside_vault(&vault_path, &document_path)?;
    let vault = resolve_inside_vault(&vault_path, ".")?;
    lease.ensure_covered(vec![path.clone(), vault.join(".maru/versions")])?;
    if let Some(workspace) = workspace {
        workspace.ensure_workspace(&vault)?;
        workspace
            .check_revision(&path, expected_revision.as_deref().unwrap_or_default())
            .map_err(ipc_error)?;
    }
    if let Some(guard) = &claim {
        guard.check(lease, &path)?;
    }
    assert_document_owner(&vault_path, &path)?;
    assert_maru_can_write(&vault_path, WorkspaceWriteAction::Modify)?;
    validate_managed_write(&vault_path, &document_path, &content)?;
    let previous = match fs::read_to_string(&path) {
        Ok(current) => Some(current),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => {
            return Err(format!(
                "Cannot read document before saving: {error}; check file permissions and reload the document"
            )
            .into());
        }
    };
    if let Some(current) = previous.as_deref() {
        assert_expected_revision(current, expected_revision.as_deref())?;
    } else if let Some(expected) = expected_revision.as_deref() {
        return Err(IpcError {
            code: DOCUMENT_CONFLICT.to_string(),
            message: format!("expected revision {expected}, file is missing"),
        });
    }
    crate::task_completion::guard_managed_task_write_with_permit(
        &vault,
        &path,
        previous.as_deref(),
        Some(&content),
        completion_permit,
    )?;
    lease.before_effect()?;
    // Managed roots snapshot the on-disk content before every overwrite
    // (maru-vault-graph-spec §2.4 가드 불변식) — conflict safety vs MCP co-writes.
    if is_managed_root(&vault_path) {
        if let Some(previous) = previous.as_deref() {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("document");
            write_version_snapshot_in_transaction(
                lease,
                &vault_path,
                &document_path,
                stem,
                previous,
                "managed-write auto snapshot",
            )?;
        }
    }
    // Re-assert the revision right before the write: the checks above (and the
    // managed-root snapshot read) widen the window in which an external
    // co-writer could delete or modify the file. When a revision was expected,
    // a file that vanished or changed in that window must conflict rather than
    // be silently recreated/overwritten — that is exactly this command's
    // guarantee. ponytail: shrinks the TOCTOU to the temp-file rename; the race
    // against an external deleter cannot be fully closed without OS locks it
    // does not honor.
    if workspace.is_none() && expected_revision.is_some() {
        if path.is_file() {
            let current =
                fs::read_to_string(&path).map_err(|err| format!("Cannot read document: {err}"))?;
            assert_expected_revision(&current, expected_revision.as_deref())?;
        } else {
            return Err(IpcError {
                code: DOCUMENT_CONFLICT.to_string(),
                message: format!(
                    "expected revision {}, file is missing",
                    expected_revision.as_deref().unwrap_or_default()
                ),
            });
        }
    }
    // Recheck the completion policy against the actual bytes after a snapshot
    // operation, just as the revision check above rechecks an external writer.
    let current = if let Some(guard) = workspace {
        Some(
            guard
                .read_checked(&path, expected_revision.as_deref().unwrap_or_default())
                .map_err(ipc_error)?,
        )
    } else {
        match fs::read_to_string(&path) {
            Ok(value) => Some(value),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(format!(
                "Cannot read document before replacement: {error}; check file permissions and reload the document"
            )
            .into());
            }
        }
    };
    crate::task_completion::guard_managed_task_write_with_permit(
        &vault,
        &path,
        current.as_deref(),
        Some(&content),
        completion_permit,
    )?;
    if let Some(permit) = completion_permit {
        crate::atomic_file::write_atomic_checked(&path, content.as_bytes(), 0o644, || {
            permit.check_source(false)
        })?;
    } else if let Some(workspace) = workspace {
        crate::atomic_file::write_atomic_checked(&path, content.as_bytes(), 0o644, || {
            workspace
                .check_revision(&path, expected_revision.as_deref().unwrap_or_default())
                .map_err(ipc_error)
        })?;
    } else {
        write_atomic(&path, content.as_bytes())?;
    }
    // The claim follows the note it locked: a body edit moves an Active claim
    // to NeedsReview so the provider cannot adopt into a changed source.
    if let Some(guard) = claim.as_mut() {
        guard.after_mutation(lease, &path)?;
    }
    read_document(vault_path, path.to_string_lossy().to_string()).map_err(Into::into)
}

/// Patch a single frontmatter field on disk while preserving the order and
/// comments of every other key. Sending `value: null` deletes the field.
/// This is the load-bearing primitive for the InspectorPane inline editors.
pub fn update_frontmatter_field(
    vault_path: String,
    document_path: String,
    key: String,
    value: Option<FieldInput>,
    expected_revision: Option<String>,
) -> Result<DocumentPayload, IpcError> {
    let vault = resolve_inside_vault(&vault_path, ".")?;
    let path = resolve_inside_vault(&vault_path, &document_path)?;
    // Same claim-before-lease order as `save_document`.
    let workspace = task_edit_lock(&vault, &path, expected_revision.as_deref())?;
    let mut claim = crate::task_execution_claims::guard_task_mutation(&vault, &path)?;
    let mut paths = vec![path, vault.join(".maru/versions")];
    if let Some(guard) = &claim {
        paths.extend(guard.paths());
    }
    let request = PathTransactionRequest::new(paths)?
        .with_workspace_registry()?
        .require_parent(&vault)?;
    // Keep structured inner conflicts; admission failures remain display-only.
    with_path_transactions(request, |lease| {
        Ok(update_frontmatter_field_in_transaction(
            workspace.as_ref(),
            lease,
            vault_path,
            document_path,
            key,
            value,
            expected_revision,
            claim.as_mut(),
        ))
    })?
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn update_frontmatter_field_in_transaction(
    workspace: Option<&AtaskWorkspaceLock>,
    lease: &PathTransactionLease,
    vault_path: String,
    document_path: String,
    key: String,
    value: Option<FieldInput>,
    expected_revision: Option<String>,
    mut claim: Option<&mut crate::task_execution_claims::TaskMutationGuard>,
) -> Result<DocumentPayload, IpcError> {
    lease.ensure_workspace_registry()?;
    let path = resolve_inside_vault(&vault_path, &document_path)?;
    let is_html = path
        .extension()
        .and_then(|value| value.to_str())
        .map(|value| matches!(value.to_ascii_lowercase().as_str(), "html" | "htm"))
        .unwrap_or(false);
    if is_html {
        return Err("frontmatter editing is not supported for HTML documents"
            .to_string()
            .into());
    }
    let vault = resolve_inside_vault(&vault_path, ".")?;
    lease.ensure_covered(vec![path.clone(), vault.join(".maru/versions")])?;
    if let Some(workspace) = workspace {
        workspace.ensure_workspace(&vault)?;
        workspace
            .check_revision(&path, expected_revision.as_deref().unwrap_or_default())
            .map_err(ipc_error)?;
    }
    if let Some(guard) = &claim {
        guard.check(lease, &path)?;
    }
    assert_document_owner(&vault_path, &path)?;
    assert_maru_can_write(&vault_path, WorkspaceWriteAction::Modify)?;
    let original =
        fs::read_to_string(&path).map_err(|err| format!("Cannot read document: {err}"))?;
    assert_expected_revision(&original, expected_revision.as_deref())?;
    let mapped = value.map(FrontmatterValue::from);
    let updated = update_frontmatter_content(&original, &key, mapped)?;
    crate::task_completion::guard_managed_task_write(
        &vault,
        &path,
        Some(&original),
        Some(&updated),
    )?;
    if updated != original {
        validate_managed_write(&vault_path, &document_path, &updated)?;
        lease.before_effect()?;
        if is_managed_root(&vault_path) {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("document");
            write_version_snapshot_in_transaction(
                lease,
                &vault_path,
                &document_path,
                stem,
                &original,
                "managed-write auto snapshot",
            )?;
        }
        if let Some(workspace) = workspace {
            workspace
                .replace(&path, &original, &updated)
                .map_err(ipc_error)?;
        } else {
            write_atomic(&path, updated.as_bytes())?;
        }
        if let Some(guard) = claim.as_mut() {
            guard.after_mutation(lease, &path)?;
        }
    }
    read_document(vault_path, path.to_string_lossy().to_string()).map_err(Into::into)
}

/// Optional Hub-driven prefill values. When the user picks a template +
/// guidelines in NewDocumentDialog, the resulting metadata flows here so
/// the new document carries it as proper frontmatter (no HTML comment
/// trailer). All fields are optional — empty values are not written.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateDocumentExtras {
    #[serde(default)]
    pub template_id: Option<String>,
    #[serde(default)]
    pub template_slug: Option<String>,
    #[serde(default)]
    pub template_version: Option<u32>,
    #[serde(default)]
    pub guideline_ids: Option<Vec<String>>,
    #[serde(default)]
    pub business_unit: Option<String>,
    #[serde(default)]
    pub program_id: Option<String>,
}

pub fn create_document(
    vault_path: String,
    title: String,
    doc_type: String,
    body: String,
    target_rel_path: Option<String>,
    #[allow(non_snake_case)] extras: Option<CreateDocumentExtras>,
) -> Result<CreatedDocument, String> {
    let vault = resolve_inside_vault(&vault_path, ".")?;
    let rel_path = match target_rel_path
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(target) => validate_target_rel_path(target, None)?,
        None => {
            let slug = slugify(&title);
            validate_filename_stem(&slug)?;
            format!("{slug}.md")
        }
    };
    let path = resolve_inside_vault(&vault_path, &rel_path)?;
    let _workspace = AtaskWorkspaceLock::for_paths(&vault, std::slice::from_ref(&path))?;
    let request = PathTransactionRequest::new(vec![path])?
        .with_workspace_registry()?
        .require_parent(&vault)?;
    with_path_transactions(request, |lease| {
        create_document_in_transaction(
            lease,
            vault_path,
            title,
            doc_type,
            body,
            target_rel_path,
            extras,
        )
    })
}

pub(crate) fn create_document_in_transaction(
    lease: &PathTransactionLease,
    vault_path: String,
    title: String,
    doc_type: String,
    body: String,
    target_rel_path: Option<String>,
    #[allow(non_snake_case)] extras: Option<CreateDocumentExtras>,
) -> Result<CreatedDocument, String> {
    lease.ensure_workspace_registry()?;
    let now = Utc::now().to_rfc3339();
    let rel_path = match target_rel_path
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        Some(target) => validate_target_rel_path(target, None)?,
        None => {
            let slug = slugify(&title);
            validate_filename_stem(&slug)?;
            format!("{slug}.md")
        }
    };
    let path = resolve_inside_vault(&vault_path, &rel_path)?;
    lease.ensure_covered(vec![path.clone()])?;
    assert_document_owner(&vault_path, &path)?;
    assert_maru_can_write(&vault_path, WorkspaceWriteAction::Create)?;
    if path.exists() {
        return Err("A document with that generated file name already exists".to_string());
    }

    // Frontmatter authored in deliberate order: type → status → created_at
    // → updated_at → id (+ optional Hub prefill after). build_frontmatter
    // preserves this ordering, unlike BTreeMap serialization which
    // alphabetizes.
    let mut fields: Vec<(&str, FrontmatterValue)> = vec![
        ("type", FrontmatterValue::String(doc_type)),
        ("status", FrontmatterValue::String("draft".to_string())),
        ("created_at", FrontmatterValue::String(now.clone())),
        ("updated_at", FrontmatterValue::String(now)),
        (
            "id",
            FrontmatterValue::String(format!("doc-{}", Uuid::new_v4())),
        ),
    ];

    if let Some(extras) = extras.as_ref() {
        if let Some(value) = non_empty_string(&extras.template_id) {
            fields.push(("template_id", FrontmatterValue::String(value)));
        }
        if let Some(value) = non_empty_string(&extras.template_slug) {
            fields.push(("template_slug", FrontmatterValue::String(value)));
        }
        if let Some(version) = extras.template_version {
            fields.push((
                "template_version",
                FrontmatterValue::String(format!("v{}", version)),
            ));
        }
        if let Some(value) = non_empty_string(&extras.business_unit) {
            fields.push((
                "business_unit",
                FrontmatterValue::String(format!("[[{}]]", value)),
            ));
        }
        if let Some(value) = non_empty_string(&extras.program_id) {
            fields.push(("program_id", FrontmatterValue::String(value)));
        }
        if let Some(ids) = extras.guideline_ids.as_ref() {
            let cleaned: Vec<String> = ids
                .iter()
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            if !cleaned.is_empty() {
                fields.push(("guideline_ids", FrontmatterValue::List(cleaned)));
            }
        }
    }

    let body_with_heading = format!("# {title}\n\n{body}\n");
    let content = build_frontmatter(&fields, &body_with_heading);
    validate_managed_write(&vault_path, &rel_path, &content)?;
    let vault = resolve_inside_vault(&vault_path, ".")?;
    crate::task_completion::guard_managed_task_write(&vault, &path, None, Some(&content))
        .map_err(|error| error.to_string())?;

    lease.before_effect()?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Cannot create parent directory: {err}"))?;
    }
    write_atomic(&path, content.as_bytes())?;

    Ok(CreatedDocument {
        path: path.to_string_lossy().to_string(),
        rel_path,
        title,
    })
}

fn non_empty_string(value: &Option<String>) -> Option<String> {
    value
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn validate_target_rel_path(target: &str, fallback_ext: Option<&str>) -> Result<String, String> {
    let trimmed = target.trim().trim_matches('/');
    if trimmed.is_empty() || Path::new(trimmed).is_absolute() {
        return Err("Invalid document path".to_string());
    }

    // Preserve a recognized document extension (md/markdown/html/htm) with its
    // original case; a target without one falls back to the caller's
    // extension (e.g. the source file's on move), then `.md`.
    let recognized_ext = Path::new(trimmed)
        .extension()
        .and_then(|value| value.to_str())
        .filter(|value| is_document_extension(value));
    let (without_ext, ext) = match recognized_ext {
        Some(ext) => (
            trimmed[..trimmed.len() - ext.len() - 1].to_string(),
            ext.to_string(),
        ),
        None => (
            trimmed.to_string(),
            fallback_ext.unwrap_or("md").to_string(),
        ),
    };
    let parts: Vec<&str> = without_ext.split('/').collect();
    if parts.is_empty() {
        return Err("Invalid document path".to_string());
    }

    for folder in &parts[..parts.len().saturating_sub(1)] {
        validate_folder_name(folder)?;
    }
    let stem = parts[parts.len() - 1];
    validate_filename_stem(stem)?;

    Ok(format!("{without_ext}.{ext}"))
}

pub fn move_document(
    expected_revision: String,
    vault_path: String,
    document_path: String,
    target_rel_path: String,
) -> Result<DocumentPayload, String> {
    let vault = resolve_inside_vault(&vault_path, ".")?;
    let source = resolve_inside_vault(&vault_path, &document_path)?;
    let target = validate_target_rel_path(
        &target_rel_path,
        source.extension().and_then(|s| s.to_str()),
    )?;
    let target = resolve_inside_vault(&vault_path, &target)?;
    let workspace = AtaskWorkspaceLock::for_paths(&vault, &[source.clone(), target.clone()])?;
    if let Some(guard) = &workspace {
        guard.check_revision(&source, &expected_revision)?;
    }
    let mut claim = crate::task_execution_claims::guard_task_mutation(&vault, &source)?;
    let mut paths = vec![source.clone(), target.clone(), vault.join(".maru/binder")];
    if let Some(guard) = &claim {
        paths.extend(guard.paths());
    }
    let request = PathTransactionRequest::new(paths)?
        .with_workspace_registry()?
        .require_parent(&vault)?;
    with_path_transactions(request, |lease| {
        if let Some(guard) = &claim {
            guard.check(lease, &source)?;
            guard.check_rename_target(&target)?;
        }
        let moved = move_document_in_transaction(
            workspace.as_ref(),
            &expected_revision,
            lease,
            vault_path,
            document_path,
            target_rel_path,
        )?;
        if let Some(guard) = &mut claim {
            guard.after_mutation(lease, &target)?;
        }
        Ok(moved)
    })
}

pub(crate) fn move_document_in_transaction(
    workspace: Option<&AtaskWorkspaceLock>,
    expected_revision: &str,
    lease: &PathTransactionLease,
    vault_path: String,
    document_path: String,
    target_rel_path: String,
) -> Result<DocumentPayload, String> {
    lease.ensure_workspace_registry()?;
    let source_path = resolve_inside_vault(&vault_path, &document_path)?;
    let vault = resolve_inside_vault(&vault_path, ".")?;
    if let Some(guard) = workspace {
        guard.ensure_workspace(&vault)?;
        guard.check_revision(&source_path, expected_revision)?;
    } else {
        // Ordinary renames move the current file and return its contents from the new path.
        ensure_existing_document(&source_path)?;
    }

    let source_ext = source_path.extension().and_then(|value| value.to_str());
    let rel_path = validate_target_rel_path(&target_rel_path, source_ext)?;
    let target_path = resolve_inside_vault(&vault_path, &rel_path)?;
    lease.ensure_covered(vec![
        source_path.clone(),
        target_path.clone(),
        vault.join(".maru/binder"),
    ])?;
    assert_document_owner(&vault_path, &source_path)?;
    assert_document_owner(&vault_path, &target_path)?;
    assert_maru_can_write(&vault_path, WorkspaceWriteAction::RenameMove)?;
    if paths_match(&source_path, &target_path) {
        return read_document(vault_path, source_path.to_string_lossy().to_string());
    }
    if let Some(guard) = workspace {
        guard.check_target(&target_path)?;
    } else if target_path.exists() {
        return Err("A document already exists at that path".to_string());
    }
    crate::task_completion::guard_managed_task_write(&vault, &source_path, None, None)
        .map_err(|error| error.to_string())?;
    crate::task_completion::guard_managed_task_write(&vault, &target_path, None, None)
        .map_err(|error| error.to_string())?;
    crate::task_completion::guard_managed_task_move(&vault, &source_path, &target_path)
        .map_err(|error| error.to_string())?;

    lease.before_effect()?;
    if let Some(parent) = target_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Cannot create target directory: {err}"))?;
    }
    move_file(&source_path, &target_path)?;
    if let Err(err) = rekey_document_states(&vault, &source_path, &target_path) {
        if let Err(rollback_err) = move_file(&target_path, &source_path) {
            return Err(format!(
                "Evidence Binder rekey failed after document move: {err}; move rollback failed: {rollback_err}"
            ));
        }
        return Err(format!(
            "Evidence Binder rekey failed; document move rolled back: {err}"
        ));
    }

    let payload = read_document(vault_path, target_path.to_string_lossy().to_string())?;
    if payload.rel_path != relative(&target_path, &vault) {
        return Err("Moved document resolved outside the selected workspace".to_string());
    }
    Ok(payload)
}

pub fn duplicate_document(
    vault_path: String,
    document_path: String,
) -> Result<DocumentPayload, String> {
    let vault = resolve_inside_vault(&vault_path, ".")?;
    let source = resolve_inside_vault(&vault_path, &document_path)?;
    let _workspace = AtaskWorkspaceLock::for_paths(&vault, std::slice::from_ref(&source))?;
    // Reserve the allocation directory plus the exact source's physical alias.
    let parent = source
        .parent()
        .ok_or("Document has no parent")?
        .to_path_buf();
    let request = PathTransactionRequest::new(vec![source, parent])?
        .with_workspace_registry()?
        .require_parent(&vault)?;
    with_path_transactions(request, |lease| {
        duplicate_document_in_transaction(lease, vault_path, document_path)
    })
}

pub(crate) fn duplicate_document_in_transaction(
    lease: &PathTransactionLease,
    vault_path: String,
    document_path: String,
) -> Result<DocumentPayload, String> {
    lease.ensure_workspace_registry()?;
    let source_path = resolve_inside_vault(&vault_path, &document_path)?;
    lease.ensure_covered(vec![
        source_path.clone(),
        source_path
            .parent()
            .ok_or("Document has no parent")?
            .to_path_buf(),
    ])?;
    assert_document_owner(&vault_path, &source_path)?;
    assert_maru_can_write(&vault_path, WorkspaceWriteAction::Create)?;
    ensure_existing_document(&source_path)?;
    let target_path = unique_duplicate_path(&source_path);
    let vault = resolve_inside_vault(&vault_path, ".")?;
    let markdown = source_path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("md"));
    let copied_content = if markdown {
        Some(fs::read_to_string(&source_path).map_err(|error| {
            format!("Cannot read document before duplicating: {error}; check file permissions and retry")
        })?)
    } else {
        None
    };
    crate::task_completion::guard_managed_task_write(
        &vault,
        &target_path,
        None,
        copied_content.as_deref(),
    )
    .map_err(|error| error.to_string())?;
    if is_managed_root(&vault_path) {
        let vault = resolve_inside_vault(&vault_path, ".")?;
        let content = fs::read_to_string(&source_path)
            .map_err(|err| format!("Cannot read document: {err}"))?;
        validate_managed_write(&vault_path, &relative(&target_path, &vault), &content)?;
    }
    lease.ensure_covered(vec![target_path.clone()])?;
    lease.before_effect()?;
    fs::copy(&source_path, &target_path)
        .map_err(|err| format!("Cannot duplicate document: {err}"))?;
    read_document(vault_path, target_path.to_string_lossy().to_string())
}

/// Plan a document delete (#441): the source plus every derived and metadata
/// file that records a link to it. Read-only; the dialog shows the result.
pub fn document_delete_plan(
    vault_path: String,
    document_path: String,
) -> Result<DocumentDeletePlan, IpcError> {
    let vault = resolve_inside_vault(&vault_path, ".")?;
    let source = resolve_inside_vault(&vault_path, &document_path)?;
    assert_document_owner(&vault_path, &source)?;
    assert_document_delete_allowed(&vault_path, &vault, std::slice::from_ref(&source))?;
    ensure_existing_document(&source)?;
    Ok(compute_delete_plan(&vault, &source)?)
}

/// Apply a reviewed delete plan (`trash_document`, #441): the source always, plus the checked derived and
/// metadata paths, each moved to the system Trash. The plan is recomputed in
/// the transaction; a changed fingerprint deletes nothing.
pub fn trash_document(
    vault_path: String,
    document_path: String,
    fingerprint: String,
    selected_rel_paths: Vec<String>,
) -> Result<DocumentDeleteOutcome, IpcError> {
    let vault = resolve_inside_vault(&vault_path, ".")?;
    let source = resolve_inside_vault(&vault_path, &document_path)?;
    let mut paths = vec![source];
    for rel in &selected_rel_paths {
        paths.push(resolve_inside_vault(&vault_path, rel)?);
    }
    let _workspace = AtaskWorkspaceLock::for_paths(&vault, &paths)?;
    paths.extend(export_bundle_dirs(&paths));
    let request = PathTransactionRequest::new(paths)?
        .with_workspace_registry()?
        .require_parent(&vault)?;
    // Keep structured inner conflicts; admission failures remain display-only.
    with_path_transactions(request, |lease| {
        Ok(trash_document_in_transaction(
            lease,
            vault_path,
            document_path,
            fingerprint,
            selected_rel_paths,
        ))
    })?
}

pub(crate) fn trash_document_in_transaction(
    lease: &PathTransactionLease,
    vault_path: String,
    document_path: String,
    fingerprint: String,
    selected_rel_paths: Vec<String>,
) -> Result<DocumentDeleteOutcome, IpcError> {
    lease.ensure_workspace_registry()?;
    let vault = resolve_inside_vault(&vault_path, ".")?;
    let source = resolve_inside_vault(&vault_path, &document_path)?;
    let mut selected = Vec::new();
    for rel in &selected_rel_paths {
        selected.push(resolve_inside_vault(&vault_path, rel)?);
    }
    let mut covered = vec![source.clone()];
    covered.extend(selected.iter().cloned());
    covered.extend(export_bundle_dirs(&covered));
    lease.ensure_covered(covered.clone())?;
    for path in &covered {
        assert_document_owner(&vault_path, path)?;
        crate::task_completion::guard_managed_task_write(&vault, path, None, None)?;
    }
    assert_document_delete_allowed(&vault_path, &vault, &covered)?;
    if fs::symlink_metadata(&source).is_err() {
        return Err(stale_delete_plan("the document no longer exists"));
    }
    ensure_existing_document(&source)?;
    let plan = compute_delete_plan(&vault, &source)?;
    if plan.fingerprint != fingerprint {
        return Err(stale_delete_plan(
            "files changed since the plan was reviewed",
        ));
    }
    let listed: Vec<&DocumentDeleteItem> = plan.derived.iter().chain(&plan.metadata).collect();
    let selected_rels: Vec<String> = selected
        .iter()
        .map(|path| relative_slash(path, &vault))
        .collect();
    for rel in &selected_rels {
        if *rel != plan.source.rel_path && !listed.iter().any(|item| item.rel_path == *rel) {
            return Err(IpcError::from(format!(
                "Not in the reviewed delete plan: {rel}"
            )));
        }
    }

    lease.before_effect()?;
    crate::workspace_files::move_path_to_system_trash(&source)
        .map_err(|err| IpcError::from(format!("Cannot move document to Trash: {err}")))?;
    let mut items = vec![DocumentDeleteItemOutcome {
        rel_path: plan.source.rel_path.clone(),
        kind: DocumentDeleteKind::Source,
        status: DocumentDeleteStatus::Trashed,
        error: None,
    }];
    let mut bundle_touched = None;
    for item in listed {
        if !selected_rels.contains(&item.rel_path) {
            continue;
        }
        let path = vault.join(&item.rel_path);
        if matches!(
            item.kind,
            DocumentDeleteKind::ExportManifest | DocumentDeleteKind::ExportOutput
        ) {
            bundle_touched = path.parent().map(Path::to_path_buf);
        }
        let (status, error) = if fs::symlink_metadata(&path).is_err() {
            (DocumentDeleteStatus::Missing, None)
        } else {
            match crate::workspace_files::move_path_to_system_trash(&path) {
                Ok(()) => (DocumentDeleteStatus::Trashed, None),
                Err(err) => (DocumentDeleteStatus::Failed, Some(err)),
            }
        };
        items.push(DocumentDeleteItemOutcome {
            rel_path: item.rel_path.clone(),
            kind: item.kind,
            status,
            error,
        });
    }
    // The .exports folder goes only when nothing else is left in it.
    if let Some(bundle) = bundle_touched {
        let empty = fs::read_dir(&bundle)
            .map(|mut entries| entries.next().is_none())
            .unwrap_or(false);
        if empty {
            let _ = fs::remove_dir(&bundle);
        }
    }
    Ok(DocumentDeleteOutcome {
        source_rel_path: plan.source.rel_path,
        items,
    })
}

/// `.exports` folders holding selected paths: apply may remove them once empty.
fn export_bundle_dirs(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = paths
        .iter()
        .filter_map(|path| path.parent())
        .filter(|parent| {
            parent
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(".exports"))
        })
        .map(Path::to_path_buf)
        .collect();
    dirs.sort();
    dirs.dedup();
    dirs
}

fn stale_delete_plan(reason: &str) -> IpcError {
    IpcError {
        code: DOCUMENT_DELETE_STALE.to_string(),
        message: reason.to_string(),
    }
}

fn refused_delete(reason: String) -> IpcError {
    IpcError {
        code: DOCUMENT_DELETE_REFUSED.to_string(),
        message: reason,
    }
}

/// Delete capability, the managed-vault rule (note deletion stays MCP-only)
/// and the promoted-draft guard, for the source and every selected path.
fn assert_document_delete_allowed(
    vault_path: &str,
    vault: &Path,
    paths: &[PathBuf],
) -> Result<(), IpcError> {
    if is_managed_root(vault_path) || is_managed_root(&vault.to_string_lossy()) {
        return Err(refused_delete(
            "managed vault: note deletion stays MCP-only".to_string(),
        ));
    }
    assert_maru_can_write(vault_path, WorkspaceWriteAction::Delete)?;
    // Fail closed: unreadable draft metadata may hide a promoted target.
    let promoted = crate::drafts::promoted_doc_targets(vault)?;
    for path in paths {
        if promoted
            .iter()
            .any(|protected| protected == path || protected.starts_with(path))
        {
            return Err(refused_delete(format!(
                "promoted draft target - relink or discard the draft first: {}",
                relative_slash(path, vault)
            )));
        }
    }
    Ok(())
}

/// Largest version or manifest file the plan reads to find a link.
const DELETE_PLAN_READ_CAP: u64 = 8 * 1024 * 1024;

fn compute_delete_plan(vault: &Path, source: &Path) -> Result<DocumentDeletePlan, String> {
    let source_rel = relative_slash(source, vault);
    let source_item = delete_item(
        vault,
        source,
        DocumentDeleteKind::Source,
        "selected document",
    )?;
    let mut seen = vec![source_rel.clone()];
    let mut derived = Vec::new();
    let mut metadata = Vec::new();
    let mut kept = Vec::new();
    let mut push = |list: &mut Vec<DocumentDeleteItem>, path: &Path, kind, evidence: &str| {
        let rel = relative_slash(path, vault);
        if seen.contains(&rel) {
            return Ok::<(), String>(());
        }
        seen.push(rel);
        list.push(delete_item(vault, path, kind, evidence)?);
        Ok(())
    };

    // Export bundle: only a manifest whose `source` is this document.
    let stem = source
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("export");
    let bundle = source
        .parent()
        .unwrap_or(vault)
        .join(format!("{stem}.exports"));
    let manifest_path = bundle.join("manifest.yaml");
    if is_regular_file(&manifest_path) && within_read_cap(&manifest_path) {
        if let Ok(manifest) = crate::export::manifest::load_manifest(&manifest_path) {
            if stored_path_matches(&manifest.source, vault, source, &source_rel) {
                push(
                    &mut derived,
                    &manifest_path,
                    DocumentDeleteKind::ExportManifest,
                    "manifest.yaml source",
                )?;
                let mut listed = vec![manifest_path.clone()];
                for output in &manifest.outputs {
                    let Some(path) = inside(vault, &output.path) else {
                        continue;
                    };
                    if path.parent() != Some(bundle.as_path())
                        || fs::symlink_metadata(&path).is_err()
                    {
                        continue;
                    }
                    listed.push(path.clone());
                    push(
                        &mut derived,
                        &path,
                        DocumentDeleteKind::ExportOutput,
                        "manifest.yaml outputs",
                    )?;
                }
                if let Ok(entries) = fs::read_dir(&bundle) {
                    let mut others: Vec<PathBuf> = entries
                        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                        .filter(|path| !listed.contains(path))
                        .collect();
                    others.sort();
                    for path in others {
                        push(
                            &mut kept,
                            &path,
                            DocumentDeleteKind::ExportUnlisted,
                            "not listed in manifest.yaml",
                        )?;
                    }
                }
            }
        }
    }

    // Version snapshots: frontmatter `version_of` equal to the relPath.
    let versions = vault.join(".maru").join("versions");
    if let Ok(entries) = fs::read_dir(&versions) {
        let mut files: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|path| is_regular_file(path) && within_read_cap(path))
            .collect();
        files.sort();
        for path in files {
            let Ok(content) = fs::read_to_string(&path) else {
                continue;
            };
            let parts = parse_frontmatter(&content);
            if parts.meta.get("version_of").and_then(Value::as_str) == Some(source_rel.as_str()) {
                push(
                    &mut derived,
                    &path,
                    DocumentDeleteKind::Version,
                    "version_of",
                )?;
            }
        }
    }

    // Studio: this document's state folder, and the filled HWPX it recorded.
    // The package snapshot is a version snapshot, listed above by version_of.
    // Filled outputs are named after the template, so one that another
    // Studio state also records is shared and kept.
    let vault_text = vault.to_string_lossy().to_string();
    let (states, unreadable) = crate::studio::studio_state_dirs(&vault_text)?;
    let filled_dir = vault.join(".maru").join("studio").join("filled");
    let output_of = |state: &crate::studio::StudioState| {
        state
            .hwp_fields
            .last_output_path
            .as_deref()
            .and_then(|stored| inside(vault, stored))
            .filter(|path| path.parent() == Some(filled_dir.as_path()) && is_regular_file(path))
    };
    let owns = |state: &crate::studio::StudioState| {
        state
            .source
            .document_path
            .as_deref()
            .is_some_and(|stored| stored_path_matches(stored, vault, source, &source_rel))
    };
    for (dir, state) in &states {
        if !owns(state) {
            continue;
        }
        if let Some(path) = output_of(state) {
            // A state that does not parse may still record this output; keep it.
            let name = path
                .file_name()
                .and_then(|name| name.to_str())
                .unwrap_or_default();
            let shared = states
                .iter()
                .any(|(_, other)| !owns(other) && output_of(other).as_ref() == Some(&path))
                || unreadable.iter().any(|raw| raw.contains(name));
            if shared {
                push(
                    &mut kept,
                    &path,
                    DocumentDeleteKind::StudioOutput,
                    "also recorded by another Studio state",
                )?;
            } else {
                push(
                    &mut derived,
                    &path,
                    DocumentDeleteKind::StudioOutput,
                    "Studio hwpFields.lastOutputPath",
                )?;
            }
        }
        push(
            &mut metadata,
            dir,
            DocumentDeleteKind::StudioState,
            "Studio source.documentPath",
        )?;
    }

    // Evidence Binder state recorded for this document.
    for (path, document_path) in crate::evidence_binder::binder_state_document_paths(vault)? {
        if stored_path_matches(&document_path, vault, source, &source_rel) {
            push(
                &mut metadata,
                &path,
                DocumentDeleteKind::BinderState,
                "Binder documentPath",
            )?;
        }
    }

    // KG refs cache keyed by the relPath hash.
    let kg_cache = crate::kg_refs::cache_file_for_document(vault, &source_rel);
    if is_regular_file(&kg_cache) {
        push(
            &mut metadata,
            &kg_cache,
            DocumentDeleteKind::KgCache,
            "kg-cache sha256(relPath)",
        )?;
    }

    let fingerprint = delete_plan_fingerprint(vault, &source_item, &derived, &metadata, &kept);
    Ok(DocumentDeletePlan {
        source: source_item,
        derived,
        metadata,
        kept,
        fingerprint,
    })
}

/// True when a stored link names exactly this document: a relative path equal
/// to the relPath, or an absolute path whose canonical parent and file name
/// match (so /var and /private/var agree, but a symlink is not followed).
fn stored_path_matches(stored: &str, vault: &Path, source: &Path, source_rel: &str) -> bool {
    let stored = stored.trim();
    if stored.is_empty() {
        return false;
    }
    let candidate = Path::new(stored);
    if !candidate.is_absolute() {
        let rel = stored.replace('\\', "/");
        let rel = rel.trim_start_matches("./").trim_matches('/');
        return rel == source_rel;
    }
    let candidate = crate::vault::lexical_normalize(candidate);
    if candidate == source {
        return true;
    }
    match (
        candidate
            .parent()
            .and_then(|parent| parent.canonicalize().ok()),
        source
            .parent()
            .and_then(|parent| parent.canonicalize().ok()),
    ) {
        (Some(left), Some(right)) => {
            left == right && candidate.file_name() == source.file_name() && left.starts_with(vault)
        }
        _ => false,
    }
}

/// A recorded path resolved inside the workspace, or None.
fn inside(vault: &Path, stored: &str) -> Option<PathBuf> {
    let stored = stored.trim();
    if stored.is_empty() {
        return None;
    }
    resolve_inside_vault(&vault.to_string_lossy(), stored)
        .ok()
        .filter(|path| path != vault)
}

fn is_regular_file(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .map(|metadata| metadata.file_type().is_file())
        .unwrap_or(false)
}

fn within_read_cap(path: &Path) -> bool {
    fs::metadata(path)
        .map(|metadata| metadata.len() <= DELETE_PLAN_READ_CAP)
        .unwrap_or(false)
}

fn relative_slash(path: &Path, vault: &Path) -> String {
    relative(path, vault).replace('\\', "/")
}

fn delete_item(
    vault: &Path,
    path: &Path,
    kind: DocumentDeleteKind,
    evidence: &str,
) -> Result<DocumentDeleteItem, String> {
    let metadata = fs::symlink_metadata(path)
        .map_err(|err| format!("Cannot inspect {}: {err}", path.display()))?;
    let size_bytes = if metadata.is_dir() {
        walkdir::WalkDir::new(path)
            .follow_links(false)
            .into_iter()
            .filter_map(Result::ok)
            .filter_map(|entry| entry.metadata().ok())
            .filter(|metadata| metadata.is_file())
            .map(|metadata| metadata.len())
            .sum()
    } else {
        metadata.len()
    };
    Ok(DocumentDeleteItem {
        rel_path: relative_slash(path, vault),
        kind,
        size_bytes,
        is_dir: metadata.is_dir(),
        evidence: evidence.to_string(),
    })
}

/// Hash of (relPath, size, mtime) for every item the dialog shows. A folder
/// contributes each nested entry, so a change anywhere inside it is stale.
fn delete_plan_fingerprint(
    vault: &Path,
    source: &DocumentDeleteItem,
    derived: &[DocumentDeleteItem],
    metadata: &[DocumentDeleteItem],
    kept: &[DocumentDeleteItem],
) -> String {
    let mut hasher = Sha256::new();
    let groups = [
        ("source", std::slice::from_ref(source)),
        ("derived", derived),
        ("metadata", metadata),
        ("kept", kept),
    ];
    for (group, items) in groups {
        for item in items {
            for entry in walkdir::WalkDir::new(vault.join(&item.rel_path))
                .follow_links(false)
                .follow_root_links(false)
                .sort_by_file_name()
                .into_iter()
                .filter_map(Result::ok)
            {
                let Ok(metadata) = entry.metadata() else {
                    continue;
                };
                let mtime = metadata
                    .modified()
                    .ok()
                    .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|duration| duration.as_nanos())
                    .unwrap_or_default();
                hasher.update(format!(
                    "{group}\t{}\t{}\t{mtime}\t{}\n",
                    relative_slash(entry.path(), vault),
                    metadata.len(),
                    metadata.is_dir()
                ));
            }
        }
    }
    format!("{:x}", hasher.finalize())
}

fn ensure_existing_document(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Err("Document file does not exist".to_string());
    }
    if !path.is_file() {
        return Err("Document path is not a file".to_string());
    }
    Ok(())
}

fn paths_match(left: &Path, right: &Path) -> bool {
    left == right || left.canonicalize().ok() == right.canonicalize().ok()
}

fn move_file(source_path: &Path, target_path: &Path) -> Result<(), String> {
    match fs::rename(source_path, target_path) {
        Ok(()) => Ok(()),
        Err(rename_err) => {
            fs::copy(source_path, target_path).map_err(|copy_err| {
                format!("Cannot move document: {rename_err}; copy fallback failed: {copy_err}")
            })?;
            fs::remove_file(source_path)
                .map_err(|remove_err| format!("Cannot remove original after move: {remove_err}"))
        }
    }
}

fn unique_duplicate_path(source_path: &Path) -> PathBuf {
    let parent = source_path.parent().unwrap_or_else(|| Path::new(""));
    let stem = source_path
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("document");
    let ext = source_path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("md");
    let mut counter = 1;
    loop {
        let suffix = if counter == 1 {
            "-copy".to_string()
        } else {
            format!("-copy-{counter}")
        };
        let candidate = parent.join(format!("{stem}{suffix}.{ext}"));
        if !candidate.exists() {
            return candidate;
        }
        counter += 1;
    }
}

pub fn create_version(
    vault_path: String,
    document_path: String,
    title: String,
    content: String,
    summary: String,
) -> Result<VersionSnapshot, String> {
    let vault = resolve_inside_vault(&vault_path, ".")?;
    let path = resolve_inside_vault(&vault_path, &document_path)?;
    let request = PathTransactionRequest::new(vec![path, vault.join(".maru/versions")])?
        .with_workspace_registry()?
        .require_parent(&vault)?;
    with_path_transactions(request, |lease| {
        create_version_in_transaction(lease, vault_path, document_path, title, content, summary)
    })
}

pub(crate) fn create_version_in_transaction(
    lease: &PathTransactionLease,
    vault_path: String,
    document_path: String,
    title: String,
    content: String,
    summary: String,
) -> Result<VersionSnapshot, String> {
    lease.ensure_workspace_registry()?;
    let source_path = resolve_inside_vault(&vault_path, &document_path)?;
    let vault = resolve_inside_vault(&vault_path, ".")?;
    lease.ensure_covered(vec![source_path.clone(), vault.join(".maru/versions")])?;
    assert_document_owner(&vault_path, &source_path)?;
    assert_maru_can_write(&vault_path, WorkspaceWriteAction::Create)?;
    write_version_snapshot_in_transaction(
        lease,
        &vault_path,
        &document_path,
        &title,
        &content,
        &summary,
    )
}

/// Snapshot-writing body of create_version, shared with the managed-write
/// path (which snapshots the on-disk content before every overwrite —
/// maru-vault-graph-spec §2.4 가드 불변식). No capability assert here; the
/// command wrapper and the managed gate each own their own checks.
#[allow(dead_code)] // Independent synchronous API; admitted writers borrow the adapter below.
pub(crate) fn write_version_snapshot(
    vault_path: &str,
    document_path: &str,
    title: &str,
    content: &str,
    summary: &str,
) -> Result<VersionSnapshot, String> {
    let vault = resolve_inside_vault(vault_path, ".")?;
    let source = resolve_inside_vault(vault_path, document_path)?;
    let request = PathTransactionRequest::new(vec![source, vault.join(".maru/versions")])?
        .require_parent(&vault)?;
    with_path_transactions(request, |lease| {
        write_version_snapshot_in_transaction(
            lease,
            vault_path,
            document_path,
            title,
            content,
            summary,
        )
    })
}

pub(crate) fn write_version_snapshot_in_transaction(
    lease: &PathTransactionLease,
    vault_path: &str,
    document_path: &str,
    title: &str,
    content: &str,
    summary: &str,
) -> Result<VersionSnapshot, String> {
    let source_path = resolve_inside_vault(vault_path, document_path)?;
    let vault = resolve_inside_vault(vault_path, ".")?;
    let stem = source_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("document");
    let ext = source_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("md");
    let timestamp = Utc::now();
    let version_dir = vault.join(".maru").join("versions");
    lease.ensure_covered(vec![source_path.clone(), version_dir.clone()])?;
    lease.before_effect()?;
    fs::create_dir_all(&version_dir)
        .map_err(|err| format!("Cannot create version directory: {err}"))?;
    let file_name = format!(
        "{stem}-{}-{}.{}",
        timestamp.format("%Y%m%d-%H%M%S%.3f"),
        Uuid::new_v4().simple(),
        ext
    );
    let version_path = version_dir.join(file_name);

    let body = if content.trim_start().starts_with("---\n") {
        parse_frontmatter(content).body
    } else {
        content.to_string()
    };
    let snapshot_title = format!("{title} - {}", timestamp.format("%Y.%m.%d %H:%M"));

    let fields = vec![
        ("type", FrontmatterValue::String("Version".to_string())),
        ("status", FrontmatterValue::String("snapshot".to_string())),
        (
            "version_of",
            FrontmatterValue::String(relative(&source_path, &vault)),
        ),
        ("summary", FrontmatterValue::String(summary.to_string())),
        (
            "created_at",
            FrontmatterValue::String(timestamp.to_rfc3339()),
        ),
    ];
    let body_with_heading = format!("# {snapshot_title}\n\n{body}");
    let snapshot = build_frontmatter(&fields, &body_with_heading);

    crate::maru_dir::layout_maintenance::check_cap_write(
        crate::maru_dir::MaruRoot::Workspace,
        "versions",
        snapshot.len() as u64,
    )?;
    write_atomic(&version_path, snapshot.as_bytes())?;
    crate::maru_dir::layout_maintenance::maintain_layout_cap(
        &vault.join(".maru"),
        crate::maru_dir::MaruRoot::Workspace,
        "versions",
        &version_path,
    );

    Ok(VersionSnapshot {
        path: version_path.to_string_lossy().to_string(),
        rel_path: relative(&version_path, &vault),
        title: snapshot_title,
        created_at: timestamp.to_rfc3339(),
    })
}

fn relative(path: &Path, vault: &Path) -> String {
    crate::vault::relative_slash_path(path, vault)
}

/// IPC scheduling boundary; synchronous domain/CLI APIs remain available.
pub mod ipc {
    use super::*;
    #[tauri::command]
    pub async fn read_document(
        vault_path: String,
        document_path: String,
    ) -> Result<DocumentPayload, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(&[PathBuf::from(&vault_path)], "worker:read_document");
            super::read_document(vault_path, document_path)
        })
        .await
        .map_err(|err| format!("read_document_task_failed: {err}"))?
    }
    #[tauri::command]
    pub async fn save_document(
        vault_path: String,
        document_path: String,
        content: String,
        expected_revision: Option<String>,
    ) -> Result<DocumentPayload, IpcError> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(&[PathBuf::from(&vault_path)], "worker:save_document");
            super::save_document(vault_path, document_path, content, expected_revision)
        })
        .await
        .map_err(|err| IpcError::from(format!("save_document_task_failed: {err}")))?
    }
    #[tauri::command]
    pub async fn update_frontmatter_field(
        vault_path: String,
        document_path: String,
        key: String,
        value: Option<FieldInput>,
        expected_revision: Option<String>,
    ) -> Result<DocumentPayload, IpcError> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&vault_path)],
                "worker:update_frontmatter_field",
            );
            super::update_frontmatter_field(
                vault_path,
                document_path,
                key,
                value,
                expected_revision,
            )
        })
        .await
        .map_err(|err| IpcError::from(format!("update_frontmatter_field_task_failed: {err}")))?
    }
    #[tauri::command]
    pub async fn create_document(
        vault_path: String,
        title: String,
        doc_type: String,
        body: String,
        target_rel_path: Option<String>,
        #[allow(non_snake_case)] extras: Option<CreateDocumentExtras>,
    ) -> Result<CreatedDocument, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&vault_path)],
                "worker:create_document",
            );
            super::create_document(vault_path, title, doc_type, body, target_rel_path, extras)
        })
        .await
        .map_err(|err| format!("create_document_task_failed: {err}"))?
    }
    #[tauri::command]
    pub async fn move_document(
        expected_revision: String,
        vault_path: String,
        document_path: String,
        target_rel_path: String,
    ) -> Result<DocumentPayload, crate::ipc_error::IpcError> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(&[PathBuf::from(&vault_path)], "worker:move_document");
            super::move_document(
                expected_revision,
                vault_path,
                document_path,
                target_rel_path,
            )
        })
        .await
        .map_err(|err| format!("move_document_task_failed: {err}"))?
        .map_err(crate::atask_lock::ipc_error)
    }
    #[tauri::command]
    pub async fn duplicate_document(
        vault_path: String,
        document_path: String,
    ) -> Result<DocumentPayload, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&vault_path)],
                "worker:duplicate_document",
            );
            super::duplicate_document(vault_path, document_path)
        })
        .await
        .map_err(|err| format!("duplicate_document_task_failed: {err}"))?
    }
    #[tauri::command]
    pub async fn document_delete_plan(
        vault_path: String,
        document_path: String,
    ) -> Result<DocumentDeletePlan, IpcError> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&vault_path)],
                "worker:document_delete_plan",
            );
            super::document_delete_plan(vault_path, document_path)
        })
        .await
        .map_err(|err| IpcError::from(format!("document_delete_plan_task_failed: {err}")))?
    }
    #[tauri::command]
    pub async fn trash_document(
        vault_path: String,
        document_path: String,
        fingerprint: String,
        selected_rel_paths: Vec<String>,
    ) -> Result<DocumentDeleteOutcome, IpcError> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&vault_path)],
                "worker:trash_document",
            );
            super::trash_document(vault_path, document_path, fingerprint, selected_rel_paths)
        })
        .await
        .map_err(|err| IpcError::from(format!("trash_document_task_failed: {err}")))?
    }
    #[tauri::command]
    pub async fn create_version(
        vault_path: String,
        document_path: String,
        title: String,
        content: String,
        summary: String,
    ) -> Result<VersionSnapshot, String> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&vault_path)],
                "worker:create_version",
            );
            super::create_version(vault_path, document_path, title, content, summary)
        })
        .await
        .map_err(|err| format!("create_version_task_failed: {err}"))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    /// The Phase 0 verification gate as a unit test: a real-world Korean
    /// frontmatter note read by maru and written back unchanged must
    /// produce byte-identical output. If this ever breaks, Obsidian users
    /// pointing maru at their vault will see frontmatter mangle.
    #[test]
    fn read_then_save_unchanged_is_byte_identical() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_string_lossy().to_string();

        let original = "---\n\
            title: 제주한라대 RISE 2026\n\
            status: 진행중\n\
            tags:\n  - 보고서\n  - 행정\n\
            author: 이영준 (李永俊)\n\
            project: \"[[Maru]]\"\n\
            ---\n\
            # 본문\n\
            \n\
            한국어 + 한자(重要) + emoji 🌊 + KaTeX $\\sum$ 모두 보존되어야 함.\n";
        fs::write(tmp.path().join("note.md"), original).unwrap();

        let payload = read_document(root.clone(), "note.md".to_string()).unwrap();
        // The raw content surfaced to React must equal what's on disk —
        // any normalization in read would break byte-identity.
        assert_eq!(
            payload.content, original,
            "read_document.content must match disk byte-for-byte"
        );

        save_document(
            root.clone(),
            payload.path.clone(),
            payload.content.clone(),
            Some(payload.revision.clone()),
        )
        .unwrap();

        let after = fs::read_to_string(tmp.path().join("note.md")).unwrap();
        assert_eq!(
            after, original,
            "read→save with unchanged content must be byte-identical (frontmatter order, comments, trailing newline all preserved)"
        );
    }

    #[test]
    fn semantic_title_matches_vault_scan_for_frontmatter_only_document() {
        // The scan covers the folder of the workspace registry, which other tests
        // move while they hold this lock.
        let _home = crate::skill_host::fs::test_maru_home_lock();
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_string_lossy().to_string();
        let original =
            "---\ntitle: '  Frontmatter title  '\nstatus: draft\n---\nNo heading here.\n";
        fs::write(tmp.path().join("note.md"), original).unwrap();

        let scanned = crate::vault::scan_vault(root.clone(), None).unwrap();
        let opened = read_document(root, "note.md".to_string()).unwrap();

        assert_eq!(scanned[0].title, "Frontmatter title");
        assert_eq!(opened.title, scanned[0].title);
        assert_eq!(opened.content, original);
        assert_eq!(opened.body, "No heading here.\n");
        assert_eq!(
            opened.meta.get("status").and_then(Value::as_str),
            Some("draft")
        );
        assert_eq!(opened.file_kind, "md");
    }

    #[test]
    fn save_rejects_stale_revision() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_string_lossy().to_string();
        fs::write(tmp.path().join("note.md"), "# Original\n").unwrap();
        let opened = read_document(root.clone(), "note.md".to_string()).unwrap();
        fs::write(tmp.path().join("note.md"), "# External edit\n").unwrap();

        let error = save_document(
            root,
            "note.md".to_string(),
            "# Maru edit\n".to_string(),
            Some(opened.revision),
        )
        .unwrap_err();

        assert_eq!(error.code, DOCUMENT_CONFLICT);
        assert!(error.to_string().starts_with("document_conflict:"));
        assert_eq!(
            fs::read_to_string(tmp.path().join("note.md")).unwrap(),
            "# External edit\n"
        );
    }

    /// update_frontmatter_field is the InspectorPane backend — a single-field
    /// patch must touch only that key, leaving order/comments/values of every
    /// other field byte-identical.
    #[test]
    fn update_frontmatter_field_isolates_changes() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_string_lossy().to_string();
        let original = "---\n\
            title: 제주한라대 RISE 2026\n\
            status: 진행중\n\
            # 내부 메모 — 외부 공개 X\n\
            tags:\n  - 보고서\n  - 행정\n\
            author: 이영준 (李永俊)\n\
            ---\n\
            # 본문\n\nhello\n";
        fs::write(tmp.path().join("note.md"), original).unwrap();

        let payload = update_frontmatter_field(
            root.clone(),
            "note.md".to_string(),
            "status".to_string(),
            Some(FieldInput::Str("완료".to_string())),
            None,
        )
        .unwrap();

        // Title, comment, tags, author all preserved verbatim.
        assert!(payload.content.contains("title: 제주한라대 RISE 2026"));
        assert!(payload.content.contains("# 내부 메모 — 외부 공개 X"));
        assert!(payload.content.contains("- 보고서"));
        assert!(payload.content.contains("- 행정"));
        assert!(payload.content.contains("author: 이영준 (李永俊)"));
        // Status updated.
        assert!(payload.content.contains("status: 완료"));
        assert!(!payload.content.contains("status: 진행중"));
        // Order preserved.
        let title_pos = payload.content.find("title:").unwrap();
        let status_pos = payload.content.find("status:").unwrap();
        let tags_pos = payload.content.find("tags:").unwrap();
        let author_pos = payload.content.find("author:").unwrap();
        assert!(title_pos < status_pos);
        assert!(status_pos < tags_pos);
        assert!(tags_pos < author_pos);
        // Body intact + trailing newline preserved.
        assert!(payload.content.contains("# 본문"));
        assert!(payload.content.ends_with('\n'));
    }

    /// Updating a list-typed field (tags) must round-trip the array form.
    #[test]
    fn update_frontmatter_field_list_round_trips() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_string_lossy().to_string();
        let original = "---\nstatus: draft\ntags:\n  - old\n---\n# X\n";
        fs::write(tmp.path().join("note.md"), original).unwrap();

        let payload = update_frontmatter_field(
            root,
            "note.md".to_string(),
            "tags".to_string(),
            Some(FieldInput::List(vec![
                "alpha".to_string(),
                "beta".to_string(),
            ])),
            None,
        )
        .unwrap();

        assert!(payload.content.contains("- \"alpha\""));
        assert!(payload.content.contains("- \"beta\""));
        assert!(!payload.content.contains("- old"));
        assert!(payload.content.contains("status: draft"));
    }

    /// Sending None must delete the key without disturbing siblings.
    #[test]
    fn update_frontmatter_field_null_deletes() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_string_lossy().to_string();
        let original = "---\ntitle: keep\nephemeral: drop\nstatus: keep\n---\n# X\n";
        fs::write(tmp.path().join("note.md"), original).unwrap();

        let payload = update_frontmatter_field(
            root,
            "note.md".to_string(),
            "ephemeral".to_string(),
            None,
            None,
        )
        .unwrap();

        assert!(!payload.content.contains("ephemeral"));
        assert!(payload.content.contains("title: keep"));
        assert!(payload.content.contains("status: keep"));
    }

    #[test]
    fn create_document_emits_deterministic_field_order() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_string_lossy().to_string();

        let created = create_document(
            root.clone(),
            "테스트 문서".to_string(),
            "meeting".to_string(),
            "본문".to_string(),
            None,
            None,
        )
        .unwrap();

        let content = fs::read_to_string(tmp.path().join(&created.rel_path)).unwrap();
        // Field order must be type → status → created_at → updated_at → id.
        // BTreeMap-based serialization (the prior bug) would alphabetize them.
        let type_pos = content.find("\ntype:").unwrap_or(0);
        let status_pos = content.find("\nstatus:").unwrap_or(0);
        let created_pos = content.find("\ncreated_at:").unwrap_or(0);
        let updated_pos = content.find("\nupdated_at:").unwrap_or(0);
        let id_pos = content.find("\nid:").unwrap_or(0);
        assert!(type_pos < status_pos, "type must precede status");
        assert!(status_pos < created_pos, "status must precede created_at");
        assert!(
            created_pos < updated_pos,
            "created_at must precede updated_at"
        );
        assert!(updated_pos < id_pos, "updated_at must precede id");

        // Korean title must round-trip through slugify + write.
        assert!(
            created.rel_path.ends_with(".md"),
            "rel_path must end with .md"
        );
    }

    #[test]
    fn create_document_accepts_valid_nested_target_path() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_string_lossy().to_string();

        let created = create_document(
            root,
            "새 회의록".to_string(),
            "meeting".to_string(),
            "".to_string(),
            Some("meetings/새 회의록".to_string()),
            None,
        )
        .unwrap();

        assert_eq!(created.rel_path, "meetings/새 회의록.md");
        assert!(tmp.path().join("meetings").join("새 회의록.md").exists());
    }

    #[test]
    fn create_document_rejects_unsafe_target_path() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_string_lossy().to_string();

        let traversal = create_document(
            root.clone(),
            "Bad".to_string(),
            "reference".to_string(),
            "".to_string(),
            Some("../Bad".to_string()),
            None,
        );
        assert!(traversal.is_err());

        let reserved = create_document(
            root,
            "Bad".to_string(),
            "reference".to_string(),
            "".to_string(),
            Some("projects/CON".to_string()),
            None,
        );
        assert!(reserved.is_err());
    }

    #[test]
    fn create_document_emits_hub_prefill_in_deterministic_order() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_string_lossy().to_string();
        let created = create_document(
            root,
            "Y2-2 중간보고".to_string(),
            "report".to_string(),
            "본문".to_string(),
            None,
            Some(CreateDocumentExtras {
                template_id: Some("tpl_01HZ8FX9TESTTEMPLATEABC123".to_string()),
                template_slug: Some("business-plan-default".to_string()),
                template_version: Some(1),
                guideline_ids: Some(vec![
                    "gdl_gaejosik".to_string(),
                    "gdl_vocational_writing_style".to_string(),
                ]),
                business_unit: Some("koica-tiu".to_string()),
                program_id: Some("prg_01HZ8FX9KOICATIU000000001".to_string()),
            }),
        )
        .unwrap();
        let content = fs::read_to_string(tmp.path().join(&created.rel_path)).unwrap();

        // Deterministic order: core fields first, then Hub prefill in spec
        // order (template_id → template_slug → template_version →
        // business_unit → program_id → guideline_ids).
        let positions = [
            "\ntype:",
            "\nstatus:",
            "\ncreated_at:",
            "\nupdated_at:",
            "\nid:",
            "\ntemplate_id:",
            "\ntemplate_slug:",
            "\ntemplate_version:",
            "\nbusiness_unit:",
            "\nprogram_id:",
            "\nguideline_ids:",
        ];
        let mut last = 0;
        for key in positions {
            let pos = content
                .find(key)
                .unwrap_or_else(|| panic!("missing field {key} in:\n{content}"));
            assert!(pos > last, "field {key} out of order");
            last = pos;
        }
        assert!(content.contains("business_unit: \"[[koica-tiu]]\""));
        assert!(content.contains("template_version: v1"));
        assert!(content.contains("- \"gdl_gaejosik\""));
        assert!(content.contains("- \"gdl_vocational_writing_style\""));
    }

    #[test]
    fn create_document_skips_empty_extras() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_string_lossy().to_string();
        let created = create_document(
            root,
            "noop".to_string(),
            "reference".to_string(),
            "".to_string(),
            None,
            Some(CreateDocumentExtras {
                template_id: Some("   ".to_string()),
                template_slug: None,
                template_version: None,
                guideline_ids: Some(vec!["".to_string(), "  ".to_string()]),
                business_unit: None,
                program_id: None,
            }),
        )
        .unwrap();
        let content = fs::read_to_string(tmp.path().join(&created.rel_path)).unwrap();
        assert!(!content.contains("template_id:"));
        assert!(!content.contains("template_slug:"));
        assert!(!content.contains("guideline_ids:"));
    }

    #[test]
    fn move_document_preserves_newer_non_task_bytes() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_string_lossy().into_owned();
        let source = tmp.path().join("notes/weekly.md");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "# Weekly\n").unwrap();
        let opened = read_document(root.clone(), "notes/weekly.md".into()).unwrap();
        let latest = "# Updated externally\n";
        fs::write(&source, latest).unwrap();

        let moved = crate::atomic_file::phase08_06::run(ipc::move_document(
            opened.revision,
            root,
            opened.rel_path,
            "notes/renamed.md".into(),
        ))
        .unwrap();

        assert!(!source.exists());
        assert_eq!(moved.rel_path, "notes/renamed.md");
        assert_eq!(
            fs::read_to_string(tmp.path().join(&moved.rel_path)).unwrap(),
            latest
        );
        assert_eq!(moved.content, latest);
        assert_eq!(moved.revision, revision_for(latest));
    }

    #[test]
    fn move_document_refuses_stale_task_revision() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_string_lossy().into_owned();
        fs::create_dir(tmp.path().join(".maru")).unwrap();
        let source = tmp.path().join("tasks/active/weekly.md");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "# Weekly\n").unwrap();
        let opened = read_document(root.clone(), "tasks/active/weekly.md".into()).unwrap();
        let latest = "# Updated externally\n";
        fs::write(&source, latest).unwrap();

        let err = crate::atomic_file::phase08_06::run(ipc::move_document(
            opened.revision,
            root,
            opened.rel_path,
            "tasks/active/renamed.md".into(),
        ))
        .unwrap_err();

        assert_eq!(err.code, crate::ipc_error::TASK_CONFLICT);
        assert_eq!(fs::read_to_string(&source).unwrap(), latest);
        assert!(!tmp.path().join("tasks/active/renamed.md").exists());
    }

    #[test]
    fn move_document_moves_nested_document_and_returns_payload() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_string_lossy().to_string();
        let source = tmp.path().join("notes").join("weekly.md");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "# Weekly\n\nbody\n").unwrap();
        let binder_dir = tmp.path().join(".maru").join("binder");
        fs::create_dir_all(&binder_dir).unwrap();
        fs::write(
            binder_dir.join("notes-weekly.json"),
            format!(
                r#"{{"schemaVersion":2,"docId":"notes-weekly","documentPath":{},"bindings":[],"updatedAt":"2026-07-25T00:00:00Z"}}"#,
                serde_json::to_string(&source.to_string_lossy()).unwrap()
            ),
        )
        .unwrap();

        let payload = move_document(
            crate::atask_lock::fixture_revision(&root, "notes/weekly.md"),
            root,
            "notes/weekly.md".to_string(),
            "archive/weekly-renamed".to_string(),
        )
        .unwrap();

        assert_eq!(payload.rel_path, "archive/weekly-renamed.md");
        assert_eq!(payload.content, "# Weekly\n\nbody\n");
        assert!(!source.exists());
        assert!(tmp
            .path()
            .join("archive")
            .join("weekly-renamed.md")
            .exists());
        assert!(!binder_dir.join("notes-weekly.json").exists());
        let binder: serde_json::Value = serde_json::from_str(
            &fs::read_to_string(binder_dir.join("archive-weekly-renamed.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(binder["docId"], "archive-weekly-renamed");
        assert_eq!(
            binder["documentPath"],
            tmp.path()
                .join("archive")
                .join("weekly-renamed.md")
                .to_string_lossy()
                .as_ref()
        );
    }

    #[test]
    fn move_document_rejects_unsafe_and_existing_targets() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_string_lossy().to_string();
        fs::write(tmp.path().join("source.md"), "# Source\n").unwrap();
        fs::write(tmp.path().join("existing.md"), "# Existing\n").unwrap();

        let traversal = move_document(
            crate::atask_lock::fixture_revision(&root, "source.md"),
            root.clone(),
            "source.md".to_string(),
            "../outside.md".to_string(),
        );
        assert!(traversal.is_err());

        let invalid = move_document(
            crate::atask_lock::fixture_revision(&root, "source.md"),
            root.clone(),
            "source.md".to_string(),
            "notes/bad:name.md".to_string(),
        );
        assert!(invalid.is_err());

        let overwrite = move_document(
            crate::atask_lock::fixture_revision(&root, "source.md"),
            root,
            "source.md".to_string(),
            "existing.md".to_string(),
        );
        assert!(overwrite.is_err());
        assert!(tmp.path().join("source.md").exists());
        assert!(tmp.path().join("existing.md").exists());
    }

    #[test]
    fn duplicate_document_creates_unique_copy_and_preserves_bytes() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_string_lossy().to_string();
        let original = b"---\ntype: reference\n---\n# Binary-ish bytes\n\x00\x01\n";
        fs::write(tmp.path().join("source.md"), original).unwrap();
        fs::write(tmp.path().join("source-copy.md"), b"existing").unwrap();

        let payload = duplicate_document(root, "source.md".to_string()).unwrap();

        assert_eq!(payload.rel_path, "source-copy-2.md");
        assert_eq!(
            fs::read(tmp.path().join("source-copy-2.md")).unwrap(),
            original
        );
    }

    #[test]
    fn move_document_preserves_html_extension_and_case() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_string_lossy().to_string();
        let source = tmp.path().join("notes").join("page.HTML");
        fs::create_dir_all(source.parent().unwrap()).unwrap();
        fs::write(&source, "<html><body>hi</body></html>").unwrap();

        // Target without an extension falls back to the source extension.
        let payload = move_document(
            crate::atask_lock::fixture_revision(&root, "notes/page.HTML"),
            root.clone(),
            "notes/page.HTML".to_string(),
            "archive/renamed".to_string(),
        )
        .unwrap();
        assert_eq!(payload.rel_path, "archive/renamed.HTML");
        assert!(tmp.path().join("archive").join("renamed.HTML").exists());

        // An explicit recognized extension is kept as given.
        let payload = move_document(
            crate::atask_lock::fixture_revision(&root, "archive/renamed.HTML"),
            root,
            "archive/renamed.HTML".to_string(),
            "archive/final.htm".to_string(),
        )
        .unwrap();
        assert_eq!(payload.rel_path, "archive/final.htm");
        assert!(tmp.path().join("archive").join("final.htm").exists());
    }

    #[test]
    fn duplicate_document_preserves_html_extension_and_case() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_string_lossy().to_string();
        fs::write(tmp.path().join("page.HTML"), "<html></html>").unwrap();

        let payload = duplicate_document(root, "page.HTML".to_string()).unwrap();

        assert_eq!(payload.rel_path, "page-copy.HTML");
        assert!(tmp.path().join("page-copy.HTML").exists());
    }

    #[test]
    fn create_version_snapshot_uses_source_extension() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_string_lossy().to_string();
        fs::write(tmp.path().join("page.HTML"), "<html></html>").unwrap();

        let snapshot = create_version(
            root,
            "page.HTML".to_string(),
            "page".to_string(),
            "<html></html>".to_string(),
            "manual snapshot".to_string(),
        )
        .unwrap();

        assert!(snapshot.rel_path.ends_with(".HTML"));
        assert!(Path::new(&snapshot.path).exists());
    }

    #[test]
    fn update_frontmatter_field_rejects_html_documents() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_string_lossy().to_string();
        fs::write(tmp.path().join("page.html"), "<html></html>").unwrap();

        let error = update_frontmatter_field(
            root,
            "page.html".to_string(),
            "status".to_string(),
            Some(FieldInput::Str("done".to_string())),
            None,
        )
        .unwrap_err();

        assert_eq!(
            error.to_string(),
            "frontmatter editing is not supported for HTML documents"
        );
    }

    #[test]
    fn save_document_with_expected_revision_and_missing_file_conflicts() {
        let tmp = TempDir::new().unwrap();
        let root = tmp.path().to_string_lossy().to_string();

        let error = save_document(
            root,
            "ghost.md".to_string(),
            "# New\n".to_string(),
            Some("abc123".to_string()),
        )
        .unwrap_err();

        assert_eq!(error.code, DOCUMENT_CONFLICT);
        assert_eq!(
            error.to_string(),
            "document_conflict: expected revision abc123, file is missing"
        );
        assert!(!tmp.path().join("ghost.md").exists());
    }
}

#[cfg(test)]
mod phase08_07 {
    use super::*;
    use crate::atomic_file::phase08_06::{boundary, run, Held, Home};
    use crate::workspace_files::phase08_06::TrashFixture;
    use std::sync::mpsc;
    use std::time::Duration;

    fn text(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }
    fn start<F>(future: F) -> mpsc::Receiver<F::Output>
    where
        F: std::future::Future + Send + 'static,
        F::Output: Send + 'static,
    {
        let (tx, rx) = mpsc::channel();
        tauri::async_runtime::spawn(async move {
            let _ = tx.send(future.await);
        });
        rx
    }
    fn done<T>(rx: mpsc::Receiver<T>) -> T {
        rx.recv_timeout(Duration::from_secs(10))
            .expect("bounded real command completion")
    }
    fn binder(root: &Path, rel: &str, id: &str) {
        fs::create_dir_all(root.join(".maru/binder")).unwrap();
        fs::write(
            root.join(format!(".maru/binder/{id}.json")),
            serde_json::json!({
                "schemaVersion": 2, "docId": id, "documentPath": text(&root.join(rel)),
                "bindings": [], "updatedAt": "2026-09-05T00:00:00Z"
            })
            .to_string(),
        )
        .unwrap();
    }
    fn assert_binder(root: &Path, rel: &str, id: &str) {
        let value: serde_json::Value = serde_json::from_slice(
            &fs::read(root.join(format!(".maru/binder/{id}.json"))).unwrap(),
        )
        .unwrap();
        assert_eq!(value["docId"], id);
        assert_eq!(value["documentPath"], text(&root.join(rel)));
    }

    #[test]
    fn phase08_07_all_document_wrappers_yield_on_same_polling_task() {
        let home = Home::new();
        let root = home.root.path();
        let s = text(root);
        boundary(
            root.into(),
            "read_document",
            ipc::read_document(s.clone(), "note.md".into()),
        );
        let t = s.clone();
        boundary(root.into(), "save_document", async move {
            ipc::save_document(t, "note.md".into(), "body".into(), None)
                .await
                .map_err(|e| {
                    assert!(e.code.is_empty(), "JoinError must remain display-only");
                    e.message
                })
        });
        let t = s.clone();
        boundary(root.into(), "update_frontmatter_field", async move {
            ipc::update_frontmatter_field(t, "note.md".into(), "status".into(), None, None)
                .await
                .map_err(|e| {
                    assert!(e.code.is_empty(), "JoinError must remain display-only");
                    e.message
                })
        });
        boundary(
            root.into(),
            "create_document",
            ipc::create_document(
                s.clone(),
                "new".into(),
                "reference".into(),
                "body".into(),
                None,
                None,
            ),
        );
        boundary(
            root.into(),
            "move_document",
            ipc::move_document(String::new(), s.clone(), "note.md".into(), "next.md".into()),
        );
        boundary(
            root.into(),
            "duplicate_document",
            ipc::duplicate_document(s.clone(), "note.md".into()),
        );
        let t = s.clone();
        boundary(root.into(), "document_delete_plan", async move {
            ipc::document_delete_plan(t, "note.md".into())
                .await
                .map_err(|e| {
                    assert!(e.code.is_empty(), "JoinError must remain display-only");
                    e.message
                })
        });
        let t = s.clone();
        boundary(root.into(), "trash_document", async move {
            ipc::trash_document(t, "note.md".into(), "fingerprint".into(), Vec::new())
                .await
                .map_err(|e| {
                    assert!(e.code.is_empty(), "JoinError must remain display-only");
                    e.message
                })
        });
        boundary(
            root.into(),
            "create_version",
            ipc::create_version(
                s,
                "note.md".into(),
                "title".into(),
                "body".into(),
                "snapshot".into(),
            ),
        );
    }

    #[test]
    fn phase08_07_actual_wrappers_preserve_nonempty_payloads_and_typed_conflicts() {
        let home = Home::new();
        let root = home.root.path();
        let s = text(root);
        let created = run(ipc::create_document(
            s.clone(),
            "note".into(),
            "reference".into(),
            "본문 bytes".into(),
            None,
            None,
        ))
        .unwrap();
        let opened = run(ipc::read_document(s.clone(), created.rel_path.clone())).unwrap();
        assert!(opened.body.contains("본문 bytes"));
        let patched = run(ipc::update_frontmatter_field(
            s.clone(),
            created.rel_path.clone(),
            "status".into(),
            Some(FieldInput::Str("done".into())),
            Some(opened.revision.clone()),
        ))
        .unwrap();
        assert_eq!(opened.body.as_bytes(), patched.body.as_bytes());
        let error = run(ipc::save_document(
            s.clone(),
            created.rel_path.clone(),
            "stale".into(),
            Some(opened.revision),
        ))
        .unwrap_err();
        assert_eq!(error.code, DOCUMENT_CONFLICT);
        assert_eq!(fs::read_to_string(&created.path).unwrap(), patched.content);
        let saved = run(ipc::save_document(
            s.clone(),
            created.rel_path.clone(),
            "# saved\nbody\n".into(),
            Some(patched.revision),
        ))
        .unwrap();
        let copy = run(ipc::duplicate_document(s.clone(), saved.rel_path.clone())).unwrap();
        assert_eq!(copy.content, saved.content);
        binder(root, &copy.rel_path, "note-copy");
        let moved = run(ipc::move_document(
            copy.revision,
            s.clone(),
            copy.rel_path,
            "nested/moved.md".into(),
        ))
        .unwrap();
        assert_binder(root, "nested/moved.md", "nested-moved");
        assert!(!root.join(".maru/binder/note-copy.json").exists());
        let snap = run(ipc::create_version(
            s.clone(),
            moved.rel_path.clone(),
            "title".into(),
            moved.content.clone(),
            "reason".into(),
        ))
        .unwrap();
        assert!(fs::read_to_string(snap.path).unwrap().contains("reason"));
        let plan = run(ipc::document_delete_plan(s.clone(), moved.rel_path.clone())).unwrap();
        let trashed = root.join("fixture-trash.md");
        let _trash = TrashFixture::new(PathBuf::from(&moved.path), trashed.clone());
        let deleted = run(ipc::trash_document(
            s.clone(),
            moved.rel_path.clone(),
            plan.fingerprint,
            Vec::new(),
        ))
        .unwrap();
        assert_eq!(deleted.items.len(), 1);
        assert_eq!(fs::read_to_string(trashed).unwrap(), saved.content);
        assert!(!Path::new(&moved.path).exists());
        let missing = run(ipc::save_document(
            s,
            "missing.md".into(),
            "new".into(),
            Some("previous".into()),
        ))
        .unwrap_err();
        assert_eq!(missing.code, DOCUMENT_CONFLICT);
    }

    #[cfg(unix)]
    #[test]
    fn phase08_07_parent_child_races_all_pairs_both_orders_and_aliases() {
        let home = Home::new();
        for parent in ["rename", "trash"] {
            for child in ["save", "create"] {
                for parent_first in [false, true] {
                    for alias in ["lexical", "symlink", "ancestor"] {
                        let fixture = tempfile::tempdir_in(home.root.path()).unwrap();
                        let root = fixture.path();
                        let s = text(root);
                        let a = root.join("a");
                        fs::create_dir(&a).unwrap();
                        fs::write(a.join("note.md"), "# original\nbody\n").unwrap();
                        binder(root, "a/note.md", "a-note");
                        let child_rel = match alias {
                            "symlink" => {
                                std::os::unix::fs::symlink(&a, root.join("alias")).unwrap();
                                "alias"
                            }
                            "ancestor" => {
                                std::os::unix::fs::symlink(root, root.join("ancestor")).unwrap();
                                "ancestor/a"
                            }
                            _ => "a",
                        };
                        let name = if child == "save" { "note.md" } else { "new.md" };
                        let rel = format!("{child_rel}/{name}");
                        let target = root.join(&rel);
                        let moved = root.join("b");
                        let trashed = root.join("fixture-trash");
                        let _trash = TrashFixture::new(a.clone(), trashed.clone());
                        let parent_future = async move {
                            if parent == "rename" {
                                crate::workspace_files::ipc::rename_workspace_entry(
                                    s,
                                    "a".into(),
                                    "b".into(),
                                )
                                .await
                                .map(|o| assert!(o.error.is_none()))
                            } else {
                                crate::workspace_files::ipc::trash_workspace_entries(
                                    s,
                                    vec!["a".into()],
                                )
                                .await
                                .map(|o| {
                                    assert_eq!(o.len(), 1);
                                    assert!(o[0].error.is_none());
                                })
                            }
                        };
                        let s = text(root);
                        let revision = revision_for("# original\nbody\n");
                        let child_future = async move {
                            if child == "save" {
                                ipc::save_document(
                                    s,
                                    rel,
                                    "# child committed\nbody\n".into(),
                                    Some(revision),
                                )
                                .await
                                .map(|_| ())
                            } else {
                                ipc::create_document(
                                    s,
                                    "child committed".into(),
                                    "reference".into(),
                                    "body".into(),
                                    Some(rel),
                                    None,
                                )
                                .await
                                .map(|_| ())
                                .map_err(IpcError::from)
                            }
                        };
                        if parent_first {
                            let held = Held::new(a.clone(), "pre-effect");
                            let p = start(parent_future);
                            held.wait();
                            let wait = Held::new(target, "before-admission");
                            let c = start(child_future);
                            wait.wait();
                            wait.release();
                            assert!(c.recv_timeout(Duration::from_millis(30)).is_err());
                            held.release();
                            done(p).unwrap();
                            assert!(
                                done(c).is_err(),
                                "{parent}/{child}/{alias}: old child must fail"
                            );
                        } else {
                            let held = Held::new(target, "pre-effect");
                            let c = start(child_future);
                            held.wait();
                            let wait = Held::new(a.clone(), "before-admission");
                            let p = start(parent_future);
                            wait.wait();
                            wait.release();
                            assert!(p.recv_timeout(Duration::from_millis(30)).is_err());
                            held.release();
                            done(c).unwrap();
                            done(p).unwrap();
                            let final_root = if parent == "rename" { &moved } else { &trashed };
                            assert!(fs::read_to_string(final_root.join(name))
                                .unwrap()
                                .contains("child committed"));
                        }
                        assert!(
                            !a.exists(),
                            "{parent}/{child}/{alias}: original tree resurrected"
                        );
                        if parent == "rename" {
                            assert_binder(root, "b/note.md", "b-note");
                            assert!(!root.join(".maru/binder/a-note.json").exists());
                        } else {
                            assert_binder(root, "a/note.md", "a-note");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn phase08_07_frontmatter_save_same_revision_is_serial_and_preserves_body() {
        let home = Home::new();
        let root = home.root.path();
        let s = text(root);
        let original = "---\n# keep comment\nstatus: draft\ntitle: keep\n---\n# 한글\n\nbody  \n";
        for patch_first in [false, true] {
            fs::write(root.join("note.md"), original).unwrap();
            let revision = revision_for(original);
            let held = Held::new(root.join("note.md"), "pre-effect");
            let patch = ipc::update_frontmatter_field(
                s.clone(),
                "note.md".into(),
                "status".into(),
                Some(FieldInput::Str("done".into())),
                Some(revision.clone()),
            );
            let save = ipc::save_document(
                s.clone(),
                "note.md".into(),
                "# saved body\n".into(),
                Some(revision),
            );
            if patch_first {
                let first = start(patch);
                held.wait();
                let wait = Held::new(root.join("note.md"), "before-admission");
                let second = start(save);
                wait.wait();
                wait.release();
                assert!(second.recv_timeout(Duration::from_millis(30)).is_err());
                held.release();
                let result = done(first).unwrap();
                assert_eq!(result.body, parse_frontmatter(original).body);
                assert!(result.content.contains("# keep comment"));
                assert_eq!(done(second).unwrap_err().code, DOCUMENT_CONFLICT);
            } else {
                let first = start(save);
                held.wait();
                let wait = Held::new(root.join("note.md"), "before-admission");
                let second = start(patch);
                wait.wait();
                wait.release();
                assert!(second.recv_timeout(Duration::from_millis(30)).is_err());
                held.release();
                done(first).unwrap();
                assert_eq!(done(second).unwrap_err().code, DOCUMENT_CONFLICT);
                assert_eq!(
                    fs::read_to_string(root.join("note.md")).unwrap(),
                    "# saved body\n"
                );
            }
        }
    }

    #[test]
    fn phase08_07_each_mutation_same_target_contention_and_error_release() {
        let home = Home::new();
        for command in [
            "save",
            "frontmatter",
            "create",
            "move",
            "duplicate",
            "trash",
            "version",
        ] {
            let fixture = tempfile::tempdir_in(home.root.path()).unwrap();
            let root = fixture.path();
            let s = text(root);
            fs::write(root.join("note.md"), "---\nstatus: draft\n---\n# body\n").unwrap();
            let _trash = TrashFixture::new(root.join("note.md"), root.join("fixture-trash.md"));
            let target = root.join(if command == "create" {
                "new.md"
            } else {
                "note.md"
            });
            let invoke = |root: String| async move {
                match command {
                    "save" => ipc::save_document(root, "note.md".into(), "# saved".into(), None)
                        .await
                        .map(|_| ())
                        .map_err(IpcError::from),
                    "frontmatter" => ipc::update_frontmatter_field(
                        root,
                        "note.md".into(),
                        "status".into(),
                        Some(FieldInput::Str("done".into())),
                        None,
                    )
                    .await
                    .map(|_| ())
                    .map_err(IpcError::from),
                    "create" => ipc::create_document(
                        root,
                        "new".into(),
                        "reference".into(),
                        "body".into(),
                        None,
                        None,
                    )
                    .await
                    .map(|_| ())
                    .map_err(IpcError::from),
                    "move" => ipc::move_document(
                        crate::atask_lock::fixture_revision(&root, "note.md"),
                        root,
                        "note.md".into(),
                        "moved.md".into(),
                    )
                    .await
                    .map(|_| ()),
                    "duplicate" => ipc::duplicate_document(root, "note.md".into())
                        .await
                        .map(|_| ())
                        .map_err(IpcError::from),
                    "trash" => {
                        let fingerprint =
                            super::document_delete_plan(root.clone(), "note.md".into())
                                .map(|plan| plan.fingerprint)
                                .unwrap_or_default();
                        ipc::trash_document(root, "note.md".into(), fingerprint, Vec::new())
                            .await
                            .map(|_| ())
                    }
                    _ => ipc::create_version(
                        root,
                        "note.md".into(),
                        "title".into(),
                        "body".into(),
                        "snapshot".into(),
                    )
                    .await
                    .map(|_| ())
                    .map_err(IpcError::from),
                }
            };
            let held = Held::new(target.clone(), "pre-effect");
            let first = start(invoke(s.clone()));
            held.wait();
            let wait = Held::new(target.clone(), "before-admission");
            let second = start(invoke(s.clone()));
            wait.wait();
            wait.release();
            assert!(
                second.recv_timeout(Duration::from_millis(30)).is_err(),
                "{command}: overlap bypassed admission"
            );
            held.release();
            done(first).unwrap();
            let second = done(second);
            if matches!(command, "move" | "trash" | "create") {
                assert!(second.is_err());
            } else {
                second.unwrap();
            }
            // Every mutation gets a real denied write, then a successful fresh operation.
            fs::write(root.join("note.md"), "# reset body\n").unwrap();
            if root.join("new.md").exists() {
                fs::remove_file(root.join("new.md")).unwrap();
            }
            if root.join("moved.md").exists() {
                fs::remove_file(root.join("moved.md")).unwrap();
            }
            let registry = crate::vault_list::workspace_registry_path().unwrap();
            fs::create_dir_all(registry.parent().unwrap()).unwrap();
            fs::write(&registry,serde_json::json!({"workspaces":[{"label":"fixture","visibility":"private","path":s,"writePolicy":"readOnly"}]}).to_string()).unwrap();
            assert!(
                run(invoke(text(root)))
                    .unwrap_err()
                    .message
                    .contains("blocked"),
                "{command}"
            );
            fs::write(registry, r#"{"workspaces":[]}"#).unwrap();
            run(invoke(text(root))).unwrap();
        }
    }

    #[test]
    fn phase08_07_managed_save_and_frontmatter_reuse_snapshot_lease() {
        let home = Home::new();
        let root = home.root.path();
        let s = text(root);
        let registry = crate::vault_list::workspace_registry_path().unwrap();
        fs::create_dir_all(registry.parent().unwrap()).unwrap();
        fs::write(registry,serde_json::json!({"workspaces":[{"label":"fixture","visibility":"private","path":s,"writePolicy":"managed"}]}).to_string()).unwrap();
        fs::write(
            root.join("note.md"),
            "---\nstatus: draft\n---\n# original body\n",
        )
        .unwrap();
        let revision = revision_for(&fs::read_to_string(root.join("note.md")).unwrap());
        let saved = run(ipc::save_document(
            text(root),
            "note.md".into(),
            "---\nstatus: draft\n---\n# saved body\n".into(),
            Some(revision),
        ))
        .unwrap();
        let patched = run(ipc::update_frontmatter_field(
            text(root),
            "note.md".into(),
            "status".into(),
            Some(FieldInput::Str("done".into())),
            Some(saved.revision),
        ))
        .unwrap();
        assert_eq!(saved.body, patched.body);
        let snapshots = fs::read_dir(root.join(".maru/versions"))
            .unwrap()
            .map(|e| fs::read_to_string(e.unwrap().path()).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(snapshots.len(), 2);
        assert!(snapshots.iter().any(|s| s.contains("# original body")));
        assert!(snapshots.iter().any(|s| s.contains("# saved body")));
        assert!(snapshots
            .iter()
            .all(|s| s.contains("managed-write auto snapshot")));
    }

    #[test]
    fn phase08_07_move_rekey_collision_rolls_back_every_binder_and_releases() {
        let home = Home::new();
        let root = home.root.path();
        let s = text(root);
        fs::write(root.join("note.md"), "# source bytes\n").unwrap();
        binder(root, "note.md", "note");
        let original = fs::read(root.join(".maru/binder/note.json")).unwrap();
        fs::write(root.join(".maru/binder/moved.json"), "collision bytes").unwrap();
        let error = run(ipc::move_document(
            crate::atask_lock::fixture_revision(&s, "note.md"),
            s.clone(),
            "note.md".into(),
            "moved.md".into(),
        ))
        .unwrap_err();
        assert!(error.message.contains("rolled back"));
        assert!(!root.join("moved.md").exists());
        assert_eq!(fs::read(root.join("note.md")).unwrap(), b"# source bytes\n");
        assert_eq!(
            fs::read(root.join(".maru/binder/note.json")).unwrap(),
            original
        );
        assert_eq!(
            fs::read(root.join(".maru/binder/moved.json")).unwrap(),
            b"collision bytes"
        );
        fs::remove_file(root.join(".maru/binder/moved.json")).unwrap();
        run(ipc::move_document(
            crate::atask_lock::fixture_revision(&s, "note.md"),
            s,
            "note.md".into(),
            "moved.md".into(),
        ))
        .unwrap();
        assert_binder(root, "moved.md", "moved");
        assert!(!root.join(".maru/binder/note.json").exists());
    }
}
#[cfg(test)]
mod phase08_07_earlier_writer_document_races {
    use super::*;
    use crate::atomic_file::phase08_06::{Held, Home};
    use std::{
        future::Future,
        path::{Path, PathBuf},
        process::Command,
        sync::mpsc,
        time::Duration,
    };

    const ORIGINAL: &str =
        "---\nname: fixture\ndescription: original fixture\n---\n# Original skill\n";
    const DOCUMENT: &str =
        "---\nname: fixture\ndescription: document fixture\n---\n# Document complete content\n";
    const BODY: &str = "Complete newly created document body.\n";

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Writer {
        GitPull,
    }
    #[derive(Clone, Copy, Debug)]
    enum Alias {
        Lexical,
        Symlink,
        Ancestor,
    }
    fn text(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }
    fn git(repo: &Path, args: &[&str]) -> String {
        let mut command = Command::new("git");
        crate::git::configure_git(&mut command);
        let output = command
            .args(["-c", "gc.auto=0", "-c", "maintenance.auto=false"])
            .args(args)
            .current_dir(repo)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "fixture git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).into_owned()
    }
    fn start<T: Send + 'static, E: Into<IpcError> + Send + 'static>(
        future: impl Future<Output = Result<T, E>> + Send + 'static,
    ) -> mpsc::Receiver<Result<T, IpcError>> {
        let (tx, rx) = mpsc::channel();
        tauri::async_runtime::spawn(async move {
            let _ = tx.send(future.await.map_err(Into::into));
        });
        rx
    }
    fn done<T>(rx: mpsc::Receiver<Result<T, IpcError>>) -> Result<T, IpcError> {
        rx.recv_timeout(Duration::from_secs(10))
            .expect("earlier writer/document completion")
    }
    struct Fixture {
        checkout: PathBuf,
        selected: PathBuf,
        remote: PathBuf,
    }
    fn fixture(root: &Path, _writer: Writer, alias: Alias) -> Fixture {
        let checkout = root.join("workspace/parent/checkout");
        let remote = root.join("remote.git");
        let peer = root.join("peer");
        fs::create_dir_all(checkout.join("skills/fixture")).unwrap();
        fs::write(checkout.join("skills/fixture/SKILL.md"), ORIGINAL).unwrap();
        fs::write(checkout.join("skills/fixture/note.md"), DOCUMENT).unwrap();
        fs::write(checkout.join("sibling.md"), "untouched sibling\n").unwrap();
        // Real remote effects are confined to another tracked file, so network
        // writers and document edits can finish as a complete serial result.
        fs::create_dir(&remote).unwrap();
        fs::create_dir(&peer).unwrap();
        git(&remote, &["init", "--bare", "-b", "main"]);
        git(&remote, &["config", "gc.auto", "0"]);
        git(&remote, &["config", "maintenance.auto", "false"]);
        git(&checkout, &["init", "-b", "main"]);
        git(&checkout, &["config", "gc.auto", "0"]);
        git(&checkout, &["config", "maintenance.auto", "false"]);
        git(&checkout, &["add", "."]);
        git(&checkout, &["commit", "-m", "initial fixture"]);
        git(
            &checkout,
            &[
                "remote",
                "add",
                "origin",
                &crate::test_support::git_local_path(&remote),
            ],
        );
        git(&checkout, &["push", "-u", "origin", "main"]);
        git(
            &peer,
            &["clone", &crate::test_support::git_local_path(&remote), "."],
        );
        git(&peer, &["config", "gc.auto", "0"]);
        git(&peer, &["config", "maintenance.auto", "false"]);
        fs::write(peer.join("remote.md"), "complete remote content\n").unwrap();
        git(&peer, &["add", "remote.md"]);
        git(&peer, &["commit", "-m", "remote fixture update"]);
        git(&peer, &["push", "origin", "HEAD"]);
        let selected = match alias {
            Alias::Lexical => checkout.clone(),
            #[cfg(unix)]
            Alias::Symlink => {
                let link = root.join("checkout-alias");
                std::os::unix::fs::symlink(&checkout, &link).unwrap();
                link
            }
            #[cfg(unix)]
            Alias::Ancestor => {
                let link = root.join("parent-alias");
                std::os::unix::fs::symlink(checkout.parent().unwrap(), &link).unwrap();
                link.join("checkout")
            }
            #[cfg(not(unix))]
            _ => unreachable!("symlink cases are cfg(unix)"),
        };
        Fixture {
            checkout,
            selected,
            remote,
        }
    }
    fn writer_start(fixture: &Fixture, writer: Writer) -> mpsc::Receiver<Result<(), IpcError>> {
        let selected = text(&fixture.selected);
        let _ = writer;
        start(async move {
            crate::git::ipc::git_sync_pull_rebase(selected)
                .await
                .map(|_| ())
                .map_err(IpcError::from)
        })
    }
    fn relative(_writer: Writer, create: bool) -> &'static str {
        if create {
            "skills/fixture/created.md"
        } else {
            "skills/fixture/note.md"
        }
    }
    fn document_start(
        fixture: &Fixture,
        _writer: Writer,
        create: bool,
    ) -> mpsc::Receiver<Result<(), IpcError>> {
        let root = text(&fixture.selected);
        let rel = relative(_writer, create).to_string();
        let revision =
            (!create).then(|| read_document(root.clone(), rel.clone()).unwrap().revision);
        start(async move {
            if create {
                ipc::create_document(
                    root,
                    "Fixture document".into(),
                    "note".into(),
                    BODY.into(),
                    Some(rel),
                    None,
                )
                .await
                .map(|_| ())
                .map_err(IpcError::from)
            } else {
                ipc::save_document(root, rel, DOCUMENT.into(), revision)
                    .await
                    .map(|_| ())
                    .map_err(IpcError::from)
            }
        })
    }
    fn assert_document(checkout: &Path, _writer: Writer, create: bool) {
        let content = fs::read_to_string(checkout.join(relative(_writer, create))).unwrap();
        if create {
            assert_eq!(
                parse_frontmatter(&content).body,
                format!("# Fixture document\n\n{BODY}\n")
            );
            assert!(content.contains("type: note"));
        } else {
            assert_eq!(content, DOCUMENT);
        }
    }
    fn assert_clean_sidecars(checkout: &Path) {
        // These unmanaged fixtures do not create version sidecars.
        assert!(!checkout.join(".maru/versions").exists());
        assert_eq!(
            fs::read_to_string(checkout.join("sibling.md")).unwrap(),
            "untouched sibling\n"
        );
        for entry in fs::read_dir(checkout.join("skills/fixture")).unwrap() {
            assert!(!entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".tmp"));
        }
        assert_eq!(
            fs::read_to_string(checkout.join("skills/fixture/SKILL.md")).unwrap(),
            ORIGINAL
        );
    }
    fn pair(writer: Writer, create: bool, writer_first: bool, alias: Alias) {
        let home = Home::new();
        let fixture = fixture(home.root.path(), writer, alias);
        let target = fixture.checkout.join(relative(writer, create));
        let held = Held::new(
            if writer_first {
                fixture.checkout.clone()
            } else {
                target.clone()
            },
            "pre-effect",
        );
        let first = if writer_first {
            writer_start(&fixture, writer)
        } else {
            document_start(&fixture, writer, create)
        };
        held.wait();
        // Install after first admission: the complete writer set may itself
        // contain the document key and must not consume the waiter's hook.
        let waiting = Held::new(
            if writer_first {
                target
            } else {
                fixture.checkout.clone()
            },
            "before-admission",
        );
        let second = if writer_first {
            document_start(&fixture, writer, create)
        } else {
            writer_start(&fixture, writer)
        };
        waiting.wait();
        waiting.release();
        assert!(
            second.recv_timeout(Duration::from_millis(40)).is_err(),
            "{writer:?}/{create}/{writer_first}/{alias:?}: waiter escaped exclusion"
        );
        assert!(first.try_recv().is_err());
        held.release();
        let first_result = done(first);
        let second_result = done(second);
        first_result.unwrap();
        second_result.unwrap();
        assert_document(&fixture.checkout, writer, create);
        assert_eq!(
            fs::read(fixture.checkout.join("remote.md")).unwrap(),
            b"complete remote content\n"
        );
        assert_clean_sidecars(&fixture.checkout);
        if writer == Writer::GitPull {
            assert!(git(&fixture.checkout, &["stash", "list"]).is_empty());
        }
    }
    fn matrix(writer: Writer, create: bool, alias: Alias) {
        for first in [false, true] {
            pair(writer, create, first, alias);
        }
    }
    #[test]
    fn phase08_07_git_pull_document_save_both_orders() {
        matrix(Writer::GitPull, false, Alias::Lexical);
    }
    #[test]
    fn phase08_07_git_pull_document_create_both_orders() {
        matrix(Writer::GitPull, true, Alias::Lexical);
    }
    #[cfg(unix)]
    #[test]
    fn phase08_07_git_pull_document_pairs_symlink_and_ancestor_both_orders() {
        for alias in [Alias::Symlink, Alias::Ancestor] {
            for create in [false, true] {
                matrix(Writer::GitPull, create, alias);
            }
        }
    }

    #[test]
    fn phase08_07_git_pull_document_parent_replacement_while_waiting() {
        let writer = Writer::GitPull;
        for create in [false, true] {
            for writer_first in [false, true] {
                for recreate in [false, true] {
                    let home = Home::new();
                    let fixture = fixture(home.root.path(), writer, Alias::Lexical);
                    let target = fixture.checkout.join(relative(writer, create));
                    let held = Held::new(
                        if writer_first {
                            fixture.checkout.clone()
                        } else {
                            target.clone()
                        },
                        "pre-effect",
                    );
                    let first = if writer_first {
                        writer_start(&fixture, writer)
                    } else {
                        document_start(&fixture, writer, create)
                    };
                    held.wait();
                    let waiting = Held::new(
                        if writer_first {
                            target
                        } else {
                            fixture.checkout.clone()
                        },
                        "before-admission",
                    );
                    let second = if writer_first {
                        document_start(&fixture, writer, create)
                    } else {
                        writer_start(&fixture, writer)
                    };
                    waiting.wait();
                    held.release();
                    done(first).unwrap();
                    // The waiter captured its required parent before this external
                    // replacement, and must not accept the same spelling as identity.
                    let original = home.root.path().join("original-checkout");
                    fs::rename(&fixture.checkout, &original).unwrap();
                    if recreate {
                        fs::create_dir_all(fixture.checkout.join("skills/fixture")).unwrap();
                        fs::write(fixture.checkout.join("sentinel"), "replacement untouched\n")
                            .unwrap();
                    }
                    waiting.release();
                    assert!(
                        done(second).is_err(),
                        "{writer:?}/{create}/{writer_first}: stale parent accepted"
                    );
                    if recreate {
                        assert_eq!(
                            fs::read(fixture.checkout.join("sentinel")).unwrap(),
                            b"replacement untouched\n"
                        );
                        assert_eq!(
                            fs::read_dir(fixture.checkout.join("skills/fixture"))
                                .unwrap()
                                .count(),
                            0
                        );
                    } else {
                        assert!(!fixture.checkout.exists(), "vanished checkout resurrected");
                    }
                    assert!(!fixture.checkout.join(".maru").exists());
                    if !writer_first {
                        assert_document(&original, writer, create);
                    }
                    assert_clean_sidecars(&original);
                }
            }
        }
    }

    #[test]
    fn phase08_07_git_pull_document_injected_failure_releases_waiter() {
        let writer = Writer::GitPull;
        for create in [false, true] {
            let home = Home::new();
            let fixture = fixture(home.root.path(), writer, Alias::Lexical);
            let held = Held::new(fixture.checkout.clone(), "pre-effect");
            let first = writer_start(&fixture, writer);
            held.wait();
            // A non-overlapping document still conflicts with checkout-wide
            // admission. It must be able to finish after the writer error.
            let document_kind = writer;
            let waiting = Held::new(
                fixture.checkout.join(relative(document_kind, create)),
                "before-admission",
            );
            let second = document_start(&fixture, document_kind, create);
            waiting.wait();
            waiting.release();
            assert!(second.recv_timeout(Duration::from_millis(40)).is_err());
            fs::rename(&fixture.remote, home.root.path().join("offline-remote.git")).unwrap();
            held.release();
            let error = done(first).unwrap_err();
            assert!(!error.message.is_empty());
            done(second).unwrap();
            assert_document(&fixture.checkout, document_kind, create);
            assert_clean_sidecars(&fixture.checkout);
        }
    }
}

#[cfg(test)]
mod document_delete_tests {
    use super::*;
    use crate::atomic_file::phase08_06::Home;
    use crate::ipc_error::{DOCUMENT_DELETE_REFUSED, DOCUMENT_DELETE_STALE};
    use crate::workspace_files::phase08_06::TrashFixture;

    const SOURCE: &str = "notes/report.md";

    struct Workspace {
        home: Home,
        root: PathBuf,
    }

    impl Workspace {
        fn new() -> Self {
            let home = Home::new();
            let root = home.root.path().join("work");
            fs::create_dir_all(&root).unwrap();
            Self { home, root }
        }
        fn s(&self) -> String {
            self.root.to_string_lossy().to_string()
        }
        fn write(&self, rel: &str, body: &str) -> PathBuf {
            let path = self.root.join(rel);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, body).unwrap();
            path
        }
        fn plan(&self) -> DocumentDeletePlan {
            document_delete_plan(self.s(), SOURCE.into()).unwrap()
        }
        /// Every listed path moves into a fixture folder instead of the real
        /// system Trash; the returned guards keep the redirects alive.
        fn trash_fixtures(&self, plan: &DocumentDeletePlan) -> Vec<TrashFixture> {
            let trash = self.home.root.path().join("fixture-trash");
            fs::create_dir_all(&trash).unwrap();
            std::iter::once(&plan.source)
                .chain(&plan.derived)
                .chain(&plan.metadata)
                .enumerate()
                .map(|(index, item)| {
                    TrashFixture::new(
                        self.root.join(&item.rel_path),
                        trash.join(index.to_string()),
                    )
                })
                .collect()
        }
        fn apply(
            &self,
            plan: &DocumentDeletePlan,
            selected: Vec<String>,
        ) -> Result<DocumentDeleteOutcome, IpcError> {
            trash_document(self.s(), SOURCE.into(), plan.fingerprint.clone(), selected)
        }
        fn exists(&self, rel: &str) -> bool {
            fs::symlink_metadata(self.root.join(rel)).is_ok()
        }
    }

    fn rels(items: &[DocumentDeleteItem]) -> Vec<String> {
        items.iter().map(|item| item.rel_path.clone()).collect()
    }

    fn studio_state(doc_id: &str, document_path: &str, output: &str, snapshot: &str) -> String {
        serde_json::json!({
            "schemaVersion": 1,
            "docId": doc_id,
            "currentStep": "export",
            "source": {
                "mode": "activeDocument",
                "documentPath": document_path,
                "title": "Report",
                "docType": "report",
                "targetRelPath": SOURCE
            },
            "template": null,
            "bodyDraft": "",
            "hwpFields": { "status": "filled", "lastOutputPath": output },
            "export": { "formats": [], "manifestPath": null, "summary": null, "lastRunAt": null },
            "package": { "frozen": true, "frozenAt": null, "snapshotPath": snapshot },
            "updatedAt": "2026-10-09T00:00:00Z"
        })
        .to_string()
    }

    /// A document with every derived and metadata kind the plan recognizes,
    /// plus look-alikes that must never be selected.
    fn seeded() -> Workspace {
        let ws = Workspace::new();
        let source = ws.write(SOURCE, "# Report\n");
        ws.write("notes/report-final.md", "# Final\n");
        ws.write(
            "notes/report.exports/manifest.yaml",
            "schema_version: 1\nsource: notes/report.md\nsource_sha256: x\nsource_byte_size: 1\ngenerated_at: now\noutputs:\n- format: docx\n  path: notes/report.exports/report.docx\n  status: ready\n- format: pdf\n  path: notes/report.exports/report.pdf\n  status: failed\n",
        );
        ws.write("notes/report.exports/report.docx", "docx");
        ws.write(
            ".maru/versions/report-20261009-000000.000-a.md",
            "---\ntype: Version\nversion_of: notes/report.md\n---\n# v1\n",
        );
        ws.write(
            ".maru/versions/report-final-20261009-000000.000-b.md",
            "---\ntype: Version\nversion_of: notes/report-final.md\n---\n# other\n",
        );
        ws.write(".maru/studio/filled/report.hwpx", "hwpx");
        ws.write(
            ".maru/studio/notes-report.md/state.json",
            &studio_state(
                "notes-report.md",
                &source.to_string_lossy(),
                ".maru/studio/filled/report.hwpx",
                SOURCE,
            ),
        );
        ws.write(
            ".maru/binder/notes-report.md.json",
            &serde_json::json!({ "docId": "notes-report.md", "documentPath": SOURCE }).to_string(),
        );
        ws.write(
            ".maru/binder/notes-report-final.md.json",
            &serde_json::json!({ "documentPath": "notes/report-final.md" }).to_string(),
        );
        let kg = crate::kg_refs::cache_file_for_document(&ws.root.canonicalize().unwrap(), SOURCE);
        fs::create_dir_all(kg.parent().unwrap()).unwrap();
        fs::write(kg, "{}").unwrap();
        ws
    }

    fn kg_rel(ws: &Workspace) -> String {
        let root = ws.root.canonicalize().unwrap();
        relative_slash(
            &crate::kg_refs::cache_file_for_document(&root, SOURCE),
            &root,
        )
    }

    #[test]
    fn plan_lists_recorded_links_only() {
        let ws = seeded();
        let plan = ws.plan();
        assert_eq!(plan.source.rel_path, SOURCE);
        assert_eq!(
            rels(&plan.derived),
            vec![
                "notes/report.exports/manifest.yaml",
                "notes/report.exports/report.docx",
                ".maru/versions/report-20261009-000000.000-a.md",
                ".maru/studio/filled/report.hwpx",
            ]
        );
        assert_eq!(
            rels(&plan.metadata),
            vec![
                ".maru/studio/notes-report.md".to_string(),
                ".maru/binder/notes-report.md.json".to_string(),
                kg_rel(&ws),
            ]
        );
        assert!(plan.metadata[0].is_dir);
        assert!(plan.kept.is_empty());
        // The Studio snapshot path names the source itself: never derived.
        assert!(!rels(&plan.derived).contains(&SOURCE.to_string()));
    }

    #[test]
    fn both_toggles_off_trashes_only_the_source_and_keeps_state() {
        let ws = seeded();
        let plan = ws.plan();
        let _trash = ws.trash_fixtures(&plan);
        let outcome = ws.apply(&plan, Vec::new()).unwrap();
        assert_eq!(outcome.items.len(), 1);
        assert_eq!(outcome.items[0].status, DocumentDeleteStatus::Trashed);
        assert!(!ws.exists(SOURCE));
        for item in plan.derived.iter().chain(&plan.metadata) {
            assert!(ws.exists(&item.rel_path), "{} must stay", item.rel_path);
        }
    }

    #[test]
    fn derived_on_trashes_bundle_versions_and_outputs_then_the_empty_folder() {
        let ws = seeded();
        let plan = ws.plan();
        let _trash = ws.trash_fixtures(&plan);
        let outcome = ws.apply(&plan, rels(&plan.derived)).unwrap();
        assert_eq!(outcome.items.len(), 5);
        assert!(outcome
            .items
            .iter()
            .all(|item| item.status == DocumentDeleteStatus::Trashed));
        assert!(!ws.exists("notes/report.exports"));
        assert!(ws.exists("notes/report-final.md"));
        assert!(ws.exists(".maru/versions/report-final-20261009-000000.000-b.md"));
        assert!(ws.exists(".maru/binder/notes-report.md.json"));
    }

    #[test]
    fn metadata_on_trashes_binder_studio_and_kg_cache() {
        let ws = seeded();
        let plan = ws.plan();
        let _trash = ws.trash_fixtures(&plan);
        ws.apply(&plan, rels(&plan.metadata)).unwrap();
        for item in &plan.metadata {
            assert!(!ws.exists(&item.rel_path), "{} must go", item.rel_path);
        }
        assert!(ws.exists(".maru/binder/notes-report-final.md.json"));
        assert!(ws.exists("notes/report.exports/manifest.yaml"));
    }

    #[test]
    fn unchecked_items_stay() {
        let ws = seeded();
        let plan = ws.plan();
        let _trash = ws.trash_fixtures(&plan);
        let selected = vec![".maru/versions/report-20261009-000000.000-a.md".to_string()];
        ws.apply(&plan, selected).unwrap();
        assert!(!ws.exists(".maru/versions/report-20261009-000000.000-a.md"));
        assert!(ws.exists("notes/report.exports/manifest.yaml"));
        assert!(ws.exists(".maru/studio/filled/report.hwpx"));
    }

    #[test]
    fn foreign_bundle_is_not_listed_and_unlisted_files_keep_the_folder() {
        let ws = Workspace::new();
        ws.write(SOURCE, "# Report\n");
        ws.write(
            "notes/report.exports/manifest.yaml",
            "schema_version: 1\nsource: notes/other.md\nsource_sha256: x\nsource_byte_size: 1\ngenerated_at: now\noutputs: []\n",
        );
        assert!(ws.plan().derived.is_empty());

        ws.write(
            "notes/report.exports/manifest.yaml",
            "schema_version: 1\nsource: notes/report.md\nsource_sha256: x\nsource_byte_size: 1\ngenerated_at: now\noutputs:\n- format: docx\n  path: notes/report.exports/report.docx\n  status: ready\n- format: pdf\n  path: notes/escape.pdf\n  status: ready\n",
        );
        ws.write("notes/report.exports/report.docx", "docx");
        ws.write("notes/report.exports/handmade.txt", "keep me");
        ws.write("notes/escape.pdf", "outside the bundle");
        let plan = ws.plan();
        assert_eq!(
            rels(&plan.derived),
            vec![
                "notes/report.exports/manifest.yaml",
                "notes/report.exports/report.docx"
            ]
        );
        assert_eq!(rels(&plan.kept), vec!["notes/report.exports/handmade.txt"]);
        let _trash = ws.trash_fixtures(&plan);
        ws.apply(&plan, rels(&plan.derived)).unwrap();
        assert!(ws.exists("notes/report.exports/handmade.txt"));
        assert!(ws.exists("notes/escape.pdf"));
    }

    #[test]
    fn changed_file_is_stale_and_nothing_is_deleted() {
        let ws = seeded();
        let plan = ws.plan();
        let _trash = ws.trash_fixtures(&plan);
        ws.write(
            ".maru/versions/report-20261009-000000.000-a.md",
            "---\nversion_of: notes/report.md\n---\n# edited\n",
        );
        let error = ws.apply(&plan, rels(&plan.derived)).unwrap_err();
        assert_eq!(error.code, DOCUMENT_DELETE_STALE);
        assert!(ws.exists(SOURCE));
        assert!(ws.exists("notes/report.exports/manifest.yaml"));

        // A newly linked file also changes the plan.
        let plan = ws.plan();
        ws.write(
            ".maru/versions/report-new.md",
            "---\nversion_of: notes/report.md\n---\n",
        );
        assert_eq!(
            ws.apply(&plan, Vec::new()).unwrap_err().code,
            DOCUMENT_DELETE_STALE
        );
        assert!(ws.exists(SOURCE));
    }

    #[test]
    fn paths_outside_the_plan_or_workspace_are_rejected_before_any_effect() {
        let ws = seeded();
        let plan = ws.plan();
        let _trash = ws.trash_fixtures(&plan);
        let error = ws
            .apply(&plan, vec!["notes/report-final.md".to_string()])
            .unwrap_err();
        assert!(error.message.contains("Not in the reviewed delete plan"));
        let error = ws
            .apply(&plan, vec!["../outside.md".to_string()])
            .unwrap_err();
        assert!(error.message.contains("escapes"));
        assert!(ws.exists(SOURCE));
        assert!(ws.exists("notes/report-final.md"));
    }

    #[test]
    fn managed_root_and_promoted_target_are_refused() {
        let ws = seeded();
        let registry = crate::vault_list::workspace_registry_path().unwrap();
        fs::create_dir_all(registry.parent().unwrap()).unwrap();
        fs::write(
            &registry,
            serde_json::json!({"workspaces":[{"label":"fixture","visibility":"private","path":ws.s(),"writePolicy":"managed"}]}).to_string(),
        )
        .unwrap();
        let error = document_delete_plan(ws.s(), SOURCE.into()).unwrap_err();
        assert_eq!(error.code, DOCUMENT_DELETE_REFUSED);
        let error = trash_document(ws.s(), SOURCE.into(), "x".into(), Vec::new()).unwrap_err();
        assert_eq!(error.code, DOCUMENT_DELETE_REFUSED);
        fs::write(&registry, r#"{"workspaces":[]}"#).unwrap();

        ws.write(
            ".maru/drafts/index.json",
            &serde_json::json!([{
                "id": "draft-protected",
                "kind": "task",
                "title": "Protected",
                "status": "accepted",
                "source": "kimi",
                "originRefs": [],
                "bodyPath": "draft-protected.md",
                "promotedTo": SOURCE,
                "createdAt": "2026-08-08T00:00:00Z",
                "updatedAt": "2026-08-08T00:00:00Z"
            }])
            .to_string(),
        );
        let error = document_delete_plan(ws.s(), SOURCE.into()).unwrap_err();
        assert_eq!(error.code, DOCUMENT_DELETE_REFUSED);
        assert!(error.message.contains("promoted draft target"));
        assert!(ws.exists(SOURCE));
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_output_is_trashed_as_a_link() {
        let ws = Workspace::new();
        ws.write(SOURCE, "# Report\n");
        let outside = ws.home.root.path().join("outside.docx");
        fs::write(&outside, "outside").unwrap();
        ws.write(
            "notes/report.exports/manifest.yaml",
            "schema_version: 1\nsource: notes/report.md\nsource_sha256: x\nsource_byte_size: 1\ngenerated_at: now\noutputs:\n- format: docx\n  path: notes/report.exports/report.docx\n  status: ready\n",
        );
        std::os::unix::fs::symlink(&outside, ws.root.join("notes/report.exports/report.docx"))
            .unwrap();
        let plan = ws.plan();
        assert!(!plan.derived[1].is_dir);
        let _trash = ws.trash_fixtures(&plan);
        ws.apply(&plan, rels(&plan.derived)).unwrap();
        assert!(!ws.exists("notes/report.exports/report.docx"));
        assert_eq!(fs::read_to_string(&outside).unwrap(), "outside");
    }

    #[test]
    fn shared_studio_output_is_kept_and_outside_outputs_are_ignored() {
        // Each fixture holds the test-home lock, so the first must drop first.
        {
            let ws = seeded();
            ws.write(
                ".maru/studio/other-doc/state.json",
                &studio_state(
                    "other-doc",
                    "notes/other.md",
                    ".maru/studio/filled/report.hwpx",
                    "notes/other.md",
                ),
            );
            let plan = ws.plan();
            assert!(!rels(&plan.derived).contains(&".maru/studio/filled/report.hwpx".to_string()));
            assert!(rels(&plan.kept).contains(&".maru/studio/filled/report.hwpx".to_string()));
        }

        // A state that does not parse may record the same output: kept too.
        {
            let ws = seeded();
            ws.write(
                ".maru/studio/future-doc/state.json",
                r#"{"schemaVersion": 99, "hwpFields": {"lastOutputPath": ".maru/studio/filled/report.hwpx"}}"#,
            );
            let plan = ws.plan();
            assert!(rels(&plan.kept).contains(&".maru/studio/filled/report.hwpx".to_string()));
        }

        // A recorded output outside .maru/studio/filled never qualifies.
        let ws = Workspace::new();
        let source = ws.write(SOURCE, "# Report\n");
        ws.write("notes/important.md", "keep");
        ws.write(
            ".maru/studio/notes-report.md/state.json",
            &studio_state(
                "notes-report.md",
                &source.to_string_lossy(),
                "notes/important.md",
                "notes/important.md",
            ),
        );
        let plan = ws.plan();
        assert!(plan.derived.is_empty());
        assert!(!rels(&plan.kept).contains(&"notes/important.md".to_string()));
    }

    #[test]
    fn missing_source_is_stale() {
        let ws = seeded();
        let plan = ws.plan();
        fs::remove_file(ws.root.join(SOURCE)).unwrap();
        assert_eq!(
            ws.apply(&plan, Vec::new()).unwrap_err().code,
            DOCUMENT_DELETE_STALE
        );
    }
}
