// Maru Today — explicit task lifecycle transitions (complete / reopen /
// cancel / defer) with expected-hash optimistic concurrency, plus task
// trash. Provider (Google Tasks) mutations are never applied inline: they
// are recorded in the integration outbox (today_outbox.rs) and drained
// separately, so a completed local transition never depends on the network.
//
// Complete ordering is load-bearing for crash recovery:
//   1. write the durable `prepared` outbox record (when googleTaskId exists)
//   2. patch frontmatter (status/done/completedAt)
//   3. mark the outbox record `ready`
//   4. move the note into the archive bucket
//   5. append the `task_completed` event + best-effort day-snapshot update
// `ready` must land BEFORE the bucket move: recovery resolves a `prepared`
// record via the recorded note path, which the move invalidates — with the
// old ordering a crash between move and ready silently dropped the owed
// provider completion. A crash between 1 and 3 leaves a `prepared` record;
// `recover_outbox` marks it ready when the note landed at the expected
// status, drops it otherwise. A crash between 3 and 4 leaves a done note in
// its old bucket. Web completions first record a separate receipt intent,
// including when no provider exists. Explicit web recovery owns those rows.

use crate::atask_lock::{ipc_error, AtaskWorkspaceLock};
use crate::atomic_file::{with_path_transactions, PathTransactionLease, PathTransactionRequest};
use crate::document::revision_for;
use crate::frontmatter::{update_frontmatter_content, FrontmatterValue};
use crate::ipc_error::IpcError;
#[cfg(test)]
use crate::ipc_error::TASK_CONFLICT;
use crate::ipc_error::{TASK_STATE_CONFLICT, TASK_WEB_CHANGE_UNREADABLE, TASK_WEB_CHANGE_WAITING};
use crate::tasks::{
    bucket_from_task_path, normalize_task_frontmatter_aliases, resolve_tasks_root, string_field,
    target_path_for_bucket, task_status_from_content, yaml_to_json, TaskBucket, TaskStatus,
};
use crate::today::{
    TaskSyncStatus, TaskTransitionKind, TaskTransitionOutcome, TaskTransitionRequest,
};
use crate::today_outbox::{self, OutboxOp, OutboxRecord, OutboxStatus};
use crate::today_store::{append_task_event_for, note_task_transition};
use crate::vault::{normalize_existing_dir, parse_frontmatter, resolve_inside_vault};
use crate::vault_list::{assert_maru_can_write, WorkspaceWriteAction};
use chrono::Utc;
use serde::Serialize;
use serde_json::{json, Value as JsonValue};
use std::fs;
use std::path::{Path, PathBuf};

struct TransitionContext<'a> {
    workspace: &'a AtaskWorkspaceLock,
    work: PathBuf,
    tasks_root: PathBuf,
    path: PathBuf,
    destination: PathBuf,
    rel_path: String,
    raw: String,
    now_iso: String,
    date: String,
    google_task_id: Option<String>,
    google_task_list_id: Option<String>,
}

/// Step 1 of `complete`, factored out so the durable-before-local ordering
/// is directly testable: the `prepared` record exists on disk before any
/// local mutation happens.
#[allow(dead_code)] // Retained independent synchronous helper.
pub(crate) fn prepare_complete_op(
    work: &Path,
    rel_path: &str,
    google_task_id: &str,
    google_task_list_id: Option<String>,
    web_action_id: Option<String>,
    now_iso: &str,
) -> Result<OutboxRecord, String> {
    today_outbox::enqueue_record(
        work,
        today_outbox::OutboxRecordDraft {
            op: OutboxOp::Complete,
            task_path: rel_path.to_string(),
            google_task_id: google_task_id.to_string(),
            google_task_list_id,
            payload: None,
            status: OutboxStatus::Prepared,
            web_action_id,
            calendar_id: None,
            calendar: None,
        },
        now_iso,
    )
}

fn load_context<'a>(
    workspace: &'a AtaskWorkspaceLock,
    work_path: &str,
    task_path: &str,
    expected_task_hash: &str,
    date: Option<&str>,
    now_iso: Option<&str>,
) -> Result<TransitionContext<'a>, IpcError> {
    let work = normalize_existing_dir(work_path)?;
    let path = resolve_inside_vault(work_path, task_path)?;
    workspace.ensure_workspace(&work)?;
    let raw = workspace
        .read_checked(&path, expected_task_hash)
        .map_err(ipc_error)?;
    let tasks_root = resolve_tasks_root(&work, "tasks")?;
    let parts = parse_frontmatter(&raw);
    let frontmatter = normalize_task_frontmatter_aliases(yaml_to_json(&parts.meta));
    // Both spellings, as a web edit and the send read them.
    let link = |keys: [&str; 2]| keys.iter().find_map(|key| string_field(&frontmatter, key));
    let now_iso = now_iso
        .map(ToString::to_string)
        .unwrap_or_else(|| Utc::now().to_rfc3339());
    let date = date
        .map(ToString::to_string)
        .unwrap_or_else(|| now_iso.get(..10).unwrap_or(&now_iso).to_string());
    Ok(TransitionContext {
        workspace,
        work,
        tasks_root,
        destination: path.clone(),
        path,
        rel_path: task_path.to_string(),
        raw,
        google_task_id: link(["googleTaskId", "google_task_id"]),
        google_task_list_id: link(["googleTaskListId", "google_task_list_id"]),
        now_iso,
        date,
    })
}

/// A completion of a completed note, a cancel or a deferral of a closed one, or
/// an undo of a note that is not closed, comes from a screen that shows something
/// else than the note. It would write over the note and can send a request that
/// nobody asked for. A completion from the web that waits for this note brings its
/// own time, which a second completion would write over.
fn refuse_unfit(ctx: &TransitionContext, kind: TaskTransitionKind) -> Result<(), IpcError> {
    let bucket = bucket_from_task_path(&ctx.tasks_root, &ctx.path)?;
    let status = task_status_from_content(&ctx.raw, bucket);
    let archived = bucket == TaskBucket::Archive;
    let dated = || {
        let meta = parse_frontmatter(&ctx.raw).meta;
        meta.contains_key("done") || meta.contains_key("completedAt")
    };
    let reason = match (kind, status) {
        // Outside the archive, a completion stopped before the move.
        (TaskTransitionKind::Complete, TaskStatus::Done) if archived => {
            "is already in the archive, so it was not completed again. \
             Refresh Tasks; to complete it again, undo the completion or set its status \
             to active first"
        }
        (TaskTransitionKind::Complete, TaskStatus::Done) => {
            let (code, message) = match crate::web_actions::completion_waits(
                &ctx.work,
                &ctx.rel_path,
                &ctx.path,
                &ctx.raw,
            ) {
                Ok(false) => return Ok(()),
                Ok(true) => (
                    TASK_WEB_CHANGE_WAITING,
                    "The task was completed on the web and that change is not applied yet, \
                     so it was not completed again. Choose Apply web changes in Today > \
                     Sync status"
                        .to_string(),
                ),
                Err(unread) => (
                    TASK_WEB_CHANGE_UNREADABLE,
                    format!(
                        "{unread}. This change from the web may have completed the task, so it \
                         was not completed again. Repair or remove what is named here, then \
                         complete the task again"
                    ),
                ),
            };
            return Err(IpcError {
                code: code.to_string(),
                message,
            });
        }
        // Outside the archive, a cancel stopped before the move.
        (TaskTransitionKind::Cancel, TaskStatus::Cancelled) if !archived => return Ok(()),
        (
            TaskTransitionKind::Cancel | TaskTransitionKind::Defer,
            TaskStatus::Done | TaskStatus::Cancelled,
        ) => {
            "is closed, so it was neither cancelled nor deferred. \
             Refresh Tasks; to change it, undo the completion or the cancel first"
        }
        (TaskTransitionKind::Reopen, TaskStatus::Done | TaskStatus::Cancelled) => return Ok(()),
        // In the archive without its dates, an undo stopped before the move.
        // `run_reopen` takes the dates away in the write that sets the status.
        (TaskTransitionKind::Reopen, TaskStatus::Active) if archived && !dated() => return Ok(()),
        (TaskTransitionKind::Reopen, _) => {
            "is not completed or cancelled, so there is nothing to undo. \
             Refresh Tasks and check its status"
        }
        _ => return Ok(()),
    };
    Err(IpcError {
        code: TASK_STATE_CONFLICT.to_string(),
        message: format!(
            "The task has the status \"{}\" and {reason}",
            status.as_str()
        ),
    })
}

fn patch(content: &str, key: &str, value: Option<FrontmatterValue>) -> Result<String, String> {
    update_frontmatter_content(content, key, value)
}

fn move_to_bucket(ctx: &TransitionContext) -> Result<PathBuf, String> {
    let dest = &ctx.destination;
    if dest == &ctx.path {
        return Ok(dest.clone());
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("Cannot create task target: {err}"))?;
    }
    ctx.workspace.check_target(dest)?;
    fs::rename(&ctx.path, dest).map_err(|err| format!("Cannot move task note: {err}"))?;
    Ok(dest.clone())
}

fn rel_path_for(work: &Path, path: &Path) -> String {
    path.strip_prefix(work)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

fn outcome_for(
    final_path: &Path,
    bucket: TaskBucket,
    sync_status: TaskSyncStatus,
    task_id: &str,
) -> Result<TransitionResult, String> {
    let raw =
        fs::read_to_string(final_path).map_err(|err| format!("Cannot read task note: {err}"))?;
    Ok(TransitionResult {
        path: final_path.to_path_buf(),
        outcome: TaskTransitionOutcome {
            task_id: task_id.to_string(),
            new_task_hash: revision_for(&raw),
            bucket: bucket.as_str().to_string(),
            sync_status,
        },
    })
}

/// A transition's outcome plus the note's final location. The claim guard
/// needs the post-move path to rebind an opted-in task's claim, and the
/// outcome itself is a public payload that must not grow a field for it.
struct TransitionResult {
    path: PathBuf,
    outcome: TaskTransitionOutcome,
}

fn completed_task_content(ctx: &TransitionContext) -> Result<String, String> {
    let updated = patch(
        &ctx.raw,
        "status",
        Some(FrontmatterValue::String("done".to_string())),
    )?;
    let updated = patch(
        &updated,
        "done",
        Some(FrontmatterValue::String(ctx.date.clone())),
    )?;
    patch(
        &updated,
        "completedAt",
        Some(FrontmatterValue::String(ctx.now_iso.clone())),
    )
}

fn run_complete(
    lease: &PathTransactionLease,
    ctx: TransitionContext,
    request: &TaskTransitionRequest,
    updated: String,
    web: Option<&crate::web_actions::receipt_intent::Attempt<'_>>,
    claimed: bool,
) -> Result<TransitionResult, String> {
    // Reserve the provider record identity without publishing it.
    let prepared = match &ctx.google_task_id {
        Some(google_task_id) => Some(today_outbox::new_record(
            today_outbox::OutboxRecordDraft {
                op: OutboxOp::Complete,
                task_path: ctx.rel_path.clone(),
                google_task_id: google_task_id.clone(),
                google_task_list_id: ctx.google_task_list_id.clone(),
                payload: None,
                status: OutboxStatus::Prepared,
                web_action_id: request.web_action_id.clone(),
                calendar_id: None,
                calendar: None,
            },
            &ctx.now_iso,
        )),
        None => None,
    };
    let intent = web
        .map(|receipt| {
            receipt.prepare(
                &ctx.work,
                &ctx.raw,
                &ctx.destination,
                &updated,
                prepared.as_ref(),
                claimed,
            )
        })
        .transpose()?;
    let write_note = || ctx.workspace.replace(&ctx.path, &ctx.raw, &updated);
    if let Some(record) = &prepared {
        crate::web_actions::receipt_intent::first_write(intent, || {
            if web.is_some() {
                ctx.workspace
                    .check_revision(&ctx.path, &revision_for(&ctx.raw))?;
            }
            today_outbox::write_record_in_transaction(lease, &ctx.work, record)
        })?;
        // The prepared outbox row is durable even if the note write fails.
        write_note()?;
    } else {
        crate::web_actions::receipt_intent::first_write(intent, write_note)?;
    }
    #[cfg(test)]
    if web.is_some() {
        crate::web_actions::receipt_intent::interruption("note")?;
    }
    // 3. Prepared -> ready, BEFORE the move invalidates the recorded path;
    // until this lands, recovery owns the record.
    let sync_status = match prepared {
        Some(mut record) => {
            today_outbox::set_record_status_in_transaction(
                lease,
                &ctx.work,
                &mut record,
                OutboxStatus::Ready,
                &ctx.now_iso,
            )?;
            TaskSyncStatus::Syncing
        }
        None => TaskSyncStatus::Local,
    };
    // 4. Bucket move.
    let final_path = move_to_bucket(&ctx)?;
    let final_rel = rel_path_for(&ctx.work, &final_path);
    // 5. Event + day-snapshot reflection — best-effort: the completion and
    // its provider op are already durable, so an unwritable events dir must
    // not fail the transition (or, worse, strand the record `prepared`).
    let _ = append_task_event_for(
        &ctx.work,
        &ctx.date,
        "task_completed",
        Some(request.task_id.clone()),
        json!({
            "fromPath": ctx.rel_path,
            "taskPath": final_rel,
            "bucket": "archive",
            "displayTitle": request
                .payload
                .get("displayTitle")
                .cloned()
                .unwrap_or(JsonValue::Null),
        }),
        ctx.now_iso.clone(),
    );
    let _ = note_task_transition(&ctx.work, &ctx.date, &request.task_id, "done");
    outcome_for(
        &final_path,
        TaskBucket::Archive,
        sync_status,
        &request.task_id,
    )
}

fn run_reopen(
    lease: &PathTransactionLease,
    ctx: TransitionContext,
    task_id: &str,
) -> Result<TransitionResult, String> {
    // Same durable ordering as complete: the provider mirror (not for a
    // completion that Google never got) is recorded `prepared` BEFORE the local
    // mutation, promoted to `ready` after the patch and before the move.
    let prepared = match &ctx.google_task_id {
        Some(google_task_id) if today_outbox::reopen_has_to_follow(&ctx.work, google_task_id)? => {
            Some(today_outbox::enqueue_record_in_transaction(
                lease,
                &ctx.work,
                today_outbox::OutboxRecordDraft {
                    op: OutboxOp::Reopen,
                    task_path: ctx.rel_path.clone(),
                    google_task_id: google_task_id.to_string(),
                    google_task_list_id: ctx.google_task_list_id.clone(),
                    payload: None,
                    status: OutboxStatus::Prepared,
                    web_action_id: None,
                    calendar_id: None,
                    calendar: None,
                },
                &ctx.now_iso,
            )?)
        }
        _ => None,
    };
    let mut updated = patch(
        &ctx.raw,
        "status",
        Some(FrontmatterValue::String("active".to_string())),
    )?;
    updated = patch(&updated, "done", None)?;
    updated = patch(&updated, "completedAt", None)?;
    ctx.workspace.replace(&ctx.path, &ctx.raw, &updated)?;
    let sync_status = match prepared {
        Some(mut record) => {
            today_outbox::set_record_status_in_transaction(
                lease,
                &ctx.work,
                &mut record,
                OutboxStatus::Ready,
                &ctx.now_iso,
            )?;
            TaskSyncStatus::Syncing
        }
        None => TaskSyncStatus::Local,
    };
    let final_path = move_to_bucket(&ctx)?;
    let final_rel = rel_path_for(&ctx.work, &final_path);
    let _ = append_task_event_for(
        &ctx.work,
        &ctx.date,
        "task_reopened",
        Some(task_id.to_string()),
        json!({ "fromPath": ctx.rel_path, "taskPath": final_rel, "bucket": "active" }),
        ctx.now_iso.clone(),
    );
    let _ = note_task_transition(&ctx.work, &ctx.date, task_id, "active");
    outcome_for(&final_path, TaskBucket::Active, sync_status, task_id)
}

fn run_cancel(ctx: TransitionContext, task_id: &str) -> Result<TransitionResult, String> {
    // Maru-only by default: cancelling never queues provider ops.
    let updated = patch(
        &ctx.raw,
        "status",
        Some(FrontmatterValue::String("cancelled".to_string())),
    )?;
    ctx.workspace.replace(&ctx.path, &ctx.raw, &updated)?;
    let final_path = move_to_bucket(&ctx)?;
    let final_rel = rel_path_for(&ctx.work, &final_path);
    append_task_event_for(
        &ctx.work,
        &ctx.date,
        "task_cancelled",
        Some(task_id.to_string()),
        json!({ "fromPath": ctx.rel_path, "taskPath": final_rel, "bucket": "archive" }),
        ctx.now_iso.clone(),
    )?;
    let _ = note_task_transition(&ctx.work, &ctx.date, task_id, "cancelled");
    outcome_for(
        &final_path,
        TaskBucket::Archive,
        TaskSyncStatus::Local,
        task_id,
    )
}

fn run_defer(
    ctx: TransitionContext,
    request: &TaskTransitionRequest,
) -> Result<TransitionResult, String> {
    let defer_date = request
        .defer_date
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| "task_defer_date_required".to_string())?;
    let mut updated = patch(
        &ctx.raw,
        "deferDate",
        Some(FrontmatterValue::String(defer_date.to_string())),
    )?;
    // Optional new due date rides in the free-form payload.
    if let Some(due) = request
        .payload
        .get("due")
        .and_then(JsonValue::as_str)
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        updated = patch(
            &updated,
            "due",
            Some(FrontmatterValue::String(due.to_string())),
        )?;
    }
    ctx.workspace.replace(&ctx.path, &ctx.raw, &updated)?;
    let bucket = bucket_from_task_path(&ctx.tasks_root, &ctx.path)?;
    append_task_event_for(
        &ctx.work,
        &ctx.date,
        "task_deferred",
        Some(request.task_id.clone()),
        json!({ "taskPath": ctx.rel_path, "deferDate": defer_date }),
        ctx.now_iso.clone(),
    )?;
    let _ = note_task_transition(&ctx.work, &ctx.date, &request.task_id, "deferred");
    outcome_for(&ctx.path, bucket, TaskSyncStatus::Local, &request.task_id)
}

/// Apply an explicit task lifecycle transition. Concurrency: the note's
/// sha256 must equal `expected_task_hash` or the transition is rejected;
/// shared path admission precedes the Today workspace lock and serializes
/// the hash-check-then-write against Files, document saves and task writers.
/// External editors remain outside process-local admission.
pub fn task_transition(
    work_path: String,
    request: TaskTransitionRequest,
) -> Result<TaskTransitionOutcome, IpcError> {
    let work = normalize_existing_dir(&work_path)?;
    let workspace = AtaskWorkspaceLock::acquire(&work)?;
    let source = resolve_inside_vault(&work_path, &request.task_path)?;
    workspace
        .check_revision(&source, &request.expected_task_hash)
        .map_err(ipc_error)?;
    // Claim lock follows the workspace lock, never inside a lease: a provider holding the claim
    // must finish its source check and spawn before this note can be
    // completed. Ordinary notes and non-opt-in tasks get `None`.
    let mut claim = crate::task_execution_claims::guard_task_mutation(&work, &source)?;
    let lexical_work = if Path::new(&work_path).is_absolute() {
        PathBuf::from(&work_path)
    } else {
        std::env::current_dir()
            .map_err(|err| format!("Cannot resolve task cwd: {err}"))?
            .join(&work_path)
    };
    // Reserve whole allocation directories: bucket and outbox/trash names are
    // chosen only after admission. Include lexical aliases as well as resolved
    // paths so renaming a workspace symlink cannot race its descendants.
    let tasks_root = resolve_tasks_root(&work, "tasks")?;
    let mut paths = vec![
        source.clone(),
        tasks_root.clone(),
        tasks_root.join("active"),
        tasks_root.join("archive"),
        work.join(".maru"),
        work.join(".maru/today"),
        work.join(".maru/today/events"),
        work.join(".maru/today/outbox"),
        work.join(".maru/trash"),
        work.join(".maru/trash/tasks"),
    ];
    let target = match request.kind {
        TaskTransitionKind::Complete | TaskTransitionKind::Cancel => Some(TaskBucket::Archive),
        TaskTransitionKind::Reopen => Some(TaskBucket::Active),
        TaskTransitionKind::Defer => None,
    };
    if let Some(bucket) = target {
        let destination = target_path_for_bucket(&tasks_root, &source, bucket)?;
        paths.push(
            destination
                .parent()
                .ok_or_else(|| "Task target has no parent".to_string())?
                .to_path_buf(),
        );
    }
    // A parent reservation does not cover a child's distinct physical
    // symlink destination. Reserve existing endpoints independently, including
    // linked event files and linked allocation directories.
    for root in [
        &tasks_root,
        &work.join(".maru/today"),
        &work.join(".maru/trash"),
    ] {
        if root.is_dir() {
            for entry in walkdir::WalkDir::new(root).follow_links(true) {
                let entry =
                    entry.map_err(|err| format!("Cannot inspect task transaction paths: {err}"))?;
                if entry.path_is_symlink() {
                    paths.push(entry.into_path());
                }
            }
        }
    }
    if let Some(guard) = &claim {
        paths.extend(guard.paths());
    }
    let paths = paths.into_iter().flat_map(|path| {
        let alias = path
            .strip_prefix(&work)
            .map(|rel| lexical_work.join(rel))
            .unwrap_or_else(|_| path.clone());
        [path, alias]
    });
    let admission = PathTransactionRequest::new(paths)?
        .require_parent(&work)?
        .require_parent(
            source
                .parent()
                .ok_or_else(|| "Task has no parent".to_string())?,
        )?
        .with_workspace_registry()?;
    with_path_transactions(admission, |lease| {
        Ok(task_transition_in_transaction(
            &workspace,
            lease,
            work_path,
            request,
            claim.as_mut(),
            None,
        ))
    })?
}

/// Borrowed entry for callers already holding the complete write set. Lock
/// order remains workspace -> claim lock -> shared admission -> Today work lock -> event
/// append lock; outbox and day reflection helpers do not reacquire admission.
/// `claim` is the guard the caller took before its lease — this entry must
/// never acquire one, because the lease is already held.
pub(crate) fn task_transition_in_transaction(
    workspace: &AtaskWorkspaceLock,
    lease: &PathTransactionLease,
    work_path: String,
    request: TaskTransitionRequest,
    mut claim: Option<&mut crate::task_execution_claims::TaskMutationGuard>,
    web: Option<&crate::web_actions::receipt_intent::Attempt<'_>>,
) -> Result<TaskTransitionOutcome, IpcError> {
    if web.is_none() && request.web_action_id.is_some() {
        return Err("Only a validated web receipt may supply a web action ID. Apply the pending receipt instead".to_string().into());
    }
    let work = normalize_existing_dir(&work_path)?;
    let source = resolve_inside_vault(&work_path, &request.task_path)?;
    let tasks_root = resolve_tasks_root(&work, "tasks")?;
    let mut paths = vec![
        source.clone(),
        tasks_root.clone(),
        tasks_root.join("active"),
        tasks_root.join("archive"),
        work.join(".maru"),
        work.join(".maru/today"),
        work.join(".maru/today/events"),
        work.join(".maru/today/outbox"),
        work.join(".maru/trash"),
        work.join(".maru/trash/tasks"),
    ];
    let target = match request.kind {
        TaskTransitionKind::Complete | TaskTransitionKind::Cancel => Some(TaskBucket::Archive),
        TaskTransitionKind::Reopen => Some(TaskBucket::Active),
        TaskTransitionKind::Defer => None,
    };
    if let Some(bucket) = target {
        let destination = target_path_for_bucket(&tasks_root, &source, bucket)?;
        paths.push(
            destination
                .parent()
                .ok_or_else(|| "Task target has no parent".to_string())?
                .to_path_buf(),
        );
    }
    // A parent reservation does not cover a child's distinct physical
    // symlink destination. Reserve existing endpoints independently, including
    // linked event files and linked allocation directories.
    for root in [
        &tasks_root,
        &work.join(".maru/today"),
        &work.join(".maru/trash"),
    ] {
        if root.is_dir() {
            for entry in walkdir::WalkDir::new(root).follow_links(true) {
                let entry =
                    entry.map_err(|err| format!("Cannot inspect task transaction paths: {err}"))?;
                if entry.path_is_symlink() {
                    paths.push(entry.into_path());
                }
            }
        }
    }
    lease.ensure_covered(paths)?;
    lease.ensure_workspace_registry()?;
    if let Some(guard) = &claim {
        guard.check(lease, &source)?;
    }
    lease.before_effect()?;
    assert_maru_can_write(&work_path, WorkspaceWriteAction::Modify)?;
    let work = normalize_existing_dir(&work_path)?;
    let lock = crate::today_store::work_lock_for(&work)?;
    let _guard = lock
        .lock()
        .map_err(|_| "today_work_lock_poisoned".to_string())?;
    let mut ctx = load_context(
        workspace,
        &work_path,
        &request.task_path,
        &request.expected_task_hash,
        request.date.as_deref(),
        request.now_iso.as_deref(),
    )?;
    // The web has written the completion into the note of its receipt.
    if web.is_none() {
        refuse_unfit(&ctx, request.kind)?;
    }
    // Never queue a provider operation or patch the note on an occupied move.
    if let Some(bucket) = target {
        ctx.destination = crate::tasks::checked_bucket_target(
            workspace,
            &ctx.tasks_root,
            &ctx.path,
            bucket,
            request.bucket_targets.as_ref(),
        )
        .map_err(ipc_error)?;
    }
    let result = match request.kind {
        TaskTransitionKind::Complete => {
            assert_maru_can_write(&work_path, WorkspaceWriteAction::RenameMove)?;
            // Admission/refusal precedes the prepared provider record. For
            // ordinary tasks that record remains the first durable effect.
            let updated = completed_task_content(&ctx)?;
            crate::task_completion::guard_managed_task_write(
                &ctx.work,
                &ctx.path,
                Some(&ctx.raw),
                Some(&updated),
            )?;
            crate::task_completion::guard_managed_task_move(
                &ctx.work,
                &ctx.path,
                &ctx.destination,
            )?;
            run_complete(lease, ctx, &request, updated, web, claim.is_some())
        }
        TaskTransitionKind::Reopen => {
            assert_maru_can_write(&work_path, WorkspaceWriteAction::RenameMove)?;
            run_reopen(lease, ctx, &request.task_id)
        }
        TaskTransitionKind::Cancel => {
            assert_maru_can_write(&work_path, WorkspaceWriteAction::RenameMove)?;
            run_cancel(ctx, &request.task_id)
        }
        TaskTransitionKind::Defer => run_defer(ctx, &request),
    };
    let result = result.map_err(ipc_error)?;
    // Rebind the claim to the note's post-move path; a completion moves an
    // Active claim to NeedsReview so the provider cannot adopt into it.
    if let Some(guard) = claim.as_mut() {
        guard.after_mutation(lease, &result.path)?;
    }
    Ok(result.outcome)
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct TaskTrashOutcome {
    pub trashed_path: String,
}

fn unique_task_trash_path(work: &Path, source: &Path) -> Result<PathBuf, String> {
    let stem = source
        .file_stem()
        .and_then(|value| value.to_str())
        .unwrap_or("task");
    let timestamp = Utc::now().format("%Y%m%d-%H%M%S");
    let trash_dir = work.join(".maru").join("trash").join("tasks");
    let base = format!("{stem}-{timestamp}");
    for counter in 1.. {
        let file_name = if counter == 1 {
            format!("{base}.md")
        } else {
            format!("{base}-{counter}.md")
        };
        let candidate = trash_dir.join(file_name);
        if !candidate.exists() {
            return Ok(candidate);
        }
    }
    Err("Cannot allocate trash path".to_string())
}

/// Existing trash names carry the move time, even when rename preserves
/// the source file's older edit time.
pub(crate) fn task_trash_time(path: &Path) -> Option<std::time::SystemTime> {
    let stem = path.file_stem()?.to_str()?;
    let parse = |stem: &str| {
        let suffix = stem.len().checked_sub(15)?;
        if !stem.get(..suffix)?.ends_with('-') {
            return None;
        }
        let timestamp =
            chrono::NaiveDateTime::parse_from_str(stem.get(suffix..)?, "%Y%m%d-%H%M%S").ok()?;
        Some(std::time::SystemTime::from(timestamp.and_utc()))
    };
    parse(stem).or_else(|| {
        let (prefix, counter) = stem.rsplit_once('-')?;
        let _ = counter.parse::<u32>().ok()?;
        parse(prefix)
    })
}

/// Rename with a copy+remove fallback (cross-device moves, some network
/// mounts). Shared with `web_actions.rs` for the pending -> applied move.
pub(crate) fn move_file(source: &Path, target: &Path) -> Result<(), String> {
    match fs::rename(source, target) {
        Ok(()) => Ok(()),
        Err(rename_err) => {
            fs::copy(source, target).map_err(|copy_err| {
                format!("Cannot move task note: {rename_err}; copy fallback failed: {copy_err}")
            })?;
            fs::remove_file(source)
                .map_err(|remove_err| format!("Cannot remove original after move: {remove_err}"))
        }
    }
}

/// Move a task note to `.maru/trash/tasks/`. Provider deletion is opt-in:
/// only `remote_delete: true` with a googleTaskId queues a `delete` op.
pub fn task_trash(
    work_path: String,
    task_path: String,
    expected_task_hash: String,
    remote_delete: Option<bool>,
) -> Result<TaskTrashOutcome, IpcError> {
    let work = normalize_existing_dir(&work_path)?;
    let workspace = AtaskWorkspaceLock::acquire(&work)?;
    let source = resolve_inside_vault(&work_path, &task_path)?;
    workspace
        .check_revision(&source, &expected_task_hash)
        .map_err(ipc_error)?;
    let lexical_work = if Path::new(&work_path).is_absolute() {
        PathBuf::from(&work_path)
    } else {
        std::env::current_dir()
            .map_err(|err| format!("Cannot resolve task cwd: {err}"))?
            .join(&work_path)
    };
    let tasks_root = resolve_tasks_root(&work, "tasks")?;
    let mut paths = vec![
        source.clone(),
        tasks_root.clone(),
        tasks_root.join("active"),
        tasks_root.join("archive"),
        work.join(".maru"),
        work.join(".maru/today"),
        work.join(".maru/today/events"),
        work.join(".maru/today/outbox"),
        work.join(".maru/trash"),
        work.join(".maru/trash/tasks"),
    ];
    // A parent reservation does not cover a child's distinct physical
    // symlink destination. Reserve existing endpoints independently, including
    // linked event files and linked allocation directories.
    for root in [
        &tasks_root,
        &work.join(".maru/today"),
        &work.join(".maru/trash"),
    ] {
        if root.is_dir() {
            for entry in walkdir::WalkDir::new(root).follow_links(true) {
                let entry =
                    entry.map_err(|err| format!("Cannot inspect task transaction paths: {err}"))?;
                if entry.path_is_symlink() {
                    paths.push(entry.into_path());
                }
            }
        }
    }
    let paths = paths.into_iter().flat_map(|path| {
        let alias = path
            .strip_prefix(&work)
            .map(|rel| lexical_work.join(rel))
            .unwrap_or_else(|_| path.clone());
        [path, alias]
    });
    let admission = PathTransactionRequest::new(paths)?
        .require_parent(&work)?
        .require_parent(
            source
                .parent()
                .ok_or_else(|| "Task has no parent".to_string())?,
        )?
        .with_workspace_registry()?;
    with_path_transactions(admission, |lease| {
        Ok(task_trash_in_transaction(
            &workspace,
            lease,
            work_path,
            task_path,
            expected_task_hash,
            remote_delete,
        ))
    })?
}

pub(crate) fn task_trash_in_transaction(
    workspace: &AtaskWorkspaceLock,
    lease: &PathTransactionLease,
    work_path: String,
    task_path: String,
    expected_task_hash: String,
    remote_delete: Option<bool>,
) -> Result<TaskTrashOutcome, IpcError> {
    let work = normalize_existing_dir(&work_path)?;
    let source = resolve_inside_vault(&work_path, &task_path)?;
    let tasks_root = resolve_tasks_root(&work, "tasks")?;
    let mut paths = vec![
        source.clone(),
        tasks_root.clone(),
        tasks_root.join("active"),
        tasks_root.join("archive"),
        work.join(".maru"),
        work.join(".maru/today"),
        work.join(".maru/today/events"),
        work.join(".maru/today/outbox"),
        work.join(".maru/trash"),
        work.join(".maru/trash/tasks"),
    ];
    // A parent reservation does not cover a child's distinct physical
    // symlink destination. Reserve existing endpoints independently, including
    // linked event files and linked allocation directories.
    for root in [
        &tasks_root,
        &work.join(".maru/today"),
        &work.join(".maru/trash"),
    ] {
        if root.is_dir() {
            for entry in walkdir::WalkDir::new(root).follow_links(true) {
                let entry =
                    entry.map_err(|err| format!("Cannot inspect task transaction paths: {err}"))?;
                if entry.path_is_symlink() {
                    paths.push(entry.into_path());
                }
            }
        }
    }
    lease.ensure_covered(paths)?;
    lease.ensure_workspace_registry()?;
    lease.before_effect()?;
    assert_maru_can_write(&work_path, WorkspaceWriteAction::Delete)?;
    let work = normalize_existing_dir(&work_path)?;
    let lock = crate::today_store::work_lock_for(&work)?;
    let _guard = lock
        .lock()
        .map_err(|_| "today_work_lock_poisoned".to_string())?;
    let ctx = load_context(
        workspace,
        &work_path,
        &task_path,
        &expected_task_hash,
        None,
        None,
    )?;
    let trash_path = unique_task_trash_path(&ctx.work, &ctx.path)?;
    if let Some(parent) = trash_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|err| format!("Cannot create trash directory: {err}"))?;
    }
    let bytes = fs::metadata(&ctx.path)
        .map_err(|error| format!("Cannot inspect task size: {error}; reopen the task and retry"))?
        .len();
    crate::maru_dir::layout_maintenance::check_cap_write(
        crate::maru_dir::MaruRoot::Workspace,
        "trash",
        bytes,
    )?;
    move_file(&ctx.path, &trash_path)?;
    crate::maru_dir::layout_maintenance::maintain_layout_cap(
        &ctx.work.join(".maru"),
        crate::maru_dir::MaruRoot::Workspace,
        "trash",
        &trash_path,
    );
    if remote_delete.unwrap_or(false) {
        if let Some(google_task_id) = &ctx.google_task_id {
            today_outbox::enqueue_record_in_transaction(
                lease,
                &ctx.work,
                today_outbox::OutboxRecordDraft {
                    op: OutboxOp::Delete,
                    task_path: ctx.rel_path.clone(),
                    google_task_id: google_task_id.to_string(),
                    google_task_list_id: ctx.google_task_list_id.clone(),
                    payload: None,
                    status: OutboxStatus::Ready,
                    web_action_id: None,
                    calendar_id: None,
                    calendar: None,
                },
                &ctx.now_iso,
            )?;
        }
    }
    let day = ctx.date.clone();
    append_task_event_for(
        &ctx.work,
        &day,
        "task_trashed",
        None,
        json!({
            "taskPath": ctx.rel_path,
            "trashedPath": rel_path_for(&ctx.work, &trash_path),
            "remoteDelete": remote_delete.unwrap_or(false),
        }),
        ctx.now_iso.clone(),
    )?;
    Ok(TaskTrashOutcome {
        trashed_path: rel_path_for(&ctx.work, &trash_path),
    })
}

/// Owned command inputs cross to the blocking pool before filesystem access
/// or either admission/domain lock can wait. The synchronous APIs also serve
/// web_actions; no caller must enter these adapters while holding a work lock.
pub mod ipc {
    use super::*;

    #[tauri::command]
    pub async fn task_transition(
        work_path: String,
        request: TaskTransitionRequest,
    ) -> Result<TaskTransitionOutcome, IpcError> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(
                &[PathBuf::from(&work_path)],
                "worker:task_transition",
            );
            super::task_transition(work_path, request)
        })
        .await
        .map_err(|err| IpcError::from(format!("task_transition_task_failed: {err}")))?
    }

    #[tauri::command]
    pub async fn task_trash(
        work_path: String,
        task_path: String,
        expected_task_hash: String,
        remote_delete: Option<bool>,
    ) -> Result<TaskTrashOutcome, IpcError> {
        tauri::async_runtime::spawn_blocking(move || {
            #[cfg(test)]
            PathTransactionLease::test_stage(&[PathBuf::from(&work_path)], "worker:task_trash");
            super::task_trash(work_path, task_path, expected_task_hash, remote_delete)
        })
        .await
        .map_err(|err| IpcError::from(format!("task_trash_task_failed: {err}")))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::today::TaskTransitionKind;
    use crate::today_outbox::list_records;
    use serde_json::json;

    const NOW: &str = "2026-07-21T09:00:00+09:00";
    const DAY: &str = "2026-07-21";

    fn setup_task(content: &str) -> (tempfile::TempDir, String, String) {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir_all(tmp.path().join(".maru")).unwrap();
        let note = tmp.path().join("tasks/active/task.md");
        fs::create_dir_all(note.parent().unwrap()).unwrap();
        fs::write(&note, content).unwrap();
        let hash = revision_for(&fs::read_to_string(&note).unwrap());
        (tmp, hash, "tasks/active/task.md".to_string())
    }

    fn request(kind: TaskTransitionKind, hash: &str, rel: &str) -> TaskTransitionRequest {
        TaskTransitionRequest {
            task_id: "task-1".to_string(),
            task_path: rel.to_string(),
            kind,
            expected_task_hash: hash.to_string(),
            bucket_targets: None,
            defer_date: None,
            date: Some(DAY.to_string()),
            now_iso: Some(NOW.to_string()),
            web_action_id: None,
            payload: json!({}),
        }
    }

    fn work(tmp: &tempfile::TempDir) -> String {
        tmp.path().to_string_lossy().to_string()
    }

    #[test]
    fn desktop_transition_cannot_attach_an_unverified_receipt_id() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let raw = "---\nstatus: active\ngoogleTaskId: fake\n---\n# Test\n";
        let (tmp, hash, rel) = setup_task(raw);
        let mut input = request(TaskTransitionKind::Complete, &hash, &rel);
        input.web_action_id = Some(uuid::Uuid::new_v4().to_string());
        let error = task_transition(work(&tmp), input).unwrap_err();
        assert!(error.message.contains("validated web receipt"));
        assert_eq!(fs::read_to_string(tmp.path().join(&rel)).unwrap(), raw);
        assert!(list_records(tmp.path()).unwrap().is_empty());
        assert!(!tmp.path().join("tasks/archive/task.md").exists());
    }

    #[test]
    fn external_edit_after_prepare_is_checked_immediately_before_replacement() {
        let (tmp, hash, rel) = setup_task("---\nstatus: active\n---\n# Body\n");
        let note = tmp.path().canonicalize().unwrap().join(&rel);
        let changed = note.clone();
        let _write = crate::atomic_file::PathTransactionTestHook::new(
            note.clone(),
            "task-before-replace",
            move || {
                fs::write(&changed, "# External edit").unwrap();
            },
        );
        let err = task_transition(
            work(&tmp),
            request(TaskTransitionKind::Complete, &hash, &rel),
        )
        .unwrap_err();
        assert_eq!(err.code, TASK_CONFLICT);
        assert_eq!(fs::read_to_string(note).unwrap(), "# External edit");
        assert!(!tmp.path().join("tasks/archive/task.md").exists());
        assert!(!tmp.path().join(".maru/today/events").exists());
    }

    #[test]
    fn complete_preserves_an_existing_archived_task_with_the_same_name() {
        let (tmp, hash, rel) = setup_task("---\nstatus: active\n---\n# New task\n");
        let archive = tmp.path().join("tasks/archive/task.md");
        fs::create_dir_all(archive.parent().unwrap()).unwrap();
        fs::write(&archive, "# Earlier task").unwrap();
        let row = crate::tasks::scan_task_notes(work(&tmp), None)
            .unwrap()
            .into_iter()
            .find(|row| row.rel_path == rel)
            .unwrap();
        let mut transition =
            serde_json::to_value(request(TaskTransitionKind::Complete, &hash, &rel)).unwrap();
        transition["bucketTargets"] = serde_json::to_value(&row).unwrap()["bucketTargets"].clone();
        task_transition(work(&tmp), serde_json::from_value(transition).unwrap()).unwrap();
        assert_eq!(fs::read_to_string(archive).unwrap(), "# Earlier task");
        assert!(
            fs::read_to_string(tmp.path().join("tasks/archive/task-2.md"))
                .unwrap()
                .contains("# New task")
        );
        assert!(!tmp.path().join(rel).exists());
    }

    #[test]
    fn cancel_and_reopen_keep_both_notes_when_a_name_was_taken_at_scan() {
        let (tmp, hash, rel) = setup_task("---\nstatus: active\n---\n# Current\n");
        let root = tmp.path();
        fs::create_dir_all(root.join("tasks/archive")).unwrap();
        let previous = root.join("tasks/archive/task.md");
        fs::write(&previous, "# Past").unwrap();
        let row = |path: &str| {
            crate::tasks::scan_task_notes(work(&tmp), None)
                .unwrap()
                .into_iter()
                .find(|r| r.rel_path == path)
                .unwrap()
        };
        let mut cancel = request(TaskTransitionKind::Cancel, &hash, &rel);
        cancel.bucket_targets = Some(row(&rel).bucket_targets);
        task_transition(work(&tmp), cancel).unwrap();
        assert_eq!(fs::read_to_string(previous).unwrap(), "# Past");
        let cancelled = "tasks/archive/task-2.md";
        let active = root.join("tasks/active/task-2.md");
        fs::write(&active, "# Other").unwrap();
        let scanned = row(cancelled);
        let mut reopen = request(TaskTransitionKind::Reopen, &scanned.revision, cancelled);
        reopen.bucket_targets = Some(scanned.bucket_targets);
        task_transition(work(&tmp), reopen).unwrap();
        assert_eq!(fs::read_to_string(active).unwrap(), "# Other");
        assert!(fs::read_to_string(root.join("tasks/active/task-2-2.md"))
            .unwrap()
            .contains("# Current"));
        assert!(!root.join(cancelled).exists());
    }

    #[test]
    fn newly_occupied_alternate_rejects_before_outbox_and_refresh_picks_next_name() {
        let body = "---\nstatus: active\ngoogleTaskId: g-1\n---\n# Current\n";
        let (tmp, hash, rel) = setup_task(body);
        let root = tmp.path();
        let archive = root.join("tasks/archive");
        fs::create_dir_all(&archive).unwrap();
        fs::write(archive.join("task.md"), "# Earlier").unwrap();
        let scan = || {
            crate::tasks::scan_task_notes(work(&tmp), None)
                .unwrap()
                .into_iter()
                .find(|r| r.rel_path == rel)
                .unwrap()
        };
        let mut complete = request(TaskTransitionKind::Complete, &hash, &rel);
        complete.bucket_targets = Some(scan().bucket_targets);
        fs::write(archive.join("task-2.md"), "# Concurrent").unwrap();
        let err = task_transition(work(&tmp), complete.clone()).unwrap_err();
        assert_eq!(err.code, TASK_CONFLICT);
        assert_eq!(fs::read_to_string(root.join(&rel)).unwrap(), body);
        assert!(!root.join(".maru/today").exists());
        assert!(!archive.join("task-3.md").exists());
        complete.bucket_targets = Some(scan().bucket_targets);
        task_transition(work(&tmp), complete).unwrap();
        assert_eq!(
            fs::read_to_string(archive.join("task.md")).unwrap(),
            "# Earlier"
        );
        assert_eq!(
            fs::read_to_string(archive.join("task-2.md")).unwrap(),
            "# Concurrent"
        );
        assert!(fs::read_to_string(archive.join("task-3.md"))
            .unwrap()
            .contains("# Current"));
        assert_eq!(list_records(root).unwrap().len(), 1);
    }

    #[test]
    fn occupied_archive_rejects_completion_before_preparation() {
        let body = "---\nstatus: active\ngoogleTaskId: g-1\n---\n# Body\n";
        let (tmp, hash, rel) = setup_task(body);
        let archive = tmp.path().join("tasks/archive/task.md");
        fs::create_dir(archive.parent().unwrap()).unwrap();
        fs::write(&archive, "occupied").unwrap();
        let err = task_transition(
            work(&tmp),
            request(TaskTransitionKind::Complete, &hash, &rel),
        )
        .unwrap_err();
        assert_eq!(err.code, TASK_CONFLICT);
        assert_eq!(fs::read_to_string(tmp.path().join(&rel)).unwrap(), body);
        assert_eq!(fs::read_to_string(archive).unwrap(), "occupied");
        assert!(!tmp.path().join(".maru/today").exists());
    }

    #[test]
    fn complete_patches_moves_and_emits_event() {
        let (tmp, hash, rel) =
            setup_task("---\ntitle: Ship\nstatus: active\nowner: Luca\n# a comment\n---\n# Body\n");
        let mut request = request(TaskTransitionKind::Complete, &hash, &rel);
        request.payload = json!({ "displayTitle": "Ship the release" });
        let outcome = task_transition(work(&tmp), request).unwrap();

        assert_eq!(outcome.bucket, "archive");
        assert_eq!(outcome.sync_status, TaskSyncStatus::Local);
        let archived = tmp.path().join("tasks/archive/task.md");
        assert!(archived.exists());
        let raw = fs::read_to_string(&archived).unwrap();
        assert!(raw.contains("status: done"));
        assert!(raw.contains(&format!("done: {DAY}")));
        assert!(raw.contains(&format!("completedAt: \"{NOW}\"")));
        // Unknown keys, comments, and body survive.
        assert!(raw.contains("owner: Luca"));
        assert!(raw.contains("# a comment"));
        assert!(raw.contains("# Body"));
        assert_eq!(outcome.new_task_hash, revision_for(&raw));

        let events =
            fs::read_to_string(tmp.path().join(".maru/today/events/2026-07.jsonl")).unwrap();
        assert!(events.contains("\"kind\":\"task_completed\""));
        assert!(events.contains("\"taskId\":\"task-1\""));
        assert!(events.contains("\"displayTitle\":\"Ship the release\""));
    }

    #[test]
    fn transition_rejects_stale_expected_hash() {
        let (tmp, _hash, rel) = setup_task("---\nstatus: active\n---\n# Body\n");
        let mut req = request(TaskTransitionKind::Complete, "bogus", &rel);
        req.expected_task_hash = "bogus".to_string();
        let err = task_transition(work(&tmp), req).unwrap_err();
        assert_eq!(err.code, TASK_CONFLICT);
        assert!(err
            .to_string()
            .starts_with("task_conflict: expected hash bogus, found "));
    }

    #[test]
    fn complete_with_google_task_id_queues_outbox_op() {
        let (tmp, hash, rel) = setup_task(
            "---\nstatus: active\ngoogleTaskId: g-1\ngoogleTaskListId: list-1\n---\n# Body\n",
        );
        let outcome = task_transition(
            work(&tmp),
            request(TaskTransitionKind::Complete, &hash, &rel),
        )
        .unwrap();

        assert_eq!(outcome.sync_status, TaskSyncStatus::Syncing);
        let records = list_records(tmp.path()).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].op, OutboxOp::Complete);
        assert_eq!(records[0].status, OutboxStatus::Ready);
        assert_eq!(records[0].google_task_id, "g-1");
        assert_eq!(records[0].google_task_list_id.as_deref(), Some("list-1"));
    }

    #[test]
    fn a_transition_reads_the_other_spelling_of_the_google_ids() {
        let (tmp, hash, rel) = setup_task(
            "---\nstatus: active\ngoogle_task_id: g-1\ngoogle_task_list_id: list-1\n---\n# Body\n",
        );
        let outcome = task_transition(
            work(&tmp),
            request(TaskTransitionKind::Complete, &hash, &rel),
        )
        .unwrap();
        assert_eq!(outcome.sync_status, TaskSyncStatus::Syncing);
        let records = list_records(tmp.path()).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].op, OutboxOp::Complete);
        assert_eq!(records[0].google_task_id, "g-1");
        assert_eq!(records[0].google_task_list_id.as_deref(), Some("list-1"));
    }

    #[test]
    fn complete_marks_record_ready_before_move_and_survives_event_failure() {
        // Regression for the crash window that dropped provider completions:
        // `ready` must land before the archive move, and an unwritable
        // events dir must not abort a committed completion.
        let (tmp, hash, rel) = setup_task("---\nstatus: active\ngoogleTaskId: g-1\n---\n# Body\n");
        // `.maru/today/events` as a FILE makes every event append fail.
        let events_dir = tmp.path().join(".maru/today/events");
        fs::create_dir_all(events_dir.parent().unwrap()).unwrap();
        fs::write(&events_dir, "not a directory").unwrap();

        let outcome = task_transition(
            work(&tmp),
            request(TaskTransitionKind::Complete, &hash, &rel),
        )
        .unwrap();
        assert_eq!(outcome.sync_status, TaskSyncStatus::Syncing);
        assert!(tmp.path().join("tasks/archive/task.md").exists());
        let records = list_records(tmp.path()).unwrap();
        assert_eq!(records[0].status, OutboxStatus::Ready);
    }

    #[test]
    fn prepared_complete_recovers_when_patch_landed_before_ready() {
        // Crash between the frontmatter patch and prepared->ready: the note
        // is done at the RECORDED (pre-move) path, so recovery must promote
        // the record, not drop it.
        let (tmp, _hash, rel) = setup_task("---\nstatus: active\ngoogleTaskId: g-9\n---\n# Body\n");
        let record = prepare_complete_op(tmp.path(), &rel, "g-9", None, None, NOW).unwrap();
        let note = tmp.path().join(&rel);
        let patched = update_frontmatter_content(
            &fs::read_to_string(&note).unwrap(),
            "status",
            Some(FrontmatterValue::String("done".to_string())),
        )
        .unwrap();
        fs::write(&note, patched).unwrap();

        let recovery = today_outbox::recover_outbox(tmp.path()).unwrap();
        assert_eq!(recovery.recovered, 1);
        assert_eq!(recovery.dropped, 0);
        let records = list_records(tmp.path()).unwrap();
        assert_eq!(records[0].id, record.id);
        assert_eq!(records[0].status, OutboxStatus::Ready);
    }

    #[test]
    fn prepared_record_is_durable_before_local_mutation() {
        // Simulates a crash immediately after step 1: the prepared record
        // exists while the note is still active, and recovery drops it.
        let (tmp, _hash, rel) = setup_task("---\nstatus: active\n---\n# Body\n");
        let record = prepare_complete_op(tmp.path(), &rel, "g-9", None, None, NOW).unwrap();
        assert_eq!(record.status, OutboxStatus::Prepared);
        assert!(tmp
            .path()
            .join(format!(".maru/today/outbox/{}.json", record.id))
            .exists());

        let recovery = today_outbox::recover_outbox(tmp.path()).unwrap();
        assert_eq!(recovery.dropped, 1);
        assert!(list_records(tmp.path()).unwrap().is_empty());
    }

    #[test]
    fn reopen_restores_active_and_queues_provider_op_after_synced_complete() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join(".maru")).unwrap();
        let note = tmp.path().join("tasks/archive/task.md");
        fs::create_dir_all(note.parent().unwrap()).unwrap();
        fs::write(
            &note,
            "---\nstatus: done\ndone: 2026-07-20\ncompletedAt: \"2026-07-20T10:00:00+09:00\"\ngoogleTaskId: g-1\n---\n# Body\n",
        )
        .unwrap();
        // A complete op already drained to the provider.
        let mut synced =
            prepare_complete_op(tmp.path(), "tasks/archive/task.md", "g-1", None, None, NOW)
                .unwrap();
        today_outbox::set_record_status(tmp.path(), &mut synced, OutboxStatus::Synced, NOW)
            .unwrap();

        let hash = revision_for(&fs::read_to_string(&note).unwrap());
        let outcome = task_transition(
            work(&tmp),
            request(TaskTransitionKind::Reopen, &hash, "tasks/archive/task.md"),
        )
        .unwrap();

        assert_eq!(outcome.bucket, "active");
        assert_eq!(outcome.sync_status, TaskSyncStatus::Syncing);
        let raw = fs::read_to_string(tmp.path().join("tasks/active/task.md")).unwrap();
        assert!(raw.contains("status: active"));
        assert!(!raw.contains("done:"));
        assert!(!raw.contains("completedAt"));
        assert!(raw.contains("googleTaskId: g-1"));
        let reopen = list_records(tmp.path())
            .unwrap()
            .into_iter()
            .find(|record| record.op == OutboxOp::Reopen)
            .expect("provider reopen op queued");
        assert_eq!(reopen.status, OutboxStatus::Ready);
    }

    #[test]
    fn reopen_without_prior_sync_stays_local() {
        let tmp = tempfile::tempdir().unwrap();
        fs::create_dir(tmp.path().join(".maru")).unwrap();
        let note = tmp.path().join("tasks/archive/task.md");
        fs::create_dir_all(note.parent().unwrap()).unwrap();
        fs::write(&note, "---\nstatus: done\n---\n# Body\n").unwrap();
        let hash = revision_for(&fs::read_to_string(&note).unwrap());
        let outcome = task_transition(
            work(&tmp),
            request(TaskTransitionKind::Reopen, &hash, "tasks/archive/task.md"),
        )
        .unwrap();
        assert_eq!(outcome.sync_status, TaskSyncStatus::Local);
        assert!(list_records(tmp.path()).unwrap().is_empty());
    }

    // --- An undone completion (#785) ------------------------------------------

    const LINKED: &str = "---\nstatus: active\ngoogleTaskId: g-1\n---\n# Body\n";
    const ACTIVE: &str = "tasks/active/task.md";
    const ARCHIVED: &str = "tasks/archive/task.md";
    /// Long after every back-off.
    #[cfg(unix)]
    const LATER: &str = "2026-07-23T09:00:00+09:00";

    fn step_at(tmp: &tempfile::TempDir, kind: TaskTransitionKind, rel: &str, now: &str) {
        let hash = revision_for(&fs::read_to_string(tmp.path().join(rel)).unwrap());
        let mut request = request(kind, &hash, rel);
        request.now_iso = Some(now.to_string());
        task_transition(work(tmp), request).unwrap();
    }

    fn step(tmp: &tempfile::TempDir, kind: TaskTransitionKind, rel: &str) {
        step_at(tmp, kind, rel, NOW);
    }

    /// The first row, changed on disk the way a sync leaves it.
    fn stored(tmp: &tempfile::TempDir, change: serde_json::Value) -> OutboxRecord {
        let id = list_records(tmp.path()).unwrap().remove(0).id;
        change_row(tmp, &id, &change)
    }

    fn change_row(tmp: &tempfile::TempDir, id: &str, change: &serde_json::Value) -> OutboxRecord {
        let path = tmp.path().join(format!(".maru/today/outbox/{id}.json"));
        let mut row: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        for (key, value) in change.as_object().unwrap() {
            row[key] = value.clone();
        }
        fs::write(path, row.to_string()).unwrap();
        row_of(tmp, id)
    }

    fn row_of(tmp: &tempfile::TempDir, id: &str) -> OutboxRecord {
        let mut rows = list_records(tmp.path()).unwrap().into_iter();
        rows.find(|row| row.id == id).unwrap()
    }

    /// Sends what is due, or the chosen rows, through a stub. Returns the status of
    /// each call.
    #[cfg(unix)]
    fn drained_at(tmp: &tempfile::TempDir, ids: Option<Vec<String>>, now: &str) -> Vec<String> {
        let log = tmp.path().join("gws.log");
        let gws = tmp.path().join("gws");
        let script = "#!/bin/sh\necho \"$@\" >> \"$0.log\"\necho '{}'\n";
        crate::test_support::write_executable_fixture(&gws, script, 0o755).unwrap();
        fs::write(&log, "").unwrap();
        let gws = Some(gws.to_string_lossy().into_owned());
        today_outbox::drain_counting(work(tmp), now.to_string(), gws, ids.as_deref(), |_| true)
            .unwrap();
        let calls = fs::read_to_string(log).unwrap();
        let status = |call: &str| {
            let known = ["completed", "needsAction"];
            let found = known.iter().find(|status| call.contains(*status));
            found.map_or_else(|| call.to_string(), ToString::to_string)
        };
        calls.lines().map(status).collect()
    }

    /// An automatic sync and then a retry of every row.
    #[cfg(unix)]
    fn drained(tmp: &tempfile::TempDir) -> Vec<String> {
        let mut calls = drained_at(tmp, None, LATER);
        let rows = list_records(tmp.path()).unwrap();
        let ids = rows.into_iter().map(|row| row.id).collect();
        calls.extend(drained_at(tmp, Some(ids), LATER));
        calls
    }

    /// The same change can go out more than once, which changes nothing at Google.
    #[cfg(unix)]
    fn assert_only(calls: &[String], sent: &str) {
        assert!(!calls.is_empty(), "nothing was sent");
        assert!(calls.iter().all(|call| call == sent), "{calls:?}");
    }

    /// The states of a completion that Google did not get.
    #[cfg(unix)]
    fn unsent() -> [serde_json::Value; 4] {
        [
            json!({}),
            json!({ "status": "prepared" }),
            json!({ "status": "retryNeeded", "attempts": 2, "lastError": "Backend Error",
                    "nextRetryAt": "2026-07-21T09:05:00+09:00" }),
            json!({ "status": "authBlocked", "lastError": "invalid_grant" }),
        ]
    }

    #[cfg(unix)]
    #[test]
    fn an_undone_completion_is_not_sent() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        // An automatic sync, and a retry of the row before its back-off is over.
        for (retry, now) in [(false, LATER), (true, "2026-07-21T09:01:00+09:00")] {
            for change in unsent() {
                let (tmp, _, _) = setup_task(LINKED);
                step(&tmp, TaskTransitionKind::Complete, ACTIVE);
                let row = stored(&tmp, change.clone());
                step(&tmp, TaskTransitionKind::Reopen, ARCHIVED);
                let ids = retry.then(|| vec![row.id.clone()]);
                assert!(drained_at(&tmp, ids, now).is_empty(), "{change}");
                if retry {
                    // A prepared row that nothing asks for is removed.
                    let rows = list_records(tmp.path()).unwrap();
                    assert_eq!(rows.is_empty(), row.status == OutboxStatus::Prepared);
                    assert!(rows.iter().all(|row| row.status == OutboxStatus::Synced));
                }
                let raw = fs::read_to_string(tmp.path().join(ACTIVE)).unwrap();
                assert!(raw.contains("status: active"), "{change}: {raw}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_completion_that_was_undone_and_repeated_is_sent() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        for change in unsent() {
            let (tmp, _, _) = setup_task(LINKED);
            step(&tmp, TaskTransitionKind::Complete, ACTIVE);
            stored(&tmp, change.clone());
            step(&tmp, TaskTransitionKind::Reopen, ARCHIVED);
            step(&tmp, TaskTransitionKind::Complete, ACTIVE);
            // The sync alone: a retry by hand would hide that nothing was queued.
            assert_only(&drained_at(&tmp, None, LATER), "completed");
            assert!(drained(&tmp).iter().all(|call| call == "completed"));
        }
    }

    #[cfg(unix)]
    #[test]
    fn every_change_that_google_has_to_follow_is_sent() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let (tmp, _, _) = setup_task(LINKED);
        let complete = TaskTransitionKind::Complete;
        step_at(&tmp, complete, ACTIVE, "2026-07-21T09:00:00+09:00");
        let sync = |now| drained_at(&tmp, None, now);
        assert_eq!(sync("2026-07-21T09:01:00+09:00"), ["completed"]);
        let reopen = TaskTransitionKind::Reopen;
        step_at(&tmp, reopen, ARCHIVED, "2026-07-21T09:02:00+09:00");
        assert_eq!(sync("2026-07-21T09:03:00+09:00"), ["needsAction"]);
        step_at(&tmp, complete, ACTIVE, "2026-07-21T09:04:00+09:00");
        assert_eq!(sync("2026-07-21T09:05:00+09:00"), ["completed"]);
    }

    #[cfg(unix)]
    #[test]
    fn an_undo_while_the_completion_is_being_sent_is_sent_too() {
        use crate::atomic_file::phase08_06::{Held, Home};
        let _home = Home::new();
        let (tmp, _, _) = setup_task(LINKED);
        step(&tmp, TaskTransitionKind::Complete, ACTIVE);
        let root = tmp.path().canonicalize().unwrap();
        let held = Held::new(root, "provider-return:task_integrations_drain");
        std::thread::scope(|scope| {
            let sync = scope.spawn(|| drained_at(&tmp, None, LATER));
            held.wait();
            step(&tmp, TaskTransitionKind::Reopen, ARCHIVED);
            held.release();
            assert_eq!(sync.join().unwrap(), ["completed"]);
        });
        assert_eq!(drained_at(&tmp, None, LATER), ["needsAction"]);
        let rows = list_records(tmp.path()).unwrap();
        assert!(rows.iter().all(|row| row.status == OutboxStatus::Synced));
        assert!(drained(&tmp).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn an_undo_of_a_completion_that_cannot_be_read_is_sent() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let (tmp, _, _) = setup_task(LINKED);
        step(&tmp, TaskTransitionKind::Complete, ACTIVE);
        assert_eq!(drained_at(&tmp, None, NOW), ["completed"]);
        let row = list_records(tmp.path()).unwrap().remove(0);
        let file = tmp
            .path()
            .join(format!(".maru/today/outbox/{}.json", row.id));
        let text = fs::read_to_string(&file).unwrap();
        fs::write(&file, "{").unwrap();
        step(&tmp, TaskTransitionKind::Reopen, ARCHIVED);
        // Held while the file cannot be read, and sent when it can.
        assert!(drained_at(&tmp, None, LATER).is_empty());
        fs::write(&file, text).unwrap();
        assert_only(&drained(&tmp), "needsAction");
    }

    #[cfg(unix)]
    #[test]
    fn repeated_changes_after_a_sent_completion_end_at_the_last_one() {
        use TaskTransitionKind::{Complete, Reopen};
        let _home = crate::atomic_file::phase08_06::Home::new();
        for (more, sent) in [
            (vec![Reopen, Complete, Reopen], "needsAction"),
            (vec![Reopen, Complete, Reopen, Complete], "completed"),
        ] {
            let (tmp, _, _) = setup_task(LINKED);
            step_at(&tmp, Complete, ACTIVE, "2026-07-21T09:00:00+09:00");
            let first = drained_at(&tmp, None, "2026-07-21T09:01:00+09:00");
            assert_eq!(first, ["completed"]);
            for (kind, minute) in more.into_iter().zip(2..) {
                let rel = if kind == Reopen { ARCHIVED } else { ACTIVE };
                step_at(
                    &tmp,
                    kind,
                    rel,
                    &format!("2026-07-21T09:0{minute}:00+09:00"),
                );
            }
            assert_only(&drained(&tmp), sent);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_web_completion_from_before_a_reopen_that_google_may_have_is_sent() {
        use today_outbox::PROVIDER_OUTCOME_UNKNOWN;
        let _home = crate::atomic_file::phase08_06::Home::new();
        let error = format!("{PROVIDER_OUTCOME_UNKNOWN} verify the external result");
        let synced = json!({ "status": "synced" });
        let unknown = json!({ "status": "authBlocked", "lastError": error });
        // The file of the reopen is damaged: never, after the web change was
        // applied, or before that.
        for (change, damaged, names_list) in [
            (&synced, None, true),
            (&unknown, None, true),
            (&synced, Some("after"), true),
            (&synced, Some("after"), false),
            (&synced, Some("before"), true),
        ] {
            let at = |minute: u8| format!("2026-07-21T09:0{minute}:00+09:00");
            // With a list in the note, no other check needs every outbox file.
            let id = "googleTaskId: g-1\n";
            let list = if names_list {
                "googleTaskListId: l-1\n"
            } else {
                ""
            };
            let listed = LINKED.replace(id, &format!("{id}{list}"));
            assert_eq!(listed != LINKED, names_list);
            let (tmp, _, _) = setup_task(&listed);
            step_at(&tmp, TaskTransitionKind::Complete, ACTIVE, &at(0));
            assert_eq!(drained_at(&tmp, None, &at(1)), ["completed"]);
            step_at(&tmp, TaskTransitionKind::Reopen, ARCHIVED, &at(2));
            assert_eq!(drained_at(&tmp, None, &at(3)), ["needsAction"]);
            let mut rows = list_records(tmp.path()).unwrap().into_iter();
            let reopen = rows.find(|row| row.op == OutboxOp::Reopen).unwrap();
            change_row(&tmp, &reopen.id, change);
            let file = tmp
                .path()
                .join(format!(".maru/today/outbox/{}.json", reopen.id));
            let damage = |when| {
                if damaged == Some(when) {
                    fs::write(&file, "{").unwrap();
                }
            };

            // The web change was made before both, and arrives after them.
            let tapped = "2026-07-21T08:59:00+09:00";
            let done = format!("status: done\ncompletedAt: \"{tapped}\"\ndone: {DAY}\n");
            let note = tmp.path().join(ACTIVE);
            fs::write(&note, listed.replace("status: active\n", &done)).unwrap();
            let receipt = web_completion(&tmp, ACTIVE);
            damage("before");
            let queued = outbox_files(&tmp);
            let applied = crate::web_actions::web_actions_apply(work(&tmp), at(4), None).unwrap();
            if damaged == Some("before") {
                // Held: Maru cannot tell whether that file belongs to this change.
                assert_eq!((applied.applied, applied.stale), (0, 1), "{applied:?}");
                assert!(applied.outbox_ids.is_empty() && receipt.is_file());
                assert!(note.is_file());
                assert_eq!(outbox_files(&tmp), queued);
                continue;
            }
            assert_eq!(applied.applied, 1, "{applied:?}");
            assert_eq!(applied.outbox_ids.len(), 1);
            damage("after");
            let calls = drained_at(&tmp, Some(applied.outbox_ids), &at(5));
            // Without a list in the note, that file may be the one that names it.
            let sent: &[&str] = if damaged.is_none() || names_list {
                &["completed"]
            } else {
                &[]
            };
            assert_eq!(calls, sent, "{change} {damaged:?} {names_list}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_completion_that_ended_without_a_call_is_no_proof_of_one() {
        use today_outbox::PROVIDER_OUTCOME_UNKNOWN;
        let _home = crate::atomic_file::phase08_06::Home::new();
        let error = format!("{PROVIDER_OUTCOME_UNKNOWN} verify the external result");
        let unknown = json!({ "status": "authBlocked", "lastError": error });
        let later = json!({ "updatedAt": "2026-07-21T09:03:00+09:00" });
        for (change, undo) in [
            (&unknown, false),
            (&unknown, true),
            (&later, false),
            (&later, true),
        ] {
            let (tmp, _, _) = setup_task(LINKED);
            step(&tmp, TaskTransitionKind::Complete, ACTIVE);
            let row = stored(&tmp, change.clone());
            step(&tmp, TaskTransitionKind::Reopen, ARCHIVED);
            assert!(drained_at(&tmp, Some(vec![row.id.clone()]), LATER).is_empty());
            assert_eq!(row_of(&tmp, &row.id).status, OutboxStatus::Synced);
            // So it lets no reopen be queued.
            assert!(!today_outbox::reopen_has_to_follow(tmp.path(), "g-1").unwrap());
            step(&tmp, TaskTransitionKind::Complete, ACTIVE);
            if undo {
                step(&tmp, TaskTransitionKind::Reopen, ARCHIVED);
                let rows = list_records(tmp.path()).unwrap();
                assert!(rows.iter().all(|row| row.op != OutboxOp::Reopen));
                assert!(drained(&tmp).is_empty(), "{change}");
            } else {
                assert_eq!(drained(&tmp), ["completed"], "{change}");
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_completion_after_a_reopen_that_stopped_halfway_is_sent() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let (tmp, _, _) = setup_task(LINKED);
        step(&tmp, TaskTransitionKind::Complete, ACTIVE);
        // Active, but still in the archive.
        stop_before_the_move(
            &tmp,
            TaskTransitionKind::Reopen,
            ARCHIVED,
            "tasks/active",
            "active",
        );
        step(&tmp, TaskTransitionKind::Complete, ARCHIVED);
        assert_only(&drained(&tmp), "completed");
    }

    /// A completion from the web of the note as it is now. It waits until the
    /// person applies it.
    fn web_completion(tmp: &tempfile::TempDir, rel: &str) -> PathBuf {
        let sha = crate::web_actions::blob_sha(&tmp.path().join(rel)).unwrap();
        let action = "3f2504e0-4f89-41d3-9a0c-0305e82c3301";
        let folder = tmp.path().join("shared/web/task-actions/pending/2026-07");
        fs::create_dir_all(&folder).unwrap();
        let receipt = folder.join(format!("{action}.yaml"));
        let body = format!(
            "schemaVersion: maru.web-task-action.v1\nid: {action}\noperation: complete\n\
             taskPath: {rel}\nexpectedTaskBlobSha: {sha}\n\
             requestedAt: \"2026-07-21T08:59:00+09:00\"\nrequestedBy: web:owner@example.com\n"
        );
        fs::write(&receipt, body).unwrap();
        receipt
    }

    #[test]
    fn a_waiting_web_completion_is_applied_and_not_repeated() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let tapped = "2026-07-21T08:59:00+09:00";
        let done = format!("status: done\ncompletedAt: \"{tapped}\"\ndone: {DAY}\n");
        let (tmp, _, _) = setup_task(&LINKED.replace("status: active\n", &done));
        web_completion(&tmp, ACTIVE);
        let before = files(&tmp);
        let hash = revision_for(&fs::read_to_string(tmp.path().join(ACTIVE)).unwrap());
        let again = request(TaskTransitionKind::Complete, &hash, ACTIVE);
        let err = task_transition(work(&tmp), again).unwrap_err();
        assert_eq!(err.code, TASK_WEB_CHANGE_WAITING, "{err}");
        assert!(err.message.contains("Apply web changes"), "{err}");
        assert_eq!(files(&tmp), before);

        let applied = crate::web_actions::web_actions_apply(work(&tmp), NOW.into(), None).unwrap();
        assert_eq!(applied.applied, 1, "{applied:?}");
        let raw = fs::read_to_string(tmp.path().join(ARCHIVED)).unwrap();
        assert!(raw.contains(tapped), "{raw}");
    }

    /// `tasks/calendar` is a link to `tasks/active`, so the plan can name the note
    /// by another path than the web does.
    #[cfg(unix)]
    #[test]
    fn a_waiting_web_completion_is_found_through_a_linked_bucket() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let done = format!("status: done\ndone: {DAY}\n");
        let (tmp, _, _) = setup_task(&LINKED.replace("status: active\n", &done));
        let linked = tmp.path().join("tasks/calendar");
        let _ = fs::remove_dir(&linked);
        std::os::unix::fs::symlink(tmp.path().join("tasks/active"), &linked).unwrap();
        web_completion(&tmp, ACTIVE);
        let before = files(&tmp);
        let rel = ACTIVE.replace("active", "calendar");
        let hash = revision_for(&fs::read_to_string(tmp.path().join(&rel)).unwrap());
        let again = request(TaskTransitionKind::Complete, &hash, &rel);
        let err = task_transition(work(&tmp), again).unwrap_err();
        assert_eq!(err.code, TASK_WEB_CHANGE_WAITING, "{err}");
        assert_eq!(files(&tmp), before);

        // A copy of the note is another note.
        fs::remove_file(&linked).unwrap();
        fs::create_dir(&linked).unwrap();
        fs::copy(tmp.path().join(ACTIVE), tmp.path().join(&rel)).unwrap();
        let raw = fs::read_to_string(tmp.path().join(&rel)).unwrap();
        let waits =
            crate::web_actions::completion_waits(tmp.path(), &rel, &tmp.path().join(&rel), &raw);
        assert_eq!(waits, Ok(false));
    }

    #[cfg(unix)]
    #[test]
    fn a_web_change_that_cannot_be_read_stops_a_second_completion() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        // A link to itself fails for every user, also for one who may ignore modes.
        let unreadable = |path: &Path, kept: &Path| {
            fs::rename(path, kept).unwrap();
            std::os::unix::fs::symlink(path, path).unwrap();
        };
        // A link whose target is offline.
        let away = |path: &Path, kept: &Path| {
            fs::rename(path, kept).unwrap();
            std::os::unix::fs::symlink(kept.with_extension("offline"), path).unwrap();
        };
        for (what, refused) in [
            ("file", true),
            ("month", true),
            ("root", true),
            ("damaged", true),
            ("other version", true),
            ("cut off", true),
            ("wrong type", true),
            ("month away", true),
            ("shared away", true),
            ("nothing", false),
            ("no folder", false),
        ] {
            let done = format!("status: done\ndone: {DAY}\n");
            let (tmp, _, _) = setup_task(&LINKED.replace("status: active\n", &done));
            let receipt = web_completion(&tmp, ACTIVE);
            let body = fs::read_to_string(&receipt).unwrap();
            let version = body.replace("action.v1", "action.v2");
            let month = receipt.parent().unwrap();
            let kept = tmp.path().join("kept");
            match what {
                "file" => unreadable(&receipt, &kept),
                "month" => unreadable(month, &kept),
                "root" => unreadable(month.parent().unwrap(), &kept),
                "damaged" => fs::write(&receipt, "taskPath: [").unwrap(),
                "other version" => fs::write(&receipt, version).unwrap(),
                "cut off" => {
                    let end = body.find(ACTIVE).unwrap() + "tasks/active/".len();
                    fs::write(&receipt, &body[..end]).unwrap();
                }
                "wrong type" => {
                    let other = "taskPath: tasks/active/b.md\nrequestedBy: []\n";
                    fs::write(&receipt, other).unwrap();
                }
                "month away" => away(month, &kept),
                "shared away" => away(&tmp.path().join("shared"), &kept),
                "nothing" => fs::remove_file(&receipt).unwrap(),
                _ => fs::remove_dir_all(tmp.path().join("shared")).unwrap(),
            }
            let note = tmp.path().join(ACTIVE);
            let raw = fs::read_to_string(&note).unwrap();
            let again = request(TaskTransitionKind::Complete, &revision_for(&raw), ACTIVE);
            let answer = task_transition(work(&tmp), again);
            if refused {
                let err = answer.unwrap_err();
                assert_eq!(err.code, TASK_WEB_CHANGE_UNREADABLE, "{what}: {err}");
                assert!(
                    err.message.contains("shared/web/task-actions/pending"),
                    "{err}"
                );
                assert_eq!(fs::read_to_string(&note).unwrap(), raw, "{what}");
                assert!(list_records(tmp.path()).unwrap().is_empty(), "{what}");
            } else {
                answer.unwrap();
            }
        }
    }

    /// Such a receipt can no longer be applied, so it must not stop the retry.
    #[test]
    fn a_web_completion_of_another_text_does_not_stop_a_completion() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let done = format!("status: done\ndone: {DAY}\n");
        let (tmp, _, _) = setup_task(&LINKED.replace("status: active\n", &done));
        web_completion(&tmp, ACTIVE);
        let note = tmp.path().join(ACTIVE);
        let raw = fs::read_to_string(&note).unwrap();
        fs::write(&note, format!("{raw}More\n")).unwrap();
        step(&tmp, TaskTransitionKind::Complete, ACTIVE);
        assert!(tmp.path().join(ARCHIVED).is_file());
    }

    /// Every file of the workspace with its content.
    fn files(tmp: &tempfile::TempDir) -> Vec<(PathBuf, Vec<u8>)> {
        let all = walkdir::WalkDir::new(tmp.path()).sort_by_file_name();
        all.into_iter()
            .map(|entry| entry.unwrap().into_path())
            .filter(|path| path.is_file() && !path.ends_with("atask.lock"))
            .map(|path| (path.clone(), fs::read(path).unwrap()))
            .collect()
    }

    #[cfg(unix)]
    fn outbox_files(tmp: &tempfile::TempDir) -> Vec<(PathBuf, Vec<u8>)> {
        let mut all = files(tmp);
        all.retain(|(path, _)| path.components().any(|part| part.as_os_str() == "outbox"));
        all
    }

    /// The refusal names the state, and nothing in the workspace changes.
    fn assert_refused(tmp: &tempfile::TempDir, kind: TaskTransitionKind, rel: &str, state: &str) {
        let before = files(tmp);
        let hash = revision_for(&fs::read_to_string(tmp.path().join(rel)).unwrap());
        let mut asked = request(kind, &hash, rel);
        asked.defer_date = Some(DAY.to_string());
        let err = task_transition(work(tmp), asked).unwrap_err();
        assert_eq!(err.code, TASK_STATE_CONFLICT, "{err}");
        assert!(err.message.contains(state), "{err}");
        assert!(err.message.contains("Refresh Tasks"), "{err}");
        assert_eq!(files(tmp), before);
    }

    #[test]
    fn a_completed_note_in_the_archive_is_not_completed_again() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let (tmp, _, _) = setup_task(LINKED);
        step(&tmp, TaskTransitionKind::Complete, ACTIVE);
        assert_refused(&tmp, TaskTransitionKind::Complete, ARCHIVED, "done");
    }

    #[test]
    fn a_closed_note_is_not_cancelled_or_deferred() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let both = [TaskTransitionKind::Cancel, TaskTransitionKind::Defer];
        for (closing, status) in [
            (TaskTransitionKind::Complete, "done"),
            (TaskTransitionKind::Cancel, "cancelled"),
        ] {
            let (tmp, _, _) = setup_task(LINKED);
            step(&tmp, closing, ACTIVE);
            for kind in both {
                assert_refused(&tmp, kind, ARCHIVED, status);
            }
        }
        // Completed on the web and not applied yet.
        let (tmp, _, _) = setup_task(&format!("---\nstatus: done\ndone: {DAY}\n---\n# Body\n"));
        for kind in both {
            assert_refused(&tmp, kind, ACTIVE, "done");
        }
    }

    #[test]
    fn a_cancel_that_stopped_before_the_move_runs_again() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let (tmp, _, _) = setup_task("---\nstatus: cancelled\n---\n# Body\n");
        step(&tmp, TaskTransitionKind::Cancel, ACTIVE);
        assert!(tmp.path().join(ARCHIVED).is_file());
    }

    #[test]
    fn a_note_that_is_not_closed_is_not_reopened() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        for status in ["active", "in-progress", "backlog"] {
            // The date of an old completion does not make the note done.
            let (tmp, _, _) = setup_task(&format!(
                "---\nstatus: {status}\ndone: {DAY}\n---\n# Body\n"
            ));
            assert_refused(&tmp, TaskTransitionKind::Reopen, ACTIVE, status);
        }
        // Someone is working on it: the folder does not make it a stopped undo.
        let (tmp, _, _) = setup_task(LINKED);
        let archived = tmp.path().join(ARCHIVED);
        fs::create_dir_all(archived.parent().unwrap()).unwrap();
        fs::rename(tmp.path().join(ACTIVE), &archived).unwrap();
        fs::write(&archived, "---\nstatus: in-progress\n---\n# Body\n").unwrap();
        assert_refused(&tmp, TaskTransitionKind::Reopen, ARCHIVED, "in-progress");
        // An undo takes both dates away together with the status. With one left,
        // somebody changed only the status.
        for date in [format!("done: {DAY}"), format!("completedAt: \"{NOW}\"")] {
            let note = format!("---\nstatus: active\n{date}\n---\n# Body\n");
            fs::write(&archived, note).unwrap();
            assert_refused(&tmp, TaskTransitionKind::Reopen, ARCHIVED, "active");
        }
    }

    /// The move fails, so the note keeps its folder with the new status.
    #[cfg(unix)]
    fn stop_before_the_move(
        tmp: &tempfile::TempDir,
        kind: TaskTransitionKind,
        rel: &str,
        target: &str,
        written: &str,
    ) {
        // A file in the place of the empty target folder stops the move for every
        // user; a folder mode does not stop a process that may ignore permissions.
        let note = tmp.path().canonicalize().unwrap().join(rel);
        let folder = tmp.path().join(target);
        fs::create_dir_all(&folder).unwrap();
        let hash = revision_for(&fs::read_to_string(&note).unwrap());
        let taken = folder.clone();
        let hook = crate::atomic_file::PathTransactionTestHook::new(
            note,
            "task-before-replace",
            move || {
                fs::remove_dir(&taken).unwrap();
                fs::write(&taken, "").unwrap();
            },
        );
        let stopped = task_transition(work(tmp), request(kind, &hash, rel));
        drop(hook);
        fs::remove_file(&folder).unwrap();
        fs::create_dir(&folder).unwrap();
        assert_ne!(stopped.unwrap_err().code, TASK_STATE_CONFLICT);
        let raw = fs::read_to_string(tmp.path().join(rel)).unwrap();
        assert!(raw.contains(&format!("status: {written}\n")), "{raw}");
    }

    #[cfg(unix)]
    #[test]
    fn a_completion_that_stopped_halfway_runs_again() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let (tmp, _, _) = setup_task(LINKED);
        stop_before_the_move(
            &tmp,
            TaskTransitionKind::Complete,
            ACTIVE,
            "tasks/archive",
            "done",
        );
        step(&tmp, TaskTransitionKind::Complete, ACTIVE);
        assert!(tmp.path().join(ARCHIVED).is_file());
        assert_only(&drained(&tmp), "completed");
    }

    #[cfg(unix)]
    #[test]
    fn an_undo_that_stopped_halfway_runs_again() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let (tmp, _, _) = setup_task(LINKED);
        step(&tmp, TaskTransitionKind::Complete, ACTIVE);
        stop_before_the_move(
            &tmp,
            TaskTransitionKind::Reopen,
            ARCHIVED,
            "tasks/active",
            "active",
        );
        step(&tmp, TaskTransitionKind::Reopen, ARCHIVED);
        assert!(tmp.path().join(ACTIVE).is_file());
        assert!(!tmp.path().join(ARCHIVED).exists());
    }

    #[test]
    fn a_cancelled_note_can_be_reopened_and_completed() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        for kind in [TaskTransitionKind::Reopen, TaskTransitionKind::Complete] {
            let (tmp, _, _) = setup_task(LINKED);
            step(&tmp, TaskTransitionKind::Cancel, ACTIVE);
            step(&tmp, kind, ARCHIVED);
        }
    }

    #[cfg(unix)]
    #[test]
    fn undoing_a_copy_keeps_the_completion_of_the_other_note() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let (tmp, _, _) = setup_task(LINKED);
        step(&tmp, TaskTransitionKind::Complete, ACTIVE);
        let copy = tmp.path().join("tasks/archive/copy.md");
        fs::copy(tmp.path().join(ARCHIVED), &copy).unwrap();
        step(&tmp, TaskTransitionKind::Reopen, "tasks/archive/copy.md");
        // Two notes name the item, so Maru cannot say which one it is.
        assert!(drained(&tmp).is_empty());
        let copy = tmp.path().join("tasks/active/copy.md");
        let raw = fs::read_to_string(&copy).unwrap();
        fs::write(&copy, raw.replace("googleTaskId: g-1\n", "")).unwrap();
        assert_eq!(drained(&tmp), ["completed"]);
    }

    #[test]
    fn cancel_moves_to_archive_without_provider_ops() {
        let (tmp, hash, rel) = setup_task("---\nstatus: active\ngoogleTaskId: g-1\n---\n# Body\n");
        let outcome =
            task_transition(work(&tmp), request(TaskTransitionKind::Cancel, &hash, &rel)).unwrap();

        assert_eq!(outcome.bucket, "archive");
        assert_eq!(outcome.sync_status, TaskSyncStatus::Local);
        let raw = fs::read_to_string(tmp.path().join("tasks/archive/task.md")).unwrap();
        assert!(raw.contains("status: cancelled"));
        // Maru-only: nothing queued despite the googleTaskId.
        assert!(list_records(tmp.path()).unwrap().is_empty());
        let events =
            fs::read_to_string(tmp.path().join(".maru/today/events/2026-07.jsonl")).unwrap();
        assert!(events.contains("\"kind\":\"task_cancelled\""));
    }

    #[test]
    fn defer_sets_dates_without_bucket_move() {
        let (tmp, hash, rel) = setup_task("---\nstatus: active\n---\n# Body\n");
        let mut req = request(TaskTransitionKind::Defer, &hash, &rel);
        req.defer_date = Some("2026-07-25".to_string());
        req.payload = json!({ "due": "2026-07-26" });
        let outcome = task_transition(work(&tmp), req).unwrap();

        assert_eq!(outcome.bucket, "active");
        assert!(tmp.path().join("tasks/active/task.md").exists());
        let raw = fs::read_to_string(tmp.path().join("tasks/active/task.md")).unwrap();
        assert!(raw.contains("deferDate: 2026-07-25"));
        assert!(raw.contains("due: 2026-07-26"));

        // deferDate is required.
        let (tmp2, hash2, rel2) = setup_task("---\nstatus: active\n---\n# Body\n");
        let err = task_transition(
            work(&tmp2),
            request(TaskTransitionKind::Defer, &hash2, &rel2),
        )
        .unwrap_err();
        assert_eq!(err.to_string(), "task_defer_date_required");
    }

    #[test]
    fn trash_retention_uses_move_time_for_an_old_source() {
        let _home = crate::atomic_file::phase08_06::Home::new();
        let (tmp, hash, rel) = setup_task("---\nstatus: active\n---\n# Old edit\n");
        let source = tmp.path().join(&rel);
        let old_edit = std::time::UNIX_EPOCH + std::time::Duration::from_secs(300);
        fs::File::options()
            .write(true)
            .open(&source)
            .unwrap()
            .set_modified(old_edit)
            .unwrap();

        let cap = crate::maru_dir::MARU_LAYOUT
            .iter()
            .find(|entry| {
                entry.root == crate::maru_dir::MaruRoot::Workspace && entry.name == "trash"
            })
            .unwrap()
            .cap
            .unwrap();
        let dir = tmp.path().join(".maru/trash/tasks");
        fs::create_dir_all(&dir).unwrap();
        for index in 0..cap.files {
            fs::write(
                dir.join(format!("prior-{index:04}-20000101-000000.md")),
                "previous",
            )
            .unwrap();
        }

        let first = task_trash(work(&tmp), rel.clone(), hash, None).unwrap();
        let freshly_trashed = tmp.path().join(first.trashed_path);
        assert_eq!(
            fs::metadata(&freshly_trashed).unwrap().modified().unwrap(),
            old_edit
        );

        let content = "---\nstatus: active\n---\n# Another task\n";
        fs::write(&source, content).unwrap();
        let second = task_trash(work(&tmp), rel, revision_for(content), None).unwrap();
        assert!(freshly_trashed.is_file());
        assert!(tmp.path().join(second.trashed_path).is_file());
        assert!(!dir.join("prior-0000-20000101-000000.md").exists());
        assert!(!dir.join("prior-0001-20000101-000000.md").exists());
        assert_eq!(fs::read_dir(&dir).unwrap().count(), cap.files);
    }

    #[test]
    fn trash_moves_note_and_queues_delete_only_on_opt_in() {
        let (tmp, hash, rel) = setup_task("---\nstatus: active\ngoogleTaskId: g-1\n---\n# Body\n");

        // Default: local-only trash.
        let outcome = task_trash(work(&tmp), rel.clone(), hash, None).unwrap();
        assert!(outcome.trashed_path.starts_with(".maru/trash/tasks/task-"));
        assert!(outcome.trashed_path.ends_with(".md"));
        assert!(!tmp.path().join(&rel).exists());
        assert!(tmp.path().join(&outcome.trashed_path).exists());
        assert!(list_records(tmp.path()).unwrap().is_empty());
        // task_trash takes no date, so its event lands in the current UTC
        // month's file. Hardcoding one made this test fail on the 1st of every
        // month; derive it the way today_store does.
        let month = &Utc::now().to_rfc3339()[..7];
        let events =
            fs::read_to_string(tmp.path().join(format!(".maru/today/events/{month}.jsonl")))
                .unwrap();
        assert!(events.contains("\"kind\":\"task_trashed\""));

        // Opt-in: provider delete queued.
        let (tmp2, hash2, rel2) =
            setup_task("---\nstatus: active\ngoogleTaskId: g-2\n---\n# Body\n");
        task_trash(work(&tmp2), rel2, hash2, Some(true)).unwrap();
        let records = list_records(tmp2.path()).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].op, OutboxOp::Delete);
        assert_eq!(records[0].status, OutboxStatus::Ready);
        assert_eq!(records[0].google_task_id, "g-2");

        // Hash is enforced on trash too.
        let (tmp3, _hash3, rel3) = setup_task("---\nstatus: active\n---\n# Body\n");
        let err = task_trash(work(&tmp3), rel3, "bogus".to_string(), None).unwrap_err();
        assert_eq!(err.code, TASK_CONFLICT);
        assert!(err
            .to_string()
            .starts_with("task_conflict: expected hash bogus, found "));
    }
}

#[cfg(test)]
mod phase08_11 {
    use super::*;
    use crate::atomic_file::phase08_06::{boundary, run, Held, Home};
    use crate::atomic_file::PathTransactionTestHook;
    use crate::scratchpad::phase08_08::registry;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    };
    use std::time::Duration;

    const REL: &str = "tasks/active/task.md";
    const DAY: &str = "2026-09-05";
    const RAW: &str = "---\ntitle: Original\nstatus: active\ncustom: preserved\n---\n# Original\n";

    fn text(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }
    fn fixture(home: &Home) -> tempfile::TempDir {
        let tmp = tempfile::tempdir_in(home.root.path()).unwrap();
        fs::create_dir_all(tmp.path().join("tasks/active")).unwrap();
        fs::create_dir(tmp.path().join(".maru")).unwrap();
        fs::write(tmp.path().join(REL), RAW).unwrap();
        tmp
    }
    fn request(kind: TaskTransitionKind, task_path: &str, hash: String) -> TaskTransitionRequest {
        TaskTransitionRequest {
            task_id: "fixture-task".into(),
            task_path: task_path.into(),
            kind,
            expected_task_hash: hash,
            bucket_targets: None,
            defer_date: Some("2026-09-06".into()),
            date: Some(DAY.into()),
            now_iso: Some("2026-09-05T09:00:00+09:00".into()),
            web_action_id: None,
            payload: json!({}),
        }
    }
    async fn mutate(op: &'static str, work: String, hash: String) -> Result<(), IpcError> {
        match op {
            "transition" => {
                ipc::task_transition(work, request(TaskTransitionKind::Defer, REL, hash))
                    .await
                    .map(|_| ())
            }
            "trash" => ipc::task_trash(work, REL.into(), hash, None)
                .await
                .map(|_| ()),
            _ => unreachable!(),
        }
    }
    fn start<F: std::future::Future + Send + 'static>(future: F) -> mpsc::Receiver<F::Output>
    where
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
            .expect("bounded lifecycle completion")
    }

    #[test]
    fn phase08_11_lifecycle_real_wrappers_preserve_payloads_outbox_and_rejections() {
        let home = Home::new();
        let tmp = fixture(&home);
        let root = tmp.path();
        let w = text(root);
        let raw = RAW.replace(
            "status: active",
            "status: active\ngoogleTaskId: fixture-google-task",
        );
        fs::write(root.join(REL), &raw).unwrap();
        let completed = run(ipc::task_transition(
            w.clone(),
            request(TaskTransitionKind::Complete, REL, revision_for(&raw)),
        ))
        .unwrap();
        assert_eq!(completed.bucket, "archive");
        assert_eq!(completed.sync_status, TaskSyncStatus::Syncing);
        let archived = "tasks/archive/task.md";
        let after = fs::read_to_string(root.join(archived)).unwrap();
        assert!(after.contains("custom: preserved"));
        assert!(after.contains("# Original"));
        assert_eq!(completed.new_task_hash, revision_for(&after));
        let records = today_outbox::list_records(root).unwrap();
        assert_eq!(records.len(), 1);
        assert_eq!(records[0].status, OutboxStatus::Ready);
        let reopened = run(ipc::task_transition(
            w.clone(),
            request(
                TaskTransitionKind::Reopen,
                archived,
                completed.new_task_hash,
            ),
        ))
        .unwrap();
        assert_eq!(reopened.bucket, "active");
        let deferred = run(ipc::task_transition(
            w.clone(),
            request(TaskTransitionKind::Defer, REL, reopened.new_task_hash),
        ))
        .unwrap();
        let raw = fs::read_to_string(root.join(REL)).unwrap();
        assert!(raw.contains("deferDate: 2026-09-06"));
        let stale = run(ipc::task_transition(
            w.clone(),
            request(TaskTransitionKind::Cancel, REL, "stale".into()),
        ))
        .unwrap_err();
        assert_eq!(stale.code, TASK_CONFLICT);
        let mut invalid = request(
            TaskTransitionKind::Defer,
            REL,
            deferred.new_task_hash.clone(),
        );
        invalid.defer_date = None;
        let invalid = run(ipc::task_transition(w.clone(), invalid)).unwrap_err();
        assert!(invalid.code.is_empty());
        assert_eq!(invalid.message, "task_defer_date_required");
        let cancelled = run(ipc::task_transition(
            w.clone(),
            request(TaskTransitionKind::Cancel, REL, deferred.new_task_hash),
        ))
        .unwrap();
        assert_eq!(cancelled.bucket, "archive");
        let stale = run(ipc::task_trash(
            w.clone(),
            archived.into(),
            "stale".into(),
            Some(true),
        ))
        .unwrap_err();
        assert_eq!(stale.code, TASK_CONFLICT);
        let trashed = run(ipc::task_trash(
            w,
            archived.into(),
            cancelled.new_task_hash,
            Some(true),
        ))
        .unwrap();
        assert!(trashed.trashed_path.starts_with(".maru/trash/tasks/"));
        assert!(root.join(&trashed.trashed_path).is_file());
        assert!(!root.join(archived).exists());
        let records = today_outbox::list_records(root).unwrap();
        assert!(records
            .iter()
            .any(|record| record.op == OutboxOp::Delete && record.status == OutboxStatus::Ready));
        let events = fs::read_dir(root.join(".maru/today/events"))
            .unwrap()
            .map(|entry| fs::read_to_string(entry.unwrap().path()).unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        for kind in [
            "task_completed",
            "task_reopened",
            "task_deferred",
            "task_cancelled",
            "task_trashed",
        ] {
            assert!(events.contains(kind));
        }
    }

    #[test]
    fn phase08_11_lifecycle_wrappers_yield_on_same_task_distinct_worker_and_join_error() {
        let home = Home::new();
        for op in ["transition", "trash"] {
            let tmp = fixture(&home);
            let root = tmp.path().to_path_buf();
            let work = text(&root);
            let command = if op == "transition" {
                "task_transition"
            } else {
                "task_trash"
            };
            boundary(root, command, async move {
                match mutate(op, work, revision_for(RAW)).await {
                    Ok(()) => Ok(()),
                    Err(error) => {
                        // Boundary checks the display-only JoinError contract;
                        // typed mutation conflicts never cross this conversion.
                        assert!(error.code.is_empty());
                        Err(error.message)
                    }
                }
            });
        }
    }

    #[test]
    fn phase08_11_lifecycle_same_target_unwind_releases_admission_before_domain_lock() {
        let home = Home::new();
        for op in ["transition", "trash"] {
            let tmp = fixture(&home);
            let root = tmp.path();
            let work = text(root);
            let source = root.join(REL);
            let held = Held::new(source.clone(), "admitted");
            let first = start(mutate(op, work.clone(), revision_for(RAW)));
            held.wait();
            let waiting = Held::new(root.join(".maru"), "before-atask-lock");
            let second = start(mutate(op, work, revision_for(RAW)));
            waiting.wait();
            waiting.release();
            assert!(second.recv_timeout(Duration::from_millis(30)).is_err());
            let once = AtomicBool::new(false);
            let injection = PathTransactionTestHook::new(source, "pre-effect", move || {
                if !once.swap(true, Ordering::SeqCst) {
                    panic!("fixture lifecycle failure before domain lock");
                }
            });
            held.release();
            let error = done(first).unwrap_err();
            assert!(error.code.is_empty());
            assert!(error.message.contains("_task_failed:"));
            done(second).unwrap();
            drop(injection);
            if op == "transition" {
                assert!(fs::read_to_string(root.join(REL))
                    .unwrap()
                    .contains("deferDate:"));
            } else {
                assert!(!root.join(REL).exists());
                assert_eq!(
                    fs::read_dir(root.join(".maru/trash/tasks"))
                        .unwrap()
                        .count(),
                    1
                );
            }
        }
    }

    #[test]
    fn phase08_11_lifecycle_successful_transition_serializes_stale_trash_and_retry() {
        let home = Home::new();
        let tmp = fixture(&home);
        let root = tmp.path();
        let source = root.join(REL);
        let held = Held::new(source.clone(), "admitted");
        let first = start(mutate("transition", text(root), revision_for(RAW)));
        held.wait();
        let waiting = Held::new(root.join(".maru"), "before-atask-lock");
        let second = start(mutate("trash", text(root), revision_for(RAW)));
        waiting.wait();
        waiting.release();
        assert!(second.recv_timeout(Duration::from_millis(30)).is_err());
        held.release();
        done(first).unwrap();
        assert_eq!(done(second).unwrap_err().code, TASK_CONFLICT);
        let raw = fs::read_to_string(source).unwrap();
        assert!(raw.contains("deferDate:"));
        assert!(!root.join(".maru/trash").exists());
        run(mutate("trash", text(root), revision_for(&raw))).unwrap();
        assert!(!root.join(REL).exists());
    }

    #[test]
    fn phase08_11_lifecycle_policy_rechecked_inside_admission_and_error_releases() {
        let home = Home::new();
        for op in ["transition", "trash"] {
            let tmp = fixture(&home);
            let root = tmp.path();
            registry(root, "direct");
            let held = Held::new(root.join(REL), "admitted");
            let first = start(mutate(op, text(root), revision_for(RAW)));
            held.wait();
            registry(root, "readOnly");
            held.release();
            let error = done(first).unwrap_err();
            assert!(error.code.is_empty());
            assert!(error.message.contains("Workspace writes are blocked"));
            assert_eq!(fs::read_to_string(root.join(REL)).unwrap(), RAW);
            assert!(!root.join(".maru/today").exists());
            assert!(!root.join(".maru/trash").exists());
            registry(root, "direct");
            run(mutate(op, text(root), revision_for(RAW))).unwrap();
        }
    }

    async fn parent_mutation(
        operation: &'static str,
        work: String,
        source: String,
        new_name: String,
    ) -> Result<(), String> {
        if operation == "rename" {
            crate::workspace_files::ipc::rename_workspace_entry(work, source, new_name).await?;
        } else {
            let outcomes =
                crate::workspace_files::ipc::trash_workspace_entries(work, vec![source]).await?;
            assert_eq!(outcomes.len(), 1);
            assert_eq!(
                outcomes[0].status,
                crate::workspace_files::WorkspaceMutationStatus::Done
            );
        }
        Ok(())
    }

    #[test]
    fn phase08_11_lifecycle_files_parent_rename_trash_both_orders_and_aliases() {
        let home = Home::new();
        for op in ["transition", "trash"] {
            for files_op in ["rename", "trash"] {
                for parent_first in [false, true] {
                    for alias in [false, true] {
                        if alias && !cfg!(unix) {
                            continue;
                        }
                        let tmp = fixture(&home);
                        let root = tmp.path();
                        let parent = root.parent().unwrap();
                        let mut parent_work = text(parent);
                        #[cfg(unix)]
                        if alias {
                            let alias_path = parent.join(format!(
                                "alias-{}",
                                root.file_name().unwrap().to_string_lossy()
                            ));
                            std::os::unix::fs::symlink(parent, &alias_path).unwrap();
                            parent_work = text(&alias_path);
                        }
                        let source = root.file_name().unwrap().to_string_lossy().into_owned();
                        let new_name = format!("moved-{source}");
                        let moved = parent.join(&new_name);
                        let _trash = crate::workspace_files::phase08_06::TrashFixture::new(
                            root.to_path_buf(),
                            moved.clone(),
                        );
                        if parent_first {
                            let held = Held::new(root.to_path_buf(), "admitted");
                            let first =
                                start(parent_mutation(files_op, parent_work, source, new_name));
                            held.wait();
                            let waiting = Held::new(root.join(REL), "before-admission");
                            let second = start(mutate(op, text(root), revision_for(RAW)));
                            waiting.wait();
                            waiting.release();
                            assert!(second.recv_timeout(Duration::from_millis(30)).is_err());
                            held.release();
                            done(first).unwrap();
                            assert!(done(second).is_err());
                            assert_eq!(fs::read_to_string(moved.join(REL)).unwrap(), RAW);
                            assert!(!moved.join(".maru/today").exists());
                            assert!(!root.exists());
                        } else {
                            let held = Held::new(root.join(REL), "admitted");
                            let first = start(mutate(op, text(root), revision_for(RAW)));
                            held.wait();
                            let waiting = Held::new(root.to_path_buf(), "before-admission");
                            let second =
                                start(parent_mutation(files_op, parent_work, source, new_name));
                            waiting.wait();
                            waiting.release();
                            assert!(second.recv_timeout(Duration::from_millis(30)).is_err());
                            held.release();
                            done(first).unwrap();
                            done(second).unwrap();
                            assert!(!root.exists());
                            if op == "transition" {
                                assert!(fs::read_to_string(moved.join(REL))
                                    .unwrap()
                                    .contains("deferDate:"));
                            } else {
                                assert_eq!(
                                    fs::read_dir(moved.join(".maru/trash/tasks"))
                                        .unwrap()
                                        .count(),
                                    1
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    #[cfg(unix)]
    #[test]
    fn phase08_11_lifecycle_nested_destination_aliases_contend_with_real_files() {
        let home = Home::new();
        for endpoint in [
            "archive",
            "events",
            "event-file",
            "double-event-file",
            "outbox",
            "trash",
        ] {
            for parent_first in [false, true] {
                let tmp = fixture(&home);
                let root = tmp.path();
                let target = tempfile::tempdir_in(home.root.path()).unwrap();
                let external = target.path();
                let destination = match endpoint {
                    "archive" => root.join("tasks/archive"),
                    "events" | "double-event-file" => root.join(".maru/today/events"),
                    "event-file" => root.join(".maru/today/events/2026-09.jsonl"),
                    "outbox" => root.join(".maru/today/outbox"),
                    "trash" => root.join(".maru/trash/tasks"),
                    _ => unreachable!(),
                };
                fs::create_dir_all(destination.parent().unwrap()).unwrap();
                // Keep the intermediary directory alive: the event directory
                // links here, and its month file links to a second physical root.
                let intermediary = tempfile::tempdir_in(home.root.path()).unwrap();
                if endpoint == "double-event-file" {
                    fs::write(external.join("events.jsonl"), "").unwrap();
                    std::os::unix::fs::symlink(
                        external.join("events.jsonl"),
                        intermediary.path().join("2026-09.jsonl"),
                    )
                    .unwrap();
                    std::os::unix::fs::symlink(intermediary.path(), &destination).unwrap();
                } else if endpoint == "event-file" {
                    fs::write(external.join("events.jsonl"), "").unwrap();
                    std::os::unix::fs::symlink(external.join("events.jsonl"), &destination)
                        .unwrap();
                } else {
                    std::os::unix::fs::symlink(external, &destination).unwrap();
                }
                let raw = RAW.replace(
                    "status: active",
                    "status: active\ngoogleTaskId: fixture-google-task",
                );
                fs::write(root.join(REL), &raw).unwrap();
                let work = text(root);
                let hash = revision_for(&raw);
                let lifecycle = async move {
                    if endpoint == "trash" {
                        ipc::task_trash(work, REL.into(), hash, Some(true))
                            .await
                            .map(|_| ())
                    } else {
                        ipc::task_transition(work, request(TaskTransitionKind::Complete, REL, hash))
                            .await
                            .map(|_| ())
                    }
                };
                let source = external.file_name().unwrap().to_string_lossy().into_owned();
                let new_name = format!("moved-{source}");
                let moved = home.root.path().join(&new_name);
                let files = parent_mutation("rename", text(home.root.path()), source, new_name);
                if parent_first {
                    let held = Held::new(external.to_path_buf(), "admitted");
                    let first = start(files);
                    held.wait();
                    let waiting = Held::new(root.join(REL), "before-admission");
                    let second = start(lifecycle);
                    waiting.wait();
                    waiting.release();
                    assert!(
                        second.recv_timeout(Duration::from_millis(30)).is_err(),
                        "{endpoint}"
                    );
                    held.release();
                    done(first).unwrap();
                    assert!(done(second).is_err(), "{endpoint}");
                    assert_eq!(fs::read_to_string(root.join(REL)).unwrap(), raw);
                    assert!(!external.exists());
                } else {
                    let held = Held::new(root.join(REL), "admitted");
                    let first = start(lifecycle);
                    held.wait();
                    let waiting = Held::new(external.to_path_buf(), "before-admission");
                    let second = start(files);
                    waiting.wait();
                    waiting.release();
                    assert!(
                        second.recv_timeout(Duration::from_millis(30)).is_err(),
                        "{endpoint}"
                    );
                    held.release();
                    done(first).unwrap();
                    done(second).unwrap();
                    assert!(!root.join(REL).exists());
                    assert!(!external.exists());
                    assert!(fs::read_dir(&moved).unwrap().next().is_some(), "{endpoint}");
                }
            }
        }
    }

    #[test]
    fn phase08_11_lifecycle_document_save_both_orders_preserves_typed_staleness() {
        let home = Home::new();
        for op in ["transition", "trash"] {
            for lifecycle_first in [false, true] {
                let tmp = fixture(&home);
                let root = tmp.path();
                let work = text(root);
                let source = root.join(REL);
                let save = crate::document::ipc::save_document(
                    work.clone(),
                    text(&source),
                    RAW.replace("Original", "Editor"),
                    Some(revision_for(RAW)),
                );
                if lifecycle_first {
                    let held = Held::new(source.clone(), "admitted");
                    let first = start(mutate(op, work.clone(), revision_for(RAW)));
                    held.wait();
                    let waiting = Held::new(root.join(".maru"), "before-atask-lock");
                    let second = start(save);
                    waiting.wait();
                    waiting.release();
                    assert!(second.recv_timeout(Duration::from_millis(30)).is_err());
                    held.release();
                    done(first).unwrap();
                    assert_eq!(
                        done(second).unwrap_err().code,
                        crate::ipc_error::TASK_CONFLICT
                    );
                    assert_eq!(root.join(REL).exists(), op == "transition");
                } else {
                    let held = Held::new(source.clone(), "admitted");
                    let first = start(save);
                    held.wait();
                    let waiting = Held::new(root.join(".maru"), "before-atask-lock");
                    let second = start(mutate(op, work.clone(), revision_for(RAW)));
                    waiting.wait();
                    waiting.release();
                    assert!(second.recv_timeout(Duration::from_millis(30)).is_err());
                    held.release();
                    done(first).unwrap();
                    assert_eq!(done(second).unwrap_err().code, TASK_CONFLICT);
                    let raw = fs::read_to_string(source).unwrap();
                    assert!(raw.contains("Editor"));
                    assert!(!raw.contains("deferDate:"));
                    assert!(!root.join(".maru/today").exists());
                    run(mutate(op, work, revision_for(&raw))).unwrap();
                }
            }
        }
    }

    #[test]
    fn phase08_11_lifecycle_parent_replacement_and_borrowed_coverage_fail_before_effect() {
        let home = Home::new();
        for op in ["transition", "trash"] {
            let tmp = fixture(&home);
            let root = tmp.path();
            let source = root.join(REL);
            let held = Held::new(source, "before-admission");
            let first = start(mutate(op, text(root), revision_for(RAW)));
            held.wait();
            let original = root.join("tasks/active");
            let moved = root.join("tasks/original-active");
            fs::rename(&original, &moved).unwrap();
            fs::create_dir(&original).unwrap();
            fs::write(original.join("task.md"), RAW).unwrap();
            held.release();
            assert!(done(first).is_err());
            assert_eq!(fs::read_to_string(moved.join("task.md")).unwrap(), RAW);
            assert_eq!(fs::read_to_string(root.join(REL)).unwrap(), RAW);
            assert!(!root.join(".maru/today").exists());
            assert!(!root.join(".maru/trash").exists());
            let admission = PathTransactionRequest::new(vec![root.join(".maru")])
                .unwrap()
                .with_workspace_registry()
                .unwrap();
            let workspace = AtaskWorkspaceLock::acquire(root).unwrap();
            let error = with_path_transactions(admission, |lease| {
                Ok(if op == "transition" {
                    task_transition_in_transaction(
                        &workspace,
                        lease,
                        text(root),
                        request(TaskTransitionKind::Defer, REL, revision_for(RAW)),
                        None,
                        None,
                    )
                    .map(|_| ())
                } else {
                    task_trash_in_transaction(
                        &workspace,
                        lease,
                        text(root),
                        REL.into(),
                        revision_for(RAW),
                        None,
                    )
                    .map(|_| ())
                })
            })
            .unwrap()
            .unwrap_err();
            assert!(error.code.is_empty());
            assert_eq!(
                error.message,
                "Nested mutation exceeds the admitted path set"
            );
            drop(workspace);
            run(mutate(op, text(root), revision_for(RAW))).unwrap();
        }
    }
}
